//! Markdown changed in a session's own worktree since you read it: the row's
//! `▤ README.md · changed` / `▤ N md changed`, what opens it, and the picker
//! putting it first with a `•`. Over a temp home and temp git repositories
//! (a main checkout and a linked worktree): nothing is run but git.

use super::App;
use crate::sources::{NativeRow, NativeState};
use crate::store::wrote::{self, Wrote};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use jiff::{SignedDuration, Timestamp};
use rl_core::Home;
use rl_core::state::RunState;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Fixture {
    _tmp: tempfile::TempDir,
    home: Home,
    /// The project's main checkout.
    main: PathBuf,
    /// A linked worktree of it.
    wt: PathBuf,
}

/// The session in the worktree, and one in the main checkout.
const WT: &str = "n:claude:ab12";
const MAIN: &str = "n:claude:cd34";

fn git_in(dir: &Path, args: &[&str]) {
    let st = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(st.success(), "git {args:?}");
}

fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let home = Home::at(root.join("relay"));
    home.ensure_store().unwrap();
    std::fs::write(home.config_json(), r#"{"badges": []}"#).unwrap();
    let main = root.join("shop");
    std::fs::create_dir_all(main.join("docs")).unwrap();
    git_in(&main, &["init", "-q", "-b", "trunk"]);
    git_in(&main, &["config", "user.email", "t@example.com"]);
    git_in(&main, &["config", "user.name", "t"]);
    git_in(&main, &["config", "commit.gpgsign", "false"]);
    std::fs::write(main.join("README.md"), "# Shop\n").unwrap();
    std::fs::write(main.join("docs/notes.md"), "# Notes\n").unwrap();
    std::fs::write(main.join("main.rs"), "fn main() {}\n").unwrap();
    git_in(&main, &["add", "."]);
    git_in(&main, &["commit", "-q", "-m", "one"]);
    let wt = root.join("shop-login");
    git_in(&main, &["worktree", "add", "-q", "-b", "login", wt.to_str().unwrap()]);
    Fixture {
        _tmp: tmp,
        home,
        main,
        wt,
    }
}

