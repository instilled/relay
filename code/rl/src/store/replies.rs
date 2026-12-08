//! The last reply of each agent session that ctrl+g can open, kept by
//! `rl hook` at the end of every turn: `replies/<agent>/<pid>.md` where the
//! hook's payload carries the reply, `<pid>.path` (the transcript's path)
//! where it is read from the agent's transcript. Keyed by the agent's pid,
//! which `rl edit` finds among its ancestors.

use rl_core::Home;
use rl_detect::drift::write_atomic;
use rl_detect::registry::{Annotate, Reply};
use serde_json::Value;
use std::io;
use std::path::PathBuf;

/// Why a reply could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unread {
    /// Nothing is kept for the session.
    None,
    /// Something is kept, and is not what the profile says: what was off.
    Drift(String),
}

/// `replies/<agent>`.
pub fn dir(home: &Home, agent: &str) -> PathBuf {
    home.path().join("replies").join(agent)
}

fn file(home: &Home, agent: &str, pid: u32, ext: &str) -> PathBuf {
    dir(home, agent).join(format!("{pid}.{ext}"))
}

/// Keeps what a turn's end says of the reply for agent process `pid`. False
/// where the payload has none (an empty or missing field): nothing is written.
pub fn record(home: &Home, agent: &str, pid: u32, a: &Annotate, payload: &Value) -> io::Result<bool> {
    let (field, ext) = match &a.reply {
        Reply::Field(f) => (f, "md"),
        Reply::Transcript { path_field, .. } => (path_field, "path"),
    };
    let Some(text) = rl_detect::sessions::at_path(payload, field).filter(|t| !t.is_empty()) else {
        return Ok(false);
    };
    std::fs::create_dir_all(dir(home, agent))?;
    write_atomic(&file(home, agent, pid, ext), text.as_bytes())?;
    Ok(true)
}

/// Lets go of what is kept for `pid`.
pub fn forget(home: &Home, agent: &str, pid: u32) {
    for ext in ["md", "path"] {
        let _ = std::fs::remove_file(file(home, agent, pid, ext));
    }
}

