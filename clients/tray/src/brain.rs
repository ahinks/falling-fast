//! Starts, reuses, restarts and stops the brain (the Python process the
//! assistants talk to over a local WebSocket).
//!
//! A brain that is already listening is reused and never touched. Otherwise
//! the bundled one is started with the provider's key in its environment only
//! (never arguments or files) and with its stdin held open: the brain quits
//! when the app closes that pipe, so a crashed app leaves no brain behind.
//! The brain's output goes to a log with key values scrubbed.
//!
//! Each brain the app starts gets a fresh owner token, in its environment
//! only. The assistants prove they hold it and check that the brain does too
//! (core's `owner`), so the brain serves this app alone and nothing is sent
//! to another program on the port. A brain that ran before this app started
//! one is reused and has no token of ours: its sessions are unproven and get
//! no Drive. Once the app has started a brain, nothing else on the port is used.

use std::collections::VecDeque;
use std::fmt;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use fallingfast_client_core::owner;

use crate::secrets::Secrets;
use crate::settings::{self, Settings};

const DEFAULT_PORT: u16 = 8765;
const TAIL_LINES: usize = 40;

/// Where the assistants connect, `ws://127.0.0.1:<port>/v1/session`, and the
/// owner token of the brain the app started there. Clones share the token: a
/// restart changes it for every assistant's next connection.
#[derive(Clone)]
pub struct BrainUrl {
    url: String,
    token: Arc<Mutex<Option<String>>>,
}

impl BrainUrl {
    pub fn as_str(&self) -> &str {
        &self.url
    }

    /// What a session proves, and expects the brain to prove, right now.
    /// None: a brain someone else started, used unverified.
    pub fn owner_token(&self) -> Option<String> {
        self.token.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The brain at `url`, started with `token`.
    pub fn owned(url: &str, token: &str) -> Self {
        let brain = Self::from(url);
        brain.set_token(Some(token.into()));
        brain
    }

    /// The brain there restarted with another token, or (None) is someone else's.
    pub fn set_token(&self, token: Option<String>) {
        *self.token.lock().unwrap_or_else(PoisonError::into_inner) = token;
    }
}

/// A brain the app did not start.
impl From<&str> for BrainUrl {
    fn from(url: &str) -> Self {
        Self {
            url: url.into(),
            token: Arc::default(),
        }
    }
}

impl From<&String> for BrainUrl {
    fn from(url: &String) -> Self {
        url.as_str().into()
    }
}

/// Never shows the token.
impl fmt::Debug for BrainUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "BrainUrl({}, owned: {})", self.url, self.owner_token().is_some())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrainError {
    /// The provider needs a key and none is saved: open Settings.
    MissingKey(String),
    /// Plain words about why the brain is not up.
    DidNotStart(String),
}

impl BrainError {
    pub fn opens_settings(&self) -> bool {
        matches!(self, Self::MissingKey(_))
    }
}

