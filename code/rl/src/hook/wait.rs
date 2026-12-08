//! `rl hook <agent> Wait`: the mail waiter. Its agent runs it in its
//! background from the events its profile names (`sessions.hooks.wait`:
//! Claude's `asyncRewake` hook on `Stop` and `SessionStart`), so it runs
//! while the session is idle. When mail comes that the session was not told
//! of, it keeps that it was told (`mail::set_told`, so the turn's end does
//! not tell it again), says from whom on stderr, which the agent shows the
//! session, and exits 2, which wakes it at once.
//!
//! One waiter a session: each arms itself as its session's (`mail::arm`),
//! and one that finds it is not the session's any longer goes, so the
//! newest wins. It goes quietly (exit 0) too when the session works, waits
//! on you or ended (its other hooks disarm it, `hook_event`), when its agent's
//! process is gone, and a little before the agent's own timeout for it.

use super::{WITHIN, Words, agent_pid, asking, caller_of, held_session, registry, stdin_until};
use crate::mcp;
use crate::store::mail;
use rl_core::Home;
use rl_detect::sessions::Unit;
use serde_json::Value;
use std::time::Duration;
use tokio::time::Instant;

/// How often it looks for mail: a listing of a folder or two.
pub const POLL: Duration = Duration::from_millis(500);

/// How long it waits before it first looks: the turn's end's own hook,
/// which runs beside it, tells of the mail there is already and keeps it
/// as told, so the two do not both tell of it.
pub const GRACE: Duration = Duration::from_millis(1500);

/// How long before the agent's timeout for it it goes: the agent kills a
/// waiter past its timeout, which might read as a failure.
const MARGIN: Duration = Duration::from_secs(30);

/// How often it looks whether its agent's process is still there.
const ALIVE_EVERY: Duration = Duration::from_secs(5);

/// The waiter: the code to exit with, 2 when it wakes its agent.
pub async fn wait(home: &Home, words: &Words) -> i32 {
    let deadline = Instant::now() + WITHIN;
    if asking() {
        let _ = stdin_until(deadline);
        return 0;
    }
    let registry = registry(home);
    let Some(hooks) = registry.user_hooks(&words.agent) else {
        let _ = stdin_until(deadline);
        return 0;
    };
    let Some(waits) = hooks.wait.as_ref() else {
        let _ = stdin_until(deadline);
        return 0;
    };
    let lasts = match hooks.unit {
        Unit::Seconds => Duration::from_secs(waits.timeout),
        Unit::Millis => Duration::from_millis(waits.timeout),
    };
    let Some(raw) = stdin_until(deadline) else { return 0 };
    let payload: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
    let held = held_session(
        std::env::var(rl_core::SESSION_ENV).ok(),
        std::env::var(rl_core::AGENT_ENV).ok(),
        &words.agent,
    );
    let keys = mcp::own_keys(home, &caller_of(hooks, held.as_deref(), &payload));
    if keys.is_empty() {
        return 0;
    }
    let agent = agent_pid(&registry, &words.agent).await;
    let until = Instant::now() + lasts.saturating_sub(MARGIN);
    let said = watch(home, &keys, std::process::id(), agent, until, GRACE).await;
    match said {
        Some(line) => {
            use std::io::Write;
            let mut err = std::io::stderr().lock();
            let _ = writeln!(err, "{line}").and_then(|()| err.flush());
            2
        }
        None => 0,
    }
}

/// Arms `me` as the waiter of the session whose mail keys are `keys` (the
/// first its own), then waits, `grace` first, till mail comes that it was
/// not told of: then that is kept as told and the line to tell it is
/// returned. None, and disarmed where it is still the session's, when it
/// is no longer the session's waiter, its agent's process `agent` is gone,
/// or `until` comes.
pub async fn watch(
    home: &Home,
    keys: &[String],
    me: u32,
    agent: Option<u32>,
    until: Instant,
    grace: Duration,
) -> Option<String> {
    let key = keys.first()?;
    mail::arm(home, key, me).ok()?;
    tokio::time::sleep(grace).await;
    let mut alive_at: Option<Instant> = None;
    loop {
        if mail::waiter(home, key) != Some(me) {
            return None;
        }
        if Instant::now() >= until {
            mail::disarm(home, key, Some(me));
            return None;
        }
        if alive_at.is_none_or(|t| t.elapsed() >= ALIVE_EVERY) {
            alive_at = Some(Instant::now());
            if agent.is_some_and(|pid| !alive(pid)) {
                mail::disarm(home, key, Some(me));
                return None;
            }
        }
        if let Some(line) = untold(home, keys) {
            mail::disarm(home, key, Some(me));
            return Some(line);
        }
        tokio::time::sleep(POLL).await;
    }
}

