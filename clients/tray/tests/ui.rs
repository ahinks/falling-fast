//! The popover's controller (`ui::Assistants`) with real assistant threads
//! against a small scripted brain on the wire: routing to cards, refusals,
//! "Brain disconnected", modes, the input lease, automatic close, the
//! shared capture letting go of its last frame, and what the overlay shows
//! (drops, ink, the confirm pill). No Qt here: the QObject in
//! `ui.rs` only forwards to this controller.

use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use fallingfast_client_core::ClientConfig;
use fallingfast_client_core::backend::{Accessibility, Capture, Frame};
use fallingfast_client_core::fakes::{FIXTURE_JPEG, FIXTURE_SIZE, FakeAccessibility, FakeProbe};
use fallingfast_client_core::privacy::{CapturePlan, CaptureScope, ProcessProbe, TargetBinding, WindowInfo};
use fallingfast_client_core::protocol::{DisplayInfo, Mode};
use fallingfast_client_core::safety::ConfirmPolicy;
use fallingfast_tray::answers::Keep;
use fallingfast_tray::assistant::{AssistantHandle, leased_backends};
use fallingfast_tray::brain::BrainSupervisor;
use fallingfast_tray::capture::SharedCapture;
use fallingfast_tray::coordinator::{ALL_BUSY, AUTO_CLOSE_S, AssistantId, QUEUE_FULL};
use fallingfast_tray::launch::{self, Backends};
use fallingfast_tray::lease::{Lease, shared_input};
use fallingfast_tray::overlay::{QtScreen, screens};
use fallingfast_tray::platform::{App, Opened};
use fallingfast_tray::secrets::Secrets;
use fallingfast_tray::settings::Settings;
use fallingfast_tray::ui::{
    Assistants, BRAIN_DISCONNECTED, Card, DRIVE_NEEDS_FULL_SCREEN, INK_HOLD_S, NO_APP_CHOSEN, OverlayView, SessionSpec,
    Spawn, Target,
};
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(20);
const APP: TargetBinding = TargetBinding {
    pid: 4242,
    start_time: 1,
};

// ------------------------------------------------------------------ a brain on the wire

/// Opens sessions and runs requests by their first word: `hold` starts a
/// task that runs until stopped, `finish` starts one that is done at once,
/// `draw` circles (100, 100) and clicks (50, 60) on the last frame and is
/// done at the next frame (`drawclear`: then sends `clear` with no frame at
/// the next frame, and is done at the one after), `confirm` asks before "Delete 12 files" (7 s).
/// `elsewhere` asks the same, and is answered in the browser soon after.
/// `await` asks a question that waits (600 s); `await and close` gives up on
/// it after a second.
/// Records each session's messages.
struct Brain {
    url: String,
    log: Arc<Mutex<Vec<Vec<Value>>>>,
}

impl Brain {
    fn start() -> Brain {
        Self::listen(TcpListener::bind("127.0.0.1:0").expect("bind"))
    }

    fn listen(listener: TcpListener) -> Brain {
        let url = format!("ws://{}/v1/session", listener.local_addr().expect("addr"));
        let log: Arc<Mutex<Vec<Vec<Value>>>> = Arc::default();
        let sessions = log.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let log = sessions.clone();
                thread::spawn(move || serve(stream, log));
            }
        });
        Brain { url, log }
    }

    /// The mode of the session that got `request`.
    fn mode_of(&self, request: &str) -> Option<String> {
        self.log
            .lock()
            .expect("log")
            .iter()
            .find(|s| s.iter().any(|e| e["data"]["text"] == request))
            .and_then(|s| s.first())
            .map(|create| create["data"]["mode"].as_str().unwrap_or("").to_string())
    }

    /// Every message of `kind` the brain got.
    fn got(&self, kind: &str) -> Vec<Value> {
        self.log
            .lock()
            .expect("log")
            .iter()
            .flatten()
            .filter(|e| e["type"] == kind)
            .cloned()
            .collect()
    }

    fn requests(&self) -> Vec<String> {
        self.log
            .lock()
            .expect("log")
            .iter()
            .flatten()
            .filter(|e| e["type"] == "input.text.append")
            .map(|e| e["data"]["text"].as_str().unwrap_or("").to_string())
            .collect()
    }
}

