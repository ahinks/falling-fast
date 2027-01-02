//! Settings, "Is it ready?": one row for each part, what is missing, and the
//! section that fixes it. What only a try can tell (does the model answer, is
//! a browser connected) comes from the brain's command `check`.

use std::process::{Command, Stdio};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::settings;

/// What `fallingfast check` printed.
#[derive(Debug, Clone, PartialEq, Deserialize)]
struct Found {
    /// None: the model was not asked.
    model: Option<Tried>,
    /// Browsers connected; below 0 the brain did not say.
    browser: i64,
    voice: Heard,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct Tried {
    ok: bool,
    ms: f64,
    text: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct Heard {
    ok: bool,
    text: String,
}

/// What the rows need from the rest of Settings.
pub struct Facts<'a> {
    pub provider: &'a str,
    pub model: &'a str,
    /// The provider needs a key and has none.
    pub key_missing: bool,
    /// The brain's name for the chosen model: another choice makes an old answer void.
    pub spec: &'a str,
    /// The local pointer in use, in words; None without one.
    pub pointer: Option<String>,
    /// As skill.rs says it.
    pub skill: &'a str,
    pub talk_key: &'a str,
}

#[derive(Debug, Default)]
pub struct SetupCheck {
    working: bool,
    /// Only the browser is being looked for, without a word about it.
    looking: bool,
    model: Option<(String, Tried)>,
    browser: Option<i64>,
    voice: Option<Heard>,
    error: String,
}

/// One run of `check`, for a thread.
pub struct Job {
    pub command: Vec<String>,
    pub spec: String,
    pub ask_model: bool,
}

pub struct Outcome {
    spec: String,
    found: Result<Found, String>,
}

impl Job {
    /// Blocks: off the GUI thread. `env` is the brain's, keys included.
    pub fn run(self, env: Result<Vec<(String, String)>, String>) -> Outcome {
        let found = env.and_then(|env| self.ask(env));
        Outcome { spec: self.spec, found }
    }

    fn ask(&self, env: Vec<(String, String)>) -> Result<Found, String> {
        let (program, leading) = self
            .command
            .split_first()
            .ok_or("Falling Fast could not find its brain.")?;
        let mut cmd = Command::new(program);
        for name in settings::MANAGED_ENV {
            cmd.env_remove(name);
        }
        cmd.args(leading).args(["check", "--provider", &self.spec]);
        if self.ask_model {
            cmd.arg("--model");
        }
        cmd.envs(env).stdin(Stdio::null());
        crate::engines::no_window(&mut cmd);
        // Its own words stay out of the window: they could name a file or a key.
        let failed = "The check did not run. Start Falling Fast again, then try once more.";
        let out = cmd.output().map_err(|_| failed)?;
        serde_json::from_slice(&out.stdout).map_err(|_| failed.into())
    }
}

impl SetupCheck {
    /// None while one runs.
    pub fn begin(&mut self, command: &[String], spec: String, ask_model: bool) -> Option<Job> {
        if std::mem::replace(&mut self.working, true) {
            return None;
        }
        Some(Job {
            command: command.to_vec(),
            spec,
            ask_model,
        })
    }

    /// Look whether a browser is connected yet, and nothing else: the rows
    /// stay as they are meanwhile. None while one runs.
    pub fn look(&mut self, command: &[String], spec: String) -> Option<Job> {
        if self.working || std::mem::replace(&mut self.looking, true) {
            return None;
        }
        Some(Job {
            command: command.to_vec(),
            spec,
            ask_model: false,
        })
    }

    pub fn looked(&mut self, outcome: Outcome) {
        self.looking = false;
        if let Ok(found) = outcome.found {
            self.browser = Some(found.browser);
        }
    }

    /// Browsers connected when last asked.
    pub fn browsers(&self) -> Option<i64> {
        self.browser
    }

    pub fn done(&mut self, outcome: Outcome) {
        self.working = false;
        self.error.clear();
        match outcome.found {
            Ok(found) => {
                if let Some(tried) = found.model {
                    self.model = Some((outcome.spec, tried));
                }
                self.browser = Some(found.browser);
                self.voice = Some(found.voice);
            }
            Err(why) => self.error = why,
        }
    }

    /// What it said is about a key, server or model of before.
    pub fn forget(&mut self) {
        self.model = None;
        self.error.clear();
    }

