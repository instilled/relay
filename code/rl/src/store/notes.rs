//! Your notes on a document opened in the reader: by its project and its
//! path inside the checkout (`file_of`), kept outside the document so it
//! is never touched. A note is a draft until it is sent to a session as
//! mail, and resolved once an agent says it is done with it (`rl mcp`'s
//! `resolve`), with what it replied.

use crate::md::anchor::Quote;
use jiff::Timestamp;
use rl_core::Home;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Draft,
    Sent,
    Resolved,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Note {
    pub id: String,
    pub state: State,
    /// The text it is on: whole blocks' source, or a phrase as drawn.
    pub quote: String,
    /// Whether `quote` is a phrase.
    pub phrase: bool,
    pub before: String,
    pub after: String,
    /// The source lines it was on, first and last (1-based).
    pub lines: (usize, usize),
    pub text: String,
    pub created: Timestamp,
    /// The session it was sent to, by name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_to: Option<String>,
    /// When it was sent: a file changed since wants reading again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<String>,
    /// Who replied: the harness of the session that resolved it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
}

impl Note {
    /// A draft saying `text` on what `q` keeps.
    pub fn draft(id: String, q: Quote, text: String) -> Note {
        Note {
            id,
            state: State::Draft,
            quote: q.quote,
            phrase: q.phrase,
            before: q.before,
            after: q.after,
            lines: q.lines,
            text,
            created: Timestamp::now(),
            sent_to: None,
            sent_at: None,
            reply: None,
            by: None,
        }
    }

    pub fn quote(&self) -> Quote {
        Quote {
            quote: self.quote.clone(),
            phrase: self.phrase,
            before: self.before.clone(),
            after: self.after.clone(),
            lines: self.lines,
        }
    }

