//! `/open <file>`: a markdown file in a reader over the whole screen, its
//! context always in sight above it: the project and path, what git says
//! of it and its age, where it was opened from and who its notes go to, and
//! the headings the top line is under. You pick out blocks (`v`, or a
//! click) or a phrase (a drag), write a note on them (`c`), and send the
//! drafts to a session as one mail (`s`: to the row it was opened from, or
//! the one `t` picks), delivered as `rl mcp`'s `send` delivers.
//! The notes are kept outside the file (`store::notes`) and found again by
//! their text when the file changes (`md::anchor`); an agent says one is
//! done with `rl mcp`'s `resolve`, and the reader shows its reply.
//!
//! The file and its notes are read again when they change on disk (looked
//! at every `POLL`), the view kept on the block it was on.

mod draw;
mod keys;
pub mod pick;
pub mod view;

#[cfg(test)]
mod tests;

use super::app::{App, Done};
use super::line;
use crate::mcp::{self, Recipient};
use crate::md::anchor::{self, Anchor};
use crate::md::{self, Doc};
use crate::rows::{Line as ListLine, Names};
use crate::store::notes::{self, Note, State};
use crate::store::replies::{self, Unread};
use rl_core::Home;
use std::cell::{Cell, Ref, RefCell};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};
use view::Row;

/// How often the file and its notes are looked at for a change.
pub const POLL: Duration = Duration::from_secs(1);
/// The shortest terminal the header's third line (the headings) is shown on.
pub const CRUMBS_FROM: u16 = 12;
/// Rows a notch of the wheel scrolls the file.
pub const WHEEL: usize = 3;

/// What opens a link: `open` on macOS, `xdg-open` elsewhere; tests put a
/// stand-in in its place.
pub type Opener = Box<dyn Fn(&str) -> Result<(), String> + Send>;

/// Whether a link may go to the opener: a web or mail address only. A
/// relative path, `file:` or any other scheme is the document's to name
/// and `open` would run it (a `.command` or `.app` a cloned repo ships).
pub fn web_link(url: &str) -> bool {
    let lower = url.trim_start().to_ascii_lowercase();
    ["https://", "http://", "mailto:"]
        .iter()
        .any(|p| lower.starts_with(p) && lower.len() > p.len())
        && !url.chars().any(char::is_control)
}

/// The link opened as the system opens it, not waited for.
pub fn open_link(url: &str) -> Result<(), String> {
    let bin = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    std::process::Command::new(bin)
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("{bin}: {e}"))
}

/// What git says of the reader's file: its state, and its copies across
/// the project's worktrees (`pick::copies_of`).
pub type GitSaid = (PathBuf, Option<Git>, Vec<(PathBuf, String)>);

/// What `git status` says of the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Git {
    Changed,
    New,
    Committed,
}

/// What `git status` says of the file at `path`; none outside a checkout,
/// or where git ignores it.
pub fn git_state(path: &Path) -> Option<Git> {
    let dir = path.parent()?;
    let name = path.file_name()?;
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["status", "--porcelain", "-z", "--ignored", "--"])
        .arg(name)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    match out.stdout.get(..2) {
        None => Some(Git::Committed),
        Some(b"??") => Some(Git::New),
        Some(b"!!") => None,
        Some(_) => Some(Git::Changed),
    }
}

/// `t`: the list's sessions in a box over the reader, to pick who the notes
/// go to. Typing filters; the cursor is among the sessions shown.
#[derive(Default)]
pub struct Targets {
    pub line: line::Line,
    pub at: usize,
    pub top: Cell<usize>,
    /// Where its rows were drawn, for the mouse: their area, and the key of
    /// the session on each (none on a project's line).
    pub hit: RefCell<(ratatui::layout::Rect, Vec<Option<String>>)>,
}

/// What is picked out: blocks from where it began (`anchor`) to the block
/// cursor, or within them a phrase, from one character to another (the end
/// not included).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sel {
    pub anchor: usize,
    pub cursor: usize,
    pub phrase: Option<((usize, usize), (usize, usize))>,
}

impl Sel {
    pub fn on(b: usize) -> Sel {
        Sel {
            anchor: b,
            cursor: b,
            phrase: None,
        }
    }

    /// The blocks it covers, first and last.
    pub fn blocks(&self) -> (usize, usize) {
        match self.phrase {
            Some((a, b)) => (a.0, b.0),
            None => (self.anchor.min(self.cursor), self.anchor.max(self.cursor)),
        }
    }

    pub fn anchor(&self) -> Anchor {
        let (first, last) = self.blocks();
        Anchor {
            first,
            last,
            phrase: self.phrase.map(|(a, b)| (a.1, b.1)),
        }
    }
}

/// A note being written: what is typed, what it is on, and the note it
/// changes, where it is one already.
pub struct Input {
    pub line: line::Line,
    pub at: Anchor,
    pub editing: Option<String>,
}

