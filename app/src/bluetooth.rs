//! Bluetooth without a desktop: finds, pairs, connects and forgets controllers through BlueZ, Linux' Bluetooth service.
use korogame_core::sheet::{action, careful, choice, heading};
use serde_json::{Value as Json, json};
use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use zbus::blocking::{Connection, Proxy, connection::Builder};
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue};

const BLUEZ: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
type Props = HashMap<String, OwnedValue>;
type Objects = HashMap<OwnedObjectPath, HashMap<String, Props>>;

fn other(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(e.to_string())
}

#[derive(Default)]
struct Inner {
    bus: Mutex<Option<Connection>>,
    /// When the menu was last on the screen, and until when it searches. Only when asked: searching slows Wi-Fi and
    /// other Bluetooth down, and can be too much for old adapters.
    looked: Mutex<Option<Instant>>,
    until: Mutex<Option<Instant>>,
    /// There was an adapter since the start of Korogame.
    had: AtomicBool,
    searching: AtomicBool,
    /// What the search is for, a number of `WANT`.
    want: AtomicU8,
    /// What happens in the background, or went wrong there, for the menu.
    news: Mutex<String>,
    /// When the adapter was last repaired without being asked.
    repaired: Mutex<Option<Instant>>,
    repairing: AtomicBool,
    /// The device being paired: requests of any other one are refused.
    pairing: Arc<Mutex<String>>,
}
#[derive(Clone, Default)]
pub struct Bluetooth(Arc<Inner>);

