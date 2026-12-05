//! `ctrl+p` on a row (or `/open` with nothing after it): the markdown files
//! of the checkout its session works in (its own worktree, where it has
//! one), then what changed in the project's other worktrees, in a box over
//! the list, to open one in the reader
//! without knowing its path. In a git checkout they are git's (tracked and
//! untracked, `.gitignore` kept), what `git status` says changed or is new
//! first; elsewhere the folder is walked a few levels down. The files the
//! row's session wrote come before all of them, its plans first
//! (`docs`). Found off the list's thread, so a big repository never holds a
//! key up.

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
    /// The row's session wrote it: a plan (`true`) or not.
    pub wrote: Option<bool>,
    /// The branch of the other worktree it is in; none in the picker's own.
    pub branch: Option<String>,
}

/// Where a file stands in the picker: what the session wrote and what
/// changed in its own checkout (0), what changed in the project's other
/// worktrees (1), everything else in its own (2).
pub fn group(c: &Cand) -> u8 {
    match (c.wrote, &c.branch, c.mark) {
        (Some(_), _, _) => 0,
        (None, Some(_), _) => 1,
        (None, None, Some(_)) => 0,
        (None, None, None) => 2,
    }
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
            }
        })
        .collect();
    order(&mut cands);
    cands
}

/// What the picker over `dir` offers: its own checkout's changed and new
/// files, then those of the project's other worktrees (newest first), then
/// the rest of its own.
pub fn found(dir: &Path) -> Vec<Cand> {
    let own = candidates(dir);
    let (marked, rest): (Vec<Cand>, Vec<Cand>) = own.into_iter().partition(|c| c.mark.is_some());
    let mut out = marked;
    out.extend(elsewhere(dir));
    out.extend(rest);
    out.truncate(MOST);
    out
}

/// The most files taken from the other worktrees together.
const MOST_ELSEWHERE: usize = 200;