/// `/` in the file: what is looked for, whether it is still being typed,
/// and the line the last match was on.
pub struct Find {
    pub line: line::Line,
    pub typing: bool,
    pub at: Option<usize>,
}

/// What the left button is dragging.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drag {
    /// Over the text, from this character of a block.
    Text((usize, usize)),
    /// The scrollbar's thumb, taken this far down it.
    Thumb(usize),
}

/// The document as drawn at a width, with where each note stands in it.
pub struct Shown {
    pub width: usize,
    pub doc: Doc,
    pub anchors: Vec<Option<Anchor>>,
}

/// Where things were drawn, for the mouse.
#[derive(Debug, Default, Clone)]
pub struct Hit {
    /// Under the header, to the scrollbar: where the wheel scrolls.
    pub body: ratatui::layout::Rect,
    /// The text: its first column and row, and how many of each.
    pub text: ratatui::layout::Rect,
    /// The scrollbar's column, its rows the text's.
    pub bar: ratatui::layout::Rect,
    /// The pane's rows, as drawn.
    pub rows: Vec<Row>,
}

pub struct Reader {
    /// The file, as on disk (links resolved).
    pub path: PathBuf,
    /// The file as the header says it: under the folder it was opened from,
    /// else from home.
    pub shown_path: String,
    /// What the list calls that folder, where the file is under it.
    pub project: Option<String>,
    /// What `git status` says of it, as last asked (off the list's thread).
    pub git: Option<Git>,
    /// The copies of it in the project's worktrees whose text differs,
    /// itself among them, with their branches; none where there are none.
    pub copies: Vec<(PathBuf, String)>,
    /// How it stood as one to read when opened, before reading it marked it
    /// read.
    pub was: Option<crate::docs::ReadState>,
    pub src: String,
    stamp: Option<SystemTime>,
    notes_stamp: Option<SystemTime>,
    pub notes: Vec<Note>,
    shown: RefCell<Option<Shown>>,
    /// The text's width as last drawn, and the pane's height.
    pub width: Cell<usize>,
    pub height: Cell<usize>,
    /// The pane's first row shown.
    pub top: usize,
    /// The row it was opened from, by key.
    pub from: Option<String>,
    /// The row notes go to, by key.
    pub target: Option<String>,
    /// `t`'s box, while it is open.
    pub to: Option<Targets>,
    pub sel: Option<Sel>,
    /// The block the cursor was on when a note was kept there (the
    /// selection let go): ↑↓ and ctrl+j/k go on from it.
    pub after: Option<usize>,
    pub input: Option<Input>,
    pub find: Option<Find>,
    /// The outline's cursor, while it is open.
    pub outline: Option<usize>,
    pub drag: Option<Drag>,
    /// When the file was last looked at.
    pub looked: Instant,
    pub hit: RefCell<Hit>,
    pub opener: Opener,
}

