//! `impl App` — `space`: a peek at the session under the cursor, in a pane
//! under the list, without attaching to it. What it shows is its harness's
//! to say (`Harness::peek`): asked off the list's thread, so a harness slow
//! to answer never holds a key up; asked again as the cursor settles on
//! another row, and every `AGAIN` while it stays. Nothing is sent to the
//! session.
//!
//! Above it, the pull requests its branch stands among (`stack`).

use super::app::App;
use super::theme;
use crate::rows::{Line as ListLine, Names, fit};
use crate::sources::{self, Row};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use rl_core::state::{RunKind, RunState};
use rl_detect::harness::Peek;
use std::time::{Duration, Instant};

/// How long the cursor rests on a row before it is peeked at: a key held
/// down asks nothing of the rows it passes.
pub const SETTLE: Duration = Duration::from_millis(150);
/// How often the row it rests on is asked again.
pub const AGAIN: Duration = Duration::from_millis(1500);
/// How many lines are asked of the harness: what the pane may be scrolled
/// back through.
const HISTORY: usize = 200;
/// The most rows the pane takes, and the fewest the list keeps beside it.
const PANE_MOST: u16 = 16;
const LIST_LEAST: u16 = 4;
/// The fewest of the session's own lines beside its stack.
const BODY_LEAST: u16 = 3;

/// The pane, while it is open.
#[derive(Debug, Default)]
pub struct Peeking {
    /// What it shows: the row's key, and what its harness said of it.
    pub shown: Option<(String, Peek)>,
    /// When that was said.
    pub at: Option<Instant>,
    /// The row last asked of, while its answer is on its way.
    pub asked: Option<String>,
    /// How many lines it is scrolled up from the bottom.
    pub back: usize,
}

/// What `enter` does with a line typed while peek takes a reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplyLine {
    /// Nothing but blanks: it attaches, as on an empty line.
    Blank,
    /// A `/` command: it runs.
    Command,
    /// Words for a session that waits on a permission: none are sent, it
    /// says to attach.
    Permission,
    /// Words: they are mailed to the session.
    Reply,
}

/// What a peek came to: the row's key, and what its harness said.
pub type Peeked = (String, Peek);

/// How tall the pane is under a list area `h` tall, its title line too:
/// none where the list would have too little left. It grows by `more`, what
/// stands above the session's lines, while the list keeps a third.
pub fn pane_h(h: u16, more: u16) -> u16 {
    let pane = (h * 2 / 5).min(PANE_MOST);
    if pane < 3 || h.saturating_sub(pane) < LIST_LEAST {
        return 0;
    }
    (pane + more).min(h - LIST_LEAST.max(h / 3)).max(pane)
}

/// What came of a mail `App::mail_row` sent: to whom, what it said, and
/// what `mcp::deliver` answered.
pub(super) struct Mailed {
    pub home: rl_core::Home,
    pub address: String,
    pub text: String,
    pub result: Result<String, String>,
}

impl App {
    /// `ctrl+n`: the cursor on the next session after it that needs you,
    /// round the list. None does, and the footer says so. The peek pane,
    /// if open, follows as it does for any move.
    pub fn next_needing(&mut self) {
        let keys = self.keys();
        let needs = |k: &String| {
            matches!(
                self.line_keyed(k),
                Some(ListLine::Session(r)) if matches!(r.state, RunState::NeedsInput | RunState::Blocked)
            )
        };
        let from = self
            .sel
            .as_ref()
            .and_then(|s| keys.iter().position(|k| k == s))
            .unwrap_or(keys.len().saturating_sub(1));
        let next = (1..=keys.len())
            .map(|i| &keys[(from + i) % keys.len()])
            .find(|k| needs(k))
            .cloned();
        match next {
            Some(k) if Some(&k) == self.sel.as_ref() => self.say("nothing else needs you"),
            Some(k) => self.select(Some(k)),
            None => self.say("nothing needs you"),
        }
    }

    /// `space`: the pane opened on the session under the cursor, or closed.
    /// On a header, or on nothing, it stays shut and the footer says why.
    pub fn toggle_peek(&mut self) {
        if self.peek.take().is_some() {
            return;
        }
        if self.peek_row().is_none() {
            return self.say("space peeks at a session: put the cursor on one");
        }
        self.peek = Some(Peeking::default());
        self.ask_peek();
    }

    /// The session row the pane is for: the one under the cursor.
    pub fn peek_row(&self) -> Option<&Row> {
        match self.selected()? {
            ListLine::Session(r) => Some(r),
            ListLine::Group(_) => None,
        }
    }

