//! A row's markdown on the list — its tag, how what it wrote wants you, `read`,
//! a click, the picker and the peek — and the picker over a session `read`
//! paused, over a temp home: nothing is run, nothing is attached.

use super::App;
use super::app::{Hand, To};
use crate::config::Config;
use crate::sources::{NativeRow, NativeState};
use crate::store::notes::{self, Note, State};
use crate::store::wrote::{self, Wrote};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use jiff::{SignedDuration, Timestamp};
use rl_core::Home;
use rl_core::state::RunState;
use std::path::{Path, PathBuf};

struct Fixture {
    _tmp: tempfile::TempDir,
    home: Home,
    repo: PathBuf,
}

const KEY: &str = "n:claude:ab12";

fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let home = Home::at(root.join("relay"));
    home.ensure_store().unwrap();
    std::fs::write(home.config_json(), r#"{"badges": []}"#).unwrap();
    let repo = root.join("shop");
    std::fs::create_dir_all(repo.join("docs")).unwrap();
    std::fs::write(repo.join("PLAN.md"), "# The plan\n\nFirst, the login.\n").unwrap();
    std::fs::write(repo.join("docs/notes.md"), "# Notes\n").unwrap();
    // A project: what a session wrote counts only inside its own.
    let st = std::process::Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args(["init", "-q", "-b", "trunk"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(st.success());
    Fixture { _tmp: tmp, home, repo }
}

/// One of Claude's own sessions, idle: nothing of its own wants you.
fn idle(cwd: &Path) -> NativeRow {
    let at = Timestamp::now() - SignedDuration::from_mins(2);
    NativeRow {
        harness: "claude".into(),
        id: "ab12".into(),
        elsewhere: false,
        session_id: "s-1".into(),
        name: "fix the login".into(),
        cwd: cwd.to_path_buf(),
        state: NativeState {
            words: "idle".into(),
            state: RunState::Idle,
        },
        summary: None,
        started: Some(at),
        ended: None,
        at: Some(at),
        pr: None,
        color: None,
    }
}

/// The session's hooks told of `files` written, in this order.
fn wrote_these(f: &Fixture, files: &[&str]) {
    let to = wrote::path(&f.home, "claude", "s-1").unwrap();
    for (i, file) in files.iter().enumerate() {
        wrote::record(
            &to,
            Wrote {
                path: f.repo.join(file),
                at: Timestamp::now() - SignedDuration::from_secs(60 - i as i64),
                shown: false,
                note: None,
            },
        )
        .unwrap();
    }
}

fn list(f: &Fixture) -> App {
    let mut app = App::new(f.home.clone()).unwrap();
    // Started in the project, not wherever the tests run: the picker for no
    // session is over the folder `rl` was started in.
    app.started_in = f.repo.clone();
    app.set_native(vec![idle(&f.repo)]);
    app.select(Some(KEY.into()));
    app
}

fn screen(app: &App, w: u16, h: u16) -> Vec<String> {
    let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
    t.draw(|f| app.draw(f)).unwrap();
    let buf = t.backend().buffer().clone();
    (0..h)
        .map(|y| (0..w).map(|x| buf[(x, y)].symbol().to_string()).collect())
        .collect()
}

fn shown(app: &App) -> String {
    screen(app, 120, 30).join("\n")
}

fn row(app: &App) -> String {
    let s = shown(app);
    s.lines()
        .find(|l| l.contains("fix the login"))
        .unwrap_or_else(|| panic!("no row:\n{s}"))
        .to_string()
}

fn press(app: &mut App, code: KeyCode) {
    app.key(KeyEvent::from(code));
}

fn ctrl(app: &mut App, c: char) {
    app.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
}

fn note(state: State, sent: Option<Timestamp>) -> Note {
    let mut n = Note::draft(
        notes::new_id(&Home::at("/nowhere")),
        crate::md::anchor::Quote {
            quote: "First, the login.".into(),
            phrase: false,
            before: String::new(),
            after: String::new(),
            lines: (3, 3),
        },
        "and the logout?".into(),
    );
    n.state = state;
    n.sent_at = sent;
    n
}

#[tokio::test]
async fn an_unread_file_wants_you_until_it_is_read_and_its_notes_say_how_they_stand() {
    let f = fixture();
    wrote_these(&f, &["PLAN.md"]);
    let mut app = list(&f);
    assert!(row(&app).contains("▤ PLAN.md · read me"), "{}", row(&app));
    assert!(app.title().contains("1 needs you"), "{}", app.title());
    // It wants you as a session waiting on you does: under Needs input.
    ctrl(&mut app, 's');
    let s = shown(&app);
    let (needs, login) = (s.find("Needs input").unwrap(), s.find("fix the login").unwrap());
    assert!(needs < login, "{s}");
    ctrl(&mut app, 's');
    // `read` opens it: it has been read.
    read(&mut app).await;
    let plan = f.repo.join("PLAN.md");
    assert_eq!(app.reader.as_ref().expect("the reader").path, plan);
    let s = screen(&app, 120, 30);
    assert!(
        s[1].starts_with(" by fix the login (claude · idle) · to read · read me · notes → fix the login"),
        "{}",
        s.join("\n")
    );
    press(&mut app, KeyCode::Esc);
    assert!(app.reader.is_none());
    assert!(
        row(&app).contains("▤ PLAN.md ") && !row(&app).contains("read me"),
        "{}",
        row(&app)
    );
    assert!(!app.title().contains("need"), "{}", app.title());
    app.reload();
    assert!(!row(&app).contains("read me"), "and after a read: {}", row(&app));
    // Drafts, then sent, then the file changed after they went.
    notes::save(&f.home, &plan, &[note(State::Draft, None)]).unwrap();
    app.reload();
    assert!(row(&app).contains("▤ PLAN.md · 1 note unsent"), "{}", row(&app));
    let sent = Timestamp::now();
    notes::save(&f.home, &plan, &[note(State::Sent, Some(sent))]).unwrap();
    app.reload();
    assert!(row(&app).contains("▤ PLAN.md · ✓ sent"), "{}", row(&app));
    std::fs::write(&plan, "# The plan\n\nFirst, the login. Then the logout.\n").unwrap();
    touch(&plan, sent + SignedDuration::from_secs(5));
    app.reload();
    assert!(row(&app).contains("▤ PLAN.md · updated"), "{}", row(&app));
    assert!(app.title().contains("1 needs you"), "wants you again: {}", app.title());
    // Read, the header says it changed since the notes went.
    read(&mut app).await;
    let s = screen(&app, 120, 30);
    assert!(
        s[1].starts_with(" by fix the login (claude · idle) · to read · updated · notes → fix the login"),
        "{}",
        s.join("\n")
    );
    assert!(s[1].trim_end().ends_with("1 note"), "{}", s.join("\n"));
}

fn touch(p: &Path, at: Timestamp) {
    std::fs::File::options()
        .write(true)
        .open(p)
        .unwrap()
        .set_modified(at.into())
        .unwrap();
}

#[tokio::test]
async fn read_as_it_stands_it_is_quiet_and_changed_since_it_is_read_me_again() {
    let f = fixture();
    wrote_these(&f, &["docs/notes.md"]);
    let doc = f.repo.join("docs/notes.md");
    wrote::mark_read(&f.home, &doc).unwrap();
    let mut app = list(&f);
    assert!(row(&app).contains("▤ notes.md "), "{}", row(&app));
    assert!(!row(&app).contains("read me"), "read at its mtime: {}", row(&app));
    assert!(!app.title().contains("need"), "{}", app.title());
    assert!(!shown(&app).contains("ctrl+] to read"), "nothing unread, no hint");
    std::fs::write(&doc, "# Notes\n\nMore.\n").unwrap();
    touch(&doc, Timestamp::now() + SignedDuration::from_secs(5));
    app.reload();
    assert!(row(&app).contains("▤ notes.md · read me"), "{}", row(&app));
    assert!(app.title().contains("1 needs you"), "{}", app.title());
}

#[tokio::test]
async fn a_hidden_row_with_a_file_to_read_is_counted_on_the_toggle_and_its_projects_header() {
    let f = fixture();
    wrote_these(&f, &["PLAN.md"]);
    let mut app = list(&f);
    app.change_prefs(|p| {
        p.hidden.push(crate::config::Hidden {
            key: KEY.into(),
            at: Timestamp::now(),
        })
    });
    let s = shown(&app);
    assert!(s.contains("◌ hidden 1"), "{s}");
    assert!(s.contains("! 1 needs you · 1 to read"), "{s}");
}

#[tokio::test]
async fn what_is_ignored_is_never_to_read_unless_the_session_showed_it() {
    let f = fixture();
    for dir in [".claude", ".design-sync"] {
        std::fs::create_dir_all(f.repo.join(dir)).unwrap();
        std::fs::write(f.repo.join(dir).join("notes.md"), "# Mine\n").unwrap();
    }
    std::fs::write(f.repo.join("CHANGELOG.md"), "# Changes\n").unwrap();
    wrote_these(&f, &[".claude/notes.md", ".design-sync/notes.md", "CHANGELOG.md"]);
    let mut app = list(&f);
    assert!(!row(&app).contains('▤'), "{}", row(&app));
    assert!(!app.title().contains("need"), "{}", app.title());
    assert!(!shown(&app).contains("ctrl+] to read"), "nothing to read, no hint");
    // `show` asks you to read it, ignored or not.
    let to = wrote::path(&f.home, "claude", "s-1").unwrap();
    wrote::record(
        &to,
        Wrote {
            path: f.repo.join(".claude/notes.md"),
            at: Timestamp::now(),
            shown: true,
            note: None,
        },
    )
    .unwrap();
    app.reload();
    assert!(row(&app).contains("▤ notes.md · read me"), "{}", row(&app));
    read(&mut app).await;
    assert_eq!(
        app.reader.as_ref().expect("the reader").path,
        f.repo.join(".claude/notes.md")
    );
}

#[tokio::test]
async fn a_click_on_the_tag_opens_it_and_read_puts_what_it_wrote_first() {
    let f = fixture();
    wrote_these(&f, &["docs/notes.md", "PLAN.md"]);
    // Written as the hooks say: the notes first, the plan after.
    for (file, ago) in [("docs/notes.md", 60), ("PLAN.md", 59)] {
        std::fs::File::options()
            .write(true)
            .open(f.repo.join(file))
            .unwrap()
            .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(ago))
            .unwrap();
    }
    wrote::mark_read(&f.home, &f.repo.join("docs/notes.md")).unwrap();
    let mut app = list(&f);
    let s = screen(&app, 120, 30);
    assert!(s.join("\n").contains("ctrl+] to read what it wrote"), "the hint");
    let (y, line) = s.iter().enumerate().find(|(_, l)| l.contains("▤ PLAN.md")).unwrap();
    let x = line[..line.find("▤ PLAN.md").unwrap()].chars().count() as u16;
    app.mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: x + 1,
        row: y as u16,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.reader.as_ref().expect("the reader").path, f.repo.join("PLAN.md"));
    assert_eq!(app.reader.as_ref().unwrap().target.as_deref(), Some(KEY));
    press(&mut app, KeyCode::Esc);
    ctrl(&mut app, ']');
    app.pick_wait().await;
    let s = shown(&app);
    let (plan, notes) = (
        s.find("▤ wrote     PLAN.md").unwrap_or_else(|| panic!("{s}")),
        s.find("▤ wrote     notes.md").unwrap_or_else(|| panic!("{s}")),
    );
    assert!(plan < notes, "newest first: {s}");
}

