//! X11 backends (Linux only): the window list, full-screen capture from the
//! root window, Private-mode capture from the target's own window pixmaps
//! (Composite), XTest input for drive mode and the XInput2 monitor.
//!
//! Never run on real Linux by its author: built and cross-checked from macOS
//! (`cargo check --target x86_64-unknown-linux-gnu`); the Xvfb end-to-end test
//! (`clients/linux/scripts/e2e.sh`) exercises it on a Linux runner.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use fallingfast_client_core::backend::{Capture, Frame, TopWindow};
use fallingfast_client_core::plan::Held;
use fallingfast_client_core::privacy::{
    CapturePlan, HideFilter, ProcessProbe, Stacked, TargetBinding, WindowInfo, is_hidden_app,
};
use fallingfast_client_core::protocol::DisplayInfo;
use x11rb::connection::{Connection, RequestConnection};
use x11rb::errors::ReplyError;
use x11rb::protocol::Event;
use x11rb::protocol::composite::{self, ConnectionExt as _};
use x11rb::protocol::damage::{self, ConnectionExt as _};
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xinput::{self, ConnectionExt as _};
use x11rb::protocol::xkb::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{
    self, AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ConnectionExt as _, EventMask, ImageFormat,
    ImageOrder, MapState, Window, WindowClass,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::{DefaultStream, RustConnection};
use x11rb::wrapper::ConnectionExt as _;

use crate::input::{Hid, HidInput, Op};
use crate::keysyms;
use crate::monitor;
use crate::pixels::{self, Canvas, PixelFormat};
use crate::proc::ProcProbe;
use crate::target::Candidate;
use crate::windows::{self, Owned, PaintTracker, X11Window};

fn e<E: std::fmt::Display>(err: E) -> String {
    format!("x11: {err}")
}

/// A reply about a window that may have closed meanwhile: an error the server
/// gives for it is "gone"; a broken connection stays an error.
fn unless_gone<T>(reply: Result<T, ReplyError>) -> Result<Option<T>, String> {
    match reply {
        Ok(v) => Ok(Some(v)),
        Err(ReplyError::X11Error(_)) => Ok(None),
        Err(err) => Err(e(err)),
    }
}

struct Atoms {
    client_list_stacking: u32,
    client_list: u32,
    wm_pid: u32,
    wm_state: u32,
    wm_state_hidden: u32,
    active_window: u32,
    wm_protocols: u32,
    wm_ping: u32,
    current_desktop: u32,
    wm_desktop: u32,
    opacity: u32,
    opaque_region: u32,
    wm_name: u32,
}

/// An X server that is not the user's: its display number and the secret
/// that opens it.
#[derive(Clone)]
pub struct Server {
    pub display: u32,
    pub cookie: [u8; 16],
}

/// One X connection with what every backend needs from it.
pub struct X11 {
    conn: RustConnection,
    screen: usize,
    root: Window,
    atoms: Atoms,
}

impl X11 {
    pub fn connect() -> Result<X11, String> {
        let (conn, screen) = RustConnection::connect(None).map_err(e)?;
        X11::with(conn, screen)
    }

    /// Connect to `server`, never to the user's display.
    pub fn open(server: &Server) -> Result<X11, String> {
        let path = format!("/tmp/.X11-unix/X{}", server.display);
        let stream = std::os::unix::net::UnixStream::connect(path).map_err(e)?;
        let (stream, _) = DefaultStream::from_unix_stream(stream).map_err(e)?;
        let auth = b"MIT-MAGIC-COOKIE-1".to_vec();
        let conn = RustConnection::connect_to_stream_with_auth_info(stream, 0, auth, server.cookie.to_vec());
        X11::with(conn.map_err(e)?, 0)
    }

    fn with(conn: RustConnection, screen: usize) -> Result<X11, String> {
        let root = conn.setup().roots[screen].root;
        let atom = |name: &[u8]| -> Result<u32, String> {
            Ok(conn.intern_atom(false, name).map_err(e)?.reply().map_err(e)?.atom)
        };
        let atoms = Atoms {
            client_list_stacking: atom(b"_NET_CLIENT_LIST_STACKING")?,
            client_list: atom(b"_NET_CLIENT_LIST")?,
            wm_pid: atom(b"_NET_WM_PID")?,
            wm_state: atom(b"_NET_WM_STATE")?,
            wm_state_hidden: atom(b"_NET_WM_STATE_HIDDEN")?,
            active_window: atom(b"_NET_ACTIVE_WINDOW")?,
            wm_protocols: atom(b"WM_PROTOCOLS")?,
            wm_ping: atom(b"_NET_WM_PING")?,
            current_desktop: atom(b"_NET_CURRENT_DESKTOP")?,
            wm_desktop: atom(b"_NET_WM_DESKTOP")?,
            opacity: atom(b"_NET_WM_WINDOW_OPACITY")?,
            opaque_region: atom(b"_NET_WM_OPAQUE_REGION")?,
            wm_name: atom(b"_NET_WM_NAME")?,
        };
        Ok(X11 {
            conn,
            screen,
            root,
            atoms,
        })
    }

    fn prop32(&self, w: Window, prop: u32, kind: impl Into<u32>, max: u32) -> Vec<u32> {
        self.conn
            .get_property(false, w, prop, kind.into(), 0, max)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().map(|v| v.collect()))
            .unwrap_or_default()
    }

    /// Top-level ancestor (child of the root) of `w`.
    fn frame_of(&self, mut w: Window) -> Option<Window> {
        for _ in 0..32 {
            let tree = self.conn.query_tree(w).ok()?.reply().ok()?;
            if tree.parent == self.root || tree.parent == x11rb::NONE {
                return Some(w);
            }
            w = tree.parent;
        }
        None
    }

    fn describe(&self, id: Window) -> Option<X11Window> {
        let attrs = self.conn.get_window_attributes(id).ok()?.reply().ok()?;
        let geo = self.conn.get_geometry(id).ok()?.reply().ok()?;
        let at = self
            .conn
            .translate_coordinates(id, self.root, 0, 0)
            .ok()?
            .reply()
            .ok()?;
        let frame = self.frame_of(id)?;
        let offset = if frame == id {
            [0, 0]
        } else {
            let o = self.conn.translate_coordinates(id, frame, 0, 0).ok()?.reply().ok()?;
            [o.dst_x as i32, o.dst_y as i32]
        };
        let pid = self
            .prop32(id, self.atoms.wm_pid, AtomEnum::CARDINAL, 1)
            .first()
            .copied();
        let hidden = self
            .prop32(id, self.atoms.wm_state, AtomEnum::ATOM, 64)
            .contains(&self.atoms.wm_state_hidden);
        Some(X11Window {
            id,
            frame,
            pid,
            rect: [at.dst_x as i32, at.dst_y as i32, geo.width as i32, geo.height as i32],
            offset,
            viewable: attrs.map_state == MapState::VIEWABLE,
            hidden,
        })
    }

    /// Managed windows bottom to top (`_NET_CLIENT_LIST_STACKING`, else
    /// `_NET_CLIENT_LIST`), plus override-redirect top-levels (menus,
    /// tooltips) that carry a pid. Without a window manager: the root's
    /// mapped children that carry a pid.
    pub fn list(&self) -> Vec<X11Window> {
        let mut ids = self.prop32(self.root, self.atoms.client_list_stacking, AtomEnum::WINDOW, 4096);
        if ids.is_empty() {
            ids = self.prop32(self.root, self.atoms.client_list, AtomEnum::WINDOW, 4096);
        }
        let managed = !ids.is_empty();
        let children = self
            .conn
            .query_tree(self.root)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|t| t.children)
            .unwrap_or_default();
        let mut seen: HashSet<Window> = ids.iter().copied().collect();
        for c in children {
            if seen.contains(&c) {
                continue;
            }
            let extra = if managed {
                self.conn
                    .get_window_attributes(c)
                    .ok()
                    .and_then(|a| a.reply().ok())
                    .is_some_and(|a| a.override_redirect)
            } else {
                true
            };
            if extra {
                ids.push(c);
                seen.insert(c);
            }
        }
        ids.into_iter()
            .filter_map(|id| self.describe(id))
            .filter(|w| w.pid.is_some())
            .collect()
    }

    /// Every window on the screen as hiding sees it, topmost first, from the
    /// server's own stacking order. Any failure to read it is an error.
    pub fn stacked(&self, hide: &[String]) -> Result<Vec<Stacked>, String> {
        let tree = self.conn.query_tree(self.root).map_err(e)?.reply().map_err(e)?;
        let desktop = self
            .prop32(self.root, self.atoms.current_desktop, AtomEnum::CARDINAL, 1)
            .first()
            .copied();
        let mut out = Vec::new();
        for top in tree.children.into_iter().rev() {
            if let Some(window) = self.top_window(top, hide, desktop)? {
                out.push(window);
            }
        }
        Ok(out)
    }

    /// One child of the root: None when nothing of it shows.
    fn top_window(&self, top: Window, hide: &[String], desktop: Option<u32>) -> Result<Option<Stacked>, String> {
        let Some(attrs) = unless_gone(self.conn.get_window_attributes(top).map_err(e)?.reply())? else {
            return Ok(None);
        };
        if attrs.map_state != MapState::VIEWABLE || attrs.class == WindowClass::INPUT_ONLY {
            return Ok(None);
        }
        let Some(geo) = unless_gone(self.conn.get_geometry(top).map_err(e)?.reply())? else {
            return Ok(None);
        };
        // The window and what a window manager or toolkit put inside it: the
        // names of all of them, and the first that says whose it is.
        let mut names = Vec::new();
        let mut client: Option<Window> = None;
        let mut queue = vec![(top, 0)];
        let mut next = 0;
        while let Some(&(w, depth)) = queue.get(next) {
            next += 1;
            let pid = self
                .prop32(w, self.atoms.wm_pid, AtomEnum::CARDINAL, 1)
                .first()
                .copied();
            let classes = self.classes(w);
            if client.is_none() && (pid.is_some() || !classes.is_empty()) {
                client = Some(w);
            }
            if let Some(pid) = pid {
                names.extend(crate::proc::names(pid));
            }
            names.extend(classes);
            if depth < 3
                && queue.len() < 64
                && let Some(tree) = unless_gone(self.conn.query_tree(w).map_err(e)?.reply())?
            {
                queue.extend(tree.children.into_iter().map(|c| (c, depth + 1)));
            }
        }
        let first = |w: Window, atom: u32, kind: AtomEnum| self.prop32(w, atom, kind, 1).first().copied();
        if let Some(c) = client
            && self
                .prop32(c, self.atoms.wm_state, AtomEnum::ATOM, 64)
                .contains(&self.atoms.wm_state_hidden)
        {
            return Ok(None); // minimized, kept mapped for its preview
        }
        let border = 2.0 * geo.border_width as f64;
        let rect = [
            geo.x as f64,
            geo.y as f64,
            geo.width as f64 + border,
            geo.height as f64 + border,
        ];
        if is_hidden_app(&names, hide) {
            return Ok(Some(Stacked {
                rect,
                hidden: true,
                covers: Vec::new(),
            }));
        }
        let mut covers = Vec::new();
        if let Some(c) = client
            && first(c, self.atoms.wm_desktop, AtomEnum::CARDINAL)
                .is_none_or(|d| d == u32::MAX || desktop.is_none_or(|now| d == now))
            && let Some(inner) = unless_gone(self.conn.get_geometry(c).map_err(e)?.reply())?
            && let Some(at) = unless_gone(self.conn.translate_coordinates(c, self.root, 0, 0).map_err(e)?.reply())?
        {
            let area = [
                at.dst_x as f64,
                at.dst_y as f64,
                inner.width as f64,
                inner.height as f64,
            ];
            let opacity = first(c, self.atoms.opacity, AtomEnum::CARDINAL)
                .or_else(|| first(top, self.atoms.opacity, AtomEnum::CARDINAL));
            let opaque = self.prop32(c, self.atoms.opaque_region, AtomEnum::CARDINAL, 1024);
            covers = windows::covers(area, inner.depth, opacity, &opaque, attrs.override_redirect);
        }
        Ok(Some(Stacked {
            rect,
            hidden: false,
            covers,
        }))
    }

    /// Monitors from RandR, primary first; the whole screen without RandR.
    pub fn monitors(&self) -> Vec<[f64; 4]> {
        let mut out: Vec<(bool, [f64; 4])> = self
            .conn
            .randr_get_monitors(self.root, true)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| {
                r.monitors
                    .iter()
                    .map(|m| (m.primary, [m.x as f64, m.y as f64, m.width as f64, m.height as f64]))
                    .collect()
            })
            .unwrap_or_default();
        out.sort_by_key(|(primary, _)| !*primary);
        if out.is_empty() {
            let s = &self.conn.setup().roots[self.screen];
            out.push((true, [0.0, 0.0, s.width_in_pixels as f64, s.height_in_pixels as f64]));
        }
        out.into_iter().map(|(_, r)| r).collect()
    }

    /// Both parts of a window's WM_CLASS.
    pub fn classes(&self, w: Window) -> Vec<String> {
        self.conn
            .get_property(false, w, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 256)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.value)
            .unwrap_or_default()
            .split(|b| *b == 0)
            .filter(|s| !s.is_empty())
            .map(|s| String::from_utf8_lossy(s).into_owned())
            .collect()
    }

    fn title(&self, w: Window) -> String {
        let get = self
            .conn
            .get_property(false, w, self.atoms.wm_name, AtomEnum::ANY, 0, 256);
        let read = get.ok().and_then(|c| c.reply().ok()).map(|r| r.value);
        String::from_utf8_lossy(&read.unwrap_or_default()).into_owned()
    }

    /// Where the shown windows of a process are, each with its title.
    pub fn titled(&self, pid: u32) -> Vec<([i32; 4], String)> {
        self.list()
            .into_iter()
            .filter(|w| w.pid == Some(pid) && w.viewable && !w.hidden)
            .map(|w| (w.rect, self.title(w.id)))
            .collect()
    }

    /// The shown windows of a process, topmost first. Empty on any failure.
    pub fn stack(&self, pid: u32) -> Vec<TopWindow> {
        let tree = self
            .conn
            .query_tree(self.root)
            .map_err(e)
            .and_then(|t| t.reply().map_err(e));
        let known = self.list();
        let tops = tree.map(|t| t.children).unwrap_or_default();
        let shown = tops.iter().rev().filter_map(|top| {
            let of = |w: &&X11Window| w.frame == *top && w.pid == Some(pid) && w.viewable && !w.hidden;
            let w = known.iter().find(of)?;
            let attrs = self.conn.get_window_attributes(*top).ok()?.reply().ok()?;
            Some(TopWindow {
                pid,
                title: self.title(w.id),
                rect: w.rect.map(f64::from),
                popup: attrs.override_redirect && w.id == *top,
                ..Default::default()
            })
        });
        shown.collect()
    }

    /// The windows at a point, topmost first, in the server's own order. None
    /// when one of them does not say whose it is, or on any failure.
    pub fn at(&self, x: i32, y: i32) -> Option<Vec<TopWindow>> {
        let tree = self.conn.query_tree(self.root).ok()?.reply().ok()?;
        let known = self.list();
        let mut out = Vec::new();
        for top in tree.children.into_iter().rev() {
            let attrs = self.conn.get_window_attributes(top).ok()?.reply().ok()?;
            if attrs.map_state != MapState::VIEWABLE || attrs.class == WindowClass::INPUT_ONLY {
                continue;
            }
            let geo = self.conn.get_geometry(top).ok()?.reply().ok()?;
            let border = 2 * i32::from(geo.border_width);
            let inside =
                |at: i32, from: i16, size: u16| (0..i32::from(size) + border).contains(&(at - i32::from(from)));
            if !inside(x, geo.x, geo.width) || !inside(y, geo.y, geo.height) {
                continue;
            }
            let w = known.iter().find(|w| w.frame == top)?;
            out.push(TopWindow {
                pid: w.pid?,
                title: self.title(w.id),
                rect: w.rect.map(f64::from),
                popup: attrs.override_redirect && w.id == top,
                ..Default::default()
            });
        }
        Some(out)
    }

    /// The window the window manager says is in front.
    pub fn active(&self) -> Option<X11Window> {
        let id = *self
            .prop32(self.root, self.atoms.active_window, AtomEnum::WINDOW, 1)
            .first()?;
        (id != x11rb::NONE).then(|| self.describe(id))?
    }

    /// Ask the window manager to bring a window to the front.
    pub fn activate(&self, w: Window) -> Result<(), String> {
        // Source 2: a pager, which window managers obey.
        let event = ClientMessageEvent::new(32, w, self.atoms.active_window, [2u32, 0, 0, 0, 0]);
        let mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
        self.conn.send_event(false, self.root, mask, event).map_err(e)?;
        self.conn.flush().map_err(e)
    }

    /// Whether a window manager runs (it names its check window).
    pub fn managed(&self) -> bool {
        let Ok(atom) = self.conn.intern_atom(false, b"_NET_SUPPORTING_WM_CHECK").map_err(e) else {
            return false;
        };
        atom.reply()
            .is_ok_and(|a| !self.prop32(self.root, a.atom, AtomEnum::WINDOW, 1).is_empty())
    }

    fn format(&self, depth: u8, visual: u32) -> Result<PixelFormat, String> {
        let setup = self.conn.setup();
        let pf = setup
            .pixmap_formats
            .iter()
            .find(|f| f.depth == depth)
            .ok_or("no pixmap format for the depth")?;
        let v = setup
            .roots
            .iter()
            .flat_map(|s| s.allowed_depths.iter())
            .flat_map(|d| d.visuals.iter())
            .find(|v| v.visual_id == visual)
            .ok_or("unknown visual")?;
        Ok(PixelFormat {
            bits_per_pixel: pf.bits_per_pixel,
            red_mask: v.red_mask,
            green_mask: v.green_mask,
            blue_mask: v.blue_mask,
            lsb_first: setup.image_byte_order == ImageOrder::LSB_FIRST,
        })
    }

    fn scanline_pad(&self, depth: u8) -> u8 {
        self.conn
            .setup()
            .pixmap_formats
            .iter()
            .find(|f| f.depth == depth)
            .map(|f| f.scanline_pad)
            .unwrap_or(32)
    }

    /// One rectangle of a drawable as RGB.
    fn image(&self, drawable: u32, visual: u32, x: i16, y: i16, w: u16, h: u16) -> Result<Vec<u8>, String> {
        let r = self
            .conn
            .get_image(ImageFormat::Z_PIXMAP, drawable, x, y, w, h, !0)
            .map_err(e)?
            .reply()
            .map_err(e)?;
        let visual = if r.visual != x11rb::NONE { r.visual } else { visual };
        let f = self.format(r.depth, visual)?;
        let stride = pixels::x11_stride(w as u32, f.bits_per_pixel, self.scanline_pad(r.depth));
        pixels::to_rgb(&r.data, w as u32, h as u32, stride, f)
    }

    fn keyboard_map(&self) -> Result<(u8, u8, Vec<u32>), String> {
        let s = self.conn.setup();
        let (min, max) = (s.min_keycode, s.max_keycode);
        let r = self
            .conn
            .get_keyboard_mapping(min, max - min + 1)
            .map_err(e)?
            .reply()
            .map_err(e)?;
        Ok((min, r.keysyms_per_keycode, r.keysyms))
    }

    /// Keycodes whose first two columns hold `keysym`, with whether Shift is needed.
    fn keycodes_for(&self, keysym: u32) -> Result<Vec<(u8, bool)>, String> {
        let (min, per, syms) = self.keyboard_map()?;
        let per = per.max(1) as usize;
        let mut out = Vec::new();
        for (i, chunk) in syms.chunks(per).enumerate() {
            if chunk.first() == Some(&keysym) {
                out.push((min + i as u8, false));
            } else if chunk.get(1) == Some(&keysym) {
                out.push((min + i as u8, true));
            }
        }
        Ok(out)
    }

    /// The pointer position in root coordinates.
    pub fn pointer(&self) -> Result<(i16, i16), String> {
        let p = self.conn.query_pointer(self.root).map_err(e)?.reply().map_err(e)?;
        Ok((p.root_x, p.root_y))
    }

    /// Candidates for `--private`: every process that owns a window, by
    /// /proc name, executable and WM_CLASS.
    pub fn candidates(&self, probe: &dyn ProcessProbe) -> Vec<Candidate> {
        let mut out = Vec::new();
        for w in self.list() {
            let Some(pid) = w.pid else { continue };
            let Some(start_time) = probe.start_time(pid) else {
                continue;
            };
            let mut names = crate::proc::names(pid);
            names.extend(self.classes(w.id));
            out.push(Candidate {
                binding: TargetBinding { pid, start_time },
                names,
            });
        }
        out
    }
}

