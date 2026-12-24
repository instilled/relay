//! `impl App` — your to-do list (`store::todo`): `/todo <when> <what>` puts
//! one on it, formed from the session or project under the cursor, and
//! `/todo` alone opens the list of them all in a box over the rows, where a
//! line typed adds one, `space` ticks one off and `enter` goes to where it
//! was formed. One that is due stands in the footer and the header, and on
//! its session's row, which wants you as one waiting on you does.

use super::app::{App, Arm};
use super::draw::{viewport, wrap_rows};
use super::{line, theme};
use crate::rows::{self, Line as ListLine, Names, fit};
use crate::store::todo::{self, From, Item};
use crate::when;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use jiff::{Timestamp, Zoned};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use unicode_width::UnicodeWidthStr;

/// The column that says when: `tomorrow 09:00`, `28 Dec 09:00`.
const WHEN_W: usize = 14;
/// How many rows the item under the cursor has to say all of its text.
const WHOLE_H: usize = 3;

/// What a to-do is formed from.
#[derive(Debug, Clone)]
pub struct Origin {
    project: PathBuf,
    session: Option<From>,
}

/// `/todo`: the to-do list, while it is open.
pub struct Todos {
    /// The item under the cursor, by id.
    sel: Option<String>,
    /// What is typed: a new one, or the one being edited.
    line: line::Line,
    editing: Option<String>,
    /// What one added here is formed from: where the cursor was on the list.
    from: Origin,
    top: Cell<usize>,
    /// Where the items were last drawn, for the mouse.
    hit: RefCell<(Rect, Vec<Option<String>>)>,
}

impl App {
    /// The to-dos again, and each row's own on it.
    pub(super) fn read_todos(&mut self) {
        match todo::load(&self.home) {
            Ok(items) => {
                self.todos = items;
                self.todos_unread = None;
            }
            // What was read last stands; the box says why it is not newer.
            Err(e) => self.todos_unread = Some(format!("todo.json does not read: {e}")),
        }
        todo::mark(&self.home, &mut self.rows, &self.todos, Timestamp::now());
    }

    /// What is under the cursor, as a to-do keeps it: the session and its
    /// project, or the project; elsewhere, the project `rl` was started in.
    fn origin_here(&self) -> Origin {
        let names = Names::new(&self.config.list.names);
        match self.selected() {
            Some(ListLine::Session(r)) => Origin {
                project: rows::project_of(r, &names),
                session: Some(From {
                    key: crate::mcp::mail_key(r),
                    row: r.key.clone(),
                    name: names.title(r).to_string(),
                }),
            },
            Some(ListLine::Group(h)) if h.is_project() => Origin {
                project: h.workspace.clone(),
                session: None,
            },
            _ => Origin {
                project: crate::git::project(&self.started_in).unwrap_or_else(|| self.started_in.clone()),
                session: None,
            },
        }
    }

    /// `/todo <when> <what>`, on what is under the cursor; alone, the list.
    pub(super) fn todo_command(&mut self, arg: &str) {
        let from = self.origin_here();
        if !arg.is_empty() {
            self.add_todo(arg, from);
            return;
        }
        self.help = false;
        self.peek = None;
        self.read_todos();
        self.rebuild();
        self.todo_box = Some(Todos {
            sel: self.todos.first().map(|i| i.id.clone()),
            line: line::Line::default(),
            editing: None,
            from,
            top: Cell::new(0),
            hit: RefCell::default(),
        });
    }

    /// Puts what `typed` says on the list; its id.
    fn add_todo(&mut self, typed: &str, from: Origin) -> Option<String> {
        let now = Zoned::now();
        let (due, text) = parts(typed, &now);
        match todo::add(&self.home, &text, due, from.project, from.session, None) {
            Ok(id) => {
                self.say(match due {
                    Some(d) => format!("to do, {}: {text} · /todo lists them", when::say(d, &now)),
                    None => format!("to do: {text} · /todo lists them"),
                });
                self.todos_changed();
                Some(id)
            }
            Err(e) => {
                self.say_unkept(&e);
                None
            }
        }
    }

    fn say_unkept(&mut self, e: &std::io::Error) {
        self.say(format!("not kept: todo.json: {e}"));
    }

    fn todos_changed(&mut self) {
        self.read_todos();
        self.rebuild();
        self.settle();
    }

    /// Changes the item `id` where it is there still; whether it was kept.
    fn change_todo(&mut self, id: &str, f: impl FnOnce(&mut Item)) -> bool {
        let kept = todo::change_one(&self.home, id, f);
        if let Err(e) = &kept {
            self.say_unkept(e);
        }
        self.todos_changed();
        kept.is_ok()
    }

