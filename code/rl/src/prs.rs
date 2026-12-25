//! Pull requests, as `gh` says: the open one of each branch checked out where
//! something is on the list, and how its build stands. A header wears its
//! folder's; a session in a linked worktree of its own wears its branch's. One
//! in the main checkout, which others may share, wears the one its harness
//! says it opened.
//!
//! Asked on a list refresh and answered from memory (`Asked`), so nothing runs
//! while no list is open: one call a project, for the branches due.

use crate::asked::Asked;
use crate::git::{self, Checkouts};
use crate::sources::Row;
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, SystemTime};
use tokio::process::Command;

/// What turns this on in `config.json`'s `badges`.
pub const BADGE: &str = "gh-pr";
/// How long `gh` may take before it counts as saying nothing.
const WAIT: Duration = Duration::from_secs(10);
/// How long an answer stands before it is asked again.
const EVERY: Duration = Duration::from_secs(5 * 60);
/// The same, while a build runs or a push from here is `FRESH`.
const SOON: Duration = Duration::from_secs(30);
/// How long after a push its pull request and build may still be appearing.
const FRESH: Duration = Duration::from_secs(3 * 60);
/// An answer older than this is not shown: `gh` has stopped saying.
const STALE: Duration = EVERY.saturating_mul(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Open,
    Draft,
    Merged,
    Closed,
}

/// How the checks on a pull request's last commit stand together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Build {
    Running,
    Passed,
    Failed,
}

/// A pull request as the list shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shown {
    pub number: u64,
    /// None where nothing says.
    pub state: Option<State>,
    /// None where it has no checks, or nothing says.
    pub build: Option<Build>,
}

impl Shown {
    /// One known by its number alone.
    pub fn number(number: u64) -> Self {
        Self {
            number,
            state: None,
            build: None,
        }
    }
}

/// An open pull request, and where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Open {
    url: String,
    shown: Shown,
}

/// A branch of a project's.
type Branch = (PathBuf, String);

pub struct Prs {
    gh: PathBuf,
    /// Each branch's open pull request; `None` where it has none.
    open: Asked<Branch, Option<Open>>,
    /// How each pull request a harness named stands, by its URL.
    named: Asked<String, State>,
}

impl Default for Prs {
    fn default() -> Self {
        Self::by("gh".into())
    }
}

impl Prs {
    /// Asking this `gh`.
    pub fn by(gh: PathBuf) -> Self {
        Self {
            gh,
            open: Asked::default(),
            named: Asked::default(),
        }
    }

    /// The pull requests of `checkouts`, set on each, and of `rows`, by row
    /// key, as `gh` last said; what is due is asked again.
    pub fn look(&self, rows: &[Row], checkouts: &mut Checkouts) -> HashMap<String, Shown> {
        // The branch each folder is on, a folder once: the project's own, and
        // the linked worktrees sessions are in.
        let heads: HashMap<PathBuf, Branch> = checkouts
            .iter()
            .filter_map(|(dir, c)| Some((dir.clone(), (git::project(dir)?, c.branch.clone()?))))
            .collect();
        let mut worktrees: HashMap<&Path, Option<(PathBuf, Branch)>> = HashMap::new();
        for r in rows {
            worktrees.entry(&r.cwd).or_insert_with(|| {
                let top = git::own_checkout(&r.cwd)?;
                let branch = git::checkout(&top)?.branch?;
                Some((top, (r.repo.clone()?, branch)))
            });
        }

        let mut projects: BTreeMap<&Path, BTreeMap<&str, &Path>> = BTreeMap::new();
        let linked = worktrees.values().flatten().map(|(top, b)| (top, b));
        for (dir, (project, branch)) in heads.iter().chain(linked) {
            projects.entry(project).or_default().insert(branch, dir);
        }
        for (project, branches) in &projects {
            self.ask_open(project, branches);
        }

        let open = |b: &Branch| self.open.said(b, STALE).flatten();
        let mut by_url: HashMap<String, Shown> = HashMap::new();
        for (dir, c) in checkouts.iter_mut() {
            let pr = heads.get(dir).and_then(open);
            c.pr = pr.as_ref().map(|p| p.shown);
            by_url.extend(pr.map(|p| (p.url, p.shown)));
        }
        rows.iter()
            .filter_map(|r| {
                let own = worktrees.get(r.cwd.as_path()).and_then(Option::as_ref);
                let shown = own.and_then(|(_, b)| open(b)).map(|p| p.shown).or_else(|| {
                    let named = r.pr.as_ref()?;
                    Some(by_url.get(&named.href).copied().unwrap_or_else(|| Shown {
                        state: self.state(&named.href),
                        ..Shown::number(named.number)
                    }))
                })?;
                Some((r.key.clone(), shown))
            })
            .collect()
    }

