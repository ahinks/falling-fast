//! The other kind of desktop of the assistant's own: a second KWin that
//! renders to memory (`kwin_wayland --virtual`), for computers with KDE and
//! no Xvfb. Wayland apps run on it too.
//!
//! - KWin gets a settings folder of its own, so the user's is neither read
//!   nor written; the apps keep the user's.
//! - Only this KWin is told to let its clients take pictures and send input.
//! - Its Xwayland asks for a secret, as Xvfb does: the listening socket and
//!   the cookie file are made here and handed to KWin, the way
//!   `kwin_wayland_wrapper` does. On its own KWin would let any local user in.
//! - Pictures come from `org.kde.KWin.ScreenShot2`, input from
//!   [`FakeInput`](crate::kwin_input), windows from a KWin script
//!   (`kwin_desk.js`), and elements' places from those windows: a Wayland app
//!   does not know where it is. What is in a popup counts from the popup, and
//!   has a place only when it is certain which popup that is.

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::ops::Range;
use std::os::fd::{AsFd, OwnedFd};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use fallingfast_client_core::backend::{Capture, Frame, TopWindow};
use fallingfast_client_core::privacy::{CapturePlan, ProcessProbe, TargetBinding, WindowInfo};
use fallingfast_client_core::protocol::DisplayInfo;
use zbus::blocking::Connection;
use zbus::zvariant::{Fd, OwnedValue, Value};

use crate::atspi::{NodeInfo, ObjRef, ROLE_ALERT, ROLE_DIALOG, ROLE_FILE_CHOOSER, SheetCell, Source};
use crate::desk::{Desk, Folder, Group, SIZE, tied};
use crate::kwin_input::FakeInput;
use crate::pixels::{self, Canvas, PixelFormat};
use crate::proc::ProcProbe;

const SCRIPT: &str = include_str!("kwin_desk.js");
/// Its Wayland socket, in its own runtime folder.
pub const SOCKET: &str = "wayland-ff";
/// The programs it needs, with where they come from on Arch.
pub const NEEDS: [(&str, &str); 4] = [
    ("kwin_wayland", "kwin"),
    ("Xwayland", "xorg-xwayland"),
    ("dbus-daemon", "dbus"),
    ("setpriv", "util-linux"),
];
/// No animations, no screen corners that open something, and a new window
/// gets the focus.
const KDEGLOBALS: &str = "[KDE]\nAnimationDurationFactor=0\n";
const KWINRC: &str = "[Windows]\nFocusStealingPreventionLevel=0\nElectricBorders=0\n\
    [Plugins]\noverviewEnabled=false\nwindowviewEnabled=false\ntileseditorEnabled=false\n\
    screenedgeEnabled=false\nscreencastEnabled=false\n";
const CALL_WAIT: Duration = Duration::from_secs(5);
/// A window drawn just now is not in the last report yet.
const POLL: Duration = Duration::from_millis(20);

/// Whether this computer has a graphics device to render with: without one
/// KWin draws in software in a way it cannot take pictures of.
pub fn graphics() -> bool {
    fs::read_dir("/dev/dri").is_ok_and(|d| {
        d.flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with("renderD"))
    })
}

/// A window on it, as KWin's script reports it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Window {
    pub id: String,
    pub pid: u32,
    /// Where its content is on the screen: `[x, y, w, h]`.
    pub rect: [i32; 4],
    /// The same with the shadow a window draws around itself.
    pub surface: [i32; 4],
    pub active: bool,
    /// It has the size it is to have, so its place is right.
    pub settled: bool,
    /// The names it can be known by: class, name, desktop file.
    pub classes: Vec<String>,
    pub caption: String,
    /// A menu or another popup, not a window an app can be brought to.
    pub popup: bool,
}

type Windows = Arc<Mutex<Option<Vec<Window>>>>;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The script's lines, one window each (see `kwin_desk.js`).
fn parse(report: &str) -> Vec<Window> {
    let line = |l: &str| {
        let f: Vec<&str> = l.split('\t').collect();
        let [
            id,
            pid,
            x,
            y,
            w,
            h,
            active,
            settled,
            class,
            name,
            file,
            caption,
            sx,
            sy,
            sw,
            sh,
            popup,
        ] = f[..]
        else {
            return None;
        };
        let n = |s: &str| s.parse::<i32>().ok();
        Some(Window {
            id: id.into(),
            pid: pid.parse().ok()?,
            rect: [n(x)?, n(y)?, n(w)?, n(h)?],
            surface: [n(sx)?, n(sy)?, n(sw)?, n(sh)?],
            active: active == "1",
            settled: settled == "1",
            classes: [class, name, file]
                .into_iter()
                .filter(|c| !c.is_empty())
                .map(String::from)
                .collect(),
            caption: caption.into(),
            popup: popup == "1",
        })
    };
    report.lines().filter_map(line).collect()
}

