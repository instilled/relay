//! `ctrl+p` on a row (or `/open` with nothing after it): the markdown files
//! of the checkout its session works in (its own worktree, where it has
//! one) first, then what changed or is on the branch only in the project's
//! other worktrees; on a row that is no session, every checkout's together,
//! newest first. In a box over the list, to open one in the reader without
//! knowing its path. In a git checkout they are git's (tracked and
//! untracked, `.gitignore` kept), what `git status` says changed or is new
//! and what the branch added or changed (`docs::branch`, `▤ on branch`)
//! first, newest first; elsewhere the folder is walked a few levels down. The files the
//! row's session wrote come before all of them, those you have not read
//! first (`docs`). Found off the list's thread, so a big repository never holds a
//! key up.

use crate::docs::{Groups, Ignore};
use crate::md::width;
use crate::rows::Names;
use crate::tui::app::App;
use crate::tui::theme;
use crate::tui::{draw::viewport, line};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use jiff::Timestamp;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

/// The most files offered.
pub const MOST: usize = 2000;
/// How deep a folder outside git is walked.
const DEPTH: usize = 4;
/// Folders never walked into.
const SKIP: [&str; 2] = ["node_modules", "target"];

/// What `git status` says of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Mark {
    Changed,
    New,
}

/// A file that can be opened: its path under its checkout, where it is,
/// what git says of it, and when it was last changed.
#[derive(Debug, Clone, PartialEq)]
pub struct Cand {
    pub rel: String,
    pub full: PathBuf,
    pub mark: Option<Mark>,
    pub at: Option<SystemTime>,
    /// The row's session wrote it: unread (`true`) or read.
    pub wrote: Option<bool>,
    /// The branch of the other worktree it is in; none in the picker's own.
    pub branch: Option<String>,
    /// Its checkout's branch added or changed it, against the default
    /// branch (`docs::branch`): listed `▤ on branch`, never one to read.
    pub on_branch: bool,
    /// The other copies of the same path in the project's worktrees whose
    /// text differs from this one's (and from each other's).
    pub copies: Vec<Cand>,
    /// Its group in `reader.groups` (`docs::Groups::of`; `rest` where there
    /// are none), and whether that group is quiet: set once found (`place`).
    pub tab: usize,
    pub quiet: bool,
}

/// Where a file stands in the picker: in the session's own checkout (0),
/// or only in another of the project's worktrees (1).
pub fn group(c: &Cand) -> u8 {
    match (c.wrote, &c.branch) {
        (None, Some(_)) => 1,
        _ => 0,
    }
}

/// Where a file ranks in the picker for a session: those it wrote you have
/// not read (0; in a quiet group, 1); then the rest of its own checkout's that something says
/// of, what it wrote, what `git status` says changed or is new, and what
/// its branch added or changed (1); its checkout's other files (2); and the
/// other worktrees' (3). Newest first within each.
pub fn rank(c: &Cand) -> u8 {
    match (c.wrote, group(c)) {
        // Unread in a quiet group (`reader.groups`): wrote, never wanting.
        (Some(true), _) if !c.quiet => 0,
        (_, 1) => 3,
        (Some(false), _) => 1,
        _ if c.mark.is_some() || c.on_branch => 1,
        _ => 2,
    }
}

/// The picker's files for a session in `rank`'s order, newest first in each.
pub fn rank_order(cands: &mut [Cand]) {
    cands.sort_by(|a, b| rank(a).cmp(&rank(b)).then(b.at.cmp(&a.at)).then(a.rel.cmp(&b.rel)));
}

/// The markdown the branch of the checkout at `root` added or changed
/// (`docs::branch`), there still and not ignored: absolute.
pub fn on_branch(root: &Path, ignore: &Ignore) -> Vec<PathBuf> {
    crate::docs::branch::BRANCHES
        .files(root)
        .0
        .into_iter()
        .filter(|rel| markdown(rel) && !ignore.is_ignored(rel))
        .map(|rel| root.join(rel))
        .filter(|p| p.is_file())
        .collect()
}

fn markdown(p: &str) -> bool {
    let l = p.to_lowercase();
    l.ends_with(".md") || l.ends_with(".markdown")
}

fn git(dir: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout)
}

/// The markdown files in `dir`, best first: changed, then new, then the
/// most recently changed; at most `MOST`.
pub fn candidates(dir: &Path) -> Vec<Cand> {
    let dir = &std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let mut found: Vec<(String, Option<Mark>)> = match crate::git::toplevel(dir) {
        Some(root) => in_git(dir, &root),
        None => {
            let mut out = Vec::new();
            walk(dir, dir, 0, &mut out);
            out.into_iter().map(|p| (p, None)).collect()
        }
    };
    found.truncate(MOST);
    let mut cands: Vec<Cand> = found
        .into_iter()
        .map(|(rel, mark)| {
            let at = std::fs::metadata(dir.join(&rel)).and_then(|m| m.modified()).ok();
            Cand {
                full: dir.join(&rel),
                rel,
                mark,
                at,
                wrote: None,
                branch: None,
                on_branch: false,
                copies: Vec::new(),
                tab: 0,
                quiet: false,
            }
        })
        .collect();
    order(&mut cands);
    cands
}

/// What the picker over `dir` offers. For a session (`own`): the files of
/// its own checkout first, changed, new and on its branch before the rest,
/// then what changed or is on the branch only in the project's other
/// worktrees; newest first in each (`rank`). For no session in particular:
/// every checkout's together, newest first. A file on a branch whose path
/// `ignore` matches is listed as any other, not as on the branch.
pub fn found(dir: &Path, own: bool, ignore: &Ignore) -> Vec<Cand> {
    let mut mine = candidates(dir);
    mark_branch(&mut mine, dir, ignore);
    let mut out = fold(mine, elsewhere(dir, ignore));
    if own {
        rank_order(&mut out);
    } else {
        out.sort_by(|a, b| b.at.cmp(&a.at).then(a.rel.cmp(&b.rel)));
    }
    out.truncate(MOST);
    out
}

/// The files of `cands` (found under `dir`) its checkout's branch added or
/// changed marked so; one not among them (past `MOST`) added.
fn mark_branch(cands: &mut Vec<Cand>, dir: &Path, ignore: &Ignore) {
    let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let Some(root) = crate::git::toplevel(&dir) else {
        return;
    };
    let root = std::fs::canonicalize(&root).unwrap_or(root);
    for full in on_branch(&root, ignore) {
        match cands.iter_mut().find(|c| c.full == full) {
            Some(c) => c.on_branch = true,
            None => {
                let Ok(rel) = full.strip_prefix(&dir) else { continue };
                cands.push(Cand {
                    rel: rel.to_string_lossy().into_owned(),
                    at: std::fs::metadata(&full).and_then(|m| m.modified()).ok(),
                    full,
                    mark: None,
                    wrote: None,
                    branch: None,
                    on_branch: true,
                    copies: Vec::new(),
                    tab: 0,
                    quiet: false,
                });
            }
        }
    }
}

