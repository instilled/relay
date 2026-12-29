//! The last reply of each agent session that ctrl+g can open, kept by
//! `rl hook` at the end of every turn: `replies/<agent>/<session>.md` where
//! the hook's payload carries the reply, `<session>.path` (the transcript's
//! path) where it is read from the agent's transcript; `<session>` is the
//! sha256 of the session's id. By the session, never its process: a harness
//! may end an idle session's process and carry the session on in another
//! (Claude's background does after an hour idle), and its reply is still its
//! last. Kept `KEPT` past the turn that wrote it (`sweep`). The copies `rl
//! edit` reads (`read/<agent>-<sum>.md`) go a week after they and their
//! notes were last touched (`sweep_read`). All of it is yours alone: folders
//! 0700, files 0600.

use rl_core::Home;
use rl_detect::registry::{Annotate, Reply};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// How long a session's last reply is kept: as long as Claude keeps a
/// conversation to carry on, by default.
pub const KEPT: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// How long a read copy, and the notes on it, are kept untouched.
pub const READ_KEPT: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// Why a reply could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unread {
    /// Nothing is kept for the session.
    None,
    /// Something is kept, and is not what the profile says: what was off,
    /// in words that name no path.
    Drift(String),
}

/// `replies/`.
pub fn root(home: &Home) -> PathBuf {
    home.path().join("replies")
}

/// `replies/<agent>`.
pub fn dir(home: &Home, agent: &str) -> PathBuf {
    root(home).join(agent)
}

/// `replies/read`: the copies `rl edit` opens.
pub fn read_dir(home: &Home) -> PathBuf {
    root(home).join("read")
}

/// Where the last reply of `agent`'s session `id` is kept.
fn file(home: &Home, agent: &str, id: &str, ext: &str) -> PathBuf {
    // Hashed: the hook-supplied id is always one path component.
    let id = Sha256::digest(id.as_bytes());
    dir(home, agent).join(format!("{id:x}.{ext}"))
}

/// `dir` and the folders up to `replies/`, made where they are not, 0700.
pub(crate) fn private_dir(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut d = Some(dir);
    while let Some(at) = d {
        std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o700))?;
        if at.file_name().is_some_and(|n| n == "replies") {
            break;
        }
        d = at.parent();
    }
    Ok(())
}

/// Keeps what a turn's end says of the reply for `agent`'s session `id`.
/// False where the payload has none (an empty or missing field): nothing is
/// written.
pub fn record(home: &Home, agent: &str, id: &str, a: &Annotate, payload: &Value) -> io::Result<bool> {
    let (field, ext) = match &a.reply {
        Reply::Field(f) => (f, "md"),
        Reply::Transcript { path_field, .. } => (path_field, "path"),
    };
    let Some(text) = rl_detect::sessions::at_path(payload, field).filter(|t| !t.is_empty()) else {
        return Ok(false);
    };
    private_dir(&dir(home, agent))?;
    rl_core::atomic::write_private(&file(home, agent, id, ext), text.as_bytes())?;
    Ok(true)
}

/// Whether `path` was last written over `kept` before `now`.
fn older(path: &Path, kept: Duration, now: SystemTime) -> bool {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .is_ok_and(|at| now.duration_since(at).is_ok_and(|d| d > kept))
}