/// The changed and new markdown files of the worktrees of `dir`'s project
/// other than `dir`'s own, newest first, each with its branch.
pub fn elsewhere(dir: &Path) -> Vec<Cand> {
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
        for (rel, mark) in status_marks(&status) {
            let full = path.join(&rel);
            if !markdown(&rel) || !full.is_file() {
                continue;
            }
            out.push(Cand {
                at: std::fs::metadata(&full).and_then(|m| m.modified()).ok(),
                rel,
                full,
                mark: Some(mark),
                wrote: None,
                branch: Some(branch.clone()),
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

/// `first` (files a session wrote, absolute, plans first, each with whether
/// it is a plan) before the rest of `cands` (found under `dir`), marked so,
/// in their order; one not among them (outside `dir`, or ignored by git)
/// is added, by its path from `dir` where it is under it, else whole.
pub fn put_first(cands: &mut Vec<Cand>, first: &[(PathBuf, bool)], dir: &Path) {
    let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let mut front = Vec::new();
    for (path, plan) in first {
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
            },
        };
        c.wrote = Some(*plan);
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
    /// The files, once found.
    pub cands: Option<Vec<Cand>>,
    pub line: line::Line,
    /// The cursor, among those the filter leaves.
    pub at: usize,
    /// The session the reader's notes go to.
    pub target: Option<String>,
    /// What that session wrote, to put first (`put_first`).
    pub first: Vec<(PathBuf, bool)>,
    pub top: Cell<usize>,
    /// Where its rows were drawn, for the mouse: their area, and which of
    /// the shown files each row is (none for a group's heading).
    pub hit: RefCell<(Rect, Vec<Option<usize>>)>,
}

impl Picker {
    /// The files the filter leaves, by their place in `cands`.
    pub fn shown(&self) -> Vec<usize> {
        let q = self.line.text().trim();
        self.cands
            .iter()
            .flatten()
            .enumerate()
            .filter(|(_, c)| matches(&c.rel, q) || c.branch.as_deref().is_some_and(|b| matches(b, q)))
            .map(|(i, _)| i)
            .collect()
    }

    fn step(&mut self, by: isize) {
        let n = self.shown().len();
        self.at = self.at.saturating_add_signed(by).min(n.saturating_sub(1));
    }
}

/// What a search for files came to: the folder, and the files.
pub type Found = (PathBuf, Vec<Cand>);

/// What a row's session wrote, plans first, for the picker to put first.
pub fn written(r: &crate::sources::Row) -> Vec<(PathBuf, bool)> {
    r.docs
        .iter()
        .flat_map(|d| &d.files)
        .map(|f| (f.path.clone(), f.plan))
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
        self.picker = Some(Picker {
            folder: folder.clone(),
            name,
            branch,
            cands: None,
            line: line::Line::default(),
            at: 0,
            target,
            first,
            top: Cell::new(0),
            hit: RefCell::default(),
        });
        self.picks.spawn_blocking(move || {
            let c = found(&folder);
            (folder, c)
        });
    }

    /// Files found: the picker's, where it is still open on that folder.
    pub(in crate::tui) fn picked(&mut self, (folder, cands): Found) {
        if let Some(p) = self.picker.as_mut().filter(|p| p.folder == folder) {
            let mut cands = cands;
            put_first(&mut cands, &p.first, &folder);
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
        let Some(&i) = p.shown().get(at) else {
            self.picker = Some(p);
            return;
        };
        let Some(full) = p.cands.as_ref().map(|c| c[i].full.clone()) else {
            return;
        };
        self.open_file(full, &p.folder, p.target);
    }

    /// A key while the picker is open: typing filters, the arrows (and
    /// `ctrl+j`/`ctrl+k`) move, `enter` opens, `esc` goes back.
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
            KeyCode::Char('j') if ctrl => p.step(1),
            KeyCode::Char('k') if ctrl => p.step(-1),
            KeyCode::PageDown => p.step(10),
            KeyCode::PageUp => p.step(-10),
            _ => {
                if p.line.key(&k) == line::Act::Typing {
                    p.at = 0;
                }
            }
        }
    }

    /// The wheel moves the picker's cursor; a click opens the file clicked.
    pub(in crate::tui) fn picker_mouse(&mut self, m: MouseEvent) {
        let Some(p) = self.picker.as_mut() else { return };
        let (area, rows) = p.hit.borrow().clone();
        match m.kind {
            MouseEventKind::ScrollDown => p.step(1),
            MouseEventKind::ScrollUp => p.step(-1),
            MouseEventKind::Down(MouseButton::Left) => {
                let inside = m.column >= area.x
                    && m.column < area.x + area.width
                    && m.row >= area.y
                    && m.row < area.y + area.height;
                if let Some(&Some(at)) = rows.get(m.row.wrapping_sub(area.y) as usize).filter(|_| inside) {
                    self.pick_open(at);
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
        }
        lines.push(Line::from(filter));
        let shown = p.shown();
        // Room for the headings of the two groups after the first.
        let top = viewport(shown.len(), rows_h.saturating_sub(2).max(1), p.at, p.top.get());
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
                for (at, &i) in shown.iter().enumerate().skip(top) {
                    let cand = &c[i];
                    let g = group(cand);
                    let before = at.checked_sub(1).map(|b| group(&c[shown[b]]));
                    if before.map_or(g > 0 && at > 0, |b| b != g) && hits.len() < rows_h {
                        let words = match g {
                            1 => " ── other worktrees ──".to_string(),
                            _ => format!(" ── {own}, everything else ──"),
                        };
                        lines.push(Line::styled(words, theme::dim()));
                        hits.push(None);
                    }
                    if hits.len() >= rows_h {
                        break;
                    }
                    let mark = match (cand.wrote, cand.mark) {
                        (Some(true), _) => Span::styled(" ▤ plan    ", Style::default().fg(theme::ROSE)),
                        (Some(false), _) => Span::styled(" ▤ wrote   ", theme::accent()),
                        (_, Some(Mark::Changed)) => Span::styled(" ● changed ", theme::needs()),
                        (_, Some(Mark::New)) => Span::styled(" ● new     ", theme::accent()),
                        (_, None) => Span::raw("           "),
                    };
                    let age = cand
                        .at
                        .and_then(|t| Timestamp::try_from(t).ok())
                        .map(|t| rl_core::time::fmt_age(t, now))
                        .unwrap_or_default();
                    let tail = match &cand.branch {
                        Some(b) => format!("⎇ {}  {age}", fit_left(b, 20)),
                        None => age,
                    };
                    let room = inner_w.saturating_sub(11 + width(&tail) + 2);
                    let path = fit_left(&cand.rel, room);
                    let pad = inner_w.saturating_sub(11 + width(&path) + width(&tail) + 1);
                    let mut l = Line::from(vec![
                        mark,
                        Span::raw(path),
                        Span::raw(" ".repeat(pad)),
                        Span::styled(format!("{tail} "), theme::dim()),
                    ]);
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
        f.render_widget(Clear, boxed);
        f.render_widget(
            Paragraph::new(lines).block(
                Block::bordered()
                    .title(match &p.branch {
                        Some(b) => format!(" open · {} ⎇ {b} ", p.name),
                        None => format!(" open · {} ", p.name),
                    })
                    .border_style(theme::dim()),
            ),
            boxed,
        );
    }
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
    fn what_the_session_wrote_comes_first_plans_first_and_one_outside_is_added() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        let c = |rel: &str| Cand {
            rel: rel.into(),
            full: dir.join(rel),
            mark: None,
            at: None,
            wrote: None,
            branch: None,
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

        let got = found(&a);
        let view: Vec<(&str, Option<&str>, u8)> = got
            .iter()
            .map(|c| (c.rel.as_str(), c.branch.as_deref(), group(c)))
            .collect();
        assert_eq!(
            view,
            [
                ("plan.md", None, 0),
                ("spec.md", Some("feat-b"), 1),
                ("README.md", Some("trunk"), 1),
                ("README.md", None, 2),
            ]
        );
        assert_eq!(got[1].full, b.join("spec.md"));
        assert_eq!(got[1].mark, Some(Mark::New));
        // The session in `a` reads its own copy; one in the main checkout
        // reads the project.
        assert_eq!(crate::tui::app::own_checkout(Some(&a)), Some(a.clone()));
        assert_eq!(crate::tui::app::own_checkout(Some(&main)), None);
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