/// One file per path: `own` (the picker's checkout, in order) and
/// `others` (changed and new in the other worktrees, newest first) folded
/// by their path inside the checkout. The copy shown is its own where it
/// has one, else the newest elsewhere; the rest are its `copies`, those
/// with the same text as one kept left out.
pub fn fold(own: Vec<Cand>, others: Vec<Cand>) -> Vec<Cand> {
    let mut by_rel: std::collections::BTreeMap<String, Vec<Cand>> = Default::default();
    let mut order: Vec<String> = Vec::new();
    for c in others {
        if !by_rel.contains_key(&c.rel) {
            order.push(c.rel.clone());
        }
        by_rel.entry(c.rel.clone()).or_default().push(c);
    }
    let mut out = Vec::new();
    for c in own {
        let rest = by_rel.remove(&c.rel).unwrap_or_default();
        out.push(one_of(Some(c), rest));
    }
    for rel in order {
        if let Some(rest) = by_rel.remove(&rel) {
            out.push(one_of(None, rest));
        }
    }
    out
}

/// The copy to show of one path, with the others that differ as its
/// `copies`.
fn one_of(own: Option<Cand>, others: Vec<Cand>) -> Cand {
    let mut all: Vec<Cand> = Vec::new();
    all.extend(own);
    all.extend(others);
    let mut kept: Vec<Cand> = Vec::new();
    for c in all {
        if !kept.iter().any(|k| same(&k.full, &c.full)) {
            kept.push(c);
        }
    }
    let mut first = kept.remove(0);
    first.copies = kept;
    first
}

/// Whether the files at `a` and `b` hold the same bytes.
pub fn same(a: &Path, b: &Path) -> bool {
    let len = |p: &Path| std::fs::metadata(p).map(|m| m.len()).ok();
    if a == b {
        return true;
    }
    match (len(a), len(b)) {
        (Some(x), Some(y)) if x == y => std::fs::read(a).ok() == std::fs::read(b).ok(),
        _ => false,
    }
}

/// Every copy of the file at `path` across its project's worktrees whose
/// text differs, itself among them, each with its checkout's branch, in
/// the order git lists the worktrees. Just itself where there are none.
pub fn copies_of(path: &Path) -> Vec<(PathBuf, String)> {
    let Some(dir) = path.parent() else {
        return Vec::new();
    };
    let Some(top) = crate::git::toplevel(dir) else {
        return Vec::new();
    };
    let top = std::fs::canonicalize(&top).unwrap_or(top);
    let Ok(rel) = path.strip_prefix(&top) else {
        return Vec::new();
    };
    let list = git(dir, &["worktree", "list", "--porcelain", "-z"]).unwrap_or_default();
    let mut ring: Vec<(PathBuf, String)> = Vec::new();
    for (wt, branch) in worktrees(&list) {
        let wt = std::fs::canonicalize(&wt).unwrap_or(wt);
        let p = wt.join(rel);
        let me = wt == top;
        if !me && !p.is_file() {
            continue;
        }
        let p = if me { path.to_path_buf() } else { p };
        if me || !ring.iter().any(|(k, _)| same(k, &p)) {
            if me {
                // Itself stays, whatever copy it matches.
                ring.retain(|(k, _)| !same(k, &p));
            }
            ring.push((p, branch));
        }
    }
    if ring.len() < 2 { Vec::new() } else { ring }
}

/// The most files taken from the other worktrees together.
const MOST_ELSEWHERE: usize = 200;

/// The changed and new markdown files of the worktrees of `dir`'s project
/// other than `dir`'s own, and those their branches added or changed
/// (`on_branch`), newest first, each with its branch.
pub fn elsewhere(dir: &Path, ignore: &Ignore) -> Vec<Cand> {
    let Some(own) = crate::git::toplevel(dir) else {
        return Vec::new();
    };
    let own = std::fs::canonicalize(&own).unwrap_or(own);
    let list = git(dir, &["worktree", "list", "--porcelain", "-z"]).unwrap_or_default();
    let mut out = Vec::new();
    for (path, branch) in worktrees(&list) {
        let path = std::fs::canonicalize(&path).unwrap_or(path);
        if path == own || !path.is_dir() {
            continue;
        }
        let status = git(&path, &["status", "--porcelain", "-z", "--untracked-files=all"]).unwrap_or_default();
        let committed = on_branch(&path, ignore);
        let marked: Vec<(String, Option<Mark>)> = status_marks(&status)
            .into_iter()
            .map(|(rel, mark)| (rel, Some(mark)))
            .collect();
        let rest: Vec<(String, Option<Mark>)> = committed
            .iter()
            .filter_map(|full| full.strip_prefix(&path).ok())
            .map(|rel| (rel.to_string_lossy().into_owned(), None))
            .filter(|(rel, _)| !marked.iter().any(|(m, _)| m == rel))
            .collect();
        for (rel, mark) in marked.into_iter().chain(rest) {
            let full = path.join(&rel);
            if !markdown(&rel) || !full.is_file() {
                continue;
            }
            out.push(Cand {
                at: std::fs::metadata(&full).and_then(|m| m.modified()).ok(),
                on_branch: committed.contains(&full),
                rel,
                full,
                mark,
                wrote: None,
                branch: Some(branch.clone()),
                copies: Vec::new(),
                tab: 0,
                quiet: false,
            });
        }
    }
    out.sort_by(|a, b| b.at.cmp(&a.at).then(a.rel.cmp(&b.rel)));
    out.truncate(MOST_ELSEWHERE);
    out
}

/// The worktrees `git worktree list --porcelain -z` names: each folder and
/// its branch (the short commit where it is detached).
pub fn worktrees(list: &[u8]) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    let mut path: Option<PathBuf> = None;
    let mut branch = String::new();
    for field in list.split(|b| *b == 0) {
        let f = String::from_utf8_lossy(field);
        if f.is_empty() {
            if let Some(p) = path.take() {
                out.push((p, std::mem::take(&mut branch)));
            }
        } else if let Some(p) = f.strip_prefix("worktree ") {
            path = Some(PathBuf::from(p));
        } else if let Some(b) = f.strip_prefix("branch ") {
            branch = b.strip_prefix("refs/heads/").unwrap_or(b).to_string();
        } else if let Some(h) = f.strip_prefix("HEAD ")
            && branch.is_empty()
        {
            branch = h.chars().take(7).collect();
        }
    }
    if let Some(p) = path {
        out.push((p, branch));
    }
    out
}

