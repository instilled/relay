use super::*;

fn texts(doc: &Doc) -> Vec<String> {
    doc.lines.iter().map(|l| l.text().trim_end().to_string()).collect()
}

#[test]
fn headings_stand_bold_and_coloured_with_a_rule_under_the_first_two_levels() {
    let doc = render("# Title\n\n## Part\n\n### Small\n", 60);
    assert_eq!(texts(&doc), ["Title", "═════", "", "Part", "────", "", "Small"]);
    let title = &doc.lines[0].segs[0];
    assert!(title.style.add_modifier.contains(Modifier::BOLD));
    assert_eq!(title.style.fg, Some(theme::ACCENT));
    assert_eq!(doc.headings.len(), 3);
    assert_eq!(doc.headings[1].text, "Part");
    assert_eq!(doc.headings[1].level, 2);
    // The rule is part of its heading's block.
    assert_eq!(doc.blocks[0].lines, 0..2);
}

#[test]
fn a_paragraph_wraps_at_spaces_to_the_width_and_never_wider_than_the_most() {
    let doc = render("one two three four five six seven", 14);
    assert_eq!(texts(&doc), ["one two three", "four five six", "seven"]);
    let long = "word ".repeat(60);
    let doc = render(&long, 300);
    assert!(doc.lines.iter().all(|l| width(&l.text()) <= MOST));
    // A word longer than the line is cut.
    let doc = render("abcdefghijklmnopqrstuvwxyz", 10);
    assert_eq!(texts(&doc), ["abcdefghij", "klmnopqrst", "uvwxyz"]);
}

#[test]
fn bold_italic_strike_and_inline_code_keep_their_styles() {
    let doc = render("a **b** *c* ~~d~~ `e`", 40);
    let segs = &doc.lines[0].segs;
    let by = |t: &str| segs.iter().find(|s| s.text == t).unwrap().style;
    assert!(by("b").add_modifier.contains(Modifier::BOLD));
    assert!(by("c").add_modifier.contains(Modifier::ITALIC));
    assert!(by("d").add_modifier.contains(Modifier::CROSSED_OUT));
    assert_eq!(by("e").bg, Some(TINT));
    assert_eq!(doc.blocks[0].plain, "a b c d e");
}

#[test]
fn lists_nest_number_and_tick_and_each_item_is_a_block() {
    let src = "- one\n- two\n  - inner\n\n1. first\n2. second\n\n- [ ] todo\n- [x] done\n";
    let doc = render(src, 40);
    assert_eq!(
        texts(&doc),
        [
            "• one",
            "• two",
            "  ◦ inner",
            "",
            "1. first",
            "2. second",
            "",
            "☐ todo",
            "☑ done"
        ]
    );
    let plains: Vec<&str> = doc.blocks.iter().map(|b| b.plain.as_str()).collect();
    assert_eq!(plains, ["one", "two", "inner", "first", "second", "todo", "done"]);
    // A wrapped item hangs under its text.
    let doc = render("- alpha beta gamma", 12);
    assert_eq!(texts(&doc), ["• alpha beta", "  gamma"]);
}

#[test]
fn a_quote_has_a_bar_on_every_line_and_its_paragraphs_are_blocks() {
    let doc = render("> one two three\n>\n> four\n", 12);
    assert_eq!(texts(&doc), ["▍ one two", "▍ three", "", "▍ four"]);
    assert_eq!(doc.blocks.len(), 2);
}

#[test]
fn code_is_tinted_clipped_not_wrapped_and_each_line_a_block() {
    let src = "```rust\nfn main() {}\nlet a_very_long_name = 1;\n```\n";
    let doc = render(src, 16);
    assert_eq!(doc.blocks.len(), 2);
    assert!(doc.blocks.iter().all(|b| b.kind == Kind::Code));
    assert_eq!(doc.blocks[1].plain, "let a_very_long_name = 1;");
    for l in &doc.lines {
        assert_eq!(width(&l.text()), 16, "{:?}", l.text());
        assert!(l.segs.iter().all(|s| s.style.bg == Some(TINT)));
    }
    assert!(doc.lines[0].segs.len() > 3, "coloured by its grammar");
    // Its lines are the source's.
    assert_eq!(lines_of(src, &doc.blocks[1].src), (3, 3));
}

#[test]
fn a_table_is_boxed_and_its_cells_shrink_to_fit() {
    let src = "| a | b |\n|---|--:|\n| one | 2 |\n| three | 40 |\n";
    let doc = render(src, 40);
    assert_eq!(
        texts(&doc),
        [
            "┌───────┬────┐",
            "│ a     │  b │",
            "├───────┼────┤",
            "│ one   │  2 │",
            "│ three │ 40 │",
            "└───────┴────┘"
        ]
    );
    assert_eq!(doc.blocks.len(), 3, "a block a row");
    assert_eq!(doc.blocks[1].lines, 3..4);
    let wide = "| aaaa bbbb cccc dddd | x |\n|---|---|\n| y | z |\n";
    let doc = render(wide, 16);
    assert!(doc.lines.iter().all(|l| width(&l.text()) <= 16), "{:?}", texts(&doc));
    assert!(doc.lines.len() > 5, "the wide cell wraps: {:?}", texts(&doc));
}

#[test]
fn links_images_and_rules() {
    let doc = render("see [the docs](https://x.y) ![a cat](cat.png)\n\n---\n", 60);
    assert_eq!(texts(&doc)[0], "see the docs [image: a cat]");
    let link = doc.lines[0].segs.iter().find(|s| s.text == "the docs").unwrap();
    assert_eq!(link.link.as_deref(), Some("https://x.y"));
    assert!(link.style.add_modifier.contains(Modifier::UNDERLINED));
    assert_eq!(doc.link_at(0, 5), Some("https://x.y"));
    assert_eq!(doc.link_at(0, 1), None);
    assert!(texts(&doc)[2].starts_with("────"));
}

#[test]
fn each_block_knows_its_source_lines() {
    let src = "# Head\n\nfirst line\nsecond line\n\n- item\n";
    let doc = render(src, 60);
    let lines: Vec<(usize, usize)> = doc.blocks.iter().map(|b| lines_of(src, &b.src)).collect();
    assert_eq!(lines, [(1, 1), (3, 4), (6, 6)]);
    assert_eq!(doc.block_at(0), Some(0));
    assert_eq!(doc.block_at(2), None, "the blank between");
}

#[test]
fn a_column_maps_back_to_the_character_of_its_block() {
    let doc = render("- alpha beta gamma", 12);
    // `  gamma`: the bullet's room is the margin.
    assert_eq!(doc.pos_at(1, 2), Some((0, 11)));
    assert_eq!(doc.pos_at(1, 3), Some((0, 12)));
    assert_eq!(doc.pos_at(1, 0), Some((0, 11)), "the margin: its first");
    assert_eq!(doc.pos_at(1, 50), Some((0, 16)), "past the end: its end");
    assert_eq!(&doc.blocks[0].plain[11..16], "gamma");
}
