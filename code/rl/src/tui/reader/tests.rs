//! The reader as drawn on a test terminal, driven by keys and the mouse,
//! over a temp home: nothing is run, nothing is opened.

use crate::sources::{NativeRow, NativeState};
use crate::store::{mail, notes};
use crate::tui::App;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use jiff::{SignedDuration, Timestamp};
use rl_core::Home;
use rl_core::state::RunState;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

struct Fixture {
    _tmp: tempfile::TempDir,
    home: Home,
    repo: PathBuf,
}

fn doc() -> String {
    let mut s = String::from(
        "# Plan\n\nPre-warmed attach: when the cursor rests on a row, start the attach. See [the docs](https://example.com/docs).\n\n## Steps\n\n- only Claude rows\n- drop on move\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```rust\nfn main() {}\n```\n\n## More\n\n",
    );
    for i in 1..=40 {
        s.push_str(&format!("Para {i} says a little.\n\n"));
    }
    s
}

fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let home = Home::at(root.join("relay"));
    home.ensure_store().unwrap();
    std::fs::write(home.config_json(), r#"{"badges": []}"#).unwrap();
    let repo = root.join("shop");
    std::fs::create_dir_all(repo.join("docs")).unwrap();
    std::fs::write(repo.join("docs/plan.md"), doc()).unwrap();
    Fixture { _tmp: tmp, home, repo }
}

fn waiting(cwd: &Path) -> NativeRow {
    let at = Timestamp::now() - SignedDuration::from_mins(2);
    NativeRow {
        harness: "claude".into(),
        id: "ab12cd34".into(),
        elsewhere: false,
        session_id: "s-1".into(),
        name: "fix the login".into(),
        cwd: cwd.to_path_buf(),
        state: NativeState {
            words: "needs input".into(),
            state: RunState::NeedsInput,
        },
        summary: None,
        started: Some(at),
        ended: None,
        at: Some(at),
        pr: None,
        color: None,
    }
}

/// The list over the fixture, its one row under the cursor, no harness to
/// tell of mail.
fn list(f: &Fixture) -> App {
    let mut app = App::new(f.home.clone()).unwrap();
    app.started_in = f.repo.clone();
    app.set_native(vec![waiting(&f.repo)]);
    app.harnesses = |_| None;
    app
}

/// The list with `docs/plan.md` open, links going to `opened`.
fn opened(f: &Fixture) -> (App, Arc<Mutex<Vec<String>>>) {
    let mut app = list(f);
    typed(&mut app, "/open docs/plan.md");
    press(&mut app, KeyCode::Enter);
    let urls = Arc::new(Mutex::new(Vec::new()));
    let seen = urls.clone();
    app.reader.as_mut().expect("open").opener = Box::new(move |u| {
        seen.lock().unwrap().push(u.to_string());
        Ok(())
    });
    // Drawn once, so the pane knows its size.
    screen(&app, 100, 30);
    (app, urls)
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
    screen(app, 100, 30).join("\n")
}

fn press(app: &mut App, code: KeyCode) {
    app.key(KeyEvent::from(code));
}

fn typed(app: &mut App, text: &str) {
    for c in text.chars() {
        press(app, KeyCode::Char(c));
    }
}

/// Where `text` is on the screen: its column and row.
fn find(app: &App, text: &str) -> (u16, u16) {
    let s = screen(app, 100, 30);
    for (y, l) in s.iter().enumerate() {
        if let Some(i) = l.find(text) {
            return (l[..i].chars().count() as u16, y as u16);
        }
    }
    panic!("{text:?} is not on the screen:\n{}", s.join("\n"));
}

fn mouse(app: &mut App, kind: MouseEventKind, column: u16, row: u16, modifiers: KeyModifiers) {
    app.mouse(MouseEvent {
        kind,
        column,
        row,
        modifiers,
    });
}

fn click(app: &mut App, (column, row): (u16, u16)) {
    mouse(
        app,
        MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        KeyModifiers::NONE,
    );
    mouse(
        app,
        MouseEventKind::Up(MouseButton::Left),
        column,
        row,
        KeyModifiers::NONE,
    );
}

fn top(app: &App) -> usize {
    app.reader.as_ref().unwrap().top
}

fn the_notes(f: &Fixture) -> Vec<notes::Note> {
    let doc = f.repo.join("docs/plan.md");
    notes::load(&f.home, &doc).unwrap()
}

