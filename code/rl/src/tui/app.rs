//! The list's state: its rows as last read, the prefs they are built with,
//! and where the cursor, the search and the footer stand.

use super::cmdline::{self, CmdLine, Commands};
use super::draw::ListHit;
use super::line;
use super::live::Said;
use crate::badges::{self, Badges};
use crate::config::{Config, Grouping, ListPrefs};
use crate::docs::Ignore;
use crate::docs::sweep::Sweeps;
use crate::git::{self, Checkouts};
use crate::prs::{self, Look, Prs};
use crate::rows::{self, Context, Head, Line};
use crate::setup;
use crate::sources::{self, Row};
use crate::store::sessions::{self, Meta};
use crate::store::state;
use crate::trace;
use anyhow::Result;
use jiff::Timestamp;
use rl_core::Home;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tokio::task::JoinSet;

/// How long a word in the footer stands.
pub const FLASH: Duration = Duration::from_secs(4);

/// A key armed by its first press, acting on its second.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Arm {
    Quit,
    /// `^x`, on the line with this key.
    Remove(Option<String>),
}

/// What has the keys besides the list itself (and the search, which is
/// `App::search`).
pub enum Mode {
    List,
    /// `^r`: a name typed where it stands.
    Rename(Renaming),
    /// `^x` twice (or `/rm`) on one of a harness's own: what to do with it,
    /// asked in the footer until a choice is taken or `esc`.
    Ask(super::remove::Ask),
    /// `/clean`: a worktree to take away, asked in the footer until `y` or
    /// `esc`.
    Clean(Box<super::clean::Clean>),
}

/// `^r` under way: the line's key, what is typed, the name it had, and its
/// own name — what an empty one goes back to.
pub struct Renaming {
    pub key: String,
    pub line: line::Line,
    pub was: String,
    pub own: String,
    /// The harness whose own session it is, where it still calls it `own`.
    pub outside: Option<String>,
}

/// What `enter` hands the terminal to, once the list has let go of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Hand {
    pub to: To,
    /// The harness it is, by name: its profile says what its terminal is
    /// run with (`annotate::annotate_env`).
    pub harness: String,
    /// What it is called on the list, for the words after.
    pub title: String,
    /// Its line, for the cursor after.
    pub key: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum To {
    /// A Relay-held session, straight to its holder.
    Held(Box<Meta>),
    /// A harness's own attach command, run on a pty here.
    Argv { argv: Vec<String>, session_id: String },
    /// A harness run on a pty here, in `cwd`, where it begins a session of
    /// its own (Codex with no prompt: its TUI).
    Here { argv: Vec<String>, cwd: PathBuf },
}

/// What background work (a stop, a start, a carry-on) came to.
#[derive(Debug, Clone, PartialEq)]
pub struct Done {
    /// For the footer.
    pub said: String,
    /// The line the cursor goes to, once it is there.
    pub select: Option<String>,
    /// Rows gone for good, whose names, pins, hides and places go with them.
    pub forget: Vec<String>,
    /// What the terminal goes to now: a conversation carried on.
    pub hand: Option<Hand>,
    /// A start in a harness's background came to nothing: the cursor waits
    /// for no new line.
    pub gave_up: bool,
    /// The harnesses are to be asked for their sessions now: one of them
    /// changed.
    pub ask_native: bool,
    /// What `setup::check` said, after the start's check or a `/setup`.
    pub setup: Option<Checked>,
    /// A row its harness has renamed (its key, and the name): the name is
    /// the harness's own now, and Relay keeps none of its own for it.
    pub renamed: Option<(String, String)>,
    /// A row its harness carried on as a new one (the old key, the new):
    /// what the list keeps for the old is the new one's, the old hidden.
    pub carried: Option<(String, String)>,
    /// A reply that did not go: put back in the line, if it is still empty.
    pub unsent: Option<String>,
    /// The topic what was started is filed under, once it is there: under
    /// `select`'s key. A start that came to nothing has none to file.
    pub topic: Option<String>,
    /// Rows to hide: their worktree is gone.
    pub hide: Vec<String>,
    /// A worktree `/clean` found it can take, to be asked about.
    pub clean: Option<Box<super::clean::Clean>>,
}

