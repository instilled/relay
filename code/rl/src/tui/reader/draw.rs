//! Drawing the reader over the whole screen: its header (the file and what
//! git says of it, where it came from and who its notes go to, the
//! headings the top line is under), the text centred with its gutter, the
//! scrollbar at the screen's edge, the outline or `t`'s box over it, and
//! the footer.

use super::pick::{fit_left, matches};
use super::view::{self, BOX, Row};
use super::{CRUMBS_FROM, Git, Hit, Reader};
use crate::md::{self, Doc, width};
use crate::rows::{Names, fit};
use crate::store::notes::{Note, State};
use crate::tui::app::App;
use crate::tui::draw::viewport;
use crate::tui::theme;
use jiff::Timestamp;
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

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

fn spans_width(s: &[Span]) -> usize {
    s.iter().map(Span::width).sum()
}

/// `left`, then `right` at the end of `w` columns, a space each side;
/// `right` left out where both don't fit, and `left` cut to fit (never
/// wrapped).
fn ends(mut left: Vec<Span<'static>>, right: Vec<Span<'static>>, w: usize) -> Line<'static> {
    let (lw, rw) = (spans_width(&left), spans_width(&right));
    // A space before, two between, one after.
    if lw + rw + 4 <= w {
        let mut out = vec![Span::raw(" ")];
        out.append(&mut left);
        out.push(Span::raw(" ".repeat(w - 2 - lw - rw)));
        out.extend(right);
        return Line::from(out);
    }
    let mut out = vec![Span::raw(" ")];
    let mut room = w.saturating_sub(2);
    for s in left {
        if room == 0 {
            break;
        }
        let sw = s.width();
        if sw <= room {
            room -= sw;
            out.push(s);
        } else {
            out.push(Span::styled(fit(&s.content, room).trim_end().to_string(), s.style));
            break;
        }
    }
    Line::from(out)
}

impl App {
    /// The reader in the whole of the frame.
    pub(in crate::tui) fn draw_reader(&self, f: &mut Frame) {
        let Some(r) = self.reader.as_deref() else { return };
        let area = f.area();
        let head_h: u16 = if area.height >= CRUMBS_FROM { 3 } else { 2 };
        let [head, rule, body, footer] = Layout::vertical([
            Constraint::Length(head_h),
            Constraint::Length(1),
            Constraint::Fill(1),
            Constraint::Length(1),
        ])
        .areas(area);
        let w = area.width as usize;
        let mut lines = vec![self.reader_path(r, w), self.reader_who(r, w)];
        if head_h == 3 {
            lines.push(crumbs_line(r, w));
        }
        f.render_widget(Paragraph::new(lines), head);
        f.render_widget(Paragraph::new("─".repeat(w)).style(theme::dim()), rule);
        let [main, bar] = Layout::horizontal([Constraint::Fill(1), Constraint::Length(1)]).areas(body);
        // The text centred in what is left of the scrollbar, a column clear
        // of it.
        let content = (main.width.saturating_sub(GUTTER + 1) as usize).min(md::MOST);
        let col = GUTTER + content as u16;
        let text = Rect {
            x: main.x + (main.width.saturating_sub(col)) / 2,
            width: col,
            ..main
        };
        r.width.set(content);
        r.height.set(body.height as usize);
        let rows = r.rows();
        let top = r.top.min(r.bottom(rows.len()));
        let shown = self.pane_lines(r, &rows, top, body.height as usize);
        f.render_widget(Paragraph::new(shown), text);
        f.render_widget(Paragraph::new(scrollbar(r, &rows, top, bar.height as usize)), bar);
        if let Some(at) = r.outline {
            draw_outline(f, body, &r.shown().doc, at);
        }
        if r.to.is_some() {
            self.draw_targets(f, body);
        }
        *r.hit.borrow_mut() = Hit {
            body: main,
            text: Rect {
                x: text.x + GUTTER,
                width: text.width.saturating_sub(GUTTER),
                ..text
            },
            bar,
            rows,
        };
        let foot = Rect {
            x: footer.x + 1,
            width: footer.width.saturating_sub(1),
            ..footer
        };
        f.render_widget(Paragraph::new(self.reader_foot(r, foot.width as usize)), foot);
    }