fn stamp(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

impl Reader {
    /// The file at `path` (as on disk), its notes from `home`.
    pub fn open(home: &Home, path: PathBuf, shown_path: String, target: Option<String>) -> Result<Reader, String> {
        let bytes = std::fs::read(&path).map_err(|e| format!("can't read {shown_path}: {e}"))?;
        let notes_file = notes::file_of(home, &path);
        let notes = notes::load(home, &path).map_err(|e| format!("its notes don't read: {e}"))?;
        Ok(Reader {
            stamp: stamp(&path),
            notes_stamp: stamp(&notes_file),
            src: String::from_utf8_lossy(&bytes).into_owned(),
            path,
            shown_path,
            project: None,
            git: None,
            copies: Vec::new(),
            was: None,
            notes,
            shown: RefCell::new(None),
            width: Cell::new(80),
            height: Cell::new(24),
            top: 0,
            from: target.clone(),
            target,
            to: None,
            sel: None,
            after: None,
            input: None,
            find: None,
            outline: None,
            drag: None,
            looked: Instant::now(),
            hit: RefCell::default(),
            opener: Box::new(open_link),
        })
    }

    /// The document as drawn at the width last drawn, and its notes'
    /// places: made again only once one of them changed.
    pub fn shown(&self) -> Ref<'_, Shown> {
        let w = self.width.get();
        if self.shown.borrow().as_ref().is_none_or(|s| s.width != w) {
            let doc = md::render(&self.src, w);
            let anchors = self
                .notes
                .iter()
                .map(|n| anchor::find(&self.src, &doc, &n.quote()))
                .collect();
            *self.shown.borrow_mut() = Some(Shown { width: w, doc, anchors });
        }
        Ref::map(self.shown.borrow(), |s| s.as_ref().expect("made just now"))
    }

    fn changed(&mut self) {
        *self.shown.get_mut() = None;
    }

    /// The pane's rows as they stand.
    pub fn rows(&self) -> Vec<Row> {
        let s = self.shown();
        let room = view::note_room(s.width);
        let input = self
            .input
            .as_ref()
            .map(|i| (i.at, view::input_rows(i.line.text(), room).len()));
        view::rows(&s.doc, &s.anchors, &self.notes, input, s.width)
    }

    /// The furthest the pane scrolls: its last row at its foot.
    pub fn bottom(&self, rows: usize) -> usize {
        rows.saturating_sub(self.height.get().max(1))
    }

    pub fn scroll(&mut self, by: isize) {
        let max = self.bottom(self.rows().len());
        self.top = self.top.saturating_add_signed(by).min(max);
    }

    /// The first block the pane shows, and how many rows down its first
    /// line the pane begins.
    fn top_block(&self) -> Option<(usize, usize)> {
        let rows = self.rows();
        let s = self.shown();
        rows.iter().skip(self.top).find_map(|r| match r {
            Row::Doc(i) => s.doc.lines[*i].block.map(|b| {
                let first = view::row_of_line(&rows, s.doc.blocks[b].lines.start).unwrap_or(self.top);
                (b, self.top.saturating_sub(first))
            }),
            _ => None,
        })
    }

    /// The pane's first row on block `b`'s first line, less `down`.
    pub fn go_to_block(&mut self, b: usize, down: usize) {
        let rows = self.rows();
        let line = self.shown().doc.blocks.get(b).map(|x| x.lines.start);
        if let Some(at) = line.and_then(|l| view::row_of_line(&rows, l)) {
            self.top = (at + down).min(self.bottom(rows.len()));
        }
    }

    /// Whether any of block `b`'s lines is on screen.
    pub fn in_sight(&self, b: usize) -> bool {
        let rows = self.rows();
        let lines = self.shown().doc.blocks.get(b).map(|x| x.lines.clone());
        let Some(lines) = lines else { return false };
        let h = self.height.get().max(1);
        lines
            .filter_map(|l| view::row_of_line(&rows, l))
            .any(|row| row >= self.top && row < self.top + h)
    }

    /// Keeps the block cursor in sight.
    pub fn show_block(&mut self, b: usize) {
        let rows = self.rows();
        let lines = self.shown().doc.blocks.get(b).map(|x| x.lines.clone());
        let Some(lines) = lines else { return };
        let (Some(first), Some(last)) = (
            view::row_of_line(&rows, lines.start),
            view::row_of_line(&rows, lines.end.saturating_sub(1)),
        ) else {
            return;
        };
        let h = self.height.get().max(1);
        if first < self.top {
            self.top = first;
        } else if last >= self.top + h {
            self.top = (last + 1).saturating_sub(h).min(first);
        }
    }

    /// The file and its notes again where either changed on disk since;
    /// the pane kept on the block it was on. Whether anything changed.
    pub fn look(&mut self, home: &Home) -> bool {
        self.looked = Instant::now();
        let now = stamp(&self.path);
        let notes_now = stamp(&notes::file_of(home, &self.path));
        if now == self.stamp && notes_now == self.notes_stamp {
            return false;
        }
        let kept = self
            .top_block()
            .map(|(b, down)| (b, down, self.shown().doc.blocks[b].plain.clone()));
        if now != self.stamp
            && let Ok(bytes) = std::fs::read(&self.path)
        {
            self.src = String::from_utf8_lossy(&bytes).into_owned();
        }
        self.stamp = now;
        self.notes_again(home);
        if let Some((b, down, plain)) = kept {
            let found = {
                let s = self.shown();
                s.doc
                    .blocks
                    .iter()
                    .enumerate()
                    .filter(|(_, x)| x.plain == plain)
                    .min_by_key(|(i, _)| i.abs_diff(b))
                    .map(|(i, _)| i)
            };
            if let Some(i) = found {
                self.go_to_block(i, down);
            }
        }
        let max = self.bottom(self.rows().len());
        self.top = self.top.min(max);
        if let Some(s) = &self.sel {
            let n = self.shown().doc.blocks.len();
            if s.anchor >= n || s.cursor >= n {
                self.sel = None;
            }
        }
        true
    }

    /// The notes read again, as another (an agent's `resolve`, a send)
    /// left them.
    pub fn notes_again(&mut self, home: &Home) {
        if let Ok(n) = notes::load(home, &self.path) {
            self.notes = n;
        }
        self.notes_stamp = notes_stamp_of(home, &self.path);
        self.changed();
    }

    /// The note under the block cursor, else the first on screen.
    pub fn note_here(&self) -> Option<usize> {
        let s = self.shown();
        if let Some(sel) = &self.sel {
            let (a, b) = sel.blocks();
            return s
                .anchors
                .iter()
                .position(|x| x.is_some_and(|x| x.first <= b && x.last >= a));
        }
        drop(s);
        let rows = self.rows();
        let h = self.height.get();
        rows.iter().skip(self.top).take(h).find_map(|r| match r {
            Row::Note(n, _) => Some(*n),
            _ => None,
        })
    }

    /// The note `c` changes: the selection is one paragraph, and has one.
    pub fn note_to_edit(&self) -> Option<usize> {
        let one = self
            .sel
            .as_ref()
            .is_some_and(|s| s.phrase.is_none() && s.anchor == s.cursor);
        one.then(|| self.note_here()).flatten()
    }

    /// The block at the top of the pane, where a selection by keys begins.
    pub fn block_on_top(&self) -> Option<usize> {
        let rows = self.rows();
        let s = self.shown();
        rows.iter().skip(self.top).find_map(|r| match r {
            Row::Doc(i) => s.doc.lines[*i].block,
            _ => None,
        })
    }

    /// When the file last changed, as last looked at.
    pub fn changed_at(&self) -> Option<SystemTime> {
        self.stamp
    }

    /// The headings the pane's top line is under, outermost first; none
    /// before the first heading.
    pub fn crumbs(&self) -> Vec<String> {
        let rows = self.rows();
        let s = self.shown();
        let Some(line) = rows.iter().skip(self.top).find_map(|r| match r {
            Row::Doc(i) => Some(*i),
            _ => None,
        }) else {
            return Vec::new();
        };
        let Some(b) = s.doc.lines[..=line].iter().rev().find_map(|l| l.block) else {
            return Vec::new();
        };
        let mut path: Vec<(u8, String)> = Vec::new();
        for h in s.doc.headings.iter().take_while(|h| h.block <= b) {
            path.retain(|(level, _)| *level < h.level);
            path.push((h.level, h.text.clone()));
        }
        path.into_iter().map(|(_, t)| t).collect()
    }

    /// How many notes are drafts, waiting to be sent.
    pub fn drafts(&self) -> usize {
        self.notes.iter().filter(|n| n.state == State::Draft).count()
    }

    /// The note written in the box saved: a new draft on what it is on, or
    /// the note it changes. An empty one saves nothing. A new one says
    /// what `s` does with it (`s_does`).
    pub fn save_input(&mut self, home: &Home, s_does: &str) -> Result<String, String> {
        let Some(input) = self.input.take() else {
            return Ok(String::new());
        };
        let text = input.line.text().trim().to_string();
        if text.is_empty() {
            return Ok("an empty note is not kept".into());
        }
        let said = match &input.editing {
            Some(id) => {
                let id = id.clone();
                notes::change(home, &self.path, |ns| {
                    if let Some(n) = ns.iter_mut().find(|n| n.id == id) {
                        n.text = text;
                    }
                })
                .map(|()| "note changed".to_string())
            }
            None => {
                let q = {
                    let s = self.shown();
                    // The file changed under the box and the blocks it was on
                    // are gone.
                    if input.at.last >= s.doc.blocks.len() {
                        return Err("the file changed under the note · pick its text again".into());
                    }
                    anchor::capture(&self.src, &s.doc, input.at)
                };
                let n = Note::draft(notes::new_id(home), q, text);
                notes::change(home, &self.path, |ns| ns.push(n)).map(|()| format!("note kept · {s_does}"))
            }
        };
        self.after = self.sel.take().map(|s| s.cursor).or(Some(input.at.last));
        self.notes_again(home);
        said.map_err(|e| format!("note not kept: {e}"))
    }

    /// The drafts as they stand now, each with the lines it is on now.
    pub fn drafts_now(&self) -> Vec<Note> {
        let s = self.shown();
        self.notes
            .iter()
            .zip(&s.anchors)
            .filter(|(n, _)| n.state == State::Draft)
            .map(|(n, a)| {
                let mut n = n.clone();
                if let Some(a) = a {
                    let (b1, b2) = (&s.doc.blocks[a.first], &s.doc.blocks[a.last]);
                    n.lines = (md::lines_of(&self.src, &b1.src).0, md::lines_of(&self.src, &b2.src).1);
                }
                n
            })
            .collect()
    }
}

