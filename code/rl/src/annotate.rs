//! `rl edit <file>`: the editor a harness's own external-editor key
//! (`ctrl+g`) starts on its prompt's file. Where the file is the prompt of
//! an agent this runs under (its profile's `annotate`), and Relay kept that
//! agent's last reply (`store::replies`), the reader opens on the reply:
//! `s` writes the notes, quoted, into the file and is done, so the harness
//! puts them in its prompt, unsent. Anything else goes to your own editor
//! (`own_editor_cmd`), and `rl edit` exits as it does.

use crate::store::notes::Note;
use crate::store::replies::{self, Unread};
use anyhow::{Context, Result};
use rl_core::Home;
use rl_detect::Registry;
use rl_detect::drift::{Noticed, notice};
use rl_detect::registry::Profile;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The drift check a reply that is kept but cannot be read is noticed as.
pub const CHECK: &str = "annotate.reply";

/// `rl edit <file>`.
pub async fn edit(home: &Home, file: &Path) -> Result<()> {
    let reg = Registry::load(home).unwrap_or_else(|_| Registry::builtin());
    let table = processes();
    let found = agent_for(&reg, &table, std::process::id(), file);
    let Some((profile, pid)) = found else {
        return own_editor(file);
    };
    let Some(a) = profile.annotate.as_ref() else {
        return own_editor(file);
    };
    match replies::reply(home, &profile.name, pid, a) {
        Ok(text) => {
            let copy = reply_copy(home, &profile.name, &text)?;
            crate::tui::edit(home, &copy, file, &profile.name).await
        }
        Err(Unread::Drift(why)) => {
            notice(Noticed::new(&profile.name, None, CHECK, why));
            own_editor(file)
        }
        Err(Unread::None) => own_editor(file),
    }
}

/// `ps -A` as `hook::processes` reads it; empty where `ps` fails.
fn processes() -> HashMap<u32, (u32, String)> {
    let out = std::process::Command::new("ps")
        .args(["-A", "-o", "pid=,ppid=,args="])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output();
    match out {
        Ok(o) => crate::hook::processes(&String::from_utf8_lossy(&o.stdout)),
        Err(_) => HashMap::new(),
    }
}

/// The agent whose prompt `file` is, and its pid: walking up from `me`,
/// nearest first, the first process that names a profile with `annotate`
/// (by one of its bins or its name, as `hook::agent_among` names one) whose
/// prompt `file` is. Nested agents (claude under codex) each find their own.
pub(crate) fn agent_for<'a>(
    reg: &'a Registry,
    table: &HashMap<u32, (u32, String)>,
    me: u32,
    file: &Path,
) -> Option<(&'a Profile, u32)> {
    let annotating: Vec<&Profile> = reg
        .agents()
        .filter(|p| p.annotate.as_ref().is_some_and(|a| a.is_prompt(file)))
        .collect();
    if annotating.is_empty() {
        return None;
    }
    let mut at = table.get(&me)?.0;
    for _ in 0..64 {
        let (parent, args) = table.get(&at)?;
        let named = |p: &Profile| {
            p.bins
                .iter()
                .chain(std::iter::once(&p.name))
                .any(|b| crate::hook::names(args, b))
        };
        if let Some(p) = annotating.iter().find(|p| named(p)) {
            return Some((p, at));
        }
        if *parent == at || *parent == 0 {
            return None;
        }
        at = *parent;
    }
    None
}

/// The reply kept as a file to read: `replies/read/<agent>-<sha256[..12]>.md`.
/// One already there is left as it is, so the notes on a reply (kept by the
/// file's path) are found again however often ctrl+g opens it.
pub(crate) fn reply_copy(home: &Home, agent: &str, text: &str) -> Result<PathBuf> {
    let sum: String = Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let dir = home.path().join("replies").join("read");
    let path = dir.join(format!("{agent}-{}.md", &sum[..12]));
    if !path.is_file() {
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        rl_detect::drift::write_atomic(&path, text.as_bytes())
            .with_context(|| format!("writing {}", path.display()))?;
    }
    Ok(path)
}

/// Whether an editor's command is Relay's own (`'/…/rl' edit`), which must
/// not run itself.
fn is_relays(cmd: &str) -> bool {
    let words: Vec<&str> = cmd.split_whitespace().collect();
    cmd.contains(" edit")
        && words.windows(2).any(|w| {
            let prog = w[0].trim_matches(['\'', '"']);
            w[1].trim_matches(['\'', '"']) == "edit" && prog.rsplit('/').next() == Some("rl")
        })
}

/// Your own editor: `RL_EDITOR`, then the editor the harness had before
/// Relay's (`was`), then `VISUAL`, then `EDITOR`, then `vi`; an empty one,
/// or Relay's own, passed over.
pub fn own_editor_cmd(env: &dyn Fn(&str) -> Option<String>, was: Option<&str>) -> String {
    [env("RL_EDITOR"), was.map(str::to_string), env("VISUAL"), env("EDITOR")]
        .into_iter()
        .flatten()
        .find(|e| !e.trim().is_empty() && !is_relays(e))
        .unwrap_or_else(|| "vi".into())
}

