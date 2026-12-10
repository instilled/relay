//! The wizard step by step: drawn at 100 and at 60 columns, every way
//! through it, and the changes made through the stand-ins (`claude` and
//! `agy`; codex's are files) in a HOME of its own.

use super::engine;
use super::model::{Came, Effect, Ended, Progress, Run, Step, Wizard, open};
use super::view::{self, Drawn};
use crate::config::UpdateMode;
use crate::setup::{self, Host};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use rl_core::Home;
use std::path::PathBuf;
use std::sync::Arc;

const RL: &str = "/opt/relay/bin/rl";

struct Fixture {
    _tmp: tempfile::TempDir,
    dir: PathBuf,
    home: Home,
}

impl Fixture {
    fn new() -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        let home = Home::at(dir.join(".relay"));
        Fixture { _tmp: tmp, dir, home }
    }

    /// Claude and agy the stand-ins, codex found but never run.
    fn host(&self) -> Host {
        let dir = self.dir.clone();
        let fixtures = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../fixtures"));
        Host {
            rl_bin: PathBuf::from(RL),
            env: Arc::new(move |k| (k == "HOME").then(|| dir.clone().into())),
            bin_of: Arc::new(move |p| match p.name.as_str() {
                "claude" => Some(fixtures.join("stand-in-claude-mcp")),
                "antigravity" => Some(fixtures.join("stand-in-agy-mcp")),
                "codex" => Some(PathBuf::from("/nowhere").join(&p.name)),
                _ => None,
            }),
        }
    }

    fn wizard(&self, came: Came) -> Wizard {
        open(came, &self.home, &self.host()).unwrap()
    }

    /// What a key asked for, done here and now, as the screen's loop does
    /// it off its thread.
    fn effect(&self, wz: &mut Wizard, e: Option<Effect>) {
        let Some(e) = e else {
            return;
        };
        if let Some(jobs) = super::keep(e, &self.home, &self.host()) {
            engine::work(&self.home, &self.host(), &jobs, |p| wz.progress(p));
        }
    }

    fn press(&self, wz: &mut Wizard, k: KeyEvent) {
        let e = wz.key(k);
        self.effect(wz, e);
    }

    fn claude_calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.join("argv"))
            .map(|s| s.lines().map(String::from).collect())
            .unwrap_or_default()
    }

    fn agy_calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.join(".gemini/config/argv"))
            .map(|s| s.lines().map(String::from).collect())
            .unwrap_or_default()
    }

    fn check(&self) -> Vec<String> {
        self.host()
            .check(&self.home)
            .unwrap()
            .iter()
            .map(|n| n.to_string())
            .collect()
    }
}

fn key(c: KeyCode) -> KeyEvent {
    KeyEvent::new(c, KeyModifiers::NONE)
}

fn ctrl(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
}

/// The wizard drawn `w` by `h`: its text, a line a row, and where things
/// went.
fn screen(wz: &Wizard, w: u16, h: u16) -> (String, Drawn) {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    let mut drawn = Drawn::default();
    t.draw(|f| drawn = view::draw(wz, f)).unwrap();
    let buf = t.backend().buffer();
    let mut out = String::new();
    for y in 0..h {
        let line: String = (0..w).map(|x| buf[(x, y)].symbol().to_string()).collect();
        out.push_str(line.trim_end());
        out.push('\n');
    }
    (out, drawn)
}

/// Every line of `text` fits `w`.
fn fits(text: &str, w: usize) {
    for l in text.lines() {
        assert!(unicode_width::UnicodeWidthStr::width(l) <= w, "wider than {w}: {l:?}");
    }
}

#[test]
fn step_1_lists_every_agent_harness_and_the_two_ways_on() {
    let f = Fixture::new();
    let wz = f.wizard(Came::Command);
    for w in [100, 60] {
        let (s, _) = screen(&wz, w, 30);
        fits(&s, w as usize);
        assert!(s.contains("relay setup  1/8"), "{s}");
        assert!(s.contains("✻ claude"), "claude's icon: {s}");
        assert!(s.contains("⬡ codex"), "{s}");
        assert!(s.contains("found"), "{s}");
        assert!(s.contains("not installed"), "cursor and opencode: {s}");
        assert!(!s.contains(" sh "), "no shells: {s}");
        assert!(s.contains("▸ Walk me through it"), "{s}");
        assert!(s.contains("Yes, just get me there"), "{s}");
        assert!(s.contains("enter to walk through · tab to just get me there"), "{s}");
    }
    let (wide, _) = screen(&wz, 100, 30);
    assert!(wide.contains("One list for every agent. Let's connect your harnesses."));
    assert!(wide.contains("hooks · mcp relay"), "{wide}");
    assert!(!wide.contains("back to list"), "Relay sets no key of Claude's: {wide}");
    assert!(wide.contains(crate::tui::mark::SMALL[1]), "the list's mark: {wide}");
}

#[test]
fn the_icons_wear_their_harness_colour() {
    let f = Fixture::new();
    let wz = f.wizard(Command);
    let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
    t.draw(|fr| {
        view::draw(&wz, fr);
    })
    .unwrap();
    let buf = t.backend().buffer();
    let at = (0..30)
        .flat_map(|y| (0..100).map(move |x| (x, y)))
        .find(|&(x, y)| buf[(x, y)].symbol() == "✻")
        .unwrap();
    assert_eq!(buf[at].fg, ratatui::style::Color::Rgb(0xd9, 0x77, 0x57));
}

