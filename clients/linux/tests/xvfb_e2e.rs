//! The real Linux backends against Xvfb, at-spi2-core and two GTK fixture
//! windows (one the target, one another app stacked over it). Run by
//! `clients/linux/scripts/e2e.sh`, which starts all of that on a Linux
//! machine (CI: ubuntu-latest). Skipped unless FALLINGFAST_LINUX_E2E=1, and
//! compiled only on Linux.
//!
//! Everything happens on the virtual X server: nothing on a real screen is
//! captured, and XTest only types into Xvfb.

#![cfg(target_os = "linux")]

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use fallingfast_client_core::backend::{Accessibility, AxAction, Capture, Input};
use fallingfast_client_core::plan::PlannedEvent;
use fallingfast_client_core::privacy::{
    COVER_MARGIN_PT, CaptureScope, ProcessProbe, TargetBinding, element_table, plan_capture,
};
use fallingfast_client_core::protocol::Mode;
use fallingfast_client_core::runner::{self, Args, FAKE_TARGET, RunHooks};
use fallingfast_client_core::safety::{EVENT_TAG, UserEventKind};
use fallingfast_linux::atspi_dbus::DbusSource;
use fallingfast_linux::ax::AtspiAx;
use fallingfast_linux::monitor::ChannelMonitor;
use fallingfast_linux::proc::ProcProbe;
use fallingfast_linux::x11::{X11, X11Capture, XTestInput, start_monitor};
use serde_json::Value;

fn enabled() -> bool {
    if std::env::var("FALLINGFAST_LINUX_E2E").as_deref() == Ok("1") {
        return true;
    }
    eprintln!("skipped: run clients/linux/scripts/e2e.sh (sets FALLINGFAST_LINUX_E2E=1)");
    false
}

