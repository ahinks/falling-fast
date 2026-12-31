//! One client session with the brain: send frames and element tables, run the
//! brain's commands through the mode gate, answer confirmations and queries.
//!
//! Defaults are the safe ones: dry-run mode (plan, post nothing), full-screen
//! capture unless the user picks Private mode, confirmations denied by a
//! client without UI, Esc twice stops everything.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{Value, json};

use crate::backend::{AxAction, Backends, NOT_OFFERED};
use crate::lines::{self, Button, Ink, Line};
use crate::media::{self, MediaKind};
use crate::owner;
use crate::plan::{self, Mapping};
use crate::privacy::{self, CaptureScope, FrameGuard, HideList, Place, TargetBinding};
use crate::protocol::*;
use crate::safety::{self, ConfirmPolicy, Decision, InputArbiter, UserEvent};
use crate::transport::{Incoming, Transport};

#[derive(Debug, Clone)]
pub struct ClientConfig {
    /// `client` in session.create, e.g. "fallingfast-windows/0.2".
    pub client_name: String,
    pub mode: Mode,
    pub scope: CaptureScope,
    pub drive_consent: bool,
    pub confirm: ConfirmPolicy,
    /// `platform` in session.create (macos, windows, linux): the brain plans
    /// ctrl shortcuts on Windows and Linux. From the client name by default.
    pub platform: Option<String>,
    /// The token the launcher started the brain with. Set: `start` sends
    /// the owner proof and fails unless the brain proves the same token, so
    /// nothing is captured for a program that only holds the port.
    pub owner_token: Option<String>,
    /// List the capability `acting.shared`: this app runs several sessions
    /// and hands input to one of them at a time itself, so the brain may
    /// count them as one agent (it does so only for a proven owner). Off by
    /// default: a session of its own excludes every other one that acts.
    pub shared_acting: bool,
    /// Offers to keep what worked and repeats it without a model (`LEARNED`).
    pub learned: bool,
    /// Lists what is scheduled, runs due requests as the person's own and
    /// sends a frame when a watch asks (`SCHEDULE`, `SCREEN_LOOK`).
    pub schedule: bool,
    /// The backends show and act on a desktop of the assistant's own that
    /// the user neither sees nor works on. Background then has the whole of
    /// it: a pointer, a keyboard, `open`, and the elements of whatever app
    /// is in front there.
    pub own_desktop: bool,
    /// Apps a full-screen picture never shows ([`CapturePlan::hide`]).
    pub hide: HideList,
}

impl ClientConfig {
    pub fn new(client_name: &str) -> Self {
        ClientConfig {
            client_name: client_name.to_string(),
            mode: Mode::DryRun,
            scope: CaptureScope::FullScreen { display: 1 },
            drive_consent: false,
            confirm: ConfirmPolicy::Deny,
            platform: platform_of(client_name).map(str::to_string),
            owner_token: None,
            shared_acting: false,
            learned: false,
            schedule: false,
            own_desktop: false,
            hide: HideList::default(),
        }
    }
}

/// Draws one v1 ink line, given the command's target (if any) and how the
/// pixels of the frame it was drawn on map to global points (None once that
/// frame is forgotten); true when drawn.
pub type Overlay = Box<dyn FnMut(&Ink, Option<Target>, Option<Mapping>) -> bool>;

/// `start` with an owner token, when the brain did not prove it holds it.
pub const NOT_OURS: &str = "brain not verified: the program at the brain's address did not prove it is the brain \
     this launch started, so nothing was sent. Another program may hold the port; close Falling Fast and start it again";

/// The brain's close reason when it serves only the app that started it
/// (in the brain's server/__init__.py).
const OWNER_ONLY_REASON: &str = "serves only the app that started it";

/// Said instead of a bare close when another Falling Fast's brain holds the port.
pub const ANOTHER_FALLINGFAST: &str = "another Falling Fast is running, and its brain serves only the Falling Fast that started it, \
     so this run sent nothing. Close that Falling Fast first (on Windows, the \"Falling Fast brain\" window on the taskbar), \
     then start Falling Fast again";

fn closed(reason: Option<String>) -> String {
    match reason {
        Some(r) => format!("brain closed the session: {r}"),
        None => "brain closed the session".into(),
    }
}

/// A session refused because another Falling Fast started the brain gets the
/// plain words; any other error stays as it is.
fn another_fallingfast(error: String) -> String {
    if error.contains(OWNER_ONLY_REASON) {
        ANOTHER_FALLINGFAST.into()
    } else {
        error
    }
}

/// Drains the user's input since the last call (the OS monitor).
pub type UserMonitor = Box<dyn FnMut() -> Vec<UserEvent>>;

/// One AudioIn frame: 32 KiB, about 0.7 s of 24 kHz PCM16.
const AUDIO_CHUNK_BYTES: usize = 32 * 1024;
/// Layouts, not frames: a small model on a slow computer can take minutes to answer the frame it was shown.
const KEEP_LAYOUTS: usize = 16;
const KEEP_TABLES: usize = 8;

const POINTER_REFUSAL_HINT: &str =
    "Background pointer input refused. Check that the requested point is inside the target window and unobstructed.";
const KEYBOARD_REFUSAL_HINT: &str = "Background keyboard/text input refused. Check that the target window is still open and the intended field is selected.";

struct InputRefusal {
    cmd_id: String,
    hint: &'static str,
}

/// Only attribute refusals when the plan identifies exactly one input family.
fn refusal_hint(events: &[plan::PlannedEvent]) -> Option<&'static str> {
    let (mut pointer, mut keys) = (false, false);
    for e in events {
        match e {
            plan::PlannedEvent::MouseMove { .. }
            | plan::PlannedEvent::MouseDown { .. }
            | plan::PlannedEvent::MouseUp { .. }
            | plan::PlannedEvent::Scroll { .. } => pointer = true,
            plan::PlannedEvent::KeyDown { .. }
            | plan::PlannedEvent::KeyUp { .. }
            | plan::PlannedEvent::Unicode { .. } => keys = true,
            plan::PlannedEvent::Sleep { .. } => {}
        }
    }
    match (pointer, keys) {
        (true, false) => Some(POINTER_REFUSAL_HINT),
        (false, true) => Some(KEYBOARD_REFUSAL_HINT),
        _ => None,
    }
}

/// How long after a press or a click the next key or text goes out, and text
/// after a shortcut. An app that opens something for it (Kate: New File, a
/// file dialog on Ctrl+O) loses what comes sooner.
const ANSWERED: Duration = Duration::from_millis(400);

/// How often a line that types for seconds looks for a stop from the brain.
const STOP_LOOK: Duration = Duration::from_millis(100);