    /// `state`: "ready", "todo" (it does not work without), "optional" or
    /// "unknown". `go` is the section of the window that fixes it.
    pub fn view(&self, facts: &Facts) -> Value {
        let row = |id: &str, title: &str, state: &str, text: String, go: &str| json!({"id": id, "title": title, "state": state, "text": text, "go": go});
        let mut rows = vec![self.model_row(facts, &row)];
        rows.push(match self.browser {
            Some(1..) => row(
                "browser",
                "Browser",
                "ready",
                "Connected. It works in tabs of its own.".into(),
                "",
            ),
            Some(0) => row(
                "browser",
                "Browser",
                "optional",
                "Not connected. Open your browser, or add the extension.".into(),
                "browser",
            ),
            _ => row("browser", "Browser", "unknown", "Not checked yet.".into(), "browser"),
        });
        rows.push(match &self.voice {
            Some(v) if v.ok => row(
                "voice",
                "Speaking",
                "ready",
                format!("Hold {} and speak.", facts.talk_key),
                "",
            ),
            Some(v) => row("voice", "Speaking", "optional", v.text.clone(), "models"),
            None => row("voice", "Speaking", "unknown", "Not checked yet.".into(), ""),
        });
        rows.push(match &facts.pointer {
            Some(name) => row("pointer", "Local pointer", "ready", name.clone(), ""),
            None => row(
                "pointer",
                "Local pointer",
                "optional",
                "Finds buttons on this computer, so your model reads fewer pictures.".into(),
                "engines",
            ),
        });
        match facts.skill {
            "" => {}
            "current" => rows.push(row(
                "skill",
                "Claude Code",
                "ready",
                "It has the skill to hand work over.".into(),
                "",
            )),
            _ => rows.push(row(
                "skill",
                "Claude Code",
                "optional",
                "Can hand browser and desktop work over, once it has the skill.".into(),
                "ais",
            )),
        }
        let took = match &self.model {
            Some((spec, tried)) if spec == facts.spec && tried.ok => format!("{:.1} s", (tried.ms / 1000.0).max(0.1)),
            _ => String::new(),
        };
        // Without the model's name in front: Get started has one thing to say.
        let why = match &self.model {
            Some((spec, tried)) if spec == facts.spec && !tried.ok => tried.text.as_str(),
            _ => "",
        };
        json!({"working": self.working, "error": self.error, "rows": rows, "took": took, "why": why})
    }

