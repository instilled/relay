//! What the list is made of: its lines, a group's header, and what it is
//! built from.

use super::*;

/// One line of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line<'a> {
    /// A group: a project, a state heading or a topic.
    Group(Head),
    Session(&'a Row),
}

impl<'a> Line<'a> {
    /// A stable key, so the cursor survives a rebuild: a row's own, a
    /// project's `g:<folder>`, a heading's `s:<state>`, a topic's `t:<name>`.
    pub fn key(&self) -> String {
        match self {
            Line::Group(h) => h.key.clone(),
            Line::Session(r) => r.key.clone(),
        }
    }

    /// The row a line is.
    pub fn row(&self) -> Option<&'a Row> {
        match self {
            Line::Session(r) => Some(r),
            Line::Group(_) => None,
        }
    }
}

/// The headings of the by-state grouping, in the order they stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Heading {
    NeedsInput,
    Working,
    Done,
}

impl Heading {
    pub const ALL: [Heading; 3] = [Heading::NeedsInput, Heading::Working, Heading::Done];

    /// The heading a row stands under: its state's, or Needs input while a
    /// file it wrote waits to be read or a to-do of it is due.
    pub fn of_row(r: &Row) -> Heading {
        if flagged(r) {
            return Heading::NeedsInput;
        }
        Heading::of(r.state)
    }

    /// The heading a state stands under.
    pub fn of(s: RunState) -> Heading {
        match s {
            RunState::NeedsInput | RunState::Blocked => Heading::NeedsInput,
            RunState::Starting | RunState::Working | RunState::Stale => Heading::Working,
            RunState::Idle | RunState::Finished | RunState::Failed | RunState::Stopped => Heading::Done,
        }
    }

    pub fn words(self) -> &'static str {
        match self {
            Heading::NeedsInput => "Needs input",
            Heading::Working => "Working",
            Heading::Done => "Done",
        }
    }

    /// Its line's key.
    pub fn key(self) -> &'static str {
        match self {
            Heading::NeedsInput => "s:needs-input",
            Heading::Working => "s:working",
            Heading::Done => "s:done",
        }
    }
}

/// A group's header line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Head {
    /// `g:<folder>`, a heading's `s:<state>`, or a topic's `t:<name>`.
    pub key: String,
    /// The folder, with `~` for home; empty for a heading or a topic.
    pub place: String,
    /// The folder itself, so actions can act on it; empty for a heading or
    /// a topic.
    pub workspace: PathBuf,
    /// The folder by your name for it, else its own; the heading's words;
    /// or the topic's name, `no topic` for the rows in none.
    pub name: String,
    /// Your name for it, where that is not its folder's own.
    pub own: Option<String>,
    /// How many of its rows need you but are off the list now — hidden, or a
    /// toggle dropped them. The header hints at them so nothing urgent is
    /// silently buried; `0` when everything that needs you is shown.
    pub attention: usize,
    /// Of those, how many wait for a file of theirs to be read.
    pub to_read: usize,
    /// No session stands under it, shown or not: a project you added or
    /// named with nothing in it yet.
    pub empty: bool,
    /// The heading it is, grouped by state.
    pub heading: Option<Heading>,
    /// The folder's checkout, when it is in a repo.
    pub checkout: Option<Box<Checkout>>,
    /// The topic's colour, a palette name; none for anything else.
    pub color: Option<String>,
}

impl Head {
    pub fn heading(h: Heading, attention: usize) -> Self {
        Self {
            key: h.key().into(),
            place: String::new(),
            workspace: PathBuf::new(),
            name: h.words().into(),
            own: None,
            attention,
            to_read: 0,
            empty: false,
            heading: Some(h),
            checkout: None,
            color: None,
        }
    }

    /// A topic's header, in its colour; `name` `no topic` with none.
    pub fn topic(name: Option<&str>, color: Option<&str>, attention: usize) -> Self {
        Self {
            key: topic_key(name),
            place: String::new(),
            workspace: PathBuf::new(),
            name: name.unwrap_or(NO_TOPIC).into(),
            own: None,
            attention,
            to_read: 0,
            empty: false,
            heading: None,
            checkout: None,
            color: color.map(Into::into),
        }
    }

    /// Whether it is a project's header, with a folder to act on.
    pub fn is_project(&self) -> bool {
        self.key.starts_with("g:")
    }

    /// Whether it is the header of the rows in no topic.
    pub fn is_no_topic(&self) -> bool {
        self.key == topic_key(None)
    }
}

/// What the rows in no topic stand under.
pub const NO_TOPIC: &str = "no topic";

/// A topic's header's key: `t:<name>`, or `t:` for no topic.
pub fn topic_key(name: Option<&str>) -> String {
    format!("t:{}", name.unwrap_or(""))
}

/// What the list is built from besides its rows: the prefs (grouping,
/// toggles, order, hidden, pins, names, added projects) and the search.
pub struct Context<'a> {
    pub prefs: &'a ListPrefs,
    pub filter: &'a str,
    /// The checkouts of the projects' folders, by folder (`git::checkouts`).
    pub checkouts: &'a Checkouts,
}

impl Context<'_> {
    pub fn names(&self) -> Names<'_> {
        Names::new(&self.prefs.names)
    }

    pub fn pinned(&self, r: &Row) -> bool {
        self.prefs.pins.contains(&r.key)
    }
}
