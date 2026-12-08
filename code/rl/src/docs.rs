//! The markdown files each session on the list wrote, and how each stands
//! with you: what a row's tag says (`▤ notes.md · read me`).
//!
//! What a session wrote comes from its hooks where its harness's tell of the
//! files its tools write (Claude's `PostToolUse`; `store::wrote`), from the
//! files it asked you to read (`rl mcp`'s `show`), and, where it works in a
//! worktree of its own, from `git status` there (`sweep`): the markdown
//! changed or new in it is taken to be its own (every agent's in that
//! worktree, a file a hook told of being the session's that told). In the
//! project's main checkout, shared, git says nothing of whose a file is:
//! hooks only.
//!
//! Only a file inside the session's project counts: its main checkout or
//! any worktree of it (a scratch file in a temp folder, `~/.claude` or
//! another repository is none of yours to read); one it showed you counts
//! wherever it is.
//!
//! Every such file is one to read, unless its path under its checkout's root
//! matches one of `reader.ignore` (`IGNORE` where you set none); one its
//! session asked you to read always is. One to read wants you, as a session
//! waiting on you does, until you have opened it in the reader as it stands
//! (`read.json`), and again once it changed since.
//!
//! With `reader.groups`, each falls in the first group whose regex matches
//! that path (else `rest`), named in its tag; a quiet group's never want you.

use crate::sources::Row;
use crate::store::notes::{self, Note, State};
use crate::store::wrote::{self, Reads, Wrote};
use jiff::{SignedDuration, Timestamp};
use regex::Regex;
use rl_core::Home;
use rl_core::state::{RunKind, RunState};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub mod branch;
pub mod sweep;

/// What is never to read where `reader.ignore` says nothing: anything in a
/// hidden folder at the checkout's top (`.claude/`, `.github/`…), and a
/// `CHANGELOG.md` anywhere.
pub const IGNORE: [&str; 2] = [r"^\.[^/]+/", r"(^|/)CHANGELOG\.md$"];

/// A session at rest this long is not active: its checkout is asked less.
const RECENT: SignedDuration = SignedDuration::from_mins(15);
/// How many of a file's first lines a peek shows.
const HEAD: usize = 40;

/// The reader's rules over a path under its checkout's root: the regexes
/// that make a file one not to read (`reader.ignore`), the groups the rest
/// fall in (`reader.groups`), and the regexes that are none.
#[derive(Debug, Clone)]
pub struct Ignore {
    res: Vec<Regex>,
    pub groups: Groups,
    /// What did not compile, and why: said in the footer and by `rl doctor`.
    pub bad: Vec<String>,
}

/// One of `reader.groups`, its regexes compiled.
#[derive(Debug, Clone)]
pub struct Group {
    pub name: String,
    res: Vec<Regex>,
    pub quiet: bool,
}

/// `reader.groups`: the groups in order, then the implicit `rest` (what
/// none matches). With none given (`rest` alone at most), there are no
/// groups to show: one list, no tabs, no group named.
#[derive(Debug, Clone, Default)]
pub struct Groups {
    list: Vec<Group>,
    /// Whether `rest` is quiet (`{"name": "rest", "quiet": true}`).
    rest_quiet: bool,
}

impl Groups {
    /// `given`, those of its regexes that are none said in `bad`.
    pub fn new(given: &[crate::config::GroupPrefs], bad: &mut Vec<String>) -> Groups {
        let mut g = Groups::default();
        for p in given {
            if p.name == crate::config::REST {
                g.rest_quiet = p.quiet;
                continue;
            }
            let mut res = Vec::new();
            for m in &p.matches {
                match Regex::new(m) {
                    Ok(r) => res.push(r),
                    Err(e) => bad.push(format!(
                        "reader.groups {:?} match {m:?} is not a regex ({}), skipped",
                        p.name,
                        e.to_string().lines().last().unwrap_or("").trim()
                    )),
                }
            }
            g.list.push(Group {
                name: p.name.clone(),
                res,
                quiet: p.quiet,
            });
        }
        g
    }

    /// Whether there are groups to show: one given besides `rest`.
    pub fn any(&self) -> bool {
        !self.list.is_empty()
    }

