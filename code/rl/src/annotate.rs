//! `rl edit <file>`: the editor a harness's own external-editor key
//! (`ctrl+g`) starts on its prompt's file. Where the file is the prompt of
//! an agent this runs under (its profile's `annotate`), and Relay kept that
//! agent's last reply (`store::replies`), the reader opens on the reply:
//! `s` writes the notes, quoted, into the file and is done, so the harness
//! puts them in its prompt, unsent. Anything else (any other file, or more
//! than one argument) goes to your own editor (`own_editor_cmd`) with every
//! argument, and `rl edit` exits as it does.

use crate::store::notes::Note;
use crate::store::replies::{self, Unread};
use anyhow::{Context, Result};
use rl_core::Home;
use rl_detect::Registry;
use rl_detect::drift::{Noticed, notice};
use rl_detect::registry::{Profile, Via};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// The drift check a reply that is kept but cannot be read is noticed as.
pub const CHECK: &str = "annotate.reply";

/// The session a terminal of a harness whose one process runs several
/// (`Profile::shared_process`) was opened on, in the environment Relay's
/// attach gives it (`annotate_env`): empty for a fresh one.
pub(crate) const EDIT_SESSION: &str = "RL_EDIT_SESSION";

/// The process that runs `agent`'s session `id`, where one process runs
/// several (`Profile::shared_process`: codex runs the editor under its
/// terminal, but its hooks come from its daemon): the live pid its hooks
/// last told of for that session.
fn shared_pid(home: &Home, agent: &str, id: &str) -> Option<u32> {
    use crate::store::state;
    let path = state::path(home, agent, id)?;
    let hook = state::read(&path).ok()??;
    hook.pid
        .filter(|&pid| hook.agent == agent && hook.session_id == id && rl_core::pid_alive(pid))
}

/// `rl edit <args>`: one argument that is a harness's prompt, the reader on
/// its agent's last reply; anything else (`+12 file`, two files, `-x`), your
/// own editor with every argument as it came.
pub async fn edit(home: &Home, args: &[OsString]) -> Result<()> {
    let setup = crate::config::Config::load(home).map(|c| c.setup).unwrap_or_default();
    let own = || own_editor(args, setup.editor_was.as_deref(), setup.editor_found.as_deref());
    let [file] = args else {
        return own();
    };
    let file = Path::new(file);
    replies::sweep_read(home, rl_core::pid_alive, SystemTime::now());
    let reg = Registry::load(home).unwrap_or_else(|_| Registry::builtin());
    let table = processes();
    let found = agent_for(&reg, &table, std::process::id(), file);
    let Some((profile, pid)) = found else {
        return own();
    };
    let Some(a) = profile.annotate.as_ref() else {
        return own();
    };
    let session = std::env::var(EDIT_SESSION).unwrap_or_default();
    let thread = profile.shared_process().then_some(session.as_str());
    let pid = match thread {
        Some(id) => {
            let Some(shared) = shared_pid(home, &profile.name, id) else {
                return own();
            };
            shared
        }
        None => pid,
    };
    match replies::reply(home, &profile.name, pid, thread, a, started(pid)) {
        Ok(text) => read_or_own(home, &profile.name, pid, thread, &text, file, |_| own()).await,
        Err(Unread::Drift(why)) => {
            notice(Noticed::new(&profile.name, None, CHECK, why));
            own()
        }
        Err(Unread::None) => own(),
    }
}

/// When process `pid` started, as `ps -o etime=` tells (a second early, as
/// it counts whole seconds); none where that cannot be read.
pub(crate) fn started(pid: u32) -> Option<SystemTime> {
    let out = std::process::Command::new("ps")
        .args(["-o", "etime=", "-p", &pid.to_string()])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    let secs = etime_secs(&String::from_utf8_lossy(&out.stdout))?;
    SystemTime::now().checked_sub(Duration::from_secs(secs + 1))
}

