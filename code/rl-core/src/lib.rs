//! `~/.relay/` — one place for everything user-level. `RELAY_HOME` overrides
//! it, which is also how tests stay out of the real one.

pub mod atomic;
pub mod state;
pub mod time;

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

pub const HOME_ENV: &str = "RELAY_HOME";

/// The release this was built as, named by when (UTC, to the minute:
/// `2026.11170930`): `RELAY_RELEASE` at build time, which the release
/// workflow sets; `dev` for any other build. `rl --version` adds the commit
/// (`2026.11170930-a1b2c3d4e`, the release's tag too). Cargo's own version
/// is a placeholder.
pub const RELEASE: &str = match option_env!("RELAY_RELEASE") {
    Some(r) => r,
    None => "dev",
};

/// The held session a process runs under: its name, set by `rl new` in the
/// holder's environment.
pub const SESSION_ENV: &str = "RL_SESSION";

/// The harness a held session runs, beside `SESSION_ENV`: so a hook or an MCP
/// server can tell the session's own agent from one run inside it.
pub const AGENT_ENV: &str = "RL_SESSION_AGENT";

/// Conservative `sun_path` limit (macOS is the smallest at 104).
#[cfg(test)]
const SUN_PATH_MAX: usize = 104;
/// A session socket path must be shorter than this to stay inline.
const SOCKET_PATH_LIMIT: usize = 100;

unsafe extern "C" {
    #[link_name = "getuid"]
    fn libc_getuid() -> u32;
}

/// FNV-1a, 32-bit: deterministic across Rust toolchains/versions, unlike
/// `std::hash::DefaultHasher`.
fn fnv1a(bytes: &[u8]) -> u32 {
    bytes
        .iter()
        .fold(0x811c9dc5u32, |h, &b| (h ^ b as u32).wrapping_mul(0x01000193))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Home(PathBuf);

impl Home {
    /// `$RELAY_HOME`, else `$HOME/.relay`.
    pub fn resolve() -> Result<Self> {
        if let Some(p) = std::env::var_os(HOME_ENV) {
            return Ok(Self(PathBuf::from(p)));
        }
        let home = std::env::var_os("HOME").context("neither RELAY_HOME nor HOME is set")?;
        Ok(Self(PathBuf::from(home).join(".relay")))
    }

    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self(path.into())
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
    pub fn plugins_dir(&self) -> PathBuf {
        self.0.join("plugins")
    }
    /// User overrides for the detection registry (`<cli>.yaml`).
    pub fn detect_dir(&self) -> PathBuf {
        self.0.join("detect")
    }
    /// Settings files `rl new` writes so CLIs report back (`claude.json`).
    pub fn hooks_dir(&self) -> PathBuf {
        self.0.join("hooks")
    }
    /// `$TMPDIR/rl-{uid}-{fnv1a(home)}`: short and per-home, for a socket
    /// path `sockaddr_un` would not take (~104 bytes on macOS, 108 on Linux).
    /// It is derived from the home path with a fixed hash (not
    /// `DefaultHasher`, whose output isn't stable across toolchains), so
    /// nothing needs to be written down.
    fn short_socket_dir(&self) -> PathBuf {
        let hash = fnv1a(self.0.as_os_str().as_encoded_bytes());
        let uid = unsafe { libc_getuid() };
        std::env::temp_dir().join(format!("rl-{uid}-{hash:08x}"))
    }
    pub fn sessions_dir(&self) -> PathBuf {
        self.0.join("sessions")
    }
    pub fn session_dir(&self, name: &str) -> PathBuf {
        self.sessions_dir().join(name)
    }
    pub fn state_dir(&self) -> PathBuf {
        self.0.join("state")
    }
    pub fn mail_dir(&self) -> PathBuf {
        self.0.join("mail")
    }
    /// Which of the harnesses' own sessions you are attached to from the
    /// list now: a file each, there while the attach lasts.
    pub fn attached_dir(&self) -> PathBuf {
        self.0.join("attached")
    }
    /// Your notes on files opened in the reader (`/open`): one file per
    /// document, named by its path, kept outside the document.
    pub fn notes_dir(&self) -> PathBuf {
        self.0.join("notes")
    }
    /// The markdown files a session Relay does not hold wrote, as its hooks
    /// told (or it asked you to read with `show`): `wrote/<agent>/<id>.json`.
    /// A held session keeps its own in its folder (`wrote.json`).
    pub fn wrote_dir(&self) -> PathBuf {
        self.0.join("wrote")
    }
    /// Which files you have read in the reader, and as they stood then.
    pub fn read_json(&self) -> PathBuf {
        self.0.join("read.json")
    }
    /// The topics that have a coordinator, a folder each (`store::topic`).
    pub fn topics_dir(&self) -> PathBuf {
        self.0.join("topics")
    }
    /// Your to-do list (`/todo`).
    pub fn todo_json(&self) -> PathBuf {
        self.0.join("todo.json")
    }
    pub fn config_json(&self) -> PathBuf {
        self.0.join("config.json")
    }
    /// `sessions/<name>/sock`, unless that is too long for `sockaddr_un`:
    /// then `<short socket dir>/<name>.sock`. That directory sits in a temp
    /// dir other users can write to and its name is theirs to work out, so
    /// it is made 0700 and used only while it is a real directory of this
    /// user's that no one else can enter: one another user made first would
    /// let them swap the holder's socket for theirs.
    pub fn session_socket_for(&self, name: &str) -> std::io::Result<PathBuf> {
        let inline = self.session_dir(name).join("sock");
        if inline.as_os_str().len() < SOCKET_PATH_LIMIT {
            return Ok(inline);
        }
        let dir = self.short_socket_dir();
        private_dir(&dir)?;
        Ok(dir.join(format!("{name}.sock")))
    }
    /// Creates the home itself, `sessions/`, `state/` and `mail/`, all 0700:
    /// what is kept under the home (notes quoting replies, the files a
    /// session wrote) is the user's alone. Idempotent.
    pub fn ensure_store(&self) -> std::io::Result<()> {
        for d in [self.0.clone(), self.sessions_dir(), self.state_dir(), self.mail_dir()] {
            std::fs::create_dir_all(&d)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700))?;
            }
        }
        Ok(())
    }
    /// The home made 0700 when it is there; nothing is created. For what
    /// must write nothing it need not (a hook).
    pub fn close_if_there(&self) {
        use std::os::unix::fs::PermissionsExt;
        if std::fs::symlink_metadata(&self.0).is_ok_and(|m| m.is_dir()) {
            let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o700));
        }
    }
}

