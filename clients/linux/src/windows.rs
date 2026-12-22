//! Top-level windows as X11 lists them, and which of them a Private-mode
//! frame may be built from. Pure: the X11 backend fills `X11Window` from
//! `_NET_CLIENT_LIST_STACKING` (or the root's children without a window
//! manager), `_NET_WM_PID`, the geometry and the map state.

use std::collections::HashMap;

use fallingfast_client_core::privacy::{ProcessProbe, TargetBinding, WindowInfo};

#[derive(Debug, Clone, PartialEq)]
pub struct X11Window {
    /// The client window (holds `_NET_WM_PID`).
    pub id: u32,
    /// Its top-level ancestor (the window manager's frame, or the window
    /// itself without one). Composite names a pixmap for this one.
    pub frame: u32,
    pub pid: Option<u32>,
    /// Client area in root coordinates (no decorations: the WM draws those).
    pub rect: [i32; 4],
    /// Client origin inside the frame.
    pub offset: [i32; 2],
    pub viewable: bool,
    /// `_NET_WM_STATE_HIDDEN` (minimized).
    pub hidden: bool,
}

/// A window with its owning app instance (pid plus /proc start time).
#[derive(Debug, Clone, PartialEq)]
pub struct Owned {
    pub win: X11Window,
    pub owner: TargetBinding,
}

/// Windows with a pid whose process still exists; bottom to top.
pub fn owned(windows: &[X11Window], probe: &dyn ProcessProbe) -> Vec<Owned> {
    windows
        .iter()
        .filter_map(|w| {
            let pid = w.pid?;
            let start_time = probe.start_time(pid)?;
            Some(Owned {
                win: w.clone(),
                owner: TargetBinding { pid, start_time },
            })
        })
        .collect()
}

pub fn infos(owned: &[Owned]) -> Vec<WindowInfo> {
    owned
        .iter()
        .map(|o| WindowInfo {
            owner: o.owner,
            rect: o.win.rect.map(|v| v as f64),
            on_screen: o.win.viewable && !o.win.hidden,
        })
        .collect()
}

/// The listing for Private mode: a window of `target` counts as on screen
/// only when `painted(frame)` says the app drew all of it since its pixmap
/// was made (see [`PaintTracker`]). Until then no frame shows it.
pub fn private_infos(owned: &[Owned], target: Option<TargetBinding>, painted: impl Fn(u32) -> bool) -> Vec<WindowInfo> {
    let mut out = infos(owned);
    if let Some(target) = target {
        for (info, o) in out.iter_mut().zip(owned) {
            if o.owner == target && !painted(o.win.frame) {
                info.on_screen = false;
            }
        }
    }
    out
}

/// What the client window of a top-level surely paints over, so that a hidden
/// app's window under it is not visible there. Nothing for a window that may
/// be see-through: an override-redirect one (overlays), one made
/// translucent, and a 32-bit one outside the region it declares opaque
/// (`_NET_WM_OPAQUE_REGION`, quads relative to the client). `client` is in
/// root coordinates.
pub fn covers(
    client: [f64; 4],
    depth: u8,
    opacity: Option<u32>,
    opaque_region: &[u32],
    override_redirect: bool,
) -> Vec<[f64; 4]> {
    if override_redirect || opacity.is_some_and(|o| o != u32::MAX) {
        return Vec::new();
    }
    if depth != 32 {
        return vec![client];
    }
    opaque_region
        .chunks_exact(4)
        .filter_map(|q| {
            let [x, y, w, h] = [q[0], q[1], q[2], q[3]].map(|v| v as i32 as f64);
            clip([client[0] + x, client[1] + y, w, h], client)
        })
        .collect()
}

fn clip(a: [f64; 4], b: [f64; 4]) -> Option<[f64; 4]> {
    let x1 = a[0].max(b[0]);
    let y1 = a[1].max(b[1]);
    let x2 = (a[0] + a[2]).min(b[0] + b[2]);
    let y2 = (a[1] + a[3]).min(b[1] + b[3]);
    (x2 > x1 && y2 > y1).then_some([x1, y1, x2 - x1, y2 - y1])
}

