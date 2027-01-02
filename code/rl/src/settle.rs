//! `rl topic settle <slug>`: deals with what a coordinated topic's sessions
//! told (`topic::events`), so there is no daemon. Their hooks start it
//! detached (`topic::settle_soon`), and so does whatever frees a place or
//! files a session. Safe to run at any time and by several at once: one
//! settles, and sees what the others were started for.
//!
//! It waits a moment for more events, tells the coordinator of them in one
//! mail from `relay`, and only then deletes them: killed midway it may report
//! something twice, but never not at all. A report never causes another: what
//! the coordinator does is reported to nobody.

use crate::config::Config;
use crate::mcp::{self, Entry, Server};
use crate::rows::registry;
use crate::sources::{self, Source};
use crate::store::topic::{self, Event, Kind, Mark, Topic};
use crate::store::{mail, replies, sessions};
use crate::worker;
use anyhow::Result;
use jiff::Timestamp;
use rl_core::Home;
use rl_core::state::RunState;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, TryLockError};
use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// How long an event waits for others, so sessions that finish together wake
/// the coordinator once.
const MERGE: Duration = Duration::from_secs(5);
/// Its override in milliseconds, for tests.
pub const MERGE_ENV: &str = "RL_TOPIC_MERGE_MS";
/// How much of a worker's last reply a report says.
const REPLY: usize = 300;
/// How long a session being told of mail is waited for before what was heard
/// of its end is taken as one.
const TOLD_WAIT: Duration = Duration::from_secs(60);
/// How often, and how many times, a coordinator that can only be nudged is
/// nudged again: a nudge too soon after the last is none
/// (`harness::NUDGE_EVERY`).
const REMIND: Duration = Duration::from_secs(10);
const REMINDS: usize = 4;
const TICK: Duration = Duration::from_millis(200);

/// `rl topic settle`.
pub fn run(home: &Home, slug: &str) -> Result<()> {
    let merge = std::env::var(MERGE_ENV).ok().and_then(|ms| ms.parse().ok());
    let server = Server::new(home.clone(), sources::native_listers(), Default::default())
        .with_harnesses(Box::new(sources::harness));
    Settle {
        home,
        slug,
        server: &server,
        merge: merge.map_or(MERGE, Duration::from_millis),
    }
    .run()
}

pub(crate) struct Settle<'a> {
    pub home: &'a Home,
    pub slug: &'a str,
    /// Lists the sessions and tells them of mail.
    pub server: &'a Server,
    pub merge: Duration,
}

/// The events looked at already: those kept (the topic paused, its
/// coordinator gone) are not looked at again for their own sake.
type Seen = BTreeSet<PathBuf>;

