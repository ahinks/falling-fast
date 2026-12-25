//! The Win32 side of [`crate::desk`]: a desktop object made with
//! CreateDesktopExW, apps started on it by `STARTUPINFO.lpDesktop`, pictures
//! from PrintWindow, posted window messages and UI Automation.
//!
//! - Each desktop has one thread of its own that called SetThreadDesktop
//!   before anything else: window messages reach only the sender's desktop,
//!   so everything that touches a window runs there.
//! - SwitchDesktop is never called, and SendInput only reaches the desktop on
//!   screen, so it is not used here.
//! - A window gets a message only when EnumDesktopWindows of this desktop
//!   listed it (or it is inside such a window).
//! - Everything started here is in a job object that ends its processes when
//!   its last handle closes, also when Falling Fast dies. Breaking away is
//!   not allowed.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use fallingfast_client_core::backend::{Accessibility, AxAction, Capture, Frame, Input};
use fallingfast_client_core::plan::PlannedEvent;
use fallingfast_client_core::privacy::{AxNode, CapturePlan, TargetBinding, WindowInfo};
use fallingfast_client_core::protocol::{AxElement, DisplayInfo, Mode};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject,
    GdiFlush, SelectObject,
};
use windows::Win32::Storage::EnhancedStorage::{PKEY_Link_Arguments, PKEY_Link_TargetParsingPath};
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicAccountingInformation,
    JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, CreateDesktopExW, DESKTOP_CONTROL_FLAGS, EnumDesktopWindows, GetThreadDesktop, HDESK,
    SetThreadDesktop,
};
use windows::Win32::System::Threading::{
    CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateProcessW, GetCurrentProcessId, GetCurrentThreadId, OpenProcess,
    PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, ResumeThread, STARTUPINFOW, TerminateProcess,
};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetDoubleClickTime, IsWindowEnabled, MAPVK_VK_TO_VSC, MapVirtualKeyW,
};
use windows::Win32::UI::Shell::{IShellItem2, KF_FLAG_DEFAULT, SHCreateItemFromParsingName, SHGetKnownFolderPath};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_DBLCLKS, EnumChildWindows, GA_ROOT, GCL_STYLE, GUITHREADINFO, GW_OWNER, GWL_EXSTYLE, GWL_STYLE, GetAncestor,
    GetClassLongPtrW, GetGUIThreadInfo, GetWindow, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId,
    IsHungAppWindow, IsIconic, IsWindowVisible, IsZoomed, PostMessageW, SMTO_ABORTIFHUNG, SW_RESTORE,
    SW_SHOWNOACTIVATE, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SendMessageTimeoutW,
    SetWindowPos, ShowWindowAsync, WS_EX_TOOLWINDOW, WS_THICKFRAME,
};
use windows::core::{BOOL, GUID, HSTRING, PCWSTR, PWSTR};

use super::{apps, ax, jpeg, probe};
use crate::background::{self, Msg};
use crate::desk::{self, App, DeskWindow, SIZE};
use crate::frame::Bgra;
use crate::keys;

/// How long `open` waits for the app's window. A slow start goes on after
/// that; the next picture shows it.
const WINDOW_WAIT: Duration = Duration::from_secs(8);
/// A program that ended without a window gets this long for one another
/// program shows on its behalf.
const HANDED_ON: Duration = Duration::from_millis(1500);
const POLL: Duration = Duration::from_millis(50);
/// How long windows get to close by themselves before the job ends them.
const CLOSE_WAIT: Duration = Duration::from_millis(1000);
/// How long the desktop's thread gets to close it before the job is ended
/// under it: an app that hangs holds PrintWindow, and the thread with it.
const END_WAIT: Duration = Duration::from_secs(3);
/// How long a window gets to show itself again or move.
const SETTLE: Duration = Duration::from_millis(150);
/// The heap of one desktop, in KB. All desktops of a session share 48 MB, so
/// the default (20 MB each) would leave room for hardly any.
const HEAP_KB: u32 = 8192;
/// Every access right of a desktop (GENERIC_ALL).
const ALL_ACCESS: u32 = 0x1000_0000;
/// PrintWindow draws what DWM composes, not only what WM_PRINT paints. Not in
/// the documentation; when it gives nothing, the documented call follows.
const PW_RENDERFULLCONTENT: u32 = 2;

const WM_CLOSE: u32 = 0x0010;
const WM_NCHITTEST: u32 = 0x0084;
const WM_SYSCOMMAND: u32 = 0x0112;
const WM_MOUSEMOVE: u32 = 0x0200;
const SC_CLOSE: usize = 0xF060;
const HTCAPTION: usize = 2;
const HTSYSMENU: usize = 3;
const HTMENU: usize = 5;
const HTMINBUTTON: usize = 8;
const HTMAXBUTTON: usize = 9;
const HTCLOSE: usize = 20;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Every Windows with a user signed in can make a desktop; no administrator
/// rights are needed, and Home editions have it too.
pub fn available() -> Result<(), String> {
    Ok(())
}

/// A handle closed when dropped. Kernel handles belong to the process, so
/// any thread may use them.
struct Owned(HANDLE);

