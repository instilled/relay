//! Markdown as the reader draws it (`/open`): lines of styled pieces, each
//! line knowing the block it belongs to, and each block the source bytes it
//! came from (pulldown-cmark's offsets), so a note on a block keeps the
//! lines it is on.
//!
//! A block is what a note can be on: a paragraph, a heading, a list item's
//! own text, a quote's paragraph, a line of code, a table row, a rule. Its
//! `plain` text is what its pieces say, in order; a piece of text carries
//! where in `plain` it starts (`Seg::at`), so a column on screen maps back to
//! a character of the block (a phrase).
//!
//! Pure: text in, lines out.

pub mod anchor;
mod code;

pub use code::TINT;

use crate::tui::theme;
use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use ratatui::style::{Modifier, Style};
use std::collections::HashMap;
use std::ops::Range;
use unicode_width::UnicodeWidthChar;

/// The widest a paragraph is set, however wide the pane.
pub const MOST: usize = 100;
/// The narrowest text is set, however deep it is nested.
const LEAST: usize = 10;

/// A run of text in one style on a line. `at`: where in its block's `plain`
/// its first character is; none for what only decorates (a bullet, a bar, a
/// border).
#[derive(Debug, Clone, PartialEq)]
pub struct Seg {
    pub text: String,
    pub style: Style,
    pub link: Option<String>,
    pub at: Option<usize>,
}

impl Seg {
    fn deco(text: impl Into<String>, style: Style) -> Seg {
        Seg {
            text: text.into(),
            style,
            link: None,
            at: None,
        }
    }

    pub fn width(&self) -> usize {
        self.text.chars().map(cw).sum()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Heading(u8),
    Para,
    Code,
    Row,
    Rule,
}

/// One block: what it is, the source bytes it came from, its text, and the
/// lines it is drawn on.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub kind: Kind,
    pub src: Range<usize>,
    pub plain: String,
    pub lines: Range<usize>,
}

impl Block {
    /// Whether a phrase in it can be picked out: a table row's cells are
    /// laid out apart from its text.
    pub fn phrases(&self) -> bool {
        !matches!(self.kind, Kind::Row | Kind::Rule)
    }
}

/// One line on screen, and the block it is part of: none for a blank, or a
/// table's border.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Line {
    pub segs: Vec<Seg>,
    pub block: Option<usize>,
}

impl Line {
    pub fn text(&self) -> String {
        self.segs.iter().map(|s| s.text.as_str()).collect()
    }
}

/// A heading, for `]` `[` and the outline.
#[derive(Debug, Clone, PartialEq)]
pub struct Heading {
    pub level: u8,
    pub text: String,
    pub block: usize,
}

/// A document as drawn at one width.
#[derive(Debug, Clone, Default)]
pub struct Doc {
    pub lines: Vec<Line>,
    pub blocks: Vec<Block>,
    pub headings: Vec<Heading>,
}

/// `src` drawn for a pane `width` wide: text set to at most `MOST` columns.
pub fn render(src: &str, width: usize) -> Doc {
    let parsed = parse(src);
    layout(&parsed, width.clamp(LEAST, MOST))
}

/// The 1-based line of `src` that byte `at` is on.
pub fn line_no(src: &str, at: usize) -> usize {
    let at = floor(src, at);
    src[..at].matches('\n').count() + 1
}

/// The source lines of `range`, first and last (1-based), its trailing
/// blank left out.
pub fn lines_of(src: &str, range: &Range<usize>) -> (usize, usize) {
    let start = floor(src, range.start);
    let end = floor(src, range.end.max(start));
    let body = src[start..end].trim_end();
    (line_no(src, start), line_no(src, start + body.len()))
}

fn floor(s: &str, mut at: usize) -> usize {
    at = at.min(s.len());
    while !s.is_char_boundary(at) {
        at -= 1;
    }
    at
}

fn cw(c: char) -> usize {
    c.width().unwrap_or(0)
}

/// How wide `s` is drawn.
pub fn width(s: &str) -> usize {
    s.chars().map(cw).sum()
}

