//! A command run under a pty of the panel's, this terminal passed through to
//! it: how `claude attach` gets the screen, so `ctrl+\` lets go of it as it
//! does of a joined run. Keys are bytes, never parsed, as for `rl join`; the
//! command's screen is its own, and only the window title is ours.
//!
//! Letting go hangs up its pty, as closing a terminal window does: the
//! command ends, and what it was attached to goes on without it. Its screen
//! is never read: what it draws is passed through, as it drew it.
//!
//! `read` (`Watch::read`) pauses it instead: the command goes on, its output
//! read and dropped while the list's picker has the screen (`Paused`), and
//! once the screen is back (`resume`) it is asked to draw again — what it
//! had asked of the terminal is asked again (`AltScreen::again`), and its
//! pty is made a row shorter and then its size again. A resize is what
//! every full-screen program redraws on; the same size again would send no
//! signal at all (the kernel sends `SIGWINCH` only for a change), and a
//! `SIGWINCH` alone would leave one that keeps its size and diffs its
//! frames drawing nothing.

use super::{AbortOnDrop, AltScreen, Asked, RawMode, Watch, title};
use anyhow::{Context, Result};
use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use rl_session::backend::{self, Spawned, Spec};
use rl_session::exit::Exit;
use std::path::Path;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot};

/// How long a hung-up command has to end before it is killed.
const GRACE: Duration = Duration::from_secs(2);

/// How long output still on its way is waited for, once the command ended.
const LAST_WORDS: Duration = Duration::from_millis(200);

/// How long what was typed just before a `ctrl+\` has to be read.
const TYPED_FIRST: Duration = Duration::from_millis(20);

/// How the terminal came back.
#[derive(Debug)]
pub enum Back {
    /// `ctrl+\`: let go of; what it was attached to goes on.
    Detached,
    /// It ended by itself, and how.
    Ended(Exit),
    /// `read`: it goes on, paused, while the list's picker has the screen.
    Read(Box<Paused>),
}

/// How long a resumed command holds a row less before it is given its size
/// back: long enough to be read as a change of its own.
const NUDGE_HOLD: Duration = Duration::from_millis(200);

/// A command whose screen the list has taken (`read`): it goes on, and what
/// it writes is read and dropped until it is resumed (`resume`). Dropped
/// without that, it is hung up on, as a detach does.
pub struct Paused {
    sp: Option<Spawned>,
    /// Stops the reading, which gives the output back.
    stop: Option<oneshot::Sender<()>>,
    drain: Option<tokio::task::JoinHandle<mpsc::Receiver<Vec<u8>>>>,
    alt: AltScreen,
}

impl std::fmt::Debug for Paused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Paused")
            .field("pid", &self.sp.as_ref().map(|s| s.pid))
            .finish()
    }
}

impl Paused {
    /// `sp` paused: what it writes from now on is read and dropped.
    fn new(mut sp: Spawned, alt: AltScreen) -> Paused {
        let (_, none) = mpsc::channel(1);
        let mut output = std::mem::replace(&mut sp.output, none);
        let (stop, mut stopped) = oneshot::channel::<()>();
        let drain = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut stopped => return output,
                    b = output.recv() => if b.is_none() { return output },
                }
            }
        });
        Paused {
            sp: Some(sp),
            stop: Some(stop),
            drain: Some(drain),
            alt,
        }
    }

    /// The command again, its output no longer dropped, and what its stream
    /// had asked of the terminal.
    async fn take(mut self) -> (Spawned, AltScreen) {
        if let Some(s) = self.stop.take() {
            let _ = s.send(());
        }
        let mut sp = self.sp.take().expect("taken once");
        if let Some(d) = self.drain.take()
            && let Ok(output) = d.await
        {
            sp.output = output;
        }
        (sp, std::mem::take(&mut self.alt))
    }
}

impl Drop for Paused {
    fn drop(&mut self) {
        if let Some(d) = &self.drain {
            d.abort();
        }
        // Never resumed: hung up on, as letting go does. Not waited for.
        if let Some(sp) = &self.sp {
            let group = Pid::from_raw(sp.pid as i32);
            let _ = killpg(group, Signal::SIGHUP);
            let _ = killpg(group, Signal::SIGCONT);
        }
    }
}