/// Answers BlueZ' questions while a device is paired.
struct Agent(Arc<Mutex<String>>);
impl Agent {
    fn ours(&self, d: &ObjectPath<'_>) -> zbus::fdo::Result<()> {
        if *self.0.lock().unwrap() == d.as_str() { Ok(()) } else { Err(zbus::fdo::Error::AccessDenied("not chosen by the player".into())) }
    }
}
#[zbus::interface(name = "org.bluez.Agent1")]
impl Agent {
    fn release(&self) {}
    fn cancel(&self) {}
    fn request_pin_code(&self, device: ObjectPath<'_>) -> zbus::fdo::Result<String> {
        self.ours(&device).map(|()| "0000".into())
    }
    fn request_passkey(&self, device: ObjectPath<'_>) -> zbus::fdo::Result<u32> {
        self.ours(&device).map(|()| 0)
    }
    fn request_confirmation(&self, device: ObjectPath<'_>, _passkey: u32) -> zbus::fdo::Result<()> {
        self.ours(&device)
    }
    fn request_authorization(&self, device: ObjectPath<'_>) -> zbus::fdo::Result<()> {
        self.ours(&device)
    }
    fn authorize_service(&self, device: ObjectPath<'_>, _uuid: &str) -> zbus::fdo::Result<()> {
        self.ours(&device)
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Device {
    path: String,
    address: String,
    name: String,
    kind: Kind,
    paired: bool,
    connected: bool,
    signal: Option<i16>,
    battery: Option<u8>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind { Controller, Speaker, Headphones, Television, Keyboard, Mouse, Phone, Computer, Watch, Other }
/// The parts of the menu.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Group { Controllers, Sound, Input, Rest }
const GROUPS: [(Group, &str); 4] = [(Group::Controllers, "Controllers"), (Group::Sound, "Speakers and headphones"), (Group::Input, "Keyboards and mice"), (Group::Rest, "Phones, computers and others")];
/// What a search is for: a new device of the first two is connected as soon as it is found.
const WANT: [Option<Group>; 3] = [None, Some(Group::Controllers), Some(Group::Sound)];
impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Controller => "Controller", Kind::Speaker => "Speaker", Kind::Headphones => "Headphones", Kind::Television => "Television", Kind::Keyboard => "Keyboard",
            Kind::Mouse => "Mouse", Kind::Phone => "Phone", Kind::Computer => "Computer", Kind::Watch => "Watch", Kind::Other => "Other device",
        }
    }
    fn group(self) -> Group {
        match self {
            Kind::Controller => Group::Controllers,
            Kind::Speaker | Kind::Headphones => Group::Sound,
            Kind::Keyboard | Kind::Mouse => Group::Input,
            _ => Group::Rest,
        }
    }
    /// Devices say it in several ways, and no single one is always there: the kind of device (classic Bluetooth),
    /// the appearance (Bluetooth LE), what they can do, and the name.
    fn of(name: &str, icon: &str, class: u32, appearance: u16, uuids: &[String]) -> Kind {
        let n = name.to_lowercase();
        let named = |words: &[&str]| words.iter().any(|w| n.contains(w));
        let listens = named(&["headphone", "headset", "earbud", "buds", "airpods", "earphone", "auricular", "wh-1000", "wf-1000", "wh-ch"]);
        let sound = if listens { Kind::Headphones } else { Kind::Speaker };
        let said = match (class >> 8 & 31, class >> 2 & 63) {
            (1, _) => Some(Kind::Computer),
            (2, _) => Some(Kind::Phone),
            (4, 1 | 2 | 6) => Some(Kind::Headphones),
            (4, 9 | 11..=15) => Some(Kind::Television), // set-top boxes, displays, recorders
            (4, 4) => None, // microphone
            (4, _) => Some(sound),
            (5, minor) => match (minor & 15, minor >> 4) { (1 | 2, _) => Some(Kind::Controller), (_, 1 | 3) => Some(Kind::Keyboard), (_, 2) => Some(Kind::Mouse), _ => None },
            (7, 1) => Some(Kind::Watch),
            _ => None,
        };
        let looks = || match (appearance >> 6, appearance & 63) {
            (1, _) => Some(Kind::Phone),
            (2, _) => Some(Kind::Computer),
            (3, _) => Some(Kind::Watch),
            (5, _) => Some(Kind::Television),
            (15, 1) => Some(Kind::Keyboard),
            (15, 2) => Some(Kind::Mouse),
            (15, 3 | 4) => Some(Kind::Controller),
            (0x21, _) => Some(Kind::Speaker),
            (0x25, _) => Some(Kind::Headphones),
            _ => None,
        };
        let drawn = || match icon {
            "input-gaming" => Some(Kind::Controller),
            "input-keyboard" => Some(Kind::Keyboard),
            "input-mouse" | "input-tablet" => Some(Kind::Mouse),
            "audio-headset" | "audio-headphones" => Some(Kind::Headphones),
            "video-display" => Some(Kind::Television),
            i if i.starts_with("audio") => Some(sound),
            "phone" => Some(Kind::Phone),
            "computer" => Some(Kind::Computer),
            _ => None,
        };
        // A television or a phone can also play sound, but has said what it is by now.
        let can = || {
            let has = |list: &[&str]| uuids.iter().any(|u| list.contains(&u.get(4..8).unwrap_or("").to_lowercase().as_str()));
            if has(&["110b", "184e"]) { Some(sound) } else if has(&["1108", "111e"]) { Some(Kind::Headphones) } else { None }
        };
        let called = || {
            let pad = ["controller", "gamepad", "game pad", "joy-con", "joycon", "joystick", "dualsense", "dualshock", "8bitdo", "stadia", "gamesir", "nimbus"];
            if named(&pad) { Some(Kind::Controller) } else if listens { Some(Kind::Headphones) } else if named(&["speaker", "soundbar", "soundcore", "boombox", "altavoz", "parlante", "jbl"]) { Some(Kind::Speaker) } else if named(&["keyboard", "teclado"]) { Some(Kind::Keyboard) } else if named(&["mouse"]) { Some(Kind::Mouse) } else { None }
        };
        said.or_else(looks).or_else(drawn).or_else(can).or_else(called).unwrap_or(Kind::Other)
    }
}
fn text(p: &Props, k: &str) -> String {
    p.get(k).and_then(|v| <&str>::try_from(v).ok()).unwrap_or("").to_string()
}
fn number(p: &Props, k: &str) -> u32 {
    p.get(k).and_then(|v| u32::try_from(v).ok().or_else(|| u16::try_from(v).ok().map(u32::from))).unwrap_or(0)
}
fn yes(p: &Props, k: &str) -> bool {
    p.get(k).and_then(|v| bool::try_from(v).ok()).unwrap_or(false)
}
/// Controllers first, then what is near.
fn devices(all: &Objects, adapter: &str) -> Vec<Device> {
    let mut out: Vec<Device> = all.iter().filter(|(p, _)| p.as_str().starts_with(&format!("{adapter}/"))).filter_map(|(path, i)| {
        let p = i.get(DEVICE)?;
        // Without a name there is only an address, which tells nobody anything.
        let name = text(p, "Name");
        let uuids: Vec<String> = p.get("UUIDs").and_then(|v| v.try_clone().ok()?.try_into().ok()).unwrap_or_default();
        let d = Device {
            path: path.to_string(), address: text(p, "Address"), kind: Kind::of(&name, &text(p, "Icon"), number(p, "Class"), number(p, "Appearance") as u16, &uuids), paired: yes(p, "Paired"), connected: yes(p, "Connected"),
            signal: p.get("RSSI").and_then(|v| i16::try_from(v).ok()),
            battery: i.get("org.bluez.Battery1").and_then(|b| u8::try_from(b.get("Percentage")?).ok()),
            name: if name.is_empty() { text(p, "Alias") } else { name.clone() },
        };
        (d.paired || !name.is_empty()).then_some(d)
    }).collect();
    out.sort_by_key(|d| (d.kind.group() as u8, !d.connected, !d.paired, -(d.signal.unwrap_or(-200) as i32), d.name.clone()));
    out
}
fn explain(e: &zbus::Error) -> String {
    let t = e.to_string();
    let has = |w: &str| t.contains(w);
    if has("AuthenticationTimeout") || has("ConnectionAttemptFailed") || has("Page Timeout") || has("NoReply") || has("timed out") {
        "it did not answer. Put it into pairing mode again and stay near".into()
    } else if has("AuthenticationFailed") || has("AuthenticationRejected") || has("AuthenticationCanceled") {
        "it refused. Forget it, put it into pairing mode and try again".into()
    } else if has("NotReady") {
        "Bluetooth is switched off".into()
    } else if has("InProgress") {
        "another connection is still being made. Wait a moment".into()
    } else if has("br-connection-profile-unavailable") {
        "Linux has nothing that uses this kind of device".into()
    } else {
        t
    }
}