/// What `git status --porcelain -z` says of each path: changed or new.
fn status_marks(status: &[u8]) -> Vec<(String, Mark)> {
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

/// Changed first, then new, then the newest; by path where those tie.
pub fn order(cands: &mut [Cand]) {
    cands.sort_by(|a, b| {
        let rank = |c: &Cand| c.mark.map_or(2, |m| m as u8);
        rank(a).cmp(&rank(b)).then(b.at.cmp(&a.at)).then(a.rel.cmp(&b.rel))
    });
}

/// `first` (files a session wrote, absolute, unread first, each with
/// whether it is unread) before the rest of `cands` (found under `dir`), marked so,
/// in their order; one not among them (outside `dir`, or ignored by git)
/// is added, by its path from `dir` where it is under it, else whole.
pub fn put_first(cands: &mut Vec<Cand>, first: &[(PathBuf, bool)], dir: &Path) {
    let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let mut front = Vec::new();
    for (path, unread) in first {
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
        let rel = path
            .strip_prefix(&dir)
            .map(|r| r.to_string_lossy().into_owned())
            .unwrap_or_else(|_| rl_core::display_path(&path));
        let mut c = match cands.iter().position(|c| c.full == path) {
            Some(i) => cands.remove(i),
            None if front.iter().any(|c: &Cand| c.full == path) => continue,
            None => Cand {
                at: std::fs::metadata(&path).and_then(|m| m.modified()).ok(),
                rel,
                full: path.clone(),
                mark: None,
                wrote: None,
                branch: None,
                on_branch: false,
                copies: Vec::new(),
                tab: 0,
                quiet: false,
            },
        };
        c.wrote = Some(*unread);
        front.push(c);
    }
    front.append(cands);
    *cands = front;
}

/// git's markdown files under `dir` (a folder of the checkout at `root`),
/// with what `git status` says of each.
fn in_git(dir: &Path, root: &Path) -> Vec<(String, Option<Mark>)> {
    let listed = git(
        dir,
        &[
            "ls-files",
            "-z",
            "-co",
            "--exclude-standard",
            "--full-name",
            "--",
            "*.md",
            "*.markdown",
        ],
    )
    .unwrap_or_default();
    let status = git(dir, &["status", "--porcelain", "-z", "--untracked-files=all"]).unwrap_or_default();
    let marks = status_marks(&status);
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let mut seen = std::collections::HashSet::new();
    listed
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .filter_map(|p| {
            let full = String::from_utf8_lossy(p).into_owned();
            let rel = root.join(&full).strip_prefix(&dir).ok()?.to_string_lossy().into_owned();
            let mark = marks.iter().find(|(m, _)| *m == full).map(|(_, k)| *k);
            seen.insert(rel.clone()).then_some((rel, mark))
        })
        .filter(|(rel, _)| markdown(rel) && dir.join(rel).is_file())
        .collect()
}

/// The markdown files under `dir`, `depth` down from `base`, hidden
/// folders and `SKIP` left out.
fn walk(base: &Path, dir: &Path, depth: usize, out: &mut Vec<String>) {
    if depth > DEPTH || out.len() >= MOST {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() {
            if !name.starts_with('.') && !SKIP.contains(&name.as_str()) {
                walk(base, &e.path(), depth + 1, out);
            }
        } else if markdown(&name)
            && let Ok(rel) = e.path().strip_prefix(base)
        {
            out.push(rel.to_string_lossy().into_owned());
            if out.len() >= MOST {
                return;
            }
        }
    }
}

/// Whether `q`'s letters come in `path` in order, case aside.
pub fn matches(path: &str, q: &str) -> bool {
    let mut p = path.chars().flat_map(char::to_lowercase);
    q.chars().flat_map(char::to_lowercase).all(|c| p.any(|x| x == c))
}

/// A path's file name and its folder (`·` for the checkout's root).
pub fn split_rel(rel: &str) -> (&str, &str) {
    match rel.rfind('/') {
        Some(i) => (&rel[i + 1..], &rel[..i]),
        None => (rel, "·"),
    }
}

/// Which characters of `text` the letters of `q` fall on, first come
/// first taken, case aside; none where `q` is empty or doesn't match.
pub fn hits_in(text: &str, q: &str) -> Option<Vec<bool>> {
    let mut want = q.chars().flat_map(char::to_lowercase).peekable();
    want.peek()?;
    let mut out = Vec::new();
    for c in text.chars() {
        let hit = want.peek().is_some_and(|w| c.to_lowercase().any(|l| l == *w));
        if hit {
            want.next();
        }
        out.push(hit);
    }
    want.peek().is_none().then_some(out)
}

/// `s` in `w` columns, cut in the middle (`…` where it is cut), so both
/// ends of a folder stay.
pub fn fit_mid(s: &str, w: usize) -> String {
    if width(s) <= w {
        return s.to_string();
    }
    if w < 3 {
        return fit_left(s, w);
    }
    let chars: Vec<char> = s.chars().collect();
    let keep = w - 1;
    let (head, tail) = (keep / 2, keep - keep / 2);
    let mut out: String = chars[..head.min(chars.len())].iter().collect();
    out.push('…');
    out.extend(&chars[chars.len().saturating_sub(tail)..]);
    out
}

/// `text` in `base`, the characters `hits` marks in `hi`.
fn lit(text: &str, hits: Option<&[bool]>, base: Style, hi: Style) -> Vec<Span<'static>> {
    let Some(hits) = hits else {
        return vec![Span::styled(text.to_string(), base)];
    };
    let mut out: Vec<Span<'static>> = Vec::new();
    let mut run = String::new();
    let mut on = false;
    for (c, &h) in text.chars().zip(hits.iter().chain(std::iter::repeat(&false))) {
        if h != on && !run.is_empty() {
            out.push(Span::styled(std::mem::take(&mut run), if on { hi } else { base }));
        }
        on = h;
        run.push(c);
    }
    if !run.is_empty() {
        out.push(Span::styled(run, if on { hi } else { base }));
    }
    out
}

/// `s` in `w` columns, cut from the left (`…` where it is cut).
pub fn fit_left(s: &str, w: usize) -> String {
    if width(s) <= w {
        return s.to_string();
    }
    let mut out: Vec<char> = Vec::new();
    let mut used = 1;
    for c in s.chars().rev() {
        let cw = width(&c.to_string());
        if used + cw > w {
            break;
        }
        used += cw;
        out.push(c);
    }
    std::iter::once('…').chain(out.into_iter().rev()).collect()
}

