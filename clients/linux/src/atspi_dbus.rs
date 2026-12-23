//! The AT-SPI bus over zbus (Linux only): the registry's applications, the
//! pid behind each connection, and per-object Accessible, Component, Text,
//! Action and EditableText calls. The walk rules live in `atspi`.
//!
//! Never run on real Linux by its author: cross-checked from macOS; the Xvfb
//! end-to-end test exercises it against at-spi2-core and a GTK app.

use std::cell::Cell;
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

use crate::atspi::{NodeInfo, ObjRef, Source, has_state, press_action_index, state};
use crate::display::{self, DisplayServer};

const REGISTRY: &str = "org.a11y.atspi.Registry";
const ROOT: &str = "/org/a11y/atspi/accessible/root";
const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const COMPONENT: &str = "org.a11y.atspi.Component";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const TEXT: &str = "org.a11y.atspi.Text";
const EDITABLE: &str = "org.a11y.atspi.EditableText";
const ACTION: &str = "org.a11y.atspi.Action";
/// ATSPI_COORD_TYPE_SCREEN and ATSPI_COORD_TYPE_WINDOW.
const COORD_SCREEN: u32 = 0;
const COORD_WINDOW: u32 = 1;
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
}

/// What goes with a question.
#[derive(Clone, Copy)]
enum Ask {
    Nothing,
    Number(u32),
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
        }
        Ok(src)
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
                    (COMPONENT, "GetExtents", Ask::Number(self.coords)),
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

    fn do_action(&mut self, o: &ObjRef, preferred: &[&str]) -> Result<(), String> {
        let actions: Vec<(String, String, String)> = self.call(&o.bus, &o.path, ACTION, "GetActions", &())?;
        if actions.is_empty() {
            return Err("bad_command: the element has no action".into());
        }
        // GetActions lists the names in the desktop's language; GetName(i)
        // is the untranslated one that `preferred` holds (#1142).
        let localized: Vec<String> = actions.iter().map(|a| a.0.clone()).collect();
        let untranslated = |i: i32| -> Option<String> { self.call(&o.bus, &o.path, ACTION, "GetName", &(i,)).ok() };
        // Only a known press-like action: the first action of an unknown
        // element could do anything (delete, expand, open a menu).
        let index = press_action_index(actions.len(), &localized, untranslated, preferred)
            .ok_or("bad_command: the element has no press action (click, press, activate, toggle, jump or open)")?;
        let ok: bool = self.call(&o.bus, &o.path, ACTION, "DoAction", &(index,))?;
        if ok {
            Ok(())
        } else {
            Err("bad_command: the action was refused".into())
        }
    }

    fn grab_focus(&mut self, o: &ObjRef) -> Result<(), String> {
        let ok: bool = self.call(&o.bus, &o.path, COMPONENT, "GrabFocus", &())?;
        if ok {
            Ok(())
        } else {
            Err("bad_command: focus was refused".into())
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
            let r: Result<(i32, i32, i32, i32), _> = s.call(&o.bus, &o.path, COMPONENT, "GetExtents", &(s.coords,));
            r.is_ok_and(|r| r.0 != i32::MIN && r.1 != i32::MIN)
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
            match self.prop::<(String, OwnedObjectPath)>(&at.bus, &at.path, ACCESSIBLE, "Parent") {
                Ok((bus, path)) if bus == o.bus => at.path = path.as_str().to_string(),
                _ => break,
            }
        }
        Err("cannot_scroll_to".into())
    }

    fn insert_text(&mut self, o: &ObjRef, text: &str) -> Result<(), String> {
        let caret: i32 = self.prop(&o.bus, &o.path, TEXT, "CaretOffset").unwrap_or(-1);
        let position = if caret >= 0 {
            caret
        } else {
            self.prop(&o.bus, &o.path, TEXT, "CharacterCount").unwrap_or(0)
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
