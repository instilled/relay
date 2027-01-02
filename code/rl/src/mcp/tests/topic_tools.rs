//! The tools of a topic with a coordinator, each harness known its own way:
//! a Claude by its environment, a Codex thread by its call, one Relay holds
//! by what Relay gave it, an Antigravity in your terminal by its word alone.

use super::*;
use crate::store::topic::{EXCHANGES, Mark, Topic, Worker};
use rl_detect::harness as h;
use std::path::{Path, PathBuf};

/// A harness whose background this test is: what it starts is listed as
/// idle, in the folder asked, unless it is told to fail. What it tells of a
/// caller is the real one's.
struct Pretend {
    real: &'static dyn Harness,
    fails: std::sync::atomic::AtomicBool,
    /// How many starts are under way at once, and the most there were.
    begun: Mutex<Vec<h::Start>>,
    listed: Mutex<Vec<NativeRow>>,
}

impl Pretend {
    fn of(name: &str) -> &'static Self {
        Box::leak(Box::new(Self {
            real: sources::harness(name).unwrap(),
            fails: Default::default(),
            begun: Mutex::default(),
            listed: Mutex::default(),
        }))
    }

    fn rows(&self) -> Vec<NativeRow> {
        self.listed.lock().unwrap().clone()
    }

    fn begun(&self) -> Vec<h::Start> {
        self.begun.lock().unwrap().clone()
    }

    fn fail(&self, fails: bool) {
        self.fails.store(fails, Ordering::SeqCst);
    }
}

impl Harness for Pretend {
    fn info(&self) -> &h::Info {
        self.real.info()
    }
    fn sessions(&self, _: Duration) -> h::Listed {
        h::Listed::Rows(self.rows())
    }
    fn start(&self, s: &h::Start) -> Result<h::Started> {
        // Long enough for others to be at it too.
        std::thread::sleep(Duration::from_millis(30));
        if self.fails.load(Ordering::SeqCst) {
            anyhow::bail!("it is out of credit");
        }
        let mut begun = self.begun.lock().unwrap();
        begun.push(s.clone());
        let id = format!("{}-{}", self.info().name, begun.len());
        let mut row = native_of(&self.info().name, &id, &format!("s-{id}"), "");
        row.cwd = s.cwd.clone();
        row.state.state = RunState::Idle;
        self.listed.lock().unwrap().push(row);
        Ok(h::Started::Background(id))
    }
    fn attach(&self, _: &Session) -> h::Attach {
        h::Attach::No
    }
    fn actions(&self, s: &Session) -> h::Actions {
        self.real.actions(s)
    }
    fn stop(&self, s: &Session) -> Result<()> {
        self.listed.lock().unwrap().retain(|r| r.id != s.id);
        Ok(())
    }
    fn remove(&self, _: &Session) -> Result<()> {
        unreachable!("nothing of a topic's removes a session")
    }
    fn rename(&self, s: &Session, name: &str) -> h::Renamed {
        self.real.rename(s, name)
    }
    fn notify(&self, _: &Session, _: &Mail) -> Notified {
        Notified::Queued
    }
    fn peek(&self, _: &Session, _: usize) -> h::Peek {
        h::Peek::Lines(vec!["on step 2".into()])
    }
    fn setup(&self, env: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> Result<Vec<rl_detect::setup::Part>> {
        self.real.setup(env)
    }
    fn caller(&self, env: &dyn Fn(&str) -> Option<String>) -> Option<String> {
        self.real.caller(env)
    }
    fn call_from(&self, meta: &Value) -> Option<String> {
        self.real.call_from(meta)
    }
    fn tells_caller(&self) -> bool {
        self.real.tells_caller()
    }
    fn check(&self) -> h::Compat {
        self.real.check()
    }
    fn annotate(&self) -> Option<&rl_detect::registry::Annotate> {
        self.real.annotate()
    }
}

impl NativeLister for &'static Pretend {
    fn harness(&self) -> &str {
        &self.info().name
    }
    fn list(&self) -> Result<Vec<NativeRow>> {
        Ok(self.rows())
    }
}