// SAFETY: a kernel handle, not tied to a thread.
unsafe impl Send for Owned {}
// SAFETY: as above; the calls made with it are thread safe.
unsafe impl Sync for Owned {}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: owned and closed once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn job(kill_on_close: bool) -> Result<Owned, String> {
    let failed = |e: windows::core::Error| format!("own desktop: job object: {e}");
    // SAFETY: an unnamed job with default security; the struct outlives the call.
    unsafe {
        let job = Owned(CreateJobObjectW(None, PCWSTR::null()).map_err(failed)?);
        if kill_on_close {
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            // No breakaway flag: children stay in the job.
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                &limits as *const _ as *const c_void,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
            .map_err(failed)?;
        }
        Ok(job)
    }
}

/// How many processes of the job still run.
fn active(job: &Owned) -> u32 {
    let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
    // SAFETY: the out struct has the size given.
    let read = unsafe {
        QueryInformationJobObject(
            Some(job.0),
            JobObjectBasicAccountingInformation,
            &mut info as *mut _ as *mut c_void,
            size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
            None,
        )
    };
    read.map_or(0, |()| info.ActiveProcesses)
}

fn wait_empty(job: &Owned, patience: Duration) {
    let deadline = Instant::now() + patience;
    while active(job) > 0 && Instant::now() < deadline {
        thread::sleep(POLL);
    }
}

type Ask = Box<dyn FnOnce(&mut Worker) + Send>;

struct Up {
    asks: Sender<Ask>,
    keeper: thread::JoinHandle<()>,
    job: Arc<Owned>,
}

/// Close the desktop and wait until it is gone.
fn end(Up { asks, keeper, job }: Up) {
    drop(asks);
    let deadline = Instant::now() + END_WAIT;
    while !keeper.is_finished() && Instant::now() < deadline {
        thread::sleep(POLL);
    }
    if !keeper.is_finished() {
        // With its app gone, a call that waits for it returns.
        // SAFETY: our own job.
        unsafe {
            let _ = TerminateJobObject(job.0, 1);
        }
    }
    let _ = keeper.join();
}

/// The desktop. It is there from the first capture, click or `open`.
#[derive(Default)]
pub struct Desk {
    up: Mutex<Option<Up>>,
}

impl Desk {
    pub fn new() -> Arc<Desk> {
        Arc::default()
    }

    /// Its one display, known before it starts.
    pub fn display() -> DisplayInfo {
        DisplayInfo {
            id: 1,
            width_pt: SIZE[0].into(),
            height_pt: SIZE[1].into(),
            scale: 1.0,
            origin: [0.0, 0.0],
        }
    }

    pub fn running(&self) -> bool {
        lock(&self.up).is_some()
    }

    /// Close it with every app on it.
    pub fn close(&self) {
        if let Some(up) = lock(&self.up).take() {
            // Not waited for, but still ended should its thread be held.
            let _ = thread::Builder::new().spawn(move || end(up));
        }
    }

    /// Close it and wait until everything on it is gone (a second or so for
    /// apps that do not close when asked).
    pub fn close_and_wait(&self) {
        let up = lock(&self.up).take();
        if let Some(up) = up {
            end(up);
        }
    }

    /// Run `f` on the desktop's thread; `start` it first when it does not
    /// run.
    fn call<T: Send + 'static>(
        &self,
        start_it: bool,
        f: impl FnOnce(&mut Worker) -> T + Send + 'static,
    ) -> Result<T, String> {
        let asks = {
            let mut up = lock(&self.up);
            if up.as_ref().is_some_and(|u| u.keeper.is_finished()) {
                *up = None;
            }
            if up.is_none() && start_it {
                *up = Some(start()?);
            }
            up.as_ref().ok_or("its desktop is not running")?.asks.clone()
        };
        let (tx, rx) = channel();
        asks.send(Box::new(move |w| drop(tx.send(f(w)))))
            .map_err(|_| "its desktop has ended")?;
        rx.recv().map_err(|_| "its desktop has ended".into())
    }

    /// What it shows now, as a JPEG; None while it does not run.
    pub fn picture(&self) -> Option<Vec<u8>> {
        self.call(false, Worker::picture).ok()?.ok()
    }

    /// The pixels of that picture, for the tests.
    #[doc(hidden)]
    pub fn pixels(&self) -> Option<Bgra> {
        self.call(false, Worker::draw).ok()
    }

    /// Every window on it, topmost first, for a test that failed.
    #[doc(hidden)]
    pub fn describe(&self) -> String {
        self.call(false, |w| {
            let windows = w.shown().into_iter().map(|s| {
                let pid = probe::pid_of(probe::hwnd(s.hwnd));
                format!("{s:?} pid={pid} title={:?}", probe::title(s.hwnd))
            });
            windows.collect::<Vec<_>>().join("\n")
        })
        .unwrap_or_else(|e| e)
    }

    pub fn capture(self: &Arc<Self>) -> Result<Box<dyn Capture>, String> {
        self.call(true, |_| ())?;
        Ok(Box::new(DeskCapture(self.clone())))
    }

    /// Bring `name` to the front, starting it when it has no window here.
    /// Returns the app's name.
    pub fn open(&self, name: &str) -> Result<String, String> {
        let wanted = name.to_string();
        let app = self.call(true, move |_| lookup(&wanted))??;
        self.start_here(&app)
    }

    /// [`Desk::open`] for an app that is already looked up.
    pub fn open_app(&self, app: &App) -> Result<String, String> {
        self.call(true, |_| ())?;
        self.start_here(app)
    }

    /// Start `app` on the desktop that runs. Never a new one: it may have been
    /// closed with its assistant while the app was looked up.
    fn start_here(&self, app: &App) -> Result<String, String> {
        let asked = app.clone();
        let (job, before) = match self.call(false, move |w| w.launch(&asked))?? {
            Launch::There => return Ok(app.name.clone()),
            Launch::Started(job, before) => (job, before),
        };
        let (deadline, mut gone) = (Instant::now() + WINDOW_WAIT, None::<Instant>);
        while Instant::now() < deadline {
            let known = before.clone();
            let shown = self.call(false, move |w| {
                let new = w.shown().iter().any(|s| !known.contains(&s.hwnd));
                if new {
                    w.arrange();
                }
                new
            })?;
            if shown {
                return Ok(app.name.clone());
            }
            if gone.is_none() && active(&job) == 0 {
                gone = Some(Instant::now());
            }
            if gone.is_some_and(|at| at.elapsed() > HANDED_ON) {
                // It may have handed the request to a copy elsewhere.
                let program = desk::program(app);
                let file = Path::new(&program).file_name();
                let file: Vec<String> = file.map(|f| f.to_string_lossy().to_lowercase()).into_iter().collect();
                let elsewhere = self.call(false, move |w| w.runs_elsewhere(&file))?;
                return Err(if elsewhere { "open_in_use" } else { "open_no_window" }.into());
            }
            thread::sleep(POLL);
        }
        Ok(app.name.clone())
    }
}