/// Starts `argv` on a pty of `size` (columns, rows), in `cwd` (else here),
/// with the panel's environment and `env` over it.
pub fn start(argv: &[String], cwd: Option<&Path>, env: &[(String, String)], size: (u16, u16)) -> Result<Spawned> {
    backend::spawn(&Spec {
        argv: argv.to_vec(),
        cwd: match cwd {
            Some(dir) => dir.to_path_buf(),
            None => std::env::current_dir().context("this directory")?,
        },
        env: env.to_vec(),
        inherit_env: true,
        cols: size.0,
        rows: size.1,
        settle: Duration::ZERO,
    })
}

/// Runs `argv`, by `name` (`claude attach a1`), with this terminal passed
/// through, until it ends, is let go of, or `read` pauses it. A banner line
/// says how to let go, and the window title says it while it has the
/// screen; the terminal is handed back as it was found.
///
/// The terminal is raw before anything starts and until it is handed back,
/// so a ^C or ^\ typed meanwhile is a key, never a signal to the panel.
pub async fn hold(
    argv: &[String],
    cwd: Option<&Path>,
    env: &[(String, String)],
    name: &str,
    watch: Watch,
) -> Result<Back> {
    run(Run::Start(argv, cwd, env), name, watch).await
}

/// A command `read` paused, given this terminal again: asked to draw its
/// screen again (see the module's words), then passed through as `hold`
/// does.
pub async fn resume(paused: Paused, name: &str, watch: Watch) -> Result<Back> {
    run(Run::Again(paused), name, watch).await
}

enum Run<'a> {
    Start(&'a [String], Option<&'a Path>, &'a [(String, String)]),
    Again(Paused),
}

async fn run(what: Run<'_>, name: &str, watch: Watch) -> Result<Back> {
    use tokio::signal::unix::{SignalKind, signal};
    // Listened for before the size is read, so no resize falls between.
    let mut winch = signal(SignalKind::window_change())?;
    let mut stop = super::Stop::new()?;
    let _raw = RawMode::enable().context("entering raw mode")?;
    let mut out = tokio::io::stdout();
    let status = title(&format!("relay · {name} · {} lets go", watch.detach.caret()));
    let size = crossterm::terminal::size().unwrap_or((80, 24));
    let (spawned, mut alt, nudge) = match what {
        Run::Start(argv, cwd, env) => {
            let banner = format!("\x1b[2m[relay] {name} · {}\x1b[0m\r\n", watch.words());
            out.write_all(format!("{banner}{status}").as_bytes()).await?;
            out.flush().await?;
            let spawning = crate::trace::span("attach.spawn");
            let spawned = start(argv, cwd, env, size)?;
            drop(spawning);
            (spawned, AltScreen::default(), None)
        }
        Run::Again(paused) => {
            let (spawned, alt) = paused.take().await;
            // What it had asked of the terminal, asked again, under the
            // update the list began; then it draws again for the nudge.
            out.write_all(&alt.again()).await?;
            out.write_all(status.as_bytes()).await?;
            out.flush().await?;
            (spawned, alt, Some(size))
        }
    };

    let (keys_tx, keys) = mpsc::channel::<Vec<u8>>(64);
    let stop_keys = keys_tx.clone();
    // As in `attach()`: aborted on the way out, so it never races the
    // panel's own reader for stdin.
    let _keys = AbortOnDrop(tokio::spawn(async move {
        let mut stdin = tokio::io::stdin();
        let mut buf = [0u8; 4096];
        while let Ok(n @ 1..) = stdin.read(&mut buf).await {
            if keys_tx.send(buf[..n].to_vec()).await.is_err() {
                break;
            }
        }
    }));
    let (sizes_tx, sizes) = mpsc::channel::<(u16, u16)>(4);
    let _sizes = AbortOnDrop(tokio::spawn(async move {
        while winch.recv().await.is_some() {
            if let Ok(size) = crossterm::terminal::size()
                && sizes_tx.send(size).await.is_err()
            {
                break;
            }
        }
    }));

    // A kill or a closed terminal lets go as a detach does: the command is
    // hung up on, and the raw mode and screen below are given back. The list
    // that called hears the same signal and stops.
    let detach = watch.detach.typed();
    let _stop = AbortOnDrop(tokio::spawn({
        async move {
            stop.recv().await;
            let _ = stop_keys.send(detach).await;
        }
    }));
    let back = pass(spawned, keys, sizes, &mut out, &mut alt, watch, nudge).await;
    crate::trace::end("return.hangup");
    // However it went, the terminal is handed back: what it had on when it
    // was let go of was never turned off by it, keyboard protocols too.
    let _ = out.write_all(&alt.leave()).await;
    let _ = out.write_all(KEYBOARD_BACK).await;
    let _ = out.write_all(title("").as_bytes()).await;
    let _ = out.flush().await;
    back
}