// ------------------------------------------------------------------ capture

/// How long a capture waits for a redraw it has just asked for.
const REDRAW_WAIT: Duration = Duration::from_millis(400);

/// A window frame of the target that Composite keeps in a pixmap for us.
struct Redirected {
    /// The app's own window in it.
    client: Window,
    /// The app answers `_NET_WM_PING`.
    pings: bool,
    /// What it draws, while a full redraw is owed.
    damage: Option<u32>,
}

pub struct X11Capture {
    x: X11,
    probe: ProcProbe,
    /// Private mode: the only app instance frames may be built from.
    target: Option<TargetBinding>,
    /// Frames this capture redirected (Automatic), unredirected on drop.
    redirected: RefCell<HashMap<Window, Redirected>>,
    /// Since when an app owes a full redraw.
    owed: Cell<Option<Instant>>,
    /// Which redirected frames hold only their app's own pixels.
    paint: RefCell<PaintTracker>,
    private_ok: bool,
    /// Where the apps to hide were.
    hider: HideFilter,
}

impl X11Capture {
    pub fn new(x: X11, target: Option<TargetBinding>) -> Result<X11Capture, String> {
        let has = |name: &'static str| x.conn.extension_information(name).ok().flatten().is_some();
        let private_ok = has(composite::X11_EXTENSION_NAME)
            && has(damage::X11_EXTENSION_NAME)
            && x.conn
                .composite_query_version(0, 4)
                .ok()
                .and_then(|c| c.reply().ok())
                .is_some()
            && x.conn
                .damage_query_version(1, 1)
                .ok()
                .and_then(|c| c.reply().ok())
                .is_some();
        if target.is_some() && !private_ok {
            return Err("Private mode needs the X Composite and Damage extensions, which this X server lacks".into());
        }
        Ok(X11Capture {
            x,
            probe: ProcProbe,
            target,
            redirected: RefCell::new(HashMap::new()),
            owed: Cell::new(None),
            paint: RefCell::new(PaintTracker::default()),
            private_ok,
            hider: HideFilter::default(),
        })
    }

