//! What a client may capture and read.
//!
//! Two capture scopes. Full screen is the default: the display the user picked.
//! Private mode binds the session to one app instance (pid plus process start
//! time) and fails closed: frames hold only that process's windows, a frame
//! from anything else or after the process is gone stops capture for good, and
//! no window means no frame (never a fallback to the full display).
//!
//! Full screen never shows the apps the user chose to hide: the capture
//! backend paints the uncovered parts of their windows black before the
//! frame is encoded ([`HideFilter`]), and sends no frame when it cannot list
//! the windows.
//!
//! Accessibility reads are always limited to the bound target: element tables
//! never hold another process's elements, and secure (password) fields and
//! everything under them are never listed. The OS crates normalize roles
//! (UI Automation control types, AT-SPI roles) before calling in here.

use std::sync::{Arc, PoisonError, RwLock};
use std::time::{Duration, Instant};

use crate::backend::TopWindow;
use crate::protocol::{AxElement, DisplayInfo};

/// One app instance. A pid alone can be reused; the start time pins it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TargetBinding {
    pub pid: u32,
    /// OS process start time (Windows: creation FILETIME, Linux: /proc start ticks).
    pub start_time: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CaptureScope {
    FullScreen {
        display: u32,
    },
    Private {
        display: u32,
        binding: TargetBinding,
        name: String,
    },
}

impl CaptureScope {
    pub fn binding(&self) -> Option<TargetBinding> {
        match self {
            CaptureScope::Private { binding, .. } => Some(*binding),
            CaptureScope::FullScreen { .. } => None,
        }
    }
    pub fn display(&self) -> u32 {
        match self {
            CaptureScope::FullScreen { display } | CaptureScope::Private { display, .. } => *display,
        }
    }
}

/// A top-level window as the OS lists it, rect in global points.
#[derive(Debug, Clone, PartialEq)]
pub struct WindowInfo {
    pub owner: TargetBinding,
    pub rect: [f64; 4],
    pub on_screen: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CapturePlan {
    /// Area captured, `[x, y, w, h]` in global points.
    pub region: [f64; 4],
    /// Private mode: everything outside these rects (global points) is blacked out.
    pub keep: Option<Vec<[f64; 4]>>,
    /// Private mode: number of the target's windows in the frame.
    pub windows: Option<u32>,
    /// Full screen: apps whose windows the backend paints black (see
    /// [`HideFilter`]). Empty in Private mode and on a desktop of its own.
    /// A backend that cannot place windows (Wayland's portal) ignores it.
    pub hide: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// Private mode and the target has no on-screen window: capture nothing.
    NoTargetWindow,
}

pub const CROP_PADDING_PT: f64 = 8.0;

fn intersect(a: [f64; 4], b: [f64; 4]) -> Option<[f64; 4]> {
    let x1 = a[0].max(b[0]);
    let y1 = a[1].max(b[1]);
    let x2 = (a[0] + a[2]).min(b[0] + b[2]);
    let y2 = (a[1] + a[3]).min(b[1] + b[3]);
    (x2 > x1 && y2 > y1).then_some([x1, y1, x2 - x1, y2 - y1])
}

/// Windows lists windows topmost first. For the first visible window of
/// this app instance, pick the display showing the largest part of it.
/// On equal areas keep the earlier display (primary first).
pub(crate) fn private_display(binding: TargetBinding, displays: &[DisplayInfo], windows: &[WindowInfo]) -> Option<u32> {
    for window in windows.iter().filter(|w| w.owner == binding && w.on_screen) {
        let mut best = None;
        let mut area = 0.0;
        for d in displays {
            let [x, y] = d.origin;
            if let Some([_, _, w, h]) = intersect(window.rect, [x, y, d.width_pt, d.height_pt])
                && w * h > area
            {
                area = w * h;
                best = Some(d.id);
            }
        }
        if best.is_some() {
            return best;
        }
    }
    None
}

/// Decide what one frame may show.
pub fn plan_capture(
    scope: &CaptureScope,
    display_bounds: [f64; 4],
    windows: &[WindowInfo],
) -> Result<CapturePlan, Refusal> {
    let binding = match scope {
        CaptureScope::FullScreen { .. } => {
            return Ok(CapturePlan {
                region: display_bounds,
                keep: None,
                windows: None,
                hide: Vec::new(),
            });
        }
        CaptureScope::Private { binding, .. } => *binding,
    };
    let mine: Vec<[f64; 4]> = windows
        .iter()
        .filter(|w| w.owner == binding && w.on_screen && w.rect[2] > 0.0 && w.rect[3] > 0.0)
        .filter_map(|w| intersect(w.rect, display_bounds))
        .collect();
    if mine.is_empty() {
        return Err(Refusal::NoTargetWindow);
    }
    let (mut x1, mut y1, mut x2, mut y2) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for r in &mine {
        x1 = x1.min(r[0]);
        y1 = y1.min(r[1]);
        x2 = x2.max(r[0] + r[2]);
        y2 = y2.max(r[1] + r[3]);
    }
    let p = CROP_PADDING_PT;
    let region = intersect([x1 - p, y1 - p, x2 - x1 + 2.0 * p, y2 - y1 + 2.0 * p], display_bounds)
        .ok_or(Refusal::NoTargetWindow)?;
    Ok(CapturePlan {
        region,
        windows: Some(mine.len() as u32),
        keep: Some(mine),
        hide: Vec::new(),
    })
}

// ------------------------------------------------------------------ hidden apps

/// What Settings starts with: common password managers, by the names their
/// processes and windows have.
pub const DEFAULT_HIDDEN_APPS: &str = "1Password, Bitwarden, KeePass, KeePassXC, Enpass, Proton Pass, NordPass, \
     Dashlane, Keeper, KeeperPasswordManager, RoboForm, Buttercup, Secrets, Seahorse, KWalletManager, \
     KWalletManager5";

/// A window that covers others may draw a see-through shadow inside its own
/// rectangle, so it counts as covering this much less on each side.
pub const COVER_MARGIN_PT: f64 = 32.0;

/// Said instead of sending a picture that could show a hidden app.
pub const HIDE_FAILED: &str = "no picture sent: the window list could not be read, so an app you chose to hide \
     could be in it";

/// A black box stays this long after a window left a place: a capture may
/// still hold the screen as it was a moment before.
const HIDE_LINGER: Duration = Duration::from_secs(1);

/// The comma-separated names of Settings.
pub fn app_list(text: &str) -> Vec<String> {
    text.split([',', ';', '\n'])
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_string)
        .collect()
}

/// A name as it is compared: no case, no ".exe", no spaces, hyphens or
/// underscores ("Proton Pass" is ProtonPass.exe).
pub fn app_key(name: &str) -> String {
    let lower = name.trim().to_lowercase();
    lower
        .strip_suffix(".exe")
        .unwrap_or(&lower)
        .chars()
        .filter(|c| !matches!(c, ' ' | '-' | '_'))
        .collect()
}

