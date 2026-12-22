//! The skill that teaches another AI to hand whole tasks to Falling Fast
//! (skills/falling-fast), put where Claude Code reads the user's skills. Only
//! when they press the button, and what stood there before is kept beside it.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const SKILL: &str = include_str!("../../../skills/falling-fast/SKILL.md");

/// Claude Code's folder, if it has been used here.
pub fn claude_folder() -> Option<PathBuf> {
    let folder = match std::env::var_os("CLAUDE_CONFIG_DIR").filter(|d| !d.is_empty()) {
        Some(set) => PathBuf::from(set),
        None => std::env::home_dir()?.join(".claude"),
    };
    folder.is_dir().then_some(folder)
}

fn file(claude: &Path) -> PathBuf {
    claude.join("skills/falling-fast/SKILL.md")
}

/// Git on Windows may check the file out with other line ends.
fn same(a: &str, b: &str) -> bool {
    a.lines().eq(b.lines())
}

/// What the button offers: "add", "update", "current" (no button), or ""
/// without Claude Code.
pub fn state(claude: Option<&Path>) -> &'static str {
    let Some(claude) = claude else { return "" };
    match fs::read_to_string(file(claude)) {
        Ok(there) if same(&there, SKILL) => "current",
        Ok(_) => "update",
        Err(e) if e.kind() == io::ErrorKind::NotFound => "add",
        Err(_) => "update",
    }
}

/// Write it. Another version that stood there becomes SKILL.md.old.
pub fn add(claude: Option<&Path>) -> Result<(), String> {
    let claude = claude.ok_or("Claude Code has not been used on this computer yet.")?;
    let file = file(claude);
    let folder = file.parent().ok_or("There is no folder for it.")?;
    let linked = |p: &Path| p.symlink_metadata().is_ok_and(|m| m.is_symlink());
    if linked(folder) || linked(&file) {
        return Err(format!(
            "{} is a link, so it was left alone. Update what it points to.",
            folder.display()
        ));
    }
    let write = || {
        fs::create_dir_all(folder)?;
        if file.exists() {
            fs::rename(&file, file.with_extension("md.old"))?;
        }
        fs::write(&file, SKILL)
    };
    write().map_err(|e| format!("The skill could not be written to {}: {e}.", folder.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fallingfast-skill-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("a folder");
        dir
    }

    #[test]
    fn it_is_added_updated_and_what_was_there_is_kept() {
        let home = temp("add");
        let claude = home.as_path();
        assert_eq!(state(None), "");
        assert!(add(None).is_err());
        assert_eq!(state(Some(claude)), "add");
        add(Some(claude)).expect("added");
        assert_eq!(state(Some(claude)), "current");
        assert!(SKILL.contains("name: falling-fast"));

        fs::write(file(claude), "my own words").expect("changed");
        assert_eq!(state(Some(claude)), "update");
        add(Some(claude)).expect("updated");
        assert_eq!(state(Some(claude)), "current");
        let old = file(claude).with_extension("md.old");
        assert_eq!(fs::read_to_string(old).expect("kept"), "my own words");
        let _ = fs::remove_dir_all(&home);
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_folder_is_left_alone() {
        let home = temp("link");
        let mine = home.join("mine");
        fs::create_dir_all(&mine).expect("made");
        fs::write(mine.join("SKILL.md"), "my checkout").expect("written");
        fs::create_dir_all(home.join("skills")).expect("made");
        std::os::unix::fs::symlink(&mine, home.join("skills/falling-fast")).expect("linked");
        assert!(add(Some(&home)).expect_err("refused").contains("is a link"));
        assert_eq!(fs::read_to_string(mine.join("SKILL.md")).expect("there"), "my checkout");
        let _ = fs::remove_dir_all(&home);
    }
}