fn serve(stream: TcpStream, log: Arc<Mutex<Vec<Vec<Value>>>>) {
    let Ok(mut ws) = tungstenite::accept(stream) else {
        return;
    };
    let n = {
        let mut sessions = log.lock().expect("log");
        sessions.push(Vec::new());
        sessions.len()
    };
    let mut task = 0;
    // After a quick one, the brain repeats its last report before the next
    // request's (as the brain does with its task list).
    let mut repeat: Option<Value> = None;
    // The last frame's number, and the task that ends at the next frame.
    let (mut frame, mut ends_at_next_frame) = (0, false);
    let mut clears_at_next_frame = false;
    let send = |ws: &mut tungstenite::WebSocket<TcpStream>, kind: &str, data: Value| {
        let env = json!({"type": kind, "id": "e", "session": format!("s_{n}"), "ts": 1.0, "data": data});
        ws.send(tungstenite::Message::text(env.to_string()))
    };
    loop {
        let text = match ws.read() {
            Ok(tungstenite::Message::Text(t)) => t.as_str().to_string(),
            Ok(_) => continue,
            Err(_) => return,
        };
        let Ok(event) = serde_json::from_str::<Value>(&text) else {
            return;
        };
        log.lock().expect("log")[n - 1].push(event.clone());
        let reply = match event["type"].as_str() {
            Some("session.create") => send(
                &mut ws,
                "session.created",
                json!({"session": format!("s_{n}"), "brain": "wire", "learned": true}),
            ),
            Some("input.text.append") if event["data"]["add"] == true => {
                let heard = event["data"]["text"].as_str().unwrap_or("");
                if heard.contains("late") {
                    let refused = json!({"code": "cannot_add", "message": "That task had just ended."});
                    send(&mut ws, "error", refused)
                } else {
                    send(&mut ws, "say", json!({"text": format!("Now {heard}")}))
                }
            }
            Some("input.text.append") => {
                task += 1;
                let title = event["data"]["text"].as_str().unwrap_or("").to_string();
                if let Some(earlier) = repeat.take()
                    && send(&mut ws, "task.updated", earlier).is_err()
                {
                    return;
                }
                if title.starts_with("quick") {
                    // As the brain reports an instant command: done, never active.
                    let usage = json!({"model_calls": 0, "elapsed_ms": 0, "instant": true, "scope": []});
                    let done = json!({"task_id": task, "state": "done", "title": title, "usage": usage});
                    if send(&mut ws, "task.updated", done.clone()).is_err() {
                        return;
                    }
                    repeat = Some(done);
                    continue;
                }
                let active = json!({"task_id": task, "state": "active", "title": title});
                let done = json!({"task_id": task, "state": "done", "title": title});
                send(&mut ws, "task.updated", active).and_then(|()| {
                    if let Some(words) = title.strip_prefix("tell ") {
                        send(&mut ws, "say", json!({"text": words}))?;
                    }
                    if title.starts_with("teach") || title.starts_with("again") {
                        let learned = if title.starts_with("teach") {
                            json!({"state": "offer", "steps": 2, "ends": "", "plan": ["Press \"A\"", "Press \"B\""]})
                        } else {
                            json!({"state": "replayed", "steps": 2, "of": 2})
                        };
                        let done = json!({"task_id": task, "state": "done", "title": title, "learned": learned});
                        send(&mut ws, "task.updated", done)
                    } else if title.starts_with("finish") || title.starts_with("tell ") || title == "open Kate" {
                        send(&mut ws, "task.updated", done)
                    } else if title.starts_with("schedule") {
                        // Listed, then due while the task that asked still runs.
                        let row = json!({"id": 7, "kind": "run", "text": "finish the backup", "when": "18:00 today",
                                         "due": 1.0, "repeat": ""});
                        let watch = json!({"id": 8, "kind": "watch", "text": "Build passed", "what": "appear",
                                           "when": "for up to an hour", "due": 2.0, "repeat": ""});
                        let held = title.ends_with("and hold");
                        send(&mut ws, "schedule.list", json!({"items": [row, watch]}))
                            .and_then(|()| send(&mut ws, "schedule.due", json!({"id": 7, "text": "finish the backup"})))
                            .and_then(|()| {
                                let said = json!({"id": 9, "entry": "remind", "state": "due", "text": "Reminder: tea"});
                                send(&mut ws, "schedule.notice", said)
                            })
                            .and_then(|()| {
                                if held {
                                    return Ok(());
                                }
                                thread::sleep(Duration::from_millis(200));
                                send(&mut ws, "task.updated", done)
                            })
                    } else if title.starts_with("instant") {
                        let usage = json!({"model_calls": 0, "elapsed_ms": 120, "instant": true, "scope": ["planner"]});
                        let done = json!({"task_id": task, "state": "done", "title": title, "usage": usage});
                        send(&mut ws, "task.updated", done)
                    } else if let Some(verdict) = verdict_for(&title) {
                        // An instant step with what the brain could read about it.
                        let state = if verdict["kind"] == "did_not_happen" {
                            "stopped"
                        } else {
                            "done"
                        };
                        let done = json!({"task_id": task, "state": state, "title": title, "verdict": verdict});
                        send(&mut ws, "task.updated", done)
                    } else if title.starts_with("draw") {
                        if title.starts_with("drawclear") {
                            clears_at_next_frame = true;
                        } else {
                            ends_at_next_frame = true;
                        }
                        let cmds = json!({"cmds": [
                            {"cmd_id": "c1", "line": "circle 100 100 20", "frame_seq": frame, "mode": "dry-run"},
                            {"cmd_id": "c2", "line": "click 50 60", "frame_seq": frame, "mode": "dry-run",
                             "target": {"x": 50, "y": 60, "display": 1}},
                        ]});
                        send(&mut ws, "computer.commands", cmds)
                    } else if title.starts_with("breaks") {
                        // As the brain ends a task that failed: why, that it
                        // stopped, and that it is idle again.
                        let why = json!({"code": "timeout", "message": "The model did not answer."});
                        let stopped = json!({"task_id": task, "state": "stopped", "title": title});
                        send(&mut ws, "computer.label.updated", json!({"label": "Working"}))
                            .and_then(|()| send(&mut ws, "error", why))
                            .and_then(|()| send(&mut ws, "task.updated", stopped))
                            .and_then(|()| send(&mut ws, "computer.label.updated", json!({"label": "Listening"})))
                    } else if title.starts_with("works") {
                        send(&mut ws, "computer.label.updated", json!({"label": "Working"}))
                            .and_then(|()| send(&mut ws, "task.updated", done))
                            .and_then(|()| send(&mut ws, "computer.label.updated", json!({"label": "Listening"})))
                    } else if title.starts_with("confirm") {
                        let ask = json!({"confirm_id": "k1", "summary": "Delete 12 files", "countdown_s": 7.0});
                        send(&mut ws, "confirm.request", ask)
                    } else if title.starts_with("await") {
                        let ask = json!({"confirm_id": format!("w{task}"), "summary": "Send the mail",
                                         "countdown_s": 600.0, "waits": true});
                        send(&mut ws, "confirm.request", ask).and_then(|()| {
                            if !title.ends_with("close") {
                                return Ok(());
                            }
                            thread::sleep(Duration::from_secs(1));
                            send(&mut ws, "confirm.closed", json!({"confirm_id": format!("w{task}")}))
                        })
                    } else if title.starts_with("elsewhere") {
                        let ask = json!({"confirm_id": "k2", "summary": "Delete 12 files", "countdown_s": 7.0});
                        send(&mut ws, "confirm.request", ask).and_then(|()| {
                            thread::sleep(Duration::from_millis(300));
                            send(&mut ws, "confirm.closed", json!({"confirm_id": "k2"}))
                        })
                    } else {
                        Ok(())
                    }
                })
            }
            Some("media.frame.meta") => {
                frame = event["data"]["seq"].as_u64().unwrap_or(0);
                if std::mem::take(&mut clears_at_next_frame) {
                    ends_at_next_frame = true;
                    // No frame_seq: a clear needs none.
                    let clear = json!({"cmds": [{"cmd_id": "c3", "line": "clear", "mode": "dry-run"}]});
                    send(&mut ws, "computer.commands", clear)
                } else if std::mem::take(&mut ends_at_next_frame) {
                    send(
                        &mut ws,
                        "task.updated",
                        json!({"task_id": task, "state": "done", "title": ""}),
                    )
                } else {
                    Ok(())
                }
            }
            Some("schedule.set") if event["data"]["run"].is_u64() => {
                task += 1;
                let done = json!({"task_id": task, "state": "done", "title": "finish the backup"});
                let active = json!({"task_id": task, "state": "active", "title": "finish the backup"});
                send(&mut ws, "schedule.list", json!({"items": []}))
                    .and_then(|()| send(&mut ws, "task.updated", active))
                    .and_then(|()| send(&mut ws, "task.updated", done))
            }
            Some("learned.set") => {
                let one = json!({"id": "a1", "request": "teach me", "name": "", "where": "", "on": true, "ends": "",
                                 "steps": ["Press \"A\""], "uses": 0, "used": 1.0, "saved_tokens": 0});
                let list = json!({"on": true, "auto": false, "learned": [one]});
                send(&mut ws, "learned.list", list)
            }
            Some("confirm.reply") if event["data"]["confirm_id"] != "k2" => {
                let state = if event["data"]["approved"] == true {
                    "done"
                } else {
                    "stopped"
                };
                let end = json!({"task_id": task, "state": state, "title": ""});
                send(&mut ws, "task.updated", end)
            }
            Some("computer.input.nack") => {
                let stopped = json!({"task_id": task, "state": "stopped", "title": ""});
                send(&mut ws, "task.updated", stopped)
            }
            _ => Ok(()),
        };
        if reply.is_err() {
            return;
        }
    }
}

/// The verdict the scripted brain gives a request by its first word:
/// `opened` was seen to happen, `pressed` was only sent, `unseen` could not
/// be checked, `unmoved` did not happen.
fn verdict_for(title: &str) -> Option<Value> {
    let (kind, basis, reason) = match title.split_whitespace().next()? {
        "opened" => ("happened", "observed", ""),
        "pressed" => ("happened", "delivered", ""),
        "unseen" => ("cannot_tell", "observed", "no scroll bar to read"),
        "unmoved" => ("did_not_happen", "observed", "the page did not move."),
        _ => return None,
    };
    Some(json!({"kind": kind, "basis": basis, "reason": reason}))
}

// ------------------------------------------------------------------ the controller

/// A capture source with a fixture frame (core's fake is not `Send`).
struct Fixture;

impl Capture for Fixture {
    fn displays(&self) -> Vec<DisplayInfo> {
        vec![DisplayInfo {
            id: 1,
            width_pt: FIXTURE_SIZE[0] as f64,
            height_pt: FIXTURE_SIZE[1] as f64,
            scale: 1.0,
            origin: [0.0, 0.0],
        }]
    }
    fn display_bounds(&self, _display: u32) -> Option<[f64; 4]> {
        Some([0.0, 0.0, FIXTURE_SIZE[0] as f64, FIXTURE_SIZE[1] as f64])
    }
    fn windows(&self) -> Vec<WindowInfo> {
        Vec::new()
    }
    fn grab(&mut self, _display: u32, _plan: &CapturePlan) -> Result<Frame, String> {
        Ok(Frame {
            jpeg: FIXTURE_JPEG.to_vec(),
            width: FIXTURE_SIZE[0],
            height: FIXTURE_SIZE[1],
            owner: None,
        })
    }
}

struct Harness {
    ui: Assistants,
    /// Sessions opened, per assistant id.
    opened: Arc<Mutex<Vec<(AssistantId, SessionSpec)>>>,
    screen: Arc<SharedCapture>,
    start: Instant,
}

