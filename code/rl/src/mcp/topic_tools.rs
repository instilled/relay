//! The tools of a topic with a coordinator (`store::topic`): `topic_*` and
//! `send_same_topic`. Who the caller is, and so its role, is never taken on
//! its word: its environment or the id its harness puts on the call says it
//! (`me_in_topic`). One known only by the `from` it passes may do what any
//! worker may, and never what the coordinator does.

use super::*;
use crate::store::replies;
use crate::store::topic::{EXCHANGES, Mark, Queued, Topic};
use crate::worker::{self, COORDINATOR};

/// How much of a message the log keeps.
const LOGGED: usize = 200;
/// How many lines of a session's screen `topic_read` gives.
const PEEK_ROWS: usize = 60;

/// The caller in its topic.
struct Me {
    slug: String,
    topic: Topic,
    key: String,
    /// Whether it coordinates it.
    coordinates: bool,
}

/// Mail that goes between two sessions of a topic.
pub(super) struct Route {
    slug: String,
    from: String,
    to: String,
    /// Whether it is a worker's to the coordinator: it reported itself.
    reports: bool,
}

impl Server {
    /// The keys the caller is known by, by what the model cannot say
    /// otherwise; none where nothing tells.
    pub(super) fn proven_keys(&self, meta: &Value) -> Vec<String> {
        if self.caller.relay_session.is_some() || self.caller.session_id.is_some() {
            return own_keys(&self.home, &self.caller);
        }
        match self.call_id(meta) {
            Some(id) => own_keys(
                &self.home,
                &Caller {
                    session_id: Some(id),
                    ..self.caller.clone()
                },
            ),
            None => Vec::new(),
        }
    }

    /// The caller's topic and its role there. `from` is taken only where
    /// nothing proves who it is, as `send_same_project` takes it (`proven`),
    /// and never for the coordinator.
    fn me_in_topic(&self, args: &Value, meta: &Value) -> Result<Me, String> {
        const NONE: &str = "this session is in no topic with a coordinator; the person makes one with `rl topic coordinate <topic> <session>`";
        let proven = self.proven_keys(meta);
        if !proven.is_empty() {
            let (slug, topic, key) = topic::of(&self.home, &proven).ok_or(NONE)?;
            return Ok(Me {
                coordinates: topic.coordinator.as_deref() == Some(&key),
                slug,
                topic,
                key,
            });
        }
        let config = Config::load(&self.home).map(|c| c.list.names).unwrap_or_default();
        let (entries, _) = self.entries(sessions::list(&self.home));
        if arg(args, "from").is_none() {
            return Err(
                "this needs `from`: your own address (who lists it); this session's address is not known".into(),
            );
        }
        let me = self.proven(&entries, &Names::new(&config), args, meta)?;
        let (slug, topic, key) = topic::of(&self.home, &mail::with_was(&self.home, me.keys())).ok_or(NONE)?;
        if topic.coordinator.as_deref() == Some(&key) {
            return Err(format!(
                "`{}` coordinates its topic, and Relay cannot tell that this session is it: nothing was done",
                me.address
            ));
        }
        Ok(Me {
            slug,
            topic,
            key,
            coordinates: false,
        })
    }

    /// The caller, where it is proven to be its topic's coordinator.
    fn coordinator(&self, tool: &str, meta: &Value) -> Result<Me, String> {
        if self.proven_keys(meta).is_empty() {
            return Err(format!(
                "{tool} is the coordinator's, and Relay cannot tell which session this is: nothing was done"
            ));
        }
        let me = self.me_in_topic(&Value::Null, meta)?;
        if !me.coordinates {
            return Err(format!(
                "{tool} is the coordinator's, and this session is a worker in `{}`: ask it with send_same_topic, `to` \"{COORDINATOR}\"",
                me.topic.name
            ));
        }
        Ok(me)
    }

