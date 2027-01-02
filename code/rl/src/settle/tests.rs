use super::*;
use crate::mcp::Caller;
use crate::store::state::{self, HookState, Said};
use jiff::SignedDuration;

struct Fixture {
    _tmp: tempfile::TempDir,
    home: Home,
    slug: String,
}

/// A topic coordinated by `boss` with the workers `w1` to `w4`, of every
/// harness, each of them running in your own terminal.
fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let home = Home::at(tmp.path().join("relay"));
    home.ensure_store().unwrap();
    let slug = topic::coordinate(&home, "a", "boss").unwrap();
    let f = Fixture { _tmp: tmp, home, slug };
    f.runs("claude", "boss");
    for (harness, id) in WORKERS {
        f.runs(harness, id);
        Config::change(&f.home, |c| {
            topic::file(&f.home, &mut c.list, &format!("o:{harness}:{id}"), None, Some("a"));
        })
        .unwrap();
    }
    f
}

const WORKERS: [(&str, &str); 4] = [
    ("claude", "w1"),
    ("codex", "w2"),
    ("antigravity", "w3"),
    ("codex", "w4"),
];

impl Fixture {
    fn runs(&self, harness: &str, id: &str) {
        let now = Timestamp::now();
        let s = HookState {
            agent: harness.into(),
            session_id: id.into(),
            cwd: self.home.path().to_path_buf(),
            state: Said::Idle,
            detail: None,
            pid: Some(std::process::id()),
            transcript_path: None,
            started: now,
            at: now,
        };
        state::write(&state::path(&self.home, harness, id).unwrap(), &s).unwrap();
    }

    fn gone(&self, harness: &str, id: &str) {
        std::fs::remove_file(state::path(&self.home, harness, id).unwrap()).unwrap();
    }

    fn tell(&self, key: &str, kind: Kind) -> Timestamp {
        let at = Timestamp::now();
        let waits_for = (kind == Kind::Needs).then(|| "permission prompt: Bash".to_string());
        let e = Event {
            key: key.into(),
            kind,
            waits_for,
            at,
        };
        topic::tell(&self.home, &self.slug, &e).unwrap();
        at
    }

    fn settle(&self) {
        self.settle_in(Duration::ZERO);
    }

    fn settle_in(&self, merge: Duration) {
        let server =
            Server::new(self.home.clone(), Vec::new(), Caller::default()).with_harnesses(Box::new(|_: &str| None));
        Settle {
            home: &self.home,
            slug: &self.slug,
            server: &server,
            merge,
        }
        .run()
        .unwrap();
    }

    /// What the coordinator was mailed, oldest first.
    fn mailed(&self) -> Vec<String> {
        let mut all = mail::waiting(&self.home, "boss");
        all.sort_by_key(|m| m.at);
        assert!(all.iter().all(|m| m.from == mcp::FROM_RELAY));
        all.into_iter().map(|m| m.text).collect()
    }

    fn left(&self) -> usize {
        topic::events(&self.home, &self.slug).len()
    }

    fn change(&self, f: impl FnOnce(&mut Topic)) {
        topic::change(&self.home, &self.slug, f).unwrap().unwrap();
    }

    fn topic(&self) -> Topic {
        topic::read(&self.home, &self.slug).unwrap().unwrap()
    }
}

#[test]
fn turns_that_end_together_are_one_mail_a_line_a_worker() {
    let f = fixture();
    f.tell("w1", Kind::TurnEnded);
    std::thread::scope(|s| {
        s.spawn(|| f.settle_in(Duration::from_millis(600)));
        for w in ["w2", "w3", "w4"] {
            std::thread::sleep(Duration::from_millis(50));
            f.tell(w, Kind::TurnEnded);
            // Each hook starts one of its own: they leave it to the first.
            f.settle_in(Duration::from_millis(600));
        }
    });
    assert_eq!(
        f.mailed(),
        ["w1 finished a turn\nw2 finished a turn\nw3 finished a turn\nw4 finished a turn"]
    );
    assert_eq!(f.left(), 0);
    f.settle();
    assert_eq!(f.mailed().len(), 1, "and told once");
}

#[test]
fn a_report_says_the_start_of_the_last_reply_what_is_needed_and_who_ended() {
    let f = fixture();
    let dir = f.home.path().join("replies/codex");
    std::fs::create_dir_all(&dir).unwrap();
    let a = registry().profile("codex").unwrap().annotate.as_ref().unwrap();
    let hooks = registry().user_hooks("codex").unwrap();
    assert!(hooks.ends_turn("Stop"));
    replies::record(
        &f.home,
        "codex",
        "w2",
        a,
        &serde_json::json!({ "last_assistant_message": format!("Done.\n\n{}", "x".repeat(400)) }),
    )
    .unwrap();
    f.tell("w2", Kind::TurnEnded);
    f.tell("w3", Kind::Needs);
    f.tell("w4", Kind::Ended);
    f.gone("codex", "w4");
    f.settle();
    let told = f.mailed().remove(0);
    let lines: Vec<&str> = told.lines().collect();
    assert_eq!(
        lines[0],
        format!("w2 finished a turn: Done. {}…", "x".repeat(REPLY - "Done. ".len()))
    );
    assert_eq!(lines[1..], ["w3 needs the person: permission prompt: Bash", "w4 ended"]);
    let t = f.topic();
    assert!(!t.workers["w4"].is_open(), "its place is free");
    assert!(t.workers["w3"].is_open());
}

