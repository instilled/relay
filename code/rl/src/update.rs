//! Keeping a release install up to date: once a day, while the list runs,
//! Relay asks GitHub for its latest release and, where `setup.update` is
//! `auto`, installs it as `install.sh` does: the release's own `install.sh`
//! run on this `rl`'s folder (a copy beside, the old file removed, the copy
//! renamed in), so a running `rl` keeps its file and `rebuilt` carries `rl
//! mcp` over. With `notify` (or never asked) the footer only says a release
//! is out (`/update`); with `off` nothing is asked of GitHub.
//!
//! A build from a checkout (`dev`) never checks and never updates itself.
//!
//! What the last check found is kept in `$RELAY_HOME/update/state.json`,
//! and the release's notes in `update/whats-new.md` (`/whatsnew`).

pub use crate::config::UpdateMode;
use anyhow::{Context, Result, bail};
use jiff::Timestamp;
use rl_core::Home;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

/// How long a check holds before the next.
pub const EVERY: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// How long the footer says what arrived, unless `/whatsnew` is opened
/// first.
pub const SAID_FOR: std::time::Duration = std::time::Duration::from_secs(7 * 24 * 60 * 60);

/// This build's version: `2026.12100820-8bfda4ff2`, a release's tag.
pub fn ours() -> &'static str {
    env!("RL_VERSION")
}

/// A build from a checkout: never updated from releases.
pub fn dev() -> bool {
    rl_core::RELEASE == "dev"
}

/// A release, as GitHub says it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    pub tag: String,
    /// Its notes, in Markdown: the pull requests it brings.
    #[serde(default)]
    pub notes: String,
}

/// A release installed by an update.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Installed {
    pub from: String,
    pub to: String,
    pub at: Timestamp,
    /// `/whatsnew` was opened since.
    #[serde(default)]
    pub seen: bool,
}

/// What the last check found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    pub checked: Option<Timestamp>,
    pub latest: Option<Release>,
    pub installed: Option<Installed>,
    /// Why the last install did not happen.
    pub failed: Option<String>,
}

/// `$RELAY_HOME/update`.
pub fn dir(home: &Home) -> PathBuf {
    home.path().join("update")
}

pub fn state_file(home: &Home) -> PathBuf {
    dir(home).join("state.json")
}

/// The latest release's notes, for the reader.
pub fn whats_new(home: &Home) -> PathBuf {
    dir(home).join("whats-new.md")
}