    /// Where the box's cursor is among the items: the first, where its item
    /// is gone.
    fn todo_at(&self) -> usize {
        let sel = self.todo_box.as_ref().and_then(|b| b.sel.as_ref());
        sel.and_then(|id| self.todos.iter().position(|i| i.id == *id))
            .unwrap_or(0)
    }

    fn select_todo(&mut self, at: usize) {
        let id = self
            .todos
            .get(at.min(self.todos.len().saturating_sub(1)))
            .map(|i| i.id.clone());
        if let Some(b) = self.todo_box.as_mut() {
            b.sel = id;
        }
    }

    /// A key while the box is open: typing writes a to-do, `enter` keeps it;
    /// with nothing typed, `space` ticks off, `ctrl+r` edits, `ctrl+x` twice
    /// deletes, and `enter` goes to where it was formed.
    pub(super) fn todo_key(&mut self, k: KeyEvent, armed: Option<Arm>) {
        let back = self.config.keys.back.is(&k);
        let Some(b) = self.todo_box.as_mut() else { return };
        let ctrl = k.modifiers == KeyModifiers::CONTROL;
        let typing = !b.line.is_empty() || b.editing.is_some();
        if back {
            if typing {
                b.line = line::Line::default();
                b.editing = None;
            } else {
                self.todo_box = None;
            }
            return;
        }
        let at = self.todo_at();
        match k.code {
            KeyCode::Down => return self.select_todo(at + 1),
            KeyCode::Up => return self.select_todo(at.saturating_sub(1)),
            KeyCode::Char('j') if ctrl => return self.select_todo(at + 1),
            KeyCode::Char('k') if ctrl && !typing => return self.select_todo(at.saturating_sub(1)),
            KeyCode::PageDown => return self.select_todo(at + 10),
            KeyCode::PageUp => return self.select_todo(at.saturating_sub(10)),
            KeyCode::Enter if typing => return self.keep_typed(),
            KeyCode::Enter => return self.go_to_todo(),
            KeyCode::Char(' ') if !typing => return self.tick_todo(at),
            KeyCode::Char('r') if ctrl && !typing => return self.edit_todo(at),
            KeyCode::Char('x') if ctrl && !typing => return self.delete_todo(at, armed),
            _ => {}
        }
        if let Some(b) = self.todo_box.as_mut() {
            b.line.key(&k);
        }
    }

    /// `enter` on what is typed: a new one, or the one edited as it says
    /// now, its time with it.
    fn keep_typed(&mut self) {
        let Some(b) = self.todo_box.as_ref() else { return };
        let typed = b.line.text().trim().to_string();
        if typed.is_empty() {
            return self.say("nothing typed · esc leaves it as it was");
        }
        let kept = match b.editing.clone() {
            Some(id) => {
                let (due, text) = parts(&typed, &Zoned::now());
                self.change_todo(&id, |i| {
                    i.text = text;
                    i.due = due;
                })
                .then_some(id)
            }
            None => {
                let from = b.from.clone();
                self.add_todo(&typed, from)
            }
        };
        // Not kept: what was typed stays.
        if let (Some(id), Some(b)) = (kept, self.todo_box.as_mut()) {
            b.sel = Some(id);
            b.line = line::Line::default();
            b.editing = None;
        }
    }

    /// `space`: done, the cursor going on to the next; again, to do.
    fn tick_todo(&mut self, at: usize) {
        let Some(i) = self.todos.get(at) else { return };
        let (id, done) = (i.id.clone(), i.done.is_some());
        let next = self
            .todos
            .get(at + 1)
            .filter(|n| n.done.is_none())
            .or_else(|| self.todos[..at].last())
            .map(|n| n.id.clone());
        let kept = self.change_todo(&id, |i| i.done = (!done).then(Timestamp::now));
        if let Some(b) = self.todo_box.as_mut().filter(|_| kept) {
            b.sel = if done { Some(id) } else { next.or(Some(id)) };
        }
    }

    fn edit_todo(&mut self, at: usize) {
        let Some(i) = self.todos.get(at) else { return };
        let text = match i.due {
            Some(d) => format!("{} {}", when::editable(d, &Zoned::now()), i.text),
            None => i.text.clone(),
        };
        let id = i.id.clone();
        if let Some(b) = self.todo_box.as_mut() {
            let end = text.len();
            b.line.set_with_cursor(text, end);
            b.editing = Some(id);
        }
    }

    fn delete_todo(&mut self, at: usize, armed: Option<Arm>) {
        let Some(id) = self.todos.get(at).map(|i| i.id.clone()) else {
            return;
        };
        let arm = Arm::Remove(Some(id.clone()));
        if armed.as_ref() != Some(&arm) {
            self.arm = Some(arm);
            return self.say("press ctrl+x again to delete it · space ticks it off");
        }
        let gone = todo::delete(&self.home, &id);
        if let Err(e) = &gone {
            self.say_unkept(e);
        }
        self.todos_changed();
        self.select_todo(at);
    }

