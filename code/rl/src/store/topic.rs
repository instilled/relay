//! A topic with a coordinator, as plain files: `topics/<slug>/`, the slug
//! made from its name whatever its case. `topic.json` (`Topic`) says who
//! coordinates it, its workers, what waits to start; `brief.md` is what you
//! want done, `memory.md` what the coordinator wrote down, `log.jsonl` what
//! happened, and `events/` what the sessions' hooks told and `rl topic settle`
//! has not dealt with yet. A topic without a coordinator has none of it, and
//! with no such topic there is no `topics/`.
//!
//! Sessions are named by mail key, which a hook knows without asking a
//! harness (`mcp::own_keys`). Each read resolves them through `mail::now`, so
//! a Claude carried on as a new session is the same worker. What the list
//! groups by stays `ListPrefs::topic_of`; `file` keeps the two together.
//!
//! Where both locks are needed, `config.json`'s is taken first.

use super::{mail, sessions, state};
use crate::config::ListPrefs;
use crate::sources::{Harness, Row, RowKey};
use jiff::{SignedDuration, Timestamp};
use rl_core::state::RunKind;
use rl_core::{Home, atomic};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// How many workers may be open at once, where you set no other.
pub const LIMIT: usize = 6;
/// How many messages two workers may exchange before you or the coordinator
/// has a word.
pub const EXCHANGES: u32 = 20;
/// How long a started session may take to be listed before its place is free
/// again.
const UNLISTED: SignedDuration = SignedDuration::from_mins(10);

const TOPIC: &str = "topic.json";
pub const BRIEF: &str = "brief.md";
pub const MEMORY: &str = "memory.md";
const LOG: &str = "log.jsonl";
const EVENTS: &str = "events";

/// How the coordinator marked a worker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mark {
    Open,
    Review,
    Done,
}

impl Mark {
    pub fn word(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Review => "review",
            Self::Done => "done",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Worker {
    pub harness: String,
    pub mark: Mark,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// When the last of its turns that was dealt with ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_ended: Option<Timestamp>,
    /// When it last mailed the coordinator: that turn it reported itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mailed: Option<Timestamp>,
    /// When it ended, where it has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<Timestamp>,
}

impl Worker {
    pub fn new(harness: &str) -> Self {
        Self {
            harness: harness.into(),
            mark: Mark::Open,
            note: None,
            turn_ended: None,
            mailed: None,
            ended: None,
        }
    }

    /// Whether it has one of the topic's places, working or idle.
    pub fn is_open(&self) -> bool {
        self.mark == Mark::Open && self.ended.is_none()
    }
}

/// A worker to start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Queued {
    pub id: String,
    pub task: String,
    pub harness: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub cwd: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub at: Timestamp,
}

impl Queued {
    /// What it is called before there is a session: its name, else the start
    /// of its task.
    pub fn title(&self) -> String {
        let task = || self.task.split_whitespace().collect::<Vec<_>>().join(" ");
        self.name.clone().unwrap_or_else(|| start_of(&task(), 40))
    }
}

/// A place taken by a start under way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Starting {
    pub what: Queued,
    /// The process starting it: one that is gone did not finish.
    pub pid: u32,
    pub since: Timestamp,
    /// Its row's key once it is there, until its mail key is known too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Topic {
    pub name: String,
    /// The coordinator's mail key; none once you took it out of the topic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coordinator: Option<String>,
    /// When the coordinator was found gone; none while it is there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gone: Option<Timestamp>,
    pub limit: usize,
    pub paused: bool,
    /// By mail key.
    pub workers: BTreeMap<String, Worker>,
    pub queue: Vec<Queued>,
    pub starting: Vec<Starting>,
    /// How many messages two workers exchanged since you or the coordinator
    /// wrote to either, by their keys (`pair`).
    pub exchanged: BTreeMap<String, u32>,
}

impl Topic {
    fn new(name: &str) -> Self {
        Self {
            name: name.into(),
            coordinator: None,
            gone: None,
            limit: LIMIT,
            paused: false,
            workers: BTreeMap::new(),
            queue: Vec::new(),
            starting: Vec::new(),
            exchanged: BTreeMap::new(),
        }
    }