impl Doc {
    /// The block a line is part of.
    pub fn block_at(&self, line: usize) -> Option<usize> {
        self.lines.get(line)?.block
    }

    /// The character of its block under column `col` of line `line`: the
    /// nearest one, where the column is in the line's margin or past its
    /// end. None on a line with no text of a block.
    pub fn pos_at(&self, line: usize, col: usize) -> Option<(usize, usize)> {
        let l = self.lines.get(line)?;
        let block = l.block?;
        let mut x = 0;
        let mut first = None;
        let mut last = None;
        for s in &l.segs {
            let w = s.width();
            if let Some(at) = s.at {
                first.get_or_insert(at);
                if col >= x && col < x + w {
                    let mut cx = x;
                    for (i, c) in s.text.chars().enumerate() {
                        cx += cw(c);
                        if col < cx {
                            return Some((block, at + i));
                        }
                    }
                }
                last = Some(at + s.text.chars().count());
                if col < x {
                    return Some((block, at));
                }
            }
            x += w;
        }
        let at = if col >= x { last } else { first };
        at.map(|a| (block, a))
    }

    /// The link under column `col` of line `line`.
    pub fn link_at(&self, line: usize, col: usize) -> Option<&str> {
        let mut x = 0;
        for s in &self.lines.get(line)?.segs {
            let w = s.width();
            if col >= x && col < x + w {
                return s.link.as_deref();
            }
            x += w;
        }
        None
    }
}

/// What the parse makes of a block, before it is laid out at a width.
#[derive(Debug, Clone)]
struct Part {
    kind: Kind,
    src: Range<usize>,
    segs: Vec<Seg>,
    /// What goes before its first line, and before the others: bars and
    /// bullets.
    first: Vec<Seg>,
    rest: Vec<Seg>,
    /// A blank line before it.
    gap: bool,
    /// Its table and row, for a row.
    row: Option<(usize, usize)>,
}

#[derive(Debug, Clone, Default)]
struct Table {
    aligns: Vec<Alignment>,
    rows: Vec<Vec<String>>,
}

#[derive(Debug, Clone, Default)]
struct Parsed {
    parts: Vec<Part>,
    tables: Vec<Table>,
}

enum Ctx {
    Quote,
    List(Option<u64>),
    Item { marker: String, used: bool },
}

struct Open {
    kind: Kind,
    src: Range<usize>,
    segs: Vec<Seg>,
}

struct CodeOpen {
    lang: String,
    lines: Vec<(String, usize)>,
    partial: Option<(String, usize)>,
}

struct TableOpen {
    idx: usize,
    row: Vec<String>,
    cell: Option<String>,
    src: Range<usize>,
}

struct P<'s> {
    src: &'s str,
    out: Parsed,
    ctx: Vec<Ctx>,
    cur: Option<Open>,
    styles: Vec<Style>,
    links: Vec<String>,
    image: Option<String>,
    code: Option<CodeOpen>,
    table: Option<TableOpen>,
    /// Counts the lists that stand on their own (in no other list).
    lists: usize,
    /// The list the last block put out was in, by that count: the next
    /// block in the same one follows it with no blank between.
    in_list: Option<usize>,
}

fn heading_style(level: u8) -> Style {
    let bold = Style::default().add_modifier(Modifier::BOLD);
    match level {
        1 => bold.fg(theme::ACCENT),
        2 => bold.fg(theme::LIVE),
        _ => bold,
    }
}

fn code_style() -> Style {
    Style::default().fg(code::PLAIN).bg(TINT)
}

fn link_style() -> Style {
    Style::default().fg(theme::LIVE).add_modifier(Modifier::UNDERLINED)
}

