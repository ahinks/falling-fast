//! The assistant's own desktop on a real Windows (the windows-latest runner):
//! the fixture app runs on a desktop that is never shown, is read, clicked and
//! typed into there, and the desktop on screen does not change. Runs only with
//! FALLINGFAST_WINDOWS_E2E=1, like e2e_windows.rs. Timings are printed.
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use fallingfast_client_core::backend::{Accessibility, AxAction, Backends, Input};
use fallingfast_client_core::lines::Button;
use fallingfast_client_core::plan::PlannedEvent;
use fallingfast_client_core::privacy::{self, AxNode, TargetBinding};
use fallingfast_client_core::protocol::{AxElement, Mode};
use fallingfast_client_core::transport::{Incoming, MemTransport, Transport, mem_pair};
use fallingfast_client_core::{Client, ClientConfig};
use fallingfast_windows::desk::{App, Desk, DeskAx, DeskInput, SIZE};
use fallingfast_windows::win;
use fallingfast_windows::win::probe;
use serde_json::{Value, json};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetForegroundWindow};

const SECRET: &str = "fixture-secret-7f3a";
const TEXT: &str = "héllo wörld ÅÄÖ ñ €";

fn enabled() -> bool {
    if std::env::var("FALLINGFAST_WINDOWS_E2E").as_deref() != Ok("1") {
        eprintln!("skipped: set FALLINGFAST_WINDOWS_E2E=1 on a Windows desktop you can give to the test");
        return false;
    }
    win::init().unwrap();
    true
}

/// The window in front and the pointer of the desktop on screen.
fn theirs() -> (isize, i32, i32) {
    let mut p = POINT::default();
    // SAFETY: plain reads.
    unsafe {
        GetCursorPos(&mut p).expect("GetCursorPos");
        (GetForegroundWindow().0 as isize, p.x, p.y)
    }
}

fn log_file(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("fallingfast-desk-{}-{name}.log", std::process::id()));
    let _ = std::fs::remove_file(&path);
    path
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

fn fixture(log: &Path) -> App {
    App {
        name: "Fixture".into(),
        exe: env!("CARGO_BIN_EXE_fallingfast-fixture").into(),
        args: format!("--log \"{}\"", log.display()),
    }
}

fn wait_for(what: &str, desk: &Desk, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "{what}; windows there:\n{}", desk.describe());
        std::thread::sleep(Duration::from_millis(50));
    }
}

struct Seen {
    app: TargetBinding,
    table: Vec<AxElement>,
    tree: Vec<AxNode>,
}

fn look(ax: &mut DeskAx, desk: &Desk) -> Seen {
    let (app, name) = ax
        .front()
        .unwrap_or_else(|| panic!("no app in front:\n{}", desk.describe()));
    assert_eq!(name, "fallingfast-fixture", "{}", desk.describe());
    let region = [0.0, 0.0, f64::from(SIZE[0]), f64::from(SIZE[1])];
    let tree = ax.tree(app, region, SIZE).expect("tree");
    let (table, _) = privacy::element_table(&tree, app, SIZE);
    Seen { app, table, tree }
}

fn element<'a>(seen: &'a Seen, what: &str, is: impl Fn(&AxElement) -> bool) -> &'a AxElement {
    seen.table.iter().find(|e| is(e)).unwrap_or_else(|| {
        panic!(
            "no {what} in UI Automation's answer.\ntable {:#?}\ntree {:#?}",
            seen.table, seen.tree
        )
    })
}

fn click(input: &mut DeskInput, desk: &Desk, e: &AxElement) {
    let (x, y) = ((e.x + e.w / 2) as f64, (e.y + e.h / 2) as f64);
    let events = [
        PlannedEvent::MouseMove { x, y },
        PlannedEvent::MouseDown { button: Button::Left },
        PlannedEvent::MouseUp { button: Button::Left },
    ];
    input
        .post(&events, Mode::Background, None)
        .unwrap_or_else(|err| panic!("click at {x},{y}: {err}\n{}", desk.describe()));
}

fn key(name: &str) -> [PlannedEvent; 2] {
    [
        PlannedEvent::KeyDown { key: name.into() },
        PlannedEvent::KeyUp { key: name.into() },
    ]
}

fn pids(desk: &Arc<Desk>) -> Vec<u32> {
    let capture = desk.capture().expect("capture");
    capture.windows().iter().map(|w| w.owner.pid).collect()
}