    /// Its lines in words: `line 20`, `lines 12–14`.
    pub fn lines_words(&self) -> String {
        match self.lines {
            (a, b) if a == b => format!("line {a}"),
            (a, b) => format!("lines {a}–{b}"),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    path: PathBuf,
    notes: Vec<Note>,
}

/// Where the notes on `doc` (its canonical path) are kept. In a git project
/// they go by the project and the path inside its checkout —
/// `notes/<project>-<hash>/docs/plan.md.json` — so every worktree of one
/// repo shares a file's notes (a worktree's project is its main checkout).
/// Anywhere else, by the whole path.
pub fn file_of(home: &Home, doc: &Path) -> PathBuf {
    let dir = doc.parent().unwrap_or(doc);
    let inside = crate::git::toplevel(dir).and_then(|top| {
        let rel = doc.strip_prefix(&top).ok()?.to_path_buf();
        Some((crate::git::project(dir).unwrap_or(top), rel))
    });
    match inside {
        Some((project, rel)) if !rel.as_os_str().is_empty() => {
            let name = project
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let mut leaf = rel.into_os_string();
            leaf.push(".json");
            home.notes_dir()
                .join(format!("{name}-{}", &hex(&project)[..8]))
                .join(leaf)
        }
        _ => home.notes_dir().join(format!("{}.json", hex(doc))),
    }
}

fn hex(p: &Path) -> String {
    Sha256::digest(p.as_os_str().as_encoded_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Every `.json` under `dir`, at any depth.
fn json_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            json_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "json") {
            out.push(p);
        }
    }
}

/// The notes on `doc`; none where there are none yet.
pub fn load(home: &Home, doc: &Path) -> io::Result<Vec<Note>> {
    read(&file_of(home, doc)).map(|f| f.map(|f| f.notes).unwrap_or_default())
}

fn read(path: &Path) -> io::Result<Option<File>> {
    match std::fs::read(path) {
        Ok(b) => serde_json::from_slice(&b).map(Some).map_err(io::Error::other),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Keeps `notes` as the notes on `doc`: none, and its file goes.
pub fn save(home: &Home, doc: &Path, notes: &[Note]) -> io::Result<()> {
    let path = file_of(home, doc);
    if notes.is_empty() {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    rl_core::atomic::write_json(
        &path,
        &File {
            path: doc.to_path_buf(),
            notes: notes.to_vec(),
        },
    )
}

/// The notes on `doc` read, changed by `f`, and kept: under one lock for
/// all notes (`notes.lock`, beside their folder), so two changes at once
/// both stay.
pub fn change<T>(home: &Home, doc: &Path, f: impl FnOnce(&mut Vec<Note>) -> T) -> io::Result<T> {
    rl_core::atomic::locked(&home.notes_dir(), || {
        let mut notes = load(home, doc)?;
        let out = f(&mut notes);
        save(home, doc, &notes)?;
        Ok(out)
    })?
}

/// Every document with notes, and its notes; a file that does not read is
/// passed over.
pub fn all(home: &Home) -> Vec<(PathBuf, Vec<Note>)> {
    let mut files = Vec::new();
    json_files(&home.notes_dir(), &mut files);
    let mut out: Vec<(PathBuf, Vec<Note>)> = files
        .iter()
        .filter_map(|p| read(p).ok().flatten())
        .map(|f| (f.path, f.notes))
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// An id no note has yet: `n` and four hex digits.
pub fn new_id(home: &Home) -> String {
    let taken: Vec<String> = all(home).into_iter().flat_map(|(_, n)| n).map(|n| n.id).collect();
    let seed = Timestamp::now().as_nanosecond() as u64 ^ u64::from(std::process::id());
    let mut x = seed;
    loop {
        // splitmix64: spread the seed over the digits.
        x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = x;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        let id = format!("n{:04x}", z & 0xffff);
        if !taken.contains(&id) {
            return id;
        }
    }
}

/// Marks note `id` resolved, with `reply` from `by`; the document it is on.
pub fn resolve(home: &Home, id: &str, reply: Option<&str>, by: &str) -> Result<PathBuf, String> {
    let Some((doc, _)) = all(home).into_iter().find(|(_, n)| n.iter().any(|n| n.id == id)) else {
        return Err(format!("no note has the id `{id}`; notes(path) lists a file's"));
    };
    change(home, &doc, |notes| {
        if let Some(n) = notes.iter_mut().find(|n| n.id == id) {
            n.state = State::Resolved;
            n.reply = reply.filter(|r| !r.trim().is_empty()).map(str::to_string);
            n.by = Some(by.to_string());
        }
    })
    .map_err(|e| format!("could not keep it: {e}"))?;
    Ok(doc)
}

/// How a quote stands in a mail or a list: its lines, each after `> `, the
/// long ones cut.
fn quoted(q: &str, indent: &str) -> String {
    const MOST_LINES: usize = 6;
    const MOST_CHARS: usize = 200;
    let mut out: Vec<String> = q
        .lines()
        .take(MOST_LINES)
        .map(|l| {
            let l = l.trim_end();
            if l.chars().count() > MOST_CHARS {
                format!("{indent}> {}…", l.chars().take(MOST_CHARS).collect::<String>())
            } else {
                format!("{indent}> {l}")
            }
        })
        .collect();
    if q.lines().count() > MOST_LINES {
        out.push(format!("{indent}> …"));
    }
    out.join("\n")
}

fn indented(text: &str, indent: &str) -> String {
    text.lines()
        .map(|l| format!("{indent}{l}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The mail `notes` on the document at `shown` go as: each note's lines, what
/// it is on and what it says, then how to say it is done — whole, so an
/// agent without Relay's tools can act on it.
pub fn mail_text(shown: &str, notes: &[Note]) -> String {
    let head = format!("Notes on {shown} ({}), from the reader in Relay:\n", notes.len());
    mail_with(head, "Change the file as you see fit.", notes)
}

/// The mail the notes on a session's own last reply (`ctrl+g` on its row)
/// go to it in.
pub fn reply_mail_text(notes: &[Note]) -> String {
    let head = format!(
        "Notes on your last reply ({}), from the reader in Relay:\n",
        notes.len()
    );
    mail_with(head, "Take them up as you see fit.", notes)
}

fn mail_with(head: String, then: &str, notes: &[Note]) -> String {
    let mut out = head;
    for (i, n) in notes.iter().enumerate() {
        out.push_str(&format!(
            "\n{}. {}\n{}\n{}\n",
            i + 1,
            n.lines_words(),
            quoted(&n.quote, "   "),
            indented(&n.text, "   ")
        ));
    }
    let ids: Vec<&str> = notes.iter().map(|n| n.id.as_str()).collect();
    out.push_str(&format!(
        "\n{then} If you have Relay's tools, call `resolve(id, reply?)` for each note (ids: {}).",
        ids.join(", ")
    ));
    out
}

/// The notes on `doc` sent and not resolved yet, for `rl mcp`'s `notes`.
pub fn open_text(doc: &Path, notes: &[Note]) -> String {
    let open: Vec<&Note> = notes.iter().filter(|n| n.state == State::Sent).collect();
    if open.is_empty() {
        return format!("no open notes on {}", doc.display());
    }
    let mut out = format!("{} open note(s) on {}:\n", open.len(), doc.display());
    for n in open {
        out.push_str(&format!(
            "\n{} · {}\n{}\n{}\n",
            n.id,
            n.lines_words(),
            quoted(&n.quote, "  "),
            indented(&n.text, "  ")
        ));
    }
    out.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: &str, quote: &str, lines: (usize, usize), text: &str) -> Note {
        Note::draft(
            id.into(),
            Quote {
                quote: quote.into(),
                phrase: false,
                before: String::new(),
                after: String::new(),
                lines,
            },
            text.into(),
        )
    }

    #[test]
    fn the_mail_says_each_note_with_its_lines_and_quote_and_how_to_resolve_it() {
        let notes = [
            note(
                "n1a2",
                "When the cursor rests on a row for 150 ms, start claude attach on a hidden pty",
                (12, 14),
                "Only for Claude and Codex rows; drop it the moment the cursor moves.",
            ),
            note(
                "n3b4",
                "Mail marks the session attached while warm.",
                (20, 20),
                "No: mark attached only once handed over.",
            ),
        ];
        assert_eq!(
            mail_text("docs/plan.md", &notes),
            "Notes on docs/plan.md (2), from the reader in Relay:

1. lines 12–14
   > When the cursor rests on a row for 150 ms, start claude attach on a hidden pty
   Only for Claude and Codex rows; drop it the moment the cursor moves.

2. line 20
   > Mail marks the session attached while warm.
   No: mark attached only once handed over.

Change the file as you see fit. If you have Relay's tools, call `resolve(id, reply?)` for each note (ids: n1a2, n3b4)."
        );
    }

    #[test]
    fn a_long_quote_is_cut_and_a_note_of_several_lines_keeps_them() {
        let long = (1..=9).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
        let text = mail_text("a.md", &[note("n0001", &long, (1, 9), "one\ntwo")]);
        assert!(text.contains("   > line 6\n   > …\n   one\n   two\n"), "{text}");
        assert!(!text.contains("line 7"));
    }

    #[test]
    fn a_file_in_a_project_keeps_its_notes_by_the_path_inside_it_whichever_worktree_it_is_read_in() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let home = Home::at(root.join("home"));
        // A main checkout and a linked worktree of it, as git lays them out.
        let main = root.join("relay");
        let entry = main.join(".git/worktrees/wt");
        std::fs::create_dir_all(&entry).unwrap();
        std::fs::write(entry.join("commondir"), "../..\n").unwrap();
        let wt = root.join("wt");
        std::fs::create_dir_all(wt.join("docs")).unwrap();
        std::fs::create_dir_all(main.join("docs")).unwrap();
        std::fs::write(wt.join(".git"), format!("gitdir: {}\n", entry.display())).unwrap();

        let in_main = main.join("docs/plan.md");
        let in_wt = wt.join("docs/plan.md");
        let file = file_of(&home, &in_main);
        assert_eq!(
            file,
            file_of(&home, &in_wt),
            "one repo, one path inside it: one notes file"
        );
        let rel = file.strip_prefix(home.notes_dir()).unwrap();
        assert!(rel.to_string_lossy().starts_with("relay-"), "{rel:?}");
        assert!(rel.ends_with("docs/plan.md.json"), "{rel:?}");
        assert_ne!(file, file_of(&home, &main.join("docs/other.md")));

        let n = note("n0001", "q", (1, 1), "t");
        save(&home, &in_wt, std::slice::from_ref(&n)).unwrap();
        assert_eq!(load(&home, &in_main).unwrap(), [n]);
        assert_eq!(all(&home).len(), 1, "found under its project's folder");
        assert!(resolve(&home, "n0001", None, "claude").is_ok());

        // Outside any checkout: by its whole path.
        let loose = root.join("loose/notes.md");
        let f = file_of(&home, &loose);
        assert_eq!(f.parent(), Some(home.notes_dir().as_path()));
    }

    #[test]
    fn notes_are_kept_by_path_outside_it_and_resolved_by_id() {
        let tmp = tempfile::tempdir().unwrap();
        let home = Home::at(tmp.path());
        let doc = tmp.path().join("plan.md");
        assert!(load(&home, &doc).unwrap().is_empty());
        let id = new_id(&home);
        assert!(id.starts_with('n') && id.len() == 5, "{id}");
        let mut n = note(&id, "q", (1, 1), "t");
        save(&home, &doc, std::slice::from_ref(&n)).unwrap();
        assert!(file_of(&home, &doc).starts_with(home.notes_dir()));
        assert_eq!(load(&home, &doc).unwrap(), [n.clone()]);
        assert!(resolve(&home, "nope", None, "codex").is_err());
        change(&home, &doc, |ns| ns[0].state = State::Sent).unwrap();
        assert!(open_text(&doc, &load(&home, &doc).unwrap()).contains(&format!("{id} · line 1")));
        assert_eq!(resolve(&home, &id, Some("done"), "claude"), Ok(doc.clone()));
        n = load(&home, &doc).unwrap().remove(0);
        assert_eq!(
            (n.state, n.reply.as_deref(), n.by.as_deref()),
            (State::Resolved, Some("done"), Some("claude"))
        );
        assert!(open_text(&doc, &[n]).starts_with("no open notes"));
        save(&home, &doc, &[]).unwrap();
        assert!(!file_of(&home, &doc).exists(), "no notes, no file");
    }

    #[test]
    fn notes_added_at_once_are_all_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let home = Home::at(tmp.path());
        let doc = tmp.path().join("plan.md");
        std::thread::scope(|s| {
            for t in 0..4 {
                let (home, doc) = (&home, &doc);
                s.spawn(move || {
                    for i in 0..10 {
                        change(home, doc, |ns| ns.push(note(&format!("n{t}{i:03}"), "q", (1, 1), "t"))).unwrap();
                    }
                });
            }
        });
        assert_eq!(load(&home, &doc).unwrap().len(), 40);
    }
}
