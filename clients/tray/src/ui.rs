//! The popover's side of the Rust core, on the GUI thread.
//!
//! [`Assistants`] holds what the popover shows and does what it asks: it
//! routes requests through the coordinator, starts tasks under the input
//! lease, opens and reopens assistant sessions, applies their events and
//! turns all of it into cards. It touches no Qt, so it is tested without one.
//!
//! It also says what the companion overlay shows ([`OverlayView`]): each
//! assistant's drop, its confirm pill and its ink, placed on Qt's screens.
//!
//! [`qobject::AssistantsModel`] is the QObject QML binds to. It forwards to
//! an `Assistants` and publishes the cards and the overlay as JSON. Assistant
//! threads wake it through `qt_thread().queue`; it never polls, and runs a
//! timer only while an extra assistant counts down to its automatic close.

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use cxx_qt::{CxxQtThread, CxxQtType, Threading};
use cxx_qt_lib::QString;
use fallingfast_client_core::privacy::TargetBinding;
use fallingfast_client_core::protocol::{
    ConfirmRequest, DisplayInfo, LearnedList, LearnedSet, Mode, ScheduleDue, ScheduleSet, Scheduled, Target as Spot,
    TaskLearned, Verdict,
};
use serde::Serialize;

use crate::activity::{self, Activity, Source};
use crate::answers::{self, Keep};
use crate::assistant::{AssistantEvent, AssistantHandle, Notify, Outcome, Part, Said, on_event, stop_everything};
use crate::brain::Link;
use crate::browser_setup;
use crate::capture::{KnownDisplays, SharedCapture};
use crate::coordinator::{AssistantId, AssistantState, Coordinator, ModeChange, Route};
use crate::cue;
use crate::desks::{self, Desks};
use crate::engines::{self, Dexter, Engines, Layout};
use crate::lease::{Lease, LeaseDecision};
use crate::mcp_server::{McpError, McpServer};
use crate::overlay::{self, Mark, QtScreen};
use crate::platform::{self, App, Opened};
use crate::platform_flags;
use crate::pointer_auto::{self, Choice, Timings};
use crate::secrets::Secrets;
use crate::settings::{self, AutoPick, Look, PointerMode, Settings};
use crate::settings_edit::{self, RestartGate, SettingsController};
use crate::shake::Shake;
use crate::skill;
use crate::voice::{self, MicDevice, Voice, WakeMic};
use crate::wake::{self, Ears, End, Heard, Listener};

/// Every card says this while its brain is away (and the popover's headline).
pub const BRAIN_DISCONNECTED: &str = "Brain disconnected";
/// How often, and how many times, the window of an app just opened is looked for.
const OPEN_POLL: Duration = Duration::from_millis(500);
const OPEN_LOOKS: usize = 20;

/// Opens an app or folder by its exact name (`platform::open`).
pub type Open = Box<dyn FnMut(&str) -> Result<Option<Opened>, String> + Send>;

/// Reads the clipboard's text (None), or puts text on it. GUI thread only.
pub type Clip = fn(Option<String>) -> String;

/// Private mode sees only the chosen app; without one nothing runs.
pub const NO_APP_CHOSEN: &str = "Choose an app for Private mode first.";
/// The app's own answer to "can you hear me" while the assistant is busy.
pub const HEARD: &str = "Yes, I can hear you.";
/// Shown when words went to the task that runs, until its next step.
pub const ADDED: &str = "Got it, changing course";
/// A card before its first task.
pub const NO_TASK: &str = "No task yet";
/// The brain's word for "nothing to do".
const IDLE_LABEL: &str = "Listening";
/// A tap on Drive while it is locked on this desktop (its real-desktop
/// checks have not passed yet).
pub const DRIVE_LOCKED_HERE: &str = "Drive is not available on this desktop yet.";
/// A tap on Drive before the user agreed to it.
pub const DRIVE_NEEDS_CONSENT: &str = "Drive needs your consent first.";
/// Drive with Private mode where Drive needs the whole screen (Wayland).
pub const DRIVE_NEEDS_FULL_SCREEN: &str =
    "On this desktop Drive works on the whole screen, not in Private mode. Turn Private off to use Drive.";
/// The consent sheet's Allow could not be kept (followed by why).
pub const CONSENT_NOT_SAVED: &str = "Drive's consent could not be saved:";

/// The app a Background or Private session is bound to.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub binding: TargetBinding,
    pub name: String,
}

/// What an assistant's session is opened with. The brain fixes a session's
/// mode at `session.create`, so another spec means another session.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionSpec {
    pub mode: Mode,
    /// Set for Background, and for any mode in Private: frames come from
    /// this app only (a Private capture scope).
    pub target: Option<Target>,
    /// Background on a desktop of the assistant's own (desks.rs), which has
    /// no target: whatever is open there is the assistant's.
    pub own_desktop: bool,
}

/// Opens a session for an assistant: its handle and the capture stream it
/// uses (shared with the others on the same stream).
pub type Spawn =
    Box<dyn FnMut(AssistantId, &SessionSpec) -> Result<(AssistantHandle, Arc<SharedCapture>), String> + Send>;

/// One reminder, request for later or watch, as the popover shows it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ScheduledRow {
    pub id: u64,
    pub title: String,
    pub when: String,
}

impl From<&Scheduled> for ScheduledRow {
    fn from(s: &Scheduled) -> Self {
        let title = match (s.kind.as_str(), s.what.as_deref()) {
            ("remind", _) if s.text.is_empty() => "Reminder".into(),
            ("remind", _) => format!("Reminder: {}", s.text),
            ("watch", Some("change")) => "Watching for a change".into(),
            ("watch", Some("gone")) => format!("Watching until \u{201c}{}\u{201d} is gone", s.text),
            ("watch", _) => format!("Watching for \u{201c}{}\u{201d}", s.text),
            _ => s.text.clone(),
        };
        ScheduledRow {
            id: s.id,
            title,
            when: s.when.clone(),
        }
    }
}

/// One card, as the popover shows it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Card {
    pub aid: u8,
    /// From 1, as on its drop.
    pub number: u8,
    pub title: String,
    pub status: String,
    /// For the status dot: idle, running, approval, waiting, done, stopped,
    /// failed, disconnected.
    pub tone: &'static str,
    pub detail: String,
    pub queued: usize,
    pub busy: bool,
    pub closable: bool,
    /// No model planned its last task (the Instant badge).
    pub instant: bool,
    /// Its last task repeated kept steps: "Replayed", or "Partly replayed"
    /// when the model took over. Else empty.
    pub replay: &'static str,
    /// The steps of its last task are worth keeping: the question, or empty.
    pub offer: String,
    /// They were kept without asking; the buttons are Good and Forget.
    pub kept: bool,
    /// Those steps in words, a line each.
    pub plan: String,
    /// Its last answer, when that is more than `detail` can show; else empty.
    pub answer: String,
    /// Where Save put it, or why it could not; empty before.
    pub saved: String,
}

/// What the overlay shows: a drop per assistant that has something to show,
/// a pill per question waiting for an answer, and the ink. Screens are
/// indexes into Qt's screen list; places are in that screen's logical pixels.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct OverlayView {
    pub drops: Vec<DropView>,
    pub pills: Vec<PillView>,
    pub ink: Vec<InkView>,
    /// Some assistant is running a task (the popover closes then).
    pub acting: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DropView {
    pub aid: u8,
    pub number: u8,
    /// More than one assistant is open: drops show their number.
    pub numbered: bool,
    /// None while its last target is on no screen.
    /// Always set (the primary screen when it has no place).
    pub screen: Option<usize>,
    /// Where it points; None before its first target or while that target
    /// is on no screen (it rests near the tray then).
    pub x: Option<f64>,
    pub y: Option<f64>,
    /// How it moves: working, review (waiting for approval), waiting (for
    /// the input), retrying (the brain is away mid-task), error, done, idle.
    pub state: &'static str,
    pub busy: bool,
    pub label: String,
    pub say: String,
    /// Counts what it said, so the same words said again show again.
    pub say_id: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PillView {
    pub aid: u8,
    pub number: u8,
    pub numbered: bool,
    pub confirm_id: String,
    pub summary: String,
    /// The brain's limit; the pill waits the shorter of this and Settings.
    pub countdown_s: f64,
    /// Running out answers nothing: the question then waits in the popover.
    pub waits: bool,
    /// It ran out: the popover shows it, and nothing floats.
    pub waiting: bool,
    /// Its drop's screen and place, else the primary screen and no place.
    pub screen: usize,
    pub x: Option<f64>,
    pub y: Option<f64>,
}

/// One ink line on a screen: a circle (x, y, r), an arrow (x, y to x2, y2)
/// or a highlight (x, y, w, h). Unused fields are 0.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct InkView {
    pub aid: u8,
    pub kind: &'static str,
    pub screen: usize,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub x2: f64,
    pub y2: f64,
    pub r: f64,
}

/// An instant command over this soon was watched by the person who asked.
const QUICK_S: f64 = 10.0;
/// A task that ends this soon after the person said No ended by it.
const SAID_NO: Duration = Duration::from_secs(10);
/// The longest notification, in characters.
const NOTICE_CHARS: usize = 200;
const BRAIN_GONE: &str = "The brain stopped or could not be reached.";

/// Ink lines kept per assistant; the oldest go first.
const MAX_MARKS: usize = 64;
/// How long a finished task's ink stays when nothing else clears it.
pub const INK_HOLD_S: f64 = 60.0;

/// One open assistant: its session and what its card and drop show.
struct Slot {
    handle: AssistantHandle,
    /// Which brain session this is, for the Activity view (task ids count
    /// per brain session): a new number at each connection.
    session: u64,
    /// No model planned the last task.
    instant: bool,
    /// What the brain could read about the last task's instant step: the
    /// card says Done only when a reading showed it.
    verdict: Option<Verdict>,
    /// What learning made of the last task, with the brain's id for it.
    learned: Option<(serde_json::Value, TaskLearned)>,
    capture: Arc<SharedCapture>,
    spec: SessionSpec,
    /// None until its session reports in.
    connected: Option<bool>,
    title: String,
    detail: String,
    /// A request waiting for the input lease.
    waiting: Option<String>,
    /// How the waiting request was said.
    waiting_said: Said,
    /// The part of the screen the waiting request is about.
    waiting_part: Option<Part>,
    /// Where its last command acted, in global points.
    point: Option<Spot>,
    marks: Vec<Mark>,
    /// When a finished task's ink goes (set only once the task ended).
    ink_until: Option<f64>,
    label: String,
    say: String,
    say_id: u32,
    /// The last thing it said in its last task, to read, copy or save.
    answer: String,
    saved: String,
    /// The last thing it said or that went wrong in its last task: why it
    /// failed, when it did.
    last: String,
    /// When its last task was asked for.
    started: f64,
    /// The person said No to its question then.
    declined: Option<Instant>,
    /// Its question was answered No because nobody pressed anything.
    missed: Option<String>,
    /// The question its pill asks.
    confirm: Option<ConfirmRequest>,
    /// Its pill ran out unanswered; the question waits in the popover.
    pill_over: bool,
    /// The brain went away while it had a task: it reconnects by itself.
    retrying: bool,
}

impl Slot {
    /// What the card and the drop show from an event. `was_busy`: the
    /// assistant had a task when it came.
    fn show(&mut self, event: &AssistantEvent, was_busy: bool, now: f64) {
        match event {
            AssistantEvent::Connected => {
                // Each connection is a new brain session with tasks of its
                // own (an older brain counts their ids from 1 again).
                self.session = next_session();
                self.connected = Some(true);
                self.retrying = false;
            }
            AssistantEvent::Disconnected => {
                self.connected = Some(false);
                self.retrying |= was_busy;
                if was_busy {
                    self.last = BRAIN_GONE.into();
                }
                self.end_task();
            }
            // The brain is idle again (its word for it; no microphone is
            // open): an error or an answer stays to be read.
            AssistantEvent::Label(text) if text == IDLE_LABEL => {
                if self.detail == self.label {
                    self.detail.clear();
                }
                self.label.clear();
            }
            AssistantEvent::Label(text) => {
                self.detail = text.clone();
                self.label = text.clone();
            }
            AssistantEvent::Say(text) => {
                self.detail = text.clone();
                self.say = text.clone();
                self.answer = text.clone();
                self.last = text.clone();
                self.saved.clear();
                self.say_id = self.say_id.wrapping_add(1);
            }
            AssistantEvent::Error(text) => {
                self.detail = text.clone();
                self.last = text.clone();
            }
            AssistantEvent::Confirm(request) => {
                self.detail = request.summary.clone();
                // The session answers an older one No itself.
                self.confirm = Some(request.clone());
                self.pill_over = false;
                self.missed = None;
            }
            AssistantEvent::Answered { .. } => self.confirm = None,
            AssistantEvent::ConfirmClosed(id) => {
                if let Some(gone) = self.confirm.take_if(|r| r.confirm_id == *id)
                    && self.detail == gone.summary
                {
                    self.detail.clear();
                }
            }
            AssistantEvent::Task(task) => {
                if !task.title.is_empty() {
                    self.title = task.title.clone();
                }
                if task.usage.is_some() {
                    self.instant = activity::instant(task.usage.as_ref());
                }
                if task.verdict.is_some() {
                    self.verdict = task.verdict.clone();
                }
                self.learned = task.learned.clone().map(|l| (task.task_id.clone(), l));
            }
            AssistantEvent::Point(spot) => self.point = Some(*spot),
            AssistantEvent::Ink(Mark::Clear) => self.clear_ink(),
            AssistantEvent::Ink(mark) => {
                if self.marks.len() == MAX_MARKS {
                    self.marks.remove(0);
                }
                self.marks.push(*mark);
            }
            AssistantEvent::Finished { .. } => {
                // The ink stays to be read: until the next request, a clear,
                // a stop, or INK_HOLD_S.
                self.confirm = None;
                if self.detail == self.label {
                    self.detail.clear(); // "Working" is over
                }
                self.label.clear();
                if !self.marks.is_empty() {
                    self.ink_until = Some(now + INK_HOLD_S);
                }
            }
            _ => {}
        }
    }

    /// A request to the brain, saying how it was said.
    fn send(&self, request: &str, said: Said, part: Option<Part>) {
        match part {
            Some(part) => self.handle.send_about(request, part, said),
            None => self.handle.send_said(request, said),
        }
    }

    /// Whose tasks these are, in Activity.
    fn source(&self, id: AssistantId) -> Source {
        Source {
            aid: id.0,
            session: self.session,
        }
    }

    fn clear_ink(&mut self) {
        self.marks.clear();
        self.ink_until = None;
    }

    /// A stop, a lost brain or the next request: the task's question, label
    /// and drawings go.
    fn end_task(&mut self) {
        self.clear_ink();
        self.confirm = None;
        self.label.clear();
    }
}

pub struct Assistants {
    coordinator: Coordinator,
    lease: Arc<Mutex<Lease>>,
    slots: BTreeMap<AssistantId, Slot>,
    spawn: Spawn,
    /// The mode switch's choice.
    mode: Mode,
    private: bool,
    target: Option<Target>,
    /// A refusal's copy, or why an assistant could not open.
    refusal: Option<String>,
    /// Qt's screens, for the overlay (see `overlay::to_screen`).
    screens: Vec<DisplayInfo>,
    /// Where drops without a place rest (an index into `screens`).
    primary: usize,
    /// The microphone and the speaker.
    voice: Voice,
    /// Assistants whose session is transcribing speech, one entry per
    /// utterance sent and not yet answered.
    awaiting: Vec<AssistantId>,
    /// The request being listened to, or turned into words, began with the
    /// wake phrase.
    by_name: bool,
    /// Starts what "open Kate" names, without a model; None: the brain gets it.
    open: Option<Open>,
    /// For jobs on copied text (`copied`), done without a model; None: the
    /// brain gets the request.
    clip: Option<Clip>,
    /// The person's Documents folder; empty without one.
    documents: PathBuf,
    /// An app just opened to work in, until its window is found.
    opened: Option<Opened>,
    /// Drive acts through the whole screen's sharing session (Wayland), so
    /// it cannot run in Private mode.
    drive_needs_full_screen: bool,
    /// Background opens apps on a desktop of its own.
    own_desktop: bool,
    desks: Desks,
    /// A task failed since Settings last asked (the pointer server it used
    /// may have gone).
    failed_task: bool,
    /// The last requests and what they used (memory only).
    activity: Activity,
    learned: Option<LearnedList>,
    /// Reminders, requests for later and watches, next first.
    scheduled: Vec<Scheduled>,
    /// Notices to show as desktop notifications, oldest first.
    notices: Vec<String>,
    /// Settings: say it when a task ends or needs an answer.
    tell_me: bool,
    /// The person has the popover open: they see it without being told.
    popover_open: bool,
    /// Scheduled requests whose time came, until their assistant is free.
    due: VecDeque<(AssistantId, ScheduleDue)>,
    /// The one that starts right now.
    due_now: Option<u64>,
    /// Spoken requests not started yet, with their transcript: the task
    /// that runs them counts that speech when it runs in the same session.
    spoken: Vec<Spoken>,
    /// The part of the screen marked for the next request.
    part: Option<Part>,
    /// Requests that have not started yet and are about a part.
    parts: Vec<(String, Part)>,
    /// One was sent since [`Self::take_asked_part`].
    asked_part: bool,
    /// Why the brain is down, as last shown.
    brain_down: Option<String>,
}

/// A spoken request on its way to a task.
struct Spoken {
    text: String,
    /// The brain's id for the words and the session that made them.
    transcript: Option<(String, Source)>,
    /// The assistant it was routed to, once known (queued).
    runner: Option<AssistantId>,
}

