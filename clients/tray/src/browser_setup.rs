//! Settings, "Browser": connects the browser extension. The brain's command
//! `browser install` does all but the one step that only the user can do,
//! adding the extension in the browser; Settings then shows that step.

use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// What is left to do in one browser, as `browser install --json` prints it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub browser: String,
    /// The browser's own page for extensions. No program may open it for them.
    pub page: String,
    pub press: String,
    /// The folder (Firefox: the file) to pick there.
    pub pick: String,
    /// The folder as a file: address.
    pub open: String,
    /// It was found on this computer (an older brain does not say).
    #[serde(default = "yes")]
    pub installed: bool,
    /// Its page in the browser's store, once it is there: then one button does it.
    #[serde(default)]
    pub store: String,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum BrowserSetup {
    #[default]
    Idle,
    Working,
    Ready(Vec<Step>),
    Failed(String),
}

impl BrowserSetup {
    /// `connected`: how many browsers are, as far as anyone asked. `trouble`:
    /// why a store button did not open its page.
    pub fn view(&self, connected: Option<i64>, trouble: &str) -> Value {
        let (steps, error) = match self {
            Self::Ready(steps) if steps.is_empty() => (
                &[][..],
                "No Chrome, Edge, Chromium or Firefox was found. Start your browser once, then press Set up again.",
            ),
            Self::Ready(steps) => (&steps[..], trouble),
            Self::Failed(why) => (&[][..], why.as_str()),
            Self::Idle | Self::Working => (&[][..], ""),
        };
        json!({"working": *self == Self::Working, "steps": steps, "error": error,
               "connected": connected.unwrap_or(0).max(0)})
    }

    /// `page:Edge` or `pick:Edge`.
    pub fn copy(&self, kind: &str) -> Option<String> {
        let (what, browser) = kind.split_once(':')?;
        let Self::Ready(steps) = self else { return None };
        let step = steps.iter().find(|s| s.browser == browser)?;
        match what {
            "page" => Some(step.page.clone()),
            "pick" => Some(step.pick.clone()),
            _ => None,
        }
    }
}

/// Runs `<fallingfast> browser install --json`. Blocks: off the GUI thread.
pub fn run(command: &[String]) -> Result<Vec<Step>, String> {
    let failed = |why: String| format!("The browser could not be set up: {why}");
    let out = brain(command, &["install", "--json"]).map_err(failed)?;
    serde_json::from_slice(&out).map_err(|_| failed("its answer was not understood.".into()))
}

/// "Add to Edge": opens the store's page in that browser, which asks before it
/// adds anything. Blocks: off the GUI thread.
pub fn add(command: &[String], browser: &str) -> Result<(), String> {
    brain(command, &["add", browser]).map(drop)
}

/// What `<fallingfast> browser <args>` prints, or why it failed.
fn brain(command: &[String], args: &[&str]) -> Result<Vec<u8>, String> {
    let (program, leading) = command.split_first().ok_or("Falling Fast could not find its brain.")?;
    let mut cmd = Command::new(program);
    cmd.args(leading).arg("browser").args(args).stdin(Stdio::null());
    crate::engines::no_window(&mut cmd);
    let out = cmd.output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr);
        return Err(said.lines().last().unwrap_or("its command failed.").trim().to_owned());
    }
    Ok(out.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge() -> Step {
        Step {
            browser: "Edge".into(),
            page: "edge://extensions".into(),
            press: "turn on Developer mode, press Load unpacked".into(),
            pick: "/data/chrome".into(),
            open: "file:///data/chrome".into(),
            installed: true,
            store: String::new(),
        }
    }

    #[test]
    fn the_steps_can_be_shown_and_copied() {
        let setup = BrowserSetup::Ready(vec![edge()]);
        assert_eq!(setup.view(None, "")["steps"][0]["page"], "edge://extensions");
        for (asked, connected) in [(None, 0), (Some(-1), 0), (Some(2), 2)] {
            assert_eq!(setup.view(asked, "")["connected"], connected);
        }
        assert_eq!(setup.copy("page:Edge").as_deref(), Some("edge://extensions"));
        assert_eq!(setup.copy("pick:Edge").as_deref(), Some("/data/chrome"));
        assert_eq!(setup.copy("pick:Firefox"), None);
        assert_eq!(BrowserSetup::Idle.copy("page:Edge"), None);
    }

    #[test]
    fn no_browser_and_a_failure_are_said_plainly() {
        let none = BrowserSetup::Ready(vec![]).view(None, "");
        assert!(none["error"].as_str().unwrap().starts_with("No Chrome"));
        let gone = run(&["/nonexistent/fallingfast".to_owned()]).unwrap_err();
        assert!(gone.starts_with("The browser could not be set up: "), "{gone}");
    }

    #[cfg(unix)]
    #[test]
    fn it_reads_what_the_command_prints() {
        let line = serde_json::to_string(&[edge()]).unwrap();
        // The added words become $0 and on, which the script ignores.
        let command = ["/bin/sh", "-c", &format!("echo '{line}'")].map(str::to_owned);
        assert_eq!(run(&command).unwrap(), vec![edge()]);
        // An older brain leaves `installed` out: it is shown.
        let older = line.replace(",\"installed\":true,\"store\":\"\"", "");
        assert_ne!(older, line);
        let command = ["/bin/sh", "-c", &format!("echo '{older}'")].map(str::to_owned);
        assert_eq!(run(&command).unwrap(), vec![edge()]);
        let command = ["/bin/sh", "-c", "echo no room >&2; exit 1"].map(str::to_owned);
        assert_eq!(run(&command).unwrap_err(), "The browser could not be set up: no room");
    }

    #[cfg(unix)]
    #[test]
    fn the_store_button_names_its_browser_and_says_what_went_wrong() {
        let sh = |script: &str| ["/bin/sh", "-c", script, "sh"].map(str::to_owned);
        assert_eq!(add(&sh(r#"[ "$*" = "browser add Edge" ]"#), "Edge"), Ok(()));
        let why = add(&sh("echo Edge did not open. >&2; exit 1"), "Edge").unwrap_err();
        assert_eq!(why, "Edge did not open.");
        let step = Step {
            store: "https://store.example/x".into(),
            ..edge()
        };
        let shown = BrowserSetup::Ready(vec![step]).view(None, &why);
        assert_eq!(shown["steps"][0]["store"], "https://store.example/x");
        assert_eq!(shown["error"], "Edge did not open.");
    }
}
