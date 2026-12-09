//! A new build of `rl` put where this one was started from: a `cargo build`
//! in a checkout, or a release update (`scripts/install-release`: a copy
//! beside, the old file removed, the copy renamed into place). `rl mcp`
//! carries its MCP session on in the new build (`mcp::run`); the list says
//! so in its footer and `/restart` carries its view on (`tui`).
//!
//! Both `exec` the new file in place: the pid stays, and so do stdin and
//! stdout, so an agent's pipe to its server, or the terminal under the
//! list, never closes. What the old process had that the new one needs
//! goes along in one variable (`MCP_RESUME_ENV`, `LIST_RESUME_ENV`), read
//! and taken out of the environment as the new process starts (`take_env`),
//! so nothing it runs inherits it.
//!
//! A file is known by its identity: (device, inode, modified time, length).
//! Another inode alone is another file, the same length and time or not. A
//! file missing is one not there yet (a release update removes the old one
//! before the new is renamed in), never an error. A new file is taken once
//! it has settled — not written for `SETTLE` — and its siblings
//! (`rl-session`, which the list starts held sessions from) are new and
//! settled too, or, where a build left one as it was, once `rl` has been
//! settled for `GRACE`; then it must answer `--version` within
//! `VERSION_WAIT`. One that fails is not tried again; one that only timed
//! out is, up to `TIMEOUTS` times.

use std::ffi::OsString;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime};

/// How long a new file is left unwritten before it is taken as done.
pub const SETTLE: Duration = Duration::from_secs(2);
/// How long a new `rl` beside a sibling that did not change is waited on:
/// the sibling may still be coming, or the build left it alone.
pub const GRACE: Duration = Duration::from_secs(10);
/// How long a new build has to answer `--version`.
pub const VERSION_WAIT: Duration = Duration::from_secs(2);
/// How many times a build that did not answer `--version` in time is
/// tried before it is passed over.
pub const TIMEOUTS: u32 = 3;
/// What `rl mcp` carries its MCP session on with (`mcp::Resume`).
pub const MCP_RESUME_ENV: &str = "RL_MCP_RESUME";
/// What the list carries its view on with (`tui::Resume`).
pub const LIST_RESUME_ENV: &str = "RL_RESUME";
/// The Relay binaries beside `rl` that are swapped with it.
const SIBLINGS: [&str; 1] = ["rl-session"];

/// What a file is: the same identity, the same file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    dev: u64,
    ino: u64,
    mtime: (i64, i64),
    len: u64,
}

impl Identity {
    /// The file at `path`'s; none where there is none.
    pub fn of(path: &Path) -> Option<Identity> {
        let m = std::fs::metadata(path).ok()?;
        Some(Identity {
            dev: m.dev(),
            ino: m.ino(),
            mtime: (m.mtime(), m.mtime_nsec()),
            len: m.len(),
        })
    }
}

/// How the watched file stands against the one this process started from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
    /// The same file.
    Same,
    /// No file there: not yet (a release update between its remove and its
    /// rename).
    Missing,
    /// Another file, still being written (or a sibling not yet new and
    /// settled).
    Settling,
    /// Another file, settled, its siblings too: one to take.
    Ready,
}

/// The executable this process started from, its path and identity kept
/// from then on (never `current_exe` again: see `rl_core::own_exe`).
#[derive(Debug, Clone)]
pub struct Watch {
    path: PathBuf,
    was: Identity,
    /// Files beside it, and what each was: each must be new and settled
    /// too, or `rl` settled for `GRACE`.
    with: Vec<(PathBuf, Identity)>,
    /// A new build already tried and failed: not tried again.
    tried: Option<Identity>,
    /// A new build that did not answer in time, and how many times.
    timeouts: Option<(Identity, u32)>,
}

impl Watch {
    /// `path` as it is now; none where it is not there.
    pub fn of(path: &Path) -> Option<Watch> {
        Some(Watch {
            path: path.to_path_buf(),
            was: Identity::of(path)?,
            with: Vec::new(),
            tried: None,
            timeouts: None,
        })
    }

    /// This process's own executable (`rl_core::own_exe`), and the Relay
    /// binaries that were beside it.
    pub fn own() -> Option<Watch> {
        let me = rl_core::own_exe()?;
        let w = Watch::of(me)?;
        Some(w.with(SIBLINGS.iter().map(|s| me.with_file_name(s)).collect()))
    }