use Came::Command;

#[test]
fn enter_walks_through_and_quitting_before_step_3_changes_nothing() {
    let f = Fixture::new();
    let mut wz = f.wizard(Command);
    f.press(&mut wz, key(KeyCode::Enter));
    assert_eq!(wz.step, Step::Changes);
    f.press(&mut wz, key(KeyCode::Esc));
    assert_eq!(wz.step, Step::Found, "esc goes back");
    f.press(&mut wz, key(KeyCode::Char('w')));
    assert_eq!(wz.step, Step::Changes, "w walks too");
    f.press(&mut wz, key(KeyCode::Char(' ')));
    f.press(&mut wz, key(KeyCode::Char('q')));
    assert_eq!(wz.ended, Some(Ended::Skipped));
    assert_eq!(f.check().len(), 3, "nothing set up");
    assert!(f.claude_calls().is_empty() && f.agy_calls().is_empty());
    assert!(!f.home.config_json().exists(), "nothing written");
    let sum: Vec<String> = view::summary(&wz).iter().map(|l| l.to_string()).collect();
    assert!(sum[0].contains("nothing changed · rl setup any time"), "{sum:?}");

    let mut wz = f.wizard(Command);
    wz.key(ctrl('c'));
    assert_eq!(wz.ended, Some(Ended::Interrupted));
}

#[test]
fn step_2_has_a_box_per_change_and_space_or_a_click_ticks_it() {
    let f = Fixture::new();
    let mut wz = f.wizard(Command);
    f.press(&mut wz, key(KeyCode::Enter));
    for w in [100, 60] {
        let (s, _) = screen(&wz, w, 30);
        fits(&s, w as usize);
        assert!(s.contains("relay setup  2/8"), "{s}");
        assert!(s.contains("[x] + hook"), "{s}");
        assert!(s.contains("[x] + mcp relay"), "{s}");
        assert!(!s.contains("leftArrowOpensAgents"), "{s}");
        assert!(s.contains("~/.codex/hooks.json"), "{s}");
    }
    let (wide, _) = screen(&wz, 100, 30);
    assert!(
        wide.contains("▸ [x] ✦ antigravity"),
        "the cursor on the first card: {wide}"
    );
    assert!(wide.contains("so agents can message each other"), "{wide}");

    // Space on a change: that one alone.
    let rows = wz.rows();
    let mcp = rows
        .iter()
        .position(|(h, c)| {
            wz.harns[*h].name == "claude" && c.is_some_and(|c| wz.harns[*h].changes()[c].label.starts_with("mcp"))
        })
        .unwrap();
    wz.cursor = mcp;
    f.press(&mut wz, key(KeyCode::Char(' ')));
    let (s, drawn) = screen(&wz, 100, 30);
    assert!(s.contains("[ ] + mcp relay"), "{s}");
    assert!(s.contains("[-] ✻ claude"), "the header says some: {s}");
    assert!(
        s.contains("so agents can message each other"),
        "the why under the cursor: {s}"
    );

    // A click on that line ticks it again.
    let y = drawn.rows.iter().find(|(_, r)| *r == mcp).unwrap().0;
    assert_eq!(drawn.row_at(y), Some(mcp));
    wz.click(drawn.row_at(y).unwrap());
    assert!(!screen(&wz, 100, 30).0.contains("[ ] + mcp relay"));

    // The header ticks all of its changes.
    let claude = rows
        .iter()
        .position(|(h, c)| wz.harns[*h].name == "claude" && c.is_none())
        .unwrap();
    wz.cursor = claude;
    f.press(&mut wz, key(KeyCode::Char(' ')));
    let (s, _) = screen(&wz, 100, 30);
    assert!(s.contains("[ ] ✻ claude"), "{s}");
    assert_eq!(s.matches("[ ] + mcp relay").count(), 1, "claude's, and its alone: {s}");
    f.press(&mut wz, key(KeyCode::Char(' ')));
    assert!(screen(&wz, 100, 30).0.contains("[x] ✻ claude"));

    // ↑↓ and ctrl+j/k move among the lines.
    wz.cursor = 0;
    f.press(&mut wz, key(KeyCode::Down));
    f.press(&mut wz, ctrl('j'));
    assert_eq!(wz.cursor, 2);
    f.press(&mut wz, ctrl('k'));
    f.press(&mut wz, key(KeyCode::Up));
    f.press(&mut wz, key(KeyCode::Up));
    assert_eq!(wz.cursor, 0);
}