    fn model_row(&self, facts: &Facts, row: &dyn Fn(&str, &str, &str, String, &str) -> Value) -> Value {
        let put = |state: &str, text: String, go: &str| row("model", "Model", state, text, go);
        if facts.key_missing {
            return put("todo", format!("{} needs its key.", facts.provider), "models");
        }
        match &self.model {
            Some((spec, tried)) if spec == facts.spec && tried.ok => put(
                "ready",
                format!("{} answered in {}.", facts.model, seconds(tried.ms)),
                "",
            ),
            Some((spec, tried)) if spec == facts.spec => {
                put("todo", format!("{}: {}", facts.model, tried.text), "models")
            }
            _ => put("unknown", format!("{} is not tried yet.", facts.model), ""),
        }
    }
}

fn seconds(ms: f64) -> String {
    format!("{:.1} seconds", (ms / 1000.0).max(0.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> Facts<'static> {
        Facts {
            provider: "OpenRouter",
            model: "haiku",
            key_missing: false,
            spec: "openrouter:haiku",
            pointer: None,
            skill: "",
            talk_key: "Ctrl+Space",
        }
    }

    fn outcome(spec: &str, json: &str) -> Outcome {
        Outcome {
            spec: spec.into(),
            found: Ok(serde_json::from_str(json).unwrap()),
        }
    }

    fn state(view: &Value, id: &str) -> (String, String) {
        let row = view["rows"].as_array().unwrap().iter().find(|r| r["id"] == id).unwrap();
        (
            row["state"].as_str().unwrap().into(),
            row["text"].as_str().unwrap().into(),
        )
    }

    const GOOD: &str =
        r#"{"model": {"ok": true, "ms": 840, "text": ""}, "browser": 1, "voice": {"ok": true, "text": ""}}"#;

    #[test]
    fn a_good_check_makes_every_part_ready() {
        let mut check = SetupCheck::default();
        assert_eq!(state(&check.view(&facts()), "model").0, "unknown");
        assert!(check.begin(&[], "openrouter:haiku".into(), true).is_some());
        assert!(
            check.begin(&[], "openrouter:haiku".into(), true).is_none(),
            "one at a time"
        );
        check.done(outcome("openrouter:haiku", GOOD));
        assert_eq!(check.view(&facts())["took"], "0.8 s");
        assert_eq!(check.view(&facts())["why"], "");
        let view = check.view(&facts());
        assert_eq!(view["working"], false);
        assert_eq!(
            state(&view, "model"),
            ("ready".into(), "haiku answered in 0.8 seconds.".into())
        );
        assert_eq!(state(&view, "browser").0, "ready");
        assert_eq!(state(&view, "voice").1, "Hold Ctrl+Space and speak.");
        assert_eq!(state(&view, "pointer").0, "optional");
    }

    #[test]
    fn an_answer_counts_only_for_the_model_that_gave_it() {
        let mut check = SetupCheck::default();
        check.done(outcome("openrouter:other", GOOD));
        assert_eq!(state(&check.view(&facts()), "model").0, "unknown");
    }

    #[test]
    fn a_check_without_the_model_keeps_what_it_said_before() {
        let mut check = SetupCheck::default();
        check.done(outcome("openrouter:haiku", GOOD));
        check.done(outcome(
            "openrouter:haiku",
            r#"{"model": null, "browser": 0, "voice": {"ok": false, "text": "Off. Typing works."}}"#,
        ));
        let view = check.view(&facts());
        assert_eq!(state(&view, "model").0, "ready");
        assert_eq!(state(&view, "browser").0, "optional");
        assert_eq!(state(&view, "voice").1, "Off. Typing works.");
    }

    #[test]
    fn a_look_for_the_browser_changes_only_its_row() {
        let mut check = SetupCheck::default();
        assert!(check.look(&[], "openrouter:haiku".into()).is_some());
        assert!(check.look(&[], "openrouter:haiku".into()).is_none(), "one at a time");
        assert_eq!(check.view(&facts())["working"], false, "not said");
        assert!(
            check.begin(&[], "openrouter:haiku".into(), true).is_some(),
            "the person's own check does not wait for it"
        );
        check.looked(outcome("openrouter:haiku", GOOD));
        let view = check.view(&facts());
        assert_eq!((view["working"].as_bool(), check.browsers()), (Some(true), Some(1)));
        assert_eq!(state(&view, "browser").0, "ready");
        assert_eq!(state(&view, "model").0, "unknown");
        assert_eq!(state(&view, "voice").0, "unknown");
        assert!(
            check.look(&[], "openrouter:haiku".into()).is_none(),
            "the check tells it"
        );
    }

    #[test]
    fn a_missing_key_and_a_refused_one_are_to_do() {
        let mut check = SetupCheck::default();
        let missing = Facts {
            key_missing: true,
            ..facts()
        };
        assert_eq!(
            state(&check.view(&missing), "model"),
            ("todo".into(), "OpenRouter needs its key.".into())
        );
        check.done(outcome(
            "openrouter:haiku",
            r#"{"model": {"ok": false, "ms": 0, "text": "The key was refused. Paste it again."}, "browser": -1, "voice": {"ok": true, "text": ""}}"#,
        ));
        let view = check.view(&facts());
        assert_eq!(state(&view, "model").0, "todo");
        assert_eq!(state(&view, "browser").0, "unknown");
        check.forget();
        assert_eq!(state(&check.view(&facts()), "model").0, "unknown", "a new key");
    }

    #[test]
    fn a_check_that_cannot_run_says_so_and_can_be_tried_again() {
        let mut check = SetupCheck::default();
        let gone = ["/nonexistent/fallingfast".to_owned()];
        let job = check.begin(&gone, "x:y".into(), false).unwrap();
        check.done(job.run(Ok(vec![])));
        assert!(
            check.view(&facts())["error"]
                .as_str()
                .unwrap()
                .starts_with("The check did not run.")
        );
        let job = check.begin(&gone, "x:y".into(), false).unwrap();
        check.done(job.run(Err("The keyring is locked.".into())));
        assert_eq!(check.view(&facts())["error"], "The keyring is locked.");
    }

    #[cfg(unix)]
    #[test]
    fn it_reads_what_the_command_prints_and_passes_the_key_on() {
        let mut check = SetupCheck::default();
        let script = format!(r#"test "$A_KEY" = k && echo '{GOOD}'"#);
        let command = ["/bin/sh", "-c", &script].map(str::to_owned);
        let job = check.begin(&command, "openrouter:haiku".into(), true).unwrap();
        check.done(job.run(Ok(vec![("A_KEY".into(), "k".into())])));
        assert_eq!(state(&check.view(&facts()), "model").0, "ready");
    }
}