/// Make the desktop on a thread that keeps it, and wait until it can be used.
fn start() -> Result<Up, String> {
    let (asks, inbox) = channel();
    let (ready, up) = channel();
    let keeper = thread::Builder::new()
        .name("own desktop".into())
        .spawn(move || keep(&ready, inbox))
        .map_err(|e| e.to_string())?;
    let job = up.recv().map_err(|_| "its desktop did not start")??;
    Ok(Up { asks, keeper, job })
}

/// Owns the desktop and its job until the last sender is gone.
fn keep(ready: &Sender<Result<Arc<Owned>, String>>, inbox: Receiver<Ask>) {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let name = format!(
        "fallingfast-desk-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let job = match job(true) {
        Ok(j) => Arc::new(j),
        Err(e) => return drop(ready.send(Err(e))),
    };
    // SAFETY: CreateDesktop assigns the new desktop to this thread, so the
    // one it had is read first and given back before the handle is closed.
    let (original, made) = unsafe {
        (
            GetThreadDesktop(GetCurrentThreadId()),
            CreateDesktopExW(
                &HSTRING::from(&name),
                PCWSTR::null(),
                None,
                DESKTOP_CONTROL_FLAGS(0),
                ALL_ACCESS,
                None,
                HEAP_KB,
                None,
            ),
        )
    };
    let desktop = match made {
        Ok(d) => d,
        Err(e) => return drop(ready.send(Err(format!("own desktop: CreateDesktop: {e}")))),
    };
    let raw = desktop.0 as usize;
    thread::scope(|scope| {
        let job = job.clone();
        scope.spawn(move || work(HDESK(raw as *mut c_void), name, job, ready, inbox));
    });
    // SAFETY: the job and the desktop are ours; its thread has ended.
    unsafe {
        let _ = TerminateJobObject(job.0, 1);
        wait_empty(&job, Duration::from_secs(2));
        if let Ok(original) = original {
            let _ = SetThreadDesktop(original);
        }
        let _ = CloseDesktop(desktop);
    }
}

/// The desktop's own thread.
fn work(
    desktop: HDESK,
    name: String,
    job: Arc<Owned>,
    ready: &Sender<Result<Arc<Owned>, String>>,
    inbox: Receiver<Ask>,
) {
    // SAFETY: a new thread without windows or hooks, which SetThreadDesktop
    // needs; the handle stays open for as long as this thread runs.
    let joined = unsafe { SetThreadDesktop(desktop) }
        .map_err(|e| format!("own desktop: SetThreadDesktop: {e}"))
        .and_then(|()| super::init());
    if let Err(e) = joined {
        return drop(ready.send(Err(e)));
    }
    // SAFETY: this thread's coordinates are physical pixels.
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    if ready.send(Ok(job.clone())).is_err() {
        return;
    }
    let mut worker = Worker {
        desktop,
        name,
        job,
        ax: None,
        jpeg: None,
        placed: HashMap::new(),
        aimed: None,
        clicked: None,
        pressed: None,
        last_down: None,
    };
    for ask in inbox {
        ask(&mut worker);
    }
    // Apps may save their state before the desktop goes, minimized ones too.
    if worker.restore() {
        thread::sleep(SETTLE);
    }
    for w in worker.shown() {
        post_to(w.hwnd, WM_CLOSE, 0, 0).ok();
    }
    wait_empty(&worker.job, CLOSE_WAIT);
}

enum Launch {
    /// It has a window here already.
    There,
    /// Its own job, and the windows that were there before it.
    Started(Owned, HashSet<isize>),
}