/// How setup stands, as `setup::check` last said: what needs setting up, or
/// why it could not tell.
#[derive(Debug, Clone, PartialEq)]
pub struct Checked {
    pub needs: Result<Vec<setup::Need>, String>,
}

impl Done {
    pub fn said(s: impl Into<String>) -> Done {
        Done {
            said: s.into(),
            select: None,
            forget: Vec::new(),
            hand: None,
            gave_up: false,
            ask_native: false,
            setup: None,
            renamed: None,
            carried: None,
            unsent: None,
            topic: None,
            hide: Vec::new(),
            clean: None,
        }
    }

    /// A start in a harness's background that came to nothing, and why.
    pub fn gave_up(s: impl Into<String>) -> Done {
        Done {
            gave_up: true,
            ..Done::said(s)
        }
    }
}

/// `^f`: the search being typed, and the filter it started from — what `esc`
/// puts back.
pub struct Search {
    pub line: line::Line,
    pub before: String,
}

/// The list as last built, by what it was built with: `build` is the costly
/// part of a key or a draw, so it is done once per change rather than once
/// per question asked of the list. Rows by their place in `App::rows`.
struct Built {
    filter: String,
    slots: Vec<Slot>,
}

enum Slot {
    Group(Head),
    Row(usize),
}

pub struct App {
    pub home: Home,
    pub config: Config,
    /// What is never to read, from `config.reader.ignore`.
    pub ignore: Ignore,
    /// When `config.json` was last read or written here: one changed since
    /// (`rl mcp` carrying a row on) is read again (`heard_config`).
    config_at: Option<std::time::SystemTime>,
    /// Every row, as the files and the harnesses last said.
    pub rows: Vec<Row>,
    /// The harnesses' own sessions, as their listers last said.
    pub native: Said,
    /// Counts what the rows are read from changing (a reload, the
    /// harnesses' rows): a read off the UI thread begun before is passed
    /// over (`read_done`).
    read: u64,
    /// The checkouts of the projects' folders.
    pub checkouts: Checkouts,
    /// What `git status` last said of the sessions' own worktrees: the
    /// markdown changed there (`docs::sweep`), asked off the UI thread.
    pub sweeps: Sweeps,
    /// A sweep is to start now (`main_loop`): the reader closed on a file
    /// in a session's worktree.
    pub sweep_now: bool,
    badges: Badges,
    pub(super) gh: Prs,
    /// The pull requests of what is on the list, as `gh` last said.
    pub prs: Look,
    /// A line the cursor goes to once it is on the list: a session just
    /// started in a harness's background, not listed yet.
    pub awaiting: Option<String>,
    /// Where the cursor goes when the line it is on leaves the list, best
    /// first (`near_keys`): kept from when a remove began, for whichever
    /// reload takes the line away — the file watch's, the tick's or the
    /// remove's own — and dropped once the cursor moves (`select`).
    pub near: Vec<String>,
    /// The harnesses are to be asked for their sessions now (`main_loop`).
    pub ask_native: bool,
    /// What the list is narrowed to (`query`).
    pub filter: String,
    pub search: Option<Search>,
    /// The command line at the foot of the list (`cmdline`).
    pub cmd: CmdLine,
    /// The programs on `PATH`, read the first time the line wants them.
    pub commands: OnceCell<Commands>,
    /// Their reading under way off the UI thread (`scan_commands`), which
    /// the first that wants them takes.
    pub(super) scanning: Cell<Option<std::sync::mpsc::Receiver<Commands>>>,
    /// The folder `rl` was started in: where a line starts with nothing
    /// under the cursor.
    pub started_in: PathBuf,
    pub mode: Mode,
    /// Set by `enter`: what the terminal goes to next (`main_loop`).
    pub hand: Option<Hand>,
    /// Stops and starts under way.
    pub work: JoinSet<Done>,
    /// What setup runs with (`/setup`, and the start's check); none where
    /// this `rl` could not say where it is.
    pub setup_host: Option<setup::Host>,
    /// How setup stands, once the start's check has said.
    pub setup: Option<Result<Vec<setup::Need>, String>>,
    /// `/setup` asked for the wizard: the terminal goes to it next
    /// (`main_loop`).
    pub wizard: bool,
    /// `/report` asked for the report: the terminal goes to it next
    /// (`main_loop`).
    pub reporting: Option<Option<String>>,
    /// The `rl` this list was started from, kept to see a new build put
    /// there (`rebuilt`); none where it could not be read.
    pub rebuilt: Option<crate::rebuilt::Watch>,
    /// How that file stood at the last tick.
    pub rebuilt_seen: crate::rebuilt::Seen,
    /// `/restart` asked to carry the list on in the build there now
    /// (`main_loop`).
    pub restarting: bool,
    /// The drift notice as last read, and when its file was last written.
    pub drift: RefCell<(Option<std::time::SystemTime>, Option<String>)>,
    /// The update notice as last read, and when its file was last written.
    pub update: RefCell<(Option<std::time::SystemTime>, Option<String>)>,
    /// The line under the cursor, by key.
    pub sel: Option<String>,
    /// When the cursor last moved: a peek waits for it to settle.
    pub moved: Instant,
    /// `space`: the peek pane, while it is open (`peek`).
    pub peek: Option<super::peek::Peeking>,
    /// Peeks under way, each on a blocking thread of its own.
    pub peeks: JoinSet<super::peek::Peeked>,
    /// How many lines the peek pane showed, as last drawn.
    pub peek_h: Cell<u16>,
    /// Where the list's window starts, as last drawn.
    pub scroll: Cell<usize>,
    /// Where the list last drew, for the mouse.
    pub hit: RefCell<ListHit>,
    /// How tall the list was, for paging.
    pub list_h: Cell<u16>,
    /// How wide the command line's text may run (`draw::line_room`), as
    /// last drawn: where `↑`/`↓` find its rows wrap. Not drawn yet: no
    /// wrapping, the lines as typed.
    pub line_room: Cell<usize>,
    /// Your to-dos, as last read and in the order they are listed.
    pub todos: Vec<crate::store::todo::Item>,
    /// Why they could not be read again, while they cannot.
    pub todos_unread: Option<String>,
    /// `/todo`: the box that lists them, while it is open (`todo`).
    pub todo_box: Option<super::todo::Todos>,
    /// `ctrl+]` or `/open` alone: the markdown files of a project to pick
    /// from, while it is open (`reader::pick`).
    pub picker: Option<super::reader::pick::Picker>,
    /// Its files being found, off the UI thread.
    pub picks: JoinSet<super::reader::pick::Found>,
    /// The picker's tab last chosen (a `reader.groups` name; none: `all`),
    /// for the next one opened.
    pub pick_tab: Option<String>,
    /// The picker's files last found over each folder (and whether for no
    /// session in particular), shown at once when it is opened there again.
    pub pick_last: HashMap<(PathBuf, bool), Vec<super::reader::pick::Cand>>,
    /// `/open`: the reader over the list, while it is open (`reader`).
    pub reader: Option<Box<super::reader::Reader>>,
    /// What `git status` says of the reader's file, being asked off the UI
    /// thread.
    pub reader_git: JoinSet<super::reader::GitSaid>,
    /// A session `read` paused under the picker and reader (`over`).
    pub over: Option<super::over::Over>,
    /// The picker over it is done: the terminal goes back to it next
    /// (`main_loop`).
    pub back_to: bool,
    /// What tells a session it has mail, by its harness's name: the notes
    /// the reader sends go through it (tests put a stand-in here).
    pub harnesses: fn(&str) -> Option<&'static dyn rl_detect::harness::Harness>,
    /// Whether the keys stand as a grid in the footer's place (`^h`).
    pub help: bool,
    pub flash: Option<(String, Instant)>,
    pub arm: Option<Arm>,
    pub quit: bool,
    /// `rl edit`: the harness's prompt file, which the reader's `s` writes
    /// the notes into (quoted), then quits; the reader is all there is.
    pub edit_into: Option<std::path::PathBuf>,
    /// `rl edit`, or `ctrl+g` on a row: the harness whose last reply the
    /// reader is on.
    pub edit_harness: String,
    /// `ctrl+g` on a row: the reader is on its session's last reply, and
    /// the notes on it go to that session as mail.
    pub on_reply: bool,
    /// The list as last built (`lines`); none once what it is built from
    /// changed (`rebuild`).
    built: RefCell<Option<Built>>,
}

