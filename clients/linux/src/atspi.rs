//! AT-SPI accessibles to the core's normalized nodes, and the walk over one
//! application's tree.
//!
//! The walk is pure over [`Source`]: the real source talks D-Bus
//! (`atspi_dbus`, Linux only), tests use a scripted one. Rules it keeps:
//!
//! - Only the application whose D-Bus connection pid is the bound target
//!   (and whose /proc start time matches) is walked. Other applications'
//!   trees are never read: for them only the pid of the connection is asked.
//! - Password text is never read: no Text call is made on it, and nothing
//!   under it is walked or listed.
//! - Hidden subtrees (no SHOWING state) are skipped, and the walk is capped.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use fallingfast_client_core::backend::TopWindow;
use fallingfast_client_core::privacy::{AxNode, ProcessProbe, TargetBinding};

/// AT-SPI role name (Accessible.GetRoleName) to a normalized role. The second
/// value is true for protected text, which is never listed.
pub fn role(name: &str) -> (&'static str, bool) {
    match name {
        "password text" => ("field", true),
        "push button" | "toggle button" | "button" | "button menu" | "push button menu" => ("button", false),
        "switch" => ("checkbox", false),
        // GTK 4 has names of its own, ARIA's ("text box", "option").
        "text" | "entry" | "editbar" | "text box" | "search box" => ("field", false),
        "terminal" => ("terminal", false), // not a text field for the focus floor: Return runs a command
        "link" => ("link", false),
        "page tab" | "tab" => ("tab", false),
        "menu item" | "check menu item" | "radio menu item" | "menu item checkbox" | "menu item radio" => {
            ("menuitem", false)
        }
        "table cell" | "grid cell" | "cell" => ("cell", false),
        "list item" | "table row" | "tree item" | "row" | "option" => ("row", false),
        "check box" | "checkbox" => ("checkbox", false),
        "radio button" | "radio" => ("radio", false),
        "combo box" => ("combobox", false),
        "slider" | "spin button" => ("slider", false),
        "label" | "static" | "paragraph" | "heading" | "caption" => ("text", false),
        "image" | "icon" => ("image", false),
        "frame" | "window" | "dialog" => ("window", false),
        _ => ("group", false),
    }
}

/// ATSPI_ROLE_PASSWORD_TEXT in AtspiRole (the numeric role, checked as well
/// as the name so a translated role name can not hide a password field).
pub const ROLE_PASSWORD_TEXT: u32 = 40;

/// AtspiRole values of a dialog, an alert and a file chooser: containers
/// whose title and text are the context of the buttons in them (checked as
/// well as the role names, which can be translated).
pub const ROLE_ALERT: u32 = 2;
pub const ROLE_DIALOG: u32 = 16;
pub const ROLE_FILE_CHOOSER: u32 = 19;

/// A dialog, alert or file chooser, by numeric role or role name. Web
/// dialogs (role="dialog", role="alertdialog") map to these in browsers.
pub fn is_dialog(role: u32, role_name: &str) -> bool {
    matches!(role, ROLE_ALERT | ROLE_DIALOG | ROLE_FILE_CHOOSER) || is_dialog_name(role_name)
}

fn is_dialog_name(role_name: &str) -> bool {
    matches!(role_name, "dialog" | "alert" | "file chooser")
}

/// AtspiStateType bits used here.
pub mod state {
    pub const CHECKED: u32 = 4;
    pub const ENABLED: u32 = 8;
    pub const FOCUSED: u32 = 12;
    pub const MULTI_LINE: u32 = 17;
    pub const SENSITIVE: u32 = 24;
    pub const SELECTED: u32 = 23;
    pub const SHOWING: u32 = 25;
    pub const SINGLE_LINE: u32 = 26;
    pub const VISIBLE: u32 = 30;
    pub const INDETERMINATE: u32 = 32;
    pub const CHECKABLE: u32 = 41;
}

/// What a control that can be on or off shows, in the words the browser
/// extension uses too, so "turn it on" needs no look when it is on already.
/// None for everything else: a plain button says nothing.
pub fn shown_state(role_name: &str, states: &[u32]) -> Option<&'static str> {
    let has = |bit| has_state(states, bit);
    match role_name {
        "page tab" | "tab" => has(state::SELECTED).then_some("selected"),
        "check box" | "checkbox" | "radio button" | "radio" | "switch" | "toggle button" | "check menu item"
        | "radio menu item" | "menu item checkbox" | "menu item radio" => {
            Some(on_or_off(has(state::CHECKED), has(state::INDETERMINATE)))
        }
        _ if has(state::CHECKABLE) => Some(on_or_off(has(state::CHECKED), has(state::INDETERMINATE))),
        _ => None,
    }
}

fn on_or_off(on: bool, partly: bool) -> &'static str {
    match (partly, on) {
        (true, _) => "partly checked",
        (_, true) => "checked",
        _ => "not checked",
    }
}

/// Whether `bit` is set in an AT-SPI state set (`au`, 32 states per word).
pub fn has_state(states: &[u32], bit: u32) -> bool {
    states
        .get((bit / 32) as usize)
        .is_some_and(|w| w & (1 << (bit % 32)) != 0)
}

#[derive(Debug, Clone, Default)]
pub struct Accessible {
    pub role_name: String,
    pub name: String,
    pub description: String,
    /// Text interface contents, or whether a control is on (`shown_state`);
    /// never read for protected text.
    pub text: Option<String>,
    /// STATE_ENABLED / STATE_SENSITIVE.
    pub enabled: bool,
    /// Component.GetExtents mapped to frame pixels by the backend.
    pub rect: [i64; 4],
    /// Not SHOWING: scrolled away, or in a tab that is not in front.
    pub hidden: bool,
    /// A dialog, alert or file chooser by its numeric role (`is_dialog`);
    /// the role name is checked in `to_ax` too.
    pub dialog: bool,
    pub placeholder: Option<String>,
    /// The app says this text field holds one line (and not that it holds several).
    pub single_line: bool,
    pub children: Vec<Accessible>,
}

/// Every accessible of one application shares its process, so the backend
/// passes the application's binding (D-Bus connection pid plus /proc start
/// time); the tree of any other application is never walked.
pub fn to_ax(a: &Accessible, app: TargetBinding) -> AxNode {
    let (role, secure) = role(&a.role_name);
    AxNode {
        role: role.to_string(),
        title: some(&a.name),
        label: some(&a.description),
        placeholder: if secure { None } else { a.placeholder.clone() },
        id: None,
        value: if secure { None } else { a.text.clone() },
        enabled: a.enabled,
        secure,
        owner: Some(app),
        rect: a.rect,
        dialog: !secure && (a.dialog || is_dialog_name(&a.role_name)),
        single_line: !secure && role == "field" && a.single_line,
        hidden: a.hidden,
        children: if secure {
            Vec::new()
        } else {
            a.children.iter().map(|c| to_ax(c, app)).collect()
        },
    }
}

fn some(s: &str) -> Option<String> {
    (!s.trim().is_empty()).then(|| s.to_string())
}

// ------------------------------------------------------------------ the walk

/// An accessible object: D-Bus unique name of its application plus object path.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct ObjRef {
    pub bus: String,
    pub path: String,
}

/// What one Accessible call batch returns for a node.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NodeInfo {
    pub role: u32,
    pub role_name: String,
    pub name: String,
    pub description: String,
    pub states: Vec<u32>,
    pub interfaces: Vec<String>,
    /// Component.GetExtents, when it has Component (see `window_coords`).
    pub extents: Option<[i32; 4]>,
}

impl NodeInfo {
    pub fn secure(&self) -> bool {
        self.role == ROLE_PASSWORD_TEXT || role(&self.role_name).1
    }
    pub fn has(&self, iface: &str) -> bool {
        self.interfaces
            .iter()
            .any(|i| i == iface || i.rsplit('.').next() == Some(iface))
    }
}