#[test]
fn apply_runs_only_what_is_ticked_and_declines_the_rest() {
    let f = Fixture::new();
    let mut wz = f.wizard(Command);
    f.press(&mut wz, key(KeyCode::Enter));
    // Claude off altogether; antigravity's one change stays on.
    let claude = wz
        .rows()
        .iter()
        .position(|(h, c)| wz.harns[*h].name == "claude" && c.is_none())
        .unwrap();
    wz.cursor = claude;
    f.press(&mut wz, key(KeyCode::Char(' ')));
    f.press(&mut wz, key(KeyCode::Enter));
    // And no to ctrl+g annotate, which is Claude's too.
    assert_eq!(wz.step, Step::Annotate);
    f.press(&mut wz, key(KeyCode::Char(' ')));
    f.press(&mut wz, key(KeyCode::Enter));
    assert_eq!(wz.step, Step::Updates);
    f.press(&mut wz, key(KeyCode::Enter));
    assert_eq!(wz.step, Step::Applying);
    assert!(wz.all_done);
    assert!(
        wz.jobs.iter().all(|j| matches!(j.run, Run::Done(Ok(_)))),
        "{:?}",
        wz.jobs
    );
    assert!(f.claude_calls().is_empty(), "claude never run: it was off");
    assert_eq!(f.agy_calls().len(), 1);
    assert!(f.dir.join(".codex/hooks.json").exists());
    assert!(!f.dir.join(".claude").exists());
    assert_eq!(
        setup::declined(&f.home).unwrap(),
        [
            "antigravity/annotate",
            "claude/hooks",
            "claude/mcp",
            "claude/annotate",
            "codex/annotate"
        ],
        "the no to annotate is every harness's that has one"
    );
    assert!(f.check().is_empty(), "declined, so not named: {:?}", f.check());

    for w in [100, 60] {
        let (s, _) = screen(&wz, w, 30);
        fits(&s, w as usize);
        assert!(s.contains("relay setup  5/8"), "{s}");
        assert!(s.contains("✓ ⬡ codex"), "{s}");
        assert!(s.contains("✓ all set up"), "{s}");
    }
    // No going back past what is done.
    f.press(&mut wz, key(KeyCode::Esc));
    assert_eq!(wz.step, Step::Applying);

    // Step 5: what only you can do.
    f.press(&mut wz, key(KeyCode::Enter));
    assert_eq!(wz.step, Step::YourTurn);
    for w in [100, 60] {
        let (s, _) = screen(&wz, w, 30);
        fits(&s, w as usize);
        assert!(s.contains("6/8") && s.contains("[ ] ⬡ codex"), "{s}");
        assert!(s.contains("/hooks"), "codex's note: {s}");
    }
    f.press(&mut wz, key(KeyCode::Enter));
    assert_eq!(wz.step, Step::Keys);
    f.press(&mut wz, key(KeyCode::Esc));
    assert_eq!(wz.step, Step::YourTurn, "back once more");
    f.press(&mut wz, key(KeyCode::Enter));

    // Step 6: ctrl+j goes on, as it will move on the list.
    f.press(&mut wz, ctrl('j'));
    assert_eq!(wz.step, Step::Now);
    f.press(&mut wz, key(KeyCode::Enter));
    assert_eq!(wz.ended, Some(Ended::Finished));
    let sum: Vec<String> = view::summary(&wz).iter().map(|l| l.to_string()).collect();
    let all = sum.join("\n");
    assert!(all.contains("✓ ⬡ codex  hook · mcp relay"), "{all}");
    assert!(all.contains("→ codex: codex asks you to trust it once"), "{all}");
    assert!(all.contains(crate::guide::MESSAGING_GUIDE), "{all}");
    assert!(!all.contains("claude"), "{all}");
    assert_eq!(wz.said(), "set up: antigravity, codex");
}

#[test]
fn a_declined_change_comes_back_unticked_and_ticking_it_makes_it() {
    let f = Fixture::new();
    let mcp = "codex/mcp".to_string();
    setup::set_declined(&f.home, std::slice::from_ref(&mcp), &[]).unwrap();
    assert!(
        !f.check().iter().any(|n| n.starts_with("codex") && n.contains("mcp")),
        "{:?}",
        f.check()
    );

    // The quick way leaves it be.
    let mut wz = f.wizard(Command);
    f.press(&mut wz, key(KeyCode::Tab));
    assert!(f.check().is_empty());
    assert!(!f.dir.join(".codex/config.toml").exists());
    assert_eq!(setup::declined(&f.home).unwrap(), std::slice::from_ref(&mcp));

    // The walkthrough shows it unticked; ticked, it is made.
    let mut wz = f.wizard(Command);
    f.press(&mut wz, key(KeyCode::Enter));
    let (s, _) = screen(&wz, 100, 30);
    assert!(s.contains("[ ] + mcp relay"), "{s}");
    let row = wz.rows().iter().position(|(_, c)| c.is_some()).unwrap();
    wz.click(row);
    f.press(&mut wz, key(KeyCode::Enter));
    f.press(&mut wz, key(KeyCode::Enter));
    f.press(&mut wz, key(KeyCode::Enter));
    assert!(wz.all_done);
    let toml = std::fs::read_to_string(f.dir.join(".codex/config.toml")).unwrap();
    assert!(toml.contains("[mcp_servers.relay]"), "{toml}");
    assert!(setup::declined(&f.home).unwrap().is_empty());
}

