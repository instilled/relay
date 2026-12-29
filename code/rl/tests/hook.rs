//! `rl hook <agent> <Event>` writes state files, with the hook's JSON on stdin.

use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Env {
    tmp: tempfile::TempDir,
}

impl Env {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("work")).unwrap();
        Self { tmp }
    }

    fn home(&self) -> PathBuf {
        self.tmp.path().join("relay")
    }

    fn work(&self) -> PathBuf {
        self.tmp.path().join("work")
    }

    /// Runs the hook, which says nothing.
    fn hook(&self, args: &[&str], payload: Value, env: &[(&str, &str)]) -> std::process::Output {
        let out = self.run(args, payload, env);
        assert!(out.stdout.is_empty(), "a hook never prints");
        out
    }

    /// Runs the hook, and what it printed: nothing, or the one JSON object
    /// Claude reads from it.
    fn says(&self, args: &[&str], payload: Value, env: &[(&str, &str)]) -> Option<Value> {
        let out = self.run(args, payload, env);
        (!out.stdout.is_empty()).then(|| serde_json::from_slice(&out.stdout).unwrap())
    }

    /// Leaves a message from `from` for the mail key `key`, sent `at` (unix
    /// seconds), as `rl mcp`'s send does.
    fn mail(&self, key: &str, from: &str, at: i64) {
        let dir = self.home().join("mail").join(key);
        std::fs::create_dir_all(&dir).unwrap();
        let at_ts = jiff::Timestamp::from_second(at).unwrap();
        let m = json!({"from": from, "to": key, "text": "hi", "at": at_ts.to_string()});
        let name = format!("{:020}-1-{at}-{from}.json", at_ts.as_nanosecond());
        std::fs::write(dir.join(name), m.to_string()).unwrap();
    }

    fn run(&self, args: &[&str], payload: Value, env: &[(&str, &str)]) -> std::process::Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_rl"));
        cmd.arg("hook")
            .args(args)
            .env_remove("RL_SESSION")
            .env_remove("RL_SESSION_AGENT")
            .env_remove("RELAY_ASKING")
            .env("RELAY_HOME", self.home())
            .env("HOME", self.tmp.path())
            .envs(env.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "a hook never fails");
        assert!(out.stderr.is_empty(), "a hook never prints to stderr");
        out
    }

    fn payload(&self, sid: &str) -> Value {
        json!({"session_id": sid, "cwd": self.work()})
    }

    fn state(&self, agent: &str, sid: &str) -> PathBuf {
        self.home().join("state").join(agent).join(format!("{sid}.json"))
    }
}