/// One of the names a process or window goes by is on the list.
pub fn is_hidden_app<S: AsRef<str>>(names: &[S], hide: &[String]) -> bool {
    hide.iter()
        .map(|h| app_key(h))
        .any(|h| !h.is_empty() && names.iter().any(|n| app_key(n.as_ref()) == h))
}

/// How this desktop keeps the listed apps out of full-screen pictures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hiding {
    /// The client paints their windows black (X11, Windows).
    Painted,
    /// The compositor leaves them out of every capture (KWin on Wayland).
    ByCompositor,
    /// Not possible here: they can show.
    No,
}

/// The list every session of an app reads, so an edit counts at once.
#[derive(Debug, Clone, Default)]
pub struct HideList(Arc<RwLock<Vec<String>>>);

impl HideList {
    pub fn new(names: Vec<String>) -> HideList {
        HideList(Arc::new(RwLock::new(names)))
    }
    pub fn set(&self, names: Vec<String>) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = names;
    }
    pub fn get(&self) -> Vec<String> {
        self.0.read().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

/// One on-screen window as the hiding sees it, rects in global points.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Stacked {
    pub rect: [f64; 4],
    /// Its app is on the list.
    pub hidden: bool,
    /// What it surely paints over: nothing for a window that may be see-through.
    pub covers: Vec<[f64; 4]>,
}

/// `r` without `cut`: up to four rectangles.
fn subtract(r: [f64; 4], cut: [f64; 4]) -> Vec<[f64; 4]> {
    let Some([cx, cy, cw, ch]) = intersect(r, cut) else {
        return vec![r];
    };
    let [x, y, w, h] = r;
    let parts = [
        [x, y, w, cy - y],
        [x, cy + ch, w, y + h - (cy + ch)],
        [x, cy, cx - x, ch],
        [cx + cw, cy, x + w - (cx + cw), ch],
    ];
    parts.into_iter().filter(|p| p[2] > 0.0 && p[3] > 0.0).collect()
}

/// The parts of the hidden apps' windows that nothing above them surely
/// covers. `windows` is topmost first.
pub fn hidden_parts(windows: &[Stacked]) -> Vec<[f64; 4]> {
    let mut covered: Vec<[f64; 4]> = Vec::new();
    let mut out = Vec::new();
    for w in windows {
        if w.hidden {
            let mut parts = vec![w.rect];
            for c in &covered {
                parts = parts.into_iter().flat_map(|p| subtract(p, *c)).collect();
            }
            out.extend(parts.into_iter().filter(|p| p[2] > 0.0 && p[3] > 0.0));
            continue;
        }
        let m = COVER_MARGIN_PT;
        covered.extend(
            w.covers
                .iter()
                .map(|[x, y, w, h]| [x + m, y + m, w - 2.0 * m, h - 2.0 * m])
                .filter(|c| c[2] > 0.0 && c[3] > 0.0),
        );
    }
    out
}

/// Takes a picture with the hidden apps' places. The windows are listed
/// before and after the pixels are read, so one that moved or appeared in
/// between is painted too.
#[derive(Debug, Default)]
pub struct HideFilter {
    /// Where hidden windows were, and when they were last there.
    last: Vec<([f64; 4], Instant)>,
}

impl HideFilter {
    /// `list` reads the windows, topmost first; `grab` reads the pixels.
    /// Returns the pixels and the global rects to paint black. With nothing
    /// to hide, `list` is never called. A list that cannot be read is an
    /// error: no picture.
    pub fn grab<T>(
        &mut self,
        hide: &[String],
        mut list: impl FnMut() -> Result<Vec<Stacked>, String>,
        grab: impl FnOnce() -> Result<T, String>,
    ) -> Result<(T, Vec<[f64; 4]>), String> {
        if hide.is_empty() {
            self.last.clear();
            return Ok((grab()?, Vec::new()));
        }
        let failed = |why: String| format!("{HIDE_FAILED} ({why})");
        let before = hidden_parts(&list().map_err(failed)?);
        let picture = grab()?;
        let now = hidden_parts(&list().map_err(failed)?);
        self.last.retain(|(_, at)| at.elapsed() < HIDE_LINGER);
        for rect in before.into_iter().chain(now) {
            self.last.retain(|(r, _)| *r != rect);
            self.last.push((rect, Instant::now()));
        }
        Ok((picture, self.last.iter().map(|(r, _)| *r).collect()))
    }
}

/// Answers whether a pid is still the same process.
pub trait ProcessProbe {
    fn start_time(&self, pid: u32) -> Option<u64>;
    /// The user's screen is locked. False when the system can not say.
    fn screen_locked(&self) -> bool {
        false
    }
}

/// Checks every frame before it is sent. In Private mode the first frame from
/// another process, or any frame after the target exited or its pid was
/// reused, latches the guard: capture stops for the rest of the session.
#[derive(Debug, Clone)]
pub struct FrameGuard {
    binding: Option<TargetBinding>,
    tripped: Option<String>,
}

impl FrameGuard {
    pub fn new(scope: &CaptureScope) -> Self {
        FrameGuard {
            binding: scope.binding(),
            tripped: None,
        }
    }
    pub fn tripped(&self) -> Option<&str> {
        self.tripped.as_deref()
    }
    /// `owner` is the process the capture backend says the frame came from.
    pub fn allow(&mut self, owner: Option<TargetBinding>, probe: &dyn ProcessProbe) -> bool {
        if self.tripped.is_some() {
            return false;
        }
        let Some(binding) = self.binding else { return true };
        let why = if owner != Some(binding) {
            Some("frame not from the bound target")
        } else if probe.start_time(binding.pid) != Some(binding.start_time) {
            Some("target exited or its pid was reused")
        } else {
            None
        };
        if let Some(why) = why {
            self.tripped = Some(why.to_string());
            return false;
        }
        true
    }
}

/// One accessibility node as an OS backend reads it, rect in frame pixels.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AxNode {
    /// Normalized role: button, field, link, tab, menuitem, cell, row, checkbox,
    /// radio, combobox, slider, text, image, group, window, ...
    pub role: String,
    pub title: Option<String>,
    pub label: Option<String>,
    pub placeholder: Option<String>,
    pub id: Option<String>,
    pub value: Option<String>,
    pub enabled: bool,
    /// Password or other protected text: never listed, nor anything under it.
    pub secure: bool,
    pub owner: Option<TargetBinding>,
    pub rect: [i64; 4],
    /// A dialog, sheet or alert (AT-SPI dialog, alert or file chooser; a UI
    /// Automation dialog or modal window). Its title and text become the
    /// `dialog` of every element under it, as on macOS: the gate reads an OK
    /// button under "Delete Report 12? This cannot be undone." as a delete.
    pub dialog: bool,
    /// A text field known to hold one line; false when it may hold more.
    pub single_line: bool,
    /// Out of sight, as the app says: only in `Accessibility::whole_tree`.
    pub hidden: bool,
    pub children: Vec<AxNode>,
}

