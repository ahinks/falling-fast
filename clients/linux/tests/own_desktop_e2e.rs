//! A desktop of the assistant's own, for real: Xvfb, openbox, a session bus
//! and a GTK app started by name. Run by `clients/linux/scripts/e2e.sh`, whose
//! own display stands for the user's: nothing here may show or move there.

#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use fallingfast_client_core::backend::{Accessibility, AxAction, Input};
use fallingfast_client_core::plan::PlannedEvent;
use fallingfast_client_core::privacy::{CaptureScope, element_table, plan_capture};
use fallingfast_client_core::protocol::Mode;
use fallingfast_linux::desk::{Desk, DeskAx, DeskInput, SIZE, available};
use fallingfast_linux::x11::X11;
use serde_json::Value;

fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        if ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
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

fn click(x: f64, y: f64) -> Vec<PlannedEvent> {
    use fallingfast_client_core::lines::Button;
    vec![
        PlannedEvent::MouseMove { x, y },
        PlannedEvent::MouseDown { button: Button::Left },
        PlannedEvent::MouseUp { button: Button::Left },
    ]
}

#[test]
fn an_app_runs_where_the_user_does_not() {
    if std::env::var("FALLINGFAST_LINUX_E2E").as_deref() != Ok("1") {
        eprintln!("skipped: run clients/linux/scripts/e2e.sh (sets FALLINGFAST_LINUX_E2E=1)");
        return;
    }
    available().unwrap();
    let status = PathBuf::from(std::env::var("FALLINGFAST_DESK_STATUS").unwrap());
    let users = X11::connect().unwrap();
    let (pointer, active, shown) = (users.pointer().unwrap(), users.active(), users.list().len());

    let desk = Desk::new();
    let mut input = DeskInput::new(desk.clone());
    assert!(!desk.running(), "it starts when it is first used");
    let begun = Instant::now();
    assert_eq!(input.open("desk fixture").as_deref(), Ok("Desk Fixture"));
    eprintln!("desktop and app up in {} ms", begun.elapsed().as_millis());
    assert_eq!(folders().len(), 1);

    // The picture: the app fills the desktop.
    let mut capture = desk.capture().unwrap();
    assert_eq!(capture.displays(), [Desk::display()]);
    let bounds = capture.display_bounds(1).unwrap();
    let plan = plan_capture(&CaptureScope::FullScreen { display: 1 }, bounds, &[]).unwrap();
    let frame = capture.grab(1, &plan).unwrap();
    assert_eq!([frame.width, frame.height], SIZE);
    assert!(desk.picture().is_some_and(|p| p.starts_with(&[0xff, 0xd8])));

    // Its elements, those of whatever is in front, and never the password.
    let mut ax = DeskAx::new(desk.clone());
    let mut front = None;
    wait_for("the app in front", || {
        front = ax.front();
        front.is_some()
    });
    let (app, name) = front.unwrap();
    assert_eq!(name.to_lowercase(), "desk-fixture");
    let mut table = Vec::new();
    wait_for("its elements", || {
        table = element_table(&ax.tree(app, plan.region, SIZE).unwrap(), app, SIZE).0;
        table.iter().any(|e| e.title.as_deref() == Some("Press me"))
    });
    assert!(!serde_json::to_string(&table).unwrap().contains("hunter2"));
    let el = |t: &str| table.iter().find(|e| e.title.as_deref() == Some(t)).unwrap().clone();
    assert_eq!(ax.act(app, &el("Press me"), &AxAction::Press), Ok("ax-press"));
    wait_for("the press", || state(&status)["pressed"] == 1);

    // A pointer and a keyboard of its own.
    let button = el("Press me");
    let (bx, by) = ((button.x + button.w / 2) as f64, (button.y + button.h / 2) as f64);
    assert_eq!(input.post(&click(bx, by), Mode::Background, None), Ok("hid-events"));
    wait_for("the click", || state(&status)["pressed"] == 2);
    let field = el("Name");
    input
        .post(
            &click((field.x + 40) as f64, (field.y + field.h / 2) as f64),
            Mode::Background,
            None,
        )
        .unwrap();
    let text = "Ada Löve, 5 €".to_string();
    input
        .post(&[PlannedEvent::Unicode { text: text.clone() }], Mode::Background, None)
        .unwrap();
    wait_for("the text", || state(&status)["name"] == text.as_str());
    assert!(
        input.post(&click(1.0, 1.0), Mode::Drive, None).is_err(),
        "never as the user's pointer"
    );

    // Open again: the same window, not a second copy.
    let pid = state(&status)["pid"].clone();
    assert_eq!(input.open("Desk Fixture").as_deref(), Ok("Desk Fixture"));
    assert_eq!(state(&status)["pid"], pid);
    // What the app was told: this desktop, and nothing of the user's.
    let env = std::fs::read(format!("/proc/{pid}/environ")).unwrap();
    let env: Vec<_> = env.split(|b| *b == 0).map(String::from_utf8_lossy).collect();
    assert!(
        !env.iter()
            .any(|v| v.starts_with("FALLINGFAST_") || v.starts_with("WAYLAND_DISPLAY="))
    );
    assert!(!env.contains(&format!("DISPLAY={}", std::env::var("DISPLAY").unwrap()).into()));
    assert!(!env.contains(&format!("XDG_RUNTIME_DIR={}", std::env::var("XDG_RUNTIME_DIR").unwrap()).into()));

    // Refusals say which.
    assert_eq!(input.open("No Such App"), Err("open_not_found".into()));
    assert_eq!(input.open("Quits At Once"), Err("open_no_window".into()));

    // Two at once are two desktops.
    let other = Desk::new();
    assert_eq!(DeskAx::new(other.clone()).front(), None);
    assert_eq!(other.capture().unwrap().windows().len(), 0, "an empty desktop");
    assert_eq!(folders().len(), 2);
    drop(other);

    // The user saw none of it.
    assert_eq!(users.pointer().unwrap(), pointer, "their pointer did not move");
    assert_eq!(users.active().map(|w| w.id), active.map(|w| w.id));
    assert_eq!(users.list().len(), shown, "no window came up on their desktop");

    // Closing takes the apps, the server and the folder with it.
    desk.close();
    let proc = format!("/proc/{pid}");
    wait_for("the app to end", || !Path::new(&proc).exists());
    wait_for("its folder to go", || folders().is_empty());

    // Used again, it starts anew: the same handles go on.
    assert_eq!(input.open("Desk Fixture").as_deref(), Ok("Desk Fixture"));
    let field = [
        PlannedEvent::KeyDown { key: "tab".into() },
        PlannedEvent::KeyUp { key: "tab".into() },
    ];
    assert_eq!(input.post(&field, Mode::Background, None), Ok("hid-events"));
    wait_for("the new app in front", || ax.front().is_some_and(|(a, _)| a != app));
    drop((input, ax, capture));
    assert_eq!(Arc::strong_count(&desk), 1);
    drop(desk);
    wait_for("the last folder to go", || folders().is_empty());
}