/// The picker, while it is open.
pub struct Picker {
    /// The project's folder, and what the list calls it.
    pub folder: PathBuf,
    pub name: String,
    /// The branch the folder's checkout is on.
    pub branch: Option<String>,
    /// Opened for no session in particular: every checkout's files
    /// together, newest first, in no groups.
    pub mixed: bool,
    /// The files, once found.
    pub cands: Option<Vec<Cand>>,
    pub line: line::Line,
    /// The cursor, among those the filter leaves.
    pub at: usize,
    /// The files whose other copies are listed under them (`→`).
    pub open: std::collections::BTreeSet<usize>,
    /// The session the reader's notes go to.
    pub target: Option<String>,
    /// What that session wrote, to put first (`put_first`).
    pub first: Vec<(PathBuf, bool)>,
    pub top: Cell<usize>,
    /// Where its rows were drawn, for the mouse: their area, and which of
    /// the shown files each row is (none for a group's heading).
    pub hit: RefCell<(Rect, Vec<Option<usize>>)>,
    /// `reader.groups`: the tabs, where there are groups to show.
    pub groups: Groups,
    /// The tab chosen: a group, or none for `all`. One with no file in it
    /// is passed over for `all` (`tab`).
    pub tab: Option<usize>,
    /// Where the tabs were drawn on the title's line, for the mouse: its
    /// row, and each tab's columns.
    pub tab_hit: RefCell<(u16, Vec<TabAt<u16>>)>,
}

/// Each file of `cands` (found under `dir`), and its copies, put in its
/// group of `groups` by its path under its checkout's root.
pub fn place(cands: &mut [Cand], groups: &Groups, dir: &Path) {
    let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let root = crate::git::toplevel(&dir).map(|r| std::fs::canonicalize(&r).unwrap_or(r));
    fn one(c: &mut Cand, groups: &Groups, root: Option<&Path>) {
        let rel = root
            .and_then(|r| c.full.strip_prefix(r).ok())
            .map(|r| r.to_string_lossy().into_owned())
            .unwrap_or_else(|| c.rel.clone());
        c.tab = groups.of(&rel);
        c.quiet = groups.quiet(c.tab);
        for k in &mut c.copies {
            one(k, groups, root);
        }
    }
    for c in cands {
        one(c, groups, root.as_deref());
    }
}

impl Picker {
    /// Whether the file `c` is one the filter leaves.
    fn kept(&self, c: &Cand) -> bool {
        let q = self.line.text().trim();
        let on_branch = |c: &Cand| c.branch.as_deref().is_some_and(|b| matches(b, q));
        matches(&c.rel, q) || on_branch(c) || c.copies.iter().any(on_branch)
    }

    /// How many files each group holds (`rest` the last): all of them
    /// where `filtered` is false, else those the filter leaves.
    pub fn counts(&self, filtered: bool) -> Vec<usize> {
        let mut n = vec![0; self.groups.len()];
        for c in self.cands.as_deref().unwrap_or_default() {
            if (!filtered || self.kept(c))
                && let Some(x) = n.get_mut(c.tab)
            {
                *x += 1;
            }
        }
        n
    }

    /// The tabs to show, `all` (none) first, then each group with a file
    /// in it; none where there are no groups to show.
    pub fn tabs(&self) -> Vec<Option<usize>> {
        if !self.groups.any() {
            return Vec::new();
        }
        let n = self.counts(false);
        std::iter::once(None)
            .chain((0..n.len()).filter(|&g| n[g] > 0).map(Some))
            .collect()
    }

    /// The tab shown: the one chosen, else `all` where it has no file.
    pub fn tab(&self) -> Option<usize> {
        self.tab.filter(|t| self.tabs().contains(&Some(*t)))
    }

    /// `tab` (`by` 1) or `shift+tab` (-1): the next tab, round.
    pub fn cycle(&mut self, by: isize) {
        let tabs = self.tabs();
        if tabs.is_empty() {
            return;
        }
        let now = tabs.iter().position(|t| *t == self.tab()).unwrap_or(0);
        let next = (now as isize + by).rem_euclid(tabs.len() as isize) as usize;
        self.choose(tabs[next]);
    }

    /// `t` the tab shown, the cursor at its top.
    pub fn choose(&mut self, t: Option<usize>) {
        self.tab = t;
        self.at = 0;
        self.top.set(0);
    }

    /// The name of the tab chosen, to remember.
    pub fn tab_name(&self) -> Option<String> {
        self.tab.map(|t| self.groups.name(t).to_string())
    }

    /// The files the filter leaves in the tab shown, by their place in
    /// `cands`, each followed by its copies where it is open (the copy's
    /// place in `copies`).
    pub fn shown(&self) -> Vec<(usize, Option<usize>)> {
        let q = self.line.text().trim();
        let cands = self.cands.as_deref().unwrap_or_default();
        let tab = self.tab();
        let mut kept: Vec<usize> = (0..cands.len())
            .filter(|&i| tab.is_none_or(|t| cands[i].tab == t) && self.kept(&cands[i]))
            .collect();
        // Within a group, a match in the file's name before one only in
        // its folder (or branch).
        if !q.is_empty() {
            kept.sort_by_key(|&i| (group(&cands[i]), !matches(split_rel(&cands[i].rel).0, q)));
        }
        let mut out = Vec::new();
        for i in kept {
            out.push((i, None));
            if self.open.contains(&i) {
                out.extend((0..cands[i].copies.len()).map(|j| (i, Some(j))));
            }
        }
        out
    }

    /// The file (or copy) at `(i, j)`.
    pub fn cand(&self, (i, j): (usize, Option<usize>)) -> Option<&Cand> {
        let c = self.cands.as_ref()?.get(i)?;
        match j {
            Some(j) => c.copies.get(j),
            None => Some(c),
        }
    }

    /// `→`: the copies of the file under the cursor listed under it; `←`:
    /// folded again, the cursor back on it.
    fn unfold(&mut self, open: bool) {
        let Some(&(i, j)) = self.shown().get(self.at) else {
            return;
        };
        if open {
            if j.is_none() && self.cand((i, None)).is_some_and(|c| !c.copies.is_empty()) {
                self.open.insert(i);
            }
        } else if self.open.remove(&i) {
            self.at = self.shown().iter().position(|&s| s == (i, None)).unwrap_or(0);
        }
    }

    fn step(&mut self, by: isize) {
        let n = self.shown().len();
        self.at = self.at.saturating_add_signed(by).min(n.saturating_sub(1));
    }
}

/// What a search for files came to: the folder, and the files.
pub type Found = (PathBuf, Vec<Cand>);

/// What a row's session wrote, unread first, each with whether it is, for
/// the picker to put first.
pub fn written(r: &crate::sources::Row) -> Vec<(PathBuf, bool)> {
    r.docs
        .iter()
        .flat_map(|d| &d.files)
        .map(|f| (f.path.clone(), f.state.unread()))
        .collect()
}

impl App {
    /// `ctrl+p`, or `/open` alone: the picker over the project of the row
    /// under the cursor, its files asked for off the list's thread.
    pub(in crate::tui) fn open_picker(&mut self) {
        let folder = self.reading_folder();
        let (target, first) = match self.selected() {
            Some(crate::rows::Line::Session(r)) => (Some(r.key.clone()), written(r)),
            _ => (None, Vec::new()),
        };
        self.open_picker_in(folder, target, first);
    }

