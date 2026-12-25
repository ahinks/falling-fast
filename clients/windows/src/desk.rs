//! A desktop of the assistant's own on Windows: a Win32 desktop object in the
//! user's window station, where apps get windows that are not on the screen
//! and take no pointer or focus. The Win32 calls are in `win::desk`; here is
//! everything that decides something, tested on any OS.
//!
//! It is no sandbox (apps run as the user, with the user's files), and the
//! clipboard is the user's: it belongs to the window station.

use std::path::Path;

use crate::frame::{self, Bgra, Layer};

#[cfg(windows)]
pub use crate::win::desk::{Desk, DeskAx, DeskInput, available};

/// The same as the Linux one: a picture of it is read at full size. It is the
/// top left of the desktop, which is as large as the user's screen; windows
/// are kept inside it, also when the screen is smaller.
pub const SIZE: [u32; 2] = [1280, 800];

/// One visible top level window of the desktop.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DeskWindow {
    pub hwnd: isize,
    /// GetWindowRect: `[left, top, right, bottom]`.
    pub rect: [i32; 4],
    pub class: String,
    pub enabled: bool,
    /// Has an owner window (a dialog, a popup of another window).
    pub owned: bool,
    /// WS_THICKFRAME: the user could resize it.
    pub resizable: bool,
    /// WS_EX_TOOLWINDOW, a menu or a tooltip.
    pub tool: bool,
}

fn contains(r: [i32; 4], x: i32, y: i32) -> bool {
    x >= r[0] && y >= r[1] && x < r[2] && y < r[3]
}

/// Whether a document window of the same program is over this whole window
/// (`above`: its windows over it): then nothing of it is in the picture, and
/// its controls are the same ones at the same places.
pub fn covered(window: &DeskWindow, above: &[DeskWindow]) -> bool {
    let [l, t, r, b] = window.rect;
    above.iter().any(|w| {
        !w.tool && !w.owned && w.resizable && w.rect[0] <= l && w.rect[1] <= t && w.rect[2] >= r && w.rect[3] >= b
    })
}

/// The window a picture shows at this point, from windows topmost first.
pub fn top_at(windows: &[DeskWindow], x: i32, y: i32) -> Option<&DeskWindow> {
    windows.iter().find(|w| contains(w.rect, x, y))
}

/// The control a click at this point goes to, among all the visible, enabled
/// descendants of a window: the smallest one there (a group box lies around
/// its controls and may come first), else the window itself.
pub fn child_at(root: isize, children: &[(isize, [i32; 4])], x: i32, y: i32) -> isize {
    children
        .iter()
        .filter(|(_, r)| contains(*r, x, y))
        .min_by_key(|(_, r)| i64::from(r[2] - r[0]) * i64::from(r[3] - r[1]))
        .map_or(root, |(h, _)| *h)
}

/// Where keys go: the first of these that is in the front window (`inside`
/// says so), else the front window itself. Given in this order: a control
/// focused by element, the focus the front window's thread reports, the
/// control clicked last.
pub fn key_window(candidates: [Option<isize>; 3], front: isize, inside: &dyn Fn(isize) -> bool) -> isize {
    candidates
        .into_iter()
        .flatten()
        .find(|h| *h != 0 && inside(*h))
        .unwrap_or(front)
}

/// Where a window has to go, as `[x, y, width, height]` and whether the size
/// changes too; None: it stays. A main window fills the desktop. Everything
/// else (dialogs, menus) keeps its size and is only brought inside.
pub fn placement(w: &DeskWindow) -> Option<([i32; 4], bool)> {
    let [width, height] = SIZE.map(|v| v as i32);
    let [l, t, r, b] = w.rect;
    if !w.owned && !w.tool && w.resizable && w.class != "#32770" {
        return (w.rect != [0, 0, width, height]).then_some(([0, 0, width, height], true));
    }
    let (wide, high) = (r - l, b - t);
    let inside = |at: i32, size: i32, room: i32| at.min(room - size).max(0);
    let (x, y) = (inside(l, wide, width), inside(t, high, height));
    ((x, y) != (l, t)).then_some(([x, y, wide, high], false))
}

