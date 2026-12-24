//! Your to-dos on the list: `/todo`, its box, and what one due does to its
//! session's row.

use super::App;
use crate::sources::{NativeRow, NativeState};
use crate::store::todo::{self, From, Item};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use jiff::{SignedDuration, Timestamp};
use rl_core::Home;
use rl_core::state::RunState;
use std::path::{Path, PathBuf};

const LOGIN: &str = "n:claude:ab12cd34";

struct Fixture {
    _tmp: tempfile::TempDir,
    home: Home,
    repo: PathBuf,
}

fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let home = Home::at(root.join("relay"));
    home.ensure_store().unwrap();
    std::fs::write(home.config_json(), r#"{"badges": []}"#).unwrap();
    let repo = root.join("shop");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    Fixture { _tmp: tmp, home, repo }
}

fn native(cwd: &Path, id: &str, session_id: &str, name: &str) -> NativeRow {
    let at = Timestamp::now() - SignedDuration::from_mins(2);
    NativeRow {
        harness: "claude".into(),
        id: id.into(),
        elsewhere: false,
        session_id: session_id.into(),
        name: name.into(),
        cwd: cwd.to_path_buf(),
        state: NativeState {
            words: "resting".into(),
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

/// The list with one idle Claude, the cursor on it.
fn list(f: &Fixture) -> App {
    let mut app = App::new(f.home.clone()).unwrap();
    app.set_native(vec![native(&f.repo, "ab12cd34", "s-1", "fix the login")]);
    app.select(Some(LOGIN.into()));
    app
}

fn shown(app: &App) -> String {
    let (w, h) = (110, 30);
    let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
    t.draw(|f| app.draw(f)).unwrap();
    let buf = t.backend().buffer().clone();
    (0..h)
        .map(|y| (0..w).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

fn press(app: &mut App, code: KeyCode) {
    app.key(KeyEvent::from(code));
}

fn ctrl(app: &mut App, c: char) {
    app.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
}

/// Types `text` and `enter`.
fn enter(app: &mut App, text: &str) {
    for c in text.chars() {
        press(app, KeyCode::Char(c));
    }
    press(app, KeyCode::Enter);
}

fn items(f: &Fixture) -> Vec<Item> {
    todo::load(&f.home).unwrap()
}

fn texts(f: &Fixture) -> Vec<String> {
    items(f).into_iter().map(|i| i.text).collect()
}

/// One due an hour ago, formed from the Claude.
fn due_on_login(f: &Fixture) {
    let from = From {
        key: "s-1".into(),
        row: LOGIN.into(),
        name: "fix the login".into(),
    };
    let due = Timestamp::now() - SignedDuration::from_hours(1);
    todo::add(&f.home, "merge the login", Some(due), f.repo.clone(), Some(from), None).unwrap();
}

#[tokio::test]
async fn todo_keeps_what_is_typed_with_its_time_and_the_session_it_is_formed_from() {
    let f = fixture();
    let mut app = list(&f);
    enter(&mut app, "/todo in 2h merge the login");
    let got = &items(&f)[0];
    assert_eq!(got.text, "merge the login");
    let left = got.due.unwrap().duration_since(Timestamp::now()).as_secs();
    assert!((7100..=7200).contains(&left), "{left}");
    assert_eq!(got.project, f.repo);
    let from = got.session.clone().unwrap();
    assert_eq!((from.key.as_str(), from.name.as_str()), ("s-1", "fix the login"));
    assert!(app.cmd.is_empty(), "the line is cleared");
    let s = shown(&app);
    assert!(s.contains("1 to do") && !s.contains("1 due"), "{s}");
    assert!(s.contains("☐ 1"), "counted on its row: {s}");
}

#[tokio::test]
async fn on_a_project_it_is_the_projects_and_a_time_alone_is_to_come_back() {
    let f = fixture();
    let mut app = list(&f);
    app.select(Some(format!("g:{}", f.repo.display())));
    enter(&mut app, "/todo tomorrow");
    let got = &items(&f)[0];
    assert_eq!((got.text.as_str(), &got.session), (todo::COME_BACK, &None));
    assert_eq!(got.project, f.repo);
}

#[tokio::test]
async fn one_due_shows_on_its_row_in_the_tally_and_the_footer_till_it_is_done() {
    let f = fixture();
    let mut app = list(&f);
    assert!(!shown(&app).contains("need"), "an idle one wants nothing");
    due_on_login(&f);
    app.reload();
    let s = shown(&app);
    assert!(s.contains("1 needs you") && s.contains("1 to do, 1 due"), "{s}");
    assert_eq!(s.matches("☐ merge the login").count(), 2, "row and footer: {s}");
    enter(&mut app, "/todo");
    assert!(shown(&app).contains("due 1h"));
    press(&mut app, KeyCode::Char(' '));
    assert!(items(&f)[0].done.is_some());
    press(&mut app, KeyCode::Esc);
    let s = shown(&app);
    assert!(!s.contains("needs you") && !s.contains("to do"), "{s}");
}

#[tokio::test]
async fn a_hidden_session_is_back_while_its_to_do_is_due() {
    let f = fixture();
    let mut app = list(&f);
    enter(&mut app, "/hide");
    assert!(!app.keys().contains(&LOGIN.to_string()));
    due_on_login(&f);
    app.reload();
    assert!(app.keys().contains(&LOGIN.to_string()));
    assert!(!shown(&app).contains("hidden 1"), "not counted as out of sight");
    enter(&mut app, "/todo");
    press(&mut app, KeyCode::Char(' '));
    assert!(!app.keys().contains(&LOGIN.to_string()), "done: hidden again");
}

#[tokio::test]
async fn the_box_adds_edits_ticks_off_and_deletes() {
    let f = fixture();
    let mut app = list(&f);
    enter(&mut app, "/todo");
    assert!(shown(&app).contains("nothing to do"));
    enter(&mut app, "first");
    enter(&mut app, "second");
    assert_eq!(texts(&f), ["first", "second"]);
    assert!(
        items(&f).iter().all(|i| i.session.is_some()),
        "formed from where it was opened"
    );
    // The cursor is on the one just added; ctrl+r puts it on the line.
    ctrl(&mut app, 'r');
    enter(&mut app, " of all");
    assert_eq!(texts(&f), ["first", "second of all"]);
    // esc leaves an edit, the box still open.
    ctrl(&mut app, 'r');
    press(&mut app, KeyCode::Char('x'));
    press(&mut app, KeyCode::Esc);
    assert!(app.todo_box.is_some());
    assert_eq!(texts(&f), ["first", "second of all"]);
    // Ticked off and back.
    press(&mut app, KeyCode::Up);
    press(&mut app, KeyCode::Char(' '));
    assert_eq!(texts(&f), ["second of all", "first"], "done ones go last");
    assert!(shown(&app).contains("── done ──"));
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Char(' '));
    assert!(items(&f).iter().all(|i| i.done.is_none()));
    // Deleted on the second press, any other key between disarming it.
    ctrl(&mut app, 'x');
    press(&mut app, KeyCode::Down);
    ctrl(&mut app, 'x');
    assert_eq!(items(&f).len(), 2);
    ctrl(&mut app, 'x');
    assert_eq!(texts(&f), ["first"]);
    press(&mut app, KeyCode::Esc);
    assert!(app.todo_box.is_none());
}

#[tokio::test]
async fn an_edit_keeps_its_time_or_drops_it_as_typed() {
    let f = fixture();
    let mut app = list(&f);
    enter(&mut app, "/todo 2031-05-06 07:08 renew it");
    let due = items(&f)[0].due;
    enter(&mut app, "/todo");
    ctrl(&mut app, 'r');
    assert!(shown(&app).contains("2031-05-06 07:08 renew it"));
    enter(&mut app, " now");
    assert_eq!((texts(&f), items(&f)[0].due), (vec!["renew it now".into()], due));
    ctrl(&mut app, 'r');
    ctrl(&mut app, 'u');
    enter(&mut app, "renew it");
    assert_eq!(items(&f)[0].due, None);
}

#[tokio::test]
async fn enter_goes_to_the_session_it_was_formed_from_else_to_its_project() {
    let f = fixture();
    let mut app = list(&f);
    let head = format!("g:{}", f.repo.display());
    enter(&mut app, "/todo look again");
    app.select(Some(head.clone()));
    enter(&mut app, "/todo");
    press(&mut app, KeyCode::Enter);
    assert!(app.todo_box.is_none());
    assert_eq!(app.sel.as_deref(), Some(LOGIN));
    // Its session gone, another there: its project, and why.
    app.set_native(vec![native(&f.repo, "ff00ff00", "s-2", "other")]);
    enter(&mut app, "/todo");
    assert!(shown(&app).contains("shop › fix the login"), "its name is kept");
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.sel, Some(head));
    assert!(shown(&app).contains("fix the login is no longer there"));
}

#[tokio::test]
async fn a_session_carried_on_as_another_keeps_its_to_dos_and_one_removed_leaves_them() {
    let f = fixture();
    let mut app = list(&f);
    enter(&mut app, "/todo look again");
    let next = "n:claude:ee99ee99";
    let rows = |app: &mut App| app.set_native(vec![native(&f.repo, "ee99ee99", "s-9", "fix the login")]);
    app.done(super::app::Done {
        carried: Some((LOGIN.into(), next.into())),
        ..super::app::Done::said("")
    });
    rows(&mut app);
    assert_eq!(app.rows[0].todo.as_ref().map(|t| t.open), Some(1));
    app.done(super::app::Done {
        forget: Some(next.into()),
        ..super::app::Done::said("")
    });
    rows(&mut app);
    assert_eq!(app.rows[0].todo, None, "one of the same key is another session");
    assert_eq!(texts(&f), ["look again"]);
}

#[tokio::test]
async fn a_click_on_its_box_ticks_it_off_and_a_long_one_is_said_whole() {
    let f = fixture();
    let mut app = list(&f);
    let long = "check with the payments people whether the invoice job may run twice in one night";
    enter(&mut app, &format!("/todo {long}"));
    enter(&mut app, "/todo");
    let s = shown(&app);
    assert!(s.contains(long), "{s}");
    let y = s
        .lines()
        .position(|l| l.contains("☐ check") && l.contains("shop ›"))
        .unwrap();
    let x = s.lines().nth(y).unwrap().chars().position(|c| c == '☐').unwrap();
    app.mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: x as u16,
        row: y as u16,
        modifiers: KeyModifiers::NONE,
    });
    assert!(items(&f)[0].done.is_some());
}

#[tokio::test]
async fn a_file_that_does_not_read_is_said_and_left_alone() {
    let f = fixture();
    let mut app = list(&f);
    std::fs::write(f.home.todo_json(), "{ mine").unwrap();
    enter(&mut app, "/todo merge");
    assert!(shown(&app).contains("not kept: todo.json"));
    enter(&mut app, "/todo");
    assert!(shown(&app).contains("todo.json does not read"));
    assert_eq!(std::fs::read_to_string(f.home.todo_json()).unwrap(), "{ mine");
}
