//! `rl attach`: this terminal becomes a session's terminal.
//!
//! [`held`] attaches straight to a Relay holder's socket; [`native`] runs a
//! harness's own attach command on a local pty. Keys are bytes, never parsed:
//! what you type is what the session gets — but for two keys (`Watch`,
//! `config.json`'s `keys`): `detach` (`ctrl-\`) lets go of both, and the
//! session never notices; `read` (`ctrl+]`, from the list) hands the screen
//! to the list's file picker over the session, which goes on meanwhile.
//! Nothing of ours is drawn over the session's screen: what we have to say
//! goes in the window title, which it cannot paint over.

pub mod held;
pub mod native;

use crate::keys::CtrlKey;
use anyhow::Result;

/// The keys an attach listens for in what is typed; everything else goes to
/// the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Watch {
    /// Lets go of the session.
    pub detach: CtrlKey,
    /// Hands the screen to the list's picker over the session; none where
    /// there is no list to hand it to (`rl attach`): the key is the
    /// session's then.
    pub read: Option<CtrlKey>,
}

impl Default for Watch {
    fn default() -> Self {
        Watch {
            detach: CtrlKey::DETACH,
            read: None,
        }
    }
}

/// What a key typed while attached asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    Detach,
    Read,
}

impl Watch {
    /// Splits typed bytes at the first key it listens for: what came before
    /// it (to send), and what it asks. What comes after it is dropped.
    pub fn split<'a>(&self, bytes: &'a [u8]) -> (&'a [u8], Option<Asked>) {
        let keys: Vec<CtrlKey> = std::iter::once(self.detach).chain(self.read).collect();
        match crate::keys::find(bytes, &keys) {
            Some((at, 0)) => (&bytes[..at], Some(Asked::Detach)),
            Some((at, _)) => (&bytes[..at], Some(Asked::Read)),
            None => (bytes, None),
        }
    }

    /// What the banner says of the keys: `ctrl+\ to detach · ctrl+] to read`.
    pub fn words(&self) -> String {
        match self.read {
            Some(r) => format!("{} to detach · {} to read", self.detach.label(), r.label()),
            None => format!("{} to detach", self.detach.label()),
        }
    }
}

/// Synchronized output off: the terminal shows what it was holding back.
const SYNC_OFF: &[u8] = b"\x1b[?2026l";

/// The synchronized update the list began as it handed the screen over
/// (`tui::hand_screen`), so the terminal shows the list until the session's
/// own screen is there, not the shell's screen from before `rl`. Ended once
/// it is; on the way out, whatever happened, it is ended all the same —
/// a terminal never left holding its frame. Without the list before it (`rl
/// attach`) it ends an update nobody began, which a terminal ignores.
pub(crate) struct Synced {
    on: bool,
}

impl Synced {
    pub(crate) fn begun() -> Self {
        Self { on: true }
    }

    pub(crate) fn on(&self) -> bool {
        self.on
    }

    /// The command ended it with a frame of its own.
    pub(crate) fn ended(&mut self) {
        self.on = false;
    }

    /// Ends it: the terminal shows what came since.
    pub(crate) async fn end<W: tokio::io::AsyncWrite + Unpin>(&mut self, out: &mut W) {
        use tokio::io::AsyncWriteExt;
        if self.on {
            self.on = false;
            let _ = out.write_all(SYNC_OFF).await;
            let _ = out.flush().await;
        }
    }
}

impl Drop for Synced {
    fn drop(&mut self) {
        if self.on {
            use std::io::Write;
            let mut out = std::io::stdout();
            let _ = out.write_all(SYNC_OFF);
            let _ = out.flush();
        }
    }
}

/// Whether output ends a synchronized update: a frame a command wrapped in
/// one has been drawn, and the terminal shows it.
pub(crate) fn ends_sync(bytes: &[u8]) -> bool {
    bytes.windows(SYNC_OFF.len()).any(|w| w == SYNC_OFF)
}

/// How an attach came to an end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    /// `ctrl-\`: the session keeps going.
    Detached,
    /// `read`: the session keeps going, and the list's picker has the
    /// screen; the list attaches again once it is done.
    Read,
    /// Input ran out on a piped attach.
    Left,
    /// The session ended: its code, and how in words.
    Exit { code: i32, how: String },
    /// The connection went without an exit and none was recorded.
    Closed,
}

