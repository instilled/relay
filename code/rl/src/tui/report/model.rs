//! The report screen's state: which issue is shown (the bug, or one of
//! the harness changes not yet reported; `tab` between them), the row the
//! keys are on, and the bug's title and description as you made them.
//! Keys change it; posting and your editor are effects its driver runs.

use crate::drift::Event;
use crate::report::Issue;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// A harness change not yet reported, and the open issue that reports
/// the same already, where `gh` found one.
#[derive(Debug, Clone)]
pub struct Change {
    pub event: Event,
    pub existing: Option<(u64, String)>,
}

/// A row the keys can be on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    Title,
    Description,
    Doctor,
    Post,
}

/// The rows of the bug; a harness change has only the last two (it says
/// what it says already).
const BUG_ROWS: &[Row] = &[Row::Title, Row::Description, Row::Doctor, Row::Post];
const CHANGE_ROWS: &[Row] = &[Row::Doctor, Row::Post];

/// What a key asks of the driver.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// The description in your editor.
    Edit,
    /// The issue shown, posted.
    Post,
}

#[derive(Debug)]
pub struct Report {
    pub changes: Vec<Change>,
    /// 0: the bug; else the change `tab - 1`.
    pub tab: usize,
    pub row: Row,
    pub title: String,
    /// The caret in the title, in chars.
    pub caret: usize,
    pub description: String,
    /// What `rl doctor` says, home written `~`.
    pub doctor: String,
    /// Whether it goes with the issue.
    pub with_doctor: bool,
    /// `gh` is set up: posting posts; else it gives a link.
    pub gh: bool,
    /// The preview's first line shown.
    pub scroll: usize,
    /// A word for you, under the rows, until the next key.
    pub said: Option<String>,
    /// What was posted, said once it is over.
    pub done: Vec<String>,
    pub ended: bool,
}

impl Report {
    /// The screen for `words` (the bug's title; none: the first change
    /// shown, where there is one).
    pub fn new(words: Option<String>, changes: Vec<Change>, doctor: String, with_doctor: bool, gh: bool) -> Report {
        let tab = usize::from(words.is_none() && !changes.is_empty());
        let title = words.unwrap_or_default().trim().to_string();
        let mut r = Report {
            changes,
            tab,
            row: Row::Title,
            caret: title.chars().count(),
            description: crate::report::description(&title),
            title,
            doctor,
            with_doctor,
            gh,
            scroll: 0,
            said: None,
            done: Vec::new(),
            ended: false,
        };
        r.row = r.first_row();
        r
    }

    pub fn on_bug(&self) -> bool {
        self.tab == 0
    }

    /// The change shown, where it is one.
    pub fn change(&self) -> Option<&Change> {
        self.tab.checked_sub(1).and_then(|i| self.changes.get(i))
    }

