//! The panel's colours in one place. Accents are saturated mid-tones in
//! truecolor, so they read on a light terminal and a dark one alike; body and
//! quiet text stay on the terminal's own foreground (`Reset`, dimmed), so the
//! panel borrows the user's theme instead of fighting it. Colour still means
//! attention — it is not decoration — but there is more of it than the one
//! yellow the panel used to allow.

use crate::prs::{Build, Shown, State};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;
use rl_core::state::RunState;

/// The one accent: the `relay` word, the search's mark, a toggle that is on.
pub const ACCENT: Color = Color::Rgb(0x1D, 0x9E, 0x75); // teal
/// Something waits on you: a session that needs input.
pub const NEEDS: Color = Color::Rgb(0xC8, 0x8A, 0x1E); // amber
/// Something went wrong: a failed session.
pub const BAD: Color = Color::Rgb(0xD9, 0x4A, 0x48); // red
/// Something is moving: a working or starting run.
pub const LIVE: Color = Color::Rgb(0x37, 0x8A, 0xDD); // blue
/// Drifted out of touch: a stale run.
pub const STALE: Color = Color::Rgb(0x7F, 0x77, 0xDD); // purple
/// Done with: a note an agent resolved.
pub const MINT: Color = Color::Rgb(0x4F, 0xC2, 0x9A); // mint
/// A file waits for you to read it.
pub const ROSE: Color = Color::Rgb(0xE0, 0x6C, 0x8E); // rose
/// Behind a phrase a note is on.
pub const MARKED: Color = Color::Rgb(0x4A, 0x3F, 0x1C); // dark amber

/// A workspace name and other things worth the eye: bright on both themes.
pub fn name() -> Style {
    Style::default().add_modifier(Modifier::BOLD)
}

/// Quiet text — summaries, the age, a folded count: the foreground, dimmed,
/// so it fades on whatever background the terminal has.
pub fn dim() -> Style {
    Style::default().add_modifier(Modifier::DIM)
}

/// The accent, for the one thing that carries it on a line.
pub fn accent() -> Style {
    Style::default().fg(ACCENT)
}

/// Something that needs you, spoken in amber and bold.
pub fn needs() -> Style {
    Style::default().fg(NEEDS).add_modifier(Modifier::BOLD)
}

/// A row's tag for the markdown it wrote: rose while a file waits for you
/// to read it, amber while notes on one wait to be sent, else quiet (and
/// always, for a file in a quiet group).
pub fn tag(t: &crate::docs::Tag) -> Style {
    use crate::docs::{ReadState, Tag};
    match t {
        _ if t.wants() => Style::default().fg(ROSE).add_modifier(Modifier::BOLD),
        Tag::One {
            state: ReadState::Unsent(_),
            quiet: false,
            ..
        } => Style::default().fg(NEEDS),
        _ => dim(),
    }
}

/// A run's mark and its state word share one colour, by where it stands.
pub fn state(s: RunState) -> Style {
    match s {
        RunState::NeedsInput | RunState::Blocked => needs(),
        RunState::Failed => Style::default().fg(BAD).add_modifier(Modifier::BOLD),
        RunState::Stale => Style::default().fg(STALE),
        RunState::Starting | RunState::Working => Style::default().fg(LIVE),
        RunState::Finished | RunState::Stopped | RunState::Idle => dim(),
    }
}

/// A pull request: `#N` by how it stands (green open, purple merged, red
/// closed; quiet a draft, and where nothing says), then its build: `✓`
/// passed, `✗` failed, `◐` running; `↓✗` where one below it in its stack
/// failed; `/clean` where its worktree is done with.
pub fn pr(p: &Shown) -> Vec<Span<'static>> {
    let number = match p.state {
        Some(State::Open) => Style::default().fg(ACCENT),
        Some(State::Merged) => Style::default().fg(STALE),
        Some(State::Closed) => Style::default().fg(BAD),
        Some(State::Draft) | None => dim(),
    };
    let mut out = vec![Span::styled(format!("#{}", p.number), number)];
    if let Some(b) = p.build {
        let (mark, colour) = match b {
            Build::Passed => (" ✓", ACCENT),
            Build::Failed => (" ✗", BAD),
            Build::Running => (" ◐", LIVE),
        };
        out.push(Span::styled(mark, Style::default().fg(colour)));
    }
    if p.below_failed {
        out.push(Span::styled(" ↓✗", Style::default().fg(BAD)));
    }
    if p.clean {
        out.push(Span::styled(" /clean", dim()));
    }
    out
}

