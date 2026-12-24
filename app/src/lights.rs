//! The lights of the ROCCAT Vulcan II Mini (USB 1e7d:2f09), as VulcanGlow drives them. The protocol and the places of
//! the keys come from OpenRGB's RoccatVulcanKeyboardController by Mola19 and contributors (GPL-2.0-or-later).
//! Korogame has the lights only while they are of use, then puts back what was there before, if the keyboard tells it.
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::{fd::AsRawFd, unix::fs::OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

pub const LEDS: usize = 69;
pub type Rgb = [u8; 3];
type Frame = [Rgb; LEDS];
const NA: usize = 255;
/// Number of the light at each row and column.
pub const GRID: [[usize; 15]; 5] = [
    [0, 6, 12, 13, 17, 22, 28, 29, 34, 39, 43, 49, 55, 60, 64],
    [1, 7, 14, 18, 19, 23, 30, 36, 35, 40, 44, 50, 56, 61, 65],
    [2, 8, 15, 20, 24, 25, 31, 37, 41, 45, 46, 51, 57, NA, 66],
    [3, 5, 9, 16, 21, 26, 27, 32, 38, 42, 47, 52, 58, 62, 67],
    [4, 10, 11, NA, NA, 33, NA, NA, NA, 48, 53, 54, 59, 63, 68],
];
/// Where each light is in the keyboard's own memory.
const SLOT: [usize; LEDS] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 18, 19, 20, 21, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38,
    39, 40, 42, 43, 45, 46, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 64, 65, 66, 68, 70, 71, 72, 73, 74, 75, 76,
];
/// The key at each light, named by its place as in web pages, not by what is printed on it. Fn sends nothing.
pub const CODES: [&str; LEDS] = [
    "Escape", "Tab", "CapsLock", "ShiftLeft", "ControlLeft", "IntlBackslash", "Digit1", "KeyQ", "KeyA", "KeyZ", "SuperLeft", "AltLeft",
    "Digit2", "Digit3", "KeyW", "KeyS", "KeyX", "Digit4", "KeyE", "KeyR", "KeyD", "KeyC", "Digit5", "KeyT", "KeyF", "KeyG", "KeyV", "KeyB",
    "Digit6", "Digit7", "KeyY", "KeyH", "KeyN", "Space", "Digit8", "KeyI", "KeyU", "KeyJ", "KeyM", "Digit9", "KeyO", "KeyK", "Comma", "Digit0",
    "KeyP", "KeyL", "Semicolon", "Period", "AltRight", "Minus", "BracketLeft", "Quote", "Slash", "", "ControlRight", "Equal", "BracketRight",
    "Backslash", "ShiftRight", "ArrowLeft", "Backspace", "Enter", "ArrowUp", "ArrowDown", "Delete", "Home", "PageUp", "PageDown", "ArrowRight",
];
pub fn led(code: &str) -> Option<usize> {
    CODES.iter().position(|c| *c == code && !c.is_empty())
}
fn place(led: usize) -> (f32, f32) {
    let at = GRID.iter().enumerate().find_map(|(r, row)| Some((row.iter().position(|l| *l == led)?, r)));
    at.map_or((7.0, 2.0), |(c, r)| (c as f32, r as f32))
}

// ---- what the lights show
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Key { pub led: usize, pub color: Rgb, pub breathes: bool }
#[derive(Clone, PartialEq, Debug)]
pub struct Scene {
    /// "colors", "tide" or "spark".
    pub preset: String,
    pub keys: Vec<Key>,
}
fn scale(c: Rgb, k: f32) -> Rgb {
    c.map(|v| (v as f32 * k.clamp(0.0, 1.0)) as u8)
}
/// The picture at `t` seconds. `ages`: seconds since each key was pressed.
fn frame(s: &Scene, t: f32, ages: &[Option<f32>; LEDS]) -> Frame {
    let mut f = [[0u8; 3]; LEDS];
    let breath = |seconds: f32, shift: f32| 0.5 - 0.5 * ((t / seconds + shift) * std::f32::consts::TAU).cos();
    for k in &s.keys {
        let flash = ages[k.led].map_or(0.0, |a| (1.0 - a / 0.45).max(0.0));
        let light = match s.preset.as_str() {
            "tide" => 0.1 + 0.9 * breath(3.6, -place(k.led).0 / 15.0).powi(2),
            "spark" => if k.breathes { 0.12 + 0.2 * breath(3.2, 0.0) } else { 0.16 },
            _ => if k.breathes { 0.15 + 0.85 * breath(3.2, 0.0) } else { 1.0 },
        };
        let c = scale(k.color, light.max(flash));
        // A pressed key turns towards white, so that it also shows on a key that is fully lit.
        f[k.led] = c.map(|v| v + ((255 - v) as f32 * flash * 0.55) as u8);
    }
    if s.preset == "spark" {
        // From each pressed key a ring runs over the whole keyboard.
        for k in &s.keys {
            let Some(age) = ages[k.led].filter(|a| *a < 0.9) else { continue };
            let (x, y) = place(k.led);
            for (l, c) in f.iter_mut().enumerate() {
                let (a, b) = place(l);
                let near = (1.0 - ((a - x).hypot((b - y) * 1.4) - age * 14.0).abs() / 1.3).max(0.0) * (1.0 - age / 0.9);
                let ring = scale(k.color, near * 0.8);
                *c = std::array::from_fn(|i| c[i].max(ring[i]));
            }
        }
    }
    f
}

