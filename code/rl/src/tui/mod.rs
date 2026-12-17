//! The list: every session — Relay's, those an agent's hooks told of, and
//! the harnesses' own — live from the files under the Relay home, grouped by
//! project, by state or by topic (see `rows`). It reads again when a file under
//! `sessions/` or `state/` changes, everything (git and badges too) every few
//! seconds, and asks the harnesses for their own sessions in the background;
//! all of it only while the list is open.
//!
//! Layout: the header (the tally, the filters and the grouping), the list,
//! the command line (where a search is typed too, while one is open), and
//! the footer's hints; how things stand rides the window's title too.

mod act;
mod app;
mod cmdline;
mod draw;
mod help;
mod input;
mod keys;
mod line;
mod live;
mod mark;
mod menu;
mod onboard;
mod over;
mod peek;
mod reader;
mod remove;
pub mod report;
mod restart;
mod select;
mod slash;
pub(crate) mod theme;
mod update;
pub mod wizard;

#[cfg(test)]
mod over_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod to_read_tests;

pub use app::App;
use app::{Hand, To};
pub use cmdline::expand;

use crate::store::sessions;
use crate::{attach, badges, sources, trace};
use anyhow::Result;
use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, Event, EventStream, KeyEventKind,
    KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use crossterm::terminal::supports_keyboard_enhancement;
use futures::StreamExt;
use rl_core::Home;
use std::io::Write;
use std::time::Duration;

/// How often everything is read again, the git checkouts and badges too.
const REFRESH: Duration = Duration::from_secs(3);
/// How often the harnesses are asked for their own sessions.
const NATIVE_EVERY: Duration = Duration::from_secs(5);

/// Opens the list on this terminal, until `^c ^c`.
pub async fn run(home: &Home) -> Result<()> {
    trace::since_born("start.before_list");
    let store = trace::span("start.store");
    home.ensure_store()?;
    sessions::sweep(home);
    if let Err(e) = badges::seed(home) {
        tracing::debug!("badges not seeded: {e:#}");
    }
    // `config.schema.json` and `config.md`, where missing or another rl's.
    if let Err(e) = crate::schema::ensure(home) {
        tracing::debug!("config schema or guide not written: {e:#}");
    }
    drop(store);
    let made = trace::span("start.app");
    let mut app = App::new(home.clone())?;
    // A `/restart`'s view, carried on.
    if let Some(blob) = crate::rebuilt::list_resume() {
        app.resume_from(blob);
    }
    drop(made);
    // Once a day while the list runs: a newer release, installed or said.
    update::watch(home.clone());
    // Listened for before the screen is taken: a signal that comes while the
    // terminal is being set up waits for the loop, which gives it back.
    let mut stop = attach::Stop::new()?;
    guard_panics();
    let screen = trace::span("start.screen");
    let (mut terminal, settling) = take_screen();
    drop(screen);
    let result = app.main_loop(&mut terminal, &mut stop, settling).await;
    // A stop during an attach leaves with the screen already given back.
    if result.as_ref().map_or(true, |on_screen| *on_screen) {
        leave_screen();
    }
    let result = result.map(|_| ());
    // The title back to the terminal's own.
    let _ = write!(std::io::stdout(), "{}", crate::attach::title(""));
    let _ = std::io::stdout().flush();
    result
}

/// `rl edit`'s reader, made ready off screen: on `harness`'s last reply
/// (`reply`), its `s` writing the notes into `into` (the harness's prompt
/// file) and done. The agent's folder is this one's: the harness starts its
/// editor where it works. An error, and nothing was shown.
pub fn editing(home: &Home, reply: &std::path::Path, into: &std::path::Path, harness: &str) -> Result<App> {
    home.ensure_store()?;
    let cwd = std::env::current_dir().unwrap_or_default();
    App::editing(home.clone(), reply, into, harness, &cwd)
}