#[test]
fn tab_sets_up_everything_and_leaves_a_summary() {
    let f = Fixture::new();
    let mut wz = f.wizard(Came::FirstRun);
    let e = wz.key(key(KeyCode::Tab));
    assert!(wz.fast);
    assert_eq!(wz.step, Step::Applying);
    // Drawn while it runs: the spinner, no step number.
    wz.progress(Progress::Started(0));
    let (s, _) = screen(&wz, 60, 30);
    assert!(s.contains("Setting up everything") && !s.contains("5/8"), "{s}");
    assert!(s.contains("⠋"), "{s}");
    assert!(s.contains("setting up…"), "{s}");
    f.effect(&mut wz, e);
    assert_eq!(wz.ended, Some(Ended::Finished), "over once done: no steps 5 to 7");
    assert!(f.check().is_empty());
    assert_eq!(f.claude_calls().len(), 2);
    let all: String = view::summary(&wz).iter().map(|l| format!("{l}\n")).collect();
    assert!(
        all.contains("✓ ✻ claude  hook · mcp relay · ctrl+g annotate"),
        "and ctrl+g annotate, not declined: {all}"
    );
    assert!(crate::config::Config::load(&f.home).unwrap().setup.annotate);
    assert_eq!(
        crate::config::Config::load(&f.home).unwrap().setup.update,
        Some(UpdateMode::Auto),
        "never said: installed as they come"
    );
    assert!(all.contains("✓ updates  installed as they come (/whatsnew)"), "{all}");
    assert!(
        all.contains("→ codex: codex asks you to trust it once: open codex, /hooks"),
        "{all}"
    );
    assert!(
        all.contains("enter attach · ctrl+\\ detach · ↑↓ ctrl+j/k move · ctrl+h/f1 all keys"),
        "{all}"
    );
    assert!(all.contains(crate::guide::MESSAGING_GUIDE), "{all}");
    assert!(all.lines().count() <= 10, "compact: {all}");

    // `y` is the quick way too; with nothing to do it says so and ends.
    // (ctrl+g annotate is still said to be on: nothing to run.)
    let mut wz = f.wizard(Came::FirstRun);
    let e = wz.key(key(KeyCode::Char('y')));
    assert!(
        matches!(&e, Some(Effect::Apply { jobs, annotate: Some(true), update: None, .. }) if jobs.is_empty()),
        "{e:?}"
    );
    f.effect(&mut wz, e);
    assert_eq!(wz.ended, Some(Ended::Finished));
    let all: String = view::summary(&wz).iter().map(|l| format!("{l}\n")).collect();
    assert!(all.contains("✓ already set up"), "{all}");
}

#[test]
fn with_nothing_to_do_the_walk_goes_to_the_keys() {
    let f = Fixture::new();
    let mut wz = f.wizard(Command);
    f.press(&mut wz, key(KeyCode::Tab));
    let mut wz = f.wizard(Came::List);
    f.press(&mut wz, key(KeyCode::Enter));
    assert_eq!(wz.step, Step::Annotate, "the one step there is always");
    f.press(&mut wz, key(KeyCode::Enter));
    assert_eq!(wz.step, Step::Updates, "and the other");
    f.press(&mut wz, key(KeyCode::Enter));
    assert_eq!(wz.step, Step::Keys);
    for w in [100, 60] {
        let (s, _) = screen(&wz, w, 30);
        fits(&s, w as usize);
        assert!(s.contains("relay setup  7/8"), "{s}");
        assert!(s.contains("✓ already set up"), "{s}");
        assert!(s.contains("try it: press ctrl+j to go on"), "{s}");
        for (id, does) in crate::tui::help::ESSENTIAL {
            assert!(s.contains(crate::tui::help::get(id).keys), "{s}");
            assert!(s.contains(does), "{s}");
        }
        assert!(s.contains("the session keeps running"), "{s}");
    }
    let (wide, _) = screen(&wz, 100, 30);
    assert!(wide.contains("↑↓ ctrl+j/k  move"), "two columns: {wide}");
    assert!(
        wide.contains("enter      attach") || wide.contains("enter       attach"),
        "{wide}"
    );
    f.press(&mut wz, key(KeyCode::Enter));
    assert_eq!(wz.step, Step::Now);
    for w in [100, 60] {
        let (s, drawn) = screen(&wz, w, 30);
        fits(&s, w as usize);
        assert!(s.contains("relay setup  8/8"), "{s}");
        assert!(
            s.contains("✻ api") && s.contains("──send──▶") && s.contains("⬡ web"),
            "{s}"
        );
        assert!(s.contains("review my diff"), "{s}");
        assert!(s.contains(view::LINK_TEXT), "{s}");
        assert!(s.contains("enter to go back to the list"), "{s}");
        let r = drawn.link.expect("the link is on screen");
        let row: String = s.lines().nth(r.y as usize).unwrap().to_string();
        assert!(row.contains(view::LINK_TEXT), "{row}");
    }
    f.press(&mut wz, key(KeyCode::Esc));
    assert_eq!(wz.step, Step::Keys);
    f.press(&mut wz, key(KeyCode::Right));
    f.press(&mut wz, key(KeyCode::Enter));
    assert_eq!(wz.ended, Some(Ended::Finished));
    assert_eq!(wz.said(), "setup: already set up");
}

#[test]
fn a_change_that_fails_says_why_and_the_rest_go_on() {
    let f = Fixture::new();
    std::fs::create_dir_all(f.dir.join(".codex")).unwrap();
    let mut wz = f.wizard(Command);
    // Codex's files go bad between the check and the run.
    f.press(&mut wz, key(KeyCode::Enter));
    std::fs::write(f.dir.join(".codex/hooks.json"), "{ nope").unwrap();
    std::fs::write(f.dir.join(".codex/config.toml"), "mcp_servers = 3\n").unwrap();
    f.press(&mut wz, key(KeyCode::Enter));
    f.press(&mut wz, key(KeyCode::Enter));
    f.press(&mut wz, key(KeyCode::Enter));
    assert!(wz.all_done);
    assert_eq!(wz.failed(), 2, "{:?}", wz.jobs);
    assert!(f.dir.join(".claude/settings.json").exists(), "the rest went on");
    let (s, _) = screen(&wz, 100, 30);
    assert!(s.contains("✗") && s.contains("failed"), "{s}");
    let all: String = view::summary(&wz).iter().map(|l| format!("{l}\n")).collect();
    assert!(all.contains("✗ ⬡ codex"), "{all}");
}

