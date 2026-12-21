//! The reader as drawn on a test terminal, driven by keys and the mouse,
//! over a temp home: nothing is run, nothing is opened.

use crate::config::Config;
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

/// Where `text` is on the screen: its column and row; with the reader
/// open, under its header.
fn find(app: &App, text: &str) -> (u16, u16) {
    find_in(app, 100, 30, text)
}

fn find_in(app: &App, w: u16, h: u16, text: &str) -> (u16, u16) {
    let s = screen(app, w, h);
    let from = app.reader.as_ref().map_or(0, |_| body_y(app) as usize);
    for (y, l) in s.iter().enumerate().skip(from) {
        if let Some(i) = l.find(text) {
            return (l[..i].chars().count() as u16, y as u16);
        }
    }
    panic!("{text:?} is not on the screen:\n{}", s.join("\n"));
}

/// The screen's row the reader's text begins on, as last drawn.
fn body_y(app: &App) -> u16 {
    app.reader.as_ref().unwrap().hit.borrow().text.y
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
async fn open_shows_the_file_full_screen_under_its_context_and_esc_goes_back() {
    let f = fixture();
    let (mut app, _) = opened(&f);
    let s = shown(&app);
    let rows = screen(&app, 100, 30);
    // The project and the path; how old the file is (outside git, no more).
    assert!(rows[0].starts_with(" shop › docs/plan.md "), "{s}");
    // Any age in seconds: a slow runner can take a few to get here.
    let age = rows[0].trim_end().rsplit(' ').next().unwrap_or("");
    assert!(
        age.strip_suffix('s')
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())),
        "{s}"
    );
    // Where it was opened from, and who the notes go to.
    assert!(
        rows[1].starts_with(" from fix the login (claude · needs input) · notes → fix the login"),
        "{s}"
    );
    // The heading the top line is under, then a rule.
    assert_eq!(rows[2].trim(), "Plan", "{s}");
    assert!(rows[3].starts_with("────"), "{s}");
    assert!(s.contains("Pre-warmed attach"), "{s}");
    assert!(
        rows[29].starts_with(" j/k scroll · ]/[ heading · o outline · / find"),
        "{s}"
    );
    // The text in the middle of a wide terminal, the scrollbar at its edge.
    let wide = screen(&app, 160, 30);
    let at = wide.iter().find_map(|l| l.find("Pre-warmed")).unwrap();
    assert!(at > 20, "centred:\n{}", wide.join("\n"));
    assert!(wide.iter().skip(4).take(25).any(|l| l.ends_with('┃')));
    // A short terminal drops the headings' line; a narrow one cuts the
    // folder from the left, never wraps.
    let short = screen(&app, 60, 10);
    assert!(short[2].starts_with("─"), "{}", short.join("\n"));
    let narrow = screen(&app, 24, 24);
    assert!(narrow[0].contains("plan.md"), "{}", narrow.join("\n"));
    assert!(narrow[0].contains('…'), "{}", narrow.join("\n"));
    assert!(narrow[1].contains("notes →"), "{}", narrow.join("\n"));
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
    assert_eq!(find(&app, "Plan").1, body_y(&app), "the first heading on top");
    press(&mut app, KeyCode::Char(']'));
    assert_eq!(find(&app, "Steps").1, body_y(&app), "the next heading on top");
    assert_eq!(
        screen(&app, 100, 30)[2].trim(),
        "Plan › Steps",
        "the headings it is under"
    );
    press(&mut app, KeyCode::Char('['));
    assert_eq!(top(&app), 0);
    press(&mut app, KeyCode::Char('o'));
    assert!(shown(&app).contains("┌ outline "));
    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Enter);
    assert!(app.reader.as_ref().unwrap().outline.is_none());
    assert_eq!(find(&app, "More").1, body_y(&app), "the outline went there");
    assert_eq!(screen(&app, 100, 30)[2].trim(), "Plan › More");
    press(&mut app, KeyCode::Char('g'));
    press(&mut app, KeyCode::Char('/'));
    typed(&mut app, "para 30");
    press(&mut app, KeyCode::Enter);
    let (_, y) = find(&app, "Para 30 says");
    assert!((4..29).contains(&y), "found in sight");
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
    assert!(
        s.lines().nth(1).unwrap().trim_end().ends_with("1 note · 1 draft"),
        "{s}"
    );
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
async fn with_no_session_picked_s_offers_the_sessions_and_t_picks_one() {
    let f = fixture();
    let mut app = list(&f);
    // The cursor on the project's header.
    press(&mut app, KeyCode::Up);
    typed(&mut app, "/open docs/plan.md");
    press(&mut app, KeyCode::Enter);
    let rows = screen(&app, 100, 30);
    assert!(
        rows[1].starts_with(" notes → none · t to choose"),
        "nothing to say it came from:\n{}",
        rows.join("\n")
    );
    press(&mut app, KeyCode::Char('v'));
    press(&mut app, KeyCode::Char('c'));
    typed(&mut app, "x");
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('s'));
    assert!(
        app.flashing().unwrap().contains("send the notes to whom?"),
        "{:?}",
        app.flashing()
    );
    // The box: the project, its session by glyph and name.
    let s = shown(&app);
    assert!(s.contains("┌ notes go to "), "{s}");
    assert!(s.contains("│ shop"), "{s}");
    // `esc` cancels; `t` again, a filter that leaves none, then one.
    press(&mut app, KeyCode::Esc);
    assert!(app.reader.as_ref().unwrap().to.is_none());
    assert!(app.reader.is_some(), "only the box shut");
    press(&mut app, KeyCode::Char('t'));
    typed(&mut app, "zzz");
    let s = shown(&app);
    assert!(s.contains("no session matches") && !s.contains("│ shop"), "{s}");
    for _ in 0..3 {
        press(&mut app, KeyCode::Backspace);
    }
    typed(&mut app, "LGN");
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.flashing(), Some("notes go to fix the login · s sends them"));
    let r = app.reader.as_ref().unwrap();
    assert!(r.to.is_none());
    assert_eq!(r.target.as_deref(), Some("n:claude:ab12cd34"));
    assert!(screen(&app, 100, 30)[1].starts_with(" notes → fix the login"));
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
async fn a_click_in_ts_box_picks_a_session_and_one_off_it_shuts_it() {
    let f = fixture();
    let mut app = list(&f);
    press(&mut app, KeyCode::Up);
    typed(&mut app, "/open docs/plan.md");
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('t'));
    // A click on the project's line picks nothing.
    let shop = find(&app, "│ shop");
    click(&mut app, (shop.0 + 2, shop.1));
    assert!(app.reader.as_ref().unwrap().to.is_some());
    // Off the box: shut, nothing picked.
    click(&mut app, (1, 28));
    let r = app.reader.as_ref().unwrap();
    assert!(r.to.is_none() && r.target.is_none());
    press(&mut app, KeyCode::Char('t'));
    let at = find(&app, "fix the login");
    click(&mut app, at);
    let r = app.reader.as_ref().unwrap();
    assert!(r.to.is_none());
    assert_eq!(r.target.as_deref(), Some("n:claude:ab12cd34"));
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
    assert_eq!(find(&app, "Steps").1, body_y(&app));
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
    assert_eq!(
        find(&app, "Steps").1,
        body_y(&app),
        "still on the heading it was on:\n{s}"
    );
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
async fn w_switches_to_the_files_copy_in_another_worktree_and_the_header_names_it() {
    let f = fixture();
    checkout(&f);
    git(&f.repo, &["add", "."]);
    git(&f.repo, &["commit", "-q", "-m", "two"]);
    let wt = f.repo.parent().unwrap().join("shop-wt");
    git(&f.repo, &["worktree", "add", "-q", "-b", "feat", wt.to_str().unwrap()]);
    std::fs::write(wt.join("docs/plan.md"), "# Plan, changed in feat\n").unwrap();
    let mut app = list(&f);
    typed(&mut app, &format!("/open {}", f.repo.join("docs/plan.md").display()));
    press(&mut app, KeyCode::Enter);
    app.git_wait().await;
    let head = screen(&app, 140, 30);
    assert!(head[1].contains("also ⎇ feat · w switch"), "{}", head[1]);
    press(&mut app, KeyCode::Char('w'));
    app.git_wait().await;
    let r = app.reader.as_ref().unwrap();
    assert_eq!(r.path, wt.join("docs/plan.md"));
    let head = screen(&app, 140, 30);
    assert!(head[0].starts_with(" shop ⎇ feat › docs/plan.md"), "{}", head[0]);
    assert!(head[1].contains("also ⎇ trunk"), "{}", head[1]);
    // And back round.
    press(&mut app, KeyCode::Char('w'));
    app.git_wait().await;
    assert_eq!(app.reader.as_ref().unwrap().path, f.repo.join("docs/plan.md"));
}

