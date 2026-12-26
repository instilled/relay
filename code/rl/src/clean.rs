//! Worktrees that are done with (`/clean`): whether one is, what still runs
//! there, and taking it away.
//!
//! One is done with when nothing in it is uncommitted and every branch
//! worked on there (its HEAD's log says which) is merged: a merged pull
//! request has the very commit the branch is on, however it was merged, or
//! the default branch has it. Removing a worktree leaves its branches and
//! their commits; what goes for good is what git ignores there (`.env`), so
//! that is said before.
//!
//! What runs there is what listens on a port with its folder inside
//! (`lsof`). Nothing else is touched: an editor, a shell, or a harness's
//! daemon that happened to start there is not the worktree's to stop.
//!
//! All of it blocks: never called on the UI thread.

use crate::docs::branch::default_branch;
use crate::git;
use crate::prs::Merged;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How long what was told to stop has to be gone.
const GONE: Duration = Duration::from_secs(5);

/// The merged pull requests of each branch, as GitHub said.
pub type MergedBy = HashMap<String, Vec<Merged>>;

/// A worktree that is done with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ready {
    /// The branches a merged pull request has all of, and its number: they
    /// go with the worktree.
    pub merged: Vec<(String, u64)>,
    /// What git ignores there, files first: gone for good.
    pub ignored: Vec<String>,
}

/// Something listening on a port, started in a worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Service {
    pub pid: i32,
    pub name: String,
    pub ports: BTreeSet<u16>,
}

/// Whether the worktree at `top` is done with; else why not.
pub fn check(top: &Path, merged: &MergedBy) -> Result<Ready, String> {
    // One inside it would go with it, whatever is in there.
    if let Some(inner) = worktrees(top).iter().find(|w| *w != top && w.starts_with(top)) {
        return Err(format!("another worktree is inside it: {}", inner.display()));
    }
    let ask = |args: &[&str]| git::ask(top, args).ok_or_else(|| format!("git can't say how {} stands", top.display()));
    let status = ask(&["status", "--porcelain", "-z", "--no-renames", "--ignored"])?;
    let status = String::from_utf8_lossy(&status);
    let (ignored, changed): (Vec<&str>, Vec<&str>) = status
        .split('\0')
        .filter(|e| !e.is_empty())
        .partition(|e| e.starts_with("!! "));
    match changed.len() {
        0 => {}
        1 => return Err(format!("{} is not committed", changed[0].get(3..).unwrap_or("a file"))),
        n => return Err(format!("{n} files are not committed")),
    }
    let mut ignored: Vec<String> = ignored.iter().map(|e| e[3..].to_string()).collect();
    ignored.sort_by_key(|p| p.ends_with('/'));

    // A commit no branch or tag has would be lost with the worktree's log.
    if git::checkout(top).is_none_or(|c| c.branch.is_none())
        && ask(&["for-each-ref", "--count=1", "--contains=HEAD"])?.is_empty()
    {
        return Err("it is on a commit no branch has".into());
    }

    let refs = ask(&[
        "for-each-ref",
        "--format=%(refname:lstrip=2) %(objectname) %(worktreepath)",
        "refs/heads/",
    ])?;
    let refs = String::from_utf8_lossy(&refs);
    let tips: HashMap<&str, (&str, bool)> = refs
        .lines()
        .filter_map(|l| {
            let mut f = l.splitn(3, ' ');
            let (name, tip) = (f.next()?, f.next()?);
            Some((name, (tip, f.next().is_some_and(|w| !w.is_empty()))))
        })
        .collect();
    let trunk = default_branch(top);
    let here = git::checkout(top).and_then(|c| c.branch);
    let mut done = Vec::new();
    for b in git::worked_on(top) {
        // Gone, the default one, or in another worktree now: not this one's.
        let Some((tip, out)) = tips.get(b.as_str()) else {
            continue;
        };
        if (*out && here.as_ref() != Some(&b)) || trunk.as_ref().is_some_and(|(name, _)| *name == b) {
            continue;
        }
        let by = merged.get(&b).into_iter().flatten();
        if let Some(m) = by.into_iter().find(|m| m.commits.iter().any(|c| c == tip)) {
            done.push((b, m.number));
        } else if !trunk
            .as_ref()
            .is_some_and(|(_, at)| git::ask(top, &["merge-base", "--is-ancestor", tip, at]).is_some())
        {
            return Err(format!("{b} is not merged"));
        }
    }
    Ok(Ready { merged: done, ignored })
}

/// The worktrees of the repository `top` is one of, links resolved.
fn worktrees(top: &Path) -> Vec<PathBuf> {
    let all = git::worktrees(top).into_iter();
    all.map(|w| std::fs::canonicalize(&w).unwrap_or(w)).collect()
}

