//! The markdown files each session on the list wrote, and how its plan
//! stands with you: what a row's tag says (`▤ plan · read me`).
//!
//! What a session wrote comes from its hooks where its harness's tell of the
//! files its tools write (Claude's `PostToolUse`; `store::wrote`), and from
//! the files it asked you to read (`rl mcp`'s `show`). For one whose
//! harness's do not (Codex, a held Gemini), `git status` in its checkout
//! says: a markdown file changed or new there since the session started is
//! taken to be its own, asked only of sessions working or active lately and
//! kept a few seconds (`STATUS_FOR`). Two such sessions in one checkout
//! cannot be told apart: a file goes to the one active last, which may be
//! the wrong one.
//!
//! A file is a plan when its path under its checkout's root matches one of
//! `reader.plans` (`PLANS` where you set none), or when its session asked
//! you to read it. A plan wants you, as a session waiting on you does, until
//! you have opened it in the reader as it stands, and again once it changed
//! after you sent notes on it.

use crate::sources::Row;
use crate::store::notes::{self, Note, State};
use crate::store::wrote::{self, Reads, Wrote};
use jiff::{SignedDuration, Timestamp};
use regex::Regex;
use rl_core::Home;
use rl_core::state::{RunKind, RunState};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// What makes a file a plan where `reader.plans` says nothing: superpowers'
/// specs and plans, a `PLAN.md` anywhere, and any `*.plan.md`.
pub const PLANS: [&str; 3] = [
    r"^docs/superpowers/(specs|plans)/.*\.md$",
    r"(^|/)PLAN\.md$",
    r"\.plan\.md$",
];

/// How long a checkout's `git status` is kept before it is asked again.
const STATUS_FOR: Duration = Duration::from_secs(5);
/// A session at rest this long is not asked of: what changes now is not its.
const RECENT: SignedDuration = SignedDuration::from_mins(15);
/// How many of a plan's first lines a peek shows.
const HEAD: usize = 40;

/// The regexes that make a file a plan, and the ones that are none.
#[derive(Debug, Clone)]
pub struct Plans {
    res: Vec<Regex>,
    /// What did not compile, and why: said in the footer and by `rl doctor`.
    pub bad: Vec<String>,
}

impl Default for Plans {
    fn default() -> Self {
        Plans::new(None)
    }
}

impl Plans {
    /// `given` (`reader.plans`), or `PLANS` where none is given.
    pub fn new(given: Option<&[String]>) -> Plans {
        let given: Vec<String> = match given {
            Some(g) => g.to_vec(),
            None => PLANS.iter().map(|s| s.to_string()).collect(),
        };
        let mut res = Vec::new();
        let mut bad = Vec::new();
        for g in given {
            match Regex::new(&g) {
                Ok(r) => res.push(r),
                Err(e) => bad.push(format!(
                    "reader.plans {g:?} is not a regex ({}), skipped",
                    e.to_string().lines().last().unwrap_or("").trim()
                )),
            }
        }
        Plans { res, bad }
    }

    /// Whether the file at `rel` (under its checkout's root) is a plan.
    pub fn is_plan(&self, rel: &str) -> bool {
        self.res.iter().any(|r| r.is_match(rel))
    }

    /// What the footer says of the ones that are no regex.
    pub fn notice(&self) -> Option<String> {
        let first = self.bad.first()?;
        Some(match self.bad.len() {
            1 => format!("config: {first}"),
            n => format!("config: {first} (and {} more)", n - 1),
        })
    }
}

/// How a plan stands with you.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanState {
    /// Not opened in the reader since it last changed: it wants you.
    ReadMe,
    /// Notes on it not sent yet.
    Unsent(usize),
    /// Notes sent, not all resolved.
    Sent,
    /// Changed after notes were sent, and not opened since: it wants you.
    Updated,
    /// Read, with nothing waiting on it.
    Quiet,
}