fn read(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn a_prompt_makes_the_session_busy() {
    let e = Env::new();
    e.hook(&["claude", "UserPromptSubmit", "--user"], e.payload("s1"), &[]);
    let v = read(&e.state("claude", "s1"));
    assert_eq!(v["state"], "busy");
    assert_eq!(v["agent"], "claude");
    assert_eq!(v["session_id"], "s1");
}

#[test]
fn a_permission_notification_waits_with_its_detail() {
    let e = Env::new();
    let mut p = e.payload("s1");
    p["notification_type"] = json!("permission_prompt");
    e.hook(&["claude", "Notification", "--user"], p, &[]);
    let v = read(&e.state("claude", "s1"));
    assert_eq!(v["state"], "waiting");
    assert!(v["detail"].as_str().is_some_and(|d| !d.is_empty()), "{v}");
}

#[test]
fn a_session_end_removes_the_file() {
    let e = Env::new();
    e.hook(&["claude", "UserPromptSubmit", "--user"], e.payload("s1"), &[]);
    assert!(e.state("claude", "s1").exists());
    e.hook(&["claude", "SessionEnd", "--user"], e.payload("s1"), &[]);
    assert!(!e.state("claude", "s1").exists());
}

#[test]
fn a_run_of_claudes_own_hook_outside_relay_says_nothing() {
    let e = Env::new();
    e.hook(&["claude", "UserPromptSubmit"], e.payload("s1"), &[]);
    assert!(!e.home().join("state").exists());
}

#[test]
fn under_a_held_session_the_word_goes_to_its_folder() {
    let e = Env::new();
    let dir = e.home().join("sessions/x");
    std::fs::create_dir_all(&dir).unwrap();
    e.hook(
        &["claude", "UserPromptSubmit"],
        e.payload("s1"),
        &[("RL_SESSION", "x"), ("RL_SESSION_AGENT", "claude")],
    );
    assert_eq!(read(&dir.join("hook.json"))["state"], "busy");
    assert!(!e.home().join("state").exists());
}

#[test]
fn an_agent_inside_a_held_shell_reports_as_its_own_session() {
    let e = Env::new();
    let dir = e.home().join("sessions/x");
    std::fs::create_dir_all(&dir).unwrap();
    // The held session runs a shell; the claude started in it is not the
    // session's: its `--user` copy tells, and its own copy says nothing.
    let held_shell = [("RL_SESSION", "x"), ("RL_SESSION_AGENT", "sh")];
    e.hook(&["claude", "UserPromptSubmit", "--user"], e.payload("s1"), &held_shell);
    assert_eq!(read(&e.state("claude", "s1"))["state"], "busy");
    assert!(!dir.join("hook.json").exists());
    e.hook(&["claude", "Stop"], e.payload("s2"), &held_shell);
    assert!(!e.state("claude", "s2").exists());
    assert!(!dir.join("hook.json").exists());
}

#[test]
fn a_held_session_that_moves_to_another_conversation_starts_afresh() {
    let e = Env::new();
    let dir = e.home().join("sessions/x");
    std::fs::create_dir_all(&dir).unwrap();
    let held = [("RL_SESSION", "x"), ("RL_SESSION_AGENT", "claude")];
    let mut p = e.payload("s1");
    p["transcript_path"] = json!("/t/s1.jsonl");
    e.hook(&["claude", "UserPromptSubmit"], p, &held);
    e.hook(&["claude", "SessionStart"], e.payload("s2"), &held);
    let v = read(&dir.join("hook.json"));
    assert_eq!(v["session_id"], "s2");
    assert_eq!(v["state"], "idle");
    assert!(v.get("transcript_path").is_none(), "{v}");
}

#[test]
fn under_a_held_session_the_user_copy_is_ignored() {
    let e = Env::new();
    let dir = e.home().join("sessions/x");
    std::fs::create_dir_all(&dir).unwrap();
    e.hook(
        &["claude", "UserPromptSubmit", "--user"],
        e.payload("s1"),
        &[("RL_SESSION", "x"), ("RL_SESSION_AGENT", "claude")],
    );
    assert!(!dir.join("hook.json").exists());
    assert!(!e.home().join("state").exists());
}

#[test]
fn a_fresh_ask_makes_the_hook_do_nothing() {
    let e = Env::new();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        .to_string();
    e.hook(
        &["claude", "UserPromptSubmit", "--user"],
        e.payload("s1"),
        &[("RELAY_ASKING", &now)],
    );
    assert!(!e.home().join("state").exists());
}

#[test]
fn a_word_it_does_not_know_is_no_failure() {
    let e = Env::new();
    e.hook(&["--help"], json!({}), &[]);
    e.hook(&["nobody", "Stop"], e.payload("s1"), &[]);
    assert!(!e.home().join("state").exists());
}

#[test]
fn a_later_word_changes_the_state_and_keeps_the_rest() {
    let e = Env::new();
    let mut p = e.payload("s1");
    p["transcript_path"] = json!("/t/s1.jsonl");
    e.hook(&["claude", "UserPromptSubmit", "--user"], p, &[]);
    e.hook(&["claude", "Stop", "--user"], e.payload("s1"), &[]);
    let v = read(&e.state("claude", "s1"));
    assert_eq!(v["state"], "idle");
    assert_eq!(v["transcript_path"], "/t/s1.jsonl");
}

fn prompt_news(n: usize, from: &str) -> Value {
    json!({"hookSpecificOutput": {
        "hookEventName": "UserPromptSubmit",
        "additionalContext": format!("You have {n} relay message(s) waiting (from {from}). Call the relay inbox tool to read them."),
    }})
}

fn stop_news(n: usize, from: &str) -> Value {
    json!({
        "decision": "block",
        "reason": format!("You have {n} relay message(s) from {from}. Call the relay inbox tool to read them, then carry on."),
    })
}

#[test]
fn without_mail_claudes_hooks_say_nothing() {
    let e = Env::new();
    e.mail("someone-else", "a", 10);
    assert_eq!(
        e.says(&["claude", "UserPromptSubmit", "--user"], e.payload("s1"), &[]),
        None
    );
    assert_eq!(e.says(&["claude", "Stop", "--user"], e.payload("s1"), &[]), None);
}

#[test]
fn a_prompt_is_told_of_the_mail_waiting() {
    let e = Env::new();
    e.mail("s1", "a", 10);
    e.mail("s1", "b", 20);
    e.mail("s1", "a", 30);
    let said = e.says(&["claude", "UserPromptSubmit", "--user"], e.payload("s1"), &[]);
    assert_eq!(said, Some(prompt_news(3, "a, b")));
    // Told on every prompt while it waits; its state is kept as ever.
    let again = e.says(&["claude", "UserPromptSubmit", "--user"], e.payload("s1"), &[]);
    assert_eq!(again, Some(prompt_news(3, "a, b")));
    assert_eq!(read(&e.state("claude", "s1"))["state"], "busy");
}

#[test]
fn a_stop_blocks_once_for_the_same_mail_and_again_for_new_mail() {
    let e = Env::new();
    e.mail("s1", "a", 10);
    let stop = || e.says(&["claude", "Stop", "--user"], e.payload("s1"), &[]);
    assert_eq!(stop(), Some(stop_news(1, "a")));
    assert_eq!(stop(), None, "never twice for the same mail");
    e.mail("s1", "b", 20);
    assert_eq!(stop(), Some(stop_news(2, "a, b")), "new mail blocks again");
    assert_eq!(stop(), None);
}

#[test]
fn a_stop_already_kept_going_by_a_hook_does_not_block() {
    let e = Env::new();
    e.mail("s1", "a", 10);
    let mut p = e.payload("s1");
    p["stop_hook_active"] = json!(true);
    assert_eq!(e.says(&["claude", "Stop", "--user"], p, &[]), None);
    assert_eq!(
        e.says(&["claude", "Stop", "--user"], e.payload("s1"), &[]),
        Some(stop_news(1, "a")),
        "it was not told then"
    );
}

#[test]
fn a_held_claude_is_told_once_though_both_its_hooks_run() {
    let e = Env::new();
    let dir = e.home().join("sessions/x");
    std::fs::create_dir_all(&dir).unwrap();
    let meta = json!({
        "name": "x", "harness": "claude", "kind": "agent", "cwd": e.work(),
        "argv": ["claude"], "started": "2026-01-01T00:00:00Z", "socket": dir.join("sock"),
    });
    std::fs::write(dir.join("meta.json"), meta.to_string()).unwrap();
    // For its name, and for the conversation its hooks told of.
    e.mail("x", "a", 10);
    let held = [("RL_SESSION", "x"), ("RL_SESSION_AGENT", "claude")];
    let user = e.says(&["claude", "UserPromptSubmit", "--user"], e.payload("s1"), &held);
    assert_eq!(user, None, "the user copy is let go under a held session");
    let own = e.says(&["claude", "UserPromptSubmit"], e.payload("s1"), &held);
    assert_eq!(own, Some(prompt_news(1, "a")));
    e.mail("s1", "b", 20);
    assert_eq!(e.says(&["claude", "Stop", "--user"], e.payload("s1"), &held), None);
    assert_eq!(
        e.says(&["claude", "Stop"], e.payload("s1"), &held),
        Some(stop_news(2, "a, b"))
    );
    assert_eq!(e.says(&["claude", "Stop"], e.payload("s1"), &held), None);
}

#[test]
fn outside_relay_only_the_user_copy_tells_and_other_agents_never_print() {
    let e = Env::new();
    e.mail("s1", "a", 10);
    e.hook(&["claude", "UserPromptSubmit"], e.payload("s1"), &[]);
    e.hook(&["claude", "Stop"], e.payload("s1"), &[]);
    e.hook(&["codex", "UserPromptSubmit"], e.payload("s1"), &[]);
    e.hook(&["codex", "Stop"], e.payload("s1"), &[]);
    e.hook(&["claude", "Notification", "--user"], e.payload("s1"), &[]);
    assert_eq!(
        e.says(&["claude", "Stop", "--user"], e.payload("s1"), &[]),
        Some(stop_news(1, "a")),
        "none of those told it"
    );
}

#[test]
fn a_hook_with_nothing_to_do_still_reads_the_whole_payload() {
    let e = Env::new();
    let mut p = e.payload("s1");
    // Bigger than a pipe holds: an unread one would fail the agent's write.
    p["blob"] = json!("x".repeat(512 * 1024));
    e.hook(&["nobody", "Stop"], p.clone(), &[]);
    e.hook(&["claude", "Stop"], p, &[]);
}

#[test]
fn a_markdown_file_claude_wrote_is_kept_for_its_session_and_the_hook_says_nothing() {
    let env = Env::new();
    let work = env.work();
    let p = |tool: &str, file: &str| {
        json!({"session_id": "s-md", "cwd": work, "hook_event_name": "PostToolUse",
               "tool_name": tool, "tool_input": {"file_path": file}})
    };
    env.hook(&["claude", "PostToolUse", "--user"], p("Write", "docs/plan.md"), &[]);
    env.hook(
        &["claude", "PostToolUse", "--user"],
        p("Edit", "/elsewhere/src/lib.rs"),
        &[],
    );
    env.hook(
        &["claude", "PostToolUse", "--user"],
        p("Read", "/elsewhere/README.md"),
        &[],
    );
    let kept = read(&env.home().join("wrote/claude/s-md.json"));
    let files: Vec<&str> = kept["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert_eq!(files, [work.join("docs/plan.md").to_str().unwrap()]);
    assert!(env.state("claude", "s-md").exists(), "and it still tells how it stands");
}

// ---- The mail waiter (`rl hook claude Wait`) ---------------------------

impl Env {
    /// Starts the waiter with `payload`, as Claude starts an `asyncRewake`
    /// hook: in the background, its payload on stdin.
    fn waiter(&self, args: &[&str], payload: Value, env: &[(&str, &str)]) -> std::process::Child {
        let mut child = Command::new(env!("CARGO_BIN_EXE_rl"))
            .arg("hook")
            .args(args)
            .env_remove("RL_SESSION")
            .env_remove("RL_SESSION_AGENT")
            .env_remove("RELAY_ASKING")
            .env("RELAY_HOME", self.home())
            .env("HOME", self.tmp.path())
            .envs(env.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        child
    }

    /// The pid armed as the waiter of mail key `key`, once one is.
    fn armed(&self, key: &str, pid: u32) {
        let file = self.home().join("mail").join(key).join(".waiter");
        for _ in 0..100 {
            if std::fs::read_to_string(&file).is_ok_and(|t| t.trim() == pid.to_string()) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("{pid} never armed for {key}");
    }
}

/// How the waiter ended, within a while: its code and what it said.
fn ended(child: std::process::Child) -> (i32, String, String) {
    let pid = child.id();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output().unwrap());
    });
    let Ok(out) = rx.recv_timeout(std::time::Duration::from_secs(15)) else {
        let _ = Command::new("kill").arg(pid.to_string()).status();
        panic!("the waiter did not end");
    };
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn now_secs() -> i64 {
    jiff::Timestamp::now().as_second()
}

#[test]
fn the_waiter_wakes_claude_when_mail_comes_and_its_stop_does_not_tell_it_again() {
    let e = Env::new();
    let w = e.waiter(&["claude", "Wait", "--user"], e.payload("s1"), &[]);
    e.armed("s1", w.id());
    e.mail("s1", "api", now_secs());
    let (code, out, err) = ended(w);
    assert_eq!(code, 2, "exit 2 wakes Claude");
    assert_eq!(err, "relay mail from api: call the relay inbox tool to read it\n");
    assert_eq!(out, "");
    assert_eq!(
        e.says(&["claude", "Stop", "--user"], e.payload("s1"), &[]),
        None,
        "told of it by the waiter: its stop does not tell it again"
    );
    assert!(!e.home().join("mail/s1/.waiter").exists(), "disarmed");
}

#[test]
fn only_the_newest_waiter_of_a_session_stays_and_the_older_goes_quietly() {
    let e = Env::new();
    let older = e.waiter(&["claude", "Wait", "--user"], e.payload("s1"), &[]);
    e.armed("s1", older.id());
    let newer = e.waiter(&["claude", "Wait", "--user"], e.payload("s1"), &[]);
    e.armed("s1", newer.id());
    assert_eq!(ended(older), (0, String::new(), String::new()));
    e.mail("s1", "api", now_secs());
    let (code, _, err) = ended(newer);
    assert_eq!(code, 2);
    assert!(err.starts_with("relay mail from api"), "{err}");
}

#[test]
fn a_prompt_or_the_sessions_end_disarms_its_waiter_which_goes_quietly() {
    for event in ["UserPromptSubmit", "SessionEnd", "PostToolUse"] {
        let e = Env::new();
        let w = e.waiter(&["claude", "Wait", "--user"], e.payload("s1"), &[]);
        e.armed("s1", w.id());
        let mut p = e.payload("s1");
        p["prompt"] = json!("go on");
        e.run(&["claude", event, "--user"], p, &[]);
        assert_eq!(ended(w), (0, String::new(), String::new()), "{event}");
        e.mail("s1", "api", now_secs());
        assert_eq!(
            e.says(&["claude", "Stop", "--user"], e.payload("s1"), &[]),
            Some(stop_news(1, "api")),
            "{event}: mail since is told at the turn's end"
        );
    }
}

#[test]
fn a_waiter_of_an_agent_without_one_does_nothing() {
    let e = Env::new();
    e.mail("s1", "api", now_secs());
    for agent in ["codex", "antigravity", "nobody"] {
        let w = e.waiter(&[agent, "Wait"], e.payload("s1"), &[]);
        assert_eq!(ended(w), (0, String::new(), String::new()), "{agent}");
    }
}

// ---- Antigravity: mail at the next turn -----------------------------

#[test]
fn antigravity_is_told_at_a_turns_first_call_and_continued_once_at_its_stop() {
    let e = Env::new();
    let p = |n: u64| json!({"conversationId": "c1", "cwd": "", "workspacePaths": [e.work()], "invocationNum": n});
    e.mail("c1", "api", 10);
    let told = "You have 1 relay message(s) waiting (from api). Call the relay inbox tool to read them.";
    assert_eq!(
        e.says(&["antigravity", "PreInvocation"], p(0), &[]),
        Some(json!({"injectSteps": [{"systemMessage": {"systemMessage": told}}]}))
    );
    assert_eq!(
        e.says(&["antigravity", "PreInvocation"], p(1), &[]),
        None,
        "only a turn's first call"
    );
    let state = read(&e.state("antigravity", "c1"));
    assert_eq!(state["state"], "busy");
    assert_eq!(state["cwd"], json!(e.work()), "its first workspace, its cwd empty");
    let stop =
        |going: bool| json!({"conversationId": "c1", "cwd": e.work(), "continuationActive": going, "fullyIdle": true});
    assert_eq!(
        e.says(&["antigravity", "Stop"], stop(true), &[]),
        None,
        "a continuation already"
    );
    assert_eq!(
        e.says(&["antigravity", "Stop"], stop(false), &[]),
        Some(json!({
            "decision": "continue",
            "reason": "You have 1 relay message(s) from api. Call the relay inbox tool to read them, then carry on.",
        }))
    );
    assert_eq!(
        e.says(&["antigravity", "Stop"], stop(false), &[]),
        None,
        "once for the same mail"
    );
    assert_eq!(read(&e.state("antigravity", "c1"))["state"], "idle");
}

/// A claude session already known, with this process as its agent (no
/// harness gives a deterministic agent pid: `ps` finds an ancestor named
/// for it), and `config.json` as `config` says (none: no file); its turn
/// ends with a reply. What is under `replies/` after.
fn a_turn_ends(e: &Env, config: Option<&str>) -> PathBuf {
    let now = jiff::Timestamp::now();
    let state = json!({
        "agent": "claude", "session_id": "s1", "cwd": e.work(), "state": "busy",
        "pid": std::process::id(), "started": now, "at": now,
    });
    let path = e.home().join("state/claude/s1.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, state.to_string()).unwrap();
    if let Some(c) = config {
        std::fs::write(e.home().join("config.json"), c).unwrap();
    }
    let mut payload = e.payload("s1");
    payload["last_assistant_message"] = json!("the last reply");
    e.hook(&["claude", "Stop", "--user"], payload, &[]);
    e.home().join("replies")
}

#[test]
fn stop_hook_keeps_the_last_reply() {
    let e = Env::new();
    let replies = a_turn_ends(&e, Some(r#"{"setup": {"annotate": true}}"#));
    assert_eq!(kept(&replies.join("claude")), ["the last reply"]);
}

/// What is kept under `dir`, sorted.
fn kept(dir: &Path) -> Vec<String> {
    let mut texts: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|f| std::fs::read_to_string(f.unwrap().path()).unwrap())
        .collect();
    texts.sort();
    texts
}

/// A harness may end an idle session's process (Claude's background does
/// after an hour) and carry it on in a new one when you attach: its last
/// reply is still there to annotate, for every harness that has one.
#[test]
fn a_reply_outlives_its_process() {
    for agent in ["claude", "codex", "antigravity"] {
        for ended in [true, false] {
            let e = Env::new();
            std::fs::create_dir_all(e.state(agent, "s1").parent().unwrap()).unwrap();
            std::fs::write(e.home().join("config.json"), r#"{"setup":{"annotate":true}}"#).unwrap();
            let now = jiff::Timestamp::now();
            // Its process, gone since.
            let state = json!({
                "agent": agent, "session_id": "s1", "cwd": e.work(), "state": "busy",
                "pid": u32::MAX / 4, "started": now, "at": now,
            });
            std::fs::write(e.state(agent, "s1"), state.to_string()).unwrap();
            let payload = |sid: &str, said: &str| {
                json!({
                    "session_id": sid, "conversationId": sid, "cwd": e.work(),
                    "last_assistant_message": said, "transcriptPath": said,
                })
            };
            let says = |event: &str, sid: &str, said: &str| {
                let mut args = vec![agent, event];
                if agent == "claude" {
                    args.push("--user");
                }
                e.run(&args, payload(sid, said), &[]);
            };
            says("Stop", "s1", "the reply");
            if ended {
                says("SessionEnd", "s1", "");
            }
            // Another session's turn ends: what is swept is not this one's.
            says("Stop", "s2", "another");
            says("SessionStart", "s1", "");
            assert_eq!(
                kept(&e.home().join("replies").join(agent)),
                ["another", "the reply"],
                "{agent}, ended {ended}"
            );
        }
    }
}

#[test]
fn stop_hook_keeps_nothing_with_annotate_off() {
    for config in [
        None,
        Some(r#"{"setup": {"annotate": false}}"#),
        Some(r#"{"setup": {"annotate": "not a bool"}}"#),
    ] {
        let e = Env::new();
        let replies = a_turn_ends(&e, config);
        assert!(!replies.exists(), "{config:?}: nothing under replies/");
        assert_eq!(read(&e.state("claude", "s1"))["state"], "idle", "the rest as ever");
    }
}

#[test]
fn codex_threads_sharing_a_daemon_keep_separate_replies() {
    let e = Env::new();
    let dir = e.home().join("state/codex");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(e.home().join("config.json"), r#"{"setup":{"annotate":true}}"#).unwrap();
    let now = jiff::Timestamp::now();
    for id in ["one", "two"] {
        let state = json!({
            "agent": "codex", "session_id": id, "cwd": e.work(), "state": "busy",
            "pid": std::process::id(), "started": now, "at": now,
        });
        std::fs::write(e.state("codex", id), state.to_string()).unwrap();
        e.hook(&["codex", "SessionStart"], e.payload(id), &[]);
        let mut payload = e.payload(id);
        payload["last_assistant_message"] = json!(id);
        e.hook(&["codex", "Stop"], payload, &[]);
    }
    assert_eq!(kept(&e.home().join("replies/codex")), ["one", "two"]);
    assert!(e.state("codex", "one").exists());
}
