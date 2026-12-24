//! Bluetooth without a desktop: finds, pairs, connects and forgets controllers through BlueZ, Linux' Bluetooth service.
use korogame_core::sheet::{action, careful, choice};
use serde_json::{Value as Json, json};
use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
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
    /// Connect the first new controller that the search finds.
    any: AtomicBool,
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
    icon: String,
    paired: bool,
    connected: bool,
    signal: Option<i16>,
    battery: Option<u8>,
}
fn text(p: &Props, k: &str) -> String {
    p.get(k).and_then(|v| <&str>::try_from(v).ok()).unwrap_or("").to_string()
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
        let d = Device {
            path: path.to_string(), address: text(p, "Address"), icon: text(p, "Icon"), paired: yes(p, "Paired"), connected: yes(p, "Connected"),
            signal: p.get("RSSI").and_then(|v| i16::try_from(v).ok()),
            battery: i.get("org.bluez.Battery1").and_then(|b| u8::try_from(b.get("Percentage")?).ok()),
            name: if name.is_empty() { text(p, "Alias") } else { name.clone() },
        };
        (d.paired || !name.is_empty()).then_some(d)
    }).collect();
    out.sort_by_key(|d| (d.icon != "input-gaming", !d.connected, -(d.signal.unwrap_or(-200) as i32), d.name.clone()));
    out
}
fn kind(icon: &str) -> &'static str {
    match icon {
        "input-gaming" => "Controller",
        "input-keyboard" => "Keyboard",
        "input-mouse" => "Mouse",
        i if i.starts_with("audio") => "Sound",
        "phone" => "Phone",
        "computer" => "Computer",
        _ => "Other device",
    }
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
        for d in list.iter().filter(|d| d.paired) {
            let state = match (d.connected, d.battery) { (true, Some(b)) => format!("Connected, battery {b}%"), (true, None) => "Connected".into(), _ => "Not connected".into() };
            let (key, word) = if d.connected { ("off", "Disconnect") } else { ("on", "Connect") };
            rows.push(action(&format!("{key}:{}", d.path), &format!("{word} {}", d.name), &format!("{}. {state}", kind(&d.icon))));
            rows.push(careful(&format!("forget:{}", d.path), &format!("Forget {}", d.name), "It has to be paired again afterwards"));
        }
        for d in list.iter().filter(|d| !d.paired) {
            rows.push(action(&format!("pair:{}", d.path), &format!("Pair {}", d.name), &format!("{}. New", kind(&d.icon))));
        }
        let searching = self.0.searching.load(Ordering::Relaxed);
        let any = searching && self.0.any.load(Ordering::Relaxed);
        rows.insert(1, action("any", if any { "Waiting for a controller" } else { "Add a controller" }, "Connects the first new controller that is in pairing mode"));
        rows.insert(2, action("search", if searching && !any { "Searching" } else { "Search for all devices" }, "For half a minute, or until you leave this menu"));
        rows.push(careful("repair", "Repair Bluetooth", "For when nothing connects any more: starts the adapter and Bluetooth again"));
        let news = Some(self.0.news.lock().unwrap().clone()).filter(|n| !n.is_empty());
        if !searching {
            return show(news.into_iter().chain(["Known controllers connect by themselves when you switch them on".into(), "For a new one, choose Add a controller".into()]).collect(), rows);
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
                    if me.0.any.load(Ordering::Relaxed) {
                        let new = devices(&Self::objects(&bus)?, &adapter).into_iter().find(|d| d.icon == "input-gaming" && !d.paired && d.signal.is_some());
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
        if key == "search" || key == "any" {
            self.0.news.lock().unwrap().clear();
            self.0.any.store(key == "any", Ordering::Relaxed);
            *self.0.looked.lock().unwrap() = Some(Instant::now());
            *self.0.until.lock().unwrap() = Some(Instant::now() + Duration::from_secs(if key == "any" { 60 } else { 30 }));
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
        if d.icon == "input-gaming" && !d.address.is_empty() {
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
    fn refuses_strangers() {
        let a = Agent(Arc::new(Mutex::new("/org/bluez/hci0/a".into())));
        assert!(a.ours(&ObjectPath::try_from("/org/bluez/hci0/a").unwrap()).is_ok());
        assert!(a.ours(&ObjectPath::try_from("/org/bluez/hci0/b").unwrap()).is_err());
    }
}
