//! An answer the person wants to keep: "save the answer to a file", or Save
//! on its card. A plain text file in Documents, in a folder of our own;
//! nothing that is there is ever written over.

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};

/// The folder in Documents.
const FOLDER: &str = "Falling Fast";
/// An answer longer than this does not fit the card's one line.
const LINE: usize = 60;

/// The card shows it whole, with Copy and Save.
pub fn is_long(answer: &str) -> bool {
    let answer = answer.trim();
    answer.contains('\n') || answer.chars().count() > LINE
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    Copy,
    Save,
}

/// "save the answer to a file", "copy your reply": what to do with the last
/// answer. Only these words: "save that" can mean the open document.
pub fn asked(request: &str) -> Option<Keep> {
    let words: Vec<String> = request
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase())
        .filter(|w| !w.is_empty() && w != "please")
        .collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let [verb, whose, what, rest @ ..] = words.as_slice() else {
        return None;
    };
    if !matches!(*whose, "the" | "that" | "this" | "your" | "last") || !matches!(*what, "answer" | "reply") {
        return None;
    }
    let to = match rest {
        [] => "",
        ["to" | "in" | "into" | "as", "a" | "the" | "my", "text", to] => to,
        ["to" | "in" | "into" | "as", "a" | "the" | "my", to] | ["to" | "in" | "into" | "as", to] => to,
        _ => return None,
    };
    match (*verb, to) {
        ("copy", "" | "clipboard") => Some(Keep::Copy),
        ("save", "" | "file" | "documents") => Some(Keep::Save),
        _ => None,
    }
}

/// A file name from the request. No separators, no dots at the ends, and not
/// one of the names Windows keeps for itself.
fn name(request: &str) -> String {
    let plain: String = request
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                ' '
            }
        })
        .collect();
    let mut name = String::new();
    for word in plain.split_whitespace() {
        if name.chars().count() + word.chars().count() >= 60 {
            break;
        }
        if !name.is_empty() {
            name.push(' ');
        }
        name.push_str(word);
    }
    let upper = name.to_uppercase();
    let port = |p: &str| {
        upper
            .strip_prefix(p)
            .is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
    };
    if name.is_empty() || matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL") || port("COM") || port("LPT") {
        return "Answer".into();
    }
    name
}

/// Writes it and says where. `documents` is the person's own folder.
pub fn save(documents: &Path, request: &str, answer: &str) -> Result<PathBuf, String> {
    let folder = documents.join(FOLDER);
    let failed = |e: std::io::Error| format!("The answer could not be saved in {}: {e}.", folder.display());
    if documents.as_os_str().is_empty() {
        return Err("The answer could not be saved: there is no Documents folder.".into());
    }
    fs::create_dir_all(&folder).map_err(failed)?;
    let name = name(request);
    for n in 1..1000 {
        let file = folder.join(if n == 1 {
            format!("{name}.txt")
        } else {
            format!("{name} {n}.txt")
        });
        match OpenOptions::new().write(true).create_new(true).open(&file) {
            Ok(mut open) => {
                return open
                    .write_all(format!("{}\n\n{}\n", request.trim(), answer.trim()).as_bytes())
                    .map(|()| file)
                    .map_err(failed);
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(failed(e)),
        }
    }
    Err(format!(
        "The answer could not be saved: {} is full of it.",
        folder.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_words_about_the_answer_count() {
        for (words, want) in [
            ("Save the answer.", Some(Keep::Save)),
            ("save that answer to a file please", Some(Keep::Save)),
            ("Save your reply as a text file", Some(Keep::Save)),
            ("save the answer to my documents", Some(Keep::Save)),
            ("copy the answer", Some(Keep::Copy)),
            ("copy that reply to the clipboard", Some(Keep::Copy)),
            ("save that", None),
            ("save the file", None),
            ("save the answer in cell B2", None),
            ("save the answer sheet", None),
            ("copy the answer to a file", None),
            ("delete the answer", None),
        ] {
            assert_eq!(asked(words), want, "{words}");
        }
    }

    #[test]
    fn a_long_answer_or_one_of_several_lines_is_shown_whole() {
        assert!(!is_long("It is 27 months."));
        assert!(is_long("One\nTwo"));
        assert!(is_long(&"word ".repeat(20)));
    }

    #[test]
    fn names_are_safe_everywhere() {
        assert_eq!(name("What's in ../../etc/passwd?"), "What s in etc passwd");
        assert_eq!(name("con"), "Answer");
        assert_eq!(name("LPT1"), "Answer");
        assert_eq!(name("Find C:\\x: *?"), "Find C x");
        assert_eq!(name("???"), "Answer");
        assert!(name(&"longish ".repeat(40)).chars().count() <= 60);
        assert_eq!(name("Was kostet das für Ünal"), "Was kostet das für Ünal");
    }

    #[test]
    fn nothing_is_written_over() {
        let home = std::env::temp_dir().join(format!("fallingfast-answers-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        let first = save(&home, "compare the trains", "The 9:05 is cheapest.").unwrap();
        let second = save(&home, "compare the trains", "Now the 10:05 is.").unwrap();
        assert_eq!(first, home.join("Falling Fast").join("compare the trains.txt"));
        assert_eq!(second, home.join("Falling Fast").join("compare the trains 2.txt"));
        assert_eq!(
            fs::read_to_string(first).unwrap(),
            "compare the trains\n\nThe 9:05 is cheapest.\n"
        );
        assert!(save(Path::new(""), "x", "y").is_err());
        fs::remove_dir_all(&home).unwrap();
    }
}