pub use crate::colour::{PALETTE, picked};

/// Where `^g` goes from `own`: none, then each of the palette, then none
/// again; whatever is not in the palette (a hex) goes to its first.
pub fn next_colour(own: Option<&str>) -> Option<&'static str> {
    match own {
        None => Some(PALETTE[0]),
        Some(c) => match PALETTE.iter().position(|p| *p == c) {
            Some(i) => PALETTE.get(i + 1).copied(),
            None => Some(PALETTE[0]),
        },
    }
}

/// The colour a row is drawn in: the one its harness picked if it picked
/// one (names only), else your own (a name or `#rrggbb`).
pub fn effective(harness: Option<&str>, own: Option<&str>) -> Option<Color> {
    harness.and_then(picked).or_else(|| own.and_then(crate::colour::parse))
}

/// A coloured name: its swatch behind it, near-black on it — or near-white
/// on a swatch too dark for that.
pub fn swatch(c: Color) -> Style {
    let fg = if crate::colour::dark_text_on(c) {
        Color::Rgb(0x14, 0x14, 0x14)
    } else {
        Color::Rgb(0xF5, 0xF5, 0xF5)
    };
    Style::default().bg(c).fg(fg)
}

/// The selected row: a band of its own — deep teal under near-white, both
/// stated outright so it reads the same on a light terminal and a dark one.
/// Reverse video, which this used to use, borrows whatever colours the row
/// already has and came out harsh. A span with a colour of its own — a run's
/// state — still wins over the band's foreground.
pub fn selected() -> Style {
    Style::default()
        .bg(Color::Rgb(0x1D, 0x3A, 0x33))
        .fg(Color::Rgb(0xE8, 0xF0, 0xED))
}

/// The menu `/` shows: a band of its own over the list, stated outright as
/// the selected row's is.
pub fn menu() -> Style {
    Style::default()
        .bg(Color::Rgb(0x26, 0x2A, 0x30))
        .fg(Color::Rgb(0xE8, 0xF0, 0xED))
}

/// Selected text in a line being typed (a name being renamed): the accent
/// behind it, near-white on it, stated outright like the selected row's band.
pub fn selection() -> Style {
    Style::default().bg(ACCENT).fg(Color::Rgb(0xF5, 0xF5, 0xF5))
}

/// Text with a block caret at byte `at`, as `with_caret`, and what of it is
/// `selected` (byte indices on char boundaries) drawn as a selection.
pub fn with_selection(
    text: &str,
    at: usize,
    selected: Option<std::ops::Range<usize>>,
    rest: Style,
) -> Vec<Span<'static>> {
    let Some(sel) = selected.filter(|s| !s.is_empty()) else {
        return with_caret(text, at, rest);
    };
    let mut spans = vec![
        Span::styled(text[..sel.start].to_string(), rest),
        Span::styled(text[sel.clone()].to_string(), selection()),
    ];
    if at >= sel.end {
        spans.extend(with_caret(&text[sel.end..], at - sel.end, rest));
    } else {
        spans.push(Span::styled(text[sel.end..].to_string(), rest));
    }
    spans.retain(|s| !s.content.is_empty());
    spans
}

