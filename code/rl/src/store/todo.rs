//! Your to-do list (`/todo`, and `rl mcp`'s `todo_*`): one file, `todo.json`,
//! each item with the project and the session it was formed from, and maybe
//! when it is due. What is done stays for `KEPT`, then goes.

use super::mail;
use crate::rows::Names;
use crate::sources::Row;
use jiff::{SignedDuration, Timestamp};
use rl_core::Home;
use serde::{Deserialize, Serialize};
use std::io;
use std::path::PathBuf;

/// How long a done item stays on the list.
pub const KEPT: SignedDuration = SignedDuration::from_hours(7 * 24);

/// What a time with no words after it is, on a session or a project.
pub const COME_BACK: &str = "come back to this";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub id: String,
    pub text: String,
    /// When it was put on the list.
    pub at: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done: Option<Timestamp>,
    /// The project it was formed in, by its folder.
    pub project: PathBuf,
    /// The session it was formed from; none for a project's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<From>,
    /// The harness of the agent that added it; none, you did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
}

/// The session an item was formed from, by what finds it again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct From {
    /// What its mail is kept under, which it keeps where Relay carries it
    /// on (`mail::now`). Empty once the session was removed.
    pub key: String,
    /// Its row's key on the list. Empty where that is not known, or once the
    /// session was removed.
    pub row: String,
    /// What it was called then: what is shown once it is gone.
    pub name: String,
}

/// How a row's items stand, for its tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    /// How many are open.
    pub open: usize,
    /// The one due longest, in its words.
    pub due: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    items: Vec<Item>,
}

impl Item {
    pub fn is_due(&self, now: Timestamp) -> bool {
        self.done.is_none() && self.due.is_some_and(|d| d <= now)
    }
}

/// The items in the order they are listed: due, longest first; those with
/// no time, as they were added; those to come, soonest first; then done,
/// newest first.
pub fn load(home: &Home) -> io::Result<Vec<Item>> {
    let mut items = read(home)?;
    let now = Timestamp::now();
    items.retain(|i| kept(i, now));
    items.sort_by_key(|i| match (i.done, i.due) {
        (Some(d), _) => (3, -d.as_second()),
        (_, Some(d)) if d <= now => (0, d.as_second()),
        (_, None) => (1, i.at.as_second()),
        (_, Some(d)) => (2, d.as_second()),
    });
    Ok(items)
}

fn read(home: &Home) -> io::Result<Vec<Item>> {
    Ok(rl_core::atomic::read_json::<File>(&home.todo_json())?
        .unwrap_or_default()
        .items)
}

fn kept(i: &Item, now: Timestamp) -> bool {
    i.done.is_none_or(|d| now.duration_since(d) < KEPT)
}

/// Changes the items, no other process's change lost. A file that does not
/// read is an error, and left as it is.
pub fn change<T>(home: &Home, f: impl FnOnce(&mut Vec<Item>) -> T) -> io::Result<T> {
    let path = home.todo_json();
    rl_core::atomic::locked(&path, || {
        let mut items = read(home)?;
        let was = items.clone();
        let out = f(&mut items);
        if items != was {
            let now = Timestamp::now();
            items.retain(|i| kept(i, now));
            rl_core::atomic::write_json(&path, &File { items })?;
        }
        Ok(out)
    })?
}

/// Changes the item `id`; as it is now, or none where it is gone.
pub fn change_one(home: &Home, id: &str, f: impl FnOnce(&mut Item)) -> io::Result<Option<Item>> {
    change(home, |items| {
        let i = items.iter_mut().find(|i| i.id == id)?;
        f(i);
        Some(i.clone())
    })
}

/// Takes the item `id` off the list; what it was, or none where it is gone.
pub fn delete(home: &Home, id: &str) -> io::Result<Option<Item>> {
    change(home, |items| {
        let at = items.iter().position(|i| i.id == id)?;
        Some(items.remove(at))
    })
}

/// How many are open, and of them due: `3 to do, 1 due`; none where there
/// is nothing to do.
pub fn tally(items: &[Item], now: Timestamp) -> Option<String> {
    let open = items.iter().filter(|i| i.done.is_none()).count();
    let due = items.iter().filter(|i| i.is_due(now)).count();
    match (open, due) {
        (0, _) => None,
        (n, 0) => Some(format!("{n} to do")),
        (n, d) => Some(format!("{n} to do, {d} due")),
    }
}

/// Where `i` was formed, as the list of `rows` calls it now.
pub fn place<'a>(home: &Home, i: &Item, rows: impl Iterator<Item = &'a Row> + Clone, names: &Names) -> String {
    let project = names.workspace(&i.project);
    let Some(s) = &i.session else { return project };
    let title = row_of(home, s, rows).map_or(s.name.as_str(), |r| names.title(r));
    if title.is_empty() {
        return project;
    }
    format!("{project} › {title}")
}

/// `text` as an item says it: one line, with nothing a terminal would act on.
pub fn clean(text: &str) -> String {
    let shown: String = text
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control())
        .collect();
    shown.split(' ').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Puts an item on the list; its id.