fn notes_stamp_of(home: &Home, doc: &Path) -> Option<SystemTime> {
    stamp(&notes::file_of(home, doc))
}

/// The file `/open <arg>` opens: `~` is home, a relative one is under
/// `base`; one that is not there, or a folder, and why not.
pub fn file_of(arg: &str, base: &Path) -> Result<PathBuf, String> {
    if arg.is_empty() {
        return Err("/open takes a file — /open docs/plan.md — tab completes it".into());
    }
    let p = super::cmdline::expand(arg);
    let p = if p.is_absolute() { p } else { base.join(p) };
    let real = std::fs::canonicalize(&p).map_err(|_| format!("no such file: {arg}"))?;
    if real.is_dir() {
        return Err(format!("{arg} is a folder · /open takes a file"));
    }
    Ok(real)
}

/// A path as the header says it: under `base`, from there; else from home.
pub fn shown_path(path: &Path, base: &Path) -> String {
    let base = std::fs::canonicalize(base).unwrap_or_else(|_| base.to_path_buf());
    match path.strip_prefix(&base) {
        Ok(rel) if !rel.as_os_str().is_empty() => rel.display().to_string(),
        _ => rl_core::display_path(path),
    }
}

/// The paths `/open` completes `word` to: folders, and the markdown files
/// in them.
pub fn complete(word: &str, folder: &Path) -> Vec<String> {
    super::cmdline::paths(word, folder, false)
        .into_iter()
        .filter(|p| {
            p.ends_with('/') || {
                let l = p.to_lowercase();
                [".md", ".markdown", ".mdx", ".txt"].iter().any(|x| l.ends_with(x))
            }
        })
        .collect()
}

