//! Drawing the reader: the rail at the left, the file's pane with its
//! header, gutter and scrollbar, the outline over it, and the footer.

use super::view::{self, BOX, Row};
use super::{Focus, Hit, RAIL_FROM, RAIL_W, Reader};
use crate::md::{self, Doc};
use crate::rows::{Names, fit};
use crate::store::notes::{Note, State};
use crate::tui::app::App;
use crate::tui::draw::viewport;
use crate::tui::theme;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};

/// The gutter before the text: a bar where a block is picked out or has a
/// note, and a space.
const GUTTER: u16 = 2;

/// A note's colour, by how it stands.
fn note_style(s: State) -> Style {
    match s {
        State::Draft => Style::default().fg(theme::NEEDS),
        State::Sent => theme::accent(),
        State::Resolved => Style::default().fg(theme::MINT),
    }
}

/// Whether character `at` of block `b` is within the phrase from `a` to
/// `z` (the end not included).
fn within(p: ((usize, usize), (usize, usize)), b: usize, at: usize) -> bool {
    let (a, z) = p;
    (b, at) >= a && (b, at) < z
}

impl App {
    /// The reader in the whole of the frame.
    pub(in crate::tui) fn draw_reader(&self, f: &mut Frame) {
        let Some(r) = self.reader.as_deref() else { return };
        let area = f.area();
        let [main, sep, footer] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(1), Constraint::Length(1)]).areas(area);
        f.render_widget(Paragraph::new("─".repeat(sep.width as usize)).style(theme::dim()), sep);
        let rail_w = if area.width >= RAIL_FROM { RAIL_W } else { 0 };
        let [rail, gap, pane] = Layout::horizontal([
            Constraint::Length(rail_w),
            Constraint::Length(u16::from(rail_w > 0)),
            Constraint::Fill(1),
        ])
        .areas(main);
        let mut hit = Hit::default();
        if rail_w > 0 {
            let bar: Vec<Line> = (0..gap.height).map(|_| Line::styled("│", theme::dim())).collect();
            f.render_widget(Paragraph::new(bar), gap);
            self.draw_rail(f, rail, r, &mut hit);
        }
        let [head, body] = Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(pane);
        f.render_widget(Paragraph::new(self.reader_head(r, head.width as usize)), head);
        let [text, bar] = Layout::horizontal([Constraint::Fill(1), Constraint::Length(1)]).areas(body);
        let content = (text.width.saturating_sub(GUTTER + 1) as usize).min(md::MOST);
        r.width.set(content);
        r.height.set(body.height as usize);
        let rows = r.rows();
        let top = r.top.min(r.bottom(rows.len()));
        let lines = self.pane_lines(r, &rows, top, body.height as usize);
        f.render_widget(Paragraph::new(lines), text);
        f.render_widget(Paragraph::new(scrollbar(r, &rows, top, bar.height as usize)), bar);
        if let Some(at) = r.outline {
            draw_outline(f, body, &r.shown().doc, at);
        }
        hit.text = Rect {
            x: text.x + GUTTER,
            width: text.width.saturating_sub(GUTTER),
            ..text
        };
        hit.bar = bar;
        hit.rows = rows;
        *r.hit.borrow_mut() = hit;
        let foot = Rect {
            x: footer.x + 2,
            width: footer.width.saturating_sub(2),
            ..footer
        };
        f.render_widget(Paragraph::new(self.reader_foot(r, foot.width as usize)), foot);
    }

    /// The rail: the list made small, its cursor banded while it has the
    /// keys, the notes' target marked.
    fn draw_rail(&self, f: &mut Frame, area: Rect, r: &Reader, hit: &mut Hit) {
        let lines = self.lines();
        let names = Names::new(&self.config.list.names);
        let rail = view::rail(&lines, &names, area.width as usize, r.target.as_deref());
        let h = area.height as usize;
        let sel = r
            .rail_sel
            .as_ref()
            .and_then(|k| rail.iter().position(|(key, _)| key == k));
        let most = rail.len().saturating_sub(h);
        let mut top = r.rail_top.get().min(most);
        if r.rail_follow.replace(false)
            && let Some(s) = sel
        {
            if s < top {
                top = s;
            } else if s >= top + h {
                top = s + 1 - h;
            }
        }
        r.rail_top.set(top);
        let shown: Vec<Line> = rail
            .iter()
            .enumerate()
            .skip(top)
            .take(h)
            .map(|(i, (_, l))| {
                let mut l = l.clone();
                if Some(i) == sel && r.focus == Focus::Rail {
                    let short = (area.width as usize).saturating_sub(l.width());
                    l.spans.push(Span::raw(" ".repeat(short)));
                    l = l.style(theme::selected());
                }
                l
            })
            .collect();
        f.render_widget(Paragraph::new(shown), area);
        hit.rail = area;
        hit.rail_keys = rail.into_iter().map(|(k, _)| k).collect();
    }

    /// The pane's header: the file, who notes go to, and how many there
    /// are.
    fn reader_head(&self, r: &Reader, w: usize) -> Line<'static> {
        let to = self.target_name();
        let mut left = vec![Span::styled(r.shown_path.clone(), theme::name())];
        left.push(Span::styled(" · ", theme::dim()));
        match to {
            Some(t) => left.push(Span::styled(t, theme::accent())),
            None => left.push(Span::styled("no session picked", theme::dim())),
        }
        let n = r.notes.len();
        let right = match (n, r.drafts()) {
            (0, _) => String::new(),
            (n, 0) => format!(" {n} note{} ", if n == 1 { "" } else { "s" }),
            (n, d) => format!(" {n} note{} · {d} to send ", if n == 1 { "" } else { "s" }),
        };
        let used: usize = left.iter().map(Span::width).sum::<usize>() + md::width(&right);
        if used + 2 > w {
            let text: String = left.iter().map(|s| s.content.as_ref()).collect();
            return Line::from(Span::styled(fit(&text, w).trim_end().to_string(), theme::name()));
        }
        left.push(Span::styled(format!(" {}", "─".repeat(w - used - 1)), theme::dim()));
        left.push(Span::styled(right, theme::dim()));
        Line::from(left)
    }

    /// The pane's rows from `top`, `h` of them.
    fn pane_lines(&self, r: &Reader, rows: &[Row], top: usize, h: usize) -> Vec<Line<'static>> {
        let s = r.shown();
        let sel = r.sel;
        let sel_blocks = sel.map(|s| s.blocks());
        let find_at = r.find.as_ref().and_then(|f| f.at);
        // Which blocks have a note on them, and the phrases notes are on.
        let mut noted: Vec<Option<State>> = vec![None; s.doc.blocks.len()];
        let mut phrases = Vec::new();
        for (n, a) in r.notes.iter().zip(&s.anchors) {
            let Some(a) = a else { continue };
            for b in noted.iter_mut().take(a.last + 1).skip(a.first) {
                *b = Some(n.state);
            }
            if let Some((x, y)) = a.phrase {
                phrases.push(((a.first, x), (a.last, y)));
            }
        }
        let sel_phrase = sel.and_then(|s| s.phrase);
        rows.iter()
            .skip(top)
            .take(h)
            .map(|row| match row {
                Row::Doc(i) => {
                    let line = &s.doc.lines[*i];
                    let picked = line.block.zip(sel_blocks).is_some_and(|(b, (x, y))| b >= x && b <= y);
                    let mark = line.block.and_then(|b| noted[b]);
                    let gutter = match (picked, mark) {
                        (true, _) => Span::styled("▍ ", theme::accent().add_modifier(Modifier::BOLD)),
                        (false, Some(st)) => Span::styled("▍ ", note_style(st)),
                        (false, None) => Span::raw("  "),
                    };
                    let mut spans = vec![gutter];
                    for seg in &line.segs {
                        let (Some(at), Some(b)) = (seg.at, line.block) else {
                            spans.push(Span::styled(seg.text.clone(), seg.style));
                            continue;
                        };
                        let style_at = |k: usize| {
                            if sel_phrase.is_some_and(|p| within(p, b, at + k)) {
                                seg.style.patch(theme::selection())
                            } else if phrases.iter().any(|p| within(*p, b, at + k)) {
                                seg.style.bg(theme::MARKED)
                            } else {
                                seg.style
                            }
                        };
                        let mut run = String::new();
                        let mut run_style = style_at(0);
                        for (k, c) in seg.text.chars().enumerate() {
                            let st = style_at(k);
                            if st != run_style && !run.is_empty() {
                                spans.push(Span::styled(std::mem::take(&mut run), run_style));
                            }
                            run_style = st;
                            run.push(c);
                        }
                        if !run.is_empty() {
                            spans.push(Span::styled(run, run_style));
                        }
                    }
                    let mut l = Line::from(spans);
                    if (picked && sel_phrase.is_none()) || find_at == Some(*i) {
                        l = l.style(theme::selected());
                    }
                    l
                }
                Row::Note(n, text) => note_line(&r.notes[*n], text),
                Row::Input(k) => input_line(r, *k),
                Row::Say(t) => Line::from(Span::styled(format!("  {t}"), theme::dim())),
            })
            .collect()
    }

    /// The footer: a word of the moment, else what is being typed, else the
    /// keys that do something now.
    fn reader_foot(&self, r: &Reader, w: usize) -> Line<'static> {
        if let Some(f) = r.find.as_ref().filter(|f| f.typing) {
            let mut spans = vec![Span::styled("⌕ ", theme::accent())];
            spans.extend(theme::with_caret(f.line.text(), f.line.cursor(), Style::default()));
            spans.push(Span::styled("  enter keeps · esc cancels", theme::dim()));
            return Line::from(spans);
        }
        if let Some(m) = self.flashing() {
            return Line::styled(
                fit(m.lines().next().unwrap_or(""), w).trim_end().to_string(),
                theme::dim(),
            );
        }
        let drafts = r.drafts();
        let send = if drafts > 0 {
            format!("s send ({drafts})")
        } else {
            "s send".into()
        };
        let hints: Vec<String> = if r.input.is_some() {
            vec![
                "enter keeps the note".into(),
                "shift+enter a new line".into(),
                "esc cancels".into(),
            ]
        } else if r.outline.is_some() {
            vec!["↑↓ move".into(), "enter goes there".into(), "esc closes".into()]
        } else if r.focus == Focus::Rail {
            vec![
                "↑↓ move".into(),
                "enter sends notes to it".into(),
                "tab back to the file".into(),
                "q closes".into(),
            ]
        } else if r.sel.is_some() {
            vec![
                "j/k extend".into(),
                "c note".into(),
                "e edit".into(),
                "x delete".into(),
                send,
                "esc lets go".into(),
            ]
        } else {
            let mut h = vec![
                "tab rail".into(),
                "]/[ heading".into(),
                "/ search".into(),
                "v select".into(),
                "c note".into(),
                send,
                "o outline".into(),
                "esc back".into(),
            ];
            if r.find.is_some() {
                h.insert(3, "n/N next".into());
            }
            h
        };
        let mut out = String::new();
        for h in hints {
            let next = if out.is_empty() { h } else { format!("{out} · {h}") };
            if md::width(&next) > w {
                break;
            }
            out = next;
        }
        Line::styled(out, theme::dim())
    }
}