impl Harness {
    fn new(url: &str, mode: Mode) -> Harness {
        let lease = Arc::new(Mutex::new(Lease::new()));
        let input = shared_input(Box::new(SendInput));
        let screen = SharedCapture::full_screen(Box::new(Fixture));
        let opened: Arc<Mutex<Vec<(AssistantId, SessionSpec)>>> = Arc::default();
        let (url, log, stream, spawn_lease) = (url.to_string(), opened.clone(), screen.clone(), lease.clone());
        let spawn: Spawn = Box::new(move |id, spec| {
            log.lock().expect("log").push((id, spec.clone()));
            let mut cfg = ClientConfig::new(&format!("fallingfast-tray/{}", env!("CARGO_PKG_VERSION")));
            cfg.platform = Some("linux".into());
            cfg.confirm = ConfirmPolicy::Ask;
            cfg.mode = spec.mode;
            cfg.learned = true;
            cfg.schedule = true;
            if let Some(target) = &spec.target {
                cfg.scope = CaptureScope::Private {
                    display: 1,
                    binding: target.binding,
                    name: target.name.clone(),
                };
            }
            let backends = leased_backends(id, stream.clone(), input.clone(), spawn_lease.clone(), own);
            Ok((AssistantHandle::spawn(id, cfg, &url, backends), stream.clone()))
        });
        let ui = Assistants::new(mode, lease, spawn).expect("first assistant");
        Harness {
            ui,
            opened,
            screen,
            start: Instant::now(),
        }
    }

    fn now(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }

    fn submit(&mut self, text: &str) {
        let now = self.now();
        self.ui.submit(text, now);
    }

    /// Apply events until `ok` holds for the cards.
    fn until(&mut self, what: &str, mut ok: impl FnMut(&[Card]) -> bool) {
        let deadline = Instant::now() + WAIT;
        loop {
            let now = self.now();
            self.ui.drain(now);
            let cards = self.ui.cards();
            if ok(&cards) {
                return;
            }
            assert!(Instant::now() < deadline, "{what}: {cards:#?}");
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// Apply events until `ok` holds for the overlay.
    fn overlay_until(&mut self, what: &str, mut ok: impl FnMut(&OverlayView) -> bool) {
        let deadline = Instant::now() + WAIT;
        loop {
            let now = self.now();
            self.ui.drain(now);
            let view = self.ui.overlay();
            if ok(&view) {
                return;
            }
            assert!(Instant::now() < deadline, "{what}: {view:#?}");
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn opened(&self) -> Vec<(AssistantId, SessionSpec)> {
        self.opened.lock().expect("opened").clone()
    }
}

fn own() -> (Box<dyn Accessibility>, Box<dyn ProcessProbe>) {
    let probe = FakeProbe::default();
    probe.alive.borrow_mut().insert(APP.pid, APP.start_time);
    (Box::new(FakeAccessibility::default()), Box::new(probe))
}

/// Core's fake input is not `Send`. Nothing here posts input that matters.
struct SendInput;

impl fallingfast_client_core::backend::Input for SendInput {
    fn name(&self) -> &'static str {
        "test"
    }
    fn post(
        &mut self,
        _events: &[fallingfast_client_core::plan::PlannedEvent],
        _mode: Mode,
        _target: Option<TargetBinding>,
    ) -> Result<&'static str, String> {
        Ok("test")
    }
    fn let_go(&mut self) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }
}

fn card(cards: &[Card], aid: u8) -> &Card {
    cards
        .iter()
        .find(|c| c.aid == aid)
        .unwrap_or_else(|| panic!("no card {aid}: {cards:#?}"))
}

fn connected(cards: &[Card]) -> bool {
    cards.iter().all(|c| c.status != BRAIN_DISCONNECTED)
}

fn ids(cards: &[Card]) -> Vec<u8> {
    cards.iter().map(|c| c.aid).collect()
}

// ------------------------------------------------------------------ tests

#[test]
fn a_change_reaches_the_running_task_and_does_not_queue() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    h.submit("hold one");
    h.until("running", |c| c[0].status == "Working");
    h.submit("actually, the blue one");
    h.until("the change", |c| c[0].detail == "Now actually, the blue one");
    let cards = h.ui.cards();
    assert_eq!(
        (card(&cards, 0).queued, card(&cards, 0).title.as_str()),
        (0, "hold one")
    );
    // Refused by the brain: shown, and the task is no failure for it.
    h.submit("no, too late");
    h.until("the refusal", |c| c[0].detail == "That task had just ended.");
    assert_eq!(card(&h.ui.cards(), 0).status, "Working");
    h.submit("then close Mail");
    assert_eq!(card(&h.ui.cards(), 0).queued, 1);
}

#[test]
fn requests_fill_cards_sorted_by_id_with_queue_counts() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    h.submit("hold one");
    h.submit("meanwhile hold two");
    h.until("two running", |c| {
        c.len() == 2 && c.iter().all(|c| c.status == "Working")
    });
    // The second is selected now: more requests queue behind it.
    h.submit("hold three");
    h.submit("hold four");
    let cards = h.ui.cards();
    assert_eq!(ids(&cards), [0, 1]);
    assert_eq!((card(&cards, 0).queued, card(&cards, 1).queued), (0, 2));
    assert_eq!(card(&cards, 0).title, "hold one");
    assert_eq!(card(&cards, 1).number, 2);
    assert!(!card(&cards, 0).closable && card(&cards, 1).closable);

    // Open 2, close 1, open 1 again: the coordinator holds [0, 2, 1]; cards go by id.
    h.submit("meanwhile hold five");
    h.ui.close(AssistantId(1));
    h.submit("meanwhile hold six");
    h.until("three", |c| c.len() == 3);
    assert_eq!(ids(&h.ui.cards()), [0, 1, 2]);
    assert_eq!(card(&h.ui.cards(), 2).title, "hold five");
    assert_eq!(card(&h.ui.cards(), 1).title, "hold six");
}

#[test]
fn activity_lists_requests_newest_first_and_marks_instant_ones() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    h.submit("finish the first");
    h.until("first done", |c| c[0].status == "Done");
    h.submit("instant open downloads");
    h.until("instant done", |c| c[0].status == "Done" && c[0].instant);
    let rows = h.ui.activity();
    let titles: Vec<&str> = rows.iter().map(|r| r.title.as_str()).collect();
    assert_eq!(titles, ["instant open downloads", "finish the first"]);
    assert_eq!(rows[0].badges, ["Instant"]);
    assert_eq!(rows[0].calls, "No model");
    assert!(
        rows[1].badges.is_empty() && rows[1].calls.is_empty(),
        "no usage: nothing claimed"
    );
    // The next request clears the card's badge until it reports.
    h.submit("hold on");
    h.until("working", |c| c[0].status == "Working");
    assert!(!h.ui.cards()[0].instant);
    h.ui.clear_activity();
    assert!(h.ui.activity().is_empty());
}

#[test]
fn activity_keeps_the_answer_or_the_reason_after_the_card_moved_on() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    h.submit("tell me the colour");
    h.until("told", |c| c[0].status == "Done");
    h.submit("breaks at once");
    h.until("failed", |c| c[0].status == "Failed");
    h.submit("hold on");
    h.until("working", |c| c[0].status == "Working" && c[0].title == "hold on");
    let now = h.now();
    h.ui.stop(AssistantId(0), now);
    let rows = h.ui.activity();
    let ends: Vec<(&str, &str)> = rows.iter().map(|r| (r.title.as_str(), r.outcome.as_str())).collect();
    assert_eq!(
        ends,
        [
            ("hold on", "Stopped"),
            ("breaks at once", "Failed"),
            ("tell me the colour", "Done")
        ]
    );
    assert_eq!(rows[1].text, "The model did not answer.");
    assert!(!rows[2].text.is_empty(), "the answer is still there");
}