struct Worker {
    desktop: HDESK,
    name: String,
    job: Arc<Owned>,
    ax: Option<ax::WinAx>,
    jpeg: Option<jpeg::Jpeg>,
    /// Main windows already sized, and how often: one that will not is left.
    placed: HashMap<isize, u8>,
    /// A control focused or typed into by element: keys go there until a
    /// click or a Tab moves on.
    aimed: Option<isize>,
    /// What was clicked last: keys go there when the app reports no focus.
    clicked: Option<isize>,
    /// Where the mouse button went down (0: the click was handled there).
    pressed: Option<isize>,
    /// The last button down, to tell a double click.
    last_down: Option<(isize, u32, Instant)>,
}

unsafe extern "system" fn collect(h: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: lparam is the &mut Vec<HWND> of the enumeration's caller.
    let out = unsafe { &mut *(lparam.0 as *mut Vec<HWND>) };
    out.push(h);
    BOOL(1)
}

fn rect_of(h: HWND) -> Option<[i32; 4]> {
    let mut r = RECT::default();
    // SAFETY: a valid out pointer.
    unsafe { GetWindowRect(h, &mut r) }.ok()?;
    (r.right > r.left && r.bottom > r.top).then_some([r.left, r.top, r.right, r.bottom])
}

/// Post to a window of this desktop. Only for handles that come from its
/// window list, and only from its thread.
fn post_to(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> Result<(), String> {
    // SAFETY: PostMessageW copies the values.
    unsafe { PostMessageW(Some(probe::hwnd(hwnd)), msg, WPARAM(wparam), LPARAM(lparam)) }
        .map_err(|e| format!("input: post: {e}"))
}

fn client_point(hwnd: isize, x: i32, y: i32) -> isize {
    let p = probe::client_point(probe::hwnd(hwnd), POINT { x, y });
    background::point_lparam(p.x, p.y)
}

/// The point as the window's own process counts the screen.
fn screen_point(hwnd: isize, x: i32, y: i32) -> isize {
    let p = probe::logical_point(probe::hwnd(hwnd), POINT { x, y });
    background::point_lparam(p.x, p.y)
}

impl Worker {
    /// Every top level window of this desktop, topmost first.
    fn top_level(&self) -> Vec<HWND> {
        let mut found: Vec<HWND> = Vec::new();
        // SAFETY: the callback only pushes into `found`. It fails on a
        // desktop without windows, which leaves the list empty.
        let _ = unsafe {
            EnumDesktopWindows(
                Some(self.desktop),
                Some(collect),
                LPARAM(&mut found as *mut Vec<HWND> as isize),
            )
        };
        found
    }

    /// Bring minimized windows back: nothing else here could, and they would be
    /// in no picture and no element list. Whether there was one.
    fn restore(&self) -> bool {
        let mut any = false;
        for h in self.top_level() {
            // SAFETY: a window of this desktop; asynchronous, as in `arrange`.
            unsafe {
                if IsWindowVisible(h).as_bool() && IsIconic(h).as_bool() {
                    any |= ShowWindowAsync(h, SW_RESTORE).as_bool();
                }
            }
        }
        any
    }

    /// The visible top level windows of this desktop, topmost first.
    fn shown(&self) -> Vec<DeskWindow> {
        self.top_level()
            .into_iter()
            .filter_map(|h| {
                // SAFETY: read-only queries; a stale handle fails harmlessly.
                unsafe {
                    let mut cloaked = 0u32;
                    let cloaked = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut c_void, 4)
                        .is_ok()
                        && cloaked != 0;
                    if cloaked || !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
                        return None;
                    }
                    let rect = rect_of(h)?;
                    let class = probe::class_name(h);
                    let style = GetWindowLongPtrW(h, GWL_STYLE) as u32;
                    let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
                    Some(DeskWindow {
                        hwnd: h.0 as isize,
                        rect,
                        enabled: IsWindowEnabled(h).as_bool(),
                        owned: GetWindow(h, GW_OWNER).is_ok_and(|o| !o.0.is_null()),
                        resizable: style & WS_THICKFRAME.0 != 0,
                        tool: ex & WS_EX_TOOLWINDOW.0 != 0 || class == "#32768" || class == "tooltips_class32",
                        class,
                    })
                }
            })
            .collect()
    }

    /// Keep every window inside the 1280x800 area; whether one was moved.
    fn arrange(&mut self) -> bool {
        let mut moved = self.restore();
        if moved {
            thread::sleep(SETTLE); // back first, then sized
        }
        for w in self.shown() {
            let Some(([x, y, wide, high], resize)) = desk::placement(&w) else {
                continue;
            };
            if resize {
                let times = self.placed.entry(w.hwnd).or_insert(0);
                if *times >= 3 {
                    continue;
                }
                *times += 1;
            }
            let h = probe::hwnd(w.hwnd);
            let mut flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
            if !resize {
                flags |= SWP_NOSIZE;
            }
            // SAFETY: a window of this desktop; asynchronous, so a hung app
            // cannot hold this thread.
            unsafe {
                if resize && IsZoomed(h).as_bool() {
                    let _ = ShowWindowAsync(h, SW_SHOWNOACTIVATE);
                }
                moved |= SetWindowPos(h, None, x, y, wide, high, flags).is_ok();
            }
        }
        moved
    }

    fn draw(&mut self) -> Bgra {
        if self.arrange() {
            thread::sleep(SETTLE);
        }
        let shots: Vec<([i32; 4], Bgra)> = self
            .shown()
            .into_iter()
            .filter_map(|w| Some((w.rect, shoot(w.hwnd, w.rect)?)))
            .collect();
        desk::picture(&shots)
    }

    fn picture(&mut self) -> Result<Vec<u8>, String> {
        let image = self.draw();
        if self.jpeg.is_none() {
            self.jpeg = Some(jpeg::Jpeg::new()?);
        }
        self.jpeg.as_ref().ok_or("jpeg: none")?.encode(&image)
    }

    fn launch(&mut self, app: &App) -> Result<Launch, String> {
        let browserlike = desk::browserlike(Path::new(&app.exe));
        if self.restore() {
            thread::sleep(SETTLE);
        }
        let wanted = app.exe.to_lowercase();
        let here = self.shown().into_iter().find(|w| {
            probe::image_path(probe::owner_of(probe::hwnd(w.hwnd)).0).is_some_and(|p| p.to_lowercase() == wanted)
        });
        if let Some(w) = here {
            // SAFETY: a window of this desktop; only its place in the pile changes.
            unsafe {
                let _ = SetWindowPos(
                    probe::hwnd(w.hwnd),
                    None, // HWND_TOP
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
                );
            }
            (self.aimed, self.clicked) = (None, None);
            return Ok(Launch::There);
        }
        let holders = desk::holders(&desk::program(app), browserlike);
        if !holders.is_empty() && self.runs_elsewhere(&holders) {
            return Err("open_in_use".into());
        }
        let before = self.shown().iter().map(|w| w.hwnd).collect();
        Ok(Launch::Started(self.spawn(app, browserlike)?, before))
    }

    /// Whether a process of one of these names runs in this session outside
    /// this desktop's job. One that cannot be opened counts.
    fn runs_elsewhere(&self, names: &[String]) -> bool {
        let session = |pid| {
            let mut s = 0u32;
            // SAFETY: a plain out parameter.
            unsafe { ProcessIdToSessionId(pid, &mut s) }.ok().map(|()| s)
        };
        // SAFETY: no arguments.
        let mine = session(unsafe { GetCurrentProcessId() });
        // SAFETY: a snapshot this function owns; the entry has its size set.
        unsafe {
            let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).map(Owned) else {
                return true;
            };
            let mut entry = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut more = Process32FirstW(snapshot.0, &mut entry).is_ok();
            while more {
                let end = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
                let file = String::from_utf16_lossy(&entry.szExeFile[..end]).to_lowercase();
                if names.contains(&file) && session(entry.th32ProcessID) == mine {
                    let ours = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, entry.th32ProcessID)
                        .map(Owned)
                        .is_ok_and(|p| {
                            let mut inside = BOOL(0);
                            IsProcessInJob(p.0, Some(self.job.0), &mut inside).is_ok() && inside.as_bool()
                        });
                    if !ours {
                        return true;
                    }
                }
                more = Process32NextW(snapshot.0, &mut entry).is_ok();
            }
        }
        false
    }

    /// Start a program on this desktop, in its job from its first
    /// instruction; returns a job of its own inside that one.
    fn spawn(&mut self, app: &App, browserlike: bool) -> Result<Owned, String> {
        let mut line: Vec<u16> = desk::command_line(app, browserlike)
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let mut desktop: Vec<u16> = self.name.encode_utf16().chain(Some(0)).collect();
        let vars = std::env::vars_os().map(|(n, v)| (n.to_string_lossy().into(), v.to_string_lossy().into()));
        let environment = desk::environment(vars);
        let home = std::env::var_os("USERPROFILE").map(|h| HSTRING::from(h.as_os_str()));
        let own = job(false)?;
        let si = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            lpDesktop: PWSTR(desktop.as_mut_ptr()),
            ..Default::default()
        };
        let mut pi = PROCESS_INFORMATION::default();
        // SAFETY: every buffer lives through the call; the handles it returns
        // are owned below.
        unsafe {
            CreateProcessW(
                &HSTRING::from(&app.exe),
                Some(PWSTR(line.as_mut_ptr())),
                None,
                None,
                false,
                CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT,
                Some(environment.as_ptr().cast()),
                home.as_ref().map_or(PCWSTR::null(), |h| PCWSTR(h.as_ptr())),
                &si,
                &mut pi,
            )
        }
        .map_err(|e| {
            // ERROR_ELEVATION_REQUIRED: the question would be on the user's screen.
            if e.code().0 as u32 & 0xFFFF == 740 {
                "open_not_here".to_string()
            } else {
                format!("open: {}: {e}", app.name)
            }
        })?;
        let (process, main) = (Owned(pi.hProcess), Owned(pi.hThread));
        // SAFETY: a suspended process of ours.
        unsafe {
            if let Err(e) = AssignProcessToJobObject(self.job.0, process.0)
                .and_then(|()| AssignProcessToJobObject(own.0, process.0))
            {
                let _ = TerminateProcess(process.0, 1);
                return Err(format!("open: {}: job object: {e}", app.name));
            }
            ResumeThread(main.0);
        }
        Ok(own)
    }

    /// The window, inside the topmost one at this point, that gets the mouse.
    fn under(&self, x: i32, y: i32) -> Result<(DeskWindow, isize), String> {
        let shown = self.shown();
        let top = desk::top_at(&shown, x, y)
            .filter(|w| w.enabled)
            .ok_or("off_target_window")?
            .clone();
        let mut inner: Vec<HWND> = Vec::new();
        // SAFETY: the callback only pushes into `inner`.
        let _ = unsafe {
            EnumChildWindows(
                Some(probe::hwnd(top.hwnd)),
                Some(collect),
                LPARAM(&mut inner as *mut Vec<HWND> as isize),
            )
        };
        let inner: Vec<(isize, [i32; 4])> = inner
            .into_iter()
            // SAFETY: read-only queries on children of a window of this desktop.
            .filter(|h| unsafe { IsWindowVisible(*h).as_bool() && IsWindowEnabled(*h).as_bool() })
            .filter_map(|h| Some((h.0 as isize, rect_of(h)?)))
            .collect();
        let target = desk::child_at(top.hwnd, &inner, x, y);
        Ok((top, target))
    }

    /// What part of the window's frame is at this point (WM_NCHITTEST).
    fn hit(hwnd: isize, x: i32, y: i32) -> usize {
        let mut hit = 0usize;
        // SAFETY: a sent message with no pointers, given up on a hung app.
        unsafe {
            SendMessageTimeoutW(
                probe::hwnd(hwnd),
                WM_NCHITTEST,
                WPARAM(0),
                LPARAM(screen_point(hwnd, x, y)),
                SMTO_ABORTIFHUNG,
                500,
                Some(&mut hit),
            );
        }
        hit
    }

    fn button(&mut self, msg: u32, x: i32, y: i32, wparam: usize) -> Result<(), String> {
        let down = matches!(
            msg,
            background::WM_LBUTTONDOWN | background::WM_RBUTTONDOWN | background::WM_MBUTTONDOWN
        );
        if !down {
            // The release goes where the button went down, as a capture does.
            return match self.pressed.take() {
                Some(0) => Ok(()),
                Some(h) => {
                    post_to(h, msg, wparam, client_point(h, x, y))?;
                    // Time to take the focus before keys are aimed.
                    thread::sleep(POLL);
                    Ok(())
                }
                None => Err("off_target_window".into()),
            };
        }
        let (top, target) = self.under(x, y)?;
        if target == top.hwnd && !top.tool {
            match Self::hit(top.hwnd, x, y) {
                HTCLOSE => {
                    self.pressed = Some(0);
                    return post_to(top.hwnd, WM_SYSCOMMAND, SC_CLOSE, 0);
                }
                HTCAPTION | HTSYSMENU | HTMENU | HTMINBUTTON | HTMAXBUTTON => {
                    return Err("bad_command: that is the title bar or the menu bar; use the element list".into());
                }
                _ => {}
            }
        }
        let at = client_point(target, x, y);
        post_to(target, WM_MOUSEMOVE, 0, at)?;
        // Windows makes a double click only from real input, so it is named
        // here, for the classes that ask for it.
        // SAFETY: plain queries.
        let (quick, takes) = unsafe {
            (
                Duration::from_millis(GetDoubleClickTime().into()),
                GetClassLongPtrW(probe::hwnd(target), GCL_STYLE) as u32 & CS_DBLCLKS.0 != 0,
            )
        };
        let double = takes
            && self
                .last_down
                .is_some_and(|(h, m, t)| h == target && m == msg && t.elapsed() < quick);
        // Each button's double click is two after its down.
        post_to(target, if double { msg + 2 } else { msg }, wparam, at)?;
        self.last_down = (!double).then(|| (target, msg, Instant::now()));
        (self.aimed, self.clicked, self.pressed) = (None, Some(target), Some(target));
        Ok(())
    }

    /// Where keys go now (see [`desk::key_window`]).
    fn keys_to(&self) -> Result<isize, String> {
        let front = self
            .shown()
            .into_iter()
            .find(|w| !w.tool && w.enabled)
            .ok_or("off_target_window")?
            .hwnd;
        let mut gui = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: plain queries on a window of this desktop.
        let focus = unsafe {
            let thread = GetWindowThreadProcessId(probe::hwnd(front), None);
            GetGUIThreadInfo(thread, &mut gui)
                .ok()
                .map(|()| gui.hwndFocus.0 as isize)
        };
        // SAFETY: a plain query.
        let inside = |h: isize| unsafe { GetAncestor(probe::hwnd(h), GA_ROOT) }.0 as isize == front;
        Ok(desk::key_window([self.aimed, focus, self.clicked], front, &inside))
    }

    fn post(&mut self, msgs: Vec<Msg>) -> Result<(), String> {
        let mut keys_to = None;
        for m in msgs {
            match m {
                Msg::Mouse { msg, x, y, wparam } => {
                    keys_to = None;
                    self.button(msg, x.floor() as i32, y.floor() as i32, wparam)?;
                }
                Msg::Wheel { msg, x, y, delta } => {
                    let (x, y) = (x.floor() as i32, y.floor() as i32);
                    let (_, target) = self.under(x, y)?;
                    post_to(target, msg, ((delta as u16) as usize) << 16, screen_point(target, x, y))?;
                }
                Msg::Key { msg, vk } => {
                    let h = match keys_to {
                        Some(h) => h,
                        None => *keys_to.insert(self.keys_to()?),
                    };
                    // SAFETY: a pure mapping call.
                    let scan = unsafe { MapVirtualKeyW(vk.into(), MAPVK_VK_TO_VSC) };
                    let extended = keys::EXTENDED_VKS.contains(&vk);
                    post_to(h, msg, vk.into(), background::key_lparam(msg, scan, extended))?;
                    if vk == keys::VK_TAB && msg == background::WM_KEYUP {
                        (self.aimed, keys_to) = (None, None);
                        thread::sleep(POLL); // the focus moves first
                    }
                }
                Msg::Char { unit } => {
                    let h = match keys_to {
                        Some(h) => h,
                        None => *keys_to.insert(self.keys_to()?),
                    };
                    post_to(h, background::WM_CHAR, unit.into(), 1)?;
                }
                Msg::Sleep { ms } => thread::sleep(Duration::from_millis(ms)),
            }
        }
        Ok(())
    }

    fn windows(&self) -> Vec<(isize, WindowInfo)> {
        let start = probe::memo_start_time();
        self.shown()
            .into_iter()
            .filter_map(|w| {
                let (pid, _) = probe::owner_of(probe::hwnd(w.hwnd));
                let start_time = start(pid)?;
                let [l, t, r, b] = w.rect.map(f64::from);
                Some((
                    w.hwnd,
                    WindowInfo {
                        owner: TargetBinding { pid, start_time },
                        rect: [l, t, r - l, b - t],
                        on_screen: true,
                    },
                ))
            })
            .collect()
    }

    /// The windows of `target`, without those that one of its own covers whole.
    fn in_sight(&self, target: TargetBinding) -> Vec<(isize, WindowInfo)> {
        let shown = self.shown();
        let mut windows = self.windows();
        windows.retain(|(_, w)| w.owner == target);
        let own: Vec<DeskWindow> = windows
            .iter()
            .filter_map(|(h, _)| shown.iter().find(|s| s.hwnd == *h).cloned())
            .collect();
        windows.retain(|(h, _)| {
            let at = own.iter().position(|s| s.hwnd == *h);
            at.is_none_or(|i| !desk::covered(&own[i], &own[..i]))
        });
        windows
    }

    /// The app in front, with its program's name.
    fn front(&self) -> Option<(TargetBinding, String)> {
        let front = self.shown().into_iter().find(|w| !w.tool)?;
        let (pid, _) = probe::owner_of(probe::hwnd(front.hwnd));
        let start_time = probe::start_time(pid)?;
        let path = probe::image_path(pid)?;
        let name = path.rsplit('\\').next()?;
        let name = name.strip_suffix(".exe").unwrap_or(name).to_string();
        Some((TargetBinding { pid, start_time }, name))
    }

    fn ax(&mut self) -> Result<&mut ax::WinAx, String> {
        if self.ax.is_none() {
            // Not `background`: a focus here takes nothing from the user.
            self.ax = Some(ax::WinAx::new(false)?);
        }
        self.ax.as_mut().ok_or_else(|| "uia: not running".into())
    }

    fn act(&mut self, target: TargetBinding, element: &AxElement, action: &AxAction) -> Result<&'static str, String> {
        let ax = self.ax()?;
        let native = ax.window_of(target, element);
        let done = ax.act(target, element, action);
        // A control with a window of its own takes the keys that follow.
        let focusing = *action == AxAction::Focus || (*action == AxAction::Press && element.role == "field");
        let typing = matches!(action, AxAction::Insert(_));
        if let Some(h) = native
            && (focusing || (typing && done.is_ok()))
        {
            self.aimed = Some(h);
            if focusing {
                // Without an input desktop SetFocus may be refused; keys are
                // posted to the control anyway.
                return Ok("ax-focus");
            }
        }
        done
    }
}

