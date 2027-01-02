//! Topics with a coordinator, through the real `rl`: what hooks leave, and
//! the `rl topic settle` they start.

use rl::config::Config;
use rl::store::{mail, topic};
use rl_core::Home;
use serde_json::{Value, json};
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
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