/// What the script calls.
struct Reports(Windows);

#[zbus::interface(name = "org.fallingfast.Desk")]
impl Reports {
    fn report(&self, windows: &str) {
        *lock(&self.0) = Some(parse(windows));
    }
}

/// The number and listening sockets of an X server, claimed as X servers do:
/// a lock file, then the socket by its abstract name and by its path. Clients
/// try the abstract one first, which anyone may take who is there before us.
/// The lock file and the path go when dropped.
pub struct XSocket {
    pub display: u32,
}

impl XSocket {
    const FOLDER: &str = "/tmp/.X11-unix";

    fn claim(numbers: Range<u32>) -> Result<(XSocket, [UnixListener; 2]), String> {
        if !Path::new(Self::FOLDER).exists() {
            use std::os::unix::fs::PermissionsExt;
            fs::create_dir(Self::FOLDER)
                .and_then(|()| fs::set_permissions(Self::FOLDER, fs::Permissions::from_mode(0o1777)))
                .map_err(|err| format!("{}: {err}", Self::FOLDER))?;
        }
        for display in numbers {
            let lock = format!("/tmp/.X{display}-lock");
            let socket = format!("{}/X{display}", Self::FOLDER);
            // Left by one of ours that was killed: its number is free again.
            if stale(&lock) {
                let _ = fs::remove_file(&socket);
                let _ = fs::remove_file(&lock);
            }
            let Ok(mut file) = fs::OpenOptions::new().write(true).create_new(true).open(&lock) else {
                continue;
            };
            let _ = writeln!(file, "{:>10}", std::process::id());
            let abstracted = SocketAddr::from_abstract_name(&socket).and_then(|a| UnixListener::bind_addr(&a));
            match abstracted.and_then(|a| Ok([a, UnixListener::bind(&socket)?])) {
                Ok(listeners) => return Ok((XSocket { display }, listeners)),
                Err(_) => {
                    let _ = fs::remove_file(&lock);
                }
            }
        }
        Err("no free X display number".into())
    }
}

/// A lock file whose process is gone. The files are the user's own or cannot
/// be removed (`/tmp` is sticky).
fn stale(lock: &str) -> bool {
    fs::read_to_string(lock)
        .ok()
        .and_then(|t| t.trim().parse::<u32>().ok())
        .is_some_and(|pid| !Path::new(&format!("/proc/{pid}")).exists())
}

impl Drop for XSocket {
    fn drop(&mut self) {
        let _ = fs::remove_file(format!("{}/X{}", Self::FOLDER, self.display));
        let _ = fs::remove_file(format!("/tmp/.X{}-lock", self.display));
    }
}

/// How to reach a running one.
#[derive(Clone)]
pub struct Seat {
    pub folder: PathBuf,
    pub display: u32,
    conn: Option<Connection>,
    windows: Windows,
}

impl Seat {
    /// One that is still starting: all a program is told about it is its
    /// X display.
    pub(crate) fn coming(display: u32) -> Seat {
        Seat {
            folder: PathBuf::new(),
            display,
            conn: None,
            windows: Windows::default(),
        }
    }

    fn conn(&self) -> Result<&Connection, String> {
        self.conn.as_ref().ok_or_else(|| "its desktop is not up".into())
    }

    pub fn wayland(&self) -> PathBuf {
        self.folder.join(SOCKET)
    }

    /// Whether its KWin still answers.
    pub fn alive(&self) -> bool {
        UnixStream::connect(self.wayland()).is_ok()
    }

    pub fn windows(&self) -> Vec<Window> {
        self.all().into_iter().filter(|w| !w.popup).collect()
    }

    /// The windows and the popups.
    fn all(&self) -> Vec<Window> {
        lock(&self.windows).clone().unwrap_or_default()
    }

    /// The windows at a point, topmost first: the script reports them in
    /// KWin's order, the lowest first.
    pub fn at(&self, x: i32, y: i32) -> Vec<TopWindow> {
        let holds = |w: &Window| {
            let [left, top, width, height] = w.rect;
            (left..left + width).contains(&x) && (top..top + height).contains(&y)
        };
        self.stack().filter(|w| holds(w)).map(on_top).collect()
    }