pub fn load(home: &Home) -> State {
    std::fs::read(state_file(home))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save(home: &Home, s: &State) -> Result<()> {
    std::fs::create_dir_all(dir(home))?;
    rl_detect::drift::write_atomic(&state_file(home), &serde_json::to_vec_pretty(s)?)?;
    Ok(())
}

/// When a tag was released, to the minute (UTC): `2026.12101448` of
/// `2026.12101448-73aad0daa`. Fixed width, so they sort as text.
pub fn stamp(tag: &str) -> Option<&str> {
    let d = tag.get(..13)?;
    let b = d.as_bytes();
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    (digits(0..4) && b[4] == b'.' && digits(5..13)).then_some(d)
}

/// Whether `tag` is a release to update `ours` to: another, and released
/// no earlier than ours (never a step back).
pub fn newer(tag: &str, ours: &str) -> bool {
    tag != ours && stamp(tag).zip(stamp(ours)).is_some_and(|(t, o)| t >= o)
}

/// Where releases are: `RELAY_RELEASE_URL` (as for `install.sh`), else the
/// repository's.
fn releases() -> String {
    std::env::var("RELAY_RELEASE_URL")
        .unwrap_or_else(|_| format!("https://github.com/{}/releases", crate::report::repo()))
}

/// Where the latest release is asked for: `RELAY_RELEASE_API`, else
/// GitHub's API.
fn latest_api() -> String {
    std::env::var("RELAY_RELEASE_API")
        .unwrap_or_else(|_| format!("https://api.github.com/repos/{}/releases/latest", crate::report::repo()))
}

/// `curl` on `url`: what it said, or into `to`.
fn curl(url: &str, to: Option<&Path>) -> Result<String> {
    let mut c = Command::new("curl");
    c.args(["-fsSL", "--max-time", "30", url])
        .stdin(std::process::Stdio::null());
    if let Some(to) = to {
        c.arg("-o").arg(to);
    }
    let out = c.output().context("running curl")?;
    if !out.status.success() {
        bail!("curl {url}: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The latest release, as GitHub says.
pub fn fetch_latest() -> Result<Release> {
    #[derive(Deserialize)]
    struct Api {
        tag_name: String,
        #[serde(default)]
        body: Option<String>,
    }
    let said = curl(&latest_api(), None)?;
    let a: Api = serde_json::from_str(&said).context("reading the latest release")?;
    Ok(Release {
        tag: a.tag_name,
        notes: a.body.unwrap_or_default(),
    })
}

/// The folder this `rl` is in, where an update can replace it: not a
/// build from a checkout, not a link, a folder it may write in.
pub fn bin_dir() -> Result<PathBuf> {
    if dev() {
        bail!("this rl is a build from a checkout: update it with git pull and scripts/install");
    }
    let exe = rl_core::own_exe().context("where this rl is is not known")?;
    if std::fs::symlink_metadata(exe).is_ok_and(|m| m.file_type().is_symlink()) {
        bail!("{} is a link: update what it links to", exe.display());
    }
    let dir = exe.parent().context("this rl is in no folder")?;
    let probe = dir.join(format!(".rl-update-{}", std::process::id()));
    std::fs::write(&probe, b"").with_context(|| format!("{} cannot be written to", dir.display()))?;
    let _ = std::fs::remove_file(&probe);
    Ok(dir.to_path_buf())
}

/// Installs release `tag` in `bin` with that release's own `install.sh`,
/// fetched into `scratch`.
pub fn install(tag: &str, bin: &Path, scratch: &Path) -> Result<()> {
    std::fs::create_dir_all(scratch)?;
    let script = scratch.join("install.sh");
    curl(&format!("{}/download/{tag}/install.sh", releases()), Some(&script))?;
    let out = Command::new("/bin/sh")
        .arg(&script)
        .arg("--version")
        .arg(tag)
        .arg("--bin-dir")
        .arg(bin)
        .stdin(std::process::Stdio::null())
        .output()
        .context("running install.sh")?;
    let _ = std::fs::remove_file(&script);
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr);
        bail!("install.sh: {}", said.trim().lines().last().unwrap_or("failed"));
    }
    Ok(())
}

/// What a check came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Not asked: a build from a checkout, `off`, or not due.
    NotAsked,
    /// This is the latest.
    Latest,
    /// `tag` is out, not installed.
    Out(String),
    /// `tag` was installed.
    Installed(String),
    /// `tag` is out, and installing it failed: why.
    Failed(String, String),
}

impl Outcome {
    /// As it is said once done.
    pub fn said(&self) -> String {
        match self {
            Outcome::NotAsked => String::new(),
            Outcome::Latest => format!("relay {} is the latest", ours()),
            Outcome::Out(t) => format!("relay {t} is out · /update"),
            Outcome::Installed(t) => format!("updated to relay {t} · /whatsnew · /restart"),
            Outcome::Failed(t, why) => format!("relay {t} did not install: {why}"),
        }
    }
}

/// What a check needs of the world, so tests need none of it.
pub struct World<'a> {
    pub ours: &'a str,
    pub dev: bool,
    pub now: Timestamp,
    pub fetch: &'a dyn Fn() -> Result<Release>,
    pub install: &'a dyn Fn(&str) -> Result<()>,
}