/// `rl edit`: the reader alone (`editing`) on this terminal until it is
/// done. `q` leaves `into` as it was.
pub async fn edit(mut app: App) -> Result<()> {
    guard_panics();
    let (mut terminal, settling) = take_screen();
    let mut title = String::new();
    // Inside, so a first frame that fails gives the screen back too.
    let result: Result<()> = async {
        app.frame(&mut terminal, &mut title)?;
        settling.done();
        let mut input = EventStream::new();
        while !app.quit && app.reader.is_some() {
            app.frame(&mut terminal, &mut title)?;
            tokio::select! {
                ev = input.next() => app.events(ev, &mut input).await?,
                Some(done) = app.work.join_next(), if !app.work.is_empty() => {
                    if let Ok(d) = done {
                        app.done(d);
                    }
                }
            }
        }
        Ok(())
    }
    .await;
    leave_screen();
    result
}

impl App {
    /// Runs until `^c ^c` or a signal in `stop`; whether the screen is ours
    /// still (it is not where a stop came during an attach).
    async fn main_loop(
        &mut self,
        terminal: &mut ratatui::DefaultTerminal,
        stop: &mut attach::Stop,
        settling: Settling,
    ) -> Result<bool> {
        // The listers start asking at once, each on its own; the first frame
        // does not wait for them: their rows join the list as they answer.
        let listers = trace::span("start.listers");
        let mut native = live::Native::start(sources::native_listers(), NATIVE_EVERY);
        drop(listers);
        self.scan_commands();
        let mut title = String::new();
        // The first frame goes up while the terminal settles; what is left of
        // the settle is spent on the rest of the start, then the input is
        // read.
        self.frame(terminal, &mut title)?;
        trace::since_born("start");
        let watching = trace::span("start.watch");
        let mut watch = match live::Watch::start(&self.home) {
            Ok(w) => Some(w),
            Err(e) => {
                self.say(format!("not watching the files ({e}) · the list reads them every 3s"));
                None
            }
        };
        drop(watching);
        self.check_setup();
        settling.done();
        trace::since_born("start.settled");
        let mut input = EventStream::new();
        let mut tick = tokio::time::interval(REFRESH);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        tick.tick().await;
        // A change under the watched folders reads them again once the burst
        // has had `DEBOUNCE` to settle.
        let mut due: Option<tokio::time::Instant> = None;
        // The rows read again off the UI thread (`Reads`): the files' changes,
        // the tick, and what the harnesses say are read there, so a key
        // meanwhile is not kept waiting.
        let mut reads = Reads::default();
        // The sessions' worktrees, asked what markdown changed in them.
        let mut sweeper = Sweeper::default();
        sweeper.ask(self);
        // What woke the list, and when: timed to its frame (`trace`).
        let mut woke: Option<(&'static str, Option<std::time::Instant>)> = None;
        while !self.quit {
            self.frame(terminal, &mut title)?;
            if let Some((why, at)) = woke.take() {
                trace::since(why, at);
            }
            let peek_at = self.peek_due().map(tokio::time::Instant::from_std);
            let reader_at = self.reader_due().map(tokio::time::Instant::from_std);
            tokio::select! {
                ev = input.next() => {
                    woke = Some(("frame.key", trace::now()));
                    self.events(ev, &mut input).await?;
                }
                () = stop.recv() => self.quit = true,
                () = changed(&mut watch) => {
                    due.get_or_insert_with(|| tokio::time::Instant::now() + live::DEBOUNCE);
                }
                () = until(due) => {
                    due = None;
                    reads.ask(self);
                }
                _ = tick.tick() => {
                    woke = Some(("frame.tick", trace::now()));
                    self.look_rebuilt();
                    self.regit();
                    reads.ask(self);
                    sweeper.ask(self);
                }
                new = sweeper.next() => {
                    if new {
                        reads.ask(self);
                    }
                    sweeper.again(self);
                }
                () = native.changed() => {
                    woke = Some(("frame.native", trace::now()));
                    let said = native.said();
                    self.heard_native(said);
                    reads.ask(self);
                }
                read = reads.next() => {
                    woke = Some(("frame.read", trace::now()));
                    match read {
                        Some((at, rows)) => {
                            self.read_done(at, rows);
                        }
                        // The read went wrong: read here instead.
                        None => self.reload(),
                    }
                    reads.again(self);
                }
                Some(done) = self.work.join_next(), if !self.work.is_empty() => {
                    woke = Some(("frame.work", trace::now()));
                    match done {
                        Ok(d) => self.done(d),
                        Err(e) => self.say(format!("{e}")),
                    }
                }
                // The peek pane: the row under the cursor asked once it has
                // settled, and again while it stays; what came, shown.
                () = until(peek_at) => self.ask_peek(),
                Some(found) = self.picks.join_next(), if !self.picks.is_empty() => {
                    if let Ok(f) = found {
                        self.picked(f);
                    }
                }
                // The reader's file and notes, looked at for a change.
                () = until(reader_at) => self.reader_look(),
                Some(said) = self.reader_git.join_next(), if !self.reader_git.is_empty() => {
                    if let Ok(g) = said {
                        self.git_said(g);
                    }
                }
                Some(peeked) = self.peeks.join_next(), if !self.peeks.is_empty() => {
                    woke = Some(("frame.peek", trace::now()));
                    if let Ok(p) = peeked {
                        self.peeked(p);
                    }
                }
            }
            if std::mem::take(&mut self.ask_native) {
                native.ask_now();
            }
            if std::mem::take(&mut self.sweep_now) {
                sweeper.ask(self);
            }
            // A key, or a conversation carried on, gives the terminal away:
            // the session gets it, passed through; the list comes back when
            // it lets go. The harnesses are not asked meanwhile. A session
            // `read` paused, once its picker is done, gets it back.
            let next = match self.hand.take() {
                Some(hand) => Some((hand, None, None)),
                None if std::mem::take(&mut self.back_to) => self.over.take().map(|o| (o.hand, o.paused, o.mark)),
                None => None,
            };
            if let Some((hand, paused, here)) = next {
                // What woke the list is not timed over the attach.
                woke = None;
                trace::begin(match hand.to {
                    To::Held(_) => "attach.held",
                    _ => "attach.native",
                });
                drop(input);
                hand_screen();
                native.pause();
                let watch = attach::Watch {
                    detach: self.config.keys.detach,
                    read: Some(self.config.keys.read),
                };
                let handed = tokio::select! {
                    handed = hand_over(&self.home, &hand, paused, here, watch) => handed,
                    // Dropping the attach lets go: a held session's
                    // connection closes (it keeps running), raw mode is
                    // given back.
                    () = stop.recv() => return Ok(false),
                };
                trace::end("return.handback");
                native.resume();
                // A native attach lets go on a stop by itself, and says
                // nothing; the list stops with it, screen untouched.
                if stop.came() {
                    return Ok(false);
                }
                let screen = trace::span("return.screen");
                let (t, settling) = take_screen();
                *terminal = t;
                drop(screen);
                title.clear();
                // The list read again and drawn while the terminal settles;
                // then what came in the handover is dropped.
                let back = trace::span("return.back");
                match handed {
                    Handed::Back(words) => self.back(&hand.key, words),
                    // `read`: the session goes on under the picker.
                    Handed::Read(paused, here) => self.read_over(hand, paused, here),
                }
                drop(back);
                self.frame(terminal, &mut title)?;
                trace::end("return.held");
                trace::end("return.native");
                settling.done();
                input = EventStream::new();
            }
            // `/setup`: the wizard has the terminal, under the list's
            // screen, until it is over; then the list again, checked anew.
            if std::mem::take(&mut self.wizard) {
                let Some(host) = self.setup_host.clone() else { continue };
                drop(input);
                leave_screen();
                native.pause();
                let home = self.home.clone();
                let ran =
                    tokio::task::spawn_blocking(move || wizard::run(&home, &host, wizard::model::Came::List)).await;
                native.resume();
                let (t, settling) = take_screen();
                *terminal = t;
                title.clear();
                match ran {
                    Ok(Ok(o)) => self.say(o.said),
                    Ok(Err(e)) => self.say(format!("setup: {e:#}")),
                    Err(e) => self.say(format!("setup: {e}")),
                }
                self.check_setup();
                self.frame(terminal, &mut title)?;
                settling.done();
                input = EventStream::new();
            }
            // `/restart`: the terminal given back as on a quit, and the
            // list carried on in the build there now; where that fails,
            // the list again, and why.
            if std::mem::take(&mut self.restarting) {
                match self.restart_command(std::env::args_os().collect()) {
                    Err(why) => self.say(why),
                    Ok(mut cmd) => {
                        drop(input);
                        leave_screen();
                        let _ = write!(std::io::stdout(), "{}", crate::attach::title(""));
                        let _ = std::io::stdout().flush();
                        // Returns only where it failed, SIGPIPE ignored
                        // again.
                        let e = crate::rebuilt::exec_command(&mut cmd);
                        let (t, settling) = take_screen();
                        *terminal = t;
                        title.clear();
                        self.say(format!("/restart: {e}"));
                        self.frame(terminal, &mut title)?;
                        settling.done();
                        input = EventStream::new();
                    }
                }
            }
            // `/report`: the report has the terminal, as the wizard does.
            if let Some(bug) = self.reporting.take() {
                drop(input);
                leave_screen();
                native.pause();
                let home = self.home.clone();
                let ran = tokio::task::spawn_blocking(move || report::from_list(&home, bug)).await;
                native.resume();
                let (t, settling) = take_screen();
                *terminal = t;
                title.clear();
                match ran {
                    Ok(Ok(said)) => self.say(format!("/report: {said}")),
                    Ok(Err(e)) => self.say(format!("report: {e:#}")),
                    Err(e) => self.say(format!("report: {e}")),
                }
                self.frame(terminal, &mut title)?;
                settling.done();
                input = EventStream::new();
            }
        }
        Ok(true)
    }

    /// The list drawn, as one update of the screen where the terminal
    /// takes it so (synchronized output), and the window's title where it
    /// changed.
    fn frame(&self, terminal: &mut ratatui::DefaultTerminal, title: &mut String) -> Result<()> {
        let drawing = trace::now();
        let mut out = std::io::stdout();
        let _ = write!(out, "{SYNC_ON}");
        let drawn = terminal.draw(|f| self.draw(f));
        let _ = write!(out, "{SYNC_OFF}");
        let _ = out.flush();
        drawn?;
        trace::since("draw", drawing);
        let now = self.title();
        if now != *title {
            let _ = write!(out, "{}", crate::attach::title(&now));
            let _ = out.flush();
            *title = now;
        }
        Ok(())
    }
}

/// The rows read again off the UI thread, one read at a time: one asked for
/// while another runs follows it, so what changed meanwhile is not missed.
#[derive(Default)]
struct Reads {
    task: Option<tokio::task::JoinHandle<(u64, Vec<sources::Row>)>>,
    again: bool,
}

impl Reads {
    /// A read of what `app` is read from now, or once the one under way is
    /// done.
    fn ask(&mut self, app: &mut App) {
        if self.task.is_some() {
            self.again = true;
            return;
        }
        let (at, home, native, ignore, sweeps) = app.to_read();
        self.task = Some(tokio::task::spawn_blocking(move || {
            (at, app::read_rows(&home, &native, &ignore, &sweeps))
        }));
    }