impl App {
    /// The list over `home`: its prefs from `config.json` and its rows from
    /// the files. Starts the badges asking, so it needs a runtime.
    pub fn new(home: Home) -> Result<App> {
        let config_at = config_at(&home);
        let config = Config::load(&home)?;
        super::help::bind(&config.keys);
        let badges = Badges::new(home.plugins_dir(), badges::EVERY, badges::WAIT);
        let mut app = App {
            home,
            ignore: Ignore::of(&config.reader),
            config,
            config_at,
            rows: Vec::new(),
            native: Said::default(),
            read: 0,
            checkouts: Checkouts::new(),
            sweeps: Sweeps::default(),
            sweep_now: false,
            badges,
            gh: Prs::default(),
            prs: Look::default(),
            awaiting: None,
            near: Vec::new(),
            ask_native: false,
            filter: String::new(),
            search: None,
            cmd: CmdLine::default(),
            commands: OnceCell::new(),
            scanning: Cell::new(None),
            started_in: std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")),
            mode: Mode::List,
            hand: None,
            work: JoinSet::new(),
            setup_host: setup::Host::real().ok(),
            setup: None,
            wizard: false,
            reporting: None,
            rebuilt: crate::rebuilt::Watch::own(),
            rebuilt_seen: crate::rebuilt::Seen::Same,
            restarting: false,
            drift: RefCell::default(),
            update: RefCell::default(),
            sel: None,
            moved: Instant::now(),
            peek: None,
            peeks: JoinSet::new(),
            peek_h: Cell::new(0),
            scroll: Cell::new(0),
            hit: RefCell::default(),
            list_h: Cell::new(0),
            line_room: Cell::new(usize::MAX),
            todos: Vec::new(),
            todos_unread: None,
            todo_box: None,
            picker: None,
            picks: JoinSet::new(),
            pick_tab: None,
            pick_last: HashMap::new(),
            reader: None,
            reader_git: JoinSet::new(),
            over: None,
            back_to: false,
            harnesses: sources::harness,
            help: false,
            flash: None,
            arm: None,
            quit: false,
            edit_into: None,
            on_reply: false,
            edit_harness: String::new(),
            built: RefCell::new(None),
        };
        app.reload();
        Ok(app)
    }

