//! The menu `/` shows: while the command line holds a command still being
//! named (`/`, `/co`), the commands it may be (`slash::menu`), each with
//! what it takes and what it does, by the line; the one `tab` would
//! complete to lit (and, while `tab` cycles, the one it is on). `↑↓` and
//! `^k^j` move the light, `enter` runs what is lit (or, where it takes
//! words, puts its name on the line for them), `tab` takes it. Gone once an
//! argument is begun, or when nothing matches (the footer says so then).
//! It stands where it covers no row under the cursor: over the list's foot,
//! by the line, where there is room, else just over that row, else on the
//! larger side, cut to fit.

use super::app::App;
use super::slash::{self, Cmd};
use super::theme;
use crate::md::width;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};

/// The most rows the menu stands on, `…` among them where there are more.
pub const MOST: usize = 12;

/// Where the menu's rows go: `h` rows within the list's `area`, covering
/// no row at `sel` (the row under the cursor, where it shows). By the line
/// (the area's foot) where that leaves it clear; else just over it; else
/// on whichever side has more room, cut to that.
pub fn place(area: Rect, sel: Option<u16>, h: u16) -> Rect {
    let h = h.min(area.height);
    let at = |y: u16, h: u16| Rect { y, height: h, ..area };
    let foot = at(area.bottom() - h, h);
    let Some(s) = sel.filter(|s| *s >= area.y && *s < area.bottom()) else {
        return foot;
    };
    let below = area.bottom() - (s + 1);
    let above = s - area.y;
    if below >= h {
        foot
    } else if above >= h {
        at(s - h, h)
    } else if below >= above {
        at(s + 1, below)
    } else {
        at(area.y, above)
    }
}

/// The menu's rows, at most `most`, `hi` lit; a window over the commands
/// that keeps `hi` in sight, `…` where some are out of it.
pub fn rows(cmds: &[&Cmd], hi: Option<usize>, most: usize, w: usize) -> Vec<Line<'static>> {
    if most == 0 || cmds.is_empty() {
        return Vec::new();
    }
    let n = cmds.len();
    let fits = n <= most;
    let room = if fits { n } else { most.saturating_sub(1).max(1) };
    let top = hi.map_or(0, |h| (h + 1).saturating_sub(room)).min(n - room);
    let name_w = cmds.iter().map(|c| width(&head(c))).max().unwrap_or(0);
    let mut out: Vec<Line<'static>> = cmds[top..top + room]
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let lit = hi == Some(top + i);
            let base = if lit { theme::selected() } else { Style::default() };
            let head = head(c);
            let pad = " ".repeat(name_w - width(&head));
            let text = format!(" {head}{pad}  {} ", c.about);
            let cut = crate::rows::fit(&text, w);
            let i = cut.len().min(1 + c.name.len() + 1);
            let (name, rest) = cut.split_at(if cut.is_char_boundary(i) { i } else { cut.len() });
            Line::from(vec![
                Span::styled(name.to_string(), base),
                Span::styled(rest.to_string(), if lit { base } else { theme::dim() }),
            ])
        })
        .collect();
    if !fits {
        out.push(Line::styled(format!(" … {} more", n - room), theme::dim()));
    }
    out
}

/// A command as the menu names it: `/colour <colour>`.
fn head(c: &Cmd) -> String {
    match slash::arg_hint(c.arg) {
        "" => format!("/{}", c.name),
        h => format!("/{} {h}", c.name),
    }
}

impl App {
    /// The menu `/` shows, while the line still names a command: the
    /// commands it may be and which is lit; none otherwise. Empty where
    /// nothing matches.
    pub fn command_menu(&self) -> Option<(Vec<&'static Cmd>, Option<usize>)> {
        if let Some((cands, at)) = self.cmd.name_cycle() {
            let cmds: Vec<&Cmd> = cands.iter().filter_map(|c| slash::lookup(&c[1..])).collect();
            return Some((cmds, Some(at)));
        }
        let text = self.cmd.line.text();
        let cmds = slash::menu(text)?;
        let (word, _) = slash::split(text);
        let hi = self
            .cmd
            .pick
            .filter(|p| *p < cmds.len())
            .or_else(|| cmds.iter().position(|c| c.name == word || c.alias == Some(word)))
            .or((!cmds.is_empty()).then_some(0));
        Some((cmds, hi))
    }