/// Makes `dir` (0700) or takes the one there, but only when it is a
/// directory, not a link, owned by this user and closed to everyone else.
fn private_dir(dir: &Path) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    match std::fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let m = std::fs::symlink_metadata(dir)?;
    let uid = unsafe { libc_getuid() };
    if !m.file_type().is_dir() || m.uid() != uid || m.mode() & 0o077 != 0 {
        return Err(Error::new(
            ErrorKind::PermissionDenied,
            format!(
                "{} is not a private directory of this user (owner {}, mode {:o}); remove it",
                dir.display(),
                m.uid(),
                m.mode() & 0o7777
            ),
        ));
    }
    Ok(())
}

static OWN_EXE: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();

/// This process's executable, as it was when the process started: read
/// once, the first time it is asked (`main` asks first thing), and kept.
/// Asked again later, `current_exe` can be wrong: on Linux it reads
/// `/proc/self/exe`, which is `<path> (deleted)` once a new build was
/// renamed over the file. The path is what an `exec` of a new build takes.
pub fn own_exe() -> Option<&'static Path> {
    OWN_EXE.get_or_init(|| std::env::current_exe().ok()).as_deref()
}

/// Finds a sibling Relay binary: `$<env_var>`, else next to this executable
/// (`own_exe`), else bare `name` for `PATH` lookup.
pub fn locate_bin(name: &str, env_var: &str) -> PathBuf {
    if let Some(p) = std::env::var_os(env_var) {
        return PathBuf::from(p);
    }
    if let Some(me) = own_exe() {
        let sibling = me.with_file_name(name);
        if sibling.is_file() {
            return sibling;
        }
    }
    PathBuf::from(name)
}

/// Whether process `pid` is there: one that `kill(pid, 0)` finds, or that
/// is another user's (`EPERM`). Pid 0 (which would ask of this process
/// group) and pids past `i32` are not.
pub fn pid_alive(pid: u32) -> bool {
    use nix::errno::Errno;
    use nix::sys::signal::kill;
    use nix::unistd::Pid;
    match i32::try_from(pid) {
        Ok(p) if p > 0 => matches!(kill(Pid::from_raw(p), None), Ok(()) | Err(Errno::EPERM)),
        _ => false,
    }
}