#[test]
fn nothing_runs_while_changes_are_made() {
    let f = Fixture::new();
    let mut wz = f.wizard(Command);
    let _ = wz.key(key(KeyCode::Enter));
    assert_eq!(wz.key(key(KeyCode::Enter)), None, "on to the annotate step");
    assert_eq!(wz.key(key(KeyCode::Enter)), None, "on to the updates step");
    let e = wz.key(key(KeyCode::Enter));
    assert!(matches!(e, Some(Effect::Apply { .. })));
    assert!(wz.running());
    assert_eq!(wz.key(key(KeyCode::Char('q'))), None);
    wz.key(ctrl('c'));
    assert_eq!(wz.ended, None, "not while files are written");
}

/// The step's words, as the spec has them, without their markup.
const ANNOTATE_WORDS: &str = "ctrl+g annotates the agent's last reply. In a Claude or Codex session, \
ctrl+g opens what it last said in Relay's reader: mark a passage, c to comment, s to put your notes \
in the prompt (not sent). What it changes - Claude: sets env.VISUAL to rl edit in \
~/.claude/settings.json. Every Claude session, and the commands Claude runs, sees that VISUAL. Any \
file that isn't a Claude or Codex prompt opens in your own editor (hx). - Codex and agy: Relay sets \
their editor variable (VISUAL, EDITOR) for the sessions it starts or attaches. Nothing is written. - \
Each session's last reply (agy: where its transcript is) is kept by Relay's hooks under \
~/.relay/replies/, until the session ends. To undo: run rl setup and untick this step, or rl setup \
--remove. Either one takes env.VISUAL back out of ~/.claude/settings.json, or puts back the one you had.";

/// `s`'s words, one space between each.
fn words(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn wizard_annotate_step_after_changes() {
    let f = Fixture::new();
    let mut wz = f.wizard(Command);
    f.press(&mut wz, key(KeyCode::Enter));
    assert_eq!(wz.step, Step::Changes);
    let (s, _) = screen(&wz, 100, 30);
    assert!(!s.contains("annotate"), "never in the Changes list: {s}");
    f.press(&mut wz, key(KeyCode::Enter));
    assert_eq!(wz.step, Step::Annotate, "after the changes, before they are made");
    assert!(wz.annotate, "the cursor on yes");
    assert_eq!(f.check().len(), 3, "nothing made yet");
    for w in [100, 60] {
        let (s, _) = screen(&wz, w, 30);
        fits(&s, w as usize);
        assert!(s.contains("relay setup  3/8"), "{s}");
        assert!(s.contains("Annotate with ctrl+g"), "{s}");
        assert!(s.contains("[x]"), "{s}");
        assert!(s.contains("space to toggle"), "{s}");
    }
    // The spec's words, all of them, with what Relay found for your editor:
    // in the wizard's 24 rows, at 100 columns.
    wz.own_editor = "hx".into();
    let (s, _) = screen(&wz, 100, 24);
    let all = words(&s);
    let from = all.find("ctrl+g annotates").expect(&s);
    assert!(all[from..].starts_with(ANNOTATE_WORDS), "{s}");
    wz.own_editor = "vi".into();
    f.press(&mut wz, key(KeyCode::Esc));
    assert_eq!(wz.step, Step::Changes, "esc goes back");
    f.press(&mut wz, key(KeyCode::Enter));

    // No: nothing in Claude's settings, declined, and off.
    f.press(&mut wz, key(KeyCode::Char(' ')));
    assert!(!wz.annotate);
    assert!(screen(&wz, 100, 30).0.contains("[ ]"));
    f.press(&mut wz, key(KeyCode::Enter));
    f.press(&mut wz, key(KeyCode::Enter));
    assert_eq!(wz.step, Step::Applying);
    assert!(wz.all_done);
    assert!(
        wz.jobs.iter().all(|j| wz.change(j).part.what != setup::What::Editor),
        "{:?}",
        wz.jobs
    );
    let settings = || -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(f.dir.join(".claude/settings.json")).unwrap()).unwrap()
    };
    assert!(settings().get("env").is_none(), "{}", settings());
    assert!(
        setup::declined(&f.home)
            .unwrap()
            .contains(&"claude/annotate".to_string())
    );
    assert!(!crate::config::Config::load(&f.home).unwrap().setup.annotate);
    assert!(f.check().is_empty(), "declined, so not named: {:?}", f.check());

    // Again, and yes: the walk comes to it with nothing else to do; made,
    // and no longer declined.
    let mut wz = f.wizard(Command);
    f.press(&mut wz, key(KeyCode::Enter));
    assert_eq!(wz.step, Step::Annotate, "the one way to undo it, or do it");
    f.press(&mut wz, key(KeyCode::Enter));
    f.press(&mut wz, key(KeyCode::Enter));
    assert_eq!(wz.step, Step::Applying);
    let (s, _) = screen(&wz, 100, 30);
    assert!(s.contains("ctrl+g annotate") && s.contains("5/8"), "{s}");
    assert_eq!(settings()["env"]["VISUAL"], serde_json::json!(format!("'{RL}' edit")));
    assert!(
        !setup::declined(&f.home)
            .unwrap()
            .contains(&"claude/annotate".to_string())
    );
    assert!(crate::config::Config::load(&f.home).unwrap().setup.annotate);

    // And no once more: what is there is taken out.
    let mut wz = f.wizard(Command);
    f.press(&mut wz, key(KeyCode::Enter));
    f.press(&mut wz, key(KeyCode::Char(' ')));
    f.press(&mut wz, key(KeyCode::Enter));
    f.press(&mut wz, key(KeyCode::Enter));
    assert_eq!(wz.step, Step::Keys, "nothing to run");
    assert!(settings().get("env").is_none(), "{}", settings());
    assert!(!crate::config::Config::load(&f.home).unwrap().setup.annotate);
}

