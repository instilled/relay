//! The markdown changed or new in each session's own checkout, as
//! `git status` says: what `docs::read` takes to be the files its sessions
//! wrote, to read (`▤ README.md · read me`), beside what their hooks told.
//!
//! Only a linked worktree is asked (`git::own_checkout`): a session in the
//! project's main checkout shares it with the others there, and with you, so
//! what changes in it is no one session's to tell of.
//!
//! Asked off the list's thread, one sweep at a time (`tui::Sweeper`), once
//! per checkout however many sessions are in it: one with a session working,
//! starting, waiting on you or active lately at most every `ACTIVE_EVERY`,
//! the rest every `IDLE_EVERY`, and one at once where the reader closed on a
//! file in it (`refresh`). `--no-optional-locks`: never `index.lock`, which
//! the agents' own git may want meanwhile. Each checkout asked has its
//! branch's files (`branch`) brought up to date too, diffed again only where
//! its HEAD moved.
//!
//! What each checkout said is kept for the picker too (`Sweeps::seen`): what
//! `git status` marks changed or new there and its branch's files, so a
//! picker over another worktree of the project asks git nothing of one swept
//! lately (`FRESH`).

use crate::trace;
use jiff::Timestamp;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How often a checkout with an active session is asked, at most.
pub const ACTIVE_EVERY: Duration = Duration::from_secs(10);
/// How often one with only sessions at rest is asked.
pub const IDLE_EVERY: Duration = Duration::from_secs(60);

/// How old a checkout's answer may be for the picker to take it as it is:
/// past the slowest cadence, so a sweep that is merely due still counts.
pub const FRESH: Duration = Duration::from_secs(IDLE_EVERY.as_secs() + ACTIVE_EVERY.as_secs());

/// What git is asked, after `-C <checkout>`.
pub const STATUS_ARGS: [&str; 8] = [
    "--no-optional-locks",
    "status",
    "--porcelain",
    "-z",
    "--untracked-files=all",
    "--",
    ":(icase)*.md",
    ":(icase)*.markdown",
];

/// The markdown files changed or new in a checkout, each with when it last
/// changed: absolute, as the reader and `read.json` name them.
pub type Changed = Vec<(PathBuf, Timestamp)>;

/// Whether a checkout is asked now: where the reader just closed on a file
/// in it, where it never was, or once its time is up.
pub fn due(last: Option<Instant>, now: Instant, active: bool, refresh: bool) -> bool {
    let every = if active { ACTIVE_EVERY } else { IDLE_EVERY };
    refresh || last.is_none_or(|at| now.saturating_duration_since(at) >= every)
}

/// The checkout a folder is a session's own in, as the sweeps key it.
pub fn checkout_of(dir: &Path) -> Option<PathBuf> {
    let top = crate::git::own_checkout(dir)?;
    Some(std::fs::canonicalize(&top).unwrap_or(top))
}

/// The command that asks git of the checkout at `root`.
pub fn status_cmd(root: &Path) -> Command {
    let mut c = Command::new("git");
    c.arg("-C").arg(root).args(STATUS_ARGS);
    c.stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    c
}

/// What git says changed or is new in the checkout at `root`, markdown
/// only; none where git could not say.
pub fn ask(root: &Path) -> Option<Changed> {
    Some(changed_of(root, &status(root)?))
}

/// What `git status` (`STATUS_ARGS`) says of the checkout at `root`; none
/// where git could not say.
fn status(root: &Path) -> Option<Vec<u8>> {
    let out = status_cmd(root).output().ok().filter(|o| o.status.success())?;
    Some(out.stdout)
}

/// The markdown changed or new in the checkout at `root`, from what `git
/// status` said of it.
fn changed_of(root: &Path, status: &[u8]) -> Changed {
    super::parse_status(status)
        .into_iter()
        .map(|p| root.join(p))
        .filter(|p| crate::store::wrote::is_markdown(p))
        .filter_map(|p| crate::store::wrote::changed(&p).map(|at| (p, at)))
        .collect()
}

/// What the picker takes of a checkout (`tui::reader::pick`): the markdown
/// `git status` marks changed or new, by its path under the checkout's
/// root, and what its branch added or changed (`branch`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Seen {
    pub marks: Vec<(String, super::Mark)>,
    pub branch: Vec<String>,
}

/// The checkout at `root` asked now, as a sweep asks it: `git status`
/// (nothing marked where git could not say) and its branch's files.
pub fn look(root: &Path) -> Seen {
    Seen {
        marks: status(root).map(|s| super::status_marks(&s)).unwrap_or_default(),
        branch: super::branch::BRANCHES.files(root).0,
    }
}

#[derive(Debug, Default)]
struct Kept {
    /// Each checkout's, as last asked, and when; and what the picker takes
    /// of it, where git could say.
    by_root: HashMap<PathBuf, (Instant, Changed, Option<Seen>)>,
    /// Checkouts to ask at the next sweep, whatever their time.
    refresh: HashSet<PathBuf>,
}

/// The checkouts' answers, shared between the list and its sweeps.
#[derive(Debug, Clone, Default)]
pub struct Sweeps(Arc<Mutex<Kept>>);

