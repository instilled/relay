//! `rl new | ls | stop | rm` against the real `rl-session` holder.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

fn session_bin() -> Option<PathBuf> {
    let p = PathBuf::from(env!("CARGO_BIN_EXE_rl")).with_file_name("rl-session");
    p.is_file().then_some(p)
}

struct Env {
    tmp: tempfile::TempDir,
    session: PathBuf,
}

impl Env {
    fn new() -> Option<Self> {
        let Some(session) = session_bin() else {
            eprintln!("skipping: rl-session not built (run `cargo test --workspace`)");
            return None;
        };
        Some(Self {
            tmp: tempfile::tempdir().unwrap(),
            session,
        })
    }

    fn home(&self) -> PathBuf {
        self.tmp.path().join("relay")
    }

    fn dir(&self, name: &str) -> PathBuf {
        let d = self.tmp.path().join(name);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn rl(&self, cwd: &Path, args: &[&str]) -> (bool, String, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_rl"))
            .args(args)
            .current_dir(cwd)
            .env("RELAY_HOME", self.home())
            .env("HOME", self.tmp.path())
            .env("RELAY_SESSION_BIN", &self.session)
            // `rl ls` asks the harnesses on PATH for their sessions: none of
            // the real ones here.
            .env("PATH", "/usr/bin:/bin")
            .output()
            .unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).trim().to_string(),
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        )
    }

    fn ls(&self) -> Vec<serde_json::Value> {
        let (ok, out, err) = self.rl(self.tmp.path(), &["ls", "--json"]);
        assert!(ok, "{err}");
        serde_json::from_str(&out).unwrap()
    }
}

/// Whether `pid` is still running. A holder is detached, so once it exits it
/// can sit as a zombie until something reaps it — on a CI runner whose init
/// doesn't, for good. `kill(pid, 0)` succeeds on a zombie, so on Linux the
/// state in `/proc` decides.
fn running(pid: i32) -> bool {
    if nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None).is_err() {
        return false;
    }
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        // The state follows the parenthesised command name.
        Ok(stat) => stat
            .rsplit_once(')')
            .is_none_or(|(_, rest)| !rest.trim_start().starts_with('Z')),
        Err(_) => true,
    }
}

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !f() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn new_ls_stop_rm() {
    let Some(env) = Env::new() else { return };
    let cwd = env.dir("proj");
    let (ok, name, err) = env.rl(&cwd, &["new", "--", "sh", "-c", "echo hi; sleep 30"]);
    assert!(ok, "{err}");
    assert_eq!(name, "proj-sh");

    let row = || env.ls().into_iter().find(|r| r["name"] == name).unwrap();
    wait_for("a live session with a state", || {
        let r = row();
        r["status"] == "live" && r["state"].is_string()
    });
    let r = row();
    assert_eq!(r["harness"], "sh");
    assert_eq!(
        (r["kind"].as_str(), r["id"].as_str()),
        (Some("held"), Some(name.as_str()))
    );
    assert!(r["holder_pid"].as_u64().unwrap() > 0);

    // A live session is not removed.
    let (ok, _, err) = env.rl(&cwd, &["rm", &name]);
    assert!(!ok);
    assert!(err.contains("stop"), "{err}");

    let (ok, _, err) = env.rl(&cwd, &["stop", &name]);
    assert!(ok, "{err}");
    assert!(env.home().join("sessions").join(&name).join("exit").is_file());
    assert_ne!(row()["status"], "live");

    let (ok, _, err) = env.rl(&cwd, &["rm", &name]);
    assert!(ok, "{err}");
    assert!(!env.home().join("sessions").join(&name).exists());
    assert!(env.ls().is_empty());
}