fn status(var: &str) -> Value {
    let path = std::env::var(var).unwrap_or_else(|_| panic!("{var} not set"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("timed out waiting for {what}");
}

fn binding(var: &str) -> TargetBinding {
    let pid = status(var)["pid"].as_u64().unwrap() as u32;
    TargetBinding {
        pid,
        start_time: ProcProbe.start_time(pid).expect("fixture is running"),
    }
}

fn is_red(p: &[u8]) -> bool {
    p[0] > 150 && p[1] < 100 && p[2] < 100
}

#[test]
fn xvfb_end_to_end() {
    if !enabled() {
        return;
    }
    let target = binding("FALLINGFAST_FIXTURE_STATUS");
    let other = binding("FALLINGFAST_OTHER_STATUS");

    // 1. Window list: both fixtures, owned by pid plus start time.
    let x = X11::connect().unwrap();
    let pointer_before = x.pointer().unwrap();
    let mut full = X11Capture::new(X11::connect().unwrap(), None).unwrap();
    let windows = full.windows();
    assert!(
        windows.iter().any(|w| w.owner == target && w.on_screen),
        "target window listed: {windows:?}"
    );
    assert!(
        windows.iter().any(|w| w.owner == other && w.on_screen),
        "other window listed"
    );
    let displays = full.displays();
    assert_eq!(displays.len(), 1);
    let bounds = full.display_bounds(1).unwrap();
    assert_eq!(bounds, [0.0, 0.0, 1280.0, 800.0]);

    // 2. Full screen (the default): the whole display, other apps included.
    let plan = plan_capture(&CaptureScope::FullScreen { display: 1 }, bounds, &windows).unwrap();
    let (canvas, owner) = full.grab_canvas(1, &plan).unwrap();
    assert_eq!((canvas.width, canvas.height, owner), (1280, 800, None));
    assert!(
        canvas.rgb.chunks(3).any(is_red),
        "the other app shows in a full-screen frame"
    );
    let frame = full.grab(1, &plan).unwrap();
    assert_eq!(&frame.jpeg[..2], &[0xff, 0xd8]);

    // 2b. A hidden app is black in a full-screen frame, and the window over
    //     it (the other app, stacked on top) is not.
    // The target's own fill, #2050c0: GTK's focus rings are blue too.
    let is_blue = |p: &[u8]| p[0].abs_diff(0x20) < 8 && p[1].abs_diff(0x50) < 8 && p[2].abs_diff(0xc0) < 8;
    let count = |rgb: &[u8], f: &dyn Fn(&[u8]) -> bool| rgb.chunks(3).filter(|p| f(p)).count();
    let mut hiding = plan.clone();
    hiding.hide = vec!["FallingFast-Fixture".into()];
    let (hidden, _) = full.grab_canvas(1, &hiding).unwrap();
    let rect = |owner| windows.iter().find(|w| w.owner == owner && w.on_screen).unwrap().rect;
    let (under, over) = (rect(target), rect(other));
    let within = |r: [f64; 4], x: usize, y: usize, m: f64| {
        let (x, y) = (x as f64, y as f64);
        x >= r[0] + m && x < r[0] + r[2] - m && y >= r[1] + m && y < r[1] + r[3] - m
    };
    let (mut shared, mut left) = (0, 0);
    for y in 0..800 {
        for x in 0..1280 {
            let i = (y * 1280 + x) * 3;
            let (was, is) = (&canvas.rgb[i..i + 3], &hidden.rgb[i..i + 3]);
            if within(over, x, y, COVER_MARGIN_PT) {
                assert_eq!(is, was, "the window over it changed at {x},{y}");
                shared += usize::from(within(under, x, y, 0.0));
            } else if within(under, x, y, 0.0) {
                assert_eq!(is, [0, 0, 0], "the hidden app shows at {x},{y}");
                left += 1;
            } else {
                assert_eq!(is, was, "outside the hidden window at {x},{y}");
            }
        }
    }
    assert!(shared > 1000 && left > 1000, "the windows overlap: {under:?} {over:?}");
    assert_eq!(count(&hidden.rgb, &is_blue), 0, "a pixel of the hidden app");
    //     Hidden on top: all of it goes, the one under it stays.
    //     A new capture: the last one keeps the old places black for a moment.
    hiding.hide = vec!["fallingfast-other".into()];
    let mut fresh = X11Capture::new(X11::connect().unwrap(), None).unwrap();
    let (hidden, _) = fresh.grab_canvas(1, &hiding).unwrap();
    assert_eq!(count(&hidden.rgb, &is_red), 0, "a pixel of the hidden app");
    assert!(count(&hidden.rgb, &is_blue) > 1000);

    // 3. Private mode: only the target's own pixels, even where the other
    //    window covers it; black everywhere else.
    let scope = CaptureScope::Private {
        display: 1,
        binding: target,
        name: "fallingfast-fixture".into(),
    };
    let mut private = X11Capture::new(X11::connect().unwrap(), Some(target)).unwrap();
    // The target's window counts only once Damage reports the app redrew it
    // after the redirect; until then there is no Private frame at all.
    let mut seen_unpainted = false;
    wait_for("the target's first paint", || {
        let on = private.windows().iter().any(|w| w.owner == target && w.on_screen);
        seen_unpainted |= !on;
        on
    });
    eprintln!("private: target unpainted on the first listing: {seen_unpainted}");
    let plan = plan_capture(&scope, bounds, &private.windows()).unwrap();
    assert_eq!(plan.windows, Some(1));
    let (canvas, owner) = private.grab_canvas(1, &plan).unwrap();
    assert_eq!(owner, Some(target));
    assert!(
        !canvas.rgb.chunks(3).any(is_red),
        "no pixel of the other app in a Private frame"
    );
    assert_eq!(&canvas.rgb[..3], &[0, 0, 0], "the padding around the window is black");
    assert!(
        canvas.rgb.chunks(3).filter(|p| p[2] > 150 && p[0] < 100).count() > 1000,
        "the target's blue shows"
    );

    // 4. Accessibility: the target only; the password is never listed.
    let mut ax = AtspiAx::new(DbusSource::connect().unwrap(), Box::new(ProcProbe));
    let size = [canvas.width, canvas.height];
    let tree = ax.tree(target, plan.region, size).unwrap();
    let (table, _) = element_table(&tree, target, size);
    let titles: Vec<String> = table.iter().filter_map(|e| e.title.clone()).collect();
    assert!(
        titles.contains(&"Press me".into()) && titles.contains(&"Name".into()),
        "{titles:?}"
    );
    assert!(
        !titles.contains(&"Password".into()),
        "password field listed: {titles:?}"
    );
    let state = |t: &str| {
        let e = table.iter().find(|e| e.title.as_deref() == Some(t));
        e.unwrap_or_else(|| panic!("no {t} in {titles:?}")).value.clone()
    };
    assert_eq!(state("Remember me").as_deref(), Some("checked"));
    assert_eq!(state("Press me"), None, "a plain button has no state");
    let dump = serde_json::to_string(&table).unwrap();
    assert!(!dump.contains("hunter2"), "the password text leaked");

    // 5. Background mode acts through AT-SPI without the pointer.
    let el = |t: &str| table.iter().find(|e| e.title.as_deref() == Some(t)).unwrap().clone();
    assert_eq!(ax.act(target, &el("Press me"), &AxAction::Press), Ok("ax-press"));
    wait_for("the press", || status("FALLINGFAST_FIXTURE_STATUS")["pressed"] == 1);
    assert_eq!(ax.act(target, &el("Name"), &AxAction::Focus), Ok("ax-focus"));
    assert_eq!(
        ax.act(target, &el("Name"), &AxAction::Insert("Ada".into())),
        Ok("ax-insert")
    );
    wait_for("the text", || {
        status("FALLINGFAST_FIXTURE_STATUS")["name"]
            .as_str()
            .unwrap_or("")
            .contains("Ada")
    });
    // Typing over what a field of one line holds, not after it.
    let _ = ax.act(target, &el("Name"), &AxAction::Insert("Bob".into()));
    wait_for("the new text", || status("FALLINGFAST_FIXTURE_STATUS")["name"] == "Bob");
    assert_eq!(
        status("FALLINGFAST_OTHER_STATUS")["pressed"],
        0,
        "the other app was not touched"
    );
    assert_eq!(x.pointer().unwrap(), pointer_before, "the pointer did not move");

    // 6. Esc twice monitor: XInput2 raw events arrive, and XTest (agent)
    //    input is tagged so it never counts as the user's.
    let (mut monitor, tx) = ChannelMonitor::new();
    start_monitor(tx).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let mut xtest = XTestInput::new(X11::connect().unwrap()).unwrap();
    let esc = [
        PlannedEvent::KeyDown { key: "escape".into() },
        PlannedEvent::KeyUp { key: "escape".into() },
    ];
    xtest.post(&esc, Mode::Drive, None).unwrap();
    let mut seen = Vec::new();
    wait_for("the raw Escape", || {
        seen.extend(monitor.drain());
        seen.iter().any(|u| u.kind == UserEventKind::KeyDown { escape: true })
    });
    assert!(
        seen.iter().all(|u| u.tag == EVENT_TAG),
        "XTest input is tagged as the agent's: {seen:?}"
    );

    // 7. The whole client against the real brain (fake model), Private mode.
    if let Ok(python) = std::env::var("FALLINGFAST_PYTHON") {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
        let fixture = PathBuf::from(std::env::var_os("FALLINGFAST_FIXTURE_STATUS").unwrap());
        let data = fixture.parent().unwrap().join("brain");
        std::fs::create_dir_all(&data).unwrap();
        let mut brain = Command::new(python)
            .arg(root.join("clients/scripts/fake_brain.py"))
            .arg("--data-dir")
            .arg(&data)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(brain.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let port = line.trim().strip_prefix("PORT ").unwrap().to_string();
        let real = fallingfast_linux::real_backends(Mode::DryRun, Some("fallingfast-fixture")).unwrap_or_else(|err| {
            let x11 = X11::connect().unwrap().candidates(&ProcProbe);
            let atspi = DbusSource::connect().map(|mut d| d.app_names()).unwrap_or_default();
            panic!("{err}\nX11 candidates: {x11:?}\nAT-SPI apps: {atspi:?}")
        });
        assert_eq!(real.target, Some(target), "--private resolved to the fixture");
        let args = Args {
            brain: format!("ws://127.0.0.1:{port}/v1/session"),
            text: Some("show me a dry run".into()),
            mode: Mode::DryRun,
            private: Some("fallingfast-fixture".into()),
            fake: false,
            seconds: 20,
            yes: false,
        };
        assert!(real.monitor.is_some(), "the XInput2 monitor started");
        let monitor = fallingfast_linux::require_monitor(Mode::DryRun, real.monitor).unwrap();
        let hooks = RunHooks {
            target: real.target.unwrap_or(FAKE_TARGET),
            user_events: fallingfast_linux::user_monitor(monitor),
            // Xvfb: a virtual screen, nothing of this computer.
            consent: None,
            owner_token: None,
        };
        let out = runner::run_with(fallingfast_linux::CLIENT_NAME, &args, real.backends, hooks).unwrap();
        drop(brain.stdin.take());
        let _ = brain.wait();
        assert!(out[0].starts_with("session "), "{out:?}");
        assert!(!out.iter().any(|l| l.contains("timed out")), "{out:?}");
    }
}
