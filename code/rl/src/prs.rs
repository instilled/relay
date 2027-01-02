//! Pull requests, as `gh` says: the open one of each branch checked out where
//! something is on the list, and how its build stands. A header wears its
//! folder's; a session in a linked worktree of its own wears its branch's. One
//! in the main checkout, which others may share, wears the one its harness
//! says it opened. With each comes the stack it is in (`stack`): the open ones
//! its base leads down to, and those that go to its branch. A worktree whose
//! branches are all merged is looked at (`clean::check`), and says so.
//!
//! Asked on a list refresh and answered from memory (`Asked`), so nothing runs
//! while no list is open: one call a project, for the branches due. A stack is
//! found from there a step a refresh, its branches asked about like the rest.

use crate::asked::Asked;
use crate::clean::{self, MergedBy, Ready};
use crate::git::{self, Checkouts};
use crate::sources::Row;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, SystemTime};
use tokio::process::Command;

mod stack;
pub use stack::Entry;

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
/// The most branches asked about in one call.
const MOST: usize = 25;
/// An answer older than this is not shown: `gh` has stopped saying.
const STALE: Duration = EVERY.saturating_mul(2);
/// How often a merged worktree is looked at again.
const LOOKED: Duration = Duration::from_secs(60);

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
    /// Whether the build of one below it in its stack failed.
    pub below_failed: bool,
    /// Whether the worktree it was made in is done with: `/clean` takes it.
    pub clean: bool,
}

impl Shown {
    /// One known by its number alone.
    pub fn number(number: u64) -> Self {
        Self {
            number,
            state: None,
            build: None,
            below_failed: false,
            clean: false,
        }
    }
}

/// An open pull request.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Open {
    url: String,
    title: String,
    /// The branch it goes to.
    base: String,
    /// Whether it comes from a fork, so is in no stack.
    fork: bool,
    shown: Shown,
    /// What failed, or how much still runs.
    note: Option<String>,
}

/// A merged pull request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Merged {
    pub number: u64,
    /// Its commits, the last hundred: what of a branch is merged, however
    /// GitHub merged it.
    pub commits: Vec<String>,
}

/// What GitHub says of a branch.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Said {
    open: Option<Open>,
    /// The branches whose open pull requests go to it.
    above: Vec<String>,
    /// Whether it is the repository's default one, which ends every stack.
    trunk: bool,
    /// The last few merged from it.
    merged: Vec<Merged>,
}

/// A branch of a project's.
type Branch = (PathBuf, String);

/// What `Prs::look` found.
#[derive(Default)]
pub struct Look {
    /// The pull request each row wears, by row key.
    pub worn: HashMap<String, Shown>,
    /// The branch each row works on, by row key.
    on: HashMap<String, Branch>,
    /// The branches main checkouts are on.
    main: HashSet<Branch>,
    stacks: HashMap<Branch, Vec<Entry>>,
    /// The worktrees done with, each with its project.
    pub clean: BTreeMap<PathBuf, PathBuf>,
}

impl Look {
    /// The stack the row `key`'s pull request is in, the lowest first, and
    /// its own place there. One alone is a stack of one.
    pub fn stack(&self, key: &str) -> Option<(&[Entry], usize)> {
        let on = self.on.get(key)?;
        let stack = self.stacks.get(on)?;
        Some((stack, stack.iter().position(|e| e.branch == on.1)?))
    }

    /// Whether the row `key` works on `branch`, in the project the row `of`
    /// is in.
    pub fn is_on(&self, key: &str, of: &str, branch: &str) -> bool {
        let project = |k| self.on.get(k).map(|(p, _)| p);
        self.on.get(key).is_some_and(|(_, b)| b == branch) && project(key) == project(of)
    }

    /// Whether `branch` is checked out in the main checkout of the project
    /// the row `of` is in.
    pub fn in_main(&self, of: &str, branch: &str) -> bool {
        self.on
            .get(of)
            .is_some_and(|(p, _)| self.main.contains(&(p.clone(), branch.into())))
    }
}

/// What is known of the open pull request of a folder's branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenAt {
    Number(u64),
    /// None is open, or nobody says.
    None,
    /// It is being asked, for the first time.
    Asking,
}