    /// The places taken: the open workers, and the starts under way.
    pub fn taken(&self) -> usize {
        self.workers.values().filter(|w| w.is_open()).count() + self.starting.len()
    }

    pub fn has_place(&self) -> bool {
        self.taken() < self.limit
    }

    pub fn has(&self, key: &str) -> bool {
        self.coordinator.as_deref() == Some(key) || self.workers.contains_key(key)
    }

    /// The session `key` in the topic: a worker, unless it coordinates it.
    /// One already in it stays as it is.
    pub fn add(&mut self, key: &str, harness: &str) {
        if !self.has(key) {
            self.workers.insert(key.into(), Worker::new(harness));
        }
    }

    fn take_out(&mut self, key: &str) {
        self.workers.remove(key);
        if self.coordinator.as_deref() == Some(key) {
            self.coordinator = None;
        }
        self.reset(key);
    }

    /// You or the coordinator wrote to `key`: its exchanges start afresh.
    pub fn reset(&mut self, key: &str) {
        self.exchanged
            .retain(|pair, _| pair.split_once('|').is_none_or(|(a, b)| a != key && b != key));
    }

    /// Every session by the key it has now (`mail::now`).
    fn resolve(&mut self, home: &Home) {
        let now = |k: &str| mail::now(home, k);
        self.coordinator = self.coordinator.take().map(|k| now(&k));
        self.workers = std::mem::take(&mut self.workers)
            .into_iter()
            .map(|(k, w)| (now(&k), w))
            .collect();
        self.exchanged = std::mem::take(&mut self.exchanged)
            .into_iter()
            .filter_map(|(k, n)| k.split_once('|').map(|(a, b)| (pair(&now(a), &now(b)), n)))
            .collect();
    }
}

/// The two workers `a` and `b`, in either order.
pub fn pair(a: &str, b: &str) -> String {
    let (a, b) = if a <= b { (a, b) } else { (b, a) };
    format!("{a}|{b}")
}

/// The first `n` characters of `s`, with `…` where there is more.
pub fn start_of(s: &str, n: usize) -> String {
    match s.char_indices().nth(n) {
        Some((at, _)) => format!("{}…", s[..at].trim_end()),
        None => s.to_string(),
    }
}

/// The folder of the topic `name`, whatever its case: one path component
/// that cannot leave `topics/` (`mail::component`).
pub fn slug(name: &str) -> String {
    mail::component(&name.to_ascii_lowercase())
}

pub fn dir(home: &Home, slug: &str) -> PathBuf {
    home.topics_dir().join(slug)
}

/// The topic `slug`; none where it has no coordinator's folder.
pub fn read(home: &Home, slug: &str) -> io::Result<Option<Topic>> {
    let mut t: Option<Topic> = atomic::read_json(&dir(home, slug).join(TOPIC))?;
    if let Some(t) = &mut t {
        t.resolve(home);
    }
    Ok(t)
}

/// Every coordinated topic, by slug. One that does not read is passed over.
pub fn all(home: &Home) -> Vec<(String, Topic)> {
    let Ok(entries) = std::fs::read_dir(home.topics_dir()) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|slug| rl_core::is_component(slug))
        .filter_map(|slug| {
            let t = read(home, &slug)
                .inspect_err(|e| tracing::warn!("topic {slug}: {e}"))
                .ok()??;
            Some((slug, t))
        })
        .collect()
}

/// The topic one of `keys` (a session's, `mcp::own_keys`) is in, and that key.
pub fn of(home: &Home, keys: &[String]) -> Option<(String, Topic, String)> {
    all(home).into_iter().find_map(|(slug, t)| {
        let key = keys.iter().find(|k| t.has(k))?.clone();
        Some((slug, t, key))
    })
}

