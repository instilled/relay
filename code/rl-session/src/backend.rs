//! Spawning the child on a PTY, as a [`Spawned`] handle.
//!
//! The PTY reader is blocking, so it lives on its own thread and hands chunks
//! to the async side over a channel.
//!
//! A reader that has caught up waits `settle` before reading again. Nothing is
//! held back — what was read is already on its way — but the next read finds a
//! whole burst instead of the few bytes one `printf` wrote, so the holder wakes
//! once for it rather than hundreds of times. It is also the backpressure a
//! terminal gives a program: without it the holder drains the pty the instant
//! anything lands, and a child that redraws in a loop spins at full speed
//! against a reader nobody is even watching.
//!
//! Caught up is a read of a few bytes, not one that left room in the buffer: a
//! pty hands over 4 KiB a read at most on Linux and 1 KiB on macOS, however
//! much is waiting, so a full screen comes in many reads and none may wait.

use crate::exit::{Exit, signal_name};
use anyhow::{Context, Result};
use jiff::Timestamp;
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tracing::{debug, warn};

const CHUNK: usize = 8192;
/// Output chunks buffered between the reader thread and the holder.
const OUTPUT_QUEUE: usize = 256;
/// A read this long is part of something bigger still on its way (see the
/// module's words): under what any system's pty gives in one read, over what
/// one `printf` writes.
const BACKLOG: usize = 512;
/// The most `gather` joins.
const GATHER_MOST: usize = 64 * 1024;

/// `first` and the chunks already waiting after it in `rx`, as one: reads a
/// reader has fallen behind on cost it one step, not one each. Waits for
/// nothing.
pub fn gather(mut first: Vec<u8>, rx: &mut mpsc::Receiver<Vec<u8>>) -> Vec<u8> {
    while first.len() < GATHER_MOST
        && let Ok(more) = rx.try_recv()
    {
        first.extend_from_slice(&more);
    }
    first
}