#[tokio::test]
async fn the_header_says_what_git_says_of_the_file() {
    let f = fixture();
    checkout(&f);
    let mut app = list(&f);
    for (file, says) in [
        ("docs/plan.md", "● changed"),
        ("README.md", "● new"),
        ("old.md", "committed"),
    ] {
        typed(&mut app, &format!("/open {file}"));
        press(&mut app, KeyCode::Enter);
        app.git_wait().await;
        let line = screen(&app, 100, 30)[0].clone();
        // A checkout's file is shown under its project and branch.
        assert!(line.starts_with(&format!(" shop ⎇ trunk › {file}")), "{line}");
        // Its age is a few seconds, however slow the machine.
        let (words, age) = line.trim_end().rsplit_once(' ').unwrap();
        assert!(words.ends_with(says), "{line}");
        assert!(
            age.ends_with('s') && age[..age.len() - 1].parse::<u32>().is_ok(),
            "{line}"
        );
        press(&mut app, KeyCode::Esc);
    }
}

#[tokio::test]
async fn on_a_wide_terminal_the_mouse_finds_the_centred_text_and_the_edge_scrollbar() {
    let f = fixture();
    let (mut app, urls) = opened(&f);
    let (w, h) = (180, 40);
    let (x, y) = find_in(&app, w, h, "cursor rests");
    assert!(x > 40, "centred: {x}");
    click(&mut app, (x, y));
    assert_eq!(app.reader.as_ref().unwrap().sel.unwrap().blocks(), (1, 1));
    // A click in the margin, beside the text, picks nothing.
    click(&mut app, (3, y));
    assert!(app.reader.as_ref().unwrap().sel.is_some(), "left as it was");
    let link = find_in(&app, w, h, "docs.");
    click(&mut app, link);
    assert_eq!(*urls.lock().unwrap(), ["https://example.com/docs"]);
    // The wheel scrolls from the margin too.
    mouse(&mut app, MouseEventKind::ScrollDown, 2, 20, KeyModifiers::NONE);
    assert_eq!(top(&app), 3);
    // The scrollbar at the screen's edge: its foot is the end.
    let bar = app.reader.as_ref().unwrap().hit.borrow().bar;
    assert_eq!(bar.x, w - 1);
    click(&mut app, (bar.x, bar.y + bar.height - 1));
    assert!(top(&app) > 20, "{}", top(&app));
}