#[tokio::test]
async fn a_peek_at_a_row_with_a_file_to_read_shows_it() {
    let f = fixture();
    wrote_these(&f, &["PLAN.md"]);
    let mut app = list(&f);
    press(&mut app, KeyCode::Char(' '));
    let s = shown(&app);
    assert!(s.contains("to read PLAN.md") && s.contains("First, the login."), "{s}");
}

fn hand() -> Hand {
    Hand {
        to: To::Argv {
            session_id: "s1".into(),
            argv: vec!["claude".into(), "attach".into(), "ab12".into()],
        },
        harness: "claude".into(),
        title: "fix the login".into(),
        key: KEY.into(),
    }
}

#[tokio::test]
async fn read_while_attached_opens_the_picker_and_back_steps_out_to_the_session() {
    let f = fixture();
    wrote_these(&f, &["PLAN.md"]);
    let mut app = list(&f);
    app.read_over(hand(), None, None);
    app.pick_wait().await;
    let s = shown(&app);
    assert!(s.contains("open · shop") && s.contains("▤ read me   PLAN.md"), "{s}");
    assert!(s.contains("back to fix the login"), "{s}");
    assert!(!s.contains("▤ PLAN.md · read me"), "no list under it: {s}");
    // The reader, then back to the picker, then back to the session.
    press(&mut app, KeyCode::Enter);
    let r = app.reader.as_ref().expect("the reader");
    assert_eq!(
        (r.path.clone(), r.target.as_deref()),
        (f.repo.join("PLAN.md"), Some(KEY))
    );
    // Full screen, as from the list: who wrote it, that it is one to read,
    // and the session under it as where notes go.
    let s = screen(&app, 120, 30);
    assert!(s[0].starts_with(" shop ⎇ trunk › PLAN.md "), "{}", s.join("\n"));
    assert!(
        s[1].starts_with(" by fix the login (claude · idle) · to read · read me · notes → fix the login"),
        "{}",
        s.join("\n")
    );
    assert_eq!(s[2].trim(), "The plan");
    assert!(s[29].trim_end().ends_with("esc back"), "{}", s.join("\n"));
    press(&mut app, KeyCode::Esc);
    assert!(app.reader.is_none() && app.picker.is_some(), "back to the picker");
    assert!(!app.back_to);
    app.pick_wait().await;
    press(&mut app, KeyCode::Esc);
    assert!(app.picker.is_none() && app.back_to, "back to the session");
    // `read` again goes straight back, from the reader too.
    app.back_to = false;
    app.read_over(hand(), None, None);
    app.pick_wait().await;
    press(&mut app, KeyCode::Enter);
    ctrl(&mut app, ']');
    assert!(app.reader.is_none() && app.picker.is_none() && app.back_to);
}

