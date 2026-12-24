//! One running console game: its emulator and the connection to Korogame.
use crate::Event;
use crate::display::{Formats, Server};
use korogame_core::{Game, Platform, console, pads, store::Store};
use std::io::{self, BufRead, BufReader, Write};
use std::os::fd::AsRawFd;
use std::os::unix::{net::UnixStream, process::CommandExt};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use winit::event_loop::EventLoopProxy;
use winit::keyboard::KeyCode;

pub struct Session {
    pub server: Server,
    /// Tells its events from those of other games.
    pub number: u64,
    pub id: String,
    pub title: String,
    pub platform: Platform,
    pub engine: &'static str,
    pub pid: u32,
    child: Arc<Mutex<Child>>,
    input: ChildStdin,
    /// It was told to end: what it complains about from then on is nobody's concern.
    ending: Arc<AtomicBool>,
}

impl Session {
    pub fn start(store: &Store, game: &Game, spot: bool, size: (u32, u32), formats: Formats, proxy: EventLoopProxy<Event>) -> io::Result<Session> {
        console::ready(store, game.platform)?;
        let console = console::of(game.platform).ok_or_else(|| io::Error::other("not a console game"))?;
        let (ours, theirs) = UnixStream::pair()?;
        static COUNT: AtomicU64 = AtomicU64::new(1);
        let number = COUNT.fetch_add(1, Ordering::Relaxed);
        let server = Server::start(ours, formats, proxy.clone(), number)?;
        let fd = theirs.as_raw_fd();
        let log = std::fs::File::create(store.data.join("logs").join(format!("{}.log", console.part)))?;
        let mut c: Command = console.command(store);
        c.arg("--size").arg(format!("{}x{}", size.0, size.1))
            .env("WAYLAND_SOCKET", fd.to_string())
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(log);
        pads::only_ours(&mut c);
        if let Some(spot) = console::spot(store, game).filter(|s| spot && s.is_file()) {
            c.arg("--state").arg(spot);
        }
        c.arg(&game.path);
        // SAFETY: fcntl is allowed between fork and exec. The connection has to survive exec.
        unsafe {
            c.pre_exec(move || if libc::fcntl(fd, libc::F_SETFD, 0) == -1 { Err(io::Error::last_os_error()) } else { Ok(()) });
        }
        let mut child = c.spawn()?;
        drop(theirs);
        let (input, output) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        let engine = console.engine;
        let ending = Arc::new(AtomicBool::new(false));
        let ending_ = ending.clone();
        std::thread::spawn(move || {
            let mut said = false;
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) {
                    said |= v["event"] == "exit" || v["event"] == "error";
                    if v["event"] == "error" && ending_.load(Ordering::Relaxed) {
                        eprintln!("{engine}, while it ended: {v}");
                        continue;
                    }
                    let _ = proxy.send_event(Event::Emulator(number, v));
                }
            }
            if !said && !ending_.load(Ordering::Relaxed) {
                let _ = proxy.send_event(Event::Emulator(number, serde_json::json!({ "event": "error", "text": format!("{engine} stopped unexpectedly. Its last messages are in Korogame's folder logs") })));
            }
            let _ = proxy.send_event(Event::Ended(number));
        });
        Ok(Session { server, number, id: game.id.clone(), title: game.title.clone(), platform: game.platform, engine: console.engine, pid: child.id(), child: Arc::new(Mutex::new(child)), input, ending })
    }

    /// A command for the emulator, see emulators/common/korogame.h.
    pub fn send(&mut self, command: &str) {
        let _ = writeln!(self.input, "{command}");
    }
    /// "stop" or "park", which keeps the exact spot. An emulator that is not done in time is ended by force, so the
    /// end always comes.
    pub fn end(&mut self, command: &str) {
        self.send(command);
        if self.ending.swap(true, Ordering::Relaxed) {
            return;
        }
        let (child, engine) = (self.child.clone(), self.engine);
        let patience = Duration::from_secs(if command == "park" { 25 } else { 12 });
        std::thread::spawn(move || ended(&child, patience, engine));
    }
    pub fn key(&mut self, key: KeyCode, down: bool) {
        if let Some(code) = scancode(key) {
            self.send(&format!("key {code} {}", down as u8));
        }
    }
    /// After `Event::Ended`.
    pub fn finish(self) {
        let (child, engine) = (self.child, self.engine);
        std::thread::spawn(move || ended(&child, Duration::from_secs(5), engine));
    }
}
/// Waits for the end of an emulator, but not for ever. Returns whether it had to be forced.
fn ended(child: &Mutex<Child>, patience: Duration, engine: &str) -> bool {
    let begin = std::time::Instant::now();
    while begin.elapsed() < patience {
        if !matches!(child.lock().unwrap().try_wait(), Ok(None)) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    eprintln!("{engine} did not end within {} s and was forced to", patience.as_secs());
    let mut child = child.lock().unwrap();
    let _ = child.kill();
    let _ = child.wait();
    true
}

/// SDL's numbers for the keys, which are the USB ones.
fn scancode(k: KeyCode) -> Option<u32> {
    use KeyCode::*;
    const ROWS: [(&[KeyCode], u32); 6] = [
        (&[KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM, KeyN, KeyO, KeyP, KeyQ, KeyR, KeyS, KeyT, KeyU, KeyV, KeyW, KeyX, KeyY, KeyZ], 4),
        (&[Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9, Digit0, Enter, Escape, Backspace, Tab, Space, Minus, Equal], 30),
        (&[Semicolon, Quote, Backquote, Comma, Period, Slash, CapsLock, F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12], 51),
        (&[Insert, Home, PageUp, Delete, End, PageDown, ArrowRight, ArrowLeft, ArrowDown, ArrowUp], 73),
        (&[NumpadEnter, Numpad1, Numpad2, Numpad3, Numpad4, Numpad5, Numpad6, Numpad7, Numpad8, Numpad9, Numpad0], 88),
        (&[ControlLeft, ShiftLeft, AltLeft, SuperLeft, ControlRight, ShiftRight, AltRight], 224),
    ];
    ROWS.iter().find_map(|(keys, first)| keys.iter().position(|x| *x == k).map(|i| first + i as u32))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_end_comes() {
        let run = |c: &str| Mutex::new(Command::new("sh").args(["-c", c]).spawn().unwrap());
        assert!(!ended(&run("true"), Duration::from_secs(5), "test"));
        let stuck = run("trap '' TERM; exec sleep 60");
        assert!(ended(&stuck, Duration::from_millis(300), "test"));
        assert!(stuck.lock().unwrap().try_wait().unwrap().is_some());
    }
    #[test]
    fn scancodes() {
        // From SDL_scancode.h
        for (k, n) in [(KeyCode::KeyA, 4), (KeyCode::KeyZ, 29), (KeyCode::Digit0, 39), (KeyCode::Enter, 40), (KeyCode::Space, 44), (KeyCode::F1, 58), (KeyCode::F12, 69), (KeyCode::Insert, 73), (KeyCode::ArrowUp, 82), (KeyCode::Numpad0, 98), (KeyCode::ShiftRight, 229)] {
            assert_eq!(scancode(k), Some(n), "{k:?}");
        }
    }
}