/// The target's windows a Private-mode frame is built from, bottom to top.
/// Every rect in `keep` must be one of them (clipped to the display), and
/// only windows owned by `target` are ever returned. Anything else is an
/// error: the frame is not built (fail closed).
pub fn private_sources(
    owned: &[Owned],
    target: TargetBinding,
    keep: &[[f64; 4]],
    display: [f64; 4],
) -> Result<Vec<X11Window>, String> {
    let mine: Vec<&Owned> = owned
        .iter()
        .filter(|o| o.owner == target && o.win.viewable && !o.win.hidden)
        .collect();
    let mut out: Vec<X11Window> = Vec::new();
    for k in keep {
        let found = mine
            .iter()
            .find(|o| clip(o.win.rect.map(|v| v as f64), display).is_some_and(|r| r == *k))
            .ok_or("a planned window is no longer the target's")?;
        if !out.iter().any(|w| w.id == found.win.id) {
            out.push(found.win.clone());
        }
    }
    if out.is_empty() {
        return Err("no target window".into());
    }
    // Keep the stacking order of the listing (bottom first).
    out.sort_by_key(|w| owned.iter().position(|o| o.win.id == w.id));
    Ok(out)
}

/// Whether each redirected top-level frame holds only its app's own pixels.
///
/// When Composite first redirects a window, or reallocates its pixmap (map
/// after a minimize, resize), the server seeds the pixmap from the screen,
/// other windows stacked on top included. A frame may use the window only
/// after the app has drawn over the whole client area since. Until then the
/// window counts as not on screen, so Private mode sends no frame of it.
///
/// Damage alone cannot tell: it reports the box around what was drawn, also
/// when the app left out a part that another window covered. An app may still
/// be at such a drawing when the redirect happens. So each round asks the
/// app to redraw everything and pings it, and only drawing that comes after
/// its answer counts: by then it knows of the request. A toolkit may answer
/// with an older partial redraw still queued, hence `ROUNDS`.
#[derive(Debug, Default)]
pub struct PaintTracker {
    frames: HashMap<u32, Paint>,
    /// Requests made so far: each has a number of its own.
    requests: u32,
}

#[derive(Debug, Clone, PartialEq)]
struct Paint {
    /// Client area inside the frame, `[x, y, w, h]`.
    client: [i32; 4],
    /// Frame size when tracking started, then from the last ConfigureNotify.
    size: [i32; 2],
    /// Bounding box of the damage that counts in this round.
    covered: Option<[i32; 4]>,
    /// Full redraws seen since the pixmap was made.
    rounds: u8,
    /// This round's request to redraw, and whether the app has seen it.
    asked: Option<u32>,
    answered: bool,
}

/// Full redraws the app has to make, one after another.
const ROUNDS: u8 = 2;

impl Paint {
    fn painted(&self) -> bool {
        self.rounds >= ROUNDS
    }
}

fn union(a: [i32; 4], b: [i32; 4]) -> [i32; 4] {
    let x1 = a[0].min(b[0]);
    let y1 = a[1].min(b[1]);
    let x2 = (a[0] + a[2]).max(b[0] + b[2]);
    let y2 = (a[1] + a[3]).max(b[1] + b[3]);
    [x1, y1, x2 - x1, y2 - y1]
}

fn contains(outer: [i32; 4], inner: [i32; 4]) -> bool {
    outer[0] <= inner[0]
        && outer[1] <= inner[1]
        && outer[0] + outer[2] >= inner[0] + inner[2]
        && outer[1] + outer[3] >= inner[1] + inner[3]
}

impl PaintTracker {
    pub fn tracked(&self, frame: u32) -> bool {
        self.frames.contains_key(&frame)
    }

    /// Start tracking a frame right after redirecting it (and creating its
    /// Damage object). Its client area is `client`, relative to the frame;
    /// `size` is the frame's geometry, so the first resize already counts.
    pub fn track(&mut self, frame: u32, client: [i32; 4], size: [i32; 2]) {
        self.frames.insert(
            frame,
            Paint {
                client,
                size,
                covered: None,
                rounds: 0,
                asked: None,
                answered: false,
            },
        );
    }

    pub fn forget(&mut self, frame: u32) {
        self.frames.remove(&frame);
    }

    fn reset(p: &mut Paint) {
        (p.covered, p.rounds, p.asked, p.answered) = (None, 0, None, false);
    }