#[tokio::test]
async fn back_is_the_key_you_set() {
    let f = fixture();
    std::fs::write(
        f.home.config_json(),
        r#"{"badges": [], "keys": {"back": "ctrl+g", "read": "ctrl+_"}}"#,
    )
    .unwrap();
    wrote_these(&f, &["PLAN.md"]);
    let mut app = list(&f);
    assert_eq!(app.config, Config::load(&f.home).unwrap());
    ctrl(&mut app, ']');
    assert!(app.picker.is_none() && app.reader.is_none(), "ctrl+] is not read here");
    ctrl(&mut app, '_');
    assert!(app.picker.is_some(), "ctrl+_ is");
    app.pick_wait().await;
    assert!(shown(&app).contains("ctrl+g back"), "{}", shown(&app));
    press(&mut app, KeyCode::Enter);
    assert!(app.reader.is_some());
    press(&mut app, KeyCode::Esc);
    assert!(app.reader.is_some(), "esc is not back here");
    ctrl(&mut app, 'g');
    assert!(app.reader.is_none());
    ctrl(&mut app, '_');
    ctrl(&mut app, 'g');
    assert!(app.picker.is_none());
}

#[tokio::test]
async fn an_ignore_list_you_set_replaces_the_defaults_and_one_that_is_no_regex_is_said() {
    let f = fixture();
    std::fs::write(
        f.home.config_json(),
        r#"{"badges": [], "reader": {"ignore": ["^docs/", "("]}}"#,
    )
    .unwrap();
    std::fs::create_dir_all(f.repo.join(".claude")).unwrap();
    std::fs::write(f.repo.join(".claude/a.md"), "# A\n").unwrap();
    wrote_these(&f, &[".claude/a.md", "docs/notes.md"]);
    let app = list(&f);
    assert!(row(&app).contains("▤ a.md · read me"), "{}", row(&app));
    let files: Vec<PathBuf> = app
        .rows
        .iter()
        .find_map(|r| r.docs.as_ref())
        .map(|d| d.files.iter().map(|f| f.path.clone()).collect())
        .unwrap();
    assert_eq!(files, [f.repo.join(".claude/a.md")], "docs/ ignored, .claude/ not now");
    assert!(
        shown(&app).contains(r#"config: reader.ignore "(" is not a regex"#),
        "{}",
        shown(&app)
    );
}

/// The file under the picker's cursor.
fn under_cursor(app: &App) -> PathBuf {
    let p = app.picker.as_ref().expect("the picker");
    let s = p.shown()[p.at];
    p.cand(s).unwrap().full.clone()
}

/// `read` on the list: the picker, its files in; `enter` reads what is
/// under the cursor.
async fn read(app: &mut App) {
    ctrl(app, ']');
    app.pick_wait().await;
    press(app, KeyCode::Enter);
}

/// `files` written, in this order, each a second newer than the one before.
fn written_in_order(f: &Fixture, files: &[&str]) {
    wrote_these(f, files);
    for (i, file) in files.iter().enumerate() {
        touch(
            &f.repo.join(file),
            Timestamp::now() - SignedDuration::from_secs(60 - i as i64),
        );
    }
}

/// What the picker shows: its folder, its first file, the file under its
/// cursor, and the tab shown.
fn opened(app: &App) -> (PathBuf, PathBuf, PathBuf, Option<usize>) {
    let p = app.picker.as_ref().expect("the picker");
    let first = p
        .cands
        .as_ref()
        .expect("its files")
        .first()
        .expect("a file")
        .full
        .clone();
    (p.folder.clone(), first, under_cursor(app), p.tab())
}

#[tokio::test]
async fn read_on_the_list_and_attached_open_the_same_picker_on_the_default_plan() {
    let f = fixture();
    written_in_order(&f, &["PLAN.md", "docs/notes.md"]);
    let mut app = list(&f);
    ctrl(&mut app, ']');
    assert!(app.reader.is_none(), "no straight-to-reader jump");
    app.pick_wait().await;
    let on_list = opened(&app);
    assert_eq!(on_list.0, f.repo);
    assert_eq!(on_list.1, f.repo.join("docs/notes.md"), "the newest unread first");
    assert_eq!(on_list.2, on_list.1, "the cursor on it");
    press(&mut app, KeyCode::Esc);
    assert!(app.picker.is_none());
    // Attached, the list's cursor on no row: the same.
    app.select(None);
    app.read_over(hand(), None, None);
    app.pick_wait().await;
    assert_eq!(opened(&app), on_list);
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.reader.as_ref().unwrap().path, f.repo.join("docs/notes.md"));
}