#[tokio::test]
async fn read_picks_from_the_projects_markdown_changed_and_new_first_and_enter_reads_it() {
    let f = fixture();
    checkout(&f);
    let mut app = list(&f);
    app.key(KeyEvent::new(KeyCode::Char(']'), KeyModifiers::CONTROL));
    assert!(shown(&app).contains("looking…"));
    app.pick_wait().await;
    let s = shown(&app);
    assert!(s.contains("open · shop"), "{s}");
    let changed = find(&app, "● changed").1;
    let new = find(&app, "● new").1;
    let old = find(&app, "old.md").1;
    // Changed and new before the rest, newest first among them.
    assert!(changed < old && new < old, "{s}");
    // The file's name first, its folder after it.
    let row = s.lines().nth(changed as usize).unwrap();
    assert!(row.contains("plan.md") && row.find("plan.md") < row.find("docs"), "{s}");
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
    app.key(KeyEvent::new(KeyCode::Char(']'), KeyModifiers::CONTROL));
    app.pick_wait().await;
    assert!(shown(&app).contains("no markdown files in shop"), "{}", shown(&app));
    press(&mut app, KeyCode::Enter);
    assert!(app.reader.is_none(), "nothing to open");
}

/// The reader as `rl edit` opens it: claude's last reply (the fixture's
/// doc) kept as a file to read, the prompt's file holding `typed`, the
/// agent working in the fixture's repo.
fn editing(f: &Fixture) -> (App, PathBuf) {
    editing_as(f, "claude")
}