impl Assistants {
    /// The first assistant opens at once, in `mode`.
    pub fn new(mode: Mode, lease: Arc<Mutex<Lease>>, spawn: Spawn) -> Result<Assistants, String> {
        let mut ui = Assistants {
            coordinator: Coordinator::new(mode),
            lease,
            slots: BTreeMap::new(),
            spawn,
            mode,
            private: false,
            target: None,
            refusal: None,
            screens: Vec::new(),
            primary: 0,
            voice: Voice::none(),
            awaiting: Vec::new(),
            by_name: false,
            open: None,
            clip: None,
            documents: PathBuf::new(),
            opened: None,
            drive_needs_full_screen: false,
            own_desktop: false,
            desks: Desks::default(),
            failed_task: false,
            activity: Activity::default(),
            learned: None,
            scheduled: Vec::new(),
            notices: Vec::new(),
            tell_me: true,
            popover_open: false,
            due: VecDeque::new(),
            due_now: None,
            spoken: Vec::new(),
            part: None,
            parts: Vec::new(),
            asked_part: false,
            brain_down: None,
        };
        let first = ui.coordinator.selected();
        let spec = ui.spec_for(first);
        ui.open(first, spec)?;
        Ok(ui)
    }

    /// A typed or spoken request.
    pub fn submit(&mut self, text: &str, now: f64) {
        self.request(text, now, false);
    }

    /// How `request`, about to run on `id`, was said: from a transcript of
    /// `id`'s own session (its task counts the speech, and the transcript's
    /// row goes), spoken but heard by another session (voice only), or typed.
    fn said(&mut self, id: AssistantId, request: &str) -> Said {
        let text = request.trim();
        if let Some(id) = self.due_now.take() {
            return Said::Scheduled(id);
        }
        let Some(at) = self
            .spoken
            .iter()
            .position(|p| p.text == text && p.runner.is_none_or(|r| r == id))
        else {
            return Said::Typed;
        };
        let spoken = self.spoken.remove(at);
        let session = self.slots.get(&id).map(|s| s.session);
        match spoken.transcript {
            Some((tid, source)) if source.aid == id.0 && Some(source.session) == session => {
                self.activity.transcript_used(source, &tid);
                Said::Transcript(tid)
            }
            _ => Said::Spoken,
        }
    }

    /// Spoken requests that will not run any more: `id`'s (a stop, a
    /// close), or all of them.
    fn forget_spoken(&mut self, id: Option<AssistantId>) {
        self.spoken.retain(|p| id.is_some_and(|id| p.runner != Some(id)));
        if id.is_none() {
            self.parts.clear();
        }
    }