/// Claude's `settings.json` with `body` in it, in the fixture's HOME.
fn claude_settings(f: &Fixture, body: &str) {
    let dir = f.dir.join(".claude");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("settings.json"), body).unwrap();
}

#[test]
fn the_step_names_the_editor_claudes_settings_hold_before_visual() {
    let f = Fixture::new();
    // Nothing anywhere: vi.
    assert_eq!(f.wizard(Command).own_editor, "vi");
    // Claude's settings name one, not Relay's: that is what the fallback
    // will be, so that is what the step says.
    claude_settings(&f, r#"{"env": {"VISUAL": "hx"}}"#);
    assert_eq!(f.wizard(Command).own_editor, "hx");
    // What Relay kept as the one it replaced comes first.
    let mut c = crate::config::Config::load(&f.home).unwrap();
    c.setup.editor_was = Some("nvim".into());
    c.save(&f.home).unwrap();
    assert_eq!(f.wizard(Command).own_editor, "nvim");
    // Relay's own there is passed over.
    c.setup.editor_was = None;
    c.save(&f.home).unwrap();
    claude_settings(&f, r#"{"env": {"VISUAL": "'/opt/relay/bin/rl' edit"}}"#);
    assert_eq!(f.wizard(Command).own_editor, "vi");
}

#[test]
fn a_no_is_kept_where_no_harness_has_an_editor_part() {
    let f = Fixture::new();
    // Only codex is found: no user-settings editor to change anywhere.
    let mut host = f.host();
    host.bin_of = Arc::new(|p| (p.name == "codex").then(|| PathBuf::from("/nowhere/codex")));
    let mut wz = open(Command, &f.home, &host).unwrap();
    let press = |wz: &mut Wizard, k: KeyEvent| {
        if let Some(e) = wz.key(k)
            && let Some(jobs) = super::keep(e, &f.home, &host)
        {
            engine::work(&f.home, &host, &jobs, |p| wz.progress(p));
        }
    };
    press(&mut wz, key(KeyCode::Enter));
    press(&mut wz, key(KeyCode::Enter));
    assert_eq!(wz.step, Step::Annotate);
    press(&mut wz, key(KeyCode::Char(' ')));
    press(&mut wz, key(KeyCode::Enter));
    press(&mut wz, key(KeyCode::Enter));
    let declined = setup::declined(&f.home).unwrap();
    assert!(declined.contains(&"codex/annotate".to_string()), "{declined:?}");
    assert!(setup::annotate_declined(&declined));
    assert!(!crate::config::Config::load(&f.home).unwrap().setup.annotate);
    // The quick way, the next time, leaves it so.
    let wz = open(Command, &f.home, &host).unwrap();
    assert!(wz.annotate_declined);
}

#[test]
fn wrap_breaks_between_words_and_inside_one_too_long() {
    assert_eq!(view::wrap("a bb ccc", 4), ["a bb", "ccc"]);
    assert_eq!(view::wrap("abcdefgh", 3), ["abc", "def", "gh"]);
    assert_eq!(view::wrap("", 3), Vec::<String>::new());
}

#[test]
fn the_summary_makes_the_guide_a_link() {
    let line = ratatui::text::Line::raw(crate::guide::MESSAGING_GUIDE);
    let a = view::ansi(&line);
    assert!(a.starts_with("\x1b]8;;https://"), "{a:?}");
    assert!(a.contains(crate::guide::MESSAGING_GUIDE));
}

const HOOKS_OFF: &str = "Claude's hooks are off, so ctrl+g only finds replies in sessions Relay starts.";

#[test]
fn annotate_step_says_when_claudes_hooks_are_off() {
    let f = Fixture::new();
    let mut wz = f.wizard(Command);
    f.press(&mut wz, key(KeyCode::Enter));
    f.press(&mut wz, key(KeyCode::Enter));
    assert_eq!(wz.step, Step::Annotate);
    assert!(
        !words(&screen(&wz, 100, 30).0).contains(HOOKS_OFF),
        "hooks on: not said"
    );
    f.press(&mut wz, key(KeyCode::Esc));
    // Claude's hooks unticked on step 2.
    let hooks = wz
        .rows()
        .iter()
        .position(|(h, c)| {
            let h = &wz.harns[*h];
            h.name == "claude" && c.is_some_and(|c| h.changes()[c].part.what == setup::What::Hooks)
        })
        .unwrap();
    wz.cursor = hooks;
    f.press(&mut wz, key(KeyCode::Char(' ')));
    f.press(&mut wz, key(KeyCode::Enter));
    assert_eq!(wz.step, Step::Annotate);
    for w in [100, 60] {
        let (s, _) = screen(&wz, w, 30);
        fits(&s, w as usize);
        let all = words(&s);
        assert!(all.contains(HOOKS_OFF), "{s}");
        let below = all.find("Annotate with ctrl+g").unwrap();
        assert!(all.find(HOOKS_OFF).unwrap() > below, "below the spec's words: {s}");
        assert_eq!(all.matches("hooks are off").count(), 1, "only Claude's: {s}");
    }
    // No to annotate: nothing to say.
    f.press(&mut wz, key(KeyCode::Char(' ')));
    assert!(!words(&screen(&wz, 100, 30).0).contains(HOOKS_OFF));
}

/// The fixture's host with your shell's editors as `pairs` say.
fn host_with(f: &Fixture, pairs: &[(&str, &str)]) -> Host {
    let base = f.host();
    let env = base.env.clone();
    let pairs: Vec<(String, String)> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    Host {
        env: Arc::new(move |k| {
            pairs
                .iter()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.into())
                .or_else(|| env(k))
        }),
        ..base
    }
}

/// What `rl edit` runs on a file that is not a prompt inside Claude, as
/// setup left things: Claude's settings' `VISUAL` (Relay's) over your
/// shell's, your shell's `EDITOR`, no `RL_EDITOR`.
fn runtime_editor(f: &Fixture, editor: Option<&str>) -> String {
    let settings: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(f.dir.join(".claude/settings.json")).unwrap()).unwrap();
    let visual = settings["env"]["VISUAL"].as_str().map(str::to_string);
    assert!(visual.as_deref().is_some_and(|v| v.ends_with("rl' edit")), "{settings}");
    let inside = |k: &str| match k {
        "VISUAL" => visual.clone(),
        "EDITOR" => editor.map(str::to_string),
        _ => None,
    };
    let setup = crate::config::Config::load(&f.home).unwrap().setup;
    crate::annotate::own_editor_cmd(&inside, setup.editor_was.as_deref(), setup.editor_found.as_deref())
}