/// Longest `dialog` text, in characters (as on macOS).
pub const DIALOG_LIMIT: usize = 200;
/// Nodes read under a dialog for its text.
const DIALOG_NODES: usize = 80;

/// A dialog's title (its name, else its description), then the text nodes
/// under it, whitespace collapsed, repeats dropped, on one line and capped
/// at DIALOG_LIMIT characters. A bounded walk that never reads under a
/// secure field nor into another process's nodes.
pub fn dialog_text(d: &AxNode, binding: TargetBinding) -> String {
    let own = d
        .title
        .as_deref()
        .filter(|t| !t.trim().is_empty())
        .or(d.label.as_deref());
    let mut parts: Vec<&str> = own.into_iter().collect();
    let mut stack: Vec<&AxNode> = d.children.iter().rev().collect();
    let mut seen = 0;
    while let Some(n) = stack.pop() {
        if seen >= DIALOG_NODES {
            break;
        }
        seen += 1;
        if n.secure || n.owner != Some(binding) {
            continue; // and nothing under it
        }
        if n.role == "text"
            && let Some(t) = n.title.as_deref().or(n.value.as_deref())
        {
            parts.push(t);
        }
        stack.extend(n.children.iter().rev());
    }
    let mut out: Vec<String> = Vec::new();
    for p in parts {
        let p = p.split_whitespace().collect::<Vec<_>>().join(" ");
        if !p.is_empty() && !out.contains(&p) {
            out.push(p);
        }
    }
    out.join(" ").chars().take(DIALOG_LIMIT).collect()
}

pub const MAX_ELEMENTS: usize = 150;
const CONTROLS: [&str; 13] = [
    "button", "field", "link", "tab", "menuitem", "cell", "row", "checkbox", "radio", "combobox", "slider", "document",
    "terminal",
];
const CONTENT: [&str; 2] = ["text", "image"];

/// Build the numbered element table of the bound target: enabled controls,
/// then disabled ones, then text and images, each in reading order with what is
/// in an open dialog before what is behind it; at most
/// 150 (`truncated` when more). Nodes of other processes, secure fields and
/// their subtrees, and nodes whose centre is outside the frame are dropped.
pub fn element_table(roots: &[AxNode], binding: TargetBinding, frame: [u32; 2]) -> (Vec<AxElement>, bool) {
    let (table, _, truncated) = element_table_with_windows(roots, binding, frame);
    (table, truncated)
}

/// [`element_table`] with, for each row, the title of the window it is in
/// (of its tree's root where no window is around it).
pub fn element_table_with_windows(
    roots: &[AxNode],
    binding: TargetBinding,
    frame: [u32; 2],
) -> (Vec<AxElement>, Vec<Option<String>>, bool) {
    type Found<'a> = Vec<(u8, &'a AxNode, Option<String>, Option<&'a str>, bool)>;
    let mut found: Found = Vec::new();
    /// `dialog`: the text of the innermost dialog `n` sits in. A dialog with
    /// no text keeps the one around it: the field is never dropped.
    fn walk<'a>(
        n: &'a AxNode,
        binding: TargetBinding,
        frame: [u32; 2],
        dialog: Option<&str>,
        window: Option<&'a str>,
        combo: Option<[i64; 4]>,
        out: &mut Found<'a>,
    ) {
        if n.secure || n.owner != Some(binding) {
            return; // the whole subtree
        }
        let (cx, cy) = (n.rect[0] + n.rect[2] / 2, n.rect[1] + n.rect[3] / 2);
        // Windows lists the rows scrolled out of sight too, without a size.
        let shown = !n.hidden && n.rect[2] > 0 && n.rect[3] > 0;
        let inside = shown && cx >= 0 && cy >= 0 && cx < frame[0] as i64 && cy < frame[1] as i64;
        let group = if CONTROLS.contains(&n.role.as_str()) {
            Some(if n.enabled { 0 } else { 1 })
        } else if CONTENT.contains(&n.role.as_str()) {
            Some(2)
        } else {
            None
        };
        if let (Some(g), true) = (group, inside) {
            // The choices of an open combo box. Its present one is in the box.
            let choice = matches!(n.role.as_str(), "row" | "menuitem") && combo.is_some_and(|c| !holds(c, [cx, cy]));
            out.push((g, n, dialog.map(str::to_string), window, choice));
        }
        let own = n.dialog.then(|| dialog_text(n, binding)).filter(|t| !t.is_empty());
        let inner = own.as_deref().or(dialog);
        let window = if n.role == "window" { n.title.as_deref() } else { window };
        let combo = if n.role == "combobox" { Some(n.rect) } else { combo };
        for c in &n.children {
            walk(c, binding, frame, inner, window, combo, out);
        }
    }
    for r in roots {
        walk(r, binding, frame, None, r.title.as_deref(), None, &mut found);
    }
    // An app that is one dialog has nothing behind it.
    let over = found.iter().any(|f| f.2.is_none());
    found.sort_by_key(|(g, n, dialog, _, choice)| (*g, !choice, dialog.is_none(), n.rect[1], n.rect[0]));
    let truncated = found.len() > MAX_ELEMENTS;
    let windows = found
        .iter()
        .take(MAX_ELEMENTS)
        .map(|f| f.3.map(str::to_string))
        .collect();
    let table = found
        .into_iter()
        .take(MAX_ELEMENTS)
        .enumerate()
        .map(|(i, (_, n, dialog, _, choice))| AxElement {
            n: Some(i as u32 + 1),
            role: n.role.clone(),
            title: n.title.clone(),
            label: n.label.clone(),
            placeholder: n.placeholder.clone(),
            id: n.id.clone(),
            value: n.value.clone(),
            enabled: (!n.enabled).then_some(false),
            layer: match choice {
                true => Some("menu".into()),
                false => (over && dialog.is_some()).then(|| "dialog".into()),
            },
            dialog,
            single_line: n.single_line.then_some(true),
            x: n.rect[0],
            y: n.rect[1],
            w: n.rect[2],
            h: n.rect[3],
        })
        .collect();
    (table, windows, truncated)
}