    /// Frames whose app has to be asked for a full redraw now.
    pub fn to_ask(&self) -> Vec<u32> {
        let mut out: Vec<u32> = self
            .frames
            .iter()
            .filter(|(_, p)| !p.painted() && p.asked.is_none())
            .map(|(f, _)| *f)
            .collect();
        out.sort_unstable();
        out
    }

    /// The request that is about to go to `frame`'s app; its number goes
    /// with the ping. Without a ping (`pings` false) it counts as seen.
    pub fn ask(&mut self, frame: u32, pings: bool) -> u32 {
        self.requests = self.requests.wrapping_add(1);
        if let Some(p) = self.frames.get_mut(&frame) {
            (p.covered, p.asked, p.answered) = (None, Some(self.requests), !pings);
        }
        self.requests
    }

    /// The app answered the ping of `request`.
    pub fn answered(&mut self, request: u32) {
        for p in self.frames.values_mut().filter(|p| p.asked == Some(request)) {
            p.answered = true;
        }
    }

    /// Whether an app still has to redraw something.
    pub fn waiting(&self) -> bool {
        self.frames.values().any(|p| !p.painted())
    }

    /// The listing saw the client area at `client`: a move or resize inside
    /// the frame means a new pixmap and a fresh wait.
    pub fn update_client(&mut self, frame: u32, client: [i32; 4]) {
        if let Some(p) = self.frames.get_mut(&frame)
            && p.client != client
        {
            p.client = client;
            Self::reset(p);
        }
    }

    /// DamageNotify with `area` relative to the frame.
    pub fn on_damage(&mut self, frame: u32, area: [i32; 4]) {
        if let Some(p) = self.frames.get_mut(&frame)
            && p.answered
        {
            let covered = p.covered.map_or(area, |c| union(c, area));
            p.covered = Some(covered);
            if contains(covered, p.client) {
                p.rounds = p.rounds.saturating_add(1);
                (p.covered, p.asked, p.answered) = (None, None, false);
            }
        }
    }

    /// MapNotify or UnmapNotify: the pixmap is new or gone.
    pub fn on_map_change(&mut self, frame: u32) {
        if let Some(p) = self.frames.get_mut(&frame) {
            Self::reset(p);
        }
    }

    /// ConfigureNotify: a new size means a new pixmap; a move does not.
    pub fn on_configure(&mut self, frame: u32, width: i32, height: i32) {
        if let Some(p) = self.frames.get_mut(&frame) {
            if p.size != [width, height] {
                Self::reset(p);
            }
            p.size = [width, height];
        }
    }

    pub fn painted(&self, frame: u32) -> bool {
        self.frames.get(&frame).is_some_and(Paint::painted)
    }

