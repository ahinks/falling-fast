//! A desktop of the assistant's own, the Linux one: an X server without a
//! screen (Xvfb), a window manager (openbox) and a session bus, so ordinary
//! apps run where neither the user's pointer nor their keyboard focus is.
//!
//! - Each assistant has its own, so several work at once and none waits for
//!   the input lease: nothing here can reach the user's display.
//! - The session bus is its own too. Without that, an app that allows one
//!   copy per session (most KDE and GNOME apps) would open its window on the
//!   user's desktop when it already runs there, and file dialogs would show
//!   there as well. Apps that lock their profile instead (browsers, Electron
//!   apps, LibreOffice) are refused while they run elsewhere.
//! - Its runtime folder is its own as well: many programs try the Wayland
//!   socket there when nothing is said, and that is the user's screen.
//! - It is no sandbox: apps run as the user, with the user's files.
//! - It starts when first used and ends with the last handle. Everything on
//!   it is started by one thread through `setpriv --pdeathsig`, so nothing
//!   is left behind when the app that owns it dies.

use std::collections::HashSet;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use fallingfast_client_core::backend::{Accessibility, AxAction, Capture, Input};
use fallingfast_client_core::plan::PlannedEvent;
use fallingfast_client_core::privacy::{AxNode, CaptureScope, ProcessProbe, TargetBinding, plan_capture};
use fallingfast_client_core::protocol::{AxElement, DisplayInfo, Mode};

use crate::atspi_dbus::DbusSource;
use crate::ax::AtspiAx;
use crate::installed::{self, App};
use crate::proc::ProcProbe;
use crate::x11::{Server, X11, X11Capture, XTestInput};

/// Small on purpose: a picture of it is read at full size, so text stays
/// legible and costs few tokens.
pub const SIZE: [u32; 2] = [1280, 800];
/// The programs it needs, with where they come from on Arch.
const NEEDS: [(&str, &str); 4] = [
    ("Xvfb", "xorg-server-xvfb"),
    ("openbox", "openbox"),
    ("dbus-daemon", "dbus"),
    ("setpriv", "util-linux"),
];
const START_WAIT: Duration = Duration::from_secs(10);
/// How long `open` waits for the app's window. A slow start goes on after
/// that; the next picture shows it.
const WINDOW_WAIT: Duration = Duration::from_secs(8);
/// A program that ended without a window gets this long for one another
/// program shows on its behalf.
const HANDED_ON: Duration = Duration::from_millis(1500);
const POLL: Duration = Duration::from_millis(50);

/// One window at a time fills the desktop; dialogs float above it. No menus
/// and no shortcuts but the two every desktop has.
const OPENBOX: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<openbox_config xmlns="http://openbox.org/3.4/rc">
  <focus><focusNew>yes</focusNew><followMouse>no</followMouse><raiseOnFocus>yes</raiseOnFocus></focus>
  <placement><policy>Smart</policy><center>yes</center></placement>
  <desktops><number>1</number><popupTime>0</popupTime></desktops>
  <keyboard>
    <keybind key="A-F4"><action name="Close"/></keybind>
    <keybind key="A-Tab"><action name="NextWindow"/></keybind>
  </keyboard>
  <mouse>
    <context name="Client">
      <mousebind button="Left" action="Press"><action name="Focus"/><action name="Raise"/></mousebind>
      <mousebind button="Right" action="Press"><action name="Focus"/><action name="Raise"/></mousebind>
    </context>
    <context name="Titlebar">
      <mousebind button="Left" action="Drag"><action name="Move"/></mousebind>
    </context>
    <context name="Close">
      <mousebind button="Left" action="Click"><action name="Close"/></mousebind>
    </context>
  </mouse>
  <applications>
    <application type="normal"><decor>no</decor><maximized>yes</maximized></application>
  </applications>
</openbox_config>
"#;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn on_path(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(program).is_file()))
}