/// The picture: each window's own image at its place, the lowest first, on a
/// black desktop, cut off at its edges. `shots` are topmost first.
pub fn picture(shots: &[([i32; 4], Bgra)]) -> Bgra {
    let layers: Vec<Layer> = shots
        .iter()
        .rev()
        .map(|([l, t, r, b], image)| Layer {
            image,
            origin: [f64::from(*l), f64::from(*t)],
            keep: [f64::from(*l), f64::from(*t), f64::from(r - l), f64::from(b - t)],
        })
        .collect();
    frame::composite([0.0, 0.0, f64::from(SIZE[0]), f64::from(SIZE[1])], &layers)
}

/// Nothing was drawn into it: every pixel is black.
pub fn blank(image: &Bgra) -> bool {
    image.data.chunks_exact(4).all(|p| p[..3] == [0, 0, 0])
}

/// An app of the Start menu.
#[derive(Debug, Clone, PartialEq)]
pub struct App {
    pub name: String,
    /// The program's file.
    pub exe: String,
    /// The rest of its command line, as its Start menu entry has it.
    pub args: String,
}

/// The entry of the Start menu with this name, as (name, shell id).
pub fn find<'a>(wanted: &str, apps: &'a [(String, String)]) -> Option<&'a (String, String)> {
    let wanted = wanted.trim().to_lowercase();
    let bare = wanted.strip_suffix(".exe").unwrap_or(&wanted);
    apps.iter()
        .find(|(n, _)| n.to_lowercase() == wanted)
        .or_else(|| apps.iter().find(|(n, _)| n.to_lowercase() == bare))
}

/// A shell id that is a program's path inside a known folder, as classic
/// apps have (`{1AC14E77-...}\notepad.exe`): the folder's id and the rest.
pub fn in_known_folder(id: &str) -> Option<(&str, &str)> {
    let (folder, rest) = id.strip_prefix('{')?.split_once("}\\")?;
    (folder.len() == 36 && !rest.is_empty()).then_some((folder, rest))
}

/// A Store or other packaged app, by the id or the program of its Start menu
/// entry. Windows starts these through a broker that does not take a desktop,
/// so they would open on the user's.
pub fn packaged(id: &str, exe: &str) -> bool {
    let family = id
        .split_once('!')
        .is_some_and(|(family, _)| family.contains('_') && !family.contains('\\'));
    family || exe.to_lowercase().contains("\\windowsapps\\")
}

fn file_name(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).to_lowercase()
}

/// Programs that open in a shell or terminal of the user's desktop: File
/// Explorer hands over to the running shell, and a console window may go to
/// Windows Terminal there. Only programs are started.
pub fn runs_there(exe: &str) -> bool {
    let file = file_name(exe);
    let Some(stem) = file.strip_suffix(".exe") else {
        return false;
    };
    !["explorer", "cmd", "powershell", "pwsh", "wt", "wsl", "bash"].contains(&stem)
}

/// Apps that keep one copy per user or profile: a second start hands the
/// request to the one that runs, which would open its window where that one
/// is. Electron and Chromium apps are found by their files too.
const ONE_COPY: [&str; 30] = [
    "chrome",
    "msedge",
    "firefox",
    "brave",
    "opera",
    "vivaldi",
    "thunderbird",
    "soffice",
    "swriter",
    "scalc",
    "simpress",
    "sdraw",
    "smath",
    "sbase",
    "winword",
    "excel",
    "powerpnt",
    "outlook",
    "onenote",
    "msaccess",
    "code",
    "slack",
    "discord",
    "teams",
    "spotify",
    "signal",
    "obsidian",
    "acrord32",
    "acrobat",
    "wmplayer",
];

/// The program that runs: the one a Squirrel shortcut names
/// (`Update.exe --processStart Discord.exe`, as Discord and others have), whose
/// Update.exe is only the way there; else the entry's own.
pub fn program(app: &App) -> String {
    squirrel(app).unwrap_or_else(|| app.exe.clone())
}