/// The line that tells of mail under `keys` sent after the newest the
/// session was told of, kept as told now; None where there is none, or
/// where that it was told cannot be kept (it would tell again and again).
fn untold(home: &Home, keys: &[String]) -> Option<String> {
    let key = keys.first()?;
    let told = mail::told(home, key);
    let fresh: Vec<mail::Message> = keys
        .iter()
        .flat_map(|k| mail::waiting(home, k))
        .filter(|m| told.is_none_or(|t| m.at > t))
        .collect();
    let newest = fresh.iter().map(|m| m.at).max()?;
    mail::set_told(home, key, newest).ok()?;
    let mut from: Vec<&str> = Vec::new();
    for m in &fresh {
        if !from.contains(&m.from.as_str()) {
            from.push(&m.from);
        }
    }
    Some(format!(
        "relay mail from {}: call the relay inbox tool to read it",
        from.join(", ")
    ))
}

/// Whether process `pid` is alive.
fn alive(pid: u32) -> bool {
    i32::try_from(pid).is_ok_and(|p| p > 0 && nix::sys::signal::kill(nix::unistd::Pid::from_raw(p), None).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::Timestamp;

    fn home() -> (tempfile::TempDir, Home) {
        let tmp = tempfile::tempdir().unwrap();
        let home = Home::at(tmp.path().to_path_buf());
        (tmp, home)
    }

    fn send(home: &Home, key: &str, from: &str) {
        let m = mail::Message {
            from: from.into(),
            to: key.into(),
            text: "hi".into(),
            at: Timestamp::now(),
        };
        mail::send(home, key, &m).unwrap();
    }

    fn keys(k: &[&str]) -> Vec<String> {
        k.iter().map(|k| k.to_string()).collect()
    }

    const SOON: Duration = Duration::from_millis(10);

    #[tokio::test]
    async fn mail_it_was_not_told_of_wakes_it_once_and_is_kept_as_told() {
        let (_t, home) = home();
        let me = std::process::id();
        let far = Instant::now() + Duration::from_secs(20);
        // Mail under a key its session had before it was carried on too.
        send(&home, "old", "api");
        send(&home, "s1", "web");
        let said = watch(&home, &keys(&["s1", "old"]), me, None, far, SOON).await;
        assert_eq!(
            said.as_deref(),
            Some("relay mail from web, api: call the relay inbox tool to read it")
        );
        assert!(mail::told(&home, "s1").is_some(), "kept as told");
        assert_eq!(mail::waiter(&home, "s1"), None, "disarmed as it goes");
        // What it was told of does not wake it again: only newer mail.
        let h = home.clone();
        let again = tokio::spawn(async move { watch(&h, &keys(&["s1"]), me, None, far, SOON).await });
        tokio::time::sleep(POLL * 2).await;
        assert!(!again.is_finished(), "the same mail does not wake it");
        send(&home, "s1", "ops");
        let said = tokio::time::timeout(Duration::from_secs(5), again)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            said.as_deref(),
            Some("relay mail from ops: call the relay inbox tool to read it")
        );
    }

    #[tokio::test]
    async fn it_goes_quietly_when_a_newer_waiter_arms_when_disarmed_its_agent_is_gone_or_its_time_is_up() {
        let (_t, home) = home();
        let me = std::process::id();
        let far = Instant::now() + Duration::from_secs(20);
        let k = keys(&["s1"]);
        // Newest wins: another armed in its place.
        let h = home.clone();
        let kk = k.clone();
        let older = tokio::spawn(async move { watch(&h, &kk, me, None, far, SOON).await });
        tokio::time::sleep(POLL).await;
        mail::arm(&home, "s1", me + 1).unwrap();
        let gone = tokio::time::timeout(Duration::from_secs(5), older)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(gone, None);
        assert_eq!(mail::waiter(&home, "s1"), Some(me + 1), "the newer one's left armed");
        send(&home, "s1", "api");
        assert_eq!(mail::told(&home, "s1"), None, "the one that went told nothing");
        mail::disarm(&home, "s1", None);
        // Disarmed (its session works, waits on you, or ended).
        let h = home.clone();
        let kk = k.clone();
        let w = tokio::spawn(async move { watch(&h, &kk, me, None, far, Duration::from_secs(1)).await });
        tokio::time::sleep(Duration::from_millis(300)).await;
        mail::disarm(&home, "s1", None);
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(5), w).await.unwrap().unwrap(),
            None
        );
        // Its agent's process gone.
        let mut dead = std::process::Command::new("true").spawn().unwrap();
        let pid = dead.id();
        dead.wait().unwrap();
        assert_eq!(watch(&home, &k, me, Some(pid), far, SOON).await, None);
        assert_eq!(mail::waiter(&home, "s1"), None);
        // Its time up.
        assert_eq!(watch(&home, &k, me, None, Instant::now(), SOON).await, None);
        assert_eq!(mail::waiter(&home, "s1"), None);
        assert_eq!(mail::told(&home, "s1"), None, "none of them told of the mail");
        assert!(!mail::armed(&home, "s1"));
    }
}
