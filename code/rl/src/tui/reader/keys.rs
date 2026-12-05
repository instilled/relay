//! `impl App` — what the keys, the mouse and a paste do in the reader.

use super::view::{self, Row};
use super::{Drag, Find, Focus, Input, Reader, Sel, WHEEL};
use crate::store::notes;
use crate::tui::app::{App, Arm};
use crate::tui::keys::is_newline;
use crate::tui::line;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

fn inside(r: Rect, col: u16, row: u16) -> bool {
    col >= r.x && col < r.x + r.width && row >= r.y && row < r.y + r.height
}

impl App {
    /// A key while the reader is open. `^c` twice quits, as on the list.
    pub(in crate::tui) fn reader_key(&mut self, k: KeyEvent, armed: Option<Arm>) {
        if (k.code, k.modifiers) == (KeyCode::Char('c'), KeyModifiers::CONTROL) {
            if armed == Some(Arm::Quit) {
                self.quit = true;
            } else {
                self.arm = Some(Arm::Quit);
                self.say("press ctrl+c again to quit");
            }
            return;
        }
        let first = self.keys().into_iter().next();
        let Some(r) = self.reader.as_mut() else { return };
        if r.input.is_some() {
            return self.key_note(k);
        }
        if r.outline.is_some() {
            return self.key_outline(k);
        }
        if r.find.as_ref().is_some_and(|f| f.typing) {
            return self.key_find(k);
        }
        if k.code == KeyCode::Tab || k.code == KeyCode::BackTab {
            r.focus = match r.focus {
                Focus::File => Focus::Rail,
                Focus::Rail => Focus::File,
            };
            if r.focus == Focus::Rail && r.rail_sel.is_none() {
                r.rail_sel = r.target.clone().or(first);
                r.rail_follow.set(true);
            }
            return;
        }
        match r.focus {
            Focus::Rail => self.key_rail(k),
            Focus::File => self.key_file(k),
        }
    }

    fn key_file(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let back = self.config.keys.back.is(&k) || (k.code, k.modifiers) == (KeyCode::Char('q'), KeyModifiers::NONE);
        let Some(r) = self.reader.as_mut() else { return };
        // `back` (or `q`) lets go of a selection or a search first.
        if back {
            if r.sel.take().is_none() && r.find.take().is_none() {
                self.reader_back();
            }
            return;
        }
        let h = r.height.get().max(1);
        let page = h.saturating_sub(2).max(1) as isize;
        let half = (h / 2).max(1) as isize;
        match k.code {
            KeyCode::Char('d') if ctrl => r.scroll(half),
            KeyCode::Char('u') if ctrl => r.scroll(-half),
            _ if ctrl => {}
            KeyCode::Char('j') | KeyCode::Down => step(r, 1),
            KeyCode::Char('k') | KeyCode::Up => step(r, -1),
            KeyCode::Char(' ') | KeyCode::PageDown => r.scroll(page),
            KeyCode::Char('b') | KeyCode::PageUp => r.scroll(-page),
            KeyCode::Char('g') | KeyCode::Home => r.top = 0,
            KeyCode::Char('G') | KeyCode::End => r.top = r.bottom(r.rows().len()),
            KeyCode::Char(']') => heading(r, true),
            KeyCode::Char('[') => heading(r, false),
            KeyCode::Char('o') => {
                if r.shown().doc.headings.is_empty() {
                    return self.say("no headings in this file");
                }
                let rows = heading_rows(r);
                let at = rows.iter().rposition(|&x| x <= r.top).unwrap_or(0);
                r.outline = Some(at);
            }
            KeyCode::Char('/') => {
                r.find = Some(Find {
                    line: line::Line::default(),
                    typing: true,
                    at: None,
                });
            }
            KeyCode::Char('n') => self.find_next(false),
            KeyCode::Char('N') => self.find_next(true),
            KeyCode::Char('v') => {
                r.sel = match r.sel {
                    Some(_) => None,
                    None => r.block_on_top().map(Sel::on),
                };
            }
            KeyCode::Char('c') => match r.sel {
                Some(s) => {
                    r.input = Some(Input {
                        line: line::Line::default(),
                        at: s.anchor(),
                        editing: None,
                    });
                    show_input(r);
                }
                None => self.say("v or a click picks what the note is on"),
            },
            KeyCode::Char('x') => self.delete_note(),
            KeyCode::Char('e') => self.edit_note(),
            KeyCode::Char('s') => self.send_notes(),
            _ => {}
        }
    }

