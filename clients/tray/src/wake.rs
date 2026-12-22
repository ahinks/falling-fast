//! "Hey falling fast": the optional wake phrase, off by default.
//!
//! While it is on, the microphone stays open and what it hears goes to a
//! small program on this computer (`src/fallingfast/audio/wake.py` of the
//! repository, installed like the local engines: its own folder, only when
//! the person turns it on). That program writes no audio and opens no
//! connection; it only says when it heard the phrase. From then on the sound
//! is kept as if push to talk were held, until the person has stopped
//! talking ([`Ears`]), and goes the way of any other spoken request. Sound
//! from before the phrase is dropped after half a second.
//!
//! Plain Rust, tested without Qt, a microphone or the program.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};

use crate::engines::{self, Cancel, Layout, Progress, Step};
use crate::tied::spawn_tied_to_parent;
use crate::voice::{Kind, MicDevice, Recording};

/// What the program takes: 16 bit, mono, at this rate.
pub const RATE: u32 = 16_000;
/// The program, started from its own folder.
const SCRIPT: &str = include_str!("../../../src/fallingfast/audio/wake.py");
/// The versions its `wake` extra pins (pyproject.toml; a test compares them).
const PACKAGES: [&str; 3] = ["sherpa-onnx==2.0.4", "sherpa-onnx-core==2.0.4", "numpy==2.5.5"];
/// Only the download uses it.
const HTTPX: &str = "httpx==0.29.0";
const PYTHON: &str = "3.13";
/// About what turning it on downloads (Python, the engine and the model).
pub const DOWNLOAD_BYTES: u64 = 85_000_000;

// ------------------------------------------------------------------ installing

/// The folder it is installed in, under the local engines' folder.
pub fn layout(engines: &Path) -> Layout {
    Layout::new(engines.join("wake"))
}

fn script(layout: &Layout) -> PathBuf {
    layout.root.join("wake.py")
}

fn model(layout: &Layout) -> PathBuf {
    layout.root.join("model")
}

/// Written last, with what was installed: another version installs again.
fn marker(layout: &Layout) -> PathBuf {
    layout.root.join("installed.txt")
}

fn versions() -> String {
    format!("{} {HTTPX} python {PYTHON}\n", PACKAGES.join(" "))
}

pub fn installed(layout: &Layout) -> bool {
    std::fs::read_to_string(marker(layout)).is_ok_and(|text| text == versions())
}

fn steps(layout: &Layout, uv: &Path) -> Vec<Step> {
    let os = |s: &str| OsString::from(s);
    let mut packages: Vec<OsString> = ["pip", "install", "--only-binary", ":all:", "--python"].map(os).into();
    packages.push(layout.python().into());
    packages.extend(PACKAGES.map(os));
    packages.push(os(HTTPX));
    vec![
        Step {
            label: "Getting Python".into(),
            program: uv.into(),
            args: vec![os("venv"), os("--python"), os(PYTHON), layout.root.join("venv").into()],
            watch: None,
            bytes: 0,
        },
        Step {
            label: "Downloading the listener".into(),
            program: uv.into(),
            args: packages,
            watch: None,
            bytes: 0,
        },
        Step {
            label: "Downloading its model".into(),
            program: layout.python(),
            args: vec![os("-I"), script(layout).into(), model(layout).into(), os("--install")],
            watch: None,
            bytes: 0,
        },
    ]
}

/// Installs it; nothing is left behind when that fails or is cancelled.
/// Blocks: run it on a thread.
pub fn install(layout: &Layout, uv: &Path, progress: &dyn Fn(Progress), cancel: &Cancel) -> Result<(), String> {
    engines::remove_dir(&layout.root);
    let done = (|| {
        std::fs::create_dir_all(&layout.root).map_err(|e| format!("Could not make {}: {e}", layout.root.display()))?;
        std::fs::write(script(layout), SCRIPT).map_err(|e| format!("Could not save the listener: {e}"))?;
        for step in steps(layout, uv) {
            engines::run_step(&step, layout, progress, cancel)?;
        }
        // What uv kept to install from is not needed again.
        engines::remove_dir(&layout.root.join("uv-cache"));
        std::fs::write(marker(layout), versions()).map_err(|e| format!("Could not save the install: {e}"))
    })();
    if done.is_err() {
        engines::remove_dir(&layout.root);
    }
    done
}

pub fn remove(layout: &Layout) {
    engines::remove_dir(&layout.root);
}

// ------------------------------------------------------------------ the program

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Heard {
    /// It listens now.
    Ready,
    /// The phrase.
    Phrase,
    /// It ended by itself: why, as far as it said.
    Ended(String),
}

/// The running program. Dropping it ends it.
pub struct Listener {
    sound: SyncSender<Vec<u8>>,
    child: Arc<Mutex<Child>>,
}