impl Ended {
    /// The process exit code. Leaving on purpose is 0; a session that ended is
    /// its own code; a connection that went without one is 1, never 0, which
    /// would read as having seen a session finish cleanly.
    pub fn code(&self) -> i32 {
        match self {
            Ended::Exit { code, .. } => *code,
            Ended::Closed => 1,
            Ended::Detached | Ended::Read | Ended::Left => 0,
        }
    }
}

/// What the stream has asked of the terminal, so it can be handed back
/// as found and asked again: whether it left it on the alternate screen
/// (the last switch it carried, of `?1049`, `?1047` and `?47`), the other
/// private modes it set (mouse, bracketed paste, the cursor), the kitty
/// keyboard flags it pushed and xterm's modifyOtherKeys. A screen drawn for
/// an app that is on the other screen switches the viewer there too, and
/// leaving has to switch back; leaving with `?1049l` regardless would
/// restore a cursor never saved on a terminal that was never there. A
/// sequence cut across two chunks is carried over.
#[derive(Debug, Default, Clone)]
pub struct AltScreen {
    on: bool,
    /// The private modes set or reset, by number, and how they were left.
    modes: std::collections::BTreeMap<u32, bool>,
    /// The kitty keyboard flags pushed, the top last.
    kitty: Vec<u32>,
    /// xterm's modifyOtherKeys level, where it was set.
    other_keys: Option<u32>,
    /// An escape begun and not yet ended: the bytes after its ESC.
    seq: Option<Vec<u8>>,
}

impl AltScreen {
    /// Longer than any sequence watched; one that runs past it is not one.
    const LONGEST: usize = 32;

    pub fn watch(&mut self, b: &[u8]) {
        for &c in b {
            if c == 0x1b {
                self.seq = Some(Vec::new());
                continue;
            }
            let Some(seq) = self.seq.as_mut() else { continue };
            seq.push(c);
            match (seq.len(), c) {
                (1, b'[') => continue,
                (1, _) => {}
                (_, 0x40..=0x7e) => {
                    let done = std::mem::take(seq);
                    self.csi(&done[1..done.len() - 1], c);
                }
                (n, _) if n <= Self::LONGEST => continue,
                _ => {}
            }
            self.seq = None;
        }
    }

    /// A CSI's parameters and final byte, heard.
    fn csi(&mut self, params: &[u8], fin: u8) {
        let Ok(p) = std::str::from_utf8(params) else { return };
        let nums = |s: &str| -> Vec<u32> { s.split(';').filter_map(|n| n.parse().ok()).collect() };
        match (p.chars().next(), fin) {
            (Some('?'), b'h' | b'l') => {
                let set = fin == b'h';
                for m in nums(&p[1..]) {
                    if matches!(m, 1049 | 1047 | 47) {
                        self.on = set;
                    } else {
                        self.modes.insert(m, set);
                    }
                }
            }
            (Some('>'), b'u') => self.kitty.push(nums(&p[1..]).first().copied().unwrap_or(0)),
            (Some('<'), b'u') => {
                let n = nums(&p[1..]).first().copied().unwrap_or(1) as usize;
                self.kitty.truncate(self.kitty.len().saturating_sub(n));
            }
            (Some('='), b'u') => {
                if let (Some(top), Some(&f)) = (self.kitty.last_mut(), nums(&p[1..]).first()) {
                    *top = f;
                }
            }
            (Some('>'), b'm') => {
                if let [4, level, ..] = nums(&p[1..])[..] {
                    self.other_keys = Some(level);
                } else if nums(&p[1..]) == [4] {
                    self.other_keys = Some(0);
                }
            }
            _ => {}
        }
    }

    /// What hands the terminal back as we found it: input modes the session's
    /// screen may have turned on (mouse reporting, bracketed paste, the
    /// application cursor and keypad, a hidden cursor, colours) all off, and
    /// the main screen again if the stream left it on the other.
    pub fn leave(&self) -> Vec<u8> {
        let mut out = if self.on { b"\x1b[?1049l".to_vec() } else { Vec::new() };
        out.extend_from_slice(b"\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l\x1b[?2004l\x1b[?1l\x1b>\x1b[?25h\x1b[m");
        out
    }

