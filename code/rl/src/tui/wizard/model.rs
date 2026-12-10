//! The wizard's state, and what each key does to it: pure, so every step
//! and every way through them is a test. What it shows is `view`; what runs
//! the changes is `engine`.

use crate::config::UpdateMode;
use crate::rows::AGENT;
use crate::setup::{Host, Need, Part, State, What};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rl_core::Home;
use rl_detect::Registry;
use rl_detect::registry::Profile;

/// Where the wizard was started from: what its last `enter` goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Came {
    /// The list's first start: the list opens after it.
    FirstRun,
    /// `rl setup` on a terminal: it ends.
    Command,
    /// The list's `/setup`: back to the list.
    List,
}

/// The eight steps, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Found,
    Changes,
    /// ctrl+g annotate, yes or no: a step of its own, never a row of
    /// `Changes`.
    Annotate,
    /// Updates, yes or no: installed as they come (`UpdateMode::Auto`), or
    /// only said (`Notify`).
    Updates,
    Applying,
    YourTurn,
    Keys,
    Now,
}

pub const STEPS: usize = 8;

impl Step {
    /// Its place among the eight: 1 to 8.
    pub fn number(self) -> usize {
        match self {
            Step::Found => 1,
            Step::Changes => 2,
            Step::Annotate => 3,
            Step::Updates => 4,
            Step::Applying => 5,
            Step::YourTurn => 6,
            Step::Keys => 7,
            Step::Now => 8,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Step::Found => "Your harnesses",
            Step::Changes => "What setup changes",
            Step::Annotate => "Annotate with ctrl+g",
            Step::Updates => "Updates",
            Step::Applying => "Setting up",
            Step::YourTurn => "Your turn",
            Step::Keys => "Keys you'll use",
            Step::Now => "What you can do now",
        }
    }
}

/// How it ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// Through to its end, or the quick way.
    Finished,
    /// `q` (or `esc` on the first step): left early.
    Skipped,
    /// `ctrl+c`: left early, and the first start opens no list after it.
    Interrupted,
}

/// One change a run makes to a harness: the part `check` named, and how
/// the wizard says it (`+ hook`, why it is wanted).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub part: Part,
    /// `+` added, `~` changed.
    pub sign: char,
    pub label: String,
    pub why: String,
    /// Ticked: to be made. Unticked, it is declined (`config.json`'s
    /// `setup.declined`, by `id`).
    pub on: bool,
    /// `What::id`: `claude/hooks`, `codex/mcp`.
    pub id: String,
}

/// An agent harness in the registry, as the wizard shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Harn {
    pub name: String,
    pub icon: String,
    pub color: Option<(u8, u8, u8)>,
    /// Its binary is on this machine.
    pub found: bool,
    /// What setup does for it, in short (`hooks`, `mcp relay`); empty,
    /// nothing.
    pub does: Vec<String>,
    /// What a run would change for it (empty: set up), or why that could
    /// not be told. Empty for one not found.
    pub need: Result<Vec<Change>, String>,
    /// What is left for you once its hooks are in (its profile's
    /// `after_install`).
    pub note: Option<String>,
    /// It has a ctrl+g annotate (its profile's `annotate`): its
    /// `<name>/annotate` is the annotate step's, whether Relay's editor
    /// goes in its user settings (`What::Editor`) or in the terminals Relay
    /// runs it in.
    pub annotates: bool,
    /// Its ctrl+g reaches Relay's editor in every session, through its own
    /// user settings (`Via::UserSettings`): its user hooks are what keep
    /// the replies of the sessions Relay does not start.
    pub annotates_everywhere: bool,
}

impl Harn {
    /// Its user hooks are to be put in, and you unticked them.
    pub fn hooks_off(&self) -> bool {
        self.changes().iter().any(|c| c.part.what == What::Hooks && !c.on)
    }

    /// The line the annotate step adds where ctrl+g annotate is on and its
    /// hooks are off: then no hook keeps a reply of a session Relay did not
    /// start.
    pub fn hooks_off_line(&self) -> Option<String> {
        (self.found && self.annotates_everywhere && self.hooks_off()).then(|| {
            let mut name = self.name.chars();
            let name: String = name
                .next()
                .map(|c| c.to_uppercase().chain(name).collect())
                .unwrap_or_default();
            format!("{name}'s hooks are off, so ctrl+g only finds replies in sessions Relay starts.")
        })
    }