    /// The windows and the popups, topmost first.
    fn stack(&self) -> impl Iterator<Item = Window> {
        self.all().into_iter().rev()
    }

    /// The window that has the keyboard.
    pub fn active(&self) -> Option<Window> {
        self.windows().into_iter().find(|w| w.active)
    }

    fn scripting<B>(&self, method: &str, body: &B) -> Result<zbus::Message, String>
    where
        B: serde::Serialize + zbus::zvariant::DynamicType,
    {
        self.conn()?
            .call_method(
                Some("org.kde.KWin"),
                "/Scripting",
                Some("org.kde.kwin.Scripting"),
                method,
                body,
            )
            .map_err(|err| format!("{method}: {err}"))
    }

    /// Load `text` as a script of KWin's and run it.
    fn run(&self, plugin: &str, text: &str) -> Result<(), String> {
        let file = self.folder.join(format!("{plugin}.js"));
        fs::write(&file, text).map_err(|err| err.to_string())?;
        let loaded = self.scripting("loadScript", &(file.to_string_lossy().as_ref(), plugin))?;
        let id: i32 = loaded.body().deserialize().map_err(|err| err.to_string())?;
        if id < 0 {
            return Err("KWin did not load the script".into());
        }
        self.scripting("start", &())?;
        Ok(())
    }

    /// Bring the window to the front.
    pub fn activate(&self, id: &str) -> Result<(), String> {
        if !id.chars().all(|c| c.is_ascii_hexdigit() || "{}-".contains(c)) {
            return Err("not a window id".into());
        }
        let text = format!(
            "for (const w of workspace.stackingOrder) {{ if (String(w.internalId) === \"{id}\") \
             {{ workspace.activeWindow = w; }} }}"
        );
        let done = self.run("fallingfast-activate", &text);
        self.scripting("unloadScript", &("fallingfast-activate",))?;
        done
    }

    /// The screen's pixels now.
    fn screen(&self) -> Result<Canvas, String> {
        let (mut ours, theirs) = UnixStream::pair().map_err(|err| err.to_string())?;
        ours.set_read_timeout(Some(CALL_WAIT)).map_err(|err| err.to_string())?;
        let options: HashMap<&str, Value<'_>> = HashMap::from([("native-resolution", Value::from(true))]);
        let reply = self
            .conn()?
            .call_method(
                Some("org.kde.KWin"),
                "/org/kde/KWin/ScreenShot2",
                Some("org.kde.KWin.ScreenShot2"),
                "CaptureWorkspace",
                &(options, Fd::from(theirs.as_fd())),
            )
            .map_err(|err| format!("KWin's picture: {err}"))?;
        drop(theirs);
        let meta: HashMap<String, OwnedValue> = reply.body().deserialize().map_err(|err| err.to_string())?;
        let number = |k: &str| {
            meta.get(k)
                .and_then(|v| u32::try_from(v.clone()).ok())
                .ok_or_else(|| format!("KWin's picture has no {k}"))
        };
        let (width, height, stride) = (number("width")?, number("height")?, number("stride")? as usize);
        let format = layout(number("format")?)?;
        if width > SIZE[0] || height > SIZE[1] || stride > SIZE[0] as usize * 4 {
            return Err("KWin's picture is larger than its screen".into());
        }
        let mut data = vec![0; stride * height as usize];
        ours.read_exact(&mut data)
            .map_err(|err| format!("KWin's picture: {err}"))?;
        let rgb = pixels::to_rgb(&data, width, height, stride, format)?;
        Ok(Canvas { width, height, rgb })
    }
}

/// The bytes of a `QImage::Format`, the ones KWin renders in.
fn layout(format: u32) -> Result<PixelFormat, String> {
    match format {
        4..=6 => Ok(PixelFormat::BGRX),
        16..=18 => Ok(PixelFormat::RGBX),
        other => Err(format!("KWin's picture has an unknown layout ({other})")),
    }
}

/// Full screen pictures of it (there is no Private mode here).
pub struct KwinCapture(pub Seat);

impl Capture for KwinCapture {
    fn displays(&self) -> Vec<DisplayInfo> {
        vec![Desk::display()]
    }

    fn display_bounds(&self, display: u32) -> Option<[f64; 4]> {
        (display == 1).then(|| [0.0, 0.0, SIZE[0].into(), SIZE[1].into()])
    }

