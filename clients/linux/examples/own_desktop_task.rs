//! One task on a desktop of the assistant's own, for scripts/bench_desktop.py:
//!
//!     cargo run -p fallingfast-linux --example own_desktop_task -- BRAIN_URL SECONDS TEXT
//!
//! The real client and the real hidden desktop, without the tray. It prints
//! each line that ran. Nobody is there to answer, so what asks is not run,
//! unless OWN_DESKTOP_TASK_SAYS_YES is set; each question is printed either way.
//! With OWN_DESKTOP_TASK_MORE set, each line on standard input is another task
//! on the same desktop, until the input ends. SECONDS is the limit for each.

#[cfg(not(target_os = "linux"))]
fn main() {}

#[cfg(target_os = "linux")]
fn main() -> Result<(), String> {
    use fallingfast_client_core::backend::Backends;
    use fallingfast_client_core::protocol::{BrainEvent, Mode};
    use fallingfast_client_core::transport::WsTransport;
    use fallingfast_client_core::{Client, ClientConfig};
    use fallingfast_linux::desk::{Desk, DeskAx, DeskInput};
    use fallingfast_linux::proc::ProcProbe;
    use std::time::{Duration, Instant};

    let args: Vec<String> = std::env::args().skip(1).collect();
    let [url, seconds, text] = args.as_slice() else {
        return Err("own_desktop_task BRAIN_URL SECONDS TEXT".into());
    };
    let limit = Duration::from_secs(seconds.parse().map_err(|_| "SECONDS is a number")?);
    let desk = Desk::new();
    let mut cfg = ClientConfig::new("fallingfast-linux/bench");
    cfg.mode = Mode::Background;
    cfg.own_desktop = true;
    if std::env::var_os("OWN_DESKTOP_TASK_SAYS_YES").is_some() {
        cfg.confirm = fallingfast_client_core::safety::ConfirmPolicy::Approve;
    }
    let backends = Backends {
        capture: desk.capture()?,
        ax: Box::new(DeskAx::new(desk.clone())),
        input: Box::new(DeskInput::new(desk.clone())),
        probe: Box::new(ProcProbe),
    };
    let mut c = Client::new(cfg, WsTransport::connect(url, Duration::from_secs(5))?, backends);
    c.start(Duration::from_secs(5))?;
    c.capture_once()?;
    let (more, tasks) = std::sync::mpsc::channel();
    if std::env::var_os("OWN_DESKTOP_TASK_MORE").is_some() {
        std::thread::spawn(move || {
            for line in std::io::stdin().lines().map_while(Result::ok) {
                let _ = more.send(line);
            }
        });
    } else {
        drop(more);
    }
    let mut text = text.clone();
    loop {
        c.send_text(&text)?;
        let (begun, mut looked, mut end) = (Instant::now(), Instant::now(), "time is up");
        while begun.elapsed() < limit {
            match c.pump(Duration::from_millis(50))? {
                Some(BrainEvent::TaskUpdated(t)) if t.state == "done" => end = "done",
                Some(BrainEvent::TaskUpdated(t)) if t.state == "stopped" => end = "stopped",
                _ => {}
            }
            if end != "time is up" {
                break;
            }
            if looked.elapsed() >= Duration::from_millis(300) {
                c.capture_once()?;
                looked = Instant::now();
            }
        }
        for r in c.results.drain(..) {
            // How it was done: `ax-press` on the element itself, `hid-events` with the pointer or keys there.
            let via = r.observed.as_ref().and_then(|o| o["via"].as_str()).unwrap_or("-");
            println!(
                "{} ok={} via={via} {}",
                r.cmd_id,
                r.ok,
                r.error.as_deref().unwrap_or_default()
            );
        }
        for said in c.said.drain(..) {
            println!("say: {said}");
        }
        for line in c.log.drain(..) {
            println!("log: {line}");
        }
        println!("end: {end}");
        // Its desktop stays as it is until the next one.
        text = loop {
            match tasks.recv_timeout(Duration::ZERO) {
                Ok(next) => break next,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            }
            c.pump(Duration::from_millis(50))?;
            if looked.elapsed() >= Duration::from_secs(1) {
                c.capture_once()?;
                looked = Instant::now();
            }
        };
    }
}