/// `rl edit` as `harness`'s ctrl+g starts it.
fn editing_as(f: &Fixture, harness: &str) -> (App, PathBuf) {
    let reply = crate::annotate::reply_copy(&f.home, harness, std::process::id(), None, &doc()).unwrap();
    let into = f.repo.parent().unwrap().join(format!("{harness}-prompt-1.md"));
    if !into.exists() {
        std::fs::write(&into, "typed").unwrap();
    }
    let app = App::editing(f.home.clone(), &reply, &into, harness, &f.repo).unwrap();
    screen(&app, 100, 30);
    (app, into)
}

fn reply_notes(f: &Fixture, app: &App) -> Vec<notes::Note> {
    notes::load(&f.home, &app.reader.as_ref().unwrap().path).unwrap()
}

/// A note on the block at the top: `text`.
fn draft(app: &mut App, text: &str) {
    press(app, KeyCode::Char('v'));
    press(app, KeyCode::Char('c'));
    typed(app, text);
    press(app, KeyCode::Enter);
}

/// A note in the prompt, as `rl edit` leaves it: the reader opened again
/// on the same reply, the note on the block at the top.
fn sent_again(f: &Fixture) -> (App, PathBuf) {
    let (mut app, _) = editing(f);
    draft(&mut app, "why early?");
    press(&mut app, KeyCode::Char('s'));
    assert!(app.quit);
    editing(f)
}

#[tokio::test]
async fn edit_changing_a_note_in_the_prompt_replaces_it() {
    let f = fixture();
    let (mut app, into) = sent_again(&f);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Char('c'));
    typed(&mut app, "!");
    press(&mut app, KeyCode::Enter);
    assert_eq!(
        std::fs::read_to_string(&into).unwrap(),
        "> # Plan\n\nwhy early?!\n\ntyped"
    );
    assert_eq!(app.flashing(), Some("note changed in the prompt"));
    assert!(!app.quit);
    let after = reply_notes(&f, &app);
    assert!(after.iter().all(|n| n.state == notes::State::Sent), "{after:?}");
}

#[tokio::test]
async fn edit_deleting_a_note_in_the_prompt_takes_it_out() {
    let f = fixture();
    let (mut app, into) = sent_again(&f);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Char('x'));
    assert_eq!(std::fs::read_to_string(&into).unwrap(), "typed");
    assert_eq!(app.flashing(), Some("note deleted from the prompt"));
}

#[tokio::test]
async fn edit_a_reworded_note_goes_on_top() {
    let f = fixture();
    let (mut app, into) = sent_again(&f);
    std::fs::write(&into, "hand-written").unwrap();
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Char('c'));
    typed(&mut app, "!");
    press(&mut app, KeyCode::Enter);
    assert_eq!(
        std::fs::read_to_string(&into).unwrap(),
        "> # Plan\n\nwhy early?!\n\nhand-written"
    );
    assert!(app.flashing().unwrap().contains("note put in the prompt"));
}

#[tokio::test]
async fn edit_a_note_sent_to_another_session_leaves_the_prompt() {
    let f = fixture();
    let (mut app, into) = sent_again(&f);
    let path = app.reader.as_ref().unwrap().path.clone();
    notes::change(&f.home, &path, |ns| {
        for n in ns.iter_mut() {
            n.sent_to = Some("other".into());
        }
    })
    .unwrap();
    app.reader.as_mut().unwrap().notes_again(&f.home);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Char('c'));
    typed(&mut app, "!");
    press(&mut app, KeyCode::Enter);
    assert_eq!(
        std::fs::read_to_string(&into).unwrap(),
        "> # Plan\n\nwhy early?\n\ntyped"
    );
    assert_eq!(app.flashing(), Some("note changed"));
}

#[tokio::test]
async fn c_over_two_paragraphs_with_a_note_makes_a_new_note() {
    let f = fixture();
    let (mut app, _) = editing(&f);
    draft(&mut app, "first");
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Char('c'));
    typed(&mut app, "second");
    press(&mut app, KeyCode::Enter);
    assert_eq!(reply_notes(&f, &app).len(), 2);
}

#[tokio::test]
async fn edit_changing_a_draft_leaves_the_prompt() {
    let f = fixture();
    let (mut app, into) = editing(&f);
    draft(&mut app, "x");
    // ↓ goes on past the noted paragraph; ↑ back onto it.
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Up);
    press(&mut app, KeyCode::Char('c'));
    typed(&mut app, "y");
    press(&mut app, KeyCode::Enter);
    assert_eq!(std::fs::read_to_string(&into).unwrap(), "typed");
    assert_eq!(app.flashing(), Some("note changed"));
}