/// How a plan that last `changed` then stands, read as it stood at `read`,
/// with `notes` on it.
pub fn plan_state(changed: Option<Timestamp>, read: Option<Timestamp>, notes: &[Note]) -> PlanState {
    let read_now = matches!((changed, read), (Some(c), Some(r)) if r >= c);
    let drafts = notes.iter().filter(|n| n.state == State::Draft).count();
    if drafts > 0 {
        return PlanState::Unsent(drafts);
    }
    let last_sent = notes
        .iter()
        .filter(|n| n.state != State::Draft)
        .filter_map(|n| n.sent_at)
        .max();
    if let (Some(sent), Some(c)) = (last_sent, changed)
        && c > sent
        && !read_now
    {
        return PlanState::Updated;
    }
    if notes.iter().any(|n| n.state == State::Sent) {
        return PlanState::Sent;
    }
    if notes.is_empty() && !read_now {
        return PlanState::ReadMe;
    }
    PlanState::Quiet
}

/// What a row's tag says: its newest plan and how it stands, else its
/// newest other markdown file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tag {
    Plan(PlanState),
    Other(String),
}

impl Tag {
    pub fn words(&self) -> String {
        match self {
            Tag::Plan(PlanState::ReadMe) => "▤ plan · read me".into(),
            Tag::Plan(PlanState::Unsent(1)) => "▤ plan · 1 note unsent".into(),
            Tag::Plan(PlanState::Unsent(n)) => format!("▤ plan · {n} notes unsent"),
            Tag::Plan(PlanState::Sent) => "▤ plan · ✓ sent".into(),
            Tag::Plan(PlanState::Updated) => "▤ plan · updated".into(),
            Tag::Plan(PlanState::Quiet) => "▤ plan".into(),
            Tag::Other(name) => format!("▤ {name}"),
        }
    }

    /// Whether it wants you, as a session waiting on you does.
    pub fn wants(&self) -> bool {
        matches!(self, Tag::Plan(PlanState::ReadMe | PlanState::Updated))
    }
}

/// A file a session wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocFile {
    /// Absolute, as on disk.
    pub path: PathBuf,
    pub plan: bool,
    pub at: Timestamp,
}

/// The files a row's session wrote, and what its tag says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Docs {
    /// Plans first, each newest first.
    pub files: Vec<DocFile>,
    pub tag: Tag,
    /// What the tag (and `read`) opens: the newest plan, else the newest file.
    pub open: PathBuf,
    /// The plan's first lines, while it wants you: what a peek shows.
    pub head: Vec<String>,
}

impl Docs {
    pub fn wants(&self) -> bool {
        self.tag.wants()
    }

    /// The newest plan, if it wrote one.
    pub fn plan(&self) -> Option<&Path> {
        self.files.iter().find(|f| f.plan).map(|f| f.path.as_path())
    }
}

/// Whether a row's harness tells of the files its tools write.
fn hooks_tell(harness: &str) -> bool {
    crate::rows::registry()
        .user_hooks(harness)
        .is_some_and(|h| h.tells_writes())
}

/// Where a row's files are kept: a held session's in its folder, another's
/// by its harness and conversation.
pub fn file_of(home: &Home, r: &Row) -> Option<PathBuf> {
    match r.source {
        crate::sources::Source::Held => Some(wrote::held_path(home, &r.name)),
        _ => wrote::path(home, &r.harness, &r.session.session_id),
    }
}

/// Whether `git status` is asked for a row: an agent whose hooks tell
/// nothing of what it writes, working or active within `RECENT`.
fn asks_git(r: &Row, now: Timestamp) -> bool {
    r.kind == RunKind::Agent
        && !hooks_tell(&r.harness)
        && (matches!(r.state, RunState::Working | RunState::Starting | RunState::NeedsInput)
            || r.state_at.is_some_and(|at| now.duration_since(at) < RECENT))
}

/// A row that may have written what `git status` shows changed in its
/// checkout: its key, its checkout's root, when it started and when it was
/// last active.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub key: String,
    pub root: PathBuf,
    pub started: Option<Timestamp>,
    pub active: Option<Timestamp>,
}