    /// The same, waiting on `with` too: those there now.
    pub fn with(mut self, with: Vec<PathBuf>) -> Watch {
        self.with = with
            .into_iter()
            .filter_map(|p| Identity::of(&p).map(|id| (p, id)))
            .collect();
        self
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// How the file stands at `now`.
    pub fn look(&self, now: SystemTime) -> Seen {
        let Some(id) = Identity::of(&self.path) else {
            return Seen::Missing;
        };
        if id == self.was {
            return Seen::Same;
        }
        let age = |p: &Path| {
            std::fs::metadata(p)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|at| now.duration_since(at).ok())
                .unwrap_or_default()
        };
        let rl = age(&self.path);
        if rl < SETTLE {
            return Seen::Settling;
        }
        for (p, was) in &self.with {
            let ready = match Identity::of(p) {
                None => false,
                // Left as it was: once `rl` has been settled for GRACE.
                Some(id) if id == *was => rl >= GRACE,
                Some(_) => age(p) >= SETTLE,
            };
            if !ready {
                return Seen::Settling;
            }
        }
        Seen::Ready
    }

    /// Whether there is a new build to take now: one ready and not tried.
    pub fn due(&self, now: SystemTime) -> bool {
        self.look(now) == Seen::Ready
            && self
                .tried
                .as_ref()
                .is_none_or(|t| Identity::of(&self.path).as_ref() != Some(t))
    }

    /// The file there now failed (`why`): it is not tried again, only
    /// another. One that only timed out is, until it has `TIMEOUTS` times.
    pub fn failed(&mut self, why: &NotRun) {
        let id = Identity::of(&self.path);
        if why.timed_out {
            let n = match (&self.timeouts, &id) {
                (Some((t, n)), Some(id)) if t == id => n + 1,
                _ => 1,
            };
            if n < TIMEOUTS {
                self.timeouts = id.map(|id| (id, n));
                return;
            }
        }
        self.tried = id;
    }
}

/// Why a build was not run: what went wrong, and whether it only did not
/// answer in time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotRun {
    pub why: String,
    pub timed_out: bool,
}

impl NotRun {
    pub fn failed(why: String) -> NotRun {
        NotRun { why, timed_out: false }
    }
}

impl std::fmt::Display for NotRun {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.why)
    }
}

/// Whether `path` runs: `path --version` exits 0 within `wait`.
pub fn runs(path: &Path, wait: Duration) -> Result<(), NotRun> {
    let shown = path.display();
    let mut child = Command::new(path)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| NotRun::failed(format!("{shown} --version did not start: {e}")))?;
    let until = Instant::now() + wait;
    loop {
        match child.try_wait() {
            Ok(Some(s)) if s.success() => return Ok(()),
            Ok(Some(s)) => return Err(NotRun::failed(format!("{shown} --version failed ({s})"))),
            Ok(None) if Instant::now() >= until => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(NotRun {
                    why: format!("{shown} --version did not answer within {}s", wait.as_secs()),
                    timed_out: true,
                });
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => return Err(NotRun::failed(format!("{shown} --version: {e}"))),
        }
    }
}

/// What carries this process on as `path`: its own arguments (`args`, the
/// first its name), and `var` set to `blob`.
pub fn command(path: &Path, args: Vec<OsString>, var: &str, blob: &str) -> Command {
    let mut args = args.into_iter();
    let mut cmd = Command::new(path);
    cmd.arg0(args.next().unwrap_or_else(|| path.as_os_str().to_owned()))
        .args(args)
        .env(var, blob);
    cmd
}

/// This process carried on as `path`, with the arguments it was started
/// with: returns only where that failed.
pub fn exec(path: &Path, var: &str, blob: &str) -> std::io::Error {
    exec_command(&mut command(path, std::env::args_os().collect(), var, blob))
}

/// `cmd` run in this process's place: returns only where that failed, and
/// then as it was before. std's `exec` sets SIGPIPE back to its default and
/// empties the signal mask before it tries; a process going on must have
/// SIGPIPE ignored again (as Rust starts it), or a write to a closed pipe
/// kills it, and its mask back.
pub fn exec_command(cmd: &mut Command) -> std::io::Error {
    use nix::sys::signal::{SigHandler, SigSet, SigmaskHow, Signal, pthread_sigmask, signal};
    let mut mask = SigSet::empty();
    let kept = pthread_sigmask(SigmaskHow::SIG_SETMASK, None, Some(&mut mask)).is_ok();
    let e = cmd.exec();
    // SAFETY: ignoring a signal installs no handler of ours.
    let _ = unsafe { signal(Signal::SIGPIPE, SigHandler::SigIgn) };
    if kept {
        let _ = pthread_sigmask(SigmaskHow::SIG_SETMASK, Some(&mask), None);
    }
    e
}

