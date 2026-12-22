//! One process at a time: the indexer's pass, and a restart run.
//!
//! `flock` on an open descriptor, which the KERNEL releases when the holder dies,
//! so there is no stale lock and no staleness threshold to tune.

use std::fs::{File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::os::unix::io::AsRawFd;
use std::path::Path;

/// The one thing here that is not std. `flock` is in libc, which is already
/// linked; declaring the symbols needed is smaller and more honest than
/// taking a dependency to reach them, and this is the whole of the FFI surface.
mod ffi {
    extern "C" {
        pub fn flock(fd: i32, operation: i32) -> i32;
    }
    pub const LOCK_EX: i32 = 2;
    pub const LOCK_NB: i32 = 4;
    pub const LOCK_UN: i32 = 8;
}

/// An exclusive lock, released when this value drops OR when the process dies,
/// whichever comes first.
pub struct Lock {
    file: File,
}

fn open(path: &Path) -> Option<File> {
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(path)
        .ok()
}

fn flock(file: &File, operation: i32) -> bool {
    unsafe { ffi::flock(file.as_raw_fd(), operation) == 0 }
}

impl Lock {
    /// Take it, or report that somebody else has it.
    ///
    /// Non-blocking on purpose: an indexer that cannot get the lock has nothing
    /// to do, because the holder is about to do it.
    pub fn take(path: &Path) -> Option<Lock> {
        let file = open(path)?;
        flock(&file, ffi::LOCK_EX | ffi::LOCK_NB).then_some(Lock { file })
    }

    /// Take it once whoever has it is done, and whether that was a wait, which
    /// `waiting` is called at the start of.
    ///
    /// `None` only where there is no file to lock, a runtime directory that
    /// cannot be written, which is no reason to wait for ever.
    pub fn wait(path: &Path, waiting: &dyn Fn()) -> Option<(Lock, bool)> {
        let file = open(path)?;
        if flock(&file, ffi::LOCK_EX | ffi::LOCK_NB) {
            return Some((Lock { file }, false));
        }
        waiting();
        // again when a signal cut the wait short
        while !flock(&file, ffi::LOCK_EX) {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        Some((Lock { file }, true))
    }

    /// Whether somebody has it now.
    pub fn held(path: &Path) -> bool {
        path.exists() && open(path).is_some() && Lock::take(path).is_none()
    }

    /// How long ago a pass last started, from the lock file's own mtime.
    ///
    /// An EMPTY lock file has never been stamped, and reads as forever ago. That
    /// distinction is load-bearing: taking the lock creates the file, which sets
    /// its mtime to now, so an age read from the mtime alone would throttle the
    /// very first pass and the index would never be built at all. The one byte
    /// `stamp` writes is what says a pass has actually run.
    pub fn age(&self) -> u64 {
        let Ok(m) = self.file.metadata() else {
            return u64::MAX;
        };
        if m.len() == 0 {
            return u64::MAX;
        }
        m.modified()
            .ok()
            .and_then(|t| t.elapsed().ok())
            .map(|d| d.as_secs())
            .unwrap_or(u64::MAX)
    }

    /// Mark a pass as starting now.
    pub fn stamp(&mut self) {
        // Writing a byte is what moves the mtime; the content is never read, and
        // the file is truncated first so it cannot grow without bound.
        let _ = self.file.set_len(0);
        let _ = self.file.seek(SeekFrom::Start(0));
        let _ = self.file.write_all(b"1");
        let _ = self.file.flush();
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        unsafe { ffi::flock(self.file.as_raw_fd(), ffi::LOCK_UN) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::time::{Duration, Instant};

    #[test]
    fn a_wait_ends_when_the_holder_is_done() {
        let f = std::env::temp_dir().join(format!("taimux-wait-{}", std::process::id()));
        assert!(!Lock::held(&f), "nobody ever had it");
        let first = Lock::take(&f).unwrap();
        assert!(Lock::held(&f));
        let done = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(80));
            drop(first);
        });
        let (at, told) = (Instant::now(), Cell::new(0));
        let (lock, waited) = Lock::wait(&f, &|| told.set(told.get() + 1)).unwrap();
        assert!(waited && told.get() == 1 && at.elapsed() >= Duration::from_millis(50));
        done.join().unwrap();
        drop(lock);
        let (_lock, waited) = Lock::wait(&f, &|| panic!("nobody to wait for")).unwrap();
        assert!(!waited);
        let _ = std::fs::remove_file(&f);
        assert!(Lock::wait(Path::new("/proc/nowhere/lock"), &|| ()).is_none());
    }
}