    fn key_rail(&mut self, k: KeyEvent) {
        let keys = self.keys();
        let back = self.config.keys.back.is(&k);
        let Some(r) = self.reader.as_mut() else { return };
        if back {
            r.focus = Focus::File;
            return;
        }
        let at = r.rail_sel.as_ref().and_then(|s| keys.iter().position(|k| k == s));
        match k.code {
            KeyCode::Char('j') | KeyCode::Down => {
                r.rail_sel = keys
                    .get(at.map_or(0, |a| (a + 1).min(keys.len().saturating_sub(1))))
                    .cloned();
                r.rail_follow.set(true);
            }
            KeyCode::Char('k') | KeyCode::Up => {
                r.rail_sel = keys.get(at.map_or(0, |a| a.saturating_sub(1))).cloned();
                r.rail_follow.set(true);
            }
            KeyCode::Enter => self.pick_target(),
            KeyCode::Char('q') => self.reader_back(),
            _ => {}
        }
    }

    /// The rail's cursor the notes' target, where it is on a session.
    fn pick_target(&mut self) {
        let Some(key) = self.reader.as_ref().and_then(|r| r.rail_sel.clone()) else {
            return;
        };
        let is_row = self.rows.iter().any(|r| r.key == key) && self.keys().contains(&key);
        if !is_row {
            return self.say("that is a project · pick a session under it");
        }
        if let Some(r) = self.reader.as_mut() {
            r.target = Some(key);
        }
        let name = self.target_name().unwrap_or_default();
        self.say(format!("notes go to {name} · s sends them"));
    }

    fn key_note(&mut self, k: KeyEvent) {
        let home = self.home.clone();
        let Some(r) = self.reader.as_mut() else { return };
        let Some(input) = r.input.as_mut() else { return };
        if is_newline(&k) {
            input.line.insert("\n");
            return show_input(r);
        }
        if matches!(k.code, KeyCode::Up | KeyCode::Down) {
            input.line.vertical(k.code == KeyCode::Up);
            return;
        }
        match input.line.key(&k) {
            line::Act::Submit => {
                let said = r.save_input(&home);
                match said {
                    Ok(s) | Err(s) => self.say(s),
                }
            }
            line::Act::Cancel => r.input = None,
            line::Act::Typing => show_input(r),
            _ => {}
        }
    }

    fn key_outline(&mut self, k: KeyEvent) {
        let back = self.config.keys.back.is(&k);
        let Some(r) = self.reader.as_mut() else { return };
        let Some(at) = r.outline else { return };
        if back {
            r.outline = None;
            return;
        }
        let n = r.shown().doc.headings.len();
        match k.code {
            KeyCode::Char('j') | KeyCode::Down => r.outline = Some((at + 1).min(n.saturating_sub(1))),
            KeyCode::Char('k') | KeyCode::Up => r.outline = Some(at.saturating_sub(1)),
            KeyCode::Enter => {
                r.outline = None;
                if let Some(&row) = heading_rows(r).get(at) {
                    r.top = row.min(r.bottom(r.rows().len()));
                }
            }
            KeyCode::Esc | KeyCode::Char('o' | 'q') => r.outline = None,
            _ => {}
        }
    }

    fn key_find(&mut self, k: KeyEvent) {
        let Some(f) = self.reader.as_mut().and_then(|r| r.find.as_mut()) else {
            return;
        };
        match f.line.key(&k) {
            line::Act::Typing => {
                f.at = None;
                self.find_next(false);
            }
            line::Act::Submit => f.typing = false,
            line::Act::Cancel => {
                if let Some(r) = self.reader.as_mut() {
                    r.find = None;
                }
            }
            _ => {}
        }
    }

    /// `n` (or `N`, `back`): the next line that has what is looked for,
    /// round past the end; the pane put on it.
    fn find_next(&mut self, back: bool) {
        let Some(r) = self.reader.as_mut() else { return };
        let Some(f) = r.find.as_ref() else {
            return self.say("/ finds text in the file");
        };
        let q = f.line.text().to_lowercase();
        if q.is_empty() {
            return;
        }
        let hits: Vec<usize> = {
            let s = r.shown();
            s.doc
                .lines
                .iter()
                .enumerate()
                .filter(|(_, l)| l.text().to_lowercase().contains(&q))
                .map(|(i, _)| i)
                .collect()
        };
        let rows = r.rows();
        let from = f.at;
        let top_line = rows.iter().skip(r.top).find_map(|x| match x {
            Row::Doc(i) => Some(*i),
            _ => None,
        });
        let next = match (from, back) {
            (Some(at), false) => hits.iter().find(|&&h| h > at).or(hits.first()),
            (Some(at), true) => hits.iter().rev().find(|&&h| h < at).or(hits.last()),
            (None, _) => hits.iter().find(|&&h| Some(h) >= top_line).or(hits.first()),
        }
        .copied();
        let Some(line) = next else {
            let q = f.line.text().to_string();
            return self.say(format!("no {q} in this file"));
        };
        if let Some(f) = r.find.as_mut() {
            f.at = Some(line);
        }
        if let Some(row) = view::row_of_line(&rows, line) {
            let h = r.height.get().max(1);
            if row < r.top || row >= r.top + h {
                r.top = row.saturating_sub(h / 3).min(r.bottom(rows.len()));
            }
        }
    }