/// The devices, each kind under its heading. New ones that are neither controllers nor for sound only with `all_new`.
fn device_rows(list: &[Device], all_new: bool, waiting: Option<Group>) -> Vec<Json> {
    let mut rows = vec![];
    for (group, title) in GROUPS {
        let main = matches!(group, Group::Controllers | Group::Sound);
        let mine: Vec<&Device> = list.iter().filter(|d| d.kind.group() == group && (d.paired || main || all_new)).collect();
        if mine.is_empty() && !main {
            continue;
        }
        rows.push(heading(title, false));
        for d in &mine {
            let state = match (d.paired, d.connected, d.battery) { (false, ..) => "New".into(), (_, true, Some(b)) => format!("Connected, battery {b}%"), (_, true, None) => "Connected".into(), _ => "Not connected".into() };
            let (key, word) = if !d.paired { ("pair", "Pair") } else if d.connected { ("off", "Disconnect") } else { ("on", "Connect") };
            let mut row = action(&format!("{key}:{}", d.path), &format!("{word} {}", d.name), &format!("{}. {state}", d.kind.name()));
            row["shown"] = json!(state);
            rows.push(row);
            if d.paired {
                rows.push(careful(&format!("forget:{}", d.path), &format!("Forget {}", d.name), "It has to be paired again afterwards"));
            }
        }
        match group {
            Group::Controllers => rows.push(action("any", if waiting == Some(group) { "Waiting for a controller" } else { "Add a controller" }, "Connects the first new controller that is in pairing mode")),
            Group::Sound => rows.push(action("any-sound", if waiting == Some(group) { "Waiting for a speaker or headphones" } else { "Add a speaker or headphones" }, "Connects the first new one that is in pairing mode")),
            _ => {}
        }
    }
    rows
}

