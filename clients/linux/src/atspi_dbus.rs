//! The AT-SPI bus over zbus (Linux only): the registry's applications, the
//! pid behind each connection, and per-object Accessible, Component, Text,
//! Action and EditableText calls. The walk rules live in `atspi`.
//!
//! Never run on real Linux by its author: cross-checked from macOS; the Xvfb
//! end-to-end test exercises it against at-spi2-core and a GTK app.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::future::poll_fn;
use std::io::ErrorKind;
use std::pin::Pin;
use std::task::Poll;
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
use zbus::Message;
use zbus::blocking::Connection;
use zbus::zvariant::{DynamicType, OwnedObjectPath, OwnedValue, Type, Value};

use fallingfast_client_core::backend::{NOT_OFFERED, TopWindow};

use crate::atspi::{
    MAX_TEXT, NodeInfo, ObjRef, SheetCell, Source, cell_at, has_state, press_action_index, role, state,
};
use crate::display::{self, DisplayServer};
use crate::x11::X11;

const REGISTRY: &str = "org.a11y.atspi.Registry";
const ROOT: &str = "/org/a11y/atspi/accessible/root";
const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const COMPONENT: &str = "org.a11y.atspi.Component";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const TABLE: &str = "org.a11y.atspi.Table";
const TEXT: &str = "org.a11y.atspi.Text";
const EDITABLE: &str = "org.a11y.atspi.EditableText";
const ACTION: &str = "org.a11y.atspi.Action";
const APPLICATION: &str = "org.a11y.atspi.Application";
/// ATSPI_COORD_TYPE_SCREEN and ATSPI_COORD_TYPE_WINDOW.
const COORD_SCREEN: u32 = 0;
const COORD_WINDOW: u32 = 1;
/// AtspiRole.
const ROLE_ROOT_PANE: u32 = 46;
/// A table with more cells than this is a spreadsheet, of which only what is
/// in view is read, and of that no more than `CELLS_IN_VIEW`.
const SHEET_CELLS: i32 = 100_000;
const CELLS_IN_VIEW: i32 = 1500;
/// A busy application must not stall the client.
const CALL_TIMEOUT: Duration = Duration::from_millis(1500);
/// The first call on a new session bus also starts at-spi2-core there.
const START_TIMEOUT: Duration = Duration::from_secs(5);

fn e<E: std::fmt::Display>(err: E) -> String {
    format!("at-spi: {err}")
}

pub struct DbusSource {
    conn: Connection,
    coords: u32,
    /// The children of the element last asked about, which came along.
    kids: Option<(ObjRef, Vec<ObjRef>)>,
    /// Questions that timed out (`Source::unanswered`).
    unanswered: Cell<u32>,
    /// The major version of GTK behind each connection, 0 for no GTK.
    gtk: HashMap<String, u8>,
    gtk4: Option<Gtk4>,
    slip: Option<Slip>,
}

/// LibreOffice says where on the screen the things it draws itself are as if
/// its window had no menu bar above them. Where they are in the window is right.
#[derive(Clone, Copy)]
struct Slip {
    /// The screen's place less the window's, of all that is off.
    of: [i32; 2],
    by: [i32; 2],
}

impl Slip {
    /// From the pane that has all of it, and what that pane fills.
    fn new(screen: [i32; 4], window: [i32; 4], around: [i32; 4]) -> Option<Slip> {
        let by = [around[0] - screen[0], around[1] - screen[1]];
        let of = [screen[0].wrapping_sub(window[0]), screen[1].wrapping_sub(window[1])];
        (by != [0, 0] && around[2..] == screen[2..]).then_some(Slip { of, by })
    }

    fn mend(self, [x, y, w, h]: [i32; 4], window: [i32; 4]) -> [i32; 4] {
        if [x.wrapping_sub(window[0]), y.wrapping_sub(window[1])] != self.of {
            return [x, y, w, h];
        }
        [x.saturating_add(self.by[0]), y.saturating_add(self.by[1]), w, h]
    }
}