impl App {
    /// `/open`: the file `arg` names in the reader, its notes going to the
    /// session under the cursor.
    pub(super) fn open_reader(&mut self, arg: &str) {
        if self.edit_refuses() {
            return;
        }
        let base = self.reading_folder();
        let path = match file_of(arg, &base) {
            Ok(p) => p,
            Err(why) => return self.say(why),
        };
        let target = match self.selected() {
            Some(ListLine::Session(r)) => Some(r.key.clone()),
            _ => None,
        };
        self.open_file(path, &base, target);
    }

    /// The file at `path` in the reader, shown from `base`, its notes going
    /// to the row `target`.
    pub(super) fn open_file(&mut self, path: PathBuf, base: &Path, target: Option<String>) {
        let path = std::fs::canonicalize(&path).unwrap_or(path);
        // In a checkout, the file is shown from the checkout's root, under
        // its project's name and the checkout's branch.
        let dir = path.parent().unwrap_or(&path).to_path_buf();
        let top = crate::git::toplevel(&dir).map(|t| std::fs::canonicalize(&t).unwrap_or(t));
        let shown = match &top {
            Some(t) => shown_path(&path, t),
            None => shown_path(&path, base),
        };
        match Reader::open(&self.home, path.clone(), shown, target) {
            Ok(mut r) => {
                let names = Names::new(&self.config.list.names);
                let real = std::fs::canonicalize(base).unwrap_or_else(|_| base.to_path_buf());
                if top.is_some() {
                    r.project = self.project_words(&dir);
                } else if path.starts_with(&real) {
                    r.project = Some(names.workspace(base));
                }
                r.was = self.read_was(&path);
                self.peek = None;
                self.help = false;
                self.reader = Some(Box::new(r));
                self.read_now();
                self.ask_git();
            }
            Err(why) => self.say(why),
        }
    }

    /// `<project> ⎇ <branch>` of the checkout `dir` is in, as the list
    /// names the project; none outside a checkout.
    fn project_words(&self, dir: &Path) -> Option<String> {
        let project = crate::git::project(dir)?;
        let name = Names::new(&self.config.list.names).workspace(&project);
        let branch = crate::git::checkout(dir).map(|c| c.head().to_string());
        Some(match branch.filter(|b| !b.is_empty()) {
            Some(b) => format!("{name} ⎇ {b}"),
            None => name,
        })
    }

    /// What `git status` says of the reader's file, asked off the list's
    /// thread; not again while an answer is still to come.
    fn ask_git(&mut self) {
        let Some(path) = self.reader.as_ref().map(|r| r.path.clone()) else {
            return;
        };
        if self.reader_git.is_empty() {
            self.reader_git.spawn_blocking(move || {
                let g = git_state(&path);
                let copies = pick::copies_of(&path);
                (path, g, copies)
            });
        }
    }

    /// What git said of a file: the reader's, where it is still open on it.
    pub(in crate::tui) fn git_said(&mut self, (path, g, copies): GitSaid) {
        if let Some(r) = self.reader.as_mut().filter(|r| r.path == path) {
            r.git = g;
            r.copies = copies;
        }
    }

    /// `w`: the next copy of the file in the project's worktrees, its
    /// notes (kept by its path in the project) and who they go to kept.
    pub(in crate::tui) fn next_copy(&mut self) {
        let Some(r) = self.reader.as_ref() else { return };
        let Some(at) = r.copies.iter().position(|(p, _)| *p == r.path) else {
            return self.say("no other copy of it in the project's worktrees");
        };
        let (next, _) = r.copies[(at + 1) % r.copies.len()].clone();
        let (target, copies) = (r.target.clone(), r.copies.clone());
        let base = next.parent().map(Path::to_path_buf).unwrap_or_default();
        self.open_file(next, &base, target);
        if let Some(r) = self.reader.as_mut() {
            r.copies = copies;
        }
    }

    /// Waits for what git says of the reader's file, and takes it.
    #[cfg(test)]
    pub async fn git_wait(&mut self) {
        while let Some(r) = self.reader_git.join_next().await {
            if let Ok(g) = r {
                self.git_said(g);
            }
        }
    }