    /// `spoken`: the person said it, so a refusal is said back to them
    /// whatever Settings say about replies.
    /// The assistant that runs it or queues it, if one does.
    fn request(&mut self, text: &str, now: f64, aloud: bool) -> Option<AssistantId> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        self.refusal = None;
        if self.part.is_none()
            && (self.on_answer(text, aloud) || self.on_copied(text, aloud) || self.open_by_name(text, aloud))
        {
            return None;
        }
        if self.needs_app(self.mode) {
            // Without an app, a Private session would see the whole screen.
            self.refuse_aloud(NO_APP_CHOSEN, aloud);
            return None;
        }
        // The words the task gets: without a "meanwhile" cue.
        let words = crate::cue::split(text).1.trim().to_owned();
        // An older request in the same words is not what this one is about.
        self.parts.retain(|(of, _)| *of != words);
        let part = self.part.take().filter(|_| self.sees_screen());
        self.asked_part |= part.is_some();
        self.parts.extend(part.map(|p| (words, p)));
        let taken = match self.coordinator.route(text, None, now) {
            Route::Run(id, request) => {
                self.start(id, request, now);
                Some(id)
            }
            Route::Open(id, request) => {
                // A reused extra starts over: a fresh session, its history gone.
                self.drop_slot(id);
                self.start(id, request, now);
                Some(id)
            }
            Route::AnswerHearing(id) => {
                if let Some(slot) = self.slots.get_mut(&id) {
                    slot.detail = HEARD.into();
                }
                None
            }
            Route::Add(id, words) => {
                self.add_words(id, &words);
                Some(id)
            }
            Route::Queue(id, _) => Some(id),
            Route::Refuse(copy) => {
                self.refuse_aloud(copy, aloud);
                None
            }
        };
        self.settle();
        taken
    }

    /// The part of the screen `request`, about to run, is about.
    fn part_of(&mut self, request: &str) -> Option<Part> {
        let text = request.trim();
        let at = self.parts.iter().position(|(of, _)| of == text)?;
        Some(self.parts.remove(at).1)
    }

    /// The mode works from the person's own screen, so a part can be marked.
    pub fn sees_screen(&self) -> bool {
        self.mode != Mode::Browser && !(self.mode == Mode::Background && self.own_desktop)
    }

    /// The person dragged a box on `screen` (Qt's list), in its logical
    /// pixels: the next request is about that part.
    pub fn mark_part(&mut self, screen: usize, [x, y, w, h]: [f64; 4]) {
        let Some(d) = self.screens.get(screen) else { return };
        let scale = overlay::scale_of(d);
        self.part = (w >= 4.0 && h >= 4.0 && self.sees_screen())
            .then(|| [d.origin[0] + x * scale, d.origin[1] + y * scale, w * scale, h * scale]);
    }

    /// The next request is about the whole screen again.
    pub fn forget_part(&mut self) {
        self.part = None;
    }

    pub fn has_part(&self) -> bool {
        self.part.is_some()
    }

    /// Once after a request about a part was sent: the app's windows are to
    /// leave the screen for its picture.
    pub fn take_asked_part(&mut self) -> bool {
        std::mem::take(&mut self.asked_part)
    }

    /// "add up what I copied": done here, from the clipboard and back to it,
    /// while the selected assistant is free. The text goes nowhere else.
    fn on_copied(&mut self, text: &str, aloud: bool) -> bool {
        let (Some(clip), Some(job)) = (self.clip, crate::copied::asked(text)) else {
            return false;
        };
        if self.mode == Mode::DryRun || self.selected_busy() {
            return false;
        }
        match crate::copied::run(job, &clip(None)) {
            Ok(done) => {
                if let Some(copy) = done.copy {
                    clip(Some(copy));
                }
                self.refuse_aloud(&done.say, aloud);
            }
            Err(why) => self.refuse_aloud(&why, aloud),
        }
        true
    }

    /// The assistant the next words go to is working.
    fn selected_busy(&self) -> bool {
        self.coordinator
            .assistant(self.coordinator.selected())
            .is_some_and(|a| a.is_busy())
    }

    /// "open Kate", said by the person while the selected assistant is free,
    /// in a mode that acts on their desktop: opened here, as from the menu.
    /// Any other words, and names nothing has, are a request like any other.
    fn open_by_name(&mut self, text: &str, aloud: bool) -> bool {
        let acts = self.mode == Mode::Drive || (self.mode == Mode::Background && !self.own_desktop);
        let (true, false, Some(name)) = (acts, self.selected_busy(), cue::opens(text)) else {
            return false;
        };
        let Some(open) = &mut self.open else { return false };
        match open(name) {
            Ok(None) => return false,
            Ok(Some(opened)) => {
                self.refuse_aloud(&format!("Opened {}.", opened.name), aloud);
                // Naming the app is choosing it, when none was chosen.
                let choose = self.mode == Mode::Background && self.target.is_none() && !opened.names.is_empty();
                self.opened = choose.then_some(opened);
            }
            Err(e) => self.refuse_aloud(&format!("Could not open {name}. {e}"), aloud),
        }
        true
    }

    /// How "open Kate" opens things (the app gives the platform's).
    pub fn set_open(&mut self, open: Open) {
        self.open = Some(open);
    }

    /// The clipboard for jobs on copied text (the app gives Qt's).
    pub fn set_clip(&mut self, clip: Clip) {
        self.clip = Some(clip);
    }

    /// An app that was just opened to work in: find its window, then
    /// [`Self::work_in`].
    pub fn take_opened(&mut self) -> Option<Opened> {
        self.opened.take()
    }

    /// Work in the app that was opened, unless one was chosen meanwhile.
    pub fn work_in(&mut self, target: Target) {
        if self.target.is_none() && self.mode == Mode::Background && !self.own_desktop {
            self.refusal = Some(format!("{} is open. Say what to do in it.", target.name));
            self.set_target(Some(target));
        }
    }

    /// Words that change `id`'s task: to its brain, or into the request when
    /// the brain does not have that yet (another assistant holds the input).
    fn add_words(&mut self, id: AssistantId, words: &str) {
        let said = self.said(id, words);
        let Some(slot) = self.slots.get_mut(&id) else { return };
        if let Some(request) = &mut slot.waiting {
            request.push('\n');
            request.push_str(words);
            return;
        }
        slot.handle.add_words(words, said);
        slot.detail = ADDED.into();
    }

    // ------------------------------------------------------------ voice

    /// The microphone and the speaker (the app gives Qt's; until then there
    /// is none).
    pub fn set_voice(&mut self, voice: Voice) {
        self.voice = voice;
    }

    /// Settings' "speak replies" changed.
    pub fn set_speak_replies(&mut self, on: bool) {
        self.voice.speaker().set_enabled(on);
    }

    /// A session is open, so speech can be turned into words.
    pub fn connected(&self) -> bool {
        self.slots.values().any(|s| s.connected == Some(true))
    }

    /// The microphone is open (the popover says "Listening").
    pub fn listening(&self) -> bool {
        self.voice.listening()
    }

    /// Push to talk is held: speech is cut off and the microphone opens.
    pub fn listen(&mut self) {
        self.refusal = None;
        if self.listening_by_name() {
            // The key takes over: the person says when they are done.
            self.voice.cancel();
        }
        self.by_name &= self.voice.listening() || !self.awaiting.is_empty();
        if let Err(e) = self.voice.listen() {
            self.refuse_aloud(&format!("{} {e}", voice::MIC_UNAVAILABLE), true);
        }
    }

    /// The wake phrase was heard: `device` has what is said after it. False
    /// when the microphone is in use already.
    pub fn listen_by_name(&mut self, device: Box<dyn MicDevice>) -> bool {
        if self.voice.listening() || !self.awaiting.is_empty() || self.voice.listen_with(Ok(device)).is_err() {
            return false;
        }
        self.refusal = None;
        self.by_name = true;
        true
    }

    /// The open microphone is the wake phrase's.
    pub fn listening_by_name(&self) -> bool {
        self.by_name && self.voice.listening() && self.awaiting.is_empty()
    }

    /// Push to talk was let go: the microphone closes and what it heard goes
    /// to the first connected assistant's session to be turned into words;
    /// they come back through `drain` and are routed like typed ones.
    pub fn listen_end(&mut self) {
        if !self.voice.listening() {
            // Stopped while held: nothing was kept.
            return;
        }
        let pcm = self.voice.finish();
        let min = (voice::MIN_SPEECH.as_secs_f64() * f64::from(voice::SAMPLE_RATE)) as usize * 2;
        if pcm.len() < min {
            self.refuse_aloud(voice::NOT_HEARD, true);
            return;
        }
        let first = self.slots.iter().find(|(_, s)| s.connected == Some(true));
        let Some((id, slot)) = first else {
            self.refuse_aloud(voice::NOT_CONNECTED_YET, true);
            return;
        };
        self.refusal = None;
        slot.handle.send_audio(pcm);
        slot.handle.end_audio(true);
        self.awaiting.push(*id);
    }

    /// What the person said, in words: a stop word stops the selected
    /// assistant, anything else is a request.
    /// `transcript`: the brain's id for these words and the session that
    /// made them.
    fn spoken(&mut self, words: &str, transcript: Option<(String, Source)>, now: f64) {
        if voice::is_stop(words) {
            self.refusal = None;
            let selected = self.coordinator.selected();
            self.stop(selected, now);
            return;
        }
        // The words the task gets: without a "meanwhile" cue.
        let text = crate::cue::split(words.trim()).1.trim().to_owned();
        self.spoken.push(Spoken {
            text: text.clone(),
            transcript,
            runner: None,
        });
        let runner = self.request(words, now, true);
        // Still here: queued behind `runner`, or refused (no task takes it).
        if let Some(at) = self.spoken.iter().rposition(|p| p.text == text && p.runner.is_none()) {
            match runner {
                Some(id) => self.spoken[at].runner = Some(id),
                None => {
                    self.spoken.remove(at);
                }
            }
        }
    }

    /// Show `copy` where refusals show, and say it (the selected assistant's
    /// voice): nothing a person asked for is dropped silently.
    /// `forced`: even with replies off (the refusal is of the person's own speech).
    fn refuse_aloud(&mut self, copy: &str, forced: bool) {
        crate::bench::emit("refusal", serde_json::json!({ "text": copy }));
        self.refusal = Some(copy.into());
        let selected = self.coordinator.selected();
        let speaker = self.voice.speaker();
        speaker.select(selected);
        if forced {
            speaker.say_forced(selected, copy);
        } else {
            speaker.say(selected, copy);
        }
    }

    /// The recording reached its longest and the microphone closed: what it
    /// heard goes on, and the person is told why it ended.
    pub fn mic_full(&mut self) {
        if self.voice.listening() {
            self.listen_end();
            self.refuse_aloud(voice::RECORDING_CAP, true);
        }
    }

    /// Close the microphone and keep nothing (the app is quitting).
    pub fn stop_listening(&mut self) {
        self.voice.cancel();
    }

    /// The mode switch. Drive only with the person's consent and Drive
    /// unlocked on this platform; false (and nothing changes) otherwise.
    pub fn set_mode(&mut self, mode: Mode, drive_allowed: bool) -> bool {
        if mode == Mode::Drive && !drive_allowed {
            return false;
        }
        if mode == Mode::Drive && self.private && self.drive_needs_full_screen {
            self.refuse(DRIVE_NEEDS_FULL_SCREEN);
            return false;
        }
        self.mode = mode;
        let id = self.coordinator.selected();
        if self.coordinator.set_mode(id, mode) == ModeChange::Reopen {
            self.reopen_if_idle(id);
        }
        true
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Private mode: every session sees only the chosen app.
    pub fn set_private(&mut self, on: bool) {
        if on && self.mode == Mode::Drive && self.drive_needs_full_screen {
            self.refuse(DRIVE_NEEDS_FULL_SCREEN);
            return;
        }
        self.private = on;
        self.reopen_if_idle(self.coordinator.selected());
    }

    pub fn private(&self) -> bool {
        self.private
    }

    /// Drive acts through the whole screen here (Wayland): Drive and
    /// Private mode refuse each other, saying why.
    pub fn set_drive_needs_full_screen(&mut self, on: bool) {
        self.drive_needs_full_screen = on;
    }

    /// Where the assistants' own desktops are (from the start).
    pub fn set_desks(&mut self, desks: Desks) {
        self.desks = desks;
    }

    /// Background works on a desktop of its own, or on the person's. Off
    /// closes those desktops, once no task uses them (`settle`).
    pub fn set_own_desktop(&mut self, on: bool) {
        self.own_desktop = on;
        self.reopen_if_idle(self.coordinator.selected());
        self.settle();
    }

    pub fn own_desktop(&self) -> bool {
        self.own_desktop
    }

    pub fn selected(&self) -> AssistantId {
        self.coordinator.selected()
    }

    /// Private without a chosen app would show a session the whole screen.
    fn needs_app(&self, mode: Mode) -> bool {
        let own = self.own_desktop && mode == Mode::Background;
        self.private && mode != Mode::Browser && !own && self.target.is_none()
    }

    /// The app for Background and Private sessions.
    pub fn set_target(&mut self, target: Option<Target>) {
        self.target = target;
        self.reopen_if_idle(self.coordinator.selected());
    }

    pub fn target(&self) -> Option<&Target> {
        self.target.as_ref()
    }

    /// Stop on a card: its task is cancelled and its queue cleared (its
    /// session answers a waiting pill No).
    pub fn stop(&mut self, id: AssistantId, now: f64) {
        self.forget_spoken(Some(id));
        self.forget_awaited(id);
        self.due.retain(|(of, _)| *of != id);
        if id == self.coordinator.selected() {
            self.voice.speaker().stop();
        }
        self.keep_stopped(id);
        if let Some(slot) = self.slots.get_mut(&id) {
            slot.waiting = None;
            slot.end_task();
            slot.handle.stop(&mut self.coordinator, &self.lease, now);
        }
        self.settle();
    }

    /// The person is about to stop `id`: Activity says so of what it does,
    /// also of a request the brain has not taken up yet.
    fn keep_stopped(&mut self, id: AssistantId) {
        let Some(slot) = self.slots.get(&id) else { return };
        let source = slot.source(id);
        if self.coordinator.assistant(id).is_some_and(|a| busy(a.state())) {
            self.activity
                .finish(source, None, &slot.title, activity::End::Stopped, "");
        }
        self.activity.stopped(source);
    }

    /// Words `id`'s session was still working out will not come: say so.
    fn forget_awaited(&mut self, id: AssistantId) {
        let before = self.awaiting.len();
        self.awaiting.retain(|a| *a != id);
        if self.awaiting.len() != before {
            self.refusal = Some(voice::STOPPED_LISTENING.into());
        }
    }

    /// Esc twice or Super+Esc:
    /// every task stops, every queue clears, nobody holds input, every pill
    /// is answered No and every drawing goes.
    pub fn stop_all(&mut self, now: f64) {
        self.forget_spoken(None);
        self.due.clear();
        // Nothing is heard or said any more.
        if !self.awaiting.is_empty() {
            self.awaiting.clear();
            self.refusal = Some(voice::STOPPED_LISTENING.into());
        }
        self.voice.cancel();
        self.voice.speaker().stop();
        for id in self.slots.keys().copied().collect::<Vec<_>>() {
            self.keep_stopped(id);
        }
        let handles = self.slots.values().map(|s| &s.handle);
        stop_everything(handles, &mut self.coordinator, &self.lease, now);
        for slot in self.slots.values_mut() {
            slot.waiting = None;
            slot.end_task();
        }
        self.settle();
    }

    /// The drawings of `id` go now (a dismiss).
    pub fn dismiss_ink(&mut self, id: AssistantId) {
        if let Some(slot) = self.slots.get_mut(&id) {
            slot.clear_ink();
        }
    }

    /// Answer whatever `id`'s pill asks now: the keyboard's Approve and
    /// Cancel (Task 12's hotkeys). Nothing when it asks nothing.
    pub fn answer_current(&mut self, id: AssistantId, approved: bool) {
        let current = self
            .slots
            .get(&id)
            .and_then(|s| s.confirm.as_ref())
            .map(|r| r.confirm_id.clone());
        if let Some(confirm_id) = current {
            self.answer(id, &confirm_id, approved);
        }
    }

    /// A pill was answered (its countdown running out answers No). An
    /// answer to a question that is no longer the assistant's changes
    /// nothing.
    pub fn answer(&mut self, id: AssistantId, confirm_id: &str, approved: bool) {
        if let Some(slot) = self.slots.get_mut(&id)
            && slot.confirm.as_ref().is_some_and(|r| r.confirm_id == confirm_id)
        {
            slot.confirm = None;
            slot.declined = (!approved && slot.missed.is_none()).then(Instant::now);
            slot.handle.answer_confirm(confirm_id, approved);
        }
    }

    /// A pill's countdown ran out with no answer. A question that waits stays
    /// open and moves to the popover. One that does not is answered No by the
    /// pill (`answer`). Nothing here ever approves.
    pub fn pill_ran_out(&mut self, id: AssistantId, confirm_id: &str) {
        if let Some(slot) = self.slots.get_mut(&id)
            && let Some(request) = slot.confirm.as_ref().filter(|r| r.confirm_id == confirm_id)
        {
            let summary = request.summary.clone();
            if request.waits {
                slot.pill_over = true;
                self.tell(&format!("Waiting for your answer: {summary}"));
            } else {
                slot.missed = Some(summary);
            }
        }
    }

    /// A notification for a person who is not looking.
    fn tell(&mut self, text: &str) {
        if self.tell_me && !self.popover_open {
            self.notices.push(activity::shortened(text, NOTICE_CHARS));
        }
    }

    /// Settings' "tell me when a task ends or needs me" changed.
    pub fn set_tell_me(&mut self, on: bool) {
        self.tell_me = on;
    }

    /// The popover opened or closed.
    pub fn set_popover_open(&mut self, on: bool, now: f64) {
        self.popover_open = on;
        self.coordinator.set_watched(on, now);
    }

    /// `id`'s task ended, and not by a stop: Activity keeps how, and a
    /// notification says so, unless the person ended it with a No or it was
    /// a command over at once.
    fn ended(&mut self, id: AssistantId, task: Option<&str>, failed: bool, now: f64) {
        let Some(slot) = self.slots.get_mut(&id) else { return };
        let source = slot.source(id);
        let words = match slot.missed.as_deref() {
            Some(question) if failed => format!("Nobody answered: {question}"),
            _ => slot.last.clone(),
        };
        let end = if failed {
            activity::End::Failed
        } else {
            activity::End::Done
        };
        self.activity.finish(source, task, &slot.title, end, &words);
        let said_no = failed && slot.declined.is_some_and(|at| at.elapsed() < SAID_NO);
        if said_no || (slot.instant && now - slot.started < QUICK_S) {
            return;
        }
        let title = slot.title.trim().trim_end_matches('.');
        let text = if failed {
            format!("Failed: {title}. {words}")
        } else {
            format!("Done: {title}")
        };
        self.tell(text.trim());
    }

    /// Qt's screens changed; `primary` is where drops without a place rest.
    pub fn set_screens(&mut self, screens: Vec<DisplayInfo>, primary: usize) {
        self.primary = if primary < screens.len() { primary } else { 0 };
        self.screens = screens;
    }

    /// The × on an extra assistant's card: it closes now. Never the first.
    pub fn close(&mut self, id: AssistantId) {
        self.forget_spoken(Some(id));
        if id != self.coordinator.assistants()[0].id() {
            self.keep_stopped(id);
        }
        if self.coordinator.close(id) {
            self.drop_slot(id);
            self.settle();
        }
    }

    /// The pointer is over a card: its automatic close waits.
    pub fn hover(&mut self, id: AssistantId, on: bool, now: f64) {
        self.coordinator.set_hovered(id, on, now);
    }

    /// Close the extra assistants whose countdown ran out, and let go of
    /// finished tasks' ink that has stayed long enough.
    pub fn tick(&mut self, now: f64) {
        for id in self.coordinator.tick(now) {
            self.drop_slot(id);
        }
        for slot in self.slots.values_mut() {
            if slot.ink_until.is_some_and(|at| at <= now) {
                slot.clear_ink();
            }
        }
        self.settle();
    }

    /// When `tick` next has something to do (an automatic close or ink
    /// going); None while nothing counts down.
    pub fn next_close_at(&self) -> Option<f64> {
        self.slots
            .values()
            .filter_map(|s| s.ink_until)
            .chain(self.coordinator.next_close_at())
            .min_by(f64::total_cmp)
    }

    /// Apply what the assistants sent.
    pub fn drain(&mut self, now: f64) {
        let ids: Vec<AssistantId> = self.slots.keys().copied().collect();
        let mut heard = Vec::new();
        for id in ids {
            // The slot can change (a reopen) or go while its events apply.
            while let Some(slot) = self.slots.get_mut(&id) {
                let Ok(event) = slot.handle.events().try_recv() else {
                    break;
                };
                let was_busy = self.coordinator.assistant(id).is_some_and(|a| busy(a.state()));
                let outcome = on_event(&slot.handle, &event, &mut self.coordinator, &self.lease, now);
                if outcome == Outcome::Stale {
                    continue;
                }
                slot.show(&event.event, was_busy, now);
                // An older question was closed; the one asked since still waits.
                if matches!(event.event, AssistantEvent::ConfirmClosed(_)) && slot.confirm.is_some() {
                    self.coordinator.set_state(id, AssistantState::WaitingForApproval);
                }
                let source = slot.source(id);
                bench_event(id, source, &event.event);
                match &event.event {
                    AssistantEvent::Task(task) => self.activity.push(source, task),
                    AssistantEvent::Learned(list) => self.learned = Some(list.clone()),
                    AssistantEvent::Scheduled(items) => self.scheduled = items.clone(),
                    AssistantEvent::Due(due) => self.due.push_back((id, due.clone())),
                    AssistantEvent::Notice(text) => {
                        self.voice.speaker().say(id, text);
                        self.refusal = Some(text.clone());
                        self.notices.push(text.clone());
                    }
                    AssistantEvent::Say(text) => {
                        let selected = self.coordinator.selected();
                        self.voice.speaker().select(selected);
                        self.voice.speaker().say(id, text);
                    }
                    AssistantEvent::Transcript { text, id: tid, usage } => {
                        let by_name = self.awaiting.contains(&id) && std::mem::take(&mut self.by_name);
                        let words = if by_name { wake::without_phrase(text) } else { text };
                        if let Some(tid) = tid {
                            self.activity.push_transcript(source, tid, text, usage.as_ref());
                        }
                        if let Some(at) = self.awaiting.iter().position(|a| *a == id) {
                            self.awaiting.remove(at);
                            if by_name && words.trim().is_empty() {
                                // The phrase alone, or something like it: nobody asked for anything.
                            } else if words.trim().is_empty() {
                                // Transcribed (and counted) but nothing was left of
                                // it: said now, no task, no empty request. The
                                // brain's error after it finds this utterance over.
                                self.refuse_aloud(voice::NOT_HEARD, true);
                            } else {
                                heard.push((words.to_owned(), tid.clone().map(|t| (t, source))));
                            }
                        }
                    }
                    AssistantEvent::AudioFailed(why) => {
                        // The brain could not make words of it (silence, no
                        // key, too long): that ends this utterance.
                        if let Some(at) = self.awaiting.iter().position(|a| *a == id) {
                            self.awaiting.remove(at);
                            self.refuse_aloud(why, true);
                        }
                    }
                    AssistantEvent::Finished { failed, task } => {
                        self.failed_task |= *failed;
                        self.ended(id, task.as_deref(), *failed, now);
                    }
                    AssistantEvent::Disconnected => {
                        if was_busy {
                            self.ended(id, None, true, now);
                        }
                        let before = self.awaiting.len();
                        self.awaiting.retain(|a| *a != id);
                        if self.awaiting.len() != before {
                            self.refuse_aloud(voice::LOST_WHILE_LISTENING, true);
                        }
                    }
                    _ => {}
                }
                if let Outcome::RunNext(request) = outcome {
                    self.start(id, request, now);
                }
            }
        }
        for (words, transcript) in heard {
            self.spoken(&words, transcript, now);
        }
        self.run_due(now);
        self.settle();
    }

    /// Start a scheduled request whose time came, once its assistant is
    /// free: as the person's own words, in the mode it has now.
    fn run_due(&mut self, now: f64) {
        let Some((id, due)) = self.due.front().cloned() else {
            return;
        };
        let assistant = self.coordinator.assistant(id);
        if assistant.is_some_and(|a| a.is_busy()) {
            return;
        }
        self.due.pop_front();
        let Some(mode) = assistant.map(|a| a.mode()) else {
            return;
        };
        if self.needs_app(mode) {
            self.refuse_aloud(&format!("Not run: {}. {NO_APP_CHOSEN}", due.text), false);
        } else if let Route::Run(id, _) = self.coordinator.route(&due.text, Some(id), now) {
            self.due_now = Some(due.id);
            self.start(id, due.text, now);
            self.due_now = None;
        }
    }

    /// Reminders, requests for later and watches, as rows.
    pub fn scheduled(&self) -> Vec<ScheduledRow> {
        self.scheduled.iter().map(ScheduledRow::from).collect()
    }

    /// The × on such a row.
    pub fn cancel_scheduled(&self, id: u64) {
        if let Some(slot) = self.slots.values().find(|s| s.connected == Some(true)) {
            slot.handle.schedule(ScheduleSet {
                cancel: Some(id.into()),
                ..ScheduleSet::default()
            });
        }
    }

    /// Notices not shown yet.
    pub fn take_notices(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notices)
    }

    /// Some assistant has a task: running, queued or waiting for an answer.
    pub fn any_busy(&self) -> bool {
        self.coordinator.assistants().iter().any(|a| busy(a.state()))
    }

    /// Drive's consent was taken back: every assistant that is in Drive (its
    /// session or its mode) stops its task and falls back to Dry run, with a
    /// fresh session when idle. Assistants in other modes keep working.
    pub fn revoke_drive(&mut self, now: f64) {
        if self.mode == Mode::Drive {
            self.mode = Mode::DryRun;
        }
        let in_drive: Vec<AssistantId> = self
            .coordinator
            .assistants()
            .iter()
            .map(|a| a.id())
            .filter(|id| {
                self.slots.get(id).is_some_and(|s| s.spec.mode == Mode::Drive)
                    || self.coordinator.assistant(*id).is_some_and(|a| a.mode() == Mode::Drive)
            })
            .collect();
        for id in in_drive {
            if self.coordinator.assistant(id).is_some_and(|a| busy(a.state())) {
                self.stop(id, now);
            }
            if self.coordinator.set_mode(id, Mode::DryRun) == ModeChange::Reopen {
                self.reopen_if_idle(id);
            }
        }
    }

    /// The Activity view's rows, newest first.
    pub fn activity(&self) -> Vec<activity::Row> {
        self.activity.rows()
    }

    /// Keep or No on a card (Good or Forget, when it was kept already).
    pub fn keep(&mut self, id: AssistantId, keep: bool) {
        if let Some(slot) = self.slots.get_mut(&id)
            && let Some((task_id, _)) = slot
                .learned
                .take_if(|(_, l)| matches!(l.state.as_str(), "offer" | "kept"))
        {
            slot.handle.learn(LearnedSet {
                task_id: Some(task_id),
                keep: Some(keep),
                ..LearnedSet::default()
            });
        }
    }

    /// Copy or Save on a card. The answer goes to the clipboard or to a file
    /// in Documents, and nowhere else.
    pub fn keep_answer(&mut self, id: AssistantId, keep: Keep) {
        let (clip, documents) = (self.clip, self.documents.clone());
        let Some(slot) = self.slots.get_mut(&id).filter(|s| !s.answer.is_empty()) else {
            return;
        };
        slot.saved = match keep {
            Keep::Copy => match clip {
                Some(clip) => {
                    clip(Some(slot.answer.clone()));
                    "Copied.".into()
                }
                None => return,
            },
            Keep::Save => match answers::save(&documents, &slot.title, &slot.answer) {
                Ok(file) => format!("Saved as {}", file.display()),
                Err(why) => why,
            },
        };
    }

    /// "save the answer to a file": the selected assistant's last one, while
    /// it is free.
    fn on_answer(&mut self, text: &str, aloud: bool) -> bool {
        let Some(keep) = answers::asked(text) else { return false };
        let id = self.coordinator.selected();
        if self.selected_busy() || self.slots.get(&id).is_none_or(|s| s.answer.is_empty()) {
            return false;
        }
        self.keep_answer(id, keep);
        let said = self.slots.get(&id).map(|s| s.saved.clone()).unwrap_or_default();
        // Spoken, a whole path is a long list of folders.
        self.refuse_aloud(
            if said.starts_with("Saved as ") {
                "Saved in Documents, in the folder Falling Fast."
            } else {
                &said
            },
            aloud,
        );
        true
    }

    /// Where Save puts answers (the app gives Qt's Documents folder).
    pub fn set_documents(&mut self, folder: PathBuf) {
        self.documents = folder;
    }

    /// Change what was learned (the Settings window), or with nothing in
    /// `change` ask for the list. Every session shares it: any open one will do.
    pub fn learn(&self, change: LearnedSet) {
        if let Some(slot) = self.slots.values().find(|s| s.connected == Some(true)) {
            slot.handle.learn(change);
        }
    }

    /// What the brain can repeat, once asked for.
    pub fn learned(&self) -> Option<&LearnedList> {
        self.learned.as_ref()
    }

    /// Copy on an Activity row: what it answered, or why it failed.
    pub fn copy_activity(&self, row: i32) {
        if let (Some(clip), Some(text)) = (self.clip, self.activity.text(row)) {
            clip(Some(text.to_owned()));
        }
    }

    /// The Activity view's Clear.
    pub fn clear_activity(&mut self) {
        self.activity.clear();
    }

    /// Whether a task failed since this was last asked.
    pub fn take_failed_task(&mut self) -> bool {
        std::mem::take(&mut self.failed_task)
    }

    /// Show `why` where refusals show (until the next request).
    pub fn refuse(&mut self, why: &str) {
        crate::bench::emit("refusal", serde_json::json!({ "text": why }));
        self.refusal = Some(why.into());
    }

    /// Why the brain is down, or None once it is up again (which takes the
    /// reason away, and nothing else).
    pub fn brain_news(&mut self, news: Option<String>) {
        if let Some(old) = self.brain_down.take()
            && self.refusal.as_ref() == Some(&old)
        {
            self.refusal = None;
        }
        if let Some(why) = &news {
            self.refuse(why);
        }
        self.brain_down = news;
    }

    /// The last refusal, until the next request.
    pub fn refusal(&self) -> Option<&str> {
        self.refusal.as_deref()
    }

    /// The cards, sorted by assistant id.
    pub fn cards(&self) -> Vec<Card> {
        let mut cards: Vec<Card> = self
            .coordinator
            .assistants()
            .iter()
            .enumerate()
            .map(|(at, a)| {
                let slot = self.slots.get(&a.id());
                let connected = slot.and_then(|s| s.connected);
                let (status, tone) = match (a.state(), slot.and_then(|s| s.verdict.as_ref())) {
                    // An ended instant step says what a reading showed.
                    (AssistantState::Completed | AssistantState::Failed, Some(v)) if connected != Some(false) => {
                        activity::verdict_words(v)
                    }
                    (state, _) => {
                        let (status, tone) = status(state, connected);
                        (status.to_string(), tone)
                    }
                };
                let title = slot.map(|s| s.title.as_str()).filter(|t| !t.is_empty());
                let learned = slot.and_then(|s| s.learned.as_ref()).map(|(_, l)| l);
                let offer = learned.filter(|l| !busy(a.state()) && matches!(l.state.as_str(), "offer" | "kept"));
                let answer = slot
                    .filter(|s| !busy(a.state()) && answers::is_long(&s.answer))
                    .map(|s| s.answer.clone())
                    .unwrap_or_default();
                Card {
                    aid: a.id().0,
                    number: a.id().0 + 1,
                    title: title.unwrap_or(NO_TASK).to_string(),
                    status,
                    tone,
                    // Not twice: the whole answer stands below.
                    detail: slot
                        .map(|s| s.detail.clone())
                        .filter(|d| *d != answer)
                        .unwrap_or_default(),
                    queued: a.queued(),
                    busy: busy(a.state()),
                    closable: at > 0,
                    instant: slot.is_some_and(|s| s.instant),
                    replay: learned.map_or("", |l| match l.state.as_str() {
                        "replayed" => "Replayed",
                        "took_over" => "Partly replayed",
                        _ => "",
                    }),
                    offer: offer.map(offer_words).unwrap_or_default(),
                    kept: offer.is_some_and(|l| l.state == "kept"),
                    plan: offer.map(|l| l.plan.join("\n")).unwrap_or_default(),
                    answer,
                    saved: slot.map(|s| s.saved.clone()).unwrap_or_default(),
                }
            })
            .collect();
        cards.sort_by_key(|c| c.aid);
        cards
    }

    /// What the overlay shows now, sorted by assistant id.
    pub fn overlay(&self) -> OverlayView {
        let open = self.coordinator.assistants();
        let numbered = open.len() > 1;
        let mut view = OverlayView::default();
        for a in open {
            let Some(slot) = self.slots.get(&a.id()) else { continue };
            let (aid, number) = (a.id().0, a.id().0 + 1);
            view.acting |= a.state() == AssistantState::Running;
            let placed = slot.point.and_then(|p| overlay::to_screen(p, &self.screens));
            // No target yet, or one on no screen Qt knows: it rests on the
            // primary screen.
            let (screen, x, y) = match &placed {
                Some((screen, at)) => (screen.0, Some(at.x()), Some(at.y())),
                None => (self.primary, None, None),
            };
            view.drops.push(DropView {
                aid,
                number,
                numbered,
                screen: Some(screen),
                x,
                y,
                state: motion(a.state(), slot.retrying),
                busy: busy(a.state()),
                label: slot.label.clone(),
                say: slot.say.clone(),
                say_id: slot.say_id,
            });
            // A pill only while its assistant waits for the answer: whatever
            // path stopped a task (a card's Stop, a stop for everyone, a lost
            // brain), its question does not stay on screen.
            let waiting = a.state() == AssistantState::WaitingForApproval;
            if let Some(request) = slot.confirm.as_ref().filter(|_| waiting) {
                view.pills.push(PillView {
                    aid,
                    number,
                    numbered,
                    confirm_id: request.confirm_id.clone(),
                    summary: request.summary.clone(),
                    countdown_s: request.countdown_s,
                    waits: request.waits,
                    waiting: slot.pill_over,
                    screen,
                    x,
                    y,
                });
            }
            view.ink
                .extend(slot.marks.iter().filter_map(|m| ink_view(aid, m, &self.screens)));
        }
        // Said without a key or the popover: this is what shows it listens.
        let selected = self.coordinator.selected().0;
        if self.listening_by_name()
            && let Some(drop) = view.drops.iter_mut().find(|d| d.aid == selected)
        {
            (drop.state, drop.busy, drop.label) = ("working", true, "Listening".into());
        }
        view.drops.sort_by_key(|d| d.aid);
        view.pills.sort_by_key(|p| p.aid);
        view
    }

    /// The popover's top line: "Brain disconnected" while any session is
    /// away, else the selected assistant's status.
    pub fn headline(&self) -> &'static str {
        self.headline_and_tone().0
    }

    pub fn headline_and_tone(&self) -> (&'static str, &'static str) {
        if self.slots.values().any(|s| s.connected == Some(false)) {
            return (BRAIN_DISCONNECTED, "disconnected");
        }
        let selected = self.coordinator.selected();
        let state = self
            .coordinator
            .assistant(selected)
            .map_or(AssistantState::Idle, |a| a.state());
        status(state, None)
    }

    // ------------------------------------------------------------ inside

    /// The session `id` must have now: its mode, and the app when bound.
    fn spec_for(&self, id: AssistantId) -> SessionSpec {
        let mode = self.coordinator.assistant(id).map_or(self.mode, |a| a.mode());
        // A browser task sees its own tabs, never the screen or an app on it.
        let own_desktop = self.own_desktop && mode == Mode::Background;
        let bound = !own_desktop && (mode == Mode::Background || (self.private && mode != Mode::Browser));
        SessionSpec {
            mode,
            own_desktop,
            target: if bound { self.target.clone() } else { None },
        }
    }

    /// Open a session for `id`; an earlier one of its own closes. The card
    /// keeps its title and last words.
    fn open(&mut self, id: AssistantId, spec: SessionSpec) -> Result<(), String> {
        let (handle, capture) = (self.spawn)(id, &spec)?;
        let mut slot = Slot {
            session: next_session(),
            instant: false,
            verdict: None,
            learned: None,
            waiting_said: Said::Typed,
            waiting_part: None,
            handle,
            capture,
            spec,
            connected: None,
            title: String::new(),
            detail: String::new(),
            waiting: None,
            point: None,
            marks: Vec::new(),
            ink_until: None,
            label: String::new(),
            say: String::new(),
            say_id: 0,
            answer: String::new(),
            saved: String::new(),
            last: String::new(),
            started: 0.0,
            declined: None,
            missed: None,
            confirm: None,
            pill_over: false,
            retrying: false,
        };
        if let Some(old) = self.slots.remove(&id) {
            slot.title = old.title;
            slot.detail = old.detail;
            slot.answer = old.answer;
            slot.saved = old.saved;
            slot.point = old.point;
            old.handle.close(&self.lease);
            self.forget_awaited(id);
        }
        self.slots.insert(id, slot);
        Ok(())
    }

    fn drop_slot(&mut self, id: AssistantId) {
        if let Some(slot) = self.slots.remove(&id) {
            slot.handle.close(&self.lease);
            self.forget_awaited(id);
        }
        self.desks.close(id);
    }

    /// An idle assistant whose session no longer fits is reopened now; a
    /// busy one keeps its session until its task ends (`start` checks).
    fn reopen_if_idle(&mut self, id: AssistantId) {
        let idle = self.coordinator.assistant(id).is_some_and(|a| !busy(a.state()));
        let spec = self.spec_for(id);
        if idle
            && self.slots.get(&id).is_some_and(|s| s.spec != spec)
            && let Err(e) = self.open(id, spec)
            && let Some(slot) = self.slots.get_mut(&id)
        {
            slot.detail = e;
        }
    }

    /// Run `request` on `id`, which the coordinator has set running: in a
    /// session that fits its mode, once the input it needs is free.
    fn start(&mut self, id: AssistantId, request: String, now: f64) {
        let spec = self.spec_for(id);
        if self.needs_app(spec.mode) {
            // A request queued before Private was turned on, and no app yet.
            self.fail(id, &request, NO_APP_CHOSEN.into(), now);
            return;
        }
        if self.slots.get(&id).is_none_or(|s| s.spec != spec)
            && let Err(e) = self.open(id, spec.clone())
        {
            self.fail(id, &request, e, now);
            return;
        }
        let said = self.said(id, &request);
        let part = self.part_of(&request);
        let Some(slot) = self.slots.get_mut(&id) else { return };
        slot.title = request.clone();
        slot.detail.clear();
        slot.answer.clear();
        slot.saved.clear();
        slot.last.clear();
        slot.started = now;
        (slot.declined, slot.missed) = (None, None);
        slot.instant = false;
        slot.verdict = None;
        slot.learned = None;
        // The drop flies on from where it was; what it said and drew goes.
        slot.say.clear();
        slot.end_task();
        let binding = spec.target.as_ref().map(|t| t.binding);
        match lock(&self.lease).request(id, spec.mode, binding) {
            LeaseDecision::Wait(copy) => {
                self.coordinator.set_state(id, AssistantState::WaitingForInput);
                slot.detail = copy.to_string();
                slot.waiting = Some(request);
                slot.waiting_said = said;
                slot.waiting_part = part;
            }
            LeaseDecision::Granted | LeaseDecision::NotNeeded => {
                slot.waiting = None;
                slot.send(&request, said, part);
            }
        }
    }

    /// No session could be opened: the task and everything queued behind it
    /// fail, with the reason on the card (or as a refusal for a new one).
    fn fail(&mut self, id: AssistantId, request: &str, reason: String, now: f64) {
        let source = match self.slots.get(&id) {
            Some(slot) => slot.source(id),
            None => Source {
                aid: id.0,
                session: next_session(),
            },
        };
        self.activity
            .finish(source, None, request, activity::End::Failed, &reason);
        while let Some(queued) = self.coordinator.failed(id, now) {
            self.activity
                .finish(source, None, &queued, activity::End::Failed, &reason);
        }
        self.tell(&format!("Failed: {}. {reason}", request.trim_end_matches('.')));
        match self.slots.get_mut(&id) {
            Some(slot) => slot.detail = reason,
            None => {
                self.coordinator.close(id);
                self.refusal = Some(reason);
            }
        }
    }

    /// After anything that may have freed input or ended a task: waiting
    /// requests try again, and streams no running task uses let go of their
    /// last frame.
    fn settle(&mut self) {
        let waiting: Vec<AssistantId> = self
            .slots
            .iter()
            .filter(|(_, s)| s.waiting.is_some())
            .map(|(id, _)| *id)
            .collect();
        for id in waiting {
            let still = self
                .coordinator
                .assistant(id)
                .is_some_and(|a| a.state() == AssistantState::WaitingForInput);
            let Some(slot) = self.slots.get_mut(&id) else { continue };
            if !still {
                slot.waiting = None;
                continue;
            }
            let binding = slot.spec.target.as_ref().map(|t| t.binding);
            if matches!(
                lock(&self.lease).request(id, slot.spec.mode, binding),
                LeaseDecision::Wait(_)
            ) {
                continue;
            }
            if let Some(request) = slot.waiting.take() {
                self.coordinator.set_state(id, AssistantState::Running);
                slot.detail.clear();
                let said = std::mem::replace(&mut slot.waiting_said, Said::Typed);
                let part = slot.waiting_part.take();
                slot.send(&request, said, part);
            }
        }
        if !self.own_desktop {
            for (id, slot) in &self.slots {
                let working = self.coordinator.assistant(*id).is_some_and(|a| busy(a.state()));
                if !(working && slot.spec.own_desktop) {
                    self.desks.close(*id);
                }
            }
        }
        for slot in self.slots.values() {
            let in_use = self.slots.iter().any(|(id, other)| {
                Arc::ptr_eq(&other.capture, &slot.capture)
                    && self.coordinator.assistant(*id).is_some_and(|a| busy(a.state()))
            });
            if !in_use {
                slot.capture.forget();
            }
        }
    }
}