#[tokio::test]
async fn a_sent_note_changed_in_the_list_reader_touches_no_prompt() {
    let f = fixture();
    let (mut app, _) = opened(&f);
    draft(&mut app, "x");
    let path = app.reader.as_ref().unwrap().path.clone();
    notes::change(&f.home, &path, |ns| {
        for n in ns.iter_mut() {
            n.state = notes::State::Sent;
        }
    })
    .unwrap();
    app.reader.as_mut().unwrap().notes_again(&f.home);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Up);
    press(&mut app, KeyCode::Char('c'));
    typed(&mut app, "y");
    press(&mut app, KeyCode::Enter);
    assert_eq!(the_notes(&f)[0].text, "xy");
    assert!(app.edit_into.is_none());
    assert_eq!(app.flashing(), Some("note changed"));
}

/// `q` until the reader is shut (it lets go of a selection first).
fn leave(app: &mut App) {
    for _ in 0..3 {
        if app.reader.is_none() {
            return;
        }
        press(app, KeyCode::Char('q'));
    }
    assert!(app.reader.is_none(), "q leaves");
}

#[tokio::test]
async fn edit_s_writes_prompt_and_quits() {
    let f = fixture();
    checkout(&f);
    let (mut app, into) = editing(&f);
    let s = shown(&app);
    let mut head = s.lines();
    let first = head.next().unwrap();
    assert!(first.contains("claude · last reply · shop ⎇ trunk"), "{s}");
    let age = first.split_whitespace().last().unwrap();
    assert!(
        age.ends_with('s') && age.starts_with(|c: char| c.is_ascii_digit()),
        "its age: {s}"
    );
    assert!(
        head.next()
            .unwrap()
            .contains("s puts notes in the prompt · q leaves it as it was"),
        "{s}"
    );
    draft(&mut app, "why early?");
    assert_eq!(app.flashing(), Some("note kept · s puts the notes in the prompt"));
    let drafts = reply_notes(&f, &app);
    assert_eq!(drafts.len(), 1);
    press(&mut app, KeyCode::Char('s'));
    assert!(app.quit, "s is done");
    let written = std::fs::read_to_string(&into).unwrap();
    assert_eq!(written, crate::annotate::prompt_text("typed", &drafts));
    assert_eq!(written, "> # Plan\n\nwhy early?\n\ntyped");
    let after = reply_notes(&f, &app);
    assert!(after.iter().all(|n| n.state == notes::State::Sent), "{after:?}");
}

#[tokio::test]
async fn edit_q_leaves_prompt() {
    let f = fixture();
    let (mut app, into) = editing(&f);
    draft(&mut app, "later");
    leave(&mut app);
    assert_eq!(std::fs::read_to_string(&into).unwrap(), "typed", "as it was");
    assert!(!app.quit, "only the reader is left");
}

#[tokio::test]
async fn edit_s_without_drafts_stays() {
    let f = fixture();
    let (mut app, into) = editing(&f);
    press(&mut app, KeyCode::Char('s'));
    assert!(!app.quit && app.reader.is_some());
    assert_eq!(
        app.flashing(),
        Some("no notes yet · v or a drag picks, c writes a note")
    );
    assert_eq!(std::fs::read_to_string(&into).unwrap(), "typed");
}

#[tokio::test]
async fn edit_t_is_refused() {
    let f = fixture();
    let (mut app, _) = editing(&f);
    let not_here = Some("not here: ctrl+g annotates the last reply");
    press(&mut app, KeyCode::Char('t'));
    assert!(app.reader.as_ref().unwrap().to.is_none());
    assert_eq!(app.flashing(), not_here);
    press(&mut app, KeyCode::Char('w'));
    assert_eq!(app.flashing(), not_here);
    app.key(KeyEvent::new(KeyCode::Char(']'), KeyModifiers::CONTROL));
    assert!(app.picker.is_none());
    assert_eq!(app.flashing(), not_here);
    // `/open`, with or without a file.
    app.open_reader("docs/plan.md");
    assert_eq!(app.flashing(), not_here);
    app.open_picker();
    assert!(app.picker.is_none());
    assert_eq!(app.flashing(), not_here);
    assert!(
        app.reader.as_ref().unwrap().path.starts_with(f.home.path()),
        "still the reply"
    );
}