/// Turns off what a command may have asked of the terminal's keyboard and
/// that `AltScreen::leave` does not: kitty's keyboard flags, xterm's
/// modifyOtherKeys, synchronized output. A terminal without them ignores it.
const KEYBOARD_BACK: &[u8] = b"\x1b[<99u\x1b[>4;0m\x1b[?2026l";

/// Once a command's output has been quiet this long, its first screen is
/// taken to be drawn, and the synchronized update the list began ends.
const SYNC_QUIET: Duration = Duration::from_millis(40);

/// The longest the list's synchronized update stands before the command's
/// output is shown whatever it is.
const SYNC_MOST: Duration = Duration::from_millis(500);

/// How the passing through went, before the hang-up.
enum Went {
    Ended(Exit),
    Detached,
    Read,
    /// Writing to the terminal failed, or it would not say how it ended.
    Failed(anyhow::Error),
}

/// The passing through: what `sp` writes goes to `out`, watched by `alt`;
/// `keys` go to it up to one `watch` listens for: `detach` lets go, `read`
/// pauses it; `sizes` resize its pty. A `nudge` (its size) makes it a row
/// shorter first and gives it its size back a moment later: it draws again.
/// However else it comes back, it has ended: let go of, or gone wrong here,
/// it is hung up on.
pub async fn pass(
    mut sp: Spawned,
    keys: mpsc::Receiver<Vec<u8>>,
    sizes: mpsc::Receiver<(u16, u16)>,
    out: &mut (impl AsyncWrite + Unpin),
    alt: &mut AltScreen,
    watch: Watch,
    nudge: Option<(u16, u16)>,
) -> Result<Back> {
    let went = through(&mut sp, keys, sizes, out, alt, watch, nudge).await;
    crate::trace::begin("return.native");
    crate::trace::begin("return.handback");
    crate::trace::begin("return.hangup");
    match went {
        Went::Ended(exit) => Ok(Back::Ended(exit)),
        Went::Read => Ok(Back::Read(Box::new(Paused::new(sp, alt.clone())))),
        Went::Detached => {
            hang_up(sp.pid, &mut sp.exit).await;
            Ok(Back::Detached)
        }
        Went::Failed(e) => {
            hang_up(sp.pid, &mut sp.exit).await;
            Err(e)
        }
    }
}

