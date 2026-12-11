//! What the reader shows, as plain data: the pane's rows (the document's
//! lines with the notes under the blocks they are on), the scrollbar's
//! thumb and marks, and the rows of `t`'s box. Pure, so the mouse and
//! the keys find what was drawn without drawing it.

use crate::md::anchor::Anchor;
use crate::md::{Doc, width};
use crate::rows::{Line as ListLine, Names, fit};
use crate::store::notes::{Note, State};
use crate::tui::draw::icon_style;
use crate::tui::theme;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use rl_core::state::RunState;

/// One row of the pane.
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    /// A line of the document.
    Doc(usize),
    /// A line of note `n`'s box, as drawn.
    Note(usize, String),
    /// Line `k` of the note being written.
    Input(usize),
    /// A quiet line of the reader's own.
    Say(String),
}

/// The note box's mark, at the start of each of its lines.
pub const BOX: &str = "┊ ";

/// A note's box `w` wide: what you said, its state, and what the agent
/// replied once it is resolved. An orphan says first what it was on.
pub fn note_lines(n: &Note, w: usize, orphan: bool) -> Vec<String> {
    let room = note_room(w);
    let mut out = Vec::new();
    if orphan {
        let q: String = n.quote.split_whitespace().collect::<Vec<_>>().join(" ");
        out.push(format!("{BOX}on “{}”", fit(&q, room).trim_end()));
    }
    let said = wrapped(&n.text, room);
    for (i, l) in said.iter().enumerate() {
        let lead = if i == 0 { "you: " } else { "     " };
        out.push(format!("{BOX}{lead}{l}"));
    }
    let mark = match n.state {
        State::Draft => "",
        State::Sent => "  ✓ sent",
        State::Resolved => "  ✓ resolved",
    };
    if let Some(last) = out.last_mut() {
        last.push_str(mark);
    }
    if let (State::Resolved, Some(reply)) = (n.state, &n.reply) {
        let by = n.by.as_deref().unwrap_or("agent");
        let pad = " ".repeat(width(by) + 2);
        for (i, l) in wrapped(reply, room).iter().enumerate() {
            let lead = if i == 0 { format!("{by}: ") } else { pad.clone() };
            out.push(format!("{BOX}{lead}{l}"));
        }
    }
    out
}

/// The room a note's text has in a pane `w` wide, past the indent, the
/// box's mark and `you: ` (and the caret, while it is written).
pub fn note_room(w: usize) -> usize {
    w.saturating_sub(12).max(10)
}

/// The note being written broken into the rows it is drawn on, `w` wide:
/// each row's byte range of `text`. Its own lines are kept; a line too long
/// breaks at its last space that fits (the space taken by the break), else
/// mid-word.
pub fn input_rows(text: &str, w: usize) -> Vec<std::ops::Range<usize>> {
    let w = w.max(1);
    let mut out = Vec::new();
    let mut start = 0;
    for line in text.split('\n') {
        let end = start + line.len();
        let mut from = start;
        let mut used = 0;
        let mut space = None;
        for (i, c) in line.char_indices() {
            let at = start + i;
            let cw = width(c.encode_utf8(&mut [0; 4]));
            if c == ' ' && used + cw > w {
                out.push(from..at);
                (from, used, space) = (at + 1, 0, None);
                continue;
            }
            if used + cw > w && at > from {
                match space {
                    Some(sp) => {
                        out.push(from..sp);
                        from = sp + 1;
                        used = width(&text[from..at]);
                    }
                    None => {
                        out.push(from..at);
                        (from, used) = (at, 0);
                    }
                }
                space = None;
            }
            if c == ' ' {
                space = Some(at);
            }
            used += cw;
        }
        out.push(from..end);
        start = end + 1;
    }
    out
}

/// `text` broken into lines `w` wide at spaces, its own lines kept.
pub fn wrapped(text: &str, w: usize) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.split('\n') {
        let mut cur = String::new();
        for word in line.split(' ') {
            if !cur.is_empty() && width(&cur) + 1 + width(word) > w {
                out.push(std::mem::take(&mut cur));
            }
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(word);
        }
        out.push(cur);
    }
    out
}

/// The pane's rows: the orphaned notes first, under a word that says so;
/// then the document, each anchored note's box under the last line of its
/// last block, and the note being written under the blocks it is on
/// (`input`: where, and how many lines it has).
pub fn rows(
    doc: &Doc,
    anchors: &[Option<Anchor>],
    notes: &[Note],
    input: Option<(Anchor, usize)>,
    w: usize,
) -> Vec<Row> {
    let mut out = Vec::new();
    let orphans: Vec<usize> = (0..notes.len())
        .filter(|&i| anchors.get(i).is_none_or(Option::is_none))
        .collect();
    if !orphans.is_empty() {
        out.push(Row::Say(format!(
            "{} note{} whose text is gone from the file:",
            orphans.len(),
            if orphans.len() == 1 { "" } else { "s" }
        )));
        for &i in &orphans {
            out.extend(note_lines(&notes[i], w, true).into_iter().map(|l| Row::Note(i, l)));
        }
        out.push(Row::Say(String::new()));
    }
    for (i, l) in doc.lines.iter().enumerate() {
        out.push(Row::Doc(i));
        let Some(b) = l.block else { continue };
        if doc.blocks[b].lines.end != i + 1 {
            continue;
        }
        for (n, a) in anchors.iter().enumerate() {
            if a.is_some_and(|a| a.last == b) {
                out.extend(note_lines(&notes[n], w, false).into_iter().map(|l| Row::Note(n, l)));
            }
        }
        if let Some((a, k)) = input
            && a.last == b
        {
            out.extend((0..k.max(1) + 1).map(Row::Input));
        }
    }
    out
}

