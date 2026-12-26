//! A desktop of the assistant's own, the Linux one: an X server without a
//! screen (Xvfb), a window manager (openbox) and a session bus, so ordinary
//! apps run where neither the user's pointer nor their keyboard focus is.
//! On a computer with KWin and no Xvfb it is a second, hidden KWin instead
//! (`kwin_desk`); what follows holds for both.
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

use fallingfast_client_core::backend::{Accessibility, AxAction, Capture, Input, TopWindow};
use fallingfast_client_core::plan::PlannedEvent;
use fallingfast_client_core::privacy::{AxNode, CaptureScope, ProcessProbe, TargetBinding, plan_capture};
use fallingfast_client_core::protocol::{AxElement, DisplayInfo, Mode};

use crate::atspi_dbus::DbusSource;
use crate::ax::AtspiAx;
use crate::input::HidInput;
use crate::installed::{self, App};
use crate::kwin_desk::{self, KwinCapture, Placed, XSocket};
use crate::kwin_input::FakeInput;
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
/// KWin is a much larger program than Xvfb and openbox.
const KWIN_START_WAIT: Duration = Duration::from_secs(30);
/// How long `open` waits for the app's window. A slow start goes on after
/// that; the next picture shows it.
const WINDOW_WAIT: Duration = Duration::from_secs(8);
/// A program that ended without a window gets this long for one another
/// program shows on its behalf.
const HANDED_ON: Duration = Duration::from_millis(1500);
/// How long a window counts as a picture shown while the app loads (the one
/// of LibreOffice), when the app says its own windows are called otherwise.
const LOADING: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(50);
/// KWin has a window before its app has drawn it, and a click in between goes
/// to what is behind.
const DRAWN: Duration = Duration::from_millis(500);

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

/// Which kind of hidden desktop runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Xvfb,
    Kwin,
}

/// Xvfb and openbox when they are there (the longer tested way), else KWin.
/// `forced` is `FALLINGFAST_OWN_DESKTOP` (`xvfb` or `kwin`), for tests. The
/// lists are the packages each way lacks; the message names the shorter one.
fn pick(forced: Option<&str>, xvfb: &[&str], kwin: &[&str]) -> Result<Kind, String> {
    let ways = match forced {
        Some("xvfb") => vec![(Kind::Xvfb, xvfb)],
        Some("kwin") => vec![(Kind::Kwin, kwin)],
        _ => vec![(Kind::Xvfb, xvfb), (Kind::Kwin, kwin)],
    };
    if let Some((kind, _)) = ways.iter().find(|(_, missing)| missing.is_empty()) {
        return Ok(*kind);
    }
    let missing = ways.iter().map(|(_, m)| m).min_by_key(|m| m.len());
    Err(format!(
        "A desktop of its own needs {}.",
        missing.map_or_else(String::new, |m| m.join(" and "))
    ))
}

