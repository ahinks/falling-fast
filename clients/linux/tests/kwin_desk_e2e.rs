//! A desktop of the assistant's own on a hidden KWin, for real: a session
//! bus, `kwin_wayland --virtual` and GTK apps started by name, one on Wayland
//! and one on its Xwayland. Run by `clients/linux/scripts/e2e.sh`; skipped
//! where there is no KWin or no graphics device.

#![cfg(target_os = "linux")]

use std::io::{Read, Write};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fallingfast_client_core::backend::{Accessibility, AxAction, Input, NOT_OFFERED};
use fallingfast_client_core::plan::PlannedEvent;
use fallingfast_client_core::privacy::{CaptureScope, TargetBinding, element_table, plan_capture};
use fallingfast_client_core::protocol::{AxElement, Mode};
use fallingfast_linux::desk::{Desk, DeskAx, DeskInput, Kind, SIZE, kind};
use serde_json::Value;

/// Long, for computers that draw in software.
fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        if ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("timed out waiting for {what}");
}

fn state(file: &Path) -> Value {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn folders() -> Vec<PathBuf> {
    let run = PathBuf::from(std::env::var("XDG_RUNTIME_DIR").unwrap());
    let ours = format!("fallingfast-desk-{}-", std::process::id());
    std::fs::read_dir(run)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(&ours))
        .map(|e| e.path())
        .collect()
}

fn environ(pid: u64) -> Vec<String> {
    std::fs::read(format!("/proc/{pid}/environ"))
        .unwrap_or_default()
        .split(|b| *b == 0)
        .map(|v| String::from_utf8_lossy(v).into_owned())
        .collect()
}

fn var(env: &[String], name: &str) -> Option<String> {
    env.iter()
        .find_map(|v| v.strip_prefix(name)?.strip_prefix('=').map(String::from))
}

/// Every running program that has `folder` as its runtime folder: all that
/// is on that desktop. With its memory in KiB and processor time in ticks.
fn on_desktop(folder: &Path) -> Vec<(u64, String, u64, u64)> {
    let want = format!("XDG_RUNTIME_DIR={}", folder.display());
    let one = |pid: u64| {
        if !environ(pid).contains(&want) {
            return None;
        }
        let read = |f: &str| std::fs::read_to_string(format!("/proc/{pid}/{f}")).ok();
        let memory = read("smaps_rollup")?
            .lines()
            .find_map(|l| l.strip_prefix("Pss:")?.split_whitespace().next()?.parse().ok())?;
        let stat = read("stat")?;
        let after: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
        let ticks = after[11].parse::<u64>().ok()? + after[12].parse::<u64>().ok()?;
        Some((pid, read("comm")?.trim().to_string(), memory, ticks))
    };
    std::fs::read_dir("/proc")
        .unwrap()
        .flatten()
        .filter_map(|e| e.file_name().to_string_lossy().parse().ok())
        .filter_map(one)
        .collect()
}

/// What the X server answers one who shows `cookie`: 1 lets them in.
fn knock(mut socket: UnixStream, cookie: &[u8]) -> u8 {
    socket.set_read_timeout(Some(Duration::from_secs(40))).unwrap();
    let name: &[u8] = if cookie.is_empty() { b"" } else { b"MIT-MAGIC-COOKIE-1" };
    let mut hello = vec![b'l', 0, 11, 0, 0, 0];
    hello.extend((name.len() as u16).to_le_bytes());
    hello.extend((cookie.len() as u16).to_le_bytes());
    hello.extend([0, 0]);
    for part in [name, cookie] {
        hello.extend(part);
        hello.resize(hello.len().next_multiple_of(4), 0);
    }
    socket.write_all(&hello).unwrap();
    let mut answer = [9];
    socket.read_exact(&mut answer).unwrap();
    answer[0]
}

fn click(at: &AxElement) -> Vec<PlannedEvent> {
    use fallingfast_client_core::lines::Button;
    let (x, y) = ((at.x + at.w / 2) as f64, (at.y + at.h / 2) as f64);
    vec![
        PlannedEvent::MouseMove { x, y },
        PlannedEvent::MouseDown { button: Button::Left },
        PlannedEvent::MouseUp { button: Button::Left },
    ]
}

fn keys(names: &[&str]) -> Vec<PlannedEvent> {
    let down = names.iter().map(|k| PlannedEvent::KeyDown { key: (*k).into() });
    let up = names.iter().rev().map(|k| PlannedEvent::KeyUp { key: (*k).into() });
    down.chain(up).collect()
}

fn post(input: &mut DeskInput, events: &[PlannedEvent]) {
    assert_eq!(input.post(events, Mode::Background, None), Ok("hid-events"));
}

fn typed(input: &mut DeskInput, text: &str) {
    post(input, &[PlannedEvent::Unicode { text: text.into() }]);
}

