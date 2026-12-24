//! Controllers. Korogame takes every real one for itself and gives programs a virtual one per player,
//! without the Xbox button: only Korogame ever sees that. A player keeps their virtual controller when
//! the real one sleeps or is changed for another, so games never lose it.
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PLAYERS: usize = 8;
/// In the virtual controllers' address, to know them again.
const OURS: &str = "korogame/player";

// ---- Linux' own numbers, from input.h, input-event-codes.h and uinput.h
const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;
const EV_FF: u16 = 0x15;
const EV_UINPUT: u16 = 0x101;
const SYN_DROPPED: u16 = 3;
const FF_RUMBLE: u16 = 0x50;
const HAT_X: u16 = 16;
const GUIDE: u16 = 0x13c;
const EFFECT: usize = 48; // struct ff_effect
const fn ioc(dir: u64, kind: u8, nr: u64, size: usize) -> u64 {
    dir << 30 | (size as u64) << 16 | (kind as u64) << 8 | nr
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Raw { time: [i64; 2], kind: u16, code: u16, value: i32 }
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct Range { value: i32, min: i32, max: i32, fuzz: i32, flat: i32, resolution: i32 }

/// SAFETY: `arg` must be what the request `r` documents.
unsafe fn ioctl<T>(f: &File, r: u64, arg: *mut T) -> bool {
    unsafe { libc::ioctl(f.as_raw_fd(), r as _, arg) >= 0 }
}
/// Requests whose argument is a plain number.
fn number(f: &File, r: u64, n: usize) -> bool {
    // SAFETY: only used with requests that take an int by value.
    unsafe { libc::ioctl(f.as_raw_fd(), r as _, n) >= 0 }
}
fn text(f: &File, nr: u64) -> String {
    let mut b = [0u8; 128];
    // SAFETY: the request carries the size of the buffer.
    unsafe { ioctl(f, ioc(2, b'E', nr, b.len()), b.as_mut_ptr()) };
    String::from_utf8_lossy(b.split(|c| *c == 0).next().unwrap_or(&[])).trim().to_string()
}
fn bits(f: &File, kind: u16) -> [u8; 96] {
    let mut b = [0u8; 96];
    // SAFETY: the request carries the size of the buffer.
    unsafe { ioctl(f, ioc(2, b'E', 0x20 + kind as u64, b.len()), b.as_mut_ptr()) };
    b
}
fn has(b: &[u8; 96], n: u16) -> bool {
    b[n as usize / 8] >> (n % 8) & 1 == 1
}
fn read_events(f: &mut File) -> Result<Vec<Raw>, ()> {
    let mut b = [0u8; 24 * 64];
    match f.read(&mut b) {
        Ok(0) => Err(()),
        Ok(n) => Ok(b[..n].chunks_exact(24).map(|c| Raw { time: [0; 2], kind: u16::from_ne_bytes([c[16], c[17]]), code: u16::from_ne_bytes([c[18], c[19]]), value: i32::from_ne_bytes([c[20], c[21], c[22], c[23]]) }).collect()),
        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::Interrupted => Ok(vec![]),
        Err(_) => Err(()),
    }
}
fn write_event(f: &mut File, kind: u16, code: u16, value: i32) {
    let mut b = [0u8; 24];
    b[16..18].copy_from_slice(&kind.to_ne_bytes());
    b[18..20].copy_from_slice(&code.to_ne_bytes());
    b[20..].copy_from_slice(&value.to_ne_bytes());
    let _ = f.write_all(&b);
}

// ---- one layout for all: that of the Xbox 360 controller, which every game knows
const BUTTONS: [(u16, &str); 10] = [(0x130, "a"), (0x131, "b"), (0x133, "x"), (0x134, "y"), (0x136, "lb"), (0x137, "rb"), (0x13a, "back"), (0x13b, "start"), (0x13d, "ls"), (0x13e, "rs")];
/// Left stick, left trigger, right stick, right trigger, directions: the numbers of the axes.
const AXES: [u16; 8] = [0, 1, 2, 3, 4, 5, 16, 17];
#[derive(Clone, Copy, PartialEq, Debug)]
enum Out { Button(usize, bool), Axis(usize, i32), Guide(bool) }

#[derive(Clone, Copy, Default)]
struct Kind {
    /// Sony and Nintendo count the upper and left button the other way round.
    swapped: bool,
    /// Triggers on GAS and BRAKE, right stick on Z and RZ: Xbox controllers without their own driver.
    pedals: bool,
}
fn stick(v: i32, r: &Range) -> i32 {
    let (v, min, max) = (v as i64, r.min as i64, r.max as i64);
    if max <= min { 0 } else { ((v - min) * 65535 / (max - min) - 32768).clamp(-32768, 32767) as i32 }
}
fn trigger(v: i32, r: &Range) -> i32 {
    let (v, min, max) = (v as i64, r.min as i64, r.max as i64);
    if max <= min { 0 } else { ((v - min) * 255 / (max - min)).clamp(0, 255) as i32 }
}
fn translate(kind: Kind, e: &Raw, r: &Range) -> Option<Out> {
    let down = e.value != 0;
    Some(match (e.kind, e.code) {
        (EV_KEY, GUIDE | 172) => Out::Guide(down),
        (EV_KEY, 0x138) => Out::Axis(2, if down { 255 } else { 0 }),
        (EV_KEY, 0x139) => Out::Axis(5, if down { 255 } else { 0 }),
        (EV_KEY, c @ 0x220..=0x223) => Out::Axis(if c < 0x222 { 7 } else { 6 }, if !down { 0 } else if c % 2 == 0 { -1 } else { 1 }),
        (EV_KEY, c) => {
            let c = match c { 0x133 if kind.swapped => 0x134, 0x134 if kind.swapped => 0x133, c => c };
            Out::Button(BUTTONS.iter().position(|b| b.0 == c)?, down)
        }
        (EV_ABS, c @ (0 | 1)) => Out::Axis(c as usize, stick(e.value, r)),
        (EV_ABS, 2) if kind.pedals => Out::Axis(3, stick(e.value, r)),
        (EV_ABS, 5) if kind.pedals => Out::Axis(4, stick(e.value, r)),
        (EV_ABS, 10) => Out::Axis(2, trigger(e.value, r)),
        (EV_ABS, 9) => Out::Axis(5, trigger(e.value, r)),
        (EV_ABS, c @ (2 | 5)) => Out::Axis(c as usize, trigger(e.value, r)),
        (EV_ABS, c @ (3 | 4)) => Out::Axis(c as usize, stick(e.value, r)),
        (EV_ABS, c @ (16 | 17)) => Out::Axis((c - HAT_X) as usize + 6, e.value.signum()),
        _ => return None,
    })
}

struct Real {
    file: File,
    path: PathBuf,
    name: String,
    /// The same after a new connection: the Bluetooth address, or the socket it is plugged into.
    identity: String,
    ids: [u16; 4],
    kind: Kind,
    ranges: HashMap<u16, Range>,
    rumbles: bool,
    /// The player does not want it to.
    quiet: bool,
    buttons: [bool; BUTTONS.len()],
    axes: [i32; AXES.len()],
    guide: bool,
    /// Pressed for Korogame's menus: a game only sees these after they were let go.
    held: [bool; BUTTONS.len()],
    /// Effects of the virtual controller that were sent to this one: its number there and here.
    effects: HashMap<i16, i16>,
}
struct Virtual {
    file: File,
    effects: HashMap<i16, [u8; EFFECT]>,
    /// What programs last saw.
    buttons: [bool; BUTTONS.len()],
    axes: [i32; AXES.len()],
}
/// Buttons and axes, as on an Xbox controller.
type State = ([bool; BUTTONS.len()], [i32; AXES.len()]);
/// Where the keyboard can sit: with player 1's controller, alone as a player, or nowhere.
pub const KEYBOARD_PLAYERS: [(&str, &str); 6] = [("with", "Together with player 1"), ("1", "Player 1"), ("2", "Player 2"), ("3", "Player 3"), ("4", "Player 4"), ("off", "Off")];
#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Desk { #[default] With, Alone(usize), Off }
impl Desk {
    fn seat(self) -> Option<usize> {
        match self { Desk::With => Some(0), Desk::Alone(n) => Some(n), Desk::Off => None }
    }
}
/// What a name of `keyboard.rs` does: a button, or an axis and how far.
pub fn press(name: &str) -> Option<(Option<usize>, (usize, i32))> {
    if let Some(b) = BUTTONS.iter().position(|b| b.1 == name) {
        return Some((Some(b), (0, 0)));
    }
    let axis = match name {
        "lt" => (2, 255), "rt" => (5, 255), "left" => (6, -1), "right" => (6, 1), "up" => (7, -1), "down" => (7, 1),
        "lsl" => (0, -32767), "lsr" => (0, 32767), "lsu" => (1, -32767), "lsd" => (1, 32767),
        "rsl" => (3, -32767), "rsr" => (3, 32767), "rsu" => (4, -32767), "rsd" => (4, 32767),
        _ => return None,
    };
    Some((None, axis))
}
fn state(names: &BTreeSet<String>) -> State {
    let mut s = State::default();
    for (button, (axis, far)) in names.iter().filter_map(|n| press(n)) {
        match button { Some(b) => s.0[b] = true, None => s.1[axis] += far } // both directions at once: none
    }
    s
}
#[derive(Default)]
struct Player {
    real: Option<Real>,
    /// What the keyboard presses for this player.
    keys: State,
    /// Who sat here last.
    identity: String,
    virt: Option<Virtual>,
}
struct Inner {
    players: Mutex<[Player; PLAYERS]>,
    /// Whether programs get what is pressed: only while one of them is in front.
    pass: AtomicBool,
    note: Mutex<String>,
    /// Identities of controllers that shall not rumble.
    quiet: Mutex<Vec<String>>,
    desk: Mutex<Desk>,
    /// The player numbers of controllers that were here before.
    seats: Mutex<BTreeMap<String, u8>>,
    only: Option<String>,
}
#[derive(Clone)]
pub struct Pads(Arc<Inner>);

impl Real {
    fn open(path: &Path, only: Option<&str>) -> Option<Real> {
        let file = File::options().read(true).write(true).custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC).open(path).ok()?;
        let (keys, abs, ff) = (bits(&file, EV_KEY), bits(&file, EV_ABS), bits(&file, EV_FF));
        if !has(&keys, 0x130) || !has(&abs, 0) || !has(&abs, 1) {
            return None;
        }
        let mut ids = [0u16; 4]; // bus, maker, product, version
        // SAFETY: struct input_id is four u16.
        unsafe { ioctl(&file, ioc(2, b'E', 2, 8), ids.as_mut_ptr()) };
        let (name, phys, uniq) = (text(&file, 6), text(&file, 7), text(&file, 8));
        // Neither our own ones nor Steam's.
        if phys.starts_with(OURS) || ids[1] == 0x28de && ids[2] == 0x11ff || only.is_some_and(|o| !name.starts_with(o)) {
            return None;
        }
        let ranges = (0..18u16).filter(|a| has(&abs, *a)).map(|a| {
            let mut r = Range::default();
            // SAFETY: struct input_absinfo is six i32.
            unsafe { ioctl(&file, ioc(2, b'E', 0x40 + a as u64, 24), &mut r) };
            (a, r)
        }).collect();
        Some(Real {
            kind: Kind { swapped: matches!(ids[1], 0x054c | 0x057e), pedals: has(&abs, 9) && has(&abs, 10) && !has(&abs, 3) },
            identity: if uniq.is_empty() { format!("{phys} {:04x}:{:04x}", ids[1], ids[2]) } else { uniq },
            rumbles: has(&ff, FF_RUMBLE), quiet: false,
            path: path.into(), file, name, ids, ranges,
            buttons: Default::default(), axes: Default::default(), guide: false, held: Default::default(), effects: HashMap::new(),
        })
    }
    fn rumble(&mut self, id: i16, effect: &[u8; EFFECT], on: bool) {
        if !self.rumbles || on && self.quiet {
            return;
        }
        let mut e = *effect;
        let known = self.effects.get(&id).copied();
        if on {
            e[2..4].copy_from_slice(&known.unwrap_or(-1).to_ne_bytes());
            // SAFETY: `e` is a struct ff_effect; the kernel writes the number it gave back into it.
            if !unsafe { ioctl(&self.file, ioc(1, b'E', 0x80, EFFECT), e.as_mut_ptr()) } {
                return;
            }
            self.effects.insert(id, i16::from_ne_bytes([e[2], e[3]]));
        }
        if let Some(n) = self.effects.get(&id) {
            write_event(&mut self.file, EV_FF, *n as u16, on as i32);
        }
    }
}
/// strong and weak motor, for so many milliseconds.
fn effect(strong: u16, weak: u16, ms: u16) -> [u8; EFFECT] {
    let mut e = [0u8; EFFECT];
    for (at, v) in [(0, FF_RUMBLE), (10, ms), (16, strong), (18, weak)] {
        e[at..at + 2].copy_from_slice(&v.to_ne_bytes());
    }
    e
}

