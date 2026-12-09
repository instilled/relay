//! `~/.relay/` — one place for everything user-level. `RELAY_HOME` overrides
//! it, which is also how tests stay out of the real one.

pub mod atomic;
pub mod state;
pub mod time;

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

pub const HOME_ENV: &str = "RELAY_HOME";

/// The release this was built as, named by its day (`2026.11-17`):
/// `RELAY_RELEASE` at build time, which the release workflow sets; `dev` for
/// any other build. `rl --version` adds the commit, which tells two releases
/// of a day apart (`2026.11-17-a1b2c3d4e`, the release's tag too). Cargo's own version is a
/// placeholder.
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
    pub fn config_json(&self) -> PathBuf {
        self.0.join("config.json")
    }
    /// `sessions/<name>/sock`, unless that is too long for `sockaddr_un`:
    /// then `<short socket dir>/<name>.sock` (the directory is created, 0700).
    pub fn session_socket_for(&self, name: &str) -> PathBuf {
        let inline = self.session_dir(name).join("sock");
        if inline.as_os_str().len() < SOCKET_PATH_LIMIT {
            return inline;
        }
        let dir = self.short_socket_dir();
        let _ = std::fs::create_dir_all(&dir);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        }
        dir.join(format!("{name}.sock"))
    }
    /// Creates `sessions/`, `state/` and `mail/` (0700). Idempotent.
    pub fn ensure_store(&self) -> std::io::Result<()> {
        for d in [self.sessions_dir(), self.state_dir(), self.mail_dir()] {
            std::fs::create_dir_all(&d)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700))?;
            }
        }
        Ok(())
    }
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
    fn a_short_home_keeps_the_socket_in_the_session_dir() {
        let home = Home::at("/h");
        assert_eq!(home.sessions_dir(), Path::new("/h/sessions"));
        assert_eq!(home.state_dir(), Path::new("/h/state"));
        assert_eq!(home.mail_dir(), Path::new("/h/mail"));
        assert_eq!(home.notes_dir(), Path::new("/h/notes"));
        assert_eq!(home.config_json(), Path::new("/h/config.json"));
        assert_eq!(home.session_socket_for("a"), Path::new("/h/sessions/a/sock"));
    }

    #[test]
    fn a_long_home_gets_a_short_socket_under_the_fallback_dir() {
        let long = PathBuf::from("/tmp").join("z".repeat(120));
        let home = Home::at(&long);
        let sock = home.session_socket_for("a");
        assert!(sock.as_os_str().len() < SUN_PATH_MAX, "{}", sock.display());
        assert!(sock.starts_with(home.short_socket_dir()));
        assert_eq!(sock.file_name().unwrap(), "a.sock");
        assert!(sock.parent().unwrap().is_dir());
        assert_eq!(sock, Home::at(&long).session_socket_for("a"), "must be deterministic");
        let other = Home::at(long.join("y")).session_socket_for("a");
        assert_ne!(sock.parent(), other.parent(), "must differ per home");
        let _ = std::fs::remove_dir(sock.parent().unwrap());
        let _ = std::fs::remove_dir(other.parent().unwrap());
    }

    #[test]
    fn ensure_store_makes_the_three_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let home = Home::at(tmp.path().join("relay"));
        home.ensure_store().unwrap();
        home.ensure_store().unwrap();
        for d in [home.sessions_dir(), home.state_dir(), home.mail_dir()] {
            assert!(d.is_dir());
        }
    }
}