/// What the window draws, at its own size.
fn shoot(hwnd: isize, rect: [i32; 4]) -> Option<Bgra> {
    let h = probe::hwnd(hwnd);
    let width = (rect[2] - rect[0]).min(2 * SIZE[0] as i32);
    let height = (rect[3] - rect[1]).min(2 * SIZE[1] as i32);
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height, // top row first
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: a memory DC and a DIB section of this function, both deleted
    // below; `bits` holds width * height * 4 bytes while the bitmap lives.
    unsafe {
        // PrintWindow waits for the app: one that hangs is left black.
        if IsHungAppWindow(h).as_bool() {
            return None;
        }
        let dc = CreateCompatibleDC(None);
        let mut bits: *mut c_void = std::ptr::null_mut();
        let Ok(bitmap) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(dc);
            return None;
        };
        let old = SelectObject(dc, bitmap.into());
        let len = width as usize * height as usize * 4;
        let mut image = None;
        for flags in [PW_RENDERFULLCONTENT, 0] {
            if !PrintWindow(h, dc, PRINT_WINDOW_FLAGS(flags)).as_bool() {
                continue;
            }
            let _ = GdiFlush();
            let shot = Bgra {
                width: width as u32,
                height: height as u32,
                data: std::slice::from_raw_parts(bits as *const u8, len).to_vec(),
            };
            let drawn = !desk::blank(&shot);
            image = Some(shot);
            if drawn {
                break;
            }
        }
        SelectObject(dc, old);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(dc);
        image
    }
}

