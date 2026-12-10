//! Topics: one word a session is filed under, whatever its project or state.
//! The rules for a topic's name and for `topic:<name>` typed on a line.

/// A topic's name: one word of letters, digits, `-`, `_` and `.`.
pub fn valid(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// A line without its `topic:<name>` words, and the last valid name found.
/// The spacing where a word stood is closed up; the rest is as typed. A word
/// `topic:` alone, or with a name that is not valid, stays text. A `/` line
/// is a command and comes back unchanged.
pub fn take(line: &str) -> (String, Option<String>) {
    if line.trim_start().starts_with('/') {
        return (line.to_string(), None);
    }
    let mut out = String::with_capacity(line.len());
    let mut found = None;
    let mut rest = line;
    let mut held = "";
    while !rest.is_empty() {
        let space = rest.len() - rest.trim_start().len();
        let (gap, word_on) = rest.split_at(space);
        let end = word_on.find(char::is_whitespace).unwrap_or(word_on.len());
        let (word, after) = word_on.split_at(end);
        match word.strip_prefix("topic:").filter(|n| valid(n)) {
            Some(name) => {
                found = Some(name.to_string());
                // Of the gaps around the removed words, the longest stays.
                if held.len() < gap.len() {
                    held = gap;
                }
                rest = after;
            }
            None => {
                out.push_str(if held.len() > gap.len() && !out.is_empty() {
                    held
                } else {
                    gap
                });
                held = "";
                out.push_str(word);
                rest = after;
            }
        }
    }
    if found.is_none() {
        return (line.to_string(), None);
    }
    (out.trim().to_string(), found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_one_word() {
        assert!(valid("billing") && valid("q4-launch") && valid("v1.2_x"));
        assert!(!valid("") && !valid("a b") && !valid("a/b"));
    }

    #[test]
    fn take_lifts_the_word_off_the_line() {
        assert_eq!(
            take("topic:billing agy do this"),
            ("agy do this".into(), Some("billing".into()))
        );
        assert_eq!(
            take("agy do this topic:billing"),
            ("agy do this".into(), Some("billing".into()))
        );
        assert_eq!(
            take("agy do topic:billing this"),
            ("agy do this".into(), Some("billing".into()))
        );
        assert_eq!(
            take("a topic:x\n\nb"),
            ("a\n\nb".into(), Some("x".into())),
            "the longer gap stays"
        );
        assert!(!valid("é"));
        assert_eq!(take("agy topic:a topic:b x"), ("agy x".into(), Some("b".into())));
    }

    #[test]
    fn take_leaves_what_is_not_a_topic() {
        assert_eq!(
            take("claude why does topic: lag"),
            ("claude why does topic: lag".into(), None)
        );
        assert_eq!(take("claude topic:a/b"), ("claude topic:a/b".into(), None));
        assert_eq!(
            take("/rename x topic:billing"),
            ("/rename x topic:billing".into(), None)
        );
    }
}