/// A cell of a spreadsheet that is in view.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SheetCell {
    /// `B7`.
    pub name: String,
    pub text: String,
    /// The one the keys go to.
    pub current: bool,
    pub obj: ObjRef,
    /// Its place as `NodeInfo::extents` has it. Only of the first in a row.
    pub extents: Option<[i32; 4]>,
}

/// The letters and the number of a cell's name, both counted from 0.
pub fn cell_at(name: &str) -> Option<(i32, i32)> {
    let digits = name.find(|c: char| c.is_ascii_digit())?;
    let (letters, number) = name.split_at(digits);
    if !(1..=3).contains(&letters.len()) || !letters.bytes().all(|b| b.is_ascii_uppercase()) {
        return None;
    }
    let column = letters.bytes().fold(0, |n, b| n * 26 + i32::from(b - b'A') + 1);
    Some((number.parse::<i32>().ok().filter(|n| *n > 0)? - 1, column - 1))
}

/// The most characters of a cell, and of a row, that are listed.
const CELL_TEXT: usize = 40;
const ROW_TEXT: usize = 190;

/// `7: A Pen | B 3`: a row in one element, a third of the length of one each.
fn row_text(row: &[SheetCell]) -> String {
    let number = |c: &SheetCell| c.name.trim_start_matches(|c: char| !c.is_ascii_digit()).to_string();
    let one = |c: &SheetCell| {
        let column = c.name.trim_end_matches(|c: char| c.is_ascii_digit());
        let mut text: String = c.text.split_whitespace().collect::<Vec<_>>().join(" ");
        if text.chars().count() > CELL_TEXT {
            text = text.chars().take(CELL_TEXT).chain("...".chars()).collect();
        }
        match (c.current, text.is_empty()) {
            (true, true) => format!("{column} (current cell, empty)"),
            (true, false) => format!("{column} (current cell) {text}"),
            _ => format!("{column} {text}"),
        }
    };
    let mut out = format!("{}:", row.first().map(number).unwrap_or_default());
    for (i, cell) in row.iter().enumerate() {
        let next = format!("{}{}", if i == 0 { " " } else { " | " }, one(cell));
        if out.chars().count() + next.chars().count() > ROW_TEXT {
            out.push_str(" | more");
            break;
        }
        out.push_str(&next);
    }
    out
}

/// The D-Bus side of AT-SPI. The walk calls `text` only for nodes that are
/// not password text.
pub trait Source {
    /// Extents count from the corner of the element's own window, not from
    /// the screen's (Wayland, where an app does not know where it is).
    fn window_coords(&self) -> bool {
        false
    }
    /// The shown windows of a process, topmost first. Empty where the desktop
    /// does not say.
    fn stack(&mut self, _pid: u32) -> Vec<TopWindow> {
        Vec::new()
    }
    /// Applications registered with the AT-SPI registry (their root objects).
    fn apps(&mut self) -> Result<Vec<ObjRef>, String>;
    /// Unix pid of the D-Bus connection that owns `bus`.
    fn pid(&mut self, bus: &str) -> Option<u32>;
    fn info(&mut self, obj: &ObjRef) -> Result<NodeInfo, String>;
    fn children(&mut self, obj: &ObjRef) -> Result<Vec<ObjRef>, String>;
    /// The rows of a spreadsheet in view: its filled cells and the current
    /// one. None for any other table. LibreOffice has two billion cells, and
    /// answers nothing to who asks for its children.
    fn sheet(&mut self, _obj: &ObjRef) -> Option<Vec<Vec<SheetCell>>> {
        None
    }
    /// Text interface contents, at most `max` characters.
    fn text(&mut self, obj: &ObjRef, max: i32) -> Option<String>;
    /// The hint shown in an empty field ("Card number"): often its only name.
    fn placeholder(&mut self, obj: &ObjRef) -> Option<String>;
    /// Application name (the root accessible's Name), for `--private`.
    fn app_name(&mut self, app: &ObjRef) -> Option<String> {
        self.info(app).ok().map(|i| i.name)
    }
    /// Action.DoAction on the first action named in `preferred`. An element
    /// with none of them is refused: action 0 could be anything.
    fn do_action(&mut self, obj: &ObjRef, preferred: &[&str]) -> Result<(), String>;
    /// Whether the app may answer nothing any more once `do_action` has opened
    /// a dialog. GTK 3 apps run many dialogs inside the call that opens them.
    fn stalls(&mut self, _obj: &ObjRef) -> bool {
        false
    }
    fn grab_focus(&mut self, obj: &ObjRef) -> Result<(), String>;
    /// Questions an app has left unanswered so far.
    fn unanswered(&self) -> u32 {
        0
    }
    /// Whether any of these has the SHOWING state.
    fn shows(&mut self, all: &[ObjRef]) -> bool;
    /// Component.ScrollTo, else the focus where that is allowed: GTK 3
    /// scrolls to what has it. `cannot_scroll_to` when it stays out of sight.
    fn show(&mut self, obj: &ObjRef, focus: bool) -> Result<(), String>;
    /// Put text in a field: instead of all that is there with `over`, else
    /// instead of what is selected, else at the caret (the end when there is none).
    fn insert_text(&mut self, obj: &ObjRef, text: &str, over: bool) -> Result<(), String>;
    /// Take out all that a field has after its first `keep` characters.
    fn cut_text(&mut self, obj: &ObjRef, keep: i32) -> Result<(), String>;
    /// `Accessibility::wants_keys`.
    fn wants_keys(&mut self, _obj: &ObjRef) -> bool {
        false
    }
}

pub const MAX_NODES: usize = 3000;
pub const MAX_DEPTH: usize = 48;
pub const MAX_TEXT: i32 = 500;
/// The longest one walk goes on; what was read by then is what there is.
/// `MAX_NODES` of an app that answers take about a second.
pub const WALK_TIME: Duration = Duration::from_secs(5);
/// Unanswered questions after which a walk ends: the app is frozen.
const MAX_UNANSWERED: u32 = 3;
/// Objects asked at once whether they show.
const SHOWS_AT_ONCE: usize = 32;
/// Actions tried in order for `press #N`. Qt opens menus with `ShowMenu`.
pub const PRESS_ACTIONS: [&str; 7] = ["click", "press", "activate", "jump", "open", "showmenu", "toggle"];

/// Index of the first `preferred` action of an element with `count`
/// actions, matched on each action's untranslated name (Action.GetName).
/// GetActions and GetLocalizedName give the desktop language's name
/// ("Klicken" in German, "clicar" in Portuguese), which never matches the
/// English list. `untranslated(i)` is None when GetName fails; that index
/// then falls back to its name from GetActions, `localized[i]`.
pub fn press_action_index(
    count: usize,
    localized: &[String],
    mut untranslated: impl FnMut(i32) -> Option<String>,
    preferred: &[&str],
) -> Option<i32> {
    let names: Vec<String> = (0..count)
        .map(|i| {
            untranslated(i as i32)
                .or_else(|| localized.get(i).cloned())
                .unwrap_or_default()
                .to_lowercase()
        })
        .collect();
    preferred
        .iter()
        .find_map(|p| names.iter().position(|n| n == p))
        .map(|i| i as i32)
}

/// One listed element and the object it came from (for acting on it).
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub role: String,
    pub title: Option<String>,
    pub label: Option<String>,
    pub rect: [i64; 4],
    pub obj: ObjRef,
    /// What is in a field with one line of text that has the focus in a dialog.
    pub name: Option<String>,
}

/// Screen extents to pixels of a frame that shows `region` at `frame` size.
pub fn to_frame(e: [i32; 4], region: [f64; 4], frame: [u32; 2]) -> [i64; 4] {
    let sx = frame[0] as f64 / region[2];
    let sy = frame[1] as f64 / region[3];
    [
        ((e[0] as f64 - region[0]) * sx).round() as i64,
        ((e[1] as f64 - region[1]) * sy).round() as i64,
        (e[2] as f64 * sx).round() as i64,
        (e[3] as f64 * sy).round() as i64,
    ]
}