/// Your own editor on `file`, waited for; `rl edit` exits as it does.
fn own_editor(file: &Path) -> Result<()> {
    let editor = own_editor_cmd(&|k| std::env::var(k).ok(), None);
    let status = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(format!("{editor} \"$@\""))
        .arg("sh")
        .arg(file)
        .status()
        .with_context(|| format!("running {editor}"))?;
    if !status.success() {
        std::process::exit(status.code().unwrap_or(1));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::md::anchor::Quote;

    fn note(quote: &str, text: &str) -> Note {
        Note::draft(
            "n".into(),
            Quote {
                quote: quote.into(),
                phrase: false,
                before: String::new(),
                after: String::new(),
                lines: (1, 1),
            },
            text.into(),
        )
    }

    #[test]
    fn prompt_text_quotes_then_notes_then_draft() {
        let notes = [
            note("Start the attach early.\nDrop it on move.", " why early? "),
            note("only Claude rows", "and codex"),
        ];
        assert_eq!(
            prompt_text("typed\n", &notes),
            "> Start the attach early.\n> Drop it on move.\n\nwhy early?\n\n\
             > only Claude rows\n\nand codex\n\ntyped"
        );
        assert_eq!(prompt_text("  ", &notes[1..]), "> only Claude rows\n\nand codex");
    }

    #[test]
    fn own_editor_order() {
        fn with(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
            move |k| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string())
        }
        let all = with(&[("RL_EDITOR", "nvim"), ("VISUAL", "code -w"), ("EDITOR", "nano")]);
        assert_eq!(own_editor_cmd(&all, Some("hx")), "nvim");
        let no_rl = with(&[("VISUAL", "code -w"), ("EDITOR", "nano")]);
        assert_eq!(own_editor_cmd(&no_rl, Some("hx")), "hx");
        assert_eq!(own_editor_cmd(&no_rl, None), "code -w");
        assert_eq!(own_editor_cmd(&with(&[("EDITOR", "nano")]), None), "nano");
        assert_eq!(own_editor_cmd(&with(&[]), None), "vi");
        // Relay's own, and empty ones, are passed over.
        let own = with(&[
            ("RL_EDITOR", " "),
            ("VISUAL", "'/Users/me/.cargo/bin/rl' edit"),
            ("EDITOR", "rl edit"),
        ]);
        assert_eq!(own_editor_cmd(&own, Some("/opt/rl edit")), "vi");
        // An editor that only says `edit` is not Relay's.
        let other = with(&[("VISUAL", "code edit"), ("EDITOR", "nano")]);
        assert_eq!(own_editor_cmd(&other, None), "code edit");
    }

    /// claude under codex, `rl edit` under claude through a shell.
    fn nested() -> HashMap<u32, (u32, String)> {
        crate::hook::processes(
            "    1     0 /sbin/launchd\n\
               500     1 /bin/zsh -l\n\
               600   500 node /opt/homebrew/lib/node_modules/@openai/codex/bin/codex.js\n\
               601   600 /opt/homebrew/lib/node_modules/@openai/codex/vendor/aarch64-apple-darwin/codex/codex\n\
               700   601 /bin/zsh -lc claude\n\
               701   700 /Users/me/.local/bin/claude --resume\n\
               800   701 /bin/sh -c '/x/rl' edit /tmp/claude-prompt-ab12.md\n\
               801   800 /x/rl edit /tmp/claude-prompt-ab12.md\n",
        )
    }

    #[test]
    fn agent_for_nested_prompt() {
        let reg = Registry::builtin();
        let t = nested();
        let (p, pid) = agent_for(&reg, &t, 801, Path::new("/tmp/claude-prompt-ab12.md")).unwrap();
        assert_eq!((p.name.as_str(), pid), ("claude", 701));
        // Codex's own prompt, from the same place, is codex's: past claude.
        let codex = Path::new("/Users/me/.codex/editor/x.md");
        let (p, pid) = agent_for(&reg, &t, 801, codex).unwrap();
        assert_eq!((p.name.as_str(), pid), ("codex", 601));
    }

    #[test]
    fn non_prompt_file_has_no_agent() {
        let reg = Registry::builtin();
        let t = nested();
        assert!(agent_for(&reg, &t, 801, Path::new("/tmp/notes.md")).is_none());
        // A claude prompt with no claude above it.
        let alone = crate::hook::processes("1 0 /sbin/launchd\n5 1 /bin/zsh\n6 5 /x/rl edit f\n");
        assert!(agent_for(&reg, &alone, 6, Path::new("/tmp/claude-prompt-1.md")).is_none());
    }
}
