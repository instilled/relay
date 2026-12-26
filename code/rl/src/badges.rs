//! Workspace badges: what a configured command says beside a git folder's
//! branch on its header. Provisional — the contract the plugin host
//! takes over: a command in, its first line out.
//!
//! Asked for on a list refresh and answered from memory. A folder and branch not
//! asked about yet, or not for `every`, is asked again in the background, and
//! a later refresh carries the answer; a new branch is a new question. Nothing
//! runs unless something is showing the list, and one folder is never asked
//! twice at once.

use crate::asked::Asked;
use crate::git::Checkout;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

/// How long an answer stands before it is asked again.
pub const EVERY: Duration = Duration::from_secs(5 * 60);
/// How long a badge command may take before it counts as saying nothing.
pub const WAIT: Duration = Duration::from_secs(10);
/// The longest a badge may be, in characters.
const LONGEST: usize = 40;

type Key = (PathBuf, String, Vec<String>);

pub struct Badges {
    plugins: PathBuf,
    every: Duration,
    wait: Duration,
    kept: Asked<Key, Vec<String>>,
}

impl Badges {
    pub fn new(plugins: PathBuf, every: Duration, wait: Duration) -> Self {
        Self {
            plugins,
            every,
            wait,
            kept: Asked::default(),
        }
    }

    /// What `commands` last said of a checkout, asking again when due. A
    /// detached HEAD has no branch to ask about.
    pub fn of(&self, c: &Checkout, commands: &[String]) -> Vec<String> {
        let Some(branch) = &c.branch else {
            return vec![];
        };
        if commands.is_empty() {
            return vec![];
        }
        let key: Key = (c.path.clone(), branch.clone(), commands.to_vec());
        if self.kept.claim(&key, |_, ago| ago >= self.every) {
            let (kept, plugins, wait, key) = (self.kept.clone(), self.plugins.clone(), self.wait, key.clone());
            tokio::spawn(async move {
                let (dir, branch, commands) = &key;
                let mut said = Vec::new();
                for cmd in commands {
                    if let Some(line) = ask(cmd, dir, branch, &plugins, wait).await {
                        said.push(line);
                    }
                }
                kept.answer(&key, Some(said));
            });
        }
        self.kept.said(&key, Duration::MAX).unwrap_or_default()
    }
}

/// One badge command's first line, or nothing: it failed, printed nothing,
/// or took longer than `wait`.
async fn ask(cmd: &str, dir: &Path, branch: &str, plugins: &Path, wait: Duration) -> Option<String> {
    let path = match std::env::var_os("PATH") {
        Some(p) => {
            let mut all = vec![plugins.to_path_buf()];
            all.extend(std::env::split_paths(&p));
            std::env::join_paths(all).ok()?
        }
        None => plugins.as_os_str().to_owned(),
    };
    let child = Command::new("sh")
        .process_group(0)
        .arg("-c")
        .arg(cmd)
        .current_dir(dir)
        .env("PATH", path)
        .env("RELAY_WORKSPACE", dir)
        .env("RELAY_BRANCH", branch)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    let group = child.id();
    let Ok(out) = tokio::time::timeout(wait, child.wait_with_output()).await else {
        // Its group goes too: what the plugin started would outlive `sh`.
        if let Some(g) = group.and_then(|g| i32::try_from(g).ok()) {
            let _ = nix::sys::signal::killpg(nix::unistd::Pid::from_raw(g), nix::sys::signal::Signal::SIGKILL);
        }
        return None;
    };
    let out = out.ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().map(str::trim).find(|l| !l.is_empty())?;
    Some(line.chars().take(LONGEST).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn checkout(dir: &Path, branch: Option<&str>) -> Checkout {
        Checkout {
            path: dir.to_path_buf(),
            branch: branch.map(Into::into),
            detached: None,
            worktrees: 0,
            done: 0,
            pr: None,
            badges: vec![],
        }
    }

    #[tokio::test]
    async fn a_badge_is_a_commands_first_line_asked_again_when_due() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("repo");
        let plugins = tmp.path().join("plugins");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&plugins).unwrap();
        // A badge in plugins/, found by name, counting how often it is asked.
        let count = tmp.path().join("count");
        std::fs::write(
            plugins.join("pr"),
            format!(
                "#!/bin/sh\necho x >> {}\nprintf '\\n  PR #7 on %s  \\nmore\\n' \"$RELAY_BRANCH\"\n",
                count.display()
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(plugins.join("pr"), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let asked = || std::fs::read_to_string(&count).map(|s| s.lines().count()).unwrap_or(0);
        let cmds: Vec<String> = ["pr", "exit 3", "true", "basename \"$RELAY_WORKSPACE\""]
            .map(String::from)
            .to_vec();
        // The usual wait: what answers here answers well inside it, however busy the machine.
        // A script run for the first time can take a while — a third of a second on a Mac.
        let b = Badges::new(plugins.clone(), Duration::from_secs(3600), WAIT);
        let main = checkout(&dir, Some("main"));

        // Nothing yet: the first refresh starts the asking.
        assert!(b.of(&main, &cmds).is_empty());
        b.kept.idle().await;
        // The first non-empty line, trimmed; a failure and silence say nothing;
        // the folder is in the environment.
        assert_eq!(b.of(&main, &cmds), ["PR #7 on main", "repo"]);
        b.kept.idle().await;
        // Kept, not asked again before it is due.
        assert_eq!(b.of(&main, &cmds), ["PR #7 on main", "repo"]);
        assert_eq!(asked(), 1);

        // A new branch is a new question.
        let feat = checkout(&dir, Some("feat"));
        assert!(b.of(&feat, &cmds).is_empty());
        b.kept.idle().await;
        assert_eq!(b.of(&feat, &cmds), ["PR #7 on feat", "repo"]);
        assert_eq!(asked(), 2);

        // Once due, asked again — the kept answer stands in the meantime.
        let soon = Badges::new(plugins, Duration::ZERO, WAIT);
        let one = vec!["pr".to_string()];
        soon.of(&main, &one);
        soon.kept.idle().await;
        assert_eq!(asked(), 3);
        assert_eq!(soon.of(&main, &one), ["PR #7 on main"]);
        soon.kept.idle().await;
        assert_eq!(asked(), 4);

        // A detached HEAD, or no badges set: nothing asked.
        assert!(b.of(&checkout(&dir, None), &cmds).is_empty());
        assert!(b.of(&main, &[]).is_empty());
    }

    #[tokio::test]
    async fn a_command_that_takes_too_long_says_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let at = Instant::now();
        let said = ask(
            "sleep 5; echo late",
            tmp.path(),
            "main",
            tmp.path(),
            Duration::from_millis(300),
        )
        .await;
        assert_eq!(said, None);
        assert!(
            at.elapsed() < Duration::from_secs(30),
            "given up at the wait, not at its end"
        );
    }

    #[tokio::test]
    async fn a_command_that_takes_too_long_takes_what_it_started_with_it() {
        let tmp = tempfile::tempdir().unwrap();
        let pid = tmp.path().join("pid");
        let script = format!("sleep 20 & echo $! > '{}'; wait", pid.display());
        let said = ask(&script, tmp.path(), "main", tmp.path(), Duration::from_millis(500)).await;
        assert_eq!(said, None);
        let pid: i32 = std::fs::read_to_string(&pid).unwrap().trim().parse().unwrap();
        let mut gone = false;
        for _ in 0..50 {
            tokio::time::sleep(Duration::from_millis(20)).await;
            if nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None).is_err() {
                gone = true;
                break;
            }
        }
        assert!(gone, "its whole group is killed");
    }
}
