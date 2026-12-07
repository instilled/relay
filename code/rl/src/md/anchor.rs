//! Where a note stands in a document, and finding it again once the
//! document has changed. A note on whole blocks keeps their source text; a
//! note on a phrase keeps the phrase as drawn (its blocks' `plain` text, one
//! after another). Either keeps some text from before and after it, and the
//! lines it was on: found again by the quote with that text around it, else
//! by the quote alone, the occurrence nearest the lines it was on; else it
//! is nowhere (orphaned).

use super::{Doc, line_no, lines_of};

/// How much text either side of a quote is kept.
pub const CONTEXT: usize = 32;

/// Where a note is drawn: from block `first` to block `last`, and within
/// them, for a phrase, from a character of `first`'s text to one of
/// `last`'s (the end not included).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Anchor {
    pub first: usize,
    pub last: usize,
    pub phrase: Option<(usize, usize)>,
}

/// What a note keeps of where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quote {
    pub quote: String,
    pub phrase: bool,
    pub before: String,
    pub after: String,
    pub lines: (usize, usize),
}

/// The blocks' text, one after another with a newline between, and where
/// each starts in it (bytes).
fn joined(doc: &Doc) -> (String, Vec<usize>) {
    let mut all = String::new();
    let mut starts = Vec::with_capacity(doc.blocks.len());
    for (i, b) in doc.blocks.iter().enumerate() {
        if i > 0 {
            all.push('\n');
        }
        starts.push(all.len());
        all.push_str(&b.plain);
    }
    (all, starts)
}

/// The byte of `s` where its character `n` starts (its end, past them all).
fn byte_of(s: &str, n: usize) -> usize {
    s.char_indices().nth(n).map_or(s.len(), |(i, _)| i)
}

fn tail(s: &str, n: usize) -> String {
    let count = s.chars().count();
    s.chars().skip(count.saturating_sub(n)).collect()
}