/// Whether this computer can have one; else what to install, by the names
/// Arch and CachyOS use.
pub fn available() -> Result<(), String> {
    let missing: Vec<&str> = NEEDS.iter().filter(|(p, _)| !on_path(p)).map(|(_, pkg)| *pkg).collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!("A desktop of its own needs {}.", missing.join(" and ")))
    }
}

/// What is known about it while it runs.
struct Up {
    server: Server,
    bus: String,
    /// Ends the thread that owns every process, and with it all of them.
    keeper: Sender<Ask>,
    thread: thread::JoinHandle<()>,
}

enum Ask {
    Start(Box<Command>, Sender<Result<Started, String>>),
}

/// An app that was started: its process group, and whether its own process
/// has ended.
#[derive(Clone)]
struct Started {
    group: u32,
    ended: Arc<AtomicBool>,
}

impl Started {
    /// Nothing of it runs any more (a launcher may end before its app).
    fn gone(&self) -> bool {
        self.ended.load(Ordering::SeqCst) && !signal(self.group, "-0")
    }
}

/// Send `signal` to a process group; whether it reached anyone.
fn signal(group: u32, signal: &str) -> bool {
    Command::new("kill")
        .args([signal, "--", &format!("-{group}")])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// The desktop. It is there from the first capture, click or `open`.
#[derive(Default)]
pub struct Desk {
    up: Mutex<Option<Up>>,
}

impl Desk {
    pub fn new() -> Arc<Desk> {
        Arc::default()
    }

    /// Its one display, known before it starts.
    pub fn display() -> DisplayInfo {
        DisplayInfo {
            id: 1,
            width_pt: SIZE[0].into(),
            height_pt: SIZE[1].into(),
            scale: 1.0,
            origin: [0.0, 0.0],
        }
    }

    /// A connection to it, starting it when it does not run (or died).
    fn connect(&self) -> Result<(X11, Server, String), String> {
        let mut up = lock(&self.up);
        if let Some(u) = up.as_ref()
            && let Ok(x) = X11::open(&u.server)
        {
            return Ok((x, u.server.clone(), u.bus.clone()));
        }
        *up = None; // whatever is left of a dead one goes first
        let started = start()?;
        let x = X11::open(&started.server)?;
        let (server, bus) = (started.server.clone(), started.bus.clone());
        *up = Some(started);
        Ok((x, server, bus))
    }

    /// A connection to it only if it runs.
    fn look(&self) -> Option<X11> {
        let server = lock(&self.up).as_ref().map(|u| u.server.clone())?;
        X11::open(&server).ok()
    }

    /// Which start of it runs now: a connection to another one is dead.
    fn current(&self) -> Option<[u8; 16]> {
        lock(&self.up).as_ref().map(|u| u.server.cookie)
    }

    pub fn running(&self) -> bool {
        lock(&self.up).is_some()
    }

    /// Close it with every app on it.
    pub fn close(&self) {
        *lock(&self.up) = None;
    }

    /// Close it and wait until everything on it is gone (about a second at
    /// most, for apps that need asking twice).
    pub fn close_and_wait(&self) {
        let up = lock(&self.up).take();
        if let Some(Up { keeper, thread, .. }) = up {
            drop(keeper);
            let _ = thread.join();
        }
    }

    /// What it shows now, as a JPEG; None while it does not run.
    pub fn picture(&self) -> Option<Vec<u8>> {
        let mut capture = X11Capture::new(self.look()?, None).ok()?;
        let plan = plan_capture(
            &CaptureScope::FullScreen { display: 1 },
            capture.display_bounds(1)?,
            &[],
        )
        .ok()?;
        capture.grab(1, &plan).ok().map(|f| f.jpeg)
    }

    pub fn capture(&self) -> Result<Box<dyn Capture>, String> {
        Ok(Box::new(X11Capture::new(self.connect()?.0, None)?))
    }

    /// Bring `name` to the front, starting it when it has no window here.
    /// Returns the app's name.
    pub fn open(&self, name: &str) -> Result<String, String> {
        let env = |k: &str| std::env::var(k).ok();
        let apps = installed::list(&installed::folders(&env), &installed::languages(&env));
        let app = installed::find(name, &apps).ok_or("open_not_found")?;
        self.start(app)
    }

    fn start(&self, app: &App) -> Result<String, String> {
        let (x, server, bus) = self.connect()?;
        let windows = || x.list().into_iter().filter(|w| w.viewable);
        if let Some(w) = windows().find(|w| x.classes(w.id).iter().any(|c| app.owns_class(c))) {
            x.activate(w.id)?;
            return Ok(app.name.clone());
        }
        let display = format!(":{}", server.display);
        if installed::taken(app, &installed::running(), &display) {
            return Err("open_in_use".into());
        }
        let before: HashSet<u32> = windows().map(|w| w.id).collect();
        let mut cmd = Command::new(&app.command[0]);
        // Chromium lists no controls without it, whatever the variables say.
        if installed::chromium(&app.command[0], &std::env::var_os("PATH").unwrap_or_default()) {
            cmd.arg("--force-renderer-accessibility");
        }
        cmd.args(&app.command[1..]);
        dress(&mut cmd, &server, &bus);
        if let Some(home) = std::env::var_os("HOME") {
            cmd.current_dir(home);
        }
        let started = self.spawn(cmd)?;
        let (deadline, mut gone) = (Instant::now() + WINDOW_WAIT, None::<Instant>);
        while Instant::now() < deadline {
            if windows().any(|w| !before.contains(&w.id)) {
                return Ok(app.name.clone());
            }
            if gone.is_none() && started.gone() {
                gone = Some(Instant::now());
            }
            if gone.is_some_and(|at| at.elapsed() > HANDED_ON) {
                return Err("open_no_window".into());
            }
            thread::sleep(POLL);
        }
        Ok(app.name.clone())
    }

    /// Have the keeper start `cmd`; the answer says later that it ended.
    fn spawn(&self, cmd: Command) -> Result<Started, String> {
        let (tx, rx) = channel();
        lock(&self.up)
            .as_ref()
            .and_then(|u| u.keeper.send(Ask::Start(Box::new(cmd), tx)).ok())
            .ok_or("its desktop has ended")?;
        rx.recv().map_err(|_| "its desktop has ended")?
    }

    /// The app in front, with the name its windows carry.
    fn front(x: &X11) -> Option<(TargetBinding, String)> {
        let w = x.active()?;
        let pid = w.pid?;
        let start_time = ProcProbe.start_time(pid)?;
        Some((TargetBinding { pid, start_time }, x.classes(w.id).pop()?))
    }
}

/// The variables a program needs to be on this desktop and no other. What
/// ties the parent to the user's own session goes; toolkits are told to use
/// X11 and to show their controls to accessibility from the start.
fn dress(cmd: &mut Command, server: &Server, bus: &str) {
    for gone in [
        "WAYLAND_DISPLAY",
        "WAYLAND_SOCKET",
        "XDG_ACTIVATION_TOKEN",
        "DESKTOP_STARTUP_ID",
        "SESSION_MANAGER",
        "AT_SPI_BUS_ADDRESS",
        "DBUS_STARTER_ADDRESS",
        "DBUS_STARTER_BUS_TYPE",
        "NOTIFY_SOCKET",
    ] {
        cmd.env_remove(gone);
    }
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("FALLINGFAST_") {
            cmd.env_remove(name); // the brain's token and test switches are not for apps
        }
    }
    let folder = bus_folder(bus);
    cmd.env("DISPLAY", format!(":{}", server.display))
        .env("XAUTHORITY", folder.join("Xauthority"))
        .env("XDG_RUNTIME_DIR", folder)
        .env("DBUS_SESSION_BUS_ADDRESS", bus);
    for (name, value) in [
        ("XDG_SESSION_TYPE", "x11"),
        ("GDK_BACKEND", "x11"),
        ("QT_QPA_PLATFORM", "xcb"),
        ("SDL_VIDEODRIVER", "x11"),
        ("MOZ_ENABLE_WAYLAND", "0"),
        ("ELECTRON_OZONE_PLATFORM_HINT", "x11"),
        ("NO_AT_BRIDGE", "0"),
        ("GTK_A11Y", "atspi"),
        ("GNOME_ACCESSIBILITY", "1"),
        ("ACCESSIBILITY_ENABLED", "1"),
        ("QT_ACCESSIBILITY", "1"),
        ("QT_LINUX_ACCESSIBILITY_ALWAYS_ON", "1"),
    ] {
        cmd.env(name, value);
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
}

fn bus_folder(bus: &str) -> &Path {
    let path = bus.trim_start_matches("unix:path=");
    Path::new(path).parent().unwrap_or(Path::new("/"))
}

/// A folder only the user can read, gone when dropped. Programs have it as
/// their runtime folder, with the sound sockets of the real one.
struct Folder(PathBuf);

/// The runtime folder, when sockets in a folder of ours in it still have a
/// path the kernel takes (107 bytes).
fn short(runtime: Option<&Path>) -> Option<&Path> {
    runtime.filter(|r| r.as_os_str().len() <= 60)
}

/// Remove `dir`, never what is mounted in it: a document portal shows the
/// user's real files there.
fn clear(dir: &Path) {
    let _ = Command::new("rm")
        .args(["-rf", "--one-file-system", "--"])
        .arg(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

impl Folder {
    fn new() -> Result<Folder, String> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
        let base = short(runtime.as_deref()).map_or_else(std::env::temp_dir, Path::to_path_buf);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = base.join(format!("fallingfast-desk-{}-{n}", std::process::id()));
        if dir.exists() {
            clear(&dir); // from a process that had our number before
        }
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .map_err(|err| format!("{}: {err}", dir.display()))?;
        for sound in ["pipewire-0", "pulse"] {
            if let Some(real) = runtime.as_ref().map(|r| r.join(sound)).filter(|p| p.exists()) {
                let _ = std::os::unix::fs::symlink(real, dir.join(sound));
            }
        }
        Ok(Folder(dir))
    }

    fn write(&self, name: &str, data: &[u8]) -> Result<PathBuf, String> {
        let path = self.0.join(name);
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .and_then(|mut f| f.write_all(data))
            .map_err(|err| format!("{}: {err}", path.display()))?;
        Ok(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        clear(&self.0);
    }
}

/// An Xauthority entry for any address and display (FamilyWild).
fn xauthority(cookie: &[u8; 16]) -> Vec<u8> {
    let mut out = vec![0xff, 0xff, 0, 0, 0, 0];
    for part in [&b"MIT-MAGIC-COOKIE-1"[..], cookie] {
        out.extend((part.len() as u16).to_be_bytes());
        out.extend(part);
    }
    out
}

fn random() -> Result<[u8; 16], String> {
    let mut out = [0; 16];
    fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut out))
        .map_err(|err| format!("/dev/urandom: {err}"))?;
    Ok(out)
}

/// `cmd` so that it ends with the thread that starts it, in a process group
/// of its own (its helpers are stopped with it).
fn tied(cmd: &Command) -> Command {
    let mut out = Command::new("setpriv");
    out.args(["--pdeathsig", "TERM", "--"])
        .arg(cmd.get_program())
        .args(cmd.get_args());
    for (name, value) in cmd.get_envs() {
        match value {
            Some(v) => out.env(name, v),
            None => out.env_remove(name),
        };
    }
    if let Some(dir) = cmd.get_current_dir() {
        out.current_dir(dir);
    }
    out.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    out.process_group(0);
    out
}

/// A started program with its process group, stopped when dropped.
struct Group {
    child: Child,
    started: Started,
}

impl Group {
    fn start(cmd: &mut Command, what: &str) -> Result<Group, String> {
        let child = cmd.spawn().map_err(|err| format!("{what}: {err}"))?;
        let started = Started {
            group: child.id(),
            ended: Arc::default(),
        };
        Ok(Group { child, started })
    }

    /// Whether it ended (reaping it then).
    fn over(&mut self) -> bool {
        if !self.started.ended.load(Ordering::SeqCst) && matches!(self.child.try_wait(), Ok(Some(_))) {
            self.started.ended.store(true, Ordering::SeqCst);
        }
        self.started.ended.load(Ordering::SeqCst)
    }
}

/// Ask groups to end, and make them when they have not after `patience`.
fn stop(groups: &mut [Group], patience: Duration) {
    for g in groups.iter() {
        signal(g.started.group, "-TERM");
    }
    let deadline = Instant::now() + patience;
    // Every one is asked, so each is reaped.
    while Instant::now() < deadline && groups.iter_mut().filter_map(|g| (!g.over()).then_some(())).count() > 0 {
        thread::sleep(POLL);
    }
    for g in groups {
        signal(g.started.group, "-KILL");
        let _ = g.child.wait();
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        // Asked first: Xvfb takes its socket and lock file with it.
        stop(std::slice::from_mut(self), Duration::from_millis(500));
    }
}

/// Start all of it on a thread that keeps it, and wait until it can be used.
fn start() -> Result<Up, String> {
    available()?;
    let (asks, inbox) = channel();
    let (ready, up) = channel();
    let thread = thread::Builder::new()
        .name("own desktop".into())
        .spawn(move || keep(&ready, &inbox))
        .map_err(|err| err.to_string())?;
    let (server, bus) = up.recv().map_err(|_| "its desktop did not start")??;
    Ok(Up {
        server,
        bus,
        keeper: asks,
        thread,
    })
}

type Ready = Sender<Result<(Server, String), String>>;

/// Owns every process of one desktop until the last `Up` is gone.
fn keep(ready: &Ready, inbox: &Receiver<Ask>) {
    // Dropped in reverse: the apps, the window manager, the bus, the X
    // server, the folder.
    let folder = match Folder::new() {
        Ok(f) => f,
        Err(err) => return drop(ready.send(Err(err))),
    };
    let base = match base(&folder) {
        Ok(b) => b,
        Err(err) => return drop(ready.send(Err(err))),
    };
    if ready.send(Ok((base.server.clone(), base.bus.clone()))).is_err() {
        return;
    }
    let mut apps: Vec<Group> = Vec::new();
    loop {
        // Also a moment to reap what ended.
        match inbox.recv_timeout(Duration::from_millis(250)) {
            Ok(Ask::Start(cmd, reply)) => {
                let started = Group::start(&mut tied(&cmd), &cmd.get_program().to_string_lossy());
                let _ = reply.send(started.map(|g| {
                    let started = g.started.clone();
                    apps.push(g);
                    started
                }));
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        // What ended stays listed: helpers it left are stopped with the rest.
        for app in &mut apps {
            app.over();
        }
    }
    // Apps may save their state before the display goes.
    stop(&mut apps, Duration::from_millis(800));
    apps.clear();
    drop(base);
    drop(folder);
}

struct Base {
    server: Server,
    bus: String,
    _wm: Group,
    _bus: Group,
    _x: Group,
}

fn base(folder: &Folder) -> Result<Base, String> {
    let deadline = Instant::now() + START_WAIT;
    let cookie = random()?;
    let auth = folder.write("Xauthority", &xauthority(&cookie))?;
    let rc = folder.write("openbox.xml", OPENBOX.as_bytes())?;
    let mut xvfb = Command::new("Xvfb");
    let screen = format!("{}x{}x24", SIZE[0], SIZE[1]);
    xvfb.args([
        "-displayfd",
        "1",
        "-screen",
        "0",
        &screen,
        "-nolisten",
        "tcp",
        "-noreset",
        "-auth",
    ]);
    xvfb.arg(&auth);
    let mut x = Group::start(tied(&xvfb).stdout(Stdio::piped()), "Xvfb")?;
    let display = number(x.child.stdout.take(), deadline)?;
    let server = Server { display, cookie };
    let socket = folder.0.join("bus");
    let bus = format!("unix:path={}", socket.display());
    let mut daemon = Command::new("dbus-daemon");
    daemon.args(["--session", "--nofork", "--nopidfile", "--nosyslog"]);
    daemon.arg(format!("--address={bus}"));
    dress(&mut daemon, &server, &bus); // what it starts is on this desktop too
    let bus_daemon = Group::start(&mut tied(&daemon), "dbus-daemon")?;
    let mut wm = Command::new("openbox");
    wm.arg("--config-file").arg(rc).arg("--sm-disable");
    dress(&mut wm, &server, &bus);
    let wm = Group::start(&mut tied(&wm), "openbox")?;
    let probe = X11::open(&server)?;
    while !(probe.managed() && socket.exists()) {
        if Instant::now() > deadline {
            let what = if socket.exists() {
                "window manager"
            } else {
                "session bus"
            };
            return Err(format!("the {what} of its desktop did not start in time"));
        }
        thread::sleep(Duration::from_millis(20));
    }
    Ok(Base {
        server,
        bus,
        _wm: wm,
        _bus: bus_daemon,
        _x: x,
    })
}

/// The display number Xvfb writes once it takes connections.
fn number(out: Option<std::process::ChildStdout>, deadline: Instant) -> Result<u32, String> {
    let (tx, rx) = channel();
    let out = out.ok_or("Xvfb has no output")?;
    thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(out).read_line(&mut line);
        let _ = tx.send(line);
    });
    rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .ok()
        .and_then(|l| l.trim().parse().ok())
        .ok_or_else(|| "Xvfb did not start".into())
}

/// A pointer and a keyboard on the desktop, and `open`.
pub struct DeskInput {
    desk: Arc<Desk>,
    hid: Option<([u8; 16], XTestInput)>,
}

impl DeskInput {
    pub fn new(desk: Arc<Desk>) -> DeskInput {
        DeskInput { desk, hid: None }
    }
}

impl Input for DeskInput {
    fn name(&self) -> &'static str {
        "own-desktop"
    }

    /// Every event goes to the desktop's own server, whose pointer and
    /// focus are nobody else's.
    fn post(
        &mut self,
        events: &[PlannedEvent],
        mode: Mode,
        _target: Option<TargetBinding>,
    ) -> Result<&'static str, String> {
        if mode != Mode::Background {
            return Err("bad_command: only Background has a desktop of its own".into());
        }
        if self.hid.as_ref().is_none_or(|(of, _)| Some(*of) != self.desk.current()) {
            let (x, server, _) = self.desk.connect()?;
            self.hid = Some((server.cookie, XTestInput::new(x)?));
        }
        let (_, hid) = self.hid.as_mut().ok_or("no input")?;
        let done = hid.post(events, Mode::Drive, None);
        if done.is_err() && self.desk.look().is_none() {
            self.hid = None; // it died; the next post starts another
        }
        done
    }

    fn held(&self) -> Vec<String> {
        self.hid.as_ref().map(|(_, h)| h.held()).unwrap_or_default()
    }

    fn release_all(&mut self) -> Result<Vec<String>, String> {
        self.hid.as_mut().map_or(Ok(Vec::new()), |(_, h)| h.release_all())
    }

    fn let_go(&mut self) -> Result<Vec<String>, String> {
        self.hid.as_mut().map_or(Ok(Vec::new()), |(_, h)| h.let_go())
    }

    fn open(&mut self, name: &str) -> Result<String, String> {
        self.desk.open(name)
    }
}