fn level(l: HeadingLevel) -> u8 {
    match l {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

/// The bullet for a list this deep.
fn bullet(depth: usize) -> &'static str {
    ["• ", "◦ ", "▪ "][depth.saturating_sub(1) % 3]
}

fn parse(src: &str) -> Parsed {
    let opts = Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS | Options::ENABLE_STRIKETHROUGH;
    let mut p = P {
        src,
        out: Parsed::default(),
        ctx: Vec::new(),
        cur: None,
        styles: Vec::new(),
        links: Vec::new(),
        image: None,
        code: None,
        table: None,
        lists: 0,
        in_list: None,
    };
    for (ev, range) in Parser::new_ext(src, opts).into_offset_iter() {
        p.event(ev, range);
    }
    p.flush();
    p.out
}

impl P<'_> {
    fn style(&self) -> Style {
        self.styles.iter().fold(Style::default(), |a, s| a.patch(*s))
    }

    fn event(&mut self, ev: Event, r: Range<usize>) {
        match ev {
            Event::Start(tag) => self.start(tag, r),
            Event::End(tag) => self.end(tag, r),
            Event::Text(t) => self.text(&t, r, None),
            Event::Code(t) => {
                if let Some(c) = self.table.as_mut().and_then(|t| t.cell.as_mut()) {
                    c.push_str(&t);
                } else {
                    self.text(&t, r, Some(self.style().patch(code_style())));
                }
            }
            Event::SoftBreak => self.text(" ", r, None),
            Event::HardBreak => self.text("\n", r, None),
            Event::Html(t) | Event::InlineHtml(t) => {
                let t = t.trim_end_matches('\n').to_string();
                self.text(&t, r, Some(theme::dim()));
            }
            Event::InlineMath(t) | Event::DisplayMath(t) => self.text(&t, r, None),
            Event::FootnoteReference(t) => self.text(&format!("[^{t}]"), r, None),
            Event::TaskListMarker(done) => {
                if let Some(Ctx::Item { marker, .. }) = self.ctx.last_mut() {
                    *marker = if done { "☑ " } else { "☐ " }.to_string();
                }
            }
            Event::Rule => {
                self.flush();
                self.emit(Kind::Rule, r, Vec::new(), None);
            }
        }
    }

    fn start(&mut self, tag: Tag, r: Range<usize>) {
        match tag {
            Tag::Paragraph => {
                self.flush();
                self.open(Kind::Para, r);
            }
            Tag::Heading { level: l, .. } => {
                self.flush();
                let l = level(l);
                self.open(Kind::Heading(l), r);
                self.styles.push(heading_style(l));
            }
            Tag::BlockQuote(_) => {
                self.flush();
                self.ctx.push(Ctx::Quote);
            }
            Tag::CodeBlock(k) => {
                self.flush();
                let lang = match k {
                    CodeBlockKind::Fenced(l) => l.to_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                self.code = Some(CodeOpen {
                    lang,
                    lines: Vec::new(),
                    partial: None,
                });
            }
            Tag::HtmlBlock => self.flush(),
            Tag::List(n) => {
                self.flush();
                if !self.ctx.iter().any(|c| matches!(c, Ctx::List(_))) {
                    self.lists += 1;
                }
                self.ctx.push(Ctx::List(n));
            }
            Tag::Item => {
                self.flush();
                let depth = self.ctx.iter().filter(|c| matches!(c, Ctx::List(_))).count();
                let marker = match self.ctx.iter_mut().rev().find(|c| matches!(c, Ctx::List(_))) {
                    Some(Ctx::List(Some(n))) => {
                        let m = format!("{n}. ");
                        *n += 1;
                        m
                    }
                    _ => bullet(depth).to_string(),
                };
                self.ctx.push(Ctx::Item { marker, used: false });
            }
            Tag::Table(aligns) => {
                self.flush();
                self.out.tables.push(Table {
                    aligns,
                    rows: Vec::new(),
                });
                self.table = Some(TableOpen {
                    idx: self.out.tables.len() - 1,
                    row: Vec::new(),
                    cell: None,
                    src: r,
                });
            }
            Tag::TableHead | Tag::TableRow => {
                if let Some(t) = self.table.as_mut() {
                    t.row.clear();
                    t.src = r;
                }
            }
            Tag::TableCell => {
                if let Some(t) = self.table.as_mut() {
                    t.cell = Some(String::new());
                }
            }
            Tag::Emphasis => self.styles.push(Style::default().add_modifier(Modifier::ITALIC)),
            Tag::Strong => self.styles.push(Style::default().add_modifier(Modifier::BOLD)),
            Tag::Strikethrough => self.styles.push(Style::default().add_modifier(Modifier::CROSSED_OUT)),
            Tag::Link { dest_url, .. } => {
                self.styles.push(link_style());
                self.links.push(dest_url.to_string());
            }
            Tag::Image { .. } => self.image = Some(String::new()),
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd, r: Range<usize>) {
        match tag {
            TagEnd::Paragraph | TagEnd::HtmlBlock => self.flush(),
            TagEnd::Heading(_) => {
                self.styles.pop();
                self.flush();
            }
            TagEnd::BlockQuote(_) | TagEnd::List(_) | TagEnd::Item => {
                self.flush();
                self.ctx.pop();
            }
            TagEnd::CodeBlock => self.end_code(),
            TagEnd::TableCell => {
                if let Some(t) = self.table.as_mut()
                    && let Some(c) = t.cell.take()
                {
                    t.row.push(c.trim().to_string());
                }
            }
            TagEnd::TableHead | TagEnd::TableRow => {
                let Some(t) = self.table.as_mut() else { return };
                let row = std::mem::take(&mut t.row);
                let (idx, src) = (t.idx, t.src.clone());
                let n = self.out.tables[idx].rows.len();
                self.out.tables[idx].rows.push(row);
                self.emit(Kind::Row, src, Vec::new(), Some((idx, n)));
            }
            TagEnd::Table => self.table = None,
            TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => {
                self.styles.pop();
            }
            TagEnd::Link => {
                self.styles.pop();
                self.links.pop();
            }
            TagEnd::Image => {
                let alt = self.image.take().unwrap_or_default();
                let t = if alt.is_empty() {
                    "[image]".to_string()
                } else {
                    format!("[image: {alt}]")
                };
                self.text(&t, r, Some(theme::dim()));
            }
            _ => {}
        }
    }

    fn open(&mut self, kind: Kind, r: Range<usize>) {
        self.cur = Some(Open {
            kind,
            src: r,
            segs: Vec::new(),
        });
    }

    /// Text at `r`, in the style in force or `style`.
    fn text(&mut self, t: &str, r: Range<usize>, style: Option<Style>) {
        if let Some(alt) = self.image.as_mut() {
            alt.push_str(t);
            return;
        }
        if let Some(code) = self.code.as_mut() {
            let exact = self.src.get(r.clone()) == Some(t);
            let mut off = 0;
            for piece in t.split_inclusive('\n') {
                let at = if exact { r.start + off } else { r.start };
                off += piece.len();
                let (p, _) = code.partial.get_or_insert_with(|| (String::new(), at));
                p.push_str(piece.trim_end_matches('\n'));
                if piece.ends_with('\n')
                    && let Some(done) = code.partial.take()
                {
                    code.lines.push(done);
                }
            }
            return;
        }
        if let Some(c) = self.table.as_mut().and_then(|t| t.cell.as_mut()) {
            c.push_str(t);
            return;
        }
        if self.cur.is_none() {
            self.open(Kind::Para, r.clone());
        }
        let style = style.unwrap_or_else(|| self.style());
        let link = self.links.last().cloned();
        let Some(cur) = self.cur.as_mut() else { return };
        cur.src.start = cur.src.start.min(r.start);
        cur.src.end = cur.src.end.max(r.end);
        match cur.segs.last_mut() {
            Some(last) if last.style == style && last.link == link => last.text.push_str(t),
            _ => cur.segs.push(Seg {
                text: t.to_string(),
                style,
                link,
                at: None,
            }),
        }
    }

    fn end_code(&mut self) {
        let Some(mut code) = self.code.take() else { return };
        if let Some(p) = code.partial.take()
            && !p.0.is_empty()
        {
            code.lines.push(p);
        }
        if code.lines.is_empty() {
            code.lines.push((String::new(), 0));
        }
        let texts: Vec<String> = code.lines.iter().map(|(t, _)| t.clone()).collect();
        let coloured = code::colour(&code.lang, &texts);
        for (i, ((text, at), pieces)) in code.lines.iter().zip(coloured).enumerate() {
            let segs = pieces
                .into_iter()
                .map(|(t, style)| Seg {
                    text: t,
                    style,
                    link: None,
                    at: None,
                })
                .collect();
            self.emit(Kind::Code, *at..at + text.len(), segs, None);
            // A code block's lines follow each other.
            if i > 0
                && let Some(last) = self.out.parts.last_mut()
            {
                last.gap = false;
            }
        }
    }

    /// The block being gathered, put out where it says anything.
    fn flush(&mut self) {
        let Some(mut cur) = self.cur.take() else { return };
        // A block ends at its text: trailing breaks and spaces go.
        while let Some(last) = cur.segs.last_mut() {
            let t = last.text.trim_end().to_string();
            if t.is_empty() {
                cur.segs.pop();
            } else {
                last.text = t;
                break;
            }
        }
        if cur.segs.is_empty() {
            return;
        }
        self.emit(cur.kind, cur.src, cur.segs, None);
    }

    fn emit(&mut self, kind: Kind, src: Range<usize>, segs: Vec<Seg>, row: Option<(usize, usize)>) {
        let bar = theme::dim();
        let (mut first, mut rest) = (Vec::new(), Vec::new());
        for c in &self.ctx {
            match c {
                Ctx::Quote => {
                    first.push(Seg::deco("▍ ", bar));
                    rest.push(Seg::deco("▍ ", bar));
                }
                Ctx::List(_) => {}
                Ctx::Item { marker, used } => {
                    let pad = " ".repeat(width(marker));
                    if *used {
                        first.push(Seg::deco(pad.clone(), Style::default()));
                    } else {
                        first.push(Seg::deco(marker.clone(), theme::accent()));
                    }
                    rest.push(Seg::deco(pad, Style::default()));
                }
            }
        }
        for c in self.ctx.iter_mut() {
            if let Ctx::Item { used, .. } = c {
                *used = true;
            }
        }
        let in_list = self.ctx.iter().any(|c| matches!(c, Ctx::List(_))).then_some(self.lists);
        let follows_row = row.is_some_and(|(_, n)| n > 0);
        let same_list = in_list.is_some() && in_list == self.in_list;
        let gap = !(self.out.parts.is_empty() || same_list || follows_row);
        self.in_list = in_list;
        self.out.parts.push(Part {
            kind,
            src,
            segs,
            first,
            rest,
            gap,
            row,
        });
    }
}

/// `segs` broken into lines `width` wide at spaces (a word longer than the
/// line is cut), and at the newlines in them; each piece of text says where
/// in their text it starts.
fn wrap(segs: &[Seg], width: usize) -> Vec<Vec<Seg>> {
    let width = width.max(1);
    let mut chars: Vec<(char, usize, usize)> = Vec::new();
    let mut n = 0;
    for (i, s) in segs.iter().enumerate() {
        for c in s.text.chars() {
            chars.push((c, i, n));
            n += 1;
        }
    }
    let mut out = Vec::new();
    for hard in chars.split(|(c, _, _)| *c == '\n') {
        if hard.is_empty() {
            out.push(Vec::new());
            continue;
        }
        let mut line: Vec<(char, usize, usize)> = Vec::new();
        let mut lw = 0;
        let mut i = 0;
        while i < hard.len() {
            // A word, and the spaces after it.
            let mut j = i;
            while j < hard.len() && hard[j].0 == ' ' && j == i {
                j += 1;
            }
            while j < hard.len() && hard[j].0 != ' ' {
                j += 1;
            }
            let word_end = j;
            while j < hard.len() && hard[j].0 == ' ' {
                j += 1;
            }
            let ww: usize = hard[i..word_end].iter().map(|c| cw(c.0)).sum();
            if lw + ww <= width {
                line.extend_from_slice(&hard[i..j]);
                lw += hard[i..j].iter().map(|c| cw(c.0)).sum::<usize>();
                i = j;
            } else if !line.is_empty() {
                out.push(group(segs, &line));
                line.clear();
                lw = 0;
            } else {
                // Longer than the line: cut where it fills it.
                let mut k = i;
                let mut w = 0;
                while k < word_end && (w + cw(hard[k].0) <= width || k == i) {
                    w += cw(hard[k].0);
                    k += 1;
                }
                out.push(group(segs, &hard[i..k]));
                i = k;
            }
        }
        if !line.is_empty() {
            out.push(group(segs, &line));
        }
    }
    out
}

/// Characters back into pieces of their own style, trailing spaces left
/// off.
fn group(segs: &[Seg], chars: &[(char, usize, usize)]) -> Vec<Seg> {
    let end = chars.iter().rposition(|c| c.0 != ' ').map_or(0, |i| i + 1);
    let mut out: Vec<Seg> = Vec::new();
    let mut prev: Option<(usize, usize)> = None;
    for &(c, i, at) in &chars[..end] {
        match out.last_mut() {
            Some(last) if prev.is_some_and(|(pi, pa)| pi == i && pa + 1 == at) => last.text.push(c),
            _ => out.push(Seg {
                text: c.to_string(),
                style: segs[i].style,
                link: segs[i].link.clone(),
                at: Some(at),
            }),
        }
        prev = Some((i, at));
    }
    out
}

/// Plain text broken into lines `width` wide.
fn wrap_plain(text: &str, width: usize) -> Vec<String> {
    let seg = [Seg::deco(text, Style::default())];
    let lines: Vec<String> = wrap(&seg, width)
        .into_iter()
        .map(|l| l.iter().map(|s| s.text.as_str()).collect())
        .collect();
    if lines.is_empty() { vec![String::new()] } else { lines }
}

/// How wide each column of `rows` is drawn, the borders and padding taking
/// what they need of `room`: as wide as its widest cell, the widest given up
/// first where they do not fit.
fn col_widths(rows: &[Vec<String>], room: usize) -> Vec<usize> {
    let n = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut w = vec![1usize; n];
    for r in rows {
        for (i, c) in r.iter().enumerate() {
            w[i] = w[i].max(width(c));
        }
    }
    let budget = room.saturating_sub(n * 3 + 1);
    while w.iter().sum::<usize>() > budget {
        let Some((i, &most)) = w.iter().enumerate().max_by_key(|(_, v)| **v) else {
            break;
        };
        if most <= 3 {
            break;
        }
        w[i] -= 1;
    }
    w
}

fn border(widths: &[usize], l: &str, m: &str, r: &str) -> String {
    let inner: Vec<String> = widths.iter().map(|w| "─".repeat(w + 2)).collect();
    format!("{l}{}{r}", inner.join(m))
}

fn pad(s: &str, w: usize, a: Alignment) -> String {
    let left = w.saturating_sub(width(s));
    match a {
        Alignment::Right => format!("{}{s}", " ".repeat(left)),
        Alignment::Center => format!("{}{s}{}", " ".repeat(left / 2), " ".repeat(left - left / 2)),
        _ => format!("{s}{}", " ".repeat(left)),
    }
}

fn layout(p: &Parsed, w: usize) -> Doc {
    let mut doc = Doc::default();
    let mut widths: HashMap<usize, Vec<usize>> = HashMap::new();
    let dim = theme::dim();
    for part in &p.parts {
        if part.gap {
            doc.lines.push(Line::default());
        }
        let b = doc.blocks.len();
        let pw: usize = part.first.iter().map(Seg::width).sum();
        let room = w.saturating_sub(pw).max(LEAST);
        let plain: String;
        let start;
        match part.kind {
            Kind::Rule => {
                start = doc.lines.len();
                plain = String::new();
                let mut segs = part.first.clone();
                segs.push(Seg::deco("─".repeat(room), dim));
                doc.lines.push(Line { segs, block: Some(b) });
            }
            Kind::Code => {
                start = doc.lines.len();
                plain = part.segs.iter().map(|s| s.text.as_str()).collect();
                let mut segs = part.first.clone();
                segs.push(Seg::deco(" ", Style::default().bg(TINT)));
                let mut left = room.saturating_sub(2);
                let mut at = 0;
                for s in &part.segs {
                    let mut t = String::new();
                    for c in s.text.chars() {
                        if cw(c) > left {
                            left = 0;
                            break;
                        }
                        left -= cw(c);
                        t.push(c);
                    }
                    let n = s.text.chars().count();
                    if !t.is_empty() {
                        segs.push(Seg {
                            text: t,
                            style: s.style,
                            link: None,
                            at: Some(at),
                        });
                    }
                    at += n;
                }
                segs.push(Seg::deco(" ".repeat(left + 1), Style::default().bg(TINT)));
                doc.lines.push(Line { segs, block: Some(b) });
            }
            Kind::Row => {
                let (ti, ri) = part.row.unwrap_or_default();
                let table = &p.tables[ti];
                let cols = widths
                    .entry(ti)
                    .or_insert_with(|| col_widths(&table.rows, room))
                    .clone();
                let row = &table.rows[ri];
                if ri == 0 {
                    let mut segs = part.first.clone();
                    segs.push(Seg::deco(border(&cols, "┌", "┬", "┐"), dim));
                    doc.lines.push(Line { segs, block: None });
                }
                start = doc.lines.len();
                plain = row.join(" │ ");
                let cells: Vec<Vec<String>> = cols
                    .iter()
                    .enumerate()
                    .map(|(i, cw)| wrap_plain(row.get(i).map_or("", String::as_str), *cw))
                    .collect();
                let h = cells.iter().map(Vec::len).max().unwrap_or(1);
                let style = if ri == 0 {
                    Style::default().add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                };
                for k in 0..h {
                    let mut segs = if k == 0 { part.first.clone() } else { part.rest.clone() };
                    segs.push(Seg::deco("│", dim));
                    for (i, c) in cols.iter().enumerate() {
                        let a = table.aligns.get(i).copied().unwrap_or(Alignment::None);
                        let text = cells[i].get(k).map_or("", String::as_str);
                        segs.push(Seg::deco(format!(" {} ", pad(text, *c, a)), style));
                        segs.push(Seg::deco("│", dim));
                    }
                    doc.lines.push(Line { segs, block: Some(b) });
                }
                let end = doc.lines.len();
                let last = ri + 1 == table.rows.len();
                if ri == 0 || last {
                    let mut segs = part.rest.clone();
                    let (l, m, r) = if last {
                        ("└", "┴", "┘")
                    } else {
                        ("├", "┼", "┤")
                    };
                    segs.push(Seg::deco(border(&cols, l, m, r), dim));
                    doc.lines.push(Line { segs, block: None });
                }
                doc.blocks.push(Block {
                    kind: part.kind,
                    src: part.src.clone(),
                    plain,
                    lines: start..end,
                });
                continue;
            }
            Kind::Heading(_) | Kind::Para => {
                start = doc.lines.len();
                plain = part.segs.iter().map(|s| s.text.as_str()).collect();
                let wrapped = wrap(&part.segs, room);
                let mut widest = 0;
                for (i, l) in wrapped.into_iter().enumerate() {
                    let mut segs = if i == 0 { part.first.clone() } else { part.rest.clone() };
                    widest = widest.max(l.iter().map(Seg::width).sum());
                    segs.extend(l);
                    doc.lines.push(Line { segs, block: Some(b) });
                }
                if let Kind::Heading(level @ (1 | 2)) = part.kind {
                    let mut segs = part.rest.clone();
                    let rule = if level == 1 { "═" } else { "─" };
                    segs.push(Seg::deco(rule.repeat(widest.min(room)), heading_style(level)));
                    doc.lines.push(Line { segs, block: Some(b) });
                }
                if let Kind::Heading(level) = part.kind {
                    doc.headings.push(Heading {
                        level,
                        text: plain.clone(),
                        block: b,
                    });
                }
            }
        }
        doc.blocks.push(Block {
            kind: part.kind,
            src: part.src.clone(),
            plain,
            lines: start..doc.lines.len(),
        });
    }
    doc
}

#[cfg(test)]
mod tests;
