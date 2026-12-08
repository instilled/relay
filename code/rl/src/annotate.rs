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

/// The `claude` this process runs under, by its pid.
fn claude_pid() -> Option<u32> {
    let out = std::process::Command::new("ps")
        .args(["-A", "-o", "pid=,ppid=,args="])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    let table = crate::hook::processes(&String::from_utf8_lossy(&out.stdout));
    crate::hook::agent_among(&table, std::process::id(), "claude")
}

fn reply_path(home: &Home, pid: u32) -> PathBuf {
    replies(home).join(format!("claude-{pid}.md"))
}

/// `rl edit --record`: the hook's payload on stdin; never fails the hook.
pub fn record(home: &Home) {
    let raw = std::io::read_to_string(std::io::stdin()).unwrap_or_default();
    let Ok(payload) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return;
    };
    let Some(text) = payload.get("last_assistant_message").and_then(|v| v.as_str()) else {
        return;
    };
    if text.trim().is_empty() {
        return;
    }
    let Some(pid) = claude_pid() else { return };
    let _ = std::fs::create_dir_all(replies(home));
    let _ = std::fs::write(reply_path(home, pid), text);
}

/// `rl edit <file>`.
pub async fn edit(home: &Home, file: &Path) -> Result<()> {
    let is_prompt = file
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with("claude-prompt-"));
    let reply = is_prompt
        .then(claude_pid)
        .flatten()
        .map(|pid| reply_path(home, pid))
        .filter(|p| p.is_file());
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
        .filter(|e| !e.trim().is_empty() && !e.contains("rl edit"))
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
