//! `rl report` on a terminal, and `/report` in the list: one screen for a
//! bug in Relay and each harness change not yet reported, `tab` between
//! them. Everything is prefilled — the bug's description from what you
//! said, the harness change from what Relay noticed, what `rl doctor` says
//! (a tick to leave it out) — and shown word for word as it will be posted,
//! posted only when you choose to (`crate::report`).
//!
//! It draws in an inline viewport, as the setup wizard does, and leaves
//! what was posted in the scrollback. Your editor, for the description,
//! has the terminal while it runs.
//!
//! In the list, while a harness has changed under Relay and that is not
//! yet reported or dismissed, the footer's hints lead with a notice of it
//! (`drift::notice`), read again whenever its file changes. `/report`
//! hands the terminal to this screen; `/report dismiss` dismisses the
//! changes, posting nothing.

pub mod model;
pub mod view;

use super::app::App;
use crate::drift::{self, Event};
use crate::report::{self as rep, Gh};
use anyhow::{Context, Result};
use crossterm::event::{self, Event as Ev, KeyEventKind};
use model::{Change, Effect, Report};
use ratatui::backend::CrosstermBackend;
use ratatui::{Terminal, TerminalOptions, Viewport};
use rl_core::Home;
use std::io::Write;
use std::time::Duration;

/// The viewport's height, where the terminal is that tall.
const VIEW_H: u16 = 36;

/// `rl report` on a terminal: `bug`, what you said went wrong.
pub fn command(home: &Home, bug: Option<String>, with_doctor: bool) -> Result<()> {
    let done = run(home, bug, with_doctor)?;
    let mut out = std::io::stdout();
    if done.is_empty() {
        writeln!(out, "nothing posted")?;
    }
    for d in &done {
        writeln!(out, "{d}")?;
    }
    Ok(())
}

/// The screen until it is over: what was posted, each as it is said.
pub fn run(home: &Home, bug: Option<String>, with_doctor: bool) -> Result<Vec<String>> {
    let mut out = std::io::stdout();
    write!(out, "reading what rl doctor says…")?;
    out.flush()?;
    // Before the changes are read: its checks may notice more.
    let doctor = rep::doctor_text(home);
    let dir = drift::dir(home);
    let gh = Gh::find();
    let changes: Vec<Change> = drift::load(&dir)
        .into_iter()
        .filter(Event::pending)
        .map(|event| Change {
            existing: gh.as_ref().and_then(|g| g.existing(&event)),
            event,
        })
        .collect();
    write!(out, "\r\x1b[2K")?;
    out.flush()?;
    let mut r = Report::new(bug, changes, doctor, with_doctor, gh.is_some());
    super::guard_panics();
    while !r.ended {
        let Some(effect) = show(&mut r)? else { break };
        match effect {
            Effect::Edit => match edit(home, &r.description) {
                Ok(text) => r.edited(text),
                Err(e) => r.failed(format!("{e:#}")),
            },
            Effect::Post => {
                write!(out, "posting…")?;
                out.flush()?;
                let issue = r.issue();
                let posted = match r.change() {
                    Some(c) => rep::post_change(&dir, gh.as_ref(), &c.event, &issue),
                    None => rep::post(gh.as_ref(), &issue, &dir),
                };
                write!(out, "\r\x1b[2K")?;
                out.flush()?;
                match posted {
                    Ok(p) => r.posted(p.said()),
                    Err(e) => r.failed(format!("{e:#}")),
                }
            }
        }
    }
    Ok(r.done)
}

/// The screen on this terminal until it ends or a key asks for an effect;
/// the viewport cleared after and the terminal as it was.
fn show(r: &mut Report) -> Result<Option<Effect>> {
    crossterm::terminal::enable_raw_mode()?;
    let res = drive(r);
    let _ = crossterm::execute!(std::io::stdout(), crossterm::cursor::Show);
    let _ = crossterm::terminal::disable_raw_mode();
    res
}

