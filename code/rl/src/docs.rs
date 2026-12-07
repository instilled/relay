//! The markdown files each session on the list wrote, and how its plan
//! stands with you: what a row's tag says (`▤ plan · read me`).
//!
//! What a session wrote comes from its hooks where its harness's tell of the
//! files its tools write (Claude's `PostToolUse`; `store::wrote`), and from
//! the files it asked you to read (`rl mcp`'s `show`). For one whose
//! harness's do not (Codex, a held Gemini), working or active lately, in a
//! worktree of its own, `git status` there says (`sweep`): a markdown file
//! changed or new since the session started is taken to be its own. Two
//! such sessions in one worktree cannot be told apart: a file goes to the
//! one active last, which may be the wrong one. In the project's main
//! checkout, shared, git says nothing of whose a file is: hooks only.
//!
//! What `git status` says of a session's own worktree also tells every agent
//! row in it, Claude's included, of the markdown changed there since you
//! last read it (`read.json`): `▤ README.md · changed`, `▤ 3 md changed`.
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

pub mod sweep;

/// What makes a file a plan where `reader.plans` says nothing: superpowers'
/// specs and plans, a `PLAN.md` anywhere, and any `*.plan.md`.
pub const PLANS: [&str; 3] = [
    r"^docs/superpowers/(specs|plans)/.*\.md$",
    r"(^|/)PLAN\.md$",
    r"\.plan\.md$",
];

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