    fn windows(&self) -> Vec<WindowInfo> {
        let window = |w: Window| {
            Some(WindowInfo {
                owner: TargetBinding {
                    pid: w.pid,
                    start_time: ProcProbe.start_time(w.pid)?,
                },
                rect: w.rect.map(f64::from),
                on_screen: true,
            })
        };
        self.0.windows().into_iter().filter_map(window).collect()
    }

    fn grab(&mut self, display: u32, plan: &CapturePlan) -> Result<Frame, String> {
        if display != 1 || plan.keep.is_some() {
            return Err("only the whole screen of this desktop can be pictured".into());
        }
        let canvas = self.0.screen()?.fit_width(pixels::frame_width());
        Ok(Frame {
            jpeg: canvas.jpeg(pixels::JPEG_QUALITY)?,
            width: canvas.width,
            height: canvas.height,
            owner: None,
        })
    }
}

/// The window an AT-SPI top level is: its app's window of that name. A
/// `framed` one (a frame or a dialog) may else be its app's only window, or one
/// of its size. Anything else may be a popup, so only its exact size tells, and
/// only when nothing else of the app has it.
fn matching<'a>(
    windows: &'a [Window],
    pid: u32,
    name: &str,
    size: Option<[i32; 2]>,
    framed: bool,
) -> Option<&'a Window> {
    let theirs = || windows.iter().filter(move |w| w.pid == pid);
    let mine: Vec<&Window> = theirs().filter(|w| !w.popup).collect();
    let sized = |w: &Window| size.is_some_and(|s| [w.rect, w.surface].iter().any(|r| s == [r[2], r[3]]));
    let named: Vec<&&Window> = mine
        .iter()
        .filter(|w| w.caption == name && (framed || !name.is_empty()))
        .collect();
    match (named.as_slice(), mine.as_slice()) {
        ([one], _) => Some(one),
        ([], [one]) if framed => Some(one),
        ([], _) if framed => mine.iter().find(|w| sized(w)).copied(),
        ([], _) => only(theirs().filter(|w| sized(w))),
        _ => named.iter().find(|w| sized(w)).or(named.last()).map(|w| **w),
    }
}

/// The one of them, when there is exactly one.
fn only<T>(mut all: impl Iterator<Item = T>) -> Option<T> {
    let one = all.next()?;
    all.next().is_none().then_some(one)
}

/// The corner of the popup that an element of a menu is in: what it says
/// counts from the popup's own corner, and it spans the popup's width inside
/// the shadow. None when no popup of the app fits, or several do.
fn popup_corner(windows: &[Window], pid: u32, own: Option<[i32; 4]>) -> Option<[i32; 2]> {
    let [x, y, w, h] = own?;
    let fits = |p: &&Window| {
        let [left, top] = [p.rect[0] - p.surface[0], p.rect[1] - p.surface[1]];
        p.popup && p.pid == pid && x == left && w == p.rect[2] && y >= top && y.saturating_add(h) <= top + p.rect[3]
    };
    only(windows.iter().filter(fits)).map(|p| [p.surface[0], p.surface[1]])
}

/// Where the corner is that a window's elements are counted from, `own` being
/// what it says of itself. GTK counts its shadow in: then its size is the
/// surface's. Others count from the window itself.
fn corner(window: &Window, own: Option<[i32; 4]>) -> [i32; 2] {
    let [x, y, w, h] = own.unwrap_or_default();
    let shadowed = [w, h] == [window.surface[2], window.surface[3]] && [w, h] != [window.rect[2], window.rect[3]];
    let from = if shadowed { window.surface } else { window.rect };
    [from[0] - x, from[1] - y]
}

/// AT-SPI's role numbers used here.
const ROLE_APPLICATION: u32 = 75;
const ROLE_FRAME: u32 = 23;
const ROLE_COMBO_BOX: u32 = 11;
const ROLE_LIST: u32 = 31;
const ROLE_MENU: u32 = 33;
const ROLE_MENU_ITEM: u32 = 35;
const ROLE_POPUP_MENU: u32 = 41;
const ROLE_DOCUMENT_WEB: u32 = 95;

/// What an element's extents count from.
#[derive(Debug, Clone, Copy)]
enum From {
    /// This corner on the screen (None: not known).
    Corner(Option<[i32; 2]>),
    /// A web page with this corner: its menus are drawn in it, no popups.
    Page(Option<[i32; 2]>),
    /// A popup of its own: what a menu or a menu item opens.
    Popup,
    /// A combo box with this corner: its list is a popup, the rest is not.
    Combo(Option<[i32; 2]>),
}