    /// When the row under the cursor is next to be asked: once the cursor
    /// has settled on a row not shown yet, `AGAIN` after the last answer for
    /// the one shown. None while the pane is shut, it is on no session, or
    /// that row's answer is on its way.
    pub fn peek_due(&self) -> Option<Instant> {
        let p = self.peek.as_ref()?;
        let key = &self.peek_row()?.key;
        if p.asked.as_ref() == Some(key) {
            return None;
        }
        match (&p.shown, p.at) {
            (Some((k, _)), Some(at)) if k == key => Some(at + AGAIN),
            _ => Some(self.moved + SETTLE),
        }
    }

    /// Asks the harness of the row under the cursor what it is doing, on a
    /// blocking thread of its own; the answer comes to `peeked`.
    pub fn ask_peek(&mut self) {
        let Some(r) = self.peek_row() else { return };
        let (key, session) = (r.key.clone(), r.session.clone());
        let harness = sources::harness_of(&r.harness);
        let rows = HISTORY.max(self.peek_h.get() as usize);
        let Some(p) = self.peek.as_mut() else { return };
        p.asked = Some(key.clone());
        self.peeks
            .spawn_blocking(move || (key.clone(), harness.peek(&session, rows)));
    }

    /// What a peek came to: shown, where it is the row under the cursor's;
    /// else let go, the row it was for left behind.
    pub fn peeked(&mut self, (key, said): Peeked) {
        let here = self.peek_row().map(|r| r.key.clone());
        let Some(p) = self.peek.as_mut() else { return };
        if p.asked.as_ref() == Some(&key) {
            p.asked = None;
        }
        if here.as_ref() == Some(&key) {
            // The same row's answer again leaves the scroll where it was.
            if p.shown.as_ref().is_none_or(|(k, _)| *k != key) {
                p.back = 0;
            }
            p.shown = Some((key, said));
            p.at = Some(Instant::now());
        }
    }

    /// Whether the pane is on the screen as last drawn: open, on a session,
    /// and with the room to be drawn at all.
    fn pane_drawn(&self) -> bool {
        self.peek.is_some() && self.peek_h.get() > 0 && self.peek_row().is_some()
    }

    /// The agent session a line typed now is a reply to: the one under the
    /// cursor while its pane is drawn. A shell, a project or no pane has
    /// none, so the line is a new session's as ever.
    pub fn reply_to(&self) -> Option<&Row> {
        self.reply_where(self.pane_drawn())
    }

    /// The agent session under the cursor where its pane is (or is about to
    /// be) drawn: what a line typed now is a reply to.
    pub(super) fn reply_where(&self, drawn: bool) -> Option<&Row> {
        self.peek_row().filter(|r| drawn && r.kind == RunKind::Agent)
    }

    /// Mails `text` to the session under the cursor, from you; what came of
    /// it is said once it is delivered.
    pub(super) fn send_reply(&mut self, text: String) {
        let Some(row) = self.reply_to().cloned() else { return };
        self.mail_row(
            &row,
            text,
            |address| format!("replying to {address}…"),
            |sent| match sent.result {
                Ok(said) => super::app::Done::said(said),
                Err(e) => super::app::Done {
                    unsent: Some(sent.text),
                    ..super::app::Done::said(format!("reply to {} not sent: {e}", sent.address))
                },
            },
        );
    }

    /// Mails `text` to `row`'s session, from you (the list, as `relay`),
    /// addressed by its title: `saying` what is said meanwhile, and once it
    /// is delivered, off the UI thread, `done` what came of it. A reply from
    /// the pane, `/config`, and the reader's notes all go this way.
    pub(super) fn mail_row(
        &mut self,
        row: &Row,
        text: String,
        saying: impl FnOnce(&str) -> String,
        done: impl FnOnce(Mailed) -> super::app::Done + Send + 'static,
    ) {
        let address = Names::new(&self.config.list.names).title(row).to_string();
        let to = crate::mcp::Recipient::of_row(&self.home, &self.rows, row, &address);
        let (home, harnesses) = (self.home.clone(), self.harnesses);
        self.say(saying(&address));
        self.work.spawn_blocking(move || {
            let all: crate::mcp::Harnesses = Box::new(harnesses);
            let result = crate::mcp::deliver(&home, &all, to, crate::mcp::FROM_LIST, "relay", &text);
            done(Mailed {
                home,
                address,
                text,
                result,
            })
        });
    }