impl Virtual {
    fn new(player: usize) -> Option<Virtual> {
        let (maker, product) = korogame_core::pads::OURS;
        let v = Self::named(&format!("Korogame player {}", player + 1), &format!("{OURS}{}", player + 1), maker, product);
        korogame_core::pads::VIRTUAL.fetch_or(v.is_some(), Ordering::Relaxed);
        v
    }
    fn named(name: &str, address: &str, maker: u16, product: u16) -> Option<Virtual> {
        let file = File::options().read(true).write(true).custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC).open("/dev/uinput").ok()?;
        for k in [EV_KEY, EV_ABS, EV_FF] {
            number(&file, ioc(1, b'U', 100, 4), k as usize);
        }
        // The Xbox button is announced, because programs count the buttons, but nothing ever sends it.
        BUTTONS.iter().map(|b| b.0).chain([GUIDE]).for_each(|b| _ = number(&file, ioc(1, b'U', 101, 4), b as usize));
        number(&file, ioc(1, b'U', 107, 4), FF_RUMBLE as usize);
        let phys = std::ffi::CString::new(address).ok()?;
        // SAFETY: a terminated text that outlives the call.
        unsafe { ioctl(&file, ioc(1, b'U', 108, 8), phys.as_ptr().cast_mut()) };
        for (i, a) in AXES.iter().enumerate() {
            let (min, max) = match i { 2 | 5 => (0, 255), 6 | 7 => (-1, 1), _ => (-32768, 32767) };
            number(&file, ioc(1, b'U', 103, 4), *a as usize);
            let mut setup = [0i32; 7]; // struct uinput_abs_setup: the axis, then its range
            (setup[0], setup[2], setup[3]) = (*a as i32, min, max);
            // SAFETY: 28 bytes, as that struct.
            unsafe { ioctl(&file, ioc(1, b'U', 4, 28), setup.as_mut_ptr()) };
        }
        let mut setup = [0u8; 92]; // struct uinput_setup: bus, maker, product, version, name, effects
        // SDL's lists of controllers have several layouts for 02a1. This version is the one whose directions are a hat.
        for (i, v) in [3u16, maker, product, 0x0107].iter().enumerate() {
            setup[i * 2..i * 2 + 2].copy_from_slice(&v.to_ne_bytes());
        }
        setup[8..8 + name.len()].copy_from_slice(name.as_bytes());
        setup[88..].copy_from_slice(&16u32.to_ne_bytes());
        // SAFETY: 92 bytes, as that struct.
        let good = unsafe { ioctl(&file, ioc(1, b'U', 3, 92), setup.as_mut_ptr()) } && number(&file, ioc(0, b'U', 1, 0), 0);
        good.then(|| Virtual { file, effects: HashMap::new(), buttons: Default::default(), axes: Default::default() })
    }
    /// Shows programs this state; only what changed is sent.
    fn show(&mut self, buttons: &[bool; BUTTONS.len()], axes: &[i32; AXES.len()]) {
        let mut any = false;
        for i in 0..BUTTONS.len() {
            if self.buttons[i] != buttons[i] {
                write_event(&mut self.file, EV_KEY, BUTTONS[i].0, buttons[i] as i32);
                any = true;
            }
        }
        for i in 0..AXES.len() {
            if self.axes[i] != axes[i] {
                write_event(&mut self.file, EV_ABS, AXES[i], axes[i]);
                any = true;
            }
        }
        if any {
            write_event(&mut self.file, EV_SYN, 0, 0);
        }
        (self.buttons, self.axes) = (*buttons, *axes);
    }
    /// Rumble that programs ask for.
    fn requests(&mut self, mut real: Option<&mut Real>) {
        for e in read_events(&mut self.file).unwrap_or_default() {
            match (e.kind, e.code) {
                (EV_UINPUT, 1) => {
                    let mut up = [0u64; 13]; // struct uinput_ff_upload: number, answer, the effect, the old effect
                    up[0] = e.value as u32 as u64;
                    // SAFETY: 104 bytes, aligned like that struct.
                    unsafe {
                        if ioctl(&self.file, ioc(3, b'U', 200, 104), up.as_mut_ptr()) {
                            let effect: [u8; EFFECT] = std::ptr::read(up.as_ptr().add(1).cast());
                            self.effects.insert(i16::from_ne_bytes([effect[2], effect[3]]), effect);
                            up[0] &= 0xffff_ffff; // the answer: good
                            ioctl(&self.file, ioc(1, b'U', 201, 104), up.as_mut_ptr());
                        }
                    }
                }
                (EV_UINPUT, 2) => {
                    let mut gone = [e.value as u32, 0, 0]; // struct uinput_ff_erase: number, answer, effect
                    // SAFETY: 12 bytes, as that struct.
                    unsafe {
                        if ioctl(&self.file, ioc(3, b'U', 202, 12), gone.as_mut_ptr()) {
                            self.effects.remove(&(gone[2] as i16));
                            gone[1] = 0;
                            ioctl(&self.file, ioc(1, b'U', 203, 12), gone.as_mut_ptr());
                        }
                    }
                }
                (EV_FF, id) => {
                    if let (Some(r), Some(effect)) = (real.as_deref_mut(), self.effects.get(&(id as i16))) {
                        r.rumble(id as i16, effect, e.value > 0);
                    }
                }
                _ => {}
            }
        }
    }
}