/// GTK 4 does not know where its windows are on the screen: asked for that,
/// it puts every element in the corner. The X server knows.
struct Gtk4 {
    x: X11,
    /// The windows of its apps, and what the elements of the one being read are
    /// moved by.
    tops: HashSet<ObjRef>,
    corner: Option<[i32; 2]>,
}

/// What brings the elements of a GTK 4 window to their place on the screen.
/// `own` is what the window says of itself: it counts its border twice, once
/// for itself and once for what is in it, and the wrong way round.
fn gtk4_corner(windows: &[([i32; 4], String)], title: &str, own: [i32; 4]) -> Option<[i32; 2]> {
    let named = |w: &&([i32; 4], String)| w.1 == title;
    let sized = |w: &&([i32; 4], String)| w.0[2..] == own[2..];
    let found = windows
        .iter()
        .find(|w| named(w) && sized(w))
        .or_else(|| windows.iter().find(named))
        .or_else(|| windows.iter().find(sized))?;
    Some([found.0[0] - 2 * own[0], found.0[1] - 2 * own[1]])
}

/// What goes with a question.
#[derive(Clone, Copy)]
enum Ask {
    Nothing,
    Number(u32),
    Pair(i32, i32),
    Point(i32, i32, u32),
    /// A property of the Accessible interface.
    Prop(&'static str),
}

type Answer<'a> = Pin<Box<dyn Future<Output = zbus::Result<Message>> + 'a>>;

/// Wait for all of them, in their order.
async fn together(mut asked: Vec<Answer<'_>>) -> Vec<zbus::Result<Message>> {
    let mut got: Vec<_> = asked.iter().map(|_| None).collect();
    poll_fn(|cx| {
        for (f, g) in asked.iter_mut().zip(&mut got).filter(|(_, g)| g.is_none()) {
            if let Poll::Ready(answer) = f.as_mut().poll(cx) {
                *g = Some(answer);
            }
        }
        if got.iter().all(Option::is_some) {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await;
    got.into_iter().flatten().collect()
}

fn read<R: DeserializeOwned + Type>(answer: Result<Message, String>) -> Result<R, String> {
    answer?.body().deserialize::<R>().map_err(e)
}

/// `answer`, where an app that does not know the question has said that the
/// element has no `what`, and has done nothing.
fn offered<T>(answer: Result<T, String>, what: &str) -> Result<T, String> {
    const UNKNOWN: [&str; 3] = ["Error.NotSupported", "Error.UnknownMethod", "Error.UnknownInterface"];
    answer.map_err(|err| match UNKNOWN.iter().any(|u| err.contains(u)) {
        true => format!("{NOT_OFFERED} {what}"),
        false => err,
    })
}

fn refs(kids: Vec<(String, OwnedObjectPath)>) -> Vec<ObjRef> {
    let one = |(bus, path): (String, OwnedObjectPath)| ObjRef {
        bus,
        path: path.as_str().to_string(),
    };
    kids.into_iter().map(one).collect()
}

impl DbusSource {
    /// Connect to the accessibility bus (its address comes from the session
    /// bus), turning toolkit accessibility on for apps that wait for it.
    /// Called only for Private mode (an element table of the bound target);
    /// full-screen sessions never connect, so they never switch it on.
    pub fn connect() -> Result<DbusSource, String> {
        let mut src = DbusSource::through(&Connection::session().map_err(e)?)?;
        if display::detect(&|k| std::env::var(k).ok()) == DisplayServer::Wayland {
            src.coords = COORD_WINDOW;
            return Ok(src);
        }
        Ok(match X11::connect() {
            Ok(x) => src.on(x),
            Err(_) => src,
        })
    }

    /// The X server its apps' windows are on.
    pub fn on(mut self, x: X11) -> DbusSource {
        self.gtk4 = Some(Gtk4 {
            x,
            tops: HashSet::new(),
            corner: None,
        });
        self
    }

    fn gtk(&mut self, bus: &str) -> u8 {
        if let Some(known) = self.gtk.get(bus) {
            return *known;
        }
        let said = |name| self.prop::<String>(bus, ROOT, APPLICATION, name);
        let (Ok(toolkit), Ok(version)) = (said("ToolkitName"), said("Version")) else {
            return 0;
        };
        let major = version.split('.').next().and_then(|v| v.parse().ok());
        let is = major.filter(|_| toolkit.eq_ignore_ascii_case("gtk")).unwrap_or(0);
        self.gtk.insert(bus.to_string(), is);
        is
    }

    /// Extents from the corner of a GTK 4 window, moved to where they are on
    /// the screen. None where its window is not found.
    fn placed(&mut self, o: &ObjRef, title: &str, own: [i32; 4]) -> Option<[i32; 4]> {
        if self.gtk4.as_ref()?.tops.contains(o) {
            let pid = self.pid(&o.bus)?;
            let gtk4 = self.gtk4.as_mut()?;
            gtk4.corner = gtk4_corner(&gtk4.x.titled(pid), title, own);
        }
        let [dx, dy] = self.gtk4.as_ref()?.corner?;
        let [x, y, w, h] = own;
        Some([x.saturating_add(dx), y.saturating_add(dy), w, h])
    }

    /// The accessibility bus of the session bus at `address`, which is not
    /// the user's (`desk`).
    pub fn connect_to(address: &str) -> Result<DbusSource, String> {
        let session = zbus::blocking::connection::Builder::address(address)
            .map_err(e)?
            .method_timeout(START_TIMEOUT)
            .build()
            .map_err(e)?;
        DbusSource::through(&session)
    }

    /// Ask for extents from the corner of each window (`kwin_desk`, which
    /// knows where the windows are).
    pub fn window_relative(mut self) -> DbusSource {
        self.coords = COORD_WINDOW;
        self
    }

    fn through(session: &Connection) -> Result<DbusSource, String> {
        // org.a11y.Status.IsEnabled = true: GTK4 and Qt only expose their
        // trees once an assistive technology is announced. Best effort.
        let _ = session.call_method(
            Some("org.a11y.Bus"),
            "/org/a11y/bus",
            Some("org.freedesktop.DBus.Properties"),
            "Set",
            &("org.a11y.Status", "IsEnabled", Value::from(true)),
        );
        let address: String = session
            .call_method(
                Some("org.a11y.Bus"),
                "/org/a11y/bus",
                Some("org.a11y.Bus"),
                "GetAddress",
                &(),
            )
            .map_err(e)?
            .body()
            .deserialize()
            .map_err(e)?;
        let conn = zbus::blocking::connection::Builder::address(address.as_str())
            .map_err(e)?
            .method_timeout(CALL_TIMEOUT)
            .build()
            .map_err(e)?;
        Ok(DbusSource {
            conn,
            coords: COORD_SCREEN,
            kids: None,
            unanswered: Cell::new(0),
            gtk: HashMap::new(),
            gtk4: None,
            slip: None,
        })
    }

    fn call<B, R>(&self, dest: &str, path: &str, iface: &str, method: &str, body: &B) -> Result<R, String>
    where
        B: Serialize + DynamicType,
        R: DeserializeOwned + Type,
    {
        let answer = self.conn.call_method(Some(dest), path, Some(iface), method, body);
        self.count(std::slice::from_ref(&answer));
        answer.map_err(e)?.body().deserialize::<R>().map_err(e)
    }

    fn send<'a>(&'a self, o: &'a ObjRef, iface: &'static str, method: &'static str, with: Ask) -> Answer<'a> {
        let (conn, dest, path) = (self.conn.inner(), Some(o.bus.as_str()), o.path.as_str());
        Box::pin(async move {
            match with {
                Ask::Nothing => conn.call_method(dest, path, Some(iface), method, &()).await,
                Ask::Number(n) => conn.call_method(dest, path, Some(iface), method, &(n,)).await,
                Ask::Pair(a, b) => conn.call_method(dest, path, Some(iface), method, &(a, b)).await,
                Ask::Point(x, y, of) => conn.call_method(dest, path, Some(iface), method, &(x, y, of)).await,
                Ask::Prop(p) => {
                    conn.call_method(dest, path, Some(iface), method, &(ACCESSIBLE, p))
                        .await
                }
            }
        })
    }

    /// Questions asked at once and left unanswered count as one.
    fn count(&self, answers: &[zbus::Result<Message>]) {
        let late = |a: &zbus::Result<Message>| matches!(a, Err(zbus::Error::InputOutput(err)) if err.kind() == ErrorKind::TimedOut);
        if answers.iter().any(late) {
            self.unanswered.set(self.unanswered.get() + 1);
        }
    }

    fn wait(&self, asked: Vec<Answer<'_>>) -> Vec<zbus::Result<Message>> {
        let got = zbus::block_on(together(asked));
        self.count(&got);
        got
    }

    fn ask(&self, o: &ObjRef, all: &[(&'static str, &'static str, Ask)]) -> Vec<Result<Message, String>> {
        let asked = all
            .iter()
            .map(|(iface, method, with)| self.send(o, iface, method, *with))
            .collect();
        self.wait(asked).into_iter().map(|a| a.map_err(e)).collect()
    }

    fn prop<T>(&self, dest: &str, path: &str, iface: &str, name: &str) -> Result<T, String>
    where
        T: TryFrom<OwnedValue>,
        T::Error: std::fmt::Display,
    {
        let v: OwnedValue = self.call(dest, path, PROPERTIES, "Get", &(iface, name))?;
        T::try_from(v).map_err(e)
    }

    fn extents(&self, o: &ObjRef, coords: u32) -> Option<[i32; 4]> {
        let at: Result<(i32, i32, i32, i32), _> = self.call(&o.bus, &o.path, COMPONENT, "GetExtents", &(coords,));
        at.ok().map(|(x, y, w, h)| [x, y, w, h])
    }

    fn parent(&self, o: &ObjRef) -> Option<ObjRef> {
        let (bus, path): (String, OwnedObjectPath) = self.prop(&o.bus, &o.path, ACCESSIBLE, "Parent").ok()?;
        let path = path.as_str().to_string();
        (bus == o.bus).then_some(ObjRef { bus, path })
    }

    /// `own` as the screen has it, after a pane that is off has been met.
    fn mended(&mut self, o: &ObjRef, role: u32, own: [i32; 4]) -> [i32; 4] {
        if role == ROLE_ROOT_PANE {
            let around = self.parent(o).and_then(|p| self.extents(&p, COORD_SCREEN));
            let pair = self.extents(o, COORD_WINDOW).zip(around);
            self.slip = pair.and_then(|(window, around)| Slip::new(own, window, around));
        }
        match self.slip {
            Some(slip) if own[0] != i32::MIN => self.extents(o, COORD_WINDOW).map_or(own, |w| slip.mend(own, w)),
            _ => own,
        }
    }

    /// What is written on the labels an element says are its own: GTK 4 gives
    /// the items of its menus no name.
    fn labels(&self, o: &ObjRef) -> Vec<String> {
        const LABELLED_BY: u32 = 2; // AtspiRelationType
        type Relations = Vec<(u32, Vec<(String, OwnedObjectPath)>)>;
        let all: Relations = self
            .call(&o.bus, &o.path, ACCESSIBLE, "GetRelationSet", &())
            .unwrap_or_default();
        all.into_iter()
            .filter(|(kind, _)| *kind == LABELLED_BY)
            .flat_map(|(_, to)| to)
            .filter(|(bus, _)| *bus == o.bus)
            .filter_map(|(bus, path)| self.call(&bus, path.as_str(), TEXT, "GetText", &(0i32, MAX_TEXT)).ok())
            .collect()
    }

    /// Application names for `--private`, with each application's pid.
    pub fn app_names(&mut self) -> Vec<(u32, String)> {
        let mut out = Vec::new();
        for app in self.apps().unwrap_or_default() {
            if let (Some(pid), Some(name)) = (
                self.pid(&app.bus),
                self.prop::<String>(&app.bus, &app.path, ACCESSIBLE, "Name").ok(),
            ) {
                out.push((pid, name));
            }
        }
        out
    }
}

impl Source for DbusSource {
    fn window_coords(&self) -> bool {
        self.coords == COORD_WINDOW
    }

    fn stack(&mut self, pid: u32) -> Vec<TopWindow> {
        self.gtk4.as_ref().map(|g| g.x.stack(pid)).unwrap_or_default()
    }

    fn apps(&mut self) -> Result<Vec<ObjRef>, String> {
        let kids: Vec<(String, OwnedObjectPath)> = self.call(REGISTRY, ROOT, ACCESSIBLE, "GetChildren", &())?;
        Ok(kids
            .into_iter()
            .map(|(bus, path)| ObjRef {
                bus,
                path: path.as_str().to_string(),
            })
            .collect())
    }

    fn pid(&mut self, bus: &str) -> Option<u32> {
        self.call(
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "GetConnectionUnixProcessID",
            &(bus,),
        )
        .ok()
    }

    /// All asked at once: one at a time, a window of a few hundred elements
    /// took most of a second to read.
    fn info(&mut self, o: &ObjRef) -> Result<NodeInfo, String> {
        let gtk4 = self.gtk4.is_some() && self.gtk(&o.bus) == 4;
        let coords = if gtk4 { COORD_WINDOW } else { self.coords };
        let prop = |name| (PROPERTIES, "Get", Ask::Prop(name));
        let mut got = self
            .ask(
                o,
                &[
                    (ACCESSIBLE, "GetState", Ask::Nothing),
                    (ACCESSIBLE, "GetRole", Ask::Nothing),
                    (ACCESSIBLE, "GetRoleName", Ask::Nothing),
                    (ACCESSIBLE, "GetInterfaces", Ask::Nothing),
                    (ACCESSIBLE, "GetChildren", Ask::Nothing),
                    (COMPONENT, "GetExtents", Ask::Number(coords)),
                    prop("Name"),
                    prop("Description"),
                ],
            )
            .into_iter();
        let mut next = || got.next().ok_or_else(|| "at-spi: no answer".to_string())?;
        let mut info = NodeInfo {
            states: read(next())?,
            role: read(next())?,
            role_name: read(next())?,
            interfaces: read(next())?,
            ..Default::default()
        };
        self.kids = read::<Vec<(String, OwnedObjectPath)>>(next())
            .ok()
            .map(|k| (o.clone(), refs(k)));
        let at = read::<(i32, i32, i32, i32)>(next()).ok();
        info.extents = at.filter(|_| info.has("Component")).map(|(x, y, w, h)| [x, y, w, h]);
        let mut text = || read::<OwnedValue>(next()).and_then(|v| String::try_from(v).map_err(e));
        info.name = text().unwrap_or_default();
        info.description = text().unwrap_or_default();
        if o.path == ROOT {
            self.slip = None;
        }
        if let (true, Some(own)) = (gtk4, info.extents) {
            info.extents = self.placed(o, &info.name, own);
        } else if let (COORD_SCREEN, Some(own)) = (coords, info.extents) {
            info.extents = Some(self.mended(o, info.role, own));
        }
        if gtk4 && info.name.is_empty() && !matches!(role(&info.role_name).0, "group" | "text" | "image") {
            info.name = self.labels(o).join(" ");
        }
        if let (ROOT, Some((_, windows)), Some(gtk4)) = (o.path.as_str(), &self.kids, &mut self.gtk4) {
            gtk4.tops.extend(windows.iter().cloned());
        }
        Ok(info)
    }

    fn children(&mut self, o: &ObjRef) -> Result<Vec<ObjRef>, String> {
        if let Some((_, kids)) = self.kids.take_if(|(of, _)| of == o) {
            return Ok(kids);
        }
        Ok(refs(self.call(&o.bus, &o.path, ACCESSIBLE, "GetChildren", &())?))
    }

    fn unanswered(&self) -> u32 {
        self.unanswered.get()
    }

    fn shows(&mut self, all: &[ObjRef]) -> bool {
        let asked = all
            .iter()
            .map(|o| self.send(o, ACCESSIBLE, "GetState", Ask::Nothing))
            .collect();
        self.wait(asked)
            .into_iter()
            .any(|s| read(s.map_err(e)).is_ok_and(|s: Vec<u32>| has_state(&s, state::SHOWING)))
    }

    fn sheet(&mut self, o: &ObjRef) -> Option<Vec<Vec<SheetCell>>> {
        let count: i32 = self.prop(&o.bus, &o.path, ACCESSIBLE, "ChildCount").ok()?;
        if count < SHEET_CELLS {
            return None;
        }
        let coords = self.coords;
        let cells = |s: &Self, of: Vec<Ask>, how: &'static str, iface: &'static str| -> Vec<Option<ObjRef>> {
            let asked = of.into_iter().map(|with| s.send(o, iface, how, with)).collect();
            let one = |a: zbus::Result<Message>| read(a.map_err(e)).ok().map(|k| refs(vec![k]).remove(0));
            s.wait(asked).into_iter().map(one).collect()
        };
        let rows = self.extents(o, coords).and_then(|[x, y, w, h]| {
            const IN: i32 = 3; // off the edge
            let ends = vec![
                Ask::Point(x + IN, y + IN, coords),
                Ask::Point(x + w - IN, y + h - IN, coords),
            ];
            let ends = cells(self, ends, "GetAccessibleAtPoint", COMPONENT);
            let mut at = ends.into_iter().map(|c| {
                let c = c?;
                cell_at(&self.prop::<String>(&c.bus, &c.path, ACCESSIBLE, "Name").ok()?)
            });
            let ((top, left), (low, right)) = (at.next()??, at.next()??);
            let wide = right - left + 1;
            if wide <= 0 || wide > CELLS_IN_VIEW || low < top {
                return None;
            }
            let low = low.min(top + CELLS_IN_VIEW / wide - 1);
            let all = (top..=low).flat_map(|r| (left..=right).map(move |c| Ask::Pair(r, c)));
            let all: Vec<ObjRef> = cells(self, all.collect(), "GetAccessibleAt", TABLE)
                .into_iter()
                .collect::<Option<_>>()?;
            let of = |iface, how, with: Ask| {
                let asked = all.iter().map(|c| self.send(c, iface, how, with)).collect();
                self.wait(asked).into_iter().map(|a| a.map_err(e))
            };
            let texts: Vec<String> = of(TEXT, "GetText", Ask::Pair(0, -1)) // no more than there is, or it is an error
                .map(|t| read(t).unwrap_or_default())
                .collect();
            let current = of(ACCESSIBLE, "GetState", Ask::Nothing)
                .map(|s| read(s).is_ok_and(|s: Vec<u32>| has_state(&s, state::FOCUSED)));
            let mut rows: Vec<Vec<SheetCell>> = vec![Vec::new(); (low - top + 1) as usize];
            for (i, ((obj, text), current)) in all.iter().zip(texts).zip(current).enumerate() {
                if current || !text.trim().is_empty() {
                    rows[i / wide as usize].push(SheetCell {
                        name: self.prop(&obj.bus, &obj.path, ACCESSIBLE, "Name").unwrap_or_default(),
                        text,
                        current,
                        obj: obj.clone(),
                        extents: None,
                    });
                }
            }
            rows.retain(|r| !r.is_empty());
            Some(rows)
        });
        let mut rows = rows.unwrap_or_default();
        for cell in rows.iter_mut().filter_map(|r| r.first_mut()) {
            cell.extents = self.extents(&cell.obj, coords);
            if let (COORD_SCREEN, Some(own)) = (coords, cell.extents) {
                cell.extents = Some(self.mended(&cell.obj, 0, own));
            }
        }
        Some(rows)
    }

    fn text(&mut self, o: &ObjRef, max: i32) -> Option<String> {
        self.call(&o.bus, &o.path, TEXT, "GetText", &(0i32, max)).ok()
    }

    fn placeholder(&mut self, o: &ObjRef) -> Option<String> {
        let all: std::collections::HashMap<String, String> =
            self.call(&o.bus, &o.path, ACCESSIBLE, "GetAttributes", &()).ok()?;
        // GTK, Firefox and Chromium name it "placeholder-text"; "placeholder" is the older spelling.
        ["placeholder-text", "placeholder"]
            .iter()
            .find_map(|k| all.get(*k).cloned())
    }

    fn stalls(&mut self, o: &ObjRef) -> bool {
        self.gtk(&o.bus) == 3
    }

    fn do_action(&mut self, o: &ObjRef, preferred: &[&str]) -> Result<(), String> {
        let actions: Vec<(String, String, String)> =
            offered(self.call(&o.bus, &o.path, ACTION, "GetActions", &()), "action")?;
        if actions.is_empty() {
            return Err(format!("{NOT_OFFERED} action"));
        }
        // GetActions lists the names in the desktop's language; GetName(i)
        // is the untranslated one that `preferred` holds (#1142).
        let localized: Vec<String> = actions.iter().map(|a| a.0.clone()).collect();
        let untranslated = |i: i32| -> Option<String> { self.call(&o.bus, &o.path, ACTION, "GetName", &(i,)).ok() };
        // Only a known press-like action: the first action of an unknown
        // element could do anything (delete, expand, open a menu).
        let index = press_action_index(actions.len(), &localized, untranslated, preferred)
            .ok_or_else(|| format!("{NOT_OFFERED} press action ({})", preferred.join(", ")))?;
        let unanswered = self.unanswered.get();
        let ok = match self.call(&o.bus, &o.path, ACTION, "DoAction", &(index,)) {
            // Pressed, and the answer comes when the dialog it opened is closed (Kate's "Save As...").
            Err(_) if self.unanswered.get() > unanswered => true,
            answer => answer?,
        };
        if ok {
            Ok(())
        } else {
            Err("bad_command: the action was refused".into())
        }
    }

    fn grab_focus(&mut self, o: &ObjRef) -> Result<(), String> {
        let ok: bool = offered(
            self.call(&o.bus, &o.path, COMPONENT, "GrabFocus", &()),
            "way to get the focus",
        )?;
        if ok {
            Ok(())
        } else {
            Err(format!("{NOT_OFFERED} focus to take"))
        }
    }

    fn show(&mut self, o: &ObjRef, focus: bool) -> Result<(), String> {
        const ANYWHERE: u32 = 6; // AtspiScrollType
        const NEAR: usize = 3; // a row takes the focus, not the text in it
        if let Ok(true) = self.call(&o.bus, &o.path, COMPONENT, "ScrollTo", &(ANYWHERE,)) {
            return Ok(());
        }
        // Where the app says how far away it is, the wheel does it better.
        let placed = |s: &mut Self| {
            s.extents(o, s.coords)
                .is_some_and(|r| r[0] != i32::MIN && r[1] != i32::MIN)
        };
        let mut at = o.clone();
        for _ in 0..NEAR {
            if !focus || placed(self) {
                break;
            }
            if self.grab_focus(&at).is_ok() {
                std::thread::sleep(Duration::from_millis(100));
                if placed(self) {
                    return Ok(());
                }
            }
            match self.parent(&at) {
                Some(parent) => at = parent,
                None => break,
            }
        }
        Err("cannot_scroll_to".into())
    }

    fn wants_keys(&mut self, o: &ObjRef) -> bool {
        self.prop::<String>(&o.bus, ROOT, APPLICATION, "ToolkitName")
            .is_ok_and(|toolkit| toolkit.eq_ignore_ascii_case("qt"))
    }

    fn cut_text(&mut self, o: &ObjRef, keep: i32) -> Result<(), String> {
        let count: i32 = self.prop(&o.bus, &o.path, TEXT, "CharacterCount")?;
        let gone: bool = self.call(&o.bus, &o.path, EDITABLE, "DeleteText", &(keep, count))?;
        gone.then_some(())
            .ok_or_else(|| "bad_command: the field keeps its text".into())
    }

    fn insert_text(&mut self, o: &ObjRef, text: &str, over: bool) -> Result<(), String> {
        let count: i32 = self.prop(&o.bus, &o.path, TEXT, "CharacterCount").unwrap_or(0);
        let selected = || -> Option<(i32, i32)> {
            let n: i32 = self.call(&o.bus, &o.path, TEXT, "GetNSelections", &()).ok()?;
            if n == 0 {
                return None;
            }
            let (a, b): (i32, i32) = self.call(&o.bus, &o.path, TEXT, "GetSelection", &(0i32,)).ok()?;
            Some((a.min(b), a.max(b)))
        };
        let old = if over { Some((0, count)) } else { selected() }.filter(|(a, b)| *a >= 0 && a < b);
        let position = if let Some((from, to)) = old {
            let gone: bool = self.call(&o.bus, &o.path, EDITABLE, "DeleteText", &(from, to))?;
            if !gone {
                return Err("bad_command: the field keeps its text".into());
            }
            from
        } else {
            let caret: i32 = self.prop(&o.bus, &o.path, TEXT, "CaretOffset").unwrap_or(-1);
            if caret >= 0 { caret } else { count }
        };
        let length = text.chars().count() as i32;
        let ok: bool = self.call(&o.bus, &o.path, EDITABLE, "InsertText", &(position, text, length))?;
        if ok {
            Ok(())
        } else {
            Err("bad_command: the field refused the text".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gtk_4_window_is_found_by_its_title_and_size() {
        let windows = [
            ([10, 20, 400, 300], "One".to_string()),
            ([500, 60, 200, 100], "Two".to_string()),
        ];
        // Its border counts double: what is in it is 5 px in, and says -5.
        assert_eq!(gtk4_corner(&windows, "One", [-5, -5, 400, 300]), Some([20, 30]));
        assert_eq!(gtk4_corner(&windows, "Two", [0, 0, 9, 9]), Some([500, 60]));
        assert_eq!(gtk4_corner(&windows, "New title", [0, 0, 200, 100]), Some([500, 60]));
        assert_eq!(
            gtk4_corner(&windows, "Three", [0, 0, 9, 9]),
            None,
            "no place rather than a wrong one"
        );
    }

    #[test]
    fn what_libreoffice_draws_itself_is_moved_below_its_menu_bar() {
        // A window at 57,50 with a menu bar 27 px high.
        let slip = Slip::new([57, 50, 1165, 673], [0, 27, 1165, 673], [57, 77, 1165, 673]).unwrap();
        assert_eq!(slip.mend([67, 60, 30, 30], [10, 37, 30, 30]), [67, 87, 30, 30]);
        assert_eq!(
            slip.mend([67, 87, 30, 30], [10, 37, 30, 30]),
            [67, 87, 30, 30],
            "GTK's own"
        );
        assert!(Slip::new([57, 50, 9, 9], [0, 0, 9, 9], [57, 50, 9, 9]).is_none());
        assert!(Slip::new([57, 50, 9, 9], [0, 0, 9, 9], [57, 60, 90, 9]).is_none());
    }

    #[test]
    fn only_a_question_the_app_does_not_know_did_nothing() {
        let not = offered::<()>(Err("at-spi: org.freedesktop.DBus.Error.NotSupported: ".into()), "focus");
        assert_eq!(not, Err(format!("{NOT_OFFERED} focus")));
        let late = Err("at-spi: I/O error: timed out".to_string());
        assert_eq!(offered::<()>(late.clone(), "focus"), late);
    }
}