    /// What asks the terminal again for what the stream had asked of it,
    /// once another has had the screen meanwhile (the list's picker over a
    /// session): the other screen (cleared, for the session to draw again),
    /// its modes as it left them, its keyboard flags.
    pub fn again(&self) -> Vec<u8> {
        let mut out = Vec::new();
        if self.on {
            out.extend_from_slice(b"\x1b[?1049h\x1b[2J\x1b[H");
        }
        for (m, set) in &self.modes {
            // Synchronized output is the stream's to begin and end.
            if *m != 2026 {
                out.extend_from_slice(format!("\x1b[?{m}{}", if *set { 'h' } else { 'l' }).as_bytes());
            }
        }
        for f in &self.kitty {
            out.extend_from_slice(format!("\x1b[>{f}u").as_bytes());
        }
        if let Some(l) = self.other_keys {
            out.extend_from_slice(format!("\x1b[>4;{l}m").as_bytes());
        }
        out
    }
}

/// The terminal's window title: status without touching the screen. Empty
/// hands the title back to the terminal.
pub(crate) fn title(s: &str) -> String {
    format!("\x1b]0;{s}\x07")
}

/// A line of our own, distinguishable from the session's output. Starts on a
/// fresh line whatever state the cursor was in.
pub(crate) fn dim(s: &str) -> String {
    format!("\r\n\x1b[2m{s}\x1b[0m\r\n")
}

