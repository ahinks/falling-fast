//! One Falling Fast per user. The first start locks a file beside the
//! settings, which the system frees however the process ends. A later start
//! asks the first to open its popover, over a loopback port the first one
//! writes next to the lock, and exits.

use std::fs::{self, File, TryLockError};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::Duration;

const ASK: &[u8] = b"show\n";
const WAIT: Duration = Duration::from_secs(1);

/// The lock: held while this lives.
pub struct Instance {
    _lock: File,
}

pub enum Claim {
    First(Instance),
    /// Another one runs; `shown`: it was asked to open its popover.
    Running {
        shown: bool,
    },
    /// No lock can be had here: start anyway.
    Unguarded,
}

type Show = Box<dyn Fn() + Send>;

/// What opens the popover, and whether someone asked before it was there.
static SHOW: Mutex<(Option<Show>, bool)> = Mutex::new((None, false));

/// `show` runs (on another thread) each time a later start asks.
pub fn on_show(show: impl Fn() + Send + 'static) {
    let mut slot = SHOW.lock().unwrap_or_else(PoisonError::into_inner);
    if std::mem::take(&mut slot.1) {
        show();
    }
    slot.0 = Some(Box::new(show));
}

fn asked() {
    let mut slot = SHOW.lock().unwrap_or_else(PoisonError::into_inner);
    match &slot.0 {
        Some(show) => show(),
        None => slot.1 = true,
    }
}

/// Claims the one instance whose files are in `dir`.
pub fn claim(dir: &Path) -> Claim {
    let Ok(lock) = fs::create_dir_all(dir).and_then(|()| {
        File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("tray.lock"))
    }) else {
        return Claim::Unguarded;
    };
    let port = dir.join("tray.port");
    match lock.try_lock() {
        Ok(()) => {
            listen(&port);
            Claim::First(Instance { _lock: lock })
        }
        Err(TryLockError::WouldBlock) => Claim::Running { shown: ask(&port) },
        Err(TryLockError::Error(_)) => Claim::Unguarded,
    }
}

fn listen(port_file: &Path) {
    let Ok(listener) = TcpListener::bind(("127.0.0.1", 0)) else {
        return;
    };
    let Ok(address) = listener.local_addr() else { return };
    if fs::write(port_file, address.port().to_string()).is_err() {
        return;
    }
    thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut said = [0; ASK.len()];
            let _ = stream.set_read_timeout(Some(WAIT));
            if stream.read_exact(&mut said).is_ok() && said == ASK {
                asked();
            }
        }
    });
}

fn ask(port_file: &Path) -> bool {
    let port = fs::read_to_string(port_file)
        .ok()
        .and_then(|p| p.trim().parse::<u16>().ok());
    port.and_then(|port| TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), WAIT).ok())
        .is_some_and(|mut stream| stream.write_all(ASK).is_ok())
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;

    use super::*;

    #[test]
    fn a_second_start_asks_the_first_to_show_and_the_lock_frees_itself() {
        let dir = std::env::temp_dir().join(format!("fallingfast-single-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let Claim::First(first) = claim(&dir) else {
            panic!("the first start")
        };
        assert!(matches!(claim(&dir), Claim::Running { shown: true }));
        let (tx, rx) = channel();
        on_show(move || {
            let _ = tx.send(());
        });
        rx.recv_timeout(Duration::from_secs(5)).expect("asked to show");
        drop(first);
        // A program another test starts holds a copy of the lock's handle
        // between its fork and its exec.
        let freed = (0..100).any(|_| {
            let first = matches!(claim(&dir), Claim::First(_));
            if !first {
                thread::sleep(Duration::from_millis(50));
            }
            first
        });
        assert!(freed);
        let _ = fs::remove_dir_all(dir);
    }
}