/// One reader thread's whole life: read, hand on, and — once caught up — let
/// the next burst gather for `settle` before reading again.
fn pump(mut r: impl Read, tx: mpsc::Sender<Vec<u8>>, settle: Duration, what: &str) {
    let mut buf = vec![0u8; CHUNK];
    loop {
        match r.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if tx.blocking_send(buf[..n].to_vec()).is_err() {
                    break;
                }
                // A few bytes means we are level with the child: anything it
                // writes next can gather instead of waking us per `printf`.
                // More means there is a backlog, so go straight back.
                if n < BACKLOG && !settle.is_zero() {
                    std::thread::sleep(settle);
                }
            }
            // EIO on a pty master is the normal "slave closed" on Linux/macOS.
            Err(e) => {
                debug!(error = %e, stream = what, "read ended");
                break;
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct Spec {
    pub argv: Vec<String>,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
    /// Start from the holder's environment (true) or from nothing but `env`.
    pub inherit_env: bool,
    pub cols: u16,
    pub rows: u16,
    /// How long a reader that has caught up waits before reading again; zero
    /// reads as fast as the child writes.
    pub settle: Duration,
}

pub type Resizer = Arc<dyn Fn(u16, u16) -> Result<()> + Send + Sync>;

/// Reads the terminal's foreground process group: `Some(true)` when the shell
/// itself owns it, `Some(false)` when a child program does, `None` when it
/// can't be read.
pub type Foreground = Arc<dyn Fn() -> Option<bool> + Send + Sync>;

pub struct Spawned {
    pub pid: u32,
    pub output: mpsc::Receiver<Vec<u8>>,
    pub input: mpsc::Sender<Vec<u8>>,
    pub exit: oneshot::Receiver<Exit>,
    pub resize: Resizer,
    /// Terminal-foreground probe.
    pub foreground: Foreground,
}

pub fn spawn(spec: &Spec) -> Result<Spawned> {
    if spec.argv.is_empty() {
        anyhow::bail!("argv must not be empty");
    }
    let pty = native_pty_system();
    let size = PtySize {
        rows: spec.rows,
        cols: spec.cols,
        pixel_width: 0,
        pixel_height: 0,
    };
    let pair = pty.openpty(size).context("openpty")?;

    let mut cmd = CommandBuilder::new(&spec.argv[0]);
    cmd.args(&spec.argv[1..]);
    cmd.cwd(&spec.cwd);
    if !spec.inherit_env {
        cmd.env_clear();
    }
    for (k, v) in &spec.env {
        cmd.env(k, v);
    }
    if cmd.get_env("TERM").is_none() {
        cmd.env("TERM", "xterm-256color");
    }
    let mut child = pair
        .slave
        .spawn_command(cmd)
        .with_context(|| format!("spawning {:?}", spec.argv))?;
    drop(pair.slave);
    let pid = child.process_id().context("child has no pid")?;

    let reader = pair.master.try_clone_reader().context("pty reader")?;
    let mut writer = pair.master.take_writer().context("pty writer")?;
    let master: Arc<Mutex<Box<dyn MasterPty + Send>>> = Arc::new(Mutex::new(pair.master));

    let (out_tx, out_rx) = mpsc::channel::<Vec<u8>>(OUTPUT_QUEUE);
    let settle = spec.settle;
    std::thread::Builder::new()
        .name("pty-read".into())
        .spawn(move || pump(reader, out_tx, settle, "pty"))?;

    let (in_tx, mut in_rx) = mpsc::channel::<Vec<u8>>(OUTPUT_QUEUE);
    std::thread::Builder::new().name("pty-write".into()).spawn(move || {
        while let Some(bytes) = in_rx.blocking_recv() {
            if let Err(e) = writer.write_all(&bytes).and_then(|_| writer.flush()) {
                warn!(error = %e, "pty write failed");
                break;
            }
        }
    })?;

    let (exit_tx, exit_rx) = oneshot::channel();
    std::thread::Builder::new().name("pty-wait".into()).spawn(move || {
        let exit = match child.wait() {
            Ok(st) => match st.signal().map(pty_signal_number) {
                // portable-pty renders signals as "Terminated: 15"; normalise
                // to `128 + n` and the signal's name.
                Some(Some(sig)) => Exit {
                    code: 128 + sig,
                    signal: Some(signal_name(sig)),
                    at: Timestamp::now(),
                },
                Some(None) => Exit {
                    code: 128,
                    signal: st.signal().map(String::from),
                    at: Timestamp::now(),
                },
                None => Exit {
                    code: st.exit_code() as i32,
                    signal: None,
                    at: Timestamp::now(),
                },
            },
            Err(e) => {
                warn!(error = %e, "wait failed");
                Exit {
                    code: -1,
                    signal: None,
                    at: Timestamp::now(),
                }
            }
        };
        let _ = exit_tx.send(exit);
    })?;

    let fg_master = master.clone();
    let foreground: Foreground = Arc::new(move || {
        let m = fg_master.lock().ok()?;
        let fd = m.as_raw_fd()?;
        // SAFETY: the fd is owned by the master we hold locked for this call.
        let borrowed = unsafe { std::os::fd::BorrowedFd::borrow_raw(fd) };
        let fg = nix::unistd::tcgetpgrp(borrowed).ok()?;
        Some(fg.as_raw() == pid as i32)
    });

    let resize: Resizer = Arc::new(move |cols, rows| {
        master
            .lock()
            .map_err(|_| anyhow::anyhow!("pty poisoned"))?
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("resize")
    });

    Ok(Spawned {
        pid,
        output: out_rx,
        input: in_tx,
        exit: exit_rx,
        resize,
        foreground,
    })
}

/// portable-pty reports a signal as `strsignal` text: `"Terminated: 15"` on
/// macOS, `"Terminated"` on glibc. Ask `strsignal` which number says that;
/// failing that, take a trailing number (`"Signal 15"`).
fn pty_signal_number(s: &str) -> Option<i32> {
    fn head(s: &str) -> &str {
        s.split(':').next().unwrap_or(s).trim()
    }
    let want = head(s);
    (1..32)
        .find(|&n| {
            // Safe: strsignal returns a string owned by libc; it is copied out
            // before anything else could call strsignal.
            let p = unsafe { nix::libc::strsignal(n) };
            !p.is_null() && unsafe { std::ffi::CStr::from_ptr(p) }.to_str().map(head) == Ok(want)
        })
        .or_else(|| {
            s.rsplit(|c: char| !c.is_ascii_digit())
                .next()
                .and_then(|n| n.parse().ok())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signal_text_from_either_libc_maps_to_its_number() {
        assert_eq!(pty_signal_number("Terminated: 15"), Some(15));
        assert_eq!(pty_signal_number("Terminated"), Some(15));
        assert_eq!(pty_signal_number("Killed: 9"), Some(9));
        assert_eq!(pty_signal_number("Killed"), Some(9));
        assert_eq!(pty_signal_number("Signal 27"), Some(27));
        assert_eq!(pty_signal_number("nonsense"), None);
    }

    /// A pty as macOS has it: 1 KiB a read at most, however much there is.
    struct Pty(usize);

    impl Read for Pty {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = self.0.min(1024).min(buf.len());
            self.0 -= n;
            Ok(n)
        }
    }

    #[test]
    fn a_big_screen_does_not_wait_between_its_reads() {
        let (tx, mut rx) = mpsc::channel(OUTPUT_QUEUE);
        let began = std::time::Instant::now();
        // 100 reads: settling after each would take 10 s.
        pump(Pty(100 * 1024), tx, Duration::from_millis(100), "test");
        assert!(began.elapsed() < Duration::from_secs(2), "{:?}", began.elapsed());
        let mut got = 0;
        while let Ok(b) = rx.try_recv() {
            got += b.len();
        }
        assert_eq!(got, 100 * 1024);
    }

    #[test]
    fn chunks_waiting_are_gathered_in_order_up_to_a_most() {
        let (tx, mut rx) = mpsc::channel(OUTPUT_QUEUE);
        for b in [b"two ".to_vec(), b"three".to_vec()] {
            tx.try_send(b).unwrap();
        }
        assert_eq!(gather(b"one ".to_vec(), &mut rx), b"one two three");
        assert_eq!(gather(b"alone".to_vec(), &mut rx), b"alone");
        tx.try_send(b"next".to_vec()).unwrap();
        assert_eq!(gather(vec![0; GATHER_MOST], &mut rx).len(), GATHER_MOST);
        assert_eq!(rx.try_recv().unwrap(), b"next", "left for the next step");
    }

    #[test]
    fn spawn_with_empty_argv_errors_instead_of_panicking() {
        let spec = Spec {
            argv: vec![],
            cwd: PathBuf::from("."),
            env: vec![],
            inherit_env: true,
            cols: 80,
            rows: 24,
            settle: Duration::ZERO,
        };
        match spawn(&spec) {
            Ok(_) => panic!("empty argv must be rejected"),
            Err(e) => assert!(e.to_string().contains("argv must not be empty")),
        }
    }
}