// ---- the keyboard itself
const MODE: usize = 332;
const DIRECT: u8 = 0x0b;
struct Vulcan { control: File, lights: File, before: Option<Vec<u8>>, _turn: Option<File> }

/// The two parts of the keyboard that have to do with light; the parts for typing are never opened.
fn find(sys: &Path) -> Option<(PathBuf, PathBuf)> {
    let part = |n: &str| {
        fs::read_dir(sys).ok()?.flatten().find(|d| {
            let device = d.path().join("device");
            fs::read_to_string(device.join("uevent")).is_ok_and(|u| u.contains("00001E7D:00002F09"))
                && fs::canonicalize(&device).ok().and_then(|p| fs::read_to_string(p.parent()?.join("bInterfaceNumber")).ok()).is_some_and(|i| i.trim() == n)
        }).map(|d| Path::new("/dev").join(d.file_name()))
    };
    Some((part("01")?, part("03")?))
}
fn sum(b: &[u8]) -> [u8; 2] {
    b[..MODE - 2].iter().fold(0u16, |s, x| s.wrapping_add(*x as u16)).to_le_bytes()
}
fn mode(m: u8) -> Vec<u8> {
    let mut b = vec![0u8; MODE];
    b[..8].copy_from_slice(&[0x11, 0x4c, 0x01, 0x02, m, 0x06, 0x45, 0xfb]);
    let s = sum(&b);
    b[MODE - 2..].copy_from_slice(&s);
    b
}
/// One picture is six packets: 0, 0xA1, its number, in the first the length, then 60 bytes of colours.
fn packets(f: &Frame) -> [[u8; 65]; 6] {
    let mut p = [[0u8; 65]; 6];
    for (i, b) in p.iter_mut().enumerate() {
        (b[1], b[2]) = (0xa1, i as u8 + 1);
    }
    p[0][3..5].copy_from_slice(&345u16.to_le_bytes());
    for (led, c) in f.iter().enumerate() {
        for (i, v) in c.iter().enumerate() {
            let at = SLOT[led] * 3 + i;
            p[at / 60][at % 60 + 5] = *v;
        }
    }
    p
}
impl Vulcan {
    fn open() -> Result<Vulcan, &'static str> {
        let (control, lights) = find(Path::new("/sys/class/hidraw")).ok_or("")?;
        // VulcanGlow lets only one program have the lights, and so does Korogame.
        let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")));
        let turn = config.and_then(|c| File::options().write(true).open(c.join("vulcanglow/lock")).ok());
        if turn.as_ref().is_some_and(|t| t.try_lock().is_err()) {
            return Err("VulcanGlow has the lights of the keyboard. Close it, and Korogame takes them");
        }
        let open = |p: &Path| File::options().read(true).write(true).custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC).open(p)
            .map_err(|_| "Korogame may not use the lights of the keyboard yet: install its package, then plug the keyboard in again");
        let mut v = Vulcan { control: open(&control)?, lights: open(&lights)?, before: None, _turn: turn };
        v.take().map_err(|e| {
            eprintln!("keyboard lights: {e}");
            "The keyboard does not answer"
        })?;
        Ok(v)
    }
    /// A setting of the keyboard: `write` sends it, otherwise it is read into `b`, whose first byte is its number.
    fn feature(&self, b: &mut [u8], write: bool) -> io::Result<()> {
        let request = 3u64 << 30 | (b.len() as u64) << 16 | (b'H' as u64) << 8 | if write { 6 } else { 7 };
        // SAFETY: HIDIOCSFEATURE and HIDIOCGFEATURE carry the size of the buffer.
        if unsafe { libc::ioctl(self.control.as_raw_fd(), request as _, b.as_mut_ptr()) } < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }
    fn set(&self, b: &mut [u8]) -> io::Result<()> {
        self.feature(b, true)?;
        for _ in 0..40 {
            let mut ready = [4u8, 0, 0, 0];
            if self.feature(&mut ready, false).is_ok() && ready[1] == 1 {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        Ok(())
    }
    fn take(&mut self) -> io::Result<()> {
        let mut b = vec![0u8; MODE];
        b[0] = 0x11;
        // Only a whole answer, and not what another program left there.
        let good = self.feature(&mut b, false).is_ok() && b[0] == 0x11 && b[MODE - 2..] == sum(&b) && b[4] != DIRECT;
        self.before = good.then_some(b);
        self.set(&mut mode(DIRECT))?;
        self.set(&mut [0x0e, 0x05, 1, 0, 0])
    }
    fn show(&mut self, f: &Frame) -> io::Result<()> {
        for p in packets(f) {
            self.lights.write_all(&p)?;
        }
        // It answers each picture; read that away, or its queue fills up.
        while matches!(self.lights.read(&mut [0u8; 65]), Ok(n) if n > 0) {}
        Ok(())
    }
    fn give_back(&mut self) -> io::Result<()> {
        self.set(&mut [0x0e, 0x05, 0, 0, 0])?;
        // What it had, or its built-in light if it did not tell. Nothing is stored in the keyboard.
        let mut before = self.before.take().unwrap_or_else(|| mode(2));
        self.set(&mut before)
    }
}

// ---- one thread has it
#[derive(Default)]
struct Wish { scene: Option<Scene>, pressed: Vec<(usize, Instant)>, note: &'static str, has: bool, end: bool }
#[derive(Clone, Default)]
pub struct Glow(Arc<(Mutex<Wish>, Condvar)>);
impl Glow {
    pub fn start() -> Glow {
        let g = Glow::default();
        let me = g.clone();
        std::thread::spawn(move || me.run());
        g
    }
    /// None gives the lights back.
    pub fn show(&self, scene: Option<Scene>) {
        let mut w = self.0.0.lock().unwrap();
        if w.scene != scene {
            w.scene = scene;
            self.0.1.notify_all();
        }
    }
    pub fn pressed(&self, led: usize) {
        let mut w = self.0.0.lock().unwrap();
        w.pressed.retain(|p| p.0 != led);
        w.pressed.push((led, Instant::now()));
    }
    /// Whether the lights are Korogame's now, and why not.
    pub fn state(&self) -> (bool, &'static str) {
        let w = self.0.0.lock().unwrap();
        (w.has, w.note)
    }
    /// Before Korogame ends. Returns when the keyboard has its own lights again, but never waits long.
    pub fn end(&self) {
        let mut w = self.0.0.lock().unwrap();
        (w.end, w.scene) = (true, None);
        self.0.1.notify_all();
        let _ = self.0.1.wait_timeout_while(w, Duration::from_secs(3), |w| w.has);
    }
    fn run(&self) {
        let (lock, changed) = &*self.0;
        loop {
            drop(changed.wait_while(lock.lock().unwrap(), |w| w.scene.is_none() && !w.end).unwrap());
            if lock.lock().unwrap().end {
                return;
            }
            let found = Vulcan::open();
            let mut w = lock.lock().unwrap();
            w.note = found.as_ref().err().copied().unwrap_or("");
            let Ok(mut v) = found else {
                drop(changed.wait_timeout_while(w, Duration::from_secs(2), |w| !w.end).unwrap());
                continue;
            };
            w.has = true;
            drop(w);
            let (begin, mut last, mut sent) = (Instant::now(), None, Instant::now());
            loop {
                let now = Instant::now();
                let picture = {
                    let mut w = lock.lock().unwrap();
                    w.pressed.retain(|p| p.1.elapsed() < Duration::from_secs(1));
                    let mut ages = [None; LEDS];
                    w.pressed.iter().for_each(|p| ages[p.0] = Some(p.1.elapsed().as_secs_f32()));
                    w.scene.as_ref().map(|s| frame(s, begin.elapsed().as_secs_f32(), &ages))
                };
                let Some(f) = picture else {
                    let _ = v.give_back().inspect_err(|e| eprintln!("keyboard lights: {e}"));
                    break;
                };
                // A picture that stands still is only repeated now and then.
                if last != Some(f) || sent.elapsed() > Duration::from_secs(2) {
                    if let Err(e) = v.show(&f) {
                        eprintln!("keyboard lights: {e}"); // unplugged
                        break;
                    }
                    (last, sent) = (Some(f), now);
                }
                std::thread::sleep(Duration::from_millis(33).saturating_sub(now.elapsed()));
            }
            drop(v);
            lock.lock().unwrap().has = false;
            changed.notify_all();
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn packets_as_in_vulcanglow() {
        let mut f = [[0u8; 3]; LEDS];
        (f[0], f[17], f[21], f[68]) = ([1, 2, 3], [4, 5, 6], [7, 8, 9], [10, 11, 12]);
        let p = packets(&f);
        assert_eq!(p[0][..8], [0, 0xa1, 1, 0x59, 0x01, 1, 2, 3]);
        assert_eq!(p[0][59..62], [4, 5, 6]);
        assert_eq!(p[1][..5], [0, 0xa1, 2, 0, 0]);
        assert_eq!(p[1][14..17], [7, 8, 9]);
        assert_eq!(p[3][53..56], [10, 11, 12]);
        let m = mode(DIRECT);
        assert_eq!(m[..9], [0x11, 0x4c, 1, 2, 0x0b, 6, 0x45, 0xfb, 0]);
        assert_eq!(m[MODE - 2..], sum(&m));
    }
    #[test]
    fn every_key_once() {
        let mut seen = [0; LEDS];
        GRID.iter().flatten().filter(|l| **l != NA).for_each(|l| seen[*l] += 1);
        assert!(seen.iter().all(|n| *n == 1));
        assert!(SLOT.windows(2).all(|w| w[0] < w[1]));
        for (code, n) in [("KeyX", 16), ("KeyB", 27), ("KeyO", 40), ("Space", 33), ("ArrowRight", 68), ("Backspace", 60)] {
            assert_eq!(led(code), Some(n));
        }
        assert_eq!(led(""), None);
    }
    #[test]
    fn presets() {
        let keys = vec![Key { led: 0, color: [200, 0, 0], breathes: false }, Key { led: 14, color: [0, 200, 0], breathes: true }];
        let s = |p: &str| Scene { preset: p.into(), keys: keys.clone() };
        let (calm, mut hit) = ([None; LEDS], [None; LEDS]);
        hit[0] = Some(0.2);
        let colors: Vec<Frame> = (0..32).map(|i| frame(&s("colors"), i as f32 / 10.0, &calm)).collect();
        assert!(colors.iter().all(|f| f[0] == [200, 0, 0] && f[1] == [0; 3])); // steady, and the rest is dark
        assert!(colors.iter().any(|f| f[14][1] > 190) && colors.iter().any(|f| f[14][1] < 40)); // breathing
        assert!((0..36).map(|i| frame(&s("tide"), i as f32 / 10.0, &calm)[0][0]).any(|v| v < 40));
        assert_eq!(frame(&s("spark"), 0.0, &calm)[1], [0; 3]);
        assert!(frame(&s("spark"), 0.0, &hit).iter().filter(|c| c[0] > 20).count() > 3); // the ring
    }
    /// On the real keyboard: takes the lights for three seconds and checks that the old ones come back.
    #[test]
    #[ignore]
    fn real_keyboard() {
        let read = || {
            let (c, _) = find(Path::new("/sys/class/hidraw")).expect("a Vulcan II Mini");
            let v = File::options().read(true).write(true).open(c).unwrap();
            let v = std::mem::ManuallyDrop::new(Vulcan { lights: v.try_clone().unwrap(), control: v, before: None, _turn: None });
            let mut b = vec![0u8; MODE];
            b[0] = 0x11;
            v.feature(&mut b, false).ok().map(|()| b) // some keyboards do not tell, until a program has set it
        };
        let before = read();
        let g = Glow::start();
        g.show(Some(Scene { preset: "spark".into(), keys: vec![Key { led: 33, color: [0, 80, 255], breathes: true }] }));
        std::thread::sleep(Duration::from_millis(1500));
        g.pressed(33);
        let during = read();
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!(g.state(), (true, ""));
        g.end();
        let after = read();
        let kind = |b: &Option<Vec<u8>>| b.as_ref().map(|b| b[4]);
        eprintln!("mode before {:?} during {:?} after {:?}", kind(&before), kind(&during), kind(&after));
        assert!(!g.state().0);
        assert!(during.is_none() || kind(&during) == Some(DIRECT));
        assert!(after.is_none() || kind(&after) != Some(DIRECT));
        if before.is_some() && kind(&before) != Some(DIRECT) {
            assert_eq!(before, after);
        }
    }
}