    /// How many there are, `rest` the last.
    pub fn len(&self) -> usize {
        self.list.len() + 1
    }

    /// Never: `rest` is always one.
    pub fn is_empty(&self) -> bool {
        false
    }

    /// The group of the file at `rel` (under its checkout's root): the
    /// first whose regex matches, else `rest` (`len() - 1`).
    pub fn of(&self, rel: &str) -> usize {
        self.list
            .iter()
            .position(|g| g.res.iter().any(|r| r.is_match(rel)))
            .unwrap_or(self.list.len())
    }

    /// The name of group `i`.
    pub fn name(&self, i: usize) -> &str {
        self.list.get(i).map_or(crate::config::REST, |g| g.name.as_str())
    }

    /// Whether group `i`'s files never want you.
    pub fn quiet(&self, i: usize) -> bool {
        self.list.get(i).map_or(self.rest_quiet, |g| g.quiet)
    }

    /// The name a file at `rel` is shown under (none where there are no
    /// groups to show), and whether it is quiet.
    pub fn place(&self, rel: &str) -> (Option<String>, bool) {
        let i = self.of(rel);
        (self.any().then(|| self.name(i).to_string()), self.quiet(i))
    }
}

impl Default for Ignore {
    fn default() -> Self {
        Ignore::new(None)
    }
}

impl Ignore {
    /// `given` (`reader.ignore`), or `IGNORE` where none is given.
    pub fn new(given: Option<&[String]>) -> Ignore {
        let given: Vec<String> = match given {
            Some(g) => g.to_vec(),
            None => IGNORE.iter().map(|s| s.to_string()).collect(),
        };
        let mut res = Vec::new();
        let mut bad = Vec::new();
        for g in given {
            match Regex::new(&g) {
                Ok(r) => res.push(r),
                Err(e) => bad.push(format!(
                    "reader.ignore {g:?} is not a regex ({}), skipped",
                    e.to_string().lines().last().unwrap_or("").trim()
                )),
            }
        }
        Ignore {
            res,
            groups: Groups::default(),
            bad,
        }
    }

    /// The rules `reader` (`config.json`'s) sets: its `ignore` and its
    /// `groups`.
    pub fn of(reader: &crate::config::ReaderPrefs) -> Ignore {
        let mut i = Ignore::new(reader.ignore.as_deref());
        i.groups = Groups::new(&reader.groups, &mut i.bad);
        i
    }

    /// Whether the file at `rel` (under its checkout's root) is not to read.
    pub fn is_ignored(&self, rel: &str) -> bool {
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

/// How a file to read stands with you.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadState {
    /// Never opened in the reader, or changed since you last read it: it
    /// wants you.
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

impl ReadState {
    /// Whether it is unread (read me, or updated): it wants you.
    pub fn unread(self) -> bool {
        matches!(self, ReadState::ReadMe | ReadState::Updated)
    }

    /// What the tag and the reader's header say of it; nothing, quiet.
    pub fn words(self) -> Option<String> {
        Some(match self {
            ReadState::ReadMe => "read me".into(),
            ReadState::Unsent(1) => "1 note unsent".into(),
            ReadState::Unsent(n) => format!("{n} notes unsent"),
            ReadState::Sent => "✓ sent".into(),
            ReadState::Updated => "updated".into(),
            ReadState::Quiet => return None,
        })
    }
}

/// How a file that last `changed` then stands, read as it stood at `read`,
/// with `notes` on it.
pub fn read_state(changed: Option<Timestamp>, read: Option<Timestamp>, notes: &[Note]) -> ReadState {
    let read_now = matches!((changed, read), (Some(c), Some(r)) if r >= c);
    let drafts = notes.iter().filter(|n| n.state == State::Draft).count();
    if drafts > 0 {
        return ReadState::Unsent(drafts);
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
        return ReadState::Updated;
    }
    if notes.iter().any(|n| n.state == State::Sent) {
        return ReadState::Sent;
    }
    if !read_now {
        return ReadState::ReadMe;
    }
    ReadState::Quiet
}

/// How the file at `path` stands now, as `home` keeps the notes on it and
/// `reads` what you read.
pub fn state_of(home: &Home, path: &Path, reads: &Reads) -> ReadState {
    read_state(
        wrote::changed(path),
        reads.get(path).copied(),
        &notes::load(home, path).unwrap_or_default(),
    )
}

/// What a row's tag says: the one file with something to say and how it
/// stands (the unread one, else the newest with notes on it, else the
/// newest, quiet), or how many are unread where several are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tag {
    One {
        name: String,
        state: ReadState,
        /// Its group's name, where `reader.groups` has groups to show.
        group: Option<String>,
        /// Its group is quiet: it never wants you, and is said dimly.
        quiet: bool,
    },
    Several(usize),
}

impl Tag {
    pub fn words(&self) -> String {
        match self {
            Tag::One { name, state, group, .. } => {
                let name = match group {
                    Some(g) => format!("{g} · {name}"),
                    None => name.clone(),
                };
                match state.words() {
                    Some(w) => format!("▤ {name} · {w}"),
                    None => format!("▤ {name}"),
                }
            }
            Tag::Several(n) => format!("▤ {n} to read"),
        }
    }