    /// Asks for the open pull requests of a project's `branches` that are due,
    /// each with a folder it is checked out in, in one call.
    fn ask_open(&self, project: &Path, branches: &BTreeMap<&str, &Path>) {
        let due: Vec<Branch> = branches
            .iter()
            .filter_map(|(branch, dir)| {
                let key = (project.to_path_buf(), branch.to_string());
                let pushed = || git::pushed(dir, branch);
                self.open
                    .claim(&key, |said, ago| {
                        let running = said
                            .and_then(Option::as_ref)
                            .is_some_and(|p| p.shown.build == Some(Build::Running));
                        is_due(ago, running, pushed())
                    })
                    .then_some(key)
            })
            .collect();
        let Some(dir) = due.first().and_then(|(_, b)| branches.get(b.as_str())) else {
            return;
        };
        let (gh, dir, open) = (self.gh.clone(), dir.to_path_buf(), self.open.clone());
        tokio::spawn(async move {
            let names: Vec<&str> = due.iter().map(|(_, b)| b.as_str()).collect();
            let args = question(&names);
            // What it printed counts even where it failed: a token that may
            // not read the checks still gets the pull requests.
            let mut said = match run(&gh, &args, Some(&dir)).await {
                Some(out) => read_open(&out.stdout, &names),
                None => None,
            };
            for (i, key) in due.iter().enumerate() {
                open.answer(key, said.as_mut().map(|s| s[i].take()));
            }
        });
    }

    /// How the pull request at `href` stands, asked again when due.
    fn state(&self, href: &str) -> Option<State> {
        let key = href.to_string();
        if self.named.claim(&key, |_, ago| ago >= EVERY) {
            let (gh, named, key) = (self.gh.clone(), self.named.clone(), key.clone());
            tokio::spawn(async move {
                let args = ["pr", "view", &key, "--json", "state", "--jq", ".state"].map(String::from);
                let out = run(&gh, &args, None).await.filter(|o| o.status.success());
                named.answer(&key, out.and_then(|o| state(String::from_utf8_lossy(&o.stdout).trim())));
            });
        }
        self.named.said(&key, STALE)
    }

    /// Waits until nothing is being asked.
    #[cfg(test)]
    pub async fn idle(&self) {
        self.open.idle().await;
        self.named.idle().await;
    }
}

/// Whether a branch asked about `ago` is due again: every `EVERY`; every
/// `SOON` while its build runs or it was just pushed; at once where it was
/// `pushed` since.
fn is_due(ago: Duration, running: bool, pushed: Option<SystemTime>) -> bool {
    let pushed = pushed.and_then(|t| t.elapsed().ok());
    let soon = running || pushed.is_some_and(|p| p < FRESH);
    ago >= if soon { SOON } else { EVERY } || pushed.is_some_and(|p| p < ago)
}

