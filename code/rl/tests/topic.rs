//! Topics with a coordinator, through the real `rl`: what hooks leave, and
//! the `rl topic settle` they start.

use rl::config::Config;
use rl::store::{mail, topic};
use rl_core::Home;
use serde_json::{Value, json};
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Env {
    tmp: tempfile::TempDir,
}

/// Each harness, and how its `Stop` names its session.
const ENDS: [(&str, &str, &str); 3] = [
    ("claude", "session_id", "c-worker"),
    ("codex", "session_id", "x-worker"),
    ("antigravity", "conversationId", "g-worker"),
];

impl Env {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("work")).unwrap();
        let env = Self { tmp };
        env.home().ensure_store().unwrap();
        env
    }

    fn home(&self) -> Home {
        Home::at(self.tmp.path().join("relay"))
    }

    fn work(&self) -> PathBuf {
        self.tmp.path().join("work")
    }

    /// `rl` with none of the real harnesses in reach.
    fn rl(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_rl"));
        cmd.args(args)
            .env_remove("RL_SESSION")
            .env_remove("RL_SESSION_AGENT")
            .env_remove("RELAY_ASKING")
            .env_remove("CLAUDE_CODE_SESSION_ID")
            .env("RL_TOPIC_MERGE_MS", "300")
            .env("RELAY_HOME", self.home().path())
            .env("HOME", self.tmp.path())
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd
    }

    fn start(&self, harness: &str, event: &str, field: &str, id: &str) -> Child {
        let mut args = vec!["hook", harness, event];
        if harness == "claude" {
            args.push("--user");
        }
        // A group of its own, as a harness runs its hooks.
        let mut child = self.rl(&args).process_group(0).spawn().unwrap();
        let payload = json!({ field: id, "cwd": self.work() });
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(payload.to_string().as_bytes()).unwrap();
        child
    }

    /// Runs a hook; what it printed.
    fn hook(&self, harness: &str, event: &str, field: &str, id: &str) -> String {
        let out = self.start(harness, event, field, id).wait_with_output().unwrap();
        assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    }

    /// A topic that `boss`, a Claude in your terminal, coordinates, with a
    /// worker of each harness.
    fn topic(&self) -> String {
        self.hook("claude", "SessionStart", "session_id", "boss");
        let slug = topic::coordinate(&self.home(), "a", "boss").unwrap();
        for (harness, _, id) in ENDS {
            self.files(harness, id);
        }
        slug
    }

    fn files(&self, harness: &str, id: &str) {
        let home = self.home();
        Config::change(&home, |c| {
            // Not `topic::file`, which would settle in this process's own
            // environment.
            c.list.set_topic(&format!("o:{harness}:{id}"), Some("a"));
        })
        .unwrap();
        topic::change(&home, "a", |t| {
            t.workers.insert(id.into(), topic::Worker::new(harness));
        })
        .unwrap();
    }

    fn mailed(&self) -> Vec<String> {
        let mut all = mail::waiting(&self.home(), "boss");
        all.sort_by_key(|m| m.at);
        all.into_iter().map(|m| m.text).collect()
    }

    fn settled(&self) -> bool {
        topic::events(&self.home(), "a").is_empty()
    }
}

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !f() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

#[test]
fn turns_of_every_harness_that_end_together_wake_the_coordinator_once() {
    let e = Env::new();
    e.topic();
    for (harness, field, id) in ENDS {
        assert_eq!(e.hook(harness, "Stop", field, id), "", "a hook says nothing of it");
    }
    wait_for("the report", || !e.mailed().is_empty() && e.settled());
    let all = e.mailed().join("\n");
    for (_, _, id) in ENDS {
        assert_eq!(all.matches(&format!("{id} finished a turn")).count(), 1, "{all}");
    }
}

#[test]
fn a_settle_outlives_the_hook_that_started_it_and_its_harness_killing_that() {
    for (harness, field, id) in ENDS {
        let e = Env::new();
        e.topic();
        let started = Instant::now();
        let child = e.start(harness, "Stop", field, id);
        let group = nix::unistd::Pid::from_raw(child.id() as i32);
        // Its pipes close with it: a harness that waits for their end (and
        // one that runs its hooks without waiting, Codex) waits for no settle.
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        assert!(started.elapsed() < Duration::from_millis(1500), "{harness}");
        // What is left of its group is killed, as at a hook's timeout.
        let _ = nix::sys::signal::killpg(group, nix::sys::signal::Signal::SIGKILL);
        wait_for("the report", || !e.mailed().is_empty());
        assert_eq!(e.mailed(), [format!("{id} finished a turn")], "{harness}");
        wait_for("its event gone", || e.settled());
    }
}