impl Listener {
    pub fn start(layout: &Layout, heard: impl Fn(Heard) + Send + 'static) -> Result<Listener, String> {
        // The one of this app, whatever version installed the rest.
        std::fs::write(script(layout), SCRIPT).map_err(|e| format!("Could not save the listener: {e}"))?;
        let mut cmd = Command::new(layout.python());
        cmd.arg("-I").arg(script(layout)).arg(model(layout));
        Listener::spawn(cmd, heard)
    }

    fn spawn(mut cmd: Command, heard: impl Fn(Heard) + Send + 'static) -> Result<Listener, String> {
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        engines::no_window(&mut cmd);
        let mut child = spawn_tied_to_parent(&mut cmd).map_err(|e| format!("The listener did not start: {e}"))?;
        let (mut stdin, stdout) = (child.stdin.take(), child.stdout.take());
        let errors = engines::tail_reader(child.stderr.take());
        let child = Arc::new(Mutex::new(child));
        // Two seconds or so: a program that hangs costs no more memory than that.
        let (sound, sounds) = sync_channel::<Vec<u8>>(64);
        std::thread::spawn(move || {
            while let (Ok(pcm), Some(to)) = (sounds.recv(), stdin.as_mut()) {
                if to.write_all(&pcm).and_then(|()| to.flush()).is_err() {
                    break;
                }
            }
        });
        let ended = Arc::clone(&child);
        std::thread::spawn(move || {
            if let Some(out) = stdout {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    match line.trim() {
                        "ready" => heard(Heard::Ready),
                        "wake" => heard(Heard::Phrase),
                        _ => {}
                    }
                }
            }
            end(&ended);
            let said = errors.join().unwrap_or_default();
            let last = said.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or_default();
            heard(Heard::Ended(last.trim().to_owned()));
        });
        Ok(Listener { sound, child })
    }

    /// Sound for it. Never waits: what a busy program cannot take is dropped.
    pub fn hear(&self, pcm: Vec<u8>) {
        let _ = self.sound.try_send(pcm);
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        end(&self.child);
    }
}

fn end(child: &Mutex<Child>) {
    let mut child = child.lock().unwrap_or_else(PoisonError::into_inner);
    let _ = child.kill();
    let _ = child.wait();
}

// ------------------------------------------------------------------ the sound

/// 20 ms of samples.
const FRAME: usize = RATE as usize / 50;
/// Kept from before the phrase was heard: it is told a moment late, and the
/// request may already have begun.
const BEFORE: usize = 25;
/// The end of the phrase itself does not count as talking.
const GRACE: usize = 15;
/// This much sound is somebody talking.
const TALKING: usize = 10;
/// Quiet for this long after talking: they are done.
const DONE: usize = 60;
/// Nothing said for this long: let go of it.
const NOTHING: usize = 250;
/// The longest request (one minute).
const LONGEST: usize = 3000;
/// Quieter than this is never talking, in dB of full scale.
const MIN_DB: f64 = -55.0;
/// Talking is this much above the quietest of the last five seconds.
const MARGIN_DB: f64 = 8.0;
const FLOOR_BLOCK: usize = 25;
const FLOOR_BLOCKS: usize = 10;

/// How a request that began with the phrase ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Said,
    Nothing,
}

#[derive(Default)]
struct Taking {
    kept: Arc<Mutex<Vec<u8>>>,
    frames: usize,
    loud: usize,
    quiet: usize,
}

/// Follows the sound, frame by frame: keeps the last half second, and after
/// the phrase everything, until the person has stopped talking.
#[derive(Default)]
pub struct Ears {
    rest: Vec<u8>,
    before: VecDeque<Vec<u8>>,
    lows: VecDeque<f64>,
    low: Option<f64>,
    count: usize,
    taking: Option<Taking>,
}

impl Ears {
    /// The phrase was heard: what is said from here on, as a microphone.
    pub fn take(&mut self) -> Box<dyn MicDevice> {
        let kept = Arc::new(Mutex::new(self.before.iter().flatten().copied().collect()));
        self.taking = Some(Taking {
            kept: Arc::clone(&kept),
            ..Taking::default()
        });
        Box::new(Tap(kept))
    }

    /// Stopped another way (Escape, the hotkey): keep nothing more.
    pub fn let_go(&mut self) {
        self.taking = None;
    }

    /// More sound (16 bit, mono, [`RATE`]). `Some` once, when a request ended.
    pub fn hear(&mut self, pcm: &[u8]) -> Option<End> {
        self.rest.extend_from_slice(pcm);
        let mut ended = None;
        while self.rest.len() >= FRAME * 2 {
            let frame: Vec<u8> = self.rest.drain(..FRAME * 2).collect();
            ended = ended.or(self.frame(frame));
        }
        ended
    }

