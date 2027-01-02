use super::*;
use crate::config::Config;
use crate::store::state::{HookState, Said};

fn home() -> (tempfile::TempDir, Home) {
    let tmp = tempfile::tempdir().unwrap();
    let home = Home::at(tmp.path().join("relay"));
    home.ensure_store().unwrap();
    (tmp, home)
}

/// Files the row `row` as `rl` does, with what is on the list unasked.
fn filed(home: &Home, row: &str, name: Option<&str>) {
    Config::change(home, |c| {
        file(home, &mut c.list, row, None, name);
    })
    .unwrap();
}

fn topic(home: &Home, slug: &str) -> Topic {
    read(home, slug).unwrap().unwrap()
}

#[test]
fn a_topic_is_one_folder_whatever_its_case_and_never_outside_topics() {
    let (_t, home) = home();
    assert_eq!(coordinate(&home, "Moonbase", "boss").unwrap(), "moonbase");
    assert_eq!(coordinate(&home, "MOONBASE", "other").unwrap(), "moonbase");
    let t = topic(&home, "moonbase");
    assert_eq!((t.name.as_str(), t.coordinator.as_deref()), ("Moonbase", Some("other")));
    assert_eq!(all(&home).len(), 1);
    for name in ["..", ".", "../../x", "/etc", ".hidden", "a\\b", ""] {
        let s = slug(name);
        assert!(rl_core::is_component(&s), "{name:?} is {s:?}");
        assert_eq!(dir(&home, &s).parent(), Some(home.topics_dir().as_path()));
    }
    assert_ne!(slug("v1.2"), slug("v1-2"));
    assert_ne!(slug("a.lock"), "a.lock", "the lock of `a`");
}

#[test]
fn its_folders_are_yours_alone_and_ending_it_leaves_none_of_it() {
    use std::os::unix::fs::PermissionsExt;
    let (_t, home) = home();
    let slug = coordinate(&home, "billing", "boss").unwrap();
    let d = dir(&home, &slug);
    std::fs::write(d.join(BRIEF), "ship it").unwrap();
    coordinate(&home, "billing", "boss").unwrap();
    assert_eq!(std::fs::read_to_string(d.join(BRIEF)).unwrap(), "ship it", "yours");
    for p in [home.topics_dir(), d.clone(), d.join(EVENTS)] {
        let mode = std::fs::metadata(&p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "{}", p.display());
    }
    assert!(end(&home, &slug).unwrap());
    assert!(!end(&home, &slug).unwrap());
    assert!(all(&home).is_empty() && !home.topics_dir().exists());
    assert_eq!(
        change(&home, &slug, |_| ()).unwrap(),
        None,
        "and nothing makes it again"
    );
    assert!(!d.exists());
}

#[test]
fn changes_and_log_lines_of_several_writers_at_once_are_all_kept() {
    let (_t, home) = home();
    let slug = &coordinate(&home, "billing", "boss").unwrap();
    std::thread::scope(|s| {
        for w in 0..4 {
            let home = &home;
            s.spawn(move || {
                for i in 0..10 {
                    change(home, slug, |t| t.add(&format!("{w}-{i}"), "codex")).unwrap();
                    log(home, slug, "start", serde_json::json!({ "session": "x".repeat(300) }));
                }
            });
        }
    });
    assert_eq!(topic(&home, slug).workers.len(), 40);
    let log = std::fs::read_to_string(dir(&home, slug).join(LOG)).unwrap();
    assert_eq!(log.lines().count(), 41);
    for l in log.lines() {
        serde_json::from_str::<serde_json::Value>(l).expect("a whole line");
    }
}

#[test]
fn filing_a_session_puts_it_in_the_lists_prefs_and_the_topics_files_and_moves_it() {
    let (_t, home) = home();
    let (a, b) = (
        coordinate(&home, "a", "boss").unwrap(),
        coordinate(&home, "b", "other").unwrap(),
    );
    filed(&home, "o:codex:t1", Some("A"));
    assert_eq!(topic(&home, &a).workers["t1"], Worker::new("codex"));
    assert_eq!(Config::load(&home).unwrap().list.topic_of["o:codex:t1"], "A");
    change(&home, &a, |t| t.workers.get_mut("t1").unwrap().mark = Mark::Done).unwrap();
    filed(&home, "o:codex:t1", Some("a"));
    assert_eq!(topic(&home, &a).workers["t1"].mark, Mark::Done, "in it already");
    filed(&home, "o:codex:t1", Some("b"));
    assert!(!topic(&home, &a).has("t1") && topic(&home, &b).has("t1"));
    filed(&home, "o:codex:t1", None);
    assert!(!topic(&home, &b).has("t1"));
    // The coordinator is none of its workers, and taken out it is nobody's.
    filed(&home, "o:claude:boss", Some("a"));
    assert!(topic(&home, &a).workers.is_empty());
    filed(&home, "o:claude:boss", None);
    assert_eq!(topic(&home, &a).coordinator, None);
}

#[test]
fn without_a_coordinator_filing_makes_no_topic_files() {
    let (_t, home) = home();
    filed(&home, "o:codex:t1", Some("a"));
    assert!(!home.topics_dir().exists());
}