/// One of Claude's own sessions, idle lately.
fn session(id: &str, name: &str, cwd: &Path) -> NativeRow {
    let at = Timestamp::now() - SignedDuration::from_mins(2);
    NativeRow {
        harness: "claude".into(),
        id: id.into(),
        elsewhere: false,
        session_id: format!("s-{id}"),
        name: name.into(),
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

fn list(f: &Fixture) -> App {
    let mut app = App::new(f.home.clone()).unwrap();
    app.set_native(vec![
        session("ab12", "fix the login", &f.wt),
        session("cd34", "tidy the docs", &f.main),
    ]);
    app.select(Some(WT.into()));
    app
}

/// A sweep of the sessions' worktrees, as the list does off its thread,
/// then the rows read again.
fn swept(app: &mut App) {
    let (sweeps, sessions) = app.to_sweep();
    sweeps.sweep(&sessions);
    app.sweep_now = false;
    app.reload();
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

fn row_of(app: &App, name: &str) -> String {
    let s = shown(app);
    s.lines()
        .find(|l| l.contains(name))
        .unwrap_or_else(|| panic!("no {name}:\n{s}"))
        .to_string()
}

fn press(app: &mut App, code: KeyCode) {
    app.key(KeyEvent::from(code));
}

fn ctrl(app: &mut App, c: char) {
    app.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
}

/// A click on the row's tag, where it is drawn on a screen this wide.
fn click_tag(app: &mut App, w: u16, tag: &str) {
    let s = screen(app, w, 30);
    let (y, line) = s.iter().enumerate().find(|(_, l)| l.contains(tag)).expect(tag);
    let x = line[..line.find(tag).unwrap()].chars().count() as u16;
    app.mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: x + 1,
        row: y as u16,
        modifiers: KeyModifiers::NONE,
    });
}

fn touch_later(p: &Path, secs: i64) {
    std::fs::File::options()
        .write(true)
        .open(p)
        .unwrap()
        .set_modified((Timestamp::now() + SignedDuration::from_secs(secs)).into())
        .unwrap();
}

#[tokio::test]
async fn markdown_changed_in_a_sessions_worktree_tags_its_row_until_you_read_it() {
    let f = fixture();
    let readme = f.wt.join("README.md");
    std::fs::write(&readme, "# Shop\n\nNow with a login.\n").unwrap();
    // Changed in the main checkout too: shared, so no row says so.
    std::fs::write(f.main.join("README.md"), "# Shop, tidied\n").unwrap();
    std::fs::write(f.wt.join("main.rs"), "fn main() { login() }\n").unwrap();
    let mut app = list(&f);
    swept(&mut app);
    let row = row_of(&app, "fix the login");
    assert!(row.contains("▤ README.md · changed"), "{row}");
    assert!(!row_of(&app, "tidy the docs").contains('▤'), "{}", shown(&app));
    // It never wants you.
    assert!(!app.title().contains("need"), "{}", app.title());
    // Narrower, it counts.
    let s = screen(&app, 100, 30).join("\n");
    assert!(
        s.contains("▤ 1 md changed") && !s.contains("README.md · changed"),
        "{s}"
    );
    // A click opens it; reading it clears the hint at once.
    click_tag(&mut app, 120, "▤ README.md");
    let r = app.reader.as_ref().expect("the reader");
    assert_eq!(r.path, readme);
    assert_eq!(r.target.as_deref(), Some(WT));
    press(&mut app, KeyCode::Esc);
    assert!(app.reader.is_none());
    assert!(app.sweep_now, "closing asks its worktree again at once");
    assert!(!row_of(&app, "fix the login").contains('▤'), "{}", shown(&app));
    swept(&mut app);
    assert!(!row_of(&app, "fix the login").contains('▤'), "read as it stands");
    // Changed after you read it: it counts again (asked at once, the close
    // having asked for it).
    std::fs::write(&readme, "# Shop\n\nNow with a login, and a logout.\n").unwrap();
    touch_later(&readme, 5);
    let (sweeps, _) = app.to_sweep();
    sweeps.refresh(crate::docs::sweep::checkout_of(&f.wt).unwrap());
    swept(&mut app);
    assert!(
        row_of(&app, "fix the login").contains("▤ README.md · changed"),
        "{}",
        shown(&app)
    );
}

#[tokio::test]
async fn several_changed_count_and_open_the_picker_with_them_first_and_dotted() {
    let f = fixture();
    std::fs::write(f.wt.join("README.md"), "# Shop\n\nLogin.\n").unwrap();
    std::fs::create_dir_all(f.wt.join("docs/login")).unwrap();
    std::fs::write(f.wt.join("docs/login/flow.md"), "# Flow\n").unwrap();
    touch_later(&f.wt.join("docs/login/flow.md"), 2);
    let mut app = list(&f);
    swept(&mut app);
    let row = row_of(&app, "fix the login");
    assert!(row.contains("▤ 2 md changed"), "{row}");
    click_tag(&mut app, 120, "▤ 2 md changed");
    assert!(app.reader.is_none());
    assert!(app.picker.is_some(), "several: the picker");
    app.pick_wait().await;
    let s = shown(&app);
    let (flow, readme, notes) = (
        s.find("• flow.md").unwrap_or_else(|| panic!("{s}")),
        s.find("• README.md").unwrap_or_else(|| panic!("{s}")),
        s.find("  notes.md").unwrap_or_else(|| panic!("{s}")),
    );
    assert!(flow < readme && readme < notes, "newest first, the rest after: {s}");
    assert!(!s.contains("• notes.md"), "{s}");
    // Read one: the other is named.
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.reader.as_ref().unwrap().path, f.wt.join("docs/login/flow.md"));
    press(&mut app, KeyCode::Esc);
    assert!(
        row_of(&app, "fix the login").contains("▤ README.md · changed"),
        "{}",
        shown(&app)
    );
}