    /// The read asked for while the last one ran, now.
    fn again(&mut self, app: &mut App) {
        if std::mem::take(&mut self.again) {
            self.ask(app);
        }
    }

    /// What the read under way read, once it is done; `None` where it went
    /// wrong. Never, with none under way.
    async fn next(&mut self) -> Option<(u64, Vec<sources::Row>)> {
        let Some(task) = self.task.as_mut() else {
            return std::future::pending().await;
        };
        let read = task.await.ok();
        self.task = None;
        read
    }
}

/// The sessions' worktrees asked what markdown changed in them
/// (`docs::sweep`), off the UI thread: never more than one sweep at a
/// time, one asked meanwhile run once after it.
#[derive(Default)]
struct Sweeper {
    task: Option<tokio::task::JoinHandle<bool>>,
    again: bool,
}

impl Sweeper {
    /// A sweep of the checkouts due now, or once the one under way is done.
    fn ask(&mut self, app: &App) {
        if self.task.is_some() {
            self.again = true;
            return;
        }
        let (sweeps, sessions) = app.to_sweep();
        self.task = Some(tokio::task::spawn_blocking(move || sweeps.sweep(&sessions)));
    }

    /// The sweep asked for while the last one ran, now.
    fn again(&mut self, app: &App) {
        if std::mem::take(&mut self.again) {
            self.ask(app);
        }
    }

