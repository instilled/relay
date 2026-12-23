//! `rl new --harness claude --bg` starts the session in Claude's own
//! background, as the list's command line does: named with `-n`, its id
//! printed, filed under its topic. `claude` is a stand-in, first on PATH.

use std::os::unix::fs::PermissionsExt;
use std::process::Command;

/// Keeps the words `--bg` was given, one a line, and lists the session from
/// then on; `env` is what it saw of a Relay session's own environment.
const CLAUDE: &str = r#"#!/bin/sh
here=$(dirname "$0")
case "$1" in
--bg)
  printf '%s\n' "$@" > "$here/argv"
  echo "[$RL_SESSION]" > "$here/env"
  printf '[{"id":"0a1b2c3d","cwd":"%s","kind":"background","startedAt":1794039542131,"sessionId":"0a1b2c3d-0000-4000-8000-000000000000","name":"n","status":"busy","state":"working"}]' "$PWD" > "$here/listed"
  echo "started 0a1b2c3d · claude attach 0a1b2c3d" ;;
agents) cat "$here/listed" 2>/dev/null || echo '[]' ;;
esac
"#;

#[test]
fn bg_starts_claude_in_its_own_background_named_and_filed() {
    let tmp = tempfile::tempdir().unwrap();
    let bin = tmp.path().join("bin");
    let proj = tmp.path().join("proj");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(&proj).unwrap();
    let claude = bin.join("claude");
    std::fs::write(&claude, CLAUDE).unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    let home = tmp.path().join("relay");
    let out = Command::new(env!("CARGO_BIN_EXE_rl"))
        .args(["new", "--harness", "claude", "--bg", "--name", "invoice api"])
        .args(["--topic", "billing", "--", "fix the login\nthen test"])
        .current_dir(&proj)
        .env("RELAY_HOME", &home)
        .env("HOME", tmp.path())
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        // As an agent Relay holds starts another.
        .env("RL_SESSION", "the-orchestrator")
        .env("RL_SESSION_AGENT", "claude")
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "0a1b2c3d");
    assert!(err.contains("claude attach 0a1b2c3d"), "{err}");
    let read = |f: &str| std::fs::read_to_string(bin.join(f)).unwrap();
    assert_eq!(read("argv"), "--bg\n-n\ninvoice api\nfix the login\nthen test\n");
    assert_eq!(read("env").trim(), "[]", "it is not the session that started it");
    let config: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(home.join("config.json")).unwrap()).unwrap();
    assert_eq!(config["list"]["topic_of"]["n:claude:0a1b2c3d"], "billing");
    let held = std::fs::read_dir(home.join("sessions")).map_or(0, |d| d.count());
    assert_eq!(held, 0, "Relay holds nothing");
}