#[tokio::test]
async fn open_shows_the_file_beside_the_rail_and_esc_goes_back() {
    let f = fixture();
    let (mut app, _) = opened(&f);
    let s = shown(&app);
    assert!(s.contains("docs/plan.md · fix the login"), "{s}");
    assert!(s.contains("Plan") && s.contains("══"), "{s}");
    assert!(s.contains("Pre-warmed attach"), "{s}");
    // The rail: the project in one quiet line, the row by its glyph and
    // name, the target marked.
    let rows = screen(&app, 100, 30);
    assert!(rows[0].starts_with("shop "), "{s}");
    assert!(rows[1].starts_with("▸") && rows[1].contains(" fix the login"), "{s}");
    assert!(s.contains("fix the login"), "{s}");
    // The rail goes on a narrow terminal.
    let narrow = screen(&app, 60, 24);
    assert!(narrow[0].starts_with("docs/plan.md"), "{}", narrow.join("\n"));
    assert!(!narrow.join("\n").contains('▸'));
    press(&mut app, KeyCode::Esc);
    assert!(app.reader.is_none());
    assert!(shown(&app).contains("needs input"), "the list again");
}

#[tokio::test]
async fn open_says_why_where_there_is_no_such_file() {
    let f = fixture();
    let mut app = list(&f);
    typed(&mut app, "/open docs/nope.md");
    press(&mut app, KeyCode::Enter);
    assert!(app.reader.is_none());
    assert_eq!(app.flashing(), Some("no such file: docs/nope.md"));
    typed(&mut app, "/open docs");
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.flashing(), Some("docs is a folder · /open takes a file"));
}

#[tokio::test]
async fn keys_scroll_page_jump_to_headings_through_the_outline_and_find() {
    let f = fixture();
    let (mut app, _) = opened(&f);
    press(&mut app, KeyCode::Char('j'));
    assert_eq!(top(&app), 1);
    press(&mut app, KeyCode::Char('G'));
    let bottom = top(&app);
    assert!(bottom > 30, "{bottom}");
    press(&mut app, KeyCode::Char('g'));
    assert_eq!(top(&app), 0);
    press(&mut app, KeyCode::Char(' '));
    assert!(top(&app) > 20, "a page");
    press(&mut app, KeyCode::Char('b'));
    assert_eq!(top(&app), 0);
    app.key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
    assert!(top(&app) > 5);
    press(&mut app, KeyCode::Char('g'));
    assert_eq!(find(&app, "Plan").1, 1, "the first heading on top");
    press(&mut app, KeyCode::Char(']'));
    assert_eq!(find(&app, "Steps").1, 1, "the next heading on top");
    press(&mut app, KeyCode::Char('['));
    assert_eq!(top(&app), 0);
    press(&mut app, KeyCode::Char('o'));
    assert!(shown(&app).contains("┌ outline "));
    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Enter);
    assert!(app.reader.as_ref().unwrap().outline.is_none());
    assert_eq!(find(&app, "More").1, 1, "the outline went there");
    press(&mut app, KeyCode::Char('g'));
    press(&mut app, KeyCode::Char('/'));
    typed(&mut app, "para 30");
    press(&mut app, KeyCode::Enter);
    let (_, y) = find(&app, "Para 30 says");
    assert!((1..28).contains(&y), "found in sight");
    press(&mut app, KeyCode::Char('n'));
    assert!(shown(&app).contains("Para 30"), "the only one: round again");
    press(&mut app, KeyCode::Esc);
    assert!(
        app.reader.as_ref().unwrap().find.is_none(),
        "esc lets go of the find first"
    );
    press(&mut app, KeyCode::Char('q'));
    assert!(app.reader.is_none());
}