    /// `enter`: the list's cursor on the session the item was formed from,
    /// else on its project.
    fn go_to_todo(&mut self) {
        let Some(i) = self.todos.get(self.todo_at()) else {
            return;
        };
        let head = rows::head_key(&i.project);
        let from = i.session.clone();
        let row = from
            .as_ref()
            .and_then(|s| todo::row_of(&self.home, s, self.rows.iter()))
            .map(|r| r.key.clone());
        let keys = self.keys();
        let (to, said) = match (row, from) {
            (Some(k), _) if keys.contains(&k) => (Some(k), None),
            (Some(_), Some(s)) => (
                None,
                Some(format!("{} is off the list now: hidden, or filtered out", s.name)),
            ),
            (_, Some(s)) => (
                Some(head).filter(|h| keys.contains(h)),
                Some(format!("{} is no longer there", s.name)),
            ),
            (_, None) => match keys.contains(&head) {
                true => (Some(head), None),
                false => (
                    None,
                    Some(format!("{} is not on the list now", rl_core::display_path(&i.project))),
                ),
            },
        };
        if to.is_some() {
            self.todo_box = None;
            self.select(to);
        }
        if let Some(s) = said {
            self.say(s);
        }
    }

    /// The wheel moves the box's cursor; a click puts it on the item
    /// clicked, or on its box ticks it off.
    pub(super) fn todo_mouse(&mut self, m: MouseEvent) {
        let at = self.todo_at();
        match m.kind {
            MouseEventKind::ScrollDown => self.select_todo(at + 1),
            MouseEventKind::ScrollUp => self.select_todo(at.saturating_sub(1)),
            MouseEventKind::Down(MouseButton::Left) => {
                let Some(b) = self.todo_box.as_ref() else { return };
                let (area, ids) = b.hit.borrow().clone();
                if !area.contains((m.column, m.row).into()) {
                    return;
                }
                let Some(id) = ids.get((m.row - area.y) as usize).cloned().flatten() else {
                    return;
                };
                let Some(at) = self.todos.iter().position(|i| i.id == id) else {
                    return;
                };
                self.select_todo(at);
                if m.column < area.x + 3 {
                    self.tick_todo(at);
                }
            }
            _ => {}
        }
    }

    pub(super) fn todo_paste(&mut self, s: &str) {
        if let Some(b) = self.todo_box.as_mut() {
            b.line.insert(&todo::clean(s));
        }
    }