/// The driver found an adapter. Without one, Linux does not even start its Bluetooth service.
fn driver() -> bool {
    std::fs::read_dir("/sys/class/bluetooth").is_ok_and(|mut d| d.next().is_some())
}
const REPAIR: &str = "korogame-bluetooth.service";
const NOT_SET_UP: &str = "Korogame may not repair Bluetooth yet. Once, in a terminal: korogame-build bluetooth";
/// A controller that is connected also has to become something that games can read.
fn readable(address: &str) -> bool {
    let all = std::fs::read_to_string("/proc/bus/input/devices").unwrap_or_default().to_lowercase();
    all.split("\n\n").any(|d| d.contains(&format!("uniq={}", address.to_lowercase())) && d.contains(" js"))
}

/// The number of a Bluetooth sound output in PipeWire's list, by its address.
fn output(status: &str, address: &str) -> Option<String> {
    let name = format!("bluez_output.{}", address.replace(':', "_"));
    let line = status.lines().find(|l| l.contains(&name))?;
    line.split_whitespace().find_map(|w| w.strip_suffix('.').filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))).map(str::to_string)
}
/// Lets the sound come out of a speaker that was just connected. It takes PipeWire a moment to make an output of it.
fn sound_to(address: &str) -> bool {
    let wpctl = |args: &[&str]| std::process::Command::new("wpctl").args(args).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
    for _ in 0..25 {
        let Some(status) = wpctl(&["status", "--name"]) else { return false };
        if let Some(n) = output(&status, address) {
            return wpctl(&["set-default", &n]).is_some();
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

impl Bluetooth {
    /// Looks after the adapter from the start of Korogame on: some fall asleep or off the bus.
    pub fn watch(&self) {
        let me = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(3));
            loop {
                if !me.works() && me.0.repaired.lock().unwrap().is_none_or(|t| t.elapsed() > Duration::from_secs(600)) {
                    *me.0.repaired.lock().unwrap() = Some(Instant::now());
                    let _ = me.repair().inspect_err(|e| eprintln!("bluetooth: {e}"));
                }
                std::thread::sleep(Duration::from_secs(20));
            }
        });
    }
    fn works(&self) -> bool {
        self.bus().and_then(|b| Self::objects(&b)).is_ok_and(|a| Self::adapter(&a).is_some())
    }
    /// Asks systemd for the one service that may wake the adapter up. It never asks for a password:
    /// a rule that comes with Korogame allows it, or it is refused.
    fn repair(&self) -> io::Result<()> {
        if self.0.repairing.swap(true, Ordering::Relaxed) {
            return Ok(());
        }
        let run = || -> io::Result<()> {
            let bus = Connection::system().map_err(other)?;
            let manager = Proxy::new(&bus, "org.freedesktop.systemd1", "/org/freedesktop/systemd1", "org.freedesktop.systemd1.Manager").map_err(other)?;
            manager.call::<_, _, OwnedObjectPath>("StartUnit", &(REPAIR, "replace")).map_err(|e| {
                eprintln!("{REPAIR}: {e}");
                other(NOT_SET_UP)
            })?;
            for _ in 0..80 {
                std::thread::sleep(Duration::from_millis(500));
                if self.works() {
                    return Ok(());
                }
            }
            Err(other(if driver() { "The adapter is there, but Linux' Bluetooth service does not answer" } else { "The Bluetooth adapter does not answer, not even after a restart of its connection. Shut the computer down, switch its power supply off for ten seconds, and start again" }))
        };
        let r = run();
        *self.0.news.lock().unwrap() = r.as_ref().err().map(|e| e.to_string()).unwrap_or_default();
        self.0.repairing.store(false, Ordering::Relaxed);
        r
    }
    fn bus(&self) -> zbus::Result<Connection> {
        let mut bus = self.0.bus.lock().unwrap();
        if let Some(b) = &*bus {
            return Ok(b.clone());
        }
        let b = Builder::system()?.serve_at("/korogame/agent", Agent(self.0.pairing.clone()))?.method_timeout(Duration::from_secs(45)).build()?;
        *bus = Some(b.clone());
        Ok(b)
    }
    fn objects(bus: &Connection) -> zbus::Result<Objects> {
        // Without an adapter the service never starts, and a question to it would wait for that in vain.
        let there: bool = Proxy::new(bus, "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus")?.call("NameHasOwner", &(BLUEZ))?;
        if !there && !driver() {
            return Err(zbus::Error::Failure("no adapter".into()));
        }
        Proxy::new(bus, BLUEZ, "/", "org.freedesktop.DBus.ObjectManager")?.call("GetManagedObjects", &())
    }
    fn adapter(all: &Objects) -> Option<(String, bool)> {
        // The first one that is switched on, else the first one.
        let mut list: Vec<(String, bool)> = all.iter().filter_map(|(p, i)| Some((p.to_string(), yes(i.get(ADAPTER)?, "Powered")))).collect();
        list.sort_by(|a, b| (!a.1, &a.0).cmp(&(!b.1, &b.0)));
        list.into_iter().next()
    }

    pub fn sheet(&self) -> Json {
        let show = |lines: Vec<String>, rows: Vec<Json>| json!({ "title": "Bluetooth", "lines": lines, "rows": rows, "live": true });
        let all = self.bus().and_then(|b| Self::objects(&b)).unwrap_or_default();
        let Some((adapter, on)) = Self::adapter(&all) else {
            if self.0.repairing.load(Ordering::Relaxed) {
                return show(vec!["Waking the Bluetooth adapter up".into()], vec![]);
            }
            let mut lines = vec![];
            if !Path::new("/usr/lib/bluetooth/bluetoothd").exists() {
                return show(vec!["Linux' Bluetooth service is not installed. In a terminal: sudo pacman -S bluez".into()], vec![]);
            }
            lines.push(if driver() { "Linux' Bluetooth service is not running" } else if self.0.had.load(Ordering::Relaxed) { "The Bluetooth adapter stopped answering" } else { "Linux finds no Bluetooth adapter" }.to_string());
            lines.push(match self.0.news.lock().unwrap().as_str() { "" => "If it is plugged in, plug it in again".to_string(), n => n.to_string() });
            return show(lines, vec![action("repair", "Repair Bluetooth", "Wakes the adapter up and starts Bluetooth again. This takes up to half a minute")]);
        };
        self.0.had.store(true, Ordering::Relaxed);
        let mut rows = vec![choice("power", "Bluetooth", if on { "1" } else { "0" }, &[("1", "On"), ("0", "Off")], "")];
        if !on {
            return show(vec!["Bluetooth is switched off".into()], rows);
        }
        *self.0.looked.lock().unwrap() = Some(Instant::now());
        let list = devices(&all, &adapter);
        let searching = self.0.searching.load(Ordering::Relaxed);
        let want = WANT[self.0.want.load(Ordering::Relaxed) as usize];
        // After a search for everything also the new phones and televisions of the neighbours are there.
        let all_new = want.is_none() && self.0.until.lock().unwrap().is_some();
        rows.extend(device_rows(&list, all_new, want.filter(|_| searching)));
        rows.push(heading("Other devices", false));
        rows.push(action("search", if searching && want.is_none() { "Searching" } else { "Search for all devices" }, "For half a minute, or until you leave this menu"));
        rows.push(careful("repair", "Repair Bluetooth", "For when nothing connects any more: starts the adapter and Bluetooth again"));
        let news = Some(self.0.news.lock().unwrap().clone()).filter(|n| !n.is_empty());
        if !searching {
            return show(news.into_iter().chain(["Known controllers connect by themselves when you switch them on".into(), "For a new one, choose Add a controller".into()]).collect(), rows);
        }
        if want == Some(Group::Sound) {
            return show(vec!["Searching. Put the speaker or the headphones into pairing mode:".into(), "Hold their Bluetooth or power button until the light flashes or they say so".into(), "It is connected as soon as it is found, and the sound moves there".into()], rows);
        }
        show(vec![
            "Searching. Put the controller into pairing mode:".into(),
            "Xbox: hold the small button on its front edge until the light flashes quickly".into(),
            "PlayStation: hold Share or Create together with the PS button until the light flashes".into(),
            "Switch Pro and most others: hold the small Sync button until the lights run".into(),
        ], rows)
    }
    /// Keeps looking for devices as long as the menu is open.
    fn search(&self, adapter: String) {
        if self.0.searching.swap(true, Ordering::Relaxed) {
            return;
        }
        let me = self.clone();
        std::thread::spawn(move || {
            let run = || -> zbus::Result<()> {
                let bus = me.bus()?;
                let a = Proxy::new(&bus, BLUEZ, adapter.as_str(), ADAPTER)?;
                a.call::<_, _, ()>("StartDiscovery", &())?;
                while me.0.looked.lock().unwrap().is_some_and(|l| l.elapsed() < Duration::from_secs(5)) && me.0.until.lock().unwrap().is_some_and(|u| Instant::now() < u) {
                    std::thread::sleep(Duration::from_millis(250));
                    if let Some(want) = WANT[me.0.want.load(Ordering::Relaxed) as usize] {
                        let new = devices(&Self::objects(&bus)?, &adapter).into_iter().find(|d| d.kind.group() == want && !d.paired && d.signal.is_some());
                        if let Some(d) = new {
                            // On its own thread: it waits for the end of this search.
                            let me = me.clone();
                            std::thread::spawn(move || {
                                *me.0.news.lock().unwrap() = format!("Connecting {}", d.name);
                                let r = me.set(&format!("pair:{}", d.path), "");
                                *me.0.news.lock().unwrap() = r.unwrap_or_else(|e| e.to_string());
                            });
                            break;
                        }
                    }
                }
                a.call("StopDiscovery", &())
            };
            if let Err(e) = run() {
                eprintln!("bluetooth search: {e}");
            }
            me.0.searching.store(false, Ordering::Relaxed);
        });
    }

    pub fn set(&self, key: &str, value: &str) -> io::Result<String> {
        if key == "repair" {
            return self.repair().map(|()| "Bluetooth works again".into());
        }
        let bus = self.bus().map_err(other)?;
        let all = Self::objects(&bus).map_err(other)?;
        let (adapter, _) = Self::adapter(&all).ok_or_else(|| other("this computer has no Bluetooth"))?;
        let a = Proxy::new(&bus, BLUEZ, adapter.as_str(), ADAPTER).map_err(other)?;
        if key == "power" {
            let on = value == "1";
            if on {
                // Switched off by the system or a key of the keyboard.
                let _ = std::process::Command::new("rfkill").args(["unblock", "bluetooth"]).status();
            }
            for _ in 0..10 {
                if a.set_property("Powered", on).is_ok() {
                    return Ok(if on { "Bluetooth is on" } else { "Bluetooth is off" }.into());
                }
                std::thread::sleep(Duration::from_millis(300));
            }
            return Err(other("Bluetooth could not be switched"));
        }
        if let Some(want) = ["search", "any", "any-sound"].iter().position(|k| *k == key) {
            self.0.news.lock().unwrap().clear();
            self.0.want.store(want as u8, Ordering::Relaxed);
            *self.0.looked.lock().unwrap() = Some(Instant::now());
            *self.0.until.lock().unwrap() = Some(Instant::now() + Duration::from_secs(if want > 0 { 60 } else { 30 }));
            self.search(adapter.clone());
            return Ok("Searching".into());
        }
        let (what, path) = key.split_once(':').ok_or_else(|| other("unknown action"))?;
        let d = devices(&all, &adapter).into_iter().find(|d| d.path == path).ok_or_else(|| other("this device is not there any more"))?;
        let dev = Proxy::new(&bus, BLUEZ, path, DEVICE).map_err(other)?;
        let say = |e: zbus::Error| other(format!("{}: {}", d.name, explain(&e)));
        match what {
            "pair" => {
                // Adapters do one thing at a time better.
                *self.0.until.lock().unwrap() = None;
                for _ in 0..20 {
                    if !self.0.searching.load(Ordering::Relaxed) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                let agents = Proxy::new(&bus, BLUEZ, "/org/bluez", "org.bluez.AgentManager1").map_err(other)?;
                // Registered already: the same connection stays.
                let _: zbus::Result<()> = agents.call("RegisterAgent", &(ObjectPath::from_static_str_unchecked("/korogame/agent"), "NoInputNoOutput"));
                *self.0.pairing.lock().unwrap() = path.into();
                let mut r = self.pair(&dev);
                if let Err(e) = &r {
                    // Old keys on either side: forget everything and start over while it is still in pairing mode.
                    eprintln!("bluetooth: {}: {e}. Once more from the start", d.name);
                    r = self.again(&bus, &a, path).and_then(|()| self.pair(&dev));
                }
                self.0.pairing.lock().unwrap().clear();
                r.map_err(say)?;
                self.check(&d)
            }
            "on" => {
                let _ = dev.set_property("Trusted", true);
                Self::connect(&dev).map_err(say)?;
                self.check(&d)
            }
            "off" => dev.call::<_, _, ()>("Disconnect", &()).map_err(say).map(|()| format!("{} is disconnected", d.name)),
            "forget" => {
                let p = ObjectPath::try_from(path).map_err(other)?;
                a.call::<_, _, ()>("RemoveDevice", &(p)).map_err(say).map(|()| format!("{} is forgotten", d.name))
            }
            _ => Err(other("unknown action")),
        }
    }
    fn pair(&self, dev: &Proxy<'_>) -> zbus::Result<()> {
        match dev.call::<_, _, ()>("Pair", &()) {
            Err(e) if !e.to_string().contains("AlreadyExists") => return Err(e),
            _ => {}
        }
        // Trusted ones may come back by themselves when they are switched on.
        dev.set_property("Trusted", true)?;
        Self::connect(dev)
    }
    /// Forgets a device and waits until it is found again.
    fn again(&self, bus: &Connection, adapter: &Proxy<'_>, path: &str) -> zbus::Result<()> {
        let _: zbus::Result<()> = adapter.call("RemoveDevice", &(ObjectPath::try_from(path)?));
        adapter.call::<_, _, ()>("StartDiscovery", &())?;
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(300));
            if Self::objects(bus)?.keys().any(|p| p.as_str() == path) {
                break;
            }
        }
        adapter.call("StopDiscovery", &())
    }
    /// Connected is not enough: some controllers need their driver.
    fn check(&self, d: &Device) -> io::Result<String> {
        if d.kind.group() == Group::Sound && sound_to(&d.address) {
            return Ok(format!("{} is connected and plays the sound", d.name));
        }
        if d.kind == Kind::Controller && !d.address.is_empty() {
            for i in 0.. {
                if readable(&d.address) {
                    break;
                }
                if i == 25 {
                    return Err(other(if korogame_core::pads::refused() { "It is connected, but Linux cannot read it. In a terminal: korogame-build controller" } else { "It is connected, but Linux does not see a controller. Switch it off and on again" }));
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        }
        Ok(format!("{} is connected", d.name))
    }
    fn connect(dev: &Proxy<'_>) -> zbus::Result<()> {
        let mut last = Ok(());
        for _ in 0..3 {
            last = dev.call::<_, _, ()>("Connect", &());
            if last.is_ok() || dev.get_property::<bool>("Connected").unwrap_or(false) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        last
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::Value;
    fn device(name: &str, icon: &str, paired: bool, rssi: i16) -> HashMap<String, Props> {
        let v = |x: Value<'static>| x.try_to_owned().unwrap();
        let mut p: Props = HashMap::from([("Alias".into(), v(Value::from("AA-BB"))), ("Icon".into(), v(Value::from(icon.to_string()))), ("Paired".into(), v(Value::from(paired))), ("RSSI".into(), v(Value::from(rssi)))]);
        if !name.is_empty() {
            p.insert("Name".into(), v(Value::from(name.to_string())));
        }
        HashMap::from([(DEVICE.to_string(), p)])
    }
    #[test]
    fn controllers_first() {
        let p = |n: &str| OwnedObjectPath::try_from(format!("/org/bluez/hci0/{n}")).unwrap();
        let all: Objects = HashMap::from([(p("a"), device("Phone", "phone", false, -30)), (p("b"), device("Pad", "input-gaming", false, -80)), (p("c"), device("", "", false, -20)), (p("d"), device("Near", "audio-card", false, -20))]);
        let names: Vec<String> = devices(&all, "/org/bluez/hci0").into_iter().map(|d| d.name).collect();
        assert_eq!(names, ["Pad", "Near", "Phone"]);
        assert!(devices(&all, "/org/bluez/hci1").is_empty());
    }
    #[test]
    fn kinds() {
        let u = |list: &[&str]| list.iter().map(|x| format!("0000{x}-0000-1000-8000-00805f9b34fb")).collect::<Vec<_>>();
        // An Xbox One controller, a loudspeaker, a car's hands-free set, a keyboard and a mouse with classic Bluetooth
        assert_eq!(Kind::of("Xbox Wireless Controller", "input-gaming", 0x508, 0, &u(&["1124"])), Kind::Controller);
        assert_eq!(Kind::of("[AV] MX-T50", "audio-card", 0x240414, 0, &u(&["110a", "110b"])), Kind::Speaker);
        assert_eq!(Kind::of("WH-1000XM4", "audio-headset", 0x240404, 0, &[]), Kind::Headphones);
        assert_eq!(Kind::of("K380", "", 0x2540, 0, &[]), Kind::Keyboard);
        assert_eq!(Kind::of("MX", "", 0x2580, 0, &[]), Kind::Mouse);
        // Its services can play sound too, and still it is a phone
        assert_eq!(Kind::of("My phone", "phone", 0x5a020c, 0, &u(&["110a", "110b"])), Kind::Phone);
        // Bluetooth LE: only an appearance; and those that say nothing but their name
        assert_eq!(Kind::of("Pad", "", 0, 0x03c4, &[]), Kind::Controller);
        assert_eq!(Kind::of("DualSense Wireless Controller", "", 0, 0, &[]), Kind::Controller);
        assert_eq!(Kind::of("Galaxy Buds2", "", 0, 0, &[]), Kind::Headphones);
        assert_eq!(Kind::of("Thing", "", 0, 0, &u(&["110b"])), Kind::Speaker);
        assert_eq!(Kind::of("[TV] Living room", "video-display", 0x08043c, 0, &u(&["110b"])), Kind::Television);
        assert_eq!(Kind::of("Lamp", "", 0, 0, &[]), Kind::Other);
    }
    #[test]
    fn each_in_its_part() {
        let d = |name: &str, kind, paired| Device { path: name.into(), address: String::new(), name: name.into(), kind, paired, connected: false, signal: None, battery: None };
        let list = [d("Pad", Kind::Controller, true), d("Box", Kind::Speaker, false), d("TV", Kind::Television, false)];
        let labels = |all| device_rows(&list, all, None).iter().map(|r| r["label"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(labels(false), ["Controllers", "Connect Pad", "Forget Pad", "Add a controller", "Speakers and headphones", "Pair Box", "Add a speaker or headphones"]);
        assert_eq!(labels(true)[7..], ["Phones, computers and others", "Pair TV"]);
    }
    #[test]
    fn finds_the_output() {
        let status = " ├─ Sinks:\n │  *   64. alsa_output.pci-0000 [vol: 0.75]\n │      91. bluez_output.AA_BB_CC_DD_EE_FF.1 [vol: 0.50]\n";
        assert_eq!(output(status, "AA:BB:CC:DD:EE:FF").as_deref(), Some("91"));
        assert_eq!(output(status, "AA:BB:CC:DD:EE:00"), None);
    }
    #[test]
    fn refuses_strangers() {
        let a = Agent(Arc::new(Mutex::new("/org/bluez/hci0/a".into())));
        assert!(a.ours(&ObjectPath::try_from("/org/bluez/hci0/a").unwrap()).is_ok());
        assert!(a.ours(&ObjectPath::try_from("/org/bluez/hci0/b").unwrap()).is_err());
    }
}