impl fmt::Display for BrainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingKey(provider) => write!(f, "Add your {provider} key in Settings to start Falling Fast."),
            Self::DidNotStart(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for BrainError {}

fn port_taken_copy(port: u16) -> String {
    format!("Another program took Falling Fast's port ({port}). Close it, or quit Falling Fast and start it again.")
}

struct Own {
    child: Child,
    started: Instant,
    /// Held open; dropping it tells the brain to quit.
    stdin: Option<ChildStdin>,
    fingerprint: u64,
    tail: Arc<Mutex<VecDeque<String>>>,
    readers: Vec<JoinHandle<()>>,
}

pub struct BrainSupervisor {
    secrets: Secrets,
    port: u16,
    /// Program and its leading arguments; `serve ...` is appended.
    command: Vec<String>,
    log_path: Option<PathBuf>,
    start_timeout: Duration,
    own: Option<Own>,
    /// Shared with every `BrainUrl` handed out. It outlives the brain it was
    /// made for: until the next one starts, whatever takes the port is
    /// refused, not trusted.
    token: Arc<Mutex<Option<String>>>,
}

impl BrainSupervisor {
    pub fn new(secrets: Secrets) -> Self {
        Self {
            secrets,
            port: DEFAULT_PORT,
            command: brain_command(),
            log_path: settings::brain_log_path(),
            // A first start is slow: every file is read cold, and Windows
            // scans each one. As long as the other launchers wait.
            start_timeout: Duration::from_secs(60),
            own: None,
            token: Arc::default(),
        }
    }

    pub fn with_command(mut self, command: Vec<String>) -> Self {
        self.command = command;
        self
    }

    pub fn with_port(mut self, port: u16) -> Self {
        self.port = port;
        self
    }

    pub fn with_log_path(mut self, path: PathBuf) -> Self {
        self.log_path = Some(path);
        self
    }

    pub fn with_start_timeout(mut self, timeout: Duration) -> Self {
        self.start_timeout = timeout;
        self
    }

    fn url(&self) -> BrainUrl {
        BrainUrl {
            url: format!("ws://127.0.0.1:{}/v1/session", self.port),
            token: Arc::clone(&self.token),
        }
    }

    /// Something else listens on the port. Before this app started a brain
    /// that is one the user runs; after, it took the port while ours was down
    /// and gets neither the screen nor the assistants that trusted ours.
    fn taken(&self) -> Result<BrainUrl, BrainError> {
        if self.url().owner_token().is_some() {
            return Err(BrainError::DidNotStart(port_taken_copy(self.port)));
        }
        Ok(self.reuse())
    }

    /// Someone else's brain: no token of ours to prove.
    fn reuse(&self) -> BrainUrl {
        let url = self.url();
        url.set_token(None);
        url
    }

    fn listening(&self) -> bool {
        TcpStream::connect_timeout(&([127, 0, 0, 1], self.port).into(), Duration::from_millis(250)).is_ok()
    }

    /// Blocks (polls up to the start timeout, 20 s by default): call it off the GUI thread.
    ///
    /// A brain to connect to: the one we started (restarted when the model,
    /// a key or the pointer changed), one already listening (left alone), or
    /// a new one.
    pub fn ensure(&mut self, settings: &Settings) -> Result<BrainUrl, BrainError> {
        // A brain someone else started is used as it is: its keys are its
        // own, so the keyring is not even read (it may be locked or absent).
        if self.own.is_none() && self.listening() {
            return self.taken();
        }
        let provider = settings::provider(&settings.provider);
        let env = settings::brain_env(settings, &self.secrets).map_err(BrainError::DidNotStart)?;
        let serve = self.serve_args(settings);
        let fingerprint = fingerprint(&self.command, &serve, &env);

        if let Some(own) = &mut self.own {
            let alive = matches!(own.child.try_wait(), Ok(None));
            if alive && own.fingerprint == fingerprint && self.listening() {
                return Ok(self.url());
            }
            self.stop();
        }
        if self.listening() {
            return self.taken();
        }

        if let Some(account) = provider.key_account
            && !env.iter().any(|(k, v)| k == account && !v.is_empty())
        {
            return Err(BrainError::MissingKey(provider.name.into()));
        }
        if settings.provider.eq_ignore_ascii_case("Local") && settings::address_refused(&settings.local.address) {
            return Err(BrainError::DidNotStart(settings::CREDENTIALS_COPY.into()));
        }
        self.start(&serve, env, fingerprint)
    }

    /// How long the brain this app started had run, when it has quit on its
    /// own. None while it runs, and for a brain someone else started.
    pub fn died(&mut self) -> Option<Duration> {
        let own = self.own.as_mut()?;
        (!matches!(own.child.try_wait(), Ok(None))).then(|| own.started.elapsed())
    }

    /// Stop our own brain (if any) and start it again. Blocks like `ensure`.
    pub fn restart(&mut self, settings: &Settings) -> Result<BrainUrl, BrainError> {
        self.stop();
        self.ensure(settings)
    }

    /// Stop the brain this app started; a brain someone else started stays.
    /// Blocks up to about 3 s (grace period, then kill): off the GUI thread.
    pub fn stop(&mut self) {
        let Some(mut own) = self.own.take() else { return };
        drop(own.stdin.take());
        let end = Instant::now() + Duration::from_secs(2);
        while matches!(own.child.try_wait(), Ok(None)) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        if matches!(own.child.try_wait(), Ok(None)) {
            let _ = own.child.kill();
            let _ = own.child.wait();
        }
        join_briefly(&mut own.readers);
    }

    fn serve_args(&self, settings: &Settings) -> Vec<String> {
        ["serve", "--host", "127.0.0.1", "--port"]
            .into_iter()
            .map(str::to_owned)
            .chain([self.port.to_string(), "--provider".into(), settings::spec(settings)])
            .collect()
    }

    fn start(
        &mut self,
        serve: &[String],
        mut env: Vec<(String, String)>,
        fingerprint: u64,
    ) -> Result<BrainUrl, BrainError> {
        let Some((program, leading)) = self.command.split_first() else {
            return Err(BrainError::DidNotStart(NOT_INSTALLED.into()));
        };
        // A new token for each brain, given out before it can listen. Not in
        // the fingerprint: it never causes a restart.
        let token = owner::random_hex().map_err(BrainError::DidNotStart)?;
        self.url().set_token(Some(token.clone()));
        env.push((owner::TOKEN_ENV.into(), token));
        let redact: Vec<String> = env
            .iter()
            .filter(|(k, _)| k.ends_with("_KEY") || k.ends_with("_TOKEN"))
            .map(|(_, v)| v.clone())
            .collect();
        let mut cmd = launch_command(program, leading, serve, env);
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000);
        // Its stdin pipe already ends it with the app; tied as well, so a
        // brain stuck before it reads stdin goes too.
        let mut child = crate::tied::spawn_tied_to_parent(&mut cmd).map_err(|e| {
            let why = if e.kind() == std::io::ErrorKind::NotFound {
                NOT_INSTALLED.to_owned()
            } else {
                format!("The brain could not start: {e}")
            };
            BrainError::DidNotStart(redact_text(&why, &redact))
        })?;

        let tail = Arc::new(Mutex::new(VecDeque::new()));
        let log = Arc::new(Mutex::new(self.open_log()));
        let mut readers = Vec::new();
        let streams: [Option<Box<dyn std::io::Read + Send>>; 2] = [
            child.stdout.take().map(|s| Box::new(s) as _),
            child.stderr.take().map(|s| Box::new(s) as _),
        ];
        for stream in streams.into_iter().flatten() {
            let (tail, log, redact) = (Arc::clone(&tail), Arc::clone(&log), redact.clone());
            readers.push(std::thread::spawn(move || {
                // Bytes, not `lines()`: one that is not UTF-8 would end the
                // reader, and the brain's next line would find a closed pipe.
                let mut stream = BufReader::new(stream);
                let mut bytes = Vec::new();
                while matches!(stream.read_until(b'\n', &mut bytes), Ok(n) if n > 0) {
                    let line = redact_text(String::from_utf8_lossy(&bytes).trim_end_matches(['\r', '\n']), &redact);
                    bytes.clear();
                    if let Ok(mut file) = log.lock()
                        && let Some(file) = file.as_mut()
                    {
                        let _ = writeln!(file, "{line}");
                    }
                    if let Ok(mut tail) = tail.lock() {
                        if tail.len() == TAIL_LINES {
                            tail.pop_front();
                        }
                        tail.push_back(line);
                    }
                }
            }));
        }
        let stdin = child.stdin.take();
        self.own = Some(Own {
            child,
            started: Instant::now(),
            stdin,
            fingerprint,
            tail,
            readers,
        });

        let end = Instant::now() + self.start_timeout;
        loop {
            let exited = self
                .own
                .as_mut()
                .is_some_and(|o| !matches!(o.child.try_wait(), Ok(None)));
            if exited || Instant::now() >= end {
                let why = self.failure_text(exited);
                self.stop();
                return Err(BrainError::DidNotStart(why));
            }
            if self.listening() {
                return Ok(self.url());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn failure_text(&mut self, exited: bool) -> String {
        if exited && let Some(own) = &mut self.own {
            join_briefly(&mut own.readers);
        }
        let tail = self
            .own
            .as_ref()
            .and_then(|o| {
                o.tail
                    .lock()
                    .ok()
                    .map(|t| t.iter().cloned().collect::<Vec<_>>().join("\n"))
            })
            .unwrap_or_default();
        if exited || !tail.is_empty() {
            explain(&tail, self.port)
        } else {
            format!(
                "The brain did not answer within {} seconds.",
                self.start_timeout.as_secs()
            )
        }
    }

    fn open_log(&self) -> Option<std::fs::File> {
        let path = self.log_path.as_ref()?;
        std::fs::create_dir_all(path.parent()?).ok()?;
        std::fs::OpenOptions::new().create(true).append(true).open(path).ok()
    }
}

impl Drop for BrainSupervisor {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The waits before a brain that stopped is started again, in seconds; after
/// the last, every `STEADY`.
const RESTART_DELAYS_S: [u64; 5] = [1, 2, 5, 15, 30];
/// A brain that ran this long starts the waits over.
const STEADY: Duration = Duration::from_secs(60);
/// How often the keeper looks whether the brain still runs.
const LOOK: Duration = Duration::from_secs(1);

/// How long to wait before the next restart.
#[derive(Debug, Default)]
pub struct Backoff(usize);

impl Backoff {
    /// `ran`: how long the brain that just stopped had run (zero for one
    /// that never started).
    pub fn after(&mut self, ran: Duration) -> Duration {
        if ran >= STEADY {
            self.0 = 0;
        }
        let seconds = RESTART_DELAYS_S.get(self.0).copied().unwrap_or(STEADY.as_secs());
        self.0 = self.0.saturating_add(1);
        Duration::from_secs(seconds)
    }
}

/// What the GUI and the keeper share.
#[derive(Default)]
pub struct Link {
    /// The app is quitting: no brain starts any more.
    pub quitting: AtomicBool,
    /// News not shown yet: why the brain is down, or None once it is up.
    news: Mutex<Option<Option<String>>>,
}

impl Link {
    pub fn tell(&self, news: Option<String>) {
        *self.news.lock().unwrap_or_else(PoisonError::into_inner) = Some(news);
    }

    pub fn take(&self) -> Option<Option<String>> {
        self.news.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

/// The one thread that changes the brain after the start: it applies the
/// newest Settings, and starts a brain of the app's own again when it stops.
pub struct Keeper {
    settings: Sender<Settings>,
    link: Arc<Link>,
    brain: Arc<Mutex<BrainSupervisor>>,
}

impl Keeper {
    /// `notify` runs after each piece of news.
    pub fn start(
        brain: BrainSupervisor,
        settings: Settings,
        link: Arc<Link>,
        notify: impl Fn() + Send + 'static,
    ) -> Keeper {
        let brain = Arc::new(Mutex::new(brain));
        let (tx, rx) = channel();
        let (kept, shared) = (brain.clone(), link.clone());
        std::thread::spawn(move || keep(&kept, &rx, settings, &shared, &notify));
        Keeper {
            settings: tx,
            link,
            brain,
        }
    }

    /// Restarts the brain the app started if these Settings need it. Returns
    /// at once.
    pub fn apply(&self, settings: Settings) {
        let _ = self.settings.send(settings);
    }
}

impl Drop for Keeper {
    fn drop(&mut self) {
        self.link.quitting.store(true, Ordering::SeqCst);
        // Busy starting one: the thread stops it when it is done.
        if let Ok(mut brain) = self.brain.try_lock() {
            brain.stop();
        }
    }
}

/// The last of the Settings that wait: the ones in between are out of date.
fn newest(mut settings: Settings, waiting: &Receiver<Settings>) -> Settings {
    while let Ok(next) = waiting.try_recv() {
        settings = next;
    }
    settings
}

fn keep(
    brain: &Mutex<BrainSupervisor>,
    changes: &Receiver<Settings>,
    mut settings: Settings,
    link: &Link,
    notify: &dyn Fn(),
) {
    let lock = || brain.lock().unwrap_or_else(PoisonError::into_inner);
    let tell = |news| {
        link.tell(news);
        notify();
    };
    let quitting = || link.quitting.load(Ordering::SeqCst);
    let mut backoff = Backoff::default();
    // When to try again after a brain that stopped or did not start.
    let mut retry: Option<Instant> = None;
    loop {
        let wait = retry.map_or(LOOK, |at| at.saturating_duration_since(Instant::now()).min(LOOK));
        match changes.recv_timeout(wait) {
            Ok(next) => settings = newest(next, changes),
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => match retry {
                Some(at) if Instant::now() >= at => {}
                Some(_) => continue,
                None => {
                    let ran = lock().died();
                    if let Some(ran) = ran
                        && !quitting()
                    {
                        let delay = backoff.after(ran);
                        retry = Some(Instant::now() + delay);
                        tell(Some(format!(
                            "The brain stopped. Falling Fast starts it again in {} s.",
                            delay.as_secs()
                        )));
                    }
                    continue;
                }
            },
        }
        if quitting() {
            return;
        }
        let result = lock().ensure(&settings);
        if quitting() {
            lock().stop();
            return;
        }
        match result {
            Ok(_) => {
                retry = None;
                tell(None);
            }
            Err(e) => {
                eprintln!("fallingfast-tray: the brain: {e}");
                // A missing key waits for Settings.
                retry = (!e.opens_settings()).then(|| Instant::now() + backoff.after(Duration::ZERO));
                tell(Some(e.to_string()));
            }
        }
    }
}

fn launch_command(program: &str, leading: &[String], serve: &[String], env: Vec<(String, String)>) -> Command {
    let mut cmd = Command::new(program);
    // The user's shell must not turn a setting off or on behind the app's back.
    for name in settings::MANAGED_ENV {
        cmd.env_remove(name);
    }
    cmd.args(leading).args(serve).envs(env);
    cmd
}

/// Wait for the log readers, but not forever: a killed brain's grandchild may
/// still hold the pipes. Stragglers are left to end on their own.
fn join_briefly(readers: &mut Vec<JoinHandle<()>>) {
    let end = Instant::now() + Duration::from_secs(1);
    while readers.iter().any(|r| !r.is_finished()) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
    }
    for reader in readers.drain(..) {
        if reader.is_finished() {
            let _ = reader.join();
        }
    }
}

/// The program and leading arguments that run the brain's command line
/// (`fallingfast.cli`): `FALLINGFAST_BRAIN_CMD` when set, else the bundled Python.
pub fn brain_command() -> Vec<String> {
    std::env::var("FALLINGFAST_BRAIN_CMD")
        .ok()
        .map(|c| c.split_whitespace().map(str::to_owned).collect::<Vec<_>>())
        .filter(|c| !c.is_empty())
        .unwrap_or_else(bundled_command)
}

const NOT_INSTALLED: &str = "Falling Fast could not find its brain. Reinstall Falling Fast.";

/// Falling Fast's own Python: `/opt/fallingfast/python/bin/python3`, or on Windows
/// `brain\python\python.exe` in the install folder.
pub fn bundled_python() -> PathBuf {
    if cfg!(windows) {
        std::env::current_exe()
            .map(|exe| python_for(&exe))
            .unwrap_or_else(|_| PathBuf::from("python.exe"))
    } else {
        PathBuf::from("/opt/fallingfast/python/bin/python3")
    }
}

/// The MSI's layout: the app in `app\`, Python in `brain\python\` beside it.
fn python_for(exe: &Path) -> PathBuf {
    let install = exe.parent().and_then(Path::parent).unwrap_or(Path::new(""));
    install.join("brain").join("python").join("python.exe")
}

fn bundled_command() -> Vec<String> {
    let python = bundled_python().display().to_string();
    // -I: ignore the user's Python setup (it implies -E, so PYTHONUNBUFFERED is ignored too);
    // -B: no bytecode files; -u: keeps the log lines coming without delay.
    [python.as_str(), "-I", "-B", "-u", "-m", "fallingfast.cli"]
        .map(str::to_owned)
        .to_vec()
}

/// In-memory only; the hasher is seeded per process, so it is never stored.
fn fingerprint(command: &[String], serve: &[String], env: &[(String, String)]) -> u64 {
    let mut env = env.to_vec();
    env.sort();
    let mut h = DefaultHasher::new();
    (command, serve, env).hash(&mut h);
    h.finish()
}

/// One plain sentence from the tail of the brain's output.
fn explain(tail: &str, port: u16) -> String {
    let has = |s: &str| tail.contains(s);
    if has("No module named") || has("ModuleNotFoundError") {
        "Falling Fast's built-in brain is damaged or incomplete. Reinstall Falling Fast.".into()
    } else if has("already in use") || has("Address already in use") || has("Errno 98") || has("10048") {
        format!("Port {port} is taken by another program. Quit it and try again.")
    } else if has("requires a different Python") || has("SyntaxError") {
        "The brain needs a newer Python. Reinstall Falling Fast.".into()
    } else if let Some(last) = tail.lines().map(str::trim).rfind(|l| !l.is_empty()) {
        format!("The brain stopped: {}", last.chars().take(160).collect::<String>())
    } else {
        "The brain did not start.".into()
    }
}

/// Scrub key values and common token shapes from text that is logged or shown.
/// Values shorter than 8 characters are not scrubbed (they would mangle ordinary
/// words); real provider keys are far longer.
pub fn redact_text(text: &str, secrets: &[String]) -> String {
    let mut t = text.to_owned();
    for s in secrets.iter().filter(|s| s.len() >= 8) {
        t = t.replace(s.as_str(), "[redacted]");
    }
    let mut after_scheme = false;
    t.split(' ')
        .map(|word| {
            let bare = word.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_');
            let token = after_scheme && bare.len() >= 6
                || (bare.starts_with("sk-") && bare.len() >= 11)
                || (bare.starts_with("AIza") && bare.len() >= 34);
            after_scheme = matches!(bare, "Bearer" | "Basic");
            if token {
                word.replace(bare, "[redacted]")
            } else {
                word.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restarts_back_off_and_start_over_after_a_minute_of_running() {
        let mut backoff = Backoff::default();
        let waits: Vec<u64> = (0..7).map(|_| backoff.after(Duration::ZERO).as_secs()).collect();
        assert_eq!(waits, [1, 2, 5, 15, 30, 60, 60]);
        assert_eq!(backoff.after(STEADY), Duration::from_secs(1));
        assert_eq!(backoff.after(Duration::from_secs(59)), Duration::from_secs(2));
    }

    #[test]
    fn only_the_newest_settings_are_applied() {
        let (tx, rx) = channel();
        let with = |model: &str| Settings {
            model: model.into(),
            ..Settings::default()
        };
        tx.send(with("b")).unwrap();
        tx.send(with("c")).unwrap();
        assert_eq!(newest(with("a"), &rx).model, "c");
        assert_eq!(newest(with("d"), &rx).model, "d");
    }

    #[test]
    fn python_is_found_in_the_msi_layout() {
        // <install>\app\fallingfast-tray.exe and <install>\brain\python\python.exe (build-msi.ps1).
        let install = Path::new("Program Files").join("FallingFast");
        assert_eq!(
            python_for(&install.join("app").join("fallingfast-tray.exe")),
            install.join("brain").join("python").join("python.exe")
        );
    }

    #[test]
    fn redact_scrubs_values_and_token_shapes() {
        let key = "abcdef123456".to_owned();
        assert_eq!(redact_text("key=abcdef123456 ok", &[key]), "key=[redacted] ok");
        assert_eq!(
            redact_text("Authorization: Bearer abc.def-123", &[]),
            "Authorization: Bearer [redacted]"
        );
        assert_eq!(redact_text("using sk-or-v1-0123456789", &[]), "using [redacted]");
        assert_eq!(redact_text("nothing to hide here", &[]), "nothing to hide here");
    }

    #[test]
    fn the_shells_managed_variables_are_removed_unless_the_app_sets_them() {
        let env = vec![("FALLINGFAST_POINTER".to_owned(), "dexter".to_owned())];
        let cmd = launch_command("x", &[], &[], env);
        let set: std::collections::HashMap<_, _> = cmd.get_envs().collect();
        let value = |n: &str| set.get(std::ffi::OsStr::new(n)).copied();
        assert_eq!(value("FALLINGFAST_POINTER"), Some(Some(std::ffi::OsStr::new("dexter"))));
        for gone in [
            "FALLINGFAST_DEXTER_URL",
            "FALLINGFAST_OLLAMA_BASE_URL",
            "FALLINGFAST_ALLOW_CLEARTEXT_BASE_URL",
            "FALLINGFAST_OWNER_TOKEN",
            "FALLINGFAST_OWNER_BRAIN",
        ] {
            assert_eq!(value(gone), Some(None), "{gone} must be removed from the child");
        }
    }

    #[test]
    fn explain_names_the_usual_causes() {
        assert!(explain("ModuleNotFoundError: x", 1).contains("damaged"));
        assert!(explain("OSError: [Errno 98] Address already in use", 8765).contains("8765"));
        assert_eq!(explain("a\nboom\n", 1), "The brain stopped: boom");
    }
}