    fn owned(&self) -> Vec<Owned> {
        windows::owned(&self.x.list(), &self.probe)
    }

    /// Redirect each of the target's frames once and watch it for map and
    /// size changes (StructureNotify); `ask` then has the app repaint it.
    /// Frames seen before keep their state.
    fn track_target(&self, owned: &[Owned], target: TargetBinding) -> Result<(), String> {
        for o in owned
            .iter()
            .filter(|o| o.owner == target && o.win.viewable && !o.win.hidden)
        {
            let w = &o.win;
            let client = [w.offset[0], w.offset[1], w.rect[2], w.rect[3]];
            if self.paint.borrow().tracked(w.frame) {
                self.paint.borrow_mut().update_client(w.frame, client);
                continue;
            }
            let c = &self.x.conn;
            // Read before the redirect: a resize in between leaves a stale
            // size, so the next ConfigureNotify resets (never the reverse).
            let geo = c.get_geometry(w.frame).map_err(e)?.reply().map_err(e)?;
            c.composite_redirect_window(w.frame, composite::Redirect::AUTOMATIC)
                .map_err(e)?
                .check()
                .map_err(e)?;
            c.change_window_attributes(
                w.frame,
                &ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY),
            )
            .map_err(e)?;
            let pings = self
                .x
                .prop32(w.id, self.x.atoms.wm_protocols, AtomEnum::ATOM, 32)
                .contains(&self.x.atoms.wm_ping);
            let window = Redirected {
                client: w.id,
                pings,
                damage: None,
            };
            self.redirected.borrow_mut().insert(w.frame, window);
            self.paint
                .borrow_mut()
                .track(w.frame, client, [geo.width as i32, geo.height as i32]);
        }
        Ok(())
    }

    /// Ask each app that owes a full redraw for it: watch what it draws, have
    /// the server tell it that all of its window needs drawing, and ping it.
    /// The three go to the app in this order (see `PaintTracker`).
    fn ask(&self) -> Result<(), String> {
        let mut paint = self.paint.borrow_mut();
        let mut redirected = self.redirected.borrow_mut();
        for frame in paint.to_ask() {
            let Some(w) = redirected.get_mut(&frame) else { continue };
            let c = &self.x.conn;
            // Every drawing is reported, in order, so none has to be fetched
            // and none is missed. Only while a redraw is owed: this is a lot.
            if w.damage.is_none() {
                let damage = c.generate_id().map_err(e)?;
                c.damage_create(damage, frame, damage::ReportLevel::RAW_RECTANGLES)
                    .map_err(e)?;
                w.damage = Some(damage);
            }
            let request = paint.ask(frame, w.pings);
            c.clear_area(true, w.client, 0, 0, 0, 0).map_err(e)?;
            if w.pings {
                // The answer goes to the root window.
                let root = ChangeWindowAttributesAux::new().event_mask(EventMask::SUBSTRUCTURE_NOTIFY);
                c.change_window_attributes(self.x.root, &root).map_err(e)?;
                let atoms = &self.x.atoms;
                let ping = [atoms.wm_ping, request, w.client, 0, 0];
                let event = ClientMessageEvent::new(32, w.client, atoms.wm_protocols, ping);
                c.send_event(false, w.client, EventMask::NO_EVENT, event).map_err(e)?;
            }
        }
        if paint.waiting() {
            self.owed.set(self.owed.get().or_else(|| Some(Instant::now())));
        } else if self.owed.take().is_some() {
            let root = ChangeWindowAttributesAux::new().event_mask(EventMask::NO_EVENT);
            self.x.conn.change_window_attributes(self.x.root, &root).map_err(e)?;
            for damage in redirected.values_mut().filter_map(|w| w.damage.take()) {
                self.x.conn.damage_destroy(damage).map_err(e)?;
            }
        }
        self.x.conn.flush().map_err(e)
    }

    /// Give an app that was just asked a moment to redraw, so the next frame
    /// does not wait for the next capture. One that hangs costs this once.
    fn settle(&self) -> Result<(), String> {
        while self.owed.get().is_some_and(|since| since.elapsed() < REDRAW_WAIT) {
            std::thread::sleep(Duration::from_millis(5));
            self.pump()?;
        }
        Ok(())
    }

    /// Apply every pending Damage, answer, map and configure event, and ask
    /// for the redraws that are owed then.
    fn pump(&self) -> Result<(), String> {
        self.x.conn.sync().map_err(e)?;
        while let Some(event) = self.x.conn.poll_for_event().map_err(e)? {
            let mut paint = self.paint.borrow_mut();
            match event {
                Event::DamageNotify(d) => {
                    paint.on_damage(
                        d.drawable,
                        [
                            d.area.x as i32,
                            d.area.y as i32,
                            d.area.width as i32,
                            d.area.height as i32,
                        ],
                    );
                }
                Event::ClientMessage(m) if m.type_ == self.x.atoms.wm_protocols && m.format == 32 => {
                    let [kind, request, ..] = m.data.as_data32();
                    if m.window == self.x.root && kind == self.x.atoms.wm_ping {
                        paint.answered(request);
                    }
                }
                Event::MapNotify(m) => paint.on_map_change(m.window),
                Event::UnmapNotify(u) => paint.on_map_change(u.window),
                Event::ConfigureNotify(c) => paint.on_configure(c.window, c.width as i32, c.height as i32),
                Event::DestroyNotify(d) => {
                    paint.forget(d.window);
                    self.redirected.borrow_mut().remove(&d.window);
                }
                _ => {}
            }
        }
        self.ask()
    }

    fn full(&self, plan: &CapturePlan) -> Result<Canvas, String> {
        let [x, y, w, h] = plan.region.map(|v| v.round() as i64);
        let root_visual = self.x.conn.setup().roots[self.x.screen].root_visual;
        let rgb = self
            .x
            .image(self.x.root, root_visual, x as i16, y as i16, w as u16, h as u16)?;
        Ok(Canvas {
            width: w as u32,
            height: h as u32,
            rgb,
        })
    }

    /// Paste only the target's own window pixmaps onto a black canvas.
    fn private(&mut self, target: TargetBinding, plan: &CapturePlan, display: [f64; 4]) -> Result<Canvas, String> {
        if !self.private_ok {
            return Err("no Composite or Damage".into());
        }
        let keep = plan.keep.as_deref().ok_or("Private mode without a window list")?;
        let owned = self.owned();
        self.track_target(&owned, target)?;
        self.pump()?;
        let sources = windows::private_sources(&owned, target, keep, display)?;
        let size = [plan.region[2].round() as u32, plan.region[3].round() as u32];
        let mut canvas = Canvas::black(size[0], size[1]);
        let mut reads = Vec::new();
        for w in &sources {
            // Not yet repainted since its pixmap was (re)made: its pixels may
            // be another window's. Leave it black.
            if !self.paint.borrow().painted(w.frame) {
                continue;
            }
            let visual = self
                .x
                .conn
                .get_window_attributes(w.frame)
                .map_err(e)?
                .reply()
                .map_err(e)?
                .visual;
            let pixmap = self.x.conn.generate_id().map_err(e)?;
            self.x
                .conn
                .composite_name_window_pixmap(w.frame, pixmap)
                .map_err(e)?
                .check()
                .map_err(e)?;
            let (cw, ch) = (
                w.rect[2].clamp(1, u16::MAX as i32) as u16,
                w.rect[3].clamp(1, u16::MAX as i32) as u16,
            );
            let rgb = self
                .x
                .image(pixmap, visual, w.offset[0] as i16, w.offset[1] as i16, cw, ch);
            let _ = self.x.conn.free_pixmap(pixmap);
            let rgb = rgb?;
            let clip = keep
                .iter()
                .map(|k| pixels::to_canvas(*k, plan.region, size))
                .find(|c| {
                    let r = pixels::to_canvas(w.rect.map(|v| v as f64), plan.region, size);
                    c[0] >= r[0] && c[1] >= r[1] && c[0] + c[2] <= r[0] + r[2] && c[1] + c[3] <= r[1] + r[3]
                })
                .ok_or("window outside the plan")?;
            let dx = (w.rect[0] as f64 - plan.region[0]).round() as i64;
            let dy = (w.rect[1] as f64 - plan.region[1]).round() as i64;
            reads.push((w.frame, (rgb, cw, ch, dx, dy, clip)));
        }
        // A resize or remap between the pump above and a read makes that read
        // a seed copy. Apply what arrived meanwhile; drop those windows.
        self.pump()?;
        let mut written = 0;
        for (rgb, cw, ch, dx, dy, clip) in self.paint.borrow().keep_painted(reads) {
            written += canvas.paste(&rgb, cw as u32, ch as u32, dx, dy, clip);
        }
        if written == 0 {
            return Err("no target pixels".into());
        }
        Ok(canvas)
    }
}