    /// The command lit in the menu, while it shows.
    pub fn menu_lit(&self) -> Option<&'static Cmd> {
        let (cmds, hi) = self.command_menu()?;
        cmds.get(hi?).copied()
    }

    /// `↓` (or `↑`) in the menu: the light to the next command, round the
    /// ends; a `tab` cycle under way moves on instead. False where no menu
    /// shows, so the key is the list's.
    pub(super) fn menu_step(&mut self, down: bool) -> bool {
        if self.cmd.step_cycle(down) {
            return true;
        }
        let Some((cmds, Some(at))) = self.command_menu() else {
            return false;
        };
        let n = cmds.len();
        self.cmd.pick = Some(if down { (at + 1) % n } else { (at + n - 1) % n });
        true
    }

    /// The lit command on the line: its name and a space, for what it takes.
    pub(super) fn take_lit(&mut self) -> bool {
        let Some(c) = self.menu_lit() else {
            return false;
        };
        let text = format!("/{} ", c.name);
        let at = text.len();
        self.cmd.line.set_with_cursor(text, at);
        self.retyped();
        true
    }

    /// The menu over the list's `area`, the row under the cursor at `sel`.
    pub(super) fn draw_command_menu(&self, f: &mut Frame, area: Rect, sel: Option<u16>) {
        let Some((cmds, hi)) = self.command_menu() else { return };
        if cmds.is_empty() || area.width < 8 {
            return;
        }
        let h = cmds.len().min(MOST) as u16;
        let spot = place(area, sel, h);
        let x = area.x + 1;
        let w = area.width.saturating_sub(2) as usize;
        let lines = rows(&cmds, hi, spot.height as usize, w);
        let lw = lines.iter().map(Line::width).max().unwrap_or(0) as u16;
        let spot = Rect {
            x,
            width: lw.min(area.width - 1),
            height: lines.len() as u16,
            ..spot
        };
        f.render_widget(Clear, spot);
        f.render_widget(Paragraph::new(lines).style(theme::menu()), spot);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area() -> Rect {
        Rect::new(0, 5, 60, 10)
    }

    #[test]
    fn by_the_line_where_that_covers_no_row_under_the_cursor() {
        assert_eq!(place(area(), Some(6), 4), Rect::new(0, 11, 60, 4));
        assert_eq!(place(area(), None, 4), Rect::new(0, 11, 60, 4));
    }

    #[test]
    fn over_the_row_under_the_cursor_where_it_is_low() {
        assert_eq!(place(area(), Some(13), 4), Rect::new(0, 9, 60, 4));
    }

    #[test]
    fn on_the_larger_side_cut_to_fit_where_neither_has_room() {
        // Rows 5..15; the cursor on 9: 4 above, 5 below.
        assert_eq!(place(area(), Some(9), 8), Rect::new(0, 10, 60, 5));
        assert_eq!(place(area(), Some(10), 8), Rect::new(0, 5, 60, 5));
    }

    #[test]
    fn past_the_most_a_window_on_what_is_lit_and_an_ellipsis() {
        let all: Vec<&Cmd> = slash::CMDS.iter().collect();
        let r = rows(&all, Some(0), MOST, 60);
        assert_eq!(r.len(), MOST);
        let text = |l: &Line| l.spans.iter().map(|s| s.content.as_ref()).collect::<String>();
        assert!(text(&r[0]).starts_with(" /colour <colour>"), "{}", text(&r[0]));
        assert!(text(&r[MOST - 1]).contains("… 11 more"), "{}", text(&r[MOST - 1]));
        let r = rows(&all, Some(21), MOST, 60);
        assert!(text(&r[MOST - 2]).starts_with(" /quit"), "the lit one in sight");
    }
}