fn lacking(needs: &[(&str, &'static str)]) -> Vec<&'static str> {
    needs.iter().filter(|(p, _)| !on_path(p)).map(|(_, pkg)| *pkg).collect()
}

/// The kind this computer gets.
pub fn kind() -> Result<Kind, String> {
    let mut kwin = lacking(&kwin_desk::NEEDS);
    if !kwin_desk::graphics() {
        kwin.push("a graphics device (/dev/dri) for KWin");
    }
    let forced = std::env::var("FALLINGFAST_OWN_DESKTOP").ok();
    pick(forced.as_deref(), &lacking(&NEEDS), &kwin)
}

/// Whether this computer can have one; else what to install, by the names
/// Arch and CachyOS use.
pub fn available() -> Result<(), String> {
    kind().map(drop)
}

/// A running desktop, as a program is told about it and as it is reached.
#[derive(Clone)]
enum Seat {
    X(Server),
    Kwin(kwin_desk::Seat),
}

impl Seat {
    /// Its X display, Xvfb's or Xwayland's.
    fn display(&self) -> u32 {
        match self {
            Seat::X(server) => server.display,
            Seat::Kwin(kwin) => kwin.display,
        }
    }

    fn link(&self) -> Result<Link, String> {
        match self {
            Seat::X(server) => Ok(Link::X(Box::new(X11::open(server)?))),
            Seat::Kwin(kwin) if kwin.alive() => Ok(Link::Kwin(kwin.clone())),
            Seat::Kwin(_) => Err("its desktop has ended".into()),
        }
    }
}

/// A connection to a running desktop.
enum Link {
    X(Box<X11>),
    Kwin(kwin_desk::Seat),
}

/// A window there: how to bring it forward and the names it goes by.
struct Win {
    id: String,
    classes: Vec<String>,
}

impl Link {
    fn windows(&self) -> Vec<Win> {
        match self {
            Link::X(x) => x
                .list()
                .into_iter()
                .filter(|w| w.viewable)
                .map(|w| Win {
                    id: w.id.to_string(),
                    classes: x.classes(w.id),
                })
                .collect(),
            Link::Kwin(kwin) => kwin
                .windows()
                .into_iter()
                .map(|w| Win {
                    id: w.id,
                    classes: w.classes,
                })
                .collect(),
        }
    }

    fn activate(&self, id: &str) -> Result<(), String> {
        match self {
            Link::X(x) => x.activate(id.parse().map_err(|_| "not a window id")?),
            Link::Kwin(kwin) => kwin.activate(id),
        }
    }

    /// Whether every window has its place. Xvfb's manager places a window
    /// before it shows it.
    fn settled(&self) -> bool {
        match self {
            Link::X(_) => true,
            Link::Kwin(kwin) => kwin.windows().iter().all(|w| w.settled),
        }
    }

    /// The app in front, with the name its windows carry.
    fn front(&self) -> Option<(TargetBinding, String)> {
        let (pid, name) = match self {
            Link::X(x) => {
                let w = x.active()?;
                (w.pid?, x.classes(w.id).pop()?)
            }
            Link::Kwin(kwin) => {
                let w = kwin.active()?;
                (w.pid, w.classes.into_iter().next()?)
            }
        };
        let start_time = ProcProbe.start_time(pid)?;
        Some((TargetBinding { pid, start_time }, name))
    }

    /// The windows at a point, topmost first. None when that is not certain.
    fn at(&self, x: i32, y: i32) -> Option<Vec<TopWindow>> {
        match self {
            Link::X(x11) => x11.at(x, y),
            Link::Kwin(kwin) => Some(kwin.at(x, y)),
        }
    }

    /// Whether what it was opened to still runs.
    fn alive(&self) -> bool {
        match self {
            Link::X(x) => x.managed(),
            Link::Kwin(kwin) => kwin.alive(),
        }
    }

    fn capture(self) -> Result<Box<dyn Capture>, String> {
        Ok(match self {
            Link::X(x) => Box::new(X11Capture::new(*x, None)?),
            Link::Kwin(kwin) => Box::new(KwinCapture(kwin)),
        })
    }

    fn input(self) -> Result<Box<dyn Input>, String> {
        Ok(match self {
            Link::X(x) => Box::new(XTestInput::new(*x)?),
            Link::Kwin(kwin) => Box::new(HidInput::with(FakeInput::connect(&kwin.wayland())?)),
        })
    }

    fn accessibility(self, bus: &str) -> Result<Box<dyn Accessibility>, String> {
        let source = DbusSource::connect_to(bus)?;
        Ok(match self {
            Link::X(x) => Box::new(AtspiAx::new(source.on(*x), Box::new(ProcProbe)).with_pointer()),
            Link::Kwin(kwin) => {
                let placed = Placed::new(source.window_relative(), kwin);
                Box::new(AtspiAx::new(placed, Box::new(ProcProbe)).with_pointer())
            }
        })
    }
}

/// What is known about it while it runs.
struct Up {
    seat: Seat,
    /// Tells one start from the next.
    id: [u8; 16],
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
    /// When text was last typed, until something waited for it.
    typed: Mutex<Option<Instant>>,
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

    /// Wait until the app has taken in what was typed.
    fn taken_in(&self) {
        let typed = lock(&self.typed).take();
        thread::sleep(pause(typed));
    }

    /// A connection to it, starting it when it does not run (or died).
    fn connect(&self) -> Result<(Link, Seat, [u8; 16], String), String> {
        let mut up = lock(&self.up);
        if let Some(u) = up.as_ref()
            && let Ok(link) = u.seat.link()
        {
            return Ok((link, u.seat.clone(), u.id, u.bus.clone()));
        }
        *up = None; // whatever is left of a dead one goes first
        let started = start()?;
        let link = started.seat.link()?;
        let out = (link, started.seat.clone(), started.id, started.bus.clone());
        *up = Some(started);
        Ok(out)
    }

    /// A connection to it only if it runs.
    fn look(&self) -> Option<Link> {
        let seat = lock(&self.up).as_ref().map(|u| u.seat.clone())?;
        seat.link().ok()
    }

    /// Which start of it runs now: a connection to another one is dead.
    fn current(&self) -> Option<[u8; 16]> {
        lock(&self.up).as_ref().map(|u| u.id)
    }

    /// Whether an X11 window of a hidden KWin has the keyboard.
    fn x11_in_front_on_kwin(&self) -> bool {
        let server = lock(&self.up).as_ref().and_then(|u| match &u.seat {
            Seat::Kwin(kwin) => Some(Server {
                display: kwin.display,
                cookie: u.id,
            }),
            Seat::X(_) => None,
        });
        server.is_some_and(|s| X11::open(&s).is_ok_and(|x| x.active().is_some()))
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
        let mut capture = self.look()?.capture().ok()?;
        let plan = plan_capture(
            &CaptureScope::FullScreen { display: 1 },
            capture.display_bounds(1)?,
            &[],
        )
        .ok()?;
        capture.grab(1, &plan).ok().map(|f| f.jpeg)
    }

    pub fn capture(&self) -> Result<Box<dyn Capture>, String> {
        self.connect()?.0.capture()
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
        let (link, seat, _, bus) = self.connect()?;
        let has = |w: &Win| w.classes.iter().any(|c| app.owns_class(c));
        if let Some(w) = link.windows().iter().find(|w| has(w)) {
            link.activate(&w.id)?;
            return Ok(app.name.clone());
        }
        let display = format!(":{}", seat.display());
        if installed::taken(app, &installed::running(), &display) {
            return Err("open_in_use".into());
        }
        let before: HashSet<String> = link.windows().into_iter().map(|w| w.id).collect();
        let mut cmd = Command::new(&app.command[0]);
        // Chromium lists no controls without it, whatever the variables say.
        if installed::chromium(&app.command[0], &std::env::var_os("PATH").unwrap_or_default()) {
            cmd.arg("--force-renderer-accessibility");
        }
        cmd.args(&app.command[1..]);
        dress(&mut cmd, &seat, &bus);
        if let Some(home) = std::env::var_os("HOME") {
            cmd.current_dir(home);
        }
        let started = self.spawn(cmd)?;
        let (deadline, mut gone) = (Instant::now() + WINDOW_WAIT, None::<Instant>);
        let mut first = None::<Instant>;
        let is_new = |w: &Win| !before.contains(&w.id);
        while Instant::now() < deadline {
            let windows = link.windows();
            if windows.iter().any(is_new) {
                first.get_or_insert_with(Instant::now);
            }
            let its_own = app.wm_class.is_none() || windows.iter().any(|w| is_new(w) && has(w));
            if first.is_some_and(|at| its_own || at.elapsed() > LOADING) && link.settled() {
                if matches!(seat, Seat::Kwin(_)) {
                    thread::sleep(DRAWN);
                }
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
}

/// The variables a program needs to be on this desktop and no other. What
/// ties the parent to the user's own session goes; toolkits are told where to
/// draw and to show their controls to accessibility from the start.
fn dress(cmd: &mut Command, seat: &Seat, bus: &str) {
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
    cmd.env("DISPLAY", format!(":{}", seat.display()))
        .env("XAUTHORITY", folder.join("Xauthority"))
        .env("XDG_RUNTIME_DIR", folder)
        .env("DBUS_SESSION_BUS_ADDRESS", bus);
    // Xvfb has no Wayland; on KWin apps that can, use it.
    let toolkits: &[(&str, &str)] = match seat {
        Seat::X(_) => &[
            ("XDG_SESSION_TYPE", "x11"),
            ("GDK_BACKEND", "x11"),
            ("QT_QPA_PLATFORM", "xcb"),
            ("SDL_VIDEODRIVER", "x11"),
            ("MOZ_ENABLE_WAYLAND", "0"),
            ("ELECTRON_OZONE_PLATFORM_HINT", "x11"),
        ],
        Seat::Kwin(_) => &[
            ("WAYLAND_DISPLAY", kwin_desk::SOCKET),
            ("XDG_SESSION_TYPE", "wayland"),
            ("GDK_BACKEND", "wayland,x11"),
            ("QT_QPA_PLATFORM", "wayland;xcb"),
            ("SDL_VIDEODRIVER", "wayland,x11"),
            ("MOZ_ENABLE_WAYLAND", "1"),
            ("ELECTRON_OZONE_PLATFORM_HINT", "auto"),
        ],
    };
    for (name, value) in toolkits.iter().chain(&[
        ("NO_AT_BRIDGE", "0"),
        ("GTK_A11Y", "atspi"),
        ("GNOME_ACCESSIBILITY", "1"),
        ("ACCESSIBILITY_ENABLED", "1"),
        ("QT_ACCESSIBILITY", "1"),
        ("QT_LINUX_ACCESSIBILITY_ALWAYS_ON", "1"),
    ]) {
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
pub(crate) struct Folder(PathBuf);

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

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }

    pub(crate) fn write(&self, name: &str, data: &[u8]) -> Result<PathBuf, String> {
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
pub(crate) fn tied(cmd: &Command) -> Command {
    tied_by("TERM", cmd)
}

/// An app. When we are killed there is nobody left to ask it twice, and
/// LibreOffice's launcher blocks TERM: it stayed for good.
fn tied_app(cmd: &Command) -> Command {
    tied_by("KILL", cmd)
}

fn tied_by(signal: &str, cmd: &Command) -> Command {
    let mut out = Command::new("setpriv");
    out.args(["--pdeathsig", signal, "--"])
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
pub(crate) struct Group {
    child: Child,
    started: Started,
}

impl Group {
    pub(crate) fn start(cmd: &mut Command, what: &str) -> Result<Group, String> {
        let child = cmd.spawn().map_err(|err| format!("{what}: {err}"))?;
        let started = Started {
            group: child.id(),
            ended: Arc::default(),
        };
        Ok(Group { child, started })
    }

    /// Whether it ended (reaping it then).
    pub(crate) fn over(&mut self) -> bool {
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
    let kind = kind()?;
    let (asks, inbox) = channel();
    let (ready, up) = channel();
    let thread = thread::Builder::new()
        .name("own desktop".into())
        .spawn(move || keep(kind, &ready, &inbox))
        .map_err(|err| err.to_string())?;
    let (seat, id, bus) = up.recv().map_err(|_| "its desktop did not start")??;
    Ok(Up {
        seat,
        id,
        bus,
        keeper: asks,
        thread,
    })
}

type Ready = Sender<Result<(Seat, [u8; 16], String), String>>;

/// Owns every process of one desktop until the last `Up` is gone.
fn keep(kind: Kind, ready: &Ready, inbox: &Receiver<Ask>) {
    // Dropped in reverse: the apps, the window manager, the bus, the X
    // server, the folder.
    let folder = match Folder::new() {
        Ok(f) => f,
        Err(err) => return drop(ready.send(Err(err))),
    };
    let base = match base(kind, &folder) {
        Ok(b) => b,
        Err(err) => return drop(ready.send(Err(err))),
    };
    if ready.send(Ok((base.seat.clone(), base.id, base.bus.clone()))).is_err() {
        return;
    }
    let mut apps: Vec<Group> = Vec::new();
    loop {
        // Also a moment to reap what ended.
        match inbox.recv_timeout(Duration::from_millis(250)) {
            Ok(Ask::Start(cmd, reply)) => {
                let started = Group::start(&mut tied_app(&cmd), &cmd.get_program().to_string_lossy());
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
    seat: Seat,
    id: [u8; 16],
    bus: String,
    /// Dropped in this order: the window manager, the bus, the X server.
    _parts: Vec<Group>,
    /// Xwayland's socket, removed once KWin is gone.
    _socket: Option<XSocket>,
    /// Keeps KWin's pointer and keyboard there.
    _input: Option<FakeInput>,
}

fn base(kind: Kind, folder: &Folder) -> Result<Base, String> {
    let deadline = Instant::now()
        + match kind {
            Kind::Xvfb => START_WAIT,
            Kind::Kwin => KWIN_START_WAIT,
        };
    let cookie = random()?;
    folder.write("Xauthority", &xauthority(&cookie))?;
    match kind {
        Kind::Xvfb => xvfb_base(folder, cookie, deadline),
        Kind::Kwin => kwin_base(folder, cookie, deadline),
    }
}

/// Where the session bus of a desktop listens.
fn bus_address(folder: &Folder) -> (PathBuf, String) {
    let socket = folder.0.join("bus");
    let address = format!("unix:path={}", socket.display());
    (socket, address)
}

/// The session bus, with `dress`'s variables so that what it starts is on
/// this desktop too.
fn bus_daemon(bus: &str, dressing: impl FnOnce(&mut Command)) -> Result<Group, String> {
    let mut daemon = Command::new("dbus-daemon");
    daemon.args(["--session", "--nofork", "--nopidfile", "--nosyslog"]);
    daemon.arg(format!("--address={bus}"));
    dressing(&mut daemon);
    Group::start(&mut tied(&daemon), "dbus-daemon")
}

fn kwin_base(folder: &Folder, id: [u8; 16], deadline: Instant) -> Result<Base, String> {
    let (socket, listeners) = kwin_desk::claim()?;
    let (_, bus) = bus_address(folder);
    let display = socket.display;
    let daemon = bus_daemon(&bus, |d| dress(d, &Seat::Kwin(kwin_desk::Seat::coming(display)), &bus))?;
    let (seat, kwin, input) = kwin_desk::start(folder, &socket, listeners, &bus, deadline)?;
    Ok(Base {
        seat: Seat::Kwin(seat),
        id,
        bus,
        _parts: vec![kwin, daemon],
        _socket: Some(socket),
        _input: Some(input),
    })
}

fn xvfb_base(folder: &Folder, cookie: [u8; 16], deadline: Instant) -> Result<Base, String> {
    let auth = folder.0.join("Xauthority");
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
    let seat = Seat::X(server.clone());
    let (socket, bus) = bus_address(folder);
    let daemon = bus_daemon(&bus, |d| dress(d, &seat, &bus))?;
    let mut wm = Command::new("openbox");
    wm.arg("--config-file").arg(rc).arg("--sm-disable");
    dress(&mut wm, &seat, &bus);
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
        seat,
        id: cookie,
        bus,
        _parts: vec![wm, daemon, x],
        _socket: None,
        _input: None,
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

/// KWin lends a key to a character its layout lacks, and an X11 app on its
/// Xwayland never gets it: better refused than typed with holes.
const X11_TEXT_REFUSAL: &str = "bad_command: this app cannot be typed such characters into; use type #N on its field";

/// Whether text to type has a character the hidden KWin's layout (US) lacks.
fn off_layout(events: &[PlannedEvent]) -> bool {
    events
        .iter()
        .any(|e| matches!(e, PlannedEvent::Unicode { text } if !text.is_ascii()))
}

/// How long after some text the next key, click or press comes: LibreOffice
/// puts typed text aside and a key overtakes it, and a file dialog told to open
/// what was just typed opens the half of it that it has read.
const TAKEN_IN: Duration = Duration::from_millis(400);

/// What is left of `TAKEN_IN`, text having ended at `typed`.
fn pause(typed: Option<Instant>) -> Duration {
    typed.map_or(Duration::ZERO, |at| TAKEN_IN.saturating_sub(at.elapsed()))
}

/// A pointer and a keyboard on the desktop, and `open`.
pub struct DeskInput {
    desk: Arc<Desk>,
    hid: Option<([u8; 16], Box<dyn Input>)>,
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
        if off_layout(events) && self.desk.x11_in_front_on_kwin() {
            return Err(X11_TEXT_REFUSAL.into());
        }
        if self.hid.as_ref().is_none_or(|(of, _)| Some(*of) != self.desk.current()) {
            let (link, _, id, _) = self.desk.connect()?;
            self.hid = Some((id, link.input()?));
        }
        let (_, hid) = self.hid.as_mut().ok_or("no input")?;
        if !matches!(events.first(), Some(PlannedEvent::Unicode { .. })) {
            self.desk.taken_in();
        }
        let done = hid.post(events, Mode::Drive, None);
        if matches!(events.last(), Some(PlannedEvent::Unicode { .. })) {
            *lock(&self.desk.typed) = Some(Instant::now());
        }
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

/// The first of the windows at a point, topmost first. None when another one
/// of its app has its title and size: which of them an element is in is not known.
fn certain(windows: Vec<TopWindow>) -> Option<TopWindow> {
    let (top, below) = windows.split_first()?;
    let twin = |w: &TopWindow| w.pid == top.pid && w.title == top.title && w.rect[2..] == top.rect[2..];
    (!below.iter().any(twin)).then(|| TopWindow {
        alone: below.iter().all(|w| w.pid != top.pid),
        ..top.clone()
    })
}

/// The controls of the app in front of the desktop. A help, never a need:
/// where they cannot be read the picture still shows them.
pub struct DeskAx {
    desk: Arc<Desk>,
    link: Option<([u8; 16], Link)>,
    ax: Option<Box<dyn Accessibility>>,
}

impl DeskAx {
    pub fn new(desk: Arc<Desk>) -> DeskAx {
        DeskAx {
            desk,
            link: None,
            ax: None,
        }
    }

    fn ax(&mut self) -> Result<&mut Box<dyn Accessibility>, String> {
        if self.ax.is_none() {
            let (seat, bus) = lock(&self.desk.up)
                .as_ref()
                .map(|u| (u.seat.clone(), u.bus.clone()))
                .ok_or("not running")?;
            self.ax = Some(seat.link()?.accessibility(&bus)?);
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
        self.desk.taken_in();
        self.ax()?.act(target, element, action)
    }

    fn wants_keys(&mut self, target: TargetBinding, field: &AxElement) -> bool {
        self.ax().is_ok_and(|ax| ax.wants_keys(target, field))
    }

    fn cut_name(&mut self, target: TargetBinding, path: &str) -> bool {
        self.ax().is_ok_and(|ax| ax.cut_name(target, path))
    }

    fn front(&mut self) -> Option<(TargetBinding, String)> {
        let now = self.desk.current()?;
        if self.link.as_ref().is_none_or(|(of, link)| *of != now || !link.alive()) {
            (self.link, self.ax) = (self.desk.look().map(|link| (now, link)), None);
        }
        self.link.as_ref()?.1.front()
    }

    fn window_at(&mut self, x: f64, y: f64) -> Option<TopWindow> {
        certain(self.desk.look()?.at(x as i32, y as i32)?)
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
    fn of_two_windows_that_look_the_same_neither_is_certain() {
        let window = |title: &str, x: f64| TopWindow {
            pid: 1,
            title: title.into(),
            rect: [x, 0.0, 90.0, 60.0],
            popup: false,
            alone: false,
        };
        let (one, two) = (window("One", 0.0), window("Two", 0.0));
        assert_eq!(certain(vec![one.clone(), two]), Some(one.clone()));
        assert!(certain(vec![one.clone()]).unwrap().alone);
        assert_eq!(certain(vec![one, window("One", 5.0)]), None);
        assert_eq!(certain(vec![]), None);
    }

    #[test]
    fn a_press_waits_until_typed_text_is_taken_in() {
        assert_eq!(pause(None), Duration::ZERO);
        assert!(pause(Some(Instant::now())) > TAKEN_IN / 2);
        assert_eq!(pause(Instant::now().checked_sub(TAKEN_IN)), Duration::ZERO);
        // One through accessibility too, and once: nothing is left to wait for.
        let desk = Desk::new();
        *lock(&desk.typed) = Some(Instant::now());
        let (at, mut ax) = (Instant::now(), DeskAx::new(desk.clone()));
        let target = TargetBinding { pid: 1, start_time: 1 };
        let _ = ax.act(target, &AxElement::default(), &AxAction::Press);
        assert!(at.elapsed() > TAKEN_IN / 2 && lock(&desk.typed).is_none());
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
        dress(&mut cmd, &Seat::X(server), "unix:path=/run/x/bus");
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
    fn an_app_that_blocks_term_does_not_outlive_us() {
        // A shell cannot block a signal. Ignoring it is as deaf.
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "trap '' TERM; while :; do sleep 0.1; done"]);
        let started = thread::spawn(move || {
            let child = tied_app(&cmd).spawn().expect("setpriv");
            // Only once it is the app has setpriv asked for the signal.
            let name = format!("/proc/{}/comm", child.id());
            let until = Instant::now() + Duration::from_secs(5);
            while std::fs::read_to_string(&name).is_ok_and(|n| n.trim() != "sh") && Instant::now() < until {
                thread::sleep(Duration::from_millis(5));
            }
            child
        });
        let mut child = started.join().expect("the thread");
        // Its thread has ended, which is what being killed looks like to it.
        let deadline = Instant::now() + Duration::from_secs(5);
        while child.try_wait().expect("wait").is_none() {
            if Instant::now() > deadline {
                let _ = child.kill();
                panic!("still there");
            }
            thread::sleep(POLL);
        }
    }

    #[test]
    fn kwin_is_used_only_where_xvfb_is_not() {
        assert_eq!(pick(None, &[], &[]), Ok(Kind::Xvfb));
        assert_eq!(pick(None, &["openbox"], &[]), Ok(Kind::Kwin));
        assert_eq!(pick(Some("kwin"), &[], &[]), Ok(Kind::Kwin));
        assert!(pick(Some("xvfb"), &["openbox"], &[]).is_err());
        assert_eq!(
            pick(None, &["xorg-server-xvfb", "openbox"], &["xorg-xwayland"]),
            Err("A desktop of its own needs xorg-xwayland.".into())
        );
        assert_eq!(
            pick(None, &["xorg-server-xvfb", "openbox"], &["kwin", "xorg-xwayland"]),
            Err("A desktop of its own needs xorg-server-xvfb and openbox.".into())
        );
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