    /// The picker over `folder`, its notes going to the row `target`, the
    /// files `first` before the rest.
    pub(in crate::tui) fn open_picker_in(
        &mut self,
        folder: PathBuf,
        target: Option<String>,
        first: Vec<(PathBuf, bool)>,
    ) {
        let name = Names::new(&self.config.list.names)
            .workspace(&crate::git::project(&folder).unwrap_or_else(|| folder.clone()));
        let branch = crate::git::checkout(&folder)
            .map(|c| c.head().to_string())
            .filter(|b| !b.is_empty());
        self.peek = None;
        self.help = false;
        let mixed = target.is_none();
        let groups = self.ignore.groups.clone();
        let tab = self
            .pick_tab
            .as_deref()
            .and_then(|n| (0..groups.len()).find(|&g| groups.name(g) == n));
        self.picker = Some(Picker {
            folder: folder.clone(),
            name,
            branch,
            mixed,
            cands: None,
            line: line::Line::default(),
            at: 0,
            open: Default::default(),
            target,
            first,
            top: Cell::new(0),
            hit: RefCell::default(),
            groups,
            tab,
            tab_hit: RefCell::default(),
        });
        let ignore = self.ignore.clone();
        self.picks.spawn_blocking(move || {
            let c = found(&folder, !mixed, &ignore);
            (folder, c)
        });
    }

    /// Files found: the picker's, where it is still open on that folder.
    pub(in crate::tui) fn picked(&mut self, (folder, cands): Found) {
        if let Some(p) = self.picker.as_mut().filter(|p| p.folder == folder) {
            let mut cands = cands;
            put_first(&mut cands, &p.first, &folder);
            place(&mut cands, &p.groups, &folder);
            if !p.mixed {
                rank_order(&mut cands);
            }
            p.cands = Some(cands);
            p.at = 0;
        }
    }

    /// Waits for the files asked for, and takes them.
    #[cfg(test)]
    pub async fn pick_wait(&mut self) {
        while let Some(r) = self.picks.join_next().await {
            if let Ok(f) = r {
                self.picked(f);
            }
        }
    }

    /// The file under the picker's cursor in the reader.
    fn pick_open(&mut self, at: usize) {
        let Some(p) = self.picker.take() else { return };
        let Some(full) = p.shown().get(at).and_then(|&s| p.cand(s)).map(|c| c.full.clone()) else {
            self.picker = Some(p);
            return;
        };
        self.open_file(full, &p.folder, p.target);
    }

    /// A key while the picker is open: typing filters, the arrows (and
    /// `ctrl+j`/`ctrl+k`) move, `tab`/`shift+tab` switch the group's tab,
    /// `enter` opens, `esc` goes back.
    pub(in crate::tui) fn picker_key(&mut self, k: KeyEvent) {
        let back = self.config.keys.back;
        let Some(p) = self.picker.as_mut() else { return };
        let ctrl = k.modifiers == KeyModifiers::CONTROL;
        if back.is(&k) {
            return self.picker_back();
        }
        match k.code {
            KeyCode::Enter => {
                let at = p.at;
                self.pick_open(at);
            }
            KeyCode::Down => p.step(1),
            KeyCode::Up => p.step(-1),
            KeyCode::Right => p.unfold(true),
            KeyCode::Left => p.unfold(false),
            KeyCode::Char('j') if ctrl => p.step(1),
            KeyCode::Char('k') if ctrl => p.step(-1),
            KeyCode::PageDown => p.step(10),
            KeyCode::PageUp => p.step(-10),
            KeyCode::Tab | KeyCode::BackTab if !p.tabs().is_empty() => {
                p.cycle(if k.code == KeyCode::Tab { 1 } else { -1 });
                self.pick_tab = p.tab_name();
            }
            _ => {
                if p.line.key(&k) == line::Act::Typing {
                    p.at = 0;
                }
            }
        }
    }

    /// The wheel moves the picker's cursor; a click opens the file clicked,
    /// or shows the tab clicked.
    pub(in crate::tui) fn picker_mouse(&mut self, m: MouseEvent) {
        let Some(p) = self.picker.as_mut() else { return };
        let (area, rows) = p.hit.borrow().clone();
        if m.kind == MouseEventKind::Down(MouseButton::Left) {
            let (y, tabs) = p.tab_hit.borrow().clone();
            if m.row == y
                && let Some(&(_, _, t)) = tabs.iter().find(|(a, b, _)| m.column >= *a && m.column < *b)
            {
                p.choose(t);
                self.pick_tab = p.tab_name();
                return;
            }
        }
        match m.kind {
            MouseEventKind::ScrollDown => p.step(1),
            MouseEventKind::ScrollUp => p.step(-1),
            MouseEventKind::Down(MouseButton::Left) => {
                let inside = m.column >= area.x
                    && m.column < area.x + area.width
                    && m.row >= area.y
                    && m.row < area.y + area.height;
                if let Some(&Some(at)) = rows.get(m.row.wrapping_sub(area.y) as usize).filter(|_| inside) {
                    // A click on `+N` lists the copies (or folds them).
                    let on_more = m.column + 6 >= area.x + area.width;
                    let s = p.shown().get(at).copied();
                    let has = s.and_then(|s| p.cand(s)).is_some_and(|c| !c.copies.is_empty());
                    match s {
                        Some((i, None)) if on_more && has => {
                            if !p.open.remove(&i) {
                                p.open.insert(i);
                            }
                            p.at = at;
                        }
                        _ => self.pick_open(at),
                    }
                }
            }
            _ => {}
        }
    }