    /// The worker `name` says, by its key and its entry where it is listed.
    fn worker<'a>(&self, entries: &'a [Entry], t: &Topic, name: &str) -> Result<(String, Option<&'a Entry>), String> {
        let found = resolve(entries, name);
        let key = match &found {
            Ok(e) => mail::now(&self.home, &e.key),
            // Ended, and on no list any more.
            Err(_) => mail::now(&self.home, name),
        };
        if t.workers.contains_key(&key) {
            return Ok((key.clone(), entries.iter().find(|e| e.key == key)));
        }
        found?;
        Err(format!(
            "`{name}` is no worker in `{}`; topic_status lists them",
            t.name
        ))
    }

    pub(super) fn topic_start(&self, args: &Value, meta: &Value) -> Result<String, String> {
        let me = self.coordinator("topic_start", meta)?;
        let line = |k: &str| match arg(args, k).map(str::trim) {
            Some(v) if v.is_empty() || v.chars().any(char::is_control) => Err(format!("`{k}` is one line, not empty")),
            v => Ok(v.map(str::to_string)),
        };
        let task = arg(args, "task")
            .filter(|t| !t.trim().is_empty())
            .ok_or("topic_start needs `task`: what the worker is to do")?;
        let (entries, _) = self.entries(sessions::list(&self.home));
        let mine = entries.iter().find(|e| e.key == me.key).map(|e| &e.row);
        let harness = match line("harness")? {
            Some(h) => h,
            None => mine.map_or_else(|| self.caller.harness.clone(), |r| r.harness.clone()),
        };
        let found = (self.harnesses)(&harness).filter(|h| h.info().kind == RunKind::Agent);
        match found {
            None => return Err(format!("no harness `{harness}`: nothing was started")),
            Some(h) if !h.info().found => {
                return Err(format!("{harness} is not on this machine: nothing was started"));
            }
            Some(_) => {}
        }
        let base = mine
            .map(|r| r.cwd.clone())
            .or_else(|| self.folder.clone())
            .ok_or("topic_start needs `cwd`: Relay does not know your folder")?;
        let cwd = match line("cwd")? {
            Some(c) => base.join(crate::tui::expand(&c)),
            None => base,
        };
        if !cwd.is_dir() {
            return Err(format!("no such folder: {}", cwd.display()));
        }
        let at = Timestamp::now();
        let what = Queued {
            id: format!("q{}", at.as_millisecond()),
            task: task.to_string(),
            harness,
            name: line("name")?,
            cwd,
            branch: line("branch")?,
            at,
        };
        let (what, took) = topic::change(&self.home, &me.slug, |t| {
            let mut what = what;
            // Two asked in the same millisecond.
            while t
                .queue
                .iter()
                .chain(t.starting.iter().map(|s| &s.what))
                .any(|q| q.id == what.id)
            {
                what.id.push('b');
            }
            let took = worker::take(t, &what);
            if !took {
                t.queue.push(what.clone());
            }
            (what, took)
        })
        .map_err(|e| format!("could not take a place: {e}"))?
        .ok_or("the topic has ended")?;
        if !took {
            topic::log(
                &self.home,
                &me.slug,
                "queue",
                json!({ "id": what.id, "task": what.task }),
            );
            // A place may be one whose start was interrupted.
            topic::settle_soon(&self.home, &me.slug);
            let why = if me.topic.paused {
                "the topic is paused".to_string()
            } else {
                format!("{} are open, which is the limit", me.topic.limit)
            };
            return Ok(format!(
                "queued as {}: {why}. It starts once there is a place: mark finished workers done or review",
                what.id
            ));
        }
        match worker::start(&self.home, &self.harnesses, &me.slug, &what) {
            Ok(begun) => {
                let (entries, _) = self.entries(sessions::list(&self.home));
                let e = entries.iter().find(|e| e.row.key == begun.row);
                let address = e.map_or(begun.row.as_str(), |e| e.address.as_str());
                let by_mail = if begun.by_mail {
                    format!(
                        " · {} takes no prompt as it starts: its task waits for it as mail",
                        what.harness
                    )
                } else {
                    String::new()
                };
                Ok(format!(
                    "started {address} ({}) · you are told when it finishes a turn{by_mail}",
                    what.harness
                ))
            }
            Err(e) => {
                worker::give_back(&self.home, &me.slug, &what.id);
                topic::log(
                    &self.home,
                    &me.slug,
                    "start-failed",
                    json!({ "task": what.task, "why": format!("{e:#}") }),
                );
                topic::settle_soon(&self.home, &me.slug);
                Err(format!("not started: {e:#}"))
            }
        }
    }

    pub(super) fn topic_status(&self, args: &Value, meta: &Value) -> Result<String, String> {
        let me = self.me_in_topic(args, meta)?;
        let role = if me.coordinates {
            "you coordinate it"
        } else {
            "you are a worker in it"
        };
        Ok(format!("{role}\n{}", self.topic_text(&me.topic, Some(&me.key))))
    }

    /// The topic `t` in words, `me` marked: a line a session, then what
    /// waits to start.
    pub(crate) fn topic_text(&self, t: &Topic, me: Option<&str>) -> String {
        let (entries, notes) = self.entries(sessions::list(&self.home));
        let you = |key: &str| if me == Some(key) { " · you" } else { "" };
        let who = |key: &str| -> (String, String) {
            match entries.iter().find(|e| e.key == key) {
                Some(e) => {
                    let title = e.title.as_ref().map(|t| format!(" ({t})")).unwrap_or_default();
                    let words = if e.row.words.is_empty() {
                        "running"
                    } else {
                        &e.row.words
                    };
                    let pr = match self.open_pr(&e.row.cwd) {
                        Ok(Some(n)) => format!(" · PR #{n} open"),
                        _ => String::new(),
                    };
                    (
                        format!("{}{title} · {}", e.address, e.row.harness),
                        format!("{words}{pr} · {}", rl_core::display_path(&e.row.cwd)),
                    )
                }
                None => (key.to_string(), "not listed".into()),
            }
        };
        let paused = if t.paused { " · paused" } else { "" };
        let mut out = format!("{} · {} of {} places taken{paused}", t.name, t.taken(), t.limit);
        match &t.coordinator {
            Some(key) => {
                let (name, stands) = who(key);
                out.push_str(&format!("\ncoordinator: {name} · {stands}{}", you(key)));
            }
            None => out.push_str("\nno coordinator"),
        }
        for (key, w) in &t.workers {
            let (name, stands) = who(key);
            let stands = if w.ended.is_some() { "ended".into() } else { stands };
            let note = w.note.as_ref().map(|n| format!(" · {n}")).unwrap_or_default();
            out.push_str(&format!("\n{name} · {} · {stands}{note}{}", w.mark.word(), you(key)));
        }
        for s in &t.starting {
            out.push_str(&format!("\nstarting: {} ({})", s.what.title(), s.what.harness));
        }
        for q in &t.queue {
            out.push_str(&format!("\nqueued: {} · {} ({})", q.id, q.title(), q.harness));
        }
        for n in notes {
            out.push_str(&format!("\n({n})"));
        }
        out
    }

    pub(super) fn topic_read(&self, args: &Value, meta: &Value) -> Result<String, String> {
        let me = self.coordinator("topic_read", meta)?;
        let name = arg(args, "session").ok_or("topic_read needs `session`: a worker's address")?;
        let (entries, _) = self.entries(sessions::list(&self.home));
        let (key, e) = self.worker(&entries, &me.topic, name)?;
        let harness = &me.topic.workers[&key].harness;
        let Some(h) = (self.harnesses)(harness) else {
            return Err(format!("no harness `{harness}`"));
        };
        if let Some(e) = e {
            // Asked for now, known by the time it is marked.
            let _ = self.open_pr(&e.row.cwd);
        }
        let id = e.map_or(key.as_str(), |e| e.row.session.session_id.as_str());
        if let Some(Ok(reply)) = h.annotate().map(|a| replies::reply(&self.home, harness, id, a)) {
            return Ok(format!("the last reply of {name}:\n{reply}"));
        }
        let Some(e) = e else {
            return Err(format!("`{name}` has ended, and Relay kept no reply of it"));
        };
        match h.peek(&e.row.session, PEEK_ROWS) {
            rl_detect::harness::Peek::Lines(l) => Ok(format!("what {name} shows now:\n{}", l.join("\n"))),
            rl_detect::harness::Peek::Nothing(why) => Err(format!("nothing to read of `{name}`: {why}")),
        }
    }

    pub(super) fn topic_mark(&self, args: &Value, meta: &Value) -> Result<String, String> {
        let me = self.coordinator("topic_mark", meta)?;
        let name = arg(args, "session").ok_or("topic_mark needs `session`: a worker's address")?;
        let mark = match arg(args, "mark") {
            Some("open") => Mark::Open,
            Some("review") => Mark::Review,
            Some("done") => Mark::Done,
            _ => return Err("topic_mark needs `mark`: open, review or done".into()),
        };
        let note = arg(args, "note")
            .map(|n| n.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|n| !n.is_empty());
        let (entries, _) = self.entries(sessions::list(&self.home));
        let (key, e) = self.worker(&entries, &me.topic, name)?;
        if mark == Mark::Done
            && let Some(e) = e
            && let Some(n) = self.open_pr(&e.row.cwd)?
        {
            return Err(format!(
                "PR #{n} of `{name}` is open, so the person has still to decide on it: mark it review"
            ));
        }
        topic::change(&self.home, &me.slug, |t| {
            let full = !t.has_place();
            let w = t.workers.get_mut(&key).ok_or(format!("`{name}` has left the topic"))?;
            if mark == Mark::Open && !w.is_open() && w.ended.is_none() && full {
                return Err(format!(
                    "{} are open, which is the limit: mark another done or review first",
                    t.limit
                ));
            }
            (w.mark, w.note) = (mark, note.clone());
            Ok(())
        })
        .map_err(|e| format!("could not mark it: {e}"))?
        .ok_or("the topic has ended")??;
        topic::log(
            &self.home,
            &me.slug,
            "mark",
            json!({ "session": key, "mark": mark, "note": note }),
        );
        topic::settle_soon(&self.home, &me.slug);
        Ok(format!("{name} is marked {}", mark.word()))
    }

    pub(super) fn topic_stop(&self, args: &Value, meta: &Value) -> Result<String, String> {
        let me = self.coordinator("topic_stop", meta)?;
        let name = arg(args, "session").ok_or("topic_stop needs `session`: a worker's address, or a queued id")?;
        let unqueued = topic::change(&self.home, &me.slug, |t| {
            let was = t.queue.len();
            t.queue.retain(|q| q.id != name);
            t.queue.len() < was
        });
        if unqueued.map_err(|e| format!("could not read the topic: {e}"))? == Some(true) {
            topic::log(&self.home, &me.slug, "stop", json!({ "queued": name }));
            return Ok(format!("{name} is queued no longer"));
        }
        let (entries, _) = self.entries(sessions::list(&self.home));
        let (key, e) = self.worker(&entries, &me.topic, name)?;
        let e = e.ok_or_else(|| format!("`{name}` is not running"))?;
        let h = (self.harnesses)(&e.row.harness).ok_or_else(|| format!("no harness `{}`", e.row.harness))?;
        h.stop(&e.row.session).map_err(|e| format!("not stopped: {e:#}"))?;
        let ended = topic::change(&self.home, &me.slug, |t| {
            if let Some(w) = t.workers.get_mut(&key) {
                w.ended = Some(Timestamp::now());
            }
        });
        if let Err(e) = ended {
            tracing::warn!("topic {}: {e}", me.slug);
        }
        topic::log(&self.home, &me.slug, "stop", json!({ "session": key }));
        topic::settle_soon(&self.home, &me.slug);
        Ok(format!("stopped {name}; its place is free"))
    }

    pub(super) fn topic_memory(&self, args: &Value, meta: &Value) -> Result<String, String> {
        let text = arg(args, "text");
        let me = match text {
            Some(_) => self.coordinator("writing topic_memory", meta)?,
            None => self.me_in_topic(args, meta)?,
        };
        let path = topic::dir(&self.home, &me.slug).join(topic::MEMORY);
        let Some(text) = text else {
            let kept = std::fs::read_to_string(path).unwrap_or_default();
            return Ok(if kept.trim().is_empty() {
                "nothing written down yet".into()
            } else {
                kept
            });
        };
        rl_core::atomic::write(&path, text.as_bytes()).map_err(|e| format!("could not write it: {e}"))?;
        topic::log(
            &self.home,
            &me.slug,
            "memory",
            json!({ "characters": text.chars().count() }),
        );
        Ok("written down".into())
    }

    /// `send`, but only within the caller's topic. A tool of its own for the
    /// same reason as `send_same_project`.
    pub(super) fn send_same_topic(&self, args: &Value, meta: &Value) -> Result<String, String> {
        let to = arg(args, "to").ok_or("send_same_topic needs `to`: a session in your topic (topic_status)")?;
        let text = arg(args, "text").ok_or("send_same_topic needs `text`")?;
        let me = self.me_in_topic(args, meta)?;
        let (entries, notes) = self.entries(sessions::list(&self.home));
        let boss = || {
            let key = me.topic.coordinator.as_ref()?;
            entries.iter().find(|e| e.key == *key).map(|e| e.address.clone())
        };
        let to = match to {
            COORDINATOR => boss().ok_or("the coordinator is not running: nothing was sent")?,
            to => to.to_string(),
        };
        let (key, e, tell) = self.recipient(&entries, &notes, &to)?;
        if !me.topic.has(&key) {
            return Err(format!(
                "`{to}` is not in the topic `{}`: nothing was sent. `send` reaches any session, and may need the person's approval",
                me.topic.name
            ));
        }
        let from = entries
            .iter()
            .find(|e| e.key == me.key)
            .map_or_else(|| me.key.clone(), |e| e.address.clone());
        let route = self.within_topic(std::slice::from_ref(&me.key), &key)?;
        let sent = deliver(
            &self.home,
            &self.harnesses,
            e.recipient(key, tell),
            &from,
            &self.caller.harness,
            text,
        )?;
        self.sent_within(route, text);
        Ok(sent)
    }

    /// What holds for mail from a session with the keys `me` to `to` where
    /// both are in one topic, by whichever tool: a closed worker is opened
    /// again where there is a place for it, and two workers exchange no more
    /// than `EXCHANGES` messages. None where they are not in one, or nothing
    /// proves the sender and it used another tool than `send_same_topic`.
    pub(super) fn within_topic(&self, me: &[String], to: &str) -> Result<Option<Route>, String> {
        let Some((slug, _, from)) = topic::of(&self.home, me).filter(|(_, t, _)| t.has(to)) else {
            return Ok(None);
        };
        if from == to {
            return Err("that is this session itself: nothing was sent".into());
        }
        /// Why it does not go.
        enum No {
            Full(usize),
            Enough { now: bool },
        }
        let went = topic::change(&self.home, &slug, |t| {
            let by = t.coordinator.as_deref() == Some(&from);
            let reports = t.coordinator.as_deref() == Some(to);
            if t.workers.get(to).is_some_and(|w| !w.is_open()) && !t.has_place() {
                return Err(No::Full(t.limit));
            }
            if by {
                t.reset(to);
            } else if !reports {
                let n = t.exchanged.entry(topic::pair(&from, to)).or_default();
                *n = (*n).saturating_add(1);
                if *n > EXCHANGES {
                    return Err(No::Enough {
                        now: *n == EXCHANGES + 1,
                    });
                }
            }
            if let Some(w) = t.workers.get_mut(to).filter(|w| !w.is_open()) {
                (w.mark, w.ended) = (Mark::Open, None);
            }
            Ok(reports)
        });
        match went.map_err(|e| format!("could not read the topic: {e}"))? {
            None => Ok(None),
            Some(Ok(reports)) => Ok(Some(Route {
                slug,
                from,
                to: to.to_string(),
                reports,
            })),
            Some(Err(No::Full(limit))) => Err(format!(
                "`{to}` is closed, and {limit} are open, which is the limit: nothing was sent. The coordinator can mark another done or review"
            )),
            Some(Err(No::Enough { now })) => {
                if now {
                    self.tell_of_exchange(&slug, &from, to);
                }
                Err(format!(
                    "you two exchanged {EXCHANGES} messages, which is as many as go without the coordinator: nothing was sent. Tell it where you stand with send_same_topic, `to` \"{COORDINATOR}\""
                ))
            }
        }
    }

    /// Mail that went (`within_topic`), kept in the topic and its log.
    pub(super) fn sent_within(&self, route: Option<Route>, text: &str) {
        let Some(r) = route else { return };
        if r.reports {
            let kept = topic::change(&self.home, &r.slug, |t| {
                if let Some(w) = t.workers.get_mut(&r.from) {
                    w.mailed = Some(Timestamp::now());
                }
            });
            if let Err(e) = kept {
                tracing::warn!("topic {}: {e}", r.slug);
            }
        }
        topic::log(
            &self.home,
            &r.slug,
            "send",
            json!({ "from": r.from, "to": r.to, "text": topic::start_of(text, LOGGED) }),
        );
    }

    /// Mail from Relay to the coordinator of the topic `slug`: its workers
    /// `a` and `b` are stopped.
    fn tell_of_exchange(&self, slug: &str, a: &str, b: &str) {
        let Some(key) = topic::read(&self.home, slug).ok().flatten().and_then(|t| t.coordinator) else {
            return;
        };
        let (entries, _) = self.entries(sessions::list(&self.home));
        let find = |key: &str| entries.iter().find(|e| e.key == key);
        let Some(boss) = find(&key) else { return };
        let who = |key| find(key).map_or(key, |e| e.address.as_str());
        let text = format!(
            "{} and {} exchanged {EXCHANGES} messages and are stopped there. A message from you to either lets them go on.",
            who(a),
            who(b)
        );
        let to = boss.recipient(key.clone(), true);
        if let Err(e) = deliver(&self.home, &self.harnesses, to, FROM_RELAY, FROM_RELAY, &text) {
            tracing::warn!("topic {slug}: {e}");
        }
        topic::log(&self.home, slug, "report", json!({ "text": text }));
    }

    /// The open pull request of the branch checked out at `dir`, by what
    /// Relay knows of it; asked about in the background where it is due
    /// (`prs`). An error while it is being asked for the first time. None too
    /// where nobody says: no `gh`, or you do not want it asked.
    fn open_pr(&self, dir: &std::path::Path) -> Result<Option<u64>, String> {
        let wanted = Config::load(&self.home).is_ok_and(|c| c.badges.iter().any(|b| b == crate::prs::BADGE));
        if !wanted || tokio::runtime::Handle::try_current().is_err() {
            return Ok(None);
        }
        match self.prs.open_at(dir) {
            crate::prs::OpenAt::Number(n) => Ok(Some(n)),
            crate::prs::OpenAt::None => Ok(None),
            crate::prs::OpenAt::Asking => {
                Err("Relay is asking GitHub whether it has an open pull request: mark it again in a few seconds".into())
            }
        }
    }
}