async fn through(
    sp: &mut Spawned,
    mut keys: mpsc::Receiver<Vec<u8>>,
    mut sizes: mpsc::Receiver<(u16, u16)>,
    out: &mut (impl AsyncWrite + Unpin),
    alt: &mut AltScreen,
    watch: Watch,
    nudge: Option<(u16, u16)>,
) -> Went {
    let mut keys_open = true;
    let mut sizes_open = true;
    // A row rather than a column, as tmux does, so what it printed is not
    // wrapped twice.
    let mut size = nudge;
    let mut restore = None;
    if let Some((cols, rows)) = nudge {
        let _ = (sp.resize)(cols, rows.saturating_sub(1).max(1));
        restore = Some(tokio::time::Instant::now() + NUDGE_HOLD);
    }
    // The list handed the screen over inside a synchronized update (see
    // `Synced`): it ends when the command ends a frame of its own (Claude
    // wraps each in one), else once its first output has settled, and in
    // any case by `SYNC_MOST`.
    let mut synced = super::Synced::begun();
    let begun = tokio::time::Instant::now();
    let mut settle = begun + SYNC_MOST;
    loop {
        tokio::select! {
            () = tokio::time::sleep_until(settle), if synced.on() => synced.end(out).await,
            chunk = sp.output.recv() => match chunk {
                Some(b) => {
                    let b = backend::gather(b, &mut sp.output);
                    alt.watch(&b);
                    if let Err(e) = write(out, &b).await {
                        return Went::Failed(e.into());
                    }
                    if synced.on() {
                        if super::ends_sync(&b) {
                            synced.ended();
                        } else {
                            settle = (tokio::time::Instant::now() + SYNC_QUIET).min(begun + SYNC_MOST);
                        }
                    }
                    crate::trace::end("attach.native");
                }
                // Its pty closed: it has ended, or is about to. One that
                // goes on without its terminal is not waited for.
                None => {
                    return match tokio::time::timeout(GRACE, &mut sp.exit).await {
                        Ok(Ok(exit)) => Went::Ended(exit),
                        Ok(Err(e)) => Went::Failed(anyhow::Error::new(e).context("how it ended")),
                        Err(_) => Went::Failed(anyhow::anyhow!("its terminal closed and it went on")),
                    };
                }
            },
            exit = &mut sp.exit => {
                // What it wrote last may still be on its way; only a moment
                // of it, whatever keeps writing.
                let until = tokio::time::Instant::now() + LAST_WORDS;
                while let Ok(Some(b)) = tokio::time::timeout_at(until, sp.output.recv()).await {
                    alt.watch(&b);
                    let _ = out.write_all(&b).await;
                }
                let _ = out.flush().await;
                return match exit {
                    Ok(exit) => Went::Ended(exit),
                    Err(e) => Went::Failed(anyhow::Error::new(e).context("how it ended")),
                };
            }
            k = keys.recv(), if keys_open => match k {
                None => keys_open = false,
                Some(b) => match watch.split(&b) {
                    (typed, Some(asked)) => {
                        if !typed.is_empty() {
                            let _ = sp.input.send(typed.to_vec()).await;
                            // A moment for it to read what came before.
                            tokio::time::sleep(TYPED_FIRST).await;
                        }
                        if restore.take().is_some()
                            && let Some((cols, rows)) = size
                        {
                            let _ = (sp.resize)(cols, rows);
                        }
                        return match asked {
                            Asked::Detach => Went::Detached,
                            Asked::Read => Went::Read,
                        };
                    }
                    (_, None) => {
                        let _ = sp.input.send(b).await;
                    }
                },
            },
            new = sizes.recv(), if sizes_open => match new {
                Some((cols, rows)) => {
                    size = Some((cols, rows));
                    let _ = (sp.resize)(cols, rows);
                }
                None => sizes_open = false,
            },
            _ = async { tokio::time::sleep_until(restore.unwrap()).await }, if restore.is_some() => {
                restore = None;
                if let Some((cols, rows)) = size {
                    let _ = (sp.resize)(cols, rows);
                }
            }
        }
    }
}

async fn write(out: &mut (impl AsyncWrite + Unpin), b: &[u8]) -> std::io::Result<()> {
    out.write_all(b).await?;
    out.flush().await
}