/// A line of a note's box, in its state's colour; a draft quiet.
fn note_line(n: &Note, text: &str) -> Line<'static> {
    let base = match n.state {
        State::Draft => theme::dim(),
        State::Sent => theme::dim(),
        State::Resolved => Style::default().fg(theme::MINT),
    };
    for mark in ["  ✓ sent", "  ✓ resolved"] {
        if let Some(t) = text.strip_suffix(mark) {
            return Line::from(vec![
                Span::raw("    "),
                Span::styled(t.to_string(), base),
                Span::styled(mark.to_string(), note_style(n.state)),
            ]);
        }
    }
    Line::from(vec![Span::raw("    "), Span::styled(text.to_string(), base)])
}

/// Row `k` of the box a note is written in: its lines, the caret on the
/// one it is in, then a row of its keys.
fn input_line(r: &Reader, k: usize) -> Line<'static> {
    let Some(i) = &r.input else { return Line::default() };
    let (text, cur) = (i.line.text(), i.line.cursor());
    let starts: Vec<usize> = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    let accent = theme::accent();
    let lead = |s: &str| {
        vec![
            Span::raw("    "),
            Span::styled(BOX, accent),
            Span::styled(s.to_string(), accent),
        ]
    };
    let Some(&from) = starts.get(k) else {
        let mut spans = vec![Span::raw("    ")];
        spans.push(Span::styled(
            format!("{BOX}enter keeps · shift+enter a new line · esc cancels"),
            theme::dim(),
        ));
        return Line::from(spans);
    };
    let to = starts.get(k + 1).map_or(text.len(), |&n| n - 1);
    let mut spans = lead(if k == 0 { "you: " } else { "     " });
    if cur >= from && cur <= to {
        spans.extend(theme::with_caret(&text[from..to], cur - from, Style::default()));
    } else {
        spans.push(Span::raw(text[from..to].to_string()));
    }
    Line::from(spans)
}