#[test]
fn a_card_offers_to_keep_the_steps_and_says_when_they_were_replayed() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    h.submit("teach me");
    h.until("the offer", |c| c[0].status == "Done" && !c[0].offer.is_empty());
    let card = &h.ui.cards()[0];
    assert_eq!(card.offer, "Next time I can do this without the model");
    assert_eq!((card.plan.as_str(), card.kept), ("Press \"A\"\nPress \"B\"", false));
    h.ui.keep(AssistantId(0), true);
    h.until("answered", |c| c[0].offer.is_empty());
    // Asked once: a second click sends nothing.
    h.ui.keep(AssistantId(0), true);
    let deadline = Instant::now() + WAIT;
    while h.ui.learned().is_none() {
        assert!(Instant::now() < deadline, "no list came back");
        h.until("a moment", |_| true);
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(h.ui.learned().expect("the list").learned[0].request, "teach me");
    let sent = brain.got("learned.set");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["data"], json!({"task_id": 1, "keep": true}));
    h.submit("again");
    h.until("replayed", |c| c[0].status == "Done" && c[0].replay == "Replayed");
    // The next request's card says nothing of it.
    h.submit("hold on");
    h.until("working", |c| c[0].status == "Working");
    assert_eq!(h.ui.cards()[0].replay, "");
}

#[test]
fn a_scheduled_request_waits_for_the_task_and_runs_by_its_id() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    h.submit("schedule it");
    let mut rows = Vec::new();
    let mut notices = Vec::new();
    let deadline = Instant::now() + WAIT;
    while rows.is_empty() || notices.is_empty() {
        assert!(Instant::now() < deadline, "{rows:?} {notices:?}");
        h.until("a moment", |_| true);
        rows = h.ui.scheduled();
        notices.extend(h.ui.take_notices());
        assert!(brain.got("schedule.set").is_empty() || h.ui.scheduled().is_empty());
    }
    assert_eq!(notices, ["Reminder: tea"]);
    assert_eq!(rows[0].title, "finish the backup");
    assert_eq!(rows[1].title, "Watching for \u{201c}Build passed\u{201d}");
    assert_eq!(rows[1].when, "for up to an hour");
    h.until("the scheduled one done", |c| {
        c[0].status == "Done" && c[0].title == "finish the backup"
    });
    // The brain had the words: only the id went back, once.
    assert_eq!(brain.requests(), ["schedule it"]);
    let ran = brain.got("schedule.set");
    assert_eq!(ran.len(), 1);
    assert_eq!(ran[0]["data"], json!({"run": 7}));
    assert!(h.ui.scheduled().is_empty());
    h.ui.cancel_scheduled(8);
    let deadline = Instant::now() + WAIT;
    while brain.got("schedule.set").len() < 2 {
        assert!(Instant::now() < deadline, "the cancel never arrived");
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(brain.got("schedule.set")[1]["data"], json!({"cancel": 8}));
}

#[test]
fn a_stop_drops_a_scheduled_request_that_waits() {
    for everything in [true, false] {
        let brain = Brain::start();
        let mut h = Harness::new(&brain.url, Mode::DryRun);
        h.submit("schedule it and hold");
        let deadline = Instant::now() + WAIT;
        // The notice comes after the due request.
        while h.ui.take_notices().is_empty() {
            assert!(Instant::now() < deadline, "no due request");
            h.until("a moment", |_| true);
        }
        let now = h.now();
        if everything {
            h.ui.stop_all(now);
        } else {
            h.ui.stop(AssistantId(0), now);
        }
        h.until("reconnected", connected);
        let end = Instant::now() + Duration::from_millis(500);
        while Instant::now() < end {
            h.until("a moment", |_| true);
            thread::sleep(Duration::from_millis(10));
        }
        assert!(brain.got("schedule.set").is_empty(), "it ran after the stop");
    }
}

#[test]
fn the_brains_reason_shows_until_it_is_up_again() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    h.ui.brain_news(Some("The brain stopped.".into()));
    assert_eq!(h.ui.refusal(), Some("The brain stopped."));
    h.ui.brain_news(None);
    assert_eq!(h.ui.refusal(), None);
    h.ui.brain_news(Some("The brain stopped.".into()));
    h.ui.refuse("Something else.");
    h.ui.brain_news(None);
    assert_eq!(h.ui.refusal(), Some("Something else."));
}

#[test]
fn a_marked_part_goes_with_the_next_request_only() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    h.until("connected", connected);
    let screen = |id, x, scale| DisplayInfo {
        id,
        width_pt: 1000.0,
        height_pt: 800.0,
        scale,
        origin: [x, 0.0],
    };
    h.ui.set_screens(vec![screen(1, 0.0, 1.0), screen(2, 1000.0, 2.0)], 0);
    h.ui.mark_part(1, [10.0, 20.0, 300.0, 100.0]);
    assert!(h.ui.has_part() && !h.ui.take_asked_part());
    h.submit("finish plain");
    assert!(!h.ui.has_part() && h.ui.take_asked_part() && !h.ui.take_asked_part());
    h.until("done", |c| c[0].status == "Done");
    h.submit("finish plain");
    h.until("done again", |c| c[0].status == "Done");
    let sent = brain.got("input.text.append");
    assert_eq!(
        sent[0]["data"],
        json!({"text": "finish plain", "region": {"x": 1020.0, "y": 40.0, "w": 600.0, "h": 200.0}})
    );
    assert_eq!(sent[1]["data"], json!({"text": "finish plain"}));
    // A click is no box, and the browser's tabs are not on this screen.
    h.ui.mark_part(0, [10.0, 20.0, 2.0, 100.0]);
    assert!(!h.ui.has_part());
    h.ui.mark_part(0, [10.0, 20.0, 50.0, 50.0]);
    h.ui.forget_part();
    assert!(!h.ui.has_part());
}

#[test]
fn a_card_says_done_only_when_the_brain_saw_it_happen() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    h.until("connected", connected);
    for (request, status, tone) in [
        ("opened files", "Done", "done"),
        ("pressed 7", "Sent", "done"),
        ("unseen scroll", "Not checked", "idle"),
        ("unmoved scroll", "The page did not move", "failed"),
        ("finish plain", "Done", "done"),
    ] {
        h.submit(request);
        h.until(request, |c| c[0].title == request && c[0].status == status);
        assert_eq!(card(&h.ui.cards(), 0).tone, tone, "{request}");
        let row = &h.ui.activity()[0];
        let outcome = if tone == "failed" {
            format!("Failed. {status}")
        } else {
            status.to_owned()
        };
        assert_eq!((row.title.as_str(), &row.outcome), (request, &outcome));
    }
    // The next task starts with no verdict of the last one.
    h.submit("hold on");
    h.until("working", |c| c[0].status == "Working");
}

#[test]
fn a_failed_tasks_reason_stays_on_its_card() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    h.until("connected", connected);
    h.submit("breaks at once");
    h.until("failed", |c| c[0].status == "Failed");
    thread::sleep(Duration::from_millis(300));
    let now = h.now();
    h.ui.drain(now);
    assert_eq!(card(&h.ui.cards(), 0).detail, "The model did not answer.");
    // A label is no reason: it goes with the task.
    h.submit("works at once");
    h.until("done", |c| c[0].title == "works at once" && c[0].status == "Done");
    assert_eq!(card(&h.ui.cards(), 0).detail, "");
}

#[test]
fn a_task_reported_done_at_once_ends_and_sends_no_more_frames() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    h.until("connected", connected);
    // An instant command: the brain's first word on it is that it is done.
    h.submit("quick scroll");
    h.until("done", |c| {
        c[0].title == "quick scroll" && c[0].status == "Done" && !c[0].busy
    });
    let frames = brain.got("media.frame.meta").len();
    thread::sleep(Duration::from_millis(2500));
    let now = h.now();
    h.ui.drain(now);
    assert_eq!(
        brain.got("media.frame.meta").len(),
        frames,
        "the ended task gets no more frames"
    );
    // The next request runs at once instead of waiting behind it, and the
    // brain repeating the quick one's report does not end it.
    h.submit("hold next");
    h.until("the next one runs", |c| {
        c[0].title == "hold next" && c[0].status == "Working"
    });
    thread::sleep(Duration::from_millis(300));
    let now = h.now();
    h.ui.drain(now);
    let card = card(&h.ui.cards(), 0).clone();
    assert!(card.busy && card.status == "Working", "{card:#?}");
}