#[tokio::test]
async fn a_plan_to_read_keeps_the_tag_a_quiet_one_gives_way_and_what_it_wrote_leads_the_picker() {
    let f = fixture();
    std::fs::write(f.wt.join("README.md"), "# Shop\n\nLogin.\n").unwrap();
    std::fs::write(f.wt.join("PLAN.md"), "# The plan\n").unwrap();
    let to = wrote::path(&f.home, "claude", "s-ab12").unwrap();
    wrote::record(
        &to,
        Wrote {
            path: f.wt.join("PLAN.md"),
            at: Timestamp::now(),
            shown: false,
            note: None,
        },
    )
    .unwrap();
    let mut app = list(&f);
    swept(&mut app);
    let row = row_of(&app, "fix the login");
    assert!(row.contains("▤ plan · read me") && !row.contains("changed"), "{row}");
    ctrl(&mut app, 'p');
    app.pick_wait().await;
    let s = shown(&app);
    let (plan, readme) = (
        s.find("▤ plan    • PLAN.md").unwrap_or_else(|| panic!("{s}")),
        s.find("● changed • README.md").unwrap_or_else(|| panic!("{s}")),
    );
    assert!(plan < readme, "{s}");
    // The plan read, quiet: what changed unread is what the tag says, and
    // the plan again once that is read too.
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.reader.as_ref().unwrap().path, f.wt.join("PLAN.md"));
    press(&mut app, KeyCode::Esc);
    let row = row_of(&app, "fix the login");
    assert!(row.contains("▤ README.md · changed"), "{row}");
    click_tag(&mut app, 120, "▤ README.md");
    press(&mut app, KeyCode::Esc);
    let row = row_of(&app, "fix the login");
    assert!(row.contains("▤ plan ") && !row.contains("changed"), "{row}");
}

#[tokio::test]
async fn git_says_whose_a_file_is_only_in_a_sessions_own_worktree() {
    let f = fixture();
    let codex = |id: &str, name: &str, cwd: &Path| NativeRow {
        harness: "codex".into(),
        ..session(id, name, cwd)
    };
    std::fs::write(f.wt.join("NOTES.md"), "# Login notes\n").unwrap();
    std::fs::write(f.main.join("TODO.md"), "# Tidy\n").unwrap();
    let mut app = App::new(f.home.clone()).unwrap();
    app.set_native(vec![
        codex("ab12", "fix the login", &f.wt),
        codex("cd34", "tidy the docs", &f.main),
    ]);
    swept(&mut app);
    // Its hooks tell nothing: in its worktree, what changed since it
    // started is its own.
    let docs = |key: &str| app.rows.iter().find(|r| r.key == key).and_then(|r| r.docs.clone());
    let wt = docs("n:codex:ab12").expect("the worktree's session");
    assert_eq!(
        wt.files.iter().map(|f| f.path.clone()).collect::<Vec<_>>(),
        [f.wt.join("NOTES.md")]
    );
    // The main checkout is shared: git is not asked of it, nothing is its.
    assert!(docs("n:codex:cd34").is_none(), "{:?}", docs("n:codex:cd34"));
    assert_eq!(
        app.sweeps.changed().into_keys().collect::<Vec<_>>(),
        std::slice::from_ref(&f.wt),
        "only the worktree asked"
    );
}

#[tokio::test]
async fn a_session_in_the_main_checkout_gets_no_hint_from_git() {
    let f = fixture();
    std::fs::write(f.main.join("README.md"), "# Shop, tidied\n").unwrap();
    let mut app = list(&f);
    swept(&mut app);
    let main = app.rows.iter().find(|r| r.key == MAIN).unwrap();
    assert!(main.docs.is_none(), "{:?}", main.docs);
}

#[test]
fn one_sweep_asks_each_worktree_once_whoever_is_in_it_and_not_again_till_due() {
    let f = fixture();
    std::fs::write(f.wt.join("README.md"), "# Shop\n\nLogin.\n").unwrap();
    let sweeps = crate::docs::sweep::Sweeps::default();
    let sessions = [(f.wt.clone(), false), (f.wt.join("docs"), true), (f.main.clone(), true)];
    assert!(sweeps.sweep(&sessions), "something new");
    let got = sweeps.changed();
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(
        got[&f.wt].iter().map(|(p, _)| p.clone()).collect::<Vec<_>>(),
        [f.wt.join("README.md")]
    );
    // Active (one of the two is): not due again for 10 s.
    let roots = [(f.wt.clone(), true)].into_iter().collect();
    assert!(sweeps.due(&roots, std::time::Instant::now()).is_empty());
    std::fs::write(f.wt.join("NEW.md"), "x").unwrap();
    assert!(!sweeps.sweep(&sessions), "not asked again so soon");
    sweeps.refresh(f.wt.clone());
    assert_eq!(
        sweeps.due(&roots, std::time::Instant::now()),
        std::slice::from_ref(&f.wt)
    );
    assert!(sweeps.sweep(&sessions), "asked at once once refreshed");
    assert_eq!(sweeps.changed()[&f.wt].len(), 2);
}