fn head(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// What a note on `a` keeps, in `src` as `doc` draws it.
pub fn capture(src: &str, doc: &Doc, a: Anchor) -> Quote {
    let (first, last) = (&doc.blocks[a.first], &doc.blocks[a.last]);
    match a.phrase {
        None => {
            let (s, e) = (first.src.start.min(src.len()), last.src.end.min(src.len()));
            let quote = src[s..e.max(s)].trim_end();
            Quote {
                quote: quote.to_string(),
                phrase: false,
                before: tail(&src[..s], CONTEXT),
                after: head(&src[s + quote.len()..], CONTEXT),
                lines: lines_of(src, &(s..e.max(s))),
            }
        }
        Some((from, to)) => {
            let (all, starts) = joined(doc);
            let s = starts[a.first] + byte_of(&first.plain, from);
            let e = (starts[a.last] + byte_of(&last.plain, to)).max(s);
            Quote {
                quote: all[s..e].to_string(),
                phrase: true,
                before: tail(&all[..s], CONTEXT),
                after: head(&all[e..], CONTEXT),
                lines: (lines_of(src, &first.src).0, lines_of(src, &last.src).1),
            }
        }
    }
}

/// Where `q` is in `src` as `doc` draws it now; none where it is not
/// there any more.
pub fn find(src: &str, doc: &Doc, q: &Quote) -> Option<Anchor> {
    if q.quote.is_empty() {
        return None;
    }
    let (all, starts) = joined(doc);
    let hay = if q.phrase { all.as_str() } else { src };
    let found: Vec<usize> = hay.match_indices(&q.quote).map(|(i, _)| i).collect();
    let near = |at: &[usize]| -> Option<usize> {
        at.iter().copied().min_by_key(|&i| {
            let line = if q.phrase {
                let b = block_of(&starts, i);
                lines_of(src, &doc.blocks[b].src).0
            } else {
                line_no(src, i)
            };
            line.abs_diff(q.lines.0)
        })
    };
    let fits: Vec<usize> = found
        .iter()
        .copied()
        .filter(|&i| hay[..i].ends_with(&q.before) && hay[i + q.quote.len()..].starts_with(&q.after))
        .collect();
    let at = near(&fits).or_else(|| near(&found))?;
    let end = at + q.quote.len();
    if q.phrase {
        let (b1, b2) = (block_of(&starts, at), block_of(&starts, end.saturating_sub(1).max(at)));
        let from = all[starts[b1]..at].chars().count();
        let to = all[starts[b2]..end].chars().count();
        return Some(Anchor {
            first: b1,
            last: b2,
            phrase: Some((from, to)),
        });
    }
    let hit: Vec<usize> = doc
        .blocks
        .iter()
        .enumerate()
        .filter(|(_, b)| b.src.start < end && b.src.end > at)
        .map(|(i, _)| i)
        .collect();
    Some(Anchor {
        first: *hit.first()?,
        last: *hit.last()?,
        phrase: None,
    })
}

/// The block whose text holds byte `at` of the joined text.
fn block_of(starts: &[usize], at: usize) -> usize {
    starts.iter().rposition(|&s| s <= at).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::md::render;

    const DOC: &str =
        "# Plan\n\nWhen the cursor rests on a row, start the attach.\n\n- only Claude rows\n- drop on move\n";

    fn whole(first: usize, last: usize) -> Anchor {
        Anchor {
            first,
            last,
            phrase: None,
        }
    }

    #[test]
    fn a_note_on_blocks_keeps_their_source_and_is_found_where_they_are() {
        let doc = render(DOC, 60);
        let q = capture(DOC, &doc, whole(2, 3));
        assert_eq!(q.quote, "only Claude rows\n- drop on move");
        assert_eq!(q.lines, (5, 6));
        assert!(!q.phrase);
        assert_eq!(find(DOC, &doc, &q), Some(whole(2, 3)));
    }

    #[test]
    fn a_phrase_keeps_its_drawn_text_and_comes_back_highlighted_where_it_was() {
        let doc = render(DOC, 60);
        let a = Anchor {
            first: 1,
            last: 1,
            phrase: Some((9, 15)),
        };
        let q = capture(DOC, &doc, a);
        assert_eq!(q.quote, "cursor");
        assert!(q.phrase);
        assert_eq!(q.before, "Plan\nWhen the ");
        assert_eq!(find(DOC, &doc, &q), Some(a));
    }

    #[test]
    fn after_an_edit_above_a_note_is_found_where_its_text_went() {
        let doc = render(DOC, 60);
        let q = capture(DOC, &doc, whole(1, 1));
        let edited = DOC.replace("# Plan\n", "# Plan\n\nA new paragraph first.\n\n## More\n");
        let now = render(&edited, 60);
        let a = find(&edited, &now, &q).unwrap();
        assert_eq!(
            now.blocks[a.first].plain,
            "When the cursor rests on a row, start the attach."
        );
        // The context changed: still found, by the quote alone.
        let p = capture(
            DOC,
            &doc,
            Anchor {
                first: 1,
                last: 1,
                phrase: Some((9, 15)),
            },
        );
        let a = find(&edited, &now, &p).unwrap();
        assert_eq!(&now.blocks[a.first].plain[9..15], "cursor");
    }

    #[test]
    fn the_occurrence_with_its_context_wins_then_the_one_nearest_its_lines() {
        let src = "a cat\n\nb cat\n\nc cat\n";
        let doc = render(src, 60);
        let mut q = capture(
            src,
            &doc,
            Anchor {
                first: 2,
                last: 2,
                phrase: Some((2, 5)),
            },
        );
        assert_eq!(find(src, &doc, &q).unwrap().first, 2, "by its context");
        q.before = "nothing like it".into();
        q.lines = (3, 3);
        assert_eq!(find(src, &doc, &q).unwrap().first, 1, "the nearest to line 3");
    }

    #[test]
    fn a_note_whose_text_is_gone_is_found_nowhere() {
        let doc = render(DOC, 60);
        let q = capture(DOC, &doc, whole(3, 3));
        let edited = DOC.replace("- drop on move\n", "");
        assert_eq!(find(&edited, &render(&edited, 60), &q), None);
    }
}
