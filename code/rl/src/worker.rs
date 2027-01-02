//! Starts a coordinated topic's workers, for its coordinator (`topic_start`)
//! and, once there is a place, from its queue (`rl topic settle`). A place is
//! taken under the topic's lock before a start (`take`), so several at once
//! never pass the limit, and given back where it fails (`give_back`).

use crate::cmd;
use crate::config::Config;
use crate::mcp::{FROM_RELAY, Harnesses};
use crate::rows::registry;
use crate::sources::RowKey;
use crate::spawn;
use crate::store::mail::{self, Message};
use crate::store::topic::{self, Queued, Starting, Topic};
use anyhow::{Context, Result, anyhow, bail};
use jiff::Timestamp;
use rl_core::Home;
use rl_detect::harness::{Start, Started};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Who `send_same_topic` also knows the coordinator as: its address may
/// change while a worker works.
pub const COORDINATOR: &str = "coordinator";

/// A worker that was started.
#[derive(Debug, PartialEq, Eq)]
pub struct Begun {
    /// Its row's key.
    pub row: String,
    /// Its mail key; none until its harness lists it.
    pub key: Option<String>,
    /// Whether its task waits for it as mail: its harness is not known to
    /// take a prompt as it starts.
    pub by_mail: bool,
}

/// Takes a place for `what`, for this process to start it. False: there is
/// none, or the topic is paused.
pub fn take(t: &mut Topic, what: &Queued) -> bool {
    let free = !t.paused && t.has_place();
    if free {
        t.starting.push(Starting {
            what: what.clone(),
            pid: std::process::id(),
            since: Timestamp::now(),
            row: None,
        });
    }
    free
}

/// The place `id` took, free again.
pub fn give_back(home: &Home, slug: &str, id: &str) {
    if let Err(e) = topic::change(home, slug, |t| t.starting.retain(|s| s.what.id != id)) {
        tracing::warn!("topic {slug}: the place of {id} is still taken: {e}");
    }
}

/// Starts `what`, whose place is taken, as `rl new` starts a session: in its
/// harness's own background, else held by Relay. It is a worker of the topic
/// from then on, filed under it on the list. An error leaves the place to
/// give back.
pub fn start(home: &Home, harnesses: &Harnesses, slug: &str, what: &Queued) -> Result<Begun> {
    let t = topic::read(home, slug)?.context("the topic has ended")?;
    let h = harnesses(&what.harness).ok_or_else(|| anyhow!("no harness `{}`", what.harness))?;
    let cwd = match &what.branch {
        Some(b) => worktree(&what.cwd, b)?,
        None => what.cwd.clone(),
    };
    let cwd = std::fs::canonicalize(&cwd).with_context(|| format!("folder {}", cwd.display()))?;
    let left = |e: anyhow::Error| match &what.branch {
        Some(b) => e.context(format!("its worktree for `{b}` is left at {}", cwd.display())),
        None => e,
    };
    let prompt = prompt(home, slug, &t, &what.task);
    let by_mail = registry().profile(&what.harness).is_some_and(|p| p.prompt.is_empty());
    let started = h.start(&Start {
        cwd: cwd.clone(),
        name: what.name.clone(),
        prompt: (!by_mail).then(|| prompt.clone()),
        ..Start::default()
    });
    let (row, key, held) = match started.map_err(left)? {
        Started::Background(id) => {
            let row = RowKey::Own {
                harness: &what.harness,
                id: &id,
            }
            .to_string();
            (row, topic::conversation(h, &id), false)
        }
        Started::Held(argv) => {
            let start = spawn::Start {
                harness: Some(what.harness.clone()),
                cwd: cwd.clone(),
                argv,
                shell: false,
                cols: cmd::DEFAULT_COLS,
                rows: cmd::DEFAULT_ROWS,
            };
            let meta = cmd::block(spawn::start(home, start)).map_err(left)?;
            (RowKey::Held(&meta.name).to_string(), Some(meta.name), true)
        }
        Started::Here(_) => return Err(left(anyhow!("{} starts only in a terminal", what.harness))),
    };
    // Its place becomes the worker's in one change.
    let kept = topic::change(home, slug, |t| {
        if let Some(key) = &key {
            t.starting.retain(|s| s.what.id != what.id);
            t.add(key, &what.harness);
        } else if let Some(s) = t.starting.iter_mut().find(|s| s.what.id == what.id) {
            // Until it is listed, as the session's: no longer this process's.
            s.row = Some(row.clone());
        }
    });
    if let Err(e) = kept {
        tracing::warn!("topic {slug}: {row} is found again once it is listed: {e}");
    }
    if let Some(key) = key.as_ref().filter(|_| by_mail) {
        let m = Message {
            from: FROM_RELAY.into(),
            to: key.clone(),
            text: prompt,
            at: Timestamp::now(),
        };
        mail::send(home, key, &m).context("it was started, but its task could not be left for it")?;
    }
    let filed = Config::change(home, |c| {
        if let Some(n) = what.name.as_ref().filter(|_| held) {
            c.list.names.insert(row.clone(), n.clone());
        }
        topic::file(home, &mut c.list, &row, None, Some(&t.name));
    });
    if let Err(e) = filed {
        tracing::warn!("{row} is not filed under {} on the list: {e:#}", t.name);
    }
    if let Some(key) = &key {
        // What its hooks said before it was known as the topic's.
        topic::catch_up(home, slug, key, &what.harness);
    }
    topic::log(
        home,
        slug,
        "start",
        serde_json::json!({ "session": key.as_deref().unwrap_or(&row), "harness": what.harness, "task": what.task }),
    );
    topic::settle_soon(home, slug);
    Ok(Begun { row, key, by_mail })
}