/// The elements of the app in front, once `title` is among them.
fn elements(ax: &mut DeskAx, title: &str) -> (TargetBinding, Vec<AxElement>) {
    let region = [0.0, 0.0, SIZE[0].into(), SIZE[1].into()];
    let mut out = None;
    wait_for(title, || {
        out = ax.front().and_then(|(app, _)| {
            let table = element_table(&ax.tree(app, region, SIZE).unwrap(), app, SIZE).0;
            table
                .iter()
                .any(|e| e.title.as_deref() == Some(title))
                .then_some((app, table))
        });
        out.is_some()
    });
    out.unwrap()
}

fn el(table: &[AxElement], title: &str) -> AxElement {
    table
        .iter()
        .find(|e| e.title.as_deref() == Some(title))
        .unwrap_or_else(|| panic!("no {title} in {table:?}"))
        .clone()
}

/// Click into the fields and buttons where the elements say they are, and
/// type: what a picture and a pointer do.
fn drive(input: &mut DeskInput, ax: &mut DeskAx, status: &Path, text: &str, after: &str) {
    let (_, table) = elements(ax, "Press me");
    assert!(!serde_json::to_string(&table).unwrap().contains("hunter2"));
    post(input, &click(&el(&table, "Press me")));
    wait_for("the click", || state(status)["pressed"] == 1);
    let begun = Instant::now();
    post(input, &click(&el(&table, "Name")));
    eprintln!("a click takes {} ms", begun.elapsed().as_millis());
    wait_for("the field's focus", || state(status)["focus"] == "Name");
    typed(input, text);
    wait_for("the text", || state(status)["name"] == text);
    // A shortcut: all is selected, so what comes next replaces it.
    post(input, &keys(&["ctrl", "a"]));
    typed(input, after);
    wait_for("the shortcut", || state(status)["name"] == after);
}