/// A whole path, when that is all of a text to type. A file dialog suggests a
/// name and selects it without its ending, so that `list.txt` typed there is
/// `list.txt.txt`, and what it completes while one types stays behind the end.
/// In GTK 3's list of files the first `/` opens a field for a place, and what
/// comes before that has the focus is lost.
fn path(text: &str) -> Option<&str> {
    ((text.starts_with("~/") || text.starts_with('/')) && text.len() > 2 && !text.contains('\n')).then_some(text)
}

/// The brain ended the task (another AI's stop, say), or is gone.
fn ends_task(m: &Incoming) -> bool {
    match m {
        Incoming::Closed => true,
        Incoming::Text(t) => matches!(BrainEvent::parse(t), Ok(BrainEvent::Label(l)) if task_over(&l.label)),
        Incoming::Binary(_) => false,
    }
}

fn task_over(label: &str) -> bool {
    matches!(label, "Paused" | "Listening")
}

pub struct Client<T: Transport> {
    pub cfg: ClientConfig,
    t: T,
    /// Read while a line was typing, not handled yet: they come first.
    early: VecDeque<Incoming>,
    b: Backends,
    started: Instant,
    ids: u64,
    pub session: Option<String>,
    seq: u32,
    /// First and last frame that were sent with this layout, oldest first.
    frames: VecDeque<(u32, u32, Mapping)>,
    guard: FrameGuard,
    /// The last tables sent: id, rows, and the window of each row.
    tables: VecDeque<(String, Vec<AxElement>, Vec<Option<String>>)>,
    last_table: Option<(Vec<AxElement>, [u32; 2])>,
    table_serial: u32,
    arbiter: InputArbiter,
    /// Commands not finished yet, the running one first.
    queue: VecDeque<WireCommand>,
    /// When the `wait` at the front of the queue is over.
    wake: Option<Instant>,
    /// When the last press, click or shortcut was carried out, and whether
    /// keys wait for it as text does: see `ANSWERED`.
    pressed: Option<(Instant, bool)>,
    /// Results not sent yet.
    finished: Vec<CommandResult>,
    /// The task the brain last said is active (task.updated), if any.
    active_task: Option<Value>,
    /// The task the takeover line was last drawn for: `None` before the
    /// first batch. Input older than a task's start is not a takeover; input
    /// between batches of the same task is.
    armed_for: Option<Option<Value>>,
    stopped: bool,
    /// The OS user-input monitor (low-level hooks on Windows), polled between
    /// brain messages and before every command, so takeover and Esc twice
    /// fire while a batch runs.
    monitor: Option<UserMonitor>,
    overlay: Option<Overlay>,
    /// The brain answers `learned.set` in this session.
    learns: bool,
    /// The app in front on a desktop of the assistant's own, as of the last
    /// frame: its elements are the table, so they are what `#N` acts on.
    front: Option<(TargetBinding, String)>,
    /// What `find` last looked for in which app, and the place it showed.
    found: Option<(TargetBinding, String, usize)>,
    /// The confirmation waiting for the app (`ConfirmPolicy::Ask`).
    pending_confirm: Option<ConfirmRequest>,
    /// Local-only notes (never sent to the brain or a model).
    pub log: Vec<String>,
    pub said: Vec<String>,
    pub labels: Vec<String>,
    pub results: Vec<CommandResult>,
    /// Local Windows diagnostics, kept separate from the session log and wire results.
    refusals: Vec<InputRefusal>,
}

impl<T: Transport> Client<T> {
    pub fn new(cfg: ClientConfig, t: T, b: Backends) -> Self {
        let guard = FrameGuard::new(&cfg.scope);
        Client {
            cfg,
            t,
            early: VecDeque::new(),
            b,
            started: Instant::now(),
            ids: 0,
            session: None,
            seq: 0,
            frames: VecDeque::new(),
            guard,
            tables: VecDeque::new(),
            last_table: None,
            table_serial: 0,
            arbiter: InputArbiter::new(),
            queue: VecDeque::new(),
            wake: None,
            pressed: None,
            finished: Vec::new(),
            active_task: None,
            armed_for: None,
            stopped: false,
            monitor: None,
            overlay: None,
            learns: false,
            front: None,
            found: None,
            pending_confirm: None,
            log: Vec::new(),
            said: Vec::new(),
            labels: Vec::new(),
            results: Vec::new(),
            refusals: Vec::new(),
        }
    }