/// Changes the topic `slug` under its lock, no other process's change lost;
/// none where there is no such topic. One that does not read is an error,
/// and left as it is.
pub fn change<T>(home: &Home, slug: &str, f: impl FnOnce(&mut Topic) -> T) -> io::Result<Option<T>> {
    let dir = dir(home, slug);
    if !dir.is_dir() {
        return Ok(None);
    }
    // The lock is beside the folder (`<slug>.lock`), so it outlives `end`.
    atomic::locked(&dir, || {
        let Some(mut t) = read(home, slug)? else {
            return Ok(None);
        };
        let was = t.clone();
        let out = f(&mut t);
        if t != was {
            atomic::write_json(&dir.join(TOPIC), &t)?;
        }
        Ok(Some(out))
    })?
}

/// Makes `key` the topic's coordinator, in place of any before it (a worker
/// from now on: `reconcile`); the topic's files are made where there are
/// none. Its slug.
pub fn coordinate(home: &Home, name: &str, key: &str) -> io::Result<String> {
    let slug = slug(name);
    let dir = dir(home, &slug);
    for d in [home.topics_dir(), dir.clone(), dir.join(EVENTS)] {
        private_dir(&d)?;
    }
    atomic::locked(&dir, || -> io::Result<()> {
        if atomic::read_json::<Topic>(&dir.join(TOPIC))?.is_none() {
            atomic::write_json(&dir.join(TOPIC), &Topic::new(name))?;
        }
        if !dir.join(BRIEF).exists() {
            atomic::write(&dir.join(BRIEF), b"")?;
        }
        Ok(())
    })??;
    change(home, &slug, |t| {
        if t.coordinator.as_deref() != Some(key) {
            t.take_out(key);
            t.coordinator = Some(key.into());
        }
        t.gone = None;
    })?;
    log(home, &slug, "coordinate", serde_json::json!({ "session": key }));
    Ok(slug)
}

fn private_dir(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
}

/// The topic's files gone, and no session. False where there were none.
pub fn end(home: &Home, slug: &str) -> io::Result<bool> {
    let dir = dir(home, slug);
    if !dir.is_dir() {
        return Ok(false);
    }
    atomic::locked(&dir, || {
        // Away first, in one step: a hook may be leaving an event.
        let gone = home.topics_dir().join(format!(".{slug}.{}", std::process::id()));
        std::fs::rename(&dir, &gone)?;
        std::fs::remove_dir_all(&gone).map(|()| true)
    })??;
    // With none left `topics/` goes too, so a hook has nothing to look into.
    let _ = std::fs::remove_file(dir.with_file_name(format!("{slug}.lock")));
    let _ = std::fs::remove_dir(home.topics_dir());
    Ok(true)
}

/// Appends a line to the topic's log: when, what was done, and `more`. One
/// write, so two at once never mix. Never fails its caller.
pub fn log(home: &Home, slug: &str, did: &str, more: serde_json::Value) {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut line = serde_json::json!({ "at": Timestamp::now(), "did": did });
    if let (Some(line), serde_json::Value::Object(more)) = (line.as_object_mut(), more) {
        line.extend(more);
    }
    let wrote = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(dir(home, slug).join(LOG))
        .and_then(|mut f| f.write_all(format!("{line}\n").as_bytes()));
    if let Err(e) = wrote {
        tracing::warn!("topic {slug}: not logged: {e}");
    }
}

