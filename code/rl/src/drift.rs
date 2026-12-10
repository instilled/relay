//! Drift events: what Relay noticed of a harness that changed under it
//! (`rl_detect::drift`), kept under `$RELAY_HOME/drift/events.json` — one
//! event per check and harness version, counted — and reported as a GitHub
//! issue on Relay's repository by `rl report` (`/report` in the list), only
//! on your yes.
//!
//! Nothing of a conversation is kept: an event says what was expected,
//! what happened, the versions, and at most a redacted sketch of what was
//! seen. Nothing is sent anywhere but as `rl report` posts it.

use anyhow::{Context, Result};
use jiff::Timestamp;
use rl_core::Home;
use rl_detect::drift::Noticed;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Relay's own release and the commit it was built from (`build.rs`).
pub const RELAY_VERSION: &str = rl_core::RELEASE;
pub const RELAY_COMMIT: &str = env!("RL_GIT_COMMIT");

/// The label a harness change is posted with, where the repository has
/// it.
pub const LABEL: &str = "drift";

/// One drift: a check that failed against one version of a harness.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub check: String,
    pub harness: String,
    /// The harness's version, `unknown` where it would not say.
    pub version: String,
    pub what: String,
    #[serde(default)]
    pub evidence: Option<String>,
    pub relay: String,
    pub commit: String,
    pub os: String,
    pub count: u64,
    pub first_seen: Timestamp,
    pub last_seen: Timestamp,
    /// Where it was reported: the issue's or comment's URL, or `link
    /// shown` where only a link was printed.
    #[serde(default)]
    pub reported: Option<String>,
    #[serde(default)]
    pub dismissed: bool,
}

impl Event {
    /// Not reported, not dismissed: what the footer and `rl report` offer.
    pub fn pending(&self) -> bool {
        self.reported.is_none() && !self.dismissed
    }

    /// `claude 2.1.330`.
    pub fn harness_version(&self) -> String {
        format!("{} {}", self.harness, self.version)
    }
}

/// `$RELAY_HOME/drift`.
pub fn dir(home: &Home) -> PathBuf {
    home.path().join("drift")
}

fn events_file(dir: &Path) -> PathBuf {
    dir.join("events.json")
}

/// Every event kept, the oldest first.
pub fn load(dir: &Path) -> Vec<Event> {
    std::fs::read(events_file(dir))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Changes the events under a lock (several `rl` may notice at once).
fn change<T>(dir: &Path, f: impl FnOnce(&mut Vec<Event>) -> T) -> Result<T> {
    std::fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("events.lock"))?;
    lock.lock()?;
    let mut all = load(dir);
    let out = f(&mut all);
    let text = serde_json::to_vec_pretty(&all)?;
    rl_detect::drift::write_atomic(&events_file(dir), &text)?;
    Ok(out)
}

/// Keeps `n`, seen `at`, with `version` its harness's: a new event, or
/// one more of the same check and version.
pub fn record_as(dir: &Path, n: &Noticed, version: &str, at: Timestamp) -> Result<()> {
    change(dir, |all| {
        if let Some(e) = all.iter_mut().find(|e| e.check == n.check && e.version == version) {
            e.count += 1;
            e.last_seen = at;
            e.what = n.what.clone();
            if n.evidence.is_some() {
                e.evidence = n.evidence.clone();
            }
            return;
        }
        all.push(Event {
            check: n.check.clone(),
            harness: n.harness.clone(),
            version: version.to_string(),
            what: n.what.clone(),
            evidence: n.evidence.clone(),
            relay: RELAY_VERSION.into(),
            commit: RELAY_COMMIT.into(),
            os: crate::report::os(),
            count: 1,
            first_seen: at,
            last_seen: at,
            reported: None,
            dismissed: false,
        });
    })
}