/// The pane's row the document's line `line` is on.
pub fn row_of_line(rows: &[Row], line: usize) -> Option<usize> {
    rows.iter().position(|r| *r == Row::Doc(line))
}

/// The scrollbar's thumb on a track `h` rows tall over `len` rows, the
/// window's first at `top`: where it starts on the track, and how tall.
pub fn thumb(len: usize, h: usize, top: usize) -> (usize, usize) {
    if len <= h || h == 0 {
        return (0, h);
    }
    let size = (h * h / len).max(1);
    let room = h - size;
    let start = (top * room + (len - h) / 2) / (len - h);
    (start.min(room), size)
}

/// The window's first row that puts the thumb's start at track row `y`
/// less `grab` (where on the thumb it was taken).
pub fn top_for(len: usize, h: usize, y: usize, grab: usize) -> usize {
    if len <= h || h == 0 {
        return 0;
    }
    let (_, size) = thumb(len, h, 0);
    let room = h - size;
    if room == 0 {
        return 0;
    }
    let start = y.saturating_sub(grab).min(room);
    (start * (len - h) + room / 2) / room
}

/// The track row that row `at` of `len` is marked on, `h` tall.
pub fn mark_of(len: usize, h: usize, at: usize) -> usize {
    if len == 0 || h == 0 {
        return 0;
    }
    (at * h / len).min(h - 1)
}

/// The rows of `t`'s box: the list's lines, made small — a project as one
/// quiet line, a session as its glyph in its state's colour and its name,
/// `▸` before the one notes go to (`target`). A session with its key.
pub fn targets(
    lines: &[ListLine],
    names: &Names,
    w: usize,
    target: Option<&str>,
) -> Vec<(Option<String>, Line<'static>)> {
    lines
        .iter()
        .map(|l| match l {
            ListLine::Group(h) => (
                None,
                Line::from(Span::styled(fit(&h.name, w).trim_end().to_string(), theme::dim())),
            ),
            ListLine::Session(r) => {
                let mark = if target == Some(r.key.as_str()) { "▸" } else { " " };
                let icon = crate::rows::icon(r);
                let style = match r.state {
                    RunState::Finished | RunState::Stopped | RunState::Idle => {
                        icon_style(icon, Some(&r.harness), r.state.is_terminal())
                    }
                    s => theme::state(s),
                };
                let name = fit(names.title(r), w.saturating_sub(3)).trim_end().to_string();
                (
                    Some(r.key.clone()),
                    Line::from(vec![
                        Span::styled(mark, theme::accent()),
                        Span::styled(icon.to_string(), style),
                        Span::raw(" "),
                        Span::styled(name, Style::default()),
                    ]),
                )
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::md::anchor::Quote;
    use crate::md::render;

    fn note(text: &str, state: State) -> Note {
        let mut n = Note::draft(
            "n0001".into(),
            Quote {
                quote: "q".into(),
                phrase: false,
                before: String::new(),
                after: String::new(),
                lines: (1, 1),
            },
            text.into(),
        );
        n.state = state;
        n
    }

    #[test]
    fn a_note_says_who_said_it_its_state_and_the_reply() {
        assert_eq!(
            note_lines(&note("tighten this", State::Draft), 60, false),
            ["┊ you: tighten this"]
        );
        assert_eq!(
            note_lines(&note("a\nb", State::Sent), 60, false),
            ["┊ you: a", "┊      b  ✓ sent"]
        );
        let mut n = note("why?", State::Resolved);
        n.reply = Some("fixed it".into());
        n.by = Some("claude".into());
        assert_eq!(
            note_lines(&n, 60, false),
            ["┊ you: why?  ✓ resolved", "┊ claude: fixed it"]
        );
        assert_eq!(note_lines(&n, 60, true)[0], "┊ on “q”");
    }

    #[test]
    fn notes_stand_under_their_last_block_and_orphans_on_top() {
        let doc = render("one\n\ntwo\n", 40);
        let a = Anchor {
            first: 0,
            last: 0,
            phrase: None,
        };
        let notes = [note("x", State::Draft), note("gone", State::Draft)];
        let rows = rows(&doc, &[Some(a), None], &notes, Some((a, 1)), 40);
        assert_eq!(rows[0], Row::Say("1 note whose text is gone from the file:".into()));
        assert!(matches!(&rows[2], Row::Note(1, l) if l.contains("gone")));
        let at = row_of_line(&rows, 0).unwrap();
        assert!(matches!(&rows[at + 1], Row::Note(0, l) if l.contains("you: x")));
        assert_eq!(rows[at + 2], Row::Input(0));
        assert_eq!(rows[at + 3], Row::Input(1), "and a row for its keys");
        assert_eq!(rows[at + 4], Row::Doc(1), "the blank");
    }

    #[test]
    fn the_thumb_is_as_tall_as_the_window_is_of_the_whole_and_follows_it() {
        assert_eq!(thumb(10, 20, 0), (0, 20), "all of it shows");
        assert_eq!(thumb(100, 10, 0), (0, 1));
        assert_eq!(thumb(100, 10, 90), (9, 1), "at the end");
        assert_eq!(thumb(40, 20, 10), (5, 10));
        assert_eq!(top_for(40, 20, 5, 0), 10, "back where it was");
        assert_eq!(top_for(40, 20, 0, 0), 0);
        assert_eq!(top_for(40, 20, 19, 0), 20, "no further than the end");
        assert_eq!(top_for(40, 20, 12, 5), 14, "taken by its middle");
        assert_eq!(mark_of(100, 10, 55), 5);
        assert_eq!(mark_of(100, 10, 99), 9);
    }
}