    /// `pgup`/`pgdn` while the pane is drawn: it scrolls a page back or
    /// forward through what was asked, no further than its first line or its
    /// last. False where there is no pane to scroll, so the keys are the
    /// list's.
    pub fn scroll_peek(&mut self, up: bool) -> bool {
        let page = self.peek_h.get() as usize;
        let drawn = self.pane_drawn();
        let Some(p) = self.peek.as_mut().filter(|_| drawn) else {
            return false;
        };
        let most = match &p.shown {
            Some((_, Peek::Lines(l))) => l.len().saturating_sub(page),
            _ => 0,
        };
        p.back = if up {
            (p.back + page).min(most)
        } else {
            p.back.saturating_sub(page)
        };
        true
    }

    /// The pane's rows under a list area `h` tall: none while it is shut or
    /// the cursor is on no session.
    pub fn peek_rows(&self, h: u16) -> u16 {
        match (&self.peek, self.peek_row()) {
            (Some(_), Some(r)) => pane_h(h, self.stack_h(r)),
            _ => 0,
        }
    }

    /// The pane in `area`: a box in the session's state colour. Its top edge
    /// carries the session's name, harness and how it stands; inside are the
    /// stack its pull request is in, where it has one, then its
    /// last lines as its harness gave them, or why there are none — or,
    /// while the first answer is on its way, an ellipsis. While it takes a
    /// reply (`open`) it has no bottom edge: the box runs on around the
    /// command line (`draw_reply_box`).
    pub fn draw_peek(&self, f: &mut Frame, area: Rect, open: bool) {
        let (Some(p), Some(r)) = (&self.peek, self.peek_row()) else {
            return;
        };
        let w = area.width as usize;
        let inner = w.saturating_sub(4);
        let inside = area.height.saturating_sub(if open { 1 } else { 2 });
        // The stack, a rule under it, and at least `BODY_LEAST` of the session.
        let stack = self.stack_lines(r, inner, inside.saturating_sub(1 + BODY_LEAST).into());
        let body_h = match stack.len() as u16 {
            0 => inside,
            n => inside - n - 1,
        };
        self.peek_h.set(body_h);
        let edge = edge(r);
        let names = Names::new(&self.config.list.names);
        let mut head = vec![
            Span::styled("╭─ ", edge),
            Span::styled(names.title(r).to_string(), theme::name()),
        ];
        let about: Vec<&str> = [r.harness.as_str(), r.words.as_str()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect();
        if !about.is_empty() {
            head.push(Span::styled(format!(" · {}", about.join(" · ")), edge));
        }
        // A file it wrote that waits for you: its first lines, not its screen.
        let unread = r.docs.as_ref().filter(|d| d.wants() && !d.head.is_empty());
        if let Some(d) = unread {
            let name = d
                .open
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            head.push(Span::styled(format!(" · to read {name}"), theme::tag(&d.tag)));
        }
        head.push(Span::styled(" ", edge));
        let used: usize = head.iter().map(Span::width).sum();
        if used + 1 > w {
            head = vec![Span::styled(
                fit(names.title(r), w).trim_end().to_string(),
                theme::name(),
            )];
        } else {
            head.push(Span::styled("─".repeat(w - used - 1), edge));
            head.push(Span::styled("╮", edge));
        }
        let quiet = |s: &str| (fit(s, inner).trim_end().to_string(), theme::dim());
        let said = |l: &str| (fit(&plain(l), inner).trim_end().to_string(), Style::default());
        let body: Vec<(String, Style)> = match &p.shown {
            _ if unread.is_some() => unread
                .into_iter()
                .flat_map(|d| d.head.iter())
                .take(body_h as usize)
                .map(|l| said(l))
                .collect(),
            Some((k, answer)) if *k == r.key => match answer {
                Peek::Lines(l) if l.is_empty() => vec![quiet("nothing on its screen yet")],
                Peek::Lines(l) => {
                    let to = l.len() - p.back.min(l.len().saturating_sub(body_h as usize));
                    let from = to.saturating_sub(body_h as usize);
                    l[from..to].iter().map(|l| said(l)).collect()
                }
                Peek::Nothing(why) => why.lines().take(body_h as usize).map(quiet).collect(),
            },
            _ => vec![quiet("…")],
        };
        let side = |spans: Vec<Span<'static>>| {
            let pad = inner.saturating_sub(spans.iter().map(Span::width).sum());
            let mut l = vec![Span::styled("│ ", edge)];
            l.extend(spans);
            l.push(Span::styled(format!("{} │", " ".repeat(pad)), edge));
            Line::from(l)
        };
        let mut lines = vec![Line::from(head)];
        if !stack.is_empty() {
            lines.extend(stack.into_iter().map(side));
            lines.push(joint(w, edge));
        }
        for i in 0..body_h as usize {
            let (text, style) = body.get(i).cloned().unwrap_or_default();
            lines.push(side(vec![Span::styled(text, style)]));
        }
        if !open {
            lines.push(bottom_edge(w, edge));
        }
        f.render_widget(Paragraph::new(lines), area);
    }