/// What an assistant reported, for the benchmark (nothing unless it runs).
fn bench_event(id: AssistantId, source: Source, event: &AssistantEvent) {
    if !crate::bench::on() {
        return;
    }
    let (aid, session) = (id.0, source.session);
    match event {
        AssistantEvent::Connected => crate::bench::emit("connected", serde_json::json!({ "aid": aid })),
        AssistantEvent::Disconnected => crate::bench::emit("disconnected", serde_json::json!({ "aid": aid })),
        AssistantEvent::Task(task) => crate::bench::emit(
            "task",
            serde_json::json!({ "aid": aid, "session": session, "task": &**task }),
        ),
        AssistantEvent::Transcript { text, id, usage } => crate::bench::emit(
            "transcript",
            serde_json::json!({ "aid": aid, "session": session, "text": text, "id": id, "usage": usage }),
        ),
        AssistantEvent::Finished { failed, .. } => {
            crate::bench::emit("finished", serde_json::json!({ "aid": aid, "failed": failed }))
        }
        _ => {}
    }
}

fn busy(state: AssistantState) -> bool {
    matches!(
        state,
        AssistantState::Queued
            | AssistantState::Running
            | AssistantState::WaitingForApproval
            | AssistantState::WaitingForInput
    )
}

/// How a drop moves (Airglide's motion states, on Falling Fast's drop).
fn motion(state: AssistantState, retrying: bool) -> &'static str {
    if retrying {
        return "retrying";
    }
    match state {
        AssistantState::Queued | AssistantState::Running => "working",
        AssistantState::WaitingForApproval => "review",
        AssistantState::WaitingForInput => "waiting",
        AssistantState::Failed => "error",
        AssistantState::Completed => "done",
        AssistantState::Idle | AssistantState::Cancelled => "idle",
    }
}

/// An ink line on the screen its anchor is on, sized for that screen.
fn ink_view(aid: u8, mark: &Mark, screens: &[DisplayInfo]) -> Option<InkView> {
    let on = |x: f64, y: f64| overlay::to_screen(Spot { x, y, display: None }, screens);
    let scale = |screen: usize| screens.get(screen).map_or(1.0, overlay::scale_of);
    let mut view = InkView {
        aid,
        kind: "",
        screen: 0,
        x: 0.0,
        y: 0.0,
        w: 0.0,
        h: 0.0,
        x2: 0.0,
        y2: 0.0,
        r: 0.0,
    };
    let (screen, at) = match *mark {
        Mark::Circle { x, y, r } => {
            let (screen, at) = on(x, y)?;
            view.kind = "circle";
            view.r = r / scale(screen.0);
            (screen, at)
        }
        Mark::Arrow { x1, y1, x2, y2 } => {
            let (screen, at) = on(x1, y1)?;
            let k = scale(screen.0);
            view.kind = "arrow";
            view.x2 = at.x() + (x2 - x1) / k;
            view.y2 = at.y() + (y2 - y1) / k;
            (screen, at)
        }
        Mark::Highlight { x, y, w, h } => {
            let (screen, at) = on(x, y)?;
            let k = scale(screen.0);
            view.kind = "highlight";
            view.w = w / k;
            view.h = h / k;
            (screen, at)
        }
        Mark::Clear => return None,
    };
    view.screen = screen.0;
    view.x = at.x();
    view.y = at.y();
    Some(view)
}

/// A card's status and tone.
fn status(state: AssistantState, connected: Option<bool>) -> (&'static str, &'static str) {
    if connected == Some(false) {
        return (BRAIN_DISCONNECTED, "disconnected");
    }
    match state {
        AssistantState::Idle => ("Ready", "idle"),
        AssistantState::Queued | AssistantState::Running => ("Working", "running"),
        AssistantState::WaitingForApproval => ("Waiting for you", "approval"),
        AssistantState::WaitingForInput => ("Waiting", "waiting"),
        AssistantState::Completed => ("Done", "done"),
        AssistantState::Cancelled => ("Stopped", "stopped"),
        AssistantState::Failed => ("Failed", "failed"),
    }
}

/// A number for each brain session an assistant opens (see `Slot::session`).
fn next_session() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

fn lock_dexter(dexter: &Mutex<Dexter>) -> MutexGuard<'_, Dexter> {
    dexter.lock().unwrap_or_else(PoisonError::into_inner)
}

fn lock(lease: &Mutex<Lease>) -> MutexGuard<'_, Lease> {
    lease.lock().unwrap_or_else(PoisonError::into_inner)
}

fn mode_from(name: &str) -> Option<Mode> {
    [Mode::DryRun, Mode::Guide, Mode::Background, Mode::Browser, Mode::Drive]
        .into_iter()
        .find(|m| m.as_str() == name)
}

/// The target picker's list: `[{pid, start, name}]`, `start` as a string.
fn apps_json(apps: &[App]) -> String {
    let list: Vec<serde_json::Value> = apps
        .iter()
        .map(|a| {
            serde_json::json!({
                "pid": a.binding.pid,
                "start": a.binding.start_time.to_string(),
                "name": a.name,
            })
        })
        .collect();
    serde_json::Value::from(list).to_string()
}

fn allowed_here(settings: &Settings, drive_platform: bool) -> bool {
    settings.drive_consent && drive_platform
}

/// The assistants did not start and nothing is starting them now.
fn may_retry(has_assistants: bool, started: bool, starting: bool) -> bool {
    !has_assistants && started && !starting
}

/// A request while offline keeps the reason already shown.
fn offline_after_request(reason: &str) -> String {
    if reason.is_empty() { BRAIN_DISCONNECTED } else { reason }.to_string()
}

fn look_name(look: Look) -> &'static str {
    match look {
        Look::FollowSystem => "FollowSystem",
        Look::LiquidGlass => "LiquidGlass",
        Look::SmokedGlass => "SmokedGlass",
    }
}

// ------------------------------------------------------------------ starting

/// Settings changed: what the app does with them. Returns at once.
pub type SettingsChanged = Box<dyn Fn(Settings) + Send>;

/// Apps with a window, for the target picker.
pub type Apps = Box<dyn Fn() -> Result<Vec<App>, String> + Send>;

/// The assistants, started, and what the app does with them later.
pub struct Started {
    pub assistants: Assistants,
    /// Applies Settings at once (Drive's consent for new sessions).
    pub settings_changed: SettingsChanged,
    /// Makes the brain the app started match Settings (restarts it when its
    /// model, a key or the pointer changed). Called only when no assistant
    /// has a task.
    pub brain_changed: SettingsChanged,
    pub apps: Apps,
    /// Qt's screens for a session's start, before its capture opens; the
    /// model keeps them up to date.
    pub displays: KnownDisplays,
    /// The assistants' own desktops, to look at and to close.
    pub desks: Desks,
    /// The brain's news, and where quitting is said.
    pub link: Arc<Link>,
}

/// Why the assistants did not start, in plain words, and whether Settings
/// is where to fix it (a missing key).
#[derive(Debug, Clone, PartialEq)]
pub struct Offline {
    pub message: String,
    pub opens_settings: bool,
    /// The provider's key is missing: Settings says so for whichever
    /// provider is chosen, until it has its key.
    pub missing_key: bool,
}

/// Starts the brain and the first assistant, off the GUI thread (starting a
/// brain blocks). `Notify` wakes the GUI thread after each assistant event;
/// the displays are Qt's screens, which every session starts with until its
/// capture opens (the first session included).
pub type Launch = Box<dyn FnOnce(Notify, Vec<DisplayInfo>) -> Result<Started, Offline> + Send>;

static LAUNCH: Mutex<Option<Launch>> = Mutex::new(None);

/// Makes the launch again after the first could not start (a missing key
/// that Settings has since been given).
type Relaunch = Box<dyn Fn() -> Launch + Send>;

static RELAUNCH: Mutex<Option<Relaunch>> = Mutex::new(None);

/// How the app starts its assistants, handed over by `main` before the UI
/// loads. Without it (the self-test, renders, and until the platform
/// backends are wired in) the popover stays offline.
pub fn install(launch: Launch) {
    *LAUNCH.lock().unwrap_or_else(PoisonError::into_inner) = Some(launch);
}

/// As `install`, and starting again when Settings change after the
/// assistants could not start (the first start used up `install`'s).
pub fn install_retry(again: impl Fn() -> Launch + Send + 'static) {
    *RELAUNCH.lock().unwrap_or_else(PoisonError::into_inner) = Some(Box::new(again));
}