#[test]
fn refusals_use_the_exact_copy() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    h.submit("hold one");
    for n in 0..3 {
        h.submit(&format!("hold queued {n}"));
    }
    assert_eq!(h.ui.refusal(), None);
    h.submit("hold one more");
    assert_eq!(h.ui.refusal(), Some(QUEUE_FULL));
    h.submit("meanwhile hold two");
    assert_eq!(h.ui.refusal(), None, "a new request clears the last refusal");
    h.submit("meanwhile hold three");
    h.submit("meanwhile hold four");
    assert_eq!(h.ui.refusal(), Some(ALL_BUSY));
}

#[test]
fn every_card_shows_brain_disconnected_while_the_brain_is_away() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    drop(listener);
    let mut h = Harness::new(&format!("ws://127.0.0.1:{port}/v1/session"), Mode::DryRun);
    h.submit("meanwhile hold two");
    h.until("both disconnected", |c| {
        c.len() == 2
            && c.iter()
                .all(|c| c.status == BRAIN_DISCONNECTED && c.tone == "disconnected")
    });
    assert_eq!(h.ui.headline(), BRAIN_DISCONNECTED);
    assert!(
        !h.ui.cards().iter().any(|c| c.busy),
        "no card stays working on a dead brain"
    );

    let _brain = Brain::listen(TcpListener::bind(("127.0.0.1", port)).expect("bind"));
    h.until("both back", connected);
}

#[test]
fn a_mode_change_reopens_only_an_idle_assistant() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    h.until("connected", connected);
    assert!(h.ui.set_mode(Mode::Guide, false));
    assert_eq!(h.ui.mode(), Mode::Guide);
    h.submit("hold one");
    h.until("running", |c| c[0].status == "Working");
    assert!(h.ui.set_mode(Mode::DryRun, false));
    let opened = h.opened();
    assert_eq!(
        opened.iter().map(|(_, s)| s.mode).collect::<Vec<_>>(),
        [Mode::DryRun, Mode::Guide],
        "reopened when idle, not while busy"
    );
    // The busy one keeps its mode until its task ends; the next task reopens it.
    let now = h.now();
    h.ui.stop(AssistantId(0), now);
    h.submit("finish two");
    h.until("done", |c| c[0].status == "Done");
    assert_eq!(h.opened().last().map(|(_, s)| s.mode), Some(Mode::DryRun));
    assert_eq!(brain.mode_of("finish two").as_deref(), Some("dry-run"));
}

#[test]
fn drive_needs_consent_and_the_platform_flag() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    assert!(!h.ui.set_mode(Mode::Drive, false));
    assert_eq!(h.ui.mode(), Mode::DryRun);
    assert_eq!(h.opened().len(), 1, "nothing reopened");
}

#[test]
fn taking_back_drive_consent_stops_only_what_runs_in_drive() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    assert!(h.ui.set_mode(Mode::Drive, true));
    h.submit("hold drive");
    h.until("drive runs", |c| c[0].status == "Working");
    // The next assistant only guides, which never needed consent.
    assert!(h.ui.set_mode(Mode::Guide, true));
    h.submit("meanwhile hold guide");
    h.until("both run", |c| c.len() == 2 && c[1].status == "Working");
    let deadline = Instant::now() + WAIT;
    while brain.requests().len() < 2 {
        assert!(Instant::now() < deadline, "{:?}", brain.requests());
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(brain.mode_of("hold drive").as_deref(), Some("drive"));
    assert_eq!(brain.mode_of("hold guide").as_deref(), Some("guide"));

    let now = h.now();
    h.ui.revoke_drive(now);
    h.until("drive stopped", |c| c[0].status != "Working");
    thread::sleep(Duration::from_millis(200));
    let now = h.now();
    h.ui.drain(now);
    let cards = h.ui.cards();
    assert_eq!(card(&cards, 1).status, "Working", "the Guide task keeps running");
    assert_ne!(h.ui.mode(), Mode::Drive);
    assert_eq!(
        h.opened()
            .iter()
            .rev()
            .find(|(id, _)| *id == AssistantId(0))
            .map(|(_, s)| s.mode),
        Some(Mode::DryRun),
        "the Drive assistant has a Dry run session now"
    );
}

#[test]
fn drive_and_private_refuse_each_other_where_drive_needs_the_whole_screen() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    h.ui.set_drive_needs_full_screen(true);
    h.ui.set_private(true);
    assert!(!h.ui.set_mode(Mode::Drive, true));
    assert_eq!(h.ui.refusal(), Some(DRIVE_NEEDS_FULL_SCREEN));
    assert_eq!(h.ui.mode(), Mode::DryRun);
    h.ui.set_private(false);
    assert!(h.ui.set_mode(Mode::Drive, true));
    h.ui.set_private(true);
    assert!(!h.ui.private(), "Drive stays on the whole screen");
    assert_eq!(h.ui.refusal(), Some(DRIVE_NEEDS_FULL_SCREEN));
    assert!(!DRIVE_NEEDS_FULL_SCREEN.contains('\u{2014}'));
}

/// A browser task sees tabs of its own: no frame of the screen leaves, no app
/// is bound or asked for, and a question answered there is gone here.
#[test]
fn a_browser_task_sends_nothing_of_the_screen() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    h.ui.set_private(true);
    assert!(h.ui.set_mode(Mode::Browser, false));
    h.submit("elsewhere tidy up");
    assert_eq!(h.ui.refusal(), None, "Private is about the screen");
    h.overlay_until("the question", |o| !o.pills.is_empty());
    h.overlay_until("answered in the browser", |o| o.pills.is_empty());
    h.until("still at work", |c| c[0].status == "Working");
    thread::sleep(Duration::from_millis(1500));
    assert_eq!(brain.mode_of("elsewhere tidy up").as_deref(), Some("browser"));
    assert!(
        brain.got("media.frame.meta").is_empty() && brain.got("ax.elements").is_empty(),
        "nothing of the screen"
    );
    assert!(brain.got("confirm.reply").is_empty(), "it was answered in the browser");
    let (_, spec) = h.opened().last().cloned().expect("opened");
    assert_eq!(spec.target, None);
}

#[test]
fn background_on_a_desktop_of_its_own_needs_no_app_and_no_input_lease() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    h.ui.set_private(true);
    h.ui.set_own_desktop(true);
    let spec = |h: &Harness| h.opened().last().cloned().expect("opened").1;
    assert!(!spec(&h).own_desktop, "Background only");
    h.submit("hold one");
    assert_eq!(
        h.ui.refusal(),
        Some(NO_APP_CHOSEN),
        "Private still guards the other modes"
    );
    assert!(h.ui.set_mode(Mode::Background, false));
    h.submit("finish one");
    assert_eq!(h.ui.refusal(), None);
    h.until("done", |c| c[0].status == "Done");
    let own = spec(&h);
    assert!(own.own_desktop && own.target.is_none() && own.mode == Mode::Background);
    // A chosen app is for Background on the person's desktop.
    h.ui.set_target(Some(Target {
        binding: APP,
        name: "Files".into(),
    }));
    assert_eq!(spec(&h), own);
    h.ui.set_own_desktop(false);
    let theirs = spec(&h);
    assert!(
        !theirs.own_desktop && theirs.target.is_some(),
        "off: at once, back to the chosen app"
    );
}