/// Hangs up on `pid`'s process group, as a closed terminal does, and waits
/// for it to end; one that will not in `GRACE` is killed. One that has
/// already ended is left be: its pid may be someone else's by now.
async fn hang_up(pid: u32, exit: &mut oneshot::Receiver<Exit>) {
    use tokio::sync::oneshot::error::TryRecvError;
    if !matches!(exit.try_recv(), Err(TryRecvError::Empty)) {
        return;
    }
    // The pty made it the leader of its own session and group. A stopped
    // group hears a hang-up only once it goes on, as the kernel's does.
    let group = Pid::from_raw(pid as i32);
    let _ = killpg(group, Signal::SIGHUP);
    let _ = killpg(group, Signal::SIGCONT);
    if tokio::time::timeout(GRACE, &mut *exit).await.is_err() {
        let _ = killpg(group, Signal::SIGKILL);
        let _ = exit.await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(script: &str) -> Spawned {
        start(&["/bin/sh".into(), "-c".into(), script.into()], None, &[], (80, 24)).unwrap()
    }

    /// Passes `sp` through with `sizes` given, then `keys` typed, each after a
    /// moment so what it runs is ready for them; what it wrote, and how it
    /// came back.
    async fn through(sp: Spawned, keys: &[&[u8]], sizes: &[(u16, u16)]) -> (String, Back) {
        let (ktx, krx) = mpsc::channel(8);
        let (stx, srx) = mpsc::channel(8);
        let keys: Vec<Vec<u8>> = keys.iter().map(|k| k.to_vec()).collect();
        let sizes = sizes.to_vec();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            for s in sizes {
                stx.send(s).await.unwrap();
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
            for k in keys {
                ktx.send(k).await.unwrap();
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            // Held open, as a terminal's would be.
            tokio::time::sleep(Duration::from_secs(30)).await;
            drop((ktx, stx));
        });
        let mut out = Vec::new();
        let back = tokio::time::timeout(
            Duration::from_secs(10),
            pass(sp, krx, srx, &mut out, &mut AltScreen::default(), WATCH, None),
        )
        .await
        .expect("came back")
        .unwrap();
        (String::from_utf8_lossy(&out).into_owned(), back)
    }

    /// What the list listens for: `ctrl+\\` and `ctrl+]`.
    const WATCH: Watch = Watch {
        detach: crate::keys::CtrlKey::DETACH,
        read: Some(crate::keys::CtrlKey::READ),
    };

    fn gone(pid: u32) -> bool {
        nix::sys::signal::kill(Pid::from_raw(pid as i32), None).is_err()
    }

    #[tokio::test]
    async fn one_that_ends_by_itself_says_how() {
        let (out, back) = through(sh("printf hello; exit 3"), &[], &[]).await;
        assert!(out.contains("hello"), "{out}");
        match back {
            Back::Ended(e) => assert_eq!(e.code, 3),
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn keys_reach_it_and_ctrl_backslash_lets_go_of_it() {
        let sp = sh("read line; echo \"got $line\"; sleep 30");
        let pid = sp.pid;
        let (out, back) = through(sp, &[b"hi\r", b"\x1c"], &[]).await;
        assert!(matches!(back, Back::Detached));
        assert!(out.contains("got hi"), "{out}");
        assert!(gone(pid), "hung up, it ended");
    }

    #[tokio::test]
    async fn ctrl_backslash_as_the_kitty_keyboard_sends_it_lets_go_too() {
        // What Ghostty sends once the attached program asks for the kitty
        // keyboard: the bytes before it still reach the session.
        let sp = sh("read line; echo \"got $line\"; sleep 30");
        let (out, back) = through(sp, &[b"hi\r", b"\x1b[92;5u"], &[]).await;
        assert!(matches!(back, Back::Detached));
        assert!(out.contains("got hi"), "{out}");
    }

    #[tokio::test]
    async fn the_lists_synchronized_update_ends_once_its_first_screen_is_out() {
        // A command that draws no synchronized frame of its own: the update
        // ends after its output, once it has settled.
        let (out, _) = through(sh("printf 'hello'; read line"), &[b"\x1c"], &[]).await;
        let (hello, off) = (out.find("hello").unwrap(), out.find("\x1b[?2026l"));
        assert!(off.is_some_and(|o| o > hello), "{out:?}");
        // One that ends a frame of its own (as Claude does) ends it: nothing
        // more is sent for it.
        let (out, _) = through(sh("printf '\\033[?2026hframe\\033[?2026l'; read line"), &[b"\x1c"], &[]).await;
        assert_eq!(out.matches("\x1b[?2026l").count(), 1, "{out:?}");
        assert!(crate::attach::ends_sync(b"ab\x1b[?2026lcd") && !crate::attach::ends_sync(b"\x1b[?2026h"));
    }

    #[tokio::test]
    async fn one_that_will_not_hang_up_is_killed() {
        let sp = sh("trap '' HUP; sleep 30");
        let pid = sp.pid;
        let (_, back) = through(sp, &[b"\x1c"], &[]).await;
        assert!(matches!(back, Back::Detached));
        assert!(gone(pid));
    }

    #[tokio::test]
    async fn a_new_size_reaches_its_pty() {
        let (out, back) = through(sh("read line; stty size"), &[b"\r"], &[(100, 40)]).await;
        assert!(out.contains("40 100"), "{out}");
        assert!(matches!(back, Back::Ended(Exit { code: 0, .. })), "{back:?}");
    }

    /// Passes `sp` through again (`watch` the list's, `nudge` as given),
    /// `keys` typed after a moment; what it wrote, and how it came back.
    async fn again(sp: Spawned, alt: AltScreen, keys: &[&[u8]], nudge: Option<(u16, u16)>) -> (String, Back) {
        let (ktx, krx) = mpsc::channel(8);
        let (_stx, srx) = mpsc::channel(8);
        let keys: Vec<Vec<u8>> = keys.iter().map(|k| k.to_vec()).collect();
        let typing = tokio::spawn(async move {
            for k in keys {
                tokio::time::sleep(Duration::from_millis(500)).await;
                ktx.send(k).await.unwrap();
            }
            tokio::time::sleep(Duration::from_secs(30)).await;
        });
        let mut out = Vec::new();
        let mut alt = alt;
        let back = tokio::time::timeout(
            Duration::from_secs(10),
            pass(sp, krx, srx, &mut out, &mut alt, WATCH, nudge),
        )
        .await
        .expect("came back")
        .unwrap();
        typing.abort();
        (String::from_utf8_lossy(&out).into_owned(), back)
    }

    /// `read` pauses it: the key never reaches it, and it goes on while
    /// paused, what it writes then dropped; taken again, it is passed
    /// through as before.
    #[tokio::test]
    async fn read_pauses_it_the_key_never_reaches_it_and_it_goes_on() {
        let sp = sh("read a; echo \"got [$a]\"; sleep 0.8; echo while-paused; read b; echo \"then [$b]\"; sleep 30");
        let pid = sp.pid;
        let (out, back) = through(sp, &[b"one\r", b"x\x1d"], &[]).await;
        assert!(out.contains("got [one]") && !out.contains("while-paused"), "{out}");
        let Back::Read(paused) = back else { panic!("{back:?}") };
        tokio::time::sleep(Duration::from_millis(1000)).await;
        assert!(!gone(pid), "it goes on");
        let (sp, alt) = paused.take().await;
        let (out, back) = again(sp, alt, &[b"y\r", b"\x1c"], None).await;
        assert!(matches!(back, Back::Detached), "{back:?}");
        assert!(!out.contains("while-paused"), "dropped while paused: {out}");
        assert!(
            out.contains("then [xy]"),
            "what came before the key, and not the key: {out}"
        );
        assert!(gone(pid), "let go of, hung up");
    }

    /// Taken again with a nudge, it is made a row shorter and given its
    /// size back: it draws again for each.
    #[tokio::test]
    async fn taken_again_it_is_nudged_and_draws_again() {
        let sp = sh("trap 'echo \"redraw $(stty size)\"' WINCH; while :; do sleep 0.05; done");
        let (out, back) = through(sp, &[b"\x1d"], &[]).await;
        assert!(!out.contains("redraw"), "{out}");
        let Back::Read(paused) = back else { panic!("{back:?}") };
        let (sp, alt) = paused.take().await;
        let (out, back) = again(sp, alt, &[b"\x1c"], Some((80, 24))).await;
        assert!(matches!(back, Back::Detached), "{back:?}");
        let (shorter, back_again) = (out.find("redraw 23 80"), out.find("redraw 24 80"));
        assert!(shorter.is_some() && back_again > shorter, "{out}");
    }

    #[tokio::test]
    async fn a_paused_one_dropped_is_hung_up_on() {
        let sp = sh("read line; sleep 30");
        let pid = sp.pid;
        let (_, back) = through(sp, &[b"\x1d"], &[]).await;
        let Back::Read(paused) = back else { panic!("{back:?}") };
        drop(paused);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(gone(pid));
    }

    #[test]
    fn one_not_there_will_not_start() {
        assert!(start(&["/nowhere/claude".into(), "attach".into()], None, &[], (80, 24)).is_err());
    }

    #[tokio::test]
    async fn the_env_given_is_the_commands_own() {
        let env = [("VISUAL".to_string(), "'/x/rl' edit".to_string())];
        let mut sp = start(
            &["/bin/sh".into(), "-c".into(), "printf '<%s>' \"$VISUAL\"".into()],
            None,
            &env,
            (80, 24),
        )
        .unwrap();
        let mut got = Vec::new();
        while let Ok(Some(b)) = tokio::time::timeout(Duration::from_secs(5), sp.output.recv()).await {
            got.extend(b);
        }
        assert!(String::from_utf8_lossy(&got).contains("<'/x/rl' edit>"), "{got:?}");
    }
}