/// The version of `n`'s harness: its binary's, else the one on `PATH` by
/// its name's.
fn version_of(n: &Noticed) -> String {
    let bin = match &n.bin {
        Some(b) if b.is_absolute() => Some(b.clone()),
        Some(b) => rl_detect::registry::find_bin(&[b.display().to_string()]),
        None => rl_detect::registry::find_bin(std::slice::from_ref(&n.harness)),
    };
    bin.and_then(|b| rl_detect::drift::version(&b))
        .unwrap_or_else(|| "unknown".into())
}

/// Keeps `n` now, its version asked (once per binary).
pub fn record(dir: &Path, n: &Noticed) {
    let _ = record_as(dir, n, &version_of(n), Timestamp::now());
}

/// From now on, what this process notices is kept under `home`.
pub fn install(home: &Home) {
    let d = dir(home);
    let to = d.clone();
    rl_detect::drift::set_sink(d, Arc::new(move |n: &Noticed| record(&to, n)));
}

/// The footer's notice: the latest pending event, and how many more —
/// `codex 0.170.0: thread/name/set gone, rename stays in Relay · /report`.
pub fn notice(events: &[Event]) -> Option<String> {
    let pending: Vec<&Event> = events.iter().filter(|e| e.pending()).collect();
    let e = pending.iter().max_by_key(|e| e.last_seen)?;
    let more = match pending.len() - 1 {
        0 => String::new(),
        n => format!(" (+{n} more)"),
    };
    Some(format!(
        "{}: {}{more} · /report",
        e.harness_version(),
        e.what.replace('`', "")
    ))
}

/// The lines `rl setup --check` adds under `drift:`, one per pending event.
pub fn lines(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .filter(|e| e.pending())
        .map(|e| format!("  {}: {} [{}] · rl report", e.harness_version(), e.what, e.check))
        .collect()
}

/// What Relay expected, for an issue, by the check's family.
pub fn expected(check: &str, harness: &str) -> String {
    if check == rl_detect::claude_native::AGENTS_JSON {
        let bg = rl_detect::claude_native::REQUIRED_BACKGROUND
            .iter()
            .map(|f| format!("`{f}`"))
            .collect::<Vec<_>>()
            .join(", ");
        return format!(
            "`claude agents --json --all` prints a JSON list whose entries each have `kind`, and those in the background {bg}."
        );
    }
    if check == rl_detect::claude_native::BG_ID {
        return "`claude --bg` prints the id of the session it started (`claude attach <id>`).".into();
    }
    if let Some(m) = check.strip_prefix("codex.schema.") {
        return format!(
            "`codex app-server generate-json-schema` describes the method `{m}` with the params Relay sends and the fields it reads."
        );
    }
    if let Some(m) = check.strip_prefix("codex.rpc.") {
        return format!("Codex's app-server daemon answers `{m}` with the params Relay sends.");
    }
    if let Some((h, w)) = check.split_once(".cli.") {
        return format!("`{h} {w}` takes the arguments Relay runs it with.");
    }
    format!("{harness} behaves as Relay expects ({check}).")
}

/// The issue's title: `drift: claude 2.1.330 — claude --bg printed no
/// session id [claude.bg_id]`. The check id and version in it are how an
/// open issue for the same is found again.
pub fn title(e: &Event) -> String {
    format!(
        "drift: {} — {} [{}]",
        e.harness_version(),
        e.what.replace('`', ""),
        e.check
    )
}