/// Removes what is kept for pids that are gone.
pub fn sweep(home: &Home, agent: &str, alive: impl Fn(u32) -> bool) {
    let Ok(entries) = std::fs::read_dir(dir(home, agent)) else {
        return;
    };
    for e in entries.flatten() {
        let path = e.path();
        let pid = path
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| s.parse::<u32>().ok());
        if let Some(pid) = pid
            && !alive(pid)
        {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// The last reply of agent process `pid`.
pub fn reply(home: &Home, agent: &str, pid: u32, a: &Annotate) -> Result<String, Unread> {
    let drift = Unread::Drift;
    match &a.reply {
        Reply::Field(_) => {
            let path = file(home, agent, pid, "md");
            match std::fs::read_to_string(&path) {
                Ok(t) if !t.is_empty() => Ok(t),
                Ok(_) => Err(drift(format!("{} is empty", path.display()))),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Err(Unread::None),
                Err(e) => Err(drift(format!("{}: {e}", path.display()))),
            }
        }
        Reply::Transcript {
            source, kind, field, ..
        } => {
            let kept = file(home, agent, pid, "path");
            let transcript = match std::fs::read_to_string(&kept) {
                Ok(t) => PathBuf::from(t.trim()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(Unread::None),
                Err(e) => return Err(drift(format!("{}: {e}", kept.display()))),
            };
            let text = std::fs::read_to_string(&transcript)
                .map_err(|e| drift(format!("transcript {}: {e}", transcript.display())))?;
            let is = |v: &Value, k: &str, want: &str| v.get(k).and_then(Value::as_str) == Some(want);
            let line = text
                .lines()
                .rev()
                .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                .find(|v| is(v, "source", source) && is(v, "type", kind))
                .ok_or_else(|| drift(format!("no {source}/{kind} line in {}", transcript.display())))?;
            line.get(field.as_str())
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
                .map(str::to_string)
                .ok_or_else(|| drift(format!("its `{field}` is not text in {}", transcript.display())))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn field() -> Annotate {
        Annotate {
            editor: "VISUAL".into(),
            prompt: vec![],
            reply: Reply::Field("last_assistant_message".into()),
            via: rl_detect::registry::Via::UserSettings,
        }
    }

    fn transcript() -> Annotate {
        Annotate {
            reply: Reply::Transcript {
                path_field: "transcriptPath".into(),
                source: "MODEL".into(),
                kind: "PLANNER_RESPONSE".into(),
                field: "content".into(),
            },
            ..field()
        }
    }

    fn home() -> (tempfile::TempDir, Home) {
        let t = tempfile::tempdir().unwrap();
        let h = Home::at(t.path());
        (t, h)
    }

    /// Records a transcript with these lines for pid 7 and reads it.
    fn read(lines: &[&str]) -> Result<String, Unread> {
        let (t, h) = home();
        let p = t.path().join("t.jsonl");
        std::fs::write(&p, lines.join("\n")).unwrap();
        let a = transcript();
        assert!(record(&h, "agy", 7, &a, &json!({"transcriptPath": p})).unwrap());
        reply(&h, "agy", 7, &a)
    }

    #[test]
    fn record_field_writes_md() {
        let (_t, h) = home();
        let a = field();
        assert!(record(&h, "claude", 3, &a, &json!({"last_assistant_message": "hi"})).unwrap());
        assert_eq!(reply(&h, "claude", 3, &a), Ok("hi".into()));
        assert!(dir(&h, "claude").join("3.md").is_file());
    }

    #[test]
    fn record_empty_writes_nothing() {
        let (_t, h) = home();
        let a = field();
        assert!(!record(&h, "claude", 3, &a, &json!({"last_assistant_message": ""})).unwrap());
        assert!(!record(&h, "claude", 3, &a, &json!({})).unwrap());
        assert_eq!(reply(&h, "claude", 3, &a), Err(Unread::None));
        assert!(!dir(&h, "claude").exists());
    }

    #[test]
    fn transcript_last_model_response() {
        let got = read(&[
            r#"{"source":"MODEL","type":"PLANNER_RESPONSE","content":"first"}"#,
            r#"{"source":"MODEL","type":"PLANNER_RESPONSE","content":"second"}"#,
            r#"{"source":"USER","type":"USER_INPUT","content":"thanks"}"#,
        ]);
        assert_eq!(got, Ok("second".into()));
    }

    #[test]
    fn transcript_drift_cases() {
        let (_t, h) = home();
        let a = transcript();
        // The transcript is not there.
        record(&h, "agy", 7, &a, &json!({"transcriptPath": "/nope/t.jsonl"})).unwrap();
        assert!(matches!(reply(&h, "agy", 7, &a), Err(Unread::Drift(_))));
        // A garbage line at the end is skipped.
        let good = r#"{"source":"MODEL","type":"PLANNER_RESPONSE","content":"ok"}"#;
        assert_eq!(read(&[good, "not json"]), Ok("ok".into()));
        // No line matches.
        let user = r#"{"source":"USER","type":"USER_INPUT","content":"x"}"#;
        assert!(matches!(read(&[user]), Err(Unread::Drift(_))));
        // The reply is not text.
        let five = r#"{"source":"MODEL","type":"PLANNER_RESPONSE","content":5}"#;
        assert!(matches!(read(&[five]), Err(Unread::Drift(_))));
    }

    #[test]
    fn sweep_removes_dead_pids() {
        let (_t, h) = home();
        let a = field();
        for pid in [1, 2] {
            record(&h, "claude", pid, &a, &json!({"last_assistant_message": "x"})).unwrap();
        }
        sweep(&h, "claude", |p| p == 2);
        assert_eq!(reply(&h, "claude", 1, &a), Err(Unread::None));
        assert_eq!(reply(&h, "claude", 2, &a), Ok("x".into()));
    }

    #[test]
    fn forget_removes_both_files() {
        let (_t, h) = home();
        std::fs::create_dir_all(dir(&h, "agy")).unwrap();
        for ext in ["md", "path"] {
            std::fs::write(file(&h, "agy", 5, ext), "x").unwrap();
        }
        forget(&h, "agy", 5);
        assert_eq!(std::fs::read_dir(dir(&h, "agy")).unwrap().count(), 0);
    }
}