/// A check: asked of GitHub where `force` or due and `mode` is not `off`;
/// installed where `mode` is `auto` or `force`.
pub fn check_with(home: &Home, mode: UpdateMode, force: bool, w: &World) -> Result<Outcome> {
    if w.dev || (mode == UpdateMode::Off && !force) {
        return Ok(Outcome::NotAsked);
    }
    let mut s = load(home);
    let due = s
        .checked
        .is_none_or(|c| w.now.duration_since(c).unsigned_abs() >= EVERY || c > w.now);
    if !force && !due {
        return Ok(Outcome::NotAsked);
    }
    let latest = (w.fetch)()?;
    s.checked = Some(w.now);
    s.latest = Some(latest.clone());
    std::fs::create_dir_all(dir(home))?;
    std::fs::write(
        whats_new(home),
        format!("# What's new in relay {}\n\n{}\n", latest.tag, latest.notes.trim()),
    )?;
    let installed_already = s.installed.as_ref().is_some_and(|i| i.to == latest.tag);
    let outcome = if !newer(&latest.tag, w.ours) || installed_already {
        Outcome::Latest
    } else if mode == UpdateMode::Auto || force {
        match (w.install)(&latest.tag) {
            Ok(()) => {
                s.installed = Some(Installed {
                    from: w.ours.to_string(),
                    to: latest.tag.clone(),
                    at: w.now,
                    seen: false,
                });
                s.failed = None;
                Outcome::Installed(latest.tag.clone())
            }
            Err(e) => {
                s.failed = Some(format!("{e:#}"));
                Outcome::Failed(latest.tag.clone(), format!("{e:#}"))
            }
        }
    } else {
        Outcome::Out(latest.tag.clone())
    };
    save(home, &s)?;
    Ok(outcome)
}

/// A check as it runs: GitHub asked, this `rl`'s folder installed in.
pub fn check(home: &Home, mode: UpdateMode, force: bool) -> Result<Outcome> {
    let install = |tag: &str| install(tag, &bin_dir()?, &dir(home));
    check_with(
        home,
        mode,
        force,
        &World {
            ours: ours(),
            dev: dev(),
            now: Timestamp::now(),
            fetch: &fetch_latest,
            install: &install,
        },
    )
}

/// How updates go here now: `setup.update`, else `notify`.
pub fn mode(home: &Home) -> UpdateMode {
    crate::config::Config::load(home).map_or(UpdateMode::Notify, |c| c.setup.update_mode())
}

/// The footer's word on updates, by what the last check found: what was
/// installed (until `/whatsnew` is opened, or for `SAID_FOR`), else a
/// release that is out, else none.
pub fn notice_of(s: &State, ours: &str, now: Timestamp, dev: bool) -> Option<String> {
    if dev {
        return None;
    }
    if let Some(i) = &s.installed
        && !i.seen
        && now.duration_since(i.at).unsigned_abs() < SAID_FOR
    {
        let restart = if i.to == ours { "" } else { " · /restart" };
        return Some(format!("updated to relay {} · /whatsnew{restart}", i.to));
    }
    let l = s.latest.as_ref()?;
    if !newer(&l.tag, ours) || s.installed.as_ref().is_some_and(|i| i.to == l.tag) {
        return None;
    }
    Some(match &s.failed {
        Some(_) => format!("relay {} is out (it did not install) · /update", l.tag),
        None => format!("relay {} is out · /update", l.tag),
    })
}

/// The footer's word on updates now.
pub fn notice(home: &Home) -> Option<String> {
    notice_of(&load(home), ours(), Timestamp::now(), dev())
}

/// `/whatsnew` was opened: the footer stops saying what arrived.
pub fn seen(home: &Home) -> Result<()> {
    let mut s = load(home);
    if let Some(i) = s.installed.as_mut().filter(|i| !i.seen) {
        i.seen = true;
        save(home, &s)?;
    }
    Ok(())
}