#[tokio::test]
async fn edit_drafts_kept_for_same_reply_path() {
    let f = fixture();
    let (mut app, _) = editing(&f);
    let path = app.reader.as_ref().unwrap().path.clone();
    draft(&mut app, "keep me");
    leave(&mut app);
    drop(app);
    // ctrl+g again on the same reply: the same file, the draft on it.
    let (app, _) = editing(&f);
    assert_eq!(app.reader.as_ref().unwrap().path, path);
    let n = reply_notes(&f, &app);
    assert_eq!(n.len(), 1);
    assert_eq!((n[0].text.as_str(), n[0].state), ("keep me", notes::State::Draft));
    // Another reply is another file.
    let other = crate::annotate::reply_copy(&f.home, "claude", std::process::id(), None, "a new reply").unwrap();
    assert_ne!(std::fs::canonicalize(other).unwrap(), path);
}

/// The row's key in `list`.
const ROW: &str = "n:claude:ab12cd34";

/// `setup.annotate` on or off; the row's session's hooks said its agent is
/// this process, and kept `reply` as its last where there is one.
fn kept_reply(f: &Fixture, annotate: bool, reply: Option<&str>) {
    std::fs::write(
        f.home.config_json(),
        format!(r#"{{"badges": [], "setup": {{"annotate": {annotate}}}}}"#),
    )
    .unwrap();
    let pid = std::process::id();
    let now = Timestamp::now();
    let state = crate::store::state::HookState {
        agent: "claude".into(),
        session_id: "s-1".into(),
        cwd: f.repo.clone(),
        state: crate::store::state::Said::Idle,
        detail: None,
        pid: Some(pid),
        transcript_path: None,
        started: now,
        at: now,
    };
    crate::store::state::write(&crate::store::state::path(&f.home, "claude", "s-1").unwrap(), &state).unwrap();
    if let Some(text) = reply {
        let a = crate::rows::registry()
            .profile("claude")
            .unwrap()
            .annotate
            .clone()
            .unwrap();
        let payload = serde_json::json!({ "last_assistant_message": text });
        assert!(crate::store::replies::record(&f.home, "claude", pid, None, &a, &payload).unwrap());
    }
}

fn ctrl(app: &mut App, c: char) {
    app.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
}

#[tokio::test]
async fn ctrl_g_on_a_row_reads_its_last_reply_and_s_mails_the_notes_to_it() {
    let f = fixture();
    checkout(&f);
    kept_reply(&f, true, Some("# Done\n\nThe login is fixed.\n"));
    let mut app = list(&f);
    app.select(Some(ROW.into()));
    assert_eq!(app.rows[0].pid, Some(std::process::id()), "its hooks' pid");
    ctrl(&mut app, 'g');
    let r = app.reader.as_ref().expect("the reader");
    assert!(
        r.path
            .starts_with(std::fs::canonicalize(crate::store::replies::read_dir(&f.home)).unwrap()),
        "{}",
        r.path.display()
    );
    assert_eq!(r.target.as_deref(), Some(ROW));
    assert!(Config::load(&f.home).unwrap().list.colors.is_empty(), "no colour");
    let s = shown(&app);
    let first = s.lines().next().unwrap();
    assert!(first.contains("claude · last reply · shop ⎇ trunk"), "{s}");
    assert!(s.contains("The login is fixed."), "{s}");
    assert!(s.lines().last().unwrap().contains("s sends the notes to it"), "{s}");
    // No one else to send them to, no copy to switch to.
    let only = Some(super::REPLY_ONLY);
    press(&mut app, KeyCode::Char('t'));
    assert_eq!(app.flashing(), only);
    press(&mut app, KeyCode::Char('w'));
    assert_eq!(app.flashing(), only);
    draft(&mut app, "and the logout?");
    press(&mut app, KeyCode::Char('s'));
    app.finish().await;
    let got = mail::waiting(&f.home, "s-1");
    assert_eq!(got.len(), 1, "sent as mail");
    assert!(
        got[0]
            .text
            .starts_with("Notes on your last reply (1), from the reader in Relay:"),
        "{}",
        got[0].text
    );
    assert!(got[0].text.contains("and the logout?"));
    assert!(app.edit_into.is_none() && !app.quit, "nothing typed into a prompt");
    press(&mut app, KeyCode::Esc);
    assert!(app.reader.is_none() && !app.on_reply, "back to the list");
}

#[tokio::test]
async fn ctrl_g_says_why_there_is_no_reply_to_read() {
    let f = fixture();
    kept_reply(&f, false, None);
    let mut app = list(&f);
    app.select(Some(ROW.into()));
    ctrl(&mut app, 'g');
    assert!(app.reader.is_none());
    assert_eq!(app.flashing(), Some(super::ANNOTATE_OFF));
    kept_reply(&f, true, None);
    let mut app = list(&f);
    app.select(Some(ROW.into()));
    ctrl(&mut app, 'g');
    assert_eq!(app.flashing(), Some(super::NONE_KEPT));
    // A row that is no session's.
    press(&mut app, KeyCode::Up);
    assert_ne!(app.sel.as_deref(), Some(ROW));
    ctrl(&mut app, 'g');
    assert_eq!(app.flashing(), Some(super::NO_REPLIES));
    assert!(
        Config::load(&f.home).unwrap().list.colors.is_empty(),
        "ctrl+g colours nothing"
    );
}

/// A clicked link is handed to `open` (macOS) / `xdg-open` (Linux) only
/// when it is a web or mail address: a path or `file:` there would run
/// what a cloned repo ships.
#[test]
fn only_web_and_mail_links_are_handed_to_open() {
    use crate::tui::reader::web_link;
    for ok in [
        "https://example.com/docs",
        "http://x.io",
        "HTTPS://X.IO",
        "mailto:a@b.c",
    ] {
        assert!(web_link(ok), "{ok}");
    }
    for no in [
        "docs/setup.command",
        "./run.sh",
        "/Applications/Evil.app",
        "file:///tmp/x.command",
        "-a Terminal",
        "javascript:alert(1)",
        "https://",
        "https://x.io/\u{1b}[2J",
        "ssh://host",
    ] {
        assert!(!web_link(no), "{no}");
    }
}

#[tokio::test]
async fn down_picks_the_paragraph_on_top_then_moves_by_one() {
    let f = fixture();
    let (mut app, _) = opened(&f);
    let on = |app: &App| app.reader.as_ref().unwrap().sel;
    for _ in 0..40 {
        if app.reader.as_ref().unwrap().block_on_top().unwrap_or(0) > 0 {
            break;
        }
        press(&mut app, KeyCode::Char('j'));
    }
    let b0 = app.reader.as_ref().unwrap().block_on_top().unwrap();
    assert!(b0 > 0, "the fixture scrolls");
    press(&mut app, KeyCode::Down);
    assert_eq!(on(&app), Some(super::Sel::on(b0)));
    press(&mut app, KeyCode::Down);
    assert_eq!(on(&app), Some(super::Sel::on(b0 + 1)));
    app.key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
    assert_eq!(on(&app), Some(super::Sel::on(b0)));
    app.key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL));
    assert_eq!(on(&app), Some(super::Sel::on(b0 + 1)));
}