    /// The footer's words while the box is open.
    pub(super) fn todo_foot(&self) -> Option<&'static str> {
        let b = self.todo_box.as_ref()?;
        Some(if b.editing.is_some() {
            "enter keeps it · a time at the start is when it is due · esc leaves it as it was"
        } else if !b.line.is_empty() {
            "enter adds it · start with a time (tomorrow 9am, in 2h) to be reminded · esc clears"
        } else {
            "type to add one · space ticks off · enter goes to it · ctrl+r edits · ctrl+x twice deletes · esc back"
        })
    }

    /// The tally's words for them: `3 to do, 1 due`.
    pub(super) fn todo_tally(&self) -> Option<String> {
        todo::tally(&self.todos, Timestamp::now())
    }

    /// What is due, for the footer: the one, in its words, or how many.
    pub(super) fn todo_notice(&self) -> Option<String> {
        let now = Timestamp::now();
        let mut due = self.todos.iter().filter(|i| i.is_due(now));
        let first = due.next()?;
        Some(match due.count() {
            0 => format!("☐ {} · /todo", fit(&first.text, 48).trim_end()),
            n => format!("☐ {} to-dos due · /todo", n + 1),
        })
    }

    /// The box, over the list's `area`.
    pub(super) fn draw_todos(&self, f: &mut Frame, area: Rect) {
        let Some(b) = &self.todo_box else { return };
        let w = area.width.saturating_sub(4).min(110);
        if w < 20 {
            return;
        }
        let boxed = Rect {
            x: area.x + (area.width - w) / 2,
            y: area.y + 1,
            width: w,
            height: area.height.saturating_sub(2).max(3).min(area.height),
        };
        let inner = (w - 2) as usize;
        let names = Names::new(&self.config.list.names);
        let (now, at) = (Zoned::now(), self.todo_at());
        let mut lines = vec![typed_line(b)];
        // The columns: its box, its text, where it was formed, when.
        let place_w = (inner * 30 / 100).clamp(10, 32);
        let text_w = inner.saturating_sub(3 + place_w + WHEN_W + 5).max(4);
        // One whose text is cut says all of it at the box's foot.
        let whole: Vec<String> = self
            .todos
            .get(at)
            .filter(|i| i.text.width() > text_w)
            .map(|i| {
                let rows = wrap_rows(&i.text, inner.saturating_sub(4).max(1));
                rows.into_iter()
                    .take(WHOLE_H)
                    .map(|r| i.text[r].trim_end().to_string())
                    .collect()
            })
            .unwrap_or_default();
        let foot_h = if whole.is_empty() { 0 } else { whole.len() + 1 };
        let rows_h = (boxed.height as usize).saturating_sub(3 + foot_h);
        if let Some(e) = &self.todos_unread {
            lines.push(Line::styled(format!(" {}", fit(e, inner - 1)), theme::needs()));
        } else if self.todos.is_empty() {
            lines.push(Line::styled(" nothing to do", theme::dim()));
        }
        // The items, and a heading before those done.
        let mut all: Vec<Option<usize>> = Vec::new();
        for (n, i) in self.todos.iter().enumerate() {
            if i.done.is_some() && (n == 0 || self.todos[n - 1].done.is_none()) {
                all.push(None);
            }
            all.push(Some(n));
        }
        let line_at = all.iter().position(|x| *x == Some(at)).unwrap_or(0);
        let top = viewport(all.len(), rows_h, line_at, b.top.get());
        b.top.set(top);
        let first = lines.len() as u16;
        let mut hits = Vec::new();
        for x in all.iter().skip(top).take(rows_h) {
            let Some(n) = *x else {
                lines.push(Line::styled(" ── done ──", theme::dim()));
                hits.push(None);
                continue;
            };
            let i = &self.todos[n];
            let (due, done) = (i.is_due(now.timestamp()), i.done.is_some());
            let quiet = if done { theme::dim() } else { Style::default() };
            let lit = if due { theme::needs() } else { theme::dim() };
            let when = match (i.done, i.due) {
                (None, Some(d)) => when::say(d, &now),
                _ => String::new(),
            };
            let mut l = Line::from(vec![
                Span::styled(
                    if done { " ☑ " } else { " ☐ " },
                    if due { theme::needs() } else { quiet },
                ),
                Span::styled(fit(&i.text, text_w), quiet),
                Span::raw("  "),
                Span::styled(
                    fit(&todo::place(&self.home, i, self.rows.iter(), &names), place_w),
                    theme::dim(),
                ),
                Span::raw("  "),
                Span::styled(format!("{when:>WHEN_W$} "), lit),
            ]);
            if n == at {
                l = l.style(theme::selected());
            }
            lines.push(l);
            hits.push(Some(i.id.clone()));
        }
        *b.hit.borrow_mut() = (
            Rect::new(boxed.x + 1, boxed.y + 1 + first, w - 2, hits.len() as u16),
            hits,
        );
        if foot_h > 0 {
            while lines.len() + foot_h < boxed.height as usize - 2 {
                lines.push(Line::raw(""));
            }
            lines.push(Line::styled("─".repeat(inner), theme::dim()));
            lines.extend(whole.into_iter().map(|t| Line::raw(format!("  {t}"))));
        }
        let title = match self.todo_tally() {
            Some(t) => format!(" {t} "),
            None => " to do ".into(),
        };
        f.render_widget(Clear, boxed);
        f.render_widget(
            Paragraph::new(lines).block(
                Block::bordered()
                    .title(Line::styled(title, theme::dim()))
                    .border_style(theme::dim()),
            ),
            boxed,
        );
    }
}

/// What is typed, or what may be, and what it will be formed from.
fn typed_line(b: &Todos) -> Line<'static> {
    let mark = if b.editing.is_some() { " ✎ " } else { " + " };
    let mut spans = vec![Span::styled(mark, theme::accent())];
    spans.extend(theme::with_caret(b.line.text(), b.line.cursor(), Style::default()));
    if b.line.is_empty() && b.editing.is_none() {
        let from = match &b.from.session {
            Some(s) if !s.name.is_empty() => format!("on {}", s.name),
            _ => format!("in {}", rl_core::display_path(&b.from.project)),
        };
        spans.push(Span::styled(format!(" tomorrow 9am merge it · {from}"), theme::dim()));
    }
    Line::from(spans)
}

/// When what is typed is due, and what it says to do.
fn parts(typed: &str, now: &Zoned) -> (Option<Timestamp>, String) {
    let (due, text) = when::take(typed, now);
    let text = todo::clean(text);
    if text.is_empty() {
        return (due, todo::COME_BACK.into());
    }
    (due, text)
}