    /// Found, and something to change on step 2.
    pub fn needs(&self) -> bool {
        self.found && !self.changes().is_empty()
    }

    /// On step 2: found, and setup has something for it.
    pub fn listed(&self) -> bool {
        self.found && !self.does.is_empty()
    }

    /// Its changes on step 2; none where they could not be told. Its
    /// editor, last of all where it needs it, is the annotate step's.
    pub fn changes(&self) -> &[Change] {
        let all = self.need.as_deref().unwrap_or(&[]);
        let end = all
            .iter()
            .position(|c| c.part.what == What::Editor)
            .unwrap_or(all.len());
        &all[..end]
    }

    /// Its editor's change, by its place among all of them, where a run
    /// would make it.
    pub fn editor_change(&self) -> Option<(usize, &Change)> {
        let all = self.need.as_deref().unwrap_or(&[]);
        all.iter().enumerate().find(|(_, c)| c.part.what == What::Editor)
    }

    /// Every change of it ticked.
    pub fn all_on(&self) -> bool {
        self.changes().iter().all(|c| c.on)
    }
}

/// How one change stands while it is applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Run {
    Waiting,
    Running,
    Done(Result<String, String>),
}

/// A change being applied: which harness, which of its changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub harn: usize,
    pub change: usize,
    pub run: Run,
}

/// What the engine says as it goes, by the job's place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    Started(usize),
    Finished(usize, Result<String, String>),
    AllDone,
}

/// What a key asks of whoever runs the wizard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Keep what was declined (`decline`) and what was ticked again
    /// (`accept`), by id; then apply `jobs`, in order: a harness and one of
    /// its parts each (none: nothing to run).
    /// And ctrl+g annotate turned on or off (`setup::set_annotate`), where
    /// it is said: off takes Relay's editor back out. And how updates go
    /// (`setup::set_update`), where it is said.
    Apply {
        jobs: Vec<(String, What)>,
        decline: Vec<String>,
        accept: Vec<String>,
        annotate: Option<bool>,
        update: Option<UpdateMode>,
    },
}

pub struct Wizard {
    pub came: Came,
    pub harns: Vec<Harn>,
    pub step: Step,
    history: Vec<Step>,
    /// Step 2's cursor, among its rows (`rows`).
    pub cursor: usize,
    pub jobs: Vec<Job>,
    /// The quick way (`tab`): everything applied, then the summary.
    pub fast: bool,
    /// Every job is done.
    pub all_done: bool,
    /// Nothing needed doing anywhere.
    pub already: bool,
    pub ended: Option<Ended>,
    /// Frames drawn, for the spinner.
    pub tick: usize,
    /// The annotate step's answer: yes to start with.
    pub annotate: bool,
    /// You declined ctrl+g annotate before (`<harness>/annotate`): the
    /// quick way leaves it so.
    pub annotate_declined: bool,
    /// Your own editor as Relay found it, which the annotate step names:
    /// the one Claude's settings had before Relay's, else the one in them
    /// now (not Relay's), else `$VISUAL`, else `$EDITOR`, else `vi`.
    pub own_editor: String,
    /// The updates step's answer: yes (`Auto`) to start with, or as
    /// `config.json`'s `setup.update` has it.
    pub update: bool,
    /// `config.json`'s `setup.update` as the wizard found it: what is kept
    /// where the answer says the same (`Off` stays off on a no).
    pub update_was: Option<UpdateMode>,
    /// How updates go, as the wizard said it on applying: what the summary
    /// tells. None: left as it was.
    pub update_kept: Option<UpdateMode>,
}

/// What setup does for a harness, in short, by its profile.
pub fn does_of(p: &Profile) -> Vec<String> {
    let mut v = Vec::new();
    if p.sessions.as_ref().is_some_and(|s| s.hooks.is_some()) {
        v.push("hooks".to_string());
    }
    if p.mcp.is_some() {
        v.push(format!("mcp {}", rl_detect::mcp_entry::SERVER));
    }
    v
}

/// Why each part is wanted.
const WHY_HOOKS: &str = "so the list knows when it needs you";
const WHY_MCP: &str = "so agents can message each other";
const WHY_EDITOR: &str = "so ctrl+g opens the last reply in Relay's reader";

