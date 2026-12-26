//! `impl App` — `/clean`: a worktree that is done with (`crate::clean`) taken
//! away, with the sessions and services in it. On a session, its own; on a
//! project, the next of its merged ones. It is looked at first, off the UI
//! thread, then asked about in the footer, everything that stops or goes
//! said. Its sessions are stopped, then hidden (`y`) or deleted (`r`).

use super::app::{App, Done, Mode};
use crate::clean::{self, MergedBy, Ready, Service};
use crate::git;
use crate::rows::{Line, Names, fit};
use crate::sources::{self, Owner, Row, Session};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rl_core::state::RunState;
use std::path::{Path, PathBuf};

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
        let removable: Vec<String> = self
            .sessions
            .iter()
            .filter(|(_, _, s)| removes(s))
            .map(|(_, title, _)| title.clone())
            .collect();
        let mut out = match removable.is_empty() {
            true => vec!["y clean up   esc cancel".to_string()],
            false => vec![
                "y clean up   r clean up and delete its sessions   esc cancel".to_string(),
                format!("y hides, r deletes for good {}", list(removable, usize::MAX)),
            ],
        };
        out.push(format!("removes {}", self.top.display()));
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

    /// Whether it has a session its harness can delete: `r` is offered.
    fn has_removable(&self) -> bool {
        self.sessions.iter().any(|(_, _, s)| removes(s))
    }

    /// Stops what runs there, then removes it, and with `delete` its
    /// sessions, once the worktree is gone: where it stays, so do they. One
    /// that can't be deleted is hidden as without. Blocks.
    fn run(self, delete: bool) -> Result<Done, String> {
        for (_, title, s) in self.sessions.iter().filter(|(_, _, s)| stops(s)) {
            sources::harness_of(&s.harness)
                .stop(s)
                .map_err(|e| format!("stop {title}: {e:#}"))?;
        }
        clean::stop(&self.top, &self.services)?;
        clean::remove(&self.project, &self.top, &self.merged)?;
        let name = self.name();
        let (mut hide, mut forget, mut kept) = (Vec::new(), Vec::new(), Vec::new());
        for (key, title, s) in self.sessions {
            if !(delete && removes(&s)) {
                hide.push(key);
                continue;
            }
            // Its own folder went with the worktree.
            let s = Session {
                cwd: self.project.clone(),
                ..s
            };
            match sources::harness_of(&s.harness).remove(&s) {
                Ok(()) => forget.push(key),
                Err(e) => {
                    kept.push(format!("{title} is hidden, not deleted: {e:#}"));
                    hide.push(key);
                }
            }
        }
        let mut said = format!("cleaned up {name}");
        if !kept.is_empty() {
            said.push_str(&format!(" · {}", kept.join(" · ")));
        } else if !hide.is_empty() {
            said.push_str(" · ctrl+o shows its sessions");
        }
        Ok(Done {
            hide,
            forget,
            ..Done::said(said)
        })
    }
}

/// Whether its harness has something of it to stop.
fn stops(s: &Session) -> bool {
    sources::harness_of(&s.harness).actions(s).stop
}

/// Whether its harness can delete it.
fn removes(s: &Session) -> bool {
    sources::harness_of(&s.harness).actions(s).remove
}

/// The worktree `cwd` is in, and its project.
fn around(cwd: &Path) -> Result<(PathBuf, PathBuf), String> {
    let top = clean::worktree_of(cwd).ok_or("/clean removes a worktree · this session is in none")?;
    let project = git::project(&top).ok_or("its repository is gone")?;
    Ok((top, project))
}

impl App {
    /// The worktree `/clean` is for, and its project: the session's own, or
    /// the project's first that is done with.
    fn to_clean(&self) -> Result<(PathBuf, PathBuf), String> {
        match self.selected() {
            Some(Line::Session(r)) => around(&r.cwd),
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

    /// Whether the worktree `cwd` is in is done with, as last looked at.
    pub(super) fn is_merged(&self, cwd: &Path) -> bool {
        clean::worktree_of(cwd).is_some_and(|top| self.prs.clean.contains_key(&top))
    }

    /// `/clean`: the worktree the cursor is for.
    pub(super) fn clean_here(&mut self) {
        self.look_to_clean(self.to_clean(), "");
    }

    /// `^x`'s `r`: the worktree `cwd` is in.
    pub(super) fn clean_around(&mut self, cwd: &Path) {
        self.look_to_clean(around(cwd), " · /rm removes only the session");
    }

    /// Looks at the worktree, then asks; where it can't be cleaned up, says
    /// why, and what to do `instead`.
    fn look_to_clean(&mut self, found: Result<(PathBuf, PathBuf), String>, instead: &'static str) {
        let (top, project) = match found {
            Ok(t) => t,
            Err(why) => return self.say(format!("{why}{instead}")),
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
            Some(format!("not cleaned up: {} {why}{instead}", names.title(r)))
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
                Err(why) => Done::said(format!("not cleaned up: {why}{instead}")),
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

    /// A key while it is asked: `y` does it, `r` with its sessions deleted,
    /// `esc` does not, and no other is an answer: `enter` may be meant for
    /// something else.
    pub(super) fn key_clean(&mut self, k: KeyEvent) {
        let Mode::Clean(c) = &self.mode else {
            return;
        };
        let delete = match k.code {
            KeyCode::Esc => {
                self.mode = Mode::List;
                return;
            }
            KeyCode::Char('y') if k.modifiers == KeyModifiers::NONE => false,
            KeyCode::Char('r') if k.modifiers == KeyModifiers::NONE && c.has_removable() => true,
            _ => return,
        };
        let c = c.clone();
        self.mode = Mode::List;
        let name = c.name();
        self.near = self.near_keys();
        self.say(format!("cleaning up {name}…"));
        self.work.spawn(async move {
            let run = tokio::task::spawn_blocking(move || c.run(delete)).await;
            let done = match run.unwrap_or_else(|e| Err(e.to_string())) {
                Ok(done) => done,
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