/// "open Kate" starts it without a model and makes it the app to work in.
#[test]
fn opening_an_app_by_name_needs_no_brain_and_chooses_it() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = asked.clone();
    h.ui.set_open(Box::new(move |name| {
        log.lock().unwrap().push(name.into());
        let names = vec!["kate".to_string()];
        Ok((name.to_lowercase() == "kate").then(|| Opened {
            name: "Kate".into(),
            names,
        }))
    }));
    h.submit("open Kate");
    h.until("dry run: a request", |c| c[0].status == "Done");
    assert_eq!(brain.requests(), ["open Kate"]);
    assert!(asked.lock().unwrap().is_empty(), "Dry-run opens nothing");
    h.ui.set_private(true);
    assert!(h.ui.set_mode(Mode::Background, false));
    h.submit("Open Kate.");
    assert_eq!(h.ui.refusal(), Some("Opened Kate."));
    let opened = h.ui.take_opened().expect("to find its window");
    let app = |pid, name: &str| App {
        binding: TargetBinding { pid, start_time: 1 },
        name: name.into(),
    };
    assert_eq!(opened.among(&[app(1, "Files"), app(2, "kate")]), Some(app(2, "kate")));
    assert_eq!(
        opened.among(&[app(1, "Kate"), app(2, "kate")]),
        None,
        "two: the person picks"
    );
    h.ui.work_in(Target {
        binding: APP,
        name: "Kate".into(),
    });
    h.submit("finish one");
    h.until("done", |c| c[0].status == "Done");
    assert_eq!(brain.requests(), ["open Kate", "finish one"]);
    // A chosen app stays chosen, and other names are ordinary requests.
    h.submit("open Kate");
    assert_eq!(h.ui.take_opened(), None);
    h.submit("open the March invoice");
    h.until("a request", |_| brain.requests().len() == 3);
    // While it works, the words are for the task.
    h.submit("hold one");
    h.submit("open Kate");
    assert_eq!(asked.lock().unwrap().len(), 3);
}

#[test]
fn jobs_on_copied_text_need_no_brain_and_stay_here() {
    static CLIP: Mutex<String> = Mutex::new(String::new());
    let brain = Brain::start();
    let harness = |mode| {
        let mut h = Harness::new(&brain.url, mode);
        h.ui.set_clip(|put| {
            let mut clip = CLIP.lock().unwrap();
            if let Some(text) = put {
                *clip = text;
            }
            clip.clone()
        });
        h
    };
    let mut h = harness(Mode::DryRun);
    h.submit("add up what I copied");
    h.until("dry run: a request like any other", |_| brain.requests().len() == 1);
    drop(h);
    let mut h = harness(Mode::Background);
    h.submit("add up what I copied");
    assert!(h.ui.refusal().unwrap().starts_with("I see no text"));
    *CLIP.lock().unwrap() = "1,200\n34.5".into();
    h.submit("Add up what I copied.");
    assert_eq!(h.ui.refusal(), Some("The sum of 2 numbers is 1,234.5. It is copied."));
    assert_eq!(*CLIP.lock().unwrap(), "1234.5");
    assert_eq!(brain.requests().len(), 1, "nothing went to the brain");
}

#[test]
fn a_long_answer_stays_on_the_card_and_can_be_copied_and_saved() {
    static CLIP: Mutex<String> = Mutex::new(String::new());
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::Background);
    let documents = std::env::temp_dir().join(format!("fallingfast-ui-answers-{}", std::process::id()));
    h.ui.set_documents(documents.clone());
    h.ui.set_clip(|put| {
        if let Some(text) = put {
            *CLIP.lock().unwrap() = text;
        }
        String::new()
    });
    let id = AssistantId(0);
    h.submit("tell short");
    h.until("done", |c| c[0].status == "Done");
    let card = h.ui.cards().remove(0);
    assert_eq!(
        (card.detail.as_str(), card.answer.as_str()),
        ("short", ""),
        "one line holds it"
    );

    let long = "The 9:05 to Lisbon is the cheapest at 24 euros and takes 2 hours 50 minutes.";
    h.submit(&format!("tell {long}"));
    h.until("the whole answer", |c| c[0].status == "Done" && c[0].answer == long);
    assert_eq!(h.ui.cards()[0].detail, "", "not twice");
    h.ui.keep_answer(id, Keep::Copy);
    assert_eq!(*CLIP.lock().unwrap(), long);
    assert_eq!(h.ui.cards()[0].saved, "Copied.");

    let asked = brain.requests().len();
    h.submit("Save the answer to a file.");
    assert_eq!(h.ui.refusal(), Some("Saved in Documents, in the folder Falling Fast."));
    assert!(h.ui.cards()[0].saved.starts_with("Saved as "));
    assert_eq!(brain.requests().len(), asked, "nothing went to the brain");
    let files: Vec<_> = std::fs::read_dir(documents.join("Falling Fast"))
        .unwrap()
        .flatten()
        .collect();
    assert_eq!(files.len(), 1);
    assert!(
        std::fs::read_to_string(files[0].path())
            .unwrap()
            .ends_with(&format!("\n\n{long}\n"))
    );
    std::fs::remove_dir_all(&documents).unwrap();

    h.submit("finish one");
    h.until("the next task", |c| c[0].status == "Done" && c[0].title == "finish one");
    assert_eq!(
        h.ui.cards()[0].answer,
        "",
        "an old answer does not stand under a new task"
    );
    h.submit("save the answer");
    h.until("no answer: a request like any other", |_| {
        brain.requests().last().is_some_and(|r| r == "save the answer")
    });
}

#[test]
fn private_mode_without_an_app_is_refused() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    h.ui.set_private(true);
    h.submit("hold one");
    assert_eq!(h.ui.refusal(), Some(NO_APP_CHOSEN));
    assert!(brain.requests().is_empty(), "nothing went out with the full screen");
    h.ui.set_target(Some(Target {
        binding: APP,
        name: "Files".into(),
    }));
    h.submit("finish one");
    h.until("done", |c| c[0].status == "Done");
    let (_, spec) = h.opened().last().cloned().expect("opened");
    assert_eq!(
        spec.target.map(|t| t.binding),
        Some(APP),
        "a Private session on the app"
    );
}

#[test]
fn a_second_task_on_the_same_app_waits_for_the_first() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::Background);
    h.ui.set_target(Some(Target {
        binding: APP,
        name: "Files".into(),
    }));
    h.submit("hold one");
    h.submit("meanwhile hold two");
    h.until("second waits", |c| c.len() == 2 && c[1].status == "Waiting");
    assert_eq!(card(&h.ui.cards(), 1).detail, "Waiting for the other assistant");
    thread::sleep(Duration::from_millis(200));
    assert_eq!(brain.requests(), ["hold one"], "the second waits for the input");
    let now = h.now();
    h.ui.stop(AssistantId(0), now);
    h.until("second runs", |c| c[1].status == "Working");
    // Sessions are listed in the order they connected, so look for it.
    let deadline = Instant::now() + WAIT;
    while !brain.requests().contains(&"hold two".to_string()) {
        assert!(Instant::now() < deadline, "{:?}", brain.requests());
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn the_last_frame_goes_when_the_last_task_ends() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    h.submit("hold one");
    h.until("running", |c| c[0].status == "Working");
    let deadline = Instant::now() + WAIT;
    while !h.screen.holds_frame() {
        assert!(Instant::now() < deadline, "a running task gets frames");
        thread::sleep(Duration::from_millis(10));
    }
    let now = h.now();
    h.ui.stop(AssistantId(0), now);
    // A frame grabbed just before the thread saw the stop goes with the
    // next event (its fresh session's Connected).
    let screen = h.screen.clone();
    h.until("stopped, frame gone", |c| {
        c[0].status == "Stopped" && !screen.holds_frame()
    });
}

#[test]
fn extra_assistants_close_after_their_countdown_and_the_x_closes_at_once() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    h.submit("meanwhile finish two");
    h.submit("meanwhile hold three");
    h.until("two done, three running", |c| {
        c.len() == 3 && c[1].status == "Done" && c[2].status == "Working"
    });
    // Nobody saw it yet: it stays until the popover shows it.
    assert_eq!(h.ui.next_close_at(), None);
    let now = h.now();
    h.ui.set_popover_open(true, now);
    let closes = h.ui.next_close_at().expect("a countdown runs");
    // Hovering pauses it.
    h.ui.hover(AssistantId(1), true, closes - 1.0);
    h.ui.tick(closes + 1.0);
    assert_eq!(ids(&h.ui.cards()), [0, 1, 2]);
    assert_eq!(h.ui.next_close_at(), None);
    h.ui.hover(AssistantId(1), false, closes + 1.0);
    h.ui.tick(closes + 1.0 + AUTO_CLOSE_S);
    assert_eq!(ids(&h.ui.cards()), [0, 2]);
    // The × closes a busy one now; never the first.
    h.ui.close(AssistantId(2));
    h.ui.close(AssistantId(0));
    assert_eq!(ids(&h.ui.cards()), [0]);
}