    /// Pixels read per frame, kept only for frames still painted. Called after
    /// the events that arrived during the read are applied: a resize or remap
    /// between the check and the read means the read may hold a seed copy.
    pub fn keep_painted<T>(&self, reads: Vec<(u32, T)>) -> Vec<T> {
        reads
            .into_iter()
            .filter(|(frame, _)| self.painted(*frame))
            .map(|(_, r)| r)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// The app answers each request and draws `areas` for it.
    fn redraw(t: &mut PaintTracker, frame: u32, areas: &[[i32; 4]]) {
        for _ in 0..ROUNDS {
            let request = t.ask(frame, true);
            t.answered(request);
            areas.iter().for_each(|a| t.on_damage(frame, *a));
        }
    }

    #[test]
    fn only_surely_opaque_windows_cover_a_hidden_one() {
        let c = [100.0, 100.0, 200.0, 100.0];
        assert_eq!(covers(c, 24, None, &[], false), vec![c]);
        assert_eq!(covers(c, 24, Some(u32::MAX), &[], false), vec![c]);
        assert!(covers(c, 24, Some(u32::MAX / 2), &[], false).is_empty(), "translucent");
        assert!(covers(c, 24, None, &[], true).is_empty(), "an overlay");
        assert!(covers(c, 32, None, &[], false).is_empty(), "may be see-through");
        // The declared part only, clipped to the window.
        let region = [10, 10, 50, 50, 150, 0, 500, 100];
        assert_eq!(
            covers(c, 32, None, &region, false),
            vec![[110.0, 110.0, 50.0, 50.0], [250.0, 100.0, 50.0, 100.0]]
        );
    }

    #[test]
    fn a_window_counts_only_after_damage_covers_it_and_again_after_map_or_resize() {
        let mut t = PaintTracker::default();
        assert!(!t.painted(7), "untracked is never painted");
        t.on_damage(7, [0, 0, 100, 100]);
        assert!(!t.painted(7), "damage before tracking does not count");
        t.track(7, [0, 20, 400, 300], [400, 320]);
        assert!(
            !t.painted(7) && t.waiting(),
            "freshly redirected: seeded from the screen"
        );
        redraw(&mut t, 7, &[[0, 20, 400, 150]]);
        assert!(!t.painted(7), "half the client area drawn");
        redraw(&mut t, 7, &[[0, 20, 400, 150], [0, 170, 400, 150]]);
        assert!(t.painted(7) && !t.waiting(), "the whole client area drawn");
        assert!(t.to_ask().is_empty());
        t.on_configure(7, 400, 320);
        t.on_configure(7, 400, 320);
        assert!(t.painted(7), "a move or a repeated size keeps it");
        t.on_configure(7, 500, 320);
        assert!(!t.painted(7), "resized: new pixmap");
        assert_eq!(t.to_ask(), [7], "and a new request");
        redraw(&mut t, 7, &[[0, 0, 500, 320]]);
        assert!(t.painted(7));
        t.on_map_change(7);
        assert!(!t.painted(7), "remapped after a minimize");
        redraw(&mut t, 7, &[[0, 0, 500, 320]]);
        t.update_client(7, [0, 20, 400, 300]);
        assert!(t.painted(7), "same client area");
        t.update_client(7, [0, 20, 410, 300]);
        assert!(!t.painted(7), "client area changed");
        t.forget(7);
        assert!(!t.tracked(7));
    }

    /// The leak this is for: the app was drawing around a window on top of it
    /// when the redirect came, and the box around that is the whole window.
    #[test]
    fn drawing_from_before_the_app_saw_the_request_does_not_count() {
        const ALL: [i32; 4] = [0, 0, 400, 300];
        let mut t = PaintTracker::default();
        t.track(7, ALL, [400, 300]);
        assert_eq!(t.to_ask(), [7]);
        let first = t.ask(7, true);
        assert!(t.to_ask().is_empty(), "asked once per round");
        t.on_damage(7, ALL);
        t.on_damage(7, ALL);
        assert!(!t.painted(7), "it has not seen the request");
        t.answered(first + 1);
        t.on_damage(7, ALL);
        assert!(!t.painted(7), "someone else's answer");
        t.answered(first);
        t.on_damage(7, ALL);
        assert!(!t.painted(7), "maybe a redraw it had queued before");
        t.on_damage(7, ALL);
        assert!(!t.painted(7), "nothing counts between two requests");
        let second = t.ask(7, true);
        t.answered(first);
        t.on_damage(7, ALL);
        assert!(!t.painted(7), "an old answer");
        t.answered(second);
        t.on_damage(7, ALL);
        assert!(t.painted(7));
        // An app that takes no pings: two full redraws after a request each.
        t.track(8, ALL, [400, 300]);
        t.on_damage(8, ALL);
        t.ask(8, false);
        t.on_damage(8, ALL);
        assert!(!t.painted(8));
        t.ask(8, false);
        t.on_damage(8, ALL);
        assert!(t.painted(8));
    }

    #[test]
    fn a_resize_right_after_tracking_unpaints_and_drops_what_was_read() {
        let mut t = PaintTracker::default();
        t.track(7, [0, 20, 400, 300], [400, 320]);
        t.track(8, [0, 0, 200, 100], [200, 100]);
        redraw(&mut t, 7, &[[0, 0, 400, 320]]);
        redraw(&mut t, 8, &[[0, 0, 200, 100]]);
        assert!(t.painted(7) && t.painted(8));
        // The first ConfigureNotify since tracking already carries a new size.
        t.on_configure(7, 500, 320);
        assert!(!t.painted(7), "resized right after tracking: new pixmap");
        // Pixels read before that event was applied are dropped.
        assert_eq!(t.keep_painted(vec![(7, "seven"), (8, "eight")]), vec!["eight"]);
    }

    #[test]
    fn no_frame_is_sent_after_a_resize_right_after_tracking() {
        use fallingfast_client_core::fakes::{self, FakeCapture};
        use fallingfast_client_core::privacy::CaptureScope;
        use fallingfast_client_core::transport::{Transport, mem_pair};
        use fallingfast_client_core::{Client, ClientConfig};
        use std::time::Duration;

        let target = TargetBinding {
            pid: 10,
            start_time: 100,
        };
        let probe = Probe(HashMap::from([(10, 100)]));
        let owned = owned(&[win(1, Some(10), [100, 100, 400, 300])], &probe);
        let frame = owned[0].win.frame;
        let mut paint = PaintTracker::default();
        paint.track(frame, [0, 0, 400, 300], [400, 300]);
        redraw(&mut paint, frame, &[[0, 0, 400, 300]]);
        paint.on_configure(frame, 500, 300);

        let (mut backends, _) = fakes::backends(Some(target));
        let mut capture = FakeCapture::new();
        capture.owner = Some(target);
        capture.windows = private_infos(&owned, Some(target), |f| paint.painted(f));
        let grabs = capture.grabs.clone();
        backends.capture = Box::new(capture);
        let (client_end, mut brain) = mem_pair();
        let created = r#"{"type":"session.created","id":"e","session":"s_1","ts":1.0,"data":{"session":"s_1","brain":"fallingfast/0.2"}}"#;
        brain.send_text(created.into()).unwrap();
        let mut cfg = ClientConfig::new("fallingfast-linux");
        cfg.scope = CaptureScope::Private {
            display: 1,
            binding: target,
            name: "app".into(),
        };
        let mut c = Client::new(cfg, client_end, backends);
        c.start(Duration::from_secs(1)).unwrap();
        assert!(
            !c.capture_once().unwrap(),
            "the resized window is not painted: no frame"
        );
        assert_eq!(*grabs.borrow(), 0, "nothing was grabbed or sent");

        // Once the app has drawn the new pixmap, the window shows again.
        redraw(&mut paint, frame, &[[0, 0, 500, 300]]);
        assert!(private_infos(&owned, Some(target), |f| paint.painted(f))[0].on_screen);
    }

    struct Probe(HashMap<u32, u64>);
    impl ProcessProbe for Probe {
        fn start_time(&self, pid: u32) -> Option<u64> {
            self.0.get(&pid).copied()
        }
    }

    fn win(id: u32, pid: Option<u32>, rect: [i32; 4]) -> X11Window {
        X11Window {
            id,
            frame: id + 1000,
            pid,
            rect,
            offset: [0, 0],
            viewable: true,
            hidden: false,
        }
    }

    #[test]
    fn owners_need_a_live_process_and_private_sources_are_the_targets_only() {
        let probe = Probe(HashMap::from([(10, 100), (20, 200)]));
        let mut minimized = win(4, Some(10), [0, 0, 50, 50]);
        minimized.hidden = true;
        let list = vec![
            win(1, Some(10), [100, 100, 400, 300]),
            win(2, Some(20), [100, 100, 400, 300]), // another app, same rect, above
            win(3, None, [0, 0, 1920, 1080]),       // no pid: never an owner
            win(5, Some(30), [0, 0, 10, 10]),       // process gone
            minimized,
            win(6, Some(10), [1800, 0, 400, 300]), // crosses the display edge
        ];
        let owned = owned(&list, &probe);
        assert_eq!(owned.iter().map(|o| o.win.id).collect::<Vec<_>>(), vec![1, 2, 4, 6]);
        let infos = infos(&owned);
        assert!(!infos[2].on_screen);
        let target = TargetBinding {
            pid: 10,
            start_time: 100,
        };
        let display = [0.0, 0.0, 1920.0, 1080.0];
        let keep = [[100.0, 100.0, 400.0, 300.0], [1800.0, 0.0, 120.0, 300.0]];
        let src = private_sources(&owned, target, &keep, display).unwrap();
        assert_eq!(src.iter().map(|w| w.id).collect::<Vec<_>>(), vec![1, 6]);
        // A rect that is no longer the target's: no frame.
        assert!(private_sources(&owned, target, &[[0.0, 0.0, 50.0, 50.0]], display).is_err());
        // A reused pid is another app instance.
        let reused = TargetBinding {
            pid: 10,
            start_time: 999,
        };
        assert!(private_sources(&owned, reused, &keep[..1], display).is_err());
        assert!(private_sources(&owned, target, &[], display).is_err());
    }
}