#[test]
fn shell_visual_is_named_kept_as_found_and_never_put_back() {
    let f = Fixture::new();
    let host = host_with(&f, &[("VISUAL", "code -w"), ("EDITOR", "nano")]);
    let wz = open(Command, &f.home, &host).unwrap();
    assert_eq!(wz.own_editor, "code -w", "your shell's VISUAL, named");
    host.run(&f.home).unwrap();
    let setup = crate::config::Config::load(&f.home).unwrap().setup;
    assert_eq!(setup.editor_found.as_deref(), Some("code -w"), "kept as found");
    assert_eq!(setup.editor_was, None, "not as was: Claude's settings had none");
    assert_eq!(
        runtime_editor(&f, Some("nano")),
        wz.own_editor,
        "what the step named is what runs"
    );
    // Taken out: Claude's settings lose Relay's VISUAL and get none back.
    let rl = std::path::Path::new(RL);
    setup::run(&f.home, &[], true, rl, &|k| (host.env)(k), &|p| (host.bin_of)(p)).unwrap();
    let text = std::fs::read_to_string(f.dir.join(".claude/settings.json")).unwrap();
    assert!(!text.contains("VISUAL"), "{text}");
    let setup = crate::config::Config::load(&f.home).unwrap().setup;
    assert_eq!((setup.editor_was, setup.editor_found), (None, None), "cleared");
}

