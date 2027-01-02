//! `rl topic …`: gives a topic its coordinator, and steers it. What the
//! coordinator itself does is in its tools (`mcp::topic_tools`).

use crate::config::Config;
use crate::mcp::{self, FROM_RELAY, Server};
use crate::sources::{self, Source};
use crate::store::sessions;
use crate::store::topic::{self, Topic};
use anyhow::{Context, Result, anyhow, bail};
use rl_core::Home;
use rl_core::state::RunKind;

/// Lists the sessions, and tells them of mail.
fn server(home: &Home) -> Server {
    Server::new(home.clone(), sources::native_listers(), Default::default()).with_harnesses(Box::new(sources::harness))
}

/// The slug of the coordinated topic `name`.
fn slug(home: &Home, name: &str) -> Result<String> {
    let slug = topic::slug(name);
    topic::read(home, &slug)?
        .with_context(|| format!("no topic `{name}` with a coordinator: `rl topic coordinate` gives it one"))?;
    Ok(slug)
}

/// `rl topic coordinate <topic> <session>`: `session` coordinates it from now
/// on, in place of any before it, and is mailed its job. The sessions filed
/// under the topic are its workers. What to say.
pub fn coordinate(home: &Home, name: &str, session: &str) -> Result<String> {
    coordinate_with(home, &server(home), name, session)
}

pub(crate) fn coordinate_with(home: &Home, server: &Server, name: &str, session: &str) -> Result<String> {
    if !crate::topics::valid(name) {
        bail!("not a topic: {name:?} (one word of letters, digits, - _ .)");
    }
    let (entries, _) = server.entries(sessions::list(home));
    let (key, e) = server.found(&entries, session).map_err(anyhow::Error::msg)?;
    let harness = &e.row.harness;
    if e.row.kind != RunKind::Agent {
        bail!("{session} runs {harness}, which is no agent");
    }
    if e.row.source != Source::Held && !(server.harnesses())(harness).is_some_and(|h| h.tells_caller()) {
        bail!(
            "{session} cannot coordinate: Relay can't tell which {harness} session in a terminal of yours a call is from, so any could act as the coordinator. One that Relay holds can (`rl new --harness {harness}`)"
        );
    }
    let slug = topic::coordinate(home, name, &key)?;
    Config::change(home, |c| {
        topic::file(home, &mut c.list, &e.row.key, Some(&e.row), Some(name));
    })?;
    let dir = topic::dir(home, &slug);
    let brief = std::fs::read_to_string(dir.join(topic::BRIEF)).unwrap_or_default();
    let told = mcp::deliver(
        home,
        server.harnesses(),
        e.recipient(key, true),
        FROM_RELAY,
        FROM_RELAY,
        &job(name, &brief),
    )
    .map_err(anyhow::Error::msg)?;
    topic::settle_soon(home, &slug);
    let path = rl_core::display_path(&dir.join(topic::BRIEF));
    Ok(if brief.trim().is_empty() {
        format!("{session} coordinates {name} ({told}) · say what it is for in {path}, or to the session itself")
    } else {
        format!("{session} coordinates {name} ({told}) · its brief is {path}")
    })
}

/// What a coordinator is told of its job.
fn job(name: &str, brief: &str) -> String {
    let brief = match brief.trim() {
        "" => "The person has not written down what it is for: ask them.".to_string(),
        b => format!("# What the topic is for\n\n{b}"),
    };
    format!(
        "You coordinate the topic `{name}` from now on: you split the work, hand it to other sessions (workers), and see it through.

- topic_start starts a worker on a task, in a worktree of its own where you give a branch. A worker knows only the brief, your memory and its task.
- You are told by mail when a worker finishes a turn, needs the person, or ends. Do not poll or wait: end your turn, and mail wakes you.
- topic_read shows a worker's last reply; send_same_topic answers it or gives it more to do. You cannot approve what a worker asks the person for.
- topic_mark each worker once it is finished: done where nothing is left, review where the person has to decide. That frees its place for the next.
- topic_memory keeps what must outlive your conversation: decisions, findings, what is where. Write it as you go, and read it where you have lost track; topic_status says how all stand.

{brief}"
    )
}

/// `rl topic status <topic>`.
pub fn status(home: &Home, name: &str) -> Result<String> {
    let t = topic::read(home, &slug(home, name)?)?.context("the topic has ended")?;
    Ok(server(home).topic_text(&t, None))
}

/// `rl topic limit <topic> <n>`: how many workers may be open at once.
pub fn limit(home: &Home, name: &str, n: usize) -> Result<String> {
    if n == 0 {
        bail!("at least 1; `rl topic pause {name}` starts nothing more");
    }
    change(home, name, "limit", serde_json::json!({ "limit": n }), |t| t.limit = n)?;
    Ok(format!("{name}: at most {n} workers open at once"))
}

/// `rl topic pause <topic>` and `resume`: paused, nothing is started and its
/// coordinator is told of nothing; its sessions go on.
pub fn pause(home: &Home, name: &str, paused: bool) -> Result<String> {
    let did = if paused { "pause" } else { "resume" };
    change(home, name, did, serde_json::json!({}), |t| t.paused = paused)?;
    Ok(if paused {
        format!("{name} is paused: nothing is started and its coordinator not woken; its sessions go on")
    } else {
        format!("{name} goes on")
    })
}

fn change(home: &Home, name: &str, did: &str, more: serde_json::Value, f: impl FnOnce(&mut Topic)) -> Result<()> {
    let slug = slug(home, name)?;
    topic::change(home, &slug, f)?.ok_or_else(|| anyhow!("the topic has ended"))?;
    topic::log(home, &slug, did, more);
    topic::settle_soon(home, &slug);
    Ok(())
}

/// `rl topic end <topic>`: its files go, its brief and memory with them, and
/// no session; on the list it stays a topic like any other.
pub fn end(home: &Home, name: &str) -> Result<String> {
    topic::end(home, &slug(home, name)?)?;
    Ok(format!("{name} has no coordinator any more; its sessions go on"))
}
