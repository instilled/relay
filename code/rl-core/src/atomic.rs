//! One way to write a file so a reader never sees half of it: write
//! `.<file name>.<pid>.<n>.tmp` beside it (unique per write, so writers of the
//! same path never share a tmp), fsync, rename over the target. And one way
//! to change a file several processes may change at once: under `locked`.

use serde::Serialize;
use serde::de::DeserializeOwned;
use std::fs::{File, TryLockError};
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_as(path, bytes, false)
}

/// `write`, the file 0600 whatever mode it had: for what holds a reply.
pub fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_as(path, bytes, true)
}

fn write_as(path: &Path, bytes: &[u8], private: bool) -> io::Result<()> {
    let tmp = path.with_file_name(format!(
        ".{}.{}.{}.tmp",
        path.file_name().unwrap_or_default().to_string_lossy(),
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| {
        // 0600, the user's alone (`~/.relay` keeps notes quoting private
        // replies); a file that is there keeps the mode it has.
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        if !private && let Ok(was) = std::fs::metadata(path) {
            f.set_permissions(std::fs::Permissions::from_mode(was.permissions().mode() & 0o7777))?;
        }
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// How long `locked` waits for the lock: whoever holds it reads and writes a
/// small file, so one that takes longer is stuck, and the list must not
/// freeze with it.
pub const LOCK_WAIT: Duration = Duration::from_secs(2);

/// Runs `f` holding an exclusive lock (`flock`) on `<path>.lock`, beside
/// `path`: so a load-change-save of `path` by several processes at once
/// loses none of their changes (the atomic write alone keeps a file whole,
/// not every writer's change). The lock file stays; the lock goes with `f`.
/// Not had within `LOCK_WAIT`, it is an error (`TimedOut`) and `f` does not
/// run.
pub fn locked<T>(path: &Path, f: impl FnOnce() -> T) -> io::Result<T> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".lock");
    let lock_path = path.with_file_name(name);
    if let Some(dir) = lock_path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    use std::os::unix::fs::OpenOptionsExt;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(&lock_path)?;
    let _lock = match lock.try_lock() {
        Ok(()) => lock,
        Err(TryLockError::WouldBlock) => lock_within(lock, LOCK_WAIT)?,
        Err(TryLockError::Error(e)) => return Err(e),
    };
    Ok(f())
}

/// `lock`, locked within `wait`. Waited for on a thread of its own, in the
/// kernel's queue (a poll could miss its turn for ever); one that gets it too
/// late lets it go again.
fn lock_within(lock: File, wait: Duration) -> io::Result<File> {
    let (tx, rx) = std::sync::mpsc::sync_channel(0);
    std::thread::spawn(move || {
        let _ = tx.send(lock.lock().map(|()| lock));
    });
    rx.recv_timeout(wait).unwrap_or_else(|_| {
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            format!("another process has held its lock for over {}s", wait.as_secs()),
        ))
    })
}

/// Pretty JSON with a trailing newline.
pub fn write_json<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let mut bytes = serde_json::to_vec_pretty(value)?;
    bytes.push(b'\n');
    write(path, &bytes)
}

/// The JSON in `path`; `Ok(None)` when there is no such file. One that does
/// not read as a `T` is an `InvalidData` error.
pub fn read_json<T: DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_write_replaces_the_content_and_leaves_no_tmp() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("a.json");
        write(&p, b"one").unwrap();
        write(&p, b"two").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"two");
        let left: Vec<_> = std::fs::read_dir(tmp.path()).unwrap().flatten().collect();
        assert_eq!(left.len(), 1, "no tmp left: {left:?}");
    }

    #[test]
    fn concurrent_writers_of_one_path_never_show_a_reader_half_a_file() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("a.json");
        write_json(&p, &serde_json::json!({"w": 0, "pad": "x".repeat(4096)})).unwrap();
        let done = AtomicBool::new(false);
        std::thread::scope(|s| {
            let reader = s.spawn(|| {
                let mut reads = 0;
                while !done.load(Ordering::Relaxed) {
                    let bytes = std::fs::read(&p).unwrap();
                    serde_json::from_slice::<serde_json::Value>(&bytes).expect("a whole file");
                    reads += 1;
                }
                reads
            });
            let writers: Vec<_> = (0..8)
                .map(|w| {
                    let p = &p;
                    s.spawn(move || {
                        for i in 0..100 {
                            write_json(p, &serde_json::json!({"w": w, "i": i, "pad": "y".repeat(4096)})).unwrap();
                        }
                    })
                })
                .collect();
            let wrote: Vec<_> = writers.into_iter().map(|w| w.join()).collect();
            done.store(true, Ordering::Relaxed);
            let reads = reader.join();
            assert!(wrote.iter().all(Result::is_ok), "a writer failed");
            assert!(reads.unwrap() > 0);
        });
        let left: Vec<_> = std::fs::read_dir(tmp.path()).unwrap().flatten().collect();
        assert_eq!(left.len(), 1, "no tmp left: {left:?}");
    }

    #[test]
    fn a_new_file_is_private_and_a_rewrite_keeps_its_mode() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let p = tmp.path().join("new");
        write(&p, b"x").unwrap();
        assert_eq!(mode(&p), 0o600);
        let x = tmp.path().join("script");
        write(&x, b"one").unwrap();
        std::fs::set_permissions(&x, std::fs::Permissions::from_mode(0o755)).unwrap();
        write(&x, b"two").unwrap();
        assert_eq!(mode(&x), 0o755);
        write_private(&x, b"three").unwrap();
        assert_eq!(mode(&x), 0o600, "a private write makes it 0600");
        assert_eq!(std::fs::read(&x).unwrap(), b"three");
    }

    #[test]
    fn changes_made_under_the_lock_at_once_are_all_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("n.json");
        write_json(&p, &0u64).unwrap();
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    for _ in 0..25 {
                        locked(&p, || {
                            let n: u64 = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
                            write_json(&p, &(n + 1)).unwrap();
                        })
                        .unwrap();
                    }
                });
            }
        });
        let n: u64 = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        assert_eq!(n, 200);
        assert!(tmp.path().join("n.json.lock").is_file());
    }

    #[test]
    fn a_stuck_lock_holder_is_waited_for_no_longer_than_the_bound() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("n.json");
        locked(&p, || ()).unwrap();
        let stuck = File::options()
            .write(true)
            .open(tmp.path().join("n.json.lock"))
            .unwrap();
        stuck.lock().unwrap();
        let at = std::time::Instant::now();
        let e = locked(&p, || panic!("it does not have the lock")).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::TimedOut, "{e}");
        assert!(at.elapsed() < LOCK_WAIT * 3, "{:?}", at.elapsed());
        // The one that waited too long keeps nobody else out.
        drop(stuck);
        locked(&p, || ()).unwrap();
    }

    #[test]
    fn json_read_back_is_none_when_missing_and_an_error_when_bad() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("a.json");
        assert_eq!(read_json::<u32>(&p).unwrap(), None);
        write_json(&p, &7u32).unwrap();
        assert_eq!(read_json::<u32>(&p).unwrap(), Some(7));
        write(&p, b"{").unwrap();
        assert_eq!(read_json::<u32>(&p).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn json_is_pretty_with_a_trailing_newline() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("a.json");
        write_json(&p, &serde_json::json!({"k": 1})).unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "{\n  \"k\": 1\n}\n");
    }
}