fn native(id: &str, session_id: &str) -> Row {
    let n = crate::sources::NativeRow {
        harness: "claude".into(),
        id: id.into(),
        elsewhere: false,
        session_id: session_id.into(),
        name: String::new(),
        cwd: "/w".into(),
        state: crate::sources::NativeState {
            words: "idle".into(),
            state: rl_core::state::RunState::Idle,
        },
        summary: None,
        started: None,
        ended: None,
        at: None,
        pr: None,
        color: None,
    };
    crate::sources::rows(&[], &[], &[n], &Default::default()).remove(0)
}

#[test]
fn one_filed_before_its_key_was_known_is_found_by_its_row_and_its_place_is_its_own() {
    let (_t, home) = home();
    let slug = coordinate(&home, "a", "boss").unwrap();
    let what = Queued {
        id: "1".into(),
        task: "x".into(),
        harness: "claude".into(),
        name: None,
        cwd: "/w".into(),
        branch: None,
        at: Timestamp::now(),
    };
    change(&home, &slug, |t| {
        t.starting.push(Starting {
            what,
            pid: std::process::id(),
            since: Timestamp::now(),
            row: Some("n:claude:ab12".into()),
        })
    })
    .unwrap();
    filed(&home, "n:claude:ab12", Some("a"));
    assert!(
        topic(&home, &slug).workers.is_empty(),
        "its conversation is not known yet"
    );
    assert_eq!(topic(&home, &slug).taken(), 1);
    let row = native("ab12", "conv-1");
    let prefs = Config::load(&home).unwrap().list;
    let added = reconcile(&home, &slug, &prefs, [&row].into_iter()).unwrap();
    assert_eq!(added, [("conv-1".to_string(), "claude".to_string())]);
    let t = topic(&home, &slug);
    assert!(t.workers.contains_key("conv-1") && t.starting.is_empty());
    assert_eq!(t.taken(), 1);
    assert!(
        reconcile(&home, &slug, &prefs, [&row].into_iter()).unwrap().is_empty(),
        "once"
    );
}

#[test]
fn a_claude_carried_on_keeps_its_role_its_mark_and_its_topic() {
    let (_t, home) = home();
    let slug = coordinate(&home, "a", "boss").unwrap();
    filed(&home, "n:claude:x", Some("a"));
    filed(&home, "o:claude:w1", Some("a"));
    change(&home, &slug, |t| {
        t.workers.get_mut("w1").unwrap().mark = Mark::Review;
        t.exchanged.insert(pair("w1", "a0"), 7);
    })
    .unwrap();
    mail::moved(&home, "w1", "w2").unwrap();
    mail::moved(&home, "boss", "boss2").unwrap();
    let t = topic(&home, &slug);
    assert_eq!(t.coordinator.as_deref(), Some("boss2"));
    assert_eq!(t.workers.keys().collect::<Vec<_>>(), ["w2"]);
    assert_eq!(t.workers["w2"].mark, Mark::Review);
    assert_eq!(t.exchanged[&pair("a0", "w2")], 7);
    // Found by every key the session has had; the one it was is nobody.
    let (_, _, key) = of(&home, &mail::with_was(&home, vec!["w2".into()])).unwrap();
    assert_eq!(key, "w2");
    assert!(of(&home, &["w1".into()]).is_none());
}

#[test]
fn a_removed_held_session_leaves_its_name_no_place() {
    let (_t, home) = home();
    let slug = coordinate(&home, "a", "api-claude").unwrap();
    change(&home, &slug, |t| t.add("web-agy", "antigravity")).unwrap();
    forget(&home, "web-agy");
    forget(&home, "api-claude");
    let t = topic(&home, &slug);
    assert!(t.workers.is_empty() && t.coordinator.is_none());
}

#[test]
fn catching_up_tells_a_turn_that_ended_and_not_a_start() {
    let (_t, home) = home();
    let slug = coordinate(&home, "a", "boss").unwrap();
    let now = Timestamp::now();
    let mut s = HookState {
        agent: "codex".into(),
        session_id: "t1".into(),
        cwd: "/w".into(),
        state: Said::Idle,
        detail: None,
        pid: None,
        transcript_path: None,
        started: now,
        at: now,
    };
    let path = state::path(&home, "codex", "t1").unwrap();
    state::write(&path, &s).unwrap();
    catch_up(&home, &slug, "t1", "codex");
    assert!(events(&home, &slug).is_empty(), "it only started");
    s.at = now + SignedDuration::from_secs(1);
    state::write(&path, &s).unwrap();
    catch_up(&home, &slug, "t1", "codex");
    let got = events(&home, &slug);
    assert_eq!(got.len(), 1);
    assert_eq!((got[0].1.kind, got[0].1.at), (Kind::TurnEnded, s.at));
}

#[test]
fn a_start_whose_process_is_gone_gives_its_place_back() {
    let mut dead = std::process::Command::new("true").spawn().unwrap();
    let pid = dead.id();
    dead.wait().unwrap();
    let mut t = Topic::new("a");
    for (id, pid) in [("dead", pid), ("live", std::process::id())] {
        t.starting.push(Starting {
            what: Queued {
                id: id.into(),
                task: "a  long\ntask".into(),
                harness: "codex".into(),
                name: None,
                cwd: "/w".into(),
                branch: None,
                at: Timestamp::now(),
            },
            pid,
            since: Timestamp::now(),
            row: None,
        });
    }
    let over = interrupted(&t, Timestamp::now());
    assert_eq!(over.len(), 1);
    assert_eq!(
        (over[0].what.id.as_str(), over[0].what.title()),
        ("dead", "a long task".into())
    );
}