/// What takes the text meant for `el`: a combo box of Qt's takes neither text
/// nor focus, only the one field in it does.
pub fn typed_in(table: &[AxElement], el: AxElement) -> AxElement {
    let inside = |f: &&AxElement| {
        f.role == "field" && f.x >= el.x && f.y >= el.y && f.x + f.w <= el.x + el.w && f.y + f.h <= el.y + el.h
    };
    let mut fields = table.iter().filter(inside);
    match (el.role.as_str(), fields.next(), fields.next()) {
        ("combobox", Some(field), None) => field.clone(),
        _ => el,
    }
}

/// How far apart the middles of a window may be, as the app and as the desktop
/// have it: borders and shadows, which one of them counts in.
const WINDOW_SLACK: i64 = 12;

/// How far from its window the app may have what is in a popup: GTK 4 counts
/// from inside the shadow.
const POPUP_SHADOW: i64 = 40;

/// Where a click for `at` presses `el` and nothing else. A line is approved by
/// the element's name, so whatever else could take the click there is a no:
/// another window on top, a dialog or control over it, another control inside
/// it, a scrolled list that cuts it off, or an element that is there twice.
/// `top`: the window on top at that point, its place in frame pixels.
pub fn takes_click(
    roots: &[AxNode],
    el: &AxElement,
    at: [i64; 2],
    top: &TopWindow,
    place: [i64; 4],
) -> Option<[i64; 2]> {
    fn find<'a>(nodes: &'a [AxNode], el: &AxElement, path: &mut Vec<&'a AxNode>, out: &mut Vec<Vec<&'a AxNode>>) {
        for n in nodes {
            path.push(n);
            let is = n.role == el.role && names(n) == (&el.title, &el.label) && n.rect == [el.x, el.y, el.w, el.h];
            if is && !n.secure && !n.hidden {
                out.push(path.clone());
            }
            find(&n.children, el, path, out);
            path.pop();
        }
    }
    let mut paths = Vec::new();
    find(roots, el, &mut Vec::new(), &mut paths);
    let [path] = &paths[..] else { return None };
    let around = &path[..path.len() - 1];
    let outer = around.iter().position(|n| n.role == "window" || n.dialog)?;
    let (window, around) = (around[outer], &around[outer..]);
    let cut = |n: &&AxNode| n.rect[2] > 0 && n.rect[3] > 0 && !holds(n.rect, at);
    // The choices of a GTK 4 combo box are rows in a popup. Something around
    // the element is that very popup: it has its size, and is next to it.
    let popup = |n: &&&AxNode| {
        (0..2).all(|i| (n.rect[i + 2] - place[i + 2]).abs() <= 1 && (n.rect[i] - place[i]).abs() <= POPUP_SHADOW)
    };
    if let Some(i) = around.iter().rposition(|n| top.popup && popup(&n)) {
        let to = [
            at[0] + place[0] - around[i].rect[0],
            at[1] + place[1] - around[i].rect[1],
        ];
        let sure = holds(place, to) && !around[i..].iter().any(cut) && !in_the_way(around[i], path, false, at);
        return sure.then_some(to);
    }
    // What a menu or a combo box opens is a window of its own, though the app
    // has it inside what opened it.
    let opened = |n: &&AxNode| matches!(n.role.as_str(), "menuitem" | "combobox");
    let from = if el.role == "menuitem" && around.iter().any(opened) {
        let ends = [el.x - place[0], place[0] + place[2] - el.x - el.w];
        if !top.popup || !holds(place, at) || ends.iter().any(|d| !(0..=WINDOW_SLACK).contains(d)) {
            return None;
        }
        around[around.len() - 1]
    } else {
        let (own, there) = (centre(window.rect), centre(place));
        // GTK 4 apps may give their only window no name.
        let named = window.title.as_deref().unwrap_or("").trim();
        let same = (named == top.title.trim() || (named.is_empty() && top.alone))
            && (0..2).all(|i| (own[i] - there[i]).abs() <= WINDOW_SLACK);
        if !same || around.iter().any(cut) {
            return None;
        }
        window
    };
    (!in_the_way(from, path, false, at)).then_some(at)
}

fn names(n: &AxNode) -> (&Option<String>, &Option<String>) {
    (&n.title, &n.label)
}

/// Whether anything under `n` could take a click at `at` meant for the last of
/// `path`. What that is in does not count, nor, `inside` it, plain text, the
/// cells of a row and what has its very name.
fn in_the_way(n: &AxNode, path: &[&AxNode], inside: bool, at: [i64; 2]) -> bool {
    let el = path[path.len() - 1];
    n.children.iter().filter(|c| !c.hidden).any(|c| {
        if path.iter().any(|p| std::ptr::eq(*p, c)) {
            return in_the_way(c, path, std::ptr::eq(c, el), at);
        }
        let own = inside && (c.role == "cell" || names(c) == names(el));
        let takes = c.secure || c.dialog || c.role == "window" || (CONTROLS.contains(&c.role.as_str()) && !own);
        takes && holds(c.rect, at) || in_the_way(c, path, inside, at)
    })
}

/// A place in the app that says the words `find` looks for.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub element: AxElement,
    hidden: bool,
    /// The nearest thing around it that shows only a part of what it holds,
    /// this place not included: a list, a page.
    clip: Option<[i64; 4]>,
    /// How many places before it have the same names.
    nth: usize,
}

/// GTK 3 places what is out of sight at i32::MIN.
const FAR: i64 = 10_000_000;

impl Place {
    fn centre(&self) -> [i64; 2] {
        centre([self.element.x, self.element.y, self.element.w, self.element.h])
    }
    pub fn in_view(&self) -> bool {
        !self.hidden && self.clip.is_none()
    }
    /// A point to turn the wheel at, and how far this is from its middle.
    /// None where the app does not say, or where it is not scrolled away.
    pub fn off(&self) -> Option<(i64, i64, [i64; 2])> {
        let c = self.clip?;
        let (at, me) = (centre(c), self.centre());
        let off = std::array::from_fn(|i| {
            let half = c[i + 2] / 2;
            let d = me[i] - at[i];
            if d.abs() < half { 0 } else { d }
        });
        (off != [0, 0] && off.iter().all(|d| d.abs() < FAR)).then_some((at[0], at[1], off))
    }
    /// [`off`](Self::off) in one number: below or right is positive.
    pub fn away(&self) -> i64 {
        self.off().map_or(0, |(_, _, d)| d[0] + d[1])
    }
    /// The same place in a later look at the app.
    pub fn same(&self, other: &Place) -> bool {
        let names = |p: &Place| {
            (
                p.element.title.clone(),
                p.element.label.clone(),
                p.element.placeholder.clone(),
            )
        };
        self.element.role == other.element.role && self.nth == other.nth && names(self) == names(other)
    }
}

fn centre(r: [i64; 4]) -> [i64; 2] {
    [r[0].saturating_add(r[2] / 2), r[1].saturating_add(r[3] / 2)]
}