    /// `words` in `room` columns: one unread file counted rather than named
    /// where its name does not fit.
    pub fn words_in(&self, room: usize) -> String {
        let w = self.words();
        match self {
            Tag::One { .. } if self.wants() && w.chars().count() > room => "▤ 1 to read".into(),
            _ => w,
        }
    }

    /// Whether it wants you, as a session waiting on you does.
    pub fn wants(&self) -> bool {
        match self {
            Tag::One { state, quiet, .. } => state.unread() && !quiet,
            Tag::Several(_) => true,
        }
    }
}

/// A file a session wrote, to read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocFile {
    /// Absolute, as on disk.
    pub path: PathBuf,
    pub state: ReadState,
    pub at: Timestamp,
    /// Its group's name, where `reader.groups` has groups to show.
    pub group: Option<String>,
    /// Its group is quiet: unread, it still does not want you.
    pub quiet: bool,
}

impl DocFile {
    /// Whether it wants you: unread, and in no quiet group.
    pub fn wants(&self) -> bool {
        self.state.unread() && !self.quiet
    }
}

/// The files a row's session wrote, and what its tag says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Docs {
    /// Those that want you first, then the rest; each newest first.
    pub files: Vec<DocFile>,
    pub tag: Tag,
    /// What the tag opens: the file it names (several unread: the newest of
    /// them, though a click on the tag opens the picker).
    pub open: PathBuf,
    /// That file's first lines, while it wants you: what a peek shows.
    pub head: Vec<String>,
}

impl Docs {
    /// `files` (in any order) as a row's: in order, tagged; none where there
    /// are none.
    pub fn of(mut files: Vec<DocFile>) -> Option<Docs> {
        files.sort_by(|a, b| b.wants().cmp(&a.wants()).then(b.at.cmp(&a.at)));
        let (tag, open) = tag_of(&files)?;
        let head = head_of(&tag, &open);
        Some(Docs { files, tag, open, head })
    }

    pub fn wants(&self) -> bool {
        self.tag.wants()
    }

    /// The newest unread file that wants you (in no quiet group), if one is.
    pub fn unread(&self) -> Option<&Path> {
        self.files.first().filter(|f| f.wants()).map(|f| f.path.as_path())
    }

    /// Whether the tag opens the picker rather than one file: several unread.
    pub fn opens_picker(&self) -> bool {
        matches!(self.tag, Tag::Several(_))
    }

    /// `path`, one of its files, stands so now (read, or notes on it
    /// changed): the files put in order again and the tag said again.
    /// False where it is none of its files.
    pub fn set(&mut self, path: &Path, state: ReadState) -> bool {
        let Some(f) = self.files.iter_mut().find(|f| f.path == path) else {
            return false;
        };
        f.state = state;
        if let Some(d) = Docs::of(std::mem::take(&mut self.files)) {
            *self = d;
        }
        true
    }
}