/// What `check` said of a harness, as the wizard says it; what is in
/// `declined` unticked.
pub fn changes_of(p: &Profile, need: Option<Need>, declined: &[String]) -> Vec<Change> {
    let Some(need) = need else { return Vec::new() };
    need.items
        .into_iter()
        .map(|part| {
            let (label, why) = match &part.what {
                What::Hooks => ("hook".to_string(), WHY_HOOKS.to_string()),
                What::Mcp => (format!("mcp {}", rl_detect::mcp_entry::SERVER), WHY_MCP.to_string()),
                What::Editor => (What::Editor.to_string(), WHY_EDITOR.to_string()),
            };
            let (sign, why) = match (&part.what, &part.state) {
                (What::Editor, _) => ('~', why),
                (_, State::Missing) => ('+', why),
                (_, State::Stale { was: Some(was) }) => ('~', format!("it points at {was}")),
                (_, State::Stale { was: None }) => ('~', "it is turned off".to_string()),
            };
            let id = part.what.id(&p.name);
            Change {
                on: !declined.contains(&id),
                id,
                part,
                sign,
                label,
                why,
            }
        })
        .collect()
}

/// Every agent harness in the registry, and what setup would change for
/// those found: files only, nothing written, no harness's CLI run.
pub fn gather(home: &Home, host: &Host) -> anyhow::Result<Vec<Harn>> {
    let registry = Registry::load(home)?;
    let declined = crate::setup::declined(home)?;
    Ok(registry
        .agents()
        .map(|p| {
            let found = (host.bin_of)(p).is_some();
            let does = does_of(p);
            let need = if found && !does.is_empty() {
                host.need_of(home, &p.name)
                    .map(|n| changes_of(p, n, &declined))
                    .map_err(|e| format!("{e:#}"))
            } else {
                Ok(Vec::new())
            };
            Harn {
                name: p.name.clone(),
                icon: p.icon.clone().unwrap_or_else(|| AGENT.to_string()),
                color: p.color,
                found,
                does,
                need,
                note: p
                    .sessions
                    .as_ref()
                    .and_then(|s| s.hooks.as_ref())
                    .and_then(|h| h.after_install.clone()),
                annotates: p.annotate.is_some(),
                annotates_everywhere: p
                    .annotate
                    .as_ref()
                    .is_some_and(|a| a.via == rl_detect::registry::Via::UserSettings),
            }
        })
        .collect())
}

/// The wizard over `home` from `came`: what `gather` finds, what you
/// declined of ctrl+g annotate, your own editor as Relay finds it, and how
/// updates go now.
pub fn open(came: Came, home: &Home, host: &Host) -> anyhow::Result<Wizard> {
    let mut wz = Wizard::new(came, gather(home, host)?);
    let setup = crate::config::Config::load(home)?.setup;
    wz.annotate_declined = crate::setup::annotate_declined(&setup.declined);
    wz.update_was = setup.update;
    wz.update = !matches!(setup.update, Some(UpdateMode::Notify | UpdateMode::Off));
    wz.own_editor = own_editor_after(home, host, setup);
    Ok(wz)
}

/// What `rl edit` will run on a file that is not a prompt, inside the
/// harness whose settings carry Relay's editor, once setup has run: the
/// same `own_editor_cmd`, on what setup will keep (`editor_was`: the one
/// in its settings now, where it is yours; `editor_found`, `keep_found`)
/// and on the environment the harness gives it (your shell's, without
/// `RL_EDITOR`, and its editor variable Relay's).
pub fn own_editor_after(home: &Home, host: &Host, mut setup: crate::config::SetupPrefs) -> String {
    let shell = crate::setup::host_env(host);
    let (var, in_settings) = editor_in_settings(home, host).unwrap_or_default();
    if setup.editor_was.is_none() {
        setup.editor_was = in_settings;
    }
    crate::setup::keep_found(&mut setup, &shell);
    let inside = |k: &str| (k != "RL_EDITOR" && k != var).then(|| shell(k)).flatten();
    crate::annotate::own_editor_cmd(&inside, setup.editor_was.as_deref(), setup.editor_found.as_deref())
}