/// The bound target's application roots: only connections whose pid is the
/// target and whose process start time still matches.
pub fn target_apps(
    src: &mut dyn Source,
    target: TargetBinding,
    probe: &dyn ProcessProbe,
) -> Result<Vec<ObjRef>, String> {
    let mut out = Vec::new();
    for app in src.apps()? {
        if src.pid(&app.bus) == Some(target.pid) && probe.start_time(target.pid) == Some(target.start_time) {
            out.push(app);
        }
    }
    Ok(out)
}

struct Walk<'a> {
    src: &'a mut dyn Source,
    target: TargetBinding,
    probe: &'a dyn ProcessProbe,
    /// Every bus name met so far, and whether it is the target's.
    buses: HashMap<String, bool>,
    region: [f64; 4],
    frame: [u32; 2],
    /// With what is out of sight.
    whole: bool,
    nodes: usize,
    /// How many dialogs what is read now is in.
    dialogs: usize,
    listed: Vec<Listed>,
    /// When the walk ends, and `Source::unanswered` as it began.
    until: Instant,
    unanswered: u32,
    /// It ended before it had read everything.
    cut: bool,
}

impl Walk<'_> {
    /// Whether to ask no more: out of time, or the app no longer answers.
    fn over(&mut self) -> bool {
        self.cut |= Instant::now() >= self.until || self.src.unanswered() - self.unanswered >= MAX_UNANSWERED;
        self.cut
    }

    /// A child can live on another connection (an embedded plug, a
    /// misbehaving toolkit): it is walked only when that connection's pid
    /// is the target too.
    fn owned_by_target(&mut self, bus: &str) -> bool {
        if let Some(ok) = self.buses.get(bus) {
            return *ok;
        }
        let ok = self.src.pid(bus) == Some(self.target.pid)
            && self.probe.start_time(self.target.pid) == Some(self.target.start_time);
        self.buses.insert(bus.to_string(), ok);
        ok
    }

    /// In the frame, or somewhere the app does not say.
    fn may_show(&self, info: &NodeInfo) -> bool {
        info.extents.is_some_and(|e| {
            if e[0] == i32::MIN {
                return e[2] > 0 && e[3] > 0;
            }
            let r = to_frame(e, self.region, self.frame);
            (0..2).all(|i| r[i + 2] > 0 && r[i] < i64::from(self.frame[i]) && r[i].saturating_add(r[i + 2]) > 0)
        })
    }

    /// Leave out each window that another one of the app covers whole: two
    /// documents, one behind the other, have the same controls at the same
    /// places, and only those of the one in front are in the picture.
    fn uncovered(&mut self, windows: &mut Vec<ObjRef>) {
        let stack = self.src.stack(self.target.pid);
        if stack.len() < 2 {
            return;
        }
        let names: Vec<String> = windows
            .iter()
            .map(|w| self.src.info(w).map(|i| i.name).unwrap_or_default())
            .collect();
        let mut name = names.iter();
        windows.retain(|_| name.next().is_none_or(|n| !covered(&stack, n, &names)));
    }

    /// `parent`: the role name of what it is in.
    fn node(&mut self, obj: &ObjRef, depth: usize, parent: &str) -> Option<Accessible> {
        if depth > MAX_DEPTH || self.nodes >= MAX_NODES || self.over() {
            return None;
        }
        self.nodes += 1;
        let mut info = self.src.info(obj).ok()?;
        // GTK 3 calls what opens a menu "menu" too ("File" in a menu bar).
        let said = info.role_name.clone();
        if info.role_name == "menu" && matches!(parent, "menu bar" | "menu") {
            info.role_name = "menu item".into();
        }
        // LibreOffice has the menu bar it draws itself too, of no height.
        if info.role_name == "menu bar" && info.extents.is_some_and(|e| e[3] <= 0) {
            return None;
        }
        // The application root has no SHOWING state; below it, hidden
        // subtrees (other tabs, closed menus) are skipped.
        let mut hidden = depth > 0 && !has_state(&info.states, state::SHOWING);
        if hidden && !info.secure() && has_state(&info.states, state::VISIBLE) && self.may_show(&info) {
            // GTK 3 says so of the whole area around a list once that is
            // scrolled, but not of the rows in it that show.
            let kids = self.src.children(obj).unwrap_or_default();
            hidden = !kids
                .chunks(SHOWS_AT_ONCE)
                .any(|some| !self.over() && self.src.shows(some));
        }
        if hidden && !self.whole {
            return None;
        }
        let secure = info.secure();
        let rect = info
            .extents
            .map(|e| to_frame(e, self.region, self.frame))
            .unwrap_or([0, 0, 0, 0]);
        let role_name = if secure {
            "password text".to_string()
        } else {
            info.role_name.clone()
        };
        let (norm, _) = role(&role_name);
        // Password text: no Text call, no children, never listed.
        let text = if !secure && matches!(norm, "field" | "terminal") && info.has("Text") {
            self.src.text(obj, MAX_TEXT)
        } else if secure {
            None
        } else {
            shown_state(&info.role_name, &info.states).map(str::to_string)
        };
        let field = !secure && norm == "field";
        let placeholder = if field { self.src.placeholder(obj) } else { None };
        let enabled = has_state(&info.states, state::ENABLED) || has_state(&info.states, state::SENSITIVE);
        let mut a = Accessible {
            role_name,
            name: info.name.clone(),
            description: info.description.clone(),
            text,
            enabled,
            rect,
            hidden,
            dialog: !secure && is_dialog(info.role, &info.role_name),
            placeholder: placeholder.as_deref().and_then(some),
            single_line: field
                && has_state(&info.states, state::SINGLE_LINE)
                && !has_state(&info.states, state::MULTI_LINE),
            children: Vec::new(),
        };
        if secure {
            return Some(a);
        }
        let at = self.listed.len();
        let one_line = |t: &String| !t.is_empty() && !t.contains('\n');
        let name = a.text.clone().filter(one_line).filter(|_| {
            field
                && self.dialogs > 0
                && has_state(&info.states, state::FOCUSED)
                && !has_state(&info.states, state::MULTI_LINE)
        });
        self.listed.push(Listed {
            role: norm.to_string(),
            title: some(&a.name),
            label: some(&a.description),
            rect,
            obj: obj.clone(),
            name,
        });
        let sheet = (info.role_name == "table" && info.has("Table"))
            .then(|| self.src.sheet(obj))
            .flatten();
        for row in sheet.iter().flatten().filter(|row| !row.is_empty()) {
            let (name, first) = (row_text(row), &row[0]);
            let rect = first.extents.map_or(NOWHERE, |e| to_frame(e, self.region, self.frame));
            self.listed.push(Listed {
                role: "row".into(),
                title: some(&name),
                label: None,
                rect,
                obj: first.obj.clone(),
                name: None,
            });
            a.children.push(Accessible {
                role_name: "table row".into(),
                name,
                enabled: true,
                rect,
                ..Default::default()
            });
        }
        if sheet.is_some() {
            return Some(a);
        }
        let mut children = self.src.children(obj).unwrap_or_default();
        children.retain(|c| c.bus == obj.bus || self.owned_by_target(&c.bus));
        if depth == 0 && children.len() > 1 {
            self.uncovered(&mut children);
        }
        self.dialogs += usize::from(a.dialog);
        for child in children {
            if let Some(c) = self.node(&child, depth + 1, &said) {
                a.children.push(c);
            }
        }
        self.dialogs -= usize::from(a.dialog);
        if some(&a.name).or(some(&a.description)).is_none() && NAMED_BY_TEXT.contains(&norm) {
            a.name = written(&a.children);
            self.listed[at].title = some(&a.name);
        }
        // GTK 4 puts the button that opens a menu in another one that takes no press.
        let same = |c: &Accessible| role(&c.role_name).0 == "button" && c.name == a.name && c.rect == a.rect;
        if norm == "button" && a.children.iter().any(same) {
            a.role_name = "panel".into();
            self.listed[at].role = "group".into();
        }
        Some(a)
    }
}

