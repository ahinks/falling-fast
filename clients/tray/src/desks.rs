//! Each assistant's own desktop (`fallingfast_linux::desk`,
//! `fallingfast_windows::desk`, of the same shape): where
//! Background opens apps when the person turned that on, so their pointer,
//! focus and screen stay theirs. A desktop goes on between requests and
//! modes; it closes with its assistant, with the switch, or with the app.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fallingfast_client_core::backend::Backends;

use crate::assistant::MakeBackends;
use crate::capture::{self, SharedCapture};
use crate::coordinator::AssistantId;

#[cfg(target_os = "linux")]
use fallingfast_linux::{desk, tray as backends};
#[cfg(windows)]
use fallingfast_windows::{desk, win::tray as backends};

#[cfg(any(target_os = "linux", windows))]
use desk::Desk;

/// There is none on this system.
#[cfg(not(any(target_os = "linux", windows)))]
struct Desk;

/// What the switch shows: "" where there is no such thing (no switch),
/// "ready", or what is missing.
pub fn offer() -> String {
    #[cfg(any(target_os = "linux", windows))]
    {
        desk::available().map_or_else(|why| why, |()| "ready".into())
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        String::new()
    }
}

#[derive(Clone, Default)]
pub struct Desks(Arc<Mutex<HashMap<AssistantId, Arc<Desk>>>>);

impl Desks {
    fn map(&self) -> MutexGuard<'_, HashMap<AssistantId, Arc<Desk>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The backends of a session on `id`'s desktop, which starts when the
    /// first task needs it. No input lease: what posts here can reach no
    /// other desktop, and no other assistant posts here.
    #[cfg(any(target_os = "linux", windows))]
    pub fn session(&self, id: AssistantId) -> Result<(Arc<SharedCapture>, MakeBackends), String> {
        use desk::{DeskAx, DeskInput};

        desk::available()?;
        let desk = self.map().entry(id).or_default().clone();
        let shown = desk.clone();
        let source = capture::on_own_thread(
            Box::new(move || shown.capture()),
            Arc::new(Mutex::new(vec![Desk::display()])),
        );
        let stream = SharedCapture::full_screen(source);
        let picture = stream.clone();
        let make: MakeBackends = Box::new(move || Backends {
            capture: picture.handle(),
            ax: Box::new(DeskAx::new(desk.clone())),
            input: Box::new(DeskInput::new(desk.clone())),
            probe: backends::process_probe(),
        });
        Ok((stream, make))
    }

    #[cfg(not(any(target_os = "linux", windows)))]
    pub fn session(&self, _id: AssistantId) -> Result<(Arc<SharedCapture>, MakeBackends), String> {
        Err("There is no desktop of its own on this system.".into())
    }

    /// Close `id`'s desktop with every app on it. The entry stays: a session
    /// may still hold it and start it again, and that one must be found here.
    pub fn close(&self, id: AssistantId) {
        #[cfg(any(target_os = "linux", windows))]
        if let Some(desk) = self.map().get(&id) {
            desk.close();
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        let _ = id;
    }

    /// Close them all and wait for it (the app is quitting).
    pub fn quit(&self) {
        #[cfg(any(target_os = "linux", windows))]
        for (_, desk) in self.map().drain() {
            desk.close_and_wait();
        }
    }

    /// What `id`'s desktop shows now, for an `Image`; "" while none runs.
    /// It takes some milliseconds: not on the GUI thread.
    pub fn view(&self, id: AssistantId) -> String {
        #[cfg(any(target_os = "linux", windows))]
        {
            let desk = self.map().get(&id).cloned();
            desk.and_then(|d| d.picture())
                .map_or_else(String::new, |jpeg| format!("data:image/jpeg;base64,{}", base64(&jpeg)))
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            let _ = id;
            String::new()
        }
    }
}

/// Standard base64, for a data URL.
#[cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))]
fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for three in data.chunks(3) {
        let bits = three
            .iter()
            .enumerate()
            .fold(0u32, |b, (i, v)| b | u32::from(*v) << (16 - 8 * i));
        for i in 0..4 {
            if i <= three.len() {
                out.push(ALPHABET[(bits >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_as_everyone_writes_it() {
        for (plain, coded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(plain.as_bytes()), coded);
        }
        assert_eq!(base64(&[0xff, 0xef, 0xbe]), "/+++");
    }

    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn a_closed_desktop_stays_the_one_its_sessions_use() {
        let desks = Desks::default();
        let held = desks.map().entry(AssistantId(1)).or_default().clone();
        desks.close(AssistantId(1));
        let next = desks.map().entry(AssistantId(1)).or_default().clone();
        assert!(Arc::ptr_eq(&held, &next));
    }

    #[test]
    fn nothing_starts_until_a_task_needs_it() {
        let desks = Desks::default();
        if offer() == "ready" {
            let (_stream, _make) = desks.session(AssistantId(1)).expect("a session");
        }
        assert_eq!(desks.view(AssistantId(1)), "");
        desks.close(AssistantId(1));
        desks.quit();
        assert!(desks.map().is_empty());
    }
}