/// The editor variable of the harness whose user settings carry Relay's
/// editor (`env.VISUAL` in Claude's `settings.json`), and what it names
/// there now where that is not Relay's own: what setup keeps to put back.
fn editor_in_settings(home: &Home, host: &Host) -> Option<(String, Option<String>)> {
    let registry = Registry::load(home).ok()?;
    let env = |k: &str| (host.env)(k);
    registry.agents().find_map(|p| {
        let a = p.annotate.as_ref()?;
        let parts = rl_detect::harness::of(p, None).setup(&env).ok()?;
        let part = parts.iter().find(|x| x.what() == What::Editor)?;
        let doc = rl_detect::user_hooks::read(part.file()).ok().flatten();
        let now = doc
            .as_ref()
            .and_then(|d| d.get("env")?.get(a.editor.as_str())?.as_str())
            .filter(|now| !now.trim().is_empty() && !rl_detect::setup::is_relays_editor(now))
            .map(str::to_string);
        Some((a.editor.clone(), now))
    })
}

impl Wizard {
    pub fn new(came: Came, harns: Vec<Harn>) -> Wizard {
        Wizard {
            came,
            harns,
            step: Step::Found,
            history: Vec::new(),
            cursor: 0,
            jobs: Vec::new(),
            fast: false,
            all_done: false,
            already: false,
            ended: None,
            tick: 0,
            annotate: true,
            annotate_declined: false,
            own_editor: "vi".into(),
            update: true,
            update_was: None,
            update_kept: None,
        }
    }

    /// The harnesses step 2 lists, by place.
    pub fn listed(&self) -> Vec<usize> {
        (0..self.harns.len()).filter(|i| self.harns[*i].listed()).collect()
    }

    /// The harnesses step 2's cursor moves among: those that need
    /// something.
    pub fn needy(&self) -> Vec<usize> {
        (0..self.harns.len()).filter(|i| self.harns[*i].needs()).collect()
    }

    /// The change a job applies.
    pub fn change(&self, j: &Job) -> &Change {
        &self.harns[j.harn]
            .need
            .as_ref()
            .expect("a job's harness has its changes")[j.change]
    }

    /// Whether changes are being applied now.
    pub fn running(&self) -> bool {
        !self.jobs.is_empty() && !self.all_done
    }

    pub fn key(&mut self, k: KeyEvent) -> Option<Effect> {
        if self.ended.is_some() {
            return None;
        }
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        // Nothing stops a run half way: its files are being written.
        if self.running() {
            return None;
        }
        match k.code {
            KeyCode::Char('c') if ctrl => {
                self.ended = Some(Ended::Interrupted);
                return None;
            }
            KeyCode::Char('q') => {
                self.ended = Some(Ended::Skipped);
                return None;
            }
            _ => {}
        }
        match (self.step, k.code) {
            (Step::Found, KeyCode::Enter | KeyCode::Char('w')) => self.walk(),
            (Step::Found, KeyCode::Tab | KeyCode::Char('y')) => return self.go_fast(),
            (Step::Found, KeyCode::Esc) => self.ended = Some(Ended::Skipped),
            (Step::Changes, KeyCode::Up) => self.cursor = self.cursor.saturating_sub(1),
            (Step::Changes, KeyCode::Char('k')) if ctrl => self.cursor = self.cursor.saturating_sub(1),
            (Step::Changes, KeyCode::Down) => self.down(),
            (Step::Changes, KeyCode::Char('j')) if ctrl => self.down(),
            (Step::Changes, KeyCode::Char(' ')) => self.toggle(),
            (Step::Changes, KeyCode::Enter | KeyCode::Right) => self.go(Step::Annotate),
            (Step::Annotate, KeyCode::Char(' ')) => self.annotate = !self.annotate,
            (Step::Annotate, KeyCode::Enter | KeyCode::Right) => self.go(Step::Updates),
            (Step::Updates, KeyCode::Char(' ')) => self.update = !self.update,
            (Step::Updates, KeyCode::Enter | KeyCode::Right) => return self.apply_chosen(),
            (Step::Keys, KeyCode::Char('j')) if ctrl => self.next(),
            (_, KeyCode::Esc | KeyCode::Left) => self.back(),
            (_, KeyCode::Enter | KeyCode::Right) => self.next(),
            _ => {}
        }
        None
    }