    pub fn prefs(&self) -> &ListPrefs {
        &self.config.list
    }

    /// The rows again, from the session and hook files and the native rows
    /// last said. A project new to the list gets its checkout at once; the
    /// rest wait for the tick.
    pub fn reload(&mut self) {
        let _all = trace::span("reload");
        self.heard_config();
        self.read += 1;
        let rows = read_rows(&self.home, &self.native, &self.ignore, &self.sweeps);
        self.take_rows(rows);
    }

    /// What reading the rows again takes, for `read_rows` off the UI
    /// thread; `read_done` takes what it read.
    pub fn to_read(&mut self) -> (u64, Home, Said, Ignore, Sweeps) {
        self.heard_config();
        (
            self.read,
            self.home.clone(),
            self.native.clone(),
            self.ignore.clone(),
            self.sweeps.clone(),
        )
    }

    /// What a sweep of the sessions' worktrees takes (`Sweeps::sweep`, off
    /// the UI thread): each agent's folder, and whether it is active.
    pub fn to_sweep(&self) -> (Sweeps, Vec<(PathBuf, bool)>) {
        let now = Timestamp::now();
        let sessions = self
            .rows
            .iter()
            .filter(|r| r.kind == rl_core::state::RunKind::Agent)
            .map(|r| (r.cwd.clone(), crate::docs::active(r, now)))
            .collect();
        (self.sweeps.clone(), sessions)
    }

