//! The apps of the Start menu, started by name as a click there does: the
//! shell's own list (desktop and Store apps alike) and the shell's own way
//! to start one, so no path and no command line is made up here.

use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{
    BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, KF_FLAG_DEFAULT, SHGetKnownFolderItem, SIGDN,
    SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, w};

/// Each app's name and the id the shell starts it by. COM must be up on the
/// calling thread.
pub fn list() -> Result<Vec<(String, String)>, String> {
    let failed = |e: windows::core::Error| format!("the list of apps: {e}");
    let mut out = Vec::new();
    // SAFETY: plain COM calls on interfaces this function owns.
    unsafe {
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None).map_err(failed)?;
        let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems).map_err(failed)?;
        loop {
            let (mut next, mut got) = ([None], 0);
            if items.Next(&mut next, Some(&mut got)).is_err() || got == 0 {
                break;
            }
            let Some(item) = next[0].take() else { break };
            if let (Some(name), Some(id)) = (
                text(&item, SIGDN_NORMALDISPLAY),
                text(&item, SIGDN_PARENTRELATIVEPARSING),
            ) {
                out.push((name, id));
            }
        }
    }
    Ok(out)
}

fn text(item: &IShellItem, kind: SIGDN) -> Option<String> {
    // SAFETY: the shell allocates the string; it is copied, then freed once.
    unsafe {
        let raw = item.GetDisplayName(kind).ok()?;
        let text = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0 as *const _));
        text.filter(|t| !t.is_empty())
    }
}

/// Start the app with this id from [`list`].
pub fn start(id: &str) -> Result<(), String> {
    run(&format!("shell:AppsFolder\\{id}"))
}

/// One of the user's own folders by its everyday name, as a shell address.
pub fn folder(wanted: &str) -> Option<&'static str> {
    Some(match wanted.trim().to_lowercase().as_str() {
        "files" | "file manager" | "home" => "shell:UsersFilesFolder",
        "downloads" => "shell:Downloads",
        "documents" => "shell:Personal",
        "desktop" => "shell:Desktop",
        "pictures" => "shell:My Pictures",
        "music" => "shell:My Music",
        "videos" => "shell:My Video",
        _ => return None,
    })
}

/// Have the shell open `what`: an address made by [`start`] or [`folder`].
pub fn run(what: &str) -> Result<(), String> {
    // SAFETY: the strings live through the call.
    let code = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(what),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    // Over 32 means it was started; the rest are error codes.
    match code.0 as isize {
        33.. => Ok(()),
        code => Err(format!("Windows could not open it (code {code})")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On the real shell: the list is there and every entry can be named.
    #[test]
    fn the_start_menu_has_apps_with_ids() {
        std::thread::spawn(|| {
            crate::win::init().unwrap();
            let apps = list().unwrap();
            assert!(!apps.is_empty(), "no app in the Start menu");
            assert!(apps.iter().all(|(name, id)| !name.is_empty() && !id.is_empty()));
        })
        .join()
        .unwrap();
    }

    #[test]
    fn only_known_folders_have_an_address() {
        assert_eq!(folder(" Downloads "), Some("shell:Downloads"));
        assert_eq!(folder("System32"), None);
    }
}