// ------------------------------------------------------------------ the QObject

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        /// What the popover shows. Cards are JSON (see `Card`); `mode` is
        /// "dry-run", "guide", "background", "browser" or "drive"; `look` is the
        /// Settings value; `next_close_ms` is -1 while nothing counts down
        /// (an extra assistant's automatic close, a finished task's ink).
        /// `overlay` is JSON (see `OverlayView`); `confirm_seconds` is the
        /// Settings countdown for the pill, clamped.
        #[qobject]
        #[qml_element]
        #[qproperty(QString, cards, READ, NOTIFY)]
        #[qproperty(QString, headline, READ, NOTIFY)]
        #[qproperty(QString, headline_tone, READ, NOTIFY)]
        #[qproperty(QString, refusal, READ, NOTIFY)]
        #[qproperty(QString, mode, READ, NOTIFY)]
        #[qproperty(bool, private_mode, READ, NOTIFY)]
        /// Background opens apps on a desktop of its own.
        #[qproperty(bool, own_desktop, READ, NOTIFY)]
        /// Whether that can be had here (desks.rs `offer`).
        #[qproperty(QString, own_desktop_offer, READ, NOTIFY)]
        /// The selected assistant's desktop as an image URL, as of the last
        /// `look_at_desk`; empty while there is none.
        #[qproperty(QString, desk_view, READ, NOTIFY)]
        #[qproperty(QString, target_name, READ, NOTIFY)]
        #[qproperty(bool, drive_consent, READ, NOTIFY)]
        #[qproperty(bool, drive_platform, READ, NOTIFY)]
        #[qproperty(QString, look, READ, NOTIFY)]
        #[qproperty(i32, next_close_ms, READ, NOTIFY)]
        #[qproperty(QString, overlay, READ, NOTIFY)]
        #[qproperty(f64, confirm_seconds, READ, NOTIFY)]
        /// What the Settings window shows, as JSON (settings_edit.rs): empty
        /// while the window is closed. It never holds a key or the token.
        #[qproperty(QString, settings_view, READ, NOTIFY)]
        /// The microphone is open (push to talk is held and recording).
        #[qproperty(bool, listening, READ, NOTIFY)]
        /// The Activity view's rows as JSON (activity.rs `Row`), newest first.
        #[qproperty(QString, activity, READ, NOTIFY)]
        #[qproperty(QString, scheduled, READ, NOTIFY)]
        // A part of the screen is marked for the next request.
        #[qproperty(bool, part_marked, READ, NOTIFY)]
        // This mode works from the screen, so a part can be marked.
        #[qproperty(bool, sees_screen, READ, NOTIFY)]
        /// Settings: shaking the mouse opens the popover (never on Wayland).
        #[qproperty(bool, shake_to_open, READ, NOTIFY)]
        /// The Get started page was seen (or this is the benchmark).
        #[qproperty(bool, welcomed, READ, NOTIFY)]
        type AssistantsModel = super::AssistantsModelRust;

        /// Start the brain and the first assistant (once).
        #[qinvokable]
        fn start(self: Pin<&mut AssistantsModel>);

        #[qinvokable]
        fn submit(self: Pin<&mut AssistantsModel>, text: &QString);

        #[qinvokable]
        fn set_mode(self: Pin<&mut AssistantsModel>, mode: &QString);

        #[qinvokable]
        fn set_private(self: Pin<&mut AssistantsModel>, on: bool);

        #[qinvokable]
        fn set_own_desktop(self: Pin<&mut AssistantsModel>, on: bool);

        /// Asked many times a second while `shake_to_open`: true once when
        /// the mouse was shaken.
        #[qinvokable]
        fn shaken(self: Pin<&mut AssistantsModel>) -> bool;

        /// Take a new picture for `desk_view`, off the GUI thread. QML asks
        /// each second while someone looks at it.
        #[qinvokable]
        fn look_at_desk(self: Pin<&mut AssistantsModel>);

        #[qinvokable]
        fn stop(self: Pin<&mut AssistantsModel>, id: i32);

        #[qinvokable]
        fn close(self: Pin<&mut AssistantsModel>, id: i32);

        #[qinvokable]
        fn hover(self: Pin<&mut AssistantsModel>, id: i32, on: bool);

        /// The popover opened or closed: what ends while it is closed is
        /// told with a notification.
        #[qinvokable]
        fn popover_shown(self: Pin<&mut AssistantsModel>, on: bool);

        /// The countdown timer fired.
        #[qinvokable]
        fn tick(self: Pin<&mut AssistantsModel>);

        /// A pill's answer; its countdown running out answers No.
        #[qinvokable]
        fn answer(self: Pin<&mut AssistantsModel>, id: i32, confirm_id: &QString, approved: bool);

        /// A pill's countdown ran out with no answer: a question that waits
        /// goes to the popover.
        #[qinvokable]
        fn pill_ran_out(self: Pin<&mut AssistantsModel>, id: i32, confirm_id: &QString);

        /// The keyboard's Approve and Cancel for `id`'s pill (Task 12's
        /// hotkeys call these).
        #[qinvokable]
        fn approve(self: Pin<&mut AssistantsModel>, id: i32);

        #[qinvokable]
        fn cancel(self: Pin<&mut AssistantsModel>, id: i32);

        /// Esc twice, Super+Esc or a spoken stop: everything stops.
        #[qinvokable]
        fn stop_all(self: Pin<&mut AssistantsModel>);

        /// Push to talk is held: open the microphone.
        #[qinvokable]
        fn listen_start(self: Pin<&mut AssistantsModel>);

        /// Push to talk was let go: close it and send what it heard.
        #[qinvokable]
        fn listen_end(self: Pin<&mut AssistantsModel>);

        /// The app is quitting: close the microphone, keep nothing.
        #[qinvokable]
        fn listen_cancel(self: Pin<&mut AssistantsModel>);

        /// The app runs for the benchmark (`--fake --bench`, bench.rs).
        #[qinvokable]
        fn bench_on(self: &AssistantsModel) -> bool;

        /// A moment the benchmark times (`popover-frame`), as a bench event.
        #[qinvokable]
        fn bench_note(self: &AssistantsModel, what: &QString);

        /// The benchmark is done with the app: QML quits it as Quit does.
        #[qsignal]
        fn bench_quit(self: Pin<&mut AssistantsModel>);

        /// `id`'s drawings go now.
        #[qinvokable]
        fn dismiss_ink(self: Pin<&mut AssistantsModel>, id: i32);

        /// A card's Keep (or Good) and No (or Forget).
        #[qinvokable]
        fn keep(self: Pin<&mut AssistantsModel>, id: i32, yes: bool);

        /// A card's Copy and Save, for its last answer.
        #[qinvokable]
        fn keep_answer(self: Pin<&mut AssistantsModel>, id: i32, save: bool);

        /// The Settings window's list of what was learned: `what` is "on",
        /// "auto", "name" or "remove"; `id` is empty for all of it.
        #[qinvokable]
        fn learned_set(self: Pin<&mut AssistantsModel>, id: &QString, what: &QString, value: &QString);

        /// The × on something scheduled.
        #[qinvokable]
        fn cancel_scheduled(self: Pin<&mut AssistantsModel>, id: i32);

        /// Falling Fast was started again: the popover opens.
        #[qsignal]
        fn show_requested(self: Pin<&mut AssistantsModel>);

        /// A reminder, or what became of something scheduled: a notification.
        #[qsignal]
        fn noticed(self: Pin<&mut AssistantsModel>, text: &QString);

        /// A request about a marked part was sent: Falling Fast's windows are
        /// to be off the screen while its picture is taken.
        #[qsignal]
        fn part_asked(self: Pin<&mut AssistantsModel>);

        /// A box was dragged on a screen (its index in Qt's list), in that
        /// screen's logical pixels: the next request is about it.
        #[qinvokable]
        fn mark_part(self: Pin<&mut AssistantsModel>, screen: i32, x: f64, y: f64, w: f64, h: f64);

        /// The × on the marked part.
        #[qinvokable]
        fn forget_part(self: Pin<&mut AssistantsModel>);

        /// The Activity view's Clear: the list is forgotten.
        #[qinvokable]
        fn clear_activity(self: Pin<&mut AssistantsModel>);

        /// Copy on the Activity row with this `id`.
        #[qinvokable]
        fn copy_activity(self: Pin<&mut AssistantsModel>, row: i32);

        /// Read Settings again (when the popover opens, and after Settings
        /// saves): the look, Drive consent and the pill's countdown apply at
        /// once, and the brain the app started restarts if its own settings
        /// changed.
        #[qinvokable]
        fn refresh_settings(self: Pin<&mut AssistantsModel>);

        /// The Settings window opened: keys' state is read (off the GUI
        /// thread) and the view is sent. `settings_closed` empties it again.
        #[qinvokable]
        fn settings_opened(self: Pin<&mut AssistantsModel>);

        #[qinvokable]
        fn settings_closed(self: Pin<&mut AssistantsModel>);

        /// One edit from the Settings window (`field`, `value` as
        /// settings_edit.rs reads them): saved, then applied to the running app.
        #[qinvokable]
        fn settings_set(self: Pin<&mut AssistantsModel>, field: &QString, value: &QString);

        /// A key typed in Settings (`kind`: provider, openai, dexter:N) goes
        /// to the keyring and nowhere else.
        #[qinvokable]
        fn save_key(self: Pin<&mut AssistantsModel>, kind: &QString, key: &QString);

        #[qinvokable]
        fn remove_key(self: Pin<&mut AssistantsModel>, kind: &QString);

        /// A Copy button: puts the text on the clipboard (the MCP token only
        /// ever leaves this way).
        #[qinvokable]
        fn copy_text(self: Pin<&mut AssistantsModel>, kind: &QString);

        /// "Add skill to Claude Code" (skill.rs).
        #[qinvokable]
        fn add_skill(self: Pin<&mut AssistantsModel>);

        /// "Set up" for the browser extension (browser_setup.rs).
        #[qinvokable]
        fn browser_setup(self: Pin<&mut AssistantsModel>);

        /// "Add to Edge": opens the extension's store page in that browser.
        #[qinvokable]
        fn add_to_browser(self: Pin<&mut AssistantsModel>, browser: &QString);

        /// The steps are open: is a browser connected by now?
        #[qinvokable]
        fn look_for_browser(self: Pin<&mut AssistantsModel>);

        /// "Check now" in Settings: is each part ready (setup_check.rs)?
        /// It asks the model for one word.
        #[qinvokable]
        fn check_setup(self: Pin<&mut AssistantsModel>);

        /// "Test now": times every Dexter server again.
        #[qinvokable]
        fn test_pointer(self: Pin<&mut AssistantsModel>);

        /// "New token" for the HTTP server for other apps.
        #[qinvokable]
        fn new_mcp_token(self: Pin<&mut AssistantsModel>);

        /// The app is quitting: the HTTP server for other apps and Dexter-1 stop.
        #[qinvokable]
        fn shutdown(self: Pin<&mut AssistantsModel>);

        /// Local engines (`kind`: "dexter" or "small"): download and install
        /// (the size was shown first), cancel a download (nothing is kept),
        /// remove Dexter-1 or stop using the small pointer model. "wake" is
        /// the wake phrase's download; its switch installs it.
        #[qinvokable]
        fn engine_install(self: Pin<&mut AssistantsModel>, kind: &QString);

        #[qinvokable]
        fn engine_cancel(self: Pin<&mut AssistantsModel>, kind: &QString);

        #[qinvokable]
        fn engine_remove(self: Pin<&mut AssistantsModel>, kind: &QString);

        /// A tap on the locked Drive segment: why it is locked.
        #[qinvokable]
        fn drive_locked(self: Pin<&mut AssistantsModel>);

        /// The consent sheet's Allow: the consent is saved in Settings (it
        /// can be taken back there), and the selected assistant switches to
        /// Drive.
        #[qinvokable]
        fn give_drive_consent(self: Pin<&mut AssistantsModel>);

        /// List the apps with a window for the target picker, off the GUI
        /// thread (asking the accessibility bus may take a while);
        /// `apps_listed` brings them.
        #[qinvokable]
        fn list_apps(self: Pin<&mut AssistantsModel>);

        /// The apps: JSON `[{pid, start, name}]` (`start` is a string:
        /// Windows' are too big for a JS number).
        #[qsignal]
        fn apps_listed(self: Pin<&mut AssistantsModel>, json: QString);

        /// The app Background and Private act on, from `apps`.
        #[qinvokable]
        fn set_target(self: Pin<&mut AssistantsModel>, pid: i32, start: &QString, name: &QString);

        /// The assistants could not start and Settings is where to fix it
        /// (a missing key): the Settings window opens with the message.
        #[qsignal]
        fn settings_needed(self: Pin<&mut AssistantsModel>);

        /// Qt's screens: JSON `[{x, y, w, h, ratio, primary}]`
        /// (Screen.virtualX, virtualY, width, height, devicePixelRatio, and
        /// whether it is the primary screen) and Qt's platform name.
        #[qinvokable]
        fn set_screens(self: Pin<&mut AssistantsModel>, screens: &QString, platform: &QString);
    }

    impl cxx_qt::Threading for AssistantsModel {}
    impl cxx_qt::Initialize for AssistantsModel {}
}

pub struct AssistantsModelRust {
    cards: QString,
    headline: QString,
    headline_tone: QString,
    refusal: QString,
    mode: QString,
    private_mode: bool,
    own_desktop: bool,
    own_desktop_offer: QString,
    desk_view: QString,
    desks: Desks,
    /// A picture of it is being taken.
    looking: bool,
    target_name: QString,
    drive_consent: bool,
    drive_platform: bool,
    look: QString,
    next_close_ms: i32,
    overlay: QString,
    confirm_seconds: f64,
    settings_view: QString,
    listening: bool,
    activity: QString,
    scheduled: QString,
    part_marked: bool,
    sees_screen: bool,
    shake_to_open: bool,
    welcomed: bool,
    shake: Shake,
    ui: Option<Assistants>,
    /// From the start: applies changed Settings, lists apps.
    settings_changed: Option<SettingsChanged>,
    brain_changed: Option<SettingsChanged>,
    link: Option<Arc<Link>>,
    /// The brain's reason as Settings shows it.
    brain_said: String,
    /// Settings were opened for a start that failed.
    settings_asked: bool,
    /// What the Settings window shows and does.
    controller: SettingsController,
    /// Brain changes wait here until no assistant has a task.
    gate: RestartGate,
    /// The Local engines section's state.
    engines: Engines,
    /// Where Dexter-1 is installed (None: no data folder).
    engines_layout: Option<Layout>,
    /// The installed Dexter-1 server; threads start it, quit stops it.
    dexter: Option<Arc<Mutex<Dexter>>>,
    /// The wake phrase, while it listens.
    wake: Option<Wake>,
    wake_layout: Option<Layout>,
    /// Its download, while that runs, and where that is.
    wake_job: Option<(engines::Cancel, String)>,
    /// Why it does not listen, for Settings.
    wake_message: String,
    wake_count: u64,
    window_open: bool,
    /// The assistants are being started (off the GUI thread).
    starting: bool,
    apps: Option<Arc<Mutex<Apps>>>,
    /// Qt's screens for sessions whose capture has not opened yet.
    displays: Option<KnownDisplays>,
    /// The Settings last read.
    settings: Settings,
    /// Kept for the assistants when they start.
    screens: Vec<DisplayInfo>,
    primary: usize,
    /// Shown as the refusal while there are no assistants.
    offline: String,
    started: bool,
    clock: Instant,
}

/// After the wake phrase stopped by itself: how long until it tries again.
const WAKE_RETRY: Duration = Duration::from_secs(30);

/// The wake phrase's microphone and what follows it.
struct Wake {
    ears: Arc<Mutex<Ears>>,
    _mic: WakeMic,
}

impl Wake {
    /// `count` tells its reports from those of one before.
    fn start(layout: &Layout, count: u64, qt: &CxxQtThread<qobject::AssistantsModel>) -> Result<Wake, String> {
        let reports = qt.clone();
        let listener = Listener::start(layout, move |heard| {
            let _ = reports.queue(move |model| model.wake_heard(count, heard));
        })?;
        let ears = Arc::new(Mutex::new(Ears::default()));
        let (follow, qt) = (Arc::clone(&ears), qt.clone());
        // The listener goes with the microphone's closure.
        let mic = WakeMic::open(wake::RATE, move |pcm| {
            let Some(pcm) = pcm else {
                let gone = Heard::Ended("The microphone is gone.".into());
                let _ = qt.queue(move |model| model.wake_heard(count, gone));
                return;
            };
            let ended = follow.lock().unwrap_or_else(PoisonError::into_inner).hear(&pcm);
            listener.hear(pcm);
            if let Some(end) = ended {
                let _ = qt.queue(move |model| model.wake_ended(count, end));
            }
        })
        .map_err(|e| format!("{} {e}", voice::MIC_UNAVAILABLE))?;
        Ok(Wake { ears, _mic: mic })
    }

    fn ears(&self) -> std::sync::MutexGuard<'_, Ears> {
        self.ears.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Default for AssistantsModelRust {
    fn default() -> Self {
        let settings = settings::settings_path()
            .and_then(|p| Settings::load(&p).ok())
            .unwrap_or_default();
        let engines_layout = settings::engines_dir().map(|d| Layout::new(d.join("dexter")));
        AssistantsModelRust {
            cards: QString::default(),
            headline: QString::from(BRAIN_DISCONNECTED),
            headline_tone: QString::from("disconnected"),
            refusal: QString::default(),
            mode: QString::from(Mode::DryRun.as_str()),
            private_mode: false,
            own_desktop: false,
            own_desktop_offer: QString::from(desks::offer().as_str()),
            desk_view: QString::default(),
            desks: Desks::default(),
            looking: false,
            target_name: QString::default(),
            drive_consent: settings.drive_consent,
            drive_platform: platform_flags::drive_enabled_here(),
            look: QString::from(look_name(settings.look)),
            next_close_ms: -1,
            overlay: QString::default(),
            confirm_seconds: settings.confirm_countdown(),
            settings_view: QString::default(),
            listening: false,
            activity: QString::from("[]"),
            scheduled: QString::from("[]"),
            part_marked: false,
            sees_screen: false,
            shake_to_open: false,
            welcomed: settings.welcomed || crate::bench::on(),
            shake: Shake::default(),
            ui: None,
            settings_changed: None,
            brain_changed: None,
            link: None,
            brain_said: String::new(),
            settings_asked: false,
            controller: SettingsController::new(Secrets::os()),
            gate: RestartGate::default(),
            engines: Engines::new(
                engines::Torch::Cpu,
                None,
                None,
                engines_layout.as_ref().and_then(engines::installed),
            ),
            dexter: engines_layout
                .clone()
                .map(|layout| Arc::new(Mutex::new(Dexter::new(layout)))),
            engines_layout,
            wake: None,
            wake_layout: settings::engines_dir().map(|d| wake::layout(&d)),
            wake_job: None,
            wake_message: String::new(),
            wake_count: 0,
            window_open: false,
            starting: false,
            apps: None,
            displays: None,
            settings,
            screens: Vec::new(),
            primary: 0,
            offline: String::new(),
            started: false,
            clock: Instant::now(),
        }
    }
}

/// Before the assistants start: one card for the first assistant.
fn offline_cards() -> Vec<Card> {
    vec![Card {
        aid: 0,
        number: 1,
        title: NO_TASK.into(),
        status: BRAIN_DISCONNECTED.into(),
        tone: "disconnected",
        detail: String::new(),
        queued: 0,
        busy: false,
        closable: false,
        instant: false,
        replay: "",
        offer: String::new(),
        kept: false,
        plan: String::new(),
        answer: String::new(),
        saved: String::new(),
    }]
}

/// The question a card asks about a finished task's steps.
fn offer_words(l: &TaskLearned) -> String {
    let words = match l.ends.as_deref() {
        Some("answer") => "Next time I need the model only for the answer".to_string(),
        Some("rest") => format!("Next time I can do the first {} steps without the model", l.steps),
        _ => "Next time I can do this without the model".to_string(),
    };
    if l.state == "kept" {
        format!("Learned. {words}")
    } else {
        words
    }
}

impl cxx_qt::Initialize for qobject::AssistantsModel {
    fn initialize(self: Pin<&mut Self>) {
        crate::bench::register_model(self.qt_thread());
        let qt = self.qt_thread();
        crate::single::on_show(move || {
            let _ = qt.queue(|model| model.show_requested());
        });
        self.publish();
    }
}

impl qobject::AssistantsModel {
    fn now(&self) -> f64 {
        self.clock.elapsed().as_secs_f64()
    }