fn holds(r: [i64; 4], p: [i64; 2]) -> bool {
    (0..2).all(|i| p[i] >= r[i] && p[i] < r[i].saturating_add(r[i + 2]))
}

/// The places of the app that say `words`, in the app's own order, with those
/// scrolled out of sight. Under the table's rules: only the bound app, never a
/// secret field. A place says itself once: text inside a control that says the
/// same is not another one.
pub fn places(roots: &[AxNode], binding: TargetBinding, frame: [u32; 2], words: &str) -> Vec<Place> {
    fn fold(s: &str) -> String {
        s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
    }
    struct Look<'a> {
        binding: TargetBinding,
        want: &'a str,
        around: Vec<[i64; 4]>,
        out: Vec<Place>,
    }
    fn walk(n: &AxNode, l: &mut Look) {
        if n.secure || n.owner != Some(l.binding) {
            return; // the whole subtree
        }
        let role = n.role.as_str();
        let listed = CONTROLS.contains(&role) || CONTENT.contains(&role);
        let says = |s: &Option<String>| s.as_deref().is_some_and(|s| fold(s).contains(l.want));
        if listed && (says(&n.title) || says(&n.label) || says(&n.placeholder)) {
            let element = AxElement {
                role: n.role.clone(),
                title: n.title.clone(),
                label: n.label.clone(),
                placeholder: n.placeholder.clone(),
                id: n.id.clone(),
                x: n.rect[0],
                y: n.rect[1],
                w: n.rect[2],
                h: n.rect[3],
                ..Default::default()
            };
            let at = centre(n.rect);
            let mut place = Place {
                element,
                hidden: n.hidden,
                clip: l.around.iter().rev().find(|r| !holds(**r, at)).copied(),
                nth: 0,
            };
            place.nth = l
                .out
                .iter()
                .filter(|p| Place { nth: 0, ..(*p).clone() }.same(&place))
                .count();
            l.out.push(place);
            return;
        }
        let framed = n.rect[2] > 0 && n.rect[3] > 0 && n.rect.iter().all(|v| v.abs() < FAR);
        if framed {
            l.around.push(n.rect);
        }
        n.children.iter().for_each(|c| walk(c, l));
        if framed {
            l.around.pop();
        }
    }
    let want = fold(words);
    let mut l = Look {
        binding,
        want: &want,
        around: vec![[0, 0, i64::from(frame[0]), i64::from(frame[1])]],
        out: Vec::new(),
    };
    if !want.is_empty() {
        roots.iter().for_each(|r| walk(r, &mut l));
    }
    l.out
}