#[tokio::test]
async fn a_note_on_blocks_picked_by_keys_is_kept_shown_edited_and_deleted() {
    let f = fixture();
    let (mut app, _) = opened(&f);
    press(&mut app, KeyCode::Char('c'));
    assert!(app.flashing().unwrap().contains("v or a click"));
    press(&mut app, KeyCode::Char('v'));
    press(&mut app, KeyCode::Char('j'));
    let sel = app.reader.as_ref().unwrap().sel.unwrap();
    assert_eq!(sel.blocks(), (0, 1), "the heading and the paragraph after it");
    press(&mut app, KeyCode::Char('c'));
    typed(&mut app, "tighten");
    app.key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL));
    typed(&mut app, "this");
    assert!(shown(&app).contains("┊ you: tighten"), "{}", shown(&app));
    press(&mut app, KeyCode::Enter);
    let n = the_notes(&f);
    assert_eq!(n.len(), 1);
    assert_eq!(n[0].text, "tighten\nthis");
    assert_eq!(n[0].state, notes::State::Draft);
    assert_eq!(n[0].lines, (1, 3));
    assert!(n[0].quote.starts_with("# Plan\n\nPre-warmed"));
    let s = shown(&app);
    assert!(s.contains("┊ you: tighten") && s.contains("┊      this"), "{s}");
    assert!(s.contains("1 note · 1 to send"), "{s}");
    assert_eq!(app.flashing(), Some("note kept · s sends the drafts"));
    // `e` changes it.
    press(&mut app, KeyCode::Char('e'));
    typed(&mut app, "!");
    press(&mut app, KeyCode::Enter);
    assert_eq!(the_notes(&f)[0].text, "tighten\nthis!");
    press(&mut app, KeyCode::Char('x'));
    assert!(the_notes(&f).is_empty());
    assert_eq!(app.flashing(), Some("note deleted"));
}

#[tokio::test]
async fn s_mails_the_drafts_to_the_target_from_you_and_marks_them_sent() {
    let f = fixture();
    let (mut app, _) = opened(&f);
    press(&mut app, KeyCode::Char('v'));
    press(&mut app, KeyCode::Char('c'));
    typed(&mut app, "rename it");
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('s'));
    app.finish().await;
    let got = mail::waiting(&f.home, "s-1");
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].from, "you");
    let id = &the_notes(&f)[0].id;
    assert_eq!(
        got[0].text,
        format!(
            "Notes on docs/plan.md (1), from the reader in Relay:\n\n1. line 1\n   > # Plan\n   rename it\n\nChange the file as you see fit. If you have Relay's tools, call `resolve(id, reply?)` for each note (ids: {id})."
        )
    );
    let n = &the_notes(&f)[0];
    assert_eq!(n.state, notes::State::Sent);
    assert_eq!(n.sent_to.as_deref(), Some("fix the login"));
    assert_eq!(app.flashing(), Some("sent 1 note to fix the login"));
    assert!(shown(&app).contains("rename it  ✓ sent"));
    press(&mut app, KeyCode::Char('s'));
    assert!(app.flashing().unwrap().starts_with("no drafts to send"));
    // Resolved by an agent: the reader shows its reply once it looks.
    notes::resolve(&f.home, id, Some("renamed"), "claude").unwrap();
    app.reader_look();
    let s = shown(&app);
    assert!(s.contains("✓ resolved") && s.contains("┊ claude: renamed"), "{s}");
}

#[tokio::test]
async fn with_no_session_picked_s_says_to_pick_one_in_the_rail() {
    let f = fixture();
    let mut app = list(&f);
    // The cursor on the project's header.
    press(&mut app, KeyCode::Up);
    typed(&mut app, "/open docs/plan.md");
    press(&mut app, KeyCode::Enter);
    screen(&app, 100, 30);
    assert!(shown(&app).contains("no session picked"));
    press(&mut app, KeyCode::Char('v'));
    press(&mut app, KeyCode::Char('c'));
    typed(&mut app, "x");
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('s'));
    assert!(
        app.flashing().unwrap().contains("tab to the rail"),
        "{:?}",
        app.flashing()
    );
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Enter);
    assert!(
        app.flashing().unwrap().contains("pick a session"),
        "the header is no session"
    );
    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.flashing(), Some("notes go to fix the login · s sends them"));
    assert!(shown(&app).contains("docs/plan.md · fix the login"));
    press(&mut app, KeyCode::Tab);
    assert_eq!(app.reader.as_ref().unwrap().focus, super::Focus::File);
}

