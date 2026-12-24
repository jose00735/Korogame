//! Wi-Fi without a desktop, through NetworkManager. Passwords go to it directly and are kept only there.
use korogame_core::sheet::{action, careful, choice, text};
use serde_json::{Value as Json, json};
use std::collections::HashMap;
use std::io;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

const NM: &str = "org.freedesktop.NetworkManager";
const ROOT: &str = "/org/freedesktop/NetworkManager";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const SETTINGS: &str = "org.freedesktop.NetworkManager.Settings";
const PROFILE: &str = "org.freedesktop.NetworkManager.Settings.Connection";
type Profile = HashMap<String, HashMap<String, OwnedValue>>;

fn other(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(e.to_string())
}
/// Names of networks are any bytes: written as numbers in keys.
fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}
fn unhex(t: &str) -> Option<Vec<u8>> {
    (t.is_ascii() && t.len() % 2 == 0 && t.len() <= 64).then(|| (0..t.len()).step_by(2).map(|i| u8::from_str_radix(&t[i..i + 2], 16).ok()).collect())?
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Lock { Open, Password(&'static str), Enhanced, Old, Company }
/// From NetworkManager's flags of an access point.
fn lock(flags: u32, wpa: u32, rsn: u32) -> Lock {
    let all = wpa | rsn;
    if all & 0x100 != 0 {
        Lock::Password("wpa-psk")
    } else if all & 0x400 != 0 {
        Lock::Password("sae")
    } else if all & 0x200 != 0 {
        Lock::Company
    } else if all & 0x1800 != 0 {
        Lock::Enhanced
    } else if flags & 1 != 0 {
        Lock::Old
    } else {
        Lock::Open
    }
}
#[derive(Clone, Debug)]
struct Network { name: Vec<u8>, path: OwnedObjectPath, strength: u8, lock: Lock, active: bool }
/// One entry for each name, the strongest; the one in use first.
fn unite(mut all: Vec<Network>) -> Vec<Network> {
    all.sort_by_key(|n| (!n.active, 255 - n.strength));
    let mut seen = std::collections::HashSet::new();
    all.retain(|n| !n.name.is_empty() && seen.insert(n.name.clone()));
    all
}

#[derive(Default)]
pub struct Wifi {
    bus: Mutex<Option<Connection>>,
    scanned: Mutex<Option<Instant>>,
    /// The name of an invisible network, until its password is there.
    hidden: Mutex<String>,
}
impl Wifi {
    fn bus(&self) -> zbus::Result<Connection> {
        let mut bus = self.bus.lock().unwrap();
        if bus.is_none() {
            *bus = Some(Connection::system()?);
        }
        Ok(bus.clone().unwrap())
    }
    /// Wi-Fi adapters, and the names of wired connections in use.
    fn devices(bus: &Connection) -> zbus::Result<(Vec<OwnedObjectPath>, bool)> {
        let all: Vec<OwnedObjectPath> = Proxy::new(bus, NM, ROOT, NM)?.call("GetDevices", &())?;
        let (mut wifi, mut wired) = (vec![], false);
        for p in all {
            let d = Proxy::new(bus, NM, &p, DEVICE)?;
            match d.get_property::<u32>("DeviceType")? {
                2 => wifi.push(p.clone()),
                1 => wired |= d.get_property::<u32>("State")? == 100,
                _ => {}
            }
        }
        Ok((wifi, wired))
    }
    fn networks(bus: &Connection, device: &OwnedObjectPath) -> zbus::Result<Vec<Network>> {
        let w = Proxy::new(bus, NM, device, WIRELESS)?;
        let now: OwnedObjectPath = w.get_property("ActiveAccessPoint")?;
        let list: Vec<OwnedObjectPath> = w.call("GetAllAccessPoints", &())?;
        let read = |p: &OwnedObjectPath| -> zbus::Result<Network> {
            let a = Proxy::new(bus, NM, p, "org.freedesktop.NetworkManager.AccessPoint")?;
            Ok(Network { name: a.get_property("Ssid")?, path: p.clone(), strength: a.get_property("Strength")?, active: *p == now,
                lock: lock(a.get_property("Flags")?, a.get_property("WpaFlags")?, a.get_property("RsnFlags")?) })
        };
        // One can disappear while it is read.
        Ok(unite(list.iter().filter_map(|p| read(p).ok()).collect()))
    }
    /// Networks that NetworkManager remembers.
    fn known(bus: &Connection) -> zbus::Result<Vec<(Vec<u8>, OwnedObjectPath)>> {
        let list: Vec<OwnedObjectPath> = Proxy::new(bus, NM, "/org/freedesktop/NetworkManager/Settings", SETTINGS)?.call("ListConnections", &())?;
        Ok(list.into_iter().filter_map(|p| {
            let c: Profile = Proxy::new(bus, NM, &p, PROFILE).ok()?.call("GetSettings", &()).ok()?;
            let name = Vec::<u8>::try_from(c.get("802-11-wireless")?.get("ssid")?.try_clone().ok()?).ok()?;
            Some((name, p))
        }).collect())
    }

    pub fn sheet(&self) -> Json {
        self.read().unwrap_or_else(|e| {
            eprintln!("wifi: {e}");
            json!({ "title": "Wi-Fi", "lines": ["NetworkManager is not running, so Korogame cannot change the network"], "rows": [action("service", "Start it", "")], "live": true })
        })
    }
    fn read(&self) -> zbus::Result<Json> {
        let bus = self.bus()?;
        let (devices, wired) = Self::devices(&bus)?;
        let on: bool = Proxy::new(&bus, NM, ROOT, NM)?.get_property("WirelessEnabled")?;
        let mut lines: Vec<String> = if wired { vec!["Connected by cable".into()] } else { vec![] };
        let Some(device) = devices.first() else {
            lines.push("This computer has no Wi-Fi adapter".into());
            return Ok(json!({ "title": "Wi-Fi", "lines": lines, "rows": [], "live": true }));
        };
        let mut rows = vec![choice("power", "Wi-Fi", if on { "1" } else { "0" }, &[("1", "On"), ("0", "Off")], "")];
        if on {
            let old = self.scanned.lock().unwrap().is_none_or(|s| s.elapsed() > Duration::from_secs(12));
            if old {
                *self.scanned.lock().unwrap() = Some(Instant::now());
                // Refused shortly after another search: the list is new then anyway.
                let _: zbus::Result<()> = Proxy::new(&bus, NM, device, WIRELESS)?.call("RequestScan", &(HashMap::<&str, Value>::new()));
            }
            let known = Self::known(&bus)?;
            let networks = Self::networks(&bus, device)?;
            match networks.iter().find(|n| n.active) {
                Some(n) => lines.push(format!("Connected to {}", String::from_utf8_lossy(&n.name))),
                None => lines.push("Not connected to any Wi-Fi network".into()),
            }
            for n in &networks {
                let (name, id) = (String::from_utf8_lossy(&n.name).into_owned(), hex(&n.name));
                let signal = format!("Signal {}%", n.strength);
                let mut row = match n.lock {
                    _ if n.active => action("leave", &name, "Disconnects from this network"),
                    _ if known.iter().any(|k| k.0 == n.name) => action(&format!("join:{id}"), &name, "Known: connects without asking"),
                    Lock::Password(_) => text(&format!("join:{id}"), &name, "", "Needs its password"),
                    Lock::Open | Lock::Enhanced => action(&format!("join:{id}"), &name, "Open: everybody near can use it"),
                    Lock::Old => action("no:old", &name, "Its protection (WEP) is outdated and not supported"),
                    Lock::Company => action("no:company", &name, "Asks for a user name: such networks have to be set up outside Korogame"),
                };
                row["shown"] = json!(if n.active { format!("Connected  ·  {signal}") } else { signal });
                row["secret"] = json!(true);
                rows.push(row);
                if known.iter().any(|k| k.0 == n.name) {
                    rows.push(careful(&format!("forget:{id}"), &format!("Forget {name}"), "Its password is deleted"));
                }
            }
            let hidden = self.hidden.lock().unwrap().clone();
            if hidden.is_empty() {
                rows.push(text("hidden", "Invisible network", "", "Write its exact name"));
            } else {
                let mut row = text(&format!("hidden:{}", hex(hidden.as_bytes())), &format!("Password of {hidden}"), "", "Empty when it has none");
                row["secret"] = json!(true);
                rows.push(row);
            }
        } else {
            lines.push("Wi-Fi is switched off".into());
        }
        Ok(json!({ "title": "Wi-Fi", "lines": lines, "rows": rows, "live": true }))
    }

    pub fn set(&self, key: &str, value: &str) -> io::Result<String> {
        if key == "service" {
            let done = std::process::Command::new("systemctl").args(["--no-ask-password", "start", "NetworkManager.service"]).status()?;
            return if done.success() { Ok("Started".into()) } else { Err(other("it could not be started. In a terminal: sudo systemctl enable --now NetworkManager")) };
        }
        let bus = self.bus().map_err(other)?;
        let nm = Proxy::new(&bus, NM, ROOT, NM).map_err(other)?;
        let device = Self::devices(&bus).map_err(other)?.0.into_iter().next().ok_or_else(|| other("this computer has no Wi-Fi adapter"))?;
        let (what, id) = key.split_once(':').unwrap_or((key, ""));
        let name = unhex(id).ok_or_else(|| other("unknown network"))?;
        let shown = String::from_utf8_lossy(&name).into_owned();
        match what {
            "power" => nm.set_property("WirelessEnabled", value == "1").map_err(other).map(|()| if value == "1" { "Wi-Fi is on: searching" } else { "Wi-Fi is off" }.into()),
            "leave" => Proxy::new(&bus, NM, &device, DEVICE).and_then(|d| d.call::<_, _, ()>("Disconnect", &())).map_err(other).map(|()| "Disconnected".into()),
            "no" => Err(other(if id == "old" { "WEP is not supported" } else { "networks with a user name are not supported" })),
            "hidden" if name.is_empty() => {
                *self.hidden.lock().unwrap() = value.trim().chars().take(32).collect();
                Ok(if value.trim().is_empty() { "" } else { "Now its password, in the last line" }.into())
            }
            "forget" => {
                for (_, p) in Self::known(&bus).map_err(other)?.into_iter().filter(|k| k.0 == name) {
                    Proxy::new(&bus, NM, &p, PROFILE).and_then(|c| c.call::<_, _, ()>("Delete", &())).map_err(other)?;
                }
                Ok(format!("{shown} is forgotten"))
            }
            "join" | "hidden" => {
                let hidden = what == "hidden";
                self.hidden.lock().unwrap().clear();
                let known = Self::known(&bus).map_err(other)?.into_iter().find(|k| k.0 == name);
                let network = Self::networks(&bus, &device).map_err(other)?.into_iter().find(|n| n.name == name);
                let mut new = None;
                if let (Some((_, p)), true) = (&known, value.is_empty()) {
                    nm.call::<_, _, OwnedObjectPath>("ActivateConnection", &(p, &device, ObjectPath::from_static_str_unchecked("/"))).map_err(other)?;
                } else {
                    let key_kind = match (&network, hidden) {
                        (_, true) => (!value.is_empty()).then_some("wpa-psk"),
                        (Some(n), _) => match n.lock { Lock::Password(k) => Some(k), Lock::Enhanced => Some("owe"), _ => None },
                        _ => return Err(other(format!("{shown} is out of reach"))),
                    };
                    if key_kind == Some("wpa-psk") && !(8..=64).contains(&value.len()) || key_kind == Some("sae") && value.is_empty() {
                        return Err(other("a Wi-Fi password has at least 8 characters"));
                    }
                    let mut c: HashMap<&str, HashMap<&str, Value>> = HashMap::from([
                        ("connection", HashMap::from([("id", Value::from(shown.as_str())), ("type", Value::from("802-11-wireless"))])),
                        ("802-11-wireless", HashMap::from([("ssid", Value::from(name.clone())), ("hidden", Value::from(hidden))])),
                    ]);
                    if let Some(k) = key_kind {
                        let mut s = HashMap::from([("key-mgmt", Value::from(k))]);
                        if k != "owe" {
                            s.insert("psk", Value::from(value));
                        }
                        c.insert("802-11-wireless-security", s);
                    }
                    let ap = network.map(|n| n.path.into_inner()).unwrap_or(ObjectPath::from_static_str_unchecked("/"));
                    let (profile, _): (OwnedObjectPath, OwnedObjectPath) = nm.call("AddAndActivateConnection", &(c, &device, ap)).map_err(other)?;
                    new = Some(profile);
                }
                let r = Self::wait(&bus, &device);
                if let (Err(_), Some(p)) = (&r, new) {
                    // A wrong password must not stay behind.
                    let _ = Proxy::new(&bus, NM, &p, PROFILE).and_then(|c| c.call::<_, _, ()>("Delete", &()));
                }
                r.map(|()| format!("Connected to {shown}"))
            }
            _ => Err(other("unknown action")),
        }
    }
    fn wait(bus: &Connection, device: &OwnedObjectPath) -> io::Result<()> {
        let builder = zbus::blocking::proxy::Builder::<Proxy>::new(bus).destination(NM).and_then(|b| b.path(device.clone())).and_then(|b| b.interface(DEVICE));
        // Asked anew each time: the state changes several times in a second.
        let d = builder.and_then(|b| b.cache_properties(zbus::proxy::CacheProperties::No).build()).map_err(other)?;
        let begin = Instant::now();
        let mut started = false;
        while begin.elapsed() < Duration::from_secs(50) {
            let (state, reason): (u32, u32) = d.get_property("StateReason").map_err(other)?;
            // The old connection ends first; its state does not count.
            started |= (40..100).contains(&state) || begin.elapsed() > Duration::from_secs(4);
            match state {
                100 if started => return Ok(()),
                // 7: no password that works. 8, 9, 10: the network ended the talk.
                120 | 60 if started && begin.elapsed() > Duration::from_secs(1) => match reason {
                    53 => return Err(other("this network is out of reach")),
                    _ if state == 120 || reason == 7 || reason == 8 => return Err(other("the connection failed. Is the password right?")),
                    _ => {}
                },
                _ => {}
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        Err(other("the network did not answer in time"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn understands_networks() {
        assert_eq!(lock(1, 0, 0x188), Lock::Password("wpa-psk"));
        assert_eq!(lock(1, 0, 0x588), Lock::Password("wpa-psk")); // both kinds: the older one works with all
        assert_eq!(lock(1, 0, 0x488), Lock::Password("sae"));
        assert_eq!(lock(1, 0, 0x288), Lock::Company);
        assert_eq!(lock(1, 0, 0), Lock::Old);
        assert_eq!(lock(0, 0, 0), Lock::Open);
        assert_eq!(unhex(&hex("Café".as_bytes())).unwrap(), "Café".as_bytes());
        assert_eq!(unhex("zz"), None);
        let n = |name: &str, strength, active| Network { name: name.into(), path: OwnedObjectPath::try_from("/a").unwrap(), strength, lock: Lock::Open, active };
        let u = unite(vec![n("a", 40, false), n("a", 80, false), n("b", 20, true), n("", 99, false)]);
        assert_eq!(u.iter().map(|n| (n.name[0], n.strength)).collect::<Vec<_>>(), [(b'b', 20), (b'a', 80)]);
    }
}