fn name_of(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The tag of `files` (in order: `Docs::files`), and what it opens: one
/// in a quiet group only where none in another has something to say.
fn tag_of(files: &[DocFile]) -> Option<(Tag, PathBuf)> {
    let unread = files.iter().filter(|f| f.wants()).count();
    let first = files.first()?;
    if unread > 1 {
        return Some((Tag::Several(unread), first.path.clone()));
    }
    let says = |f: &&DocFile| f.state != ReadState::Quiet;
    let f = files
        .iter()
        .filter(|f| !f.quiet)
        .find(says)
        .or_else(|| files.iter().find(says))
        .unwrap_or(first);
    Some((
        Tag::One {
            name: name_of(&f.path),
            state: f.state,
            group: f.group.clone(),
            quiet: f.quiet,
        },
        f.path.clone(),
    ))
}

/// The first lines of `open`, where the tag wants you.
fn head_of(tag: &Tag, open: &Path) -> Vec<String> {
    if !tag.wants() {
        return Vec::new();
    }
    std::fs::read_to_string(open)
        .map(|t| t.lines().take(HEAD).map(str::to_string).collect())
        .unwrap_or_default()
}

/// Whether a session counts as active: working, starting, waiting on you,
/// or at it within `RECENT`.
pub fn active(r: &Row, now: Timestamp) -> bool {
    matches!(r.state, RunState::Working | RunState::Starting | RunState::NeedsInput)
        || r.state_at.is_some_and(|at| now.duration_since(at) < RECENT)
}

/// Where a row's files are kept: a held session's in its folder, another's
/// by its harness and conversation.
pub fn file_of(home: &Home, r: &Row) -> Option<PathBuf> {
    match r.source {
        crate::sources::Source::Held => Some(wrote::held_path(home, &r.name)),
        _ => wrote::path(home, &r.harness, &r.session.session_id),
    }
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

/// What `git status` says of a file: changed or new.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Mark {
    Changed,
    New,
}

/// What `git status --porcelain -z` says of each path: changed or new.
pub fn status_marks(status: &[u8]) -> Vec<(String, Mark)> {
    let mut marks = Vec::new();
    let mut parts = status.split(|b| *b == 0);
    while let Some(entry) = parts.next() {
        if entry.len() < 4 {
            continue;
        }
        let code = &entry[..2];
        let path = String::from_utf8_lossy(&entry[3..]).into_owned();
        // A rename names where it came from next.
        if code.contains(&b'R') || code.contains(&b'C') {
            parts.next();
        }
        let mark = if code == b"??" { Mark::New } else { Mark::Changed };
        marks.push((path, mark));
    }
    marks
}

/// Each row's files and tag, read from `home` and from what `git status`
/// last said of the sessions' own worktrees (`changed`, by checkout:
/// `sweep::Sweeps::changed`), set on the rows. The list's read does this,
/// off the list's thread; git itself is asked by the sweeps, not here.
pub fn read(home: &Home, rows: &mut [Row], ignore: &Ignore, changed: &HashMap<PathBuf, sweep::Changed>) {
    let mut tops: HashMap<PathBuf, Option<PathBuf>> = HashMap::new();
    let mut top = |dir: &Path| {
        tops.entry(dir.to_path_buf())
            .or_insert_with(|| crate::git::toplevel(dir))
            .clone()
    };
    // The project each folder is in (`git::project`, read from `.git`, no
    // git run), once per folder however many files are in it.
    let mut projects: HashMap<PathBuf, Option<PathBuf>> = HashMap::new();
    let mut project = |dir: &Path| {
        projects
            .entry(dir.to_path_buf())
            .or_insert_with(|| project_of(dir))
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
    let reads = wrote::reads(home);
    // What a hook kept is its session's: git's say does not give it to
    // another.
    let kept: HashMap<String, Vec<Wrote>> = rows
        .iter()
        .filter_map(|r| Some((r.key.clone(), wrote::load(&file_of(home, r)?))))
        .filter(|(_, w)| !w.is_empty())
        .collect();
    let told: HashSet<PathBuf> = kept.values().flatten().map(|w| w.path.clone()).collect();
    for (r, own) in rows.iter_mut().zip(own) {
        let mut files = kept.get(&r.key).cloned().unwrap_or_default();
        for (path, at) in own.and_then(|root| changed.get(&root)).into_iter().flatten() {
            if !told.contains(path) {
                files.push(Wrote {
                    path: path.clone(),
                    at: *at,
                    shown: false,
                    note: None,
                });
            }
        }
        r.docs = docs_of(home, files, ignore, &reads, &mut top, &mut project, &r.cwd);
    }
}

/// The project the folder `dir` is in, canonical: the main checkout, for a
/// linked worktree of it too. None outside a repository.
fn project_of(dir: &Path) -> Option<PathBuf> {
    let p = crate::git::project(dir)?;
    Some(std::fs::canonicalize(&p).unwrap_or(p))
}

/// The files `wrote` as a row's: those still there, inside the session's
/// project (its main checkout or any worktree of it) and not ignored; one it
/// asked you to read counts wherever it is. Each as it stands; and its tag.
fn docs_of(
    home: &Home,
    wrote: Vec<Wrote>,
    ignore: &Ignore,
    reads: &Reads,
    top: &mut impl FnMut(&Path) -> Option<PathBuf>,
    project: &mut impl FnMut(&Path) -> Option<PathBuf>,
    cwd: &Path,
) -> Option<Docs> {
    let cwd = std::fs::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf());
    let own = project(&cwd);
    let mut seen = HashSet::new();
    let files: Vec<DocFile> = wrote
        .into_iter()
        .filter_map(|w| {
            let path = std::fs::canonicalize(&w.path).ok().filter(|p| p.is_file())?;
            if !seen.insert(path.clone()) {
                return None;
            }
            // Outside its project (a temp folder, `~/.claude`, another
            // repository, none): scratch, not the session's to show you.
            if !w.shown && (own.is_none() || path.parent().and_then(&mut *project) != own) {
                return None;
            }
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
            if !w.shown && ignore.is_ignored(&rel) {
                return None;
            }
            let (group, quiet) = ignore.groups.place(&rel);
            Some(DocFile {
                state: state_of(home, &path, reads),
                path,
                at: w.at,
                group,
                quiet,
            })
        })
        .collect();
    Docs::of(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(s: i64) -> Timestamp {
        Timestamp::from_second(s).unwrap()
    }

    #[test]
    fn hidden_top_folders_and_changelogs_are_ignored_by_default() {
        let i = Ignore::default();
        assert!(i.bad.is_empty());
        for yes in [
            ".claude/plans/x.md",
            ".design-sync/notes.md",
            ".github/PULL_REQUEST_TEMPLATE.md",
            "CHANGELOG.md",
            "code/rl/CHANGELOG.md",
        ] {
            assert!(i.is_ignored(yes), "{yes}");
        }
        for no in [
            "docs/x.md",
            "README.md",
            "notes/a.md",
            "docs/.hidden/x.md",
            "MY-CHANGELOG.md",
            "PLAN.md",
        ] {
            assert!(!i.is_ignored(no), "{no}");
        }
    }

    #[test]
    fn an_ignore_list_given_replaces_the_defaults_and_a_bad_one_is_skipped_and_said() {
        let given = vec!["^notes/".to_string(), "(".to_string()];
        let i = Ignore::new(Some(&given));
        assert!(i.is_ignored("notes/a.md"));
        assert!(!i.is_ignored(".claude/x.md"), "the defaults are replaced");
        assert!(!i.is_ignored("CHANGELOG.md"), "the defaults are replaced");
        assert_eq!(i.bad.len(), 1);
        let n = i.notice().unwrap();
        assert!(n.contains("reader.ignore") && n.contains("\"(\""), "{n}");
        assert!(Ignore::default().notice().is_none());
        assert!(!Ignore::new(Some(&[])).is_ignored(".claude/x.md"), "none at all");
    }

    fn group(name: &str, matches: &[&str], quiet: bool) -> crate::config::GroupPrefs {
        crate::config::GroupPrefs {
            name: name.into(),
            matches: matches.iter().map(|m| m.to_string()).collect(),
            quiet,
        }
    }

    #[test]
    fn a_file_is_the_first_matching_groups_else_rests_and_a_bad_regex_is_said() {
        let reader = crate::config::ReaderPrefs {
            ignore: None,
            groups: vec![
                group("plans", &["^docs/superpowers/", r"(^|/)PLAN\.md$"], false),
                group("docs", &["^docs/", "("], true),
            ],
        };
        let i = Ignore::of(&reader);
        let g = &i.groups;
        assert!(g.any());
        assert_eq!(g.len(), 3);
        for (rel, want) in [
            ("docs/superpowers/plans/x.md", "plans"),
            ("code/PLAN.md", "plans"),
            ("docs/guide.md", "docs"),
            ("docs/PLAN.md", "plans"),
            ("README.md", "rest"),
            ("notes/docs/x.md", "rest"),
        ] {
            assert_eq!(g.name(g.of(rel)), want, "{rel}");
        }
        assert_eq!(g.place("docs/guide.md"), (Some("docs".into()), true));
        assert_eq!(g.place("README.md"), (Some("rest".into()), false));
        // The ignore list stands as it was: its defaults, applied first.
        assert!(i.is_ignored(".claude/docs/x.md"));
        assert_eq!(i.bad.len(), 1);
        let n = i.notice().unwrap();
        assert!(
            n.contains("reader.groups") && n.contains("\"docs\"") && n.contains("\"(\""),
            "{n}"
        );

        // None, or `rest` alone: no groups to show, nothing named; `rest`
        // quiet all the same.
        let none = Ignore::of(&Default::default()).groups;
        assert!(!none.any());
        assert_eq!(none.place("docs/x.md"), (None, false));
        let rest = Groups::new(&[group("rest", &[], true)], &mut Vec::new());
        assert!(!rest.any());
        assert_eq!(rest.place("docs/x.md"), (None, true));
    }

    #[test]
    fn a_quiet_groups_unread_file_never_wants_you_and_names_the_tag_only_where_nothing_else_says() {
        use ReadState::*;
        let file = |p: &str, state: ReadState, at: i64, quiet: bool| DocFile {
            path: p.into(),
            state,
            at: ts(at),
            group: Some(if quiet { "plans" } else { "rest" }.into()),
            quiet,
        };
        let d = Docs::of(vec![file("/w/q.md", ReadMe, 9, true), file("/w/r.md", Quiet, 1, false)]).unwrap();
        assert!(!d.wants() && d.unread().is_none() && !d.opens_picker());
        assert_eq!(
            d.tag,
            Tag::One {
                name: "q.md".into(),
                state: ReadMe,
                group: Some("plans".into()),
                quiet: true
            }
        );
        assert_eq!(d.tag.words(), "▤ plans · q.md · read me");
        assert_eq!(d.tag.words_in(5), "▤ plans · q.md · read me", "cut, not counted");
        assert!(d.head.is_empty());
        // One elsewhere with something to say wins it, though older.
        let d = Docs::of(vec![
            file("/w/q.md", ReadMe, 9, true),
            file("/w/q2.md", Updated, 8, true),
            file("/w/s.md", Sent, 1, false),
        ])
        .unwrap();
        assert!(!d.wants());
        assert_eq!(d.tag.words(), "▤ rest · s.md · ✓ sent");
        let d = Docs::of(vec![
            file("/w/q.md", ReadMe, 9, true),
            file("/w/a.md", ReadMe, 2, false),
            file("/w/b.md", ReadMe, 1, false),
        ])
        .unwrap();
        assert_eq!(d.tag, Tag::Several(2), "the quiet one not counted");
        assert_eq!(d.unread(), Some(Path::new("/w/a.md")));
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
    fn a_file_wants_you_until_read_as_it_stands_and_again_once_it_changed() {
        use ReadState::*;
        let c = Some(ts(100));
        assert_eq!(read_state(c, None, &[]), ReadMe);
        assert_eq!(read_state(c, Some(ts(50)), &[]), ReadMe, "changed since you read it");
        assert_eq!(read_state(c, Some(ts(100)), &[]), Quiet, "read at its mtime");
        let drafts = [note(State::Draft, None), note(State::Draft, None)];
        assert_eq!(read_state(c, Some(ts(100)), &drafts), Unsent(2));
        assert_eq!(read_state(c, Some(ts(100)), &[note(State::Sent, Some(150))]), Sent);
        assert_eq!(read_state(c, Some(ts(60)), &[note(State::Sent, Some(50))]), Updated);
        assert_eq!(read_state(c, None, &[note(State::Resolved, Some(50))]), Updated);
        assert_eq!(
            read_state(c, Some(ts(120)), &[note(State::Sent, Some(50))]),
            Sent,
            "read since"
        );
        assert_eq!(read_state(c, Some(ts(100)), &[note(State::Resolved, Some(150))]), Quiet);
        assert!(ReadMe.unread() && Updated.unread());
        assert!(!Sent.unread() && !Unsent(1).unread() && !Quiet.unread());
    }

    fn one(name: &str, state: ReadState) -> Tag {
        Tag::One {
            name: name.into(),
            state,
            group: None,
            quiet: false,
        }
    }

    #[test]
    fn the_tag_names_one_counts_several_and_counts_one_where_it_does_not_fit() {
        use ReadState::*;
        assert_eq!(one("plan.md", ReadMe).words(), "▤ plan.md · read me");
        assert_eq!(one("plan.md", Unsent(1)).words(), "▤ plan.md · 1 note unsent");
        assert_eq!(one("plan.md", Unsent(3)).words(), "▤ plan.md · 3 notes unsent");
        assert_eq!(one("plan.md", Sent).words(), "▤ plan.md · ✓ sent");
        assert_eq!(one("plan.md", Updated).words(), "▤ plan.md · updated");
        assert_eq!(one("notes.md", Quiet).words(), "▤ notes.md");
        assert_eq!(Tag::Several(3).words(), "▤ 3 to read");
        assert_eq!(one("README.md", ReadMe).words_in(40), "▤ README.md · read me");
        assert_eq!(one("README.md", ReadMe).words_in(12), "▤ 1 to read");
        assert_eq!(one("README.md", Updated).words_in(12), "▤ 1 to read");
        assert_eq!(
            one("README.md", Sent).words_in(3),
            "▤ README.md · ✓ sent",
            "cut where drawn"
        );
        assert!(one("a.md", ReadMe).wants() && one("a.md", Updated).wants() && Tag::Several(2).wants());
        assert!(!one("a.md", Sent).wants() && !one("a.md", Unsent(1)).wants() && !one("a.md", Quiet).wants());
    }

    #[test]
    fn the_unread_lead_several_count_and_once_read_the_one_with_notes_or_the_newest_is_named() {
        use ReadState::*;
        let file = |p: &str, state: ReadState, at: i64| DocFile {
            path: p.into(),
            state,
            at: ts(at),
            group: None,
            quiet: false,
        };
        let mut d = Docs::of(vec![
            file("/w/old.md", Quiet, 1),
            file("/w/sent.md", Sent, 2),
            file("/w/a.md", ReadMe, 3),
            file("/w/b.md", Updated, 4),
            file("/w/new.md", Quiet, 9),
        ])
        .unwrap();
        let order: Vec<_> = d.files.iter().map(|f| f.path.to_str().unwrap()).collect();
        assert_eq!(order, ["/w/b.md", "/w/a.md", "/w/new.md", "/w/sent.md", "/w/old.md"]);
        assert_eq!(d.tag, Tag::Several(2));
        assert!(d.opens_picker() && d.wants());
        assert_eq!(d.unread(), Some(Path::new("/w/b.md")));
        // One left unread: named.
        assert!(d.set(Path::new("/w/b.md"), Quiet));
        assert_eq!(d.tag, one("a.md", ReadMe));
        assert_eq!(d.open, Path::new("/w/a.md"));
        assert!(!d.opens_picker());
        // None: the newest with something to say.
        assert!(d.set(Path::new("/w/a.md"), Quiet));
        assert_eq!(d.tag, one("sent.md", Sent));
        assert!(!d.wants() && d.unread().is_none());
        // Nothing to say: the newest, quiet.
        assert!(d.set(Path::new("/w/sent.md"), Quiet));
        assert_eq!(
            (d.tag.clone(), d.open.clone()),
            (one("new.md", Quiet), "/w/new.md".into())
        );
        assert!(!d.set(Path::new("/w/other.md"), Quiet), "none of its");
        assert!(Docs::of(Vec::new()).is_none());
    }

    #[test]
    fn git_status_names_the_changed_and_new_not_the_deleted() {
        let out = b" M docs/a.md\0?? new.md\0R  to.md\0from.md\0 D gone.md\0";
        assert_eq!(parse_status(out), ["docs/a.md", "new.md", "to.md"]);
    }
}