/// `ps`'s elapsed time, `[[dd-]hh:]mm:ss`, in seconds.
fn etime_secs(s: &str) -> Option<u64> {
    let s = s.trim();
    let (days, rest) = match s.split_once('-') {
        Some((d, r)) => (d.parse::<u64>().ok()?, r),
        None => (0, s),
    };
    let parts: Vec<u64> = rest.split(':').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let (h, m, sec) = match parts[..] {
        [m, s] => (0, m, s),
        [h, m, s] => (h, m, s),
        _ => return None,
    };
    Some(((days * 24 + h) * 60 + m) * 60 + sec)
}

/// The reader on `harness`'s last reply, `text`, its notes going into
/// `file`; where it cannot be opened (the reply's copy, the store, the
/// reader), your own editor (`own`) on `file`, as if there were no reply.
async fn read_or_own(
    home: &Home,
    harness: &str,
    pid: u32,
    thread: Option<&str>,
    text: &str,
    file: &Path,
    own: impl FnOnce(&Path) -> Result<()>,
) -> Result<()> {
    let opened =
        reply_copy(home, harness, pid, thread, text).and_then(|copy| crate::tui::editing(home, &copy, file, harness));
    match opened {
        Ok(app) => crate::tui::edit(app).await,
        Err(e) => {
            tracing::debug!("the reply could not be opened, so your editor: {e:#}");
            own(file)
        }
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
/// (`hook::names_profile`: by one of its bins or its name, as the hook finds it) whose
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
    let named = |args: &str| annotating.iter().find(|p| crate::hook::names_profile(args, p));
    let pid = crate::hook::ancestor(table, me, |args| named(args).is_some())?;
    Some((named(&table.get(&pid)?.1)?, pid))
}

/// The reply of agent process `pid` kept as a file to read:
/// `replies/read/<agent>-<pid>-<sha256[..12]>.md` (`replies::read_dir`),
/// the sum of `thread` (its session, where `pid` runs several) and `text`.
/// One already there is left as it is (only touched, as read now), so the
/// notes on a reply (kept by the file's path) are found again however often
/// ctrl+g opens it; `replies::sweep_read` lets it go with its session.
pub(crate) fn reply_copy(home: &Home, agent: &str, pid: u32, thread: Option<&str>, text: &str) -> Result<PathBuf> {
    // Notes are keyed by this path. Identical replies of two sessions of
    // one process (`thread`) must not share notes, even when both say just
    // "Done".
    let mut digest = Sha256::new();
    if let Some(id) = thread {
        digest.update(id.as_bytes());
        digest.update([0]);
    }
    let sum: String = digest
        .chain_update(text.as_bytes())
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let dir = replies::read_dir(home);
    let path = dir.join(format!("{agent}-{pid}-{}.md", &sum[..12]));
    if path.is_file() {
        let _ = std::fs::File::options()
            .append(true)
            .open(&path)
            .and_then(|f| f.set_modified(SystemTime::now()));
    } else {
        replies::private_dir(&dir).with_context(|| format!("creating {}", dir.display()))?;
        rl_core::atomic::write_private(&path, text.as_bytes())
            .with_context(|| format!("writing {}", path.display()))?;
    }
    Ok(path)
}

/// Your own editor: `RL_EDITOR`, then the editor the harness had before
/// Relay's (`was`, `setup.editor_was`), then the one `rl setup` found in its
/// shell (`found`, `setup.editor_found`), then `VISUAL`, then `EDITOR`, then
/// `vi`; an empty one, or Relay's own (`setup::is_relays_editor`, which
/// must not run itself), passed over.
pub fn own_editor_cmd(env: &dyn Fn(&str) -> Option<String>, was: Option<&str>, found: Option<&str>) -> String {
    [
        env("RL_EDITOR"),
        was.map(str::to_string),
        found.map(str::to_string),
        env("VISUAL"),
        env("EDITOR"),
    ]
    .into_iter()
    .flatten()
    .find(|e| yours(e))
    .unwrap_or_else(|| "vi".into())
}

/// An editor that is someone's own: not empty, not Relay's.
fn yours(e: &str) -> bool {
    !e.trim().is_empty() && !rl_detect::setup::is_relays_editor(e)
}

/// Your own editor in `env`: `$VISUAL`, else `$EDITOR`, either passed over
/// where it is empty or Relay's own.
pub fn shell_editor(env: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    ["VISUAL", "EDITOR"].into_iter().filter_map(env).find(|e| yours(e))
}

/// What `setup.editor_found` is once setup has kept `was` (the editor
/// Claude's settings had, `setup.editor_was`): none where that is one of
/// yours (it comes first), else your shell's (`shell_editor`), else the one
/// kept before (`kept`).
pub fn editor_found(was: Option<&str>, kept: Option<&str>, env: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    if was.is_some_and(yours) {
        return None;
    }
    shell_editor(env).or_else(|| kept.filter(|k| yours(k)).map(str::to_string))
}

/// The variables a harness terminal Relay starts or attaches is run with
/// for ctrl+g annotate, where its profile has Relay's editor come by the
/// environment (`Via::AttachEnv`) and `setup.annotate` is on: its editor
/// variable set to `'<rl>' edit`, and `RL_EDITOR` to your own editor as
/// found now (`$VISUAL`, else `$EDITOR`; Relay's own, empty or none: not
/// set). Nothing for any other harness: Claude's settings carry its.
pub fn annotate_env(home: &Home, profile: &Profile, rl: &Path, session: &str) -> Vec<(String, String)> {
    annotate_env_with(home, profile, rl, session, &|k| std::env::var(k).ok())
}

fn annotate_env_with(
    home: &Home,
    profile: &Profile,
    rl: &Path,
    session: &str,
    env: &dyn Fn(&str) -> Option<String>,
) -> Vec<(String, String)> {
    let Some(a) = profile.annotate.as_ref().filter(|a| a.via == Via::AttachEnv) else {
        return Vec::new();
    };
    if !crate::config::Config::load(home).is_ok_and(|c| c.setup.annotate) {
        return Vec::new();
    }
    let mut out = vec![(a.editor.clone(), rl_detect::setup::editor_value(&rl.to_string_lossy()))];
    out.extend(shell_editor(env).map(|e| ("RL_EDITOR".to_string(), e)));
    // Always set, empty for a fresh one: it must not inherit an outer
    // attach's session.
    if profile.shared_process() {
        out.push((EDIT_SESSION.to_string(), session.to_string()));
    }
    out
}

/// Your own editor on `args`, every one passed as it came (quoted), waited
/// for (`was`, `found`: `setup.editor_was`, `setup.editor_found`); `rl edit`
/// exits as it does.
fn own_editor(args: &[OsString], was: Option<&str>, found: Option<&str>) -> Result<()> {
    let editor = own_editor_cmd(&|k| std::env::var(k).ok(), was, found);
    let status = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(format!("{editor} \"$@\""))
        .arg("sh")
        .args(args)
        .status()
        .with_context(|| format!("running {editor}"))?;
    if !status.success() {
        std::process::exit(status.code().unwrap_or(1));
    }
    Ok(())
}

/// One note as you would type it in a prompt: each quote line, a blank line,
/// what you said of it.
pub fn prompt_block(n: &Note) -> String {
    let mut out = String::new();
    for l in n.quote.trim_end().lines() {
        out.push_str("> ");
        out.push_str(l.trim_end());
        out.push('\n');
    }
    out.push('\n');
    out.push_str(n.text.trim());
    out
}

/// The prompt with `old`'s block replaced by `new`'s, or removed (with the
/// blank line that separated it) when `new` is none. None when the block is
/// no longer in the prompt.
pub fn prompt_swap(had: &str, old: &Note, new: Option<&Note>) -> Option<String> {
    let block = prompt_block(old);
    // A match counts only where the block ends: a shorter text's block can
    // sit inside a longer one's.
    let (at, end) = had.match_indices(&block).find_map(|(at, _)| {
        let end = at + block.len();
        (end == had.len() || had[end..].starts_with('\n')).then_some((at, end))
    })?;
    let (from, to, with) = match new {
        Some(n) => (at, end, prompt_block(n)),
        None if had[end..].starts_with("\n\n") => (at, end + 2, String::new()),
        None if had[..at].ends_with("\n\n") => (at - 2, end, String::new()),
        None => (at, end, String::new()),
    };
    Some(format!("{}{}{}", &had[..from], with, &had[to..]))
}

/// The notes as you would type them in a prompt: each quote, then what you
/// said of it; what the prompt already held, after them, its indent kept
/// (only blank lines before it, and the space after it, dropped).
pub fn prompt_text(had: &str, notes: &[Note]) -> String {
    let mut out = String::new();
    for n in notes {
        out.push_str(&prompt_block(n));
        out.push_str("\n\n");
    }
    let blank: usize = had
        .split_inclusive('\n')
        .take_while(|l| l.trim().is_empty())
        .map(str::len)
        .sum();
    let had = had[blank..].trim_end();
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
    fn prompt_text_keeps_the_drafts_indent() {
        let notes = [note("only Claude rows", "and codex")];
        assert_eq!(
            prompt_text("\n  \n    let x = 1;\n  done  \n\n", &notes),
            "> only Claude rows\n\nand codex\n\n    let x = 1;\n  done"
        );
        assert_eq!(prompt_text("\r\n  indented\r\n", &[]), "  indented");
    }

    #[test]
    fn prompt_text_is_its_blocks() {
        let (a, b) = (note("qa", "ta"), note("qb", "tb"));
        assert_eq!(
            prompt_text("typed", &[note("qa", "ta"), note("qb", "tb")]),
            format!("{}\n\n{}\n\ntyped", prompt_block(&a), prompt_block(&b))
        );
    }

    #[test]
    fn prompt_swap_replaces_in_place() {
        let had = prompt_text("typed", &[note("qa", "ta"), note("qb", "tb")]);
        let new = note("qb", "changed");
        assert_eq!(
            prompt_swap(&had, &note("qb", "tb"), Some(&new)).unwrap(),
            prompt_text("typed", &[note("qa", "ta"), note("qb", "changed")])
        );
    }

    #[test]
    fn prompt_swap_removes() {
        let had = prompt_text("typed", &[note("qa", "ta"), note("qb", "tb")]);
        assert_eq!(
            prompt_swap(&had, &note("qa", "ta"), None).unwrap(),
            prompt_text("typed", &[note("qb", "tb")])
        );
        assert_eq!(
            prompt_swap(&had, &note("qb", "tb"), None).unwrap(),
            prompt_text("typed", &[note("qa", "ta")])
        );
    }

    #[test]
    fn replace_finds_the_last_block() {
        let had = prompt_text("", &[note("qa", "ta")]);
        assert_eq!(
            prompt_swap(&had, &note("qa", "ta"), Some(&note("qa", "new"))).unwrap(),
            prompt_text("", &[note("qa", "new")])
        );
        assert_eq!(prompt_swap(&had, &note("qa", "ta"), None).unwrap(), "");
    }

    #[test]
    fn replace_touches_only_the_matching_block() {
        let had = prompt_text("", &[note("same", "one"), note("same", "two")]);
        assert_eq!(
            prompt_swap(&had, &note("same", "two"), Some(&note("same", "2"))).unwrap(),
            prompt_text("", &[note("same", "one"), note("same", "2")])
        );
    }

    #[test]
    fn prompt_swap_skips_a_longer_texts_block() {
        let had = prompt_text("", &[note("same", "foobar"), note("same", "foo")]);
        assert_eq!(
            prompt_swap(&had, &note("same", "foo"), Some(&note("same", "baz"))).unwrap(),
            prompt_text("", &[note("same", "foobar"), note("same", "baz")])
        );
    }

    #[test]
    fn prompt_swap_none_when_reworded() {
        assert_eq!(prompt_swap("hand-written", &note("qa", "ta"), None), None);
    }

    #[tokio::test]
    async fn a_reply_that_cannot_be_opened_goes_to_your_editor() {
        let tmp = tempfile::tempdir().unwrap();
        // A Relay home that is a file: the reply's copy cannot be made.
        let at = tmp.path().join("relay");
        std::fs::write(&at, "not a folder").unwrap();
        let home = Home::at(&at);
        let prompt = tmp.path().join("claude-prompt-1.md");
        let mut ran = None;
        read_or_own(&home, "claude", 1, None, "the reply", &prompt, |f| {
            ran = Some(f.to_path_buf());
            Ok(())
        })
        .await
        .unwrap();
        assert_eq!(ran, Some(prompt), "your editor, on the prompt");
    }

    #[test]
    fn identical_replies_of_sessions_of_one_process_keep_separate_notes() {
        let (_tmp, home) = env_home(true);
        let copy = |id: &str| reply_copy(&home, "codex", 42, Some(id), "Done").unwrap();
        assert_ne!(copy("one"), copy("two"));
        assert_eq!(copy("one"), copy("one"));
    }

    #[test]
    fn a_shared_process_editor_uses_the_sessions_hook_pid() {
        let (_tmp, home) = env_home(true);
        let path = crate::store::state::path(&home, "codex", "first").unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let now = jiff::Timestamp::now();
        let state = serde_json::json!({
            "agent":"codex", "session_id":"first", "cwd":home.path(), "state":"idle",
            "pid":std::process::id(), "started":now, "at":now
        });
        std::fs::write(path, state.to_string()).unwrap();
        assert_eq!(shared_pid(&home, "codex", "first"), Some(std::process::id()));
        assert_eq!(shared_pid(&home, "codex", "other"), None);
        assert_eq!(shared_pid(&home, "codex", ""), None);
        assert_eq!(shared_pid(&home, "claude", "first"), None, "another agent's");
    }

    fn env_home(on: bool) -> (tempfile::TempDir, Home) {
        let tmp = tempfile::tempdir().unwrap();
        let home = Home::at(tmp.path().join(".relay"));
        let mut c = crate::config::Config::load(&home).unwrap();
        c.setup.annotate = on;
        c.save(&home).unwrap();
        (tmp, home)
    }

    fn env_of(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |k| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string())
    }

    #[test]
    fn attach_env_for_codex_and_agy_when_on() {
        let (_t, home) = env_home(true);
        let reg = Registry::builtin();
        let rl = Path::new("/opt/my tools/rl");
        let none = env_of(&[]);
        let got = |name: &str| annotate_env_with(&home, reg.profile(name).unwrap(), rl, "t-1", &none);
        assert_eq!(
            got("codex"),
            [
                ("VISUAL".to_string(), "'/opt/my tools/rl' edit".to_string()),
                (EDIT_SESSION.to_string(), "t-1".to_string())
            ],
            "its one process runs every thread: the one this terminal is on"
        );
        assert_eq!(
            got("antigravity"),
            [("EDITOR".to_string(), "'/opt/my tools/rl' edit".to_string())]
        );
        assert!(got("claude").is_empty(), "its settings carry it");
    }

    #[test]
    fn attach_env_empty_when_off() {
        let (_t, home) = env_home(false);
        let reg = Registry::builtin();
        let some = env_of(&[("VISUAL", "hx")]);
        for name in ["codex", "antigravity", "claude"] {
            let p = reg.profile(name).unwrap();
            assert!(
                annotate_env_with(&home, p, Path::new("/x/rl"), "t-1", &some).is_empty(),
                "{name}"
            );
        }
    }

    #[test]
    fn rl_editor_carries_users_editor() {
        let (_t, home) = env_home(true);
        let reg = Registry::builtin();
        let codex = reg.profile("codex").unwrap();
        let rl = Path::new("/x/rl");
        let run = |e: &dyn Fn(&str) -> Option<String>| annotate_env_with(&home, codex, rl, "", e);
        let rl_editor = |v: Vec<(String, String)>| v.into_iter().find(|(k, _)| k == "RL_EDITOR").map(|(_, v)| v);
        assert_eq!(
            rl_editor(run(&env_of(&[("VISUAL", "hx"), ("EDITOR", "nano")]))).as_deref(),
            Some("hx")
        );
        assert_eq!(rl_editor(run(&env_of(&[("EDITOR", "nano")]))).as_deref(), Some("nano"));
        assert_eq!(rl_editor(run(&env_of(&[]))), None, "nothing found");
        let own = env_of(&[("VISUAL", "'/y/rl' edit"), ("EDITOR", " ")]);
        assert_eq!(rl_editor(run(&own)), None, "Relay's own, or empty, is left out");
        let own_then = env_of(&[("VISUAL", "'/y/rl' edit"), ("EDITOR", "nano")]);
        assert_eq!(rl_editor(run(&own_then)).as_deref(), Some("nano"));
    }

    #[test]
    fn own_editor_order() {
        fn with(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
            move |k| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string())
        }
        let all = with(&[("RL_EDITOR", "nvim"), ("VISUAL", "code -w"), ("EDITOR", "nano")]);
        assert_eq!(own_editor_cmd(&all, Some("hx"), Some("subl -w")), "nvim");
        let no_rl = with(&[("VISUAL", "code -w"), ("EDITOR", "nano")]);
        assert_eq!(own_editor_cmd(&no_rl, Some("hx"), Some("subl -w")), "hx");
        assert_eq!(own_editor_cmd(&no_rl, None, Some("subl -w")), "subl -w");
        assert_eq!(own_editor_cmd(&no_rl, None, None), "code -w");
        assert_eq!(own_editor_cmd(&with(&[("EDITOR", "nano")]), None, None), "nano");
        assert_eq!(own_editor_cmd(&with(&[]), None, None), "vi");
        // Relay's own, and empty ones, are passed over.
        let own = with(&[
            ("RL_EDITOR", " "),
            ("VISUAL", "'/Users/me/.cargo/bin/rl' edit"),
            ("EDITOR", "rl edit"),
        ]);
        assert_eq!(own_editor_cmd(&own, Some("/opt/rl edit"), Some("")), "vi");
        // An editor that only says `edit` is not Relay's.
        let other = with(&[("VISUAL", "code edit"), ("EDITOR", "nano")]);
        assert_eq!(own_editor_cmd(&other, None, None), "code edit");
    }

    /// Inside Claude, its settings' `VISUAL` (Relay's) hides your shell's:
    /// the one setup found in its shell is what runs.
    #[test]
    fn shell_visual_kept_as_found_and_used_inside_claude() {
        let shell = env_of(&[("VISUAL", "code -w"), ("EDITOR", "nano")]);
        let found = editor_found(None, None, &shell);
        assert_eq!(found.as_deref(), Some("code -w"));
        let inside = env_of(&[("VISUAL", "'/x/rl' edit"), ("EDITOR", "nano")]);
        assert_eq!(own_editor_cmd(&inside, None, found.as_deref()), "code -w");
        // Without it, your shell's VISUAL is lost: EDITOR runs.
        assert_eq!(own_editor_cmd(&inside, None, None), "nano");
        // One of yours in Claude's settings comes first: nothing found kept.
        assert_eq!(editor_found(Some("hx"), Some("code -w"), &shell), None);
        // Relay's own in the shell (setup run inside Claude): EDITOR, else
        // the one kept before.
        assert_eq!(editor_found(None, Some("code -w"), &inside).as_deref(), Some("nano"));
        let bare = env_of(&[("VISUAL", "'/x/rl' edit")]);
        assert_eq!(editor_found(None, Some("code -w"), &bare).as_deref(), Some("code -w"));
        assert_eq!(editor_found(Some("'/x/rl' edit"), None, &bare), None);
    }

    #[test]
    fn etime_is_read_in_seconds() {
        assert_eq!(etime_secs("   00:05\n"), Some(5));
        assert_eq!(etime_secs("01:02:03"), Some(3723));
        assert_eq!(etime_secs("2-01:02:03"), Some(2 * 86400 + 3723));
        assert_eq!(etime_secs(""), None);
        assert_eq!(etime_secs("x:1"), None);
        // This process started a moment ago, not in the future.
        let s = started(std::process::id()).expect("ps reads it");
        assert!(s <= SystemTime::now());
        assert_eq!(started(u32::MAX), None, "no such process");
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