/// Removes `agent`'s replies kept over `KEPT` before `now`.
pub fn sweep(home: &Home, agent: &str, now: SystemTime) {
    let Ok(entries) = std::fs::read_dir(dir(home, agent)) else {
        return;
    };
    for path in entries.flatten().map(|e| e.path()) {
        if older(&path, KEPT, now) {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Removes the read copies (`read/<agent>-<sum>.md`) that, with the notes on
/// them, were last touched over `READ_KEPT` before `now`; their notes go
/// with them.
pub fn sweep_read(home: &Home, now: SystemTime) {
    drop_read(home, |path, notes| {
        older(path, READ_KEPT, now) && (!notes.exists() || older(notes, READ_KEPT, now))
    });
}

/// Removes the read copies `gone` says so of (the copy, its notes' file),
/// and their notes.
fn drop_read(home: &Home, gone: impl Fn(&Path, &Path) -> bool) {
    let Ok(entries) = std::fs::read_dir(read_dir(home)) else {
        return;
    };
    for path in entries.flatten().map(|e| e.path()) {
        if path.extension().is_some_and(|x| x == "md") && gone(&path, &crate::store::notes::file_of(home, &path)) {
            let _ = crate::store::notes::save(home, &path, &[]);
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// Everything under `replies/` gone, and the notes on the read copies with
/// it (`rl setup --remove`).
pub fn remove_all(home: &Home) -> io::Result<()> {
    drop_read(home, |_, _| true);
    match std::fs::remove_dir_all(root(home)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The last reply of `agent`'s session `id`.
pub fn reply(home: &Home, agent: &str, id: &str, a: &Annotate) -> Result<String, Unread> {
    let drift = |s: &str| Unread::Drift(s.to_string());
    let ext = match a.reply {
        Reply::Field(_) => "md",
        Reply::Transcript { .. } => "path",
    };
    let kept = file(home, agent, id, ext);
    let held = match std::fs::read_to_string(&kept) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(Unread::None),
        Err(_) => return Err(drift("the kept reply does not read")),
    };
    match &a.reply {
        Reply::Field(_) if held.is_empty() => Err(drift("the kept reply is empty")),
        Reply::Field(_) => Ok(held),
        Reply::Transcript {
            source, kind, field, ..
        } => {
            let text = std::fs::read_to_string(held.trim()).map_err(|_| drift("its transcript does not read"))?;
            let is = |v: &Value, k: &str, want: &str| v.get(k).and_then(Value::as_str) == Some(want);
            let line = text
                .lines()
                .rev()
                .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                .find(|v| is(v, "source", source) && is(v, "type", kind))
                .ok_or_else(|| Unread::Drift(format!("no {source}/{kind} line in its transcript")))?;
            line.get(field.as_str())
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
                .map(str::to_string)
                .ok_or_else(|| Unread::Drift(format!("its `{field}` is not text in its transcript")))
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

    /// Records a transcript with these lines for session 7 and reads it.
    fn read(lines: &[&str]) -> Result<String, Unread> {
        let (t, h) = home();
        let p = t.path().join("t.jsonl");
        std::fs::write(&p, lines.join("\n")).unwrap();
        let a = transcript();
        assert!(record(&h, "agy", "7", &a, &json!({"transcriptPath": p})).unwrap());
        reply(&h, "agy", "7", &a)
    }

    #[test]
    fn record_field_writes_md() {
        let (_t, h) = home();
        let a = field();
        assert!(record(&h, "claude", "3", &a, &json!({"last_assistant_message": "hi"})).unwrap());
        assert_eq!(reply(&h, "claude", "3", &a), Ok("hi".into()));
        assert!(dir(&h, "claude").is_dir());
    }

    #[test]
    fn record_empty_writes_nothing() {
        let (_t, h) = home();
        let a = field();
        assert!(!record(&h, "claude", "3", &a, &json!({"last_assistant_message": ""})).unwrap());
        assert!(!record(&h, "claude", "3", &a, &json!({})).unwrap());
        assert_eq!(reply(&h, "claude", "3", &a), Err(Unread::None));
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
        record(&h, "agy", "7", &a, &json!({"transcriptPath": "/nope/t.jsonl"})).unwrap();
        assert!(matches!(reply(&h, "agy", "7", &a), Err(Unread::Drift(_))));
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

    /// What drift says of a reply never names a path: no entry per
    /// transcript, nothing of yours in `rl report`.
    #[test]
    fn drift_names_no_path() {
        let (t, h) = home();
        let a = transcript();
        let at = t.path().join("secret-project").join("t.jsonl");
        record(&h, "agy", "7", &a, &json!({"transcriptPath": at})).unwrap();
        let Err(Unread::Drift(why)) = reply(&h, "agy", "7", &a) else {
            panic!("drift");
        };
        assert_eq!(why, "its transcript does not read");
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        for (lines, want) in [
            (
                r#"{"source":"USER","type":"X"}"#,
                "no MODEL/PLANNER_RESPONSE line in its transcript",
            ),
            (
                r#"{"source":"MODEL","type":"PLANNER_RESPONSE","content":5}"#,
                "its `content` is not text in its transcript",
            ),
        ] {
            std::fs::write(&at, lines).unwrap();
            assert_eq!(reply(&h, "agy", "7", &a), Err(Unread::Drift(want.into())));
        }
        let f = field();
        std::fs::create_dir_all(dir(&h, "claude")).unwrap();
        std::fs::write(file(&h, "claude", "3", "md"), "").unwrap();
        assert_eq!(
            reply(&h, "claude", "3", &f),
            Err(Unread::Drift("the kept reply is empty".into()))
        );
    }

    #[test]
    fn replies_are_yours_alone() {
        let (_t, h) = home();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        record(&h, "claude", "3", &field(), &json!({"last_assistant_message": "x"})).unwrap();
        assert_eq!(mode(&root(&h)), 0o700);
        assert_eq!(mode(&dir(&h, "claude")), 0o700);
        assert_eq!(mode(&file(&h, "claude", "3", "md")), 0o600);
        let copy = crate::annotate::reply_copy(&h, "claude", "3", "x").unwrap();
        assert_eq!(mode(&read_dir(&h)), 0o700);
        assert_eq!(mode(&copy), 0o600);
    }

    fn age(p: &Path, by: Duration) {
        let f = std::fs::File::options().append(true).open(p).unwrap();
        f.set_modified(SystemTime::now() - by).unwrap();
    }

    #[test]
    fn read_copies_go_after_a_week() {
        let (_t, h) = home();
        let week = READ_KEPT + Duration::from_secs(60);
        let copy = |text| crate::annotate::reply_copy(&h, "claude", "s", text).unwrap();
        let note = |p: &Path| {
            let q = crate::md::anchor::Quote {
                quote: "x".into(),
                phrase: false,
                before: String::new(),
                after: String::new(),
                lines: (1, 1),
            };
            crate::store::notes::save(&h, p, &[crate::store::notes::Note::draft("n".into(), q, "y".into())]).unwrap();
            crate::store::notes::file_of(&h, p)
        };
        // Fresh: kept.
        let fresh = copy("fresh");
        // A week old, no notes: gone.
        let old = copy("old");
        age(&old, week);
        // A week old, notes touched now: kept, with them.
        let noted = copy("noted");
        let noted_notes = note(&noted);
        age(&noted, week);
        // It and its notes a week old: both gone.
        let stale = copy("stale");
        let stale_notes = note(&stale);
        age(&stale, week);
        age(&stale_notes, week);
        sweep_read(&h, SystemTime::now());
        assert!(fresh.is_file() && noted.is_file() && noted_notes.is_file());
        for gone in [&old, &stale, &stale_notes] {
            assert!(!gone.exists(), "{}", gone.display());
        }
        // Read again, it is touched: kept another week.
        age(&noted, week);
        age(&noted_notes, week);
        assert_eq!(copy("noted"), noted);
        sweep_read(&h, SystemTime::now());
        assert!(noted.is_file());
        // `rl setup --remove`: all of it, notes too.
        remove_all(&h).unwrap();
        assert!(!root(&h).exists() && !noted_notes.exists());
    }

    #[test]
    fn sweep_removes_only_old_replies() {
        let (_t, h) = home();
        let a = field();
        for id in ["old", "new"] {
            record(&h, "claude", id, &a, &json!({"last_assistant_message": "x"})).unwrap();
        }
        age(&file(&h, "claude", "old", "md"), KEPT + Duration::from_secs(60));
        age(&file(&h, "claude", "new", "md"), KEPT - Duration::from_secs(60));
        sweep(&h, "claude", SystemTime::now());
        assert_eq!(reply(&h, "claude", "old", &a), Err(Unread::None));
        assert_eq!(reply(&h, "claude", "new", &a), Ok("x".into()));
    }

    #[test]
    fn each_session_keeps_its_own_reply() {
        let (_t, h) = home();
        let a = field();
        let said = |t: &str| json!({ "last_assistant_message": t });
        record(&h, "codex", "one", &a, &said("first")).unwrap();
        record(&h, "codex", "two/..", &a, &said("second")).unwrap();
        assert_eq!(reply(&h, "codex", "one", &a), Ok("first".into()));
        assert_eq!(reply(&h, "codex", "two/..", &a), Ok("second".into()));
        assert_eq!(reply(&h, "codex", "three", &a), Err(Unread::None));
    }
}
