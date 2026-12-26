//! `impl App` — `/clean`: a worktree that is done with (`crate::clean`) taken
//! away, with the sessions and services in it. On a session, its own; on a
//! project, the next of its merged ones. It is looked at first, off the UI
//! thread, then asked about in the footer, everything that stops or goes
//! said. Its sessions are stopped and hidden, not deleted.

use super::app::{App, Done, Mode};
use crate::clean::{self, MergedBy, Ready, Service};
use crate::git;
use crate::rows::{Line, Names, fit};
use crate::sources::{self, Owner, Row, Session};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rl_core::state::RunState;
use std::path::PathBuf;

/// The most ignored paths named; the rest are counted.
const NAMED: usize = 4;

/// A worktree to take away, as it was found.
#[derive(Debug, Clone, PartialEq)]
pub struct Clean {
    project: PathBuf,
    top: PathBuf,
    /// Its rows: each one's key, title and session.
    sessions: Vec<(String, String, Session)>,
    merged: MergedBy,
    ready: Ready,
    services: Vec<Service>,
}

impl Clean {
    /// What the worktree goes by: its folder's name.
    fn name(&self) -> String {
        let name = self.top.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    }

    /// The footer's lines while it asks, the keys first.
    pub fn offer(&self, w: usize) -> Vec<String> {
        let list = |all: Vec<String>, most: usize| {
            let more = all.len().saturating_sub(most);
            let mut s = all.into_iter().take(most).collect::<Vec<_>>().join(", ");
            if more > 0 {
                s.push_str(&format!(" +{more} more"));
            }
            s
        };
        let mut out = vec![
            "y clean up   esc cancel".to_string(),
            format!("removes {}", self.top.display()),
        ];
        let branches: Vec<String> = self.ready.merged.iter().map(|(b, n)| format!("{b} (#{n})")).collect();
        if !branches.is_empty() {
            out.push(format!("deletes merged {}", list(branches, NAMED)));
        }
        let live = self.sessions.iter().filter(|(_, _, s)| stops(s));
        let running: Vec<String> = live
            .map(|(_, title, _)| title.clone())
            .chain(self.services.iter().map(Service::words))
            .collect();
        if !running.is_empty() {
            out.push(format!("stops {}", list(running, usize::MAX)));
        }
        if !self.ready.ignored.is_empty() {
            let ignored = list(self.ready.ignored.clone(), NAMED);
            out.push(format!("deletes for good, ignored by git: {ignored}"));
        }
        out.iter().map(|l| fit(l, w).trim_end().to_string()).collect()
    }

    /// Stops what runs there, then removes it. Blocks.
    fn run(self) -> Result<(), String> {
        for (_, title, s) in self.sessions.iter().filter(|(_, _, s)| stops(s)) {
            sources::harness_of(&s.harness)
                .stop(s)
                .map_err(|e| format!("stop {title}: {e:#}"))?;
        }
        clean::stop(&self.top, &self.services)?;
        clean::remove(&self.project, &self.top, &self.merged)
    }
}

/// Whether its harness has something of it to stop.
fn stops(s: &Session) -> bool {
    sources::harness_of(&s.harness).actions(s).stop
}

impl App {
    /// The worktree `/clean` is for, and its project: the session's own, or
    /// the project's first that is done with.
    fn to_clean(&self) -> Result<(PathBuf, PathBuf), String> {
        match self.selected() {
            Some(Line::Session(r)) => {
                let top = clean::worktree_of(&r.cwd).ok_or("/clean removes a worktree · this session is in none")?;
                let project = git::project(&top).ok_or("its repository is gone")?;
                Ok((top, project))
            }
            Some(Line::Group(h)) if h.is_project() => {
                let project = git::project(&h.workspace);
                let mut done = self.prs.clean.iter();
                done.find(|(_, p)| Some(*p) == project.as_ref())
                    .map(|(top, p)| (top.clone(), p.clone()))
                    .ok_or_else(|| format!("no worktree of {} is merged and clean", h.name))
            }
            _ => Err("/clean removes the worktree of the session under the cursor".into()),
        }
    }

    /// `/clean`: looks at the worktree, then asks.
    pub(super) fn clean_here(&mut self) {
        let (top, project) = match self.to_clean() {
            Ok(t) => t,
            Err(why) => return self.say(why),
        };
        let names = Names::new(&self.config.list.names);
        let rows: Vec<&Row> = self
            .rows
            .iter()
            .filter(|r| clean::worktree_of(&r.cwd).as_ref() == Some(&top))
            .collect();
        let refusal = rows.iter().find_map(|r| {
            let why = match (&r.session.owner, r.state) {
                (Owner::Elsewhere { .. }, _) => "is open in another terminal: quit it there",
                (_, RunState::Starting | RunState::Working) => "is still working",
                _ => return None,
            };
            Some(format!("not cleaned up: {} {why}", names.title(r)))
        });
        if let Some(why) = refusal {
            return self.say(why);
        }
        let sessions = rows
            .iter()
            .map(|r| (r.key.clone(), names.title(r).to_string(), r.session.clone()))
            .collect();
        let merged = self.gh.merged(&project, &git::worked_on(&top));
        self.say("looking at what is in the worktree…");
        self.work.spawn(async move {
            let run = tokio::task::spawn_blocking(move || {
                Ok::<_, String>(Clean {
                    ready: clean::check(&top, &merged)?,
                    services: clean::services(&top)?,
                    project,
                    top,
                    sessions,
                    merged,
                })
            });
            match run.await.unwrap_or_else(|e| Err(e.to_string())) {
                Ok(c) => Done {
                    clean: Some(Box::new(c)),
                    ..Done::said("")
                },
                Err(why) => Done::said(format!("not cleaned up: {why}")),
            }
        });
    }

    /// Asks about `c`, unless you went on to something else meanwhile.
    pub(super) fn ask_clean(&mut self, c: Clean) {
        if !matches!(self.mode, Mode::List) || !self.cmd.is_empty() || self.search.is_some() {
            return self.say(format!("{} can be cleaned up · /clean asks again", c.name()));
        }
        self.flash = None;
        self.help = false;
        self.mode = Mode::Clean(Box::new(c));
    }

    /// A key while it is asked: `y` does it, `esc` does not, and no other is
    /// an answer: `enter` may be meant for something else.
    pub(super) fn key_clean(&mut self, k: KeyEvent) {
        let yes = k.code == KeyCode::Char('y') && k.modifiers == KeyModifiers::NONE;
        if !yes && k.code != KeyCode::Esc {
            return;
        }
        let Mode::Clean(c) = std::mem::replace(&mut self.mode, Mode::List) else {
            return;
        };
        if !yes {
            return;
        }
        let (name, hide) = (c.name(), c.sessions.iter().map(|(k, ..)| k.clone()).collect());
        self.near = self.near_keys();
        self.say(format!("cleaning up {name}…"));
        self.work.spawn(async move {
            let run = tokio::task::spawn_blocking(move || c.run()).await;
            let done = match run.unwrap_or_else(|e| Err(e.to_string())) {
                Ok(()) => Done {
                    hide,
                    ..Done::said(format!("cleaned up {name} · ctrl+o shows its sessions"))
                },
                Err(why) => Done::said(format!("{name} not cleaned up: {why}")),
            };
            // Sessions may have stopped either way.
            Done {
                ask_native: true,
                ..done
            }
        });
    }
}