/// Which candidate each changed file is taken to be written by: in its
/// checkout, the one active last of those that had started before the file
/// last changed. Two sessions in one checkout cannot be told apart, so the
/// one active last has it.
pub fn attribute(
    cands: &[Candidate],
    changed: &HashMap<PathBuf, Vec<(PathBuf, Timestamp)>>,
) -> HashMap<String, Vec<Wrote>> {
    let mut out: HashMap<String, Vec<Wrote>> = HashMap::new();
    for (root, files) in changed {
        for (path, at) in files {
            let who = cands
                .iter()
                .filter(|c| &c.root == root && c.started.is_none_or(|s| s <= *at))
                .max_by_key(|c| c.active);
            if let Some(c) = who {
                out.entry(c.key.clone()).or_default().push(Wrote {
                    path: path.clone(),
                    at: *at,
                    shown: false,
                    note: None,
                });
            }
        }
    }
    out
}

/// What `git status --porcelain -z` names as changed or new: paths under
/// the checkout's root.
pub fn parse_status(out: &[u8]) -> Vec<String> {
    let mut paths = Vec::new();
    let mut parts = out.split(|b| *b == 0);
    while let Some(entry) = parts.next() {
        if entry.len() < 4 {
            continue;
        }
        let code = &entry[..2];
        // A rename names where it came from next.
        if code.contains(&b'R') || code.contains(&b'C') {
            parts.next();
        }
        if code.contains(&b'D') {
            continue;
        }
        paths.push(String::from_utf8_lossy(&entry[3..]).into_owned());
    }
    paths
}

type Status = Vec<(PathBuf, Timestamp)>;

/// The markdown files changed or new in the checkout at `root`, and when
/// each last changed: asked of git at most every `STATUS_FOR`.
fn changed_in(root: &Path) -> Status {
    static KEPT: Mutex<Option<HashMap<PathBuf, (Instant, Status)>>> = Mutex::new(None);
    if let Ok(kept) = KEPT.lock()
        && let Some((at, s)) = kept.as_ref().and_then(|k| k.get(root))
        && at.elapsed() < STATUS_FOR
    {
        return s.clone();
    }
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args([
            "status",
            "--porcelain",
            "-z",
            "--untracked-files=all",
            "--",
            "*.md",
            "*.markdown",
        ])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output();
    let status: Status = match out {
        Ok(o) if o.status.success() => parse_status(&o.stdout)
            .into_iter()
            .map(|p| root.join(p))
            .filter(|p| wrote::is_markdown(p))
            .filter_map(|p| wrote::changed(&p).map(|at| (p, at)))
            .collect(),
        _ => Vec::new(),
    };
    if let Ok(mut kept) = KEPT.lock() {
        kept.get_or_insert_with(HashMap::new)
            .insert(root.to_path_buf(), (Instant::now(), status.clone()));
    }
    status
}

/// Each row's files and tag, read from `home` (and git, for the rows whose
/// hooks tell nothing), set on the rows. The list's read does this, off the
/// list's thread.
pub fn read(home: &Home, rows: &mut [Row], plans: &Plans) {
    let now = Timestamp::now();
    let mut tops: HashMap<PathBuf, Option<PathBuf>> = HashMap::new();
    let mut top = |dir: &Path| {
        tops.entry(dir.to_path_buf())
            .or_insert_with(|| crate::git::toplevel(dir))
            .clone()
    };
    // Who may have written what git shows changed.
    let cands: Vec<Candidate> = rows
        .iter()
        .filter(|r| asks_git(r, now))
        .filter_map(|r| {
            Some(Candidate {
                key: r.key.clone(),
                root: top(&r.cwd)?,
                started: r.started,
                active: r.state_at,
            })
        })
        .collect();
    let mut roots: Vec<PathBuf> = cands.iter().map(|c| c.root.clone()).collect();
    roots.sort();
    roots.dedup();
    let changed: HashMap<PathBuf, Status> = roots.into_iter().map(|r| (r.clone(), changed_in(&r))).collect();
    let mut from_git = attribute(&cands, &changed);
    let reads = wrote::reads(home);
    // What a hook kept is its session's: git's say does not take it.
    let kept: HashMap<String, Vec<Wrote>> = rows
        .iter()
        .filter_map(|r| Some((r.key.clone(), wrote::load(&file_of(home, r)?))))
        .filter(|(_, w)| !w.is_empty())
        .collect();
    let told: std::collections::HashSet<PathBuf> = kept.values().flatten().map(|w| w.path.clone()).collect();
    for r in rows.iter_mut() {
        let mut files = kept.get(&r.key).cloned().unwrap_or_default();
        for w in from_git.remove(&r.key).unwrap_or_default() {
            if !told.contains(&w.path) && !files.iter().any(|f| f.path == w.path) {
                files.push(w);
            }
        }
        r.docs = docs_of(home, files, plans, &reads, &mut top, &r.cwd);
    }
}

