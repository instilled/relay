//! `rl report`: a bug in Relay, or a harness that changed under it
//! (`drift`), as an issue on Relay's GitHub repository. Each is shown as
//! the issue it would be, and posted only on your yes: through `gh` where
//! it is set up, else as a prefilled link for you to open.
//!
//! On a terminal it is a screen (`tui::report`); here is what both it and
//! the plain prompts (`--dry-run`, no terminal) post, and how.
//!
//! A bug's issue carries what `rl doctor` says unless you leave it out, your
//! home folder in it written `~`; nothing of a conversation goes with it.

use crate::drift::{self, Event, RELAY_COMMIT, RELAY_VERSION};
use anyhow::{Context, Result, bail};
use rl_core::Home;
use serde::Deserialize;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Where issues go: `owner/name` of Relay's repository (Cargo.toml's
/// `repository`).
pub fn repo() -> &'static str {
    env!("CARGO_PKG_REPOSITORY")
        .trim_end_matches('/')
        .trim_start_matches("https://github.com/")
}

/// The label a bug is posted with, where the repository has it.
pub const BUG: &str = "bug";

/// How every issue and comment ends.
pub const FOOT: &str = "Reported from `rl report`.\n";

/// The longest prefilled new-issue link printed.
pub const MAX_URL: usize = 7000;

/// `macos aarch64`.
pub fn os() -> String {
    format!("{} {}", std::env::consts::OS, std::env::consts::ARCH)
}

/// A bug's description as it starts: what you said went wrong, and the
/// headings for the rest.
pub fn description(words: &str) -> String {
    format!(
        "### What happened\n\n{}\n\n### What you expected\n\n\n\n### How to make it happen\n\n1. \n",
        words.trim()
    )
}

/// A bug's issue body: its description, the versions, and what `rl doctor`
/// says where it goes with it.
pub fn bug_body(description: &str, doctor: Option<&str>) -> String {
    let mut b = description.trim_end().to_string();
    b.push_str("\n\n### Versions\n\n| | |\n|---|---|\n");
    b.push_str(&format!("| relay | {RELAY_VERSION}-{RELAY_COMMIT} |\n"));
    b.push_str(&format!("| OS | {} |\n\n", os()));
    b.push_str(FOOT);
    with_doctor(&b, doctor)
}

/// `body` with what `rl doctor` says put in before its last line, where
/// there is that.
pub fn with_doctor(body: &str, doctor: Option<&str>) -> String {
    let Some(d) = doctor.map(str::trim_end).filter(|d| !d.is_empty()) else {
        return body.to_string();
    };
    let head = body.strip_suffix(FOOT).unwrap_or(body);
    format!("{head}### rl doctor\n\n```\n{d}\n```\n\n{FOOT}")
}

/// What `rl doctor` says, your home folder in it written `~`.
pub fn doctor_text(home: &Home) -> String {
    let mut out = Vec::new();
    if let Err(e) = drift::doctor(home, &mut out) {
        out.extend(format!("rl doctor: {e:#}\n").bytes());
    }
    let text = String::from_utf8_lossy(&out).into_owned();
    match std::env::var_os("HOME") {
        Some(h) => redact(&text, Path::new(&h)),
        None => text,
    }
}

/// `text` with `home` in it written `~`.
pub fn redact(text: &str, home: &Path) -> String {
    let h = home.to_string_lossy();
    let h = h.trim_end_matches('/');
    if h.is_empty() {
        return text.to_string();
    }
    text.replace(h, "~")
}

/// `s` for a URL's query: all but the unreserved characters escaped.
pub fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// What is said where a body was cut short to fit a link.
pub const CUT: &str = "\n\n_(cut short to fit a link; `rl report --dry-run` prints it whole)_";