#[test]
fn a_peek_at_a_held_shell_is_its_screen_now_and_leaves_it_as_it_was() {
    use rl_detect::harness::{self, Owner, Peek, Session};
    let Some(env) = Env::new() else { return };
    let cwd = env.dir("peek");
    let script = "printf '\\033[1mfirst\\033[m\\n'; i=0; while [ $i -lt 30 ]; do echo line $i; i=$((i+1)); done; \
                  printf 'ready> '; sleep 30";
    let (ok, name, err) = env.rl(&cwd, &["new", "--name-only", "--", "sh", "-c", script]);
    assert!(ok, "{err}");
    let dir = env.home().join("sessions").join(&name);
    harness::set_holder(std::sync::Arc::new(rl::cmd::Store));
    let sh = harness::of(rl_detect::Registry::builtin().profile("sh").unwrap(), None);
    let s = Session {
        harness: "sh".into(),
        owner: Owner::Relay {
            live: true,
            dir: dir.clone(),
        },
        id: name.clone(),
        session_id: String::new(),
        cwd: cwd.clone(),
        state: rl_core::state::RunState::Working,
        words: String::new(),
        name: name.clone(),
        relay_name: None,
        attached: false,
        reach: Default::default(),
    };
    let mut peeked = Peek::Nothing(String::new());
    wait_for("the shell's last line on its screen", || {
        peeked = sh.peek(&s, 3);
        matches!(&peeked, Peek::Lines(l) if l.last().is_some_and(|l| l == "ready>"))
    });
    assert_eq!(
        peeked,
        Peek::Lines(vec!["line 28".into(), "line 29".into(), "ready>".into()]),
        "its last lines, as text"
    );
    let Peek::Lines(all) = sh.peek(&s, 100) else {
        panic!("its screen");
    };
    assert_eq!(
        all.first().map(String::as_str),
        Some("first"),
        "the history too, no escapes"
    );
    // Nothing was sent: it is still going, at its prompt as it was.
    let row = env.ls().into_iter().find(|r| r["name"] == name).unwrap();
    assert_eq!(row["status"], "live", "{row}");
    assert_eq!(sh.peek(&s, 1), Peek::Lines(vec!["ready>".into()]));
    let (ok, _, err) = env.rl(&cwd, &["stop", &name]);
    assert!(ok, "{err}");
    let gone = Session {
        owner: Owner::Relay {
            live: false,
            dir: env.home().join("sessions").join("nobody"),
        },
        id: "nobody".into(),
        ..s
    };
    assert!(matches!(sh.peek(&gone, 3), Peek::Nothing(_)));
}

#[test]
fn a_nudge_types_into_a_held_session_through_its_holder_and_leaves_it_going() {
    use rl_detect::harness::Holder;
    let Some(env) = Env::new() else { return };
    let cwd = env.dir("nudge");
    let got = cwd.join("got");
    let script = format!("read line; echo \"got:$line\" > '{}'; sleep 30", got.display());
    let (ok, name, err) = env.rl(&cwd, &["new", "--name-only", "--", "sh", "-c", &script]);
    assert!(ok, "{err}");
    let dir = env.home().join("sessions").join(&name);
    rl::cmd::Store
        .type_in(
            &dir,
            &name,
            "relay mail from api: call the relay inbox tool to read it",
            "\r",
        )
        .unwrap();
    wait_for("the line typed, then submitted", || {
        std::fs::read_to_string(&got).is_ok_and(|t| t.ends_with('\n'))
    });
    assert_eq!(
        std::fs::read_to_string(&got).unwrap(),
        "got:relay mail from api: call the relay inbox tool to read it\n"
    );
    let row = env.ls().into_iter().find(|r| r["name"] == name).unwrap();
    assert_eq!(row["status"], "live", "typing into it does not end it: {row}");
    let (ok, _, err) = env.rl(&cwd, &["stop", &name]);
    assert!(ok, "{err}");
}

#[test]
fn a_stopped_session_reads_stopped_whatever_its_code() {
    let Some(env) = Env::new() else { return };
    let cwd = env.dir("hup");
    // As zsh does: a hang-up, and it exits 1.
    let script = "trap 'exit 1' HUP; while :; do sleep 1; done";
    let (ok, name, err) = env.rl(&cwd, &["new", "--name-only", "--", "sh", "-c", script]);
    assert!(ok, "{err}");
    let (ok, _, err) = env.rl(&cwd, &["stop", &name]);
    assert!(ok, "{err}");
    let dir = env.home().join("sessions").join(&name);
    let exit: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("exit")).unwrap()).unwrap();
    assert_eq!(exit["code"], 1, "{exit}");
    assert!(dir.join("stopped").is_file(), "the stop said so in its folder");
    let row = env.ls().into_iter().find(|r| r["name"] == name).unwrap();
    assert_eq!(row["state"], "stopped", "{row}");
}

#[test]
fn two_in_one_folder_get_distinct_names() {
    let Some(env) = Env::new() else { return };
    let cwd = env.dir("twin");
    let (ok, a, err) = env.rl(&cwd, &["new", "--name-only", "--", "sleep", "30"]);
    assert!(ok, "{err}");
    let (ok, b, err) = env.rl(&cwd, &["new", "--name-only", "--", "sleep", "30"]);
    assert!(ok, "{err}");
    assert_ne!(a, b);
    for n in [&a, &b] {
        assert!(env.rl(&cwd, &["stop", n]).0);
    }
}