fn squirrel(app: &App) -> Option<String> {
    if file_name(&app.exe) != "update.exe" {
        return None;
    }
    // Split at the spaces outside quotes: a program's name may have some.
    let mut quoted = false;
    let mut words = app
        .args
        .split(|c| {
            quoted ^= c == '"';
            c == ' ' && !quoted
        })
        .map(|w| w.replace('"', ""))
        .filter(|w| !w.is_empty());
    while let Some(word) = words.next() {
        let (switch, value) = word
            .split_once('=')
            .map_or((word.as_str(), None), |(s, v)| (s, Some(v)));
        if ["--processstart", "--processstartandwait"].contains(&switch.to_lowercase().as_str()) {
            return value.map(str::to_string).or_else(|| words.next());
        }
    }
    None
}

/// The image names under which a copy of `exe` may already run, in lower
/// case; empty when the app may run twice. `browserlike`: built on Chromium
/// or Electron.
pub fn holders(exe: &str, browserlike: bool) -> Vec<String> {
    let file = file_name(exe);
    let stem = file.strip_suffix(".exe").unwrap_or(&file);
    if !ONE_COPY.contains(&stem) && !browserlike {
        return Vec::new();
    }
    // LibreOffice's starters all run soffice.bin.
    if ["soffice", "swriter", "scalc", "simpress", "sdraw", "smath", "sbase"].contains(&stem) {
        return vec!["soffice.bin".into()];
    }
    vec![file]
}

/// Built on Chromium (browsers, Electron apps), by the files beside the
/// program: its resources, also in a folder per version (`1.2.3`, or
/// Squirrel's `app-1.2.3`).
pub fn browserlike(exe: &Path) -> bool {
    let marks =
        |dir: &Path| dir.join("chrome_100_percent.pak").is_file() || dir.join("resources").join("app.asar").is_file();
    let Some(dir) = exe.parent() else { return false };
    marks(dir)
        || std::fs::read_dir(dir).is_ok_and(|entries| {
            entries
                .flatten()
                .filter(|e| {
                    let name = e.file_name().to_string_lossy().to_lowercase();
                    name.strip_prefix("app-")
                        .unwrap_or(&name)
                        .starts_with(|c: char| c.is_ascii_digit())
                })
                .any(|e| marks(&e.path()))
        })
}

/// The command line CreateProcessW gets: the program quoted, then the switch
/// Chromium needs to list its controls, then the entry's own arguments.
pub fn command_line(app: &App, browserlike: bool) -> String {
    let mut line = format!("\"{}\"", app.exe);
    // Squirrel's Update.exe would not hand the switch on.
    if browserlike && squirrel(app).is_none() {
        line.push_str(" --force-renderer-accessibility");
    }
    if !app.args.is_empty() {
        line.push(' ');
        line.push_str(&app.args);
    }
    line
}