    /// The rows read off the UI thread for `to_read`'s `read`. Passed over
    /// where they were read before what the list has now — a reload since,
    /// or the harnesses' rows changed — false then.
    pub fn read_done(&mut self, read: u64, rows: Vec<Row>) -> bool {
        if read != self.read {
            return false;
        }
        let _all = trace::span("reload.taken");
        self.take_rows(rows);
        true
    }

    /// `rows`, just read, on the list.
    fn take_rows(&mut self, rows: Vec<Row>) {
        self.rows = rows;
        self.read_todos();
        self.rebuild();
        let folders = rows::project_folders(&self.rows, &self.config.list);
        if folders
            .iter()
            .any(|f| !self.checkouts.contains_key(f) && git::toplevel(f).is_some())
        {
            self.regit();
        }
        let settle = trace::span("reload.settle");
        self.settle();
        drop(settle);
        if let Some(k) = self.awaiting.take() {
            if self.keys().contains(&k) {
                self.select(Some(k));
            } else {
                self.awaiting = Some(k);
            }
        }
    }

    /// `config.json` read again where another (`rl mcp`) changed it since
    /// it was last read or written here; one that does not read is passed
    /// over.
    fn heard_config(&mut self) {
        let at = config_at(&self.home);
        if at == self.config_at {
            return;
        }
        self.config_at = at;
        if let Ok(c) = Config::load(&self.home) {
            self.ignore = Ignore::of(&c.reader);
            super::help::bind(&c.keys);
            self.config = c;
        }
    }

    /// The projects' checkouts again, what their badges last said, and the
    /// pull requests of what is on the list.
    pub fn regit(&mut self) {
        let _all = trace::span("regit");
        let folders = rows::project_folders(&self.rows, &self.config.list);
        // `gh-pr` is Relay's own; the others are commands.
        let (gh, commands): (Vec<String>, Vec<String>) =
            self.config.badges.iter().cloned().partition(|b| b == prs::BADGE);
        self.checkouts = git::checkouts(&folders, &self.badges, &commands);
        self.prs = match gh.is_empty() {
            true => Look::default(),
            false => self.gh.look(&self.rows, &mut self.checkouts),
        };
        self.rebuild();
    }

    /// What the harnesses' listers now say. A name you gave one of their
    /// rows that its harness now calls it too is Relay's no longer: the
    /// harness's own stands alone (a rename that reached it).
    pub fn heard(&mut self, said: Said) {
        self.heard_native(said);
        self.reload();
    }

    /// `heard`, but for reading the rows again: that is the caller's
    /// (`main_loop` does it off the UI thread).
    pub fn heard_native(&mut self, said: Said) {
        let _all = trace::span("heard");
        self.native = said;
        // What is being read now has the harnesses' old rows.
        self.read += 1;
        let same: Vec<String> = self
            .native
            .rows
            .iter()
            .map(|n| (sources::key_of(n), &n.name))
            .filter(|(k, name)| self.config.list.names.get(k) == Some(*name))
            .map(|(k, _)| k)
            .collect();
        if !same.is_empty() {
            self.change_prefs(|p| {
                for k in &same {
                    p.names.remove(k);
                }
            });
        }
    }