#[test]
fn a_turn_kept_going_by_mail_has_not_ended_until_it_does() {
    let e = Env::new();
    e.topic();
    let leave = |key: &str| {
        let m = mail::Message {
            from: "you".into(),
            to: key.into(),
            text: "hi".into(),
            at: jiff::Timestamp::now(),
        };
        mail::send(&e.home(), key, &m).unwrap();
    };
    for (harness, field, id) in ENDS.into_iter().filter(|(h, _, _)| *h != "codex") {
        leave(id);
        let said: Value = serde_json::from_str(&e.hook(harness, "Stop", field, id)).unwrap();
        assert!(said["decision"].is_string(), "{said}");
        assert!(e.settled() && e.mailed().is_empty(), "{harness}: not told yet");
    }
    // The end it then comes to says idle as the last one did.
    e.hook("claude", "Stop", "session_id", "c-worker");
    wait_for("the report", || !e.mailed().is_empty());
    assert_eq!(e.mailed(), ["c-worker finished a turn"]);
}

#[test]
fn an_idle_session_said_to_be_idle_again_is_no_second_turn() {
    let e = Env::new();
    e.topic();
    topic::change(&e.home(), "a", |t| t.paused = true).unwrap();
    let told = || topic::events(&e.home(), "a").len();
    e.hook("claude", "Stop", "session_id", "c-worker");
    assert_eq!(told(), 1);
    let mut child = e.rl(&["hook", "claude", "Notification", "--user"]).spawn().unwrap();
    let p = json!({ "session_id": "c-worker", "cwd": e.work(), "notification_type": "idle_prompt" });
    child.stdin.take().unwrap().write_all(p.to_string().as_bytes()).unwrap();
    child.wait().unwrap();
    assert_eq!(told(), 1);
}

#[test]
fn a_hook_of_a_session_in_no_topic_leaves_nothing_and_stays_in_its_time_with_many() {
    let e = Env::new();
    e.hook("claude", "Stop", "session_id", "s0");
    assert!(!e.home().topics_dir().exists());
    for i in 0..20 {
        let slug = topic::coordinate(&e.home(), &format!("t{i}"), &format!("boss{i}")).unwrap();
        topic::change(&e.home(), &slug, |t| {
            for w in 0..6 {
                t.workers.insert(format!("w{i}-{w}"), topic::Worker::new("codex"));
            }
        })
        .unwrap();
    }
    for (harness, field, id) in ENDS {
        let started = Instant::now();
        e.hook(harness, "Stop", field, id);
        let took = started.elapsed();
        assert!(took < Duration::from_millis(1500), "{harness}: {took:?}");
    }
    for i in 0..20 {
        let slug = format!("t{i}");
        assert!(topic::events(&e.home(), &slug).is_empty());
        assert!(!topic::is_asked_again(&e.home(), &slug), "no settle started");
    }
}

/// Starts a session in its background, as the real one does: what it was
/// told is kept, and it is listed as working from then on.
const CLAUDE: &str = r#"#!/bin/sh
here=$(dirname "$0")
case "$1" in
--bg)
  printf '%s\n' "$@" > "$here/claude.argv"
  printf '[{"id":"0a1b2c3d","cwd":"%s","kind":"background","startedAt":1794039542131,"sessionId":"0a1b2c3d-0000-4000-8000-000000000000","name":"n","status":"busy","state":"working"}]' "$PWD" > "$here/listed"
  echo "started 0a1b2c3d · claude attach 0a1b2c3d" ;;
agents) cat "$here/listed" 2>/dev/null || echo '[]' ;;
esac
"#;

/// Stops the session Relay holds, whatever became of the test.
struct Held<'a>(&'a Env, PathBuf, String);

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let _ = self.0.by(&self.1, &["stop", &self.2]).output();
    }
}

impl Env {
    /// `rl` with the stand-ins in `bin` for its harnesses.
    fn by(&self, bin: &Path, args: &[&str]) -> Command {
        let mut cmd = self.rl(args);
        cmd.env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .env("RL_TOPIC_MERGE_MS", "1500")
            .current_dir(self.work());
        cmd
    }

    fn said(&self, bin: &Path, args: &[&str]) -> String {
        let out = self.by(bin, args).output().unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    }

    /// The tool `name` called by `boss`, as Claude runs `rl mcp`.
    fn tool(&self, bin: &Path, name: &str, args: Value) -> String {
        let mut child = self
            .by(bin, &["mcp", "--harness", "claude"])
            .env("CLAUDE_CODE_SESSION_ID", "boss")
            .spawn()
            .unwrap();
        let call =
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } });
        writeln!(child.stdin.take().unwrap(), "{call}").unwrap();
        let out = child.wait_with_output().unwrap();
        let reply: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {out:?}"));
        let result = &reply["result"];
        assert!(result["isError"].is_null(), "{reply}");
        result["content"][0]["text"].as_str().unwrap().to_string()
    }
}

