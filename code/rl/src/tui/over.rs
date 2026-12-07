//! `impl App` — the markdown a session wrote, from its row and from inside
//! it: `read` (`ctrl+]`) on a row opens its newest plan in the reader (else
//! the picker, what it wrote first), as a click on its tag does; and
//! pressed while attached, the session goes on under the picker for its
//! project (`Over`), the reader's notes going to it. `back` from the reader
//! returns to the picker, and from the picker to the session (`back_to`;
//! `main_loop` gives the terminal back).

use super::app::{App, Hand, To};
use super::reader::pick::{unread, written};
use crate::attach::native::Paused;
use crate::rows::{self, Line as ListLine, Names};
use crate::store::attached::Mark;
use std::path::PathBuf;

/// A session `read` paused under the list's picker and reader.
pub struct Over {
    /// What it was handed to, to hand it back.
    pub hand: Hand,
    /// A native attach, going on paused; none for a held session, whose
    /// holder keeps its screen.
    pub paused: Option<Box<Paused>>,
    /// That you are attached to it still: mail does not stop it meanwhile.
    pub mark: Option<Mark>,
}

impl App {
    /// `read` while attached: the session goes on under the picker for its
    /// project, what it wrote first, the reader's notes going to it.
    pub(super) fn read_over(&mut self, hand: Hand, paused: Option<Box<Paused>>, mark: Option<Mark>) {
        self.reload();
        self.over = Some(Over { hand, paused, mark });
        self.open_over_picker();
    }

    /// The picker over the paused session's project.
    fn open_over_picker(&mut self) {
        let Some(o) = &self.over else { return };
        let key = o.hand.key.clone();
        let cwd = match &o.hand.to {
            To::Held(meta) => Some(meta.cwd.clone()),
            To::Here { cwd, .. } => Some(cwd.clone()),
            To::Argv { .. } => None,
        };
        let names = Names::new(&self.config.list.names);
        let (folder, first, unread) = match self.rows.iter().find(|r| r.key == key) {
            Some(r) => (
                super::app::own_checkout(Some(&r.cwd)).unwrap_or_else(|| rows::project_of(r, &names)),
                written(r),
                unread(r),
            ),
            None => (cwd.unwrap_or_else(|| self.started_in.clone()), Vec::new(), Vec::new()),
        };
        self.open_picker_in(folder, Some(key), first, unread);
    }

    /// The session under the picker, if `read` paused one.
    pub fn over_title(&self) -> Option<&str> {
        self.over.as_ref().map(|o| o.hand.title.as_str())
    }

    /// `back` in the picker: shut; over a session, back to it.
    pub(super) fn picker_back(&mut self) {
        self.picker = None;
        if self.over.is_some() {
            self.back_to = true;
        }
    }

    /// `back` in the reader: shut; over a session, back to its picker.
    pub(super) fn reader_back(&mut self) {
        self.close_reader();
        if self.over.is_some() {
            self.open_over_picker();
        }
    }

    /// `read` over a session: straight back to it, whatever is open.
    pub(super) fn over_done(&mut self) {
        self.picker = None;
        self.reader = None;
        self.back_to = true;
    }

    /// `read` on the list: the newest plan the row under the cursor wrote,
    /// in the reader; where it wrote none, the picker, what it wrote first.
    pub(super) fn read_here(&mut self) {
        let plan = match self.selected() {
            Some(ListLine::Session(r)) => r
                .docs
                .as_ref()
                .and_then(|d| d.plan())
                .map(|p| (p.to_path_buf(), r.key.clone())),
            _ => None,
        };
        match plan {
            Some((path, key)) => self.open_written(path, key),
            None => self.open_picker(),
        }
    }

    /// A click on a row's tag: what it says, in the reader; several files
    /// changed unread, the picker, them first.
    pub(super) fn open_tag(&mut self, key: &str) {
        let Some((path, picker)) = self
            .rows
            .iter()
            .find(|r| r.key == key)
            .and_then(|r| r.docs.as_ref())
            .map(|d| (d.open.clone(), d.opens_picker()))
        else {
            return;
        };
        self.select(Some(key.to_string()));
        if picker {
            self.open_picker();
        } else {
            self.open_written(path, key.to_string());
        }
    }

    /// A file a row's session wrote in the reader, shown from its project,
    /// its notes going to it.
    fn open_written(&mut self, path: PathBuf, key: String) {
        let base = self.line_folder();
        self.open_file(path, &base, Some(key));
    }
}