#[tokio::test]
async fn c_on_a_paragraph_with_a_note_edits_it() {
    let f = fixture();
    let (mut app, _) = opened(&f);
    draft(&mut app, "first");
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Up);
    assert!(shown(&app).contains("c edit"), "{}", shown(&app));
    press(&mut app, KeyCode::Char('c'));
    typed(&mut app, "!");
    press(&mut app, KeyCode::Enter);
    let n = the_notes(&f);
    assert_eq!(n.len(), 1);
    assert_eq!(n[0].text, "first!");
}

#[tokio::test]
async fn after_a_note_ctrl_j_goes_on_from_its_paragraph_not_the_top() {
    let f = fixture();
    let (mut app, _) = opened(&f);
    let on = |app: &App| app.reader.as_ref().unwrap().sel;
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Down);
    let b = on(&app).unwrap().cursor;
    assert!(b > 0);
    press(&mut app, KeyCode::Char('c'));
    typed(&mut app, "here");
    press(&mut app, KeyCode::Enter);
    assert_eq!(the_notes(&f).len(), 1);
    assert_eq!(on(&app), None, "the note kept lets go of the selection");
    ctrl(&mut app, 'j');
    assert_eq!(on(&app), Some(super::Sel::on(b + 1)));
    // And up, from the noted paragraph too.
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Char('c'));
    typed(&mut app, "there");
    press(&mut app, KeyCode::Enter);
    ctrl(&mut app, 'k');
    assert_eq!(on(&app), Some(super::Sel::on(b + 1)));
}

