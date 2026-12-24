//! The menu "Vibration": whether controllers rumble when they connect, and which of them rumble in games.
use crate::pad::Pads;
use korogame_core::{sheet::choice, store::Store};
use serde_json::{Value, json};
use std::{io, path::Path, time::Duration};
use zbus::{blocking::{Connection, Proxy}, zvariant::OwnedObjectPath};

/// Rumbling at the connection is a setting of the driver for Xbox controllers, xpadneo, for all of them.
/// None: this driver is not there, and no other one does that.
fn welcome(root: &Path) -> Option<bool> {
    let read = |p: &str| std::fs::read_to_string(root.join(p)).ok();
    // The driver is only loaded once a controller was there. Until then its settings file counts.
    if let Some(now) = read("sys/module/hid_xpadneo/parameters/ff_connect_notify") {
        return Some(now.trim() != "N");
    }
    root.join("usr/lib/modprobe.d/xpadneo.conf").exists().then(|| read("etc/modprobe.d/korogame-rumble.conf").is_none())
}
/// Drivers belong to the system. Two services that do nothing else change this one, without a password.
fn set_welcome(on: bool) -> io::Result<()> {
    let unit = format!("korogame-rumble@{}.service", if on { "on" } else { "off" });
    let start = || -> zbus::Result<OwnedObjectPath> {
        let bus = Connection::system()?;
        Proxy::new(&bus, "org.freedesktop.systemd1", "/org/freedesktop/systemd1", "org.freedesktop.systemd1.Manager")?.call("StartUnit", &(&unit, "replace"))
    };
    start().map_err(|e| {
        eprintln!("{unit}: {e}");
        io::Error::other("Korogame may not change this yet. Once, in a terminal: korogame-build bluetooth")
    })?;
    for _ in 0..30 {
        if welcome(Path::new("/")) == Some(on) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(io::Error::other("The driver of the controllers did not take this setting"))
}

const ON_OFF: [(&str, &str); 2] = [("1", "On"), ("0", "Off")];

pub fn sheet(pads: &Pads) -> Value {
    let list = pads.list()["pads"].as_array().cloned().unwrap_or_default();
    let mut rows = vec![];
    if let Some(on) = welcome(Path::new("/")) {
        rows.push(choice("welcome", "Vibrate when a controller connects", if on { "1" } else { "0" }, &ON_OFF, "For all Xbox controllers over Bluetooth"));
    }
    for p in list.iter().filter(|p| p["rumble"] == true) {
        rows.push(choice(&format!("pad:{}", p["address"].as_str().unwrap_or("")), &format!("Player {}: {}", p["player"], p["name"].as_str().unwrap_or("")),
            if p["quiet"] == true { "0" } else { "1" }, &ON_OFF, "Vibration in games. Korogame remembers it for this controller"));
    }
    let line = match list.iter().filter(|p| p["rumble"] == true).count() {
        0 if list.is_empty() => "Controllers appear here when they are connected",
        0 => "The connected controllers cannot vibrate",
        _ => "Each controller keeps its own setting, whichever player has it",
    };
    json!({ "title": "Vibration", "lines": [line], "rows": rows, "live": true })
}
pub fn set(store: &Store, pads: &Pads, key: &str, value: &str) -> io::Result<String> {
    let on = value == "1";
    if key == "welcome" {
        set_welcome(on)?;
        return Ok(if on { "Controllers vibrate when they connect" } else { "Controllers connect without vibrating" }.into());
    }
    let address = key.strip_prefix("pad:").filter(|a| !a.is_empty()).ok_or_else(|| io::Error::other("this controller is not there any more"))?;
    let mut ui = store.ui();
    ui.no_rumble.retain(|a| a != address);
    if !on {
        ui.no_rumble.push(address.into());
    }
    store.save_ui(&ui)?;
    pads.quiet(ui.no_rumble);
    Ok(if on { "This controller vibrates" } else { "This controller does not vibrate" }.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn welcome_where_it_is() {
        let d = std::env::temp_dir().join(format!("korogame-vibration-{}", std::process::id()));
        let put = |p: &str, t: &str| {
            let p = d.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        };
        assert_eq!(welcome(&d), None);
        put("usr/lib/modprobe.d/xpadneo.conf", "");
        assert_eq!(welcome(&d), Some(true));
        put("etc/modprobe.d/korogame-rumble.conf", "options hid_xpadneo ff_connect_notify=0\n");
        assert_eq!(welcome(&d), Some(false));
        put("sys/module/hid_xpadneo/parameters/ff_connect_notify", "Y\n"); // what the driver does counts
        assert_eq!(welcome(&d), Some(true));
        put("sys/module/hid_xpadneo/parameters/ff_connect_notify", "N\n");
        assert_eq!(welcome(&d), Some(false));
        std::fs::remove_dir_all(d).unwrap();
    }
}