/// The topic's tools, as `tools/list` says them.
pub(super) fn tools() -> Vec<Value> {
    let worker = json!({ "type": "string", "description": "The worker's address or title, as topic_status lists it." });
    let from = json!({
        "type": "string",
        "description": "Your own address. Only needed where this session's address is not known (see who); never another session's.",
    });
    let tool = |name: &str, description: &str, properties: Value, required: Value| {
        json!({
            "name": name,
            "description": description,
            "inputSchema": {
                "type": "object",
                "properties": properties,
                "required": required,
                "additionalProperties": false,
            },
        })
    };
    vec![
        tool(
            "topic_start",
            "For a topic's coordinator: start another session (a worker) on a task. It gets the topic's brief, your memory and the task, and you are told by mail when it finishes a turn, needs the person, or ends: do not poll. At the topic's limit of open workers it is queued, and starts once you mark another done or review.",
            json!({
                "task": { "type": "string", "description": "What it is to do, and what done means. It knows nothing of this conversation." },
                "harness": { "type": "string", "description": "What runs it: claude, codex, antigravity. Without it, the same as you." },
                "name": { "type": "string", "description": "A short name for it." },
                "cwd": { "type": "string", "description": "The folder it works in, absolute or relative to yours. Without it, yours." },
                "branch": { "type": "string", "description": "A new branch, in a new worktree of its own, off the one checked out in that folder. For work that changes files while others work there." },
            }),
            json!(["task"]),
        ),
        tool(
            "topic_status",
            "Your topic: its coordinator, its workers with how each stands, its mark and its open pull request, and what is queued.",
            json!({ "from": from }),
            json!([]),
        ),
        tool(
            "topic_read",
            "For a topic's coordinator: a worker's last reply in full, or what it shows now where there is none.",
            json!({ "session": worker }),
            json!(["session"]),
        ),
        tool(
            "topic_mark",
            "For a topic's coordinator: say how a worker's task stands. done: finished, nothing left for anyone. review: finished, but the person has to decide something, such as an open pull request. open: back to work. done and review free its place for the next one, so mark each worker once it is finished.",
            json!({
                "session": worker,
                "mark": { "type": "string", "enum": ["open", "review", "done"] },
                "note": { "type": "string", "description": "Why, or what the person is to decide, in one line." },
            }),
            json!(["session", "mark"]),
        ),
        tool(
            "topic_stop",
            "For a topic's coordinator: stop a worker, whatever it is doing, or drop a queued one by its id. Its conversation is kept. For one that is finished, topic_mark is enough.",
            json!({ "session": { "type": "string", "description": "The worker's address or title, or a queued one's id, as topic_status lists them." } }),
            json!(["session"]),
        ),
        tool(
            "topic_memory",
            "What the coordinator wrote down for the topic. With text, for the coordinator only: write it, in place of all that was there. Every worker you start gets it, and it outlives your conversation: decisions, findings, what is where.",
            json!({
                "text": { "type": "string", "description": "All of it, in place of what was there. Without it, it is read." },
                "from": from,
            }),
            json!([]),
        ),
        tool(
            "send_same_topic",
            "Leave a message for another session in your topic, whatever its project: prefer it to send there, as the person may have allowed it without asking. Refused for a session outside the topic.",
            json!({
                "to": { "type": "string", "description": "The recipient's address or title, as topic_status lists it, or \"coordinator\"." },
                "text": { "type": "string", "description": "The message." },
                "from": from,
            }),
            json!(["to", "text"]),
        ),
    ]
}