pub struct Prs {
    gh: PathBuf,
    /// Each branch's open pull request, and those on top of it.
    open: Asked<Branch, Said>,
    /// How each pull request a harness named stands, by its URL.
    named: Asked<String, State>,
    /// Each worktree with something merged, looked at: none where it is not
    /// done with.
    looked: Asked<PathBuf, Option<Ready>>,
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
            looked: Asked::default(),
        }
    }

    /// The pull requests of `checkouts`, set on each, and of `rows`, as `gh`
    /// last said; what is due is asked again.
    pub fn look(&self, rows: &[Row], checkouts: &mut Checkouts) -> Look {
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

        // Each project's branches, with those in their stacks, asked about
        // from one of its folders.
        let mut projects: BTreeMap<&Path, (&Path, BTreeSet<String>)> = BTreeMap::new();
        let mut stacks = HashMap::new();
        let linked = worktrees.values().flatten().map(|(top, b)| (top, b));
        for (dir, branch) in heads.iter().chain(linked) {
            let (project, name) = branch;
            let (_, names) = projects.entry(project).or_insert((dir, BTreeSet::new()));
            if !stacks.contains_key(branch) {
                let said = |b: &str| self.open.said(&(project.clone(), b.into()), STALE);
                let (stack, met) = stack::around(name, &said);
                names.extend(met);
                stacks.insert(branch.clone(), stack);
            }
        }
        // Every worktree of the projects, a session in it or not: whether it
        // is done with turns on all the branches worked on there.
        let mut tops: BTreeMap<PathBuf, (&Path, Vec<String>)> = BTreeMap::new();
        for (project, (dir, names)) in &mut projects {
            for top in git::worktrees(dir) {
                let on = git::worked_on(&top);
                names.extend(on.iter().cloned());
                tops.insert(std::fs::canonicalize(&top).unwrap_or(top), (*project, on));
            }
        }
        for (project, (dir, names)) in projects {
            self.ask_open(project, dir, names);
        }
        let mut ready = BTreeMap::new();
        for (top, (project, on)) in tops {
            let merged = self.merged(project, &on);
            if merged.is_empty() {
                continue;
            }
            self.ask_ready(&top, merged);
            let looked = self.looked.said(&top, STALE).flatten();
            ready.extend(
                looked
                    .filter(|r| !r.merged.is_empty())
                    .map(|r| (top, (project.to_path_buf(), r))),
            );
        }

        let shown = |b: &Branch| stacks.get(b)?.iter().find(|e| e.branch == b.1).map(|e| e.shown);
        let mut by_url: HashMap<String, &Branch> = HashMap::new();
        for (dir, c) in checkouts.iter_mut() {
            let Some(b) = heads.get(dir) else { continue };
            c.pr = shown(b);
            let open = self.open.said(b, STALE).and_then(|s| s.open);
            by_url.extend(open.map(|p| (p.url, b)));
            c.done = match c.worktrees {
                0 => 0,
                _ => ready.values().filter(|(p, _)| *p == b.0).count(),
            };
        }
        let mut look = Look {
            main: heads.values().cloned().collect(),
            ..Look::default()
        };
        for r in rows {
            let own = worktrees.get(r.cwd.as_path()).and_then(Option::as_ref).map(|(_, b)| b);
            let named = || by_url.get(&r.pr.as_ref()?.href).copied();
            let open = own.filter(|b| shown(b).is_some()).or_else(named);
            let worn = open.and_then(shown).or_else(|| {
                let named = r.pr.as_ref()?;
                Some(Shown {
                    state: self.state(&named.href),
                    ..Shown::number(named.number)
                })
            });
            // Nothing open, and its worktree done with: what it was for.
            let done = || {
                let (_, r) = ready.get(&clean::worktree_of(&r.cwd)?)?;
                Some(Shown {
                    state: Some(State::Merged),
                    clean: true,
                    ..Shown::number(r.merged.first()?.1)
                })
            };
            let worn = match open {
                Some(_) => worn,
                None => done().or(worn),
            };
            look.worn.extend(worn.map(|w| (r.key.clone(), w)));
            look.on.extend(open.or(own).map(|b| (r.key.clone(), b.clone())));
        }
        look.clean = ready.into_iter().map(|(top, (project, _))| (top, project)).collect();
        look.stacks = stacks;
        look
    }

    /// The merged pull requests of a project's `branches`, as last said;
    /// those with none left out.
    pub fn merged(&self, project: &Path, branches: &[String]) -> MergedBy {
        branches
            .iter()
            .filter_map(|b| {
                let said = self.open.said(&(project.to_path_buf(), b.clone()), STALE)?;
                (!said.merged.is_empty()).then(|| (b.clone(), said.merged))
            })
            .collect()
    }

    /// Looks at the worktree at `top`, when due, off the UI thread.
    fn ask_ready(&self, top: &Path, merged: MergedBy) {
        let key = top.to_path_buf();
        if self.looked.claim(&key, |_, ago| ago >= LOOKED) {
            let looked = self.looked.clone();
            tokio::task::spawn_blocking(move || {
                let ready = clean::check(&key, &merged).ok();
                looked.answer(&key, Some(ready));
            });
        }
    }

    /// Asks about a project's `branches` that are due, in one call from `dir`,
    /// a folder of its repository.
    fn ask_open(&self, project: &Path, dir: &Path, branches: BTreeSet<String>) {
        let due: Vec<Branch> = branches
            .into_iter()
            .map(|b| (project.to_path_buf(), b))
            .filter(|key| {
                self.open.claim(key, |said, ago| {
                    let build = said.and_then(|s| s.open.as_ref()?.shown.build);
                    is_due(ago, build == Some(Build::Running), git::pushed(dir, &key.1))
                })
            })
            .collect();
        if due.is_empty() {
            return;
        }
        let (gh, dir, open) = (self.gh.clone(), dir.to_path_buf(), self.open.clone());
        tokio::spawn(async move {
            // GitHub is asked about so many at once.
            for some in due.chunks(MOST) {
                let names: Vec<&str> = some.iter().map(|(_, b)| b.as_str()).collect();
                // What it printed counts even where it failed: a token that
                // may not read the checks still gets the pull requests.
                let mut said = match run(&gh, &question(&names), Some(&dir)).await {
                    Some(out) => read(&out.stdout, &names),
                    None => None,
                }
                .map(Vec::into_iter);
                for key in some {
                    open.answer(key, said.as_mut().and_then(Iterator::next));
                }
            }
        });
    }

    /// The open pull request of the branch checked out at `dir`, as `gh` last
    /// said; asked again when due. Needs a runtime.
    pub fn open_at(&self, dir: &Path) -> OpenAt {
        let found = git::project(dir).zip(git::checkout(dir).and_then(|c| c.branch));
        let Some((project, branch)) = found else {
            return OpenAt::None;
        };
        self.ask_open(&project, dir, BTreeSet::from([branch.clone()]));
        let key = (project, branch);
        match self.open.said(&key, STALE) {
            Some(s) => s.open.map_or(OpenAt::None, |o| OpenAt::Number(o.shown.number)),
            None if self.open.is_asking(&key) => OpenAt::Asking,
            None => OpenAt::None,
        }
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
        self.looked.idle().await;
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

/// `gh`'s arguments for what is open from and onto `branches`, in the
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
            " from{i}: pullRequests(headRefName: $b{i}, states: OPEN, first: 5, \
             orderBy: {{field: CREATED_AT, direction: DESC}}) {{ nodes {{ ...pr }} }} \
             onto{i}: pullRequests(baseRefName: $b{i}, states: OPEN, first: 20) \
             {{ nodes {{ headRefName isCrossRepository }} }} \
             was{i}: pullRequests(headRefName: $b{i}, states: MERGED, first: 3, \
             orderBy: {{field: UPDATED_AT, direction: DESC}}) {{ nodes {{ number \
             commits(last: 100) {{ nodes {{ commit {{ oid }} }} }} }} }}"
        );
        args.extend(["-f".into(), format!("b{i}={branch}")]);
    }
    args.extend([
        "-f".into(),
        format!(
            "query=query({vars}) {{ repository(owner: $owner, name: $name) \
             {{ defaultBranchRef {{ name }}{asks} }} }} \
             fragment pr on PullRequest {{ number url title isDraft isCrossRepository baseRefName \
             statusCheckRollup {{ state contexts(first: 100) {{ totalCount nodes {{ \
             ... on CheckRun {{ name status conclusion }} \
             ... on StatusContext {{ context state }} }} }} }} }}"
        ),
    ]);
    args
}