    /// Whether the sweep under way found something new, once it is done.
    /// Never, with none under way.
    async fn next(&mut self) -> bool {
        let Some(task) = self.task.as_mut() else {
            return std::future::pending().await;
        };
        let new = task.await.unwrap_or(false);
        self.task = None;
        new
    }
}

/// Synchronized output (mode 2026): what is written between the two is
/// shown at once, not as it comes. A terminal without it ignores both.
const SYNC_ON: &str = "\x1b[?2026h";
const SYNC_OFF: &str = "\x1b[?2026l";

/// The most events taken in one go before the list is drawn again.
const BURST: usize = 256;

impl App {
    /// `first`, and every event already waiting after it, before the list
    /// is drawn again: a swipe's wheel ticks, or keys typed ahead, cost one
    /// draw rather than one each. Stops at one that hands the terminal over
    /// or quits: what follows is not the list's.
    async fn events<S>(&mut self, first: Option<std::io::Result<Event>>, more: &mut S) -> Result<()>
    where
        S: futures::Stream<Item = std::io::Result<Event>> + Unpin,
    {
        let mut ev = first;
        for taken in 1.. {
            match ev {
                Some(Ok(e)) => self.event(e),
                Some(Err(e)) => return Err(e.into()),
                None => self.quit = true,
            }
            if self.quit || self.hand.is_some() || self.back_to || taken == BURST {
                break;
            }
            // Polled with this task's own waker: what is not there yet wakes
            // the loop as it would have.
            match futures::poll!(more.next()) {
                std::task::Poll::Ready(next) => ev = next,
                std::task::Poll::Pending => break,
            }
        }
        Ok(())
    }