    /// The reader shut: back to the list as it was.
    pub fn close_reader(&mut self) {
        self.on_reply = false;
        // The worktree it is in asked again at once, so a hint of it
        // changed goes as soon as it can.
        if let Some(r) = self.reader.take()
            && let Some(root) = r.path.parent().and_then(crate::docs::sweep::checkout_of)
        {
            self.sweeps.refresh(root);
            self.sweep_now = true;
        }
    }

    /// When the reader next looks at its file.
    pub fn reader_due(&self) -> Option<Instant> {
        self.reader.as_ref().map(|r| r.looked + POLL)
    }

    /// The reader's file and notes looked at for a change: a file that
    /// changed while it is open is read as it stands now.
    pub fn reader_look(&mut self) {
        let home = self.home.clone();
        if let Some(r) = self.reader.as_mut()
            && r.look(&home)
        {
            self.read_now();
        }
    }

    /// The reader's file, as it stands, kept as read (`store::wrote`): it
    /// stops wanting you. The list's tags read so at its next read.
    fn read_now(&mut self) {
        let Some(path) = self.reader.as_ref().map(|r| r.path.clone()) else {
            return;
        };
        if let Err(e) = crate::store::wrote::mark_read(&self.home, &path) {
            self.say(format!("not kept as read: {e}"));
        }
        // What the rows say of it, at once.
        let reads = crate::store::wrote::reads(&self.home);
        let state = crate::docs::state_of(&self.home, &path, &reads);
        let mut changed = false;
        for r in &mut self.rows {
            if let Some(d) = r.docs.as_mut() {
                changed |= d.set(&path, state);
            }
        }
        if changed {
            self.rebuild();
        }
        self.ask_git();
    }

    /// What notes go to, as the reader's header says it.
    pub fn target_name(&self) -> Option<String> {
        let key = self.reader.as_ref()?.target.as_ref()?;
        let r = self.rows.iter().find(|r| &r.key == key)?;
        Some(Names::new(&self.config.list.names).title(r).to_string())
    }

    /// The row the reader was opened from, as the header says it: its name,
    /// its harness and how it stands.
    pub fn from_words(&self) -> Option<(String, String)> {
        let key = self.reader.as_ref()?.from.as_ref()?;
        let r = self.rows.iter().find(|r| &r.key == key)?;
        let name = Names::new(&self.config.list.names).title(r).to_string();
        Some((name, format!("({} · {})", r.harness, r.words)))
    }

    /// The session that wrote the reader's file last, as the rows have it
    /// (`store::wrote`, or git's say in its own worktree): its name, its
    /// harness and how it stands. Some only for a file to read.
    pub fn by_words(&self) -> Option<(String, String)> {
        let path = &self.reader.as_ref()?.path;
        let (r, _) = self
            .rows
            .iter()
            .filter_map(|r| {
                let f = r.docs.as_ref()?.files.iter().find(|f| &f.path == path)?;
                Some((r, f))
            })
            .max_by_key(|(_, f)| f.at)?;
        let name = Names::new(&self.config.list.names).title(r).to_string();
        Some((name, format!("({} · {})", r.harness, r.words)))
    }

    /// The group (`reader.groups`) of the reader's file as one a session
    /// wrote, where there are groups to show; and whether it is quiet.
    pub fn read_group(&self) -> Option<(Option<String>, bool)> {
        let path = &self.reader.as_ref()?.path;
        self.rows
            .iter()
            .filter_map(|r| r.docs.as_ref()?.files.iter().find(|f| &f.path == path))
            .max_by_key(|f| f.at)
            .map(|f| (f.group.clone(), f.quiet))
    }