/// The prefilled new-issue link for `title` and `body` with `label`, no
/// longer than `MAX_URL`: the body cut short, and said so, where it must be.
pub fn new_issue_url(title: &str, body: &str, label: &str) -> String {
    let url = |b: &str| {
        format!(
            "https://github.com/{}/issues/new?title={}&labels={label}&body={}",
            repo(),
            encode(title),
            encode(b)
        )
    };
    let whole = url(body);
    if whole.len() <= MAX_URL {
        return whole;
    }
    let chars: Vec<char> = body.chars().collect();
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let b: String = chars[..mid].iter().collect::<String>() + CUT;
        if url(&b).len() <= MAX_URL {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    url(&(chars[..lo].iter().collect::<String>() + CUT))
}

/// `gh`, where it is on `PATH` and logged in.
pub struct Gh(PathBuf);

impl Gh {
    pub fn find() -> Option<Gh> {
        let bin = rl_detect::registry::find_bin(&["gh".to_string()])?;
        let ok = Command::new(&bin)
            .args(["auth", "status"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        ok.then_some(Gh(bin))
    }

    fn run(&self, args: &[&str]) -> Result<String> {
        let out = Command::new(&self.0)
            .args(args)
            .stdin(std::process::Stdio::null())
            .output()
            .context("running gh")?;
        if !out.status.success() {
            bail!(
                "gh {}: {}",
                args.first().copied().unwrap_or(""),
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    /// An open issue whose title has `e`'s check and version: its number
    /// and URL.
    pub fn existing(&self, e: &Event) -> Option<(u64, String)> {
        #[derive(Deserialize)]
        struct Issue {
            number: u64,
            url: String,
        }
        let search = format!("{} {} in:title", e.check, e.version);
        let said = self
            .run(&[
                "issue",
                "list",
                "--repo",
                repo(),
                "--search",
                &search,
                "--state",
                "open",
                "--json",
                "number,url",
            ])
            .ok()?;
        let found: Vec<Issue> = serde_json::from_str(&said).ok()?;
        found.into_iter().next().map(|i| (i.number, i.url))
    }

    /// Posts the issue (with `label`, else without where the repository
    /// has no such label): its URL.
    fn create(&self, title: &str, body_file: &Path, label: &str) -> Result<String> {
        let file = body_file.to_string_lossy();
        let base = [
            "issue",
            "create",
            "--repo",
            repo(),
            "--title",
            title,
            "--body-file",
            &file,
        ];
        let labelled: Vec<&str> = base.iter().copied().chain(["--label", label]).collect();
        let said = match self.run(&labelled) {
            Ok(s) => s,
            Err(e) if e.to_string().contains("label") => self.run(&base)?,
            Err(e) => return Err(e),
        };
        Ok(said.lines().last().unwrap_or("").to_string())
    }

    fn comment(&self, number: u64, body_file: &Path) -> Result<String> {
        let n = number.to_string();
        let file = body_file.to_string_lossy();
        let said = self.run(&["issue", "comment", &n, "--repo", repo(), "--body-file", &file])?;
        Ok(said.lines().last().unwrap_or("").to_string())
    }
}

/// What would be posted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Issue {
    /// A new issue.
    New { title: String, body: String, label: String },
    /// A comment on the open issue `number` (at `url`) that reports the
    /// same already.
    Comment { number: u64, url: String, body: String },
}

impl Issue {
    /// A bug titled `title`, with `description`, and what `rl doctor` says
    /// where it goes with it.
    pub fn bug(title: &str, description: &str, doctor: Option<&str>) -> Issue {
        Issue::New {
            title: title.trim().to_string(),
            body: bug_body(description, doctor),
            label: BUG.into(),
        }
    }

    /// The harness change `e`: a comment on the open issue `existing`
    /// where there is one, else a new issue with what `rl doctor` says
    /// where it goes with it.
    pub fn change(e: &Event, existing: Option<&(u64, String)>, doctor: Option<&str>) -> Issue {
        match existing {
            Some((number, url)) => Issue::Comment {
                number: *number,
                url: url.clone(),
                body: drift::comment(e),
            },
            None => Issue::New {
                title: drift::title(e),
                body: with_doctor(&drift::body(e), doctor),
                label: drift::LABEL.into(),
            },
        }
    }

    /// As it is shown before it is posted: its title, a blank line, its
    /// body.
    pub fn text(&self) -> String {
        match self {
            Issue::New { title, body, .. } => format!("{title}\n\n{body}"),
            Issue::Comment { number, url, body } => format!("A comment on #{number} ({url}):\n\n{body}"),
        }
    }
}

/// What came of posting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Posted {
    Issue(String),
    Comment(String),
    /// `gh` is not set up: the link to open, to post it yourself.
    Link(String),
}

impl Posted {
    /// What the event it reports keeps as where it was reported.
    pub fn at(&self) -> &str {
        match self {
            Posted::Issue(u) | Posted::Comment(u) => u,
            Posted::Link(_) => "link shown",
        }
    }

    /// As it is said once done.
    pub fn said(&self) -> String {
        match self {
            Posted::Issue(u) => format!("posted: {u}"),
            Posted::Comment(u) => format!("commented: {u}"),
            Posted::Link(u) => format!("gh is not set up here, so open this link to post it yourself:\n\n{u}"),
        }
    }
}

/// Posts `issue` through `gh`, its body written in `scratch` first; without
/// `gh`, the link to open.
pub fn post(gh: Option<&Gh>, issue: &Issue, scratch: &Path) -> Result<Posted> {
    let write = |body: &str| -> Result<PathBuf> {
        std::fs::create_dir_all(scratch).with_context(|| format!("making {}", scratch.display()))?;
        let file = scratch.join("issue-body.md");
        std::fs::write(&file, body)?;
        Ok(file)
    };
    let posted = match (issue, gh) {
        (Issue::New { title, body, label }, None) => return Ok(Posted::Link(new_issue_url(title, body, label))),
        (Issue::Comment { number, .. }, None) => bail!("gh is not set up here to comment on #{number}"),
        (Issue::New { title, body, label }, Some(gh)) => Posted::Issue(gh.create(title, &write(body)?, label)?),
        (Issue::Comment { number, url, body }, Some(gh)) => {
            let said = gh.comment(*number, &write(body)?)?;
            Posted::Comment(if said.is_empty() { url.clone() } else { said })
        }
    };
    let _ = std::fs::remove_file(scratch.join("issue-body.md"));
    Ok(posted)
}

/// Posts the harness change `e` as `issue`, and keeps it reported.
pub fn post_change(dir: &Path, gh: Option<&Gh>, e: &Event, issue: &Issue) -> Result<Posted> {
    let posted = post(gh, issue, dir)?;
    drift::mark_reported(dir, &e.check, &e.version, posted.at())?;
    Ok(posted)
}

/// Asks `question` and reads a line: yes only on `y` or `yes`.
fn ask(input: &mut dyn BufRead, out: &mut dyn Write, question: &str) -> Result<bool> {
    write!(out, "{question} [y/N] ")?;
    out.flush()?;
    let mut line = String::new();
    input.read_line(&mut line)?;
    let a = line.trim().to_ascii_lowercase();
    Ok(a == "y" || a == "yes")
}

/// What `rl report` is asked for.
pub struct Ask {
    /// What went wrong: a bug, titled so. None: the harness changes.
    pub bug: Option<String>,
    /// What `rl doctor` says goes with a new issue.
    pub doctor: bool,
    /// Shown, nothing posted or asked.
    pub dry_run: bool,
}

/// `rl report` as plain prompts: the bug, or each harness change not yet
/// reported, shown as the issue it would be and posted only on a yes (a
/// change through `gh` where it is set up: a comment on an open issue for
/// the same, where there is one).
pub fn plain(home: &Home, ask_for: &Ask, input: &mut dyn BufRead, out: &mut dyn Write) -> Result<()> {
    let dir = drift::dir(home);
    let pending: Vec<Event> = drift::load(&dir).into_iter().filter(Event::pending).collect();
    if ask_for.bug.is_none() && pending.is_empty() {
        writeln!(
            out,
            "nothing to report: no harness has changed under Relay · a bug: rl report <what went wrong>"
        )?;
        return Ok(());
    }
    let doctor = ask_for.doctor.then(|| doctor_text(home));
    let doctor = doctor.as_deref();
    let gh = if ask_for.dry_run { None } else { Gh::find() };
    if let Some(words) = &ask_for.bug {
        let issue = Issue::bug(words, &description(words), doctor);
        writeln!(out, "── bug ──\n\n{}", issue.text())?;
        if ask_for.dry_run {
            writeln!(out, "(dry run: nothing posted)")?;
        } else if ask(input, out, &format!("Post this as an issue on {}?", repo()))? {
            writeln!(out, "{}", post(gh.as_ref(), &issue, &dir)?.said())?;
        } else {
            writeln!(out, "nothing posted")?;
        }
        return Ok(());
    }
    let n = pending.len();
    for (i, e) in pending.iter().enumerate() {
        let existing = gh.as_ref().and_then(|g| g.existing(e));
        let issue = Issue::change(e, existing.as_ref(), doctor);
        writeln!(out, "── issue {} of {n} ──\n\n{}", i + 1, issue.text())?;
        let question = match &existing {
            Some((number, url)) => {
                writeln!(out, "An open issue reports this already: {url}")?;
                format!("Add a comment with this count to #{number} on {}?", repo())
            }
            None => format!("Post this as an issue on {}?", repo()),
        };
        if ask_for.dry_run {
            writeln!(out, "(dry run: nothing posted)\n")?;
        } else if ask(input, out, &question)? {
            writeln!(out, "{}\n", post_change(&dir, gh.as_ref(), e, &issue)?.said())?;
        } else {
            writeln!(out, "nothing posted\n")?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bug_says_what_happened_the_versions_and_what_doctor_says() {
        let d = description("the list froze after /restart");
        assert!(d.starts_with("### What happened\n\nthe list froze after /restart\n\n### What you expected"));
        let without = bug_body(&d, None);
        assert!(
            without.contains("### How to make it happen\n\n1.\n\n### Versions"),
            "{without}"
        );
        assert!(without.contains(&format!("| relay | {RELAY_VERSION}-{RELAY_COMMIT} |")));
        assert!(without.ends_with(&format!("|\n\n{FOOT}")), "{without}");
        assert!(!without.contains("rl doctor"));
        let with = bug_body(&d, Some("relay x\nclaude 2.1 · ~/bin/claude\n"));
        assert!(
            with.ends_with(&format!(
                "### rl doctor\n\n```\nrelay x\nclaude 2.1 · ~/bin/claude\n```\n\n{FOOT}"
            )),
            "{with}"
        );
        assert_eq!(bug_body(&d, Some("  \n")), without, "nothing said: no section");
    }

    #[test]
    fn home_is_written_tilde() {
        let t = "claude 2.1 · /Users/a/.local/bin/claude\nconfig: /Users/a/.relay/config.json";
        assert_eq!(
            redact(t, Path::new("/Users/a/")),
            "claude 2.1 · ~/.local/bin/claude\nconfig: ~/.relay/config.json"
        );
        assert_eq!(redact("/x", Path::new("")), "/x");
    }

    #[test]
    fn a_link_is_encoded_and_cut_short_to_fit() {
        assert_eq!(encode("a b/c&d"), "a%20b%2Fc%26d");
        let short = new_issue_url("drift: x", "body", "drift");
        assert_eq!(
            short,
            format!(
                "https://github.com/{}/issues/new?title=drift%3A%20x&labels=drift&body=body",
                repo()
            )
        );
        assert!(new_issue_url("t", "b", BUG).contains("&labels=bug&"));
        let long = "é".repeat(5000);
        let url = new_issue_url("t", &long, BUG);
        assert!(url.len() <= MAX_URL, "{}", url.len());
        assert!(url.ends_with(&encode(CUT)), "says it was cut");
        assert!(url.len() > MAX_URL - 20, "as much as fits");
    }

    #[test]
    fn the_repo_is_cargos() {
        assert_eq!(repo(), "instilled/relay");
    }

    #[test]
    fn without_gh_a_new_issue_is_a_link_and_a_comment_cannot_be() {
        let tmp = tempfile::tempdir().unwrap();
        let bug = Issue::bug(" froze ", "d", None);
        let Issue::New { title, .. } = &bug else { panic!() };
        assert_eq!(title, "froze");
        let p = post(None, &bug, tmp.path()).unwrap();
        assert!(
            matches!(&p, Posted::Link(u) if u.contains("title=froze&labels=bug")),
            "{p:?}"
        );
        assert_eq!(p.at(), "link shown");
        let c = Issue::Comment {
            number: 7,
            url: "u".into(),
            body: "b".into(),
        };
        assert!(post(None, &c, tmp.path()).is_err());
    }
}
