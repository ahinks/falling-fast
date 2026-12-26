//! The OS seams. Each client implements these for its platform; `fakes`
//! implements them for tests on any OS.

use crate::plan::PlannedEvent;
use crate::privacy::{AxNode, CapturePlan, ProcessProbe, TargetBinding, WindowInfo};
use crate::protocol::{AxElement, DisplayInfo, Mode};

/// One encoded frame.
#[derive(Debug, Clone)]
pub struct Frame {
    pub jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// The process the pixels came from: Some(binding) for a Private-mode
    /// frame built only from that process's windows, None for full screen.
    pub owner: Option<TargetBinding>,
}

/// A grab's error once the person has stopped sharing their screen (Wayland):
/// the task ends, and only their next request asks to share again.
pub const SHARING_STOPPED: &str = "Screen sharing was stopped. Ask again to share your screen.";

pub trait Capture {
    /// Re-read the display layout before bounds are used for a frame
    /// (#748). Default: no-op for backends that already read live
    /// coordinates (X11) or cannot change (portal snapshots). The session
    /// calls this at the top of every capture cycle.
    fn refresh(&mut self) {}
    /// Open the source if it is not, or say why it cannot be (the person
    /// declined to share the screen, the stream failed). Asked before the
    /// bounds of each frame, which can only be missing.
    fn ready(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn displays(&self) -> Vec<DisplayInfo>;
    /// `[x, y, w, h]` of a display in global points.
    fn display_bounds(&self, display: u32) -> Option<[f64; 4]>;
    /// Top-level windows with their owning process (for Private mode).
    fn windows(&self) -> Vec<WindowInfo>;
    /// Capture what `plan` allows: its region, masked to `plan.keep` when set.
    /// Windows: Windows.Graphics.Capture (per window in Private mode).
    /// Linux: X11 per-window capture, or the ScreenCast portal on Wayland.
    fn grab(&mut self, display: u32, plan: &CapturePlan) -> Result<Frame, String>;
}

#[derive(Debug, Clone, PartialEq)]
pub enum AxAction {
    Press,
    Focus,
    /// Text for a field: instead of what a field of one line holds, or of what
    /// is selected in a longer one, as if typed there.
    Insert(String),
    /// Scroll it into view, pressing nothing. `focus`: it may take the
    /// focus, for apps that only scroll to what has it.
    Show {
        focus: bool,
    },
}

/// How `Accessibility::act` begins its answer when an element offers no such
/// action, and nothing was done to it.
pub const NOT_OFFERED: &str = "bad_command: the element has no";

/// The window on top at a point, on a desktop of the assistant's own.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TopWindow {
    pub pid: u32,
    pub title: String,
    /// `[x, y, w, h]` in global points.
    pub rect: [f64; 4],
    /// A menu or another popup.
    pub popup: bool,
    /// Its app has no other window at that point.
    pub alone: bool,
}

pub trait Accessibility {
    /// The bound target's accessibility tree, rects in pixels of the frame
    /// that shows `region` at `frame` size. Reads only that process.
    /// Windows: UI Automation. Linux: AT-SPI.
    fn tree(&mut self, target: TargetBinding, region: [f64; 4], frame: [u32; 2]) -> Result<Vec<AxNode>, String>;
    /// [`tree`](Self::tree) with what is out of sight too, marked `hidden`.
    fn whole_tree(&mut self, target: TargetBinding, region: [f64; 4], frame: [u32; 2]) -> Result<Vec<AxNode>, String> {
        self.tree(target, region, frame)
    }
    /// Act on an element without the pointer (invoke, focus, set value).
    /// Returns the `observed.via` value: ax-press, ax-focus, ax-insert, ax-value, ax-show.
    fn act(&mut self, target: TargetBinding, element: &AxElement, action: &AxAction) -> Result<&'static str, String>;
    /// Whether the app of a field takes in only what is typed there. Qt says
    /// `textEdited` for keys alone: its colour dialog shows a value that was
    /// put in the field, and does not use it.
    fn wants_keys(&mut self, _target: TargetBinding, _field: &AxElement) -> bool {
        false
    }
    /// The field for a file's name that has the focus in a dialog: cut off what
    /// it has after `path`. False when there is none, or it begins otherwise.
    fn cut_name(&mut self, _target: TargetBinding, _path: &str) -> bool {
        false
    }
    /// The app in front with its name, on a desktop of the assistant's own
    /// (`ClientConfig::own_desktop`). Never asked on the user's.
    fn front(&mut self) -> Option<(TargetBinding, String)> {
        None
    }
    /// The window on top at a point of that desktop. None when that is not
    /// certain, or when two there cannot be told apart: then nothing is clicked.
    fn window_at(&mut self, _x: f64, _y: f64) -> Option<TopWindow> {
        None
    }
}

/// What `Input::post_while` answers when it was told not to go on.
pub const STOPPED: &str = "interrupted: stopped";

pub trait Input {
    /// `input_backend` in session.create.
    fn name(&self) -> &'static str;
    /// Post events. Background mode delivers to `target` only (no pointer
    /// takeover); drive mode posts system input. Returns `observed.via`.
    fn post(
        &mut self,
        events: &[PlannedEvent],
        mode: Mode,
        target: Option<TargetBinding>,
    ) -> Result<&'static str, String>;
    /// `post`, given up part way through once `go_on` says no (the user
    /// stopped the task). A backend that types for seconds asks it between
    /// characters; here it is asked once, before anything goes out.
    fn post_while(
        &mut self,
        events: &[PlannedEvent],
        mode: Mode,
        target: Option<TargetBinding>,
        go_on: &dyn Fn() -> bool,
    ) -> Result<&'static str, String> {
        if !go_on() {
            return Err(STOPPED.into());
        }
        self.post(events, mode, target)
    }
    /// Keys and buttons the agent holds down now (`plan::Held::names`). A
    /// backend that posts system input tracks them, leaves them out of its
    /// "user holds a modifier" check, and lets go of them in `release_all`.
    fn held(&self) -> Vec<String> {
        Vec::new()
    }
    /// Let go of everything the agent holds; returns what was released. The
    /// session calls it on Esc twice, user takeover, a failed post, `release
    /// all` and exit. A backend whose post fails part way through also
    /// releases before returning the error.
    fn release_all(&mut self) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }
    /// Let go as a stop does (Esc twice, takeover, a failed post, exit): a
    /// held mouse button first goes back to where it went down
    /// (`Held::let_go_events`), so the control it was dragged onto does not
    /// fire. No default: a wrapper that forgot it would drop what is dragged.
    fn let_go(&mut self) -> Result<Vec<String>, String>;
    /// Start the app of that name, or bring its window to the front; returns
    /// its name. Only a desktop of the assistant's own has it. Errors the
    /// planner can work around: `open_not_found`, `open_in_use` (it runs on
    /// the user's desktop and would open there), `open_no_window` and
    /// `open_not_here` (Windows: an app that only opens on the user's desktop).
    fn open(&mut self, _name: &str) -> Result<String, String> {
        Err("bad_command: this client cannot open apps or folders yet".into())
    }
}

/// Every OS seam a client needs, boxed so the session is OS-neutral.
pub struct Backends {
    pub capture: Box<dyn Capture>,
    pub ax: Box<dyn Accessibility>,
    pub input: Box<dyn Input>,
    pub probe: Box<dyn ProcessProbe>,
}