    fn start(mut self: Pin<&mut Self>) {
        if self.started {
            return;
        }
        self.as_mut().rust_mut().started = true;
        let first = LAUNCH.lock().unwrap_or_else(PoisonError::into_inner).take();
        let Some(launch) = first.or_else(|| {
            RELAUNCH
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                .map(|again| again())
        }) else {
            return;
        };
        self.as_mut().rust_mut().starting = true;
        let qt = self.qt_thread();
        let waker = qt.clone();
        let notify: Notify = Arc::new(move || {
            // The GUI thread is gone when this fails: nothing left to wake.
            let _ = waker.queue(|model| model.drain());
        });
        // Qt's screens are known by now (Main sets them before `start`).
        let screens = self.screens.clone();
        thread::spawn(move || {
            let started = launch(notify, screens);
            let _ = qt.queue(move |mut model| {
                match started {
                    Ok(Started {
                        mut assistants,
                        settings_changed,
                        brain_changed,
                        apps,
                        displays,
                        desks,
                        link,
                    }) => {
                        assistants.set_screens(model.screens.clone(), model.primary);
                        let speak = model.settings.speak_replies;
                        assistants.set_voice(if crate::bench::on() {
                            crate::bench::voice(speak)
                        } else {
                            Voice::qt(speak)
                        });
                        assistants.set_drive_needs_full_screen(platform::drive_needs_full_screen());
                        assistants.set_tell_me(model.settings.tell_me);
                        let again = model.qt_thread();
                        voice::on_mic_full(move || {
                            let _ = again.queue(|model| model.mic_full());
                        });
                        *displays.lock().unwrap_or_else(PoisonError::into_inner) = model.screens.clone();
                        let mut rust = model.as_mut().rust_mut();
                        rust.displays = Some(displays);
                        rust.desks = desks;
                        rust.ui = Some(assistants);
                        rust.settings_changed = Some(settings_changed);
                        rust.brain_changed = Some(brain_changed);
                        rust.link = Some(link);
                        rust.settings_asked = false;
                        rust.starting = false;
                        rust.controller.started();
                        rust.apps = Some(Arc::new(Mutex::new(apps)));
                        // The assistants may have reported (Connected, or a
                        // brain that is down) before this ran; their wake-up
                        // found no `ui` then. Apply what waits now.
                        model.as_mut().drain();
                        // Other AIs on from last time; the servers timed.
                        if model.settings.mcp_http {
                            model.as_mut().mcp_start(false);
                        }
                        if model.settings.pointer == PointerMode::Auto {
                            model.as_mut().time_servers();
                        }
                        model.wake_sync();
                    }
                    Err(offline) => {
                        eprintln!("fallingfast-tray: not started: {}", offline.message);
                        model.as_mut().rust_mut().starting = false;
                        // A missing key is said for whichever provider is chosen
                        // (and goes once its key is saved); anything else as it is.
                        if offline.missing_key {
                            model.as_mut().rust_mut().controller.expect_a_key();
                        } else {
                            model.as_mut().rust_mut().controller.say(&offline.message);
                        }
                        model.as_mut().rust_mut().offline = offline.message;
                        model.as_mut().publish();
                        // Once: a retry must not jump to Settings again.
                        if offline.opens_settings
                            && !std::mem::replace(&mut model.as_mut().rust_mut().settings_asked, true)
                        {
                            model.settings_needed();
                        }
                    }
                }
            });
        });
    }

    pub(crate) fn submit(mut self: Pin<&mut Self>, text: &QString) {
        let now = self.now();
        match self.as_mut().rust_mut().ui.as_mut() {
            Some(ui) => ui.submit(&text.to_string(), now),
            None => {
                let mut rust = self.as_mut().rust_mut();
                rust.offline = offline_after_request(&rust.offline);
            }
        }
        self.publish();
    }

    fn mark_part(mut self: Pin<&mut Self>, screen: i32, x: f64, y: f64, w: f64, h: f64) {
        if let (Some(ui), Ok(screen)) = (self.as_mut().rust_mut().ui.as_mut(), usize::try_from(screen)) {
            ui.mark_part(screen, [x, y, w, h]);
        }
        self.publish();
    }

    fn forget_part(mut self: Pin<&mut Self>) {
        if let Some(ui) = self.as_mut().rust_mut().ui.as_mut() {
            ui.forget_part();
        }
        self.publish();
    }

    fn listen_start(mut self: Pin<&mut Self>) {
        if let Some(ui) = self.as_mut().rust_mut().ui.as_mut() {
            ui.listen();
        }
        self.publish();
    }

    fn listen_end(mut self: Pin<&mut Self>) {
        if let Some(ui) = self.as_mut().rust_mut().ui.as_mut() {
            ui.listen_end();
        }
        self.publish();
    }

    fn bench_on(&self) -> bool {
        crate::bench::on()
    }

    fn bench_note(&self, what: &QString) {
        crate::bench::emit(&what.to_string(), serde_json::Value::Null);
    }

    fn listen_cancel(mut self: Pin<&mut Self>) {
        if let Some(ui) = self.as_mut().rust_mut().ui.as_mut() {
            ui.stop_listening();
        }
        self.publish();
    }

    /// The recording reached its longest (see `voice::on_mic_full`).
    fn mic_full(mut self: Pin<&mut Self>) {
        if let Some(ui) = self.as_mut().rust_mut().ui.as_mut() {
            ui.mic_full();
        }
        self.publish();
    }

    fn set_mode(mut self: Pin<&mut Self>, mode: &QString) {
        let Some(mode) = mode_from(&mode.to_string()) else {
            return;
        };
        let allowed = self.drive_consent && self.drive_platform;
        let chosen = match self.as_mut().rust_mut().ui.as_mut() {
            Some(ui) => ui.set_mode(mode, allowed),
            None => false,
        };
        if chosen {
            self.as_mut().remember_mode(mode);
        }
        self.publish();
    }

    /// Keep the choice for the next start. The benchmark never writes the
    /// person's file; one that cannot be written only means Dry run then.
    fn remember_mode(mut self: Pin<&mut Self>, mode: Mode) {
        if crate::bench::on() {
            return;
        }
        if let Some(Ok(kept)) = settings::settings_path().map(|path| Settings::remember_mode(&path, mode)) {
            self.as_mut().rust_mut().settings.last_mode = kept;
        }
    }

    pub(crate) fn set_private(mut self: Pin<&mut Self>, on: bool) {
        if let Some(ui) = self.as_mut().rust_mut().ui.as_mut() {
            ui.set_private(on);
        }
        self.publish();
    }

    fn shaken(mut self: Pin<&mut Self>) -> bool {
        let now = self.clock.elapsed().as_secs_f64();
        self.as_mut().rust_mut().shake.at(crate::app::pointer_x(), now)
    }

    fn set_own_desktop(mut self: Pin<&mut Self>, on: bool) {
        // Asked again: what was missing may have been installed since.
        let offer = QString::from(desks::offer().as_str());
        if self.own_desktop_offer != offer {
            self.as_mut().rust_mut().own_desktop_offer = offer;
            self.as_mut().own_desktop_offer_changed();
        }
        let on = on && self.own_desktop_offer.to_string() == "ready";
        if let Some(ui) = self.as_mut().rust_mut().ui.as_mut() {
            ui.set_own_desktop(on);
        }
        self.publish();
    }

    fn look_at_desk(mut self: Pin<&mut Self>) {
        let Some(id) = self.ui.as_ref().map(Assistants::selected).filter(|_| !self.looking) else {
            return;
        };
        self.as_mut().rust_mut().looking = true;
        let (desks, qt) = (self.desks.clone(), self.qt_thread());
        thread::spawn(move || {
            let view = desks.view(id);
            let _ = qt.queue(move |mut model| {
                model.as_mut().rust_mut().looking = false;
                let view = QString::from(view.as_str());
                if model.desk_view != view {
                    model.as_mut().rust_mut().desk_view = view;
                    model.as_mut().desk_view_changed();
                }
            });
        });
    }

    fn stop(mut self: Pin<&mut Self>, id: i32) {
        let now = self.now();
        if let (Some(ui), Ok(id)) = (self.as_mut().rust_mut().ui.as_mut(), u8::try_from(id)) {
            ui.stop(AssistantId(id), now);
        }
        self.publish();
    }

    fn close(mut self: Pin<&mut Self>, id: i32) {
        if let (Some(ui), Ok(id)) = (self.as_mut().rust_mut().ui.as_mut(), u8::try_from(id)) {
            ui.close(AssistantId(id));
        }
        self.publish();
    }

    pub(crate) fn hover(mut self: Pin<&mut Self>, id: i32, on: bool) {
        let now = self.now();
        if let (Some(ui), Ok(id)) = (self.as_mut().rust_mut().ui.as_mut(), u8::try_from(id)) {
            ui.hover(AssistantId(id), on, now);
        }
        self.publish();
    }

    fn popover_shown(mut self: Pin<&mut Self>, on: bool) {
        let now = self.now();
        if let Some(ui) = self.as_mut().rust_mut().ui.as_mut() {
            ui.set_popover_open(on, now);
        }
        self.publish();
    }

    fn tick(mut self: Pin<&mut Self>) {
        let now = self.now();
        if let Some(ui) = self.as_mut().rust_mut().ui.as_mut() {
            ui.tick(now);
        }
        self.publish();
    }

    fn answer(mut self: Pin<&mut Self>, id: i32, confirm_id: &QString, approved: bool) {
        if let (Some(ui), Ok(id)) = (self.as_mut().rust_mut().ui.as_mut(), u8::try_from(id)) {
            ui.answer(AssistantId(id), &confirm_id.to_string(), approved);
        }
        self.publish();
    }

    fn pill_ran_out(mut self: Pin<&mut Self>, id: i32, confirm_id: &QString) {
        if let (Some(ui), Ok(id)) = (self.as_mut().rust_mut().ui.as_mut(), u8::try_from(id)) {
            ui.pill_ran_out(AssistantId(id), &confirm_id.to_string());
        }
        self.publish();
    }

    fn approve(mut self: Pin<&mut Self>, id: i32) {
        if let (Some(ui), Ok(id)) = (self.as_mut().rust_mut().ui.as_mut(), u8::try_from(id)) {
            ui.answer_current(AssistantId(id), true);
        }
        self.publish();
    }

    fn cancel(mut self: Pin<&mut Self>, id: i32) {
        if let (Some(ui), Ok(id)) = (self.as_mut().rust_mut().ui.as_mut(), u8::try_from(id)) {
            ui.answer_current(AssistantId(id), false);
        }
        self.publish();
    }

    pub(crate) fn stop_all(mut self: Pin<&mut Self>) {
        let now = self.now();
        if let Some(ui) = self.as_mut().rust_mut().ui.as_mut() {
            ui.stop_all(now);
        }
        self.publish();
    }

    fn dismiss_ink(mut self: Pin<&mut Self>, id: i32) {
        if let (Some(ui), Ok(id)) = (self.as_mut().rust_mut().ui.as_mut(), u8::try_from(id)) {
            ui.dismiss_ink(AssistantId(id));
        }
        self.publish();
    }

    fn keep(mut self: Pin<&mut Self>, id: i32, yes: bool) {
        if let (Some(ui), Ok(id)) = (self.as_mut().rust_mut().ui.as_mut(), u8::try_from(id)) {
            ui.keep(AssistantId(id), yes);
        }
        self.publish();
    }

    fn keep_answer(mut self: Pin<&mut Self>, id: i32, save: bool) {
        if let (Some(ui), Ok(id)) = (self.as_mut().rust_mut().ui.as_mut(), u8::try_from(id)) {
            ui.keep_answer(AssistantId(id), if save { Keep::Save } else { Keep::Copy });
        }
        self.publish();
    }

    fn learned_set(self: Pin<&mut Self>, id: &QString, what: &QString, value: &QString) {
        let (id, value) = (id.to_string(), value.to_string());
        let mut change = LearnedSet {
            id: (!id.is_empty()).then_some(id),
            ..LearnedSet::default()
        };
        match what.to_string().as_str() {
            "on" => change.on = Some(value == "true"),
            "auto" => change.auto = Some(value == "true"),
            "name" => change.name = Some(value),
            "remove" => change.remove = Some(true),
            _ => return,
        }
        if let Some(ui) = &self.ui {
            ui.learn(change);
        }
    }

    fn cancel_scheduled(self: Pin<&mut Self>, id: i32) {
        if let (Some(ui), Ok(id)) = (&self.ui, u64::try_from(id)) {
            ui.cancel_scheduled(id);
        }
    }

    fn copy_activity(self: Pin<&mut Self>, row: i32) {
        if let Some(ui) = &self.ui {
            ui.copy_activity(row);
        }
    }

    fn clear_activity(mut self: Pin<&mut Self>) {
        if let Some(ui) = self.as_mut().rust_mut().ui.as_mut() {
            ui.clear_activity();
        }
        self.publish();
    }

    fn refresh_settings(mut self: Pin<&mut Self>) {
        let Some(read) = settings::settings_path().map(|p| Settings::load(&p)) else {
            return;
        };
        let mut settings = match read {
            Ok(settings) => settings,
            Err(e) => {
                // Shown where refusals are; the old settings stay.
                self.as_mut().tell(&format!("Settings could not be read: {e}"));
                return;
            }
        };
        // The server Auto picked is never in the file.
        settings.auto_pointer = self.settings.auto_pointer.clone();
        if settings == self.settings {
            // Nothing changed, but a failed start gets another go (the
            // keyring may be unlocked by now).
            self.retry_start();
            return;
        }
        let look = QString::from(look_name(settings.look));
        if self.look != look {
            self.as_mut().rust_mut().look = look;
            self.as_mut().look_changed();
        }
        if self.drive_consent != settings.drive_consent {
            self.as_mut().rust_mut().drive_consent = settings.drive_consent;
            self.as_mut().drive_consent_changed();
        }
        let welcomed = settings.welcomed || crate::bench::on();
        if self.welcomed != welcomed {
            self.as_mut().rust_mut().welcomed = welcomed;
            self.as_mut().welcomed_changed();
        }
        let seconds = settings.confirm_countdown();
        if self.confirm_seconds != seconds {
            self.as_mut().rust_mut().confirm_seconds = seconds;
            self.as_mut().confirm_seconds_changed();
        }
        let now = self.now();
        if let Some(ui) = self.as_mut().rust_mut().ui.as_mut() {
            ui.set_speak_replies(settings.speak_replies);
            ui.set_tell_me(settings.tell_me);
        }
        // Consent taken back: Drive's tasks end and its assistants fall back
        // to Dry run (others keep working). Where Drive is only locked on
        // this desktop nothing is running in it, so the mode alone falls back.
        if !settings.drive_consent
            && let Some(ui) = self.as_mut().rust_mut().ui.as_mut()
        {
            ui.revoke_drive(now);
        } else if !allowed_here(&settings, self.drive_platform)
            && let Some(ui) = self.as_mut().rust_mut().ui.as_mut()
            && ui.mode() == Mode::Drive
        {
            ui.set_mode(Mode::DryRun, false);
        }
        if let Some(changed) = &self.settings_changed {
            changed(settings.clone());
        }
        let brain = settings_edit::brain_differs(&self.settings, &settings);
        self.as_mut().rust_mut().settings = settings;
        if brain {
            self.as_mut().brain_offer();
        }
        self.as_mut().retry_start();
        self.stop_unused_dexter();
        self.as_mut().publish_settings();
        self.publish();
    }

    /// The brain the app started should match Settings: now when no
    /// assistant has a task, else when the last one is done.
    fn brain_offer(mut self: Pin<&mut Self>) {
        let busy = self.ui.as_ref().is_some_and(Assistants::any_busy);
        let settings = self.settings.clone();
        if let Some(now) = self.as_mut().rust_mut().gate.offer(settings, busy)
            && let Some(changed) = &self.brain_changed
        {
            changed(now);
        }
    }

    /// Called as assistants finish: a waiting brain change goes ahead.
    fn brain_if_idle(mut self: Pin<&mut Self>) {
        if !self.gate.waiting() {
            return;
        }
        let busy = self.ui.as_ref().is_some_and(Assistants::any_busy);
        if let Some(now) = self.as_mut().rust_mut().gate.idle(busy)
            && let Some(changed) = &self.brain_changed
        {
            changed(now);
        }
    }

    /// The assistants never started (a missing key or settings that could not
    /// be read) and Settings changed: try again.
    fn retry_start(mut self: Pin<&mut Self>) {
        if may_retry(self.ui.is_some(), self.started, self.starting) {
            self.as_mut().rust_mut().started = false;
            self.start();
        }
    }

    // ---------------------------------------------------------- the Settings window