/// The program behind a Start menu entry.
fn lookup(name: &str) -> Result<App, String> {
    let list = apps::list()?;
    let Some((found, id)) = desk::find(name, &list) else {
        // File Explorer and its folders open in the shell on the user's desktop.
        return Err(if apps::folder(name).is_some() {
            "open_not_here".into()
        } else {
            "open_not_found".into()
        });
    };
    let address = HSTRING::from(format!("shell:AppsFolder\\{id}"));
    // SAFETY: plain COM calls; the strings the shell allocates are freed once.
    let (exe, args) = unsafe {
        let item: IShellItem2 =
            SHCreateItemFromParsingName(&address, None).map_err(|e| format!("open: {name}: {e}"))?;
        let text = |key| {
            item.GetString(key).ok().and_then(|raw| {
                let text = raw.to_string().ok();
                CoTaskMemFree(Some(raw.0 as *const c_void));
                text
            })
        };
        (
            text(&PKEY_Link_TargetParsingPath).unwrap_or_default(),
            text(&PKEY_Link_Arguments).unwrap_or_default(),
        )
    };
    let exe = if exe.is_empty() {
        known_folder_program(id).unwrap_or_default()
    } else {
        exe
    };
    if desk::packaged(id, &exe) || !desk::runs_there(&exe) {
        return Err("open_not_here".into());
    }
    Ok(App {
        name: found.clone(),
        exe,
        args,
    })
}