/// Aborts a spawned task when dropped, so it never outlives its owner. The
/// stdin-forwarding task is parked in a blocking read that `abort()` can't
/// preempt mid-syscall, so this is best-effort: it stops the task from being
/// polled (and thus from ever sending again) as soon as the attach returns,
/// closing the window where a stale reader could steal a byte meant for the
/// next `EventStream` — but on some platforms the underlying blocking thread
/// may still be parked in the OS read a moment longer.
pub(crate) struct AbortOnDrop<T>(pub(crate) tokio::task::JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// The signals that mean "stop": a kill (SIGTERM), a closed terminal (SIGHUP)
/// and a SIGINT from outside (in raw mode ctrl+c is a key, never this).
/// Listening starts at `new`, and a signal that came since is kept for `recv`.
pub struct Stop {
    term: tokio::signal::unix::Signal,
    hup: tokio::signal::unix::Signal,
    int: tokio::signal::unix::Signal,
}

impl Stop {
    pub fn new() -> std::io::Result<Self> {
        use tokio::signal::unix::{SignalKind, signal};
        Ok(Self {
            term: signal(SignalKind::terminate())?,
            hup: signal(SignalKind::hangup())?,
            int: signal(SignalKind::interrupt())?,
        })
    }

    /// Resolves when one of them comes; cancel-safe.
    pub async fn recv(&mut self) {
        tokio::select! {
            _ = self.term.recv() => {}
            _ = self.hup.recv() => {}
            _ = self.int.recv() => {}
        }
    }

    /// Whether one has come since the last `recv`, without waiting.
    pub fn came(&mut self) -> bool {
        use futures::FutureExt;
        self.recv().now_or_never().is_some()
    }
}

pub(crate) struct RawMode;

impl RawMode {
    pub(crate) fn enable() -> Result<Self> {
        crossterm::terminal::enable_raw_mode()?;
        Ok(Self)
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        let _ = crossterm::terminal::disable_raw_mode();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Leaving always turns the input modes off, and leaves the alternate
    /// screen only when the stream's last switch put the viewer there.
    #[test]
    fn leaving_hands_back_the_screen_the_stream_left_us_on() {
        const MODES: &[u8] = b"\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l\x1b[?2004l\x1b[?1l\x1b>\x1b[?25h\x1b[m";
        let mut a = AltScreen::default();
        assert_eq!(a.leave(), MODES, "never there: no ?1049l");
        a.watch(b"text\x1b[1;31mred\x1b[?1049h\x1b[Hfull");
        assert_eq!(a.leave(), [b"\x1b[?1049l".as_slice(), MODES].concat());
        a.watch(b"\x1b[?1049l");
        assert_eq!(a.leave(), MODES);
        // A switch cut across chunks, anywhere in it, is still seen.
        for cut in 1..b"\x1b[?1049h".len() {
            let mut a = AltScreen::default();
            let (x, y) = b"\x1b[?1049h".split_at(cut);
            a.watch(x);
            a.watch(y);
            assert!(a.on, "cut at {cut}");
        }
        // The older switches, and one among other modes.
        let mut a = AltScreen::default();
        a.watch(b"\x1b[?47h");
        assert!(a.on);
        a.watch(b"\x1b[?1047l");
        assert!(!a.on);
        a.watch(b"\x1b[?25;1049h");
        assert!(a.on);
        // Not a switch: another private mode, a plain CSI with the digits.
        let mut a = AltScreen::default();
        a.watch(b"\x1b[?2004h\x1b[1049h\x1b[?10490h");
        assert!(!a.on);
    }

    /// Leaving on purpose is the only thing that may exit 0.
    #[test]
    fn only_leaving_on_purpose_is_a_clean_exit() {
        assert_eq!(Ended::Detached.code(), 0);
        assert_eq!(Ended::Left.code(), 0);
        assert_eq!(
            Ended::Exit {
                code: 3,
                how: "exit 3".into()
            }
            .code(),
            3
        );
        assert_eq!(Ended::Closed.code(), 1);
    }

    #[test]
    fn bytes_before_a_key_watched_are_sent_and_it_says_which() {
        let w = Watch::default();
        assert_eq!(w.split(b"abc"), (b"abc".as_slice(), None));
        assert_eq!(w.split(b"ab\x1ccd"), (b"ab".as_slice(), Some(Asked::Detach)));
        assert_eq!(w.split(b"\x1c"), (b"".as_slice(), Some(Asked::Detach)));
        assert_eq!(w.split(b""), (b"".as_slice(), None));
        assert_eq!(w.split(b"ab\x1b[92;5u"), (b"ab".as_slice(), Some(Asked::Detach)));
        assert_eq!(w.split(b"a\x1d"), (b"a\x1d".as_slice(), None), "no read: the session's");
        let r = Watch {
            read: Some(CtrlKey::READ),
            ..w
        };
        assert_eq!(r.split(b"a\x1db\x1c"), (b"a".as_slice(), Some(Asked::Read)));
        assert_eq!(r.split(b"\x1b[93;5u"), (b"".as_slice(), Some(Asked::Read)));
        assert_eq!(r.split(b"\x1b[27;5;93~"), (b"".as_slice(), Some(Asked::Read)));
        assert_eq!(
            r.split(b"x\x1c\x1d"),
            (b"x".as_slice(), Some(Asked::Detach)),
            "the first"
        );
        assert_eq!(r.words(), "ctrl+\\ to detach · ctrl+] to read");
        assert_eq!(w.words(), "ctrl+\\ to detach");
    }

    #[test]
    fn what_the_stream_asked_of_the_terminal_is_asked_again() {
        let mut a = AltScreen::default();
        assert!(a.again().is_empty(), "nothing asked");
        a.watch(b"\x1b[?1049h\x1b[?2004h\x1b[?1000;1006h\x1b[>1u\x1b[>4;2m");
        a.watch(b"\x1b[?2026h\x1b[?25");
        a.watch(b"l");
        let again = String::from_utf8(a.again()).unwrap();
        assert!(again.starts_with("\x1b[?1049h"), "{again:?}");
        for want in [
            "\x1b[?2004h",
            "\x1b[?1000h",
            "\x1b[?1006h",
            "\x1b[?25l",
            "\x1b[>1u",
            "\x1b[>4;2m",
        ] {
            assert!(again.contains(want), "{want:?} in {again:?}");
        }
        assert!(!again.contains("2026"), "{again:?}");
        a.watch(b"\x1b[<u\x1b[?2004l\x1b[?1049l");
        let again = String::from_utf8(a.again()).unwrap();
        assert!(
            !again.contains("1049") && !again.contains(">1u") && again.contains("\x1b[?2004l"),
            "{again:?}"
        );
    }
}