#[test]
fn an_app_runs_on_a_hidden_kwin() {
    if std::env::var("FALLINGFAST_LINUX_E2E").as_deref() != Ok("1") {
        eprintln!("skipped: run clients/linux/scripts/e2e.sh (sets FALLINGFAST_LINUX_E2E=1)");
        return;
    }
    if kind() != Ok(Kind::Kwin) {
        eprintln!(
            "skipped: needs FALLINGFAST_OWN_DESKTOP=kwin, kwin_wayland and a graphics device: {:?}",
            kind()
        );
        return;
    }
    let status = PathBuf::from(std::env::var("FALLINGFAST_DESK_STATUS").unwrap());
    let x_status = status.with_extension("x11.json");
    let _ = std::fs::remove_file(&status);
    let _ = std::fs::remove_file(&x_status);

    let desk = Desk::new();
    let mut input = DeskInput::new(desk.clone());
    assert!(!desk.running(), "it starts when it is first used");
    let begun = Instant::now();
    assert_eq!(input.open("desk fixture").as_deref(), Ok("Desk Fixture"));
    eprintln!("desktop and app up in {} ms", begun.elapsed().as_millis());
    assert_eq!(folders().len(), 1);
    let folder = folders().remove(0);
    wait_for("the app", || state(&status)["pid"].is_u64());
    let pid = state(&status)["pid"].as_u64().unwrap();

    // What the app was told: this desktop, Wayland, and the user's settings.
    let env = environ(pid);
    assert_eq!(var(&env, "WAYLAND_DISPLAY").as_deref(), Some("wayland-ff"));
    assert_eq!(var(&env, "XDG_RUNTIME_DIR").as_deref(), folder.to_str());
    assert_eq!(var(&env, "XDG_CONFIG_HOME"), std::env::var("XDG_CONFIG_HOME").ok());
    assert_eq!(var(&env, "KWIN_WAYLAND_NO_PERMISSION_CHECKS"), None);
    assert!(!env.iter().any(|v| v.starts_with("FALLINGFAST_OWN")));
    let display = var(&env, "DISPLAY").unwrap();
    assert_ne!(Some(display.clone()), std::env::var("DISPLAY").ok());

    let mut ax = DeskAx::new(desk.clone());
    drive(&mut input, &mut ax, &status, "Ada Löve, 5 € ñ 漢 😀 Q?", "Zoë");

    // The picture.
    let mut capture = desk.capture().unwrap();
    assert_eq!(capture.displays(), [Desk::display()]);
    let bounds = capture.display_bounds(1).unwrap();
    let plan = plan_capture(&CaptureScope::FullScreen { display: 1 }, bounds, &[]).unwrap();
    let begun = Instant::now();
    let frame = capture.grab(1, &plan).unwrap();
    eprintln!("a picture takes {} ms", begun.elapsed().as_millis());
    assert_eq!([frame.width, frame.height], SIZE);
    if let Ok(keep) = std::env::var("FALLINGFAST_DESK_PICTURE") {
        std::fs::write(keep, &frame.jpeg).unwrap();
    }
    // The app fills the desktop, so its corner is not the empty screen's black.
    assert!(desk.picture().is_some_and(|p| p.len() > 4000));

    // A dialog floats: its button is found where it is on the screen.
    let (app, table) = elements(&mut ax, "Ask me");
    let ask = el(&table, "Ask me");
    let left = ax.act(app, &ask, &AxAction::Press).unwrap_err();
    assert!(left.starts_with(NOT_OFFERED), "GTK 3: left to the pointer, not {left}");
    post(&mut input, &click(&ask));
    let (_, table) = elements(&mut ax, "Yes");
    let yes = el(&table, "Yes");
    assert!(yes.x > 100 && yes.y > 100, "not at the corner: {yes:?}");
    post(&mut input, &click(&yes));
    wait_for("the dialog's answer", || state(&status)["answered"] == true);

    // A popup menu too: its item counts from the popup, not from the window.
    let (_, table) = elements(&mut ax, "Menu");
    let opener = el(&table, "Menu");
    post(&mut input, &click(&opener));
    let (_, table) = elements(&mut ax, "Pick me");
    let pick = el(&table, "Pick me");
    assert!(
        pick.y >= opener.y + opener.h - 2,
        "not below its button: {pick:?} {opener:?}"
    );
    post(&mut input, &click(&pick));
    wait_for("the menu's item", || state(&status)["picked"] == true);

    // Open again: the same window, not a second copy.
    assert_eq!(input.open("Desk Fixture").as_deref(), Ok("Desk Fixture"));
    assert_eq!(state(&status)["pid"], pid);
    assert_eq!(input.open("No Such App"), Err("open_not_found".into()));
    assert_eq!(input.open("Quits At Once"), Err("open_no_window".into()));

    // An X11 app, on its Xwayland.
    assert_eq!(input.open("X Fixture").as_deref(), Ok("X Fixture"));
    wait_for("the X11 app in front", || {
        ax.front().is_some_and(|(_, n)| n.eq_ignore_ascii_case("x-fixture"))
    });
    // Drawn in software the app can take seconds to show, far past `open`'s pause.
    std::thread::sleep(Duration::from_secs(10));
    // Only what its layout has, there: the rest is refused, never dropped.
    drive(&mut input, &mut ax, &x_status, "Ada Love, 5 EUR Q?", "Zoe");
    let accented = [PlannedEvent::Unicode { text: "ö".into() }];
    assert!(input.post(&accented, Mode::Background, None).is_err());
    // Its X server lets in only who has the cookie of this desktop.
    let cookie = std::fs::read(folder.join("Xauthority")).unwrap();
    // By its path and by its abstract name, which clients try first.
    let path = format!("/tmp/.X11-unix/X{}", display.trim_start_matches(':'));
    let abstracted = SocketAddr::from_abstract_name(&path).unwrap();
    for door in [false, true] {
        let open = || match door {
            true => UnixStream::connect_addr(&abstracted).unwrap(),
            false => UnixStream::connect(&path).unwrap(),
        };
        assert_eq!(knock(open(), &[]), 0);
        assert_eq!(knock(open(), &[7; 16]), 0);
        assert_eq!(knock(open(), &cookie[cookie.len() - 16..]), 1);
    }

    // KWin kept its settings to itself.
    let users = PathBuf::from(std::env::var("XDG_CONFIG_HOME").unwrap());
    for file in ["kwinrc", "kwinoutputconfig.json"] {
        assert!(!users.join(file).exists(), "{file} in the user's settings");
    }

    // What it costs while nothing happens.
    let before = on_desktop(&folder);
    std::thread::sleep(Duration::from_secs(10));
    for (pid, name, memory, ticks) in on_desktop(&folder) {
        let spent = before.iter().find(|p| p.0 == pid).map_or(0, |p| ticks - p.3);
        eprintln!("idle: {name}: {} MiB, {spent} ticks in 10 s", memory / 1024);
    }

    // Two at once are two desktops.
    let other = Desk::new();
    assert_eq!(DeskAx::new(other.clone()).front(), None);
    assert_eq!(other.capture().unwrap().windows().len(), 0, "an empty desktop");
    assert_eq!(folders().len(), 2);
    assert_eq!(desk.capture().unwrap().windows().len(), 2);
    drop(other);
    wait_for("the second folder to go", || folders().len() == 1);

    // Closing takes the apps, KWin, the bus, the socket and the folder.
    assert!(before.iter().any(|p| p.1 == "kwin_wayland"), "{before:?}");
    drop((ax, capture));
    desk.close_and_wait();
    wait_for("its programs to end", || on_desktop(&folder).is_empty());
    assert!(folders().is_empty());
    let n = display.trim_start_matches(':');
    assert!(!Path::new(&format!("/tmp/.X11-unix/X{n}")).exists());
    assert!(!Path::new(&format!("/tmp/.X{n}-lock")).exists());

    // Used again, it starts anew: the same handles go on.
    assert_eq!(input.open("Desk Fixture").as_deref(), Ok("Desk Fixture"));
    post(&mut input, &keys(&["tab"]));
    desk.close_and_wait();
    assert!(folders().is_empty());
}