#[tokio::test]
async fn the_mouse_opens_links_picks_a_block_or_a_phrase_and_scrolls() {
    let f = fixture();
    let (mut app, urls) = opened(&f);
    // The link is wrapped: its second word is on the next line.
    let link = find(&app, "docs.");
    click(&mut app, link);
    assert_eq!(*urls.lock().unwrap(), ["https://example.com/docs"]);
    assert_eq!(app.flashing(), Some("opened https://example.com/docs"));
    // A click picks the block; a drag within it a phrase.
    let (x, y) = find(&app, "cursor rests");
    click(&mut app, (x, y));
    let r = app.reader.as_ref().unwrap();
    assert_eq!(r.sel.unwrap().blocks(), (1, 1));
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        x,
        y,
        KeyModifiers::NONE,
    );
    mouse(
        &mut app,
        MouseEventKind::Drag(MouseButton::Left),
        x + 5,
        y,
        KeyModifiers::NONE,
    );
    mouse(
        &mut app,
        MouseEventKind::Up(MouseButton::Left),
        x + 5,
        y,
        KeyModifiers::NONE,
    );
    assert_eq!(app.flashing(), Some("c writes a note on it"));
    press(&mut app, KeyCode::Char('c'));
    typed(&mut app, "which cursor?");
    press(&mut app, KeyCode::Enter);
    let n = &the_notes(&f)[0];
    assert!(n.phrase);
    assert_eq!(n.quote, "cursor");
    // Shift-click takes the blocks to the one clicked.
    let steps = find(&app, "Steps");
    click(&mut app, steps);
    let (sx, sy) = find(&app, "only Claude");
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        sx,
        sy,
        KeyModifiers::SHIFT,
    );
    assert_eq!(app.reader.as_ref().unwrap().sel.unwrap().blocks(), (2, 3));
    // The wheel scrolls the file three rows a notch.
    mouse(&mut app, MouseEventKind::ScrollDown, 50, 10, KeyModifiers::NONE);
    assert_eq!(top(&app), 3);
    mouse(&mut app, MouseEventKind::ScrollUp, 50, 10, KeyModifiers::NONE);
    assert_eq!(top(&app), 0);
}

#[tokio::test]
async fn the_scrollbar_jumps_drags_and_takes_you_to_a_note() {
    let f = fixture();
    let (mut app, _) = opened(&f);
    let bar = app.reader.as_ref().unwrap().hit.borrow().bar;
    // The track's foot: the end.
    click(&mut app, (bar.x, bar.y + bar.height - 1));
    let end = top(&app);
    assert!(end > 30, "{end}");
    // The thumb, dragged to the top.
    let (start, _) = super::view::thumb(app.reader.as_ref().unwrap().rows().len(), bar.height as usize, end);
    let y = bar.y + start as u16;
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        bar.x,
        y,
        KeyModifiers::NONE,
    );
    mouse(
        &mut app,
        MouseEventKind::Drag(MouseButton::Left),
        bar.x,
        bar.y,
        KeyModifiers::NONE,
    );
    mouse(
        &mut app,
        MouseEventKind::Up(MouseButton::Left),
        bar.x,
        bar.y,
        KeyModifiers::NONE,
    );
    assert_eq!(top(&app), 0);
    // A note far down is marked on the track; a click on the mark goes there.
    press(&mut app, KeyCode::Char('G'));
    press(&mut app, KeyCode::Char('v'));
    press(&mut app, KeyCode::Char('c'));
    typed(&mut app, "the end");
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('g'));
    screen(&app, 100, 30);
    let s = screen(&app, 100, 30);
    let mark = s.iter().position(|l| l.ends_with('◆')).expect("a mark on the track");
    click(&mut app, (bar.x, mark as u16));
    assert!(shown(&app).contains("┊ you: the end"), "{}", shown(&app));
}

#[tokio::test]
async fn the_rail_is_clicked_to_pick_a_row_and_again_to_send_to_it() {
    let f = fixture();
    let mut app = list(&f);
    press(&mut app, KeyCode::Up);
    typed(&mut app, "/open docs/plan.md");
    press(&mut app, KeyCode::Enter);
    let (x, y) = find(&app, "fix the login");
    click(&mut app, (x, y));
    let r = app.reader.as_ref().unwrap();
    assert_eq!(r.focus, super::Focus::Rail);
    assert_eq!(r.rail_sel.as_deref(), Some("n:claude:ab12cd34"));
    assert!(r.target.is_none());
    click(&mut app, (x, y));
    assert_eq!(
        app.reader.as_ref().unwrap().target.as_deref(),
        Some("n:claude:ab12cd34")
    );
}