    pub fn now(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    pub fn stopped(&self) -> bool {
        self.stopped
    }

    fn send(&mut self, kind: &str, data: &impl Serialize) -> Result<(), String> {
        self.ids += 1;
        let text = encode(kind, self.session.as_deref(), self.now(), self.ids, data);
        self.t.send_text(text)
    }

    /// Where circle, arrow, highlight and clear are drawn. Without one they
    /// are acknowledged as `noop`.
    pub fn set_overlay(&mut self, f: Overlay) {
        self.overlay = Some(f);
    }

    /// How the pixels of frame `seq` map to global points, while it is among
    /// the last frames sent.
    pub fn mapping(&self, seq: u32) -> Option<Mapping> {
        self.frames
            .iter()
            .find(|(a, z, _)| (*a..=*z).contains(&seq))
            .map(|(.., m)| *m)
    }

    /// The confirmation the brain asked for that the app has not answered yet.
    pub fn pending_confirm(&self) -> Option<&ConfirmRequest> {
        self.pending_confirm.as_ref()
    }

    /// Answer the pending confirmation. A stopped session never approves.
    /// Err for an id that is not pending (unknown, or already answered).
    pub fn answer_confirm(&mut self, confirm_id: &str, approved: bool) -> Result<(), String> {
        if self.pending_confirm.as_ref().map(|r| r.confirm_id.as_str()) != Some(confirm_id) {
            return Err(format!("no pending confirmation {confirm_id}"));
        }
        self.pending_confirm = None;
        self.reply_confirm(confirm_id, approved && !self.stopped)
    }

    /// Keep or No, a change to what was learned, or (empty) ask for the list.
    /// Nothing is sent to a brain that does not learn in this session.
    pub fn set_learned(&mut self, change: &LearnedSet) -> Result<(), String> {
        if !self.learns {
            return Ok(());
        }
        self.send(ev::LEARNED_SET, change)
    }

    /// Cancel something scheduled, or run a request that is due now.
    pub fn set_schedule(&mut self, change: &ScheduleSet) -> Result<(), String> {
        self.send(ev::SCHEDULE_SET, change)
    }

    fn reply_confirm(&mut self, confirm_id: &str, approved: bool) -> Result<(), String> {
        self.send(
            ev::CONFIRM_REPLY,
            &ConfirmReply {
                confirm_id: confirm_id.to_string(),
                approved,
            },
        )
    }

    fn binding(&self) -> Option<TargetBinding> {
        let front = || self.front.as_ref().map(|(app, _)| *app);
        self.cfg.scope.binding().or_else(front)
    }

    /// Background on a desktop of the assistant's own.
    fn own_desktop(&self) -> bool {
        self.cfg.own_desktop && self.cfg.mode == Mode::Background
    }

    /// Send `session.create` and wait for `session.created`.
    pub fn start(&mut self, timeout: Duration) -> Result<SessionCreated, String> {
        let mut modes = vec![Mode::DryRun];
        if self.cfg.mode != Mode::DryRun {
            modes.push(self.cfg.mode);
        }
        let target_app = match &self.cfg.scope {
            CaptureScope::Private { name, .. } => Some(name.clone()),
            CaptureScope::FullScreen { .. } => None,
        };
        let mut capabilities = vec![CAPABILITIES[0].to_string()];
        if self.own_desktop() {
            capabilities.push(OWN_DESKTOP.to_string());
        }
        if target_app.is_some() || self.own_desktop() {
            capabilities.push(CAPABILITIES[1].to_string()); // element tables need a bound target
            capabilities.push(crate::protocol::FIND.to_string());
        }
        if self.cfg.shared_acting {
            capabilities.push(ACTING_SHARED.to_string());
        }
        if self.cfg.learned {
            capabilities.push(LEARNED.to_string());
        }
        if self.cfg.schedule {
            capabilities.extend([SCHEDULE.to_string(), SCREEN_LOOK.to_string()]);
        }
        // The brain uses the first display until the frame metadata arrives.
        let mut displays = self.b.capture.displays();
        if self.cfg.platform.as_deref() == Some("windows")
            && let CaptureScope::Private { display, .. } = self.cfg.scope
            && let Some(index) = displays.iter().position(|d| d.id == display)
        {
            displays[..=index].rotate_right(1);
        }
        let mut create = SessionCreate {
            client: self.cfg.client_name.clone(),
            displays,
            modes,
            mode: self.cfg.mode,
            input_backend: if self.cfg.mode.posts_nothing() {
                "dry-run".into()
            } else {
                self.b.input.name().into()
            },
            target_app,
            capabilities,
            drive_consent: (self.cfg.mode == Mode::Drive).then_some(self.cfg.drive_consent),
            platform: self.cfg.platform.clone(),
            owner_nonce: None,
            owner_proof: None,
        };
        let mut expected = None;
        if let Some(token) = &self.cfg.owner_token {
            let nonce = owner::random_hex()?;
            create.owner_proof = Some(owner::proof(token, owner::Role::App, &nonce));
            expected = Some(owner::proof(token, owner::Role::Brain, &nonce));
            create.owner_nonce = Some(nonce);
        }
        self.send(ev::SESSION_CREATE, &create)?;
        let deadline = Instant::now() + timeout;
        let Some(expected) = expected else {
            while Instant::now() < deadline {
                let event = self.pump(deadline - Instant::now()).map_err(another_fallingfast)?;
                if let Some(BrainEvent::SessionCreated(c)) = event {
                    return Ok(c);
                }
            }
            return Err("no session.created from the brain".into());
        };
        // Until the brain proves the token, nothing it sends is acted on:
        // only session.created is read and every other event is dropped (no
        // command runs, no element table or confirmation reply goes out), as
        // in the Mac app. A brain started with a token closes a session that
        // does not prove it; one that does not answer is no more ours.
        while Instant::now() < deadline {
            let text = match self.t.recv(deadline - Instant::now()) {
                Ok(None) | Ok(Some(Incoming::Binary(_))) => continue,
                Ok(Some(Incoming::Text(t))) => t,
                Ok(Some(Incoming::Closed)) => {
                    let why = closed(self.t.close_reason());
                    return Err(another_fallingfast(format!("{NOT_OURS} ({why})")));
                }
                Err(e) => return Err(format!("{NOT_OURS} ({e})")),
            };
            let Ok(BrainEvent::SessionCreated(c)) = BrainEvent::parse(&text) else {
                continue;
            };
            if !c.owner_proof.as_deref().is_some_and(|p| owner::matches(p, &expected)) {
                return Err(NOT_OURS.into());
            }
            self.handle(&BrainEvent::SessionCreated(c.clone()))?;
            return Ok(c);
        }
        Err(format!("{NOT_OURS} (no session.created from the brain)"))
    }

    pub fn send_text(&mut self, text: &str) -> Result<(), String> {
        self.send(ev::INPUT_TEXT_APPEND, &json!({ "text": text }))
    }

    /// A request about a part of the screen the user marked: `region` is
    /// [x, y, width, height] in global points, `how` as for [`Self::add_words`].
    pub fn send_about(&mut self, text: &str, region: [f64; 4], how: serde_json::Value) -> Result<(), String> {
        let [x, y, w, h] = region;
        let mut data = json!({ "text": text, "region": { "x": x, "y": y, "w": w, "h": h } });
        if let (Some(data), serde_json::Value::Object(how)) = (data.as_object_mut(), how) {
            data.extend(how);
        }
        self.send(ev::INPUT_TEXT_APPEND, &data)
    }

    /// Words for the running task, which reads them before its next step.
    /// `how`: `transcript_id` or `modality`, as for a request.
    pub fn add_words(&mut self, text: &str, how: serde_json::Value) -> Result<(), String> {
        let mut data = json!({ "text": text, "add": true });
        if let (Some(data), serde_json::Value::Object(how)) = (data.as_object_mut(), how) {
            data.extend(how);
        }
        self.send(ev::INPUT_TEXT_APPEND, &data)
    }

    /// Words that came from a transcribe_only request: the task they start counts
    /// that speech's usage and is a voice request. Unknown or used ids are ignored.
    pub fn send_text_from_transcript(&mut self, text: &str, transcript_id: &str) -> Result<(), String> {
        self.send(
            ev::INPUT_TEXT_APPEND,
            &json!({ "text": text, "transcript_id": transcript_id }),
        )
    }

    /// Spoken words whose transcript this session does not know (another
    /// session heard them): the task is marked voice and absorbs no speech
    /// usage (that stays with the transcript).
    pub fn send_spoken_text(&mut self, text: &str) -> Result<(), String> {
        self.send(ev::INPUT_TEXT_APPEND, &json!({ "text": text, "modality": "voice" }))
    }

    /// Push-to-talk audio (PCM16 24 kHz mono) as AudioIn frames, chunked.
    pub fn send_audio(&mut self, pcm: &[u8]) -> Result<(), String> {
        if !pcm.len().is_multiple_of(2) {
            return Err("PCM16 audio has an odd number of bytes".into());
        }
        for chunk in pcm.chunks(AUDIO_CHUNK_BYTES) {
            self.seq += 1;
            self.t
                .send_binary(media::encode(MediaKind::AudioIn, self.now(), self.seq, chunk))?;
        }
        Ok(())
    }

    /// End the push to talk. With `transcribe_only` the brain answers with the
    /// words (`BrainEvent::Transcript`) and starts nothing.
    pub fn end_audio(&mut self, transcribe_only: bool) -> Result<(), String> {
        if transcribe_only {
            self.send(ev::INPUT_AUDIO_END, &json!({ "transcribe_only": true }))
        } else {
            self.send(ev::INPUT_AUDIO_END, &json!({}))
        }
    }

    /// Capture and send one frame if the scope allows it, then the target's
    /// element table (Private mode). Returns whether a frame was sent.
    pub fn capture_once(&mut self) -> Result<bool, String> {
        if self.stopped || self.cfg.mode == Mode::Browser || self.guard.tripped().is_some() {
            return Ok(false); // the task is in the browser: nothing of the screen is for it
        }
        if !self.own_desktop() && self.b.probe.screen_locked() {
            self.log.push("no frame: the screen is locked".into());
            return Ok(false);
        }
        // Live layout first (#748): bounds, windows and input must agree
        // with the OS right now, not with startup coordinates.
        self.b.capture.refresh();
        self.b.capture.ready()?;
        let display = self.cfg.scope.display();
        let bounds = self.b.capture.display_bounds(display).ok_or("unknown display")?;
        let windows = self.b.capture.windows();
        let mut plan = match privacy::plan_capture(&self.cfg.scope, bounds, &windows) {
            Ok(p) => p,
            Err(why) => {
                self.log.push(format!("no frame: {why:?}"));
                return Ok(false);
            }
        };
        // Not the user's screen: nothing of theirs can be on a desktop of its own.
        if plan.keep.is_none() && !self.own_desktop() {
            plan.hide = self.cfg.hide.get();
        }
        // Commands run in this same loop, so every input acknowledged so far
        // was posted before this instant and none during the grab.
        let captured = self.now();
        let frame = self.b.capture.grab(display, &plan)?;
        if !self.guard.allow(frame.owner, self.b.probe.as_ref()) {
            self.log
                .push(format!("capture stopped: {}", self.guard.tripped().unwrap_or("guard")));
            return Ok(false);
        }
        self.seq += 1;
        let seq = self.seq;
        let size = [frame.width, frame.height];
        self.t
            .send_binary(media::encode(MediaKind::ScreenFrame, self.now(), seq, &frame.jpeg))?;
        let private = plan.keep.is_some();
        let meta = FrameMeta {
            seq,
            width: frame.width,
            height: frame.height,
            display,
            scale: frame.width as f64 / plan.region[2],
            changed_rect: None,
            region: private.then_some(plan.region),
            windows: plan.windows,
            captured: Some(captured),
        };
        self.send(ev::FRAME_META, &meta)?;
        let mapping = Mapping {
            region: plan.region,
            frame: size,
        };
        match self.frames.back_mut() {
            // A frame whose sending failed ended the session: none is missing in between.
            Some((_, last, m)) if *m == mapping && *last + 1 == seq => *last = seq,
            _ => self.frames.push_back((seq, seq, mapping)),
        }
        while self.frames.len() > KEEP_LAYOUTS {
            self.frames.pop_front();
        }
        if self.own_desktop() {
            self.front = self.b.ax.front();
        }
        if let Some(target) = self.binding() {
            self.send_table(target, seq, plan.region, size)?;
        }
        Ok(true)
    }

    fn send_table(&mut self, target: TargetBinding, seq: u32, region: [f64; 4], size: [u32; 2]) -> Result<(), String> {
        let tree = self.b.ax.tree(target, region, size)?;
        let (elements, windows, truncated) = privacy::element_table_with_windows(&tree, target, size);
        if self.last_table.as_ref() == Some(&(elements.clone(), size))
            && let Some((table, ..)) = self.tables.back()
        {
            let table = table.clone();
            return self.send(
                ev::AX_ELEMENTS,
                &AxElements {
                    table,
                    frame_seq: seq,
                    frame: size,
                    elements: None,
                    truncated: None,
                    unchanged: Some(true),
                },
            );
        }
        self.table_serial += 1;
        let table = format!("t{}", self.table_serial);
        self.tables.push_back((table.clone(), elements.clone(), windows));
        while self.tables.len() > KEEP_TABLES {
            self.tables.pop_front();
        }
        self.last_table = Some((elements.clone(), size));
        self.send(
            ev::AX_ELEMENTS,
            &AxElements {
                table,
                frame_seq: seq,
                frame: size,
                elements: Some(elements),
                truncated: truncated.then_some(true),
                unchanged: None,
            },
        )
    }

    /// Receive and handle at most one message, and carry on after a `wait`
    /// that is over. Returns early when a `wait` ends before `timeout`.
    pub fn pump(&mut self, timeout: Duration) -> Result<Option<BrainEvent>, String> {
        let left = |t: Instant| t.saturating_duration_since(Instant::now());
        let timeout = self.wake.map_or(timeout, |t| timeout.min(left(t)));
        let until = Instant::now() + timeout;
        let text = loop {
            let next = match self.early.pop_front() {
                Some(m) => Some(m),
                None => self.t.recv(left(until))?,
            };
            match next {
                // Only when nothing has arrived: a stop already sent comes first.
                None => return self.run_queue(false).map(|_| None),
                // The agent's voice, not played here. None would say that
                // nothing is left, and what follows would lie unread.
                Some(Incoming::Binary(_)) => {}
                Some(Incoming::Closed) => return Err(closed(self.t.close_reason())),
                Some(Incoming::Text(t)) => break t,
            }
        };
        let event = BrainEvent::parse(&text)?;
        self.handle(&event)?;
        Ok(Some(event))
    }

    /// When the `wait` that holds back queued commands is over: `pump` must
    /// run by then to go on with them. None when nothing waits.
    pub fn due(&self) -> Option<Instant> {
        self.wake
    }

    fn handle(&mut self, event: &BrainEvent) -> Result<(), String> {
        match event {
            BrainEvent::SessionCreated(c) => {
                self.session = Some(c.session.clone());
                self.learns = c.learned;
            }
            BrainEvent::Label(l) => {
                if task_over(&l.label) {
                    // The task ended. As on macOS, what is left never runs and
                    // nothing stays held; the brain forgets its holds here too.
                    self.queue.clear();
                    self.wake = None;
                    self.release_input();
                }
                self.labels.push(l.label.clone());
            }
            BrainEvent::Say(s) => self.said.push(s.text.clone()),
            BrainEvent::Error(e) => self.log.push(format!("brain error {}: {}", e.code, e.message)),
            BrainEvent::Commands(c) => {
                // Take in what the user did before this step began (the Return
                // that sent the request, the click on Allow once): it is older
                // than the step's own work and never a takeover. Esc twice in
                // that backlog still stops the session.
                // Only the first batch of a task draws that line: a move
                // between two batches of the same task is the user taking over.
                let new_task = self.armed_for.as_ref() != Some(&self.active_task);
                if new_task {
                    let seen = self.poll_user()?;
                    self.arbiter.arm();
                    self.armed_for = Some(self.active_task.clone());
                    if seen != Decision::Ignore {
                        self.refuse(c.cmds.iter().map(|c| c.cmd_id.clone()));
                        return self.send_results();
                    }
                }
                self.queue.extend(c.cmds.iter().cloned());
                self.run_queue(new_task)?;
            }
            BrainEvent::ConfirmRequest(r) => {
                if self.cfg.confirm == ConfirmPolicy::Ask {
                    // One at a time: a newer request answers the older one No.
                    if let Some(old) = self.pending_confirm.replace(r.clone()) {
                        self.reply_confirm(&old.confirm_id, false)?;
                    }
                    return Ok(());
                }
                let approved = self.cfg.confirm == ConfirmPolicy::Approve && !self.stopped;
                self.log.push(format!("confirm {:?}: {}", approved, r.summary));
                self.reply_confirm(&r.confirm_id, approved)?;
            }
            BrainEvent::ConfirmClosed(c) => {
                self.pending_confirm.take_if(|r| r.confirm_id == c.confirm_id);
            }
            BrainEvent::AxQuery(q) => {
                // Only the bound target's elements; without one, nothing (no other app is read).
                // On its own desktop that is the app the keys go to now, not at the last picture.
                let own = self.own_desktop();
                let front = own.then(|| self.b.ax.front()).flatten();
                let target = if own {
                    front.as_ref().map(|(app, _)| *app)
                } else {
                    self.binding()
                };
                let (elements, frame) = match (target, self.frames.back().map(|(.., m)| *m)) {
                    (Some(target), Some(m)) => {
                        let tree = self.b.ax.tree(target, m.region, m.frame)?;
                        (privacy::element_table(&tree, target, m.frame).0, Some(m.frame))
                    }
                    _ => (Vec::new(), None),
                };
                let app = match &self.cfg.scope {
                    CaptureScope::Private { name, .. } => Some(name.clone()),
                    CaptureScope::FullScreen { .. } => front.map(|(_, name)| name),
                };
                self.send(
                    ev::AX_RESULT,
                    &AxResult {
                        query_id: q.query_id.clone(),
                        app,
                        elements,
                        frame,
                    },
                )?;
            }
            BrainEvent::TaskUpdated(t) => {
                if t.state == "active" {
                    self.active_task = Some(t.task_id.clone());
                } else if self.active_task.as_ref() == Some(&t.task_id) {
                    // It ended: re-activating it later is a new start.
                    self.active_task = None;
                    self.armed_for = None;
                }
            }
            BrainEvent::Transcript(_)
            | BrainEvent::Learned(_)
            | BrainEvent::Schedule(_)
            | BrainEvent::Notice(_)
            | BrainEvent::Due(_)
            | BrainEvent::Look
            | BrainEvent::Other(_) => {}
        }
        Ok(())
    }

    /// Run queued commands up to a `wait` that is not over, and send their
    /// results. It never sleeps: frames, queries and stop go on meanwhile.
    /// `polled`: the user's input was read just now, for the first command.
    fn run_queue(&mut self, mut polled: bool) -> Result<(), String> {
        while let Some(c) = self.queue.front().cloned() {
            // A stop read while the last line was typing: `pump` handles it next.
            if self.early.iter().any(ends_task) {
                break;
            }
            // The user moves first: a takeover or Esc twice since the last
            // command NACKs the rest, which then never run.
            if !std::mem::take(&mut polled) && self.poll_user()? != Decision::Ignore {
                break;
            }
            if let Ok(Line::Wait { ms }) = lines::parse(&c.line)
                && !self.stopped
            {
                let now = Instant::now();
                if now < *self.wake.get_or_insert(now + Duration::from_millis(ms)) {
                    break;
                }
                self.wake = None;
            }
            let line = lines::parse(&c.line).ok();
            if let Some((at, keys_too)) = self.pressed
                && (matches!(line, Some(Line::Type { .. })) || keys_too && matches!(line, Some(Line::Press { .. })))
                && !self.stopped
            {
                let due = at + ANSWERED;
                if Instant::now() < due {
                    self.wake = Some(due);
                    break;
                }
                self.wake = None;
            }
            let result = self.execute(&c);
            let opens = match line {
                Some(Line::PressElement { .. } | Line::Click { .. } | Line::Double { .. }) => Some(true),
                Some(Line::Press { keys }) if keys.len() > 1 => Some(false),
                _ => None,
            };
            self.pressed = opens
                .filter(|_| result.ok && self.cfg.mode != Mode::DryRun)
                .map(|keys_too| (Instant::now(), keys_too));
            // Gone: the user stepped in meanwhile, and it was answered then.
            if self.queue.front().is_some_and(|q| q.cmd_id == c.cmd_id) {
                self.finished.push(result);
                self.queue.pop_front();
            }
        }
        self.send_results()
    }

    /// Results for commands that never run because the user stepped in.
    fn refuse(&mut self, cmd_ids: impl Iterator<Item = String>) {
        let at = self.now();
        self.finished.extend(cmd_ids.map(|cmd_id| CommandResult {
            cmd_id,
            ok: false,
            at,
            error: Some("bad_command: interrupted by the user".into()),
            observed: None,
        }));
    }

    fn send_results(&mut self) -> Result<(), String> {
        if self.finished.is_empty() {
            return Ok(());
        }
        let results = std::mem::take(&mut self.finished);
        self.results.extend(results.iter().cloned());
        self.send(ev::COMMAND_RESULTS, &CommandResults { results })
    }

    fn execute(&mut self, c: &WireCommand) -> CommandResult {
        let outcome = self.run(c);
        let at = self.now();
        match outcome {
            Ok(observed) => CommandResult {
                cmd_id: c.cmd_id.clone(),
                ok: true,
                at,
                error: None,
                observed: Some(observed),
            },
            Err(error) => CommandResult {
                cmd_id: c.cmd_id.clone(),
                ok: false,
                at,
                error: Some(error),
                observed: None,
            },
        }
    }

    fn run(&mut self, c: &WireCommand) -> Result<Value, String> {
        if self.stopped {
            return Err("bad_command: stopped by the user".into());
        }
        let line = lines::parse(&c.line).map_err(|e| format!("bad_command: {e}"))?;
        if let Line::Ink(ink) = &line {
            let mapping = c.frame_seq.or(c.seq).and_then(|seq| self.mapping(seq));
            let drawn = self.overlay.as_mut().is_some_and(|f| f(ink, c.target, mapping));
            return Ok(json!({ "via": if drawn { "overlay" } else { "noop" } }));
        }
        if !line.posts_input() {
            return Ok(json!({ "via": "noop" }));
        }
        let target = self.binding();
        let bound = target.is_some() || self.own_desktop();
        safety::check_mode(self.cfg.mode, c.mode, self.cfg.drive_consent, bound)?;
        // Letting go of a key stays possible; a desktop of our own has no lock.
        let letting_go = matches!(line, Line::Release { .. });
        if !letting_go && !self.own_desktop() && self.b.probe.screen_locked() {
            return Err("bad_command: The screen is locked.".into());
        }
        if line.is_element() {
            return self.run_element(c, &line);
        }
        if matches!(&line, Line::Release { key } if key == "all") {
            if self.cfg.mode == Mode::DryRun {
                return Ok(json!({ "via": "dry-run", "planned": ["release all"] }));
            }
            // The brain's own `release all` ends a drag where the pointer is.
            let released = self.release(false);
            return Ok(json!({ "via": "hid-events", "released": released }));
        }
        if let Line::Open { target } = &line {
            return self.open(target);
        }
        if let Line::Find { words } = &line {
            return self.find(words);
        }
        let seq = c.frame_seq.or(c.seq).ok_or("no_frame_mapping")?;
        let mapping = self.mapping(seq).ok_or("no_frame_mapping")?;
        let mut events = plan::plan(&line, &mapping)?;
        let path = match &line {
            Line::Type { text } if self.own_desktop() && self.cfg.mode != Mode::DryRun => path(text),
            _ => None,
        };
        if let Some(text) = path
            && !target.is_some_and(|t| self.b.ax.cut_name(t, ""))
        {
            let (first, rest) = text.split_at(1);
            let [first, rest] = [first, rest].map(|t| plan::PlannedEvent::Unicode { text: t.into() });
            let ms = ANSWERED.as_millis() as u64;
            events = vec![first, plan::PlannedEvent::Sleep { ms }, rest];
        }
        if self.cfg.mode == Mode::DryRun {
            let planned: Vec<String> = events.iter().map(ToString::to_string).collect();
            return Ok(json!({ "via": "dry-run", "planned": planned }));
        }
        match self.post(&events, target) {
            Ok(via) => {
                if let (Some(path), Some(target)) = (path, target) {
                    std::thread::sleep(ANSWERED);
                    self.b.ax.cut_name(target, path);
                }
                Ok(json!({ "via": via }))
            }
            Err(e) => {
                // Part of the events may have gone out: let go of anything
                // the agent still holds before reporting the failure.
                let released = self.release_input();
                if !released.is_empty() {
                    self.log.push(format!("released after a failed post: {released:?}"));
                }
                if self.cfg.platform.as_deref() == Some("windows")
                    && self.cfg.mode == Mode::Background
                    && e == "off_target_window"
                    && let Some(hint) = refusal_hint(&events)
                {
                    self.refusals.push(InputRefusal {
                        cmd_id: c.cmd_id.clone(),
                        hint,
                    });
                }
                Err(e)
            }
        }
    }

    /// Post a line's events. One that goes on for long also ends when the
    /// brain ends the task meanwhile; what is read then is handled after it.
    fn post(&mut self, events: &[plan::PlannedEvent], target: Option<TargetBinding>) -> Result<&'static str, String> {
        let state = RefCell::new((&mut self.t, &mut self.early, Instant::now(), true));
        let go_on = || {
            let mut state = state.borrow_mut();
            let (t, early, looked, on) = &mut *state;
            if *on && looked.elapsed() >= STOP_LOOK {
                while let Some(m) = t.recv(Duration::ZERO).unwrap_or(Some(Incoming::Closed)) {
                    *on = !ends_task(&m);
                    early.push_back(m);
                    if !*on {
                        break;
                    }
                }
                *looked = Instant::now();
            }
            *on
        };
        self.b.input.post_while(events, self.cfg.mode, target, &go_on)
    }