    /// Step 2's rows, in order: each harness that needs something (its
    /// header, which ticks all of it), then each of its changes.
    pub fn rows(&self) -> Vec<(usize, Option<usize>)> {
        let mut out = Vec::new();
        for i in self.needy() {
            out.push((i, None));
            out.extend((0..self.harns[i].changes().len()).map(|c| (i, Some(c))));
        }
        out
    }

    fn down(&mut self) {
        if self.cursor + 1 < self.rows().len() {
            self.cursor += 1;
        }
    }

    /// Space on step 2: the change under the cursor ticked or not; on a
    /// harness's header, all of its changes (all on, unless they all are).
    fn toggle(&mut self) {
        let Some(&(h, c)) = self.rows().get(self.cursor) else {
            return;
        };
        let all_on = self.harns[h].all_on();
        let shown = self.harns[h].changes().len();
        let Ok(changes) = &mut self.harns[h].need else { return };
        match c {
            Some(c) => changes[c].on = !changes[c].on,
            None => changes[..shown].iter_mut().for_each(|c| c.on = !all_on),
        }
    }

    /// A click on step 2's row `row`: the cursor to it, and it toggled.
    pub fn click(&mut self, row: usize) {
        if self.step == Step::Changes && row < self.rows().len() && !self.running() {
            self.cursor = row;
            self.toggle();
        }
    }

    fn go(&mut self, to: Step) {
        self.history.push(self.step);
        self.step = to;
    }

    fn back(&mut self) {
        if let Some(s) = self.history.pop() {
            self.step = s;
        }
    }

    /// `enter` on step 1: the walkthrough, from step 2 — or, where nothing
    /// there needs doing, from the annotate step, which is also how it is
    /// undone.
    fn walk(&mut self) {
        if self.needy().is_empty() {
            self.go(Step::Annotate);
        } else {
            self.cursor = 0;
            self.go(Step::Changes);
        }
    }

    /// `tab` on step 1: every change not declined applied, ctrl+g annotate
    /// with them unless you declined it, and updates installed as they come
    /// unless `config.json` already says how they go; then the summary.
    fn go_fast(&mut self) -> Option<Effect> {
        self.fast = true;
        let annotate = (!self.annotate_declined).then_some(true);
        let update = self.update_was.is_none().then_some(UpdateMode::Auto);
        self.update_kept = update;
        let (jobs, _, _) = self.start(None);
        if jobs.is_empty() {
            self.already = true;
            self.ended = Some(Ended::Finished);
            if annotate.is_none() && update.is_none() {
                return None;
            }
        }
        Some(Effect::Apply {
            jobs,
            decline: Vec::new(),
            accept: Vec::new(),
            annotate,
            update,
        })
    }

    /// `enter` on the updates step: what is ticked on step 2 applied, what
    /// is not declined, Relay's editor put in or taken out as the annotate
    /// step says, and updates as this one says; with nothing to run, on to
    /// the keys.
    fn apply_chosen(&mut self) -> Option<Effect> {
        let (jobs, decline, accept) = self.start(Some(self.annotate));
        if jobs.is_empty() {
            self.already = self.annotate && self.needy().is_empty();
            self.go(Step::Keys);
        }
        let update = self.update_chosen();
        self.update_kept = update;
        Some(Effect::Apply {
            jobs,
            decline,
            accept,
            annotate: Some(self.annotate),
            update,
        })
    }

    /// How updates go, as the updates step's answer says it: yes `Auto`,
    /// no `Notify`. None where `config.json` already says as much (an `Off`
    /// is a no too, and stays).
    pub fn update_chosen(&self) -> Option<UpdateMode> {
        let was_yes = self.update_was.map(|m| m == UpdateMode::Auto);
        if was_yes == Some(self.update) {
            return None;
        }
        Some(if self.update {
            UpdateMode::Auto
        } else {
            UpdateMode::Notify
        })
    }