/// `client.state.frontmost_app`: the target's name when it is frontmost, else
/// None. Another app's name never leaves the client.
pub fn frontmost_for_wire(frontmost: Option<TargetBinding>, scope: &CaptureScope) -> Option<String> {
    match scope {
        CaptureScope::Private { binding, name, .. } if frontmost == Some(*binding) => Some(name.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(role: &str, title: &str, rect: [i64; 4], children: Vec<AxNode>) -> AxNode {
        AxNode {
            role: role.into(),
            title: (!title.is_empty()).then(|| title.into()),
            enabled: true,
            rect,
            children,
            ..Default::default()
        }
    }

    const FILES: [i64; 4] = [0, 0, 800, 600];
    const ON_TOP: (&str, [i64; 4], bool) = ("Files", FILES, false);

    /// Whether a click takes the element `name` of a window "Files" with
    /// `nodes` in it, `top` being the window on top in its middle.
    fn takes(nodes: Vec<AxNode>, name: &str, top: (&str, [i64; 4], bool)) -> bool {
        fn named<'a>(nodes: &'a [AxNode], name: &str) -> Option<&'a AxNode> {
            let is = |n: &&AxNode| n.title.as_deref() == Some(name);
            nodes
                .iter()
                .find(is)
                .or_else(|| nodes.iter().find_map(|n| named(&n.children, name)))
        }
        let el = named(&nodes, name).unwrap();
        let [x, y, w, h] = el.rect;
        let el = AxElement {
            role: el.role.clone(),
            title: el.title.clone(),
            x,
            y,
            w,
            h,
            ..Default::default()
        };
        let window = TopWindow {
            title: top.0.into(),
            popup: top.2,
            ..Default::default()
        };
        let roots = [part(
            "group",
            "app",
            [0; 4],
            vec![part("window", "Files", FILES, nodes)],
        )];
        takes_click(&roots, &el, [x + w / 2, y + h / 2], &window, top.1).is_some()
    }

    #[test]
    fn a_click_is_for_an_element_nothing_covers() {
        let row = || vec![part("row", "Report", [0, 100, 400, 40], vec![])];
        assert!(takes(row(), "Report", ON_TOP));
        // Another window of the app on top, as large or not, or a menu.
        assert!(!takes(row(), "Report", ("Delete it?", [100, 50, 200, 200], false)));
        assert!(!takes(row(), "Report", ("Delete it?", FILES, false)));
        assert!(!takes(row(), "Report", ("", [100, 50, 200, 200], true)));
        // A dialog, a control or a password field over it in the same window.
        let over = [150, 90, 100, 60];
        let secret = AxNode {
            secure: true,
            ..part("field", "", over, vec![])
        };
        let sheet = AxNode {
            dialog: true,
            ..part("group", "", over, vec![])
        };
        for other in [
            part("window", "", over, vec![]),
            part("button", "Delete", over, vec![]),
            secret,
            sheet,
        ] {
            assert!(
                !takes([row(), vec![other.clone()]].concat(), "Report", ON_TOP),
                "{other:?}"
            );
        }
        assert!(!takes([row(), row()].concat(), "Report", ON_TOP), "which one?");
        // Half scrolled out of its list.
        let list = |h: i64| vec![part("group", "", [0, 0, 400, h], row())];
        assert!(takes(list(140), "Report", ON_TOP) && !takes(list(110), "Report", ON_TOP));
    }

    /// As GNOME Tweaks has it: the popup's content counts from inside its shadow.
    #[test]
    fn a_choice_of_an_open_gtk_4_combo_box_is_clicked_where_it_is() {
        let row = |name: &str, y: i64| {
            part(
                "row",
                name,
                [473, y, 184, 37],
                vec![part("text", name, [473, y, 160, 19], vec![])],
            )
        };
        let page = |size: i64, over: Vec<AxNode>| {
            let list = part(
                "group",
                "",
                [467, 226, 196, 308],
                vec![row("Lower", 337), row("Minimize", 374)],
            );
            let popup = part("group", "", [467, 214, 198, size], [vec![list], over].concat());
            let now = part("row", "None", [510, 190, 38, 23], vec![]);
            vec![
                part("combobox", "Middle-Click", [58, 177, 528, 55], vec![now, popup]),
                part("row", "Minimize", [58, 360, 528, 55], vec![]),
            ]
        };
        let (at, place) = ([565, 392], [455, 202, 198, 322]);
        let pressed = |nodes: Vec<AxNode>, place: [i64; 4], popup: bool| {
            let el = AxElement {
                role: "row".into(),
                title: Some("Minimize".into()),
                x: 473,
                y: 374,
                w: 184,
                h: 37,
                ..Default::default()
            };
            let top = TopWindow {
                popup,
                ..Default::default()
            };
            takes_click(&[part("window", "Files", FILES, nodes)], &el, at, &top, place)
        };
        assert_eq!(pressed(page(322, vec![]), place, true), Some([553, 380]));
        assert_eq!(pressed(page(300, vec![]), place, true), None, "another popup");
        assert_eq!(
            pressed(page(322, vec![]), [380, 202, 198, 322], true),
            None,
            "too far off"
        );
        assert_eq!(pressed(page(322, vec![]), place, false), None, "another window");
        let over = part("button", "Delete", [500, 380, 80, 30], vec![]);
        assert_eq!(pressed(page(322, vec![over]), place, true), None);

        let own = |mut n: AxNode| {
            fn mark(n: &mut AxNode) {
                (n.owner, n.enabled) = (Some(APP), true);
                n.children.iter_mut().for_each(mark);
            }
            mark(&mut n);
            n
        };
        let (table, _) = element_table(
            &page(322, vec![]).into_iter().map(own).collect::<Vec<_>>(),
            APP,
            [800, 600],
        );
        let rows: Vec<_> = table
            .iter()
            .filter(|e| e.role == "row")
            .map(|e| (e.title.as_deref().unwrap(), e.layer.as_deref()))
            .collect();
        assert_eq!(
            rows,
            [
                ("Lower", Some("menu")),
                ("Minimize", Some("menu")),
                ("None", None),
                ("Minimize", None)
            ]
        );
    }

    #[test]
    fn a_window_without_a_name_is_known_when_the_app_has_no_other_there() {
        let row = part("row", "Report", [0, 100, 400, 40], vec![]);
        let el = AxElement {
            role: "row".into(),
            title: Some("Report".into()),
            y: 100,
            w: 400,
            h: 40,
            ..Default::default()
        };
        let roots = [part("window", "", FILES, vec![row])];
        for alone in [true, false] {
            let top = TopWindow {
                title: "Files".into(),
                alone,
                ..Default::default()
            };
            assert_eq!(takes_click(&roots, &el, [200, 120], &top, FILES).is_some(), alone);
        }
    }

    #[test]
    fn a_click_is_not_for_a_control_inside_the_element() {
        let with = |role: &str, name: &str, x: i64| {
            let inner = part(
                "group",
                "",
                [0, 100, 400, 40],
                vec![part(role, name, [x, 105, 60, 30], vec![])],
            );
            takes(
                vec![part("row", "Report", [0, 100, 400, 40], vec![inner])],
                "Report",
                ON_TOP,
            )
        };
        assert!(!with("button", "Delete", 170), "in its middle");
        assert!(!with("button", "", 170), "one that does not say what it is");
        assert!(with("button", "Delete", 340), "at its end");
        assert!(with("text", "Last week", 170), "a plain label");
        assert!(with("cell", "report.txt", 170), "a part of the row");
        assert!(with("button", "Report", 170), "the button of that name");
    }

    #[test]
    fn an_item_of_an_open_menu_is_in_the_menus_own_window() {
        let menu = || {
            let item = part("menuitem", "Save As", [2, 60, 200, 20], vec![]);
            vec![
                part("menuitem", "File", [0, 0, 40, 20], vec![item]),
                part("button", "Behind", [90, 60, 40, 20], vec![]),
            ]
        };
        let popup = ("", [0, 20, 204, 300], true);
        assert!(takes(menu(), "Save As", popup));
        assert!(!takes(menu(), "Save As", ON_TOP), "the menu has gone");
        assert!(!takes(menu(), "Save As", ("", [80, 40, 90, 90], true)), "another menu");
        assert!(takes(menu(), "File", ON_TOP) && !takes(menu(), "Behind", popup));
    }

    const APP: TargetBinding = TargetBinding {
        pid: 42,
        start_time: 1000,
    };
    const OTHER: TargetBinding = TargetBinding { pid: 7, start_time: 5 };
    const REUSED: TargetBinding = TargetBinding {
        pid: 42,
        start_time: 2000,
    };

    fn private() -> CaptureScope {
        CaptureScope::Private {
            display: 1,
            binding: APP,
            name: "FixtureApp".into(),
        }
    }

    struct Probe(Option<u64>);
    impl ProcessProbe for Probe {
        fn start_time(&self, _pid: u32) -> Option<u64> {
            self.0
        }
    }

    #[test]
    fn full_screen_is_the_default_scope_and_captures_the_display() {
        let plan = plan_capture(
            &CaptureScope::FullScreen { display: 1 },
            [0.0, 0.0, 1920.0, 1080.0],
            &[],
        )
        .unwrap();
        assert_eq!(
            plan,
            CapturePlan {
                region: [0.0, 0.0, 1920.0, 1080.0],
                keep: None,
                windows: None,
                hide: Vec::new(),
            }
        );
    }

    #[test]
    fn private_display_follows_the_top_window_of_the_bound_instance() {
        let display = |id, origin| DisplayInfo {
            id,
            origin,
            width_pt: 1280.0,
            height_pt: 800.0,
            scale: 1.0,
        };
        let displays = [display(1, [0.0, 0.0]), display(7, [-1280.0, -200.0])];
        let win = |owner, rect, on_screen| WindowInfo { owner, rect, on_screen };
        let primary = [50.0, 50.0, 800.0, 500.0];
        let windows = [
            win(OTHER, primary, true),
            win(REUSED, primary, true),
            win(APP, primary, false),
            win(APP, [10.0, -150.0, 100.0, 50.0], true), // gap between displays
            win(APP, [-320.0, 50.0, 400.0, 200.0], true),
            win(APP, primary, true),
        ];
        assert_eq!(private_display(APP, &displays, &windows), Some(7));
        assert_eq!(private_display(APP, &displays, &windows[..4]), None);
        let tie = win(APP, [-100.0, 10.0, 200.0, 50.0], true);
        assert_eq!(private_display(APP, &displays, &[tie]), Some(1));
    }

    #[test]
    fn private_mode_crops_to_the_target_and_fails_closed() {
        let win = |owner, rect, on_screen| WindowInfo { owner, rect, on_screen };
        let windows = [
            win(APP, [100.0, 100.0, 400.0, 300.0], true),
            win(APP, [600.0, 120.0, 100.0, 100.0], true),
            win(OTHER, [0.0, 0.0, 1920.0, 1080.0], true),
            win(REUSED, [50.0, 50.0, 10.0, 10.0], true),
            win(APP, [900.0, 900.0, 50.0, 50.0], false),
        ];
        let plan = plan_capture(&private(), [0.0, 0.0, 1920.0, 1080.0], &windows).unwrap();
        assert_eq!(plan.region, [92.0, 92.0, 616.0, 316.0]);
        assert_eq!(plan.windows, Some(2));
        assert_eq!(plan.keep.unwrap().len(), 2);
        // Only other apps' windows, or the target minimized: nothing at all.
        assert_eq!(
            plan_capture(&private(), [0.0, 0.0, 1920.0, 1080.0], &windows[2..]),
            Err(Refusal::NoTargetWindow)
        );
    }

    #[test]
    fn frame_guard_latches_on_a_foreign_frame_or_pid_reuse() {
        let alive = Probe(Some(1000));
        let mut g = FrameGuard::new(&private());
        assert!(g.allow(Some(APP), &alive));
        assert!(!g.allow(Some(OTHER), &alive));
        assert!(!g.allow(Some(APP), &alive), "stays stopped for good");
        let mut g = FrameGuard::new(&private());
        assert!(!g.allow(Some(APP), &Probe(Some(2000))), "pid reused");
        let mut g = FrameGuard::new(&private());
        assert!(!g.allow(None, &alive), "unknown owner");
        let mut g = FrameGuard::new(&CaptureScope::FullScreen { display: 1 });
        assert!(g.allow(None, &Probe(None)));
    }

    fn window(rect: [f64; 4], hidden: bool) -> Stacked {
        Stacked {
            rect,
            hidden,
            covers: vec![rect],
        }
    }

    fn area(rects: &[[f64; 4]]) -> f64 {
        rects.iter().map(|r| r[2] * r[3]).sum()
    }

    fn inside(rects: &[[f64; 4]], x: f64, y: f64) -> bool {
        rects
            .iter()
            .any(|r| x >= r[0] && x < r[0] + r[2] && y >= r[1] && y < r[1] + r[3])
    }

    #[test]
    fn a_hidden_window_on_top_is_hidden_whole() {
        let secret = [100.0, 100.0, 400.0, 300.0];
        let below = window([0.0, 0.0, 1000.0, 800.0], false);
        assert_eq!(hidden_parts(&[window(secret, true), below]), vec![secret]);
    }

    #[test]
    fn covered_parts_stay_visible_less_the_shadow_margin() {
        // A window over the right half.
        let secret = window([100.0, 100.0, 400.0, 300.0], true);
        let over = window([300.0, 0.0, 600.0, 800.0], false);
        let parts = hidden_parts(&[over.clone(), secret.clone()]);
        assert!(inside(&parts, 101.0, 101.0), "the uncovered left");
        assert!(inside(&parts, 320.0, 200.0), "under the cover's shadow margin");
        assert!(!inside(&parts, 333.0, 200.0), "under the cover itself");
        assert_eq!(area(&parts), (332.0 - 100.0) * 300.0, "no part twice");
        // A hole in the middle: four strips around it.
        let hole = window([150.0, 150.0, 164.0, 164.0], false);
        let parts = hidden_parts(&[hole, secret.clone()]);
        assert_eq!(parts.len(), 4);
        assert_eq!(area(&parts), 400.0 * 300.0 - 100.0 * 100.0);
        // Covered all over, margin included: nothing to paint.
        let all = window([0.0, 0.0, 1000.0, 800.0], false);
        assert_eq!(hidden_parts(&[all, secret.clone()]), Vec::<[f64; 4]>::new());
        // A window too small for the margin covers nothing.
        let small = window([200.0, 200.0, 60.0, 60.0], false);
        assert_eq!(hidden_parts(&[small, secret.clone()]), vec![secret.rect]);
        // A see-through window covers nothing; one below never does.
        let glass = Stacked {
            covers: Vec::new(),
            ..all_screen()
        };
        assert_eq!(hidden_parts(&[glass, secret.clone(), all_screen()]), vec![secret.rect]);
    }

    fn all_screen() -> Stacked {
        window([0.0, 0.0, 1000.0, 800.0], false)
    }

    #[test]
    fn apps_match_by_name_without_case_exe_or_spaces() {
        let hide = app_list(" KeePassXC, Proton Pass,;1password.exe,,");
        assert_eq!(hide, ["KeePassXC", "Proton Pass", "1password.exe"]);
        assert!(is_hidden_app(&["keepassxc"], &hide));
        assert!(is_hidden_app(&["something", "ProtonPass.EXE"], &hide));
        assert!(is_hidden_app(&["1Password"], &hide));
        assert!(!is_hidden_app(&["keepass"], &hide), "whole names only");
        assert!(!is_hidden_app::<&str>(&[], &hide));
        assert!(!is_hidden_app(&[""], &["  ".to_string()]));
        let defaults = app_list(DEFAULT_HIDDEN_APPS);
        for name in ["Bitwarden.exe", "kwalletmanager5", "KeePass.exe", "seahorse"] {
            assert!(is_hidden_app(&[name], &defaults), "{name}");
        }
        assert!(!is_hidden_app(&["firefox", "explorer.exe"], &defaults));
    }

    #[test]
    fn no_picture_when_the_windows_cannot_be_listed() {
        let hide = vec!["KeePassXC".to_string()];
        let mut filter = HideFilter::default();
        let mut grabbed = false;
        let err = filter
            .grab(
                &hide,
                || Err("gone".into()),
                || {
                    grabbed = true;
                    Ok(())
                },
            )
            .unwrap_err();
        assert!(err.starts_with(HIDE_FAILED) && err.contains("gone"), "{err}");
        assert!(!grabbed, "the screen is not even read");
        // The list failing after the read throws the picture away.
        let mut calls = 0;
        let list = || {
            calls += 1;
            if calls == 1 {
                Ok(Vec::new())
            } else {
                Err("late".to_string())
            }
        };
        assert!(filter.grab(&hide, list, || Ok(())).is_err());
        // Nothing to hide: the windows are never asked for.
        let out = filter.grab(&[], || panic!("listed"), || Ok(7)).unwrap();
        assert_eq!(out, (7, Vec::new()));
    }

    #[test]
    fn a_window_that_moved_is_hidden_where_it_was_and_where_it_is() {
        let hide = vec!["x".to_string()];
        let (a, b) = ([0.0, 0.0, 10.0, 10.0], [50.0, 0.0, 10.0, 10.0]);
        let mut filter = HideFilter::default();
        let mut calls = 0;
        let list = || {
            calls += 1;
            Ok(vec![window(if calls == 1 { a } else { b }, true)])
        };
        let (_, rects) = filter.grab(&hide, list, || Ok(())).unwrap();
        assert_eq!(rects, vec![a, b]);
        // Minimized just now: the next frames may still show it, a later one not.
        for _ in 0..3 {
            let (_, rects) = filter.grab(&hide, || Ok(Vec::new()), || Ok(())).unwrap();
            assert_eq!(rects, vec![a, b]);
        }
        std::thread::sleep(HIDE_LINGER);
        let (_, rects) = filter.grab(&hide, || Ok(Vec::new()), || Ok(())).unwrap();
        assert_eq!(rects, Vec::<[f64; 4]>::new());
    }

    fn node(role: &str, title: &str, owner: TargetBinding, rect: [i64; 4]) -> AxNode {
        AxNode {
            role: role.into(),
            title: Some(title.into()),
            enabled: true,
            owner: Some(owner),
            rect,
            ..Default::default()
        }
    }

    #[test]
    fn text_for_a_combo_box_goes_into_the_one_field_in_it() {
        let el = |role: &str, x: i64, w: i64| AxElement {
            role: role.into(),
            x,
            w,
            h: 20,
            ..Default::default()
        };
        let (combo, inside, outside) = (el("combobox", 100, 80), el("field", 104, 60), el("field", 150, 90));
        let table = [combo.clone(), inside.clone(), outside.clone()];
        assert_eq!(typed_in(&table, combo.clone()), inside);
        assert_eq!(typed_in(&table, outside.clone()), outside);
        let two = [combo.clone(), inside.clone(), inside];
        assert_eq!(typed_in(&two, combo.clone()), combo, "not certain which");
        assert_eq!(typed_in(&[combo.clone(), outside], combo.clone()), combo);
    }

    #[test]
    fn element_table_holds_only_the_target_and_skips_secure_fields() {
        let mut login = node("group", "login", APP, [0, 0, 400, 300]);
        let mut password = node("field", "Password", APP, [10, 50, 200, 20]);
        password.secure = true;
        password.children.push(node("text", "inner", APP, [12, 52, 10, 10]));
        let mut disabled = node("button", "Later", APP, [10, 10, 50, 20]);
        disabled.enabled = false;
        login.children = vec![
            node("text", "Welcome", APP, [10, 0, 80, 10]),
            password,
            node("button", "Sign in", APP, [100, 100, 60, 20]),
            disabled,
            node("field", "User", APP, [10, 20, 200, 20]),
            node("button", "Other app", OTHER, [10, 200, 60, 20]),
            node("button", "Offscreen", APP, [5000, 5000, 10, 10]),
            node("row", "Scrolled away", APP, [0, 0, 0, 0]),
        ];
        let (table, truncated) = element_table(&[login], APP, [400, 300]);
        let names: Vec<_> = table
            .iter()
            .map(|e| (e.n.unwrap(), e.title.clone().unwrap(), e.enabled))
            .collect();
        assert_eq!(
            names,
            vec![
                (1, "User".to_string(), None),
                (2, "Sign in".to_string(), None),
                (3, "Later".to_string(), Some(false)),
                (4, "Welcome".to_string(), None),
            ]
        );
        assert!(!truncated);
        let many: Vec<AxNode> = (0..200).map(|i| node("button", "b", APP, [i, 0, 1, 1])).collect();
        let (table, truncated) = element_table(&many, APP, [400, 300]);
        assert_eq!((table.len(), truncated), (MAX_ELEMENTS, true));
    }

    #[test]
    fn elements_in_a_dialog_carry_its_title_and_text() {
        let mut win = node("window", "Reports", APP, [0, 0, 400, 300]);
        let mut dialog = node("group", "Delete report", APP, [50, 50, 300, 200]);
        dialog.dialog = true;
        let mut pw = node("field", "Password", APP, [60, 100, 100, 20]);
        pw.secure = true;
        pw.children.push(node("text", "hunter2", APP, [60, 100, 10, 10]));
        dialog.children = vec![
            node("text", "Delete  \"Report 12\"?", APP, [60, 60, 200, 20]),
            node("text", "This cannot\nbe undone.", APP, [60, 80, 200, 20]),
            node("text", "Delete report", APP, [60, 90, 200, 5]), // the title again: once
            pw,
            node("text", "Other app", OTHER, [60, 120, 50, 10]),
            node("button", "OK", APP, [60, 150, 50, 20]),
        ];
        win.children = vec![node("button", "New", APP, [10, 10, 50, 20]), dialog];
        let (table, _) = element_table(&[win], APP, [400, 300]);
        let ok = table.iter().find(|e| e.title.as_deref() == Some("OK")).unwrap();
        let text = "Delete report Delete \"Report 12\"? This cannot be undone.";
        assert_eq!(ok.dialog.as_deref(), Some(text));
        assert_eq!((ok.n, ok.layer.as_deref()), (Some(1), Some("dialog")), "on top: first");
        let new = table.iter().find(|e| e.title.as_deref() == Some("New")).unwrap();
        assert_eq!((&new.dialog, &new.layer), (&None, &None), "outside the dialog");
        assert!(
            serde_json::to_value(new).unwrap().get("dialog").is_none(),
            "omitted outside"
        );
        assert_eq!(serde_json::to_value(ok).unwrap()["dialog"], text);
        let mut calculator = node("group", "Calculator", APP, [0, 0, 400, 300]);
        calculator.dialog = true;
        calculator.children = vec![node("button", "1", APP, [10, 10, 50, 20])];
        let (table, _) = element_table(&[calculator], APP, [400, 300]);
        assert_eq!(table[0].layer, None, "nothing is behind it");
    }

    #[test]
    fn dialog_text_is_capped_and_an_empty_inner_dialog_keeps_the_outer_one() {
        let mut outer = node("window", "Erase disk?", APP, [0, 0, 400, 300]);
        outer.dialog = true;
        let mut inner = node("group", "", APP, [0, 0, 400, 300]);
        inner.title = None;
        inner.dialog = true;
        inner.children = vec![node("button", "Erase", APP, [10, 10, 50, 20])];
        outer.children = vec![inner];
        let (table, _) = element_table(&[outer], APP, [400, 300]);
        assert_eq!(table[0].dialog.as_deref(), Some("Erase disk?"));
        let mut long = node("window", &"x".repeat(500), APP, [0, 0, 400, 300]);
        long.dialog = true;
        assert_eq!(dialog_text(&long, APP).chars().count(), DIALOG_LIMIT);
    }

    #[test]
    fn other_apps_names_never_reach_the_wire() {
        assert_eq!(frontmost_for_wire(Some(APP), &private()), Some("FixtureApp".into()));
        assert_eq!(frontmost_for_wire(Some(OTHER), &private()), None);
        assert_eq!(
            frontmost_for_wire(Some(OTHER), &CaptureScope::FullScreen { display: 1 }),
            None
        );
    }
}