    fn frame(&mut self, frame: Vec<u8>) -> Option<End> {
        let loud = self.loud(&frame);
        let ended = self.taking.as_mut().and_then(|t| {
            t.kept
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .extend_from_slice(&frame);
            t.frames += 1;
            if t.frames > GRACE && loud {
                t.loud += 1;
                t.quiet = 0;
            } else {
                t.quiet += 1;
            }
            let said = t.loud >= TALKING;
            if (said && t.quiet >= DONE) || t.frames >= LONGEST {
                Some(if said { End::Said } else { End::Nothing })
            } else {
                (!said && t.frames >= NOTHING).then_some(End::Nothing)
            }
        });
        if ended.is_some() {
            self.taking = None;
        }
        self.before.push_back(frame);
        if self.before.len() > BEFORE {
            self.before.pop_front();
        }
        ended
    }

    fn loud(&mut self, frame: &[u8]) -> bool {
        let db = level_db(frame);
        let low = self.low.map_or(db, |low| low.min(db));
        let floor = self.lows.iter().copied().fold(low, f64::min);
        self.low = Some(low);
        self.count += 1;
        if self.count == FLOOR_BLOCK {
            self.lows.push_back(low);
            if self.lows.len() > FLOOR_BLOCKS {
                self.lows.pop_front();
            }
            (self.low, self.count) = (None, 0);
        }
        db > MIN_DB.max(floor + MARGIN_DB)
    }
}

/// Loudness in dB of full scale, without the microphone's constant offset.
fn level_db(frame: &[u8]) -> f64 {
    let samples = || {
        frame
            .chunks_exact(2)
            .map(|b| f64::from(i16::from_le_bytes([b[0], b[1]])))
    };
    let n = (frame.len() / 2).max(1) as f64;
    let mean = samples().sum::<f64>() / n;
    let power = samples().map(|s| (s - mean) * (s - mean)).sum::<f64>() / n;
    if power > 0.0 {
        10.0 * (power / (32768.0 * 32768.0)).log10()
    } else {
        -120.0
    }
}

/// What the ears keep, as the microphone of one request.
struct Tap(Arc<Mutex<Vec<u8>>>);

impl MicDevice for Tap {
    fn close(&mut self) -> Recording {
        Recording {
            data: std::mem::take(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner)),
            rate: RATE,
            channels: 1,
            kind: Kind::I16,
        }
    }
}