impl X11Capture {
    /// The frame before scaling and JPEG, with the owner it reports.
    pub fn grab_canvas(&mut self, display: u32, plan: &CapturePlan) -> Result<(Canvas, Option<TargetBinding>), String> {
        let bounds = self.display_bounds(display).ok_or("unknown display")?;
        match (plan.keep.is_some(), self.target) {
            (false, _) => {
                let mut hider = std::mem::take(&mut self.hider);
                let grabbed = hider.grab(&plan.hide, || self.x.stacked(&plan.hide), || self.full(plan));
                self.hider = hider;
                let (mut canvas, hidden) = grabbed?;
                canvas.blacken(&hidden, plan.region);
                Ok((canvas, None))
            }
            // Private mode: built only from the target's windows. Any failure
            // means no frame, never a fallback to the full screen.
            (true, Some(t)) => Ok((self.private(t, plan, bounds)?, Some(t))),
            (true, None) => Err("Private mode without a bound target".into()),
        }
    }
}

impl Drop for X11Capture {
    fn drop(&mut self) {
        for (w, seen) in self.redirected.borrow_mut().drain() {
            if let Some(damage) = seen.damage {
                let _ = self.x.conn.damage_destroy(damage);
            }
            let _ = self
                .x
                .conn
                .composite_unredirect_window(w, composite::Redirect::AUTOMATIC);
        }
        let _ = self.x.conn.flush();
    }
}