/// Whether the window called `name` is behind another of the app's `windows`,
/// and no part of it shows. No where two have the name: it could be either.
fn covered(stack: &[TopWindow], name: &str, windows: &[String]) -> bool {
    let is = |w: &TopWindow, name: &str| w.title.trim() == name.trim();
    let mut called = (0..stack.len()).filter(|i| is(&stack[*i], name));
    let (Some(at), None) = (called.next(), called.next()) else {
        return false;
    };
    let [x, y, w, h] = stack[at].rect;
    // One the app does not list by itself may be inside the one it covers.
    let listed = |over: &TopWindow| windows.iter().any(|n| !n.trim().is_empty() && is(over, n));
    stack[..at].iter().any(|over| {
        let [left, top, wide, high] = over.rect;
        !over.popup && listed(over) && left <= x && top <= y && x + w <= left + wide && y + h <= top + high
    })
}

/// Controls that are called what is written on them where the app gives them
/// no name: rows of settings, items of GTK 4 menus.
const NAMED_BY_TEXT: [&str; 7] = ["button", "menuitem", "row", "cell", "checkbox", "radio", "tab"];
/// Texts that make such a name.
const NAME_TEXTS: usize = 3;

/// What is written in `nodes`, but not on the controls among them.
fn written(nodes: &[Accessible]) -> String {
    fn collect<'a>(nodes: &'a [Accessible], out: &mut Vec<&'a str>) {
        for n in nodes.iter().filter(|n| !n.hidden) {
            match role(&n.role_name) {
                ("text", false) => out.extend(Some(n.name.trim()).filter(|t| !t.is_empty())),
                ("group" | "image", false) => collect(&n.children, out),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    collect(nodes, &mut out);
    out.truncate(NAME_TEXTS);
    out.join(" ")
}

/// Walk the target's applications into nodes (rects in frame pixels), and
/// the objects behind every listable node.
pub fn read_tree(
    src: &mut dyn Source,
    target: TargetBinding,
    probe: &dyn ProcessProbe,
    region: [f64; 4],
    frame: [u32; 2],
    whole: bool,
) -> Result<(Vec<AxNode>, Vec<Listed>), String> {
    read_tree_within(src, target, probe, region, frame, whole, WALK_TIME)
}

fn read_tree_within(
    src: &mut dyn Source,
    target: TargetBinding,
    probe: &dyn ProcessProbe,
    region: [f64; 4],
    frame: [u32; 2],
    whole: bool,
    time: Duration,
) -> Result<(Vec<AxNode>, Vec<Listed>), String> {
    let apps = target_apps(src, target, probe)?;
    let buses = apps.iter().map(|a| (a.bus.clone(), true)).collect();
    let mut w = Walk {
        until: Instant::now() + time,
        unanswered: src.unanswered(),
        cut: false,
        src,
        target,
        probe,
        buses,
        region,
        frame,
        whole,
        nodes: 0,
        dialogs: 0,
        listed: Vec::new(),
    };
    let mut roots: Vec<Accessible> = apps.iter().filter_map(|app| w.node(app, 0, "")).collect();
    let (mut listed, cut) = (w.listed, w.cut);
    // Window coordinates place an element only when the frame is that window:
    // one window, the frame's size. Otherwise no element has a place, and after
    // a walk that was cut short no one knows that there is no other window.
    if w.src.window_coords() && (cut || !fills(&roots, frame)) {
        roots.iter_mut().for_each(unplace);
        listed.iter_mut().for_each(|l| l.rect = NOWHERE);
    }
    Ok((roots.iter().map(|a| to_ax(a, target)).collect(), listed))
}

/// Outside every frame, so the element table leaves the element out.
const NOWHERE: [i64; 4] = [-1, -1, 0, 0];

/// The applications show one window and it covers the frame exactly.
fn fills(roots: &[Accessible], frame: [u32; 2]) -> bool {
    let mut windows = roots.iter().flat_map(|app| &app.children);
    let want = [0, 0, i64::from(frame[0]), i64::from(frame[1])];
    windows
        .next()
        .is_some_and(|w| w.rect.iter().zip(want).all(|(a, b)| (a - b).abs() <= 2))
        && windows.next().is_none()
}

fn unplace(a: &mut Accessible) {
    a.rect = NOWHERE;
    a.children.iter_mut().for_each(unplace);
}

/// The listed object an element of the table refers to (same role, title,
/// label and rect as the last walk saw).
pub fn find<'a>(
    listed: &'a [Listed],
    role: &str,
    title: Option<&String>,
    label: Option<&String>,
    rect: [i64; 4],
) -> Option<&'a Listed> {
    listed
        .iter()
        .find(|l| l.role == role && l.title.as_ref() == title && l.label.as_ref() == label && l.rect == rect)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use fallingfast_client_core::privacy::element_table;
    use std::collections::{HashMap, HashSet};

    #[test]
    fn a_press_is_found_whatever_the_desktop_language() {
        // #1142: GTK under LANG=de_DE names a button's action "Klicken" in
        // GetActions; GetName(0) still says "click".
        let localized = vec!["Klicken".to_string()];
        let untranslated = |i: i32| (i == 0).then(|| "click".to_string());
        assert_eq!(press_action_index(1, &localized, untranslated, &PRESS_ACTIONS), Some(0));

        // A check box under pt_BR: "alternar" is "toggle", and the
        // preferred order still holds across indexes.
        let localized = vec!["alternar".to_string(), "clicar".to_string()];
        let names = ["toggle", "click"];
        let untranslated = |i: i32| names.get(i as usize).map(|n| n.to_string());
        assert_eq!(press_action_index(2, &localized, untranslated, &PRESS_ACTIONS), Some(1));
    }

    #[test]
    fn an_unknown_action_is_never_pressed_in_any_language() {
        // "Löschen" is "delete": no press-like name, so nothing is chosen,
        // even though it is action 0.
        let localized = vec!["Löschen".to_string()];
        let untranslated = |_: i32| Some("delete".to_string());
        assert_eq!(press_action_index(1, &localized, untranslated, &PRESS_ACTIONS), None);
        assert_eq!(press_action_index(0, &[], |_: i32| None, &PRESS_ACTIONS), None);
    }

    #[test]
    fn a_failed_get_name_falls_back_to_the_listed_name() {
        // An English desktop's listed names are the untranslated ones.
        let localized = vec!["expand".to_string(), "Press".to_string()];
        assert_eq!(
            press_action_index(2, &localized, |_: i32| None, &PRESS_ACTIONS),
            Some(1)
        );
    }

    #[test]
    fn a_terminal_is_not_a_text_field() {
        // The brain treats "field" as a text field that keeps focus; Return
        // in a terminal runs a command, so it gets its own role.
        assert_eq!(role("terminal"), ("terminal", false));
        assert_eq!(role("entry"), ("field", false));
    }

    #[test]
    fn protected_text_is_never_listed() {
        let app = TargetBinding { pid: 3, start_time: 4 };
        let acc = |role: &str, name: &str, rect| Accessible {
            role_name: role.into(),
            name: name.into(),
            enabled: true,
            rect,
            ..Default::default()
        };
        let mut pw = acc("password text", "Password", [0, 30, 100, 20]);
        pw.text = Some("secret".into());
        let mut win = acc("frame", "Login", [0, 0, 300, 200]);
        win.children = vec![
            acc("entry", "User", [0, 0, 100, 20]),
            pw,
            acc("push button", "Log in", [0, 60, 80, 20]),
        ];
        let node = to_ax(&win, app);
        assert!(node.children[1].secure && node.children[1].value.is_none());
        let (table, _) = element_table(&[node], app, [300, 200]);
        let names: Vec<_> = table.iter().map(|e| e.title.clone().unwrap()).collect();
        assert_eq!(names, ["User", "Log in"]);
        assert_eq!(role("spin button"), ("slider", false));
        assert_eq!(role("unknown thing"), ("group", false));
    }

    #[test]
    fn a_button_in_a_dialog_or_alert_carries_its_text() {
        let app = TargetBinding { pid: 3, start_time: 4 };
        let acc = |role: &str, name: &str, rect| Accessible {
            role_name: role.into(),
            name: name.into(),
            enabled: true,
            rect,
            ..Default::default()
        };
        for (role_name, numeric) in [
            ("dialog", false),
            ("alert", false),
            ("file chooser", false),
            ("Dialogfenster", true),
        ] {
            let mut d = acc(role_name, "Delete report?", [0, 0, 300, 200]);
            d.dialog = numeric; // a translated role name: the walk sets it from the numeric role
            d.children = vec![
                acc("label", "This cannot be undone.", [10, 10, 200, 20]),
                acc("push button", "OK", [10, 100, 80, 20]),
            ];
            let mut win = acc("frame", "Reports", [0, 0, 300, 200]);
            win.children = vec![acc("push button", "New", [200, 150, 80, 20]), d];
            let (table, _) = element_table(&[to_ax(&win, app)], app, [300, 200]);
            let by = |t: &str| {
                table
                    .iter()
                    .find(|e| e.title.as_deref() == Some(t))
                    .unwrap()
                    .dialog
                    .clone()
            };
            assert_eq!(
                by("OK").as_deref(),
                Some("Delete report? This cannot be undone."),
                "{role_name}"
            );
            assert_eq!(by("New"), None, "{role_name}: outside the dialog");
        }
        assert!(is_dialog(ROLE_DIALOG, "Dialog") && is_dialog(ROLE_ALERT, "") && is_dialog(ROLE_FILE_CHOOSER, ""));
        assert!(!is_dialog(23, "frame") && !is_dialog(39, "panel"));
    }

    /// A scripted AT-SPI bus: two applications, one of them the target.
    #[derive(Default)]
    pub struct FakeBus {
        pub sheet: Option<Vec<Vec<SheetCell>>>,
        pub stack: Vec<TopWindow>,
        pub window: bool,
        pub pids: HashMap<String, u32>,
        pub nodes: HashMap<ObjRef, (NodeInfo, Vec<ObjRef>, Option<String>)>,
        pub text_reads: Vec<ObjRef>,
        pub info_reads: Vec<ObjRef>,
        pub acted: Vec<(String, ObjRef)>,
        /// Objects that never answer, and the questions that timed out.
        pub frozen: HashSet<ObjRef>,
        pub unanswered: u32,
        /// `Source::stalls`.
        pub stalls: bool,
        /// `Source::wants_keys`.
        pub qt: bool,
    }

    pub fn obj(bus: &str, path: &str) -> ObjRef {
        ObjRef {
            bus: bus.into(),
            path: path.into(),
        }
    }

    pub fn showing() -> Vec<u32> {
        vec![
            (1 << state::ENABLED) | (1 << state::SENSITIVE) | (1 << state::SHOWING) | (1 << state::VISIBLE),
            0,
        ]
    }

    impl FakeBus {
        #[allow(clippy::too_many_arguments)]
        pub fn add(
            &mut self,
            o: ObjRef,
            role_name: &str,
            role: u32,
            name: &str,
            ext: [i32; 4],
            kids: Vec<ObjRef>,
            text: Option<&str>,
        ) {
            let mut interfaces = vec![
                "org.a11y.atspi.Accessible".to_string(),
                "org.a11y.atspi.Component".to_string(),
            ];
            if text.is_some() {
                interfaces.push("org.a11y.atspi.Text".into());
                interfaces.push("org.a11y.atspi.EditableText".into());
            }
            let info = NodeInfo {
                role,
                role_name: role_name.into(),
                name: name.into(),
                description: String::new(),
                states: if role_name == "application" {
                    vec![0, 0]
                } else {
                    showing()
                },
                interfaces,
                extents: Some(ext),
            };
            self.nodes.insert(o, (info, kids, text.map(str::to_string)));
        }

        /// Target app `:1.5` (pid 10): window > [Name entry, password, Go button, hidden panel > secret button,
        /// a plug embedded from the other app, a plug on the target's second connection `:1.7`].
        /// Other app `:1.9` (pid 20): one button.
        pub fn fixture() -> FakeBus {
            let mut b = FakeBus::default();
            b.pids.insert(":1.5".into(), 10);
            b.pids.insert(":1.7".into(), 10);
            b.pids.insert(":1.9".into(), 20);
            let root = "/org/a11y/atspi/accessible/root";
            b.add(
                obj(":1.5", root),
                "application",
                75,
                "gtk_fixture",
                [0, 0, 0, 0],
                vec![obj(":1.5", "/w")],
                None,
            );
            b.add(
                obj(":1.5", "/w"),
                "frame",
                23,
                "Falling Fast Fixture",
                [100, 100, 400, 300],
                vec![
                    obj(":1.5", "/name"),
                    obj(":1.5", "/pw"),
                    obj(":1.5", "/go"),
                    obj(":1.5", "/hidden"),
                    obj(":1.9", "/b"),
                    obj(":1.7", "/plug"),
                ],
                None,
            );
            b.add(
                obj(":1.7", "/plug"),
                "push button",
                43,
                "Plug",
                [110, 210, 80, 30],
                vec![],
                None,
            );
            b.add(
                obj(":1.5", "/name"),
                "text",
                61,
                "Name",
                [110, 110, 200, 24],
                vec![],
                Some("Ada"),
            );
            b.add(
                obj(":1.5", "/pw"),
                "password text",
                ROLE_PASSWORD_TEXT,
                "Password",
                [110, 140, 200, 24],
                vec![obj(":1.5", "/pw/inner")],
                Some("hunter2"),
            );
            b.add(
                obj(":1.5", "/pw/inner"),
                "label",
                29,
                "inner",
                [110, 140, 10, 10],
                vec![],
                None,
            );
            b.add(
                obj(":1.5", "/go"),
                "push button",
                43,
                "Go",
                [110, 170, 80, 30],
                vec![],
                None,
            );
            b.add(
                obj(":1.5", "/hidden"),
                "panel",
                39,
                "Hidden",
                [0, 0, 10, 10],
                vec![obj(":1.5", "/secret")],
                None,
            );
            b.nodes.get_mut(&obj(":1.5", "/hidden")).unwrap().0.states = vec![1 << state::ENABLED, 0];
            b.add(
                obj(":1.5", "/secret"),
                "push button",
                43,
                "Secret",
                [0, 0, 10, 10],
                vec![],
                None,
            );
            b.add(
                obj(":1.9", root),
                "application",
                75,
                "other",
                [0, 0, 0, 0],
                vec![obj(":1.9", "/b")],
                None,
            );
            b.add(
                obj(":1.9", "/b"),
                "push button",
                43,
                "Other app",
                [0, 0, 50, 20],
                vec![],
                None,
            );
            b
        }
    }

    impl Source for FakeBus {
        fn window_coords(&self) -> bool {
            self.window
        }
        fn stack(&mut self, _pid: u32) -> Vec<TopWindow> {
            self.stack.clone()
        }
        fn apps(&mut self) -> Result<Vec<ObjRef>, String> {
            let root = "/org/a11y/atspi/accessible/root";
            let mut apps: Vec<ObjRef> = self
                .pids
                .keys()
                .map(|b| obj(b, root))
                .filter(|o| self.nodes.contains_key(o))
                .collect();
            apps.sort_by(|a, b| a.bus.cmp(&b.bus));
            Ok(apps)
        }
        fn pid(&mut self, bus: &str) -> Option<u32> {
            self.pids.get(bus).copied()
        }
        fn info(&mut self, o: &ObjRef) -> Result<NodeInfo, String> {
            self.info_reads.push(o.clone());
            if self.frozen.contains(o) {
                self.unanswered += 1;
                return Err("timed out".into());
            }
            self.nodes.get(o).map(|n| n.0.clone()).ok_or("gone".into())
        }
        fn children(&mut self, o: &ObjRef) -> Result<Vec<ObjRef>, String> {
            self.nodes.get(o).map(|n| n.1.clone()).ok_or("gone".into())
        }
        fn text(&mut self, o: &ObjRef, _max: i32) -> Option<String> {
            self.text_reads.push(o.clone());
            self.nodes.get(o).and_then(|n| n.2.clone())
        }
        fn placeholder(&mut self, o: &ObjRef) -> Option<String> {
            (o.path == "/name").then(|| "Your name".to_string())
        }
        fn do_action(&mut self, o: &ObjRef, _preferred: &[&str]) -> Result<(), String> {
            self.acted.push(("press".into(), o.clone()));
            Ok(())
        }
        fn grab_focus(&mut self, o: &ObjRef) -> Result<(), String> {
            self.acted.push(("focus".into(), o.clone()));
            Ok(())
        }
        fn stalls(&mut self, _o: &ObjRef) -> bool {
            self.stalls
        }
        fn wants_keys(&mut self, _o: &ObjRef) -> bool {
            self.qt
        }
        fn unanswered(&self) -> u32 {
            self.unanswered
        }
        fn shows(&mut self, all: &[ObjRef]) -> bool {
            if all.iter().any(|o| self.frozen.contains(o)) {
                self.unanswered += 1;
                return false;
            }
            all.iter().any(|o| {
                self.nodes
                    .get(o)
                    .is_some_and(|n| has_state(&n.0.states, state::SHOWING))
            })
        }
        fn show(&mut self, o: &ObjRef, _focus: bool) -> Result<(), String> {
            self.acted.push(("show".into(), o.clone()));
            Ok(())
        }
        fn insert_text(&mut self, o: &ObjRef, text: &str, over: bool) -> Result<(), String> {
            let how = if over { "fill" } else { "insert" };
            self.acted.push((format!("{how} {text}"), o.clone()));
            Ok(())
        }
        fn sheet(&mut self, _: &ObjRef) -> Option<Vec<Vec<SheetCell>>> {
            self.sheet.clone()
        }
        fn cut_text(&mut self, o: &ObjRef, keep: i32) -> Result<(), String> {
            self.acted.push((format!("cut {keep}"), o.clone()));
            Ok(())
        }
    }

    /// Pid 10's one window with `rows` buttons in it, all over the frame.
    fn long_list(rows: usize) -> (FakeBus, Vec<ObjRef>) {
        let mut b = FakeBus::default();
        b.pids.insert(":1.5".into(), 10);
        let root = obj(":1.5", "/org/a11y/atspi/accessible/root");
        let (window, list): (ObjRef, Vec<ObjRef>) = (
            obj(":1.5", "/w"),
            (0..rows).map(|i| obj(":1.5", &format!("/{i}"))).collect(),
        );
        b.add(root, "application", 75, "app", [0, 0, 0, 0], vec![window.clone()], None);
        b.add(window, "frame", 23, "Window", [0, 0, 400, 300], list.clone(), None);
        for row in &list {
            b.add(row.clone(), "push button", 43, "Row", [0, 0, 400, 20], vec![], None);
        }
        (b, list)
    }

    fn read_list(bus: &mut FakeBus, time: Duration) -> Vec<Listed> {
        let target = TargetBinding { pid: 10, start_time: 7 };
        let probe = Alive(HashMap::from([(10, 7)]));
        let region = [0.0, 0.0, 400.0, 300.0];
        let read = read_tree_within(bus, target, &probe, region, [400, 300], false, time);
        read.unwrap().1
    }

    #[test]
    fn a_window_that_another_covers_whole_is_left_out() {
        let window = |title: &str, rect: [f64; 4]| TopWindow {
            pid: 10,
            title: title.into(),
            rect,
            ..Default::default()
        };
        let whole = [0.0, 0.0, 400.0, 300.0];
        let read = |stack: Vec<TopWindow>| {
            let mut b = FakeBus::default();
            b.pids.insert(":1.5".into(), 10);
            let (one, two) = (obj(":1.5", "/one"), obj(":1.5", "/two"));
            let root = obj(":1.5", "/org/a11y/atspi/accessible/root");
            b.add(
                root,
                "application",
                75,
                "app",
                [0; 4],
                vec![one.clone(), two.clone()],
                None,
            );
            for (w, name, bold) in [(one, "One", "/b1"), (two, "Two", "/b2")] {
                let bold = obj(":1.5", bold);
                b.add(w, "frame", 23, name, [0, 0, 400, 300], vec![bold.clone()], None);
                b.add(bold, "push button", 43, "Bold", [10, 10, 20, 20], vec![], None);
            }
            b.stack = stack;
            let bold = |l: &Listed| l.title.as_deref() == Some("Bold");
            let listed = read_list(&mut b, WALK_TIME).into_iter().filter(bold);
            listed.map(|l| l.obj.path).collect::<Vec<_>>()
        };
        // Pressing "Bold" went to the first the app lists, the one behind.
        assert_eq!(read(vec![window("Two", whole), window("One", whole)]), ["/b2"]);
        assert_eq!(read(vec![window("One", whole), window("Two", whole)]), ["/b1"]);
        let both = ["/b1", "/b2"];
        assert_eq!(read(vec![]), both, "the desktop does not say");
        let part = window("Two", [0.0, 0.0, 399.0, 300.0]);
        assert_eq!(read(vec![part, window("One", whole)]), both, "a part shows");
        let menu = TopWindow {
            popup: true,
            ..window("Two", whole)
        };
        assert_eq!(
            read(vec![menu, window("One", whole)]),
            both,
            "a menu is inside its window"
        );
        let other = window("Not listed", whole);
        assert_eq!(read(vec![other, window("One", whole)]), both);
        let twins = vec![window("Two", whole), window("One", whole), window("One", whole)];
        assert_eq!(read(twins), both, "either could be meant");
    }

    #[test]
    fn a_large_list_is_read_whole() {
        let (mut bus, _) = long_list(MAX_NODES - 2);
        assert_eq!(read_list(&mut bus, WALK_TIME).len(), MAX_NODES);
    }

    #[test]
    fn a_frozen_app_ends_the_walk_with_what_was_read() {
        let (mut bus, rows) = long_list(200);
        bus.frozen.extend(rows[5..].iter().cloned());
        bus.unanswered = 40; // from earlier walks
        let listed = read_list(&mut bus, WALK_TIME);
        assert_eq!(listed.len(), 2 + 5);
        assert_eq!(bus.info_reads.len(), listed.len() + MAX_UNANSWERED as usize);
        // Where places count from the window, a part of a tree has none.
        bus.window = true;
        assert!(read_list(&mut bus, WALK_TIME).iter().all(|l| l.rect == NOWHERE));
        // And the walk has one deadline for everything.
        assert_eq!(read_list(&mut bus, Duration::ZERO), []);
    }

    #[test]
    fn asking_what_shows_ends_with_a_frozen_app_too() {
        let (mut bus, rows) = long_list(1000);
        bus.frozen.extend(rows.iter().cloned());
        let window = bus.nodes.get_mut(&obj(":1.5", "/w")).unwrap();
        window.0.states = vec![1 << state::VISIBLE, 0];
        read_list(&mut bus, WALK_TIME);
        assert_eq!(bus.unanswered, MAX_UNANSWERED);
    }

    pub struct Alive(pub HashMap<u32, u64>);
    impl ProcessProbe for Alive {
        fn start_time(&self, pid: u32) -> Option<u64> {
            self.0.get(&pid).copied()
        }
    }

    #[test]
    fn walks_only_the_target_and_never_reads_password_text() {
        let mut bus = FakeBus::fixture();
        let target = TargetBinding { pid: 10, start_time: 7 };
        let probe = Alive(HashMap::from([(10, 7), (20, 9)]));
        // Frame shows global [100,100,400,300] at 800x600 (scale 2).
        let (roots, listed) = read_tree(
            &mut bus,
            target,
            &probe,
            [100.0, 100.0, 400.0, 300.0],
            [800, 600],
            false,
        )
        .unwrap();
        assert!(
            bus.info_reads.iter().all(|o| o.bus != ":1.9"),
            "the other app's objects are never read, even embedded"
        );
        assert!(
            bus.info_reads.contains(&obj(":1.7", "/plug")),
            "the target's own second connection is read"
        );
        assert_eq!(
            bus.text_reads,
            vec![obj(":1.5", "/name")],
            "password text is never read"
        );
        assert!(
            !bus.info_reads.contains(&obj(":1.5", "/pw/inner")),
            "nothing under a password field is walked"
        );
        assert!(
            !bus.info_reads.contains(&obj(":1.5", "/secret")),
            "hidden subtrees are skipped"
        );
        let (table, _) = fallingfast_client_core::privacy::element_table(&roots, target, [800, 600]);
        let rows: Vec<_> = table
            .iter()
            .map(|e| {
                (
                    e.role.as_str(),
                    e.title.clone().unwrap(),
                    e.value.clone(),
                    [e.x, e.y, e.w, e.h],
                )
            })
            .collect();
        assert_eq!(
            rows,
            vec![
                ("field", "Name".to_string(), Some("Ada".to_string()), [20, 20, 400, 48]),
                ("button", "Go".to_string(), None, [20, 140, 160, 60]),
                ("button", "Plug".to_string(), None, [20, 220, 160, 60]),
            ]
        );
        let go = find(&listed, "button", Some(&"Go".to_string()), None, [20, 140, 160, 60]).unwrap();
        assert_eq!(go.obj, obj(":1.5", "/go"));
        assert!(find(&listed, "field", Some(&"Password".to_string()), None, [20, 80, 400, 48]).is_none());

        // A reused pid (other start time) reads nothing at all.
        let mut bus = FakeBus::fixture();
        let reused = TargetBinding {
            pid: 10,
            start_time: 99,
        };
        let (roots, listed) = read_tree(&mut bus, reused, &probe, [0.0, 0.0, 10.0, 10.0], [10, 10], false).unwrap();
        assert!(roots.is_empty() && listed.is_empty() && bus.info_reads.is_empty());
    }

    #[test]
    fn a_spreadsheet_is_listed_by_the_rows_in_view() {
        assert_eq!(cell_at("A1"), Some((0, 0)));
        assert_eq!(cell_at("AB33"), Some((32, 27)));
        for no in ["", "A", "7", "A0", "a1", "Sheet1", "ABCD1", "A1B"] {
            assert_eq!(cell_at(no), None, "{no}");
        }
        let cell = |name: &str, text: &str, current| SheetCell {
            name: name.into(),
            text: text.into(),
            current,
            obj: obj(":1.5", &format!("/{name}")),
            extents: Some([10, 20, 50, 17]),
        };
        let row = [cell("A7", "Pen\nblue", false), cell("B7", "3", true)];
        assert_eq!(row_text(&row), "7: A Pen blue | B (current cell) 3");
        assert_eq!(row_text(&[cell("C12", "", true)]), "12: C (current cell, empty)");
        let long = vec![cell("A1", &"x".repeat(99), false); 9];
        let text = row_text(&long);
        assert!(text.ends_with(" | more") && text.chars().count() <= 200, "{text}");

        let (mut bus, _) = long_list(0);
        let sheet = obj(":1.5", "/sheet");
        bus.nodes.get_mut(&obj(":1.5", "/w")).unwrap().1.push(sheet.clone());
        bus.add(
            sheet.clone(),
            "table",
            55,
            "Sheet1",
            [0, 0, 400, 300],
            vec![obj(":1.5", "/0")],
            None,
        );
        bus.nodes.get_mut(&sheet).unwrap().0.interfaces.push("Table".into());
        let titles = |bus: &mut FakeBus| -> Vec<(String, [i64; 4])> {
            let listed = read_list(bus, WALK_TIME);
            let rows = listed.into_iter().filter(|l| l.role == "row");
            rows.map(|l| (l.title.unwrap(), l.rect)).collect()
        };
        assert!(titles(&mut bus).is_empty(), "any other table: its children");
        bus.sheet = Some(vec![row.to_vec()]);
        let want = ("7: A Pen blue | B (current cell) 3".to_string(), [10, 20, 50, 17]);
        assert_eq!(titles(&mut bus), [want]);
    }

    #[test]
    fn only_a_field_the_app_calls_single_line_is_marked() {
        let target = TargetBinding { pid: 10, start_time: 7 };
        let probe = Alive(HashMap::from([(10, 7)]));
        let marked = |bits: &[u32]| {
            let mut bus = FakeBus::fixture();
            let mut states = showing();
            for b in bits {
                states[(b / 32) as usize] |= 1 << (b % 32);
            }
            for path in ["/name", "/pw", "/go"] {
                bus.nodes.get_mut(&obj(":1.5", path)).unwrap().0.states = states.clone();
            }
            let (roots, _) = read_tree(
                &mut bus,
                target,
                &probe,
                [100.0, 100.0, 400.0, 300.0],
                [800, 600],
                false,
            )
            .unwrap();
            let (table, _) = element_table(&roots, target, [800, 600]);
            assert!(table.iter().any(|e| e.placeholder.as_deref() == Some("Your name")));
            table
                .into_iter()
                .filter(|e| e.single_line == Some(true))
                .filter_map(|e| e.title)
                .collect::<Vec<_>>()
        };
        assert_eq!(marked(&[state::SINGLE_LINE]), ["Name"], "never a button or a password");
        assert!(marked(&[]).is_empty(), "unknown is not single line");
        assert!(marked(&[state::SINGLE_LINE, state::MULTI_LINE]).is_empty());
    }

    #[test]
    fn a_control_that_can_be_on_says_whether_it_is() {
        let target = TargetBinding { pid: 10, start_time: 7 };
        let probe = Alive(HashMap::from([(10, 7)]));
        let value = |role_name: &str, bits: &[u32]| {
            let mut bus = FakeBus::fixture();
            let info = &mut bus.nodes.get_mut(&obj(":1.5", "/go")).unwrap().0;
            info.role_name = role_name.into();
            for b in bits {
                info.states[(b / 32) as usize] |= 1 << (b % 32);
            }
            let (roots, _) = read_tree(
                &mut bus,
                target,
                &probe,
                [100.0, 100.0, 400.0, 300.0],
                [800, 600],
                false,
            )
            .unwrap();
            let (table, _) = element_table(&roots, target, [800, 600]);
            let go = table.into_iter().find(|e| e.title.as_deref() == Some("Go")).unwrap();
            (go.role, go.value)
        };
        let is = |v: &str| Some(v.to_string());
        assert_eq!(value("check box", &[]), ("checkbox".into(), is("not checked")));
        assert_eq!(value("check box", &[state::CHECKED]).1, is("checked"));
        assert_eq!(value("check box", &[state::INDETERMINATE]).1, is("partly checked"));
        assert_eq!(value("switch", &[state::CHECKED]), ("checkbox".into(), is("checked")));
        assert_eq!(value("toggle button", &[]).1, is("not checked"));
        assert_eq!(
            value("push button", &[state::CHECKABLE]).1,
            is("not checked"),
            "Qt's checkable button"
        );
        assert_eq!(value("push button", &[]).1, None, "a plain button says nothing");
        assert_eq!(value("page tab", &[state::SELECTED]).1, is("selected"));
        assert_eq!(value("page tab", &[]).1, None);
    }

    #[test]
    fn the_walk_marks_a_dialog_by_its_numeric_role() {
        // A translated role name: the numeric role still makes it a dialog.
        let mut bus = FakeBus::fixture();
        bus.add(
            obj(":1.5", "/dlg"),
            "Dialogfenster",
            ROLE_DIALOG,
            "Delete report?",
            [150, 150, 200, 100],
            vec![obj(":1.5", "/dlg/msg"), obj(":1.5", "/dlg/ok")],
            None,
        );
        bus.add(
            obj(":1.5", "/dlg/msg"),
            "label",
            29,
            "This cannot be undone.",
            [160, 160, 150, 20],
            vec![],
            None,
        );
        bus.add(
            obj(":1.5", "/dlg/ok"),
            "push button",
            43,
            "OK",
            [160, 200, 60, 20],
            vec![],
            None,
        );
        bus.nodes
            .get_mut(&obj(":1.5", "/w"))
            .unwrap()
            .1
            .push(obj(":1.5", "/dlg"));
        let target = TargetBinding { pid: 10, start_time: 7 };
        let probe = Alive(HashMap::from([(10, 7)]));
        let (roots, _) = read_tree(
            &mut bus,
            target,
            &probe,
            [100.0, 100.0, 400.0, 300.0],
            [400, 300],
            false,
        )
        .unwrap();
        let (table, _) = element_table(&roots, target, [400, 300]);
        let dialog = |t: &str| {
            table
                .iter()
                .find(|e| e.title.as_deref() == Some(t))
                .unwrap()
                .dialog
                .clone()
        };
        assert_eq!(dialog("OK").as_deref(), Some("Delete report? This cannot be undone."));
        assert_eq!(dialog("Go"), None);
    }

    #[test]
    fn window_coordinates_are_listed_only_for_the_one_window_that_is_the_frame() {
        // Wayland: apps report extents from their own window's corner, and
        // the frame is the one window the user picked.
        let target = TargetBinding { pid: 10, start_time: 7 };
        let probe = Alive(HashMap::from([(10, 7)]));
        let relative = || {
            let mut bus = FakeBus::fixture();
            bus.window = true;
            for (info, _, _) in bus.nodes.values_mut() {
                if let Some([x, y, w, h]) = info.extents
                    && (x, y) != (0, 0)
                {
                    info.extents = Some([x - 100, y - 100, w, h]);
                }
            }
            bus
        };
        let listed = |mut bus: FakeBus, size: [u32; 2]| {
            let region = [0.0, 0.0, size[0] as f64, size[1] as f64];
            let (roots, _) = read_tree(&mut bus, target, &probe, region, size, false).unwrap();
            let (table, _) = element_table(&roots, target, size);
            table
                .into_iter()
                .map(|e| (e.title.unwrap(), [e.x, e.y]))
                .collect::<Vec<_>>()
        };
        let go = listed(relative(), [400, 300]).into_iter().find(|e| e.0 == "Go");
        assert_eq!(go, Some(("Go".into(), [10, 70])));
        // The picture is not that window (another size, so another window or
        // a scale we do not know): no places rather than wrong ones.
        assert_eq!(listed(relative(), [800, 600]), vec![]);
        // Two windows: which one is in the picture is unknown.
        let mut bus = relative();
        bus.add(obj(":1.5", "/w2"), "frame", 23, "Two", [0, 0, 400, 300], vec![], None);
        let root = obj(":1.5", "/org/a11y/atspi/accessible/root");
        bus.nodes.get_mut(&root).unwrap().1.push(obj(":1.5", "/w2"));
        assert_eq!(listed(bus, [400, 300]), vec![]);
    }

    /// What is listed of a window with these in it: `[path, role name, name,
    /// what it is in]`, 20 px high unless the name of its path ends in 0.
    fn table_of(nodes: &[[&str; 4]]) -> Vec<(String, Option<String>)> {
        let mut bus = FakeBus::default();
        bus.pids.insert(":1.5".into(), 10);
        let root = "/org/a11y/atspi/accessible/root";
        for [path, role_name, name, _] in [[root, "application", "app", ""], ["/w", "frame", "W", root]]
            .iter()
            .chain(nodes)
        {
            let all = [["/w", "", "", root]];
            let kids = all.iter().chain(nodes).filter(|n| n[3] == *path);
            let kids = kids.map(|n| obj(":1.5", n[0])).collect();
            let height = if path.ends_with('0') { 0 } else { 20 };
            let role = if *role_name == "application" { 75 } else { 39 };
            bus.add(obj(":1.5", path), role_name, role, name, [0, 0, 90, height], kids, None);
        }
        let target = TargetBinding { pid: 10, start_time: 7 };
        let probe = Alive(HashMap::from([(10, 7)]));
        let (roots, _) = read_tree(&mut bus, target, &probe, [0.0, 0.0, 400.0, 300.0], [400, 300], false).unwrap();
        let (table, _) = element_table(&roots, target, [400, 300]);
        table.into_iter().map(|e| (e.role, e.title)).collect()
    }

    fn pairs(all: &[(&str, &str)]) -> Vec<(String, Option<String>)> {
        all.iter().map(|(r, t)| (r.to_string(), some(t))).collect()
    }

    #[test]
    fn what_opens_a_menu_is_a_menu_item() {
        let bar = [
            ["/bar", "menu bar", "", "/w"],
            ["/file", "menu", "File", "/bar"],
            ["/new", "menu", "New", "/file"],
            // The one LibreOffice draws itself, of no height.
            ["/bar0", "menu bar", "", "/w"],
            ["/again", "menu", "File", "/bar0"],
        ];
        assert_eq!(table_of(&bar), pairs(&[("menuitem", "File"), ("menuitem", "New")]));
        let gtk4 = [["/m", "menu", "Main", "/w"], ["/i", "menu item radio", "Fixed", "/m"]];
        assert_eq!(table_of(&gtk4), pairs(&[("menuitem", "Fixed")]), "the popover is none");
    }

    #[test]
    fn a_control_without_a_name_is_called_what_is_written_on_it() {
        let row = [
            ["/row", "row", "", "/w"],
            ["/box", "generic", "", "/row"],
            ["/a", "label", "Center New Windows", "/box"],
            ["/on", "switch", "", "/box"],
            ["/b", "label", "On", "/on"],
        ];
        let table = table_of(&row);
        assert_eq!(table[..2], pairs(&[("row", "Center New Windows"), ("checkbox", "On")]));
    }

    #[test]
    fn a_menu_button_of_gtk_4_is_listed_once() {
        let twice = [
            ["/out", "button", "Main Menu", "/w"],
            ["/in", "toggle button", "Main Menu", "/out"],
            ["/other", "button", "Split", "/w"],
            ["/part", "button", "Arrow", "/other"],
        ];
        let want = [("button", "Main Menu"), ("button", "Split"), ("button", "Arrow")];
        assert_eq!(table_of(&twice), pairs(&want));
    }

    #[test]
    fn gtk_4_names_its_roles_as_aria_does() {
        for (name, want) in [
            ("text box", "field"),
            ("search box", "field"),
            ("checkbox", "checkbox"),
            ("radio", "radio"),
            ("tab", "tab"),
            ("option", "row"),
            ("grid cell", "cell"),
            ("menu item checkbox", "menuitem"),
            ("button menu", "button"),
        ] {
            assert_eq!(role(name), (want, false), "{name}");
        }
        // A password field of GTK 4 is a "text box" too: its number tells.
        let password = NodeInfo {
            role: ROLE_PASSWORD_TEXT,
            role_name: "text box".into(),
            ..Default::default()
        };
        assert!(password.secure());
    }

    #[test]
    fn states_and_mapping() {
        assert!(has_state(&showing(), state::SHOWING));
        assert!(!has_state(&[0, 0], state::ENABLED));
        assert!(!has_state(&[], state::ENABLED));
        assert!(has_state(&[0, 1], 32));
        assert_eq!(
            to_frame([150, 150, 10, 10], [100.0, 100.0, 200.0, 200.0], [400, 400]),
            [100, 100, 20, 20]
        );
        let info = NodeInfo {
            role: ROLE_PASSWORD_TEXT,
            role_name: "Passworttext".into(),
            ..Default::default()
        };
        assert!(info.secure(), "the numeric role wins over a translated name");
    }
}