    /// What the header says of a file to read: that it was unread, or
    /// changed after its notes went (as it stood when opened, before reading
    /// it marked it read), or that notes on it are out.
    pub fn read_words(&self) -> Option<&'static str> {
        use crate::docs::ReadState;
        let r = self.reader.as_ref()?;
        if r.was == Some(ReadState::Updated) {
            Some("updated")
        } else if r.was == Some(ReadState::ReadMe) {
            Some("read me")
        } else if r.notes.iter().any(|n| n.state == State::Sent) {
            Some("✓ sent")
        } else {
            None
        }
    }

    /// How the reader's file stood as one to read, before it is read now.
    fn read_was(&self, path: &Path) -> Option<crate::docs::ReadState> {
        self.rows
            .iter()
            .filter_map(|r| r.docs.as_ref())
            .any(|d| d.files.iter().any(|f| f.path == path))
            .then(|| crate::docs::state_of(&self.home, path, &crate::store::wrote::reads(&self.home)))
    }

    /// `s`: every draft on the file sent to the target as one mail, on a
    /// thread of its own; they are marked sent once it is left.
    pub fn send_notes(&mut self) {
        let Some(r) = self.reader.as_ref() else { return };
        let drafts = r.drafts_now();
        if let Some(into) = self.edit_into.clone() {
            if drafts.is_empty() {
                return self.say("no notes yet · v or a drag picks, c writes a note");
            }
            return self.notes_into_prompt(&into, &drafts);
        }
        if drafts.is_empty() {
            return self.say("no drafts to send · v or a click picks a block, c writes a note");
        }
        let Some(row) = r.target.as_ref().and_then(|k| self.rows.iter().find(|x| &x.key == k)) else {
            self.open_targets();
            return self.say("send the notes to whom? · pick a session, then s");
        };
        let address = Names::new(&self.config.list.names).title(row).to_string();
        let to = Recipient::of_row(&self.home, &self.rows, row, &address);
        let text = if self.on_reply {
            notes::reply_mail_text(&drafts)
        } else {
            notes::mail_text(&shown_path(&r.path, &row.cwd), &drafts)
        };
        let ids: Vec<String> = drafts.iter().map(|n| n.id.clone()).collect();
        let (home, doc, harnesses) = (self.home.clone(), r.path.clone(), self.harnesses);
        self.say(format!("sending {} note{} to {address}…", ids.len(), plural(ids.len())));
        self.work.spawn_blocking(move || {
            let all: mcp::Harnesses = Box::new(harnesses);
            match mcp::deliver(&home, &all, to, mcp::FROM_LIST, "relay", &text) {
                Ok(said) => {
                    let now = jiff::Timestamp::now();
                    let kept = notes::change(&home, &doc, |ns| {
                        for n in ns.iter_mut().filter(|n| ids.contains(&n.id)) {
                            n.state = State::Sent;
                            n.sent_to = Some(address.clone());
                            n.sent_at = Some(now);
                        }
                    });
                    let rest = said.strip_prefix(&format!("sent to {address}")).unwrap_or("");
                    let n = ids.len();
                    match kept {
                        Ok(()) => Done::said(format!("sent {n} note{} to {address}{rest}", plural(n))),
                        Err(e) => Done::said(format!("sent {n} to {address}, but not marked sent: {e}")),
                    }
                }
                Err(e) => Done::said(format!("notes not sent: {e}")),
            }
        });
    }
}

/// What `rl edit` says of what only the list's reader does.
pub const NOT_HERE: &str = "not here: ctrl+g annotates the last reply";

/// What the reader on a row's last reply says of what only a file's does.
pub const REPLY_ONLY: &str = "not here: the notes on its last reply go to its session";

/// What `ctrl+g` on a row says where it has no replies: no agent, or a
/// harness that keeps none (no `annotate` in its profile).
pub const NO_REPLIES: &str = "no replies for this row";
/// ... where none is kept because Relay keeps none.
pub const ANNOTATE_OFF: &str = "annotate is off · /setup turns it on";
/// ... where none is kept for it yet.
pub const NONE_KEPT: &str = "no reply kept for it yet: one shows once a turn ends";

impl App {
    /// `ctrl+g` on a row: its agent's last reply in the reader, found as
    /// `rl edit` finds it (`store::replies`, by its profile's `annotate`
    /// and its agent's pid, one older than that process none), shown as
    /// `rl edit` shows it; the notes on it go to the row's session as mail
    /// (`send_notes`), nothing typed into its prompt.
    pub(in crate::tui) fn open_last_reply(&mut self) {
        let row = match self.selected() {
            Some(ListLine::Session(r)) => r.clone(),
            _ => return self.say(NO_REPLIES),
        };
        let annotate = crate::rows::registry()
            .profile(&row.harness)
            .filter(|_| row.kind == rl_core::state::RunKind::Agent)
            .and_then(|p| p.annotate.clone());
        let Some(a) = annotate else {
            return self.say(NO_REPLIES);
        };
        let none = if self.config.setup.annotate {
            NONE_KEPT
        } else {
            ANNOTATE_OFF
        };
        let Some(pid) = row.pid else {
            return self.say(none);
        };
        let text = match replies::reply(
            &self.home,
            &row.harness,
            pid,
            &row.session.session_id,
            &a,
            crate::annotate::started(pid),
        ) {
            Ok(t) => t,
            Err(Unread::None) => return self.say(none),
            Err(Unread::Drift(why)) => {
                let said = format!("its last reply does not read: {why}");
                rl_detect::drift::notice(rl_detect::drift::Noticed::new(
                    &row.harness,
                    None,
                    crate::annotate::CHECK,
                    why,
                ));
                return self.say(said);
            }
        };
        let copy = match crate::annotate::reply_copy(&self.home, &row.harness, pid, &row.session.session_id, &text) {
            Ok(c) => c,
            Err(e) => return self.say(format!("its last reply could not be kept to read: {e:#}")),
        };
        let at = self.project_words(&row.cwd);
        let base = copy.parent().map(Path::to_path_buf).unwrap_or_default();
        self.open_file(copy, &base, Some(row.key.clone()));
        if let Some(r) = self.reader.as_mut() {
            r.project = at;
            self.on_reply = true;
            self.edit_harness = row.harness;
        }
    }
}