impl Capture for X11Capture {
    fn displays(&self) -> Vec<DisplayInfo> {
        self.x
            .monitors()
            .iter()
            .enumerate()
            .map(|(i, m)| DisplayInfo {
                id: i as u32 + 1,
                width_pt: m[2],
                height_pt: m[3],
                scale: 1.0,
                origin: [m[0], m[1]],
            })
            .collect()
    }

    fn display_bounds(&self, display: u32) -> Option<[f64; 4]> {
        self.x.monitors().get(display.checked_sub(1)? as usize).copied()
    }

    fn windows(&self) -> Vec<WindowInfo> {
        let owned = self.owned();
        // A target window counts as on screen only once the app has drawn
        // over its whole pixmap after the redirect (`PaintTracker`). Until then
        // Private mode sends no frame of it; on any X error, none at all.
        let tracked = self.target.is_some_and(|target| {
            self.private_ok
                && self
                    .track_target(&owned, target)
                    .and_then(|_| self.pump())
                    .and_then(|_| self.settle())
                    .is_ok()
        });
        let paint = self.paint.borrow();
        windows::private_infos(&owned, self.target, |frame| tracked && paint.painted(frame))
    }

    fn grab(&mut self, display: u32, plan: &CapturePlan) -> Result<Frame, String> {
        let (canvas, owner) = self.grab_canvas(display, plan)?;
        let canvas = canvas.fit_width(pixels::frame_width());
        Ok(Frame {
            jpeg: canvas.jpeg(pixels::JPEG_QUALITY)?,
            width: canvas.width,
            height: canvas.height,
            owner,
        })
    }
}