    fn event(&mut self, e: Event) {
        if trace::on() {
            match &e {
                Event::Key(k) => trace::note(format_args!("key {:?} {:?} {:?}", k.code, k.modifiers, k.kind)),
                Event::Mouse(m) => trace::note(format_args!(
                    "mouse {:?} {},{} {:?}",
                    m.kind, m.column, m.row, m.modifiers
                )),
                Event::Paste(s) => trace::note(format_args!("paste {} bytes", s.len())),
                other => trace::note(format_args!("event {other:?}")),
            }
        }
        match e {
            Event::Key(k) if k.kind != KeyEventKind::Release => self.key(input::typed(k)),
            Event::Mouse(m) => self.mouse(m),
            Event::Paste(s) => self.paste(&s),
            _ => {}
        }
    }
}

/// A panic gives the terminal back before it is printed, or the message is
/// lost in the alternate screen and the shell is left raw. (ratatui's own
/// hook leaves raw mode and the screen; this adds the mouse, paste and
/// keyboard modes and the caret.)
pub(crate) fn guard_panics() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            leave_screen();
            before(info);
        }));
    });
}

/// What came of handing the terminal over.
enum Handed {
    /// Let go of, or ended: the words for the footer.
    Back(String),
    /// `read`: the session goes on — a native one paused here, with the mark
    /// that says you are attached to it — while the list's picker has the
    /// screen.
    Read(
        Option<Box<attach::native::Paused>>,
        Option<crate::store::attached::Mark>,
    ),
}