fn drive(r: &mut Report) -> Result<Option<Effect>> {
    let (_, rows) = crossterm::terminal::size()?;
    let mut term = Terminal::with_options(
        CrosstermBackend::new(std::io::stdout()),
        TerminalOptions {
            viewport: Viewport::Inline(rows.clamp(1, VIEW_H)),
        },
    )?;
    let mut effect = None;
    while !r.ended && effect.is_none() {
        term.draw(|f| view::draw(r, f))?;
        if event::poll(Duration::from_millis(250))? {
            match event::read()? {
                Ev::Key(k) if k.kind != KeyEventKind::Release => effect = r.key(k),
                Ev::Resize(..) => term.autoresize()?,
                _ => {}
            }
        }
    }
    term.clear()?;
    Ok(effect)
}

/// `text` in your own editor (as `rl edit` finds it): what it holds once
/// the editor is done.
fn edit(home: &Home, text: &str) -> Result<String> {
    let dir = drift::dir(home);
    std::fs::create_dir_all(&dir).with_context(|| format!("making {}", dir.display()))?;
    let file = dir.join("bug.md");
    std::fs::write(&file, text)?;
    let setup = crate::config::Config::load(home).map(|c| c.setup).unwrap_or_default();
    let editor = crate::annotate::own_editor_cmd(
        &|k| std::env::var(k).ok(),
        setup.editor_was.as_deref(),
        setup.editor_found.as_deref(),
    );
    let status = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(format!("{editor} \"$@\""))
        .arg("sh")
        .arg(&file)
        .status()
        .with_context(|| format!("running {editor}"))?;
    let back = std::fs::read_to_string(&file);
    let _ = std::fs::remove_file(&file);
    anyhow::ensure!(
        status.success(),
        "{editor} exited with {status}: description kept as it was"
    );
    Ok(back?)
}

/// `/report` from the list: the screen, then — where a link was made to
/// open — a key to go back. The words for the footer.
pub fn from_list(home: &Home, bug: Option<String>) -> Result<String> {
    // The shell's screen as the list found it is no part of the report.
    let _ = crossterm::execute!(
        std::io::stdout(),
        crossterm::terminal::Clear(crossterm::terminal::ClearType::All),
        crossterm::cursor::MoveTo(0, 0)
    );
    let done = run(home, bug, true)?;
    if done.iter().any(|d| d.contains('\n')) {
        let mut out = std::io::stdout();
        for d in &done {
            writeln!(out, "{d}\n")?;
        }
        write!(out, "enter to go back to the list ")?;
        out.flush()?;
        let mut line = String::new();
        std::io::BufRead::read_line(&mut std::io::stdin().lock(), &mut line)?;
    }
    Ok(match done.as_slice() {
        [] => "nothing posted".into(),
        [one] if !one.contains('\n') => one.clone(),
        _ => format!("{} posted", done.len()),
    })
}

impl App {
    /// `/report [what went wrong]`: the report, once the list has let go
    /// of the terminal. With words, the bug is titled so and the screen
    /// opens on posting it.
    pub(super) fn report_now(&mut self, words: &str) {
        let words = words.trim();
        self.reporting = Some((!words.is_empty()).then(|| words.to_string()));
    }

    /// `/report dismiss`: the harness changes there are to report,
    /// dismissed.
    pub(super) fn dismiss_drift(&mut self) {
        match drift::dismiss(&drift::dir(&self.home)) {
            Ok(0) => self.say("nothing to dismiss"),
            Ok(n) => self.say(format!("dismissed {n} · rl doctor still lists it")),
            Err(e) => self.say(format!("report: {e:#}")),
        }
    }

    /// The footer's notice of drift, read again only when its file
    /// changed.
    pub fn drift_notice(&self) -> Option<String> {
        let file = drift::dir(&self.home).join("events.json");
        let at = std::fs::metadata(&file).and_then(|m| m.modified()).ok();
        let mut seen = self.drift.borrow_mut();
        if seen.0 != at || (at.is_none() && seen.1.is_some()) {
            *seen = (at, drift::notice(&drift::load(&drift::dir(&self.home))));
        }
        seen.1.clone()
    }
}
