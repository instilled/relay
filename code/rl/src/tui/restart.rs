//! A new build of `rl` where the list was started from (`rebuilt`): the
//! tick looks at the file, and while it is another the footer says
//! `rl was rebuilt · /restart`. `/restart` gives the terminal back as a quit
//! does and `exec`s the build there now — the same one where none came —
//! with the list's arguments, its view in `RL_RESUME` (`Resume`): the row
//! under the cursor, the grouping, what is shown and the search (the
//! command line held `/restart` itself). Not while a stop or a start is
//! under way: it would be cut off. Held sessions' holders are not
//! restarted: they keep the
//! `rl-session` they were started with, and the new list attaches to them
//! as before; it starts new ones from the `rl-session` beside it.

use super::app::App;
use crate::config::Grouping;
use crate::rebuilt::{self, Seen};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::process::Command;
use std::time::SystemTime;

/// The list's view, carried on by `/restart`. Read strictly: a field this
/// build does not know, or one missing (`null` where there is none), and
/// none of it is taken.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Resume {
    /// The line under the cursor, by key.
    #[serde(deserialize_with = "rebuilt::required")]
    pub selected: Option<String>,
    pub grouping: Grouping,
    pub show_agents: bool,
    pub show_shells: bool,
    pub show_hidden: bool,
    /// What the list is narrowed to.
    pub filter: String,
}

impl App {
    /// The tick's look at the file this list was started from.
    pub fn look_rebuilt(&mut self) {
        if let Some(w) = &self.rebuilt {
            self.rebuilt_seen = w.look(SystemTime::now());
        }
    }

    /// The footer's notice, while another build is there.
    pub fn rebuilt_notice(&self) -> Option<String> {
        matches!(self.rebuilt_seen, Seen::Settling | Seen::Ready).then(|| "rl was rebuilt · /restart".into())
    }

    /// The list's view as it stands.
    pub fn resume(&self) -> Resume {
        let p = self.prefs();
        Resume {
            selected: self.sel.clone(),
            grouping: p.grouping,
            show_agents: p.show_agents,
            show_shells: p.show_shells,
            show_hidden: p.show_hidden,
            filter: self.filter.clone(),
        }
    }

    /// The view a `/restart` carried on (`blob`), taken: a line not on the
    /// list yet is gone to once it is. One that does not read is passed
    /// over, and the footer says so.
    pub fn resume_from(&mut self, blob: &str) {
        let r: Resume = match serde_json::from_str(blob) {
            Ok(r) => r,
            Err(e) => return self.say(format!("the view before /restart does not read ({e}) · started anew")),
        };
        let list = &mut self.config.list;
        list.grouping = r.grouping;
        list.show_agents = r.show_agents;
        list.show_shells = r.show_shells;
        list.show_hidden = r.show_hidden;
        self.filter = r.filter;
        self.rebuild();
        if let Some(k) = r.selected {
            if self.keys().contains(&k) {
                self.select(Some(k));
            } else {
                self.awaiting = Some(k);
            }
        }
    }

    /// `/restart`: the list carried on in the build there now, once the
    /// terminal is given back (`main_loop`); not while one is still being
    /// put there, nor while work is under way (a stop, a start), which the
    /// exec would cut off.
    pub(super) fn restart_now(&mut self) {
        if !self.work.is_empty() {
            return self.say("busy · try again in a moment");
        }
        let Some(w) = &self.rebuilt else {
            return self.say("/restart: where this rl is is not known");
        };
        match w.look(SystemTime::now()) {
            Seen::Missing => self.say("/restart: no rl there just now (being updated?) · try again in a moment"),
            Seen::Settling => self.say("/restart: the new rl is still being written · try again in a moment"),
            Seen::Same | Seen::Ready => self.restarting = true,
        }
    }

    /// What `/restart` runs: the build there now, which must answer
    /// `--version`, with `args` (the list's own, its name first) and the
    /// view.
    pub(super) fn restart_command(&self, args: Vec<OsString>) -> Result<Command, String> {
        let w = self.rebuilt.as_ref().ok_or("/restart: where this rl is is not known")?;
        rebuilt::runs(w.path(), rebuilt::VERSION_WAIT).map_err(|e| format!("/restart: {e}"))?;
        let blob = serde_json::to_string(&self.resume()).map_err(|e| format!("/restart: {e}"))?;
        Ok(rebuilt::command(w.path(), args, rebuilt::LIST_RESUME_ENV, &blob))
    }
}
