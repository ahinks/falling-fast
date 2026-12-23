//! Hiding apps on Wayland with KDE Plasma 6.6 or later. The portal says
//! nothing about where windows are, so the client cannot paint them black.
//! KWin can leave a window out of every capture (`excludeFromCapture`); a
//! small KWin script (`kwin_hide.js`) sets that for the listed apps while
//! this process runs. Other Wayland desktops have no such thing: there
//! [`works`](KwinHide::works) stays false and nothing is claimed.
//!
//! The script asks this process for the list every three seconds and undoes its
//! work once this process's D-Bus name is gone, so a crash leaves nothing
//! hidden. Tried on KWin 6.6.7.

use fallingfast_client_core::privacy::app_key;

const SCRIPT: &str = include_str!("kwin_hide.js");

/// The list as the script gets it: normalized names, one per line.
pub fn keys(names: &[String]) -> String {
    let keys: Vec<String> = names.iter().map(|n| app_key(n)).filter(|k| !k.is_empty()).collect();
    keys.join("\n")
}

/// The script for the process that owns the bus name `owner`, starting with
/// `names`.
pub fn script(owner: &str, names: &[String]) -> String {
    // JSON string escapes, so no name can leave its string.
    let text = |s: &str| {
        let mut out = String::from("\"");
        for c in s.chars() {
            match c {
                '"' | '\\' => out.extend(['\\', c]),
                c if c.is_control() || c == '\u{2028}' || c == '\u{2029}' => {
                    out.push_str(&format!("\\u{:04x}", c as u32));
                }
                c => out.push(c),
            }
        }
        out.push('"');
        out
    };
    let list: Vec<String> = keys(names).lines().map(text).collect();
    SCRIPT
        .replacen("@OWNER@", &text(owner), 1)
        .replacen("@NAMES@", &format!("[{}]", list.join(", ")), 1)
}

#[cfg(target_os = "linux")]
pub use live::{KwinHide, running, start};

#[cfg(target_os = "linux")]
mod live {
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex, OnceLock, PoisonError};
    use std::thread;
    use std::time::{Duration, Instant};

    use fallingfast_client_core::privacy::HideList;
    use zbus::blocking::Connection;

    use super::{keys, script};

    /// The script reports every three seconds; this long without one and it is gone.
    const STALE: Duration = Duration::from_secs(10);
    /// How often a script that is gone (KWin restarted) or did not load is
    /// loaded again.
    const RETRY: Duration = Duration::from_secs(10);
    const PATH: &str = "/org/fallingfast/Hide";

    #[derive(Clone, Default)]
    struct State {
        list: HideList,
        /// When the script last reported, and whether this KWin can hide.
        seen: Arc<Mutex<Option<(Instant, bool)>>>,
    }

    impl State {
        /// What the script last said, while it still reports.
        fn report_now(&self) -> Option<bool> {
            let seen = *self.seen.lock().unwrap_or_else(PoisonError::into_inner);
            seen.filter(|(at, _)| at.elapsed() < STALE).map(|(_, can)| can)
        }
    }

    #[zbus::interface(name = "org.fallingfast.Hide")]
    impl State {
        fn names(&self) -> String {
            keys(&self.list.get())
        }

        fn report(&self, can_hide: bool) {
            *self.seen.lock().unwrap_or_else(PoisonError::into_inner) = Some((Instant::now(), can_hide));
        }
    }

    /// The running hiding of this process.
    pub struct KwinHide(State);

    impl KwinHide {
        /// KWin is hiding the listed apps now.
        pub fn works(&self) -> bool {
            self.0.report_now() == Some(true)
        }
    }

    static HIDE: OnceLock<KwinHide> = OnceLock::new();

    /// This process's hiding, if it was started.
    pub fn running() -> Option<&'static KwinHide> {
        HIDE.get()
    }

    /// Start hiding `list` (edits of it count within three seconds) for as long
    /// as this process runs. Once per process; returns at once.
    pub fn start(list: HideList) -> &'static KwinHide {
        HIDE.get_or_init(|| {
            let state = State {
                list,
                ..State::default()
            };
            let serving = state.clone();
            let started = thread::Builder::new()
                .name("kwin-hide".into())
                .spawn(move || run(serving));
            if let Err(e) = started {
                eprintln!("fallingfast: hiding apps did not start: {e}");
            }
            KwinHide(state)
        })
    }

    fn run(state: State) {
        let connected = zbus::blocking::connection::Builder::session()
            .and_then(|b| b.serve_at(PATH, state.clone()))
            .and_then(|b| b.method_timeout(Duration::from_secs(5)).build());
        let Ok(conn) = connected else {
            return; // no session bus: `works` stays false
        };
        let mut told = String::new();
        loop {
            // It never gives up: `works` says no meanwhile, and one failure
            // at login must not leave the apps in the pictures all day.
            if state.report_now().is_none()
                && kwin_runs(&conn)
                && let Err(e) = load(&conn, &state.list)
                && e != told
            {
                eprintln!("fallingfast: KWin does not hide apps yet: {e}");
                told = e;
            }
            thread::sleep(RETRY);
        }
    }

    /// Another desktop has none, and at login it may only be late.
    fn kwin_runs(conn: &Connection) -> bool {
        let bus = Some("org.freedesktop.DBus");
        conn.call_method(bus, "/org/freedesktop/DBus", bus, "NameHasOwner", &("org.kde.KWin",))
            .is_ok_and(|m| m.body().deserialize().unwrap_or(false))
    }

    fn kwin<B>(conn: &Connection, method: &str, body: &B) -> Result<zbus::Message, String>
    where
        B: serde::Serialize + zbus::zvariant::DynamicType,
    {
        conn.call_method(
            Some("org.kde.KWin"),
            "/Scripting",
            Some("org.kde.kwin.Scripting"),
            method,
            body,
        )
        .map_err(|e| format!("{method}: {e}"))
    }

    fn load(conn: &Connection, list: &HideList) -> Result<(), String> {
        let owner = conn.unique_name().ok_or("no bus name")?.to_string();
        let folder = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .ok_or("XDG_RUNTIME_DIR is not set")?;
        let plugin = format!("fallingfast-hide-{}", std::process::id());
        let file = folder.join(format!("{plugin}.js"));
        std::fs::write(&file, script(&owner, &list.get())).map_err(|e| e.to_string())?;
        let at = file.to_string_lossy();
        kwin(conn, "unloadScript", &(plugin.as_str(),))?;
        // The unload above takes effect on KWin's next turn.
        thread::sleep(Duration::from_millis(200));
        let loaded = kwin(conn, "loadScript", &(at.as_ref(), plugin.as_str()))?;
        let id: i32 = loaded.body().deserialize().map_err(|e| e.to_string())?;
        if id < 0 {
            return Err("KWin did not load the script".into());
        }
        kwin(conn, "start", &())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_carries_the_owner_and_normalized_names_as_strings() {
        let names = vec!["Proton Pass".to_string(), "a\"];evil();//".into(), " ".into()];
        let js = script(":1.42", &names);
        assert!(js.contains(r#"const OWNER = ":1.42";"#), "{js}");
        assert!(js.contains(r#"let names = ["protonpass", "a\"];evil();//"];"#), "{js}");
        assert!(!js.contains("@OWNER@") && !js.contains("@NAMES@"));
        assert_eq!(keys(&names[..1]), "protonpass");
    }
}