/// The terminal handed to what `enter` asked for (or given back to one
/// `read` paused), until it is let go of, ends or `read` is pressed; then
/// what came of it.
async fn hand_over(
    home: &Home,
    hand: &Hand,
    paused: Option<Box<attach::native::Paused>>,
    here: Option<crate::store::attached::Mark>,
    watch: attach::Watch,
) -> Handed {
    let title = &hand.title;
    match &hand.to {
        To::Held(meta) => {
            // You, attached: mail for it meanwhile is not typed into it,
            // nor while the picker is over it.
            let here = here.or_else(|| crate::store::attached::mark(home, &meta.harness, &meta.name));
            match attach::held::attach(home, meta, watch).await {
                Ok(attach::Ended::Read) => Handed::Read(None, here),
                Ok(ended) => Handed::Back(back_words(title, &ended)),
                Err(e) => Handed::Back(format!("attach {title}: {e:#}")),
            }
        }
        To::Argv { argv, .. } => {
            // Mail for it meanwhile is left to its hooks: it is not stopped
            // under you, nor while the picker is over it.
            let here = here.or_else(|| mark(home, &hand.key));
            let ran = match paused {
                Some(p) => attach::native::resume(*p, title, watch).await,
                None => attach::native::hold(argv, None, &annotate_env(home, hand), title, watch).await,
            };
            native_handed(title, ran, here)
        }
        To::Here { argv, cwd } => {
            let ran = match paused {
                Some(p) => attach::native::resume(*p, title, watch).await,
                None => attach::native::hold(argv, Some(cwd), &annotate_env(home, hand), title, watch).await,
            };
            native_handed(title, ran, None)
        }
    }
}

/// What a harness's terminal started here is run with for ctrl+g annotate
/// (`annotate::annotate_env`), by its profile in `home`'s registry.
fn annotate_env(home: &Home, hand: &Hand) -> Vec<(String, String)> {
    let registry = rl_detect::Registry::load(home).unwrap_or_else(|_| rl_detect::Registry::builtin());
    match (registry.profile(&hand.harness), std::env::current_exe()) {
        (Some(p), Ok(rl)) => {
            let mut env = crate::annotate::annotate_env(home, p, &rl);
            if p.name == "codex" && !env.is_empty() {
                // A fresh TUI must not inherit an outer attach's thread.
                let id = match &hand.to {
                    To::Argv { session_id, .. } => session_id.as_str(),
                    _ => "",
                };
                env.push((crate::annotate::CODEX_SESSION.into(), id.into()));
            }
            env
        }
        _ => Vec::new(),
    }
}

/// What came of a native attach.
fn native_handed(
    title: &str,
    ran: anyhow::Result<attach::native::Back>,
    here: Option<crate::store::attached::Mark>,
) -> Handed {
    match ran {
        Ok(attach::native::Back::Read(p)) => Handed::Read(Some(p), here),
        Ok(attach::native::Back::Detached) => Handed::Back(back_words(title, &attach::Ended::Detached)),
        Ok(attach::native::Back::Ended(exit)) => {
            Handed::Back(back_words(title, &attach::held::exit_words(title, &exit).0))
        }
        Err(e) => Handed::Back(format!("attach {title}: {e:#}")),
    }
}

/// The mark that says you are attached to the native row `key`
/// (`n:<harness>:<id>`); none for any other row.
fn mark(home: &Home, key: &str) -> Option<crate::store::attached::Mark> {
    let mut parts = key.splitn(3, ':');
    let (Some("n"), Some(harness), Some(id)) = (parts.next(), parts.next(), parts.next()) else {
        return None;
    };
    crate::store::attached::mark(home, harness, id)
}

