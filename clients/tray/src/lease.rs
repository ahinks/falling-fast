//! Who may post input. Drive takes the whole input for its task. Background
//! tasks act on one bound app each, so several run at once on different
//! apps. Dry run and Guide post nothing and need no lease. Every assistant's
//! input backend is a `LeasedInput`, which posts only while its assistant
//! holds a grant for that mode and target, and its accessibility a
//! `LeasedAccessibility`, which reads freely but acts only under the same rule.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fallingfast_client_core::backend::{Accessibility, AxAction, Input};
use fallingfast_client_core::plan::PlannedEvent;
use fallingfast_client_core::privacy::{AxNode, TargetBinding};
use fallingfast_client_core::protocol::{AxElement, Mode};

use crate::coordinator::AssistantId;

/// The label of an assistant waiting for input another one holds.
pub const WAITING: &str = "Waiting for the other assistant";
/// A post from an assistant without a grant for it.
pub const REFUSED: &str = "permission: input belongs to another assistant";

/// Who holds input. Only assistants today; an outside pointer driver can be
/// another variant later.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Holder {
    Assistant(AssistantId),
}

#[derive(Debug, PartialEq, Eq)]
pub enum LeaseDecision {
    Granted,
    /// Someone else holds input this task needs; show this label and ask
    /// again when a holder releases.
    Wait(&'static str),
    /// The task posts nothing here: Dry run, Guide, Browser, or Background with no bound
    /// app (core refuses its input lines before they reach a backend).
    NotNeeded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Grant {
    Drive,
    Background(TargetBinding),
}

impl Grant {
    /// What a task in `mode` on `target` needs; None when it posts nothing.
    fn of(mode: Mode, target: Option<TargetBinding>) -> Option<Grant> {
        match (mode, target) {
            (Mode::Drive, _) => Some(Grant::Drive),
            (Mode::Background, Some(app)) => Some(Grant::Background(app)),
            _ => None,
        }
    }

    /// Two holders cannot have these at once: Drive shares with nobody,
    /// Background shares with Background on another app.
    fn conflicts(self, other: Grant) -> bool {
        match (self, other) {
            (Grant::Background(a), Grant::Background(b)) => a == b,
            _ => true,
        }
    }
}

/// The grants held now. At most one per holder.
#[derive(Default)]
pub struct Lease {
    grants: Vec<(Holder, Grant)>,
}

impl Lease {
    pub fn new() -> Lease {
        Lease::default()
    }

    /// Ask for input for a task in `mode` on `target`. A grant replaces the
    /// assistant's earlier one; Wait and NotNeeded leave it as it was.
    pub fn request(&mut self, id: AssistantId, mode: Mode, target: Option<TargetBinding>) -> LeaseDecision {
        let holder = Holder::Assistant(id);
        let Some(grant) = Grant::of(mode, target) else {
            return LeaseDecision::NotNeeded;
        };
        if self.grants.iter().any(|&(h, g)| h != holder && g.conflicts(grant)) {
            return LeaseDecision::Wait(WAITING);
        }
        self.grants.retain(|&(h, _)| h != holder);
        self.grants.push((holder, grant));
        LeaseDecision::Granted
    }

    /// The assistant's task is over. Let go of its keys and buttons first.
    pub fn release(&mut self, id: AssistantId) {
        self.grants.retain(|&(h, _)| h != Holder::Assistant(id));
    }

    /// The user stopped everything: nobody holds input.
    pub fn stop_all(&mut self) {
        self.grants.clear();
    }

    /// May the assistant post input in `mode` to `target` now?
    pub fn allows(&self, id: AssistantId, mode: Mode, target: Option<TargetBinding>) -> bool {
        Grant::of(mode, target).is_some_and(|g| self.grants.contains(&(Holder::Assistant(id), g)))
    }

    /// May the assistant act on `target`'s elements now: with Drive, or in
    /// the background on that app.
    pub fn allows_app(&self, id: AssistantId, target: TargetBinding) -> bool {
        self.allows(id, Mode::Drive, None) || self.allows(id, Mode::Background, Some(target))
    }
}

/// The one OS input backend and who posted to it last. A backend keeps one
/// set of held keys and buttons, filled only by Drive (Background posts hold
/// nothing in the real backends), so what it holds is its last poster's.
pub struct OsInput {
    backend: Box<dyn Input + Send>,
    owner: Option<Holder>,
}

/// The OS input backend, shared by the assistants' threads.
pub type SharedInput = Arc<Mutex<OsInput>>;

pub fn shared_input(backend: Box<dyn Input + Send>) -> SharedInput {
    Arc::new(Mutex::new(OsInput { backend, owner: None }))
}

/// One assistant's view of the shared input backend: it posts only while the
/// assistant holds a grant for the mode and target.
pub struct LeasedInput {
    inner: SharedInput,
    lease: Arc<Mutex<Lease>>,
    id: AssistantId,
}

impl LeasedInput {
    pub fn new(inner: SharedInput, lease: Arc<Mutex<Lease>>, id: AssistantId) -> LeasedInput {
        LeasedInput { inner, lease, id }
    }

    /// A panic in another assistant's post must not stop this one letting go.
    fn inner(&self) -> MutexGuard<'_, OsInput> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What the backend holds is this assistant's: it posted last. Without
    /// this check, a refused post (after which core releases everything)
    /// would let go of another holder's keys mid-drag.
    fn owns(&self, os: &OsInput) -> bool {
        os.owner == Some(Holder::Assistant(self.id))
    }

    /// Lets go of what it holds, with or without a grant now.
    fn free(&self, how: fn(&mut dyn Input) -> Result<Vec<String>, String>) -> Result<Vec<String>, String> {
        let mut os = self.inner();
        if !self.owns(&os) {
            return Ok(Vec::new());
        }
        let released = how(os.backend.as_mut())?;
        os.owner = None;
        Ok(released)
    }
}

/// How much text goes out between two looks at the lease.
const PIECE_CHARS: usize = 40;

/// The events, with long text cut so that each piece holds `PIECE_CHARS` of
/// it at most. One piece when there is none.
fn pieces(events: &[PlannedEvent]) -> Vec<Vec<PlannedEvent>> {
    let mut out = vec![Vec::new()];
    for event in events {
        let last = out.len() - 1;
        match event {
            PlannedEvent::Unicode { text } if text.chars().count() > PIECE_CHARS => {
                let chars: Vec<char> = text.chars().collect();
                for (i, part) in chars.chunks(PIECE_CHARS).enumerate() {
                    let part = PlannedEvent::Unicode {
                        text: part.iter().collect(),
                    };
                    if i == 0 {
                        out[last].push(part);
                    } else {
                        out.push(vec![part]);
                    }
                }
            }
            _ => out[last].push(event.clone()),
        }
    }
    out
}

impl Input for LeasedInput {
    fn name(&self) -> &'static str {
        self.inner().backend.name()
    }

    /// The lease is checked, not held, while posting: a stop during a post
    /// refuses the next one, as Esc twice does in core. Long text goes out in
    /// pieces, so a stop also ends it part way. On Windows it stays whole,
    /// since that backend must watch all of it for a key of the person's: it
    /// asks for the lease itself, between characters.
    fn post(
        &mut self,
        events: &[PlannedEvent],
        mode: Mode,
        target: Option<TargetBinding>,
    ) -> Result<&'static str, String> {
        self.post_while(events, mode, target, &|| true)
    }