#[test]
fn the_step_names_what_runs_whatever_the_editors_are() {
    let both: &[(&str, &str)] = &[("VISUAL", "code -w"), ("EDITOR", "nano")];
    for (settings, shell, runs) in [
        // One of yours in Claude's settings comes first.
        (Some(r#"{"env": {"VISUAL": "hx"}}"#), both, "hx"),
        (None, both, "code -w"),
        (None, &[("EDITOR", "nano")][..], "nano"),
        (None, &[][..], "vi"),
    ] {
        let f = Fixture::new();
        if let Some(s) = settings {
            std::fs::create_dir_all(f.dir.join(".claude")).unwrap();
            std::fs::write(f.dir.join(".claude/settings.json"), s).unwrap();
        }
        let host = host_with(&f, shell);
        let named = open(Command, &f.home, &host).unwrap().own_editor;
        assert_eq!(named, runs, "{settings:?} {shell:?}");
        host.run(&f.home).unwrap();
        let editor = shell.iter().find(|(k, _)| *k == "EDITOR").map(|(_, v)| *v);
        assert_eq!(runtime_editor(&f, editor), named, "{settings:?} {shell:?}");
    }
}

/// The updates step's words, without their markup.
const UPDATES_WORDS: &str = "Keep Relay up to date automatically? Yes: once a day, while the list runs, \
Relay asks GitHub for the latest release and installs it the way install.sh does. The footer says what \
arrived (/whatsnew). No: the footer only says a release is out (/update). Builds from a checkout never \
update themselves. Change it later in ~/.relay/config.json's setup.update (auto, notify, off).";

/// How updates go, as `config.json` has them.
fn update_mode(f: &Fixture) -> Option<UpdateMode> {
    crate::config::Config::load(&f.home).unwrap().setup.update
}

/// The wizard walked to the updates step: past step 2 where there is one.
fn to_updates(f: &Fixture) -> Wizard {
    let mut wz = f.wizard(Command);
    while wz.step != Step::Updates && wz.step != Step::Applying {
        f.press(&mut wz, key(KeyCode::Enter));
    }
    assert_eq!(wz.step, Step::Updates);
    wz
}

#[test]
fn updates_step_after_annotate_says_yes_to_start_with() {
    let f = Fixture::new();
    let mut wz = f.wizard(Command);
    assert!(wz.update, "yes to start with");
    f.press(&mut wz, key(KeyCode::Enter));
    f.press(&mut wz, key(KeyCode::Enter));
    assert_eq!(wz.step, Step::Annotate);
    f.press(&mut wz, key(KeyCode::Enter));
    assert_eq!(wz.step, Step::Updates, "right after annotate");
    assert_eq!(f.check().len(), 3, "nothing made yet");
    assert_eq!(update_mode(&f), None, "nothing written yet");
    for w in [100, 60] {
        let (s, _) = screen(&wz, w, 30);
        fits(&s, w as usize);
        assert!(s.contains("relay setup  4/8"), "{s}");
        assert!(s.contains("[x] Update automatically"), "{s}");
        assert!(s.contains("space to toggle · enter to apply"), "{s}");
    }
    let (s, _) = screen(&wz, 100, 24);
    let all = words(&s);
    let from = all.find("Keep Relay up to date").expect(&s);
    assert!(all[from..].starts_with(UPDATES_WORDS), "{s}");
    f.press(&mut wz, key(KeyCode::Esc));
    assert_eq!(wz.step, Step::Annotate, "esc goes back");
}

#[test]
fn updates_yes_writes_auto_and_no_writes_notify() {
    let f = Fixture::new();
    let mut wz = to_updates(&f);
    f.press(&mut wz, key(KeyCode::Enter));
    assert_eq!(wz.step, Step::Applying);
    assert_eq!(update_mode(&f), Some(UpdateMode::Auto));
    f.press(&mut wz, key(KeyCode::Enter));
    f.press(&mut wz, key(KeyCode::Enter));
    f.press(&mut wz, key(KeyCode::Enter));
    f.press(&mut wz, key(KeyCode::Enter));
    assert_eq!(wz.ended, Some(Ended::Finished));
    let all: String = view::summary(&wz).iter().map(|l| format!("{l}\n")).collect();
    assert!(all.contains("✓ updates  installed as they come (/whatsnew)"), "{all}");

    // Again, and no: the footer only says.
    let mut wz = f.wizard(Command);
    assert!(wz.update, "preselected from config.json: auto");
    f.press(&mut wz, key(KeyCode::Enter));
    f.press(&mut wz, key(KeyCode::Enter));
    assert_eq!(wz.step, Step::Updates);
    f.press(&mut wz, key(KeyCode::Char(' ')));
    assert!(!wz.update);
    assert!(screen(&wz, 100, 30).0.contains("[ ] Update automatically"));
    f.press(&mut wz, key(KeyCode::Enter));
    assert_eq!(wz.step, Step::Keys, "nothing to run");
    assert_eq!(update_mode(&f), Some(UpdateMode::Notify));
    let all: String = view::summary(&wz).iter().map(|l| format!("{l}\n")).collect();
    assert!(
        all.contains("✓ updates  the footer says when one is out (/update)"),
        "{all}"
    );
}

#[test]
fn updates_step_preselects_from_config_and_keeps_off() {
    for (was, yes) in [
        (UpdateMode::Auto, true),
        (UpdateMode::Notify, false),
        (UpdateMode::Off, false),
    ] {
        let f = Fixture::new();
        setup::set_update(&f.home, was).unwrap();
        let wz = f.wizard(Command);
        assert_eq!(wz.update, yes, "{was:?}");
        assert_eq!(wz.update_chosen(), None, "{was:?}: the same answer writes nothing");
    }

    // Off, and left at no: still off, and the step says so.
    let f = Fixture::new();
    setup::set_update(&f.home, UpdateMode::Off).unwrap();
    let mut wz = to_updates(&f);
    let (s, _) = screen(&wz, 100, 30);
    assert!(words(&s).contains("setup.update is off"), "{s}");
    f.press(&mut wz, key(KeyCode::Enter));
    assert_eq!(update_mode(&f), Some(UpdateMode::Off));
    assert_eq!(wz.update_kept, None);

    // Off, and yes: auto.
    let mut wz = to_updates(&f);
    f.press(&mut wz, key(KeyCode::Char(' ')));
    assert!(!words(&screen(&wz, 100, 30).0).contains("setup.update is off"));
    f.press(&mut wz, key(KeyCode::Enter));
    assert_eq!(update_mode(&f), Some(UpdateMode::Auto));
}

#[test]
fn tab_sets_updates_to_auto_unless_config_says() {
    let f = Fixture::new();
    let mut wz = f.wizard(Command);
    let e = wz.key(key(KeyCode::Tab));
    assert!(
        matches!(
            &e,
            Some(Effect::Apply {
                update: Some(UpdateMode::Auto),
                ..
            })
        ),
        "{e:?}"
    );
    f.effect(&mut wz, e);
    assert_eq!(update_mode(&f), Some(UpdateMode::Auto));

    let f = Fixture::new();
    setup::set_update(&f.home, UpdateMode::Off).unwrap();
    let mut wz = f.wizard(Command);
    let e = wz.key(key(KeyCode::Tab));
    assert!(matches!(&e, Some(Effect::Apply { update: None, .. })), "{e:?}");
    f.effect(&mut wz, e);
    assert_eq!(update_mode(&f), Some(UpdateMode::Off), "left as it was");
    let all: String = view::summary(&wz).iter().map(|l| format!("{l}\n")).collect();
    assert!(!all.contains("updates"), "nothing said of it: {all}");
}