#[test]
fn a_failing_argv_leaves_no_folder() {
    let Some(env) = Env::new() else { return };
    let cwd = env.dir("bad");
    let (ok, _, err) = env.rl(&cwd, &["new", "--", "/nonexistent"]);
    assert!(!ok);
    assert!(!err.is_empty());
    let sessions = env.home().join("sessions");
    let left = std::fs::read_dir(&sessions).map(|d| d.count()).unwrap_or(0);
    assert_eq!(left, 0, "{err}");
}

#[test]
fn meta_is_there_before_the_holder_starts_and_a_failed_start_leaves_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let marker = tmp.path().join("marker");
    let fake = tmp.path().join("fake-session");
    // Records what the session folder held when the holder started (its
    // `--exit-file` argument sits in that folder), then fails.
    std::fs::write(
        &fake,
        format!(
            "#!/bin/sh\nwhile [ $# -gt 0 ]; do [ \"$1\" = --exit-file ] && f=\"$2\"; shift; done\n\
             cat \"$(dirname \"$f\")/meta.json\" > {}\necho boom >&2\nexit 1\n",
            marker.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let cwd = tmp.path().join("proj");
    std::fs::create_dir_all(&cwd).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_rl"))
        .args(["new", "--", "sleep", "30"])
        .current_dir(&cwd)
        .env("RELAY_HOME", tmp.path().join("relay"))
        .env("HOME", tmp.path())
        .env("RELAY_SESSION_BIN", &fake)
        .output()
        .unwrap();
    assert!(!out.status.success());
    let meta: serde_json::Value = serde_json::from_slice(&std::fs::read(&marker).unwrap()).unwrap();
    assert_eq!(meta["name"], "proj-sleep");
    assert!(meta.get("holder_pid").is_none(), "no pid yet: {meta}");
    assert!(meta["started"].is_string());
    let sessions = tmp.path().join("relay/sessions");
    assert_eq!(std::fs::read_dir(&sessions).map(|d| d.count()).unwrap_or(0), 0);
}

#[test]
fn stopping_an_ended_session_lets_its_lingering_holder_go() {
    let Some(env) = Env::new() else { return };
    let cwd = env.dir("done");
    let (ok, name, err) = env.rl(&cwd, &["new", "--name-only", "--", "sh", "-c", "exit 0"]);
    assert!(ok, "{err}");
    let exit = env.home().join("sessions").join(&name).join("exit");
    wait_for("the exit file", || exit.is_file());
    let pid = env.ls().into_iter().find(|r| r["name"] == name).unwrap()["holder_pid"]
        .as_i64()
        .unwrap() as i32;
    let alive = || running(pid);
    assert!(alive(), "the holder lingers after its session ends");
    let (ok, _, err) = env.rl(&cwd, &["stop", &name]);
    assert!(ok, "{err}");
    wait_for("the holder to go", || !alive());
}

#[test]
fn removing_an_ended_session_closes_its_lingering_holder_first() {
    let Some(env) = Env::new() else { return };
    let cwd = env.dir("done");
    let (ok, name, err) = env.rl(&cwd, &["new", "--name-only", "--", "sh", "-c", "exit 0"]);
    assert!(ok, "{err}");
    let dir = env.home().join("sessions").join(&name);
    wait_for("the exit file", || dir.join("exit").is_file());
    let pid = env.ls().into_iter().find(|r| r["name"] == name).unwrap()["holder_pid"]
        .as_i64()
        .unwrap() as i32;
    let alive = || running(pid);
    assert!(alive(), "the holder lingers after its session ends");
    let (ok, _, err) = env.rl(&cwd, &["rm", &name]);
    assert!(ok, "{err}");
    assert!(!dir.exists());
    // Closed by rm, not left to find its socket gone: a moment, not a poll for ever.
    // Well under the holder's 60 s socket check, with room for a loaded machine.
    let until = Instant::now() + Duration::from_secs(10);
    while alive() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!alive(), "the holder went with the session");
}