fn known_folder_program(id: &str) -> Option<String> {
    let (folder, rest) = desk::in_known_folder(id)?;
    let folder = GUID::try_from(folder).ok()?;
    // SAFETY: the shell allocates the path; it is copied, then freed once.
    let folder = unsafe {
        let raw = SHGetKnownFolderPath(&folder, KF_FLAG_DEFAULT, None).ok()?;
        let path = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0 as *const c_void));
        path?
    };
    Some(format!("{folder}\\{rest}"))
}

struct DeskCapture(Arc<Desk>);

impl Capture for DeskCapture {
    fn displays(&self) -> Vec<DisplayInfo> {
        vec![Desk::display()]
    }

    fn display_bounds(&self, display: u32) -> Option<[f64; 4]> {
        (display == 1).then(|| [0.0, 0.0, SIZE[0].into(), SIZE[1].into()])
    }

    fn windows(&self) -> Vec<WindowInfo> {
        let windows = self.0.call(false, |w| w.windows()).unwrap_or_default();
        windows.into_iter().map(|(_, w)| w).collect()
    }

    fn grab(&mut self, _display: u32, plan: &CapturePlan) -> Result<Frame, String> {
        if plan.keep.is_some() {
            return Err("capture: no Private mode on a desktop of its own".into());
        }
        Ok(Frame {
            jpeg: self.0.call(true, Worker::picture)??,
            width: SIZE[0],
            height: SIZE[1],
            owner: None,
        })
    }
}