    fn post_while(
        &mut self,
        events: &[PlannedEvent],
        mode: Mode,
        target: Option<TargetBinding>,
        go_on: &dyn Fn() -> bool,
    ) -> Result<&'static str, String> {
        let mut via = Ok("");
        // A poisoned lease refuses: no grant can be trusted.
        let granted = || self.lease.lock().is_ok_and(|l| l.allows(self.id, mode, target));
        let whole = || vec![events.to_vec()];
        for piece in if cfg!(windows) { whole() } else { pieces(events) } {
            if !granted() {
                return Err(REFUSED.into());
            }
            let mut os = self.inner();
            os.owner = Some(Holder::Assistant(self.id));
            via = os.backend.post_while(&piece, mode, target, &|| granted() && go_on());
            if via.is_err() {
                break;
            }
        }
        via
    }

    fn held(&self) -> Vec<String> {
        let os = self.inner();
        if self.owns(&os) { os.backend.held() } else { Vec::new() }
    }

    fn release_all(&mut self) -> Result<Vec<String>, String> {
        self.free(|b| b.release_all())
    }

    fn let_go(&mut self) -> Result<Vec<String>, String> {
        self.free(|b| b.let_go())
    }
}

/// One assistant's accessibility: pressing, focusing and typing into an
/// element is input like any other, so it needs a grant too.
pub struct LeasedAccessibility {
    inner: Box<dyn Accessibility>,
    lease: Arc<Mutex<Lease>>,
    id: AssistantId,
}

impl LeasedAccessibility {
    pub fn new(inner: Box<dyn Accessibility>, lease: Arc<Mutex<Lease>>, id: AssistantId) -> LeasedAccessibility {
        LeasedAccessibility { inner, lease, id }
    }
}

impl Accessibility for LeasedAccessibility {
    fn tree(&mut self, target: TargetBinding, region: [f64; 4], frame: [u32; 2]) -> Result<Vec<AxNode>, String> {
        self.inner.tree(target, region, frame)
    }

    fn whole_tree(&mut self, target: TargetBinding, region: [f64; 4], frame: [u32; 2]) -> Result<Vec<AxNode>, String> {
        self.inner.whole_tree(target, region, frame)
    }

