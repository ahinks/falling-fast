//! A pointer and a keyboard on a KWin of our own, through its
//! `org_kde_kwin_fake_input` Wayland protocol. Only that private KWin is told
//! to allow it (`kwin_desk`), and the socket connected to is its own.
//!
//! The few messages it takes are written here by hand: a Wayland message is
//! the object's id, then size and opcode, then 32 bit words.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::thread;
use std::time::Duration;

use crate::input::{Hid, Op};
use crate::keysyms;

const DISPLAY: u32 = 1;
const INTERFACE: &str = "org_kde_kwin_fake_input";
/// Keys by keysym, so any character can be typed whatever the layout.
const VERSION: u32 = 6;
/// What one wheel line is to libinput.
const LINE: f64 = 15.0;
const WAIT: Duration = Duration::from_secs(5);

/// The requests of `org_kde_kwin_fake_input` used here, by opcode.
const AUTHENTICATE: u16 = 0;
const BUTTON: u16 = 2;
const AXIS: u16 = 3;
const MOTION_ABSOLUTE: u16 = 9;
const KEYSYM: u16 = 12;

fn e(err: std::io::Error) -> String {
    format!("its desktop's input: {err}")
}

fn word(v: u32) -> [u8; 4] {
    v.to_ne_bytes()
}

/// A Wayland fixed point number (24.8).
fn fixed(v: f64) -> u32 {
    ((v * 256.0).round() as i32) as u32
}

/// A string argument: its length with the NUL, then padded to a word.
fn string(s: &str) -> Vec<u8> {
    let mut out = word(s.len() as u32 + 1).to_vec();
    out.extend(s.bytes());
    out.resize(4 + (s.len() + 4) / 4 * 4, 0);
    out
}

fn message(object: u32, opcode: u16, args: &[u8]) -> Vec<u8> {
    let mut out = word(object).to_vec();
    out.extend(word(((8 + args.len() as u32) << 16) | u32::from(opcode)));
    out.extend(args);
    out
}

/// The `name` and version of `wanted` in a `wl_registry.global` event.
fn global(args: &[u8], wanted: &str) -> Option<(u32, u32)> {
    let at = |i: usize| Some(u32::from_ne_bytes(args.get(i..i + 4)?.try_into().ok()?));
    let (name, len) = (at(0)?, at(4)? as usize);
    let text = args.get(8..8 + len.checked_sub(1)?)?;
    (text == wanted.as_bytes()).then_some((name, at(8 + len.div_ceil(4) * 4)?))
}

/// The axis (0 up and down, 1 left and right) and way of an X wheel button.
fn axis(x_button: u8) -> (u32, f64) {
    match x_button {
        4 => (0, -LINE),
        5 => (0, LINE),
        6 => (1, -LINE),
        _ => (1, LINE),
    }
}

pub struct FakeInput {
    socket: UnixStream,
    next: u32,
    device: u32,
}

impl FakeInput {
    pub fn connect(path: &Path) -> Result<FakeInput, String> {
        let socket = UnixStream::connect(path).map_err(e)?;
        socket.set_read_timeout(Some(WAIT)).map_err(e)?;
        socket.set_write_timeout(Some(WAIT)).map_err(e)?;
        let mut out = FakeInput {
            socket,
            next: DISPLAY + 1,
            device: 0,
        };
        let registry = out.id();
        out.send(DISPLAY, 1, &word(registry))?; // wl_display.get_registry
        let found = out
            .sync()?
            .iter()
            .filter(|(from, opcode, _)| *from == registry && *opcode == 0)
            .find_map(|(_, _, args)| global(args, INTERFACE));
        let (name, version) = found.ok_or("this KWin has no fake input")?;
        if version < VERSION {
            return Err("this KWin is too old to type into (it needs keys by keysym)".into());
        }
        out.device = out.id();
        let mut bind = word(name).to_vec();
        bind.extend(string(INTERFACE));
        bind.extend(word(VERSION));
        bind.extend(word(out.device));
        out.send(registry, 0, &bind)?;
        let mut hello = string("Falling Fast");
        hello.extend(string("its own desktop"));
        out.send(out.device, AUTHENTICATE, &hello)?;
        out.sync()?;
        Ok(out)
    }

    fn id(&mut self) -> u32 {
        self.next += 1;
        self.next - 1
    }

    fn send(&mut self, object: u32, opcode: u16, args: &[u8]) -> Result<(), String> {
        self.socket.write_all(&message(object, opcode, args)).map_err(e)
    }

    fn event(&mut self) -> Result<(u32, u16, Vec<u8>), String> {
        let mut head = [0; 8];
        self.socket.read_exact(&mut head).map_err(e)?;
        let object = u32::from_ne_bytes([head[0], head[1], head[2], head[3]]);
        let rest = u32::from_ne_bytes([head[4], head[5], head[6], head[7]]);
        let mut args = vec![0; (rest >> 16).saturating_sub(8) as usize];
        self.socket.read_exact(&mut args).map_err(e)?;
        Ok((object, rest as u16, args))
    }

    /// Wait until KWin has handled all that was sent; the events until then.
    fn sync(&mut self) -> Result<Vec<(u32, u16, Vec<u8>)>, String> {
        let done = self.id();
        self.send(DISPLAY, 0, &word(done))?; // wl_display.sync
        let mut seen = Vec::new();
        loop {
            let event = self.event()?;
            match event {
                (object, _, _) if object == done => return Ok(seen),
                (DISPLAY, 0, _) => return Err("its desktop's KWin refused the input".into()),
                _ => seen.push(event),
            }
        }
    }

    fn pair(&mut self, opcode: u16, a: u32, b: u32) -> Result<(), String> {
        let mut args = word(a).to_vec();
        args.extend(word(b));
        self.send(self.device, opcode, &args)
    }
}

impl Hid for FakeInput {
    fn name(&self) -> &'static str {
        "kwin-fake-input"
    }

    fn send(&mut self, op: &Op) -> Result<(), String> {
        match *op {
            Op::Motion { x, y } => self.pair(MOTION_ABSOLUTE, fixed(x), fixed(y))?,
            Op::Button { button, press } => {
                self.pair(BUTTON, keysyms::evdev_button(button) as u32, press.into())?;
            }
            Op::Scroll { x_button, count } => {
                let (axis, step) = axis(x_button);
                for _ in 0..count {
                    self.pair(AXIS, axis, fixed(step))?;
                }
            }
            Op::Key { keysym, press } => self.pair(KEYSYM, keysym, press.into())?,
            Op::Sleep { ms } => thread::sleep(Duration::from_millis(ms)),
        }
        // One at a time: a key borrowed for a character is in place before the next.
        self.sync().map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_carries_its_size_and_opcode() {
        let got = message(3, 9, &word(fixed(1.5)));
        assert_eq!(got.len(), 12);
        assert_eq!(got[4..8], word((12 << 16) | 9));
        assert_eq!(got[8..], word(384));
        assert_eq!(fixed(-15.0) as i32, -3840);
    }

    #[test]
    fn a_global_is_found_by_its_whole_name() {
        let mut args = word(40).to_vec();
        args.extend(string(INTERFACE));
        args.extend(word(6));
        assert_eq!(string(INTERFACE).len(), 4 + 24);
        assert_eq!(global(&args, INTERFACE), Some((40, 6)));
        assert_eq!(global(&args, "org_kde_kwin"), None);
        assert_eq!(global(&args[..6], INTERFACE), None);
    }
}