/// What listens on a port with its folder in `top`: of the worktrees that
/// folder is in, `top` is the innermost.
pub fn services(top: &Path) -> Result<Vec<Service>, String> {
    let listening = lsof(&["-nP", "-iTCP", "-sTCP:LISTEN", "-Fpcn"])?;
    let mut all: BTreeMap<i32, Service> = BTreeMap::new();
    let mut at = 0;
    for (what, said) in fields(&listening) {
        match what {
            'p' => at = said.parse().unwrap_or(0),
            'c' if at > 0 => {
                let s = Service {
                    pid: at,
                    name: said.into(),
                    ports: BTreeSet::new(),
                };
                all.insert(at, s);
            }
            'n' => {
                let port: Option<u16> = said.rsplit(':').next().and_then(|p| p.parse().ok());
                if let Some(s) = all.get_mut(&at) {
                    s.ports.extend(port);
                }
            }
            _ => {}
        }
    }
    all.remove(&(std::process::id() as i32));
    if all.is_empty() {
        return Ok(Vec::new());
    }
    let pids: Vec<String> = all.keys().map(i32::to_string).collect();
    let folders = lsof(&["-a", "-p", &pids.join(","), "-d", "cwd", "-Fpn"])?;
    let worktrees = worktrees(top);
    let innermost = |dir: &Path| {
        let around = worktrees.iter().filter(|w| dir.starts_with(w));
        around.max_by_key(|w| w.components().count())
    };
    let mut inside = BTreeSet::new();
    for (what, said) in fields(&folders) {
        match what {
            'p' => at = said.parse().unwrap_or(0),
            'n' if innermost(Path::new(said)).is_some_and(|w| w == top) => {
                inside.insert(at);
            }
            _ => {}
        }
    }
    Ok(all.into_values().filter(|s| inside.contains(&s.pid)).collect())
}

/// The fields of `lsof -F`: a letter that says which, and its words.
fn fields(out: &str) -> impl Iterator<Item = (char, &str)> {
    out.lines().filter_map(|l| {
        let mut c = l.chars();
        Some((c.next()?, c.as_str()))
    })
}

fn lsof(args: &[&str]) -> Result<String, String> {
    let out = Command::new("lsof")
        .arg("-w")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("lsof, which says what runs there: {e}"))?;
    // It fails too where it found nothing, saying nothing.
    if !out.status.success() && !out.stderr.is_empty() {
        return Err(format!("lsof: {}", said(&out.stderr)));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Stops the `agreed` services in `top`, asking them to end. An error where
/// one is still there after `GONE`, or one nobody agreed to is.
pub fn stop(top: &Path, agreed: &[Service]) -> Result<(), String> {
    let now = services(top)?;
    // By what it is now: a pid may be another's since.
    let known = |s: &&Service| agreed.iter().any(|a| (a.pid, &a.name) == (s.pid, &s.name));
    if let Some(new) = now.iter().find(|s| !known(s)) {
        return Err(format!("{} started there meanwhile", new.words()));
    }
    for s in &now {
        let _ = kill(Pid::from_raw(s.pid), Signal::SIGTERM);
    }
    let by = Instant::now() + GONE;
    let mut left = now;
    while !left.is_empty() {
        if Instant::now() > by {
            return Err(format!("{} is still running", left[0].words()));
        }
        std::thread::sleep(Duration::from_millis(100));
        left = services(top)?;
    }
    Ok(())
}

impl Service {
    /// `node :3000`.
    pub fn words(&self) -> String {
        let ports: String = self.ports.iter().map(|p| format!(" :{p}")).collect();
        format!("{}{ports}", self.name)
    }
}

/// Takes the worktree at `top` away, and the branches merged with it, once
/// it is looked at again: never by force, so git has the last word.
pub fn remove(project: &Path, top: &Path, merged: &MergedBy) -> Result<(), String> {
    let ready = check(top, merged)?;
    unlock(project, top)?;
    let path = top.to_str().ok_or("its path is no text git can be given")?;
    act(project, &["worktree", "remove", "--", path])?;
    for (b, _) in &ready.merged {
        act(project, &["branch", "-D", "--", b])?;
    }
    Ok(())
}

/// Lets go of a lock Claude left on a worktree whose session has ended
/// (`claude session w-1 (pid 123 …)`), as its own sweep does later. Any
/// other lock is git's to refuse by.
fn unlock(project: &Path, top: &Path) -> Result<(), String> {
    let by = Instant::now() + GONE;
    while let Some(pid) = git::lock(top).as_deref().and_then(claudes) {
        if kill(Pid::from_raw(pid), None) == Err(nix::errno::Errno::ESRCH) {
            return act(project, &["worktree", "unlock", "--", top.to_str().unwrap_or_default()]);
        }
        if Instant::now() > by {
            return Err(format!("Claude still works in it (pid {pid})"));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

/// The process a lock of Claude's names.
fn claudes(reason: &str) -> Option<i32> {
    let (_, pid) = reason.strip_prefix("claude ")?.rsplit_once("(pid ")?;
    let pid = pid.split(|c: char| !c.is_ascii_digit()).next()?;
    pid.parse().ok().filter(|p| *p > 0)
}

/// `git` in the checkout at `dir`; where it refuses, what it said.
fn act(dir: &Path, args: &[&str]) -> Result<(), String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("git: {e}"))?;
    match out.status.success() {
        true => Ok(()),
        false => Err(said(&out.stderr)),
    }
}

/// The first line of what a command said went wrong.
fn said(err: &[u8]) -> String {
    let err = String::from_utf8_lossy(err);
    let line = err.lines().next().unwrap_or("it failed");
    line.strip_prefix("fatal: ").unwrap_or(line).to_string()
}

/// The worktree of its own that `dir` is in, as `lsof` and `/clean` name it.
pub fn worktree_of(dir: &Path) -> Option<PathBuf> {
    crate::docs::sweep::checkout_of(dir)
}

#[cfg(test)]
mod tests;
