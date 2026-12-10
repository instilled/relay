//! What the report screen shows: the tabs (the bug, each harness change),
//! the rows the keys move between, and under them the issue as it would be
//! posted, word for word.

use super::model::{Report, Row};
use crate::tui::theme;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthChar;

/// The keys, at the foot.
pub const HINTS: &str = "↑↓ row · tab bug or harness change · space tick · pgup pgdn scroll · esc cancel";

/// `line` cut into pieces no wider than `width`, its spaces kept.
pub fn hard_wrap(line: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut out = vec![String::new()];
    let mut used = 0;
    for c in line.chars() {
        let w = c.width().unwrap_or(0);
        if used + w > width {
            out.push(String::new());
            used = 0;
        }
        out.last_mut().expect("one at least").push(c);
        used += w;
    }
    out
}

/// The issue as it would be posted, cut to `width`: its first line bold.
pub fn preview(r: &Report, width: usize) -> Vec<Line<'static>> {
    let text = r.issue().text();
    let mut out = Vec::new();
    for (i, l) in text.lines().enumerate() {
        let style = if i == 0 { theme::name() } else { Style::default() };
        out.extend(hard_wrap(l, width).into_iter().map(|p| Line::styled(p, style)));
    }
    out
}

fn mark(r: &Report, row: Row) -> Span<'static> {
    if r.row == row {
        Span::styled("› ", theme::accent().add_modifier(Modifier::BOLD))
    } else {
        Span::raw("  ")
    }
}

fn label(r: &Report, row: Row, text: &str) -> Span<'static> {
    let style = if r.row == row { theme::name() } else { theme::dim() };
    Span::styled(format!("{text:<13}"), style)
}

/// The rows of the tab shown.
fn rows(r: &Report) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    match r.change() {
        None => {
            let mut title = vec![mark(r, Row::Title), label(r, Row::Title, "title")];
            if r.row == Row::Title {
                let at = r.title.char_indices().nth(r.caret).map_or(r.title.len(), |(b, _)| b);
                title.extend(theme::with_caret(&r.title, at, Style::default()));
            } else if r.title.trim().is_empty() {
                title.push(Span::styled("what went wrong", theme::dim()));
            } else {
                title.push(Span::raw(r.title.clone()));
            }
            out.push(Line::from(title));
            let n = r.description.lines().count();
            out.push(Line::from(vec![
                mark(r, Row::Description),
                label(r, Row::Description, "description"),
                Span::raw(format!("{n} line{}", if n == 1 { "" } else { "s" })),
                Span::styled(" · enter opens your editor", theme::dim()),
            ]));
        }
        Some(c) => {
            let e = &c.event;
            out.push(Line::from(vec![
                Span::raw("  "),
                Span::styled(format!("{:<13}", "changed"), theme::dim()),
                Span::raw(e.what.replace('`', "")),
                Span::styled(
                    format!(" · seen {} time{}", e.count, if e.count == 1 { "" } else { "s" }),
                    theme::dim(),
                ),
            ]));
        }
    }
    let tick = if r.with_doctor { "[x]" } else { "[ ]" };
    out.push(Line::from(vec![
        mark(r, Row::Doctor),
        Span::styled(format!("{tick} "), theme::accent()),
        Span::styled(
            "rl doctor",
            if r.row == Row::Doctor {
                theme::name()
            } else {
                Style::default()
            },
        ),
        Span::styled("  your agents, their versions, setup · home written ~", theme::dim()),
    ]));
    let post = if r.row == Row::Post {
        theme::accent().add_modifier(Modifier::BOLD)
    } else {
        theme::accent()
    };
    out.push(Line::from(vec![
        mark(r, Row::Post),
        Span::styled(r.post_label(), post),
        Span::styled(" ⏎", theme::dim()),
    ]));
    out
}