    fn settings_opened(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().window_open = true;
        if let Some(ui) = &self.ui {
            ui.learn(LearnedSet::default());
        }
        self.as_mut().publish_settings();
        // The keyring may be locked and ask the person: off the GUI thread.
        let secrets = self.controller.secrets().clone();
        let accounts = SettingsController::key_accounts(&self.settings);
        let (half, installing) = (self.engines_layout.clone(), self.engines.installing());
        let qt = self.qt_thread();
        thread::spawn(move || {
            let (flags, error) = settings_edit::read_keys(&secrets, &accounts);
            // What Local engines needs to say its sizes and offer its buttons.
            let torch = engines::pick_torch(&engines::Hardware::detect());
            // An install the app quit in the middle of goes now (it would
            // only start over anyway).
            if let Some(layout) = &half {
                engines::wipe_half_install(layout, &installing);
            }
            let (uv, ollama) = (engines::find_program("uv"), engines::find_ollama());
            let _ = qt.queue(move |mut model| {
                model.as_mut().rust_mut().controller.keys_read(flags, error);
                model.as_mut().rust_mut().engines.found(torch, uv, ollama);
                model.as_mut().publish_settings();
                // What costs nothing to know; the model is asked on "Check now".
                model.run_check(false);
            });
        });
    }

    fn settings_closed(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().window_open = false;
        self.as_mut().publish_settings();
    }

    /// Sends the Settings window its view (nothing while it is closed).
    fn publish_settings(mut self: Pin<&mut Self>) {
        let shake = self.settings.shake_to_open && !crate::app::pointer_x().is_nan();
        if self.shake_to_open != shake {
            self.as_mut().rust_mut().shake_to_open = shake;
            self.as_mut().shake_to_open_changed();
        }
        let json = if self.window_open {
            let mut view = self.controller.view(&self.settings, self.drive_platform);
            view["engines"] = self.engines.view(&self.settings);
            view["hidden_apps_note"] = serde_json::json!(settings_edit::hidden_apps_note(platform::hiding()));
            view["wake"] = self.wake_view();
            view["can_shake"] = serde_json::json!(!crate::app::pointer_x().is_nan());
            view["learned"] = serde_json::json!(self.ui.as_ref().and_then(Assistants::learned));
            view.to_string()
        } else {
            String::new()
        };
        let json = QString::from(json.as_str());
        if self.settings_view != json {
            self.as_mut().rust_mut().settings_view = json;
            self.as_mut().settings_view_changed();
        }
    }

    fn settings_set(self: Pin<&mut Self>, field: &QString, value: &QString) {
        self.edit_settings(&field.to_string(), &value.to_string(), false);
    }

    /// One edit: loaded from the file, edited, saved and applied. An edit that
    /// moves a key in the keyring waits for that, on a thread, and comes
    /// back here with `after_keys`.
    fn edit_settings(mut self: Pin<&mut Self>, field: &str, value: &str, after_keys: bool) {
        let Some(path) = settings::settings_path() else {
            self.as_mut().rust_mut().controller.say("There is no settings folder.");
            return self.publish_settings();
        };
        let mut edited = match Settings::load(&path) {
            Ok(settings) => settings,
            Err(e) => {
                self.as_mut()
                    .rust_mut()
                    .controller
                    .say(&format!("Settings could not be read: {e}"));
                return self.publish_settings();
            }
        };
        let controller = &mut self.as_mut().rust_mut().controller;
        let effects = if after_keys {
            controller.apply_after_keys(&mut edited, field, value)
        } else {
            controller.apply(&mut edited, field, value)
        };
        let Ok(effects) = effects else {
            return self.publish_settings();
        };
        if let Some(op) = effects.key_op {
            let secrets = self.controller.secrets().clone();
            let (field, value) = (field.to_owned(), value.to_owned());
            let qt = self.qt_thread();
            thread::spawn(move || {
                let result = op.run(&secrets);
                let _ = qt.queue(move |mut model| match result {
                    Ok(()) => model.edit_settings(&field, &value, true),
                    Err(why) => {
                        model.as_mut().rust_mut().controller.say(&why);
                        model.publish_settings();
                    }
                });
            });
            return;
        }
        // The entry at login first: when it cannot be changed the switch stays as it was.
        if let Some(on) = effects.login
            && let Err(e) = settings::apply_start_at_login(on)
        {
            edited.start_at_login = !on;
            self.as_mut().rust_mut().controller.say(&e);
        }
        if let Err(e) = edited.save(&path) {
            self.as_mut().rust_mut().controller.say(&e);
            return self.publish_settings();
        }
        match effects.mcp {
            Some(true) => self.as_mut().mcp_start(false),
            Some(false) => self.as_mut().rust_mut().controller.mcp_stop(),
            None => {}
        }
        // Applies what changed to the running app, and publishes the view.
        self.as_mut().refresh_settings();
        if effects.time_servers {
            self.as_mut().time_servers();
        }
        if field == "wake_phrase" {
            self.as_mut().rust_mut().wake_message.clear();
            let missing = self.wake_layout.as_ref().is_none_or(|l| !wake::installed(l));
            match &self.wake_job {
                Some((cancel, _)) if !self.settings.wake_phrase => cancel.cancel(),
                None if self.settings.wake_phrase && missing => self.as_mut().wake_install(),
                _ => self.as_mut().wake_sync(),
            }
        }
        self.publish_settings();
    }

    fn save_key(self: Pin<&mut Self>, kind: &QString, key: &QString) {
        self.key_work(&kind.to_string(), Some(key.to_string()));
    }

    fn remove_key(self: Pin<&mut Self>, kind: &QString) {
        self.key_work(&kind.to_string(), None);
    }

    /// Saves or removes a key in the keyring on a thread, then lets the
    /// brain pick it up (it restarts when no assistant has a task).
    fn key_work(mut self: Pin<&mut Self>, kind: &str, key: Option<String>) {
        let settings = self.settings.clone();
        let job = self
            .as_mut()
            .rust_mut()
            .controller
            .key_job(&settings, kind, key.as_deref());
        let Ok(job) = job else {
            return self.publish_settings();
        };
        let qt = self.qt_thread();
        let server_key = kind.starts_with("dexter:");
        thread::spawn(move || {
            let result = job.run();
            let _ = qt.queue(move |mut model| {
                let saved = result.is_ok();
                model.as_mut().rust_mut().controller.key_done(result);
                if saved {
                    model.as_mut().brain_offer();
                    model.as_mut().retry_start();
                    // A server's key may be what lets it answer: time Auto again.
                    if server_key {
                        model.as_mut().time_servers();
                    }
                }
                model.publish_settings();
            });
        });
    }

    fn copy_text(mut self: Pin<&mut Self>, kind: &QString) {
        match self.controller.copy_text(&self.settings, &kind.to_string()) {
            Ok(text) => {
                let kind = kind.to_string();
                crate::app::copy_to_clipboard(&QString::from(text.as_str()), settings_edit::clipboard_clear_ms(&kind));
                self.as_mut().rust_mut().controller.say("");
            }
            Err(why) => self.as_mut().rust_mut().controller.say(&why),
        }
        self.publish_settings();
    }

    fn add_skill(mut self: Pin<&mut Self>) {
        let why = skill::add(skill::claude_folder().as_deref()).err();
        self.as_mut().rust_mut().controller.say(why.as_deref().unwrap_or(""));
        self.publish_settings();
    }

    fn browser_setup(mut self: Pin<&mut Self>) {
        let Some(command) = self.as_mut().rust_mut().controller.browser_job() else {
            return;
        };
        self.as_mut().publish_settings();
        let qt = self.qt_thread();
        thread::spawn(move || {
            let result = browser_setup::run(&command);
            let _ = qt.queue(move |mut model| {
                model.as_mut().rust_mut().controller.browser_done(result);
                model.publish_settings();
            });
        });
    }

    fn add_to_browser(self: Pin<&mut Self>, browser: &QString) {
        let command = self.controller.brain_command();
        let browser = browser.to_string();
        let qt = self.qt_thread();
        thread::spawn(move || {
            let trouble = browser_setup::add(&command, &browser).err().unwrap_or_default();
            let _ = qt.queue(move |mut model| {
                model.as_mut().rust_mut().controller.store_opened(trouble);
                model.publish_settings();
            });
        });
    }

    fn look_for_browser(mut self: Pin<&mut Self>) {
        let settings = self.settings.clone();
        let Some(job) = self.as_mut().rust_mut().controller.look_job(&settings) else {
            return;
        };
        let qt = self.qt_thread();
        thread::spawn(move || {
            // No keys: it asks no model.
            let outcome = job.run(Ok(Vec::new()));
            let _ = qt.queue(move |mut model| {
                model.as_mut().rust_mut().controller.looked(outcome);
                model.publish_settings();
            });
        });
    }

    fn check_setup(self: Pin<&mut Self>) {
        self.run_check(true);
    }

    fn run_check(mut self: Pin<&mut Self>, ask_model: bool) {
        let settings = self.settings.clone();
        let Some(job) = self.as_mut().rust_mut().controller.setup_job(&settings, ask_model) else {
            return;
        };
        self.as_mut().publish_settings();
        let secrets = self.controller.secrets().clone();
        let qt = self.qt_thread();
        // The keyring may wait for the person, and a local model for its start.
        thread::spawn(move || {
            let outcome = job.run(settings::brain_env(&settings, &secrets));
            let _ = qt.queue(move |mut model| {
                model.as_mut().rust_mut().controller.setup_done(outcome);
                model.publish_settings();
            });
        });
    }

    fn shutdown(mut self: Pin<&mut Self>) {
        if let Some(link) = &self.link {
            link.quitting.store(true, Ordering::SeqCst);
        }
        self.as_mut().rust_mut().controller.mcp_stop();
        // A download stops too; its thread then removes what it fetched.
        self.engines.dexter_cancel();
        self.engines.small_cancel();
        if let Some((cancel, _)) = self.as_mut().rust_mut().wake_job.take() {
            cancel.cancel();
        }
        self.as_mut().rust_mut().wake = None;
        if let Some(dexter) = &self.dexter {
            lock_dexter(dexter).close();
        }
        self.desks.quit();
    }

    /// A Dexter-1 server the app started goes when nothing uses it: the
    /// pointer mode left Auto, or Auto points elsewhere. Not while a check
    /// may be starting it (Auto's timing, or the one after an install).
    fn stop_unused_dexter(&self) {
        if settings::uses_local_dexter(&self.settings) || self.controller.testing() || self.engines.dexter_busy() {
            return;
        }
        if let Some(dexter) = self.dexter.clone() {
            // Its lock is held only for moments, but never on the GUI thread.
            thread::spawn(move || lock_dexter(&dexter).stop());
        }
    }

    fn engine_install(mut self: Pin<&mut Self>, kind: &QString) {
        match kind.to_string().as_str() {
            "dexter" => self.as_mut().install_dexter(),
            "small" => self.as_mut().pull_small(),
            _ => {}
        }
        self.publish_settings();
    }

    fn engine_cancel(self: Pin<&mut Self>, kind: &QString) {
        match kind.to_string().as_str() {
            "dexter" => self.engines.dexter_cancel(),
            "small" => self.engines.small_cancel(),
            "wake" => {
                if let Some((cancel, _)) = &self.wake_job {
                    cancel.cancel();
                    self.edit_settings("wake_phrase", "false", false);
                }
            }
            _ => {}
        }
    }

    fn engine_remove(mut self: Pin<&mut Self>, kind: &QString) {
        match kind.to_string().as_str() {
            "dexter" => {
                let Some(dexter) = self.dexter.clone() else { return };
                if self.engines.dexter_busy() {
                    return;
                }
                // Auto's check may be starting it: wait for that.
                if self.controller.testing() {
                    self.as_mut()
                        .rust_mut()
                        .controller
                        .say("Wait until the servers are tested, then remove Dexter-1.");
                    return self.publish_settings();
                }
                let qt = self.qt_thread();
                thread::spawn(move || {
                    let result = lock_dexter(&dexter).remove();
                    let _ = qt.queue(move |mut model| {
                        model.as_mut().rust_mut().engines.dexter_removed(result);
                        model.as_mut().publish_settings();
                        // Auto may have been using it.
                        model.time_servers();
                    });
                });
            }
            "small" => self.as_mut().edit_settings("local_pointer", "", false),
            "wake" => {
                let Some(layout) = self.wake_layout.clone() else { return };
                if self.settings.wake_phrase || self.wake_job.is_some() {
                    return;
                }
                let qt = self.qt_thread();
                thread::spawn(move || {
                    wake::remove(&layout);
                    let _ = qt.queue(|model| model.publish_settings());
                });
            }
            _ => {}
        }
        self.publish_settings();
    }

    // ------------------------------------------------------------ the wake phrase

    /// Listens for the wake phrase while Settings say so and it is installed.
    fn wake_sync(mut self: Pin<&mut Self>) {
        if !self.settings.wake_phrase || self.ui.is_none() || crate::bench::on() {
            self.as_mut().rust_mut().wake = None;
            return self.publish_settings();
        }
        if self.wake.is_some() || self.wake_job.is_some() {
            return;
        }
        let Some(layout) = self.wake_layout.clone() else { return };
        if !wake::installed(&layout) {
            self.as_mut().rust_mut().wake_message = "Turn it off and on again to download it.".into();
            return self.publish_settings();
        }
        self.as_mut().rust_mut().wake_count += 1;
        let count = self.wake_count;
        match Wake::start(&layout, count, &self.qt_thread()) {
            Ok(wake) => {
                self.as_mut().rust_mut().wake = Some(wake);
                self.as_mut().rust_mut().wake_message.clear();
                self.publish_settings();
            }
            Err(why) => self.wake_failed(why),
        }
    }

    /// It cannot listen now (the microphone was unplugged, the program
    /// ended): Settings say why, and it tries again in a while.
    fn wake_failed(mut self: Pin<&mut Self>, why: String) {
        eprintln!("fallingfast-tray: the wake phrase stopped: {why}");
        self.as_mut().rust_mut().wake = None;
        self.as_mut().rust_mut().wake_message = why;
        let (count, qt) = (self.wake_count, self.qt_thread());
        thread::spawn(move || {
            thread::sleep(WAKE_RETRY);
            let _ = qt.queue(move |model| {
                if model.wake_count == count {
                    model.wake_sync();
                }
            });
        });
        self.publish_settings();
    }

    fn wake_heard(mut self: Pin<&mut Self>, count: u64, heard: Heard) {
        if self.wake.is_none() || self.wake_count != count {
            return; // turned off, or started again since
        }
        match heard {
            Heard::Ready => {}
            Heard::Phrase => {
                let mut rust = self.as_mut().rust_mut();
                let rust = &mut *rust;
                if let (Some(ui), Some(wake)) = (rust.ui.as_mut(), rust.wake.as_ref())
                    && !ui.listening()
                {
                    let mut ears = wake.ears();
                    if !ui.listen_by_name(ears.take()) {
                        ears.let_go();
                    }
                }
                self.publish();
            }
            Heard::Ended(why) if why.is_empty() => self.wake_failed("The listener stopped.".into()),
            Heard::Ended(why) => self.wake_failed(why),
        }
    }

    /// The person stopped talking, or never began.
    fn wake_ended(mut self: Pin<&mut Self>, count: u64, end: End) {
        if self.wake_count != count {
            return;
        }
        if let Some(ui) = self.as_mut().rust_mut().ui.as_mut()
            && ui.listening_by_name()
        {
            match end {
                End::Said => ui.listen_end(),
                End::Nothing => ui.stop_listening(),
            }
        }
        self.publish();
    }

    /// Downloads what the wake phrase needs, on a thread. When that fails its
    /// switch goes off again.
    fn wake_install(mut self: Pin<&mut Self>) {
        let (Some(layout), Some(uv)) = (self.wake_layout.clone(), self.engines.uv().map(Path::to_path_buf)) else {
            self.as_mut().edit_settings("wake_phrase", "false", false);
            self.as_mut().rust_mut().wake_message = engines::NO_UV.into();
            return self.publish_settings();
        };
        let cancel = engines::Cancel::default();
        self.as_mut().rust_mut().wake_message.clear();
        self.as_mut().rust_mut().wake_job = Some((cancel.clone(), "Starting".into()));
        let (qt, stopped) = (self.qt_thread(), cancel.clone());
        thread::spawn(move || {
            let ticks = qt.clone();
            let result = wake::install(
                &layout,
                &uv,
                &|p| {
                    let _ = ticks.queue(move |mut model| {
                        if let Some((_, step)) = &mut model.as_mut().rust_mut().wake_job {
                            *step = p.step;
                        }
                        model.publish_settings();
                    });
                },
                &cancel,
            );
            let _ = qt.queue(move |mut model| {
                if model.as_mut().rust_mut().wake_job.take().is_none() {
                    return; // the app is quitting
                }
                match result {
                    Ok(()) => model.wake_sync(),
                    // Turned off, then on again before the download had stopped.
                    Err(_) if stopped.cancelled() && model.settings.wake_phrase => model.wake_install(),
                    Err(why) => {
                        model.as_mut().edit_settings("wake_phrase", "false", false);
                        model.as_mut().rust_mut().wake_message = why;
                        model.publish_settings();
                    }
                }
            });
        });
        self.publish_settings();
    }

    fn wake_view(&self) -> serde_json::Value {
        let installed = self.wake_layout.as_ref().is_some_and(wake::installed);
        let size = engines::size_text(wake::DOWNLOAD_BYTES);
        let note = match (&self.wake_job, self.settings.wake_phrase) {
            (Some((_, step)), _) => format!("{step}..."),
            _ if !self.wake_message.is_empty() => self.wake_message.clone(),
            (None, true) => "Listening for it on this computer. The microphone stays open while this is on.".into(),
            (None, false) if installed => {
                "The microphone stays open while this is on. Nothing you say leaves this computer before the phrase."
                    .into()
            }
            (None, false) => format!(
                "Downloads about {size} once. The microphone then stays open while this is on. Nothing you say leaves this computer before the phrase."
            ),
        };
        serde_json::json!({
            "on": self.settings.wake_phrase,
            "busy": self.wake_job.is_some(),
            "removable": installed && !self.settings.wake_phrase && self.wake_job.is_none(),
            "note": note,
        })
    }