impl Player {
    fn show(&mut self, pass: bool) {
        if let Some(v) = &mut self.virt {
            let (mut buttons, mut axes) = if pass { self.keys } else { State::default() };
            if let (true, Some(r)) = (pass, &mut self.real) {
                for i in 0..BUTTONS.len() {
                    r.held[i] &= r.buttons[i];
                    buttons[i] |= r.buttons[i] && !r.held[i];
                }
                for i in 0..AXES.len() {
                    if axes[i] == 0 {
                        axes[i] = r.axes[i]; // a pressed key counts more than a stick that never rests at exactly 0
                    }
                }
            }
            v.show(&buttons, &axes);
        }
    }
}

/// Programs number controllers as they appeared: so player 2's never comes before player 1's.
fn up_to(players: &mut [Player; PLAYERS], last: usize) {
    for (i, p) in players.iter_mut().enumerate().take(last + 1).filter(|(_, p)| p.virt.is_none()) {
        p.virt = Virtual::new(i);
    }
}

/// Player numbers are only chosen with the mouse, so that nobody takes another's place by accident.
fn by_mouse(mut row: Value) -> Value {
    row["mouse"] = json!(true);
    row
}

/// Two players change their real controllers.
fn move_real(p: &mut [Player; PLAYERS], from: usize, to: usize, virtual_ones: bool) {
    let (left, right) = p.split_at_mut(from.max(to));
    let (a, b) = (&mut left[from.min(to)], &mut right[0]);
    std::mem::swap(&mut a.real, &mut b.real);
    std::mem::swap(&mut a.identity, &mut b.identity);
    if virtual_ones {
        up_to(p, from.max(to));
    }
}

