//! A row's markdown on the list — its tag, how its plan wants you, `read`,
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
async fn an_unread_plan_wants_you_until_it_is_read_and_its_notes_say_how_they_stand() {
    let f = fixture();
    wrote_these(&f, &["PLAN.md"]);
    let mut app = list(&f);
    assert!(row(&app).contains("▤ plan · read me"), "{}", row(&app));
    assert!(app.title().contains("1 needs you"), "{}", app.title());
    // It wants you as a session waiting on you does: under Needs input.
    ctrl(&mut app, 's');
    let s = shown(&app);
    let (needs, login) = (s.find("Needs input").unwrap(), s.find("fix the login").unwrap());
    assert!(needs < login, "{s}");
    ctrl(&mut app, 's');
    // `read` opens it: it has been read.
    ctrl(&mut app, ']');
    let plan = f.repo.join("PLAN.md");
    assert_eq!(app.reader.as_ref().expect("the reader").path, plan);
    press(&mut app, KeyCode::Esc);
    assert!(app.reader.is_none());
    assert!(
        row(&app).contains("▤ plan ") && !row(&app).contains("read me"),
        "{}",
        row(&app)
    );
    assert!(!app.title().contains("need"), "{}", app.title());
    app.reload();
    assert!(!row(&app).contains("read me"), "and after a read: {}", row(&app));
    // Drafts, then sent, then the file changed after they went.
    notes::save(&f.home, &plan, &[note(State::Draft, None)]).unwrap();
    app.reload();
    assert!(row(&app).contains("▤ plan · 1 note unsent"), "{}", row(&app));
    let sent = Timestamp::now();
    notes::save(&f.home, &plan, &[note(State::Sent, Some(sent))]).unwrap();
    app.reload();
    assert!(row(&app).contains("▤ plan · ✓ sent"), "{}", row(&app));
    std::fs::write(&plan, "# The plan\n\nFirst, the login. Then the logout.\n").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&plan)
        .unwrap()
        .set_modified((sent + SignedDuration::from_secs(5)).into())
        .unwrap();
    app.reload();
    assert!(row(&app).contains("▤ plan · updated"), "{}", row(&app));
    assert!(app.title().contains("1 needs you"), "wants you again: {}", app.title());
    // Read, the header says it changed since the notes went.
    ctrl(&mut app, ']');
    let s = screen(&app, 120, 30);
    assert!(
        s[1].starts_with(" by fix the login (claude · idle) · plan · updated · notes → fix the login"),
        "{}",
        s.join("\n")
    );
    assert!(s[1].trim_end().ends_with("1 note"), "{}", s.join("\n"));
}

#[tokio::test]
async fn a_hidden_row_with_a_plan_to_read_is_counted_on_the_toggle_and_its_projects_header() {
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
    assert!(s.contains("! 1 needs you · 1 plan"), "{s}");
}

#[tokio::test]
async fn other_markdown_is_named_quietly_and_never_wants_you() {
    let f = fixture();
    wrote_these(&f, &["docs/notes.md"]);
    let app = list(&f);
    assert!(row(&app).contains("▤ notes.md"), "{}", row(&app));
    assert!(!app.title().contains("need"), "{}", app.title());
    assert!(!shown(&app).contains("to read its plan"), "no plan, no hint");
}

#[tokio::test]
async fn a_click_on_the_tag_opens_it_and_ctrl_p_puts_what_it_wrote_first() {
    let f = fixture();
    wrote_these(&f, &["docs/notes.md", "PLAN.md"]);
    let mut app = list(&f);
    let s = screen(&app, 120, 30);
    assert!(s.join("\n").contains("ctrl+] to read its plan"), "the hint");
    let (y, line) = s.iter().enumerate().find(|(_, l)| l.contains("▤ plan")).unwrap();
    let x = line[..line.find("▤ plan").unwrap()].chars().count() as u16;
    app.mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: x + 1,
        row: y as u16,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.reader.as_ref().expect("the reader").path, f.repo.join("PLAN.md"));
    assert_eq!(app.reader.as_ref().unwrap().target.as_deref(), Some(KEY));
    press(&mut app, KeyCode::Esc);
    ctrl(&mut app, 'p');
    app.pick_wait().await;
    let s = shown(&app);
    let (plan, notes) = (
        s.find("▤ plan    PLAN.md").unwrap(),
        s.find("▤ wrote   docs/notes.md").unwrap(),
    );
    assert!(plan < notes, "{s}");
}

#[tokio::test]
async fn a_peek_at_a_row_with_a_plan_to_read_shows_the_plan() {
    let f = fixture();
    wrote_these(&f, &["PLAN.md"]);
    let mut app = list(&f);
    press(&mut app, KeyCode::Char(' '));
    let s = shown(&app);
    assert!(s.contains("plan PLAN.md") && s.contains("First, the login."), "{s}");
}

fn hand() -> Hand {
    Hand {
        to: To::Argv {
            argv: vec!["claude".into(), "attach".into(), "ab12".into()],
        },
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
    assert!(s.contains("open · shop") && s.contains("▤ plan    PLAN.md"), "{s}");
    assert!(s.contains("back to fix the login"), "{s}");
    assert!(!s.contains("▤ plan · read me"), "no list under it: {s}");
    // The reader, then back to the picker, then back to the session.
    press(&mut app, KeyCode::Enter);
    let r = app.reader.as_ref().expect("the reader");
    assert_eq!(
        (r.path.clone(), r.target.as_deref()),
        (f.repo.join("PLAN.md"), Some(KEY))
    );
    // Full screen, as from the list: who wrote it, that it is a plan, and
    // the session under it as where notes go.
    let s = screen(&app, 120, 30);
    assert!(s[0].starts_with(" shop › PLAN.md "), "{}", s.join("\n"));
    assert!(
        s[1].starts_with(" by fix the login (claude · idle) · plan · notes → fix the login"),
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
    assert!(app.reader.is_none(), "ctrl+] is not read here");
    ctrl(&mut app, '_');
    assert!(app.reader.is_some(), "ctrl+_ is");
    press(&mut app, KeyCode::Esc);
    assert!(app.reader.is_some(), "esc is not back here");
    ctrl(&mut app, 'g');
    assert!(app.reader.is_none());
    ctrl(&mut app, 'p');
    app.pick_wait().await;
    assert!(shown(&app).contains("ctrl+g back"), "{}", shown(&app));
    ctrl(&mut app, 'g');
    assert!(app.picker.is_none());
}

#[tokio::test]
async fn plans_you_set_replace_the_defaults_and_one_that_is_no_regex_is_said() {
    let f = fixture();
    std::fs::write(
        f.home.config_json(),
        r#"{"badges": [], "reader": {"plans": ["^docs/", "("]}}"#,
    )
    .unwrap();
    wrote_these(&f, &["PLAN.md", "docs/notes.md"]);
    let app = list(&f);
    assert!(row(&app).contains("▤ plan · read me"), "{}", row(&app));
    let plan = app
        .rows
        .iter()
        .find_map(|r| r.docs.as_ref())
        .and_then(|d| d.plan())
        .unwrap();
    assert_eq!(plan, f.repo.join("docs/notes.md"), "PLAN.md is no plan now");
    assert!(
        shown(&app).contains(r#"config: reader.plans "(" is not a regex"#),
        "{}",
        shown(&app)
    );
}