/// Text with a block caret at byte `at` (a char boundary): the character
/// there in reverse video, or a reversed space past the end — a whole cell,
/// the way a terminal draws its own block cursor, so nothing moves aside to
/// make room for it. The rest is drawn in `rest`.
pub fn with_caret(text: &str, at: usize, rest: Style) -> Vec<Span<'static>> {
    let (before, from) = text.split_at(at);
    let mut chars = from.chars();
    let under = chars.next().map_or_else(|| " ".to_string(), |c| c.to_string());
    vec![
        Span::styled(before.to_string(), rest),
        Span::styled(under, Style::default().add_modifier(Modifier::REVERSED)),
        Span::styled(chars.as_str().to_string(), rest),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(spans: &[Span]) -> Vec<String> {
        spans.iter().map(|s| s.content.to_string()).collect()
    }

    fn reversed(s: &Span) -> bool {
        s.style.add_modifier.contains(Modifier::REVERSED)
    }

    #[test]
    fn the_caret_sits_on_the_character_it_is_before() {
        let spans = with_caret("abcd", 2, Style::default());
        assert_eq!(shown(&spans), ["ab", "c", "d"]);
        assert!(reversed(&spans[1]) && !reversed(&spans[0]) && !reversed(&spans[2]));
        // Nothing moved aside for it: the text takes the cells it always did.
        assert_eq!(spans.iter().map(Span::width).sum::<usize>(), 4);
    }

    #[test]
    fn a_selection_stands_out_and_the_caret_stays_after_it() {
        let spans = with_selection("shop-sh", 7, Some(0..7), Style::default());
        assert_eq!(shown(&spans), ["shop-sh", " "]);
        assert_eq!(spans[0].style, selection());
        assert!(reversed(&spans[1]), "the caret at the end");
        let spans = with_selection("my shop", 7, Some(3..7), Style::default());
        assert_eq!(shown(&spans), ["my ", "shop", " "]);
        assert_eq!(
            shown(&with_selection("ab", 1, None, Style::default())),
            shown(&with_caret("ab", 1, Style::default())),
            "nothing selected: the caret alone"
        );
    }

    #[test]
    fn claudes_colour_names_map_to_the_terminals() {
        assert_eq!(picked("red"), Some(Color::Rgb(0xD9, 0x60, 0x5B)));
        assert_eq!(picked("pink"), Some(Color::Rgb(0xD5, 0x7F, 0xAE)));
        for c in rl_detect::claude_native::COLORS {
            assert!(picked(c).is_some(), "{c}");
        }
        assert_eq!(picked("chartreuse"), None);
    }

    #[test]
    fn the_cycle_walks_the_palette_and_back_to_none() {
        let mut at = None;
        let mut seen = vec![];
        for _ in 0..PALETTE.len() {
            at = next_colour(at);
            seen.push(at.unwrap());
        }
        assert_eq!(seen, PALETTE);
        assert_eq!(next_colour(at), None);
        assert_eq!(next_colour(Some("chartreuse")), Some("red"));
    }

    #[test]
    fn a_hex_of_your_own_is_a_swatch_and_a_dark_one_gets_light_text() {
        assert_eq!(effective(None, Some("#ff8800")), Some(Color::Rgb(0xFF, 0x88, 0x00)));
        assert_eq!(effective(Some("pink"), Some("#ff8800")), picked("pink"));
        assert_eq!(
            swatch(Color::Rgb(0xFF, 0xDD, 0x00)).fg,
            Some(Color::Rgb(0x14, 0x14, 0x14))
        );
        assert_eq!(
            swatch(Color::Rgb(0x10, 0x20, 0x60)).fg,
            Some(Color::Rgb(0xF5, 0xF5, 0xF5))
        );
    }

    #[test]
    fn the_harnesss_colour_wins_over_yours() {
        assert_eq!(effective(Some("pink"), Some("blue")), picked("pink"));
        assert_eq!(effective(None, Some("blue")), picked("blue"));
        assert_eq!(effective(Some("chartreuse"), Some("blue")), picked("blue"));
        assert_eq!(effective(None, None), None);
    }

    #[test]
    fn past_the_end_it_is_a_cell_of_its_own() {
        let spans = with_caret("abcd", 4, Style::default());
        assert_eq!(shown(&spans), ["abcd", " ", ""]);
        assert!(reversed(&spans[1]));
        assert_eq!(shown(&with_caret("", 0, Style::default())), ["", " ", ""]);
    }

    #[test]
    fn a_character_of_several_bytes_is_covered_whole() {
        let spans = with_caret("héllo", 1, Style::default());
        assert_eq!(shown(&spans), ["h", "é", "llo"]);
    }

    #[test]
    fn the_text_around_it_keeps_its_style_and_the_caret_does_not() {
        let spans = with_caret("hint", 0, dim());
        assert_eq!(spans[2].style, dim());
        assert!(
            !spans[1].style.add_modifier.contains(Modifier::DIM),
            "a dim caret would all but vanish"
        );
    }
}