/// Elements' places on the screen: what an app says counts from the corner of
/// its own window, and KWin says where that window is.
pub struct Placed<S> {
    inner: S,
    seat: Seat,
    /// What each object's extents count from, as its parent says.
    from: HashMap<ObjRef, From>,
    /// The same for the children of each object read.
    below: HashMap<ObjRef, From>,
}

impl<S: Source> Placed<S> {
    pub fn new(inner: S, seat: Seat) -> Placed<S> {
        Placed {
            inner,
            seat,
            from: HashMap::new(),
            below: HashMap::new(),
        }
    }
}

/// Where to put `own`, extents from the window's corner, with the window's
/// offset. An element of a window that was not found has no place.
fn place(own: Option<[i32; 4]>, offset: Option<[i32; 2]>) -> Option<[i32; 4]> {
    let ([x, y, w, h], [dx, dy]) = (own?, offset?);
    Some([x.saturating_add(dx), y.saturating_add(dy), w, h])
}

fn on_top(w: Window) -> TopWindow {
    TopWindow {
        pid: w.pid,
        title: w.caption,
        rect: w.rect.map(f64::from),
        popup: w.popup,
        ..Default::default()
    }
}

impl<S: Source> Source for Placed<S> {
    fn stack(&mut self, pid: u32) -> Vec<TopWindow> {
        self.seat.stack().filter(|w| w.pid == pid).map(on_top).collect()
    }

    fn apps(&mut self) -> Result<Vec<ObjRef>, String> {
        self.from.clear();
        self.below.clear();
        self.inner.apps()
    }

    fn pid(&mut self, bus: &str) -> Option<u32> {
        self.inner.pid(bus)
    }

    fn info(&mut self, obj: &ObjRef) -> Result<NodeInfo, String> {
        let mut info = self.inner.info(obj)?;
        if info.role == ROLE_APPLICATION {
            return Ok(info);
        }
        let from = self.from.get(obj).copied();
        let own = info.extents;
        let windows = self.seat.all();
        let offset = match from {
            Some(From::Corner(known) | From::Page(known)) => known,
            Some(From::Combo(known)) if ![ROLE_MENU, ROLE_POPUP_MENU, ROLE_LIST].contains(&info.role) => known,
            Some(From::Popup | From::Combo(_)) => self
                .inner
                .pid(&obj.bus)
                .and_then(|pid| popup_corner(&windows, pid, own)),
            // Met without a parent: a window, or a popup an app lists as one.
            None => {
                let framed = matches!(info.role, ROLE_FRAME | ROLE_DIALOG | ROLE_ALERT | ROLE_FILE_CHOOSER);
                self.inner
                    .pid(&obj.bus)
                    .and_then(|pid| matching(&windows, pid, &info.name, own.map(|e| [e[2], e[3]]), framed))
                    .filter(|w| w.settled)
                    .map(|w| corner(w, own))
            }
        };
        let below = match info.role {
            _ if matches!(from, Some(From::Page(_))) => From::Page(offset),
            ROLE_DOCUMENT_WEB => From::Page(offset),
            ROLE_MENU | ROLE_MENU_ITEM => From::Popup,
            ROLE_COMBO_BOX => From::Combo(offset),
            _ => From::Corner(offset),
        };
        self.below.insert(obj.clone(), below);
        info.extents = place(own, offset);
        Ok(info)
    }

    fn children(&mut self, obj: &ObjRef) -> Result<Vec<ObjRef>, String> {
        let children = self.inner.children(obj)?;
        if let Some(below) = self.below.get(obj).copied() {
            self.from.extend(children.iter().map(|c| (c.clone(), below)));
        }
        Ok(children)
    }

    fn sheet(&mut self, obj: &ObjRef) -> Option<Vec<Vec<SheetCell>>> {
        self.inner.sheet(obj)
    }

    fn text(&mut self, obj: &ObjRef, max: i32) -> Option<String> {
        self.inner.text(obj, max)
    }

    fn placeholder(&mut self, obj: &ObjRef) -> Option<String> {
        self.inner.placeholder(obj)
    }

    fn app_name(&mut self, app: &ObjRef) -> Option<String> {
        self.inner.app_name(app)
    }

    fn do_action(&mut self, obj: &ObjRef, preferred: &[&str]) -> Result<(), String> {
        self.inner.do_action(obj, preferred)
    }

    fn stalls(&mut self, obj: &ObjRef) -> bool {
        self.inner.stalls(obj)
    }

    fn grab_focus(&mut self, obj: &ObjRef) -> Result<(), String> {
        self.inner.grab_focus(obj)
    }