    pub fn rows(&self) -> &'static [Row] {
        if self.on_bug() { BUG_ROWS } else { CHANGE_ROWS }
    }

    /// Where the keys start on a tab: the bug's title while it has none,
    /// else posting.
    fn first_row(&self) -> Row {
        if self.on_bug() && self.title.trim().is_empty() {
            Row::Title
        } else {
            Row::Post
        }
    }

    /// The tabs' names: `bug`, then each change's harness and version.
    pub fn tabs(&self) -> Vec<String> {
        std::iter::once("bug".to_string())
            .chain(self.changes.iter().map(|c| c.event.harness_version()))
            .collect()
    }

    /// What posting would send now.
    pub fn issue(&self) -> Issue {
        let doctor = self.with_doctor.then_some(self.doctor.as_str());
        match self.change() {
            Some(c) => Issue::change(&c.event, c.existing.as_ref(), doctor),
            None => Issue::bug(&self.title, &self.description, doctor),
        }
    }

    /// What the post row says it does.
    pub fn post_label(&self) -> String {
        match (self.issue(), self.gh) {
            (Issue::Comment { number, .. }, _) => format!("Add a comment to #{number}"),
            (Issue::New { .. }, true) => format!("Post to {}", crate::report::repo()),
            (Issue::New { .. }, false) => "Make a link to post it (gh is not set up)".into(),
        }
    }

    fn switch(&mut self, by: isize) {
        let n = self.changes.len() as isize + 1;
        self.tab = (self.tab as isize + by).rem_euclid(n) as usize;
        self.scroll = 0;
        self.row = self.first_row();
    }

    fn step(&mut self, by: isize) {
        let rows = self.rows();
        let at = rows.iter().position(|r| *r == self.row).unwrap_or(0) as isize;
        self.row = rows[(at + by).clamp(0, rows.len() as isize - 1) as usize];
    }

    /// `k`: what it asks of the driver, if anything.
    pub fn key(&mut self, k: KeyEvent) -> Option<Effect> {
        self.said = None;
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match k.code {
            KeyCode::Char('c') if ctrl => self.ended = true,
            KeyCode::Esc => self.ended = true,
            KeyCode::Tab => self.switch(1),
            KeyCode::BackTab => self.switch(-1),
            KeyCode::Up => self.step(-1),
            KeyCode::Down => self.step(1),
            KeyCode::PageDown => self.scroll += 10,
            KeyCode::PageUp => self.scroll = self.scroll.saturating_sub(10),
            _ => return self.on_row(k, ctrl),
        }
        None
    }

    fn on_row(&mut self, k: KeyEvent, ctrl: bool) -> Option<Effect> {
        let was = self.title.clone();
        let effect = self.on_row_keyed(k, ctrl);
        // Until you edit it, the description says what the title says.
        if self.title != was && self.description == crate::report::description(&was) {
            self.description = crate::report::description(&self.title);
        }
        effect
    }

    fn on_row_keyed(&mut self, k: KeyEvent, ctrl: bool) -> Option<Effect> {
        match (self.row, k.code) {
            (Row::Title, KeyCode::Enter) => self.step(1),
            (Row::Title, KeyCode::Char(c)) if !ctrl => {
                let at = self.byte(self.caret);
                self.title.insert(at, c);
                self.caret += 1;
            }
            (Row::Title, KeyCode::Backspace) if self.caret > 0 => {
                self.caret -= 1;
                let at = self.byte(self.caret);
                self.title.remove(at);
            }
            (Row::Title, KeyCode::Delete) if self.caret < self.title.chars().count() => {
                let at = self.byte(self.caret);
                self.title.remove(at);
            }
            (Row::Title, KeyCode::Left) => self.caret = self.caret.saturating_sub(1),
            (Row::Title, KeyCode::Right) => self.caret = (self.caret + 1).min(self.title.chars().count()),
            (Row::Title, KeyCode::Home) => self.caret = 0,
            (Row::Title, KeyCode::End) => self.caret = self.title.chars().count(),
            (Row::Description, KeyCode::Enter | KeyCode::Char('e')) => return Some(Effect::Edit),
            (Row::Doctor, KeyCode::Enter | KeyCode::Char(' ')) => self.with_doctor = !self.with_doctor,
            (Row::Post, KeyCode::Enter) => {
                if self.on_bug() && self.title.trim().is_empty() {
                    self.row = Row::Title;
                    self.said = Some("a title first: what went wrong".into());
                    return None;
                }
                return Some(Effect::Post);
            }
            _ => {}
        }
        None
    }

    /// The byte at char `i` of the title.
    fn byte(&self, i: usize) -> usize {
        self.title.char_indices().nth(i).map_or(self.title.len(), |(b, _)| b)
    }

    /// Your editor gave back `text` as the description.
    pub fn edited(&mut self, text: String) {
        self.description = text;
        self.row = Row::Post;
    }

    /// The issue shown was posted: said once it is over, and gone from the
    /// tabs; over once the bug is posted, or no change is left.
    pub fn posted(&mut self, said: String) {
        self.done.push(said);
        match self.tab.checked_sub(1) {
            None => self.ended = true,
            Some(i) => {
                self.changes.remove(i);
                if self.changes.is_empty() {
                    self.ended = true;
                } else {
                    self.tab = self.tab.min(self.changes.len());
                    self.row = self.first_row();
                    self.scroll = 0;
                    self.said = Some(self.done.last().cloned().unwrap_or_default());
                }
            }
        }
    }

    /// What went wrong, said under the rows.
    pub fn failed(&mut self, e: String) {
        self.said = Some(e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyEventKind;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent {
            code,
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Press,
            state: crossterm::event::KeyEventState::NONE,
        }
    }

    fn typed(r: &mut Report, s: &str) {
        for c in s.chars() {
            r.key(key(KeyCode::Char(c)));
        }
    }

    fn change(harness: &str) -> Change {
        let at = "2026-11-02T10:00:00Z".parse().unwrap();
        Change {
            event: Event {
                check: format!("{harness}.bg_id"),
                harness: harness.into(),
                version: "1.0".into(),
                what: "printed no session id".into(),
                evidence: None,
                relay: "r".into(),
                commit: "c".into(),
                os: "o".into(),
                count: 1,
                first_seen: at,
                last_seen: at,
                reported: None,
                dismissed: false,
            },
            existing: None,
        }
    }

    #[test]
    fn a_bug_needs_a_title_and_posts_what_the_preview_shows() {
        let mut r = Report::new(None, vec![], "relay x".into(), true, true);
        assert!(r.on_bug());
        assert_eq!(r.row, Row::Title, "no title yet: the keys start on it");
        r.key(key(KeyCode::Down));
        r.key(key(KeyCode::Down));
        r.key(key(KeyCode::Down));
        assert_eq!(r.row, Row::Post);
        assert_eq!(r.key(key(KeyCode::Enter)), None, "no title: nothing posted");
        assert_eq!(r.row, Row::Title);
        assert!(r.said.as_deref().unwrap().starts_with("a title first"));
        typed(&mut r, "list froze");
        r.key(key(KeyCode::Left));
        r.key(key(KeyCode::Backspace));
        assert_eq!(r.title, "list froe");
        r.key(key(KeyCode::End));
        typed(&mut r, "!");
        assert_eq!(r.title, "list froe!");
        let Issue::New { title, body, label } = r.issue() else {
            panic!()
        };
        assert_eq!((title.as_str(), label.as_str()), ("list froe!", "bug"));
        assert!(body.contains("### rl doctor\n\n```\nrelay x\n```"), "{body}");
        r.key(key(KeyCode::Enter));
        assert_eq!(r.row, Row::Description, "enter on the title goes on");
        assert_eq!(r.key(key(KeyCode::Enter)), Some(Effect::Edit));
        r.edited("### What happened\n\nit froze\n".into());
        assert_eq!(r.row, Row::Post);
        r.key(key(KeyCode::Up));
        r.key(key(KeyCode::Char(' ')));
        assert!(!r.with_doctor);
        let Issue::New { body, .. } = r.issue() else { panic!() };
        assert!(
            body.starts_with("### What happened\n\nit froze\n\n### Versions"),
            "{body}"
        );
        assert!(!body.contains("rl doctor"), "ticked off: left out");
        r.key(key(KeyCode::Down));
        assert_eq!(r.key(key(KeyCode::Enter)), Some(Effect::Post));
        r.posted("posted: u".into());
        assert!(r.ended);
        assert_eq!(r.done, ["posted: u"]);
    }

    #[test]
    fn words_give_the_title_and_the_keys_start_on_posting() {
        let r = Report::new(Some(" froze ".into()), vec![change("codex")], String::new(), true, true);
        assert!(r.on_bug(), "words: the bug, though a change waits");
        assert_eq!(r.title, "froze");
        assert_eq!(r.caret, 5);
        assert!(r.description.contains("### What happened\n\nfroze\n"));
        assert_eq!(r.row, Row::Post);
    }

    #[test]
    fn tab_goes_round_the_bug_and_each_change() {
        let mut r = Report::new(None, vec![change("codex"), change("claude")], String::new(), true, true);
        assert_eq!(r.tab, 1, "no words: the first change");
        assert_eq!(r.tabs(), ["bug", "codex 1.0", "claude 1.0"]);
        assert_eq!(r.rows(), CHANGE_ROWS);
        assert_eq!(r.row, Row::Post);
        assert!(r.post_label().starts_with("Post to "));
        r.key(key(KeyCode::Tab));
        assert_eq!(r.tab, 2);
        r.key(key(KeyCode::Tab));
        assert!(r.on_bug());
        assert_eq!(r.row, Row::Title);
        r.key(key(KeyCode::BackTab));
        assert_eq!(r.tab, 2);
        r.key(key(KeyCode::Up));
        assert_eq!(r.row, Row::Doctor);
        r.key(key(KeyCode::Up));
        assert_eq!(r.row, Row::Doctor, "a change has no title row");
        let Issue::New { title, .. } = r.issue() else { panic!() };
        assert!(title.starts_with("drift: claude 1.0"), "{title}");
    }

    #[test]
    fn a_posted_change_goes_and_the_rest_stay() {
        let mut c = change("codex");
        c.existing = Some((7, "https://x/7".into()));
        let mut r = Report::new(None, vec![c, change("claude")], String::new(), true, true);
        assert_eq!(r.post_label(), "Add a comment to #7");
        assert!(matches!(r.issue(), Issue::Comment { number: 7, .. }));
        r.posted("commented: https://x/7#1".into());
        assert!(!r.ended);
        assert_eq!(r.tabs(), ["bug", "claude 1.0"]);
        assert_eq!(r.tab, 1);
        assert_eq!(r.said.as_deref(), Some("commented: https://x/7#1"));
        r.posted("posted: https://x/8".into());
        assert!(r.ended, "no change left");
        assert_eq!(r.done.len(), 2);
    }

    #[test]
    fn without_gh_posting_makes_a_link_and_esc_ends() {
        let mut r = Report::new(Some("x".into()), vec![], String::new(), true, false);
        assert!(r.post_label().contains("link"));
        r.key(key(KeyCode::Esc));
        assert!(r.ended);
        assert!(r.done.is_empty());
    }

    #[test]
    fn words_open_on_posting_and_the_description_follows_the_title_until_edited() {
        let r = Report::new(Some("froze".into()), vec![change("codex")], String::new(), true, true);
        assert!(r.on_bug(), "words: the bug, though a change is there");
        assert_eq!(r.row, Row::Post, "one enter posts it");
        assert!(r.with_doctor);
        assert!(r.description.contains("froze"));
        let mut r = Report::new(None, vec![], String::new(), true, true);
        assert_eq!(r.row, Row::Title);
        typed(&mut r, "hangs");
        assert!(
            r.description.contains("### What happened\n\nhangs\n"),
            "{}",
            r.description
        );
        r.edited("mine".into());
        r.row = Row::Title;
        typed(&mut r, "!");
        assert_eq!(r.description, "mine", "edited: kept");
    }
}