/// The issue's body, in Markdown.
pub fn body(e: &Event) -> String {
    let at = |t: Timestamp| t.strftime("%Y-%m-%d %H:%M UTC").to_string();
    let mut b = String::new();
    b.push_str(&format!(
        "Relay noticed that {} no longer behaves as it expects.\n\n",
        e.harness
    ));
    b.push_str(&format!(
        "### What Relay expected\n\n{}\n\n",
        expected(&e.check, &e.harness)
    ));
    b.push_str(&format!("### What happened\n\n{}\n\n", e.what));
    b.push_str("### Versions\n\n| | |\n|---|---|\n");
    b.push_str(&format!("| relay | {}-{} |\n", e.relay, e.commit));
    b.push_str(&format!("| {} | {} |\n", e.harness, e.version));
    b.push_str(&format!("| OS | {} |\n\n", e.os));
    b.push_str(&format!(
        "### Check\n\n- id: `{}`\n- seen {} time{}, first {}, last {}\n\n",
        e.check,
        e.count,
        if e.count == 1 { "" } else { "s" },
        at(e.first_seen),
        at(e.last_seen)
    ));
    if let Some(ev) = &e.evidence {
        b.push_str(&format!("### Evidence (redacted)\n\n```\n{ev}\n```\n\n"));
    }
    b.push_str(crate::report::FOOT);
    b
}

/// The comment added to an open issue that reports the same already.
pub fn comment(e: &Event) -> String {
    format!(
        "Seen again with relay {}-{} on {}: {} time{}, last {}.\n\n{}",
        e.relay,
        e.commit,
        e.os,
        e.count,
        if e.count == 1 { "" } else { "s" },
        e.last_seen.strftime("%Y-%m-%d %H:%M UTC"),
        crate::report::FOOT
    )
}

/// Marks the event of `check` and `version` reported at `to`.
pub fn mark_reported(dir: &Path, check: &str, version: &str, to: &str) -> Result<()> {
    change(dir, |all| {
        for e in all.iter_mut().filter(|e| e.check == check && e.version == version) {
            e.reported = Some(to.to_string());
        }
    })
}

/// Dismisses every pending event, without posting anything: how many.
pub fn dismiss(dir: &Path) -> Result<usize> {
    change(dir, |all| {
        let mut n = 0;
        for e in all.iter_mut().filter(|e| e.pending()) {
            e.dismissed = true;
            n += 1;
        }
        n
    })
}

/// `rl doctor`: the agents found, their versions and how each stands
/// against what Relay uses of it (`Harness::check`: what is off is noticed
/// as drift too), then every drift event, reported or not, with its count.
pub fn doctor(home: &Home, out: &mut dyn Write) -> Result<()> {
    writeln!(out, "relay {}", env!("RL_VERSION"))?;
    let registry = rl_detect::Registry::builtin();
    for h in rl_detect::harness::on_path(&registry) {
        let i = h.info();
        if !i.found || i.kind != rl_core::state::RunKind::Agent {
            continue;
        }
        let c = h.check();
        let v = c.version.clone().unwrap_or_else(|| "version unknown".into());
        writeln!(out, "{} {v} · {}", i.name, i.bin)?;
        for (check, what) in &c.off {
            writeln!(out, "  off: {what} [{check}]")?;
        }
    }
    for l in config_lines(home) {
        writeln!(out, "{l}")?;
    }
    let needs = crate::setup::Host::real().and_then(|h| h.check(home));
    for l in annotate_lines(home, needs) {
        writeln!(out, "{l}")?;
    }
    let events = load(&dir(home));
    if events.is_empty() {
        writeln!(out, "drift: none noticed")?;
        return Ok(());
    }
    writeln!(out, "drift:")?;
    for e in &events {
        let state = match (&e.reported, e.dismissed) {
            (Some(at), _) => format!("reported {at}"),
            (None, true) => "dismissed".into(),
            (None, false) => "not reported · rl report".into(),
        };
        writeln!(
            out,
            "  {}: {} [{}] ×{} · {state}",
            e.harness_version(),
            e.what,
            e.check,
            e.count
        )?;
    }
    Ok(())
}

