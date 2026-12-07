//! Markdown changed in a session's own worktree, as git says: to read until
//! you read it as it stands — the row's `▤ README.md · read me` / `▤ N to
//! read`, what opens it, `read`, and the picker putting it first. Over a
//! temp home and temp git repositories (a main checkout and a linked
//! worktree): nothing is run but git.

use super::App;
use crate::sources::{NativeRow, NativeState};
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
async fn markdown_changed_in_a_sessions_worktree_is_to_read_until_you_read_it() {
    let f = fixture();
    let readme = f.wt.join("README.md");
    std::fs::write(&readme, "# Shop\n\nNow with a login.\n").unwrap();
    // Changed in the main checkout too: shared, so no row says so.
    std::fs::write(f.main.join("README.md"), "# Shop, tidied\n").unwrap();
    std::fs::write(f.wt.join("main.rs"), "fn main() { login() }\n").unwrap();
    // Ignored: a hidden folder at the top, and a changelog.
    std::fs::create_dir_all(f.wt.join(".claude")).unwrap();
    std::fs::write(f.wt.join(".claude/notes.md"), "# Mine\n").unwrap();
    std::fs::write(f.wt.join("CHANGELOG.md"), "# Changes\n").unwrap();
    let mut app = list(&f);
    swept(&mut app);
    let row = row_of(&app, "fix the login");
    assert!(row.contains("▤ README.md · read me"), "{row}");
    assert!(!row_of(&app, "tidy the docs").contains('▤'), "{}", shown(&app));
    // It wants you.
    assert!(app.title().contains("1 needs you"), "{}", app.title());
    // Narrower, it counts.
    let s = screen(&app, 100, 30).join("\n");
    assert!(s.contains("▤ 1 to read") && !s.contains("README.md · read me"), "{s}");
    // A click opens it; reading it says so at once.
    click_tag(&mut app, 120, "▤ README.md");
    let r = app.reader.as_ref().expect("the reader");
    assert_eq!(r.path, readme);
    assert_eq!(r.target.as_deref(), Some(WT));
    press(&mut app, KeyCode::Esc);
    assert!(app.reader.is_none());
    assert!(app.sweep_now, "closing asks its worktree again at once");
    let quiet = |app: &App| {
        let row = row_of(app, "fix the login");
        row.contains("▤ README.md ") && !row.contains("read me")
    };
    assert!(quiet(&app), "{}", shown(&app));
    assert!(!app.title().contains("need"), "{}", app.title());
    swept(&mut app);
    assert!(quiet(&app), "read as it stands: {}", shown(&app));
    // Changed after you read it: read me again (asked at once, the close
    // having asked for it).
    std::fs::write(&readme, "# Shop\n\nNow with a login, and a logout.\n").unwrap();
    touch_later(&readme, 5);
    let (sweeps, _) = app.to_sweep();
    sweeps.refresh(crate::docs::sweep::checkout_of(&f.wt).unwrap());
    swept(&mut app);
    assert!(
        row_of(&app, "fix the login").contains("▤ README.md · read me"),
        "{}",
        shown(&app)
    );
}

#[tokio::test]
async fn several_unread_count_and_open_the_picker_with_them_first() {
    let f = fixture();
    std::fs::write(f.wt.join("README.md"), "# Shop\n\nLogin.\n").unwrap();
    std::fs::create_dir_all(f.wt.join("docs/login")).unwrap();
    std::fs::write(f.wt.join("docs/login/flow.md"), "# Flow\n").unwrap();
    touch_later(&f.wt.join("docs/login/flow.md"), 2);
    let mut app = list(&f);
    swept(&mut app);
    let row = row_of(&app, "fix the login");
    assert!(row.contains("▤ 2 to read"), "{row}");
    click_tag(&mut app, 120, "▤ 2 to read");
    assert!(app.reader.is_none());
    assert!(app.picker.is_some(), "several: the picker");
    app.pick_wait().await;
    let s = shown(&app);
    let (flow, readme, notes) = (
        s.find("▤ read me   flow.md").unwrap_or_else(|| panic!("{s}")),
        s.find("▤ read me   README.md").unwrap_or_else(|| panic!("{s}")),
        s.find("  notes.md").unwrap_or_else(|| panic!("{s}")),
    );
    assert!(flow < readme && readme < notes, "newest first, the rest after: {s}");
    assert!(!s.contains('•'), "no column of dots: {s}");
    // Read one: the other is named.
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.reader.as_ref().unwrap().path, f.wt.join("docs/login/flow.md"));
    press(&mut app, KeyCode::Esc);
    assert!(
        row_of(&app, "fix the login").contains("▤ README.md · read me"),
        "{}",
        shown(&app)
    );
    // The unread first in the picker, then what it wrote that you read.
    ctrl(&mut app, 'p');
    app.pick_wait().await;
    let s = shown(&app);
    let (readme, flow) = (
        s.find("▤ read me   README.md").unwrap_or_else(|| panic!("{s}")),
        s.find("▤ wrote     flow.md").unwrap_or_else(|| panic!("{s}")),
    );
    assert!(readme < flow, "{s}");
}