#[tokio::test]
async fn a_change_on_disk_is_read_again_the_view_kept_on_its_block_and_a_lost_note_orphaned() {
    let f = fixture();
    let (mut app, _) = opened(&f);
    // A note on the second step.
    let step = find(&app, "drop on move");
    click(&mut app, step);
    press(&mut app, KeyCode::Char('c'));
    typed(&mut app, "why?");
    press(&mut app, KeyCode::Enter);
    assert_eq!(the_notes(&f)[0].quote, "drop on move");
    press(&mut app, KeyCode::Char(']'));
    assert_eq!(find(&app, "Steps").1, 1);
    // Two paragraphs come above it, and the step goes.
    let path = f.repo.join("docs/plan.md");
    let edited = doc()
        .replace("# Plan\n", "# Plan\n\nNew one.\n\nAnd another.\n")
        .replace("- drop on move\n", "");
    std::fs::write(&path, edited).unwrap();
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(later)
        .unwrap();
    app.reader_look();
    let s = shown(&app);
    assert_eq!(find(&app, "Steps").1, 1, "still on the heading it was on:\n{s}");
    press(&mut app, KeyCode::Char('g'));
    let s = shown(&app);
    assert!(s.contains("1 note whose text is gone from the file:"), "{s}");
    assert!(s.contains("┊ on “drop on move”"), "{s}");
}

fn git(dir: &Path, args: &[&str]) {
    let st = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .status()
        .unwrap();
    assert!(st.success());
}

/// The fixture's project as a git checkout: the plan committed and since
/// changed, a README new.
fn checkout(f: &Fixture) {
    git(&f.repo, &["init", "-q", "-b", "trunk"]);
    git(&f.repo, &["config", "user.email", "t@example.com"]);
    git(&f.repo, &["config", "user.name", "t"]);
    git(&f.repo, &["config", "commit.gpgsign", "false"]);
    std::fs::write(f.repo.join("old.md"), "# Old\n").unwrap();
    git(&f.repo, &["add", "."]);
    git(&f.repo, &["commit", "-q", "-m", "one"]);
    std::fs::write(f.repo.join("docs/plan.md"), doc() + "\nMore.\n").unwrap();
    std::fs::write(f.repo.join("README.md"), "# Read me\n").unwrap();
}

#[tokio::test]
async fn ctrl_p_picks_from_the_projects_markdown_changed_and_new_first_and_enter_reads_it() {
    let f = fixture();
    checkout(&f);
    let mut app = list(&f);
    app.key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL));
    assert!(shown(&app).contains("looking…"));
    app.pick_wait().await;
    let s = shown(&app);
    assert!(s.contains("open · shop"), "{s}");
    let changed = find(&app, "● changed").1;
    let new = find(&app, "● new").1;
    let old = find(&app, "old.md").1;
    assert!(changed < new && new < old, "{s}");
    assert!(s.lines().nth(changed as usize).unwrap().contains("docs/plan.md"), "{s}");
    // Typing filters: the letters in order, case aside.
    typed(&mut app, "RDM");
    let s = shown(&app);
    assert!(s.contains("README.md") && !s.contains("old.md"), "{s}");
    press(&mut app, KeyCode::Enter);
    assert!(app.picker.is_none());
    let r = app.reader.as_ref().expect("the reader");
    assert_eq!(r.shown_path, "README.md");
    assert_eq!(
        r.target.as_deref(),
        Some("n:claude:ab12cd34"),
        "notes go to the row it was opened on"
    );
}

#[tokio::test]
async fn bare_open_opens_the_picker_a_click_reads_and_esc_goes_back() {
    let f = fixture();
    checkout(&f);
    let mut app = list(&f);
    typed(&mut app, "/open");
    press(&mut app, KeyCode::Enter);
    assert!(app.picker.is_some());
    app.pick_wait().await;
    press(&mut app, KeyCode::Esc);
    assert!(app.picker.is_none() && app.reader.is_none());
    typed(&mut app, "/open");
    press(&mut app, KeyCode::Enter);
    app.pick_wait().await;
    press(&mut app, KeyCode::Down);
    assert_eq!(app.picker.as_ref().unwrap().at, 1);
    let at = find(&app, "old.md");
    click(&mut app, at);
    assert_eq!(app.reader.as_ref().expect("the reader").shown_path, "old.md");
}

#[tokio::test]
async fn a_project_without_markdown_says_so() {
    let f = fixture();
    std::fs::remove_file(f.repo.join("docs/plan.md")).unwrap();
    let mut app = list(&f);
    app.key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL));
    app.pick_wait().await;
    assert!(shown(&app).contains("no markdown files in shop"), "{}", shown(&app));
    press(&mut app, KeyCode::Enter);
    assert!(app.reader.is_none(), "nothing to open");
}