impl Sweeps {
    fn kept(&self) -> std::sync::MutexGuard<'_, Kept> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// What each checkout last said.
    pub fn changed(&self) -> HashMap<PathBuf, Changed> {
        self.kept()
            .by_root
            .iter()
            .map(|(r, (_, c, _))| (r.clone(), c.clone()))
            .collect()
    }

    /// What the checkout at `root` said, where it was asked within
    /// `within` and git could say.
    pub fn seen(&self, root: &Path, within: Duration) -> Option<Seen> {
        let kept = self.kept();
        let (at, _, seen) = kept.by_root.get(root)?;
        (at.elapsed() < within).then(|| seen.clone()).flatten()
    }

    /// The checkout `root` asked at the next sweep, whatever its time.
    pub fn refresh(&self, root: PathBuf) {
        self.kept().refresh.insert(root);
    }

    /// The checkouts due now of `roots` (each with whether a session in it
    /// is active).
    pub fn due(&self, roots: &HashMap<PathBuf, bool>, now: Instant) -> Vec<PathBuf> {
        let kept = self.kept();
        let mut due: Vec<PathBuf> = roots
            .iter()
            .filter(|(root, active)| {
                due(
                    kept.by_root.get(*root).map(|(at, _, _)| *at),
                    now,
                    **active,
                    kept.refresh.contains(*root),
                )
            })
            .map(|(r, _)| r.clone())
            .collect();
        due.sort();
        due
    }

    /// One sweep over the sessions' folders (each with whether its session
    /// is active): the checkouts due asked, once each. Whether any said
    /// something new.
    pub fn sweep(&self, sessions: &[(PathBuf, bool)]) -> bool {
        let at = Instant::now();
        let mut roots: HashMap<PathBuf, bool> = HashMap::new();
        let mut seen: HashMap<&Path, Option<PathBuf>> = HashMap::new();
        for (cwd, active) in sessions {
            let root = seen.entry(cwd.as_path()).or_insert_with(|| checkout_of(cwd));
            if let Some(root) = root {
                *roots.entry(root.clone()).or_default() |= *active;
            }
        }
        let due = self.due(&roots, at);
        let said: Vec<(PathBuf, Option<Vec<u8>>)> = due.iter().map(|r| (r.clone(), status(r))).collect();
        // The picker's branch files kept fresh meanwhile: a diff only where
        // a checkout's HEAD (or its default branch) moved.
        let mut diffs = 0;
        let branch: Vec<Vec<String>> = due
            .iter()
            .map(|r| {
                let (files, ran) = super::branch::BRANCHES.files(r);
                diffs += usize::from(ran);
                files
            })
            .collect();
        let mut new = false;
        {
            let mut kept = self.kept();
            // A checkout no session works in any more is let go of.
            kept.by_root.retain(|r, _| roots.contains_key(r));
            for ((root, out), branch) in said.into_iter().zip(branch) {
                kept.refresh.remove(&root);
                let changed = out.as_deref().map(|o| changed_of(&root, o)).unwrap_or_default();
                let seen = out.map(|o| Seen {
                    marks: super::status_marks(&o),
                    branch,
                });
                let was = kept.by_root.insert(root, (Instant::now(), changed.clone(), seen));
                new |= was.is_none_or(|(_, w, _)| w != changed);
            }
        }
        if trace::on() {
            let ms = at.elapsed().as_secs_f64() * 1000.0;
            trace::note(format_args!(
                "sweep asked {} of {} checkouts, {diffs} branch diffs, in {ms:.1} ms",
                due.len(),
                roots.len()
            ));
        }
        new
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_checkouts_every_10s_idle_ones_every_60s_and_a_refresh_at_once() {
        let t0 = Instant::now();
        let s = |n: u64| t0 + Duration::from_secs(n);
        assert!(due(None, t0, false, false), "never asked");
        assert!(!due(Some(t0), s(9), true, false));
        assert!(due(Some(t0), s(10), true, false));
        assert!(!due(Some(t0), s(59), false, false));
        assert!(due(Some(t0), s(60), false, false));
        assert!(due(Some(t0), s(1), false, true), "the reader closed on a file in it");
        assert!(!due(Some(s(5)), t0, true, false), "a clock behind is no time up");
    }

    #[test]
    fn git_is_asked_without_optional_locks_for_markdown_changed_and_new() {
        let c = status_cmd(Path::new("/w/app"));
        assert_eq!(c.get_program(), "git");
        let args: Vec<_> = c.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(
            args,
            [
                "-C",
                "/w/app",
                "--no-optional-locks",
                "status",
                "--porcelain",
                "-z",
                "--untracked-files=all",
                "--",
                ":(icase)*.md",
                ":(icase)*.markdown"
            ]
        );
    }

    #[test]
    fn markdown_is_found_whatever_the_case_of_its_extension() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let st = Command::new("git")
            .arg("-C")
            .arg(&root)
            .args(["init", "-q"])
            .status()
            .unwrap();
        assert!(st.success());
        for f in ["a.md", "B.MD", "docs/c.Markdown", "main.rs"] {
            let p = root.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, "x").unwrap();
        }
        let mut got: Vec<_> = ask(&root).unwrap().into_iter().map(|(p, _)| p).collect();
        got.sort();
        assert_eq!(
            got,
            [root.join("B.MD"), root.join("a.md"), root.join("docs/c.Markdown")]
        );
    }
}