    fn act(&mut self, target: TargetBinding, element: &AxElement, action: &AxAction) -> Result<&'static str, String> {
        // A poisoned lease refuses, as for `LeasedInput`.
        if !self.lease.lock().is_ok_and(|l| l.allows_app(self.id, target)) {
            return Err(REFUSED.into());
        }
        self.inner.act(target, element, action)
    }

    fn wants_keys(&mut self, target: TargetBinding, field: &AxElement) -> bool {
        self.inner.wants_keys(target, field)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use fallingfast_client_core::backend::Backends;
    use fallingfast_client_core::fakes;
    use fallingfast_client_core::lines::Button;
    use fallingfast_client_core::plan::Held;
    use fallingfast_client_core::safety::{ConfirmPolicy, Decision, UserEvent, UserEventKind};
    use fallingfast_client_core::transport::{Incoming, MemTransport, Transport, mem_pair};
    use fallingfast_client_core::{Client, ClientConfig};
    use serde_json::{Value, json};

    use super::*;
    use crate::coordinator::{AssistantState, Coordinator, Route};

    const FIRST: AssistantId = AssistantId(0);
    const SECOND: AssistantId = AssistantId(1);
    const THIRD: AssistantId = AssistantId(2);
    const MAIL: TargetBinding = TargetBinding {
        pid: 100,
        start_time: 1,
    };
    const NOTES: TargetBinding = TargetBinding {
        pid: 200,
        start_time: 2,
    };
    const WAIT: LeaseDecision = LeaseDecision::Wait("Waiting for the other assistant");

    /// What the stand-in OS backend saw.
    #[derive(Default)]
    struct Seen {
        posted: usize,
        held: Held,
        /// Where a dragged item went back to.
        back: Vec<PlannedEvent>,
    }

    /// A stand-in OS input backend that can cross threads (core's fake
    /// cannot): counts posted events and tracks held keys.
    #[derive(Clone, Default)]
    struct Recorder(Arc<Mutex<Seen>>);

    impl Recorder {
        fn seen(&self) -> MutexGuard<'_, Seen> {
            self.0.lock().expect("not poisoned")
        }
        fn shared(&self) -> SharedInput {
            shared_input(Box::new(self.clone()))
        }
    }

    impl Input for Recorder {
        fn name(&self) -> &'static str {
            "recorder"
        }
        fn post(
            &mut self,
            events: &[PlannedEvent],
            mode: Mode,
            _target: Option<TargetBinding>,
        ) -> Result<&'static str, String> {
            let mut seen = self.seen();
            for e in events {
                seen.posted += 1;
                seen.held.apply(e);
            }
            Ok(if mode == Mode::Background {
                "pid-events"
            } else {
                "hid-events"
            })
        }
        fn held(&self) -> Vec<String> {
            self.seen().held.names()
        }
        fn release_all(&mut self) -> Result<Vec<String>, String> {
            let mut seen = self.seen();
            let names = seen.held.names();
            seen.held.clear();
            Ok(names)
        }
        fn let_go(&mut self) -> Result<Vec<String>, String> {
            let back = self.seen().held.let_go_events();
            self.seen().back.extend(back);
            self.release_all()
        }
    }

    fn key_down(key: &str) -> Vec<PlannedEvent> {
        vec![PlannedEvent::KeyDown { key: key.into() }]
    }

    /// The tray's whole stack in Drive: a stop mid-drag puts the item back
    /// where it was picked up; a `release all` line drops it where it is.
    #[test]
    fn a_stop_mid_drag_reaches_the_device_through_every_wrapper() {
        use crate::platform::{ByMode, NoInput};
        use crate::takeover::{Pointer, Tracked};
        let os = Recorder::default();
        let by_mode = ByMode {
            drive: Some(Box::new(os.clone())),
            other: Box::new(NoInput),
        };
        let device = shared_input(Box::new(Tracked::new(Box::new(by_mode), Arc::new(Pointer::default()))));
        let lease = Arc::new(Mutex::new(Lease::new()));
        lease.lock().unwrap().request(FIRST, Mode::Drive, None);
        let mut input = LeasedInput::new(device, lease.clone(), FIRST);
        let at = |x: f64| PlannedEvent::MouseMove { x, y: 5.0 };
        let down = PlannedEvent::MouseDown { button: Button::Left };
        let up = PlannedEvent::MouseUp { button: Button::Left };
        let drag = [at(10.0), down, at(90.0)];
        assert!(input.post(&drag, Mode::Drive, None).is_ok());
        lease.lock().unwrap().stop_all();
        assert_eq!(input.let_go().map(|n| n.len()), Ok(1));
        assert_eq!(os.seen().back, [at(10.0), up]);
        os.seen().back.clear();
        lease.lock().unwrap().request(FIRST, Mode::Drive, None);
        assert!(input.post(&drag, Mode::Drive, None).is_ok());
        assert_eq!(input.release_all().map(|n| n.len()), Ok(1));
        assert!(os.seen().back.is_empty());
    }

    /// A backend that types the whole text itself, as on Windows, asks for
    /// the lease between characters.
    #[test]
    fn a_stop_reaches_a_backend_that_is_still_typing() {
        struct Slow(Arc<Mutex<Lease>>);
        impl Input for Slow {
            fn name(&self) -> &'static str {
                "slow"
            }
            fn post(&mut self, _: &[PlannedEvent], _: Mode, _: Option<TargetBinding>) -> Result<&'static str, String> {
                unreachable!("asked with a way to stop")
            }
            fn post_while(
                &mut self,
                _: &[PlannedEvent],
                _: Mode,
                _: Option<TargetBinding>,
                go_on: &dyn Fn() -> bool,
            ) -> Result<&'static str, String> {
                assert!(go_on());
                self.0.lock().unwrap().stop_all();
                if go_on() {
                    Ok("typed it all")
                } else {
                    Err("stopped".into())
                }
            }
            fn let_go(&mut self) -> Result<Vec<String>, String> {
                Ok(Vec::new())
            }
        }
        use crate::platform::{ByMode, NoInput};
        use crate::takeover::{Pointer, Tracked};
        let lease = Arc::new(Mutex::new(Lease::new()));
        lease.lock().unwrap().request(FIRST, Mode::Drive, None);
        let by_mode = ByMode {
            drive: Some(Box::new(Slow(lease.clone()))),
            other: Box::new(NoInput),
        };
        let device = shared_input(Box::new(Tracked::new(Box::new(by_mode), Arc::new(Pointer::default()))));
        let mut input = LeasedInput::new(device, lease, FIRST);
        let text = [PlannedEvent::Unicode { text: "hello".into() }];
        assert_eq!(input.post(&text, Mode::Drive, None), Err("stopped".into()));
    }

    /// Text typed into a backend during which the user presses the stop key.
    #[cfg(not(windows))]
    struct StoppedAt(Arc<Mutex<Lease>>, Arc<Mutex<String>>);

    #[cfg(not(windows))]
    impl Input for StoppedAt {
        fn name(&self) -> &'static str {
            "stopped"
        }
        fn post(&mut self, events: &[PlannedEvent], _: Mode, _: Option<TargetBinding>) -> Result<&'static str, String> {
            for e in events {
                if let PlannedEvent::Unicode { text } = e {
                    self.1.lock().unwrap().push_str(text);
                }
            }
            if self.1.lock().unwrap().chars().count() > PIECE_CHARS {
                self.0.lock().unwrap().stop_all();
            }
            Ok("hid-events")
        }
        fn held(&self) -> Vec<String> {
            Vec::new()
        }
        fn let_go(&mut self) -> Result<Vec<String>, String> {
            Ok(Vec::new())
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn a_stop_ends_long_text_part_way() {
        let lease = Arc::new(Mutex::new(Lease::new()));
        lease.lock().unwrap().request(FIRST, Mode::Drive, None);
        let typed = Arc::new(Mutex::new(String::new()));
        let os = shared_input(Box::new(StoppedAt(lease.clone(), typed.clone())));
        let mut input = LeasedInput::new(os, lease.clone(), FIRST);
        let text = |n: usize| vec![PlannedEvent::Unicode { text: "é".repeat(n) }];
        assert_eq!(input.post(&text(30), Mode::Drive, None), Ok("hid-events"));
        typed.lock().unwrap().clear();
        assert_eq!(input.post(&text(2000), Mode::Drive, None), Err(REFUSED.into()));
        assert_eq!(typed.lock().unwrap().chars().count(), 2 * PIECE_CHARS);
    }

    #[test]
    fn pieces_keep_the_order_and_every_character() {
        let long = "ab ü".repeat(50);
        let mut events = key_down("ctrl");
        events.push(PlannedEvent::Unicode { text: long.clone() });
        events.extend(key_down("return"));
        let cut = pieces(&events);
        assert_eq!(cut.len(), 5);
        let all: Vec<PlannedEvent> = cut.concat();
        assert_eq!(all.first(), events.first());
        assert_eq!(all.last(), events.last());
        let text: String = all
            .iter()
            .filter_map(|e| match e {
                PlannedEvent::Unicode { text } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(text, long);
        assert_eq!(pieces(&key_down("a")).len(), 1);
    }

    #[test]
    fn drive_is_exclusive() {
        let mut l = Lease::new();
        assert_eq!(l.request(FIRST, Mode::Drive, None), LeaseDecision::Granted);
        assert_eq!(l.request(SECOND, Mode::Drive, None), WAIT);
        assert_eq!(l.request(SECOND, Mode::Background, Some(MAIL)), WAIT);
        assert_eq!(
            l.request(FIRST, Mode::Drive, None),
            LeaseDecision::Granted,
            "asking again keeps it"
        );
        assert!(l.allows(FIRST, Mode::Drive, None));
        assert!(!l.allows(SECOND, Mode::Drive, None));
        l.release(FIRST);
        assert!(!l.allows(FIRST, Mode::Drive, None));
        assert_eq!(l.request(SECOND, Mode::Background, Some(MAIL)), LeaseDecision::Granted);
        assert_eq!(
            l.request(FIRST, Mode::Drive, None),
            WAIT,
            "Drive also waits for a background task"
        );
        l.release(SECOND);
        assert_eq!(l.request(FIRST, Mode::Drive, None), LeaseDecision::Granted);
    }

    #[test]
    fn background_on_different_apps_runs_together() {
        let mut l = Lease::new();
        assert_eq!(l.request(FIRST, Mode::Background, Some(MAIL)), LeaseDecision::Granted);
        assert_eq!(l.request(SECOND, Mode::Background, Some(NOTES)), LeaseDecision::Granted);
        assert!(l.allows(FIRST, Mode::Background, Some(MAIL)));
        assert!(l.allows(SECOND, Mode::Background, Some(NOTES)));
        assert!(!l.allows(FIRST, Mode::Background, Some(NOTES)), "only its own app");
        assert!(!l.allows(FIRST, Mode::Drive, None), "background is not drive");
        assert!(!l.allows(FIRST, Mode::Background, None));
    }

    #[test]
    fn background_on_the_same_app_waits() {
        let mut l = Lease::new();
        assert_eq!(l.request(FIRST, Mode::Background, Some(MAIL)), LeaseDecision::Granted);
        assert_eq!(l.request(SECOND, Mode::Background, Some(MAIL)), WAIT);
        let restarted = TargetBinding {
            pid: MAIL.pid,
            start_time: 9,
        };
        assert_eq!(
            l.request(THIRD, Mode::Background, Some(restarted)),
            LeaseDecision::Granted,
            "another instance is another app"
        );
        l.release(FIRST);
        assert_eq!(l.request(SECOND, Mode::Background, Some(MAIL)), LeaseDecision::Granted);
    }

    #[test]
    fn dry_run_guide_and_browser_need_no_lease() {
        let mut l = Lease::new();
        assert_eq!(l.request(FIRST, Mode::Drive, None), LeaseDecision::Granted);
        for mode in [Mode::DryRun, Mode::Guide, Mode::Browser] {
            assert_eq!(l.request(SECOND, mode, None), LeaseDecision::NotNeeded);
            assert_eq!(l.request(SECOND, mode, Some(MAIL)), LeaseDecision::NotNeeded);
            assert!(!l.allows(SECOND, mode, None), "nothing to post in {mode:?}");
        }
        assert_eq!(
            l.request(SECOND, Mode::Background, None),
            LeaseDecision::NotNeeded,
            "no bound app: core refuses its input itself"
        );
        assert_eq!(l.request(FIRST, Mode::DryRun, None), LeaseDecision::NotNeeded);
        assert!(l.allows(FIRST, Mode::Drive, None), "the grant it had stays");
    }

    #[test]
    fn leased_input_refuses_non_holders() {
        let os = Recorder::default();
        let inner = os.shared();
        let lease = Arc::new(Mutex::new(Lease::new()));
        let mut first = LeasedInput::new(inner.clone(), lease.clone(), FIRST);
        let mut second = LeasedInput::new(inner, lease.clone(), SECOND);
        assert_eq!(first.name(), "recorder");

        let refused = Err(REFUSED.to_string());
        assert_eq!(
            first.post(&key_down("shift"), Mode::Drive, None),
            refused,
            "no grant yet"
        );
        lease.lock().unwrap().request(FIRST, Mode::Drive, None);
        assert_eq!(first.post(&key_down("shift"), Mode::Drive, None), Ok("hid-events"));
        assert_eq!(second.post(&key_down("a"), Mode::Drive, None), refused);
        assert_eq!(second.post(&key_down("a"), Mode::Background, Some(MAIL)), refused);
        assert_eq!(os.seen().posted, 1, "only the holder's event went out");

        // What the inner backend holds is the holder's to see and let go of.
        assert_eq!(first.held(), ["shift"]);
        // The other assistant runs on its own thread.
        std::thread::spawn(move || {
            assert!(second.held().is_empty());
            assert_eq!(second.release_all(), Ok(Vec::new()));
        })
        .join()
        .expect("no panic");
        assert!(
            !os.seen().held.is_empty(),
            "a refused assistant cannot let go of the holder's keys"
        );
        assert_eq!(first.release_all(), Ok(vec!["shift".to_string()]));
        assert!(os.seen().held.is_empty());

        // A grant covers its own mode and app only.
        lease.lock().unwrap().request(FIRST, Mode::Background, Some(MAIL));
        assert_eq!(first.post(&key_down("b"), Mode::Drive, None), refused);
        assert_eq!(first.post(&key_down("b"), Mode::Background, Some(NOTES)), refused);
        assert_eq!(
            first.post(&key_down("b"), Mode::Background, Some(MAIL)),
            Ok("pid-events")
        );
    }

    #[test]
    fn elements_are_pressed_only_under_a_grant_for_their_app() {
        let lease = Arc::new(Mutex::new(Lease::new()));
        let ax = fakes::FakeAccessibility::default();
        let acted = ax.acted.clone();
        let mut leased = LeasedAccessibility::new(Box::new(ax), lease.clone(), FIRST);
        let send: AxElement =
            serde_json::from_value(json!({"role": "button", "title": "Send", "x": 0, "y": 0, "w": 9, "h": 9})).unwrap();
        let mut press = |app| leased.act(app, &send, &AxAction::Press);

        assert_eq!(press(MAIL), Err(REFUSED.into()), "no grant");
        lease.lock().unwrap().request(SECOND, Mode::Drive, None);
        assert_eq!(press(MAIL), Err(REFUSED.into()), "another assistant drives");
        lease.lock().unwrap().release(SECOND);

        lease.lock().unwrap().request(FIRST, Mode::Background, Some(MAIL));
        assert_eq!(press(MAIL), Ok("ax-press"));
        assert_eq!(press(NOTES), Err(REFUSED.into()), "not its app");
        lease.lock().unwrap().request(FIRST, Mode::Drive, None);
        assert_eq!(press(NOTES), Ok("ax-press"));
        lease.lock().unwrap().stop_all();
        assert_eq!(press(MAIL), Err(REFUSED.into()), "stopped");
        assert_eq!(acted.borrow().len(), 2);
        assert!(leased.tree(MAIL, [0.0; 4], [1, 1]).is_ok(), "reading needs no grant");
    }

    #[test]
    fn stop_all_releases_and_refuses_everyone() {
        let os = Recorder::default();
        let inner = os.shared();
        let lease = Arc::new(Mutex::new(Lease::new()));
        let mut first = LeasedInput::new(inner.clone(), lease.clone(), FIRST);
        let mut second = LeasedInput::new(inner, lease.clone(), SECOND);
        {
            let mut l = lease.lock().unwrap();
            assert_eq!(l.request(FIRST, Mode::Background, Some(MAIL)), LeaseDecision::Granted);
            assert_eq!(l.request(SECOND, Mode::Background, Some(NOTES)), LeaseDecision::Granted);
        }
        assert!(first.post(&key_down("shift"), Mode::Background, Some(MAIL)).is_ok());

        lease.lock().unwrap().stop_all();
        for id in [FIRST, SECOND, THIRD] {
            let l = lease.lock().unwrap();
            assert!(!l.allows(id, Mode::Drive, None));
            assert!(!l.allows(id, Mode::Background, Some(MAIL)));
            assert!(!l.allows(id, Mode::Background, Some(NOTES)));
        }
        let refused = Err(REFUSED.to_string());
        assert_eq!(first.post(&key_down("a"), Mode::Background, Some(MAIL)), refused);
        assert_eq!(second.post(&key_down("a"), Mode::Background, Some(NOTES)), refused);
        assert_eq!(os.seen().posted, 1);
        assert_eq!(
            first.release_all(),
            Ok(vec!["shift".to_string()]),
            "a former holder still lets go of its keys"
        );
        assert!(os.seen().held.is_empty());
        assert_eq!(
            lease.lock().unwrap().request(SECOND, Mode::Drive, None),
            LeaseDecision::Granted,
            "the next task asks afresh"
        );
    }

    /// A late command after a stop: the former holder's refused post makes
    /// core release everything, which must not reach the new holder's keys.
    #[test]
    fn a_former_holder_never_releases_the_new_holders_keys() {
        let os = Recorder::default();
        let inner = os.shared();
        let lease = Arc::new(Mutex::new(Lease::new()));
        let mut first = LeasedInput::new(inner.clone(), lease.clone(), FIRST);
        let mut second = LeasedInput::new(inner, lease.clone(), SECOND);
        lease.lock().unwrap().request(FIRST, Mode::Drive, None);
        let click = [
            PlannedEvent::MouseDown { button: Button::Left },
            PlannedEvent::MouseUp { button: Button::Left },
        ];
        assert!(first.post(&click, Mode::Drive, None).is_ok());

        lease.lock().unwrap().stop_all();
        assert_eq!(
            lease.lock().unwrap().request(SECOND, Mode::Drive, None),
            LeaseDecision::Granted
        );
        assert!(second.post(&key_down("shift"), Mode::Drive, None).is_ok());

        assert_eq!(first.post(&key_down("a"), Mode::Drive, None), Err(REFUSED.to_string()));
        assert!(
            first.held().is_empty(),
            "the new holder's keys are not the former one's"
        );
        assert_eq!(first.release_all(), Ok(Vec::new()));
        assert_eq!(os.seen().held.names(), ["shift"], "still held mid-drag");
        assert_eq!(second.held(), ["shift"]);
        assert_eq!(second.release_all(), Ok(vec!["shift".to_string()]));
        assert!(os.seen().held.is_empty());
    }

    /// Two Background holders on different apps share the one backend.
    #[test]
    fn background_holders_keep_each_others_keys() {
        let os = Recorder::default();
        let inner = os.shared();
        let lease = Arc::new(Mutex::new(Lease::new()));
        let mut first = LeasedInput::new(inner.clone(), lease.clone(), FIRST);
        let mut second = LeasedInput::new(inner, lease.clone(), SECOND);
        {
            let mut l = lease.lock().unwrap();
            l.request(FIRST, Mode::Background, Some(MAIL));
            l.request(SECOND, Mode::Background, Some(NOTES));
        }
        assert!(first.post(&key_down("a"), Mode::Background, Some(MAIL)).is_ok());
        assert!(second.post(&key_down("control"), Mode::Background, Some(NOTES)).is_ok());

        // The first one strays onto the other app: refused, then core releases.
        assert_eq!(
            first.post(&key_down("b"), Mode::Background, Some(NOTES)),
            Err(REFUSED.to_string())
        );
        assert!(first.held().is_empty());
        assert_eq!(first.release_all(), Ok(Vec::new()));
        assert!(
            os.seen().held.names().contains(&"control".to_string()),
            "the other app's keys stay held"
        );
        assert!(second.held().contains(&"control".to_string()));
    }

    /// The brain's end of an in-memory session.
    struct Brain(MemTransport);

    impl Brain {
        fn say(&mut self, kind: &str, data: Value) {
            let env = json!({"type": kind, "id": "evt_b", "session": "s_1", "ts": 1.0, "data": data});
            self.0.send_text(env.to_string()).expect("client end open");
        }

        /// The next text event from the client, skipping frames.
        fn expect(&mut self, kind: &str) -> Value {
            loop {
                match self.0.recv(Duration::from_millis(200)).expect("open") {
                    Some(Incoming::Text(t)) => {
                        let v: Value = serde_json::from_str(&t).expect("json");
                        assert_eq!(v["type"], json!(kind), "{v}");
                        return v["data"].clone();
                    }
                    Some(Incoming::Binary(_)) => {}
                    other => panic!("expected {kind}, got {other:?}"),
                }
            }
        }
    }

    /// Review focus 2: the user stops (Esc twice) while the driving
    /// assistant's confirm pill is up, another assistant waits for input and
    /// a request waits in the first one's queue.
    #[test]
    fn stop_during_a_pill_answers_no_and_clears_queues() {
        let lease = Arc::new(Mutex::new(Lease::new()));
        let mut c = Coordinator::new(Mode::Drive);
        assert_eq!(
            c.route("send the report", None, 0.0),
            Route::Run(FIRST, "send the report".into())
        );
        assert_eq!(
            lease.lock().unwrap().request(FIRST, Mode::Drive, None),
            LeaseDecision::Granted
        );
        assert_eq!(
            c.route("meanwhile, tidy the desktop", None, 1.0),
            Route::Open(SECOND, "tidy the desktop".into())
        );
        assert_eq!(lease.lock().unwrap().request(SECOND, Mode::Drive, None), WAIT);
        assert_eq!(c.route("then close Mail", Some(FIRST), 2.0), Route::Queue(FIRST, 1));

        // The first assistant's session: Drive, asking policy, leased input.
        let (fake, _) = fakes::backends(None);
        let os = Recorder::default();
        let backends = Backends {
            input: Box::new(LeasedInput::new(os.shared(), lease.clone(), FIRST)),
            ..fake
        };
        let (client_end, brain_end) = mem_pair();
        let mut brain = Brain(brain_end);
        let mut cfg = ClientConfig::new("fallingfast-tray/0.1.0");
        cfg.mode = Mode::Drive;
        cfg.drive_consent = true;
        cfg.confirm = ConfirmPolicy::Ask;
        cfg.platform = Some("linux".into());
        let mut client = Client::new(cfg, client_end, backends);
        brain.say("session.created", json!({"session": "s_1", "brain": "fallingfast/0.2"}));
        client.start(Duration::from_secs(1)).expect("session");
        brain.expect("session.create");
        assert!(client.capture_once().expect("frame"));
        brain.expect("media.frame.meta");

        let click =
            |id: &str| json!({"cmds": [{"cmd_id": id, "line": "click 10 10", "frame_seq": 1, "mode": "drive"}]});
        brain.say("computer.commands", click("c1"));
        client.pump(Duration::from_millis(200)).expect("commands");
        let results = brain.expect("computer.command.results");
        assert_eq!(results["results"][0]["ok"], json!(true), "the holder drives: {results}");
        let posted = os.seen().posted;
        assert!(posted > 0);

        brain.say(
            "confirm.request",
            json!({"confirm_id": "k1", "cmd_id": "c2", "summary": "press return (send)", "countdown_s": 10}),
        );
        client.pump(Duration::from_millis(200)).expect("confirm");
        assert_eq!(client.pending_confirm().map(|r| r.confirm_id.as_str()), Some("k1"));

        // Esc twice.
        let esc = |t| UserEvent {
            kind: UserEventKind::KeyDown { escape: true },
            tag: 0,
            t,
        };
        client.on_user_event(esc(3.0)).expect("esc");
        assert_eq!(client.on_user_event(esc(3.3)).expect("esc"), Decision::KillAll);
        brain.expect("computer.input.nack");

        // The tray's stop: every assistant, the lease, then the pill.
        for a in [FIRST, SECOND] {
            c.stop(a, 3.4);
        }
        lease.lock().unwrap().stop_all();
        client.answer_confirm("k1", true).expect("the pill was pending");
        assert_eq!(
            brain.expect("confirm.reply"),
            json!({"confirm_id": "k1", "approved": false}),
            "the pill answers No, even to a late Yes"
        );
        assert!(client.pending_confirm().is_none());

        for a in [FIRST, SECOND] {
            let a = c.assistant(a).expect("open");
            assert_eq!(a.state(), AssistantState::Cancelled);
            assert_eq!(a.queued(), 0, "queues clear");
        }
        assert_eq!(c.finished(FIRST, 4.0), None, "the queued request never runs");
        {
            let l = lease.lock().unwrap();
            assert!(!l.allows(FIRST, Mode::Drive, None), "the lease is released");
            assert!(
                !l.allows(SECOND, Mode::Drive, None),
                "the waiting one was not handed it"
            );
        }

        // Nothing the brain still sends reaches the input.
        brain.say("computer.commands", click("c3"));
        client.pump(Duration::from_millis(200)).expect("commands");
        let results = brain.expect("computer.command.results");
        assert_eq!(results["results"][0]["ok"], json!(false));
        assert_eq!(os.seen().posted, posted);
    }

    mod random {
        use proptest::prelude::*;

        use super::*;

        const IDS: [AssistantId; 3] = [FIRST, SECOND, THIRD];
        const APPS: [TargetBinding; 2] = [MAIL, NOTES];
        const MODES: [Mode; 5] = [Mode::DryRun, Mode::Guide, Mode::Background, Mode::Browser, Mode::Drive];

        #[derive(Clone, Debug)]
        enum Op {
            Request(usize, usize, Option<usize>),
            Release(usize),
            StopAll,
        }

        fn op() -> impl Strategy<Value = Op> {
            prop_oneof![
                4 => (0..IDS.len(), 0..MODES.len(), proptest::option::of(0..APPS.len()))
                    .prop_map(|(i, m, t)| Op::Request(i, m, t)),
                2 => (0..IDS.len()).prop_map(Op::Release),
                1 => Just(Op::StopAll),
            ]
        }

        fn drives(l: &Lease) -> Vec<AssistantId> {
            IDS.into_iter().filter(|&id| l.allows(id, Mode::Drive, None)).collect()
        }

        fn on(l: &Lease, app: TargetBinding) -> Vec<AssistantId> {
            IDS.into_iter()
                .filter(|&id| l.allows(id, Mode::Background, Some(app)))
                .collect()
        }

        proptest! {
            #[test]
            fn random_requests_never_share_input(ops in proptest::collection::vec(op(), 1..100)) {
                let mut l = Lease::new();
                for op in ops {
                    match op {
                        Op::Request(i, m, t) => {
                            let (id, mode, target) = (IDS[i], MODES[m], t.map(|t| APPS[t]));
                            let other_drives = drives(&l).iter().any(|&o| o != id);
                            let other_on = |app| on(&l, app).iter().any(|&o| o != id);
                            let expected = match (mode, target) {
                                (Mode::Drive, _) if other_drives || APPS.into_iter().any(other_on) => WAIT,
                                (Mode::Background, Some(app)) if other_drives || other_on(app) => WAIT,
                                (Mode::Drive, _) | (Mode::Background, Some(_)) => LeaseDecision::Granted,
                                _ => LeaseDecision::NotNeeded,
                            };
                            let granted = expected == LeaseDecision::Granted;
                            prop_assert_eq!(l.request(id, mode, target), expected);
                            if granted {
                                prop_assert!(l.allows(id, mode, target));
                            }
                        }
                        Op::Release(i) => {
                            l.release(IDS[i]);
                            prop_assert!(!drives(&l).contains(&IDS[i]));
                            prop_assert!(APPS.into_iter().all(|app| !on(&l, app).contains(&IDS[i])));
                        }
                        Op::StopAll => {
                            l.stop_all();
                            prop_assert!(drives(&l).is_empty());
                            prop_assert!(APPS.into_iter().all(|app| on(&l, app).is_empty()), "nobody holds");
                        }
                    }
                    let drivers = drives(&l);
                    prop_assert!(drivers.len() <= 1, "one Drive holder at most");
                    for app in APPS {
                        let background = on(&l, app);
                        prop_assert!(background.len() <= 1, "one Background holder per app");
                        prop_assert!(drivers.is_empty() || background.is_empty(), "Drive alongside Background");
                    }
                }
            }
        }
    }
}