    /// The native rows, as if every lister had answered with them.
    #[cfg(test)]
    pub fn set_native(&mut self, rows: Vec<crate::sources::NativeRow>) {
        let answered = sources::native_listers()
            .iter()
            .map(|l| l.harness().to_string())
            .collect();
        self.heard(Said {
            rows,
            answered,
            failing: Vec::new(),
        });
    }

    /// The list as it stands: its lines, narrowed by the filter. Built
    /// once per change (`rebuild`, or another filter), then read from that.
    pub fn lines(&self) -> Vec<Line<'_>> {
        self.with_built(|slots| slots.iter().map(|s| self.line_of(s)).collect())
    }

    /// The line under the cursor's key, and only that one made.
    pub fn line_keyed(&self, key: &str) -> Option<Line<'_>> {
        self.with_built(|slots| {
            slots
                .iter()
                .find(|s| match s {
                    Slot::Group(h) => h.key == key,
                    Slot::Row(i) => self.rows[*i].key == key,
                })
                .map(|s| self.line_of(s))
        })
    }

    /// Keys of the list's lines, in order: every header and every row.
    pub fn keys(&self) -> Vec<String> {
        self.with_built(|slots| {
            slots
                .iter()
                .map(|s| match s {
                    Slot::Group(h) => h.key.clone(),
                    Slot::Row(i) => self.rows[*i].key.clone(),
                })
                .collect()
        })
    }

    /// What the list was built from changed: the rows, the checkouts or the
    /// prefs. Every change to them comes through here; the filter is
    /// compared as the list is read.
    pub fn rebuild(&mut self) {
        *self.built.get_mut() = None;
    }

    fn line_of(&self, s: &Slot) -> Line<'_> {
        match s {
            Slot::Group(h) => Line::Group(h.clone()),
            Slot::Row(i) => Line::Session(&self.rows[*i]),
        }
    }

    /// `f` over the list as built for the filter in force, built first
    /// where it is not.
    fn with_built<T>(&self, f: impl FnOnce(&[Slot]) -> T) -> T {
        let mut built = self.built.borrow_mut();
        if built.as_ref().is_none_or(|b| b.filter != self.filter) {
            let _build = trace::span("build");
            // Every row a line holds is one of `self.rows`: found by where it is.
            let at: HashMap<*const Row, usize> = self
                .rows
                .iter()
                .enumerate()
                .map(|(i, r)| (r as *const Row, i))
                .collect();
            let slots = self
                .lines_with(&self.filter)
                .into_iter()
                .map(|l| match l {
                    Line::Group(h) => Slot::Group(h),
                    Line::Session(r) => Slot::Row(at[&(r as *const Row)]),
                })
                .collect();
            *built = Some(Built {
                filter: self.filter.clone(),
                slots,
            });
        }
        f(&built.as_ref().expect("built just now").slots)
    }

    /// The list as it would stand with this filter.
    pub fn lines_with(&self, filter: &str) -> Vec<Line<'_>> {
        rows::build(
            &self.rows,
            &Context {
                prefs: &self.config.list,
                filter,
                checkouts: &self.checkouts,
            },
        )
    }

    /// Changes the list's prefs and keeps them in `config.json`
    /// (`Config::change`): read again first, so what another list kept
    /// meanwhile stays. A file that does not read is never written over: the
    /// change stands on this list only, and the footer says why. What does
    /// not write is said there too.
    pub fn change_prefs(&mut self, change: impl FnOnce(&mut ListPrefs)) {
        let (mut change, mut changed) = (Some(change), None);
        let kept = Config::change(&self.home, |c| {
            if let Some(f) = change.take() {
                f(&mut c.list);
            }
            changed = Some(c.clone());
        });
        match (kept, changed) {
            (Ok(now), _) => {
                self.config = now;
                self.config_at = config_at(&self.home);
            }
            (Err(e), Some(now)) => {
                self.config = now;
                self.say(format!("config.json: {e:#}"));
            }
            (Err(e), None) => {
                if let Some(f) = change.take() {
                    f(&mut self.config.list);
                }
                self.say(format!("not kept: config.json does not read ({e:#})"));
            }
        }
        self.rebuild();
        self.settle();
    }

    pub fn toggle_agents(&mut self) {
        self.change_prefs(|p| p.show_agents = !p.show_agents);
    }

    pub fn toggle_shells(&mut self) {
        self.change_prefs(|p| p.show_shells = !p.show_shells);
    }

    pub fn toggle_hidden(&mut self) {
        self.change_prefs(|p| p.show_hidden = !p.show_hidden);
    }

    /// `^s`: by project, then by state, then by topic, and round again.
    pub fn toggle_grouping(&mut self) {
        let next = match self.prefs().grouping {
            Grouping::Project => Grouping::State,
            Grouping::State => Grouping::Topic,
            Grouping::Topic => Grouping::Project,
        };
        self.group_by(next);
    }

    /// The list grouped by `g`.
    pub fn group_by(&mut self, g: Grouping) {
        self.change_prefs(|p| p.grouping = g);
    }

    pub fn say(&mut self, s: impl Into<String>) {
        self.flash = Some((s.into(), Instant::now()));
    }

    /// What the footer says for a moment, while it still does: `FLASH` for
    /// each of its lines.
    pub fn flashing(&self) -> Option<&str> {
        self.flash
            .as_ref()
            .filter(|(m, at)| at.elapsed() < FLASH * m.lines().count().max(1) as u32)
            .map(|(m, _)| m.as_str())
    }

    /// The programs on `PATH`, read once.
    pub fn commands(&self) -> &Commands {
        commands_of(&self.commands, &self.scanning)
    }

    /// `PATH` read off the UI thread, from now: a big one takes a while,
    /// and the first frame and the first key do not wait for it.
    pub fn scan_commands(&self) {
        if self.commands.get().is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new().name("rl-path".into()).spawn(move || {
            let _ = tx.send(Commands::from_env());
        });
        if spawned.is_ok() {
            self.scanning.set(Some(rx));
        }
    }

    /// What the line would start, its `topic:` words aside (`topics::take`),
    /// or nothing; `PATH` is not wanted while nothing is typed.
    fn detected_in(&self, text: &str) -> Option<cmdline::Detected<'static>> {
        let text = crate::topics::take(text).0;
        if text.trim().is_empty() {
            return None;
        }
        cmdline::detect(&text, rows::registry(), self.commands(), &self.config.list.default)
    }

    /// The topic a line typed now files what it starts under: its
    /// `topic:<name>` word, else, in the topic view, the topic of the header
    /// or row under the cursor. None for a `/` command, or on `no topic`.
    /// A name that is a topic's already, whatever its case, is that topic.
    pub fn filing(&self) -> Option<String> {
        let text = self.cmd.line.text();
        if super::slash::is_command(text.trim()) {
            return None;
        }
        let name = match crate::topics::take(text).1 {
            Some(n) => n,
            None if self.config.list.grouping == Grouping::Topic => match self.selected()? {
                Line::Group(h) => h.key.strip_prefix("t:").filter(|n| !n.is_empty())?.to_string(),
                Line::Session(r) => self.config.list.topic_of.get(&r.key)?.clone(),
            },
            None => return None,
        };
        let kept = self
            .config
            .list
            .topics
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(&name));
        Some(kept.map_or(name, |t| t.name.clone()))
    }

    /// Where a line typed now starts: the project root of the row under the
    /// cursor (the project it is listed under — not its own folder, which
    /// for a session in a worktree is that worktree), or the project the
    /// cursor is on, else where `rl` was started.
    pub fn line_folder(&self) -> PathBuf {
        let here = match self.selected() {
            Some(Line::Session(r)) => Some(rows::project_of(r, &rows::Names::new(&self.config.list.names))),
            Some(Line::Group(h)) if h.is_project() => Some(h.workspace.clone()),
            _ => None,
        };
        here.filter(|p| p.is_dir()).unwrap_or_else(|| self.started_in.clone())
    }

    /// Where the reader looks for the row under the cursor: the checkout
    /// its session works in, where that is a worktree of its project, else
    /// the project (`line_folder`).
    pub fn reading_folder(&self) -> PathBuf {
        match self.selected() {
            Some(Line::Session(r)) => self.reading_folder_of(r),
            _ => self.line_folder(),
        }
    }

    /// Where the reader looks for the session of `r`, from the list or
    /// attached alike: the checkout it works in, where that is a worktree
    /// of its project, else its project (where that is a folder), else
    /// where `rl` was started.
    pub fn reading_folder_of(&self, r: &crate::sources::Row) -> PathBuf {
        own_checkout(Some(&r.cwd)).unwrap_or_else(|| {
            Some(rows::project_of(r, &rows::Names::new(&self.config.list.names)))
                .filter(|p| p.is_dir())
                .unwrap_or_else(|| self.started_in.clone())
        })
    }

    /// What the line typed would start, if anything is typed.
    pub fn detected(&self) -> Option<cmdline::Detected<'static>> {
        self.detected_in(self.cmd.line.text())
    }

    /// The line's ghost again, after a key changed it.
    pub fn retyped(&mut self) {
        let (folder, name) = (self.line_folder(), self.name_here());
        let cmds = commands_of(&self.commands, &self.scanning);
        self.cmd.typed(&cmdline::Ctx {
            folder: &folder,
            reg: rows::registry(),
            cmds,
            name: name.as_deref(),
            topics: &self.config.list.topics,
            default: &self.config.list.default,
        });
    }

    /// The window's title: how things stand, as the header says it.
    pub fn title(&self) -> String {
        self.headline(&self.lines())
    }

    /// The tally of what the list shows, and of your to-dos.
    pub fn headline(&self, lines: &[Line]) -> String {
        let title = rows::headline(lines, &self.filter);
        match self.todo_tally() {
            Some(t) => format!("{title} · {t}"),
            None => title,
        }
    }
}

