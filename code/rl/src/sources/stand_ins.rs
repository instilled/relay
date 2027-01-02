//! What the tests run in place of a real harness (`sources::harnesses`
//! under test): Codex's daemon a copy of `fixtures/stand-in-codex-daemon`
//! (`codex_stand_in`), every other `fixtures/stand-in-harness`, and the
//! listing of each with a background is theirs (`StandIn`).

use super::{Harness, NativeRow, NativeState};
use rl_core::state::RunState;
use rl_detect::Registry;
use rl_detect::registry::Profile;
use rl_detect::{claude_native, codex_native};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::OnceLock;

/// The tests never run a real harness, but a stand-in: Codex's daemon a
/// copy of `fixtures/stand-in-codex-daemon` (`codex_stand_in`), every other
/// `fixtures/stand-in-harness`, and the listing of each with a background
/// is theirs (`StandIn`).
pub(crate) fn harnesses(registry: &'static Registry) -> Vec<Box<dyn Harness>> {
    let bin = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../fixtures/stand-in-harness"));
    let codex = codex_stand_in();
    // The binaries of the harnesses whose own sessions a daemon of Codex's
    // kind lists: its stand-in's.
    let reader = |p: &Profile| p.sessions.as_ref()?.list.as_ref().map(|l| l.reader.clone());
    let daemons: Vec<&str> = registry
        .listing()
        .filter(|p| reader(p).as_deref() == Some(codex_native::READER))
        .flat_map(|p| p.bins.iter().map(String::as_str))
        .collect();
    rl_detect::harness::harnesses(registry, |bins| {
        Some(if bins.iter().any(|b| daemons.contains(&b.as_str())) {
            codex.clone()
        } else {
            bin.clone()
        })
    })
    .into_iter()
    .map(|h| {
        let Some(p) = registry.profile(&h.info().name).filter(|p| reader(p).is_some()) else {
            return h;
        };
        // One Claude's kind lists: what it starts in its background, the
        // stand-in's.
        let claude = Some(p)
            .filter(|p| reader(p).as_deref() == Some(claude_native::READER))
            .and_then(|p| claude_native::Claude::of(p, bin.clone()));
        Box::new(StandIn { inner: h, claude }) as Box<dyn Harness>
    })
    .collect()
}

/// Where the tests' stand-ins are copied, beside the test binary in the
/// target folder: one folder per test run, by its pid.
const STAND_INS: &str = "stand-ins";

/// The copy of `fixtures/stand-in-codex-daemon` the tests' Codex runs, in a
/// folder of this test run's own (`<target>/debug/deps/stand-ins/<pid>`),
/// where it keeps what it was sent. Made fresh by each run, which first
/// sweeps away the folders of runs that have finished: the target folder
/// holds at most one per run going on.
pub(crate) fn codex_stand_in() -> PathBuf {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let exe = std::env::current_exe().unwrap();
        let base = exe.parent().unwrap().join(STAND_INS);
        sweep_stand_ins(&base);
        let dir = base.join(std::process::id().to_string());
        // A pid used again: what an earlier run left is not this one's.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("codex");
        std::fs::copy(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../fixtures/stand-in-codex-daemon"),
            &bin,
        )
        .unwrap();
        bin
    })
    .clone()
}