    /// Let go of every key and button the agent holds (drive mode), as a stop
    /// does: a held mouse button goes back to where it went down first.
    /// Returns the names released; a failure is logged, never fatal.
    pub fn release_input(&mut self) -> Vec<String> {
        self.release(true)
    }

    fn release(&mut self, back: bool) -> Vec<String> {
        if self.cfg.mode.posts_nothing() {
            return Vec::new();
        }
        let res = if back {
            self.b.input.let_go()
        } else {
            self.b.input.release_all()
        };
        match res {
            Ok(names) => names,
            Err(e) => {
                self.log.push(format!("release failed: {e}"));
                Vec::new()
            }
        }
    }

    /// The OS user-input monitor, polled between brain messages and before
    /// every command.
    pub fn set_user_monitor(&mut self, monitor: UserMonitor) {
        self.monitor = Some(monitor);
    }

    /// Feed everything the user did since the last poll to the session.
    /// Returns the strongest decision (KillAll over Interrupt over Ignore).
    pub fn poll_user(&mut self) -> Result<Decision, String> {
        let events = match self.monitor.as_mut() {
            Some(m) => m(),
            None => return Ok(Decision::Ignore),
        };
        let mut strongest = Decision::Ignore;
        for e in events {
            match self.on_user_event(e)? {
                Decision::KillAll => strongest = Decision::KillAll,
                Decision::Interrupt if strongest == Decision::Ignore => strongest = Decision::Interrupt,
                _ => {}
            }
        }
        Ok(strongest)
    }