#[test]
fn an_app_on_its_own_desktop_is_read_clicked_and_typed_into() {
    if !enabled() {
        return;
    }
    let before = theirs();
    let log = log_file("one");
    let desk = Desk::new();
    assert!(!desk.running());
    let mut input = DeskInput::new(desk.clone());
    let mut ax = DeskAx::new(desk.clone());

    let started = Instant::now();
    assert_eq!(desk.open_app(&fixture(&log)).expect("open"), "Fixture");
    eprintln!("desk timing: start and open {:?}", started.elapsed());
    wait_for("the fixture never said it is ready", &desk, || {
        read(&log).contains("ready pid=")
    });
    eprintln!("desk windows:\n{}", desk.describe());

    // The picture: the fixture's window at 120,120 (440x200) on black.
    let drawing = Instant::now();
    let jpeg = desk.picture().expect("picture");
    eprintln!("desk timing: picture {:?}, {} bytes", drawing.elapsed(), jpeg.len());
    assert_eq!(&jpeg[..2], &[0xFF, 0xD8]);
    let image = desk.pixels().expect("pixels");
    let at = |x: u32, y: u32| {
        let i = ((y * image.width + x) * 4) as usize;
        [image.data[i], image.data[i + 1], image.data[i + 2]]
    };
    let colours: std::collections::HashSet<[u8; 3]> = (130..550)
        .flat_map(|x| (130..310).map(move |y| (x, y)))
        .map(|(x, y)| at(x, y))
        .collect();
    assert!(
        colours.len() > 2,
        "the window's picture is blank or flat ({colours:?}); PrintWindow drew nothing:\n{}",
        desk.describe()
    );
    assert_eq!(at(1000, 600), [0, 0, 0], "black where no window is");

    let reading = Instant::now();
    let seen = look(&mut ax, &desk);
    eprintln!("desk timing: elements {:?}", reading.elapsed());
    let field = element(&seen, "field", |e| e.role == "field").clone();
    let button = element(&seen, "button", |e| e.title.as_deref() == Some("Press me")).clone();
    assert!(!format!("{:?}", seen.tree).contains(SECRET), "the password was read");

    // Posted input: click into the field, type, Backspace, click the button.
    let clicking = Instant::now();
    click(&mut input, &desk, &field);
    eprintln!("desk timing: click {:?}", clicking.elapsed());
    let typed = [PlannedEvent::Unicode {
        text: format!("{TEXT}x"),
    }];
    input.post(&typed, Mode::Background, None).expect("type");
    input
        .post(&key("backspace"), Mode::Background, None)
        .expect("backspace");
    let mut last = None;
    let deadline = Instant::now() + Duration::from_secs(5);
    while last.as_deref() != Some(TEXT) {
        assert!(
            Instant::now() < deadline,
            "the field holds {last:?}, not {TEXT:?}\n{}",
            desk.describe()
        );
        std::thread::sleep(Duration::from_millis(100));
        last = element(&look(&mut ax, &desk), "field", |e| e.role == "field")
            .value
            .clone();
    }
    click(&mut input, &desk, &button);
    wait_for("the posted click did not press the button", &desk, || {
        read(&log).contains(&format!("pressed name={TEXT}\n"))
    });

    // By element: UI Automation from the desktop's thread. It takes the place of what the field holds.
    let seen = look(&mut ax, &desk);
    let field = element(&seen, "field", |e| e.role == "field").clone();
    let via = ax.act(seen.app, &field, &AxAction::Insert("más".into()));
    assert_eq!(via, Ok("ax-value"), "{}", desk.describe());
    let seen = look(&mut ax, &desk);
    let button = element(&seen, "button", |e| e.title.as_deref() == Some("Press me")).clone();
    let via = ax.act(seen.app, &button, &AxAction::Press);
    assert_eq!(via, Ok("ax-press"), "{}", desk.describe());
    wait_for("UI Automation did not press the button", &desk, || {
        read(&log).contains("pressed name=más\n")
    });
    let again = read(&log).matches("pressed").count();
    assert_eq!(again, 2, "{}", read(&log));

    let shortcut = input.post(&key("ctrl"), Mode::Background, None);
    assert!(shortcut.unwrap_err().contains("do not work on this desktop"));
    assert_eq!(input.open("No Such App 7f3a"), Err("open_not_found".into()));

    // Nothing of it is on the desktop on screen, and that one did not change.
    assert!(
        probe::raw_windows().iter().all(|w| w.pid != seen.app.pid),
        "the fixture has a window on the desktop on screen"
    );
    assert_eq!(theirs(), before, "the foreground window and pointer (hwnd, x, y)");

    let closing = Instant::now();
    desk.close_and_wait();
    eprintln!("desk timing: close {:?}", closing.elapsed());
    assert_eq!(probe::start_time(seen.app.pid), None, "the app is still running");
    assert!(!desk.running());
    assert_eq!(desk.picture(), None);
    let _ = std::fs::remove_file(log);
}