#[test]
fn a_coordinator_starts_workers_hears_of_both_at_once_and_closing_one_starts_the_next() {
    use std::os::unix::fs::PermissionsExt;
    if !Path::new(env!("CARGO_BIN_EXE_rl"))
        .with_file_name("rl-session")
        .is_file()
    {
        eprintln!("skipping: rl-session not built (run `cargo test --workspace`)");
        return;
    }
    let e = Env::new();
    let bin = &e.tmp.path().join("bin");
    std::fs::create_dir_all(bin).unwrap();
    let daemon = concat!(env!("CARGO_MANIFEST_DIR"), "/../fixtures/stand-in-codex-daemon");
    std::fs::copy(daemon, bin.join("codex")).unwrap();
    for (name, script) in [("claude", CLAUDE), ("agy", "#!/bin/sh\nexec sleep 120\n")] {
        std::fs::write(bin.join(name), script).unwrap();
        std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    e.hook("claude", "SessionStart", "session_id", "boss");
    assert!(
        e.said(bin, &["topic", "coordinate", "a", "boss"])
            .starts_with("boss coordinates a")
    );
    e.said(bin, &["topic", "limit", "a", "2"]);

    let started = e.tool(bin, "topic_start", json!({ "task": "one", "harness": "antigravity" }));
    let agy = started.split_whitespace().nth(1).unwrap().to_string();
    let _held = Held(&e, bin.clone(), agy.clone());
    let started = e.tool(bin, "topic_start", json!({ "task": "two", "harness": "codex" }));
    assert!(started.contains("(codex)"), "{started}");
    let queued = e.tool(bin, "topic_start", json!({ "task": "three", "harness": "claude" }));
    assert!(queued.starts_with("queued as"), "{queued}");
    let t = || topic::read(&e.home(), "a").unwrap().unwrap();
    let codex = t().workers.keys().find(|k| **k != agy).unwrap().clone();
    assert_eq!((t().taken(), t().queue.len()), (2, 1));

    let stop = json!({ "conversationId": "g1", "cwd": e.work() });
    let mut hook = e
        .by(bin, &["hook", "antigravity", "Stop"])
        .env("RL_SESSION", &agy)
        .env("RL_SESSION_AGENT", "antigravity")
        .spawn()
        .unwrap();
    hook.stdin
        .take()
        .unwrap()
        .write_all(stop.to_string().as_bytes())
        .unwrap();
    assert!(hook.wait_with_output().unwrap().stdout.is_empty());
    let mut hook = e.by(bin, &["hook", "codex", "Stop"]).spawn().unwrap();
    let stop = json!({ "session_id": codex, "cwd": e.work() });
    hook.stdin
        .take()
        .unwrap()
        .write_all(stop.to_string().as_bytes())
        .unwrap();
    hook.wait().unwrap();
    let reports = || -> Vec<String> {
        e.mailed()
            .into_iter()
            .filter(|m| m.contains("finished a turn"))
            .collect()
    };
    wait_for("the report", || !reports().is_empty() && e.settled());
    let all = reports();
    assert_eq!(all.len(), 1, "{all:?}");
    assert!(all[0].contains(&agy) && all[0].lines().count() == 2, "{all:?}");

    assert!(!bin.join("claude.argv").exists(), "no place yet");
    e.tool(bin, "topic_mark", json!({ "session": agy, "mark": "done" }));
    wait_for("the queued one to start", || {
        t().workers.contains_key("0a1b2c3d-0000-4000-8000-000000000000")
    });
    let argv = std::fs::read_to_string(bin.join("claude.argv")).unwrap();
    assert!(argv.contains("# Your task\n\nthree"), "{argv}");
    assert_eq!((t().taken(), t().queue.len()), (2, 0));
    let status = e.said(bin, &["topic", "status", "a"]);
    assert!(status.contains(&format!("{agy} · antigravity · done")), "{status}");
    e.said(bin, &["topic", "pause", "a"]);
    assert!(t().paused);
    e.said(bin, &["topic", "resume", "a"]);
    e.said(bin, &["topic", "end", "a"]);
    assert!(!topic::dir(&e.home(), "a").exists());
    let ls = e.said(bin, &["ls"]);
    let held = ls.lines().find(|l| l.starts_with(&agy)).unwrap();
    assert!(!held.contains("stopped"), "its sessions go on: {ls}");
}
