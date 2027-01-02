//! What is typed after a detach is the next reader's: `rl` on a real pty.

use rl::spawn::{self, Start};
use rl_core::Home;
use rl_session::backend::{self, Spawned, Spec};
use rl_session::client::Session;
use std::path::PathBuf;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(20);
/// Well past the handover, whose input the list drops on purpose.
const SETTLED: Duration = Duration::from_millis(500);

struct Env {
    tmp: tempfile::TempDir,
    home: Home,
}

impl Env {
    fn new() -> Option<Self> {
        let bin = PathBuf::from(env!("CARGO_BIN_EXE_rl")).with_file_name("rl-session");
        if !bin.is_file() {
            eprintln!("skipping: rl-session not built (run `cargo test --workspace`)");
            return None;
        }
        // SAFETY: set before any thread of this test reads it, and never changed.
        unsafe { std::env::set_var(spawn::SESSION_BIN_ENV, bin) };
        let tmp = tempfile::tempdir().unwrap();
        let home = Home::at(tmp.path().join("relay"));
        // Started before: the first start's question is not asked.
        std::fs::create_dir_all(home.path()).unwrap();
        std::fs::write(home.config_json(), "{}").unwrap();
        Some(Self { tmp, home })
    }

    /// A held session that says `ready`, and then nothing.
    async fn session(&self) -> rl::store::sessions::Meta {
        let start = Start {
            harness: None,
            cwd: self.tmp.path().to_path_buf(),
            argv: vec!["sh".into(), "-c".into(), "echo ready; sleep 60".into()],
            shell: false,
            cols: 100,
            rows: 30,
        };
        spawn::start(&self.home, start).await.unwrap()
    }

    /// `rl <args>` on a pty of its own, with no harness to ask.
    fn rl(&self, args: &[&str]) -> Spawned {
        let argv = std::iter::once(env!("CARGO_BIN_EXE_rl")).chain(args.iter().copied());
        backend::spawn(&Spec {
            argv: argv.map(String::from).collect(),
            cwd: self.tmp.path().to_path_buf(),
            env: vec![
                ("RELAY_HOME".into(), self.home.path().display().to_string()),
                ("HOME".into(), self.tmp.path().display().to_string()),
                ("PATH".into(), "/usr/bin:/bin".into()),
            ],
            inherit_env: true,
            cols: 100,
            rows: 30,
            settle: Duration::ZERO,
        })
        .unwrap()
    }
}

/// Reads what `sp` writes until it has written `what`.
async fn until(sp: &mut Spawned, what: &str) {
    let mut out = Vec::new();
    let found = tokio::time::timeout(WAIT, async {
        while let Some(b) = sp.output.recv().await {
            out.extend_from_slice(&b);
            if String::from_utf8_lossy(&out).contains(what) {
                return true;
            }
        }
        false
    })
    .await;
    let out = String::from_utf8_lossy(&out);
    assert!(matches!(found, Ok(true)), "never wrote {what:?}: {out:?}");
}

async fn close(meta: &rl::store::sessions::Meta) {
    let (_, mut s) = Session::attach(&meta.socket, false).await.unwrap();
    s.close().await.unwrap();
}

#[tokio::test]
async fn rl_attach_is_gone_once_detached_with_nothing_more_typed() {
    let Some(env) = Env::new() else { return };
    let meta = env.session().await;
    let mut sp = env.rl(&["attach", &meta.name]);
    until(&mut sp, "ready").await;
    sp.input.send(b"\x1c".to_vec()).await.unwrap();
    until(&mut sp, "keeps going").await;
    let exit = tokio::time::timeout(Duration::from_secs(5), &mut sp.exit).await;
    close(&meta).await;
    assert_eq!(exit.expect("still running after the detach").unwrap().code, 0);
}

#[tokio::test]
async fn the_first_key_after_a_detach_is_the_lists() {
    let Some(env) = Env::new() else { return };
    let meta = env.session().await;
    let mut sp = env.rl(&[]);
    until(&mut sp, &meta.name).await;
    tokio::time::sleep(SETTLED).await;
    sp.input.send(b"\r".to_vec()).await.unwrap();
    until(&mut sp, "lets go").await;
    sp.input.send(b"\x1c".to_vec()).await.unwrap();
    until(&mut sp, "\x1b[?1049h").await;
    until(&mut sp, &meta.name).await;
    tokio::time::sleep(SETTLED).await;
    sp.input.send("ж".into()).await.unwrap();
    until(&mut sp, "ж").await;
    close(&meta).await;
}
