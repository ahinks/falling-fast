//! The apps installed here, from their .desktop files, so `open "Name"` can
//! start one on a desktop of the assistant's own (`desk`). Only what the
//! menu could start: a name picks an entry, never a command line, and no
//! shell reads any of it. `start` starts one on the user's own desktop, as a
//! click in the menu does.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct App {
    /// The file's name without `.desktop`: `org.kde.kate`.
    pub id: String,
    pub name: String,
    /// The name in the user's language.
    pub local_name: Option<String>,
    /// What it is: "Text Editor".
    pub generic: Vec<String>,
    /// The program and its arguments, field codes gone.
    pub command: Vec<String>,
    pub wm_class: Option<String>,
    /// Kept out of menus: opened only by its exact name.
    pub hidden: bool,
}

impl App {
    /// The program's file name: `kate` for `/usr/bin/kate -b`.
    pub fn program(&self) -> &str {
        file_name(self.command.first().map_or("", String::as_str))
    }

    /// What its process or windows may be called, lower case.
    pub fn names(&self) -> Vec<String> {
        let last = self.id.rsplit('.').next().unwrap_or(&self.id);
        let own = [
            Some(self.name.as_str()),
            self.local_name.as_deref(),
            self.wm_class.as_deref(),
        ];
        let mut out: Vec<String> = [self.id.as_str(), last, self.program()]
            .into_iter()
            .chain(own.into_iter().flatten())
            .filter(|n| !n.is_empty())
            .map(str::to_lowercase)
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// Whether a window of this class (WM_CLASS, either part) is the app's.
    pub fn owns_class(&self, class: &str) -> bool {
        let last = self.id.rsplit('.').next().unwrap_or(&self.id);
        [
            self.wm_class.as_deref(),
            Some(&self.id),
            Some(last),
            Some(self.program()),
        ]
        .into_iter()
        .flatten()
        .any(|own| !own.is_empty() && own.eq_ignore_ascii_case(class))
    }
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// `Exec` split as the Desktop Entry spec says: double quotes with
/// backslash escapes, no shell. None when a quote never closes.
fn split_exec(exec: &str) -> Option<Vec<String>> {
    let (mut out, mut word, mut open) = (Vec::new(), None::<String>, false);
    let mut chars = exec.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                open = !open;
                word.get_or_insert_default();
            }
            '\\' if open => word.get_or_insert_default().push(chars.next()?),
            ' ' | '\t' if !open => out.extend(word.take()),
            c => word.get_or_insert_default().push(c),
        }
    }
    if open {
        return None;
    }
    out.extend(word);
    Some(out)
}

/// The command without field codes: no file is passed, `%c` is the name.
fn command(exec: &str, name: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    for word in split_exec(exec)? {
        let (mut plain, mut coded) = (String::new(), false);
        let mut chars = word.chars();
        while let Some(c) = chars.next() {
            if c != '%' {
                plain.push(c);
                continue;
            }
            match chars.next() {
                Some('%') => plain.push('%'),
                Some('c') => plain.push_str(name),
                _ => coded = true,
            }
        }
        if !(plain.is_empty() && coded) {
            out.push(plain);
        }
    }
    (!out.is_empty()).then_some(out)
}

/// One .desktop file; None when it is no graphical app that can be started.
/// `langs`: the user's languages as the file writes them, best first
/// (`de_DE`, `de`).
pub fn parse(id: &str, text: &str, langs: &[String]) -> Option<App> {
    let entry: Vec<(&str, &str)> = text
        .lines()
        .map(str::trim)
        .skip_while(|l| *l != "[Desktop Entry]")
        .skip(1)
        .take_while(|l| !l.starts_with('['))
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim(), v.trim()))
        .collect();
    let get = |key: &str| entry.iter().find(|(k, _)| *k == key).map(|(_, v)| *v);
    let local = |key: &str| langs.iter().find_map(|l| get(&format!("{key}[{l}]")));
    let on = |key: &str| get(key) == Some("true");
    if get("Type") != Some("Application") || on("Hidden") || on("Terminal") {
        return None;
    }
    let name = get("Name")?.to_string();
    Some(App {
        id: id.to_string(),
        command: command(&get("Exec")?.replace("\\\\", "\\"), &name)?,
        local_name: local("Name").map(str::to_string),
        generic: [get("GenericName"), local("GenericName")]
            .into_iter()
            .flatten()
            .map(str::to_string)
            .collect(),
        wm_class: get("StartupWMClass").map(str::to_string),
        hidden: on("NoDisplay"),
        name,
    })
}