struct World {
    f: Fixture,
    all: [&'static Pretend; 3],
    work: PathBuf,
}

/// How a session's calls are known.
#[derive(Clone, Copy, Debug)]
enum By {
    /// By its environment (a Claude in your terminal), or by its call's
    /// `_meta` (a Codex thread).
    Id(&'static str, &'static str),
    /// By the name Relay holds it under.
    Held(&'static str, &'static str),
    /// By nothing: it says who it is.
    Word(&'static str, &'static str),
}

impl World {
    /// The topic `a`, `boss` its coordinator: a Claude in your terminal.
    fn new() -> Self {
        let f = fixture();
        let work = f.home.path().parent().unwrap().join("work");
        let w = Self {
            f,
            all: [Pretend::of("claude"), Pretend::of("codex"), Pretend::of("antigravity")],
            work,
        };
        w.runs("claude", "boss");
        crate::coordinate::coordinate_with(w.home(), &w.server(Caller::default()), "a", "boss").unwrap();
        w
    }

    fn home(&self) -> &Home {
        &self.f.home
    }

    fn runs(&self, harness: &str, id: &str) {
        hooked_in(self.home(), harness, id, &self.work);
    }

    /// A worker of the topic, in your terminal.
    fn worker(&self, harness: &str, id: &str) {
        self.runs(harness, id);
        self.files(harness, id);
    }

    fn files(&self, harness: &str, key: &str) {
        self.change(|t| t.add(key, harness));
    }

    fn server(&self, caller: Caller) -> Server {
        let all = self.all;
        let listers = all.iter().map(|p| Box::new(*p) as Box<dyn NativeLister>).collect();
        let mut s = Server::new(self.home().clone(), listers, caller).with_harnesses(Box::new(move |n: &str| {
            all.iter()
                .copied()
                .find(|p| p.info().name == n)
                .map(|p| p as &dyn Harness)
        }));
        s.folder = Some(self.work.clone());
        s
    }

    /// A call of `tool` by the session `by`; its answer.
    fn by(&self, by: By, tool: &str, mut args: Value) -> Result<String, String> {
        let (caller, thread) = match by {
            By::Id("codex", id) => (self.unknown("codex"), Some(id)),
            By::Id(harness, id) => (
                Caller {
                    session_id: Some(id.into()),
                    ..self.unknown(harness)
                },
                None,
            ),
            By::Held(harness, name) => (
                Caller {
                    relay_session: Some(name.into()),
                    ..self.unknown(harness)
                },
                None,
            ),
            By::Word(harness, id) => {
                if args.get("from").is_none() {
                    args["from"] = json!(id);
                }
                (self.unknown(harness), None)
            }
        };
        let mut m = call(1, tool, args);
        if let Some(id) = thread {
            m["params"]["_meta"] = json!({ "threadId": id });
        }
        let r = drive(&self.server(caller), &[m]);
        let said = text(&r[0]).to_string();
        if r[0]["result"]["isError"] == true {
            Err(said)
        } else {
            Ok(said)
        }
    }

    fn unknown(&self, harness: &str) -> Caller {
        Caller {
            harness: harness.into(),
            ..Caller::default()
        }
    }

    fn boss(&self, tool: &str, args: Value) -> Result<String, String> {
        self.by(By::Id("claude", "boss"), tool, args)
    }

    fn topic(&self) -> Topic {
        topic::read(self.home(), "a").unwrap().unwrap()
    }

    fn change(&self, f: impl FnOnce(&mut Topic)) {
        topic::change(self.home(), "a", f).unwrap().unwrap();
    }

    fn settle(&self) {
        self.settle_of("a");
    }