/// What a session's hook told of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    TurnEnded,
    Needs,
    Ended,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    /// The session's mail key as it was then.
    pub key: String,
    pub kind: Kind,
    /// What it waits for (`Needs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits_for: Option<String>,
    pub at: Timestamp,
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Leaves `e` for `settle`.
pub fn tell(home: &Home, slug: &str, e: &Event) -> io::Result<()> {
    let name = format!(
        "{:020}-{}-{}.json",
        e.at.as_nanosecond(),
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    atomic::write_json(&dir(home, slug).join(EVENTS).join(name), e)
}

/// The events waiting, oldest first, each with its file.
pub fn events(home: &Home, slug: &str) -> Vec<(PathBuf, Event)> {
    let Ok(entries) = std::fs::read_dir(dir(home, slug).join(EVENTS)) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    files
        .into_iter()
        .filter_map(|p| Some((p.clone(), atomic::read_json(&p).ok()??)))
        .collect()
}

/// The mail key and harness of the row `row`, where Relay's own files say
/// them, and whether it is an agent's: a harness's own session (`n:…`) is
/// known by its conversation only once it is listed.
fn agent_of(home: &Home, row: &str) -> Option<(String, String)> {
    match RowKey::parse(row)? {
        RowKey::Held(name) => {
            let meta = sessions::read_meta(&home.session_dir(name)).ok()?;
            (meta.kind == RunKind::Agent).then_some((meta.name, meta.harness))
        }
        RowKey::Elsewhere { harness, id } => Some((id.into(), harness.into())),
        RowKey::Own { .. } => None,
    }
}

/// Files the row `row` under the topic `name` (none: takes it out of its
/// own), in the list's prefs and, where the topic has a coordinator, in its
/// files. `listed`: the row, where it is on the list; one that is not yet is
/// found by `settle` (`reconcile`). The topic's spelling.
///
/// Called with `config.json`'s lock held, as the prefs are changed.
pub fn file(home: &Home, list: &mut ListPrefs, row: &str, listed: Option<&Row>, name: Option<&str>) -> Option<String> {
    let kept = list.set_topic(row, name);
    let topics = all(home);
    if topics.is_empty() {
        return kept;
    }
    let to = kept.as_deref().map(slug);
    let who = match listed {
        Some(r) => (r.kind == RunKind::Agent).then(|| (crate::mcp::mail_key(r), r.harness.clone())),
        None => agent_of(home, row),
    };
    for (slug, t) in &topics {
        let here = to.as_ref() == Some(slug);
        if let Some((key, harness)) = who.as_ref().filter(|(key, _)| here || t.has(key)) {
            let changed = change(home, slug, |t| {
                if here {
                    t.starting.retain(|s| s.row.as_deref() != Some(row));
                    t.add(key, harness);
                } else {
                    t.take_out(key);
                }
            });
            if let Err(e) = changed {
                tracing::warn!("{row} not filed in topic {slug}: {e}");
            }
        }
        if here || who.as_ref().is_some_and(|(key, _)| t.has(key)) {
            settle_soon(home, slug);
        }
    }
    kept
}

/// The sessions among `rows` that the list has in the topic and its files do
/// not (filed before their mail key was known, or before the topic had a
/// coordinator): its workers from now on. Each one's key and harness. Called
/// with `config.json`'s lock held, so nothing is being filed or taken out.
pub fn reconcile<'a>(
    home: &Home,
    slug: &str,
    list: &ListPrefs,
    rows: impl Iterator<Item = &'a Row>,
) -> io::Result<Vec<(String, String)>> {
    let found: Vec<(&Row, String)> = rows
        .filter(|r| r.kind == RunKind::Agent)
        .filter(|r| list.topic_of.get(&r.key).is_some_and(|t| self::slug(t) == slug))
        .map(|r| (r, mail::now(home, &crate::mcp::mail_key(r))))
        .collect();
    let added = change(home, slug, |t| {
        let mut added = Vec::new();
        for (r, key) in &found {
            t.starting.retain(|s| s.row.as_deref() != Some(&r.key));
            if !t.has(key) {
                t.add(key, &r.harness);
                added.push((key.clone(), r.harness.clone()));
            }
        }
        added
    })?;
    Ok(added.unwrap_or_default())
}

/// Leaves the event that the session `key`'s hooks could not: it ended a turn
/// or came to wait on you before it was known as the topic's. What they said
/// last is in its state file; one that only started has told nothing yet.
pub fn catch_up(home: &Home, slug: &str, key: &str, harness: &str) {
    let held = Some(home.session_dir(key).join(sessions::HOOK)).filter(|p| rl_core::is_component(key) && p.exists());
    let Some(s) = held
        .or_else(|| state::path(home, harness, key))
        .and_then(|p| state::read(&p).ok().flatten())
    else {
        return;
    };
    let kind = match s.state {
        state::Said::Idle if s.at > s.started => Kind::TurnEnded,
        state::Said::Waiting => Kind::Needs,
        _ => return,
    };
    let e = Event {
        key: key.into(),
        kind,
        waits_for: s.detail,
        at: s.at,
    };
    if let Err(e) = tell(home, slug, &e) {
        tracing::warn!("topic {slug}: {key} not caught up with: {e}");
    }
}