// ------------------------------------------------------------------ the overlay

/// One screen the size of the fixture frame, 1:1.
fn one_screen() -> Vec<fallingfast_client_core::protocol::DisplayInfo> {
    let [w, h] = FIXTURE_SIZE;
    screens(
        &[QtScreen {
            x: 0.0,
            y: 0.0,
            w: w as f64,
            h: h as f64,
            ratio: 1.0,
            primary: false,
        }],
        "xcb",
    )
}

#[test]
fn ink_and_the_drop_follow_the_task_and_ink_stays_until_the_next_request() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    h.ui.set_screens(one_screen(), 0);
    assert!(h.ui.overlay().drops.iter().all(|d| !d.busy), "nothing runs yet");
    h.submit("draw a circle");
    h.overlay_until("the circle and the drop", |o| {
        o.ink.len() == 1 && o.drops.first().is_some_and(|d| d.x.is_some())
    });
    let view = h.ui.overlay();
    let ink = &view.ink[0];
    assert_eq!(
        (ink.kind, ink.screen, ink.x, ink.y, ink.r),
        ("circle", 0, 100.5, 100.5, 20.0)
    );
    let drop = &view.drops[0];
    assert_eq!((drop.screen, drop.x, drop.y), (Some(0), Some(50.5), Some(60.5)));
    assert_eq!((drop.state, drop.busy, drop.numbered), ("working", true, false));
    assert!(view.acting, "the popover closes while an assistant acts");

    h.until("done", |c| c[0].status == "Done");
    let view = h.ui.overlay();
    assert_eq!(view.ink.len(), 1, "the ink stays to be read after the task: {view:#?}");
    assert!(!view.drops[0].busy && !view.acting);
    assert_eq!(view.drops[0].state, "done");
    let goes = h.ui.next_close_at().expect("the ink's time runs");
    assert!(goes > h.now() + INK_HOLD_S - 5.0);

    // The next request clears it, and its time stops.
    h.submit("hold on");
    assert!(h.ui.overlay().ink.is_empty(), "the next request clears the ink");
    assert_eq!(h.ui.next_close_at(), None, "nothing counts down: idle stays free");
}

#[test]
fn finished_ink_goes_after_its_time_or_a_dismiss_or_a_stop_for_everyone() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    h.ui.set_screens(one_screen(), 0);
    h.submit("draw a circle");
    h.until("done", |c| c[0].status == "Done");
    assert_eq!(h.ui.overlay().ink.len(), 1);
    let at = h.ui.next_close_at().expect("the ink's time");
    h.ui.tick(at - 1.0);
    assert_eq!(h.ui.overlay().ink.len(), 1, "not yet");
    h.ui.tick(at);
    assert!(h.ui.overlay().ink.is_empty(), "gone after its time");
    assert_eq!(h.ui.next_close_at(), None);

    h.submit("draw again");
    h.until("done again", |c| c[0].status == "Done" && c[0].title == "draw again");
    assert_eq!(h.ui.overlay().ink.len(), 1);
    h.ui.dismiss_ink(AssistantId(0));
    assert!(h.ui.overlay().ink.is_empty(), "a dismiss clears it");

    h.submit("draw once more");
    h.until("done once more", |c| {
        c[0].status == "Done" && c[0].title == "draw once more"
    });
    assert_eq!(h.ui.overlay().ink.len(), 1);
    let now = h.now();
    h.ui.stop_all(now);
    assert!(h.ui.overlay().ink.is_empty(), "a stop for everyone clears it");
}

#[test]
fn a_clear_with_no_frame_clears_the_assistants_ink() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    h.ui.set_screens(one_screen(), 0);
    h.submit("drawclear a circle");
    h.overlay_until("the circle", |o| o.ink.len() == 1);
    h.until("done", |c| c[0].status == "Done");
    assert!(
        h.ui.overlay().ink.is_empty(),
        "the clear (with no frame) took the circle away"
    );
}

#[test]
fn each_assistant_has_its_own_numbered_drop() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    h.ui.set_screens(one_screen(), 0);
    h.submit("hold one");
    h.submit("meanwhile hold two");
    h.until("two running", |c| {
        c.len() == 2 && c.iter().all(|c| c.status == "Working")
    });
    let view = h.ui.overlay();
    let numbers: Vec<(u8, bool)> = view.drops.iter().map(|d| (d.number, d.numbered)).collect();
    assert_eq!(numbers, [(1, true), (2, true)]);
}

#[test]
fn a_pill_waits_for_its_own_answer_and_a_no_reaches_the_brain() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    h.ui.set_screens(one_screen(), 0);
    h.submit("confirm the delete");
    h.overlay_until("a pill", |o| o.pills.len() == 1);
    let pill = h.ui.overlay().pills[0].clone();
    assert_eq!(
        (
            pill.aid,
            pill.number,
            pill.confirm_id.as_str(),
            pill.summary.as_str(),
            pill.countdown_s
        ),
        (0, 1, "k1", "Delete 12 files", 7.0)
    );
    assert_eq!(h.ui.cards()[0].status, "Waiting for you");
    assert_eq!(h.ui.overlay().drops[0].state, "review");

    // An answer for another pill (one that was replaced) changes nothing.
    h.ui.answer(AssistantId(0), "k0", false);
    assert_eq!(h.ui.overlay().pills.len(), 1);

    // The countdown ran out: expiry answers No.
    h.ui.answer(AssistantId(0), "k1", false);
    assert!(h.ui.overlay().pills.is_empty(), "the pill goes at once");
    let deadline = Instant::now() + WAIT;
    while brain.got("confirm.reply").is_empty() {
        assert!(Instant::now() < deadline, "no confirm.reply");
        thread::sleep(Duration::from_millis(10));
    }
    let reply = &brain.got("confirm.reply")[0]["data"];
    assert_eq!(
        (reply["confirm_id"].as_str(), reply["approved"].as_bool()),
        (Some("k1"), Some(false))
    );

    // A stop while a pill is up: the pill goes with the task.
    let now = h.now();
    h.ui.stop(AssistantId(0), now);
    h.submit("confirm again");
    h.overlay_until("a second pill", |o| o.pills.len() == 1);
    let now = h.now();
    h.ui.stop(AssistantId(0), now);
    assert!(h.ui.overlay().pills.is_empty(), "no pill outlives its task");
}

/// A question that waits: its pill running out answers nothing, and the
/// question stays with its assistant until it is answered or closed.
#[test]
fn a_missed_question_waits_for_the_person() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    let first = AssistantId(0);
    h.submit("await a yes");
    h.overlay_until("a pill", |o| o.pills.len() == 1);
    let pill = h.ui.overlay().pills[0].clone();
    assert!(pill.waits && !pill.waiting, "it floats first");
    h.ui.pill_ran_out(first, "another");
    assert!(
        !h.ui.overlay().pills[0].waiting,
        "another question's end is not its own"
    );
    h.ui.pill_ran_out(first, "w1");
    assert!(h.ui.overlay().pills[0].waiting, "now the popover shows it");
    assert_eq!(h.ui.take_notices(), ["Waiting for your answer: Send the mail"]);
    thread::sleep(Duration::from_millis(300));
    h.until("still asking", |c| c[0].status == "Waiting for you");
    assert_eq!(h.ui.overlay().pills.len(), 1);
    assert!(brain.got("confirm.reply").is_empty(), "nothing was answered");

    // Much later, from the keyboard.
    h.ui.answer_current(first, true);
    h.until("approved and done", |c| c[0].status == "Done");
    assert_eq!(h.ui.take_notices(), ["Done: await a yes"]);
    assert_eq!(brain.got("confirm.reply").len(), 1);
    assert_eq!(brain.got("confirm.reply")[0]["data"]["approved"], true);
    assert!(h.ui.overlay().pills.is_empty());

    // Cancel works too, and the next question floats again first.
    h.submit("await a no");
    h.overlay_until("a second pill", |o| o.pills.len() == 1);
    assert!(!h.ui.overlay().pills[0].waiting);
    h.ui.pill_ran_out(first, "w2");
    h.ui.take_notices();
    h.ui.answer(first, "w2", false);
    h.until("ended", |c| c[0].status == "Failed");
    assert!(h.ui.take_notices().is_empty(), "the person ended it with their No");
    assert_eq!(brain.got("confirm.reply")[1]["data"]["approved"], false);
}