/// Whether `s` can name one file in a folder of Relay's and stay in it: a
/// held session's name, an agent's, a session id. Not empty, no `/`, `\`
/// or NUL, and no leading `.` (so neither `.` nor `..`, nor a hidden file
/// beside Relay's own tmp and lock files).
pub fn is_component(s: &str) -> bool {
    !s.is_empty() && !s.starts_with('.') && !s.contains(['/', '\\', '\0'])
}

/// Renders a path with `$HOME` collapsed to `~`, for humans.
pub fn display_path(p: &Path) -> String {
    if let Some(home) = std::env::var_os("HOME")
        && let Ok(rest) = p.strip_prefix(&home)
    {
        return format!("~/{}", rest.display());
    }
    p.display().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_component_stays_in_its_folder() {
        for ok in ["a", "s1", "claude", "my-app-2", "a.b", "a..b"] {
            assert!(is_component(ok), "{ok}");
        }
        for bad in ["", ".", "..", "../x", "a/b", "/a", ".hidden", "a\\b", "a\0b"] {
            assert!(!is_component(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_pid_is_alive_while_its_process_is_and_never_zero() {
        assert!(pid_alive(std::process::id()));
        assert!(pid_alive(1), "another user's process is there too");
        assert!(!pid_alive(0));
        assert!(!pid_alive(u32::MAX));
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        assert!(!pid_alive(pid));
    }

    #[test]
    fn a_short_home_keeps_the_socket_in_the_session_dir() {
        let home = Home::at("/h");
        assert_eq!(home.sessions_dir(), Path::new("/h/sessions"));
        assert_eq!(home.state_dir(), Path::new("/h/state"));
        assert_eq!(home.mail_dir(), Path::new("/h/mail"));
        assert_eq!(home.notes_dir(), Path::new("/h/notes"));
        assert_eq!(home.config_json(), Path::new("/h/config.json"));
        assert_eq!(home.session_socket_for("a").unwrap(), Path::new("/h/sessions/a/sock"));
    }

    #[test]
    fn a_long_home_gets_a_short_socket_under_the_fallback_dir() {
        use std::os::unix::fs::PermissionsExt;
        let long = PathBuf::from("/tmp").join("z".repeat(120));
        let home = Home::at(&long);
        let sock = home.session_socket_for("a").unwrap();
        assert!(sock.as_os_str().len() < SUN_PATH_MAX, "{}", sock.display());
        assert!(sock.starts_with(home.short_socket_dir()));
        assert_eq!(sock.file_name().unwrap(), "a.sock");
        let dir = sock.parent().unwrap();
        assert!(dir.is_dir());
        assert_eq!(std::fs::metadata(dir).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(
            sock,
            Home::at(&long).session_socket_for("a").unwrap(),
            "must be deterministic"
        );
        let other = Home::at(long.join("y")).session_socket_for("a").unwrap();
        assert_ne!(sock.parent(), other.parent(), "must differ per home");
        let _ = std::fs::remove_dir(sock.parent().unwrap());
        let _ = std::fs::remove_dir(other.parent().unwrap());
    }

    #[test]
    fn a_socket_dir_others_can_enter_or_a_link_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let fresh = tmp.path().join("fresh");
        private_dir(&fresh).unwrap();
        private_dir(&fresh).unwrap();
        let open = tmp.path().join("open");
        std::fs::create_dir(&open).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o777)).unwrap();
        let e = private_dir(&open).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied, "{e}");
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&fresh, &link).unwrap();
        assert!(private_dir(&link).is_err(), "a link is not taken");
        let file = tmp.path().join("file");
        std::fs::write(&file, "").unwrap();
        assert!(private_dir(&file).is_err(), "a file is not taken");
    }

    #[test]
    fn ensure_store_makes_the_home_and_three_dirs_private() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let home = Home::at(tmp.path().join("relay"));
        std::fs::create_dir(home.path()).unwrap();
        std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        home.ensure_store().unwrap();
        home.ensure_store().unwrap();
        for d in [
            home.path().to_path_buf(),
            home.sessions_dir(),
            home.state_dir(),
            home.mail_dir(),
        ] {
            assert!(d.is_dir());
            assert_eq!(
                std::fs::metadata(&d).unwrap().permissions().mode() & 0o777,
                0o700,
                "{}",
                d.display()
            );
        }
    }
}