    /// What `enter` does with the line typed in the box for `r`, as
    /// `run_line` decides it.
    pub(super) fn reply_line(&self, r: &Row) -> ReplyLine {
        let text = self.cmd.line.text().trim();
        if text.is_empty() {
            ReplyLine::Blank
        } else if super::slash::is_command(text) {
            ReplyLine::Command
        } else if waits_on_permission(r) {
            ReplyLine::Permission
        } else {
            ReplyLine::Reply
        }
    }

    /// The peek box's foot while it takes a reply for `r`: a joint across
    /// the rule `over` the command line, a side at each end of the line's
    /// rows (`line`), and the bottom edge in the rule `under` it, with the
    /// keys there are: `enter` attaches on an empty line and sends a typed
    /// one, `esc` closes the pane or clears the line.
    pub(super) fn draw_reply_box(&self, f: &mut Frame, r: &Row, over: Rect, line: Rect, under: Rect) {
        let edge = edge(r);
        f.render_widget(Paragraph::new(joint(over.width as usize, edge)), over);
        let side = vec![Line::from(Span::styled("│", edge)); line.height as usize];
        for x in [line.x, (line.x + line.width).saturating_sub(1)] {
            let col = Rect { x, width: 1, ..line };
            f.render_widget(Paragraph::new(side.clone()), col);
        }
        let keys = match self.reply_line(r) {
            ReplyLine::Blank => "↑↓ session · pgup/pgdn scroll · enter attach · esc close",
            ReplyLine::Command => "↑↓ session · pgup/pgdn scroll · enter run · esc clear",
            ReplyLine::Permission => "↑↓ session · pgup/pgdn scroll · esc clear · enter on an empty line attaches",
            ReplyLine::Reply => "↑↓ session · pgup/pgdn scroll · enter send · esc clear",
        };
        let w = under.width as usize;
        let used = Span::raw(keys).width() + 4;
        let foot = if used + 2 > w {
            bottom_edge(w, edge)
        } else {
            Line::from(Span::styled(format!("╰─ {keys} {}╯", "─".repeat(w - used - 1)), edge))
        };
        f.render_widget(Paragraph::new(foot), under);
    }
}

/// What a session's hooks say it waits on while a permission prompt is up
/// (`waiting_for` in its profile), as its row's summary carries it.
const PERMISSION: &str = "permission prompt";

/// Whether a session waits on a permission: a reply typed to it would not
/// answer it, so attaching is the way. Only its hooks' words say so: a
/// summary that only mentions a permission is a task's, not a prompt's.
pub fn waits_on_permission(r: &Row) -> bool {
    matches!(r.state, RunState::NeedsInput | RunState::Blocked) && r.summary.as_deref() == Some(PERMISSION)
}

/// The colour of a session's box: its state's, in the foreground only; quiet
/// where the session is idle, finished or stopped.
pub fn edge(r: &Row) -> Style {
    let s = theme::state(r.state);
    match s.fg {
        Some(c) => Style::default().fg(c),
        None => theme::dim(),
    }
}

/// A rule across the box, `w` columns wide.
fn joint(w: usize, edge: Style) -> Line<'static> {
    let rule = format!("├{}┤", "─".repeat(w.saturating_sub(2)));
    Line::from(Span::styled(rule, edge))
}

/// The box's bottom edge, `w` columns wide.
fn bottom_edge(w: usize, edge: Style) -> Line<'static> {
    let rule = format!("╰{}╯", "─".repeat(w.saturating_sub(2)));
    Line::from(Span::styled(rule, edge))
}

/// A line as it may be drawn: a tab or any other control character a
/// harness left in it as a space.
pub(super) fn plain(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pane_takes_two_fifths_and_leaves_the_list_its_rows() {
        assert_eq!(pane_h(30, 0), 12);
        assert_eq!(pane_h(60, 0), PANE_MOST, "no taller than this");
        assert_eq!(pane_h(10, 0), 4);
        assert_eq!(pane_h(7, 0), 0, "too little left for the list");
        assert_eq!(pane_h(30, 6), 18, "room for the stack");
        assert_eq!(pane_h(30, 40), 20, "but the list keeps a third");
        assert_eq!(pane_h(7, 6), 0);
    }

    #[test]
    fn a_control_character_is_drawn_as_a_space() {
        assert_eq!(plain("a\tb\u{7}c"), "a b c");
    }
}
