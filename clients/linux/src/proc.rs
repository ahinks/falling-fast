//! Process identity on Linux: a pid plus its start time from /proc, so a
//! reused pid never passes as the bound target.

use fallingfast_client_core::privacy::ProcessProbe;

/// Field 22 (starttime, clock ticks since boot) of /proc/<pid>/stat. The
/// command name (field 2) is in parentheses and may hold spaces or ')', so
/// parse after the last ')'.
pub fn start_time_from_stat(stat: &str) -> Option<u64> {
    let rest = &stat[stat.rfind(')')? + 1..];
    // rest starts at field 3 (state); starttime is field 22, so index 19 here.
    rest.split_whitespace().nth(19)?.parse().ok()
}

/// Reads /proc on Linux; on other systems it knows no process.
pub struct ProcProbe;

impl ProcessProbe for ProcProbe {
    fn start_time(&self, pid: u32) -> Option<u64> {
        if cfg!(target_os = "linux") {
            std::fs::read_to_string(format!("/proc/{pid}/stat"))
                .ok()
                .as_deref()
                .and_then(start_time_from_stat)
        } else {
            None
        }
    }

    #[cfg(target_os = "linux")]
    fn screen_locked(&self) -> bool {
        lock::locked()
    }
}

/// The desktop's screen saver (KDE and others) and logind's `LockedHint`
/// (GNOME sets it too). Either one saying locked is enough; no answer is no.
#[cfg(target_os = "linux")]
mod lock {
    use std::sync::OnceLock;
    use std::time::Duration;

    use zbus::blocking::{Connection, connection::Builder};
    use zbus::zvariant::OwnedValue;

    fn bus(builder: zbus::Result<Builder<'static>>) -> Option<Connection> {
        builder.ok()?.method_timeout(Duration::from_millis(300)).build().ok()
    }

    pub fn locked() -> bool {
        static SESSION: OnceLock<Option<Connection>> = OnceLock::new();
        static SYSTEM: OnceLock<Option<Connection>> = OnceLock::new();
        let saver = SESSION.get_or_init(|| bus(Builder::session())).as_ref().and_then(|c| {
            c.call_method(
                Some("org.freedesktop.ScreenSaver"),
                "/org/freedesktop/ScreenSaver",
                Some("org.freedesktop.ScreenSaver"),
                "GetActive",
                &(),
            )
            .ok()?
            .body()
            .deserialize::<bool>()
            .ok()
        });
        if saver == Some(true) {
            return true;
        }
        let hint = SYSTEM.get_or_init(|| bus(Builder::system())).as_ref().and_then(|c| {
            let value: OwnedValue = c
                .call_method(
                    Some("org.freedesktop.login1"),
                    "/org/freedesktop/login1/session/auto",
                    Some("org.freedesktop.DBus.Properties"),
                    "Get",
                    &("org.freedesktop.login1.Session", "LockedHint"),
                )
                .ok()?
                .body()
                .deserialize()
                .ok()?;
            bool::try_from(value).ok()
        });
        hint == Some(true)
    }
}

/// The names a process answers to for `--private`: /proc/PID/comm and the
/// file name of /proc/PID/exe. Empty off Linux.
pub fn names(pid: u32) -> Vec<String> {
    let mut out = Vec::new();
    if !cfg!(target_os = "linux") {
        return out;
    }
    if let Ok(comm) = std::fs::read_to_string(format!("/proc/{pid}/comm")) {
        out.push(comm.trim().to_string());
    }
    if let Ok(exe) = std::fs::read_link(format!("/proc/{pid}/exe"))
        && let Some(name) = exe_name(&exe.to_string_lossy())
        && !out.contains(&name)
    {
        out.push(name);
    }
    out.retain(|n| !n.is_empty());
    out
}

/// File name of an executable path; drops the " (deleted)" suffix /proc adds.
pub fn exe_name(path: &str) -> Option<String> {
    let path = path.strip_suffix(" (deleted)").unwrap_or(path);
    path.rsplit('/').next().filter(|n| !n.is_empty()).map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exe_names() {
        assert_eq!(exe_name("/usr/bin/gedit"), Some("gedit".into()));
        assert_eq!(exe_name("/opt/app/bin/app (deleted)"), Some("app".into()));
        assert_eq!(exe_name("/"), None);
    }

    #[test]
    fn parses_start_time_even_with_odd_command_names() {
        let stat = "4242 (my app) (x)) S 1 4242 4242 0 -1 4194560 1000 0 0 0 12 3 0 0 20 0 4 0 987654 123456789 2000";
        assert_eq!(start_time_from_stat(stat), Some(987654));
        assert_eq!(start_time_from_stat("garbage"), None);
        assert_eq!(start_time_from_stat("1 (x) S 1 2"), None);
    }
}