/// `rl update`: checked now, and installed unless `check_only`.
pub fn command(home: &Home, check_only: bool, out: &mut dyn std::io::Write) -> Result<()> {
    if dev() {
        writeln!(
            out,
            "this rl ({}) is a build from a checkout: update it with git pull and scripts/install",
            ours()
        )?;
        return Ok(());
    }
    let mode = if check_only {
        UpdateMode::Notify
    } else {
        UpdateMode::Auto
    };
    let o = check(home, mode, true)?;
    match &o {
        Outcome::Installed(_) => {
            writeln!(out, "{}", o.said().replace(" · /whatsnew · /restart", ""))?;
            writeln!(out, "what's new: {}", whats_new(home).display())?;
        }
        Outcome::Out(t) => writeln!(out, "relay {t} is out: rl update installs it")?,
        Outcome::Failed(..) => bail!("{}", o.said()),
        _ => writeln!(out, "{}", o.said())?,
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn at(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn home() -> (tempfile::TempDir, Home) {
        let t = tempfile::tempdir().unwrap();
        let h = Home::at(t.path().join("relay"));
        (t, h)
    }

    #[test]
    fn a_newer_tag_is_another_released_no_earlier_than_ours() {
        let ours = "2026.12101448-8bfda4ff2";
        assert_eq!(stamp(ours), Some("2026.12101448"));
        assert_eq!(stamp("v1"), None);
        assert_eq!(stamp("2026.12-10-8bfda4ff2"), None, "the old scheme is not a release");
        assert!(newer("2026.12140900-aaaaaaaaa", ours));
        assert!(newer("2026.12101530-bbbbbbbbb", ours), "later the same day");
        assert!(!newer(ours, ours));
        assert!(!newer("2026.12100820-ccccccccc", ours), "earlier the same day");
        assert!(!newer("2026.11271000-d07c18115", ours), "never a step back");
        assert!(!newer("latest", ours));
        assert!(!newer("2026.12140900-aaaaaaaaa", "dev-abc"), "a dev build has no stamp");
    }

    struct Run {
        fetched: RefCell<u32>,
        installed: RefCell<Vec<String>>,
    }

    fn run(home: &Home, mode: UpdateMode, force: bool, now: &str, latest: &str, ok: bool, r: &Run) -> Outcome {
        let fetch = || {
            *r.fetched.borrow_mut() += 1;
            Ok(Release {
                tag: latest.to_string(),
                notes: "* ctrl+g annotates by @a in #258".into(),
            })
        };
        let install = |tag: &str| {
            r.installed.borrow_mut().push(tag.to_string());
            if ok { Ok(()) } else { bail!("no network") }
        };
        check_with(
            home,
            mode,
            force,
            &World {
                ours: "2026.12100820-8bfda4ff2",
                dev: false,
                now: at(now),
                fetch: &fetch,
                install: &install,
            },
        )
        .unwrap()
    }

    fn fresh() -> Run {
        Run {
            fetched: RefCell::new(0),
            installed: RefCell::new(vec![]),
        }
    }

    #[test]
    fn auto_installs_once_a_day_and_says_what_arrived() {
        let (_t, h) = home();
        let r = fresh();
        let new = "2026.12141000-aaaaaaaaa";
        let o = run(&h, UpdateMode::Auto, false, "2026-12-14T10:00:00Z", new, true, &r);
        assert_eq!(o, Outcome::Installed(new.into()));
        assert_eq!(*r.installed.borrow(), [new]);
        let notes = std::fs::read_to_string(whats_new(&h)).unwrap();
        assert_eq!(
            notes,
            "# What's new in relay 2026.12141000-aaaaaaaaa\n\n* ctrl+g annotates by @a in #258\n"
        );
        let s = load(&h);
        assert_eq!(
            notice_of(&s, "2026.12100820-8bfda4ff2", at("2026-12-14T11:00:00Z"), false).as_deref(),
            Some("updated to relay 2026.12141000-aaaaaaaaa · /whatsnew · /restart")
        );
        assert_eq!(
            notice_of(&s, new, at("2026-12-14T11:00:00Z"), false).as_deref(),
            Some("updated to relay 2026.12141000-aaaaaaaaa · /whatsnew"),
            "restarted: no /restart"
        );
        assert_eq!(
            notice_of(&s, new, at("2026-12-22T11:00:00Z"), false),
            None,
            "a week on: said enough"
        );
        // Not due again within the day; and the installed one is not
        // installed again by the old rl still running.
        let o = run(&h, UpdateMode::Auto, false, "2026-12-14T20:00:00Z", new, true, &r);
        assert_eq!(o, Outcome::NotAsked);
        assert_eq!(*r.fetched.borrow(), 1);
        let o = run(&h, UpdateMode::Auto, false, "2026-12-15T11:00:00Z", new, true, &r);
        assert_eq!(o, Outcome::Latest);
        assert_eq!(r.installed.borrow().len(), 1);
        seen(&h).unwrap();
        assert_eq!(notice_of(&load(&h), new, at("2026-12-15T12:00:00Z"), false), None);
    }

    #[test]
    fn notify_says_a_release_is_out_and_off_asks_nothing() {
        let (_t, h) = home();
        let r = fresh();
        let new = "2026.12141000-aaaaaaaaa";
        let o = run(&h, UpdateMode::Notify, false, "2026-12-14T10:00:00Z", new, true, &r);
        assert_eq!(o, Outcome::Out(new.into()));
        assert!(r.installed.borrow().is_empty());
        assert_eq!(
            notice_of(&load(&h), "2026.12100820-8bfda4ff2", at("2026-12-14T10:00:00Z"), false).as_deref(),
            Some("relay 2026.12141000-aaaaaaaaa is out · /update")
        );
        assert_eq!(
            notice_of(&load(&h), "2026.12100820-8bfda4ff2", at("2026-12-14T10:00:00Z"), true),
            None,
            "a dev build is told nothing"
        );
        // `/update`: forced, installed whatever the mode.
        let o = run(&h, UpdateMode::Notify, true, "2026-12-14T10:05:00Z", new, true, &r);
        assert_eq!(o, Outcome::Installed(new.into()));

        let (_t, h) = home();
        let r = fresh();
        let o = run(&h, UpdateMode::Off, false, "2026-12-14T10:00:00Z", new, true, &r);
        assert_eq!(o, Outcome::NotAsked);
        assert_eq!(*r.fetched.borrow(), 0, "off: GitHub never asked");
        assert!(!state_file(&h).exists());
    }

    #[test]
    fn a_failed_install_is_said_and_tried_again_next_time() {
        let (_t, h) = home();
        let r = fresh();
        let new = "2026.12141000-aaaaaaaaa";
        let o = run(&h, UpdateMode::Auto, false, "2026-12-14T10:00:00Z", new, false, &r);
        assert_eq!(o, Outcome::Failed(new.into(), "no network".into()));
        assert_eq!(
            notice_of(&load(&h), "2026.12100820-8bfda4ff2", at("2026-12-14T10:00:00Z"), false).as_deref(),
            Some("relay 2026.12141000-aaaaaaaaa is out (it did not install) · /update")
        );
        let o = run(&h, UpdateMode::Auto, false, "2026-12-15T10:00:00Z", new, true, &r);
        assert_eq!(o, Outcome::Installed(new.into()));
        assert_eq!(load(&h).failed, None);
    }

    #[test]
    fn the_latest_already_is_nothing_to_do() {
        let (_t, h) = home();
        let r = fresh();
        let o = run(
            &h,
            UpdateMode::Auto,
            false,
            "2026-12-14T10:00:00Z",
            "2026.12100820-8bfda4ff2",
            true,
            &r,
        );
        assert_eq!(o, Outcome::Latest);
        assert!(r.installed.borrow().is_empty());
        assert_eq!(
            notice_of(&load(&h), "2026.12100820-8bfda4ff2", at("2026-12-14T10:00:00Z"), false),
            None
        );
    }
}
