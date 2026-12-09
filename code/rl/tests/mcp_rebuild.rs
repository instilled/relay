//! `rl mcp` carries its session on in a new build put where it was started
//! from, as a release update puts one (`cp` beside, `rm` the old, `mv` the
//! copy in): the same process, no new `initialize`, the next request
//! answered. The only test in this binary: nothing else forks while the
//! copies are written.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, SystemTime};

const WAIT: Duration = Duration::from_secs(30);

fn lines(r: impl std::io::Read + Send + 'static) -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(r).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    rx
}

fn reply(out: &mpsc::Receiver<String>) -> Value {
    serde_json::from_str(&out.recv_timeout(WAIT).expect("a reply")).unwrap()
}

#[test]
fn rl_mcp_carries_its_session_on_in_a_new_build_put_where_it_was() {
    let built = env!("CARGO_BIN_EXE_rl");
    let tmp = tempfile::tempdir().unwrap();
    let bin = tmp.path().join("rl");
    std::fs::copy(built, &bin).unwrap();
    let mut child = Command::new(&bin)
        .args(["mcp", "--harness", "nobody"])
        .env("RELAY_HOME", tmp.path().join("home"))
        .env_remove("RL_SESSION")
        .env_remove("RL_SESSION_AGENT")
        .env_remove("RL_MCP_RESUME")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let pid = child.id();
    let mut stdin = child.stdin.take().unwrap();
    let out = lines(child.stdout.take().unwrap());
    let err = lines(child.stderr.take().unwrap());
    let mut send = |m: Value| {
        writeln!(stdin, "{m}").unwrap();
        stdin.flush().unwrap();
    };

    send(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-03-26", "clientInfo": { "name": "test", "version": "1" }, "capabilities": {}
    } }));
    assert_eq!(reply(&out)["result"]["protocolVersion"], "2025-03-26");
    send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));

    // A release update: a copy beside, settled (its time an hour back), the
    // old file removed, a moment with none there, the copy renamed in.
    let new = tmp.path().join(".rl.new");
    std::fs::copy(built, &new).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&new)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(3600))
        .unwrap();
    std::fs::remove_file(&bin).unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    std::fs::rename(&new, &bin).unwrap();

    // The new build says it carried on, in the same process.
    let said = format!("carried on in a new build (pid {pid})");
    let deadline = std::time::Instant::now() + WAIT;
    let mut seen = Vec::new();
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        match err.recv_timeout(left) {
            Ok(l) if l.contains(&said) => break,
            Ok(l) => seen.push(l),
            Err(_) => panic!("never carried on; stderr: {seen:?}"),
        }
    }

    // The next request, with no new initialize, is answered.
    send(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }));
    let r = reply(&out);
    assert_eq!(r["id"], 2);
    assert_eq!(r["result"]["tools"].as_array().map(Vec::len), Some(6), "{r}");
    assert!(child.try_wait().unwrap().is_none(), "still the same process");

    // stdin closed: the server ends.
    drop(stdin);
    let status = child.wait().unwrap();
    assert!(status.success(), "{status}");
}