    /// `open "name"`: no input events. A session with a target app opens only
    /// that app (`Notepad` is `notepad.exe`). Dry-run plans it; only a
    /// desktop of the assistant's own has a launcher (`Input::open`).
    fn open(&mut self, name: &str) -> Result<Value, String> {
        let app = |s: &str| s.trim().to_lowercase().trim_end_matches(".exe").to_string();
        if let CaptureScope::Private { name: target, .. } = &self.cfg.scope
            && app(name) != app(target)
        {
            return Err("off_target_app".into());
        }
        if self.cfg.mode == Mode::DryRun {
            return Ok(json!({ "via": "dry-run", "planned": ["open"] }));
        }
        let opened = self.b.input.open(name)?;
        Ok(json!({ "via": "noop", "open": "app", "opened_app": opened }))
    }

    /// `find "words"`: scroll the app to the place that says them, and to the
    /// next one when the same words come again. The next picture shows it.
    fn find(&mut self, words: &str) -> Result<Value, String> {
        /// Places tried: one in a closed tab can not be scrolled to.
        const TRIES: usize = 3;
        let target = self.binding().ok_or("no_target_app")?;
        if self.cfg.mode == Mode::DryRun {
            return Ok(json!({ "via": "dry-run", "planned": ["find"] }));
        }
        let m = self.frames.back().map(|(.., m)| *m).ok_or("no_frame_mapping")?;
        let tree = self.b.ax.whole_tree(target, m.region, m.frame)?;
        let places = privacy::places(&tree, target, m.frame, words);
        if places.is_empty() {
            return Err("words_not_found".into());
        }
        let first = match &self.found {
            Some((app, said, at)) if *app == target && said == words => at + 1,
            _ => 0,
        };
        for at in (first..first + places.len().min(TRIES)).map(|i| i % places.len()) {
            if self.show(target, &m, &places[at], words)? {
                self.found = Some((target, words.to_string(), at));
                return Ok(json!({ "via": "ax-show", "found": places.len(), "place": at + 1 }));
            }
        }
        Err("cannot_scroll_to".into())
    }

