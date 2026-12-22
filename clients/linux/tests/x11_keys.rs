//! Typing characters no key has, against an Xvfb of this test's own. Skipped
//! where Xvfb is not installed.

#![cfg(target_os = "linux")]

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

use fallingfast_client_core::backend::Input;
use fallingfast_client_core::plan::PlannedEvent;
use fallingfast_client_core::protocol::Mode;
use fallingfast_linux::x11::{Server, X11, XTestInput};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::ConnectionExt;

struct Xvfb(Child);

impl Drop for Xvfb {
    fn drop(&mut self) {
        // Asked, so it takes its socket and lock file with it.
        let _ = Command::new("kill").arg(self.0.id().to_string()).status();
        let _ = self.0.wait();
    }
}

#[test]
fn every_character_can_be_typed_and_the_keyboard_is_given_back() {
    let spawned = Command::new("Xvfb")
        .args(["-displayfd", "1", "-nolisten", "tcp", "-noreset"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = spawned else {
        eprintln!("skipped: no Xvfb");
        return;
    };
    let out = child.stdout.take().unwrap();
    let _xvfb = Xvfb(child);
    let mut line = String::new();
    BufReader::new(out).read_line(&mut line).unwrap();
    let display = line.trim().parse().expect("Xvfb did not start");
    let server = Server {
        display,
        cookie: [0; 16],
    };
    let (look, _) = x11rb::connect(Some(&format!(":{display}"))).unwrap();
    let map = || {
        let s = look.setup();
        let count = s.max_keycode - s.min_keycode + 1;
        look.get_keyboard_mapping(s.min_keycode, count)
            .unwrap()
            .reply()
            .unwrap()
            .keysyms
    };
    let before = map();

    let mut input = XTestInput::new(X11::open(&server).unwrap()).unwrap();
    // More different characters than a keyboard has keys.
    let text: String = (0x4e00..0x4e00 + 300).filter_map(char::from_u32).collect();
    input
        .post(&[PlannedEvent::Unicode { text }], Mode::Drive, None)
        .expect("typed");
    drop(input);
    assert!(map() == before, "borrowed keys were not given back");
}