#[test]
fn two_desktops_do_not_see_each_other_and_closing_leaves_nothing() {
    if !enabled() {
        return;
    }
    let before = theirs();
    let (one, two) = (Desk::new(), Desk::new());
    let (log_one, log_two) = (log_file("a"), log_file("b"));
    one.open_app(&fixture(&log_one)).expect("open on the first");
    two.open_app(&fixture(&log_two)).expect("open on the second");
    wait_for("first fixture", &one, || read(&log_one).contains("ready"));
    wait_for("second fixture", &two, || read(&log_two).contains("ready"));
    let pid = |log: &Path| -> u32 {
        let text = read(log);
        let line = text.lines().next().unwrap_or_default();
        line.strip_prefix("ready pid=")
            .and_then(|p| p.parse().ok())
            .expect("pid")
    };
    let (a, b) = (pid(&log_one), pid(&log_two));
    assert_eq!(pids(&one), [a], "{}", one.describe());
    assert_eq!(pids(&two), [b], "{}", two.describe());
    // Dropping the last handle closes it too.
    two.close();
    let deadline = Instant::now() + Duration::from_secs(10);
    while probe::start_time(b).is_some() {
        assert!(Instant::now() < deadline, "the second app is still running");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(probe::start_time(a).is_some(), "the first was closed too");
    one.close_and_wait();
    assert_eq!(probe::start_time(a), None);
    assert_eq!(theirs(), before, "the foreground window and pointer (hwnd, x, y)");
}

/// The fixture started with `flag`, once it says it is ready.
fn flagged(desk: &Desk, flag: &str, log: &Path) {
    let app = App {
        args: format!("{flag} --log \"{}\"", log.display()),
        ..fixture(log)
    };
    desk.open_app(&app).expect("open");
    wait_for("the fixture", desk, || read(log).contains("ready"));
}

#[test]
fn a_minimized_window_comes_back_and_is_seen() {
    if !enabled() {
        return;
    }
    let desk = Desk::new();
    let log = log_file("minimized");
    flagged(&desk, "--minimize", &log);
    wait_for("the fixture did not minimize", &desk, || {
        read(&log).contains("minimized")
    });
    assert!(desk.picture().is_some(), "picture");
    wait_for("the window did not come back", &desk, || {
        desk.describe().contains("Falling Fast Fixture")
    });
    let seen = look(&mut DeskAx::new(desk.clone()), &desk);
    element(&seen, "button", |e| e.title.as_deref() == Some("Press me"));
    desk.close_and_wait();
}

/// A window procedure that stops for good, with a picture being taken before
/// Windows calls the app hung: closing must still end.
#[test]
fn an_app_that_hangs_does_not_hang_closing() {
    if !enabled() {
        return;
    }
    let desk = Desk::new();
    let log = log_file("hang");
    flagged(&desk, "--hang", &log);
    let pid = pids(&desk)[0];
    wait_for("the fixture did not hang", &desk, || read(&log).contains("hanging"));
    let (seeing, began) = (desk.clone(), Instant::now());
    let picture = std::thread::spawn(move || {
        seeing.picture();
        began.elapsed()
    });
    std::thread::sleep(Duration::from_millis(300));
    // Whether PrintWindow was held is for the log to show.
    eprintln!("desk timing: picture done after 300 ms: {}", picture.is_finished());
    let (closing, done) = (desk.clone(), std::sync::mpsc::channel());
    let begun = Instant::now();
    std::thread::spawn(move || {
        closing.close_and_wait();
        let _ = done.0.send(());
    });
    done.1
        .recv_timeout(Duration::from_secs(15))
        .expect("close_and_wait hangs");
    eprintln!("desk timing: close with a hung app {:?}", begun.elapsed());
    eprintln!("desk timing: picture of a hung app {:?}", picture.join().unwrap());
    assert_eq!(probe::start_time(pid), None, "the app is still running");
}

/// A posted click in a DPI-unaware app. On a screen at 100 % (as CI's is) its
/// points are the screen's own, so this shows only that the conversion keeps
/// them right there, not that it scales.
#[test]
fn a_dpi_unaware_app_gets_its_button_pressed() {
    if !enabled() {
        return;
    }
    let desk = Desk::new();
    let log = log_file("unaware");
    flagged(&desk, "--unaware", &log);
    let seen = look(&mut DeskAx::new(desk.clone()), &desk);
    let button = element(&seen, "button", |e| e.title.as_deref() == Some("Press me"));
    click(&mut DeskInput::new(desk.clone()), &desk, button);
    wait_for("the posted click did not press the button", &desk, || {
        read(&log).contains("pressed")
    });
    desk.close_and_wait();
}

/// The real Start menu: an app found by name either runs on the desktop or is
/// refused as one that cannot.
#[test]
fn an_app_of_the_start_menu_opens_by_name_or_says_why_not() {
    if !enabled() {
        return;
    }
    let before = theirs();
    let desk = Desk::new();
    let started = Instant::now();
    let opened = desk.open("Notepad");
    eprintln!("desk timing: Notepad by name {opened:?} in {:?}", started.elapsed());
    match opened {
        Ok(_) => {
            let shown = desk.describe();
            eprintln!("{shown}");
            assert!(!shown.is_empty(), "opened, but no window on the desktop");
            assert!(desk.picture().is_some());
        }
        // The Store one; or this Windows lists none.
        Err(why) => {
            let listed = win::apps::list().expect("the Start menu");
            let near: Vec<_> = listed
                .iter()
                .filter(|(n, _)| n.to_lowercase().contains("note"))
                .collect();
            let absent = why == "open_not_found" && !listed.iter().any(|(n, _)| n.eq_ignore_ascii_case("Notepad"));
            assert!(
                why == "open_not_here" || absent,
                "{why}; Start menu entries like it: {near:?}"
            );
        }
    }
    desk.close_and_wait();
    assert_eq!(theirs(), before, "the foreground window and pointer (hwnd, x, y)");
}

/// The whole client: a row far down a real list comes into view, and into the
/// elements the model gets.
#[test]
fn find_reaches_a_row_far_down_a_list() {
    if !enabled() {
        return;
    }
    let desk = Desk::new();
    let log = log_file("list");
    let app = App {
        args: format!("--list --log \"{}\"", log.display()),
        ..fixture(&log)
    };
    desk.open_app(&app).expect("open");
    wait_for("the fixture", &desk, || read(&log).contains("ready"));
    let backends = Backends {
        capture: desk.capture().expect("capture"),
        ax: Box::new(DeskAx::new(desk.clone())),
        input: Box::new(DeskInput::new(desk.clone())),
        probe: Box::new(probe::WinProbe),
    };
    let mut cfg = ClientConfig::new("fallingfast-windows/e2e");
    cfg.mode = Mode::Background;
    cfg.own_desktop = true;
    let (client_end, mut brain) = mem_pair();
    let say = |brain: &mut MemTransport, kind: &str, data: Value| {
        let env = json!({"type": kind, "id": "e", "session": "s", "ts": 1.0, "data": data});
        brain.send_text(env.to_string()).unwrap();
    };
    say(&mut brain, "session.created", json!({"session": "s", "brain": "test"}));
    let mut client = Client::new(cfg, client_end, backends);
    client.start(Duration::from_secs(1)).unwrap();
    let last = |brain: &mut MemTransport, kind: &str| {
        let mut got = Value::Null;
        while let Some(m) = brain.recv(Duration::from_millis(20)).unwrap() {
            if let Incoming::Text(t) = m
                && let Ok(v) = serde_json::from_str::<Value>(&t)
                && v["type"] == kind
            {
                got = v["data"].clone();
            }
        }
        got
    };
    for (seq, row) in (1..).zip([150, 3, 199]) {
        assert!(client.capture_once().unwrap());
        let shown = last(&mut brain, "ax.elements")["elements"].to_string();
        assert!(!shown.contains(&format!("Invoice {row}\"")) || row == 3, "{shown}");
        let begun = Instant::now();
        let line = format!("find \"invoice {row}\"");
        let cmds = json!([{"cmd_id": "c1", "line": line, "frame_seq": seq, "mode": "background"}]);
        say(&mut brain, "computer.commands", json!({ "cmds": cmds }));
        client.pump(Duration::from_millis(200)).unwrap();
        let r = last(&mut brain, "computer.command.results")["results"][0].clone();
        eprintln!("desk timing: find row {row} {:?}", begun.elapsed());
        assert_eq!(r["observed"]["via"], "ax-show", "{r}\n{}", desk.describe());
        let seen = look(&mut DeskAx::new(desk.clone()), &desk);
        let row = format!("Invoice {row}");
        element(&seen, &row, |e| e.title.as_deref() == Some(&row));
    }
    desk.close_and_wait();
}