// ------------------------------------------------------------------ drive-mode input

/// XTest input for drive mode only: it moves the user's pointer and goes to
/// the focused window. Refuses while the user holds a modifier, and lets go
/// of the keys and buttons it holds (`HidInput`).
pub type XTestInput = HidInput<XTest>;

/// The keyboard's XKB device.
fn core_kbd() -> u16 {
    xkb::ID::USE_CORE_KBD.into()
}

/// The XTest device.
pub struct XTest {
    x: X11,
    /// Keycodes lent to characters the keyboard lacks, oldest first.
    borrowed: Vec<(u8, u32)>,
}

impl XTestInput {
    pub fn new(x: X11) -> Result<XTestInput, String> {
        x.conn
            .extension_information(x11rb::protocol::xtest::X11_EXTENSION_NAME)
            .map_err(e)?
            .ok_or("the X server lacks XTest")?;
        x.conn.xkb_use_extension(1, 0).map_err(e)?.reply().map_err(e)?;
        Ok(HidInput::with(XTest {
            x,
            borrowed: Vec::new(),
        }))
    }
}

impl XTest {
    /// A modifier is down that the agent did not press.
    fn user_holds_modifier(&self, held: &Held) -> Result<bool, String> {
        let ours: Vec<u32> = held.keys().iter().filter_map(|k| keysyms::keysym(k).ok()).collect();
        let keys = self.x.conn.query_keymap().map_err(e)?.reply().map_err(e)?.keys;
        for sym in keysyms::MODIFIERS.into_iter().filter(|s| !ours.contains(s)) {
            for (code, _) in self.x.keycodes_for(sym)? {
                if keys[(code / 8) as usize] & (1 << (code % 8)) != 0 {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    fn fake(&self, kind: u8, detail: u8, x: i16, y: i16) -> Result<(), String> {
        self.x
            .conn
            .xtest_fake_input(kind, detail, 0, self.x.root, x, y, 0)
            .map_err(e)?;
        Ok(())
    }

    /// Every key with its symbols in each layout.
    fn keys(&self) -> Result<Vec<keysyms::MapKey>, String> {
        let setup = self.x.conn.setup();
        let (min, count) = (setup.min_keycode, setup.max_keycode - setup.min_keycode + 1);
        let none = xkb::MapPart::from(0u8);
        let reply = self
            .x
            .conn
            .xkb_get_map(
                core_kbd(),
                xkb::MapPart::KEY_SYMS,
                none,
                0,
                0,
                min,
                count,
                0,
                0,
                0,
                0,
                xkb::VMod::from(0u16),
                0,
                0,
                0,
                0,
                0,
                0,
            )
            .map_err(e)?
            .reply()
            .map_err(e)?;
        let first = reply.first_key_sym;
        Ok((first..=u8::MAX)
            .zip(reply.map.syms_rtrn.unwrap_or_default())
            .map(|(code, k)| keysyms::MapKey {
                code,
                group_info: k.group_info,
                width: k.width,
                syms: k.syms,
            })
            .collect())
    }

    /// Lock the layout `group`, and Caps Lock on or off.
    fn lock(&self, group: xkb::Group, caps: bool) -> Result<(), String> {
        let lock = xproto::ModMask::LOCK;
        let none = xproto::ModMask::from(0u16);
        self.x
            .conn
            .xkb_latch_lock_state(
                core_kbd(),
                lock,
                if caps { lock } else { none },
                true,
                group,
                none,
                false,
                0,
            )
            .map_err(e)?;
        Ok(())
    }

    /// The key event `kind` on `code`, in the layout and Caps Lock state
    /// that give the wanted character. A press changes them for itself only.
    fn typed(&self, kind: u8, code: u8, group: u8, keysym: u32) -> Result<(), String> {
        if kind != xproto::KEY_PRESS_EVENT {
            return self.fake(kind, code, 0, 0);
        }
        let now = self.x.conn.xkb_get_state(core_kbd()).map_err(e)?.reply().map_err(e)?;
        let caps = now.locked_mods.contains(xproto::ModMask::LOCK);
        let other = group != u8::from(now.group);
        if !other && !(caps && keysyms::has_case(keysym)) {
            return self.fake(kind, code, 0, 0);
        }
        self.lock(group.into(), caps && !keysyms::has_case(keysym))?;
        let pressed = self.fake(kind, code, 0, 0);
        self.lock(now.locked_group, caps)?;
        pressed
    }

    fn key(&mut self, keysym: u32, press: bool) -> Result<(), String> {
        let kind = if press {
            xproto::KEY_PRESS_EVENT
        } else {
            xproto::KEY_RELEASE_EVENT
        };
        let active = self.x.conn.xkb_get_state(core_kbd()).map_err(e)?.reply().map_err(e)?;
        let active = u8::from(active.group);
        if let Some((code, shift, group)) = keysyms::place(&self.keys()?, active, keysym) {
            let shift_code = if shift {
                self.x.keycodes_for(0xffe1)?.first().map(|(c, _)| *c)
            } else {
                None
            };
            if let (Some(s), true) = (shift_code, press) {
                self.fake(xproto::KEY_PRESS_EVENT, s, 0, 0)?;
            }
            self.typed(kind, code, group, keysym)?;
            if let (Some(s), false) = (shift_code, press) {
                self.fake(xproto::KEY_RELEASE_EVENT, s, 0, 0)?;
            }
            return Ok(());
        }
        // Not on the keyboard: borrow an unused keycode for this keysym, as
        // xdotool does. It keeps it, so that an app slow to read the key
        // still finds the character; all are given back at the end.
        if !press {
            return Ok(()); // the map was changed meanwhile: nothing of ours is there
        }
        let (min, per, syms) = self.x.keyboard_map()?;
        let free = syms
            .chunks(per.max(1) as usize)
            .enumerate()
            .rev()
            .find(|(_, c)| c.iter().all(|s| *s == 0))
            .map(|(i, _)| min + i as u8);
        // With none left, the one lent longest ago is lent again.
        let spare = match free {
            Some(code) => code,
            None if !self.borrowed.is_empty() => self.borrowed[0].0,
            None => return Err("bad_command: no free keycode for this character".into()),
        };
        self.borrowed.retain(|(code, _)| *code != spare);
        self.map_key(spare, keysym)?;
        self.borrowed.push((spare, keysym));
        self.x.conn.sync().map_err(e)?;
        self.typed(kind, spare, active, keysym)
    }

    /// Give every column of `code` the symbol `keysym` (0: none).
    fn map_key(&self, code: u8, keysym: u32) -> Result<(), String> {
        let (_, per, _) = self.x.keyboard_map()?;
        self.x
            .conn
            .change_keyboard_mapping(1, code, per, &vec![keysym; per.max(1) as usize])
            .map_err(e)?
            .check()
            .map_err(e)
    }
}

impl Drop for XTest {
    fn drop(&mut self) {
        let Ok((min, per, syms)) = self.x.keyboard_map() else {
            return;
        };
        for &(code, keysym) in &self.borrowed {
            // Only what is still ours: the person may have changed layouts.
            if syms.get(usize::from(code - min) * usize::from(per)) == Some(&keysym) {
                let _ = self.map_key(code, 0);
            }
        }
        let _ = self.x.conn.sync();
    }
}

impl Hid for XTest {
    fn name(&self) -> &'static str {
        "xtest"
    }

    fn check(&mut self, held: &Held) -> Result<(), String> {
        if self.user_holds_modifier(held)? {
            return Err("bad_command: the user holds a modifier key".into());
        }
        Ok(())
    }

    fn send(&mut self, op: &Op) -> Result<(), String> {
        match *op {
            Op::Motion { x, y } => self.fake(xproto::MOTION_NOTIFY_EVENT, 0, x.floor() as i16, y.floor() as i16),
            Op::Button { button, press } => {
                let kind = if press {
                    xproto::BUTTON_PRESS_EVENT
                } else {
                    xproto::BUTTON_RELEASE_EVENT
                };
                self.fake(kind, keysyms::x_button(button), 0, 0)
            }
            Op::Scroll { x_button, count } => {
                for _ in 0..count {
                    self.fake(xproto::BUTTON_PRESS_EVENT, x_button, 0, 0)?;
                    self.fake(xproto::BUTTON_RELEASE_EVENT, x_button, 0, 0)?;
                }
                Ok(())
            }
            Op::Key { keysym, press } => self.key(keysym, press),
            Op::Sleep { ms } => {
                self.x.conn.flush().map_err(e)?;
                std::thread::sleep(std::time::Duration::from_millis(ms));
                Ok(())
            }
        }
    }

    fn flush(&mut self) -> Result<(), String> {
        self.x.conn.sync().map_err(e)
    }
}

// ------------------------------------------------------------------ monitor

/// Start the XInput2 raw-event monitor on its own connection and thread.
pub fn start_monitor(tx: Sender<monitor::Signal>) -> Result<(), String> {
    let x = X11::connect()?;
    let v = x.conn.xinput_xi_query_version(2, 2).map_err(e)?.reply().map_err(e)?;
    if (v.major_version, v.minor_version) < (2, 0) {
        return Err("the X server lacks XInput 2".into());
    }
    let escape: Vec<u32> = x
        .keycodes_for(keysyms::ESCAPE)?
        .into_iter()
        .map(|(c, _)| c as u32)
        .collect();
    let devices = x
        .conn
        .xinput_xi_query_device(0u16)
        .map_err(e)?
        .reply()
        .map_err(e)?
        .infos;
    let xtest: Vec<u16> = devices
        .iter()
        .filter(|d| monitor::is_xtest_device(&String::from_utf8_lossy(&d.name)))
        .map(|d| d.deviceid)
        .collect();
    let mask = xinput::XIEventMask::RAW_KEY_PRESS
        | xinput::XIEventMask::RAW_KEY_RELEASE
        | xinput::XIEventMask::RAW_BUTTON_PRESS
        | xinput::XIEventMask::RAW_BUTTON_RELEASE
        | xinput::XIEventMask::RAW_MOTION;
    // Raw events are selected on the root for all master devices (id 1).
    x.conn
        .xinput_xi_select_events(
            x.root,
            &[xinput::EventMask {
                deviceid: 1,
                mask: vec![mask],
            }],
        )
        .map_err(e)?
        .check()
        .map_err(e)?;
    std::thread::Builder::new()
        .name("fallingfast-xi2-monitor".into())
        .spawn(move || {
            let start = Instant::now();
            loop {
                let Ok(event) = x.conn.wait_for_event() else { return };
                let t = start.elapsed().as_secs_f64();
                let raw = match event {
                    Event::XinputRawKeyPress(r) | Event::XinputRawKeyRelease(r) => {
                        Some((r.event_type, r.detail, r.sourceid))
                    }
                    Event::XinputRawButtonPress(r) | Event::XinputRawButtonRelease(r) | Event::XinputRawMotion(r) => {
                        Some((r.event_type, r.detail, r.sourceid))
                    }
                    _ => None,
                };
                if let Some((kind, detail, source)) = raw
                    && let Some(u) = monitor::from_raw(kind, detail, source, &escape, &xtest, t)
                    && tx.send(monitor::Signal::User(u)).is_err()
                {
                    return; // the session ended
                }
            }
        })
        .map_err(|err| format!("monitor thread: {err}"))?;
    Ok(())
}

/// The tray app's keys on X11 desktops whose portal has no GlobalShortcuts:
/// push to talk (Ctrl+Space) and stop (Super+Escape) as passive grabs on the
/// root window, whatever Caps Lock and Num Lock are. Presses and releases go
/// to `tx`; XKB's detectable auto-repeat folds a held key into one press and
/// one release. While a grabbed key is down every key goes to the grab, so
/// letting go of Ctrl or Space ends a held Ctrl+Space. Fails when another
/// program holds the stop key. `false`: it holds push to talk (input methods
/// use Ctrl+Space), and only the stop key is heard.
pub fn grab_tray_keys(tx: Sender<monitor::ShortcutEvent>) -> Result<bool, String> {
    use x11rb::protocol::xproto::{GrabMode, ModMask};

    const SPACE: u32 = 0x20;
    let x = X11::connect()?;
    let codes =
        |keysym| -> Result<Vec<u8>, String> { Ok(x.keycodes_for(keysym)?.into_iter().map(|(c, _)| c).collect()) };
    let (mut talk, stop) = (codes(SPACE)?, codes(keysyms::ESCAPE)?);
    if talk.is_empty() || stop.is_empty() {
        return Err("x11: the keyboard map has no Space or Escape".into());
    }
    let locks = [
        ModMask::from(0u16),
        ModMask::LOCK,
        ModMask::M2,
        ModMask::LOCK | ModMask::M2,
    ];
    let grab = |keys: &[u8], modifier: ModMask| -> Result<(), String> {
        for &code in keys {
            for lock in locks {
                x.conn
                    .grab_key(false, x.root, modifier | lock, code, GrabMode::ASYNC, GrabMode::ASYNC)
                    .map_err(e)?
                    .check()
                    .map_err(|err| format!("x11: another program holds that key ({err})"))?;
            }
        }
        Ok(())
    };
    grab(&stop, ModMask::M4)?;
    let talks = grab(&talk, ModMask::CONTROL).is_ok();
    if !talks {
        // Not some of them: a grabbed key nobody listens to is a dead key.
        for &code in &talk {
            for lock in locks {
                let _ = x.conn.ungrab_key(code, x.root, ModMask::CONTROL | lock);
            }
        }
        talk.clear();
    }
    // Without XKB a held key repeats as release and press pairs; then a
    // hold would read as many taps. Ask for detectable auto-repeat.
    let detectable = xkb::PerClientFlag::DETECTABLE_AUTO_REPEAT;
    x.conn.xkb_use_extension(1, 0).map_err(e)?.reply().map_err(e)?;
    let flags = x
        .conn
        .xkb_per_client_flags(
            xkb::ID::USE_CORE_KBD.into(),
            detectable,
            detectable,
            xkb::BoolCtrl::from(0u32),
            xkb::BoolCtrl::from(0u32),
            xkb::BoolCtrl::from(0u32),
        )
        .map_err(e)?
        .reply()
        .map_err(e)?;
    if flags.value & detectable == xkb::PerClientFlag::from(0u32) {
        return Err("x11: the server has no detectable auto-repeat".into());
    }
    x.conn.flush().map_err(e)?;
    std::thread::Builder::new()
        .name("fallingfast-key-grabs".into())
        .spawn(move || {
            let mut held: Option<monitor::Shortcut> = None;
            loop {
                let Ok(event) = x.conn.wait_for_event() else { return };
                let (code, pressed) = match event {
                    Event::KeyPress(k) => (k.detail, true),
                    Event::KeyRelease(k) => (k.detail, false),
                    _ => continue,
                };
                let shortcut = match (pressed, held) {
                    // Repeats never come with detectable auto-repeat, but a
                    // second grabbed key while one is down is ignored too.
                    (true, None) => monitor::grabbed(code, &talk, &stop),
                    (false, Some(down)) => Some(down),
                    _ => None,
                };
                let Some(shortcut) = shortcut else { continue };
                held = pressed.then_some(shortcut);
                let event = monitor::ShortcutEvent {
                    shortcut,
                    pressed,
                    activation_token: None,
                };
                if tx.send(event).is_err() {
                    return;
                }
            }
        })
        .map_err(|err| format!("key grab thread: {err}"))?;
    Ok(talks)
}
