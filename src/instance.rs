//! One Notes window. The first Notes takes a lock in the cache folder and listens on a socket in the runtime folder
//! (`$XDG_RUNTIME_DIR/yggdrasil-notes.sock`, only its owner may use it). Starting Notes again, or opening a file with it, hands
//! the files to that window over the socket, which opens each in a tab of its own and comes to the front; the second start then
//! leaves. So two windows never write the same tabs.

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The most a message may hold, and the most files taken from one.
const MAX_MESSAGE: u64 = 64 * 1024;
const MAX_FILES: usize = 64;

pub enum Start {
    /// This is the one Notes; `serve` takes the other starts' files.
    First(First),
    /// The files went to the Notes that runs.
    Handed,
}

pub struct First {
    lock: File,
    listener: UnixListener,
    socket: PathBuf,
}

/// Held while the window is open: the lock, and the socket removed when it goes.
pub struct Guard {
    _lock: File,
    socket: PathBuf,
}

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.socket);
    }
}

pub fn socket_path(cache: &Path) -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| cache.to_path_buf())
        .join("yggdrasil-notes.sock")
}

/// The first Notes, or `files` handed to the one that runs. A Notes that is just starting or leaving holds the lock a moment
/// without its socket: both are tried again for up to three seconds.
pub fn start(cache: &Path, socket: &Path, files: &[PathBuf]) -> io::Result<Start> {
    let lock = OpenOptions::new().create(true).truncate(false).write(true).mode(0o600).open(cache.join(".lock"))?;
    let mut message = Vec::new();
    for f in files {
        message.extend_from_slice(f.as_os_str().as_bytes());
        message.push(0);
    }
    let mut tries = 0;
    loop {
        match lock.try_lock() {
            Ok(()) => {
                // a socket left by a Notes that crashed
                let _ = fs::remove_file(socket);
                let listener = UnixListener::bind(socket)?;
                fs::set_permissions(socket, fs::Permissions::from_mode(0o600))?;
                return Ok(Start::First(First { lock, listener, socket: socket.to_path_buf() }));
            }
            Err(TryLockError::WouldBlock) => {
                if let Ok(mut s) = UnixStream::connect(socket) {
                    s.write_all(&message)?;
                    return Ok(Start::Handed);
                }
            }
            Err(TryLockError::Error(e)) => return Err(e),
        }
        tries += 1;
        if tries == 30 {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "couldn't open Notes: it's already open, but isn't responding"));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

impl First {
    /// Listens on a thread of its own (asleep until another start connects): each start's files go to `open`, an empty list
    /// when it named none (the window just comes to the front).
    pub fn serve(self, open: impl Fn(Vec<PathBuf>) + Send + 'static) -> Guard {
        let First { lock, listener, socket } = self;
        let _ = std::thread::Builder::new().name("notes-socket".into()).spawn(move || {
            for mut s in listener.incoming().flatten() {
                open(read_message(&mut s));
            }
        });
        Guard { _lock: lock, socket }
    }
}

fn read_message(s: &mut UnixStream) -> Vec<PathBuf> {
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    let mut buf = Vec::new();
    let _ = s.take(MAX_MESSAGE).read_to_end(&mut buf);
    buf.split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| PathBuf::from(OsStr::from_bytes(p)))
        .filter(|p| p.is_absolute())
        .take(MAX_FILES)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::tests::Scratch;
    use std::sync::mpsc;

    #[test]
    fn a_second_start_hands_its_files_to_the_first() {
        let d = Scratch::new("instance");
        let socket = d.0.join("notes.sock");
        let Start::First(first) = start(&d.0, &socket, &[]).unwrap() else { panic!("the first start must be the first") };
        assert_eq!(fs::metadata(&socket).unwrap().permissions().mode() & 0o777, 0o600);
        let (tx, rx) = mpsc::channel();
        let guard = first.serve(move |files| tx.send(files).unwrap());
        let files = vec![PathBuf::from("/home/example/a.txt"), PathBuf::from("/home/example/b c.txt")];
        assert!(matches!(start(&d.0, &socket, &files).unwrap(), Start::Handed));
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), files);
        // with no files the window only comes to the front
        assert!(matches!(start(&d.0, &socket, &[]).unwrap(), Start::Handed));
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), Vec::<PathBuf>::new());
        // once the first is gone the next start is the first again
        drop(guard);
        assert!(!socket.exists());
        assert!(matches!(start(&d.0, &socket, &[]).unwrap(), Start::First(_)));
    }

    #[test]
    fn only_absolute_paths_are_taken() {
        let (mut a, mut b) = UnixStream::pair().unwrap();
        a.write_all(b"relative.txt\0/abs/one\0\0/abs/two").unwrap();
        drop(a);
        assert_eq!(read_message(&mut b), [PathBuf::from("/abs/one"), PathBuf::from("/abs/two")]);
    }
}