/// The conversation `was` of `h`'s carries on as its new session `id` (the
/// list's `enter`): where it is in a topic, its mail key moves to the new
/// one's (`mail::moved`), and with it its place there.
pub fn carried(home: &Home, h: &dyn Harness, was: &str, id: &str) {
    if of(home, &[was.to_string()]).is_none() {
        return;
    }
    let Some(key) = conversation(h, id) else {
        return tracing::warn!("{was} carries on as {id}, which is not listed: its topic has lost it");
    };
    if let Err(e) = mail::moved(home, was, &key) {
        tracing::warn!("{was} not moved to {key}: {e}");
    }
}

/// The conversation of `h`'s own session `id`, as it lists it: what hooks
/// and the session's own calls know it by.
pub fn conversation(h: &dyn Harness, id: &str) -> Option<String> {
    (0..3).find_map(|_| {
        let rows = h.sessions(crate::mcp::LIST_WAIT).rows().unwrap_or_default();
        rows.into_iter().find(|r| r.id == id).map(|r| r.session_id)
    })
}

/// You wrote to the session `key`: its exchanges start afresh.
pub fn you_wrote(home: &Home, key: &str) {
    if let Some((slug, t, key)) = of(home, &[key.to_string()])
        && !t.exchanged.is_empty()
        && let Err(e) = change(home, &slug, |t| t.reset(&key))
    {
        tracing::warn!("topic {slug}: {e}");
    }
}

/// The session `key` is removed for good: no topic's any longer, so a new
/// session of its name inherits no place in one.
pub fn forget(home: &Home, key: &str) {
    for (slug, t) in all(home) {
        if t.has(key) {
            if let Err(e) = change(home, &slug, |t| t.take_out(key)) {
                tracing::warn!("topic {slug} still names {key}: {e}");
            }
            settle_soon(home, &slug);
        }
    }
}

/// The starts under way that will come to nothing: the process of one is
/// gone, or its session (`row`) was never listed.
pub fn interrupted(t: &Topic, now: Timestamp) -> Vec<&Starting> {
    t.starting
        .iter()
        .filter(|s| match s.row {
            Some(_) => now.duration_since(s.since) > UNLISTED,
            None => !rl_core::pid_alive(s.pid),
        })
        .collect()
}

/// Left in the topic's folder by `settle_soon`: who is settling it already
/// does so once more.
const AGAIN: &str = "again";

pub fn is_asked_again(home: &Home, slug: &str) -> bool {
    dir(home, slug).join(AGAIN).exists()
}

/// It is being settled from here on: only what comes after asks again.
pub fn take_asked_again(home: &Home, slug: &str) {
    let _ = std::fs::remove_file(dir(home, slug).join(AGAIN));
}

/// Runs `rl topic settle <slug>` detached and lets it go: a session of its
/// own, no stdio, so it outlives the hook that started it, its timeout and
/// its terminal, and holds no pipe its agent waits on. Nothing under unit
/// tests, whose executable is not `rl`.
pub fn settle_soon(home: &Home, slug: &str) {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    // Not atomic: it is empty, and only there or not.
    let _ = std::fs::write(dir(home, slug).join(AGAIN), b"");
    if cfg!(test) {
        return;
    }
    let Some(rl) = rl_core::own_exe() else { return };
    let mut cmd = Command::new(rl);
    cmd.args(["topic", "settle", slug])
        // Not in the agent's folder, which may be a worktree soon gone.
        .current_dir(home.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // It speaks for the topic, not for the session whose hook ran it.
        .env_remove(rl_core::SESSION_ENV)
        .env_remove(rl_core::AGENT_ENV);
    // SAFETY: `setsid` is async-signal-safe, and nothing else runs between
    // the fork and the exec.
    unsafe {
        cmd.pre_exec(|| nix::unistd::setsid().map(drop).map_err(io::Error::from));
    }
    match cmd.spawn() {
        // Waited for, where this process lives on: no zombie is left.
        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
        Err(e) => tracing::warn!("topic {slug}: settle did not start: {e}"),
    }
}

#[cfg(test)]
mod tests;