/// The request without the phrase it began with, or the end of it.
pub fn without_phrase(words: &str) -> &str {
    let mut rest = words;
    for _ in 0..4 {
        rest = rest.trim_start_matches(|c: char| !c.is_alphanumeric());
        let end = rest.find(|c: char| !c.is_alphanumeric()).unwrap_or(rest.len());
        let (word, after) = rest.split_at(end);
        match word.to_lowercase().as_str() {
            "fast" => return after.trim_start_matches(|c: char| !c.is_alphanumeric()),
            "hey" | "hay" | "hi" | "a" | "falling" | "fallin" | "following" | "fall" | "in" => rest = after,
            _ => return words,
        }
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `frames` of 20 ms: a square wave of `level`, or silence.
    fn sound(frames: usize, level: i16) -> Vec<u8> {
        (0..frames * FRAME)
            .flat_map(|i| (if i % 20 < 10 { level } else { -level }).to_le_bytes())
            .collect()
    }

    #[test]
    fn a_request_ends_when_the_person_stops_talking() {
        let mut ears = Ears::default();
        assert_eq!(ears.hear(&sound(300, 20)), None, "nothing is kept without the phrase");
        let mut mic = ears.take();
        assert_eq!(ears.hear(&sound(GRACE + 50, 6000)), None);
        assert_eq!(ears.hear(&sound(DONE - 1, 20)), None, "a breath is not the end");
        assert_eq!(ears.hear(&sound(20, 6000)), None);
        assert_eq!(ears.hear(&sound(DONE, 20)), Some(End::Said));
        assert_eq!(ears.hear(&sound(500, 6000)), None, "told once");
        let heard = mic.close();
        assert_eq!((heard.rate, heard.channels, heard.kind), (RATE, 1, Kind::I16));
        // Half a second from before, then all of it and nothing after.
        let frames = BEFORE + GRACE + 50 + DONE - 1 + 20 + DONE;
        assert_eq!(heard.data.len(), frames * FRAME * 2);
    }

    #[test]
    fn nothing_said_after_the_phrase_is_let_go() {
        let mut ears = Ears::default();
        ears.hear(&sound(50, 20));
        let _mic = ears.take();
        // The end of the phrase, then a click: neither is a request.
        assert_eq!(ears.hear(&sound(GRACE, 6000)), None);
        assert_eq!(ears.hear(&sound(3, 6000)), None);
        assert_eq!(ears.hear(&sound(NOTHING - GRACE - 3, 20)), Some(End::Nothing));
    }

    #[test]
    fn a_steady_hum_is_not_talking_and_a_request_has_a_longest() {
        let mut ears = Ears::default();
        ears.hear(&sound(300, 1000));
        let _mic = ears.take();
        assert_eq!(ears.hear(&sound(NOTHING, 1000)), Some(End::Nothing));
        // Talking without an end; its gaps keep the floor low.
        let _mic = ears.take();
        let mut frames = 0;
        let end = loop {
            frames += 50;
            if let Some(end) = ears.hear(&[sound(40, 9000), sound(10, 1000)].concat()) {
                break end;
            }
        };
        assert_eq!((end, frames), (End::Said, LONGEST));
    }

    #[test]
    fn let_go_keeps_nothing_more() {
        let mut ears = Ears::default();
        let mut mic = ears.take();
        ears.let_go();
        assert_eq!(ears.hear(&sound(400, 6000)), None);
        assert!(mic.close().data.is_empty());
    }

    #[test]
    fn odd_pieces_are_the_same_sound() {
        let (whole, mut ears) = (sound(30, 500), Ears::default());
        for piece in whole.chunks(333) {
            ears.hear(piece);
        }
        assert_eq!(ears.take().close().data, whole[whole.len() - BEFORE * FRAME * 2..]);
    }

    #[test]
    fn the_phrase_is_not_part_of_the_request() {
        for (said, request) in [
            ("Hey Falling Fast, open my mail.", "open my mail."),
            ("fast. Open my mail", "Open my mail"),
            ("Falling fast open Files", "open Files"),
            ("Hey, following fast: what time is it?", "what time is it?"),
            ("open the fast food page", "open the fast food page"),
            ("in Files make a folder", "in Files make a folder"),
            ("Hey falling fast.", ""),
            ("", ""),
        ] {
            assert_eq!(without_phrase(said), request, "{said}");
        }
    }

    #[test]
    fn the_versions_are_the_brains() {
        let pyproject = include_str!("../../../pyproject.toml");
        for package in PACKAGES {
            assert!(pyproject.contains(&format!("\"{package};")), "{package}");
        }
    }

    /// The real thing, with a recording: downloads what it needs into
    /// FF_WAKE_DIR once and plays FF_WAKE_PCM (16 bit, mono, 16 kHz) to it.
    #[test]
    #[ignore = "downloads about 85 MB; set FF_WAKE_DIR and FF_WAKE_PCM"]
    fn the_real_listener_hears_a_recording() {
        let folder = layout(Path::new(&std::env::var_os("FF_WAKE_DIR").unwrap()));
        let pcm = std::fs::read(std::env::var_os("FF_WAKE_PCM").unwrap()).unwrap();
        if !installed(&folder) {
            let uv = engines::find_program("uv").expect("uv");
            install(&folder, &uv, &|p| println!("{p:?}"), &Cancel::default()).unwrap();
        }
        assert!(installed(&folder));
        let (tx, rx) = std::sync::mpsc::channel();
        let listener = Listener::start(&folder, move |heard| drop(tx.send(heard))).unwrap();
        let wait = std::time::Duration::from_secs(20);
        assert_eq!(rx.recv_timeout(wait), Ok(Heard::Ready));
        let (mut ears, mut request) = (Ears::default(), None);
        for (at, piece) in pcm.chunks(FRAME * 2).enumerate() {
            let ended = ears.hear(piece);
            listener.hear(piece.to_vec());
            std::thread::sleep(std::time::Duration::from_millis(20));
            if rx.try_recv() == Ok(Heard::Phrase) {
                println!("heard at {:.2} s", at as f64 / 50.0);
                request = Some(ears.take());
            }
            if let Some(end) = ended {
                println!("{end:?} at {:.2} s", at as f64 / 50.0);
                let kept = request.take().map_or(0, |mut mic| mic.close().data.len());
                println!("kept {:.2} s", kept as f64 / f64::from(RATE) / 2.0);
                assert_eq!(end, End::Said);
                return;
            }
        }
        panic!("no request");
    }

    #[cfg(unix)]
    #[test]
    fn the_program_is_fed_and_heard_and_ends_with_its_owner() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut cmd = Command::new("sh");
        // Says the phrase once it got four bytes.
        cmd.args([
            "-c",
            "echo ready; head -c 4 >/dev/null; echo oops >&2; echo wake; cat >/dev/null",
        ]);
        let listener = Listener::spawn(cmd, move |heard| tx.send(heard).unwrap()).unwrap();
        let next = || rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        assert_eq!(next(), Heard::Ready);
        listener.hear(vec![1, 2, 3, 4]);
        assert_eq!(next(), Heard::Phrase);
        drop(listener);
        assert_eq!(next(), Heard::Ended("oops".into()));
    }
}