/// What `rl doctor` says of ctrl+g annotate: `annotate: on` or `off`; on,
/// a line for each harness with one whose hooks or editor `needs` (what
/// `rl setup --check` says) names, for ctrl+g opens your own editor until
/// they are set up.
pub fn annotate_lines(home: &Home, needs: Result<Vec<crate::setup::Need>>) -> Vec<String> {
    use crate::setup::What;
    if !crate::config::Config::load(home).is_ok_and(|c| c.setup.annotate) {
        return vec!["annotate: off".into()];
    }
    let mut out = vec!["annotate: on".to_string()];
    let needs = match needs {
        Ok(n) => n,
        Err(e) => {
            out.push(format!("  setup could not be checked: {e:#}"));
            return out;
        }
    };
    let registry = rl_detect::Registry::load(home).unwrap_or_else(|_| rl_detect::Registry::builtin());
    for mut n in needs {
        if registry.profile(&n.harness).is_none_or(|p| p.annotate.is_none()) {
            continue;
        }
        n.items.retain(|i| matches!(i.what, What::Hooks | What::Editor));
        if !n.items.is_empty() {
            out.push(format!("  {n} · rl setup"));
        }
    }
    out
}

/// What `rl doctor` says of your config: that it does not load (and `rl`
/// will not start on it), else each part of it passed over rather than
/// refused (a regex that is none).
pub fn config_lines(home: &Home) -> Vec<String> {
    match crate::config::Config::load(home) {
        Ok(c) => crate::docs::Ignore::of(&c.reader)
            .bad
            .into_iter()
            .map(|b| format!("config: {b}"))
            .collect(),
        Err(e) => vec![format!("config: does not load: {e:#}")],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doctor_says_annotate_and_what_it_needs() {
        use crate::setup::{Need, Part, State, What};
        let tmp = tempfile::tempdir().unwrap();
        let home = Home::at(tmp.path().join("relay"));
        let part = |what| Part {
            what,
            state: State::Missing,
            file: "~/x".into(),
        };
        let needs = || {
            Ok(vec![
                Need {
                    harness: "claude".into(),
                    items: vec![part(What::Hooks), part(What::Mcp), part(What::Editor)],
                },
                Need {
                    harness: "codex".into(),
                    items: vec![part(What::Mcp)],
                },
                Need {
                    harness: "gemini".into(),
                    items: vec![part(What::Hooks)],
                },
            ])
        };
        assert_eq!(annotate_lines(&home, needs()), ["annotate: off"]);
        std::fs::create_dir_all(home.path()).unwrap();
        std::fs::write(home.config_json(), r#"{"setup": {"annotate": true}}"#).unwrap();
        assert_eq!(
            annotate_lines(&home, needs()),
            [
                "annotate: on",
                "  claude: hooks missing · ctrl+g annotate missing · rl setup"
            ],
            "only hooks and editor; gemini has no annotate"
        );
        assert_eq!(annotate_lines(&home, Ok(vec![])), ["annotate: on"]);
        let l = annotate_lines(&home, Err(anyhow::anyhow!("no HOME")));
        assert_eq!(l[1], "  setup could not be checked: no HOME");
    }

    #[test]
    fn doctor_names_a_config_that_does_not_load_and_a_regex_that_is_none() {
        let tmp = tempfile::tempdir().unwrap();
        let home = Home::at(tmp.path().join("relay"));
        assert!(config_lines(&home).is_empty(), "none: the defaults");
        std::fs::create_dir_all(home.path()).unwrap();
        std::fs::write(home.config_json(), r#"{"reader": {"ignore": ["("]}}"#).unwrap();
        let l = config_lines(&home);
        assert!(l.len() == 1 && l[0].contains("not a regex"), "{l:?}");
        std::fs::write(home.config_json(), r#"{"bogus": 1}"#).unwrap();
        let l = config_lines(&home);
        assert!(
            l[0].starts_with("config: does not load") && l[0].contains("bogus"),
            "{l:?}"
        );
    }

    fn at(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn noticed(check: &str) -> Noticed {
        Noticed::new("claude", None, check, "`claude --bg` printed no session id")
    }

    #[test]
    fn the_same_check_and_version_is_one_event_counted() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        record_as(d, &noticed("claude.bg_id"), "2.1.330", at("2026-11-01T10:00:00Z")).unwrap();
        record_as(d, &noticed("claude.bg_id"), "2.1.330", at("2026-11-02T10:00:00Z")).unwrap();
        record_as(d, &noticed("claude.bg_id"), "2.1.331", at("2026-11-03T10:00:00Z")).unwrap();
        let all = load(d);
        assert_eq!(all.len(), 2, "one per version");
        assert_eq!(all[0].count, 2);
        assert_eq!(all[0].first_seen, at("2026-11-01T10:00:00Z"));
        assert_eq!(all[0].last_seen, at("2026-11-02T10:00:00Z"));
        assert_eq!(all[1].count, 1);
        assert_eq!(all[0].relay, RELAY_VERSION);
    }

    #[test]
    fn the_footer_says_the_latest_pending_and_goes_once_reported_or_dismissed() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        assert_eq!(notice(&load(d)), None);
        let n = Noticed::new(
            "codex",
            None,
            "codex.schema.thread/name/set",
            "thread/name/set gone, rename stays in Relay",
        );
        record_as(d, &n, "0.170.0", at("2026-11-02T10:00:00Z")).unwrap();
        assert_eq!(
            notice(&load(d)).as_deref(),
            Some("codex 0.170.0: thread/name/set gone, rename stays in Relay · /report")
        );
        record_as(d, &noticed("claude.bg_id"), "2.1.330", at("2026-11-01T10:00:00Z")).unwrap();
        assert_eq!(
            notice(&load(d)).as_deref(),
            Some("codex 0.170.0: thread/name/set gone, rename stays in Relay (+1 more) · /report")
        );
        mark_reported(d, "codex.schema.thread/name/set", "0.170.0", "https://x/1").unwrap();
        assert_eq!(
            notice(&load(d)).as_deref(),
            Some("claude 2.1.330: claude --bg printed no session id · /report")
        );
        assert_eq!(dismiss(d).unwrap(), 1);
        assert_eq!(notice(&load(d)), None);
        assert_eq!(load(d).len(), 2, "kept, for rl doctor");
    }

    fn event() -> Event {
        Event {
            check: "claude.agents_json".into(),
            harness: "claude".into(),
            version: "2.1.330".into(),
            what: "`claude agents --json` changed shape; sessions it lists may be missing".into(),
            evidence: Some("entries without sessionId, state".into()),
            relay: "2026.11170930".into(),
            commit: "c4be74e12".into(),
            os: "macos aarch64".into(),
            count: 3,
            first_seen: at("2026-11-01T10:00:00Z"),
            last_seen: at("2026-11-02T11:30:00Z"),
            reported: None,
            dismissed: false,
        }
    }

    #[test]
    fn an_issue_says_what_was_expected_what_happened_and_the_versions() {
        let e = event();
        assert_eq!(
            title(&e),
            "drift: claude 2.1.330 — claude agents --json changed shape; sessions it lists may be missing [claude.agents_json]"
        );
        assert_eq!(
            body(&e),
            "Relay noticed that claude no longer behaves as it expects.

### What Relay expected

`claude agents --json --all` prints a JSON list whose entries each have `kind`, and those in the background `id`, `sessionId`, `cwd`, `state`.

### What happened

`claude agents --json` changed shape; sessions it lists may be missing

### Versions

| | |
|---|---|
| relay | 2026.11170930-c4be74e12 |
| claude | 2.1.330 |
| OS | macos aarch64 |

### Check

- id: `claude.agents_json`
- seen 3 times, first 2026-11-01 10:00 UTC, last 2026-11-02 11:30 UTC

### Evidence (redacted)

```
entries without sessionId, state
```

Reported from `rl report`.
"
        );
        assert!(expected("claude.cli.rm", "claude").contains("`claude rm`"));
        assert!(expected("codex.rpc.turn/start", "codex").contains("`turn/start`"));
        assert!(expected("codex.rpc.thread/delete", "codex").contains("`thread/delete`"));
    }
}