#[test]
fn color_sets_clears_and_errors() {
    let Some(env) = Env::new() else { return };
    let cwd = env.dir("proj");
    let (ok, name, err) = env.rl(&cwd, &["new", "--", "sh", "-c", "sleep 30"]);
    assert!(ok, "{err}");
    let config = || std::fs::read_to_string(env.home().join("config.json")).unwrap_or_default();

    let (ok, out, err) = env.rl(&cwd, &["color", &name, "pink"]);
    assert!(ok, "{err}");
    assert_eq!(out, format!("{name}: pink"));
    assert!(config().contains(&format!("\"r:{name}\": \"pink\"")), "{}", config());
    let (ok, _, err) = env.rl(&cwd, &["color", &name, "#ff8800"]);
    assert!(ok, "{err}");
    assert!(config().contains("#ff8800"));
    // A harness's own session by its key; one that is not there is an error.
    let (ok, _, err) = env.rl(&cwd, &["color", "n:claude:abc", "blue"]);
    assert!(ok, "{err}");
    let (ok, _, err) = env.rl(&cwd, &["color", "o:claude:nope", "blue"]);
    assert!(!ok && err.contains("no such session"), "{err}");
    let (ok, _, err) = env.rl(&cwd, &["color", "nobody", "blue"]);
    assert!(!ok && err.contains("no such session"), "{err}");
    let (ok, _, err) = env.rl(&cwd, &["color", &name, "chartreuse"]);
    assert!(!ok && err.contains("not a colour"), "{err}");
    assert!(config().contains("#ff8800"), "a bad colour changes nothing");

    let (ok, out, err) = env.rl(&cwd, &["color", &name, "none"]);
    assert!(ok, "{err}");
    assert!(out.contains("no colour"));
    assert!(!config().contains(&format!("r:{name}")));

    env.rl(&cwd, &["stop", &name]);
    env.rl(&cwd, &["rm", &name]);
}

fn list_prefs(env: &Env) -> serde_json::Value {
    let config = std::fs::read_to_string(env.home().join("config.json")).unwrap();
    serde_json::from_str::<serde_json::Value>(&config).unwrap()["list"].take()
}

#[test]
fn new_keeps_a_held_sessions_name_and_topic_until_it_is_removed() {
    let Some(env) = Env::new() else { return };
    let cwd = env.dir("proj");
    let (ok, name, err) = env.rl(
        &cwd,
        &[
            "new",
            "--name",
            " the build ",
            "--topic",
            "billing",
            "--",
            "sh",
            "-c",
            "exit 0",
        ],
    );
    assert!(ok, "{err}");
    let key = format!("r:{name}");
    let list = list_prefs(&env);
    assert_eq!(list["names"][&key], "the build");
    assert_eq!(list["topic_of"][&key], "billing");
    wait_for("it to end", || {
        env.home().join("sessions").join(&name).join("exit").is_file()
    });
    let (ok, _, err) = env.rl(&cwd, &["rm", &name]);
    assert!(ok, "{err}");
    assert!(!list_prefs(&env).to_string().contains("billing"));
}

#[test]
fn sessions_started_at_once_are_all_filed() {
    let Some(env) = Env::new() else { return };
    let cwd = env.dir("proj");
    std::thread::scope(|s| {
        for i in 0..6 {
            let (env, cwd) = (&env, &cwd);
            s.spawn(move || {
                let topic = format!("t{i}");
                let (ok, _, err) = env.rl(cwd, &["new", "--topic", &topic, "--", "sh", "-c", "exit 0"]);
                assert!(ok, "{err}");
            });
        }
    });
    assert_eq!(list_prefs(&env)["topics"].as_array().unwrap().len(), 6);
}

#[test]
fn new_starts_nothing_it_could_not_file_or_put_in_a_background() {
    let Some(env) = Env::new() else { return };
    let cwd = env.dir("proj");
    for (args, why) in [
        (&["--topic", "two words"][..], "not a topic"),
        (&["--name", " "], "--name is one line"),
        (&["--bg"], "--bg starts an agent"),
        (&["--bg", "--harness", "antigravity"], "no background of its own"),
        (
            &["--bg", "--harness", "claude", "--", "--model", "x"],
            "`--model` can't go",
        ),
    ] {
        let (ok, _, err) = env.rl(&cwd, &[&["new"], args].concat());
        assert!(!ok, "{args:?}");
        assert!(err.contains(why), "{args:?}: {err}");
    }
    std::fs::create_dir_all(env.home()).unwrap();
    std::fs::write(env.home().join("config.json"), "{ not json").unwrap();
    let (ok, _, _) = env.rl(&cwd, &["new", "--topic", "billing", "--", "sh"]);
    assert!(!ok, "a config.json that does not read");
    std::fs::remove_file(env.home().join("config.json")).unwrap();
    assert!(env.ls().is_empty());
}