    fn unanswered(&self) -> u32 {
        self.inner.unanswered()
    }

    fn shows(&mut self, all: &[ObjRef]) -> bool {
        self.inner.shows(all)
    }

    fn show(&mut self, obj: &ObjRef, focus: bool) -> Result<(), String> {
        self.inner.show(obj, focus)
    }

    fn wants_keys(&mut self, obj: &ObjRef) -> bool {
        self.inner.wants_keys(obj)
    }

    fn cut_text(&mut self, obj: &ObjRef, keep: i32) -> Result<(), String> {
        self.inner.cut_text(obj, keep)
    }

    fn insert_text(&mut self, obj: &ObjRef, text: &str, over: bool) -> Result<(), String> {
        self.inner.insert_text(obj, text, over)
    }
}

/// KWin itself, with a settings folder of its own and `listeners` for its
/// Xwayland. It ends with the thread that starts it.
fn command(folder: &Folder, x: &XSocket, listeners: [UnixListener; 2], bus: &str) -> Result<Command, String> {
    let dir = folder.path();
    for part in ["config", "state", "data"] {
        fs::create_dir(dir.join(part)).map_err(|err| err.to_string())?;
    }
    folder.write("config/kdeglobals", KDEGLOBALS.as_bytes())?;
    folder.write("config/kwinrc", KWINRC.as_bytes())?;
    // Without new privileges: KWin's file capability (realtime priority)
    // would else clear the signal it is to get when its owner dies. The shell
    // moves the sockets from stdin and stdout to where QProcess leaves them
    // alone.
    let mut kwin = Command::new("setpriv");
    kwin.args([
        "--no-new-privs",
        "--",
        "sh",
        "-c",
        "exec 3<&0 4<&1 </dev/null >/dev/null; exec \"$@\"",
        "sh",
    ])
    .args(["kwin_wayland", "--virtual", "--no-lockscreen", "--no-global-shortcuts"])
    .args(["--width", &SIZE[0].to_string(), "--height", &SIZE[1].to_string()])
    .args(["--socket", SOCKET, "--xwayland"])
    .args(["--xwayland-fd", "3", "--xwayland-fd", "4"])
    .args(["--xwayland-display", &format!(":{}", x.display)])
    .arg("--xwayland-xauthority")
    .arg(dir.join("Xauthority"));
    for (name, _) in std::env::vars_os() {
        let name = name.to_string_lossy().into_owned();
        if ["KWIN_", "QT_", "FALLINGFAST_", "WAYLAND_", "DISPLAY", "XAUTHORITY"]
            .iter()
            .any(|p| name.starts_with(p))
        {
            kwin.env_remove(name);
        }
    }
    kwin.env("XDG_RUNTIME_DIR", dir)
        .env("DBUS_SESSION_BUS_ADDRESS", bus)
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .env("XDG_STATE_HOME", dir.join("state"))
        .env("XDG_DATA_HOME", dir.join("data"))
        .env("KWIN_WAYLAND_NO_PERMISSION_CHECKS", "1")
        .env("KWIN_SCREENSHOT_NO_PERMISSION_CHECKS", "1");
    let mut kwin = tied(&kwin);
    let [first, second] = listeners.map(|l| Stdio::from(OwnedFd::from(l)));
    kwin.stdin(first).stdout(second);
    Ok(kwin)
}

/// Start KWin on the bus at `bus` and wait until it reports its windows.
/// The input device returned is to be kept as long as the desktop: a KWin
/// without a screen has no pointer or keyboard until one is there, and an app
/// that started before would miss the first click.
pub(crate) fn start(
    folder: &Folder,
    x: &XSocket,
    listeners: [UnixListener; 2],
    bus: &str,
    deadline: Instant,
) -> Result<(Seat, Group, FakeInput), String> {
    let windows = Windows::default();
    let conn = loop {
        let tried = zbus::blocking::connection::Builder::address(bus)
            .and_then(|b| b.serve_at("/org/fallingfast/Desk", Reports(windows.clone())))
            .and_then(|b| b.method_timeout(CALL_WAIT).build());
        match tried {
            Ok(c) => break c,
            Err(err) if Instant::now() > deadline => return Err(format!("its session bus: {err}")),
            Err(_) => thread::sleep(POLL),
        }
    };
    let mut kwin = command(folder, x, listeners, bus)?;
    let mut group = Group::start(&mut kwin, "kwin_wayland")?;
    let seat = Seat {
        folder: folder.path().to_path_buf(),
        display: x.display,
        conn: Some(conn),
        windows,
    };
    let mut up = |ready: &dyn Fn(&Seat) -> bool| {
        while !ready(&seat) {
            if group.over() || Instant::now() > deadline {
                return Err("KWin did not start for its desktop".to_string());
            }
            thread::sleep(POLL);
        }
        Ok(())
    };
    // The scripting object answers a little after the name is there.
    up(&|s| s.alive() && s.scripting("unloadScript", &("fallingfast-desk",)).is_ok())?;
    let owner = seat.conn()?.unique_name().ok_or("no bus name")?;
    seat.run("fallingfast-desk", &SCRIPT.replacen("@OWNER@", owner, 1))?;
    up(&|s| lock(&s.windows).is_some())?;
    let input = FakeInput::connect(&seat.wayland())?;
    Ok((seat, group, input))
}