/// Battery in percent, from the driver of a Bluetooth controller.
fn battery(r: &Real) -> Option<Value> {
    let device = fs::canonicalize(Path::new("/sys/class/input").join(r.path.file_name()?).join("device/device/power_supply")).ok()?;
    let d = fs::read_dir(device).ok()?.flatten().next()?.path();
    let get = |f: &str| fs::read_to_string(d.join(f)).ok().map(|t| t.trim().to_string());
    get("capacity").and_then(|c| c.parse::<u8>().ok()).map(|n| json!(n)).or(get("capacity_level").filter(|l| l != "Unknown").map(|l| json!(l)))
}

impl Pads {
    /// Nobody plays, nothing is opened.
    #[cfg(test)]
    pub fn silent() -> Pads {
        Pads(Arc::new(Inner { players: Default::default(), pass: AtomicBool::new(false), note: Default::default(), quiet: Default::default(), desk: Default::default(), seats: Default::default(), only: None }))
    }
    pub fn virtual_ones(&self) -> bool {
        self.0.players.lock().unwrap().iter().any(|p| p.virt.is_some())
    }
    /// Before a console game starts: some games ask for the controllers only then.
    pub fn ready(&self) {
        if let Some(n) = self.0.desk.lock().unwrap().seat() {
            up_to(&mut self.0.players.lock().unwrap(), n);
        }
    }
    /// These buttons are pressed on the keyboard now.
    pub fn keys(&self, names: &BTreeSet<String>) {
        let (seat, pass) = (self.0.desk.lock().unwrap().seat(), self.0.pass.load(Ordering::Relaxed));
        for (i, p) in self.0.players.lock().unwrap().iter_mut().enumerate() {
            let now = if Some(i) == seat { state(names) } else { State::default() };
            if p.keys != now {
                p.keys = now;
                p.show(pass);
            }
        }
    }
    pub fn keyboard_player(&self) -> String {
        match *self.0.desk.lock().unwrap() { Desk::With => "with".into(), Desk::Off => "off".into(), Desk::Alone(n) => (n + 1).to_string() }
    }
    /// One of `KEYBOARD_PLAYERS`. A controller that has this number takes the keyboard's old one, or the next free one.
    pub fn seat_keyboard(&self, value: &str) -> std::io::Result<()> {
        let new = match value {
            "with" => Desk::With,
            "off" => Desk::Off,
            n => Desk::Alone(n.parse::<usize>().ok().filter(|n| (1..=PLAYERS).contains(n)).ok_or_else(|| std::io::Error::other("unknown player"))? - 1),
        };
        let mut desk = self.0.desk.lock().unwrap();
        let mut p = self.0.players.lock().unwrap();
        if let Desk::Alone(n) = new && p[n].real.is_some() {
            let old = match *desk { Desk::Alone(o) if o != n => Some(o), _ => None };
            if let Some(to) = old.or_else(|| (0..PLAYERS).find(|i| *i != n && p[*i].real.is_none())) {
                move_real(&mut p, n, to, self.0.note.lock().unwrap().is_empty());
            }
        }
        *desk = new;
        p.iter_mut().for_each(|p| {
            p.keys = State::default();
            p.show(self.0.pass.load(Ordering::Relaxed));
        });
        Ok(())
    }
    pub fn remember(&self, seats: BTreeMap<String, u8>) {
        *self.0.seats.lock().unwrap() = seats;
    }
    /// The numbers of all controllers that were ever here.
    pub fn seats(&self) -> BTreeMap<String, u8> {
        let players = self.0.players.lock().unwrap();
        let mut s = self.0.seats.lock().unwrap();
        for (i, p) in players.iter().enumerate().filter(|p| p.1.real.is_some()) {
            s.insert(p.identity.clone(), i as u8 + 1);
        }
        s.clone()
    }
    /// Programs get the controllers' buttons only while one of them has the screen.
    pub fn pass(&self, on: bool) {
        if self.0.pass.swap(on, Ordering::Relaxed) != on {
            self.0.players.lock().unwrap().iter_mut().for_each(|p| {
                if let Some(r) = &mut p.real {
                    r.held = r.buttons;
                }
                p.show(on);
            });
        }
    }
    /// These controllers do not rumble from now on, all others do.
    pub fn quiet(&self, identities: Vec<String>) {
        for r in self.0.players.lock().unwrap().iter_mut().filter_map(|p| p.real.as_mut()) {
            r.quiet = identities.contains(&r.identity);
            if r.quiet {
                // Also what rumbles at this moment.
                for n in r.effects.values() {
                    write_event(&mut r.file, EV_FF, *n as u16, 0);
                }
            }
        }
        *self.0.quiet.lock().unwrap() = identities;
    }
    /// For the screen with the players: who has which controller, and what is pressed now.
    pub fn list(&self) -> Value {
        let players = self.0.players.lock().unwrap();
        let list: Vec<Value> = players.iter().enumerate().filter_map(|(i, p)| {
            let r = p.real.as_ref()?;
            let mut pressed: Vec<&str> = BUTTONS.iter().zip(&r.buttons).filter(|(_, on)| **on).map(|(b, _)| b.1).collect();
            if r.guide {
                pressed.push("guide");
            }
            Some(json!({ "player": i + 1, "name": r.name, "address": r.identity, "bluetooth": r.ids[0] == 5, "rumble": r.rumbles, "quiet": r.quiet, "battery": battery(r), "pressed": pressed, "axes": r.axes }))
        }).collect();
        drop(players);
        json!({ "pads": list, "keyboard": self.keyboard_player(), "note": *self.0.note.lock().unwrap() })
    }
    /// The menu with the players, see `korogame_core::sheet`.
    pub fn sheet(&self) -> Value {
        use korogame_core::sheet::{action, choice, open};
        let v = self.list();
        let list = v["pads"].as_array().cloned().unwrap_or_default();
        let numbers: Vec<(String, String)> = (1..=PLAYERS).map(|n| (n.to_string(), format!("Player {n}"))).collect();
        let numbers: Vec<(&str, &str)> = numbers.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        let mut rows = vec![];
        for p in &list {
            let (n, name) = (p["player"].to_string(), p["name"].as_str().unwrap_or(""));
            let battery = match &p["battery"] { Value::Number(b) => format!(", battery {b}%"), Value::String(b) => format!(", battery: {}", b.to_lowercase()), _ => String::new() };
            rows.push(by_mouse(choice(&format!("player:{n}"), name, &n, &numbers, &format!("Connected by {}{battery}. Click a number with the mouse: whoever has it takes this one", if p["bluetooth"] == true { "Bluetooth" } else { "cable" }))));
            if p["rumble"] == true && p["quiet"] != true {
                rows.push(action(&format!("rumble:{n}"), &format!("Which one is player {n}?"), "It rumbles as often as its number"));
            }
        }
        rows.push(by_mouse(choice("keyboard:0", "Keyboard", &self.keyboard_player(), &KEYBOARD_PLAYERS, "Who plays console games with it. PC games have their own keys. Click a number with the mouse")));
        rows.push(json!({ "kind": "keys", "label": "Set up the keyboard", "help": "Which key is which button, for each console, and the lights of the keys" }));
        rows.push(json!({ "kind": "tester", "label": "Test the controllers", "help": "Shows every button, stick and trigger while you press it" }));
        rows.push(open("vibration", "Vibration", "When a controller connects, and in games for each one"));
        rows.push(open("bluetooth", "Connect a controller with Bluetooth", ""));
        let mut lines = vec![match list.len() { 0 => "No controller is connected".into(), 1 => "1 controller is connected".into(), n => format!("{n} controllers are connected") }];
        lines.push("Press any button: the number at the bottom of the screen lights up".into());
        lines.extend(v["note"].as_str().filter(|n| !n.is_empty()).map(Into::into));
        json!({ "title": "Controllers", "lines": lines, "rows": rows, "live": true })
    }
    pub fn set(&self, key: &str, value: &str) -> std::io::Result<String> {
        let bad = || std::io::Error::other("this controller is not there any more");
        let (what, n) = key.split_once(':').ok_or_else(bad)?;
        if what == "keyboard" {
            self.seat_keyboard(value)?;
            return Ok(match value { "with" => "The keyboard plays together with player 1".into(), "off" => "The keyboard does not play".into(), n => format!("The keyboard is player {n} now") });
        }
        let n: usize = n.parse().map_err(|_| bad())?;
        match what {
            "player" => self.swap(n, value.parse().map_err(|_| bad())?).then(|| format!("It is player {value} now")).ok_or_else(bad),
            "rumble" => {
                self.identify(n);
                Ok(format!("Player {n} rumbles"))
            }
            _ => Err(bad()),
        }
    }
    /// Gives a controller another number; whoever had it takes the old one.
    pub fn swap(&self, from: usize, to: usize) -> bool {
        if !(1..=PLAYERS).contains(&from) || !(1..=PLAYERS).contains(&to) || from == to {
            return false;
        }
        let mut desk = self.0.desk.lock().unwrap();
        let mut p = self.0.players.lock().unwrap();
        move_real(&mut p, from - 1, to - 1, self.0.note.lock().unwrap().is_empty());
        if *desk == Desk::Alone(to - 1) {
            *desk = Desk::Alone(from - 1);
        }
        p.iter_mut().for_each(|p| p.keys = State::default());
        p.iter_mut().for_each(|p| p.show(self.0.pass.load(Ordering::Relaxed)));
        true
    }
    /// Rumbles as often as the player's number.
    pub fn identify(&self, player: usize) {
        let me = self.clone();
        std::thread::spawn(move || {
            for _ in 0..player.min(PLAYERS) {
                if let Some(r) = me.0.players.lock().unwrap().get_mut(player.wrapping_sub(1)).and_then(|p| p.real.as_mut()) {
                    r.rumble(-2, &effect(0xc000, 0x8000, 180), true);
                }
                std::thread::sleep(Duration::from_millis(420));
            }
        });
    }
    fn look(&self, tried: &mut HashMap<PathBuf, std::time::SystemTime>) {
        let mut found = vec![];
        for f in fs::read_dir("/dev/input").into_iter().flatten().flatten().filter(|f| f.file_name().to_string_lossy().starts_with("event")) {
            // A new device can get the name of an old one. Its rights arrive a moment later: that changes ctime, not the birth.
            let Ok(m) = f.metadata() else { continue };
            use std::os::unix::fs::MetadataExt;
            let time = std::time::UNIX_EPOCH + Duration::new(m.ctime().max(0) as u64, m.ctime_nsec() as u32);
            if tried.insert(f.path(), time) != Some(time) {
                found.push(f.path());
            }
        }
        let desk = self.0.desk.lock().unwrap();
        let mut players = self.0.players.lock().unwrap();
        for path in found {
            if players.iter().any(|p| p.real.as_ref().is_some_and(|r| r.path == path)) {
                continue;
            }
            let Some(mut real) = Real::open(&path, self.0.only.as_deref()) else { continue };
            real.quiet = self.0.quiet.lock().unwrap().contains(&real.identity);
            // The old place, else the first one nobody had, else the first empty one.
            let free = |i: usize| players[i].real.is_none() && *desk != Desk::Alone(i);
            let saved = self.0.seats.lock().unwrap();
            let seat = (0..PLAYERS).find(|i| free(*i) && players[*i].identity == real.identity)
                .or_else(|| saved.get(&real.identity).map(|n| (*n as usize).wrapping_sub(1)).filter(|i| *i < PLAYERS && free(*i)))
                .or_else(|| (0..PLAYERS).find(|i| free(*i) && players[*i].identity.is_empty()))
                .or_else(|| (0..PLAYERS).find(|i| free(*i)));
            drop(saved);
            let Some(i) = seat else { continue };
            up_to(&mut players, i);
            let p = &mut players[i];
            if p.virt.is_some() {
                number(&real.file, ioc(1, b'E', 0x90, 4), 1); // nobody else gets its events now
            } else {
                *self.0.note.lock().unwrap() = "Linux does not let Korogame make virtual controllers (/dev/uinput), so Steam also sees the Xbox button".into();
            }
            eprintln!("controller: {} is player {}", real.name, i + 1);
            p.identity = real.identity.clone();
            p.real = Some(real);
        }
    }