impl App {
    /// `rl edit`'s reader: on `reply`, `harness`'s last reply, its notes
    /// going into the prompt file `into`; the header names the project and
    /// branch of `cwd`, where the agent works.
    pub fn editing(home: Home, reply: &Path, into: &Path, harness: &str, cwd: &Path) -> anyhow::Result<App> {
        let mut app = App::new(home)?;
        app.edit_into = Some(into.to_path_buf());
        app.edit_harness = harness.to_string();
        let base = reply.parent().map(Path::to_path_buf).unwrap_or_default();
        app.open_file(reply.to_path_buf(), &base, None);
        let at = app.project_words(cwd);
        let Some(r) = app.reader.as_mut() else {
            anyhow::bail!("the reply could not be opened: {}", reply.display());
        };
        r.project = at;
        app.reclaim_from_prompt(into);
        Ok(app)
    }

    /// The notes put in this prompt that are no longer in it (taken out in
    /// the harness), drafts again: `s` puts them back.
    fn reclaim_from_prompt(&mut self, into: &Path) {
        let had = std::fs::read_to_string(into).unwrap_or_default();
        let to = self.edit_harness.clone();
        let Some(r) = self.reader.as_mut() else { return };
        let gone: Vec<String> = r
            .notes
            .iter()
            .filter(|n| n.state == State::Sent && n.sent_to.as_deref() == Some(to.as_str()))
            .filter(|n| !had.contains(&crate::annotate::prompt_block(n)))
            .map(|n| n.id.clone())
            .collect();
        if gone.is_empty() {
            return;
        }
        let done = notes::change(&self.home, &r.path, |ns| {
            for n in ns.iter_mut().filter(|n| gone.contains(&n.id)) {
                n.state = State::Draft;
                n.sent_to = None;
                n.sent_at = None;
            }
        });
        r.notes_again(&self.home);
        if let Err(e) = done {
            self.say(format!("notes taken out of the prompt are still marked sent: {e}"));
        }
    }

    /// Whether this is `rl edit`'s reader, where only the reply is: then it
    /// says so.
    pub(in crate::tui) fn edit_refuses(&mut self) -> bool {
        if self.on_reply {
            self.say(REPLY_ONLY);
            return true;
        }
        let refuses = self.edit_into.is_some();
        if refuses {
            self.say(NOT_HERE);
        }
        refuses
    }

    /// `rl edit`'s `s`: the drafts, quoted and commented as you would type
    /// them, before what the prompt already held; the drafts marked sent
    /// (to the harness), and the editor done, so the harness puts the file
    /// back in its prompt.
    fn notes_into_prompt(&mut self, into: &Path, drafts: &[Note]) {
        let had = std::fs::read_to_string(into).unwrap_or_default();
        let text = crate::annotate::prompt_text(&had, drafts);
        if let Err(e) = std::fs::write(into, text) {
            return self.say(format!("not written to the prompt: {e}"));
        }
        if let Some(r) = self.reader.as_ref() {
            let ids: Vec<&str> = drafts.iter().map(|n| n.id.as_str()).collect();
            let now = jiff::Timestamp::now();
            let to = self.edit_harness.clone();
            let _ = notes::change(&self.home, &r.path, |ns| {
                for n in ns.iter_mut().filter(|n| ids.contains(&n.id.as_str())) {
                    n.state = State::Sent;
                    n.sent_to = Some(to.clone());
                    n.sent_at = Some(now);
                }
            });
        }
        self.quit = true;
    }

    /// In `rl edit`: a note already put in the prompt was changed (`new`) or
    /// deleted (none); the prompt follows it.
    pub(super) fn prompt_swap_note(&mut self, old: &Note, new: Option<&Note>) {
        let Some(into) = self.edit_into.clone() else { return };
        // Only a note this prompt holds: notes mailed to a session share the
        // reply's copy.
        if old.state != State::Sent || old.sent_to.as_deref() != Some(self.edit_harness.as_str()) {
            return;
        }
        let had = match std::fs::read_to_string(&into) {
            Ok(t) => t,
            Err(e) => return self.say(format!("not written to the prompt: {e}")),
        };
        let (text, said) = match (crate::annotate::prompt_swap(&had, old, new), new) {
            (Some(t), Some(_)) => (t, "note changed in the prompt"),
            (Some(t), None) => (t, "note deleted from the prompt"),
            (None, Some(n)) => (
                crate::annotate::prompt_text(&had, std::slice::from_ref(n)),
                "note put in the prompt",
            ),
            (None, None) => return self.say("note deleted"),
        };
        match std::fs::write(&into, text) {
            Ok(()) => self.say(said),
            Err(e) => self.say(format!("not written to the prompt: {e}")),
        }
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}