/// Claim what has to be there before anything is started on it.
pub(crate) fn claim() -> Result<(XSocket, [UnixListener; 2]), String> {
    // Far from the numbers desktops and Xvfb start at.
    XSocket::claim(60..200)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(pid: u32, caption: &str, rect: [i32; 4]) -> Window {
        Window {
            pid,
            caption: caption.into(),
            rect,
            ..Default::default()
        }
    }

    #[test]
    fn a_report_is_read_line_by_line() {
        let got = parse("{a}\t12\t0\t0\t1280\t800\t1\t0\torg.ff.A\ta\t\tOne two\t0\t0\t1280\t800\t0\nbroken\t1\n");
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].rect, [0, 0, 1280, 800]);
        assert!(got[0].active && !got[0].settled);
        assert_eq!(got[0].classes, ["org.ff.A", "a"]);
        assert_eq!(got[0].caption, "One two");
        assert_eq!(parse(""), vec![]);
    }

    #[test]
    fn a_top_level_is_matched_to_its_apps_window() {
        let windows = [
            window(1, "Main", [0, 0, 1280, 800]),
            window(1, "Save", [400, 200, 480, 300]),
            window(2, "Main", [5, 5, 10, 10]),
        ];
        let found = |pid, name, size| matching(&windows, pid, name, size, true).map(|w| w.rect[0]);
        assert_eq!(found(1, "Save", None), Some(400));
        assert_eq!(found(1, "Other", Some([480, 300])), Some(400));
        assert_eq!(found(2, "Other", None), Some(5), "its only window");
        assert_eq!(found(1, "Other", None), None, "no places rather than wrong ones");
        assert_eq!(found(3, "Main", None), None);
    }

    /// A popup with GTK's shadow around it, its content at `rect`.
    fn popup(rect: [i32; 4]) -> Window {
        let [x, y, w, h] = rect;
        Window {
            popup: true,
            surface: [x - 6, y - 5, w + 12, h + 12],
            ..window(1, "", rect)
        }
    }

    fn main_window() -> Window {
        Window {
            surface: [0, 0, 1280, 800],
            settled: true,
            ..window(1, "Main", [0, 0, 1280, 800])
        }
    }

    #[test]
    fn what_is_not_a_frame_is_matched_by_its_exact_size() {
        let windows = [main_window(), popup([0, 63, 128, 78])];
        let found = |name, size| matching(&windows, 1, name, size, false).map(|w| w.rect[1]);
        assert_eq!(found("", Some([140, 90])), Some(63), "a popup an app lists as a window");
        assert_eq!(found("", Some([142, 64])), None, "not the app's only window");
        assert_eq!(found("", None), None);
        assert_eq!(found("Main", None), Some(0));
    }

    #[test]
    fn a_menu_item_is_in_the_popup_whose_width_it_spans() {
        let windows = [main_window(), popup([0, 63, 128, 78]), popup([126, 115, 132, 26])];
        let at = |own| popup_corner(&windows, 1, Some(own));
        assert_eq!(at([6, 31, 128, 26]), Some([-6, 58]));
        assert_eq!(at([6, 5, 132, 26]), Some([120, 110]));
        assert_eq!(at([6, 5, 90, 26]), None, "spans no popup");
        assert_eq!(at([6, 200, 128, 26]), None, "below it");
        assert_eq!(at([i32::MIN, i32::MIN, 1, 1]), None);
        let twins = [popup([0, 63, 128, 78]), popup([126, 115, 128, 78])];
        assert_eq!(popup_corner(&twins, 1, Some([6, 5, 128, 26])), None, "which one?");
    }

    #[test]
    fn only_what_is_certain_has_a_place_in_a_menu() {
        use crate::atspi::tests::{FakeBus, obj};

        let mut bus = FakeBus::default();
        bus.pids.insert(":1".into(), 1);
        let mut add = |path: &str, role: u32, at: [i32; 4], kids: &[&str]| {
            let kids = kids.iter().map(|k| obj(":1", k)).collect();
            bus.add(obj(":1", path), "any", role, "Main", at, kids, None);
        };
        add("/w", ROLE_FRAME, [0, 0, 1280, 800], &["/file", "/combo", "/page"]);
        add("/file", ROLE_MENU, [0, 37, 40, 26], &["/new", "/odd"]);
        add("/new", ROLE_MENU_ITEM, [6, 5, 128, 26], &[]);
        add("/odd", ROLE_MENU_ITEM, [6, 31, 90, 26], &[]);
        add("/combo", ROLE_COMBO_BOX, [0, 100, 200, 34], &["/entry", "/list"]);
        add("/entry", 79, [0, 100, 170, 34], &[]);
        add("/list", ROLE_MENU, [6, 5, 200, 98], &[]);
        add("/page", ROLE_DOCUMENT_WEB, [0, 200, 1280, 600], &["/webmenu"]);
        add("/webmenu", ROLE_MENU, [10, 240, 90, 200], &["/webitem"]);
        add("/webitem", ROLE_MENU_ITEM, [10, 245, 90, 20], &[]);

        let seat = Seat::coming(0);
        *lock(&seat.windows) = Some(vec![main_window(), popup([0, 63, 128, 78])]);
        assert_eq!(seat.windows().len(), 1, "a popup is no window to open or bring forward");
        let mut placed = Placed::new(bus, seat);
        let mut read = |path: &str| {
            let at = placed.info(&obj(":1", path)).unwrap().extents;
            placed.children(&obj(":1", path)).unwrap();
            at
        };
        assert_eq!(read("/w"), Some([0, 0, 1280, 800]));
        assert_eq!(read("/file"), Some([0, 37, 40, 26]), "the menu bar is in the window");
        assert_eq!(read("/new"), Some([0, 63, 128, 26]), "what it opens is in the popup");
        assert_eq!(read("/odd"), None);
        assert_eq!(read("/combo"), Some([0, 100, 200, 34]));
        assert_eq!(read("/entry"), Some([0, 100, 170, 34]));
        assert_eq!(read("/list"), None, "no popup of that width is reported");
        read("/page");
        read("/webmenu");
        assert_eq!(read("/webitem"), Some([10, 245, 90, 20]), "a page draws its own menus");
    }

    #[test]
    fn a_shadow_counted_in_is_taken_off() {
        let dialog = Window {
            rect: [579, 363, 122, 75],
            surface: [553, 340, 174, 127],
            ..Default::default()
        };
        assert_eq!(corner(&dialog, Some([0, 0, 174, 127])), [553, 340]);
        assert_eq!(corner(&dialog, Some([0, 0, 122, 75])), [579, 363]);
        assert_eq!(corner(&dialog, None), [579, 363]);
    }

    #[test]
    fn places_move_with_the_window() {
        assert_eq!(
            place(Some([10, 20, 30, 40]), Some([400, 200])),
            Some([410, 220, 30, 40])
        );
        assert_eq!(place(Some([10, 20, 30, 40]), None), None);
        assert_eq!(place(None, Some([1, 1])), None);
    }

    #[test]
    fn a_number_whose_abstract_name_is_taken_is_not_claimed() {
        // Numbers of this test's own, far from any server's.
        let first = 10_000 + std::process::id() % 40_000;
        let taken = SocketAddr::from_abstract_name(format!("{}/X{first}", XSocket::FOLDER)).unwrap();
        let _squatter = UnixListener::bind_addr(&taken).unwrap();
        let (x, listeners) = XSocket::claim(first..first + 2).unwrap();
        assert_eq!(x.display, first + 1);
        assert!(!Path::new(&format!("/tmp/.X{first}-lock")).exists());
        assert!(!Path::new(&format!("{}/X{first}", XSocket::FOLDER)).exists());
        let ours = SocketAddr::from_abstract_name(format!("{}/X{}", XSocket::FOLDER, x.display)).unwrap();
        UnixStream::connect_addr(&ours).unwrap();
        drop(listeners);
        assert!(XSocket::claim(first..first + 1).is_err());
    }

    #[test]
    fn only_known_layouts_are_read() {
        assert_eq!(layout(6), Ok(PixelFormat::BGRX));
        assert!(layout(1).is_err());
    }
}
