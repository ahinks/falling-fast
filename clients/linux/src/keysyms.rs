//! Key names (the brain's `press` grammar) to X keysyms, and pointer buttons
//! to X button numbers and evdev codes. Pure, so it is tested on any OS.
//!
//! XTest (X11 drive mode) needs a keycode: the backend looks the keysym up
//! in the keyboard map. The RemoteDesktop portal (Wayland drive mode) takes
//! the keysym itself.

use fallingfast_client_core::lines::Button;

const NAMED: &[(&str, u32)] = &[
    // The brain names keys the macOS way: "delete" is backspace.
    ("delete", 0xff08),
    ("backspace", 0xff08),
    ("tab", 0xff09),
    ("return", 0xff0d),
    ("enter", 0xff0d),
    ("escape", 0xff1b),
    ("esc", 0xff1b),
    ("forwarddelete", 0xffff),
    ("home", 0xff50),
    ("left", 0xff51),
    ("up", 0xff52),
    ("right", 0xff53),
    ("down", 0xff54),
    ("pageup", 0xff55),
    ("pagedown", 0xff56),
    ("end", 0xff57),
    ("insert", 0xff63),
    ("help", 0xff6a),
    ("space", 0x0020),
    ("capslock", 0xffe5),
    ("shift", 0xffe1),
    ("rightshift", 0xffe2),
    ("control", 0xffe3),
    ("ctrl", 0xffe3),
    ("rightcontrol", 0xffe4),
    ("option", 0xffe9),
    ("alt", 0xffe9),
    ("rightoption", 0xffea),
    // cmd is the Super key, as on Windows. With `platform: "linux"` the brain
    // plans ctrl shortcuts instead.
    ("cmd", 0xffeb),
    ("win", 0xffeb),
    ("super", 0xffeb),
    ("rightcmd", 0xffec),
    ("mute", 0x1008ff12),
    ("volumedown", 0x1008ff11),
    ("volumeup", 0x1008ff13),
];

pub const ESCAPE: u32 = 0xff1b;

/// Modifier keysyms: drive input must not start while the user holds one.
pub const MODIFIERS: [u32; 8] = [0xffe1, 0xffe2, 0xffe3, 0xffe4, 0xffe9, 0xffea, 0xffeb, 0xffec];

/// A keysym for one character: Latin-1 maps to itself, the rest of Unicode
/// to 0x0100_0000 + code point (the X convention).
pub fn char_keysym(c: char) -> Option<u32> {
    let cp = c as u32;
    match c {
        '\n' => Some(0xff0d),
        '\t' => Some(0xff09),
        _ if c.is_control() => None,
        _ if (0x20..=0x7e).contains(&cp) || (0xa0..=0xff).contains(&cp) => Some(cp),
        _ => Some(0x0100_0000 + cp),
    }
}

pub fn keysym(key: &str) -> Result<u32, String> {
    let k = key.to_ascii_lowercase();
    if let Some((_, sym)) = NAMED.iter().find(|(n, _)| *n == k) {
        return Ok(*sym);
    }
    if let Some(n) = k.strip_prefix('f').and_then(|n| n.parse::<u32>().ok())
        && (1..=12).contains(&n)
    {
        return Ok(0xffbe + n - 1);
    }
    let mut chars = k.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => char_keysym(c).ok_or(format!("unsupported Linux key: {key}")),
        _ => Err(format!("unsupported Linux key: {key}")),
    }
}

/// X core pointer button numbers. Scroll is 4/5 (vertical) and 6/7 (horizontal).
pub fn x_button(b: Button) -> u8 {
    match b {
        Button::Left => 1,
        Button::Middle => 2,
        Button::Right => 3,
    }
}

/// Wheel lines (positive up or left, as `PlannedEvent::Scroll`) as X button
/// clicks: 4 up, 5 down, 6 left, 7 right. A click is one notch, three lines
/// (`LINES_PER_NOTCH`, the brain's 120 px `NOTCH_PX`), rounded to the nearest
/// notch, at least one for any non-zero distance and at most 100.
pub fn scroll_buttons(dx: i64, dy: i64) -> Vec<(u8, u32)> {
    use fallingfast_client_core::plan::LINES_PER_NOTCH;
    let notches = |lines: i64| {
        let n = lines.unsigned_abs().saturating_add(LINES_PER_NOTCH as u64 / 2) / LINES_PER_NOTCH as u64;
        n.clamp(1, 100) as u32
    };
    let mut out = Vec::new();
    if dy != 0 {
        out.push((if dy > 0 { 4 } else { 5 }, notches(dy)));
    }
    if dx != 0 {
        out.push((if dx > 0 { 6 } else { 7 }, notches(dx)));
    }
    out
}

/// One key of the XKB map: per layout, `width` symbols, unshifted first.
pub struct MapKey {
    pub code: u8,
    /// XKB group info: the number of layouts, and what one past them does.
    pub group_info: u8,
    pub width: u8,
    pub syms: Vec<u32>,
}