#[test]
fn a_waiting_question_the_brain_closed_is_gone_and_a_late_press_changes_nothing() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    let first = AssistantId(0);
    h.submit("await and close");
    h.overlay_until("a pill", |o| o.pills.len() == 1);
    h.ui.pill_ran_out(first, "w1");
    assert_eq!(h.ui.cards()[0].detail, "Send the mail");
    h.overlay_until("closed", |o| o.pills.is_empty());
    let card = &h.ui.cards()[0];
    assert_eq!((card.status.as_str(), card.detail.as_str()), ("Working", ""));
    h.ui.answer(first, "w1", true);
    h.ui.answer_current(first, true);
    h.ui.pill_ran_out(first, "w1");
    thread::sleep(Duration::from_millis(300));
    let now = h.now();
    h.ui.drain(now);
    assert!(brain.got("confirm.reply").is_empty(), "nobody approved anything");
    assert!(h.ui.overlay().pills.is_empty());
    assert_eq!(h.ui.cards()[0].status, "Working");
}

#[test]
fn the_end_of_a_task_is_told_only_to_someone_who_is_not_looking() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    let first = AssistantId(0);
    h.submit("finish the list.");
    h.until("done", |c| c[0].status == "Done");
    assert_eq!(h.ui.take_notices(), ["Done: finish the list"]);
    h.submit("breaks at once");
    h.until("failed", |c| c[0].status == "Failed");
    assert_eq!(
        h.ui.take_notices(),
        ["Failed: breaks at once. The model did not answer."]
    );
    // A command over at once, a stop, an open popover, the setting off.
    h.submit("instant scroll");
    h.until("instant", |c| c[0].instant && c[0].status == "Done");
    h.submit("hold on");
    h.until("at work", |c| c[0].status == "Working");
    let now = h.now();
    h.ui.stop(first, now);
    h.until("stopped", |c| c[0].status == "Stopped");
    let now = h.now();
    h.ui.set_popover_open(true, now);
    h.submit("finish in view");
    h.until("done in view", |c| c[0].status == "Done");
    h.ui.set_popover_open(false, now);
    h.ui.set_tell_me(false);
    h.submit("finish quietly");
    h.until("done quietly", |c| {
        c[0].status == "Done" && c[0].title == "finish quietly"
    });
    assert_eq!(h.ui.take_notices(), Vec::<String>::new());
}

/// Nobody pressed anything and the question did not wait: the pill says No,
/// and the notification says what was missed.
#[test]
fn a_task_that_ended_by_a_missed_question_says_which() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    h.submit("confirm the delete");
    h.overlay_until("a pill", |o| o.pills.len() == 1);
    h.ui.pill_ran_out(AssistantId(0), "k1");
    h.ui.answer(AssistantId(0), "k1", false);
    h.until("ended", |c| c[0].status == "Failed");
    assert_eq!(
        h.ui.take_notices(),
        ["Failed: confirm the delete. Nobody answered: Delete 12 files"]
    );
}

/// Without `waits` the pill itself answers No; running out alone never moves
/// the question to the popover.
#[test]
fn a_question_that_does_not_wait_never_waits() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    h.submit("confirm the delete");
    h.overlay_until("a pill", |o| o.pills.len() == 1);
    h.ui.pill_ran_out(AssistantId(0), "k1");
    let pill = &h.ui.overlay().pills[0];
    assert!(!pill.waits && !pill.waiting);
}

#[test]
fn a_drop_without_a_place_on_any_screen_rests_on_the_primary_one() {
    let brain = Brain::start();
    let mut h = Harness::new(&brain.url, Mode::DryRun);
    let [w, hh] = FIXTURE_SIZE;
    let screen = |x: f64, primary: bool| QtScreen {
        x,
        y: 0.0,
        w: w as f64,
        h: hh as f64,
        ratio: 1.0,
        primary,
    };
    // The second screen is primary; the drop has no target yet.
    let qt = [screen(0.0, false), screen(w as f64, true)];
    h.ui.set_screens(screens(&qt, "xcb"), fallingfast_tray::overlay::primary(&qt));
    let drop = h.ui.overlay().drops[0].clone();
    assert_eq!((drop.screen, drop.x), (Some(1), None), "rests on the primary screen");

    // Its target is on screen 0; then screen 0 goes: it rests again.
    h.submit("draw a circle");
    h.overlay_until("placed", |o| o.drops[0].x.is_some());
    assert_eq!(h.ui.overlay().drops[0].screen, Some(0));
    let only = [screen(w as f64, true)];
    h.ui.set_screens(screens(&only, "xcb"), 0);
    let drop = h.ui.overlay().drops[0].clone();
    assert_eq!((drop.screen, drop.x), (Some(0), None), "no screen has its target: home");
}

// ------------------------------------------------------------------ the app's start

#[test]
fn the_app_starts_its_assistants_on_a_running_brain_with_the_fake_backends() {
    let brain = Brain::start();
    let port: u16 = brain
        .url
        .trim_start_matches("ws://127.0.0.1:")
        .trim_end_matches("/v1/session")
        .parse()
        .expect("port");
    // A brain already listens there: the supervisor reuses it, no key needed.
    let supervisor = BrainSupervisor::new(Secrets::in_memory()).with_port(port);
    let settings = Settings {
        provider: "Demo".into(),
        ..Settings::default()
    };
    let woken = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let wakes = woken.clone();
    let notify = Arc::new(move || {
        wakes.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    });
    // Qt's screens: two, the second at 200 %.
    let screens = vec![
        DisplayInfo {
            id: 1,
            width_pt: 1920.0,
            height_pt: 1080.0,
            scale: 1.0,
            origin: [0.0, 0.0],
        },
        DisplayInfo {
            id: 2,
            width_pt: 1280.0,
            height_pt: 720.0,
            scale: 2.0,
            origin: [1920.0, 0.0],
        },
    ];
    let started = launch::launch_with(Backends::Fake, supervisor, settings)(notify, screens.clone()).expect("started");
    let mut ui = started.assistants;
    let begin = Instant::now();
    let until = |ui: &mut Assistants, what: &str, ok: &dyn Fn(&[Card]) -> bool| {
        let deadline = Instant::now() + WAIT;
        loop {
            ui.drain(begin.elapsed().as_secs_f64());
            if ok(&ui.cards()) {
                return;
            }
            assert!(Instant::now() < deadline, "{what}: {:#?}", ui.cards());
            thread::sleep(Duration::from_millis(10));
        }
    };
    until(&mut ui, "connected", &connected);
    let deadline = Instant::now() + WAIT;
    while brain.got("session.create").is_empty() {
        assert!(Instant::now() < deadline, "no session.create");
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        launch::fake_capture_opens(),
        0,
        "connecting opens no capture (no screen sharing dialog at start)"
    );
    let create = &brain.got("session.create")[0]["data"];
    assert_eq!(
        create["displays"],
        serde_json::to_value(&screens).expect("screens"),
        "the first session starts with Qt's screens, not an empty list"
    );
    // A drawing ends at the next frame: the fake capture, on its own
    // thread, opened for the task and sent one.
    ui.submit("draw here", begin.elapsed().as_secs_f64());
    until(&mut ui, "done", &|c| c[0].status == "Done");
    assert_eq!(launch::fake_capture_opens(), 1, "the task opened it");
    assert!(!brain.got("media.frame.meta").is_empty(), "a frame went out");
    let create = &brain.got("session.create")[0]["data"];
    assert_eq!(
        create["client"],
        format!("fallingfast-tray/{}", env!("CARGO_PKG_VERSION"))
    );
    assert_eq!(create["platform"], launch::PLATFORM);
    assert!(
        woken.load(std::sync::atomic::Ordering::Relaxed) > 0,
        "the GUI thread is woken"
    );
    let apps = (started.apps)().expect("apps");
    assert_eq!(apps.len(), 1);
    assert_eq!(apps[0].name, "Fake app");
}