#[test]
fn a_turn_it_reported_itself_one_closed_and_the_coordinators_own_are_not_told() {
    let f = fixture();
    f.change(|t| {
        t.workers.get_mut("w1").unwrap().mailed = Some(Timestamp::now());
        t.workers.get_mut("w2").unwrap().mark = Mark::Done;
        t.workers.get_mut("w3").unwrap().mark = Mark::Review;
    });
    for w in ["w1", "w2", "w3", "boss", "stranger"] {
        f.tell(w, Kind::TurnEnded);
    }
    f.settle();
    assert!(f.mailed().is_empty(), "{:?}", f.mailed());
    assert_eq!(f.left(), 0, "dealt with all the same");
    // Its next turn, in which it said nothing, is.
    f.tell("w1", Kind::TurnEnded);
    f.settle();
    assert_eq!(f.mailed(), ["w1 finished a turn"]);
}

#[test]
fn killed_before_the_mail_or_after_it_no_event_is_lost() {
    let f = fixture();
    f.tell("w1", Kind::TurnEnded);
    // The mail cannot be written: the event stays.
    let mail = f.home.mail_dir();
    let _ = std::fs::remove_dir_all(&mail);
    std::fs::write(&mail, "").unwrap();
    let server = Server::new(f.home.clone(), Vec::new(), Caller::default()).with_harnesses(Box::new(|_: &str| None));
    let settle = Settle {
        home: &f.home,
        slug: &f.slug,
        server: &server,
        merge: Duration::ZERO,
    };
    assert!(settle.run().is_err());
    assert_eq!(f.left(), 1);
    std::fs::remove_file(&mail).unwrap();
    f.settle();
    assert_eq!((f.mailed().len(), f.left()), (1, 0));
    // Mailed and not deleted: told again at worst, and here not even that,
    // for the topic knows the turn.
    let at = f.topic().workers["w1"].turn_ended.unwrap();
    let e = Event {
        key: "w1".into(),
        kind: Kind::TurnEnded,
        waits_for: None,
        at,
    };
    topic::tell(&f.home, &f.slug, &e).unwrap();
    f.settle();
    assert_eq!((f.mailed().len(), f.left()), (1, 0));
}

#[test]
fn an_event_left_while_another_settles_is_dealt_with() {
    let f = fixture();
    // Every one of them starts a settle that may find another at any point
    // of its work.
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                for _ in 0..10 {
                    f.tell("w1", Kind::TurnEnded);
                    topic::settle_soon(&f.home, &f.slug);
                    f.settle_in(Duration::from_millis(1));
                }
            });
        }
    });
    assert_eq!(f.left(), 0, "without another settle");
    assert!(!topic::is_asked_again(&f.home, &f.slug));
}

#[test]
fn a_paused_topic_keeps_its_events_until_it_goes_on() {
    let f = fixture();
    f.change(|t| t.paused = true);
    f.tell("w1", Kind::TurnEnded);
    f.settle();
    assert_eq!((f.mailed().len(), f.left()), (0, 1));
    f.change(|t| t.paused = false);
    f.settle();
    assert_eq!((f.mailed().len(), f.left()), (1, 0));
}

#[test]
fn with_its_coordinator_gone_events_wait_and_the_log_says_so_once() {
    let f = fixture();
    f.gone("claude", "boss");
    f.tell("w1", Kind::TurnEnded);
    f.settle();
    f.settle();
    assert_eq!((f.mailed().len(), f.left()), (0, 1));
    let log = || std::fs::read_to_string(topic::dir(&f.home, &f.slug).join("log.jsonl")).unwrap();
    assert_eq!(log().matches("coordinator-gone").count(), 1);
    f.runs("claude", "boss");
    f.settle();
    assert_eq!((f.mailed().len(), f.left()), (1, 0));
    assert_eq!(log().matches("coordinator-back").count(), 1);
}

#[test]
fn a_claude_carried_on_ends_as_what_it_was_and_goes_on_as_what_it_is() {
    let f = fixture();
    f.tell("w1", Kind::Ended);
    f.gone("claude", "w1");
    f.runs("claude", "w1b");
    mail::moved(&f.home, "w1", "w1b").unwrap();
    f.settle();
    assert!(f.mailed().is_empty());
    assert!(f.topic().workers["w1b"].is_open());
    f.tell("w1b", Kind::TurnEnded);
    f.settle();
    assert_eq!(f.mailed(), ["w1b finished a turn"]);
}

#[test]
fn one_filed_by_hand_before_the_topic_had_files_is_a_worker_and_its_last_turn_is_told() {
    let f = fixture();
    f.runs("codex", "late");
    let path = state::path(&f.home, "codex", "late").unwrap();
    let mut s = state::read(&path).unwrap().unwrap();
    s.at = s.started + SignedDuration::from_secs(2);
    state::write(&path, &s).unwrap();
    Config::change(&f.home, |c| {
        c.list.set_topic("o:codex:late", Some("a"));
    })
    .unwrap();
    f.settle();
    assert!(f.topic().workers.contains_key("late"));
    assert_eq!(f.mailed(), ["late finished a turn"]);
}