/// Where `keysym` is typed: the keycode, whether Shift is needed, and the
/// layout to type it in. The `active` layout wins, so another is named only
/// when the active one has no such key.
pub fn place(keys: &[MapKey], active: u8, keysym: u32) -> Option<(u8, bool, u8)> {
    let at = |group: u8| {
        keys.iter()
            .filter_map(|k| {
                let count = k.group_info & 0x0f;
                let own = match group {
                    g if count == 0 || g < count => g,
                    _ if k.group_info & 0xc0 == 0x40 => count - 1,
                    _ if k.group_info & 0xc0 == 0x80 => (k.group_info >> 4) & 3,
                    g => g % count,
                };
                let first = usize::from(own) * usize::from(k.width);
                let level = k.syms.get(first..)?.iter().take(k.width.min(2).into());
                let shift = level.into_iter().position(|s| *s == keysym)?;
                Some((k.code, shift == 1, group))
            })
            .min_by_key(|(_, shift, _)| *shift)
    };
    at(active).or_else(|| (0..4).find_map(at))
}

/// A letter Caps Lock would turn into its capital.
pub fn has_case(keysym: u32) -> bool {
    let code = match keysym {
        0x20..=0xff => keysym,
        0x0100_0000.. => keysym - 0x0100_0000,
        _ => return false,
    };
    char::from_u32(code).is_some_and(|c| c.is_lowercase() || c.is_uppercase())
}

/// linux/input-event-codes.h BTN_LEFT, BTN_RIGHT, BTN_MIDDLE (the RemoteDesktop portal).
pub fn evdev_button(b: Button) -> i32 {
    match b {
        Button::Left => 0x110,
        Button::Right => 0x111,
        Button::Middle => 0x112,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_character_is_typed_in_the_layout_that_has_it() {
        let key = |code, group_info, syms: &[u32]| MapKey {
            code,
            group_info,
            width: 2,
            syms: syms.to_vec(),
        };
        // "us,ru": two layouts on the letter key, one on Return.
        let keys = [key(38, 2, &[0x61, 0x41, 0x6c6, 0x6e6]), key(36, 1, &[0xff0d, 0xff0d])];
        assert_eq!(place(&keys, 0, 0x41), Some((38, true, 0)));
        assert_eq!(place(&keys, 1, 0x61), Some((38, false, 0)), "the Latin layout");
        assert_eq!(place(&keys, 1, 0x6c6), Some((38, false, 1)));
        assert_eq!(place(&keys, 1, 0xff0d), Some((36, false, 1)), "one layout wraps");
        assert_eq!(place(&keys, 0, 0x62), None);
        assert!(has_case(0x61) && has_case(0xc9) && has_case(0x0100_0444));
        assert!(!has_case(0x31) && !has_case(0xff0d) && !has_case(0x0100_20ac));
    }

    /// Every name the brain lets through (act/keys.py): one a client does not
    /// know stops the task.
    #[test]
    fn every_key_name_of_the_brain_works() {
        let brain = include_str!("../../../src/fallingfast/act/keys.py");
        let tables = brain
            .split_once("KEY_CODES")
            .unwrap()
            .1
            .split_once("MODIFIER_FLAGS")
            .unwrap()
            .0;
        let names: Vec<&str> = tables
            .lines()
            .filter_map(|l| l.trim().strip_prefix('"')?.split_once("\": ").map(|(name, _)| name))
            // Not a Mac's own key, those the brain wants by name, and an escaped backslash.
            .filter(|n| !["fn", "+", ",", "\\\\"].contains(n))
            .collect();
        assert!(names.len() > 100 && names.contains(&"del"), "{names:?}");
        for name in names {
            let fallingfast_client_core::lines::Line::Press { keys } =
                fallingfast_client_core::lines::parse(&format!("press {name}")).unwrap()
            else {
                panic!("{name}")
            };
            assert!(keysym(&keys[0]).is_ok(), "{name}");
        }
    }

    #[test]
    fn names_chars_and_buttons() {
        assert_eq!(keysym("Return"), Ok(0xff0d));
        assert_eq!(keysym("delete"), Ok(0xff08), "macOS delete is backspace");
        assert_eq!(keysym("forwarddelete"), Ok(0xffff));
        assert_eq!(keysym("cmd"), Ok(0xffeb));
        assert_eq!(keysym("f12"), Ok(0xffc9));
        assert_eq!(keysym("a"), Ok(0x61));
        assert_eq!(keysym("/"), Ok(0x2f));
        assert!(keysym("f13").is_err());
        assert!(keysym("hyper").is_err());
        assert_eq!(char_keysym('é'), Some(0xe9));
        assert_eq!(char_keysym('€'), Some(0x0100_20ac));
        assert_eq!(char_keysym('\u{7}'), None);
        // Lines, positive up and left; a click is a notch of three lines.
        assert_eq!(scroll_buttons(0, 9), vec![(4, 3)]);
        assert_eq!(scroll_buttons(-2, -1), vec![(5, 1), (7, 1)]);
        assert_eq!(scroll_buttons(-5, 0), vec![(7, 2)]);
        assert_eq!(scroll_buttons(0, i64::MIN), vec![(5, 100)]);
        assert_eq!(x_button(Button::Right), 3);
        assert_eq!(evdev_button(Button::Left), 0x110);
        assert!(MODIFIERS.contains(&keysym("ctrl").unwrap()));
    }
}