/// `gh`'s arguments for the open pull requests of `branches`, in the
/// repository of the folder it runs in. The names go as variables, never in
/// the query's text.
fn question(branches: &[&str]) -> Vec<String> {
    let mut vars = String::from("$owner: String!, $name: String!");
    let mut asks = String::new();
    let mut args: Vec<String> = ["api", "graphql", "-F", "owner={owner}", "-F", "name={repo}"]
        .map(String::from)
        .to_vec();
    for (i, branch) in branches.iter().enumerate() {
        let _ = write!(vars, ", $b{i}: String!");
        let _ = write!(
            asks,
            " b{i}: pullRequests(headRefName: $b{i}, states: OPEN, first: 10, \
             orderBy: {{field: CREATED_AT, direction: DESC}}) {{ nodes {{ ...pr }} }}"
        );
        args.extend(["-f".into(), format!("b{i}={branch}")]);
    }
    args.extend([
        "-f".into(),
        format!(
            "query=query({vars}) {{ repository(owner: $owner, name: $name) {{{asks} }} }} \
             fragment pr on PullRequest {{ number url isDraft isCrossRepository baseRefName \
             statusCheckRollup {{ state }} }}"
        ),
    ]);
    args
}

#[derive(Deserialize)]
struct Said {
    data: Data,
}

#[derive(Deserialize)]
struct Data {
    repository: HashMap<String, Nodes>,
}

#[derive(Deserialize)]
struct Nodes {
    nodes: Vec<Node>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Node {
    number: u64,
    url: String,
    is_draft: bool,
    is_cross_repository: bool,
    base_ref_name: String,
    status_check_rollup: Option<Rollup>,
}

#[derive(Deserialize)]
struct Rollup {
    state: String,
}

/// The open pull request of each of `branches`, in their order, in what `gh`
/// printed for their `question`; `None` where that is no answer.
fn read_open(out: &[u8], branches: &[&str]) -> Option<Vec<Option<Open>>> {
    let mut said: Said = serde_json::from_slice(out).ok()?;
    branches
        .iter()
        .enumerate()
        .map(|(i, branch)| Some(pick(said.data.repository.remove(&format!("b{i}"))?.nodes, branch)))
        .collect()
}

/// The branch's own among those whose head has its name: one of this
/// repository's, else a fork's, unless it goes to that very name (a fork's
/// `main` is not this `main`).
fn pick(nodes: Vec<Node>, branch: &str) -> Option<Open> {
    let (forks, own): (Vec<Node>, Vec<Node>) = nodes.into_iter().partition(|n| n.is_cross_repository);
    let n = own
        .into_iter()
        .next()
        .or_else(|| forks.into_iter().find(|n| n.base_ref_name != branch))?;
    Some(Open {
        shown: Shown {
            number: n.number,
            state: Some(if n.is_draft { State::Draft } else { State::Open }),
            build: n.status_check_rollup.and_then(|r| build(&r.state)),
        },
        url: n.url,
    })
}

/// GitHub's `StatusState`.
fn build(word: &str) -> Option<Build> {
    match word {
        "SUCCESS" => Some(Build::Passed),
        "FAILURE" | "ERROR" => Some(Build::Failed),
        "PENDING" | "EXPECTED" => Some(Build::Running),
        _ => None,
    }
}

/// GitHub's `PullRequestState`.
fn state(word: &str) -> Option<State> {
    match word {
        "OPEN" => Some(State::Open),
        "MERGED" => Some(State::Merged),
        "CLOSED" => Some(State::Closed),
        _ => None,
    }
}

/// What `gh` said within `WAIT`; nothing where it is not here.
async fn run(gh: &Path, args: &[String], dir: Option<&Path>) -> Option<std::process::Output> {
    let mut cmd = Command::new(gh);
    cmd.args(args).stdin(Stdio::null()).kill_on_drop(true);
    if let Some(d) = dir {
        cmd.current_dir(d);
    }
    tokio::time::timeout(WAIT, cmd.output()).await.ok()?.ok()
}

#[cfg(test)]
mod tests;