/// The tabs: the one shown bold in the accent, the rest dim.
fn tabs(r: &Report) -> Line<'static> {
    let mut spans = vec![Span::raw("  ")];
    for (i, t) in r.tabs().into_iter().enumerate() {
        if i > 0 {
            spans.push(Span::styled("  ", theme::dim()));
        }
        if i == r.tab {
            spans.push(Span::styled(
                format!("[{t}]"),
                theme::accent().add_modifier(Modifier::BOLD),
            ));
        } else {
            spans.push(Span::styled(format!(" {t} "), theme::dim()));
        }
    }
    Line::from(spans)
}

/// Draws the screen into the frame.
pub fn draw(r: &mut Report, f: &mut Frame) {
    let area = f.area();
    if area.height < 4 || area.width < 10 {
        return;
    }
    let width = area.width.saturating_sub(4) as usize;
    let mut head = vec![
        Line::from(vec![
            Span::styled("  relay report", theme::accent().add_modifier(Modifier::BOLD)),
            Span::styled(format!("  an issue on {}", crate::report::repo()), theme::dim()),
        ]),
        tabs(r),
        Line::raw(""),
    ];
    head.extend(rows(r));
    head.push(Line::raw(""));
    head.push(Line::styled(
        format!("  ── as it will be posted {}", "─".repeat(width.saturating_sub(24))),
        theme::dim(),
    ));
    let foot = match &r.said {
        Some(s) => Line::styled(format!("  {}", s.replace('\n', " ")), theme::needs()),
        None => Line::styled(format!("  {HINTS}"), theme::dim()),
    };
    let head_h = (head.len() as u16).min(area.height - 1);
    let view_h = area.height.saturating_sub(head_h + 1) as usize;
    let body = preview(r, width);
    r.scroll = r.scroll.min(body.len().saturating_sub(view_h));
    let shown: Vec<Line> = body
        .into_iter()
        .skip(r.scroll)
        .take(view_h)
        .map(|l| {
            let mut spans = vec![Span::raw("  ")];
            spans.extend(l.spans);
            Line::from(spans)
        })
        .collect();
    f.render_widget(Paragraph::new(head), Rect::new(area.x, area.y, area.width, head_h));
    f.render_widget(
        Paragraph::new(shown),
        Rect::new(area.x, area.y + head_h, area.width, view_h as u16),
    );
    f.render_widget(
        Paragraph::new(foot),
        Rect::new(area.x, area.bottom() - 1, area.width, 1),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn screen(r: &mut Report, w: u16, h: u16) -> Vec<String> {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| draw(r, f)).unwrap();
        let buf = t.backend().buffer().clone();
        (0..h)
            .map(|y| {
                (0..w)
                    .map(|x| buf[(x, y)].symbol().to_string())
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect()
    }

    #[test]
    fn wrapping_keeps_the_indent() {
        assert_eq!(hard_wrap("  off: abcdef", 6), ["  off:", " abcde", "f"]);
        assert_eq!(hard_wrap("", 6), [""]);
    }

    #[test]
    fn the_screen_shows_the_tabs_the_rows_and_the_issue() {
        let mut r = Report::new(Some("froze".into()), vec![], "relay x".into(), true, true);
        let s = screen(&mut r, 90, 30);
        assert!(
            s[0].starts_with("  relay report  an issue on instilled/relay"),
            "{s:#?}"
        );
        assert_eq!(s[1], "  [bug]");
        assert_eq!(s[3], "  title        froze");
        assert_eq!(s[4], "  description  11 lines · enter opens your editor");
        assert!(s[5].starts_with("  [x] rl doctor"), "{s:#?}");
        assert_eq!(s[6], "› Post to instilled/relay ⏎");
        assert!(s[8].starts_with("  ── as it will be posted ─"));
        assert_eq!(s[9], "  froze");
        assert_eq!(s[11], "  ### What happened");
        assert_eq!(s[29], format!("  {HINTS}"));
    }

    #[test]
    fn the_preview_scrolls_no_further_than_its_end() {
        let mut r = Report::new(Some("froze".into()), vec![], "relay x".into(), true, true);
        r.scroll = 1000;
        let s = screen(&mut r, 90, 20);
        assert!(r.scroll > 0 && r.scroll < 1000);
        assert_eq!(s[18], "  Reported from `rl report`.");
    }
}