/// The files `wrote` as a row's: those still there, plans first; and its
/// tag.
fn docs_of(
    home: &Home,
    wrote: Vec<Wrote>,
    plans: &Plans,
    reads: &Reads,
    top: &mut impl FnMut(&Path) -> Option<PathBuf>,
    cwd: &Path,
) -> Option<Docs> {
    let cwd = std::fs::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf());
    let mut files: Vec<DocFile> = wrote
        .into_iter()
        .filter_map(|w| {
            let path = std::fs::canonicalize(&w.path).ok().filter(|p| p.is_file())?;
            // Under its checkout's root; outside one, under the session's
            // folder; else the whole path.
            let root = path.parent().and_then(&mut *top);
            let rel = root
                .as_deref()
                .and_then(|r| path.strip_prefix(r).ok())
                .or_else(|| path.strip_prefix(&cwd).ok())
                .unwrap_or(&path)
                .to_string_lossy()
                .into_owned();
            Some(DocFile {
                plan: w.shown || plans.is_plan(&rel),
                path,
                at: w.at,
            })
        })
        .collect();
    files.sort_by(|a, b| b.plan.cmp(&a.plan).then(b.at.cmp(&a.at)));
    files.dedup_by(|a, b| a.path == b.path);
    let first = files.first()?;
    let (tag, open) = if first.plan {
        let notes = notes::load(home, &first.path).unwrap_or_default();
        let state = plan_state(wrote::changed(&first.path), reads.get(&first.path).copied(), &notes);
        (Tag::Plan(state), first.path.clone())
    } else {
        let name = first
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        (Tag::Other(name), first.path.clone())
    };
    let head = if tag.wants() {
        std::fs::read_to_string(&open)
            .map(|t| t.lines().take(HEAD).map(str::to_string).collect())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    Some(Docs { files, tag, open, head })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(s: i64) -> Timestamp {
        Timestamp::from_second(s).unwrap()
    }

    #[test]
    fn the_default_plans_are_superpowers_and_plan_files() {
        let p = Plans::default();
        assert!(p.bad.is_empty());
        for yes in [
            "docs/superpowers/plans/2026-12-01-reader.md",
            "docs/superpowers/specs/x.md",
            "PLAN.md",
            "code/PLAN.md",
            "auth.plan.md",
        ] {
            assert!(p.is_plan(yes), "{yes}");
        }
        for no in [
            "README.md",
            "docs/superpowers/notes/x.md",
            "MYPLAN.md",
            "plan.md",
            "docs/plans/x.md",
        ] {
            assert!(!p.is_plan(no), "{no}");
        }
    }

    #[test]
    fn plans_given_replace_the_defaults_and_a_bad_one_is_skipped_and_said() {
        let given = vec!["^notes/".to_string(), "(".to_string()];
        let p = Plans::new(Some(&given));
        assert!(p.is_plan("notes/a.md"));
        assert!(!p.is_plan("PLAN.md"), "the defaults are replaced");
        assert_eq!(p.bad.len(), 1);
        let n = p.notice().unwrap();
        assert!(n.contains("reader.plans") && n.contains("\"(\""), "{n}");
        assert!(Plans::default().notice().is_none());
    }

    fn note(state: State, sent: Option<i64>) -> Note {
        let mut n = Note::draft(
            "n1".into(),
            crate::md::anchor::Quote {
                quote: "q".into(),
                phrase: false,
                before: String::new(),
                after: String::new(),
                lines: (1, 1),
            },
            "t".into(),
        );
        n.state = state;
        n.sent_at = sent.map(ts);
        n
    }

    #[test]
    fn a_plan_wants_you_until_read_and_again_once_it_changed_after_notes_went() {
        use PlanState::*;
        let c = Some(ts(100));
        assert_eq!(plan_state(c, None, &[]), ReadMe);
        assert_eq!(plan_state(c, Some(ts(50)), &[]), ReadMe, "read before it changed");
        assert_eq!(plan_state(c, Some(ts(100)), &[]), Quiet);
        let drafts = [note(State::Draft, None), note(State::Draft, None)];
        assert_eq!(plan_state(c, Some(ts(100)), &drafts), Unsent(2));
        assert_eq!(plan_state(c, Some(ts(100)), &[note(State::Sent, Some(150))]), Sent);
        assert_eq!(plan_state(c, Some(ts(60)), &[note(State::Sent, Some(50))]), Updated);
        assert_eq!(plan_state(c, None, &[note(State::Resolved, Some(50))]), Updated);
        assert_eq!(
            plan_state(c, Some(ts(120)), &[note(State::Sent, Some(50))]),
            Sent,
            "read since"
        );
        assert_eq!(plan_state(c, Some(ts(100)), &[note(State::Resolved, Some(150))]), Quiet);
        assert!(Tag::Plan(ReadMe).wants() && Tag::Plan(Updated).wants());
        assert!(!Tag::Plan(Sent).wants() && !Tag::Plan(Unsent(1)).wants() && !Tag::Plan(Quiet).wants());
        assert!(!Tag::Other("a.md".into()).wants());
        assert_eq!(Tag::Plan(Unsent(1)).words(), "▤ plan · 1 note unsent");
        assert_eq!(Tag::Plan(Unsent(3)).words(), "▤ plan · 3 notes unsent");
        assert_eq!(Tag::Other("notes.md".into()).words(), "▤ notes.md");
    }

    #[test]
    fn git_status_names_the_changed_and_new_not_the_deleted() {
        let out = b" M docs/a.md\0?? new.md\0R  to.md\0from.md\0 D gone.md\0";
        assert_eq!(parse_status(out), ["docs/a.md", "new.md", "to.md"]);
    }

    #[test]
    fn a_changed_file_goes_to_the_session_active_last_that_had_started() {
        let c = |key: &str, root: &str, started: i64, active: i64| Candidate {
            key: key.into(),
            root: root.into(),
            started: Some(ts(started)),
            active: Some(ts(active)),
        };
        let cands = [
            c("a", "/w/app", 10, 50),
            c("b", "/w/app", 10, 80),
            c("late", "/w/app", 500, 900),
            c("o", "/w/other", 0, 0),
        ];
        let changed: HashMap<PathBuf, Vec<(PathBuf, Timestamp)>> = [
            ("/w/app".into(), vec![("/w/app/PLAN.md".into(), ts(100))]),
            ("/w/old".into(), vec![("/w/old/x.md".into(), ts(100))]),
            ("/w/other".into(), vec![]),
        ]
        .into_iter()
        .collect();
        let got = attribute(&cands, &changed);
        assert_eq!(got.keys().collect::<Vec<_>>(), ["b"], "{got:?}");
        assert_eq!(got["b"][0].path, Path::new("/w/app/PLAN.md"));
        // Before every session started: no one's.
        let early: HashMap<_, _> = [("/w/app".into(), vec![("/w/app/a.md".into(), ts(5))])]
            .into_iter()
            .collect();
        assert!(attribute(&cands, &early).is_empty());
    }
}