/// What a row's tag says: its newest plan and how it stands, else the
/// markdown changed in its worktree you have not read, else its newest
/// other markdown file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tag {
    Plan(PlanState),
    /// `n` files changed since you read them; `name` the newest's.
    Changed {
        name: String,
        n: usize,
    },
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
            Tag::Changed { name, n: 1 } => format!("▤ {name} · changed"),
            Tag::Changed { n, .. } => format!("▤ {n} md changed"),
            Tag::Other(name) => format!("▤ {name}"),
        }
    }

    /// `words` in `room` columns: one changed file counted rather than
    /// named where its name does not fit.
    pub fn words_in(&self, room: usize) -> String {
        let w = self.words();
        match self {
            Tag::Changed { n, .. } if w.chars().count() > room => format!("▤ {n} md changed"),
            _ => w,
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
    /// The markdown changed or new in its own worktree that you have not
    /// read as it stands, newest first.
    pub unread: Vec<PathBuf>,
    pub tag: Tag,
    /// What the tag opens: the newest plan, else the newest changed file
    /// unread, else the newest file. Several unread: the picker.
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

    /// Whether the tag opens the picker rather than one file: several
    /// changed unread.
    pub fn opens_picker(&self) -> bool {
        matches!(self.tag, Tag::Changed { n, .. } if n > 1)
    }

    /// `path` read as it stands: no longer unread, and the tag again where
    /// no plan has something to say. False where nothing is left to say.
    pub fn read(&mut self, path: &Path) -> bool {
        let before = self.unread.len();
        self.unread.retain(|p| p != path);
        if self.unread.len() != before
            && !matches!(self.tag, Tag::Plan(s) if s != PlanState::Quiet)
            && let Some((tag, open)) = quiet_tag(&self.files, &self.unread)
        {
            self.tag = tag;
            self.open = open;
        }
        !(self.files.is_empty() && self.unread.is_empty())
    }

    /// Its plan stands so now (read, or notes on it changed).
    pub fn plan_is(&mut self, state: PlanState) {
        self.tag = Tag::Plan(state);
        if let Some(plan) = self.plan() {
            self.open = plan.to_path_buf();
        }
        if state == PlanState::Quiet
            && let Some((tag, open)) = quiet_tag(&self.files, &self.unread)
        {
            self.tag = tag;
            self.open = open;
        }
    }
}

/// The tag where no plan has something to say, and what it opens: the
/// changed files unread, else its newest plan, quiet, else the newest file
/// written.
fn quiet_tag(files: &[DocFile], unread: &[PathBuf]) -> Option<(Tag, PathBuf)> {
    let name = |p: &Path| {
        p.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    if let Some(first) = unread.first() {
        return Some((
            Tag::Changed {
                name: name(first),
                n: unread.len(),
            },
            first.clone(),
        ));
    }
    let first = files.first()?;
    let tag = match first.plan {
        true => Tag::Plan(PlanState::Quiet),
        false => Tag::Other(name(&first.path)),
    };
    Some((tag, first.path.clone()))
}

/// Whether a session counts as active: working, starting, waiting on you,
/// or at it within `RECENT`.
pub fn active(r: &Row, now: Timestamp) -> bool {
    matches!(r.state, RunState::Working | RunState::Starting | RunState::NeedsInput)
        || r.state_at.is_some_and(|at| now.duration_since(at) < RECENT)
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

/// Whether what `git status` says changed is taken to be a row's: an agent
/// whose hooks tell nothing of what it writes, active (`active`).
fn asks_git(r: &Row, now: Timestamp) -> bool {
    r.kind == RunKind::Agent && !hooks_tell(&r.harness) && active(r, now)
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

/// Each row's files and tag, read from `home` and from what `git status`
/// last said of the sessions' own worktrees (`changed`, by checkout:
/// `sweep::Sweeps::changed`), set on the rows. The list's read does this,
/// off the list's thread; git itself is asked by the sweeps, not here.
pub fn read(home: &Home, rows: &mut [Row], plans: &Plans, changed: &HashMap<PathBuf, sweep::Changed>) {
    let now = Timestamp::now();
    let mut tops: HashMap<PathBuf, Option<PathBuf>> = HashMap::new();
    let mut top = |dir: &Path| {
        tops.entry(dir.to_path_buf())
            .or_insert_with(|| crate::git::toplevel(dir))
            .clone()
    };
    // Each agent's own worktree, where it has one. A session in the main
    // checkout shares it with the others there: git cannot say whose a
    // change is, so it is told of by hooks only.
    let mut owns: HashMap<PathBuf, Option<PathBuf>> = HashMap::new();
    let own: Vec<Option<PathBuf>> = rows
        .iter()
        .map(|r| {
            (r.kind == RunKind::Agent)
                .then(|| {
                    owns.entry(r.cwd.clone())
                        .or_insert_with(|| sweep::checkout_of(&r.cwd))
                        .clone()
                })
                .flatten()
        })
        .collect();
    // Who may have written what git shows changed.
    let cands: Vec<Candidate> = rows
        .iter()
        .zip(&own)
        .filter(|(r, _)| asks_git(r, now))
        .filter_map(|(r, own)| {
            Some(Candidate {
                key: r.key.clone(),
                root: own.clone()?,
                started: r.started,
                active: r.state_at,
            })
        })
        .collect();
    let mut from_git = attribute(&cands, changed);
    let reads = wrote::reads(home);
    // What a hook kept is its session's: git's say does not take it.
    let kept: HashMap<String, Vec<Wrote>> = rows
        .iter()
        .filter_map(|r| Some((r.key.clone(), wrote::load(&file_of(home, r)?))))
        .filter(|(_, w)| !w.is_empty())
        .collect();
    let told: std::collections::HashSet<PathBuf> = kept.values().flatten().map(|w| w.path.clone()).collect();
    for (r, own) in rows.iter_mut().zip(own) {
        let mut files = kept.get(&r.key).cloned().unwrap_or_default();
        for w in from_git.remove(&r.key).unwrap_or_default() {
            if !told.contains(&w.path) && !files.iter().any(|f| f.path == w.path) {
                files.push(w);
            }
        }
        let unread = own
            .and_then(|root| changed.get(&root))
            .map(|c| unread(c, &reads))
            .unwrap_or_default();
        r.docs = docs_of(home, files, unread, plans, &reads, &mut top, &r.cwd);
    }
}

/// Of the files `changed`, those not read as they stand now (`read.json`
/// keeps when each stood as you read it), newest first.
pub fn unread(changed: &[(PathBuf, Timestamp)], reads: &Reads) -> Vec<PathBuf> {
    let mut out: Vec<&(PathBuf, Timestamp)> = changed
        .iter()
        .filter(|(p, at)| reads.get(p).is_none_or(|r| r < at))
        .collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    out.into_iter().map(|(p, _)| p.clone()).collect()
}

/// The files `wrote` as a row's: those still there, plans first; and its
/// tag.
#[allow(clippy::too_many_arguments)]
fn docs_of(
    home: &Home,
    wrote: Vec<Wrote>,
    unread: Vec<PathBuf>,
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
    let (tag, open) = match files.first() {
        // A plan that says something leads; a quiet one gives way to what
        // changed unread.
        Some(first)
            if first.plan
                && let state = plan_state(
                    wrote::changed(&first.path),
                    reads.get(&first.path).copied(),
                    &notes::load(home, &first.path).unwrap_or_default(),
                )
                && (state != PlanState::Quiet || unread.is_empty()) =>
        {
            (Tag::Plan(state), first.path.clone())
        }
        _ => quiet_tag(&files, &unread)?,
    };
    let head = if tag.wants() {
        std::fs::read_to_string(&open)
            .map(|t| t.lines().take(HEAD).map(str::to_string).collect())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    Some(Docs {
        files,
        unread,
        tag,
        open,
        head,
    })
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
    fn a_changed_file_is_unread_until_read_as_it_stands_and_again_once_it_changes() {
        let changed = vec![(PathBuf::from("/w/a.md"), ts(100)), (PathBuf::from("/w/b.md"), ts(200))];
        let mut reads = Reads::new();
        assert_eq!(unread(&changed, &reads), [Path::new("/w/b.md"), Path::new("/w/a.md")]);
        reads.insert("/w/a.md".into(), ts(100));
        reads.insert("/w/b.md".into(), ts(150));
        assert_eq!(unread(&changed, &reads), [Path::new("/w/b.md")], "b changed since");
        reads.insert("/w/b.md".into(), ts(200));
        assert!(unread(&changed, &reads).is_empty());
    }

    #[test]
    fn the_changed_tag_names_one_counts_several_and_counts_one_where_it_does_not_fit() {
        let one = Tag::Changed {
            name: "README.md".into(),
            n: 1,
        };
        assert_eq!(one.words(), "▤ README.md · changed");
        assert_eq!(one.words_in(40), "▤ README.md · changed");
        assert_eq!(one.words_in(12), "▤ 1 md changed");
        let three = Tag::Changed {
            name: "x.md".into(),
            n: 3,
        };
        assert_eq!(three.words(), "▤ 3 md changed");
        assert!(!one.wants() && !three.wants(), "never wants you");
        assert_eq!(
            Tag::Plan(PlanState::ReadMe).words_in(3),
            "▤ plan · read me",
            "cut where drawn"
        );
    }

    #[test]
    fn a_plan_with_something_to_say_leads_a_quiet_one_gives_way_to_what_changed() {
        let file = |p: &str, plan: bool| DocFile {
            path: p.into(),
            plan,
            at: ts(1),
        };
        let mut d = Docs {
            files: vec![file("/w/PLAN.md", true), file("/w/x.md", false)],
            unread: vec!["/w/README.md".into(), "/w/b.md".into()],
            tag: Tag::Plan(PlanState::ReadMe),
            open: "/w/PLAN.md".into(),
            head: Vec::new(),
        };
        // Read, one changed file: the plan still has its say.
        assert!(d.read(Path::new("/w/b.md")));
        assert_eq!(d.tag, Tag::Plan(PlanState::ReadMe));
        // The plan read: quiet, it gives way.
        d.plan_is(PlanState::Quiet);
        assert_eq!(
            d.tag,
            Tag::Changed {
                name: "README.md".into(),
                n: 1
            }
        );
        assert_eq!(d.open, Path::new("/w/README.md"));
        assert!(!d.opens_picker());
        // That read too: the plan again.
        assert!(d.read(Path::new("/w/README.md")));
        assert_eq!(
            (d.tag.clone(), d.open.clone()),
            (Tag::Plan(PlanState::Quiet), "/w/PLAN.md".into())
        );
        // Nothing written, the last changed one read: nothing to say.
        let mut d = Docs {
            files: Vec::new(),
            unread: vec!["/w/a.md".into(), "/w/b.md".into()],
            tag: Tag::Changed {
                name: "a.md".into(),
                n: 2,
            },
            open: "/w/a.md".into(),
            head: Vec::new(),
        };
        assert!(d.opens_picker());
        assert!(d.read(Path::new("/w/a.md")));
        assert_eq!(d.tag.words(), "▤ b.md · changed");
        assert!(!d.read(Path::new("/w/b.md")));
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