/// Posted messages on the desktop, and `open`.
pub struct DeskInput {
    desk: Arc<Desk>,
}

impl DeskInput {
    pub fn new(desk: Arc<Desk>) -> DeskInput {
        DeskInput { desk }
    }
}

impl Input for DeskInput {
    fn name(&self) -> &'static str {
        "own-desktop"
    }

    fn post(
        &mut self,
        events: &[PlannedEvent],
        mode: Mode,
        _target: Option<TargetBinding>,
    ) -> Result<&'static str, String> {
        if mode != Mode::Background {
            return Err("bad_command: only Background has a desktop of its own".into());
        }
        // Posted messages change no key state, so no shortcut can be sent.
        let msgs = background::messages(events).map_err(|e| {
            if e.contains("modifiers") {
                "bad_command: shortcuts with ctrl, alt, shift or win do not work on this desktop; use the element list"
                    .into()
            } else {
                e
            }
        })?;
        self.desk.call(true, move |w| w.post(msgs))??;
        Ok("pid-events")
    }

    /// Posted messages hold nothing down.
    fn let_go(&mut self) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }

    fn open(&mut self, name: &str) -> Result<String, String> {
        self.desk.open(name)
    }
}

/// The controls of the app in front of the desktop.
pub struct DeskAx {
    desk: Arc<Desk>,
}

impl DeskAx {
    pub fn new(desk: Arc<Desk>) -> DeskAx {
        DeskAx { desk }
    }
}

impl Accessibility for DeskAx {
    fn tree(&mut self, target: TargetBinding, region: [f64; 4], frame: [u32; 2]) -> Result<Vec<AxNode>, String> {
        let read = self.desk.call(false, move |w| {
            let windows = w.in_sight(target);
            w.ax()?.tree_of(&windows, target, region, frame)
        });
        // A help, never a need: the picture still shows the controls.
        Ok(read.and_then(|r| r).unwrap_or_default())
    }

    fn act(&mut self, target: TargetBinding, element: &AxElement, action: &AxAction) -> Result<&'static str, String> {
        let (element, action) = (element.clone(), action.clone());
        self.desk.call(false, move |w| w.act(target, &element, &action))?
    }

    fn wants_keys(&mut self, target: TargetBinding, field: &AxElement) -> bool {
        let field = field.clone();
        let asked = self
            .desk
            .call(false, move |w| Ok::<_, String>(w.ax()?.wants_keys(target, &field)));
        asked.and_then(|a| a).unwrap_or(false)
    }

    fn front(&mut self) -> Option<(TargetBinding, String)> {
        self.desk.call(false, |w| w.front()).ok()?
    }
}