    /// Installs Dexter-1 on a thread, then starts it and times one step:
    /// too slow says so and offers removal; fast stays for Auto.
    fn install_dexter(mut self: Pin<&mut Self>) {
        let (Some(layout), Some(dexter)) = (self.engines_layout.clone(), self.dexter.clone()) else {
            self.as_mut()
                .rust_mut()
                .controller
                .say("There is no folder to install engines in.");
            return;
        };
        let Ok((plan, cancel)) = self.as_mut().rust_mut().engines.dexter_begin(layout.clone()) else {
            return;
        };
        let secrets = self.controller.secrets().clone();
        let qt = self.qt_thread();
        thread::spawn(move || {
            let ticks = qt.clone();
            let result = engines::install(
                &plan,
                &|p| {
                    let _ = ticks.queue(move |mut model| {
                        model.as_mut().rust_mut().engines.dexter_progress(p);
                        model.publish_settings();
                    });
                },
                &cancel,
            );
            let ok = result.is_ok();
            let _ = qt.queue(move |mut model| {
                model.as_mut().rust_mut().engines.dexter_installed(result);
                model.publish_settings();
            });
            if !ok {
                return;
            }
            let timing = engines::start_shared(&dexter).and_then(|url| {
                let here = pointer_auto::Candidate {
                    name: settings::THIS_PC.into(),
                    url,
                    allow_cleartext: false,
                };
                let command = crate::brain::brain_command();
                let mut got = pointer_auto::time_all(&command, &secrets, &[here], engines::FIRST_TIMING);
                got.pop().map_or_else(|| Err("no answer".into()), |(_, r)| r)
            });
            if let Ok(ms) = timing {
                let _ = engines::record_step_ms(&layout, ms);
            }
            if engines::verdict(timing.clone()).offers_removal() {
                lock_dexter(&dexter).stop();
            }
            let _ = qt.queue(move |mut model| {
                model.as_mut().rust_mut().engines.dexter_timed(timing);
                model.as_mut().publish_settings();
                model.time_servers();
            });
        });
    }

    /// `ollama pull` for the small pointer model on a thread; when it is
    /// there, Auto gets it as its second tier.
    fn pull_small(mut self: Pin<&mut Self>) {
        let Ok(cancel) = self.as_mut().rust_mut().engines.small_begin() else {
            return;
        };
        let ollama = self.engines.ollama().map(Path::to_path_buf);
        let qt = self.qt_thread();
        thread::spawn(move || {
            let ticks = qt.clone();
            let result = engines::ollama_pull(
                ollama.as_deref(),
                engines::SMALL_POINTER_MODEL,
                engines::ollama_models_dir().as_deref(),
                &|p| {
                    let _ = ticks.queue(move |mut model| {
                        model.as_mut().rust_mut().engines.small_progress(p);
                        model.publish_settings();
                    });
                },
                &cancel,
            );
            let _ = qt.queue(move |mut model| {
                let ok = result.is_ok();
                model.as_mut().rust_mut().engines.small_done(result);
                if ok {
                    model
                        .as_mut()
                        .edit_settings("local_pointer", engines::SMALL_POINTER_SPEC, false);
                }
                model.publish_settings();
            });
        });
    }

    fn test_pointer(self: Pin<&mut Self>) {
        self.time_servers();
    }

    /// Times every Dexter server on threads, then (when none is fast
    /// enough) the local pointer, and applies Auto's pick.
    fn time_servers(mut self: Pin<&mut Self>) {
        if !self.as_mut().rust_mut().controller.timing_begin() {
            return;
        }
        self.as_mut().publish_settings();
        let candidates = pointer_auto::candidates(&self.settings);
        let spec = self.settings.local_pointer.clone();
        let local_env = settings::local_pointer_env(&self.settings, &spec);
        let secrets = self.controller.secrets().clone();
        let server = self.dexter.clone();
        let auto = self.settings.pointer == PointerMode::Auto;
        let qt = self.qt_thread();
        thread::spawn(move || {
            let command = crate::brain::brain_command();
            // Dexter-1 installed here: started for the check unless the
            // install found this PC too slow (that time stands for it).
            let installed = server.as_ref().and_then(|d| lock_dexter(d).installed());
            let slow_here = installed.as_ref().and_then(engines::surely_slow);
            let start_error = match (&server, &installed, slow_here) {
                (Some(d), Some(_), None) => engines::start_shared(d).err(),
                _ => None,
            };
            let limit = engines::timing_limit(installed.as_ref());
            let mut dexter = pointer_auto::time_all(&command, &secrets, &candidates, limit);
            let mut measured = None;
            for (candidate, result) in &mut dexter {
                if candidate.url != settings::LOOPBACK_DEXTER_URL {
                    continue;
                }
                if let Ok(ms) = result {
                    if installed
                        .as_ref()
                        .is_some_and(|i| i.step_ms.is_none_or(|old| old >= pointer_auto::LIMIT_MS))
                    {
                        measured = Some(*ms);
                    }
                    continue;
                }
                if let Some(ms) = slow_here {
                    *result = Ok(ms);
                } else if let Some(why) = &start_error {
                    *result = Err(why.clone());
                }
            }
            if let (Some(ms), Some(d)) = (measured, &server) {
                lock_dexter(d).record_step_ms(ms);
            }
            let mut timings = Timings { dexter, local: None };
            if !spec.is_empty() && matches!(pointer_auto::choose(&timings, pointer_auto::LIMIT_MS), Choice::None(_)) {
                let ms = pointer_auto::time_local(&command, &spec, &local_env, pointer_auto::TIMEOUT);
                timings.local = Some((spec, ms));
            }
            // Ours runs only while Auto uses it.
            let ours = auto
                && matches!(
                    pointer_auto::choose(&timings, pointer_auto::LIMIT_MS),
                    Choice::Server { candidate, .. } if candidate.url == settings::LOOPBACK_DEXTER_URL
                );
            if !ours && let Some(d) = &server {
                lock_dexter(d).stop();
            }
            let _ = qt.queue(move |mut model| {
                if let Some(ms) = measured {
                    model.as_mut().rust_mut().engines.dexter_measured(ms);
                }
                model.timed(timings);
            });
        });
    }

    fn timed(mut self: Pin<&mut Self>, timings: Timings) {
        if self.as_mut().rust_mut().controller.timing_superseded() {
            // The servers changed during the run: its result is out of date.
            return self.time_servers();
        }
        let choice = self.as_mut().rust_mut().controller.timing_done(timings);
        let pick = match choice {
            Choice::Server { candidate, .. } => Some(AutoPick::Dexter(candidate)),
            Choice::Local { spec, .. } => Some(AutoPick::Local(spec)),
            Choice::None(_) => None,
        };
        if self.settings.auto_pointer != pick {
            self.as_mut().rust_mut().settings.auto_pointer = pick;
            if self.settings.pointer == PointerMode::Auto {
                self.as_mut().brain_offer();
            }
        }
        self.stop_unused_dexter();
        self.publish_settings();
    }

    fn new_mcp_token(self: Pin<&mut Self>) {
        self.mcp_start(true);
    }

    /// Starts the HTTP server for other apps on a thread (the token is made
    /// or read from the keyring there); the switch turns back off if it cannot.
    fn mcp_start(mut self: Pin<&mut Self>, fresh_token: bool) {
        let job = self.as_mut().rust_mut().controller.mcp_job(fresh_token);
        self.as_mut().publish_settings();
        let qt = self.qt_thread();
        thread::spawn(move || {
            let result = job.run();
            let _ = qt.queue(move |model| model.mcp_started(result));
        });
    }

    fn mcp_started(mut self: Pin<&mut Self>, result: Result<McpServer, McpError>) {
        let path = settings::settings_path();
        let loaded = path.as_deref().and_then(|p| Settings::load(p).ok());
        // The switch may have been turned off while the server started.
        let wanted = loaded.as_ref().is_some_and(|s| s.mcp_http);
        match result {
            Ok(server) if !wanted => {
                drop(server);
                self.as_mut().rust_mut().controller.mcp_stop();
            }
            result => {
                let mut saved = loaded.unwrap_or_else(|| self.settings.clone());
                self.as_mut().rust_mut().controller.mcp_started(&mut saved, result);
                // A start that failed turns the switch back off, in the file too.
                if wanted
                    && !saved.mcp_http
                    && let Some(path) = path
                    && saved.save(&path).is_ok()
                {
                    self.as_mut().refresh_settings();
                }
            }
        }
        self.publish_settings();
    }

    fn drive_locked(self: Pin<&mut Self>) {
        let why = if !self.drive_platform {
            DRIVE_LOCKED_HERE
        } else {
            DRIVE_NEEDS_CONSENT
        };
        self.tell(why);
    }

    fn give_drive_consent(mut self: Pin<&mut Self>) {
        let saved = settings::settings_path()
            .ok_or_else(|| "there is no settings folder".to_string())
            .and_then(|path| Settings::consent_to_drive(&path));
        if let Err(e) = saved {
            return self.tell(&format!("{CONSENT_NOT_SAVED} {e}"));
        }
        // The saved file is read as Settings always are, so new sessions,
        // the brain and the mode switch all learn it.
        self.as_mut().refresh_settings();
        let allowed = self.drive_consent && self.drive_platform;
        let chosen = match self.as_mut().rust_mut().ui.as_mut() {
            Some(ui) => ui.set_mode(Mode::Drive, allowed),
            None => false,
        };
        if chosen {
            self.as_mut().remember_mode(Mode::Drive);
        }
        self.publish();
    }

    /// Show `why` where refusals show.
    fn tell(mut self: Pin<&mut Self>, why: &str) {
        match self.as_mut().rust_mut().ui.as_mut() {
            Some(ui) => ui.refuse(why),
            None => self.as_mut().rust_mut().offline = why.into(),
        }
        self.publish();
    }

    /// Look for the window of an app that was just opened to work in.
    fn follow_opened(mut self: Pin<&mut Self>) {
        let opened = self.as_mut().rust_mut().ui.as_mut().and_then(Assistants::take_opened);
        let (Some(opened), Some(apps)) = (opened, self.apps.clone()) else {
            return;
        };
        let qt = self.qt_thread();
        thread::spawn(move || {
            for _ in 0..OPEN_LOOKS {
                thread::sleep(OPEN_POLL);
                let list = (apps.lock().unwrap_or_else(PoisonError::into_inner))().unwrap_or_default();
                if let Some(app) = opened.among(&list) {
                    let _ = qt.queue(move |mut model| {
                        if let Some(ui) = model.as_mut().rust_mut().ui.as_mut() {
                            ui.work_in(Target {
                                binding: app.binding,
                                name: app.name,
                            });
                        }
                        model.publish();
                    });
                    return;
                }
            }
        });
    }

    fn list_apps(self: Pin<&mut Self>) {
        let apps = self.apps.clone();
        let qt = self.qt_thread();
        thread::spawn(move || {
            let list = match apps {
                Some(apps) => (apps.lock().unwrap_or_else(PoisonError::into_inner))().unwrap_or_else(|e| {
                    eprintln!("fallingfast-tray: no apps to choose from: {e}");
                    Vec::new()
                }),
                None => Vec::new(),
            };
            let json = apps_json(&list);
            let _ = qt.queue(move |model| model.apps_listed(QString::from(json.as_str())));
        });
    }

    pub(crate) fn set_target(mut self: Pin<&mut Self>, pid: i32, start: &QString, name: &QString) {
        let (Ok(pid), Ok(start_time)) = (u32::try_from(pid), start.to_string().parse::<u64>()) else {
            return;
        };
        if let Some(ui) = self.as_mut().rust_mut().ui.as_mut() {
            ui.set_target(Some(Target {
                binding: TargetBinding { pid, start_time },
                name: name.to_string(),
            }));
        }
        self.publish();
    }

    fn set_screens(mut self: Pin<&mut Self>, screens: &QString, platform: &QString) {
        let qt: Vec<QtScreen> = serde_json::from_str(&screens.to_string()).unwrap_or_default();
        let primary = overlay::primary(&qt);
        let screens = overlay::screens(&qt, &platform.to_string());
        if let Some(ui) = self.as_mut().rust_mut().ui.as_mut() {
            ui.set_screens(screens.clone(), primary);
        }
        if let Some(known) = &self.displays {
            *known.lock().unwrap_or_else(PoisonError::into_inner) = screens.clone();
        }
        let mut model = self.as_mut().rust_mut();
        model.screens = screens;
        model.primary = primary;
        self.publish();
    }

    /// An assistant sent something.
    fn drain(mut self: Pin<&mut Self>) {
        let now = self.now();
        let mut failed = false;
        if let Some(ui) = self.as_mut().rust_mut().ui.as_mut() {
            ui.drain(now);
            failed = ui.take_failed_task();
        }
        self.as_mut().brain_news();
        self.as_mut().publish();
        // A brain change that waited for the last task goes ahead.
        self.as_mut().brain_if_idle();
        // A task failed while Auto's server was in use: it may be gone, so
        // the next one (or none) is picked.
        if failed && self.settings.pointer == PointerMode::Auto && self.settings.auto_pointer.is_some() {
            self.time_servers();
        }
    }

    /// Show what the brain's keeper said, in the popover and in Settings.
    fn brain_news(mut self: Pin<&mut Self>) {
        let Some(news) = self.link.as_ref().and_then(|link| link.take()) else {
            return;
        };
        let mut rust = self.as_mut().rust_mut();
        let old = std::mem::replace(&mut rust.brain_said, news.clone().unwrap_or_default());
        match &news {
            Some(why) => rust.controller.say(why),
            None => rust.controller.unsay(&old),
        }
        if let Some(ui) = rust.ui.as_mut() {
            ui.brain_news(news);
        }
    }

    /// Hand the current view to QML; only what changed is announced.
    fn publish(mut self: Pin<&mut Self>) {
        self.as_mut().follow_opened();
        let now = self.now();
        let view = self.ui.as_ref().map(Assistants::overlay).unwrap_or_default();
        let overlay = QString::from(serde_json::to_string(&view).unwrap_or_else(|_| "{}".into()).as_str());
        if self.overlay != overlay {
            self.as_mut().rust_mut().overlay = overlay;
            self.as_mut().overlay_changed();
        }
        let rows = self.ui.as_ref().map(Assistants::activity).unwrap_or_default();
        let activity = QString::from(serde_json::to_string(&rows).unwrap_or_else(|_| "[]".into()).as_str());
        if self.activity != activity {
            self.as_mut().rust_mut().activity = activity;
            self.as_mut().activity_changed();
        }
        let (marked, sees) = self
            .ui
            .as_ref()
            .map_or((false, false), |u| (u.has_part(), u.sees_screen()));
        if self.part_marked != marked {
            self.as_mut().rust_mut().part_marked = marked;
            self.as_mut().part_marked_changed();
        }
        if self.sees_screen != sees {
            self.as_mut().rust_mut().sees_screen = sees;
            self.as_mut().sees_screen_changed();
        }
        if self
            .as_mut()
            .rust_mut()
            .ui
            .as_mut()
            .is_some_and(Assistants::take_asked_part)
        {
            self.as_mut().part_asked();
        }
        let rows = self.ui.as_ref().map(Assistants::scheduled).unwrap_or_default();
        let scheduled = QString::from(serde_json::to_string(&rows).unwrap_or_else(|_| "[]".into()).as_str());
        if self.scheduled != scheduled {
            self.as_mut().rust_mut().scheduled = scheduled;
            self.as_mut().scheduled_changed();
        }
        let notices = self.as_mut().rust_mut().ui.as_mut().map(Assistants::take_notices);
        for text in notices.unwrap_or_default() {
            self.as_mut().noticed(&QString::from(text.as_str()));
        }
        // What was learned changed while Settings shows it.
        self.as_mut().publish_settings();
        let listening = self.ui.as_ref().is_some_and(Assistants::listening);
        if !listening && let Some(wake) = &self.wake {
            // Ended another way (Escape, the key): nothing more is kept.
            wake.ears().let_go();
        }
        if self.listening != listening {
            self.as_mut().rust_mut().listening = listening;
            self.as_mut().listening_changed();
        }
        let own_desktop = self.ui.as_ref().is_some_and(Assistants::own_desktop);
        if self.own_desktop != own_desktop {
            self.as_mut().rust_mut().own_desktop = own_desktop;
            self.as_mut().own_desktop_changed();
        }
        let (cards, (headline, tone), refusal, mode, private, target, next) = match &self.ui {
            Some(ui) => (
                ui.cards(),
                ui.headline_and_tone(),
                ui.refusal().unwrap_or("").to_string(),
                ui.mode().as_str(),
                ui.private(),
                ui.target().map(|t| t.name.clone()).unwrap_or_default(),
                ui.next_close_at()
                    .map_or(-1, |at| ((at - now).max(0.0) * 1000.0).ceil() as i32),
            ),
            None => (
                offline_cards(),
                (BRAIN_DISCONNECTED, "disconnected"),
                self.offline.clone(),
                Mode::DryRun.as_str(),
                false,
                String::new(),
                -1,
            ),
        };
        let json = QString::from(serde_json::to_string(&cards).unwrap_or_else(|_| "[]".into()).as_str());
        if self.cards != json {
            self.as_mut().rust_mut().cards = json;
            self.as_mut().cards_changed();
        }
        let headline = QString::from(headline);
        if self.headline != headline {
            self.as_mut().rust_mut().headline = headline;
            self.as_mut().headline_changed();
        }
        let tone = QString::from(tone);
        if self.headline_tone != tone {
            self.as_mut().rust_mut().headline_tone = tone;
            self.as_mut().headline_tone_changed();
        }
        let refusal = QString::from(refusal.as_str());
        if self.refusal != refusal {
            self.as_mut().rust_mut().refusal = refusal;
            self.as_mut().refusal_changed();
        }
        let mode = QString::from(mode);
        if self.mode != mode {
            self.as_mut().rust_mut().mode = mode;
            self.as_mut().mode_changed();
        }
        if self.private_mode != private {
            self.as_mut().rust_mut().private_mode = private;
            self.as_mut().private_mode_changed();
        }
        let target = QString::from(target.as_str());
        if self.target_name != target {
            self.as_mut().rust_mut().target_name = target;
            self.as_mut().target_name_changed();
        }
        if self.next_close_ms != next {
            self.as_mut().rust_mut().next_close_ms = next;
            self.as_mut().next_close_ms_changed();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_start_is_retried_and_keeps_its_reason() {
        assert!(may_retry(false, true, false));
        for (ui, started, starting) in [(true, true, false), (false, false, false), (false, true, true)] {
            assert!(!may_retry(ui, started, starting));
        }
        assert_eq!(
            offline_after_request("The keyring is locked."),
            "The keyring is locked."
        );
        assert_eq!(offline_after_request(""), BRAIN_DISCONNECTED);
    }
}