    /// Bring `place` into view: by asking the app, else with the wheel over
    /// what it is in, looking again after each turn of it.
    fn show(&mut self, target: TargetBinding, m: &Mapping, place: &Place, words: &str) -> Result<bool, String> {
        const TURNS: usize = 8;
        const MOST: f64 = 6000.0;
        const SETTLE: Duration = Duration::from_millis(100);
        const LONGEST: Duration = Duration::from_secs(4);
        if place.in_view() {
            return Ok(true);
        }
        let focus = self.cfg.mode == Mode::Drive || self.own_desktop();
        match self.b.ax.act(target, &place.element, &AxAction::Show { focus }) {
            Ok(_) => return Ok(true),
            Err(e) if e == "cannot_scroll_to" => {}
            Err(e) => return Err(e),
        }
        let (mut now, mut scale) = (place.clone(), 1.0);
        let begun = Instant::now();
        for _ in 0..TURNS {
            if begun.elapsed() > LONGEST {
                break;
            }
            // The user moves first, between the turns too. That refuses what
            // is queued, this line included (`run_queue` knows).
            if self.poll_user()? != Decision::Ignore {
                return Err("bad_command: interrupted by the user".into());
            }
            let Some((x, y, off)) = now.off() else { break };
            let line = |d: [f64; 2]| Line::Scroll {
                x,
                y,
                dx: d[0].clamp(-MOST, MOST) as i64,
                dy: d[1].clamp(-MOST, MOST) as i64,
            };
            let asked = off.map(|d| d as f64 * scale);
            let events = plan::plan(&line(asked), m)?;
            if self.b.input.post(&events, self.cfg.mode, Some(target)).is_err() {
                break;
            }
            std::thread::sleep(SETTLE);
            let tree = self.b.ax.whole_tree(target, m.region, m.frame)?;
            let again = privacy::places(&tree, target, m.frame, words);
            let Some(next) = again.into_iter().find(|p| p.same(&now)) else {
                break;
            };
            if next.in_view() {
                return Ok(true);
            }
            // Closer, or past it: what the last turn moved says how far to turn.
            let ([before, after], asked) = ([now.away(), next.away()], (now.away() as f64 * scale).abs().min(MOST));
            if after.abs() >= before.abs() {
                break;
            }
            scale = (asked / (before - after).abs() as f64).clamp(0.1, 20.0);
            now = next;
        }
        Ok(false)
    }