    /// `x`: the note under the block cursor (else the first on screen) gone.
    fn delete_note(&mut self) {
        let home = self.home.clone();
        let Some(r) = self.reader.as_mut() else { return };
        let Some(n) = r.note_here() else {
            return self.say("no note here · v and j/k put the cursor on one");
        };
        let id = r.notes[n].id.clone();
        let done = notes::change(&home, &r.path, |ns| ns.retain(|x| x.id != id));
        r.notes_again(&home);
        match done {
            Ok(()) => self.say("note deleted"),
            Err(e) => self.say(format!("note not deleted: {e}")),
        }
    }

    /// `e`: the note under the block cursor in the box again, to change.
    fn edit_note(&mut self) {
        let Some(r) = self.reader.as_mut() else { return };
        let Some(n) = r.note_here() else {
            return self.say("no note here · v and j/k put the cursor on one");
        };
        let Some(at) = r.shown().anchors[n] else {
            return self.say("its text is gone from the file · x deletes it");
        };
        let mut l = line::Line::default();
        let text = r.notes[n].text.clone();
        l.set_with_cursor(text.clone(), text.len());
        r.input = Some(Input {
            line: l,
            at,
            editing: Some(r.notes[n].id.clone()),
        });
        show_input(r);
    }

    /// A click, a drag or the wheel in the reader.
    pub(in crate::tui) fn reader_mouse(&mut self, m: MouseEvent) {
        let Some(r) = self.reader.as_mut() else { return };
        let hit = r.hit.borrow().clone();
        let shift = m.modifiers.contains(KeyModifiers::SHIFT);
        match m.kind {
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                let down = m.kind == MouseEventKind::ScrollDown;
                if inside(hit.rail, m.column, m.row) {
                    let most = self.keys().len().saturating_sub(hit.rail.height as usize);
                    let Some(r) = self.reader.as_mut() else { return };
                    let t = r.rail_top.get();
                    r.rail_top
                        .set(if down { (t + 1).min(most) } else { t.saturating_sub(1) });
                } else if inside(hit.text, m.column, m.row) || inside(hit.bar, m.column, m.row) {
                    r.scroll(if down { WHEEL as isize } else { -(WHEEL as isize) });
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                if inside(hit.rail, m.column, m.row) {
                    let i = r.rail_top.get() + (m.row - hit.rail.y) as usize;
                    let Some(key) = hit.rail_keys.get(i).cloned() else {
                        return;
                    };
                    // A second click on it makes it the target.
                    if r.rail_sel.as_ref() == Some(&key) && r.focus == Focus::Rail {
                        return self.pick_target();
                    }
                    r.rail_sel = Some(key);
                    r.focus = Focus::Rail;
                } else if inside(hit.bar, m.column, m.row) {
                    bar_down(r, &hit, (m.row - hit.bar.y) as usize);
                } else if inside(hit.text, m.column, m.row) {
                    r.focus = Focus::File;
                    let vrow = r.top + (m.row - hit.text.y) as usize;
                    let col = (m.column - hit.text.x) as usize;
                    match hit.rows.get(vrow) {
                        Some(Row::Doc(i)) => {
                            let link = r.shown().doc.link_at(*i, col).map(str::to_string);
                            if let Some(url) = link {
                                let said = match (r.opener)(&url) {
                                    Ok(()) => format!("opened {url}"),
                                    Err(e) => format!("could not open {url}: {e}"),
                                };
                                return self.say(said);
                            }
                            let pos = r.shown().doc.pos_at(*i, col).or_else(|| {
                                let s = r.shown();
                                s.doc.lines[*i].block.map(|b| (b, 0))
                            });
                            match (pos, r.sel) {
                                (Some(p), Some(mut s)) if shift => {
                                    s.anchor = s.blocks().0;
                                    s.cursor = p.0;
                                    s.phrase = None;
                                    r.sel = Some(s);
                                }
                                (Some(p), _) => {
                                    r.sel = Some(Sel::on(p.0));
                                    r.drag = Some(Drag::Text(p));
                                }
                                (None, _) => r.sel = None,
                            }
                        }
                        Some(Row::Note(n, _)) => {
                            let at = r.shown().anchors.get(*n).copied().flatten();
                            r.sel = at.map(|a| Sel {
                                anchor: a.first,
                                cursor: a.last,
                                phrase: None,
                            });
                        }
                        _ => r.sel = None,
                    }
                }
            }
            MouseEventKind::Drag(MouseButton::Left) => match r.drag {
                Some(Drag::Thumb(grab)) => {
                    let y = m.row.saturating_sub(hit.bar.y) as usize;
                    let len = hit.rows.len();
                    r.top = view::top_for(len, hit.bar.height as usize, y, grab);
                }
                Some(Drag::Text(from)) => {
                    let row = m
                        .row
                        .clamp(hit.text.y, (hit.text.y + hit.text.height).saturating_sub(1));
                    let vrow = r.top + (row - hit.text.y) as usize;
                    let col = m.column.saturating_sub(hit.text.x) as usize;
                    let Some(Row::Doc(i)) = hit.rows.get(vrow) else { return };
                    let Some(to) = r.shown().doc.pos_at(*i, col) else {
                        return;
                    };
                    r.sel = Some(phrase_sel(r, from, to));
                }
                None => {}
            },
            MouseEventKind::Up(MouseButton::Left) => {
                let was = r.drag.take();
                if matches!(was, Some(Drag::Text(_))) && r.sel.is_some_and(|s| s.phrase.is_some()) {
                    self.say("c writes a note on it");
                }
            }
            _ => {}
        }
    }