    /// The jobs for every change ticked, and the step that shows them
    /// (none: nothing starts); the ids of the changes unticked, and of
    /// those ticked. Each editor's change goes as `annotate` says, else
    /// as it is ticked (the quick way: unless declined).
    fn start(&mut self, annotate: Option<bool>) -> (Vec<(String, What)>, Vec<String>, Vec<String>) {
        let mut jobs = Vec::new();
        let mut apply = Vec::new();
        let (mut decline, mut accept) = (Vec::new(), Vec::new());
        for (i, h) in self.harns.iter().enumerate() {
            // Yes or no is yours to say for every harness that has a ctrl+g
            // annotate, where Relay has an editor of its to change or not.
            if h.annotates && h.editor_change().is_none() {
                let id = What::Editor.id(&h.name);
                match annotate {
                    Some(true) => accept.push(id),
                    Some(false) => decline.push(id),
                    None => {}
                }
            }
            if !h.found {
                continue;
            }
            let shown = h.changes().iter().enumerate();
            let editor = h
                .editor_change()
                .map(|(c, change)| (c, change, annotate.unwrap_or(change.on)));
            let all = shown.map(|(c, change)| (c, change, change.on)).chain(editor);
            for (c, change, on) in all {
                if !on {
                    decline.push(change.id.clone());
                    continue;
                }
                accept.push(change.id.clone());
                jobs.push(Job {
                    harn: i,
                    change: c,
                    run: Run::Waiting,
                });
                apply.push((h.name.clone(), change.part.what.clone()));
            }
        }
        if !jobs.is_empty() {
            self.jobs = jobs;
            self.step = Step::Applying;
            // Nothing goes back past what is done.
            self.history.clear();
        }
        (apply, decline, accept)
    }

    fn next(&mut self) {
        match self.step {
            Step::Found => self.walk(),
            Step::Changes => self.go(Step::Annotate),
            Step::Annotate => self.go(Step::Updates),
            Step::Updates => {
                self.apply_chosen();
            }
            Step::Applying if self.notes().is_empty() => self.go(Step::Keys),
            Step::Applying => self.go(Step::YourTurn),
            Step::YourTurn => self.go(Step::Keys),
            Step::Keys => self.go(Step::Now),
            Step::Now => self.ended = Some(Ended::Finished),
        }
    }

    /// What the engine said.
    pub fn progress(&mut self, p: Progress) {
        match p {
            Progress::Started(i) => {
                if let Some(j) = self.jobs.get_mut(i) {
                    j.run = Run::Running;
                }
            }
            Progress::Finished(i, r) => {
                if let Some(j) = self.jobs.get_mut(i) {
                    j.run = Run::Done(r);
                }
            }
            Progress::AllDone => {
                self.all_done = true;
                if self.fast {
                    self.ended = Some(Ended::Finished);
                }
            }
        }
    }

    /// What is left for you, by harness: the notes of those whose hooks
    /// went in just now.
    pub fn notes(&self) -> Vec<(usize, String)> {
        let mut out: Vec<(usize, String)> = Vec::new();
        for j in &self.jobs {
            let h = &self.harns[j.harn];
            if self.change(j).part.what == What::Hooks
                && matches!(j.run, Run::Done(Ok(_)))
                && let Some(n) = &h.note
                && !out.iter().any(|(i, _)| *i == j.harn)
            {
                out.push((j.harn, n.clone()));
            }
        }
        out
    }

    /// The harnesses changes were applied to, in order, each with its
    /// jobs.
    pub fn applied(&self) -> Vec<(usize, Vec<&Job>)> {
        let mut out: Vec<(usize, Vec<&Job>)> = Vec::new();
        for j in &self.jobs {
            match out.iter_mut().find(|(h, _)| *h == j.harn) {
                Some((_, v)) => v.push(j),
                None => out.push((j.harn, vec![j])),
            }
        }
        out
    }

    /// How many changes failed.
    pub fn failed(&self) -> usize {
        self.jobs.iter().filter(|j| matches!(j.run, Run::Done(Err(_)))).count()
    }

    /// The footer's words for the list, once it is over.
    pub fn said(&self) -> String {
        if self.jobs.is_empty() {
            return if self.already {
                "setup: already set up".into()
            } else {
                "setup: nothing changed".into()
            };
        }
        let names: Vec<&str> = self
            .applied()
            .iter()
            .map(|(h, _)| self.harns[*h].name.as_str())
            .collect();
        match self.failed() {
            0 => format!("set up: {}", names.join(", ")),
            n => format!("set up: {} · {n} failed, rl setup says why", names.join(", ")),
        }
    }
}