/// What the footer says once an attach is over.
pub fn back_words(title: &str, ended: &attach::Ended) -> String {
    match ended {
        attach::Ended::Detached | attach::Ended::Read | attach::Ended::Left => {
            format!("let go of {title} · it keeps going")
        }
        attach::Ended::Exit { how, .. } => format!("{title} ended ({how})"),
        attach::Ended::Closed => format!("lost the connection to {title} · it may still be going"),
    }
}

/// The watch's next change; never, with no watch.
async fn changed(watch: &mut Option<live::Watch>) {
    match watch {
        Some(w) => w.changed().await,
        None => std::future::pending().await,
    }
}

/// When `due` comes; never, with nothing due.
async fn until(due: Option<tokio::time::Instant>) {
    match due {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

/// Whether this terminal speaks the kitty keyboard protocol — asked once, the
/// first time we take the screen, and remembered. The query is a terminal
/// round-trip (it writes an escape sequence and reads the reply); asking it
/// again at every screen handoff would fire that query just as we hand stdin
/// to a session, and its reply would leak into it — the stray `^[[?…c` an
/// attached agent would otherwise see. So we ask exactly once.
fn kitty_supported() -> bool {
    static SUPPORTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *SUPPORTED.get_or_init(|| supports_keyboard_enhancement().unwrap_or(false))
}

/// Take the screen, and — where the terminal speaks the kitty keyboard
/// protocol — ask it to report modifiers on keys the base protocol folds
/// away (shift on the arrows), and to say what shift made of a key (see
/// `input::typed`). Terminals that don't (Terminal.app, older tmux) simply
/// see no flags.
///
/// The screen is not shown until the first frame is drawn (synchronized
/// output, begun here; `App::frame` ends it), so a terminal that has it
/// never shows the session's screen half taken away, nor a blank one. The
/// terminal is then settling: the first frame is drawn meanwhile, and
/// `Settling::done` drops what came in the handover before the input is
/// read.
fn take_screen() -> (ratatui::DefaultTerminal, Settling) {
    trace::note(format_args!("screen.taken"));
    let _ = write!(std::io::stdout(), "{SYNC_ON}");
    // Coming back from a session, the screen is whatever it left: a
    // full-screen agent keeps its own alternate screen, its scroll region and
    // its colours when it is let go of mid-session, and every mode it asked
    // the terminal for — focus reports, mouse tracking. Leave that screen so
    // ours starts fresh, put the region, the colours and the modes back, and
    // ask for our mouse in the same write: with no mouse reporting between a
    // session letting go and the list asking, a terminal (or tmux) turns the
    // wheel — a trackpad's momentum too — into arrow keys, and the cursor
    // walks the list.
    let _ = crossterm::execute!(
        std::io::stdout(),
        crossterm::style::Print("\x1b[?1049l\x1b[r\x1b[0m\x1b[?1004l\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l"),
        crossterm::style::Print(MOUSE_ON)
    );
    let term = ratatui::init();
    // The first diff skips blank cells. Erase the session directly because
    // Terminal::clear first queries the cursor and skips the erase if the
    // reply is lost during handover. We don't need the old cursor position.
    let _ = crossterm::execute!(
        std::io::stdout(),
        crossterm::terminal::Clear(crossterm::terminal::ClearType::All),
        crossterm::cursor::MoveTo(0, 0)
    );
    if kitty_supported() {
        // A session's own keyboard flags would change what every key sends
        // us: none, then ours.
        let _ = crossterm::execute!(
            std::io::stdout(),
            crossterm::style::Print("\x1b[=0;1u"),
            PushKeyboardEnhancementFlags(
                KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
                    | KeyboardEnhancementFlags::REPORT_ALL_KEYS_AS_ESCAPE_CODES
                    | KeyboardEnhancementFlags::REPORT_ALTERNATE_KEYS
            )
        );
    }
    // The wheel and a click reach the list. This also takes the terminal's own
    // drag-to-select, so hold shift (option, on macOS) to copy text as before.
    // A paste comes whole.
    let _ = crossterm::execute!(std::io::stdout(), EnableBracketedPaste);
    (
        term,
        Settling {
            since: std::time::Instant::now(),
        },
    )
}

/// The screen just taken, our modes set `since`: until `SETTLE` after, what
/// the input holds is the handover's.
#[must_use]
struct Settling {
    since: std::time::Instant,
}

impl Settling {
    /// The input is whatever came while the screen changed hands: a
    /// session's answers to questions it put to the terminal just before
    /// letting go, and keys or wheel the terminal made of a scroll in between
    /// — never ours (see `input`). Taken once the terminal has had `SETTLE`
    /// with our modes, so what was on its way is dropped too; what was done
    /// since they were set (the first frame) counts towards it.
    fn done(self) {
        self.wait();
        input::discard_pending(std::io::stdin());
        trace::note(format_args!("screen.settled"));
    }

    /// Until `SETTLE` after our modes were set.
    fn wait(&self) {
        std::thread::sleep(self.left());
    }

    /// What is left of `SETTLE`: what was done since our modes were set
    /// counts towards it.
    fn left(&self) -> std::time::Duration {
        SETTLE.saturating_sub(self.since.elapsed())
    }
}

/// How long the terminal has, with our modes set, before what it sent in
/// the handover is dropped.
const SETTLE: std::time::Duration = std::time::Duration::from_millis(60);

/// Clicks, drags and the wheel, in SGR (and RXVT) coordinates: crossterm's
/// `EnableMouseCapture` without any-event tracking (`?1003`), so a pointer
/// that merely moves sends nothing. A hover does nothing on the list, and a
/// swipe of the wheel would otherwise come with a stream of moves.
/// `DisableMouseCapture` turns all of it off again.
const MOUSE_ON: &str = "\x1b[?1000h\x1b[?1002h\x1b[?1015h\x1b[?1006h";

/// Hand the screen back, popping any enhancement flags we pushed and giving
/// the mouse back to whoever has the terminal next.
///
/// And the caret. Drawing hides the terminal's cursor, and `ratatui::restore`
/// leaves raw mode and the alternate screen but never shows it again; a
/// session attached next would get a terminal with its cursor switched off,
/// and most never switch it back on. The next draw hides it again.
/// The screen handed to a session: left as `leave_screen` leaves it, but
/// inside a synchronized update, so the terminal keeps showing the list until
/// the session's own screen is there — never the shell's screen from before
/// `rl` in between. The attach ends the update once it is (see
/// `attach::Synced`); a terminal without synchronized output ignores it.
fn hand_screen() {
    let _ = write!(std::io::stdout(), "{SYNC_OFF}{SYNC_ON}");
    let _ = std::io::stdout().flush();
    let _ = crossterm::execute!(std::io::stdout(), DisableMouseCapture, DisableBracketedPaste);
    if kitty_supported() {
        let _ = crossterm::execute!(std::io::stdout(), PopKeyboardEnhancementFlags);
    }
    ratatui::restore();
    let _ = crossterm::execute!(std::io::stdout(), crossterm::cursor::Show);
}

fn leave_screen() {
    // A screen taken and left before its first frame (a failure, a panic)
    // ends its synchronized update too.
    let _ = write!(std::io::stdout(), "{SYNC_OFF}");
    let _ = crossterm::execute!(std::io::stdout(), DisableMouseCapture, DisableBracketedPaste);
    if kitty_supported() {
        let _ = crossterm::execute!(std::io::stdout(), PopKeyboardEnhancementFlags);
    }
    ratatui::restore();
    let _ = crossterm::execute!(std::io::stdout(), crossterm::cursor::Show);
}