    /// A paste into the note being written, or what is looked for; whether
    /// the reader took it.
    pub(in crate::tui) fn reader_paste(&mut self, s: &str) -> bool {
        let Some(r) = self.reader.as_mut() else { return false };
        if let Some(i) = r.input.as_mut() {
            i.line.insert(s);
            show_input(r);
        } else if let Some(f) = r.find.as_mut().filter(|f| f.typing) {
            f.line.insert(&s.replace('\n', " "));
            f.at = None;
            self.find_next(false);
        }
        true
    }
}

/// `j`/`k`: the block cursor on, where blocks are picked out; else a line.
fn step(r: &mut Reader, by: isize) {
    let Some(mut s) = r.sel else { return r.scroll(by) };
    let n = r.shown().doc.blocks.len();
    s.cursor = s.cursor.saturating_add_signed(by).min(n.saturating_sub(1));
    s.phrase = None;
    r.sel = Some(s);
    r.show_block(s.cursor);
}

/// The pane's rows each heading starts on.
fn heading_rows(r: &Reader) -> Vec<usize> {
    let rows = r.rows();
    let s = r.shown();
    s.doc
        .headings
        .iter()
        .filter_map(|h| view::row_of_line(&rows, s.doc.blocks[h.block].lines.start))
        .collect()
}

/// `]` and `[`: the pane put on the next heading, or the one before.
fn heading(r: &mut Reader, next: bool) {
    let rows = heading_rows(r);
    let to = if next {
        rows.iter().find(|&&x| x > r.top)
    } else {
        rows.iter().rev().find(|&&x| x < r.top)
    };
    if let Some(&to) = to {
        r.top = to.min(r.bottom(r.rows().len()));
    }
}

/// The box the note is written in, in sight.
fn show_input(r: &mut Reader) {
    let rows = r.rows();
    let Some(last) = rows.iter().rposition(|x| matches!(x, Row::Input(_))) else {
        return;
    };
    let h = r.height.get().max(1);
    if last >= r.top + h {
        r.top = (last + 1).saturating_sub(h);
    }
}

/// A drag from `from` to `to`: the phrase between them, the character
/// under the pointer in it; across a block that has no phrases (a table
/// row), the blocks whole.
fn phrase_sel(r: &Reader, from: (usize, usize), to: (usize, usize)) -> Sel {
    let s = r.shown();
    let phrases = |b: usize| s.doc.blocks.get(b).is_some_and(|x| x.phrases());
    let whole = !phrases(from.0) || !phrases(to.0);
    if whole || from == to {
        return Sel {
            anchor: from.0,
            cursor: to.0,
            phrase: None,
        };
    }
    let (a, b) = if from <= to { (from, to) } else { (to, from) };
    Sel {
        anchor: a.0,
        cursor: b.0,
        phrase: Some((a, (b.0, b.1 + 1))),
    }
}

/// A click on the scrollbar at track row `y`: on a note's mark, the pane
/// on that note; on the thumb, it is taken to drag; elsewhere the thumb
/// jumps there.
fn bar_down(r: &mut Reader, hit: &super::Hit, y: usize) {
    let (len, h) = (hit.rows.len(), hit.bar.height as usize);
    let marked = hit
        .rows
        .iter()
        .enumerate()
        .filter(|(_, x)| matches!(x, Row::Note(..)))
        .find(|(i, _)| view::mark_of(len, h, *i) == y)
        .map(|(i, _)| i);
    if let Some(at) = marked {
        r.top = at.saturating_sub(h / 3).min(r.bottom(len));
        return;
    }
    let (start, size) = view::thumb(len, h, r.top);
    if y >= start && y < start + size {
        r.drag = Some(Drag::Thumb(y - start));
    } else {
        r.top = view::top_for(len, h, y, size / 2);
    }
}
