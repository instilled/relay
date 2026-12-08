//! SPIKE: annotate a harness's last reply into its prompt, through its own
//! external-editor key (`ctrl+g`).
//!
//! - `rl edit --record`, a `Stop` hook: keeps the payload's
//!   `last_assistant_message` as `replies/claude-<pid>.md`, by the pid of the
//!   `claude` it runs under.
//! - `rl edit <file>`, the editor (`$VISUAL`) `ctrl+g` starts on the prompt's
//!   file: the reader on that `claude`'s last reply; `s` writes the notes,
//!   quoted, into the file and is done, so Claude puts them in its prompt,
//!   unsent. Any other file, or no reply kept, goes to your own editor
//!   (`$RL_EDITOR`, else `$EDITOR`, else `vi`).

use crate::store::notes::Note;
use anyhow::{Context, Result};
use rl_core::Home;
use std::path::{Path, PathBuf};

fn replies(home: &Home) -> PathBuf {
    home.path().join("replies")
}

const AGENTS: [&str; 3] = ["claude", "codex", "agy"];

/// The nearest agent this process runs under, and its pid.
fn agent_pid() -> Option<(&'static str, u32)> {
    let out = std::process::Command::new("ps")
        .args(["-A", "-o", "pid=,ppid=,args="])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    let table = crate::hook::processes(&String::from_utf8_lossy(&out.stdout));
    let me = std::process::id();
    let found: Vec<(&'static str, u32)> = AGENTS
        .iter()
        .filter_map(|a| crate::hook::agent_among(&table, me, a).map(|p| (*a, p)))
        .collect();
    // The nearest of them, walking up from here.
    let mut at = me;
    for _ in 0..64 {
        if let Some(f) = found.iter().find(|(_, p)| *p == at) {
            return Some(*f);
        }
        at = table.get(&at)?.0;
    }
    None
}

fn reply_path(home: &Home, agent: &str, pid: u32) -> PathBuf {
    replies(home).join(format!("{agent}-{pid}.md"))
}

/// `rl edit --record [json]`: Claude's `Stop` hook (the payload on stdin,
/// `last_assistant_message`) or Codex's `notify` (the payload as the last
/// argument, `last-assistant-message`); never fails the caller.
pub fn record(home: &Home, arg: Option<&str>) {
    let raw = match arg {
        Some(a) => a.to_string(),
        None => std::io::read_to_string(std::io::stdin()).unwrap_or_default(),
    };
    let Ok(payload) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return;
    };
    let Some(text) = ["last_assistant_message", "last-assistant-message"]
        .iter()
        .find_map(|k| payload.get(*k).and_then(|v| v.as_str()))
    else {
        return;
    };
    if text.trim().is_empty() {
        return;
    }
    let Some((agent, pid)) = agent_pid() else { return };
    let _ = std::fs::create_dir_all(replies(home));
    let _ = std::fs::write(reply_path(home, agent, pid), text);
}

/// Which agent's prompt file this is, by how each names it.
fn prompt_of(file: &Path) -> Option<&'static str> {
    let name = file.file_name()?.to_str()?;
    if name.starts_with("claude-prompt-") {
        Some("claude")
    } else if name.starts_with("jetski-prompt-") {
        Some("agy")
    } else if file.parent().is_some_and(|d| d.ends_with(".codex/editor")) {
        Some("codex")
    } else {
        None
    }
}

/// SPIKE ONLY (agy documents no reply source): the last model response in
/// the newest agy transcript. Undocumented format; guesses the conversation.
fn agy_reply(home: &Home) -> Option<PathBuf> {
    let brain = std::env::var_os("HOME")
        .map(PathBuf::from)?
        .join(".gemini/antigravity-cli/brain");
    let newest = std::fs::read_dir(brain)
        .ok()?
        .flatten()
        .map(|d| d.path().join(".system_generated/logs/transcript.jsonl"))
        .filter_map(|p| Some((std::fs::metadata(&p).ok()?.modified().ok()?, p)))
        .max()?
        .1;
    let text = std::fs::read_to_string(&newest).ok()?;
    let reply = text.lines().rev().find_map(|l| {
        let v: serde_json::Value = serde_json::from_str(l).ok()?;
        (v.get("source")?.as_str()? == "MODEL" && v.get("type")?.as_str()? == "PLANNER_RESPONSE")
            .then(|| v.get("content")?.as_str().map(str::to_string))
            .flatten()
            .filter(|c| !c.trim().is_empty())
    })?;
    let id = newest
        .parent()?
        .parent()?
        .parent()?
        .file_name()?
        .to_string_lossy()
        .to_string();
    let path = replies(home).join(format!("agy-{id}.md"));
    std::fs::create_dir_all(replies(home)).ok()?;
    std::fs::write(&path, reply).ok()?;
    Some(path)
}

/// `rl edit <file>`.
pub async fn edit(home: &Home, file: &Path) -> Result<()> {
    let reply = match prompt_of(file) {
        Some("agy") => agy_reply(home),
        Some(_) => agent_pid()
            .map(|(agent, pid)| reply_path(home, agent, pid))
            .filter(|p| p.is_file()),
        None => None,
    };
    match reply {
        Some(reply) => crate::tui::edit(home, &reply, file).await,
        None => own_editor(file),
    }
}

/// Your own editor on `file`, waited for.
fn own_editor(file: &Path) -> Result<()> {
    let editor = std::env::var("RL_EDITOR")
        .ok()
        .or_else(|| std::env::var("EDITOR").ok())
        .filter(|e| !e.trim().is_empty() && !e.contains("rl edit") && !e.contains("rl-annotate"))
        .unwrap_or_else(|| "vi".into());
    let status = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(format!("{editor} \"$@\""))
        .arg("sh")
        .arg(file)
        .status()
        .with_context(|| format!("running {editor}"))?;
    if !status.success() {
        anyhow::bail!("{editor} exited with {status}");
    }
    Ok(())
}

/// The notes as you would type them in a prompt: each quote, then what you
/// said of it; what the prompt already held, after them.
pub fn prompt_text(had: &str, notes: &[Note]) -> String {
    let mut out = String::new();
    for n in notes {
        for l in n.quote.trim_end().lines() {
            out.push_str("> ");
            out.push_str(l.trim_end());
            out.push('\n');
        }
        out.push('\n');
        out.push_str(n.text.trim());
        out.push_str("\n\n");
    }
    let had = had.trim();
    if !had.is_empty() {
        out.push_str(had);
        out.push('\n');
    }
    out.trim_end().to_string()
}