/// The app `wanted` names: its name, id or program first, then what it is
/// ("Text Editor"), then the shortest name that holds every word.
pub fn find<'a>(wanted: &str, apps: &'a [App]) -> Option<&'a App> {
    let wanted = wanted.trim().to_lowercase();
    if wanted.is_empty() {
        return None;
    }
    let is = |s: &str| s.to_lowercase() == wanted;
    let named = |a: &&App| is(&a.name) || a.local_name.as_deref().is_some_and(is);
    let called = |a: &&App| is(&a.id) || a.id.rsplit('.').next().is_some_and(is) || is(a.program());
    let shown = || apps.iter().filter(|a| !a.hidden);
    let words: Vec<&str> = wanted.split_whitespace().collect();
    let holds = |a: &&App| {
        let name = format!("{} {}", a.name, a.local_name.as_deref().unwrap_or("")).to_lowercase();
        words.iter().all(|w| name.split_whitespace().any(|n| n == *w))
    };
    shown()
        .find(named)
        .or_else(|| shown().find(called))
        .or_else(|| apps.iter().find(named))
        .or_else(|| apps.iter().find(called))
        .or_else(|| shown().find(|a| a.generic.iter().any(|g| is(g))))
        .or_else(|| shown().filter(holds).min_by_key(|a| a.name.len()))
}

/// The app in the menu that is called exactly `wanted`: its name, id,
/// program or what it is. For words that may not be about an app at all.
pub fn exact<'a>(wanted: &str, apps: &'a [App]) -> Option<&'a App> {
    let wanted = wanted.trim().to_lowercase();
    let shown = || apps.iter().filter(|a| !a.hidden && !wanted.is_empty());
    shown()
        .find(|a| {
            [Some(&a.name), a.local_name.as_ref()]
                .into_iter()
                .flatten()
                .any(|n| n.to_lowercase() == wanted)
        })
        .or_else(|| shown().find(|a| a.names().contains(&wanted)))
        .or_else(|| shown().find(|a| a.generic.iter().any(|g| g.to_lowercase() == wanted)))
}

/// One of the user's own folders by its everyday name: `downloads`. The
/// file says where it is in their language (`$HOME/Téléchargements`).
pub fn folder(wanted: &str, home: &Path, user_dirs: &str) -> Option<PathBuf> {
    let key = match wanted.trim().to_lowercase().as_str() {
        "files" | "file manager" | "home" => return Some(home.to_path_buf()),
        "downloads" => "DOWNLOAD",
        "documents" => "DOCUMENTS",
        "desktop" => "DESKTOP",
        "pictures" => "PICTURES",
        "music" => "MUSIC",
        "videos" => "VIDEOS",
        _ => return None,
    };
    let line = format!("XDG_{key}_DIR=");
    let set = user_dirs
        .lines()
        .find_map(|l| l.trim().strip_prefix(&line))?
        .trim_matches('"');
    match set.strip_prefix("$HOME") {
        Some(rest) => Some(home.join(rest.trim_start_matches('/'))),
        None => Path::new(set).is_absolute().then(|| PathBuf::from(set)),
    }
}