#[tokio::test]
async fn the_default_plan_is_the_newest_unread_else_the_newest_written() {
    let f = fixture();
    written_in_order(&f, &["docs/notes.md", "PLAN.md"]);
    // Newer than either, never written: git says it is new.
    std::fs::write(f.repo.join("LATER.md"), "# Later\n").unwrap();
    touch(&f.repo.join("LATER.md"), Timestamp::now());
    wrote::mark_read(&f.home, &f.repo.join("PLAN.md")).unwrap();
    let mut app = list(&f);
    ctrl(&mut app, ']');
    app.pick_wait().await;
    assert_eq!(under_cursor(&app), f.repo.join("docs/notes.md"), "unread before newer");
    press(&mut app, KeyCode::Esc);
    // Every file read: the newest it wrote, before what is newer.
    wrote::mark_read(&f.home, &f.repo.join("docs/notes.md")).unwrap();
    app.reload();
    ctrl(&mut app, ']');
    app.pick_wait().await;
    let (_, first, at, _) = opened(&app);
    assert_eq!((first, at), (f.repo.join("PLAN.md"), f.repo.join("PLAN.md")));
}

#[tokio::test]
async fn a_remembered_tab_that_would_hide_the_default_plan_gives_way_to_its_own() {
    let f = fixture();
    std::fs::write(
        f.home.config_json(),
        r#"{"badges": [], "reader": {"groups": [
            {"name": "plans", "match": ["(^|/)PLAN\\.md$"]},
            {"name": "docs", "match": ["^docs/"]}
        ]}}"#,
    )
    .unwrap();
    written_in_order(&f, &["docs/notes.md", "PLAN.md"]);
    let mut app = list(&f);
    app.pick_tab = Some("docs".into());
    ctrl(&mut app, ']');
    app.pick_wait().await;
    let (_, _, at, tab) = opened(&app);
    assert_eq!((at, tab), (f.repo.join("PLAN.md"), Some(0)), "on plans");
    assert_eq!(app.pick_tab.as_deref(), Some("docs"), "still remembered");
    press(&mut app, KeyCode::Esc);
    // A remembered tab that holds it is kept.
    app.pick_tab = Some("plans".into());
    ctrl(&mut app, ']');
    app.pick_wait().await;
    assert_eq!(opened(&app).3, Some(0));
    press(&mut app, KeyCode::Esc);
    // For no session: nothing to put first, the remembered tab kept.
    app.select(None);
    app.pick_tab = Some("docs".into());
    ctrl(&mut app, ']');
    app.pick_wait().await;
    let p = app.picker.as_ref().unwrap();
    assert_eq!((p.target.as_deref(), p.folder.as_path()), (None, f.repo.as_path()));
    assert_eq!(opened(&app).3, Some(1));
}

#[tokio::test]
async fn ctrl_p_no_longer_opens_the_picker() {
    let f = fixture();
    written_in_order(&f, &["PLAN.md"]);
    let mut app = list(&f);
    ctrl(&mut app, 'p');
    assert!(app.picker.is_none() && app.reader.is_none());
}