#[derive(Deserialize)]
struct Printed {
    data: Data,
}

#[derive(Deserialize)]
struct Data {
    repository: Repository,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Repository {
    default_branch_ref: Option<Named>,
    /// `from<i>`, `onto<i>` and `was<i>`.
    #[serde(flatten)]
    asked: HashMap<String, serde_json::Value>,
}

#[derive(Deserialize)]
struct Named {
    name: String,
}

#[derive(Deserialize)]
struct Nodes<T> {
    nodes: Vec<T>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Node {
    number: u64,
    url: String,
    title: String,
    is_draft: bool,
    is_cross_repository: bool,
    base_ref_name: String,
    status_check_rollup: Option<Rollup>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Above {
    head_ref_name: String,
    is_cross_repository: bool,
}

#[derive(Deserialize)]
struct Was {
    number: u64,
    commits: Nodes<OfPr>,
}

#[derive(Deserialize)]
struct OfPr {
    commit: Commit,
}

#[derive(Deserialize)]
struct Commit {
    oid: String,
}

#[derive(Deserialize)]
struct Rollup {
    state: String,
    contexts: Option<Checks>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Checks {
    total_count: usize,
    nodes: Vec<Option<Check>>,
}

/// A check run (`name`, `status`, `conclusion`) or a commit status
/// (`context`, `state`).
#[derive(Deserialize)]
struct Check {
    #[serde(alias = "context")]
    name: Option<String>,
    #[serde(alias = "state")]
    status: Option<String>,
    conclusion: Option<String>,
}

impl Checks {
    /// What failed, by name, or how many of them still run.
    fn note(&self, build: Build) -> Option<String> {
        let checks = || self.nodes.iter().flatten();
        let is = |word: &Option<String>, any: &[&str]| word.as_deref().is_some_and(|w| any.contains(&w));
        match build {
            Build::Passed => None,
            Build::Failed => {
                let failed: BTreeSet<&str> = checks()
                    .filter(|c| is(&c.conclusion, FAILED) || is(&c.status, FAILED))
                    .filter_map(|c| c.name.as_deref())
                    .collect();
                let more = match failed.len() {
                    0 | 1 => String::new(),
                    n => format!(" +{}", n - 1),
                };
                Some(format!("{} failed{more}", failed.first()?))
            }
            Build::Running => {
                let done = checks().filter(|c| is(&c.status, &["COMPLETED", "SUCCESS"])).count();
                Some(format!(
                    "{} of {} checks running",
                    self.total_count.checked_sub(done)?,
                    self.total_count
                ))
            }
        }
    }
}

/// GitHub's words for a check that did not pass: `CheckConclusionState`'s
/// and `StatusState`'s.
const FAILED: &[&str] = &[
    "FAILURE",
    "ERROR",
    "TIMED_OUT",
    "CANCELLED",
    "ACTION_REQUIRED",
    "STARTUP_FAILURE",
];

/// What `gh` printed for the `question` of `branches`, in their order;
/// `None` where that is no answer.
fn read(out: &[u8], branches: &[&str]) -> Option<Vec<Said>> {
    let mut repo = serde_json::from_slice::<Printed>(out).ok()?.data.repository;
    let trunk = repo.default_branch_ref.map(|t| t.name);
    branches
        .iter()
        .enumerate()
        .map(|(i, branch)| {
            let from: Nodes<Node> = serde_json::from_value(repo.asked.remove(&format!("from{i}"))?).ok()?;
            let onto: Nodes<Above> = serde_json::from_value(repo.asked.remove(&format!("onto{i}"))?).ok()?;
            let was: Nodes<Was> = serde_json::from_value(repo.asked.remove(&format!("was{i}"))?).ok()?;
            Some(Said {
                open: pick(from.nodes, branch),
                above: onto
                    .nodes
                    .into_iter()
                    .filter(|n| !n.is_cross_repository)
                    .map(|n| n.head_ref_name)
                    .collect(),
                trunk: trunk.as_deref() == Some(*branch),
                merged: was
                    .nodes
                    .into_iter()
                    .map(|w| Merged {
                        number: w.number,
                        commits: w.commits.nodes.into_iter().map(|c| c.commit.oid).collect(),
                    })
                    .collect(),
            })
        })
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
    let checks = n.status_check_rollup;
    let build = checks.as_ref().and_then(|r| build(&r.state));
    Some(Open {
        shown: Shown {
            state: Some(if n.is_draft { State::Draft } else { State::Open }),
            build,
            ..Shown::number(n.number)
        },
        note: build.and_then(|b| checks?.contexts?.note(b)),
        url: n.url,
        title: n.title,
        base: n.base_ref_name,
        fork: n.is_cross_repository,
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