    fn run_element(&mut self, c: &WireCommand, line: &Line) -> Result<Value, String> {
        let target = self.binding().ok_or("no_target_app")?;
        let r = c.element.as_ref().ok_or("bad_command: element line without a table")?;
        let n = match line {
            Line::PressElement { n } | Line::TypeElement { n, .. } | Line::FocusElement { n } => *n,
            _ => unreachable!(),
        };
        if n != r.n {
            return Err("bad_command: element id differs from the table reference".into());
        }
        let (_, table, windows) = self.tables.iter().find(|(t, ..)| *t == r.table).ok_or("stale_target")?;
        let row = table.iter().position(|e| e.n == Some(n)).ok_or("stale_target")?;
        let el = table[row].clone();
        // Re-read: the element must still be there with the same role, name and frame,
        // or have only moved (`moved`).
        let m = self.frames.back().map(|(.., m)| *m).ok_or("no_frame_mapping")?;
        let tree = self.b.ax.tree(target, m.region, m.frame)?;
        let (now, now_windows, _) = privacy::element_table_with_windows(&tree, target, m.frame);
        let same = |e: &AxElement| {
            e.role == el.role
                && (
                    e.title.as_ref(),
                    e.label.as_ref(),
                    e.placeholder.as_ref(),
                    e.id.as_ref(),
                ) == (
                    el.title.as_ref(),
                    el.label.as_ref(),
                    el.placeholder.as_ref(),
                    el.id.as_ref(),
                )
                && (e.x - el.x).abs() <= 1
                && (e.y - el.y).abs() <= 1
                && (e.w - el.w).abs() <= 1
                && (e.h - el.h).abs() <= 1
        };
        let current = now
            .iter()
            .find(|e| same(e))
            .or_else(|| moved((table, windows), row, (&now, &now_windows)))
            .cloned()
            .ok_or("stale_target")?;
        let action = match line {
            Line::PressElement { .. } => AxAction::Press,
            Line::FocusElement { .. } => AxAction::Focus,
            Line::TypeElement { text, .. } => AxAction::Insert(text.clone()),
            _ => unreachable!(),
        };
        let current = match action {
            AxAction::Focus | AxAction::Insert(_) if self.own_desktop() => privacy::typed_in(&now, current),
            _ => current,
        };
        if current.enabled == Some(false) && action != AxAction::Focus {
            return Err("element_disabled".into());
        }
        // Background mode must not steal foreground focus (#747): a Focus
        // action (or Press on a text field, which focuses) is refused
        // recoverably so the planner can use coordinates or ask for Drive.
        // Dry-run above already planned it without posting anything.
        if self.cfg.mode == Mode::Background
            && !self.cfg.own_desktop
            && (matches!(action, AxAction::Focus)
                || (matches!(action, AxAction::Press)
                    && matches!(current.role.as_str(), "field" | "combobox" | "document")))
        {
            return Err(
                "background_focus: focusing would steal the foreground in Background mode; use coordinates or Drive mode"
                    .into(),
            );
        }
        let read_back = json!({ "role": current.role, "title": current.title, "label": current.label });
        if self.cfg.mode == Mode::DryRun {
            let verb = match action {
                AxAction::Press => "press",
                AxAction::Focus => "focus",
                AxAction::Insert(_) => "insert",
                AxAction::Show { .. } => "show",
            };
            return Ok(json!({ "via": "dry-run", "planned": [format!("ax {verb} #{n}")], "element": read_back }));
        }
        if let AxAction::Insert(text) = &action
            && !c.ax_only
            && (self.own_desktop() || self.cfg.mode == Mode::Drive)
            && self.b.ax.wants_keys(target, &current)
        {
            self.b.ax.act(target, &current, &AxAction::Focus)?;
            let mut events = Vec::new();
            if current.single_line == Some(true) {
                events = plan::plan(&crate::lines::parse("press ctrl+a")?, &m)?;
            }
            events.extend(plan::plan(&Line::Type { text: text.clone() }, &m)?);
            let via = self.post(&events, Some(target)).inspect_err(|_| {
                self.release_input();
            })?;
            return Ok(json!({ "via": via, "element": read_back }));
        }
        let via = match self.b.ax.act(target, &current, &action) {
            // Its own desktop has a pointer that is in nobody's way. Many
            // controls take only that: files in a list, fields in GTK 4.
            Err(e)
                if self.own_desktop()
                    && e.starts_with(NOT_OFFERED)
                    && matches!(action, AxAction::Press | AxAction::Focus) =>
            {
                if c.ax_only {
                    return Err("ax_focus_failed".into());
                }
                self.click_element(target, &current, &m, &tree)?
                    .ok_or("element_covered")?
            }
            done => done?,
        };
        Ok(json!({ "via": via, "element": read_back }))
    }