/// The scrollbar, `h` rows: the track, the thumb, and a mark for each note
/// where it stands in the whole.
fn scrollbar(r: &Reader, rows: &[Row], top: usize, h: usize) -> Vec<Line<'static>> {
    let len = rows.len();
    let (start, size) = view::thumb(len, h, top);
    let mut marks: Vec<Option<State>> = vec![None; h];
    let mut seen = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        if let Row::Note(n, _) = row
            && !seen.contains(n)
        {
            seen.push(*n);
            marks[view::mark_of(len, h, i)] = Some(r.notes[*n].state);
        }
    }
    let scrolls = len > h;
    (0..h)
        .map(|y| match marks[y] {
            Some(st) => Line::styled("◆", note_style(st)),
            None if scrolls && y >= start && y < start + size => Line::styled("┃", theme::accent()),
            None if scrolls => Line::styled("│", theme::dim()),
            None => Line::raw(" "),
        })
        .collect()
}

/// `o`: the headings in a box over the pane, the one under its cursor
/// banded.
fn draw_outline(f: &mut Frame, area: Rect, doc: &Doc, at: usize) {
    let w = area.width.saturating_sub(4).min(56);
    let h = (doc.headings.len() as u16 + 2).min(area.height.saturating_sub(2));
    if w < 10 || h < 3 {
        return;
    }
    let boxed = Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + 1,
        width: w,
        height: h,
    };
    let inner = (h - 2) as usize;
    let top = viewport(doc.headings.len(), inner, at, at.saturating_sub(inner / 2));
    let lines: Vec<Line> = doc
        .headings
        .iter()
        .enumerate()
        .skip(top)
        .take(inner)
        .map(|(i, hd)| {
            let pad = "  ".repeat(hd.level.saturating_sub(1) as usize);
            let text = fit(&format!(" {pad}{}", hd.text), (w - 2) as usize);
            if i == at {
                Line::styled(text, theme::selected())
            } else {
                Line::raw(text)
            }
        })
        .collect();
    f.render_widget(Clear, boxed);
    f.render_widget(
        Paragraph::new(lines).block(Block::bordered().title(" outline ").border_style(theme::dim())),
        boxed,
    );
}