#[test]
fn the_note_being_written_breaks_at_spaces_else_mid_word_its_own_lines_kept() {
    use super::view::input_rows;
    let rows = |t: &str, w| -> Vec<String> { input_rows(t, w).into_iter().map(|r| t[r].to_string()).collect() };
    assert_eq!(rows("", 10), [""]);
    assert_eq!(rows("short", 10), ["short"]);
    assert_eq!(rows("aaaa bbbb cccc", 10), ["aaaa bbbb", "cccc"]);
    assert_eq!(rows("abcdefghijkl", 5), ["abcde", "fghij", "kl"]);
    assert_eq!(rows("one\ntwo", 10), ["one", "two"]);
    assert_eq!(rows("aaaa bbbbb ", 10), ["aaaa bbbbb", ""]);
}

#[tokio::test]
async fn a_long_note_being_written_wraps_in_its_box() {
    let f = fixture();
    let (mut app, _) = opened(&f);
    press(&mut app, KeyCode::Char('v'));
    press(&mut app, KeyCode::Char('c'));
    let words: Vec<String> = (0..30).map(|i| format!("word{i}")).collect();
    typed(&mut app, &words.join(" "));
    let s = screen(&app, 60, 30);
    let boxed: Vec<&String> = s.iter().filter(|l| l.contains("┊") && l.contains("word")).collect();
    assert!(boxed.len() > 2, "{}", s.join("\n"));
    let all: String = boxed
        .iter()
        .map(|l| l.split("┊").nth(1).unwrap())
        .collect::<Vec<_>>()
        .join(" ");
    for w in &words {
        assert!(
            all.split_whitespace().any(|x| x == w),
            "{w} not shown:\n{}",
            s.join("\n")
        );
    }
    press(&mut app, KeyCode::Enter);
    assert_eq!(the_notes(&f)[0].text, words.join(" "));
}

#[tokio::test]
async fn edit_a_note_taken_out_of_the_prompt_is_a_draft_again_and_s_puts_it_back() {
    // Every harness ctrl+g annotates in.
    for harness in ["claude", "codex", "antigravity"] {
        let f = fixture();
        let (mut app, into) = editing_as(&f, harness);
        draft(&mut app, "why early?");
        press(&mut app, KeyCode::Char('s'));
        assert!(app.quit, "{harness}");
        assert!(
            std::fs::read_to_string(&into).unwrap().contains("why early?"),
            "{harness}"
        );
        // You clear the prompt in the harness, then ctrl+g again.
        std::fs::write(&into, "").unwrap();
        let (mut app, _) = editing_as(&f, harness);
        let n = reply_notes(&f, &app);
        assert_eq!(n.len(), 1, "{harness}");
        assert_eq!(n[0].state, notes::State::Draft, "{harness}: {n:?}");
        assert_eq!(n[0].sent_to, None, "{harness}");
        press(&mut app, KeyCode::Char('s'));
        assert!(app.quit, "{harness}");
        assert_eq!(
            std::fs::read_to_string(&into).unwrap(),
            "> # Plan\n\nwhy early?",
            "{harness}"
        );
        // Still in the prompt: it stays sent.
        let (app, _) = editing_as(&f, harness);
        assert_eq!(reply_notes(&f, &app)[0].state, notes::State::Sent, "{harness}");
    }
}

#[tokio::test]
async fn ctrl_j_k_roll_over_from_the_last_paragraph_to_the_first_and_back() {
    let f = fixture();
    let (mut app, _) = opened(&f);
    let on = |app: &App| app.reader.as_ref().unwrap().sel;
    let n = app.reader.as_ref().unwrap().shown().doc.blocks.len();
    assert!(n > 1, "the fixture has paragraphs");
    let ctrl = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
    app.key(ctrl('j'));
    assert_eq!(on(&app), Some(super::Sel::on(0)));
    app.key(ctrl('k'));
    assert_eq!(on(&app), Some(super::Sel::on(n - 1)));
    app.key(ctrl('j'));
    assert_eq!(on(&app), Some(super::Sel::on(0)));
    press(&mut app, KeyCode::Up);
    assert_eq!(on(&app), Some(super::Sel::on(n - 1)));
    press(&mut app, KeyCode::Down);
    assert_eq!(on(&app), Some(super::Sel::on(0)));
}