/// Takes away the folders under `base` of test runs that have finished: a
/// folder named by a pid no process has.
fn sweep_stand_ins(base: &std::path::Path) {
    for e in std::fs::read_dir(base).into_iter().flatten().flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|n| n.parse::<i32>().ok()) else {
            continue;
        };
        let gone = nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None) == Err(nix::errno::Errno::ESRCH);
        if gone {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// A harness with a background run on the stand-in: what Claude starts in
/// its background (`0a1b2c3d`, in the folder asked) is listed as working
/// there from then on, by every such harness's listing. All else is the
/// harness's own.
struct StandIn {
    inner: Box<dyn Harness>,
    /// Claude's harness, where it is Claude's: what it starts with.
    claude: Option<claude_native::Claude>,
}

static STARTED: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

impl StandIn {
    /// Runs `argv` in Claude's background, as Claude's harness does, its
    /// listing this one's.
    fn begin(&self, argv: &[String], cwd: &std::path::Path, before: &HashSet<String>) -> anyhow::Result<String> {
        STARTED.lock().unwrap().push(cwd.to_path_buf());
        claude_native::begin(|_| Ok(self.listed()), argv, cwd, before, claude_native::LISTED_WAIT)
    }

    /// What it lists: what Claude started, working, in each folder.
    fn listed(&self) -> Vec<NativeRow> {
        let started = STARTED.lock().unwrap();
        started
            .iter()
            .map(|cwd| NativeRow {
                harness: self.inner.info().name.clone(),
                id: "0a1b2c3d".into(),
                elsewhere: false,
                session_id: "s-0a1b2c3d".into(),
                name: "started".into(),
                cwd: cwd.clone(),
                state: NativeState {
                    words: "working".into(),
                    state: RunState::Working,
                },
                summary: None,
                started: None,
                ended: None,
                at: None,
                pr: None,
                color: None,
            })
            .collect()
    }
}

impl Harness for StandIn {
    fn info(&self) -> &rl_detect::harness::Info {
        self.inner.info()
    }

    fn sessions(&self, _: std::time::Duration) -> rl_detect::harness::Listed {
        rl_detect::harness::Listed::Rows(self.listed())
    }

    /// Claude's start, run on the stand-in and listed by it; the rest the
    /// harness's own.
    fn start(&self, s: &rl_detect::harness::Start) -> anyhow::Result<rl_detect::harness::Started> {
        let argv = s.words.is_none().then(|| {
            self.claude
                .as_ref()
                .and_then(|c| c.bg_argv(s.resume.as_deref(), s.name.as_deref(), s.prompt.as_deref()))
        });
        match argv.flatten() {
            Some(argv) => self
                .begin(&argv, &s.cwd, &HashSet::new())
                .map(rl_detect::harness::Started::Background),
            None => Harness::start(self.inner.as_ref(), s),
        }
    }

    fn attach(&self, s: &rl_detect::harness::Session) -> rl_detect::harness::Attach {
        self.inner.attach(s)
    }

    fn actions(&self, s: &rl_detect::harness::Session) -> rl_detect::harness::Actions {
        self.inner.actions(s)
    }

    fn stop(&self, s: &rl_detect::harness::Session) -> anyhow::Result<()> {
        Harness::stop(self.inner.as_ref(), s)
    }

    fn remove(&self, s: &rl_detect::harness::Session) -> anyhow::Result<()> {
        Harness::remove(self.inner.as_ref(), s)
    }

    fn rename(&self, s: &rl_detect::harness::Session, name: &str) -> rl_detect::harness::Renamed {
        Harness::rename(self.inner.as_ref(), s, name)
    }

    fn notify(&self, s: &rl_detect::harness::Session, mail: &rl_detect::harness::Mail) -> rl_detect::harness::Notified {
        self.inner.notify(s, mail)
    }

    fn peek(&self, s: &rl_detect::harness::Session, rows: usize) -> rl_detect::harness::Peek {
        self.inner.peek(s, rows)
    }

    fn setup(&self, env: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> anyhow::Result<Vec<rl_detect::setup::Part>> {
        self.inner.setup(env)
    }

    fn caller(&self, env: &dyn Fn(&str) -> Option<String>) -> Option<String> {
        self.inner.caller(env)
    }

    fn call_from(&self, meta: &serde_json::Value) -> Option<String> {
        self.inner.call_from(meta)
    }

    fn tells_caller(&self) -> bool {
        self.inner.tells_caller()
    }

    fn annotate(&self) -> Option<&rl_detect::registry::Annotate> {
        self.inner.annotate()
    }

    fn check(&self) -> rl_detect::harness::Compat {
        self.inner.check()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_codex_stand_in_lives_under_the_target_folder_and_a_finished_runs_is_swept() {
        let bin = codex_stand_in();
        let deps = std::env::current_exe().unwrap().parent().unwrap().to_path_buf();
        let mine = bin.parent().unwrap();
        assert_eq!(mine, deps.join(STAND_INS).join(std::process::id().to_string()));
        assert!(bin.is_file());
        // A run that has finished left its folder: the next run's sweep
        // takes it, and keeps a live one's.
        let base = tempfile::tempdir().unwrap();
        let mut gone = std::process::Command::new("true").spawn().unwrap();
        let dead = gone.id();
        gone.wait().unwrap();
        for pid in [dead, std::process::id()] {
            std::fs::create_dir_all(base.path().join(pid.to_string())).unwrap();
        }
        std::fs::create_dir_all(base.path().join("not-a-run")).unwrap();
        sweep_stand_ins(base.path());
        assert!(!base.path().join(dead.to_string()).exists());
        assert!(base.path().join(std::process::id().to_string()).exists());
        assert!(base.path().join("not-a-run").exists(), "only a run's");
    }
}