#[tokio::test]
async fn read_opens_the_newest_unread_and_once_none_is_the_picker() {
    let f = fixture();
    std::fs::write(f.wt.join("README.md"), "# Shop\n\nLogin.\n").unwrap();
    std::fs::write(f.wt.join("LOGIN.md"), "# Login\n").unwrap();
    touch_later(&f.wt.join("LOGIN.md"), 2);
    let mut app = list(&f);
    swept(&mut app);
    for want in ["LOGIN.md", "README.md"] {
        ctrl(&mut app, ']');
        assert_eq!(app.reader.as_ref().expect("the reader").path, f.wt.join(want));
        press(&mut app, KeyCode::Esc);
    }
    ctrl(&mut app, ']');
    assert!(
        app.reader.is_none() && app.picker.is_some(),
        "nothing unread: the picker"
    );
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

#[tokio::test]
async fn only_what_a_session_wrote_inside_its_project_counts_unless_it_showed_it() {
    let f = fixture();
    let root = f.main.parent().unwrap().to_path_buf();
    // Scratch outside any repository, and a file in another one.
    let tmp = root.join("jobs/633867f8/tmp");
    std::fs::create_dir_all(&tmp).unwrap();
    std::fs::write(tmp.join("body2.md"), "# PR body\n").unwrap();
    std::fs::write(tmp.join("shown.md"), "# Look at this\n").unwrap();
    let other = root.join("elsewhere");
    std::fs::create_dir_all(&other).unwrap();
    git_in(&other, &["init", "-q"]);
    std::fs::write(other.join("THEIRS.md"), "# Not the shop\n").unwrap();
    // Inside the project: its own worktree, and the main checkout.
    std::fs::write(f.wt.join("LOGIN.md"), "# Login\n").unwrap();
    std::fs::write(f.main.join("docs/notes.md"), "# Notes, more\n").unwrap();
    let to = crate::store::wrote::path(&f.home, "claude", "s-ab12").unwrap();
    let hooked = |path: PathBuf, shown: bool| {
        crate::store::wrote::record(
            &to,
            crate::store::wrote::Wrote {
                path,
                at: Timestamp::now(),
                shown,
                note: None,
            },
        )
        .unwrap();
    };
    hooked(tmp.join("body2.md"), false);
    hooked(other.join("THEIRS.md"), false);
    hooked(f.wt.join("LOGIN.md"), false);
    hooked(f.main.join("docs/notes.md"), false);
    hooked(tmp.join("shown.md"), true);
    let mut app = list(&f);
    app.reload();
    let row = app.rows.iter().find(|r| r.key == WT).unwrap();
    let mut got: Vec<PathBuf> = row.docs.iter().flat_map(|d| &d.files).map(|f| f.path.clone()).collect();
    got.sort();
    let mut want = vec![
        f.wt.join("LOGIN.md"),
        f.main.join("docs/notes.md"),
        tmp.join("shown.md"),
    ];
    want.sort();
    assert_eq!(got, want);
    assert!(row_of(&app, "fix the login").contains("▤ 3 to read"), "{}", shown(&app));
    // The picker lists what counts, not the scratch.
    ctrl(&mut app, 'p');
    app.pick_wait().await;
    let s = shown(&app);
    assert!(s.contains("▤ read me   shown.md"), "{s}");
    assert!(s.contains("▤ read me   LOGIN.md"), "{s}");
    assert!(!s.contains("body2.md") && !s.contains("THEIRS.md"), "{s}");
}

#[tokio::test]
async fn a_session_outside_any_repository_counts_only_what_it_showed() {
    let f = fixture();
    let root = f.main.parent().unwrap().to_path_buf();
    let loose = root.join("loose");
    std::fs::create_dir_all(&loose).unwrap();
    std::fs::write(loose.join("draft.md"), "# Draft\n").unwrap();
    std::fs::write(loose.join("plan.md"), "# Plan\n").unwrap();
    let to = crate::store::wrote::path(&f.home, "claude", "s-ef56").unwrap();
    for (name, shown) in [("draft.md", false), ("plan.md", true)] {
        crate::store::wrote::record(
            &to,
            crate::store::wrote::Wrote {
                path: loose.join(name),
                at: Timestamp::now(),
                shown,
                note: None,
            },
        )
        .unwrap();
    }
    let mut app = App::new(f.home.clone()).unwrap();
    app.set_native(vec![session("ef56", "loose ends", &loose)]);
    app.reload();
    let row = app.rows.iter().find(|r| r.key == "n:claude:ef56").unwrap();
    let got: Vec<PathBuf> = row.docs.iter().flat_map(|d| &d.files).map(|f| f.path.clone()).collect();
    assert_eq!(got, [loose.join("plan.md")]);
}

/// A project on `main`, and a worktree whose branch committed two specs.
fn on_a_branch() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let home = Home::at(root.join("relay"));
    home.ensure_store().unwrap();
    std::fs::write(home.config_json(), r#"{"badges": []}"#).unwrap();
    let main = root.join("shop");
    std::fs::create_dir_all(&main).unwrap();
    git_in(&main, &["init", "-q", "-b", "main"]);
    git_in(&main, &["config", "user.email", "t@example.com"]);
    git_in(&main, &["config", "user.name", "t"]);
    git_in(&main, &["config", "commit.gpgsign", "false"]);
    std::fs::write(main.join("README.md"), "# Shop\n").unwrap();
    git_in(&main, &["add", "."]);
    git_in(&main, &["commit", "-q", "-m", "one"]);
    let wt = root.join("shop-login");
    git_in(&main, &["worktree", "add", "-q", "-b", "login", wt.to_str().unwrap()]);
    std::fs::create_dir_all(wt.join("docs")).unwrap();
    std::fs::write(wt.join("docs/a.md"), "# A\n").unwrap();
    std::fs::write(wt.join("docs/spec.md"), "# Spec\n").unwrap();
    git_in(&wt, &["add", "."]);
    git_in(&wt, &["commit", "-q", "-m", "specs"]);
    touch_later(&wt.join("docs/a.md"), -3600);
    touch_later(&wt.join("docs/spec.md"), -60);
    Fixture {
        _tmp: tmp,
        home,
        main,
        wt,
    }
}

#[tokio::test]
async fn what_a_worktrees_branch_committed_is_listed_first_on_branch_but_is_none_to_read() {
    let f = on_a_branch();
    let mut app = list(&f);
    swept(&mut app);
    // Committed, so clean: nothing to read on the row.
    let row = row_of(&app, "fix the login");
    assert!(!row.contains('▤'), "{row}");
    assert!(!app.title().contains("need"), "{}", app.title());
    ctrl(&mut app, 'p');
    app.pick_wait().await;
    let s = shown(&app);
    let (spec, a, readme) = (
        s.find("▤ on branch spec.md").unwrap_or_else(|| panic!("{s}")),
        s.find("▤ on branch a.md").unwrap_or_else(|| panic!("{s}")),
        s.find("README.md").unwrap_or_else(|| panic!("{s}")),
    );
    assert!(spec < a && a < readme, "newest first, the untouched after: {s}");
    assert_eq!(
        app.picker.as_ref().unwrap().cands.as_ref().unwrap()[0].rel,
        "docs/spec.md"
    );
    assert!(!s.contains("▤ on branch README.md"), "{s}");
    press(&mut app, KeyCode::Esc);
    assert!(app.picker.is_none());

    // An older draft, not committed: to read, and first, unread as it is.
    std::fs::write(f.wt.join("docs/draft.md"), "# Draft\n").unwrap();
    touch_later(&f.wt.join("docs/draft.md"), -7200);
    let (sweeps, _) = app.to_sweep();
    sweeps.refresh(crate::docs::sweep::checkout_of(&f.wt).unwrap());
    swept(&mut app);
    let row = row_of(&app, "fix the login");
    assert!(row.contains("▤ draft.md · read me"), "only the draft counts: {row}");
    ctrl(&mut app, 'p');
    app.pick_wait().await;
    let s = shown(&app);
    let (draft, spec) = (
        s.find("▤ read me   draft.md").unwrap_or_else(|| panic!("{s}")),
        s.find("▤ on branch spec.md").unwrap_or_else(|| panic!("{s}")),
    );
    assert!(draft < spec, "unread first: {s}");
    press(&mut app, KeyCode::Esc);

    // A session on main: its checkout is on the default branch, none of its
    // own; the worktree's branch files are listed under the others.
    app.select(Some(MAIN.into()));
    ctrl(&mut app, 'p');
    app.pick_wait().await;
    let s = shown(&app);
    let others = s.find("── other worktrees ──").unwrap_or_else(|| panic!("{s}"));
    let spec = s.find("▤ on branch spec.md").unwrap_or_else(|| panic!("{s}"));
    assert!(others < spec, "{s}");
    assert_eq!(s.matches("▤ on branch").count(), 2, "spec and a, not main's: {s}");
    let line = s.lines().find(|l| l.contains("spec.md")).unwrap();
    assert!(line.contains("⎇ login"), "{line}");
}