    fn events(&self, press: &impl Fn(&'static str, usize)) {
        let pass = self.0.pass.load(Ordering::Relaxed);
        for (i, p) in self.0.players.lock().unwrap().iter_mut().enumerate() {
            if let Some(r) = &mut p.real {
                match read_events(&mut r.file) {
                    Err(()) => p.real = None, // switched off: its place stays
                    Ok(list) => for e in list {
                        if (e.kind, e.code) == (EV_SYN, SYN_DROPPED) {
                            (r.buttons, r.axes) = Default::default();
                            continue;
                        }
                        let range = r.ranges.get(&e.code).copied().unwrap_or_default();
                        let name = match translate(r.kind, &e, &range) {
                            Some(Out::Guide(on)) => {
                                let before = std::mem::replace(&mut r.guide, on);
                                (on && !before).then_some("guide")
                            }
                            Some(Out::Button(b, on)) => {
                                let before = std::mem::replace(&mut r.buttons[b], on);
                                (on && !before).then_some(BUTTONS[b].1)
                            }
                            Some(Out::Axis(a, v)) => direction(a, std::mem::replace(&mut r.axes[a], v), v),
                            None => None,
                        };
                        if let Some(n) = name {
                            press(n, i + 1);
                        }
                    },
                }
                p.show(pass);
            }
            if let Some(v) = &mut p.virt {
                v.requests(p.real.as_mut());
            }
        }
    }
}
/// A direction, at the moment a stick or the cross goes there.
fn direction(axis: usize, before: i32, now: i32) -> Option<&'static str> {
    let far = if axis > 5 { 1 } else { 19600 };
    let names = match axis { 0 | 6 => ["left", "right"], 1 | 7 => ["up", "down"], _ => return None };
    if now >= far && before < far { Some(names[1]) } else if now <= -far && before > -far { Some(names[0]) } else { None }
}