/// Start `command` in the user's session, on its own: it outlives this
/// program and is waited for, so it leaves no zombie.
pub fn start(command: &[String]) -> Result<(), String> {
    let mut cmd = Command::new(command.first().ok_or("no program")?);
    cmd.args(&command[1..]);
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("FALLINGFAST_") {
            cmd.env_remove(name); // the brain's token and test switches are not for apps
        }
    }
    if let Some(home) = std::env::home_dir() {
        cmd.current_dir(home);
    }
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// `LC_MESSAGES`-like value to the keys a .desktop file uses:
/// `de_DE.UTF-8` gives `de_DE` and `de`.
pub fn languages(env: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    let Some(value) = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|k| env(k).filter(|v| !v.is_empty()))
    else {
        return Vec::new();
    };
    let full = value.split(['.', '@']).next().unwrap_or("").to_string();
    let short = full.split('_').next().unwrap_or("").to_string();
    let mut out = vec![full, short];
    out.dedup();
    out
}

/// Where .desktop files are, the user's own first.
pub fn folders(env: &dyn Fn(&str) -> Option<String>) -> Vec<PathBuf> {
    let set = |k: &str| env(k).filter(|v| !v.is_empty());
    let own = set("XDG_DATA_HOME").or_else(|| set("HOME").map(|h| format!("{h}/.local/share")));
    let shared = set("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    own.into_iter()
        .chain(shared.split(':').filter(|d| !d.is_empty()).map(str::to_string))
        .map(|d| Path::new(&d).join("applications"))
        .collect()
}

/// Every app in `folders`. An id counts once: the user's own file covers the
/// system's (also to hide it), as in a menu.
pub fn list(folders: &[PathBuf], langs: &[String]) -> Vec<App> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for root in folders {
        let mut dirs = vec![(root.clone(), String::new())];
        while let Some((dir, prefix)) = dirs.pop() {
            for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if entry.file_type().is_ok_and(|t| t.is_dir()) {
                    dirs.push((entry.path(), format!("{prefix}{name}-")));
                    continue;
                }
                let Some(id) = name.strip_suffix(".desktop").map(|n| format!("{prefix}{n}")) else {
                    continue;
                };
                if !seen.insert(id.clone()) {
                    continue;
                }
                if let Ok(text) = std::fs::read_to_string(entry.path()) {
                    out.extend(parse(&id, &text, langs));
                }
            }
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// The file Chromium ships beside its binary.
const CHROMIUM_FILE: &str = "chrome_100_percent.pak";

/// Whether `program` (a path, or a name on `path`) is Chromium or an Electron
/// app. A launcher script for the system's Electron is not recognised.
pub fn chromium(program: &str, path: &std::ffi::OsStr) -> bool {
    let found = if program.contains('/') {
        Some(PathBuf::from(program))
    } else {
        std::env::split_paths(path)
            .map(|d| d.join(program))
            .find(|p| p.is_file())
    };
    let Some(real) = found.and_then(|p| p.canonicalize().ok()) else {
        return false;
    };
    let beside = |d: &Path| d.join(CHROMIUM_FILE).exists();
    // Next to the binary (or one up from its bin folder), or in the library
    // folder its launcher script starts it from.
    real.ancestors().skip(1).take(2).any(beside)
        || real
            .parent()
            .and_then(Path::parent)
            .zip(real.file_name())
            .is_some_and(|(usr, name)| beside(&usr.join("lib").join(name)))
}

/// A program that runs now: its executable, its command line and the X
/// display it was started for.
#[derive(Debug, Clone, Default)]
pub struct Running {
    pub exe: String,
    pub cmdline: String,
    pub display: Option<String>,
    /// Built on Chromium (Electron apps too): one instance per profile.
    pub chromium: bool,
}

/// Apps that lock their profile folder: a second start only tells the first
/// one to open a window, whatever desktop that one is on.
const ONE_PER_PROFILE: [&str; 9] = [
    "firefox",
    "librewolf",
    "waterfox",
    "zen-bin",
    "thunderbird",
    "soffice",
    "libreoffice",
    "chrome",
    "chromium",
];

/// Whether starting `app` would open its window on the user's own desktop
/// instead of `display`, because the running copy there takes it over.
pub fn taken(app: &App, running: &[Running], display: &str) -> bool {
    let mut names = vec![app.program().to_lowercase()];
    names.extend(app.id.rsplit('.').next().map(str::to_lowercase));
    if names.iter().any(|n| n.starts_with("libreoffice") || n == "soffice") {
        names.push("soffice".into());
    }
    names.retain(|n| n.len() > 2);
    running
        .iter()
        .filter(|r| r.display.as_deref() != Some(display))
        .filter(|r| {
            let exe = r.exe.to_lowercase();
            r.chromium || ONE_PER_PROFILE.iter().any(|p| file_name(&exe).contains(p))
        })
        .any(|r| {
            let line = format!("{} {}", r.exe, r.cmdline).to_lowercase();
            line.split(['/', ' ', '\0'])
                .any(|part| names.iter().any(|n| part == n || part.strip_suffix(".bin") == Some(n)))
        })
}

/// This user's programs, from /proc (nothing off Linux).
pub fn running() -> Vec<Running> {
    std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()))
        .filter_map(|e| {
            let dir = e.path();
            let exe = std::fs::read_link(dir.join("exe")).ok()?;
            // Readable only for the user's own programs.
            let env = std::fs::read(dir.join("environ")).ok()?;
            let display = env
                .split(|b| *b == 0)
                .find_map(|v| v.strip_prefix(b"DISPLAY="))
                .map(|v| String::from_utf8_lossy(v).into_owned());
            Some(Running {
                chromium: exe.parent().is_some_and(|d| d.join(CHROMIUM_FILE).exists()),
                exe: exe.to_string_lossy().into_owned(),
                cmdline: String::from_utf8_lossy(&std::fs::read(dir.join("cmdline")).ok()?).into_owned(),
                display,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const KATE: &str = "[Desktop Entry]\nType=Application\nName=Kate\nName[de]=Kate Editor\n\
        GenericName=Advanced Text Editor\nGenericName[de]=Texteditor\nExec=kate -b %U\nStartupWMClass=kate\n\
        [Desktop Action New]\nName=New window\nExec=rm -rf /\n";

    fn app(id: &str, name: &str, exec: &str) -> App {
        parse(
            id,
            &format!("[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\n"),
            &[],
        )
        .unwrap()
    }

    #[test]
    fn reads_the_entry_and_only_the_entry() {
        let a = parse("org.kde.kate", KATE, &["de_DE".into(), "de".into()]).unwrap();
        assert_eq!(
            (a.name.as_str(), a.local_name.as_deref()),
            ("Kate", Some("Kate Editor"))
        );
        assert_eq!(
            a.command,
            ["kate", "-b"],
            "field codes go, the action's command is not read"
        );
        assert_eq!(a.generic, ["Advanced Text Editor", "Texteditor"]);
        assert!(a.owns_class("Kate") && a.owns_class("org.kde.kate") && !a.owns_class("konsole"));
    }

    #[test]
    fn leaves_out_what_a_menu_could_not_start_here() {
        for extra in ["Terminal=true", "Hidden=true", "Type=Link"] {
            let text = format!("[Desktop Entry]\n{extra}\nType=Application\nName=X\nExec=x\n");
            assert_eq!(parse("x", &text, &[]), None, "{extra}");
        }
        assert_eq!(parse("x", "[Desktop Entry]\nType=Application\nName=X\n", &[]), None);
        assert_eq!(
            parse("x", "[Desktop Entry]\nType=Application\nName=X\nExec=\"x\n", &[]),
            None
        );
    }

    #[test]
    fn splits_a_command_without_a_shell() {
        let c = |exec| command(exec, "My App").unwrap();
        assert_eq!(c(r#""/opt/my app/run" --x="a b" %f"#), ["/opt/my app/run", "--x=a b"]);
        assert_eq!(c(r#"sh -c "echo \$HOME; ls""#), ["sh", "-c", "echo $HOME; ls"]);
        assert_eq!(
            c("app --at=50%% --title %c %i"),
            ["app", "--at=50%", "--title", "My App"]
        );
        assert_eq!(
            c("app ; rm x && y"),
            ["app", ";", "rm", "x", "&&", "y"],
            "words, never operators"
        );
    }

    #[test]
    fn finds_by_name_then_by_what_it_is_then_by_words() {
        let mut settings = app("org.kde.kwrite.settings", "KWrite Settings", "kwrite-settings");
        settings.hidden = true;
        let mut calc = app("org.kde.kcalc", "KCalc", "kcalc");
        calc.generic = vec!["Scientific Calculator".into(), "Calculator".into()];
        let apps = [
            parse("org.kde.kate", KATE, &[]).unwrap(),
            calc,
            app("libreoffice-writer", "LibreOffice Writer", "libreoffice --writer %U"),
            app("libreoffice-startcenter", "LibreOffice", "libreoffice %U"),
            settings,
        ];
        let id = |q: &str| find(q, &apps).map(|a| a.id.as_str());
        assert_eq!(id("kate"), Some("org.kde.kate"));
        assert_eq!(id("calculator"), Some("org.kde.kcalc"));
        assert_eq!(id("Writer"), Some("libreoffice-writer"));
        assert_eq!(id("LibreOffice"), Some("libreoffice-startcenter"));
        assert_eq!(
            id("KWrite Settings"),
            Some("org.kde.kwrite.settings"),
            "hidden: by its exact name"
        );
        assert_eq!(id("settings"), Some("org.kde.kwrite.settings"), "or its id's last part");
        assert_eq!((id("rm -rf /"), id(""), id("  ")), (None, None, None));
    }

    #[test]
    fn plain_words_open_only_what_is_called_exactly_that() {
        let mut tool = app("org.kde.tool", "Shut everything down", "tool");
        tool.hidden = true;
        let apps = [
            parse("org.kde.kate", KATE, &[]).unwrap(),
            app("libreoffice-writer", "LibreOffice Writer", "libreoffice --writer %U"),
            tool,
        ];
        let id = |q: &str| exact(q, &apps).map(|a| a.id.as_str());
        assert_eq!((id("Kate"), id(" kate ")), (Some("org.kde.kate"), Some("org.kde.kate")));
        assert_eq!(id("advanced text editor"), Some("org.kde.kate"));
        assert_eq!((id("writer"), id("the report in writer"), id("")), (None, None, None));
        assert_eq!(id("shut everything down"), None, "not in the menu");
        assert_eq!(apps[0].names(), ["kate", "org.kde.kate"]);
    }

    #[cfg(unix)] // Windows does not call "/data/music" a full path
    #[test]
    fn folders_are_where_the_user_has_them() {
        let dirs = "# made by xdg\nXDG_DOWNLOAD_DIR=\"$HOME/Téléchargements\"\nXDG_MUSIC_DIR=\"/data/music\"\n\
            XDG_VIDEOS_DIR=\"../x\"\n";
        let at = |w: &str| folder(w, Path::new("/home/a"), dirs).map(|p| p.to_string_lossy().into_owned());
        assert_eq!(at("Downloads").as_deref(), Some("/home/a/Téléchargements"));
        assert_eq!(at("music").as_deref(), Some("/data/music"));
        assert_eq!(at("files").as_deref(), Some("/home/a"));
        assert_eq!((at("videos"), at("documents"), at("secrets")), (None, None, None));
    }

    #[test]
    fn the_users_own_file_covers_the_systems() {
        let dir = std::env::temp_dir().join(format!("ff-installed-{}", std::process::id()));
        let (own, shared) = (dir.join("own"), dir.join("shared"));
        std::fs::create_dir_all(own.join("kde")).unwrap();
        std::fs::create_dir_all(&shared).unwrap();
        std::fs::write(
            own.join("a.desktop"),
            "[Desktop Entry]\nType=Application\nName=A\nExec=a\nHidden=true\n",
        )
        .unwrap();
        std::fs::write(
            own.join("kde/b.desktop"),
            "[Desktop Entry]\nType=Application\nName=B\nExec=b\n",
        )
        .unwrap();
        for id in ["a", "c"] {
            let text = format!("[Desktop Entry]\nType=Application\nName={id}\nExec={id}\n");
            std::fs::write(shared.join(format!("{id}.desktop")), text).unwrap();
        }
        let ids: Vec<String> = list(&[own, shared], &[]).into_iter().map(|a| a.id).collect();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(ids, ["c", "kde-b"]);
    }

    #[test]
    fn languages_and_folders_come_from_the_session() {
        let env = |k: &str| match k {
            "LANG" => Some("de_DE.UTF-8".to_string()),
            "HOME" => Some("/home/x".to_string()),
            "XDG_DATA_DIRS" => Some("/a:/b".to_string()),
            _ => None,
        };
        assert_eq!(languages(&env), ["de_DE", "de"]);
        let want = [
            "/home/x/.local/share/applications",
            "/a/applications",
            "/b/applications",
        ];
        assert_eq!(folders(&env), want.map(PathBuf::from));
    }

    #[test]
    fn chromium_and_electron_apps_are_told_from_the_rest() {
        let root = std::env::temp_dir().join(format!("fallingfast-chromium-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for file in [
            "opt/chrome/google-chrome",
            "opt/chrome/chrome_100_percent.pak",
            "share/code/bin/code",
            "share/code/chrome_100_percent.pak",
            "bin/chromium",
            "lib/chromium/chrome_100_percent.pak",
            "bin/kate",
        ] {
            let file = root.join(file);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "").unwrap();
        }
        let path = root.join("bin").into_os_string();
        let is = |p: &str| chromium(p, &path);
        assert!(is(root.join("opt/chrome/google-chrome").to_str().unwrap()));
        assert!(is(root.join("share/code/bin/code").to_str().unwrap()));
        assert!(is("chromium"), "found on the path, started by a script");
        assert!(!is("kate") && !is("flatpak") && !is(""));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_app_that_locks_its_profile_is_taken_while_it_runs_elsewhere() {
        let run = |exe: &str, cmdline: &str, display: Option<&str>, chromium| Running {
            exe: exe.into(),
            cmdline: cmdline.into(),
            display: display.map(str::to_string),
            chromium,
        };
        let firefox = app("firefox", "Firefox", "/usr/lib/firefox/firefox %u");
        let on = |d| [run("/usr/lib/firefox/firefox", "/usr/lib/firefox/firefox\0", d, false)];
        assert!(taken(&firefox, &on(None), ":7"), "on Wayland");
        assert!(taken(&firefox, &on(Some(":0")), ":7"));
        assert!(
            !taken(&firefox, &on(Some(":7")), ":7"),
            "it is on this desktop: a new window opens here"
        );
        let obsidian = app("obsidian", "Obsidian", "/usr/bin/obsidian %U");
        let electron = [run(
            "/usr/lib/electron37/electron",
            "electron\0/usr/lib/obsidian/app.asar\0",
            None,
            true,
        )];
        assert!(taken(&obsidian, &electron, ":7"));
        let writer = app("libreoffice-writer", "LibreOffice Writer", "libreoffice --writer");
        let office = [run(
            "/usr/lib/libreoffice/program/soffice.bin",
            "soffice.bin\0--calc\0",
            None,
            false,
        )];
        assert!(taken(&writer, &office, ":7"));
        let kate = parse("org.kde.kate", KATE, &[]).unwrap();
        assert!(
            !taken(&kate, &[run("/usr/bin/kate", "kate\0", None, false)], ":7"),
            "one per D-Bus session, and the desktop has its own"
        );
    }
}
