//! Windows: Acrylic behind the glass (Windows 11 22H2 and later), the
//! global keys (RegisterHotKey, and a keyboard hook only while push to talk
//! is held or Esc twice is watched), "Show animations", and
//! fallingfast-windows' capture, UI Automation and input.

use std::sync::mpsc::channel;
use std::thread;

use fallingfast_client_core::backend::{Accessibility, Capture, Input};
use fallingfast_client_core::privacy::{HideList, Hiding, ProcessProbe, TargetBinding};
use fallingfast_windows::hotkey::HotkeyEvent;
use fallingfast_windows::win::{apps, glass, hotkey, tray};

use super::{App, BoundKeys, ByMode, Key, OnKey, Opened, USUAL_STOP_KEY};
use crate::desktop::qobject;
use crate::platform_flags;

pub struct Hotkeys(hotkey::Hotkeys);

impl Hotkeys {
    pub fn watch_escape(&mut self, on: bool) {
        self.0.watch_escape(on);
    }
}

fn to_key(event: HotkeyEvent) -> Key {
    match event {
        HotkeyEvent::TalkDown => Key::TalkDown { activation_token: None },
        HotkeyEvent::TalkUp => Key::TalkUp,
        HotkeyEvent::Stop => Key::Stop,
    }
}

pub fn hotkeys(on_key: OnKey, _late: &dyn Fn()) -> Result<(Hotkeys, BoundKeys), String> {
    let (tx, rx) = channel::<HotkeyEvent>();
    let keys = hotkey::Hotkeys::start(tx)?;
    let bound = BoundKeys {
        talk: keys.talk,
        stop: keys.stop.then(|| USUAL_STOP_KEY.into()),
        usual_stop_taken: false,
    };
    thread::Builder::new()
        .name("fallingfast-keys".into())
        .spawn(move || {
            for event in rx {
                on_key(to_key(event));
            }
        })
        .map_err(|e| format!("key thread: {e}"))?;
    Ok((Hotkeys(keys), bound))
}

/// (DWM offers a backdrop here, the window took it). The glass rectangle is
/// in logical pixels; DWM wants physical ones.
///
/// # Safety
/// `window` is a live QWindow.
pub unsafe fn blur(window: *mut qobject::QObject, glass: [f64; 4], radius: f64, dark: bool) -> (bool, bool) {
    // SAFETY: the caller passes a live window.
    let (handle, ratio) = unsafe {
        (
            qobject::desktop_window_handle(window),
            qobject::desktop_pixel_ratio(window),
        )
    };
    if handle == 0 {
        return (true, false);
    }
    let px = |v: f64| (v * ratio).round() as i32;
    let [x, y, w, h] = glass;
    let applied = glass::acrylic(handle as isize, dark, [px(x), px(y), px(w), px(h)], px(radius));
    (true, applied)
}

pub fn reduce_motion() -> bool {
    glass::reduce_motion()
}

/// On the calling thread (the tray runs it on the capture's own thread).
pub fn open_capture(target: Option<TargetBinding>) -> Result<Box<dyn Capture>, String> {
    tray::open_capture(target)
}

/// UI Automation reads only the bound app; a full-screen session reads none.
pub fn accessibility(target: Option<TargetBinding>, background: bool) -> Result<Box<dyn Accessibility>, String> {
    match target {
        Some(_) => tray::accessibility(background),
        None => Err("no target app".into()),
    }
}

pub fn process_probe() -> Box<dyn ProcessProbe> {
    tray::process_probe()
}

/// Nothing to set up: the capture paints them black itself.
pub fn hide_apps(_list: &HideList) {}

pub fn hiding() -> Hiding {
    Hiding::Painted
}

/// Background's window messages and patterns always; SendInput for Drive
/// only while Drive is unlocked on Windows.
pub fn input() -> Box<dyn Input + Send> {
    let drive = platform_flags::drive_enabled_here().then(tray::input);
    Box::new(ByMode {
        drive,
        other: tray::input(),
    })
}

pub fn apps() -> Result<Vec<App>, String> {
    Ok(tray::apps()
        .into_iter()
        .map(|(binding, name)| App { binding, name })
        .collect())
}

pub fn open(name: &str) -> Result<Option<Opened>, String> {
    let wanted = name.trim().to_lowercase();
    if let Some((name, id)) = apps::list()?.into_iter().find(|(n, _)| n.to_lowercase() == wanted) {
        apps::start(&id)?;
        let names = vec![name.to_lowercase()];
        return Ok(Some(Opened { name, names }));
    }
    let Some(folder) = apps::folder(name) else {
        return Ok(None);
    };
    apps::run(folder)?;
    Ok(Some(Opened {
        name: name.trim().into(),
        names: Vec::new(),
    }))
}