    /// The picker in a box over the list's `area`.
    pub(in crate::tui) fn draw_picker(&self, f: &mut Frame, area: Rect) {
        let Some(p) = &self.picker else { return };
        let w = area.width.saturating_sub(4).min(100);
        let h = area.height.saturating_sub(2).max(3);
        if w < 20 {
            return;
        }
        let boxed = Rect {
            x: area.x + (area.width - w) / 2,
            y: area.y + 1,
            width: w,
            height: h.min(area.height),
        };
        let inner_w = (w - 2) as usize;
        let rows_h = (boxed.height as usize).saturating_sub(3);
        let mut lines = Vec::new();
        let mut filter = vec![Span::styled(" ⌕ ", theme::accent())];
        filter.extend(theme::with_caret(p.line.text(), p.line.cursor(), Default::default()));
        if p.line.is_empty() {
            filter.push(Span::styled(" type to filter", theme::dim()));
            if !p.tabs().is_empty() {
                filter.push(Span::styled(" · tab for groups", theme::dim()));
            }
        }
        lines.push(Line::from(filter));
        let shown = p.shown();
        // Room for the other worktrees' heading.
        let top = viewport(shown.len(), rows_h.saturating_sub(1).max(1), p.at, p.top.get());
        p.top.set(top);
        let mut hits = Vec::new();
        match &p.cands {
            None => lines.push(Line::styled(" looking…", theme::dim())),
            Some(c) if c.is_empty() => {
                lines.push(Line::styled(format!(" no markdown files in {}", p.name), theme::dim()));
            }
            Some(_) if shown.is_empty() => lines.push(Line::styled(" nothing matches", theme::dim())),
            Some(c) => {
                let now = Timestamp::now();
                let own = p.branch.as_deref().unwrap_or(&p.name);
                let q = p.line.text().trim();
                // The names' column: as wide as the longest shown, within
                // bounds, so the names line up and the folders after them.
                let longest = shown
                    .iter()
                    .skip(top)
                    .take(rows_h)
                    .filter_map(|&s| p.cand(s))
                    .map(|c| width(split_rel(&c.rel).0) + 2)
                    .max()
                    .unwrap_or(12);
                let name_w = longest.clamp(12, (inner_w / 2).clamp(12, 36));
                // The marks' column.
                let lead = 13;
                let hi = theme::accent().add_modifier(ratatui::style::Modifier::BOLD);
                for (at, &(i, j)) in shown.iter().enumerate().skip(top) {
                    let Some(cand) = p.cand((i, j)) else { continue };
                    let g = group(&c[i]);
                    let before = at.checked_sub(1).map(|b| group(&c[shown[b].0]));
                    // The other worktrees' files under a heading of their
                    // own, after the session's.
                    if !p.mixed && j.is_none() && g == 1 && before != Some(1) && hits.len() < rows_h {
                        lines.push(Line::styled(" ── other worktrees ──", theme::dim()));
                        hits.push(None);
                    }
                    if hits.len() >= rows_h {
                        break;
                    }
                    let mark = match (cand.wrote, cand.mark) {
                        (Some(true), _) if cand.quiet => Span::styled(" ▤ read me   ", theme::dim()),
                        (Some(true), _) => Span::styled(" ▤ read me   ", Style::default().fg(theme::ROSE)),
                        (Some(false), _) => Span::styled(" ▤ wrote     ", theme::accent()),
                        (_, Some(Mark::Changed)) => Span::styled(" ● changed   ", theme::needs()),
                        (_, Some(Mark::New)) => Span::styled(" ● new       ", theme::accent()),
                        (_, None) if cand.on_branch => Span::styled(" ▤ on branch ", theme::dim()),
                        (_, None) => Span::raw("             "),
                    };
                    let age = cand
                        .at
                        .and_then(|t| Timestamp::try_from(t).ok())
                        .map(|t| rl_core::time::fmt_age(t, now))
                        .unwrap_or_default();
                    let mut tail = match &cand.branch {
                        Some(b) => format!("⎇ {}  {age}", fit_left(b, 20)),
                        None if j.is_some() => format!("⎇ {own}  {age}"),
                        None => age,
                    };
                    if j.is_none() && !cand.copies.is_empty() {
                        let arrow = if p.open.contains(&i) { "▾" } else { "▸" };
                        tail = format!("{tail}  +{} {arrow}", cand.copies.len());
                    }
                    let (name, folder) = split_rel(&cand.rel);
                    let name = match j {
                        Some(_) => format!("↳ {name}"),
                        None => name.to_string(),
                    };
                    // The letters typed, lit where they fall: in the name
                    // where it matches alone, else across the folder and
                    // name.
                    let (name_hits, folder_hits) = match (hits_in(split_rel(&cand.rel).0, q), j) {
                        (_, Some(_)) => (None, None),
                        (Some(h), None) => (Some(h), None),
                        (None, None) => match hits_in(&cand.rel, q) {
                            Some(h) if folder != "·" => {
                                let n = folder.chars().count();
                                (Some(h[n + 1..].to_vec()), Some(h[..n].to_vec()))
                            }
                            h => (h, None),
                        },
                    };
                    let shown_name = fit_left(&name, name_w.saturating_sub(1));
                    let name_cut = shown_name != name;
                    let mut spans = vec![mark];
                    spans.extend(lit(
                        &shown_name,
                        name_hits.as_deref().filter(|_| !name_cut),
                        theme::name(),
                        hi,
                    ));
                    spans.push(Span::raw(" ".repeat(name_w.saturating_sub(width(&shown_name)))));
                    let room = inner_w.saturating_sub(lead + name_w + width(&tail) + 2);
                    let shown_folder = fit_mid(folder, room);
                    let folder_cut = shown_folder != folder;
                    spans.extend(lit(
                        &shown_folder,
                        folder_hits.as_deref().filter(|_| !folder_cut),
                        theme::dim(),
                        hi,
                    ));
                    let pad = inner_w.saturating_sub(lead + name_w + width(&shown_folder) + width(&tail) + 1);
                    spans.push(Span::raw(" ".repeat(pad)));
                    spans.push(Span::styled(format!("{tail} "), theme::dim()));
                    let mut l = Line::from(spans);
                    if at == p.at {
                        l = l.style(theme::selected());
                    }
                    lines.push(l);
                    hits.push(Some(at));
                }
            }
        }
        *p.hit.borrow_mut() = (
            Rect {
                x: boxed.x + 1,
                y: boxed.y + 2,
                width: boxed.width.saturating_sub(2),
                height: hits.len() as u16,
            },
            hits,
        );
        let head = match &p.branch {
            Some(b) => format!(" open · {} ⎇ {b} ", p.name),
            None => format!(" open · {} ", p.name),
        };
        // The tabs after it, in what the title's line has left.
        let room = (w as usize).saturating_sub(2 + width(&head));
        let (tabs, at) = tab_spans(&title_tabs(p), room);
        let x0 = boxed.x + 1 + width(&head) as u16;
        *p.tab_hit.borrow_mut() = (
            boxed.y,
            at.into_iter()
                .map(|(a, b, t)| (x0 + a as u16, x0 + b as u16, t))
                .collect(),
        );
        let mut title = vec![Span::styled(head, theme::dim())];
        title.extend(tabs);
        f.render_widget(Clear, boxed);
        f.render_widget(
            Paragraph::new(lines).block(Block::bordered().title(Line::from(title)).border_style(theme::dim())),
            boxed,
        );
    }
}

/// A tab for the title: its group (none: `all`), its name, how many files
/// the filter leaves in it, and whether it is the one shown.
pub type TitleTab = (Option<usize>, String, usize, bool);

/// Where a tab was drawn: its first column, the one past its last, and its
/// group (none: `all`).
pub type TabAt<T> = (T, T, Option<usize>);

/// The picker's tabs for its title; none where there are no groups.
pub fn title_tabs(p: &Picker) -> Vec<TitleTab> {
    let n = p.counts(true);
    let shown = p.tab();
    p.tabs()
        .into_iter()
        .map(|t| {
            let (name, count) = match t {
                None => (crate::config::ALL.to_string(), n.iter().sum()),
                Some(g) => (p.groups.name(g).to_string(), n[g]),
            };
            (t, name, count, t == shown)
        })
        .collect()
}