/// Every row, from the session and hook files under `home` and the
/// harnesses' rows `native` said: the costly part of a reload, which
/// touches nothing of the list's, so it can be done off the UI thread.
pub fn read_rows(home: &Home, native: &Said, ignore: &Ignore, sweeps: &Sweeps) -> Vec<Row> {
    let files = trace::span("reload.files");
    let held = sessions::list(home);
    let hooked = state::list(home, Timestamp::now());
    drop(files);
    let made = trace::span("reload.rows");
    let mut rows = sources::rows(&held, &hooked, &native.rows, &native.answered);
    drop(made);
    let _docs = trace::span("reload.docs");
    crate::docs::read(home, &mut rows, ignore, &sweeps.changed());
    rows
}

/// The programs on `PATH`: as kept, else as the scan under way says (waited
/// for), else read now.
pub(super) fn commands_of<'a>(
    kept: &'a OnceCell<Commands>,
    scanning: &Cell<Option<std::sync::mpsc::Receiver<Commands>>>,
) -> &'a Commands {
    kept.get_or_init(|| {
        scanning
            .take()
            .and_then(|rx| rx.recv().ok())
            .unwrap_or_else(Commands::from_env)
    })
}

/// When `config.json` in `home` was last changed; None where it is not.
fn config_at(home: &Home) -> Option<std::time::SystemTime> {
    std::fs::metadata(home.config_json()).and_then(|m| m.modified()).ok()
}

/// The linked worktree `cwd` is in, if it is in one: a session there reads
/// its own copy of the project's files.
pub fn own_checkout(cwd: Option<&std::path::Path>) -> Option<PathBuf> {
    crate::git::own_checkout(cwd?)
}