/// What a worker starts with: the brief, the memory, its task, and how to
/// report.
fn prompt(home: &Home, slug: &str, t: &Topic, task: &str) -> String {
    let dir = topic::dir(home, slug);
    let read = |file: &str| std::fs::read_to_string(dir.join(file)).unwrap_or_default();
    let mut out = format!(
        "You are a worker in the topic `{}`: another session coordinates it, and gave you the task below.",
        t.name
    );
    for (title, text) in [
        ("What the topic is for", read(topic::BRIEF)),
        ("What the coordinator wrote down", read(topic::MEMORY)),
        ("Your task", task.to_string()),
    ] {
        if !text.trim().is_empty() {
            out.push_str(&format!("\n\n# {title}\n\n{}", text.trim()));
        }
    }
    out.push_str(&format!(
        "\n\n# How to report\n\nWhen you are done, or need something decided, tell the coordinator with relay's send_same_topic tool, `to` \"{COORDINATOR}\": what you did, where it is, and what is open. Then end your turn: mail for you wakes you, so do not wait for it or poll."
    ));
    out
}

/// A new worktree of the repository `dir` is in, on the new branch `branch`:
/// `<repository>/.claude/worktrees/<branch>`.
fn worktree(dir: &Path, branch: &str) -> Result<PathBuf> {
    let repo = crate::git::project(dir).with_context(|| {
        format!(
            "{} is in no git repository, so there is no worktree to make",
            dir.display()
        )
    })?;
    // Its name is a path too: git takes no `..`, nor an empty part, in one.
    git(dir, &["check-ref-format", "--branch", branch]).map_err(|_| anyhow!("`{branch}` is no name for a branch"))?;
    let path = repo.join(".claude/worktrees").join(branch);
    if !path.starts_with(&repo) || branch.starts_with(['-', '/', '@']) {
        bail!("`{branch}` is no name for a branch");
    }
    let to = path.to_str().context("the worktree's path is not text")?;
    git(dir, &["worktree", "add", "-b", branch, to])?;
    Ok(path)
}

/// Runs `git` in `dir`; an error is the last line of what it said.
fn git(dir: &Path, args: &[&str]) -> Result<()> {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .output()
        .context("running git")?;
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        bail!(
            "git {}: {}",
            args[..2].join(" "),
            said.trim().lines().last().unwrap_or("failed")
        );
    }
    Ok(())
}