/// `tabs` drawn in `room` columns, `all 9 │ plans 3 │ rest 6`, the one
/// shown lit; where that does not fit, without their counts, then only the
/// one shown (`◂ plans ▸`), cut as need be; nothing in less than 4. And
/// each tab's columns from the start, for the mouse.
pub fn tab_spans(tabs: &[TitleTab], room: usize) -> (Vec<Span<'static>>, Vec<TabAt<usize>>) {
    const SEP: &str = " │ ";
    if tabs.is_empty() || room < 4 {
        return (Vec::new(), Vec::new());
    }
    let full = |counts: bool| -> Vec<(String, Option<usize>, bool)> {
        tabs.iter()
            .map(|(t, name, n, on)| {
                let label = if counts { format!("{name} {n}") } else { name.clone() };
                (label, *t, *on)
            })
            .collect()
    };
    let wide = |ls: &[(String, Option<usize>, bool)]| {
        ls.iter().map(|(l, _, _)| width(l)).sum::<usize>() + width(SEP) * ls.len().saturating_sub(1) + 2
    };
    let mut labels = full(true);
    if wide(&labels) > room {
        labels = full(false);
    }
    if wide(&labels) > room {
        labels.retain(|(_, _, on)| *on);
        if let Some(l) = labels.first_mut() {
            l.0 = fit_left(&format!("◂ {} ▸", l.0), room - 2);
        }
    }
    let mut spans = vec![Span::raw(" ")];
    let mut at = Vec::new();
    let mut x = 1;
    for (k, (label, t, on)) in labels.into_iter().enumerate() {
        if k > 0 {
            spans.push(Span::styled(SEP, theme::dim()));
            x += width(SEP);
        }
        let w = width(&label);
        at.push((x, x + w, t));
        x += w;
        let style = if on {
            theme::accent().add_modifier(ratatui::style::Modifier::BOLD)
        } else {
            theme::dim()
        };
        spans.push(Span::styled(label, style));
    }
    spans.push(Span::raw(" "));
    (spans, at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn git_in(dir: &Path, args: &[&str]) {
        let st = Command::new("git").arg("-C").arg(dir).args(args).status().unwrap();
        assert!(st.success());
    }

    fn touch(p: &Path, secs_ago: u64) {
        std::fs::File::options()
            .write(true)
            .open(p)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(secs_ago))
            .unwrap();
    }

    #[test]
    fn in_git_the_changed_and_new_come_first_then_the_newest_and_ignored_ones_never() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        git_in(&dir, &["init", "-q", "-b", "trunk"]);
        git_in(&dir, &["config", "user.email", "t@example.com"]);
        git_in(&dir, &["config", "user.name", "t"]);
        git_in(&dir, &["config", "commit.gpgsign", "false"]);
        std::fs::create_dir_all(dir.join("docs")).unwrap();
        for f in ["old.md", "recent.md", "docs/edited.md", "notes.txt"] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        std::fs::write(dir.join(".gitignore"), "build/\n").unwrap();
        git_in(&dir, &["add", "."]);
        git_in(&dir, &["commit", "-q", "-m", "one"]);
        std::fs::write(dir.join("docs/edited.md"), "changed").unwrap();
        std::fs::create_dir_all(dir.join("build")).unwrap();
        std::fs::write(dir.join("build/out.md"), "x").unwrap();
        std::fs::write(dir.join("fresh.markdown"), "x").unwrap();
        touch(&dir.join("old.md"), 3600);
        touch(&dir.join("recent.md"), 60);
        let c = candidates(&dir);
        let rels: Vec<&str> = c.iter().map(|c| c.rel.as_str()).collect();
        assert_eq!(rels, ["docs/edited.md", "fresh.markdown", "recent.md", "old.md"]);
        assert_eq!(c[0].mark, Some(Mark::Changed));
        assert_eq!(c[1].mark, Some(Mark::New));
        assert_eq!(c[2].mark, None);
        // From a folder inside the checkout, under it.
        let sub = candidates(&dir.join("docs"));
        assert_eq!(sub.iter().map(|c| c.rel.as_str()).collect::<Vec<_>>(), ["edited.md"]);
    }

    #[test]
    fn outside_git_the_folder_is_walked_a_few_levels_skipping_hidden_and_build_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        for d in ["a/b/c/d", ".hidden", "node_modules/x", "target"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        for f in [
            "top.md",
            "a/b/c/d/deep.md",
            ".hidden/no.md",
            "node_modules/x/no.md",
            "target/no.md",
        ] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        std::fs::create_dir_all(dir.join("a/b/c/d/e/f")).unwrap();
        std::fs::write(dir.join("a/b/c/d/e/f/too-deep.md"), "x").unwrap();
        touch(&dir.join("top.md"), 10);
        touch(&dir.join("a/b/c/d/deep.md"), 100);
        let c = candidates(&dir);
        assert_eq!(
            c.iter().map(|c| c.rel.as_str()).collect::<Vec<_>>(),
            ["top.md", "a/b/c/d/deep.md"]
        );
    }

    #[test]
    fn what_the_session_wrote_comes_first_unread_first_and_one_outside_is_added() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        let c = |rel: &str| Cand {
            rel: rel.into(),
            full: dir.join(rel),
            mark: None,
            at: None,
            wrote: None,
            branch: None,
            on_branch: false,
            copies: Vec::new(),
            tab: 0,
            quiet: false,
        };
        let mut cands = vec![c("a.md"), c("docs/PLAN.md"), c("notes.md")];
        let first = vec![
            (dir.join("docs/PLAN.md"), true),
            (PathBuf::from("/elsewhere/x.md"), false),
            (dir.join("notes.md"), false),
        ];
        put_first(&mut cands, &first, &dir);
        let got: Vec<(&str, Option<bool>)> = cands.iter().map(|c| (c.rel.as_str(), c.wrote)).collect();
        assert_eq!(
            got,
            [
                ("docs/PLAN.md", Some(true)),
                ("/elsewhere/x.md", Some(false)),
                ("notes.md", Some(false)),
                ("a.md", None)
            ]
        );
        // One outside the project is opened by its whole path.
        assert_eq!(cands[1].full, Path::new("/elsewhere/x.md"));
    }

    #[test]
    fn the_worktree_list_names_each_folder_and_its_branch() {
        let list = b"worktree /r/main\0HEAD 0123456789abcdef\0branch refs/heads/trunk\0\0\
worktree /r/wt\0HEAD fedcba9876543210\0detached\0\0";
        assert_eq!(
            worktrees(list),
            [
                (PathBuf::from("/r/main"), "trunk".to_string()),
                (PathBuf::from("/r/wt"), "fedcba9".to_string())
            ]
        );
    }

    #[test]
    fn a_worktree_lists_its_own_changes_then_the_other_worktrees_then_its_own_rest() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let main = root.join("main");
        std::fs::create_dir_all(&main).unwrap();
        git_in(&main, &["init", "-q", "-b", "trunk"]);
        git_in(&main, &["config", "user.email", "t@example.com"]);
        git_in(&main, &["config", "user.name", "t"]);
        git_in(&main, &["config", "commit.gpgsign", "false"]);
        std::fs::write(main.join("README.md"), "x").unwrap();
        std::fs::write(main.join("plan.md"), "x").unwrap();
        git_in(&main, &["add", "."]);
        git_in(&main, &["commit", "-q", "-m", "one"]);
        let a = root.join("a");
        let b = root.join("b");
        git_in(&main, &["worktree", "add", "-q", "-b", "feat-a", a.to_str().unwrap()]);
        git_in(&main, &["worktree", "add", "-q", "-b", "feat-b", b.to_str().unwrap()]);
        // Its own: a changed plan. Elsewhere: a new spec in b (newer), a
        // changed README in the main checkout (older), and a file that is
        // no markdown.
        std::fs::write(a.join("plan.md"), "mine").unwrap();
        std::fs::write(b.join("spec.md"), "new").unwrap();
        std::fs::write(b.join("notes.txt"), "no").unwrap();
        std::fs::write(main.join("README.md"), "changed").unwrap();
        touch(&main.join("README.md"), 600);
        touch(&b.join("spec.md"), 60);

        // A path changed the same way in two other worktrees, and left as
        // it was in its own: one row, the copies that differ under it.
        std::fs::write(b.join("README.md"), "changed").unwrap();
        touch(&b.join("README.md"), 900);

        // A session in `a`: its own checkout's files first (changed before
        // the rest), each path once, then what is only elsewhere.
        let got = found(&a, true, &Ignore::default());
        let view: Vec<(&str, Option<&str>, u8, usize)> = got
            .iter()
            .map(|c| (c.rel.as_str(), c.branch.as_deref(), group(c), c.copies.len()))
            .collect();
        assert_eq!(
            view,
            [
                ("plan.md", None, 0, 0),
                ("README.md", None, 0, 1),
                ("spec.md", Some("feat-b"), 1, 0),
            ],
            "one row per path, its own first"
        );
        assert_eq!(got[2].full, b.join("spec.md"));
        assert_eq!(got[2].mark, Some(Mark::New));
        // Its own README is shown; the changed one is a copy (b's has the
        // same text as trunk's, so it is not another).
        assert_eq!(got[1].full, a.join("README.md"));
        assert_eq!(got[1].copies[0].full, main.join("README.md"));
        assert_eq!(got[1].copies[0].branch.as_deref(), Some("trunk"));

        // A session on the main checkout: main's files first.
        let on_main: Vec<(String, Option<String>)> = found(&main, true, &Ignore::default())
            .into_iter()
            .map(|c| (c.rel, c.branch))
            .collect();
        assert_eq!(
            on_main,
            [
                ("README.md".into(), None),
                ("plan.md".into(), None),
                ("spec.md".into(), Some("feat-b".into())),
            ]
        );

        // No session in particular: every checkout's together, newest first.
        let all: Vec<String> = found(&main, false, &Ignore::default())
            .iter()
            .map(|c| c.rel.clone())
            .collect();
        assert_eq!(all, ["plan.md", "spec.md", "README.md"]);

        // The reader's copies of it: those whose text differs, in git's
        // order, itself among them.
        let ring: Vec<String> = copies_of(&a.join("README.md")).into_iter().map(|(_, b)| b).collect();
        assert_eq!(ring, ["trunk", "feat-a"]);
        assert!(copies_of(&b.join("spec.md")).is_empty(), "no copy elsewhere");

        // `→` lists a row's copies under it, `←` folds them.
        let mut p = Picker {
            folder: a.clone(),
            name: "main".into(),
            branch: Some("feat-a".into()),
            mixed: false,
            cands: Some(got),
            line: line::Line::default(),
            at: 1,
            open: Default::default(),
            target: None,
            first: Vec::new(),
            top: Cell::new(0),
            hit: RefCell::default(),
            groups: Groups::default(),
            tab: None,
            tab_hit: RefCell::default(),
        };
        p.unfold(true);
        assert_eq!(p.shown(), [(0, None), (1, None), (1, Some(0)), (2, None)]);
        p.step(1);
        assert_eq!(
            p.cand(p.shown()[p.at]).map(|c| c.full.clone()),
            Some(main.join("README.md"))
        );
        p.unfold(false);
        assert_eq!((p.shown().len(), p.at), (3, 1));
        // The session in `a` reads its own copy; one in the main checkout
        // reads the project.
        assert_eq!(crate::tui::app::own_checkout(Some(&a)), Some(a.clone()));
        assert_eq!(crate::tui::app::own_checkout(Some(&main)), None);
    }

    #[test]
    fn a_row_shows_the_name_first_and_lights_the_letters_typed() {
        assert_eq!(split_rel("docs/superpowers/plan.md"), ("plan.md", "docs/superpowers"));
        assert_eq!(split_rel("README.md"), ("README.md", "·"));
        assert_eq!(
            hits_in("plan.md", "pm"),
            Some(vec![true, false, false, false, false, true, false])
        );
        assert_eq!(hits_in("plan.md", "x"), None);
        assert_eq!(hits_in("plan.md", ""), None);
        assert_eq!(fit_mid("docs/superpowers/plans", 12), "docs/…/plans");
        assert_eq!(fit_mid("docs", 12), "docs");
    }

    #[test]
    fn a_match_in_the_name_comes_before_one_only_in_the_folder() {
        let c = |rel: &str| Cand {
            rel: rel.into(),
            full: PathBuf::from("/r").join(rel),
            mark: None,
            at: None,
            wrote: None,
            branch: None,
            on_branch: false,
            copies: Vec::new(),
            tab: 0,
            quiet: false,
        };
        let mut p = Picker {
            folder: "/r".into(),
            name: "r".into(),
            branch: None,
            mixed: false,
            cands: Some(vec![c("plans/notes.md"), c("docs/plan.md")]),
            line: line::Line::default(),
            at: 0,
            open: Default::default(),
            target: None,
            first: Vec::new(),
            top: Cell::new(0),
            hit: RefCell::default(),
            groups: Groups::default(),
            tab: None,
            tab_hit: RefCell::default(),
        };
        assert_eq!(p.shown(), [(0, None), (1, None)], "no filter: as found");
        for ch in "plan".chars() {
            p.line.key(&KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        }
        assert_eq!(p.shown(), [(1, None), (0, None)]);
    }

    #[test]
    fn the_filter_is_a_subsequence_of_the_path_case_aside() {
        assert!(matches("docs/Plan.md", "dpl"));
        assert!(matches("docs/Plan.md", "PLAN"));
        assert!(matches("docs/Plan.md", ""));
        assert!(!matches("docs/Plan.md", "nap"), "out of order");
        assert_eq!(fit_left("docs/very/long/path.md", 10), "…g/path.md");
        assert_eq!(fit_left("a.md", 10), "a.md");
    }
}