/// The controls of the app in front of the desktop. A help, never a need:
/// where they cannot be read the picture still shows them.
pub struct DeskAx {
    desk: Arc<Desk>,
    x: Option<([u8; 16], X11)>,
    ax: Option<AtspiAx<DbusSource>>,
}

impl DeskAx {
    pub fn new(desk: Arc<Desk>) -> DeskAx {
        DeskAx {
            desk,
            x: None,
            ax: None,
        }
    }

    fn ax(&mut self) -> Result<&mut AtspiAx<DbusSource>, String> {
        if self.ax.is_none() {
            let bus = lock(&self.desk.up)
                .as_ref()
                .map(|u| u.bus.clone())
                .ok_or("not running")?;
            self.ax = Some(AtspiAx::new(DbusSource::connect_to(&bus)?, Box::new(ProcProbe)));
        }
        self.ax.as_mut().ok_or_else(|| "not running".into())
    }
}

impl Accessibility for DeskAx {
    fn tree(&mut self, target: TargetBinding, region: [f64; 4], frame: [u32; 2]) -> Result<Vec<AxNode>, String> {
        let read = self.ax().and_then(|ax| ax.tree(target, region, frame));
        if read.is_err() {
            self.ax = None;
        }
        Ok(read.unwrap_or_default())
    }

