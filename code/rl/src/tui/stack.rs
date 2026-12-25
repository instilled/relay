//! `impl App` — the stack a session's pull request is in, at the top of the
//! peek: each one's number and build, title, the sessions on its branch, and
//! what failed or still runs. A line each, and one more for every session
//! after the first.

use super::app::App;
use super::draw::{HARNESS_W, WORD_W, cap_spans};
use super::peek::plain;
use super::theme;
use crate::prs::{Build, Entry};
use crate::rows::{Names, fit};
use crate::sources::Row;
use ratatui::style::Style;
use ratatui::text::Span;
use rl_core::state::RunKind;

/// The widest a title is drawn.
const TITLE_MOST: usize = 40;

type Spans = Vec<Span<'static>>;

impl App {
    /// The agents on `e`'s branch, the session peeked at, `r`, first.
    fn sessions_on(&self, r: &Row, e: &Entry) -> Vec<&Row> {
        let mut on: Vec<&Row> = self
            .rows
            .iter()
            .filter(|x| x.kind == RunKind::Agent || x.key == r.key)
            .filter(|x| self.prs.is_on(&x.key, &r.key, &e.branch))
            .collect();
        on.sort_by_key(|x| x.key != r.key);
        on
    }

    /// How many rows the peek at `r` needs for its stack and the rule under it.
    pub(super) fn stack_h(&self, r: &Row) -> u16 {
        let Some((stack, _)) = self.prs.stack(&r.key) else {
            return 0;
        };
        let lines: usize = stack.iter().map(|e| self.sessions_on(r, e).len().max(1)).sum();
        (lines + usize::from(stack.len() > 1) + 1) as u16
    }

    /// The stack `r`'s pull request is in, `w` wide and `room` lines at most,
    /// those around its own; none where it has none.
    pub(super) fn stack_lines(&self, r: &Row, w: usize, room: usize) -> Vec<Spans> {
        let Some((stack, own)) = self.prs.stack(&r.key) else {
            return vec![];
        };
        if room == 0 {
            return vec![];
        }
        let marks: Vec<Spans> = stack
            .iter()
            .map(|e| {
                let mut s = vec![Span::styled(e.tree.clone(), theme::dim())];
                s.extend(theme::pr(&e.shown));
                s
            })
            .collect();
        let marks_w = marks.iter().map(|m| width(m)).max().unwrap_or(0);
        // The title has what the other columns leave, within reason.
        let title_w = w
            .saturating_sub(2 + marks_w + 2 + 2 + HARNESS_W + WORD_W + 1 + 24)
            .clamp(10, TITLE_MOST);
        let names = Names::new(&self.config.list.names);
        let mut lines: Vec<Spans> = Vec::new();
        let mut at = 0;
        for (i, (e, mark)) in stack.iter().zip(marks).enumerate() {
            let mut l = match i == own {
                true => {
                    at = lines.len();
                    vec![Span::styled("▸ ", theme::needs())]
                }
                false => vec![Span::raw("  ")],
            };
            let pad = marks_w - width(&mark);
            l.extend(mark);
            l.push(Span::raw(" ".repeat(pad + 2)));
            let title = if i == own { theme::name() } else { Style::default() };
            l.push(Span::styled(fit(&plain(&e.title), title_w), title));
            l.push(Span::raw("  "));
            let left = width(&l);
            let on = self.sessions_on(r, e);
            match on.first() {
                Some(s) => l.extend(session(s)),
                None => {
                    let none = match self.prs.in_main(&r.key, &e.branch) {
                        true => "main checkout",
                        false => "no session",
                    };
                    l.push(Span::styled(fit(none, HARNESS_W + WORD_W + 1), theme::dim()));
                }
            }
            if let Some(n) = &e.note {
                l.push(Span::styled(plain(n), note(e.shown.build)));
            }
            lines.push(l);
            for s in on.iter().skip(1) {
                let mut l = vec![Span::raw(" ".repeat(left))];
                l.extend(session(s));
                l.push(Span::styled(names.title(s).to_string(), theme::dim()));
                lines.push(l);
            }
        }
        // Too many for the room: those around its own, and how many there are.
        let head = usize::from(stack.len() > 1 && room > 1);
        let shown = room - head;
        if lines.len() > shown {
            let from = at.saturating_sub(shown / 2).min(lines.len() - shown);
            lines = lines.drain(from..from + shown).collect();
        }
        if head > 0 {
            let words = format!("stack of {} on {}", stack.len(), plain(&stack[0].base));
            lines.insert(0, vec![Span::styled(words, theme::dim())]);
        }
        lines.into_iter().map(|l| cap_spans(l, w)).collect()
    }
}

fn width(s: &[Span]) -> usize {
    s.iter().map(Span::width).sum()
}

/// A session's harness and how it stands, in columns.
fn session(r: &Row) -> Spans {
    vec![
        Span::styled(fit(&r.harness, HARNESS_W - 1), theme::dim()),
        Span::raw(" "),
        Span::styled(fit(&r.words, WORD_W), theme::state(r.state)),
        Span::raw(" "),
    ]
}

/// The colour of what is said of a build.
fn note(b: Option<Build>) -> Style {
    match b {
        Some(Build::Failed) => Style::default().fg(theme::BAD),
        Some(Build::Running) => Style::default().fg(theme::LIVE),
        _ => theme::dim(),
    }
}