impl Settle<'_> {
    pub fn run(&self) -> Result<()> {
        let mut seen = Seen::new();
        // Another settles it: that one sees what this one was started for,
        // within its lock or in the look it takes after.
        while let Some(settling) = self.lock()? {
            loop {
                if self.new_events(&seen) {
                    std::thread::sleep(self.merge);
                }
                self.pass(&mut seen)?;
                if !self.more(&seen) {
                    self.remind(&seen);
                }
                if !self.more(&seen) && !self.waits_for_listing(&seen) {
                    break;
                }
            }
            drop(settling);
            if !self.more(&seen) {
                break;
            }
        }
        Ok(())
    }

    /// `settling`, locked; none where another has it, or there is no topic.
    fn lock(&self) -> io::Result<Option<File>> {
        let path = topic::dir(self.home, self.slug).join("settling");
        let file = match File::options().create(true).truncate(false).write(true).open(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            f => f?,
        };
        match file.try_lock() {
            Ok(()) => Ok(Some(file)),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(e)) => Err(e),
        }
    }

    fn new_events(&self, seen: &Seen) -> bool {
        topic::events(self.home, self.slug)
            .iter()
            .any(|(p, _)| !seen.contains(p))
    }

    fn more(&self, seen: &Seen) -> bool {
        self.new_events(seen) || topic::is_asked_again(self.home, self.slug)
    }

    /// Deals once with all there is.
    fn pass(&self, seen: &mut Seen) -> Result<()> {
        let (home, slug) = (self.home, self.slug);
        topic::take_asked_again(home, slug);
        let events = topic::events(home, slug);
        seen.extend(events.iter().map(|(p, _)| p.clone()));
        let Some(t) = topic::read(home, slug)?.filter(|t| !t.paused) else {
            return Ok(());
        };
        self.told(
            events
                .iter()
                .map(|(_, e)| &e.key)
                .chain(&t.coordinator)
                .map(String::as_str),
        );
        let (entries, left_out) = self.server.entries(sessions::list(home));
        self.reconcile(&entries);
        let Some(t) = topic::read(home, slug)? else {
            return Ok(());
        };
        let Some(boss) = self.boss(&t, &entries, left_out.is_empty())? else {
            return Ok(());
        };
        let heard = Heard::of(home, &t, events.iter().map(|(_, e)| e), &entries);
        let over = topic::interrupted(&t, Timestamp::now());
        let mut report = heard.report(home, &t, &entries);
        report.extend(over.iter().map(|s| {
            format!(
                "{} did not start, or Relay lost it: start it again if it is still wanted",
                s.what.title()
            )
        }));
        if !report.is_empty() {
            self.mail(boss, &report.join("\n"))?;
        }
        topic::change(home, slug, |t| {
            heard.keep(t);
            t.starting.retain(|s| !over.iter().any(|o| o.what.id == s.what.id));
        })?;
        for (path, _) in &events {
            let _ = std::fs::remove_file(path);
        }
        self.start_queued(boss)
    }

    /// Starts what is queued, the oldest first, while there is a place. One
    /// that fails is told of before its place is given back: killed between
    /// the two, it is told of again (`topic::interrupted`).
    fn start_queued(&self, boss: &Entry) -> Result<()> {
        let (home, slug) = (self.home, self.slug);
        let next = || {
            topic::change(home, slug, |t| {
                let what = t.queue.first()?.clone();
                worker::take(t, &what).then(|| t.queue.remove(0))
            })
        };
        while let Some(what) = next()?.flatten() {
            if let Err(e) = worker::start(home, self.server.harnesses(), slug, &what) {
                self.mail(boss, &format!("{} did not start: {e:#}", what.title()))?;
                worker::give_back(home, slug, &what.id);
            }
        }
        Ok(())
    }

    /// Whether a session that was started is not listed by its harness yet,
    /// so what its hooks tell goes by: looked for again in a while, which
    /// this waits for.
    fn waits_for_listing(&self, seen: &Seen) -> bool {
        let Ok(Some(t)) = topic::read(self.home, self.slug) else {
            return false;
        };
        let over = topic::interrupted(&t, Timestamp::now());
        let waits = !t.paused && t.starting.iter().any(|s| s.row.is_some() && !over.contains(&s));
        if waits {
            self.pause(seen);
        }
        waits
    }

    /// Waits for `REMIND`, or until there is more to settle.
    fn pause(&self, seen: &Seen) {
        let until = Instant::now() + REMIND;
        while Instant::now() < until && !self.more(seen) {
            std::thread::sleep(TICK);
        }
    }

    /// Waits while one of `keys` is being told of mail: a Claude woken so
    /// ends and is carried on as a new session, which is not yet known.
    fn told<'k>(&self, keys: impl Iterator<Item = &'k str> + Clone) {
        let until = Instant::now() + TOLD_WAIT;
        while keys.clone().any(|k| mail::is_told_now(self.home, k)) && Instant::now() < until {
            std::thread::sleep(TICK);
        }
    }

    /// The sessions filed in the topic that its files do not have yet, added.
    fn reconcile(&self, entries: &[Entry]) {
        let mut added = Ok(Vec::new());
        let read = Config::change(self.home, |c| {
            added = topic::reconcile(self.home, self.slug, &c.list, entries.iter().map(|e| &e.row));
        });
        if let Err(e) = read {
            tracing::warn!("topic {}: {e:#}", self.slug);
        }
        match added {
            Ok(added) => {
                for (key, harness) in added {
                    topic::catch_up(self.home, self.slug, &key, &harness);
                }
            }
            Err(e) => tracing::warn!("topic {}: {e}", self.slug),
        }
    }

    /// The coordinator, where it can be told. One that is gone is kept as
    /// such, and the log says so once; where a harness did not list its
    /// sessions (`all_listed`), it is not known to be.
    fn boss<'e>(&self, t: &Topic, entries: &'e [Entry], all_listed: bool) -> Result<Option<&'e Entry>> {
        let Some(key) = &t.coordinator else { return Ok(None) };
        let entry = entries.iter().find(|e| e.key == *key);
        // One of its harness's own is carried on by its mail, at rest or not.
        let there = entry.filter(|e| e.row.source != Source::Held || !over(e.row.state));
        if there.is_none() && entry.is_none() && !all_listed {
            return Ok(None);
        }
        if there.is_some() == t.gone.is_some() {
            topic::change(self.home, self.slug, |t| {
                t.gone = there.is_none().then(Timestamp::now);
            })?;
            let did = if there.is_some() {
                "coordinator-back"
            } else {
                "coordinator-gone"
            };
            topic::log(self.home, self.slug, did, serde_json::json!({ "session": key }));
        }
        Ok(there)
    }

    /// `text` mailed to the coordinator from Relay, and logged.
    fn mail(&self, boss: &Entry, text: &str) -> Result<()> {
        let to = boss.recipient(boss.key.clone(), true);
        mcp::deliver(
            self.home,
            self.server.harnesses(),
            to,
            mcp::FROM_RELAY,
            mcp::FROM_RELAY,
            text,
        )
        .map_err(anyhow::Error::msg)?;
        topic::log(self.home, self.slug, "report", serde_json::json!({ "text": text }));
        Ok(())
    }

    /// Nudges the coordinator again while it is idle with mail it was not
    /// told of: where its harness has no other way in (`sessions.nudge`), a
    /// nudge that came too soon after the last would leave it waiting for a
    /// turn nobody starts.
    fn remind(&self, seen: &Seen) {
        for _ in 0..REMINDS {
            let boss = || topic::read(self.home, self.slug).ok()??.coordinator;
            let untold = boss().is_some_and(|key| {
                let newest = mail::waiting(self.home, &key).iter().map(|m| m.at).max();
                newest.is_some_and(|n| mail::told(self.home, &key).is_none_or(|t| t < n)) && nudged(self.home, &key)
            });
            if !untold {
                return;
            }
            self.pause(seen);
            if self.more(seen) {
                return;
            }
            let (entries, _) = self.server.entries(sessions::list(self.home));
            let Some(key) = boss() else { return };
            if let Some(e) = entries.iter().find(|e| e.key == key)
                && let Some(m) = mail::waiting(self.home, &key).last()
            {
                let to = e.recipient(key, true);
                mcp::tell(self.home, self.server.harnesses(), &to, &m.from, mcp::FROM_RELAY, m.at);
            }
        }
    }
}

