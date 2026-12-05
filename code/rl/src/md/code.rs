//! Fenced code in colour: Sublime grammars and a bundled theme (syntect),
//! loaded the first time a code block is drawn. A language it does not know
//! is drawn plain.

use ratatui::style::{Color, Style};
use std::sync::OnceLock;
use syntect::easy::HighlightLines;
use syntect::highlighting::{FontStyle, Theme, ThemeSet};
use syntect::parsing::SyntaxSet;

/// The tint behind code, a block's and an inline span's alike.
pub const TINT: Color = Color::Rgb(0x26, 0x2B, 0x33);
/// Code's own colour where no grammar colours it.
pub const PLAIN: Color = Color::Rgb(0xC0, 0xC5, 0xCE);

fn syntaxes() -> &'static SyntaxSet {
    static SET: OnceLock<SyntaxSet> = OnceLock::new();
    SET.get_or_init(SyntaxSet::load_defaults_newlines)
}

fn theme() -> &'static Theme {
    static THEME: OnceLock<Theme> = OnceLock::new();
    THEME.get_or_init(|| {
        let mut set = ThemeSet::load_defaults();
        set.themes.remove("base16-ocean.dark").unwrap_or_default()
    })
}

/// `lines` of code in `lang`, each a run of (text, style) pieces on the
/// tint; plain where the language is not known or names none.
pub fn colour(lang: &str, lines: &[String]) -> Vec<Vec<(String, Style)>> {
    let plain = || {
        lines
            .iter()
            .map(|l| vec![(l.clone(), Style::default().fg(PLAIN).bg(TINT))])
            .collect()
    };
    let word = lang.split([',', ' ', '{']).next().unwrap_or("").trim();
    if word.is_empty() {
        return plain();
    }
    let set = syntaxes();
    let Some(syntax) = set.find_syntax_by_token(word) else {
        return plain();
    };
    let mut h = HighlightLines::new(syntax, theme());
    let mut out = Vec::with_capacity(lines.len());
    for l in lines {
        let with_nl = format!("{l}\n");
        let Ok(pieces) = h.highlight_line(&with_nl, set) else {
            return plain();
        };
        out.push(
            pieces
                .into_iter()
                .map(|(t, s)| {
                    let mut style = Style::default()
                        .fg(Color::Rgb(t.foreground.r, t.foreground.g, t.foreground.b))
                        .bg(TINT);
                    if t.font_style.contains(FontStyle::BOLD) {
                        style = style.add_modifier(ratatui::style::Modifier::BOLD);
                    }
                    if t.font_style.contains(FontStyle::ITALIC) {
                        style = style.add_modifier(ratatui::style::Modifier::ITALIC);
                    }
                    (s.trim_end_matches('\n').to_string(), style)
                })
                .filter(|(s, _)| !s.is_empty())
                .collect(),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_known_language_is_coloured_and_an_unknown_one_plain() {
        let lines = vec!["fn main() {}".to_string()];
        let rust = colour("rust", &lines);
        assert_eq!(rust.len(), 1);
        assert!(rust[0].len() > 1, "pieces of several colours");
        let text: String = rust[0].iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(text, "fn main() {}");
        let none = colour("nosuchlang", &lines);
        assert_eq!(none[0].len(), 1);
        assert_eq!(colour("", &lines)[0][0].1.fg, Some(PLAIN));
    }
}
