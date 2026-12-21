//! The markdown files a session wrote, as its hooks told (`rl hook` on a
//! tool done that wrote one) or as it asked you to read one (`rl mcp`'s
//! `show`): a held session's in its folder (`sessions/<name>/wrote.json`),
//! any other's under `wrote/<agent>/<session id>.json`. And which files you
//! have read in the reader, as they stood then (`read.json`): what says a
//! file is still to be read.

use jiff::Timestamp;
use rl_core::Home;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The most files kept for a session: the newest.
pub const MOST: usize = 50;

/// A held session's file, in its folder.
pub const HELD: &str = "wrote.json";

/// One file a session wrote, or asked you to read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wrote {
    /// The file, absolute.
    pub path: PathBuf,
    /// When it last wrote it (or asked).
    pub at: Timestamp,
    /// It asked you to read it (`show`): one to read, whatever its path.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shown: bool,
    /// What it said of it, asking.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    files: Vec<Wrote>,
}

/// Whether `p` names a markdown file.
pub fn is_markdown(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("markdown"))
}

/// `wrote/<agent>/<session_id>.json`; None where either would leave it.
pub fn path(home: &Home, agent: &str, session_id: &str) -> Option<PathBuf> {
    let safe = |s: &str| !s.is_empty() && !s.contains(['/', '\\', '\0']) && !s.starts_with('.');
    (safe(agent) && safe(session_id)).then(|| home.wrote_dir().join(agent).join(format!("{session_id}.json")))
}

/// A held session's file: in its folder.
pub fn held_path(home: &Home, name: &str) -> PathBuf {
    home.session_dir(name).join(HELD)
}

/// The files in `file`, newest first; none where there is none, or it does
/// not read.
pub fn load(file: &Path) -> Vec<Wrote> {
    let mut files = std::fs::read(file)
        .ok()
        .and_then(|b| serde_json::from_slice::<File>(&b).ok())
        .map(|f| f.files)
        .unwrap_or_default();
    files.sort_by_key(|w| std::cmp::Reverse(w.at));
    files
}

/// `w` kept in `file`: in place of what it had of the same path (a file
/// asked to be read stays so), the newest `MOST` kept.
pub fn record(file: &Path, mut w: Wrote) -> io::Result<()> {
    rl_core::atomic::locked(file, || {
        let mut files = load(file);
        if let Some(old) = files.iter().position(|f| f.path == w.path) {
            let old = files.remove(old);
            w.shown |= old.shown;
            if w.note.is_none() {
                w.note = old.note;
            }
        }
        files.insert(0, w);
        files.truncate(MOST);
        rl_core::atomic::write_json(file, &File { files })
    })?
}

/// What you have read: each file, by its path, as it stood (its last change)
/// when you last had it open.
pub type Reads = BTreeMap<PathBuf, Timestamp>;

pub fn reads(home: &Home) -> Reads {
    std::fs::read(home.read_json())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// The file at `doc`, as it stands now, read: kept in `read.json`.
pub fn mark_read(home: &Home, doc: &Path) -> io::Result<()> {
    let Some(at) = changed(doc) else { return Ok(()) };
    rl_core::atomic::locked(&home.read_json(), || {
        let mut all = reads(home);
        if all.get(doc) == Some(&at) {
            return Ok(());
        }
        all.insert(doc.to_path_buf(), at);
        // Files gone are let go of.
        all.retain(|p, _| p.exists());
        rl_core::atomic::write_json(&home.read_json(), &all)
    })?
}

/// When the file at `p` last changed.
pub fn changed(p: &Path) -> Option<Timestamp> {
    let t: SystemTime = std::fs::metadata(p).and_then(|m| m.modified()).ok()?;
    Timestamp::try_from(t).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(path: &str, secs: i64) -> Wrote {
        Wrote {
            path: path.into(),
            at: Timestamp::from_second(secs).unwrap(),
            shown: false,
            note: None,
        }
    }

    #[test]
    fn a_file_written_again_moves_to_the_top_and_a_shown_one_stays_shown() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("x/wrote.json");
        record(&f, w("/w/a.md", 10)).unwrap();
        record(
            &f,
            Wrote {
                shown: true,
                note: Some("the plan".into()),
                ..w("/w/b.md", 20)
            },
        )
        .unwrap();
        record(&f, w("/w/b.md", 30)).unwrap();
        record(&f, w("/w/a.md", 25)).unwrap();
        let got = load(&f);
        assert_eq!(
            got.iter().map(|w| w.path.to_str().unwrap()).collect::<Vec<_>>(),
            ["/w/b.md", "/w/a.md"]
        );
        assert!(got[0].shown && got[0].note.as_deref() == Some("the plan"));
        for i in 0..MOST + 5 {
            record(&f, w(&format!("/w/{i}.md"), 100 + i as i64)).unwrap();
        }
        assert_eq!(load(&f).len(), MOST);
    }

    #[test]
    fn files_recorded_at_once_are_all_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("x/wrote.json");
        std::thread::scope(|s| {
            for t in 0..4 {
                let f = &f;
                s.spawn(move || {
                    for i in 0..10 {
                        record(f, w(&format!("/w/{t}-{i}.md"), 10 + i)).unwrap();
                    }
                });
            }
        });
        assert_eq!(load(&f).len(), 40);
    }

    #[test]
    fn markdown_is_md_or_markdown_and_paths_stay_under_wrote() {
        assert!(is_markdown(Path::new("/w/PLAN.md")));
        assert!(is_markdown(Path::new("a.Markdown")));
        assert!(!is_markdown(Path::new("/w/main.rs")));
        assert!(!is_markdown(Path::new("/w/md")));
        let home = Home::at("/h");
        assert!(path(&home, "claude", "s1").is_some());
        assert!(path(&home, "claude", "../x").is_none());
        assert!(path(&home, "a/b", "s").is_none());
    }

    #[test]
    fn a_file_read_is_kept_as_it_stood() {
        let tmp = tempfile::tempdir().unwrap();
        let home = Home::at(tmp.path().join("relay"));
        let doc = tmp.path().join("plan.md");
        std::fs::write(&doc, "x").unwrap();
        assert!(reads(&home).is_empty());
        mark_read(&home, &doc).unwrap();
        assert_eq!(reads(&home).get(&doc), changed(&doc).as_ref());
    }
}