/// Whether the held session `key` runs a harness that is only nudged.
fn nudged(home: &Home, key: &str) -> bool {
    rl_core::is_component(key)
        && sessions::read_meta(&home.session_dir(key)).is_ok_and(|m| {
            registry()
                .profile(&m.harness)
                .and_then(|p| p.sessions.as_ref())
                .is_some_and(|s| s.nudge.is_some())
        })
}

/// Whether a session that stands so is over: ended, or its holder gone.
fn over(s: RunState) -> bool {
    s.is_terminal() || s == RunState::Stale
}

/// What one worker came to, from its events and its row.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Came {
    /// When the last turn it did not itself report ended.
    turn: Option<Timestamp>,
    /// When its last turn ended, reported by itself or not.
    turn_ended: Option<Timestamp>,
    /// It waits on you now, for this.
    needs: Option<String>,
    /// When it ended, where it has; `Some(None)`: it goes on after all.
    ended: Option<Option<Timestamp>>,
}

/// What the topic's workers came to, by mail key.
#[derive(Debug, Default)]
struct Heard(BTreeMap<String, Came>);

impl Heard {
    fn of<'e>(home: &Home, t: &Topic, events: impl Iterator<Item = &'e Event>, entries: &[Entry]) -> Self {
        let mut all: BTreeMap<String, Came> = BTreeMap::new();
        let row = |key: &str| entries.iter().find(|e| e.key == key).map(|e| &e.row);
        for e in events {
            let key = mail::now(home, &e.key);
            // Not the coordinator's, nor one's that left the topic.
            let Some(w) = t.workers.get(&key) else { continue };
            let c = all.entry(key.clone()).or_default();
            let before = c.turn_ended.or(w.turn_ended);
            match e.kind {
                // Told already, by a settle that could not delete it.
                Kind::TurnEnded if before.is_some_and(|b| e.at <= b) => {}
                Kind::TurnEnded => {
                    let itself = w.mailed.is_some_and(|m| m <= e.at && before.is_none_or(|b| m > b));
                    if !itself {
                        c.turn = Some(e.at);
                    }
                    c.turn_ended = Some(e.at);
                    (c.needs, c.ended) = (None, Some(None));
                }
                Kind::Needs => {
                    c.needs = Some(e.waits_for.clone().unwrap_or_else(|| "an answer".into()));
                    c.ended = Some(None);
                }
                // Carried on as another (`mail::now`), or a held session that
                // only went on to another conversation: not its end.
                Kind::Ended
                    if key != e.key || row(&key).is_some_and(|r| r.source == Source::Held && !over(r.state)) => {}
                Kind::Ended => (c.needs, c.ended) = (None, Some(Some(e.at))),
            }
        }
        // One that no hook told of: killed, or its harness has no such hook.
        for (key, w) in &t.workers {
            if w.ended.is_none() && !mail::is_told_now(home, key) && row(key).is_some_and(|r| over(r.state)) {
                let c = all.entry(key.clone()).or_default();
                c.needs = None;
                if c.ended.flatten().is_none() {
                    c.ended = Some(Some(Timestamp::now()));
                }
            }
        }
        Self(all)
    }

    /// One line a worker; nothing of one the coordinator closed.
    fn report(&self, home: &Home, t: &Topic, entries: &[Entry]) -> Vec<String> {
        let mut lines = Vec::new();
        for (key, c) in &self.0 {
            let Some(w) = t.workers.get(key).filter(|w| w.mark == Mark::Open) else {
                continue;
            };
            let entry = entries.iter().find(|e| e.key == *key);
            let mut said = Vec::new();
            if c.turn.is_some() {
                let id = entry.map_or(key.as_str(), |e| e.row.session.session_id.as_str());
                said.push(match last_reply(home, &w.harness, id) {
                    Some(r) => format!("finished a turn: {r}"),
                    None => "finished a turn".into(),
                });
            }
            if let Some(what) = &c.needs {
                said.push(format!("needs the person: {what}"));
            }
            // Stopped by the coordinator, it is known to have.
            if c.ended.flatten().is_some() && w.ended.is_none() {
                said.push("ended".into());
            }
            if !said.is_empty() {
                let who = entry.map_or(key.as_str(), |e| e.address.as_str());
                lines.push(format!("{who} {}", said.join(" · ")));
            }
        }
        lines
    }

    /// Keeps what was told in the topic, once it was.
    fn keep(&self, t: &mut Topic) {
        for (key, c) in &self.0 {
            let Some(w) = t.workers.get_mut(key) else { continue };
            w.turn_ended = c.turn_ended.or(w.turn_ended);
            if let Some(ended) = c.ended {
                w.ended = ended;
            }
        }
    }
}

/// The start of the last reply of `harness`'s session `id`, on one line,
/// where Relay keeps it.
fn last_reply(home: &Home, harness: &str, id: &str) -> Option<String> {
    let a = registry().profile(harness)?.annotate.as_ref()?;
    let text = replies::reply(home, harness, id, a).ok()?;
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    Some(topic::start_of(&line, REPLY)).filter(|l| !l.is_empty())
}

#[cfg(test)]
mod tests;
