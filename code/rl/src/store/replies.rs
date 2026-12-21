//! The last reply of each agent session that ctrl+g can open, kept by
//! `rl hook` at the end of every turn: `replies/<agent>/<pid>.md` where the
//! hook's payload carries the reply, `<pid>.path` (the transcript's path)
//! where it is read from the agent's transcript. Keyed by the agent's pid,
//! and where one process runs several sessions (`UserHooks::shared_process`,
//! codex's daemon) by the session too: `<pid>-<sha256 of its id>.md`. The
//! copies `rl edit` reads
//! (`read/<agent>-<pid>-<sum>.md`) go with their session, or a week after
//! they and their notes were last touched (`sweep_read`). All of it is
//! yours alone: folders 0700, files 0600.

use rl_core::Home;
use rl_detect::registry::{Annotate, Reply};
use serde_json::Value;
use std::io;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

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

/// Where the reply of agent process `pid` is kept; `thread`, the session
/// among the several that process runs (`UserHooks::shared_process`), none
/// where the process is the session.
fn file(home: &Home, agent: &str, pid: u32, thread: Option<&str>, ext: &str) -> PathBuf {
    match thread {
        // Hashed: the hook-supplied id is always one path component.
        Some(id) => {
            use sha2::{Digest, Sha256};
            let id = Sha256::digest(id.as_bytes());
            dir(home, agent).join(format!("{pid}-{id:x}.{ext}"))
        }
        None => dir(home, agent).join(format!("{pid}.{ext}")),
    }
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

/// Keeps what a turn's end says of the reply for agent process `pid` (and
/// its session `thread`, where it runs several: `file`). False
/// where the payload has none (an empty or missing field): nothing is written.
pub fn record(
    home: &Home,
    agent: &str,
    pid: u32,
    thread: Option<&str>,
    a: &Annotate,
    payload: &Value,
) -> io::Result<bool> {
    let (field, ext) = match &a.reply {
        Reply::Field(f) => (f, "md"),
        Reply::Transcript { path_field, .. } => (path_field, "path"),
    };
    let Some(text) = rl_detect::sessions::at_path(payload, field).filter(|t| !t.is_empty()) else {
        return Ok(false);
    };
    private_dir(&dir(home, agent))?;
    rl_core::atomic::write_private(&file(home, agent, pid, thread, ext), text.as_bytes())?;
    Ok(true)
}

/// Lets go of what is kept for `pid`.
pub fn forget(home: &Home, agent: &str, pid: u32, thread: Option<&str>) {
    for ext in ["md", "path"] {
        let _ = std::fs::remove_file(file(home, agent, pid, thread, ext));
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
            .and_then(|s| s.split('-').next()?.parse::<u32>().ok());
        if let Some(pid) = pid
            && !alive(pid)
        {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Removes the read copies (`read/<agent>-<pid>-<sum>.md`) whose session
/// is gone (`alive` says no of its pid), or that, with the notes on them,
/// were last touched over `READ_KEPT` before `now`; their notes go with
/// them.
pub fn sweep_read(home: &Home, alive: impl Fn(u32) -> bool, now: SystemTime) {
    let Ok(entries) = std::fs::read_dir(read_dir(home)) else {
        return;
    };
    let stale = |p: &Path| {
        std::fs::metadata(p)
            .and_then(|m| m.modified())
            .is_ok_and(|at| now.duration_since(at).is_ok_and(|d| d > READ_KEPT))
    };
    for e in entries.flatten() {
        let path = e.path();
        if path.extension().is_none_or(|x| x != "md") {
            continue;
        }
        let pid = path
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| s.rsplit('-').nth(1))
            .and_then(|p| p.parse::<u32>().ok());
        let notes = crate::store::notes::file_of(home, &path);
        let gone = pid.is_some_and(|p| !alive(p));
        let old = stale(&path) && (!notes.exists() || stale(&notes));
        if gone || old {
            let _ = crate::store::notes::save(home, &path, &[]);
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// Everything under `replies/` gone, and the notes on the read copies with
/// it (`rl setup --remove`).
pub fn remove_all(home: &Home) -> io::Result<()> {
    sweep_read(home, |_| false, SystemTime::now());
    match std::fs::remove_dir_all(root(home)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The last reply of agent process `pid`, kept no earlier than `since`
/// (when that process started, where it is known): one kept before is a
/// process's that had the same pid, and is none.
pub fn reply(
    home: &Home,
    agent: &str,
    pid: u32,
    thread: Option<&str>,
    a: &Annotate,
    since: Option<SystemTime>,
) -> Result<String, Unread> {
    let drift = |s: &str| Unread::Drift(s.to_string());
    let kept = file(
        home,
        agent,
        pid,
        thread,
        match a.reply {
            Reply::Field(_) => "md",
            Reply::Transcript { .. } => "path",
        },
    );
    let at = std::fs::metadata(&kept).and_then(|m| m.modified());
    if let (Some(since), Ok(at)) = (since, at)
        && at < since
    {
        return Err(Unread::None);
    }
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

    /// Records a transcript with these lines for pid 7 and reads it.
    fn read(lines: &[&str]) -> Result<String, Unread> {
        let (t, h) = home();
        let p = t.path().join("t.jsonl");
        std::fs::write(&p, lines.join("\n")).unwrap();
        let a = transcript();
        assert!(record(&h, "agy", 7, None, &a, &json!({"transcriptPath": p})).unwrap());
        reply(&h, "agy", 7, None, &a, None)
    }

    #[test]
    fn record_field_writes_md() {
        let (_t, h) = home();
        let a = field();
        assert!(record(&h, "claude", 3, None, &a, &json!({"last_assistant_message": "hi"})).unwrap());
        assert_eq!(reply(&h, "claude", 3, None, &a, None), Ok("hi".into()));
        assert!(dir(&h, "claude").join("3.md").is_file());
    }

    #[test]
    fn record_empty_writes_nothing() {
        let (_t, h) = home();
        let a = field();
        assert!(!record(&h, "claude", 3, None, &a, &json!({"last_assistant_message": ""})).unwrap());
        assert!(!record(&h, "claude", 3, None, &a, &json!({})).unwrap());
        assert_eq!(reply(&h, "claude", 3, None, &a, None), Err(Unread::None));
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
        record(&h, "agy", 7, None, &a, &json!({"transcriptPath": "/nope/t.jsonl"})).unwrap();
        assert!(matches!(reply(&h, "agy", 7, None, &a, None), Err(Unread::Drift(_))));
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
        record(&h, "agy", 7, None, &a, &json!({"transcriptPath": at})).unwrap();
        let Err(Unread::Drift(why)) = reply(&h, "agy", 7, None, &a, None) else {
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
            assert_eq!(reply(&h, "agy", 7, None, &a, None), Err(Unread::Drift(want.into())));
        }
        let f = field();
        std::fs::create_dir_all(dir(&h, "claude")).unwrap();
        std::fs::write(file(&h, "claude", 3, None, "md"), "").unwrap();
        assert_eq!(
            reply(&h, "claude", 3, None, &f, None),
            Err(Unread::Drift("the kept reply is empty".into()))
        );
    }

    /// A reply kept before the agent process started is another
    /// process's, one that had its pid: none.
    #[test]
    fn reply_older_than_the_process_is_none() {
        let (_t, h) = home();
        let a = field();
        record(&h, "claude", 3, None, &a, &json!({"last_assistant_message": "old"})).unwrap();
        let later = SystemTime::now() + Duration::from_secs(60);
        assert_eq!(reply(&h, "claude", 3, None, &a, Some(later)), Err(Unread::None));
        let earlier = SystemTime::now() - Duration::from_secs(60);
        assert_eq!(reply(&h, "claude", 3, None, &a, Some(earlier)), Ok("old".into()));
        assert_eq!(
            reply(&h, "claude", 3, None, &a, None),
            Ok("old".into()),
            "start unknown: kept"
        );
    }

    #[test]
    fn replies_are_yours_alone() {
        let (_t, h) = home();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        record(&h, "claude", 3, None, &field(), &json!({"last_assistant_message": "x"})).unwrap();
        assert_eq!(mode(&root(&h)), 0o700);
        assert_eq!(mode(&dir(&h, "claude")), 0o700);
        assert_eq!(mode(&file(&h, "claude", 3, None, "md")), 0o600);
        let copy = crate::annotate::reply_copy(&h, "claude", 3, None, "x").unwrap();
        assert_eq!(mode(&read_dir(&h)), 0o700);
        assert_eq!(mode(&copy), 0o600);
    }

    fn age(p: &Path, by: Duration) {
        let f = std::fs::File::options().append(true).open(p).unwrap();
        f.set_modified(SystemTime::now() - by).unwrap();
    }

    #[test]
    fn read_copies_go_with_their_session_or_after_a_week() {
        let (_t, h) = home();
        let week = READ_KEPT + Duration::from_secs(60);
        let copy = |pid, text| crate::annotate::reply_copy(&h, "claude", pid, None, text).unwrap();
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
        // Alive and fresh: kept.
        let fresh = copy(10, "fresh");
        // Alive, a week old, no notes: gone.
        let old = copy(10, "old");
        age(&old, week);
        // Alive, a week old, notes touched now: kept, with them.
        let noted = copy(10, "noted");
        let noted_notes = note(&noted);
        age(&noted, week);
        // Alive, it and its notes a week old: both gone.
        let stale = copy(10, "stale");
        let stale_notes = note(&stale);
        age(&stale, week);
        age(&stale_notes, week);
        // Its session gone, fresh, with notes: both gone.
        let dead = copy(20, "dead");
        let dead_notes = note(&dead);
        sweep_read(&h, |p| p == 10, SystemTime::now());
        assert!(fresh.is_file() && noted.is_file() && noted_notes.is_file());
        for gone in [&old, &stale, &stale_notes, &dead, &dead_notes] {
            assert!(!gone.exists(), "{}", gone.display());
        }
        // Read again, it is touched: kept another week.
        age(&noted, week);
        age(&noted_notes, week);
        assert_eq!(copy(10, "noted"), noted);
        sweep_read(&h, |_| true, SystemTime::now());
        assert!(noted.is_file());
        // `rl setup --remove`: all of it, notes too.
        remove_all(&h).unwrap();
        assert!(!root(&h).exists() && !noted_notes.exists());
    }

    #[test]
    fn sweep_removes_dead_pids() {
        let (_t, h) = home();
        let a = field();
        for pid in [1, 2] {
            record(&h, "claude", pid, None, &a, &json!({"last_assistant_message": "x"})).unwrap();
        }
        sweep(&h, "claude", |p| p == 2);
        assert_eq!(reply(&h, "claude", 1, None, &a, None), Err(Unread::None));
        assert_eq!(reply(&h, "claude", 2, None, &a, None), Ok("x".into()));
    }

    #[test]
    fn forget_removes_both_files() {
        let (_t, h) = home();
        std::fs::create_dir_all(dir(&h, "agy")).unwrap();
        for ext in ["md", "path"] {
            std::fs::write(file(&h, "agy", 5, None, ext), "x").unwrap();
        }
        forget(&h, "agy", 5, None);
        assert_eq!(std::fs::read_dir(dir(&h, "agy")).unwrap().count(), 0);
    }

    #[test]
    fn one_process_keeps_a_reply_per_session_it_runs() {
        let (_t, h) = home();
        let a = field();
        let said = |t: &str| json!({ "last_assistant_message": t });
        record(&h, "codex", 9, Some("one"), &a, &said("first")).unwrap();
        record(&h, "codex", 9, Some("two/.."), &a, &said("second")).unwrap();
        assert_eq!(reply(&h, "codex", 9, Some("one"), &a, None), Ok("first".into()));
        assert_eq!(reply(&h, "codex", 9, Some("two/.."), &a, None), Ok("second".into()));
        assert_eq!(reply(&h, "codex", 9, None, &a, None), Err(Unread::None));
        forget(&h, "codex", 9, Some("one"));
        assert_eq!(reply(&h, "codex", 9, Some("one"), &a, None), Err(Unread::None));
        assert_eq!(std::fs::read_dir(dir(&h, "codex")).unwrap().count(), 1);
    }
}