/// An environment block for CreateProcessW: `name=value` strings, each ended
/// by a zero, sorted by name as Windows expects, one more zero at the end.
/// The brain's token and test switches are not for apps.
pub fn environment(vars: impl IntoIterator<Item = (String, String)>) -> Vec<u16> {
    let mut vars: Vec<(String, String)> = vars
        .into_iter()
        .filter(|(name, _)| !name.to_uppercase().starts_with("FALLINGFAST_"))
        .collect();
    vars.sort_by_key(|(name, _)| name.to_uppercase());
    let mut out = Vec::new();
    for (name, value) in vars {
        out.extend(format!("{name}={value}").encode_utf16());
        out.push(0);
    }
    if out.is_empty() {
        out.push(0);
    }
    out.push(0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(hwnd: isize, rect: [i32; 4]) -> DeskWindow {
        DeskWindow {
            hwnd,
            rect,
            enabled: true,
            ..Default::default()
        }
    }

    fn solid(width: u32, height: u32, value: u8) -> Bgra {
        Bgra {
            width,
            height,
            data: vec![value; (width * height * 4) as usize],
        }
    }

    #[test]
    fn the_picture_paints_the_lowest_window_first_and_cuts_at_the_edges() {
        let got = picture(&[
            ([10, 10, 20, 20], solid(10, 10, 200)),
            ([0, 0, 40, 40], solid(40, 40, 100)),
            ([1270, 790, 1300, 820], solid(30, 30, 50)),
        ]);
        assert_eq!([got.width, got.height], SIZE);
        let at = |x: usize, y: usize| got.data[(y * 1280 + x) * 4];
        assert_eq!(at(15, 15), 200, "the upper window wins");
        assert_eq!(at(5, 5), 100);
        assert_eq!(at(1279, 799), 50, "cut off, not wrapped");
        assert_eq!(at(600, 400), 0);
        assert!(!blank(&got));
        assert!(blank(&picture(&[])));
    }

    #[test]
    fn a_window_is_covered_only_by_a_whole_document_window() {
        let whole = [0, 0, 1280, 800];
        let document = DeskWindow {
            resizable: true,
            ..window(1, whole)
        };
        let under = window(2, whole);
        assert!(covered(&under, std::slice::from_ref(&document)));
        assert!(!covered(&under, &[]));
        let part = DeskWindow {
            rect: [0, 0, 1279, 800],
            ..document.clone()
        };
        let menu = DeskWindow {
            tool: true,
            ..document.clone()
        };
        let dialog = DeskWindow {
            owned: true,
            ..document
        };
        assert!(!covered(&under, &[part, menu, dialog, window(3, whole)]));
    }

    #[test]
    fn a_point_is_the_topmost_windows_and_its_smallest_control() {
        let windows = [window(1, [100, 100, 300, 200]), window(2, [0, 0, 1280, 800])];
        assert_eq!(top_at(&windows, 150, 150).map(|w| w.hwnd), Some(1));
        assert_eq!(
            top_at(&windows, 300, 150).map(|w| w.hwnd),
            Some(2),
            "the right edge is outside"
        );
        assert_eq!(top_at(&windows, 1280, 1), None);
        let group = [(10, [0, 0, 200, 200]), (11, [20, 20, 60, 40])];
        assert_eq!(child_at(1, &group, 30, 30), 11, "not the group box around it");
        assert_eq!(child_at(1, &group, 100, 100), 10);
        assert_eq!(child_at(1, &group, 300, 100), 1);
    }

    #[test]
    fn keys_stay_in_the_front_window() {
        let inside = |h: isize| h < 10;
        assert_eq!(key_window([None, Some(3), Some(4)], 1, &inside), 3);
        assert_eq!(key_window([Some(5), Some(3), None], 1, &inside), 5);
        assert_eq!(key_window([None, Some(30), Some(4)], 1, &inside), 4);
        assert_eq!(key_window([Some(0), None, Some(40)], 1, &inside), 1);
    }

    #[test]
    fn a_main_window_fills_the_desktop_and_a_dialog_keeps_its_size() {
        let mut main = window(1, [300, 300, 2000, 1400]);
        main.resizable = true;
        assert_eq!(placement(&main), Some(([0, 0, 1280, 800], true)));
        main.rect = [0, 0, 1280, 800];
        assert_eq!(placement(&main), None);
        let mut dialog = window(2, [1700, 900, 2100, 1100]);
        dialog.owned = true;
        dialog.resizable = true;
        assert_eq!(placement(&dialog), Some(([880, 600, 400, 200], false)));
        dialog.rect = [100, 100, 500, 300];
        assert_eq!(placement(&dialog), None);
        assert_eq!(
            placement(&window(3, [-20, 5, 80, 105])),
            Some(([0, 5, 100, 100], false))
        );
    }

    fn apps() -> Vec<(String, String)> {
        [("Notepad", "a"), ("Paint", "b")]
            .map(|(n, i)| (n.to_string(), i.to_string()))
            .into()
    }

    #[test]
    fn an_app_is_found_by_the_name_people_use() {
        let apps = apps();
        assert_eq!(find(" notepad ", &apps).map(|a| a.1.as_str()), Some("a"));
        assert_eq!(find("Paint.exe", &apps).map(|a| a.1.as_str()), Some("b"));
        assert_eq!(find("Note", &apps), None, "no guessing");
    }

    #[test]
    fn a_classic_apps_id_names_its_program() {
        let id = r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\notepad.exe";
        assert_eq!(
            in_known_folder(id),
            Some(("1AC14E77-02E7-4E5D-B744-2EB1AE5198B7", "notepad.exe"))
        );
        assert_eq!(in_known_folder("Chrome"), None);
    }

    #[test]
    fn packaged_apps_are_told_from_the_rest() {
        assert!(packaged("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", ""));
        assert!(packaged("x", r"C:\Program Files\WindowsApps\Vendor.App\app.exe"));
        assert!(!packaged(
            r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\notepad.exe",
            r"C:\Windows\notepad.exe"
        ));
        assert!(!packaged(
            "Chrome",
            r"C:\Program Files\Google\Chrome\Application\chrome.exe"
        ));
    }

    #[test]
    fn what_would_open_on_the_users_desktop_is_not_started() {
        assert!(runs_there(r"C:\Windows\System32\notepad.exe"));
        assert!(!runs_there(r"C:\Windows\explorer.exe"));
        assert!(!runs_there(r"C:\Windows\System32\cmd.exe"));
        assert!(!runs_there(r"C:\Windows\System32\services.msc"));
        assert!(!runs_there(""));
    }

    #[test]
    fn apps_with_one_copy_are_known_by_name_or_by_what_they_are_built_on() {
        assert_eq!(holders(r"C:\x\WINWORD.EXE", false), ["winword.exe"]);
        assert_eq!(holders(r"C:\x\scalc.exe", false), ["soffice.bin"]);
        assert!(holders(r"C:\Windows\notepad.exe", false).is_empty());
        assert_eq!(holders(r"C:\x\Tool.exe", true), ["tool.exe"]);
    }

    #[test]
    fn a_squirrel_shortcut_names_the_program_it_starts() {
        let app = |exe: &str, args: &str| App {
            name: "A".into(),
            exe: exe.into(),
            args: args.into(),
        };
        let update = r"C:\Apps\Discord\Update.exe";
        for (args, name) in [
            ("--processStart Discord.exe", "Discord.exe"),
            (r#"--processStart "GitHub Desktop.exe" --x"#, "GitHub Desktop.exe"),
            (r#"--processStartAndWait="Teams.exe""#, "Teams.exe"),
        ] {
            assert_eq!(program(&app(update, args)), name);
        }
        let discord = app(update, "--processStart Discord.exe");
        assert_eq!(holders(&program(&discord), false), ["discord.exe"]);
        assert!(!command_line(&discord, true).contains("--force-renderer"));
        for other in [
            app(update, ""),
            app(update, "--processStart"),
            app(r"C:\x\a.exe", "--processStart b.exe"),
        ] {
            assert_eq!(program(&other), other.exe);
        }
    }

    #[test]
    fn chromium_is_known_by_its_files() {
        let dir = std::env::temp_dir().join(format!("fallingfast-desk-test-{}", std::process::id()));
        let version = dir.join("120.0.1");
        std::fs::create_dir_all(&version).unwrap();
        let exe = dir.join("app.exe");
        assert!(!browserlike(&exe));
        std::fs::write(version.join("chrome_100_percent.pak"), "").unwrap();
        assert!(browserlike(&exe));
        std::fs::rename(&version, dir.join("app-1.0.9000")).unwrap();
        assert!(browserlike(&exe), "Squirrel's folder per version");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_program_gets_its_arguments_and_none_of_our_variables() {
        let app = App {
            name: "A".into(),
            exe: r"C:\Program Files\A\a.exe".into(),
            args: "--profile x".into(),
        };
        assert_eq!(command_line(&app, false), r#""C:\Program Files\A\a.exe" --profile x"#);
        assert!(command_line(&app, true).contains("--force-renderer-accessibility --profile"));
        let vars = [("b", "2"), ("FallingFast_TOKEN", "secret"), ("A", "1")];
        let block = environment(vars.map(|(n, v)| (n.to_string(), v.to_string())));
        assert_eq!(String::from_utf16(&block).unwrap(), "A=1\0b=2\0\0");
        assert_eq!(environment([]), [0, 0]);
    }
}