/// A field a resume blob must have, `null` where it has nothing: serde
/// takes a missing `Option` as `None` unless the field is read with a
/// function of its own, as this.
pub fn required<'de, D: serde::Deserializer<'de>, T: serde::Deserialize<'de>>(d: D) -> Result<T, D::Error> {
    T::deserialize(d)
}

static TAKEN: OnceLock<(Option<String>, Option<String>)> = OnceLock::new();

/// The resume variables read and taken out of the environment, so no child
/// inherits them. Called first thing in `main`, before any other thread.
pub fn take_env() {
    let read = |k: &str| std::env::var_os(k).map(|v| v.to_string_lossy().into_owned());
    let taken = (read(MCP_RESUME_ENV), read(LIST_RESUME_ENV));
    // SAFETY: `main` calls this before the runtime or any thread starts, so
    // nothing reads the environment meanwhile.
    unsafe {
        std::env::remove_var(MCP_RESUME_ENV);
        std::env::remove_var(LIST_RESUME_ENV);
    }
    let _ = TAKEN.set(taken);
}

/// What `rl mcp` was carried on with, if it was.
pub fn mcp_resume() -> Option<&'static str> {
    TAKEN.get()?.0.as_deref()
}

/// What the list was carried on with, if it was.
pub fn list_resume() -> Option<&'static str> {
    TAKEN.get()?.1.as_deref()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;

    fn write(path: &Path, text: &str, age: Duration) {
        std::fs::write(path, text).unwrap();
        let at = SystemTime::now() - age;
        File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(at)
            .unwrap();
    }

    const OLD: Duration = Duration::from_secs(3600);

    #[test]
    fn an_unchanged_file_is_the_same_and_a_rewritten_one_is_new_once_settled() {
        let dir = tempfile::tempdir().unwrap();
        let rl = dir.path().join("rl");
        write(&rl, "one", OLD);
        let w = Watch::of(&rl).unwrap();
        assert_eq!(w.look(SystemTime::now()), Seen::Same);
        assert!(!w.due(SystemTime::now()));
        // Written in place, just now: another file, not settled yet.
        std::fs::write(&rl, "two!").unwrap();
        assert_eq!(w.look(SystemTime::now()), Seen::Settling);
        assert!(!w.due(SystemTime::now()));
        // Once SETTLE has gone by, it is ready.
        assert_eq!(w.look(SystemTime::now() + SETTLE), Seen::Ready);
        assert!(w.due(SystemTime::now() + SETTLE));
    }

    #[test]
    fn another_inode_is_another_file_with_the_same_time_and_length() {
        let dir = tempfile::tempdir().unwrap();
        let rl = dir.path().join("rl");
        write(&rl, "same", OLD);
        let at = std::fs::metadata(&rl).unwrap().modified().unwrap();
        let w = Watch::of(&rl).unwrap();
        // The old one kept aside, so its inode is not handed out again.
        std::fs::rename(&rl, dir.path().join("old")).unwrap();
        std::fs::write(&rl, "same").unwrap();
        File::options().write(true).open(&rl).unwrap().set_modified(at).unwrap();
        assert_eq!(w.look(SystemTime::now()), Seen::Ready);
    }

    #[test]
    fn a_release_update_removes_then_renames_and_the_gap_is_not_yet() {
        let dir = tempfile::tempdir().unwrap();
        let rl = dir.path().join("rl");
        write(&rl, "old build", OLD);
        let w = Watch::of(&rl).unwrap();
        // `cp` beside, `rm -f` the old, `mv` the copy in: between the two,
        // nothing there.
        let new = dir.path().join(".rl.new");
        write(&new, "new build", OLD);
        std::fs::remove_file(&rl).unwrap();
        assert_eq!(w.look(SystemTime::now()), Seen::Missing);
        assert!(!w.due(SystemTime::now()));
        std::fs::rename(&new, &rl).unwrap();
        assert_eq!(w.look(SystemTime::now()), Seen::Ready);
        assert!(w.due(SystemTime::now()));
        // The path kept is the one it started from, whatever is there now.
        assert_eq!(w.path(), rl);
    }

    #[test]
    fn a_sibling_not_in_place_or_not_settled_keeps_it_waiting() {
        let dir = tempfile::tempdir().unwrap();
        let (rl, session) = (dir.path().join("rl"), dir.path().join("rl-session"));
        write(&rl, "old", OLD);
        write(&session, "old", OLD);
        let w = Watch::of(&rl).unwrap().with(vec![session.clone()]);
        std::fs::remove_file(&session).unwrap();
        write(&rl, "new rl", OLD);
        assert_eq!(w.look(SystemTime::now()), Seen::Settling, "rl-session is not there");
        write(&session, "new session", Duration::ZERO);
        assert_eq!(
            w.look(SystemTime::now()),
            Seen::Settling,
            "rl-session is still being written"
        );
        write(&session, "new session", OLD);
        assert_eq!(w.look(SystemTime::now()), Seen::Ready);
    }

    #[test]
    fn a_new_rl_beside_the_old_rl_session_waits_for_it_or_the_grace() {
        let dir = tempfile::tempdir().unwrap();
        let (rl, session) = (dir.path().join("rl"), dir.path().join("rl-session"));
        write(&rl, "old", OLD);
        write(&session, "old", OLD);
        let w = Watch::of(&rl).unwrap().with(vec![session.clone()]);
        // A new rl, just settled; rl-session as it was.
        write(&rl, "new rl", SETTLE);
        assert_eq!(w.look(SystemTime::now()), Seen::Settling, "rl-session may be coming");
        // rl-session comes, settled: ready.
        write(&session, "new session", SETTLE);
        assert_eq!(w.look(SystemTime::now()), Seen::Ready);
        // A build that left rl-session alone is taken once the grace is up.
        write(&session, "old", OLD);
        let w = Watch::of(&rl).unwrap().with(vec![session.clone()]);
        write(&rl, "newer rl", SETTLE);
        assert_eq!(w.look(SystemTime::now()), Seen::Settling);
        assert_eq!(w.look(SystemTime::now() + GRACE), Seen::Ready);
    }

    #[test]
    fn a_build_that_failed_is_not_tried_again_but_the_next_one_is() {
        let dir = tempfile::tempdir().unwrap();
        let rl = dir.path().join("rl");
        write(&rl, "old", OLD);
        let mut w = Watch::of(&rl).unwrap();
        write(&rl, "broken", OLD);
        assert!(w.due(SystemTime::now()));
        w.failed(&NotRun::failed("exit 1".into()));
        assert!(!w.due(SystemTime::now()));
        write(&rl, "fixed!", OLD);
        assert!(w.due(SystemTime::now()));
    }

    #[test]
    fn a_build_that_only_timed_out_is_tried_again_up_to_timeouts_times() {
        let dir = tempfile::tempdir().unwrap();
        let rl = dir.path().join("rl");
        write(&rl, "old", OLD);
        let mut w = Watch::of(&rl).unwrap();
        write(&rl, "slow", OLD);
        let slow = NotRun {
            why: "slow".into(),
            timed_out: true,
        };
        for _ in 1..TIMEOUTS {
            w.failed(&slow);
            assert!(w.due(SystemTime::now()), "tried again");
        }
        w.failed(&slow);
        assert!(!w.due(SystemTime::now()), "passed over after {TIMEOUTS}");
    }

    #[test]
    fn an_exec_that_fails_leaves_sigpipe_ignored() {
        use nix::sys::signal::{SigHandler, Signal, signal};
        let e = exec_command(&mut Command::new("/nowhere/rl"));
        assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
        // SAFETY: ignoring a signal installs no handler of ours.
        let was = unsafe { signal(Signal::SIGPIPE, SigHandler::SigIgn) }.unwrap();
        assert!(matches!(was, SigHandler::SigIgn), "{was:?}");
    }

    #[test]
    fn runs_takes_a_version_that_exits_0_and_nothing_else() {
        // Programs of the system's, not scripts written here: a script just
        // written can be "text file busy" while another test forks.
        assert_eq!(runs(Path::new("/usr/bin/true"), VERSION_WAIT), Ok(()));
        let failed = runs(Path::new("/usr/bin/false"), VERSION_WAIT).unwrap_err();
        assert!(failed.why.contains("failed") && !failed.timed_out, "{failed}");
        let dir = tempfile::tempdir().unwrap();
        assert!(!runs(&dir.path().join("none"), VERSION_WAIT).unwrap_err().timed_out);
    }

    #[test]
    fn the_command_carries_the_arguments_on_with_the_blob() {
        let cmd = command(
            Path::new("/x/rl"),
            vec!["rl".into(), "mcp".into(), "--harness".into(), "codex".into()],
            MCP_RESUME_ENV,
            "{}",
        );
        assert_eq!(cmd.get_program(), "/x/rl");
        let args: Vec<_> = cmd.get_args().collect();
        assert_eq!(args, ["mcp", "--harness", "codex"]);
        let envs: Vec<_> = cmd.get_envs().collect();
        assert_eq!(
            envs,
            [(std::ffi::OsStr::new(MCP_RESUME_ENV), Some(std::ffi::OsStr::new("{}")))]
        );
    }
}