    /// Click an element's middle. None where it is not certain that the click
    /// would land on it: the safety gate approved this element by its name.
    fn click_element(
        &mut self,
        target: TargetBinding,
        el: &AxElement,
        m: &Mapping,
        tree: &[privacy::AxNode],
    ) -> Result<Option<&'static str>, String> {
        let at = [el.x + el.w / 2, el.y + el.h / 2];
        let (gx, gy) = m.to_global(at[0], at[1])?;
        let Some(top) = self.b.ax.window_at(gx, gy).filter(|t| t.pid == target.pid) else {
            return Ok(None);
        };
        let Some(to) = privacy::takes_click(tree, el, at, &top, m.to_frame(top.rect)) else {
            return Ok(None);
        };
        let [x, y] = to;
        if to != at {
            let (gx, gy) = m.to_global(x, y)?;
            let there = self.b.ax.window_at(gx, gy);
            if there.is_none_or(|t| (t.pid, t.rect, t.popup) != (top.pid, top.rect, top.popup)) {
                return Ok(None);
            }
        }
        let click = Line::Click {
            x,
            y,
            button: Button::Left,
            count: 1,
        };
        let events = plan::plan(&click, m)?;
        self.post(&events, Some(target)).map(Some)
    }

    /// Feed one user input event from the OS monitor. Esc twice stops the
    /// session for good; other user input NACKs what is in flight.
    ///
    /// Takeover follows the macOS client: it applies while commands are in
    /// flight or the agent holds a key or button, and not in background, guide
    /// or browser mode (the user keeps working elsewhere there). Esc twice
    /// applies in every mode. Both let go of whatever the agent holds.
    pub fn on_user_event(&mut self, e: UserEvent) -> Result<Decision, String> {
        let interrupts = !matches!(self.cfg.mode, Mode::Background | Mode::Guide | Mode::Browser);
        let busy = interrupts && (!self.queue.is_empty() || !self.b.input.held().is_empty());
        let d = self.arbiter.observe(e, busy);
        let scope = match d {
            Decision::Ignore => return Ok(d),
            Decision::Interrupt => NackScope::UserInput,
            Decision::KillAll => {
                self.stopped = true;
                NackScope::Escape
            }
        };
        let released = self.release_input();
        self.wake = None;
        let cmd_ids: Vec<String> = self.queue.drain(..).map(|c| c.cmd_id).collect();
        self.refuse(cmd_ids.iter().cloned());
        let nack = InputNack {
            scope,
            cmd_ids,
            released,
        };
        self.send(ev::INPUT_NACK, &nack)?;
        self.send_results()?;
        Ok(d)
    }

    /// `client.state` with the pointer and held keys. `frontmost` is the
    /// frontmost app instance; only the target's name is ever sent.
    pub fn send_state(
        &mut self,
        held: Vec<String>,
        pointer: Point,
        frontmost: Option<TargetBinding>,
    ) -> Result<(), String> {
        let state = ClientState {
            held,
            frontmost_app: privacy::frontmost_for_wire(frontmost, &self.cfg.scope),
            pointer,
            drive_consent: (self.cfg.mode == Mode::Drive).then_some(self.cfg.drive_consent),
        };
        self.send(ev::CLIENT_STATE, &state)
    }

    /// The CLI prints these once at exit, after releasing input.
    pub fn refusal_hints(&self) -> impl Iterator<Item = String> + '_ {
        self.refusals.iter().map(|r| format!("{}: {}", r.cmd_id, r.hint))
    }
}

/// Exit, an error or a panic: never leave a key or button down.
impl<T: Transport> Drop for Client<T> {
    fn drop(&mut self) {
        let _ = self.release_input();
    }
}

/// The element of row `row` after a shift of the layout: the one row of the
/// new table that equals it in all but place, in the same window, when it was
/// also the only such row before. None for an unnamed element and for a table
/// cut short, where another of its name may be out of sight.
fn moved<'a>(
    old: (&[AxElement], &[Option<String>]),
    row: usize,
    new: (&'a [AxElement], &[Option<String>]),
) -> Option<&'a AxElement> {
    let placeless = |e: &AxElement| AxElement {
        n: None,
        x: 0,
        y: 0,
        w: 0,
        h: 0,
        ..e.clone()
    };
    let want = placeless(&old.0[row]);
    if (want.title.is_none() && want.label.is_none())
        || old.0.len() >= privacy::MAX_ELEMENTS
        || new.0.len() >= privacy::MAX_ELEMENTS
    {
        return None;
    }
    let only = |table: &[AxElement]| {
        let mut hits = (0..table.len()).filter(|&i| placeless(&table[i]) == want);
        hits.next().filter(|_| hits.next().is_none())
    };
    only(old.0)?;
    let at = only(new.0)?;
    (new.1[at] == old.1[row]).then(|| &new.0[at])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_hint_needs_one_unambiguous_input_family() {
        use crate::lines::parse;
        use crate::plan::plan;
        let m = Mapping {
            region: [0.0, 0.0, 10.0, 10.0],
            frame: [10, 10],
        };
        let planned = |l: &str| plan(&parse(l).unwrap(), &m).unwrap();
        assert_eq!(refusal_hint(&planned("click 1 1")), Some(POINTER_REFUSAL_HINT));
        assert_eq!(refusal_hint(&planned(r#"type "x""#)), Some(KEYBOARD_REFUSAL_HINT));
        assert_eq!(refusal_hint(&planned("press a")), Some(KEYBOARD_REFUSAL_HINT));
        assert_eq!(refusal_hint(&planned("wait 10")), None, "sleeps only");
        assert_eq!(refusal_hint(&[]), None, "nothing to post");
        let mixed = [planned("click 1 1"), planned("press a")].concat();
        assert_eq!(refusal_hint(&mixed), None, "both families: no guess");
    }
}
