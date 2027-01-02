//! What is typed into this terminal while it is a session's.
//!
//! Not `tokio::io::stdin`: its read blocks a thread nothing can wake, so it
//! outlived the attach. `rl attach` then hung until enter was pressed, and
//! the list lost the first key typed after a detach to it.

use nix::errno::Errno;
use nix::sys::select::{FdSet, select};
use std::io::{self, PipeWriter, Read};
use std::os::fd::{AsFd, BorrowedFd};
use tokio::sync::mpsc;

/// Reads until dropped. Once dropped nothing of it is left reading: a byte
/// typed from then on is the next reader's.
pub(super) struct Keyboard {
    /// Closed to wake the thread.
    stop: Option<PipeWriter>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Keyboard {
    /// Reads standard input to `to`, until it ends. Let go of the receiver
    /// before this: a full one holds the reader up.
    pub(super) fn stdin(to: mpsc::Sender<Vec<u8>>) -> io::Result<Self> {
        Self::read(std::fs::File::from(io::stdin().as_fd().try_clone_to_owned()?), to)
    }

    fn read(mut from: std::fs::File, to: mpsc::Sender<Vec<u8>>) -> io::Result<Self> {
        let (stopped, stop) = io::pipe()?;
        let thread = std::thread::Builder::new().name("keyboard".into()).spawn(move || {
            let mut buf = [0u8; 4096];
            while typed(from.as_fd(), stopped.as_fd()) {
                match from.read(&mut buf) {
                    Ok(n @ 1..) if to.blocking_send(buf[..n].to_vec()).is_ok() => {}
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    _ => break,
                }
            }
        })?;
        Ok(Self {
            stop: Some(stop),
            thread: Some(thread),
        })
    }
}

impl Drop for Keyboard {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Waits until `from` has something to read or has ended; false once
/// `stopped` is closed. `select`, as macOS's `poll` refuses `/dev/tty`.
fn typed(from: BorrowedFd, stopped: BorrowedFd) -> bool {
    loop {
        let mut fds = FdSet::new();
        fds.insert(from);
        fds.insert(stopped);
        match select(None, &mut fds, None, None, None) {
            Ok(_) => return !fds.contains(stopped),
            Err(Errno::EINTR) => {}
            Err(_) => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn pipe() -> (std::fs::File, PipeWriter) {
        let (r, w) = io::pipe().unwrap();
        (std::fs::File::from(std::os::fd::OwnedFd::from(r)), w)
    }

    #[tokio::test]
    async fn what_is_typed_comes_in_order_and_the_end_of_input_ends_it() {
        let (from, mut w) = pipe();
        let (tx, mut keys) = mpsc::channel(8);
        let _keyboard = Keyboard::read(from, tx).unwrap();
        w.write_all(b"ab").unwrap();
        assert_eq!(keys.recv().await.unwrap(), b"ab");
        w.write_all(b"c").unwrap();
        assert_eq!(keys.recv().await.unwrap(), b"c");
        drop(w);
        assert_eq!(keys.recv().await, None);
    }

    #[test]
    fn dropped_it_leaves_what_comes_after_to_the_next_reader() {
        let (from, mut w) = pipe();
        let mut next = from.try_clone().unwrap();
        let (tx, keys) = mpsc::channel(8);
        let keyboard = Keyboard::read(from, tx).unwrap();
        drop(keys);
        drop(keyboard);
        w.write_all(b"x").unwrap();
        let mut buf = [0u8; 8];
        assert_eq!(next.read(&mut buf).unwrap(), 1);
        assert_eq!(buf[0], b'x');
    }
}