/// `press` gets the name of each button and the player's number.
/// only: controllers whose name begins with this. For tests, which must not take the player's.
pub fn start(only: Option<String>, press: impl Fn(&'static str, usize) + Send + 'static) -> Pads {
    let pads = Pads(Arc::new(Inner { players: Default::default(), pass: AtomicBool::new(false), note: Default::default(), quiet: Default::default(), desk: Default::default(), seats: Default::default(), only }));
    let me = pads.clone();
    std::thread::spawn(move || {
        let (mut tried, mut last) = (HashMap::new(), None::<Instant>);
        loop {
            if last.is_none_or(|l| l.elapsed() > Duration::from_millis(700)) {
                me.look(&mut tried);
                last = Some(Instant::now());
            }
            let mut fds: Vec<libc::pollfd> = me.0.players.lock().unwrap().iter()
                .flat_map(|p| [p.real.as_ref().map(|r| r.file.as_raw_fd()), p.virt.as_ref().map(|v| v.file.as_raw_fd())])
                .flatten().map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 }).collect();
            // SAFETY: the array outlives the call. Only this thread closes these files.
            unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, 700) };
            me.events(&press);
        }
    });
    pads
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keys_are_a_controller() {
        let pads = Pads::silent();
        let down = |l: &[&str]| pads.keys(&l.iter().map(|s| s.to_string()).collect());
        let now = |n: usize| pads.0.players.lock().unwrap()[n].keys;
        down(&["a", "lsu", "lt", "left"]);
        assert!(now(0).0[0] && now(0).1 == [0, -32767, 255, 0, 0, 0, -1, 0] && now(1) == State::default());
        down(&["lsl", "lsr"]); // both directions at once
        assert_eq!(now(0), State::default());
        down(&["b"]);
        pads.seat_keyboard("2").unwrap();
        assert_eq!(now(0), State::default()); // nothing stays pressed
        down(&["b"]);
        assert!(now(1).0[1] && now(0) == State::default());
        assert_eq!(pads.keyboard_player(), "2");
        assert!(pads.swap(4, 2)); // a controller takes its number
        assert_eq!(pads.keyboard_player(), "4");
        pads.seat_keyboard("off").unwrap();
        down(&["b"]);
        assert!(pads.0.players.lock().unwrap().iter().all(|p| p.keys == State::default()));
        assert!(pads.seat_keyboard("9").is_err());
    }
    fn event(kind: u16, code: u16, value: i32) -> Raw {
        Raw { time: [0; 2], kind, code, value }
    }
    #[test]
    fn one_layout() {
        let r = Range { min: 0, max: 65535, ..Default::default() };
        let (xbox, sony, bare) = (Kind::default(), Kind { swapped: true, pedals: false }, Kind { swapped: false, pedals: true });
        assert_eq!(translate(xbox, &event(EV_KEY, 0x13c, 1), &r), Some(Out::Guide(true)));
        assert!(BUTTONS.iter().all(|b| b.0 != GUIDE)); // so the virtual ones can never send it
        assert_eq!(translate(xbox, &event(EV_KEY, 0x133, 1), &r), Some(Out::Button(2, true)));
        assert_eq!(translate(sony, &event(EV_KEY, 0x134, 1), &r), Some(Out::Button(2, true)));
        assert_eq!(translate(xbox, &event(EV_ABS, 0, 65535), &r), Some(Out::Axis(0, 32767)));
        assert_eq!(translate(xbox, &event(EV_ABS, 0, 0), &r), Some(Out::Axis(0, -32768)));
        assert_eq!(translate(bare, &event(EV_ABS, 2, 0), &r), Some(Out::Axis(3, -32768)));
        assert_eq!(translate(bare, &event(EV_ABS, 9, 65535), &r), Some(Out::Axis(5, 255)));
        assert_eq!(translate(xbox, &event(EV_KEY, 0x220, 1), &r), Some(Out::Axis(7, -1)));
        assert_eq!(translate(xbox, &event(EV_KEY, 0x223, 1), &r), Some(Out::Axis(6, 1)));
    }
    /// With real devices, but nothing leaves this test: both ends are taken before anything is pressed.
    /// Run it by itself: cargo test -- --ignored real_devices
    #[test]
    #[ignore]
    fn real_devices() {
        let node = |name: &str| {
            for _ in 0..60 {
                let all = fs::read_to_string("/proc/bus/input/devices").unwrap();
                let found = all.split("\n\n").find(|d| d.contains(&format!("Name=\"{name}\""))).and_then(|d| d.split_whitespace().find(|w| w.trim_start_matches("Handlers=").starts_with("event")).map(|w| w.trim_start_matches("Handlers=").to_string()));
                if let Some(f) = found.and_then(|n| File::options().read(true).write(true).custom_flags(libc::O_NONBLOCK).open(Path::new("/dev/input").join(n)).ok()) {
                    return f;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            panic!("no {name}");
        };
        // The player's own Korogame takes every controller, also this one.
        let running = fs::read_dir("/proc").unwrap().flatten().any(|p| fs::read_to_string(p.path().join("comm")).is_ok_and(|c| c.trim() == "korogame") && fs::read(p.path().join("environ")).is_ok_and(|e| !String::from_utf8_lossy(&e).contains("KOROGAME_PADS=")));
        assert!(!running, "close Korogame first: it would get these presses");
        let mut fake = Virtual::named("KGTEST pad", "kgtest/1", 0x045e, 0x02fd).unwrap();
        let (send, got) = std::sync::mpsc::channel();
        let pads = start(Some("KGTEST".into()), move |n, p| _ = send.send((n, p)));
        let mut ours = node("Korogame player 1");
        assert!(number(&ours, ioc(1, b'E', 0x90, 4), 1));
        for _ in 0..60 {
            if pads.list()["pads"][0]["name"] == "KGTEST pad" { break }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(!number(&node("KGTEST pad"), ioc(1, b'E', 0x90, 4), 1)); // Korogame has it already
        let wait = || std::thread::sleep(Duration::from_millis(150));
        let mut press = |code: u16, v: i32| {
            write_event(&mut fake.file, EV_KEY, code, v);
            write_event(&mut fake.file, EV_SYN, 0, 0);
            wait();
        };
        // In the menus: Korogame sees it, programs do not.
        press(0x130, 1);
        assert_eq!(got.try_recv(), Ok(("a", 1)));
        assert_eq!(pads.list()["pads"][0]["pressed"], json!(["a"]));
        assert!(read_events(&mut ours).unwrap().is_empty());
        // A game gets the screen while A is still down: it does not see that A.
        pads.pass(true);
        wait();
        assert!(read_events(&mut ours).unwrap().is_empty());
        press(0x130, 0);
        press(0x13c, 1); // the Xbox button
        assert_eq!(got.try_recv(), Ok(("guide", 1)));
        assert!(read_events(&mut ours).unwrap().is_empty());
        press(0x130, 1);
        let e: Vec<(u16, u16, i32)> = read_events(&mut ours).unwrap().iter().filter(|e| e.kind != EV_SYN).map(|e| (e.kind, e.code, e.value)).collect();
        assert_eq!(e, [(EV_KEY, 0x130, 1)]);
        // Back in the menus everything is let go.
        pads.pass(false);
        wait();
        assert!(read_events(&mut ours).unwrap().iter().any(|e| (e.code, e.value) == (0x130, 0)));
        assert!(has(&bits(&ours, EV_KEY), GUIDE));
        // Rumble arrives, unless this controller shall not.
        let mut e = effect(0x8000, 0x4000, 5000);
        e[2..4].copy_from_slice(&(-1i16).to_ne_bytes());
        // SAFETY: a struct ff_effect.
        assert!(unsafe { ioctl(&ours, ioc(1, b'E', 0x80, EFFECT), e.as_mut_ptr()) });
        let id = i16::from_ne_bytes([e[2], e[3]]) as u16;
        let mut play = |fake: &mut Virtual| {
            write_event(&mut ours, EV_FF, id, 1);
            for _ in 0..20 {
                fake.requests(None);
                std::thread::sleep(Duration::from_millis(15));
            }
            fake.effects.len()
        };
        let who = pads.list()["pads"][0]["address"].as_str().unwrap().to_string();
        pads.quiet(vec![who.clone()]);
        assert_eq!(play(&mut fake), 0);
        pads.quiet(vec![]);
        assert_eq!(play(&mut fake), 1);
        pads.quiet(vec![who]);
        assert!(read_events(&mut fake.file).unwrap().iter().any(|e| (e.kind, e.value) == (EV_FF, 0)));
        // Asleep: the place stays.
        drop(fake);
        wait();
        assert_eq!(pads.list()["pads"], json!([]));
        assert!(read_events(&mut ours).is_ok());
    }
    #[test]
    fn directions_once() {
        assert_eq!(direction(0, 0, 25000), Some("right"));
        assert_eq!(direction(0, 25000, 30000), None);
        assert_eq!(direction(1, 0, -25000), Some("up"));
        assert_eq!(direction(6, 0, -1), Some("left"));
        assert_eq!(direction(3, 0, 32767), None);
    }
}
