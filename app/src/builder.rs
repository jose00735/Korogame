//! Runs korogame-build for a core and passes everything it prints to the interface.
use crate::Event;
use korogame_core::{Platform, console, store::Store};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{self, Read};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use winit::event_loop::EventLoopProxy;

/// The process group of the running build.
#[derive(Default, Clone)]
pub struct Builder(Arc<Mutex<Option<i32>>>);

fn command(store: &Store) -> Command {
    let script = korogame_core::builder();
    let mut c = Command::new(script);
    c.env("KOROGAME_FS", &store.fs).stdin(Stdio::null());
    c
}

/// Newest versions: {"pc": ..., "ps2": ...}
pub fn latest(store: &Store) -> io::Result<Value> {
    let out = command(store).arg("latest").output()?;
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(text.lines().filter_map(|l| l.split_once(' ')).filter(|(_, v)| !v.is_empty()).map(|(k, v)| (k.to_string(), json!(v))).collect())
}

impl Builder {
    pub fn start(&self, store: &Store, query: &HashMap<String, String>, proxy: EventLoopProxy<Event>) -> io::Result<()> {
        let part = match query.get("core").map(String::as_str) {
            Some("pc") => "proton",
            Some(k) => match Platform::from_key(k).and_then(console::of) {
                Some(c) => c.part,
                None => return Err(io::Error::other("unknown core")),
            },
            _ => return Err(io::Error::other("unknown core")),
        };
        let mut c = command(store);
        c.arg(part).env("KOROGAME_VERBOSE", "1");
        if let Some(v) = query.get("version") {
            let plain = v.chars().all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c)) && !v.starts_with('-') && !v.contains("..");
            if !plain || v.is_empty() {
                return Err(io::Error::other("not a version"));
            }
            c.arg(v);
        }
        if query.contains_key("clean") {
            c.arg("--clean");
        }
        let mut running = self.0.lock().unwrap();
        if running.is_some() {
            return Err(io::Error::other("a core is already being built"));
        }
        let (mut from, to) = io::pipe()?;
        // Its own process group, so that stopping reaches every compiler.
        let mut child = c.stdout(to.try_clone()?).stderr(to).process_group(0).spawn()?;
        drop(c); // holds copies of the pipe
        *running = Some(child.id() as i32);
        drop(running);

        let (send, lines) = channel::<(String, bool)>();
        std::thread::spawn(move || {
            let (mut buf, mut line, mut over) = ([0u8; 16384], vec![], false);
            while let Ok(n @ 1..) = from.read(&mut buf) {
                for &b in &buf[..n] {
                    // \r is progress: the next text replaces this one.
                    if b != b'\n' && b != b'\r' {
                        line.push(b);
                        continue;
                    }
                    if !line.is_empty() {
                        let _ = send.send((clean(&line), over || b == b'\r'));
                        line.clear();
                    }
                    over = b == b'\r';
                }
            }
            if !line.is_empty() {
                let _ = send.send((clean(&line), over));
            }
        });
        let slot = self.0.clone();
        std::thread::spawn(move || {
            let mut batch: Vec<Value> = vec![];
            let mut sent = Instant::now();
            let mut error = None;
            loop {
                let got = lines.recv_timeout(Duration::from_millis(100));
                let end = matches!(got, Err(RecvTimeoutError::Disconnected));
                if let Ok((text, over)) = got {
                    if let Some(e) = text.strip_prefix("error: ") {
                        error = Some(e.to_string());
                    }
                    batch.push(json!([text, over]));
                }
                // A few updates a second are enough, however fast the compiler talks.
                if !batch.is_empty() && (end || sent.elapsed() > Duration::from_millis(100)) {
                    let _ = proxy.send_event(Event::Build(json!({ "lines": std::mem::take(&mut batch) })));
                    sent = Instant::now();
                }
                if end {
                    break;
                }
            }
            let status = child.wait();
            let stopped = slot.lock().unwrap().take().is_none();
            let error = match status {
                _ if stopped => Some("Stopped. Building again continues from here".to_string()),
                Ok(s) if s.success() => None,
                _ => Some(error.unwrap_or_else(|| "The build failed: see the output below".into())),
            };
            let _ = proxy.send_event(Event::Build(json!({ "done": true, "error": error })));
        });
        Ok(())
    }

    pub fn stop(&self) {
        if let Some(group) = self.0.lock().unwrap().take() {
            // SAFETY: signals only the group that `start` created and that was not waited for yet.
            unsafe { libc::kill(-group, libc::SIGTERM) };
        }
    }
}

/// Text without terminal colours.
fn clean(line: &[u8]) -> String {
    let text = String::from_utf8_lossy(line);
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            chars.by_ref().find(|c| c.is_ascii_alphabetic());
        } else if !c.is_control() || c == '\t' {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn removes_colours() {
        assert_eq!(super::clean(b"\x1b[1;32m==>\x1b[0m PCSX2"), "==> PCSX2");
    }
}