    fn whole_tree(&mut self, target: TargetBinding, region: [f64; 4], frame: [u32; 2]) -> Result<Vec<AxNode>, String> {
        self.ax()?.whole_tree(target, region, frame)
    }

    fn act(&mut self, target: TargetBinding, element: &AxElement, action: &AxAction) -> Result<&'static str, String> {
        self.ax()?.act(target, element, action)
    }

    fn front(&mut self) -> Option<(TargetBinding, String)> {
        let now = self.desk.current()?;
        if self.x.as_ref().is_none_or(|(of, x)| *of != now || !x.managed()) {
            (self.x, self.ax) = (self.desk.look().map(|x| (now, x)), None);
        }
        Desk::front(&self.x.as_ref()?.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_runtime_folder_is_not_used() {
        assert!(short(Some(Path::new("/run/user/1000"))).is_some());
        assert_eq!(short(Some(Path::new(&format!("/home/{}", "a".repeat(60))))), None);
        assert_eq!(short(None), None);
    }

    #[test]
    fn an_xauthority_entry_fits_any_display() {
        let got = xauthority(&[7; 16]);
        assert_eq!(got[..6], [0xff, 0xff, 0, 0, 0, 0], "any address, any number");
        assert_eq!(got[6..8], [0, 18]);
        assert_eq!(&got[8..26], b"MIT-MAGIC-COOKIE-1");
        assert_eq!(got[26..28], [0, 16]);
        assert_eq!(got[28..], [7; 16]);
    }

    #[test]
    fn a_program_gets_this_desktop_and_loses_the_users() {
        let server = Server {
            display: 77,
            cookie: [0; 16],
        };
        let mut cmd = Command::new("app");
        dress(&mut cmd, &server, "unix:path=/run/x/bus");
        let tied = tied(&cmd);
        let env: std::collections::HashMap<_, _> = tied.get_envs().collect();
        let get = |k: &str| {
            env.get(std::ffi::OsStr::new(k))
                .copied()
                .flatten()
                .and_then(|v| v.to_str())
        };
        assert_eq!(get("DISPLAY"), Some(":77"));
        assert_eq!(get("DBUS_SESSION_BUS_ADDRESS"), Some("unix:path=/run/x/bus"));
        assert_eq!(get("XAUTHORITY"), Some("/run/x/Xauthority"));
        assert_eq!(
            get("XDG_RUNTIME_DIR"),
            Some("/run/x"),
            "no Wayland socket of the user's there"
        );
        assert_eq!(env.get(std::ffi::OsStr::new("WAYLAND_DISPLAY")), Some(&None), "removed");
        assert_eq!(tied.get_args().last().and_then(|a| a.to_str()), Some("app"));
    }

    #[test]
    fn nothing_runs_until_it_is_used() {
        let desk = Desk::new();
        assert!(!desk.running());
        assert_eq!(desk.picture(), None);
        assert_eq!(DeskAx::new(desk.clone()).front(), None);
        assert_eq!(DeskInput::new(desk.clone()).let_go(), Ok(Vec::new()));
        desk.close();
        assert!(!desk.running());
    }
}