pub fn add(
    home: &Home,
    text: &str,
    due: Option<Timestamp>,
    project: PathBuf,
    session: Option<From>,
    by: Option<String>,
) -> io::Result<String> {
    change(home, |items| {
        let at = Timestamp::now();
        let mut n = at.as_millisecond();
        while items.iter().any(|i| i.id == format!("t{n:x}")) {
            n += 1;
        }
        let id = format!("t{n:x}");
        items.push(Item {
            id: id.clone(),
            text: text.to_string(),
            at,
            due,
            done: None,
            project,
            session,
            by,
        });
        id
    })
}

/// The row `from` is carried on as `to`: its items are the new row's.
pub fn carried(home: &Home, from: &str, to: &str) -> io::Result<()> {
    each_from(home, from, |s| s.row = to.to_string())
}

/// The session of `row` is gone for good: its items keep its name only, so
/// a new session called the same does not get them.
pub fn forget(home: &Home, row: &str) -> io::Result<()> {
    each_from(home, row, |s| {
        s.key.clear();
        s.row.clear();
    })
}

fn each_from(home: &Home, row: &str, f: impl Fn(&mut From)) -> io::Result<()> {
    if !home.todo_json().exists() {
        return Ok(());
    }
    change(home, |items| {
        for s in items.iter_mut().filter_map(|i| i.session.as_mut()) {
            if s.row == row {
                f(s);
            }
        }
    })
}

/// The row of the session `from` is, if it is among them.
pub fn row_of<'a>(home: &Home, from: &From, mut rows: impl Iterator<Item = &'a Row> + Clone) -> Option<&'a Row> {
    if !from.key.is_empty() {
        let key = mail::now(home, &from.key);
        if let Some(r) = rows.clone().find(|r| crate::mcp::mail_key(r) == key) {
            return Some(r);
        }
    }
    rows.find(|r| !from.row.is_empty() && r.key == from.row)
}

/// Puts each row's open items on it (`Row::todo`), from `items` as loaded.
pub fn mark(home: &Home, rows: &mut [Row], items: &[Item], now: Timestamp) {
    for r in rows.iter_mut() {
        r.todo = None;
    }
    for i in items.iter().filter(|i| i.done.is_none()) {
        let Some(key) = i
            .session
            .as_ref()
            .and_then(|s| row_of(home, s, rows.iter()))
            .map(|r| r.key.clone())
        else {
            continue;
        };
        for r in rows.iter_mut().filter(|r| r.key == key) {
            let m = r.todo.get_or_insert(Mark { open: 0, due: None });
            m.open += 1;
            if m.due.is_none() && i.is_due(now) {
                m.due = Some(i.text.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> (tempfile::TempDir, Home) {
        let tmp = tempfile::tempdir().unwrap();
        let home = Home::at(tmp.path().to_path_buf());
        (tmp, home)
    }

    fn put(home: &Home, text: &str, due: Option<i64>) -> String {
        let due = due.map(|m| Timestamp::now() + SignedDuration::from_mins(m));
        add(home, text, due, "/w/api".into(), None, None).unwrap()
    }

    fn texts(home: &Home) -> Vec<String> {
        load(home).unwrap().into_iter().map(|i| i.text).collect()
    }

    #[test]
    fn due_comes_first_then_no_time_then_to_come_then_done() {
        let (_t, home) = home();
        assert!(load(&home).unwrap().is_empty(), "no file: nothing to do");
        put(&home, "later", Some(120));
        put(&home, "soon", Some(10));
        let done = put(&home, "did it", None);
        put(&home, "whenever", None);
        put(&home, "just due", Some(-1));
        put(&home, "long due", Some(-90));
        change(&home, |items| {
            items.iter_mut().find(|i| i.id == done).unwrap().done = Some(Timestamp::now());
        })
        .unwrap();
        assert_eq!(
            texts(&home),
            ["long due", "just due", "whenever", "soon", "later", "did it"]
        );
    }

    #[test]
    fn what_is_done_goes_after_a_week() {
        let (_t, home) = home();
        put(&home, "old", None);
        put(&home, "new", None);
        change(&home, |items| {
            items[0].done = Some(Timestamp::now() - SignedDuration::from_hours(24 * 8));
            items[1].done = Some(Timestamp::now() - SignedDuration::from_hours(24 * 6));
        })
        .unwrap();
        assert_eq!(texts(&home), ["new"]);
    }

    #[test]
    fn items_added_at_once_are_all_kept_each_with_an_id_of_its_own() {
        let (_t, home) = home();
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| (0..10).for_each(|_| drop(put(&home, "x", None))));
            }
        });
        let ids: std::collections::BTreeSet<String> = load(&home).unwrap().into_iter().map(|i| i.id).collect();
        assert_eq!(ids.len(), 40);
    }

    #[test]
    fn a_file_that_does_not_read_is_an_error_and_never_written_over() {
        let (_t, home) = home();
        std::fs::write(home.todo_json(), "{ not json").unwrap();
        assert!(load(&home).is_err());
        assert!(add(&home, "x", None, "/w".into(), None, None).is_err());
        assert_eq!(std::fs::read_to_string(home.todo_json()).unwrap(), "{ not json");
    }
}