    /// The header's first line: the project, the file's path in it (its
    /// folder quiet, cut from the left where it is narrow), and what git
    /// says of it and how old it is.
    fn reader_path(&self, r: &Reader, w: usize) -> Line<'static> {
        let mut right = Vec::new();
        // What git says of a kept reply is nothing to `rl edit`.
        let reply = self.edit_into.is_some() || self.on_reply;
        match r.git.filter(|_| !reply) {
            Some(Git::Changed) => right.push(Span::styled("● changed", theme::needs())),
            Some(Git::New) => right.push(Span::styled("● new", theme::accent())),
            Some(Git::Committed) => right.push(Span::styled("committed", theme::dim())),
            None => {}
        }
        if let Some(t) = r.changed_at().and_then(|t| Timestamp::try_from(t).ok()) {
            if !right.is_empty() {
                right.push(Span::raw(" "));
            }
            right.push(Span::styled(rl_core::time::fmt_age(t, Timestamp::now()), theme::dim()));
        }
        // `rl edit` (or `ctrl+g` on a row): whose reply it is, and where
        // the agent works.
        if reply {
            let mut left = vec![
                Span::styled(self.edit_harness.clone(), theme::name()),
                Span::styled(" · last reply", theme::dim()),
            ];
            if let Some(p) = &r.project {
                left.push(Span::styled(format!(" · {p}"), theme::dim()));
            }
            return ends(left, right, w);
        }
        let (folder, file) = match r.shown_path.rfind('/') {
            Some(i) => r.shown_path.split_at(i + 1),
            None => ("", r.shown_path.as_str()),
        };
        let prefix = r.project.as_ref().map(|p| format!("{p} › ")).unwrap_or_default();
        let room = w.saturating_sub(4 + spans_width(&right));
        let left = |prefix: &str, folder: String| {
            let mut l = Vec::new();
            if !prefix.is_empty() {
                l.push(Span::styled(prefix.to_string(), theme::dim()));
            }
            if !folder.is_empty() {
                l.push(Span::styled(folder, theme::dim()));
            }
            l.push(Span::styled(file.to_string(), theme::name()));
            l
        };
        let whole = width(&prefix) + width(folder) + width(file);
        let spans = if whole <= room {
            left(&prefix, folder.to_string())
        } else if folder.is_empty() || width(&prefix) + width(file) + 2 > room {
            // No room for the folder: the file alone, as much of it as fits.
            vec![Span::styled(fit_left(file, room.max(1)), theme::name())]
        } else {
            let cut = fit_left(folder, room - width(&prefix) - width(file));
            left(&prefix, cut)
        };
        ends(spans, right, w)
    }

    /// The header's second line: the session that wrote the file (else the
    /// row the reader was opened from), whether it is one to read, who the notes
    /// go to, and how many there are.
    fn reader_who(&self, r: &Reader, w: usize) -> Line<'static> {
        let n = r.notes.len();
        let right = match (n, r.drafts()) {
            (0, _) => Vec::new(),
            (n, 0) => vec![Span::styled(format!("{n} note{}", plural(n)), theme::dim())],
            (n, d) => vec![Span::styled(
                format!("{n} note{} · {d} draft{}", plural(n), plural(d)),
                theme::dim(),
            )],
        };
        // `rl edit`: the notes go to the prompt, nowhere else.
        if self.edit_into.is_some() {
            let to = vec![Span::styled(
                "s puts notes in the prompt · q leaves it as it was",
                theme::dim(),
            )];
            return ends(to, right, w);
        }
        let mut from = Vec::new();
        let by = self.by_words();
        let who = match &by {
            Some((name, how)) => Some(("by ", name.clone(), how.clone())),
            None => self.from_words().map(|(name, how)| ("from ", name, how)),
        };
        if let Some((word, name, how)) = who {
            from.push(Span::styled(word, theme::dim()));
            from.push(Span::styled(name, theme::name()));
            from.push(Span::styled(format!(" {how} · "), theme::dim()));
        }
        if by.is_some() {
            // In a quiet group it never wants you: said dimly.
            let (group, quiet) = self.read_group().unwrap_or((None, false));
            let rose = if quiet {
                theme::dim()
            } else {
                Style::default().fg(theme::ROSE)
            };
            from.push(Span::styled("to read", rose));
            if let Some(g) = group {
                from.push(Span::styled(format!(" · {g}"), theme::dim()));
            }
            if let Some(words) = self.read_words() {
                from.push(Span::styled(format!(" · {words}"), theme::dim()));
            }
            from.push(Span::styled(" · ", theme::dim()));
        }
        let mut to = vec![Span::styled("notes → ", theme::dim())];
        match self.target_name() {
            Some(t) => to.push(Span::styled(t, theme::accent())),
            None => to.push(Span::styled("none · t to choose", theme::dim())),
        }
        // Where it is narrow, who the notes go to is worth more than where
        // the reader came from.
        let room = w.saturating_sub(4 + spans_width(&right));
        // The file's other copies in the project's worktrees, where there
        // is room for them too.
        let others: Vec<&str> = r
            .copies
            .iter()
            .filter(|(p, _)| *p != r.path)
            .map(|(_, b)| b.as_str())
            .collect();
        let also = match others.as_slice() {
            [] => Vec::new(),
            bs => vec![Span::styled(
                format!(" · also ⎇ {} · w switch", bs.join(", ⎇ ")),
                theme::dim(),
            )],
        };
        let mut left = if spans_width(&from) + spans_width(&to) <= room {
            from
        } else {
            Vec::new()
        };
        let fits = spans_width(&left) + spans_width(&to) + spans_width(&also) <= room;
        left.extend(to);
        if fits {
            left.extend(also);
        }
        ends(left, right, w)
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
        let back = self.config.keys.back.label();
        let drafts = r.drafts();
        let editing = self.edit_into.is_some();
        let send = match (editing, self.on_reply, drafts) {
            (true, _, 0) => "s to prompt".into(),
            (true, _, d) => format!("s to prompt ({d})"),
            (false, true, 0) => "s sends the notes to it".into(),
            (false, true, d) => format!("s sends the notes to it ({d})"),
            (false, false, 0) => "s send".into(),
            (false, false, d) => format!("s send ({d})"),
        };
        let hints: Vec<String> = if r.input.is_some() {
            vec![
                "enter keeps the note".into(),
                "shift+enter a new line".into(),
                "esc cancels".into(),
            ]
        } else if r.outline.is_some() {
            vec!["↑↓ move".into(), "enter goes there".into(), "esc closes".into()]
        } else if r.to.is_some() {
            vec![
                "type to filter".into(),
                "↑↓ move".into(),
                "enter sends notes to it".into(),
                format!("{back} cancels"),
            ]
        } else if r.sel.is_some() {
            vec![
                "↑↓ paragraph".into(),
                "j/k extend".into(),
                if r.note_to_edit().is_some() { "c edit" } else { "c note" }.into(),
                "x delete".into(),
                send,
                "t to".into(),
                format!("{back} lets go"),
            ]
        } else {
            let mut h = vec![
                "j/k scroll".into(),
                "]/[ heading".into(),
                "o outline".into(),
                "/ find".into(),
                "v select".into(),
                "c note".into(),
                send,
                "t to".into(),
                format!("{back} back"),
            ];
            if r.find.is_some() {
                h.insert(4, "n/N next".into());
            }
            if r.copies.len() > 1 {
                h.insert(h.len() - 1, "w copy".into());
            }
            h
        };
        // `rl edit`: no one to pick, no copy to switch to; back leaves.
        let hints: Vec<String> = if editing {
            hints
                .into_iter()
                .filter(|h| h != "t to" && h != "w copy")
                .map(|h| {
                    if h == format!("{back} back") {
                        "q leaves".into()
                    } else {
                        h
                    }
                })
                .collect()
        } else if self.on_reply {
            // A row's last reply: its session is who the notes go to.
            hints.into_iter().filter(|h| h != "t to" && h != "w copy").collect()
        } else {
            hints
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

    /// `t`'s box over `area`: a line to filter by, then the list's sessions
    /// under their projects, the cursor banded, who the notes go to marked.
    fn draw_targets(&self, f: &mut Frame, area: Rect) {
        let Some(r) = self.reader.as_deref() else { return };
        let Some(t) = &r.to else { return };
        let w = area.width.saturating_sub(4).min(48);
        if w < 16 || area.height < 5 {
            return;
        }
        let inner_w = (w - 2) as usize;
        let rows = self.target_rows(inner_w.saturating_sub(1));
        // A row clear of the rule where there is room for it.
        let gap = u16::from(area.height as usize > rows.len() + 4);
        let rows_h = (area.height - gap) as usize - 3;
        let h = (rows.len().max(1) + 3).min(rows_h + 3) as u16;
        let boxed = Rect {
            x: area.x + (area.width - w) / 2,
            y: area.y + gap,
            width: w,
            height: h,
        };
        let mut lines = Vec::new();
        let mut filter = vec![Span::styled(" ⌕ ", theme::accent())];
        filter.extend(theme::with_caret(t.line.text(), t.line.cursor(), Style::default()));
        if t.line.is_empty() {
            filter.push(Span::styled(" type to filter", theme::dim()));
        }
        lines.push(Line::from(filter));
        let sessions: Vec<usize> = (0..rows.len()).filter(|&i| rows[i].0.is_some()).collect();
        let cur = sessions.get(t.at).copied();
        let cur_row = cur.unwrap_or(0);
        let top = if rows_h < 3 {
            cur_row.saturating_sub(rows_h - 1)
        } else {
            viewport(rows.len(), rows_h, cur_row, t.top.get())
        };
        t.top.set(top);
        let mut keys = Vec::new();
        if sessions.is_empty() {
            lines.push(Line::styled(" no session matches", theme::dim()));
        }
        for (i, (key, l)) in rows.into_iter().enumerate().skip(top).take(rows_h) {
            let mut l = l;
            l.spans.insert(0, Span::raw(" "));
            if Some(i) == cur {
                let short = inner_w.saturating_sub(l.width());
                l.spans.push(Span::raw(" ".repeat(short)));
                l = l.style(theme::selected());
            }
            lines.push(l);
            keys.push(key);
        }
        *t.hit.borrow_mut() = (
            Rect {
                x: boxed.x + 1,
                y: boxed.y + 2,
                width: boxed.width.saturating_sub(2),
                height: keys.len() as u16,
            },
            keys,
        );
        f.render_widget(Clear, boxed);
        f.render_widget(
            Paragraph::new(lines).block(Block::bordered().title(" notes go to ").border_style(theme::dim())),
            boxed,
        );
    }

    /// The rows `t`'s box offers, `w` wide, as its filter leaves them: each
    /// session (with its key) under its project's line (with none); a
    /// project none of whose sessions match left out.
    pub(super) fn target_rows(&self, w: usize) -> Vec<(Option<String>, Line<'static>)> {
        let Some(r) = self.reader.as_deref() else {
            return Vec::new();
        };
        let q =
            r.to.as_ref()
                .map(|t| t.line.text().trim().to_string())
                .unwrap_or_default();
        let names = Names::new(&self.config.list.names);
        let all = view::targets(&self.lines(), &names, w, r.target.as_deref());
        let names_of: Vec<bool> = all
            .iter()
            .map(|(key, _)| {
                key.as_ref().is_none_or(|k| {
                    self.rows
                        .iter()
                        .find(|x| &x.key == k)
                        .is_some_and(|x| matches(names.title(x), &q))
                })
            })
            .collect();
        let mut out: Vec<(Option<String>, Line<'static>)> = Vec::new();
        for ((key, l), keep) in all.into_iter().zip(names_of) {
            if key.is_none() {
                // A project's line waits for a session of its own.
                if out.last().is_some_and(|(k, _)| k.is_none()) {
                    out.pop();
                }
                out.push((None, l));
            } else if keep {
                out.push((key, l));
            }
        }
        if out.last().is_some_and(|(k, _)| k.is_none()) {
            out.pop();
        }
        out
    }
}

/// The header's third line: the headings the top line is under.
fn crumbs_line(r: &Reader, w: usize) -> Line<'static> {
    let crumbs = r.crumbs().join(" › ");
    if crumbs.is_empty() {
        return Line::default();
    }
    Line::styled(format!(" {}", fit_left(&crumbs, w.saturating_sub(2))), theme::dim())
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
    let rows = view::input_rows(text, view::note_room(r.shown().width));
    let accent = theme::accent();
    let Some(at) = rows.get(k) else {
        let mut spans = vec![Span::raw("    ")];
        spans.push(Span::styled(
            format!("{BOX}enter keeps · shift+enter a new line · esc cancels"),
            theme::dim(),
        ));
        return Line::from(spans);
    };
    // The first row of each of its own lines says `you:` (the first) or
    // nothing; a row it wrapped onto is indented as one.
    let lead = if k == 0 { "you: " } else { "     " };
    let mut spans = vec![
        Span::raw("    "),
        Span::styled(BOX, accent),
        Span::styled(lead.to_string(), accent),
    ];
    // The caret is on this row unless the next row starts right where this
    // one ends (a word broken mid-way): there it is on the next.
    let next_from = rows.get(k + 1).map(|n| n.start);
    let here = cur >= at.start && cur <= at.end && next_from != Some(cur);
    let seg = &text[at.clone()];
    if here {
        spans.extend(theme::with_caret(seg, cur - at.start, Style::default()));
    } else {
        spans.push(Span::raw(seg.to_string()));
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