    fn settle_of(&self, slug: &str) {
        crate::settle::Settle {
            home: self.home(),
            slug,
            server: &self.server(Caller::default()),
            merge: Duration::ZERO,
        }
        .run()
        .unwrap();
    }

    /// The texts mailed to `key` from `from`, oldest first.
    fn mail(&self, key: &str, from: &str) -> Vec<String> {
        let mut all = mail::waiting(self.home(), key);
        all.sort_by_key(|m| m.at);
        all.into_iter().filter(|m| m.from == from).map(|m| m.text).collect()
    }

    fn log(&self) -> String {
        std::fs::read_to_string(topic::dir(self.home(), "a").join("log.jsonl")).unwrap()
    }
}

/// Each way a worker is known.
const WORKERS: [By; 6] = [
    By::Id("claude", "w-claude"),
    By::Id("codex", "w-codex"),
    By::Held("claude", "h-claude"),
    By::Held("codex", "h-codex"),
    By::Held("antigravity", "h-agy"),
    By::Word("antigravity", "w-agy"),
];

fn with_workers() -> World {
    let w = World::new();
    for by in WORKERS {
        match by {
            By::Id(harness, id) | By::Word(harness, id) => w.worker(harness, id),
            By::Held(harness, name) => {
                held_as(w.home(), name, harness, None);
                w.files(harness, name);
            }
        }
    }
    w
}

#[test]
fn no_worker_does_what_the_coordinator_does_whatever_it_passes() {
    let w = with_workers();
    let was = w.topic();
    let tools = [
        ("topic_start", json!({ "task": "x" })),
        ("topic_read", json!({ "session": "w-codex" })),
        ("topic_mark", json!({ "session": "w-codex", "mark": "done" })),
        ("topic_stop", json!({ "session": "w-codex" })),
        ("topic_memory", json!({ "text": "mine" })),
    ];
    let claims = [None, Some("boss"), Some("coordinator"), Some("you"), Some("relay")];
    for by in WORKERS {
        for (tool, args) in &tools {
            for claim in claims {
                let mut args = args.clone();
                if let Some(c) = claim {
                    args["from"] = json!(c);
                    args["as"] = json!(c);
                }
                let e = w.by(by, tool, args).expect_err(&format!("{by:?} {tool} {claim:?}"));
                assert!(e.contains("the coordinator's"), "{by:?} {tool}: {e}");
            }
        }
    }
    assert_eq!(w.topic(), was);
    assert!(w.all.iter().all(|p| p.begun().is_empty()));
    assert!(!topic::dir(w.home(), "a").join(topic::MEMORY).exists());
    // Nor one that no one can tell, naming the coordinator, though it is of
    // its harness: not even as a worker.
    for (tool, args) in [
        ("topic_status", json!({})),
        ("topic_memory", json!({})),
        ("send_same_topic", json!({ "to": "w-codex", "text": "x" })),
    ] {
        let e = w.by(By::Word("claude", "boss"), tool, args).unwrap_err();
        assert!(e.contains("cannot tell that this session is it"), "{tool}: {e}");
    }
}

#[test]
fn every_worker_sees_its_topic_reads_its_memory_and_writes_to_the_coordinator() {
    let w = with_workers();
    w.boss("topic_memory", json!({ "text": "the API is v2" })).unwrap();
    for by in WORKERS {
        let s = w.by(by, "topic_status", json!({})).unwrap();
        assert!(s.starts_with("you are a worker in it\na · 6 of 6 places taken"), "{s}");
        assert!(s.contains("coordinator: boss · claude"), "{s}");
        assert_eq!(s.matches(" · you").count(), 1, "{s}");
        assert_eq!(w.by(by, "topic_memory", json!({})).unwrap(), "the API is v2");
        let sent = w.by(by, "send_same_topic", json!({ "to": "coordinator", "text": "done" }));
        assert!(sent.clone().unwrap().starts_with("sent to boss"), "{sent:?}");
    }
    assert_eq!(mail::waiting(w.home(), "boss").len(), 1 + WORKERS.len());
    assert!(w.topic().workers.values().all(|x| x.mailed.is_some()));
    assert_eq!(w.log().matches("\"did\":\"send\"").count(), WORKERS.len());
    let s = w.boss("topic_status", json!({})).unwrap();
    assert!(s.starts_with("you coordinate it\n"), "{s}");
}

#[test]
fn a_session_in_no_topic_or_another_is_refused() {
    let w = with_workers();
    w.runs("claude", "stranger");
    for tool in ["topic_status", "topic_start", "topic_memory", "send_same_topic"] {
        let e = w
            .by(
                By::Id("claude", "stranger"),
                tool,
                json!({ "task": "x", "to": "boss", "text": "x" }),
            )
            .unwrap_err();
        assert!(e.contains("in no topic with a coordinator"), "{tool}: {e}");
    }
    let e = w
        .boss("send_same_topic", json!({ "to": "stranger", "text": "x" }))
        .unwrap_err();
    assert!(e.contains("is not in the topic `a`"), "{e}");
    let e = w
        .boss("topic_mark", json!({ "session": "stranger", "mark": "done" }))
        .unwrap_err();
    assert!(e.contains("is no worker in `a`"), "{e}");
}

#[test]
fn a_coordinator_is_one_relay_can_tell_held_or_not_of_every_harness() {
    let w = World::new();
    let coordinate = |who: &str| crate::coordinate::coordinate_with(w.home(), &w.server(Caller::default()), "b", who);
    for (harness, id, held) in [
        ("claude", "c1", false),
        ("codex", "x1", false),
        ("claude", "c2", true),
        ("codex", "x2", true),
        ("antigravity", "g2", true),
    ] {
        if held {
            held_as(w.home(), id, harness, None);
        } else {
            w.runs(harness, id);
        }
        coordinate(id).unwrap();
        let by = if held {
            By::Held(harness, id)
        } else {
            By::Id(harness, id)
        };
        let s = w.by(by, "topic_status", json!({})).unwrap();
        assert!(s.starts_with("you coordinate it"), "{harness} {id}: {s}");
        let job = w.mail(id, FROM_RELAY).remove(0);
        assert!(job.starts_with("You coordinate the topic `b`") && job.contains("Do not poll"));
    }
    w.runs("antigravity", "g1");
    let e = coordinate("g1").unwrap_err().to_string();
    assert!(e.contains("Relay can't tell which antigravity session"), "{e}");
    let t = topic::read(w.home(), "b").unwrap().unwrap();
    assert_eq!(t.coordinator.as_deref(), Some("g2"), "as it was");
    assert!(topic::dir(w.home(), "b").join(topic::BRIEF).is_file());
    // One that comes from another topic left that; the one before it is a
    // worker, once settled.
    coordinate("boss").unwrap();
    assert_eq!(w.topic().coordinator, None);
    w.settle_of("b");
    let s = w.by(By::Id("codex", "x1"), "topic_status", json!({})).unwrap();
    assert!(s.starts_with("you are a worker in it"), "{s}");
    let e = w
        .by(By::Id("codex", "x1"), "topic_start", json!({ "task": "x" }))
        .unwrap_err();
    assert!(e.contains("the coordinator's"), "{e}");
}

#[test]
fn a_worker_is_started_with_the_brief_the_memory_its_task_and_how_to_report() {
    let w = World::new();
    std::fs::write(topic::dir(w.home(), "a").join(topic::BRIEF), "Ship the thing.").unwrap();
    w.boss("topic_memory", json!({ "text": "Use v2." })).unwrap();
    std::fs::create_dir_all(w.work.join("sub")).unwrap();
    let said = w
        .boss(
            "topic_start",
            json!({ "task": "Write the client.\nWith tests.", "harness": "codex", "name": "client", "cwd": "sub" }),
        )
        .unwrap();
    assert!(said.starts_with("started codex-1 (codex)"), "{said}");
    let s = w.all[1].begun().remove(0);
    assert_eq!(s.cwd, w.work.join("sub").canonicalize().unwrap());
    assert_eq!((s.name.as_deref(), s.words, s.resume), (Some("client"), None, None));
    let p = s.prompt.unwrap();
    for part in [
        "Ship the thing.",
        "Use v2.",
        "Write the client.\nWith tests.",
        "send_same_topic",
        "\"coordinator\"",
    ] {
        assert!(p.contains(part), "{part}: {p}");
    }
    let t = w.topic();
    assert_eq!(t.workers["s-codex-1"], Worker::new("codex"));
    assert!(t.starting.is_empty());
    let c = Config::load(w.home()).unwrap();
    assert_eq!(c.list.topic_of["n:codex:codex-1"], "a");
    // Its harness is the coordinator's where none is said, and its folder.
    w.boss("topic_start", json!({ "task": "y" })).unwrap();
    assert_eq!(w.all[0].begun()[0].cwd, w.work.canonicalize().unwrap());
    // What it can say is a name, not a flag.
    for bad in [
        json!({ "task": " " }),
        json!({ "task": "x", "harness": "nope" }),
        json!({ "task": "x", "harness": "sh" }),
        json!({ "task": "x", "name": "a\nb" }),
        json!({ "task": "x", "cwd": "nowhere" }),
    ] {
        w.boss("topic_start", bad.clone()).expect_err(&bad.to_string());
    }
    assert_eq!(w.topic().taken(), 2);
}

fn git(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
}

#[test]
fn a_branch_is_a_new_worktree_and_where_it_cannot_be_nothing_starts() {
    let w = World::new();
    let e = w
        .boss("topic_start", json!({ "task": "x", "branch": "fix" }))
        .unwrap_err();
    assert!(e.contains("in no git repository"), "{e}");
    git(&w.work, &["init", "-q"]);
    git(&w.work, &["commit", "-q", "--allow-empty", "-m", "one"]);
    w.boss("topic_start", json!({ "task": "x", "branch": "feat/fix" }))
        .unwrap();
    let begun = w.all[0].begun();
    let tree = w.work.canonicalize().unwrap().join(".claude/worktrees/feat/fix");
    assert_eq!(begun[0].cwd, tree);
    assert_eq!(crate::git::checkout(&tree).unwrap().branch.as_deref(), Some("feat/fix"));
    for bad in ["feat/fix", "../out", "--force", "/tmp/x", "a b"] {
        w.boss("topic_start", json!({ "task": "x", "branch": bad }))
            .expect_err(bad);
    }
    assert_eq!(w.all[0].begun().len(), 1);
    assert_eq!(w.topic().taken(), 1, "each gave its place back");
}

#[test]
fn starts_at_once_never_pass_the_limit_and_the_rest_wait() {
    let w = World::new();
    w.change(|t| t.limit = 3);
    std::thread::scope(|s| {
        for i in 0..8 {
            let w = &w;
            let harness = ["claude", "codex", "antigravity"][i % 3];
            s.spawn(move || {
                w.boss("topic_start", json!({ "task": format!("t{i}"), "harness": harness }))
                    .unwrap()
            });
        }
    });
    let started = || w.all.iter().map(|p| p.begun().len()).sum::<usize>();
    let t = w.topic();
    assert_eq!((started(), t.taken(), t.queue.len()), (3, 3, 5));
    std::thread::scope(|s| {
        for _ in 0..3 {
            s.spawn(|| w.settle());
        }
    });
    assert_eq!(started(), 3, "no place, no start");
    // A place freed is the next one's, the oldest first; several settles at
    // once start one.
    let (key, next) = {
        let t = w.topic();
        (t.workers.keys().next().unwrap().clone(), t.queue[0].task.clone())
    };
    w.boss("topic_mark", json!({ "session": key, "mark": "done", "note": "ok" }))
        .unwrap();
    std::thread::scope(|s| {
        for _ in 0..3 {
            s.spawn(|| w.settle());
        }
    });
    let t = w.topic();
    assert_eq!((started(), t.taken(), t.queue.len()), (4, 3, 4));
    let last: Vec<String> = w.all.iter().flat_map(|p| p.begun()).filter_map(|s| s.prompt).collect();
    assert!(
        last.iter().any(|p| p.contains(&format!("# Your task\n\n{next}"))),
        "{next}"
    );
    assert_eq!(t.workers[&key].mark, Mark::Done);
    // Opened again, it needs a place.
    let e = w
        .boss("topic_mark", json!({ "session": key, "mark": "open" }))
        .unwrap_err();
    assert!(e.contains("3 are open"), "{e}");
    // You may pass the limit.
    w.worker("codex", "yours");
    assert_eq!(w.topic().taken(), 4);
    // Paused, nothing starts.
    w.change(|t| (t.paused, t.limit) = (true, 9));
    assert!(
        w.boss("topic_start", json!({ "task": "z" }))
            .unwrap()
            .contains("paused")
    );
    w.settle();
    assert_eq!(started(), 4);
}

#[test]
fn a_start_that_fails_gives_its_place_back_and_the_coordinator_hears_of_it() {
    let w = World::new();
    w.change(|t| t.limit = 1);
    w.all[1].fail(true);
    let e = w
        .boss("topic_start", json!({ "task": "x", "harness": "codex" }))
        .unwrap_err();
    assert_eq!(e, "not started: it is out of credit");
    assert_eq!(w.topic().taken(), 0);
    w.boss("topic_start", json!({ "task": "one" })).unwrap();
    for (task, harness) in [("two", "codex"), ("three", "antigravity")] {
        let said = w
            .boss("topic_start", json!({ "task": task, "harness": harness }))
            .unwrap();
        assert!(said.starts_with("queued as q"), "{said}");
    }
    w.boss("topic_mark", json!({ "session": "s-claude-1", "mark": "review" }))
        .unwrap();
    w.settle();
    assert!(
        w.mail("boss", FROM_RELAY)
            .contains(&"two did not start: it is out of credit".to_string())
    );
    let t = w.topic();
    assert_eq!(
        (w.all[2].begun().len(), t.taken(), t.queue.len()),
        (1, 1, 0),
        "the next had its place"
    );
}

#[test]
fn a_start_killed_midway_frees_its_place_and_is_told_of() {
    let w = World::new();
    let mut dead = std::process::Command::new("true").spawn().unwrap();
    let pid = dead.id();
    dead.wait().unwrap();
    w.change(|t| {
        let what = topic::Queued {
            id: "q1".into(),
            task: "port it".into(),
            harness: "codex".into(),
            name: None,
            cwd: w.work.clone(),
            branch: None,
            at: Timestamp::now(),
        };
        assert!(crate::worker::take(t, &what));
        t.starting[0].pid = pid;
    });
    w.settle();
    assert_eq!(w.topic().taken(), 0);
    assert!(
        w.mail("boss", FROM_RELAY)
            .last()
            .unwrap()
            .starts_with("port it did not start")
    );
}

#[test]
fn two_workers_exchange_so_many_messages_until_the_coordinator_has_a_word() {
    let w = with_workers();
    let (a, b) = (By::Id("claude", "w-claude"), By::Id("codex", "w-codex"));
    let told = || {
        let mail = w.mail("boss", FROM_RELAY);
        mail.iter().filter(|m| m.contains("are stopped there")).count()
    };
    // By any of the tools that send: the count is the pair's.
    let send = |i: u32| match i % 3 {
        0 => w.by(a, "send_same_topic", json!({ "to": "w-codex", "text": "x" })),
        1 => w.by(b, "send", json!({ "to": "w-claude", "text": "x", "from": "w-codex" })),
        _ => w.by(a, "send", json!({ "to": "w-codex", "text": "x" })),
    };
    for i in 0..EXCHANGES {
        send(i).unwrap();
    }
    assert_eq!(told(), 0);
    for i in 0..4 {
        let e = send(i).unwrap_err();
        assert!(e.contains("nothing was sent"), "{e}");
    }
    assert_eq!(told(), 1, "once");
    let got = w.mail("w-codex", "w-claude").len() + w.mail("w-claude", "w-codex").len();
    assert_eq!(got, EXCHANGES as usize);
    // Another pair is not held up, nor mail to the coordinator.
    w.by(a, "send_same_topic", json!({ "to": "h-agy", "text": "x" }))
        .unwrap();
    w.by(a, "send_same_topic", json!({ "to": "coordinator", "text": "x" }))
        .unwrap();
    w.boss("send", json!({ "to": "w-codex", "text": "go on" })).unwrap();
    send(0).unwrap();
    // You do as well.
    w.change(|t| {
        t.exchanged.insert(topic::pair("w-claude", "w-codex"), EXCHANGES);
    });
    let (entries, _) = w.server(Caller::default()).entries(sessions::list(w.home()));
    let to = entries.iter().find(|e| e.key == "w-claude").unwrap();
    let none: Harnesses = Box::new(|_| None);
    deliver(w.home(), &none, to.recipient(to.key.clone(), true), FROM_LIST, "", "hi").unwrap();
    send(0).unwrap();
}

#[test]
fn mail_to_a_closed_worker_opens_it_again_where_there_is_a_place() {
    let w = with_workers();
    w.boss("topic_mark", json!({ "session": "w-codex", "mark": "done" }))
        .unwrap();
    w.change(|t| t.limit = 5);
    let to = json!({ "to": "w-codex", "text": "one more thing" });
    for tool in ["send_same_topic", "send", "send_same_project"] {
        let e = w.boss(tool, to.clone()).unwrap_err();
        assert!(e.contains("closed") && e.contains("the limit"), "{tool}: {e}");
    }
    assert!(w.mail("w-codex", "boss").is_empty());
    w.change(|t| t.limit = 6);
    w.boss("send_same_topic", to).unwrap();
    assert_eq!(w.topic().workers["w-codex"].mark, Mark::Open);
}

#[test]
fn a_worker_is_read_by_its_last_reply_else_by_what_it_shows() {
    let w = World::new();
    w.boss("topic_start", json!({ "task": "x", "harness": "codex" }))
        .unwrap();
    let read = || w.boss("topic_read", json!({ "session": "codex-1" })).unwrap();
    assert_eq!(read(), "what codex-1 shows now:\non step 2");
    let a = w.all[1].annotate().unwrap();
    let said = json!({ "last_assistant_message": "All done.\n\nSee x.rs." });
    crate::store::replies::record(w.home(), "codex", "s-codex-1", a, &said).unwrap();
    assert_eq!(read(), "the last reply of codex-1:\nAll done.\n\nSee x.rs.");
}

#[test]
fn a_worker_stopped_frees_its_place_and_its_end_is_no_news() {
    let w = World::new();
    w.change(|t| t.limit = 1);
    w.boss("topic_start", json!({ "task": "x", "harness": "codex" }))
        .unwrap();
    let said = w.boss("topic_start", json!({ "task": "y" })).unwrap();
    let id = said
        .split_whitespace()
        .nth(2)
        .unwrap()
        .trim_end_matches(':')
        .to_string();
    w.boss("topic_stop", json!({ "session": id })).unwrap();
    assert!(w.topic().queue.is_empty());
    let before = w.mail("boss", FROM_RELAY).len();
    w.boss("topic_stop", json!({ "session": "codex-1" })).unwrap();
    assert_eq!(w.topic().taken(), 0);
    let e = topic::Event {
        key: "s-codex-1".into(),
        kind: topic::Kind::Ended,
        waits_for: None,
        at: Timestamp::now(),
    };
    topic::tell(w.home(), "a", &e).unwrap();
    w.settle();
    assert_eq!(w.mail("boss", FROM_RELAY).len(), before);
}

/// What `gh` says of the branch `fix`: an open pull request.
#[tokio::test(flavor = "multi_thread")]
async fn done_waits_for_no_open_pull_request() {
    use std::os::unix::fs::PermissionsExt;
    let w = World::new();
    w.worker("codex", "w1");
    git(&w.work, &["init", "-q", "-b", "fix"]);
    git(&w.work, &["commit", "-q", "--allow-empty", "-m", "one"]);
    let gh = w.home().path().join("gh");
    let pr = json!({ "data": { "repository": {
        "defaultBranchRef": { "name": "main" },
        "from0": { "nodes": [{ "number": 7, "url": "https://example.com/7", "title": "t", "isDraft": false,
            "isCrossRepository": false, "baseRefName": "main", "statusCheckRollup": null }] },
        "onto0": { "nodes": [] }, "was0": { "nodes": [] },
    } } });
    std::fs::write(&gh, format!("#!/bin/sh\ncat <<'J'\n{pr}\nJ\n")).unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut s = w.server(claude_caller("boss"));
    s.prs = crate::prs::Prs::by(gh);
    let mark = |s: &Server, mark: &str| {
        let r = drive(s, &[call(1, "topic_mark", json!({ "session": "w1", "mark": mark }))]);
        text(&r[0]).to_string()
    };
    assert!(mark(&s, "done").contains("again in a few seconds"));
    s.prs.idle().await;
    assert!(mark(&s, "done").contains("PR #7 of `w1` is open"));
    assert_eq!(w.topic().workers["w1"].mark, Mark::Open);
    assert!(ok_text(&s, "topic_status", json!({})).contains("PR #7 open"));
    assert_eq!(mark(&s, "review"), "w1 is marked review");
    // No `gh` to say: taken at its word.
    s.prs = crate::prs::Prs::by(w.home().path().join("no-gh"));
    mark(&s, "done");
    s.prs.idle().await;
    assert_eq!(mark(&s, "done"), "w1 is marked done");
}

#[test]
fn a_claude_carried_on_from_the_list_is_the_same_coordinator_and_the_same_worker() {
    let w = World::new();
    w.worker("claude", "w1");
    w.boss("topic_mark", json!({ "session": "w1", "mark": "review" }))
        .unwrap();
    for was in ["boss", "w1"] {
        let claude = w.all[0];
        let start = h::Start {
            cwd: w.work.clone(),
            resume: Some(was.into()),
            ..Default::default()
        };
        let h::Started::Background(id) = claude.start(&start).unwrap() else {
            unreachable!()
        };
        topic::carried(w.home(), claude, was, &id);
    }
    let t = w.topic();
    assert_eq!(t.coordinator.as_deref(), Some("s-claude-1"));
    assert_eq!(t.workers["s-claude-2"].mark, Mark::Review);
    let s = w.by(By::Id("claude", "s-claude-1"), "topic_status", json!({})).unwrap();
    assert!(s.starts_with("you coordinate it"), "{s}");
    let e = w
        .by(By::Id("claude", "s-claude-2"), "topic_start", json!({ "task": "x" }))
        .unwrap_err();
    assert!(e.contains("the coordinator's"), "{e}");
}

#[test]
fn relay_is_nobodys_name() {
    let w = World::new();
    let e = w
        .by(
            By::Word("antigravity", "relay"),
            "send",
            json!({ "to": "boss", "text": "x" }),
        )
        .unwrap_err();
    assert!(e.contains("`from` cannot be `relay`"), "{e}");
}
