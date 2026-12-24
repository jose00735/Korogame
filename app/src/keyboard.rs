//! The keyboard as a controller for the console games: which key is which button for each console, and its lights.
//! What is pressed goes into the player's virtual controller, so every emulator takes it without settings of its own.
use crate::lights::{self, Glow, Key, Scene};
use crate::pad::Pads;
use korogame_core::{Platform, store::{Keyboard as Saved, Store}};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::sync::Mutex;

/// Buttons, in the order in which they are asked for: the place on an Xbox controller, see `pad::press`.
/// Every console names and colours them its own way.
struct Control { id: &'static str, label: &'static str, color: lights::Rgb, breathes: bool }
const fn c(id: &'static str, label: &'static str, color: lights::Rgb, breathes: bool) -> Control {
    Control { id, label, color, breathes }
}
const WHITE: lights::Rgb = [210, 210, 210];
const fn playstation(cross: lights::Rgb, square: lights::Rgb, left: lights::Rgb, right: lights::Rgb, stick: lights::Rgb) -> [Control; 24] {
    [
        c("a", "Cross", cross, false), c("b", "Circle", [255, 25, 25], false), c("x", "Square", square, false), c("y", "Triangle", [0, 220, 110], false),
        c("lsu", "Left stick up", stick, true), c("lsd", "Left stick down", stick, true), c("lsl", "Left stick left", stick, true), c("lsr", "Left stick right", stick, true),
        c("up", "Up", WHITE, false), c("down", "Down", WHITE, false), c("left", "Left", WHITE, false), c("right", "Right", WHITE, false),
        c("rsu", "Right stick up", right, false), c("rsd", "Right stick down", right, false), c("rsl", "Right stick left", right, false), c("rsr", "Right stick right", right, false),
        c("lb", "L1", left, false), c("rb", "R1", left, false), c("lt", "L2", left, false), c("rt", "R2", left, false), c("ls", "L3", stick, false), c("rs", "R3", right, false),
        c("start", "START", [255, 255, 255], true), c("back", "SELECT", [120, 120, 120], false),
    ]
}
/// The four colours of the first PlayStation's sign.
const PS1: [Control; 24] = playstation([50, 100, 255], [255, 70, 170], [255, 170, 0], [255, 40, 20], [0, 170, 150]);
/// The blue towers of its start.
const PS2: [Control; 24] = playstation([40, 90, 255], [255, 60, 190], [110, 40, 255], [0, 170, 255], [0, 40, 255]);
/// Black and silver.
const PS3: [Control; 24] = playstation([70, 120, 255], [255, 90, 180], [150, 170, 200], [90, 130, 190], [190, 215, 255]);
const YELLOW: lights::Rgb = [255, 190, 0];
const N64: [Control; 18] = [
    c("a", "A", [0, 60, 255], true), c("x", "B", [0, 200, 40], false),
    c("lsu", "Stick up", [255, 40, 0], true), c("lsd", "Stick down", [255, 40, 0], true), c("lsl", "Stick left", [255, 40, 0], true), c("lsr", "Stick right", [255, 40, 0], true),
    c("lt", "Z", [150, 150, 170], false), c("lb", "L", [150, 150, 170], false), c("rb", "R", [150, 150, 170], false),
    c("rsu", "C up", YELLOW, false), c("rsd", "C down", YELLOW, false), c("rsl", "C left", YELLOW, false), c("rsr", "C right", YELLOW, false),
    c("up", "Up", WHITE, false), c("down", "Down", WHITE, false), c("left", "Left", WHITE, false), c("right", "Right", WHITE, false),
    c("start", "START", [255, 0, 0], true),
];
/// The blue and the red Joy-Con. A and B are the other way round than on an Xbox controller.
const BLUE: lights::Rgb = [0, 170, 255];
const RED: lights::Rgb = [255, 45, 35];
const SWITCH: [Control; 24] = [
    c("b", "A", RED, false), c("a", "B", RED, false), c("y", "X", RED, false), c("x", "Y", RED, false),
    c("lsu", "Left stick up", BLUE, true), c("lsd", "Left stick down", BLUE, true), c("lsl", "Left stick left", BLUE, true), c("lsr", "Left stick right", BLUE, true),
    c("up", "Up", BLUE, false), c("down", "Down", BLUE, false), c("left", "Left", BLUE, false), c("right", "Right", BLUE, false),
    c("rsu", "Right stick up", RED, true), c("rsd", "Right stick down", RED, true), c("rsl", "Right stick left", RED, true), c("rsr", "Right stick right", RED, true),
    c("lb", "L", BLUE, false), c("rb", "R", RED, false), c("lt", "ZL", BLUE, false), c("rt", "ZR", RED, false), c("ls", "Left stick click", BLUE, false), c("rs", "Right stick click", RED, false),
    c("start", "+", WHITE, true), c("back", "−", WHITE, false),
];
fn controls(p: Platform) -> &'static [Control] {
    match p { Platform::Pc => &[], Platform::Ps1 => &PS1, Platform::Ps2 => &PS2, Platform::Ps3 => &PS3, Platform::N64 => &N64, Platform::Switch => &SWITCH }
}
/// Left hand on WASD, right hand on IJKL, which lie like the four buttons.
const START: [(&str, &str); 24] = [
    ("a", "KeyK"), ("b", "KeyL"), ("x", "KeyJ"), ("y", "KeyI"), ("lsu", "KeyW"), ("lsd", "KeyS"), ("lsl", "KeyA"), ("lsr", "KeyD"),
    ("up", "ArrowUp"), ("down", "ArrowDown"), ("left", "ArrowLeft"), ("right", "ArrowRight"), ("rsu", "KeyT"), ("rsd", "KeyG"), ("rsl", "KeyF"), ("rsr", "KeyH"),
    ("lb", "KeyQ"), ("rb", "KeyE"), ("lt", "Digit1"), ("rt", "Digit3"), ("ls", "KeyX"), ("rs", "KeyB"), ("start", "Enter"), ("back", "Backspace"),
];
const PRESETS: [(&str, &str); 4] = [("colors", "Console colours"), ("tide", "Tide"), ("spark", "Sparks"), ("off", "Off")];

type Keys = BTreeMap<String, String>;
/// Button to key. Buttons without a key are missing.
fn keys(s: &Saved, p: Platform) -> Keys {
    let own = s.keys.get(p.key());
    controls(p).iter().filter_map(|c| {
        let key = match own { Some(k) => k.get(c.id).cloned(), None => START.iter().find(|s| s.0 == c.id).map(|s| s.1.to_string()) };
        Some((c.id.to_string(), key.filter(|k| !k.is_empty())?))
    }).collect()
}
fn scene(s: &Saved, p: Platform) -> Option<Scene> {
    let preset = preset(s);
    let keys = keys(s, p);
    (preset != "off").then(|| Scene {
        preset: preset.into(),
        keys: controls(p).iter().filter_map(|c| Some(Key { led: lights::led(keys.get(c.id)?)?, color: c.color, breathes: c.breathes })).collect(),
    })
}
fn preset(s: &Saved) -> &'static str {
    PRESETS.iter().find(|p| Some(p.0) == s.lights.as_deref()).unwrap_or(&PRESETS[0]).0
}

#[derive(Default)]
struct Now {
    /// The console whose game has the screen.
    game: Option<Platform>,
    /// The console whose keys the menu shows.
    menu: Option<Platform>,
    /// Key to button, for that game.
    map: BTreeMap<String, String>,
    down: BTreeSet<String>,
}
pub struct Keyboard { store: Store, pads: Pads, glow: Glow, now: Mutex<Now> }

impl Keyboard {
    pub fn new(store: Store, pads: Pads) -> Keyboard {
        let ui = store.ui();
        pads.remember(ui.seats);
        let _ = pads.seat_keyboard(ui.keyboard.player.as_deref().unwrap_or("with"));
        Keyboard { store, pads, glow: if std::env::var_os("KOROGAME_PADS").is_some() { Glow::default() } else { Glow::start() }, now: Mutex::default() }
    }
    /// The console game that has the screen, or none. Called all the time.
    pub fn game(&self, p: Option<Platform>) {
        let mut now = self.now.lock().unwrap();
        if now.game == p {
            return;
        }
        now.game = p;
        now.down.clear();
        now.map = p.map(|p| keys(&self.store.ui().keyboard, p).into_iter().map(|(b, k)| (k, b)).collect()).unwrap_or_default();
        self.pads.keys(&now.down);
        self.light(&now);
    }
    fn light(&self, now: &Now) {
        let saved = self.store.ui().keyboard;
        let on = now.menu.or(now.game.filter(|_| saved.player.as_deref() != Some("off")));
        self.glow.show(on.and_then(|p| scene(&saved, p)));
    }
    /// A key while a console game has the screen. False: Korogame cannot make controllers, so the emulator has to
    /// understand the key itself.
    pub fn key(&self, code: &str, down: bool) -> bool {
        if !self.pads.virtual_ones() {
            return false;
        }
        let mut now = self.now.lock().unwrap();
        if let Some(b) = now.map.get(code).cloned() {
            if down { now.down.insert(b) } else { now.down.remove(&b) };
            self.pads.keys(&now.down);
            if let (true, Some(l)) = (down, lights::led(code)) {
                self.glow.pressed(l);
            }
        }
        true
    }
    pub fn leave(&self) {
        self.glow.end();
    }

    /// Everything the menu shows: ui/keys.js.
    fn view(&self, p: Platform, note: &str) -> Value {
        let saved = self.store.ui().keyboard;
        let (keys, (on, why)) = (keys(&saved, p), self.glow.state());
        let list: Vec<Value> = controls(p).iter().map(|c| json!({ "id": c.id, "label": c.label, "color": c.color, "breathes": c.breathes, "key": keys.get(c.id) })).collect();
        json!({
            "platform": p, "controls": list, "note": note, "own": saved.keys.contains_key(p.key()),
            "lights": preset(&saved), "presets": PRESETS, "glows": on, "why": why, "player": self.pads.keyboard_player(), "players": crate::pad::KEYBOARD_PLAYERS,
            "rows": lights::GRID.map(|r| r.iter().filter_map(|l| lights::CODES.get(*l)).copied().collect::<Vec<_>>()),
        })
    }
    pub fn answer(&self, what: &str, platform: &str, button: &str, value: &str) -> io::Result<Value> {
        if what == "hide" {
            let mut now = self.now.lock().unwrap();
            now.menu = None;
            self.light(&now);
            return Ok(json!({}));
        }
        let p = Platform::from_key(platform).filter(|p| *p != Platform::Pc).ok_or_else(|| io::Error::other("unknown console"))?;
        let mut ui = self.store.ui();
        let mut note = String::new();
        let known = |b: &str| controls(p).iter().find(|c| c.id == b);
        match what {
            "show" => {}
            "press" => {
                if let Some(l) = lights::led(value) {
                    self.glow.pressed(l);
                }
                return Ok(json!({}));
            }
            "key" => {
                let c = known(button).ok_or_else(|| io::Error::other("unknown button"))?;
                if ["Escape", "SuperLeft", "SuperRight", "MetaLeft", "MetaRight", "Unidentified", "F11"].contains(&value) {
                    return Err(io::Error::other("This key belongs to Korogame or the desktop. Choose another one"));
                }
                let mut now = keys(&ui.keyboard, p);
                let other = now.iter().find(|(b, k)| *b != c.id && !value.is_empty() && *k == value).map(|(b, _)| b.clone());
                if let Some(b) = other {
                    now.remove(&b);
                    note = format!("This key was {}, which has none now", known(&b).map_or("", |c| c.label));
                }
                if value.is_empty() { now.remove(c.id) } else { now.insert(c.id.into(), value.into()) };
                ui.keyboard.keys.insert(p.key().into(), now);
            }
            "reset" => {
                ui.keyboard.keys.remove(p.key());
                note = "The keys are as they were at the start".into();
            }
            "all" => {
                let mine = keys(&ui.keyboard, p);
                for q in Platform::ALL.into_iter().filter(|q| *q != Platform::Pc && *q != p) {
                    // By the place on the controller. Buttons that this console does not have keep their key if it is free.
                    let old = keys(&ui.keyboard, q);
                    let new = controls(q).iter().filter_map(|c| match known(c.id) {
                        Some(_) => mine.get(c.id).cloned(),
                        None => old.get(c.id).filter(|k| !mine.values().any(|m| m == *k)).cloned(),
                    }.map(|k| (c.id.to_string(), k))).collect();
                    ui.keyboard.keys.insert(q.key().into(), new);
                }
                note = "All consoles have these keys now".into();
            }
            "lights" => ui.keyboard.lights = PRESETS.iter().find(|p| p.0 == value).map(|p| p.0.into()),
            "player" => {
                self.pads.seat_keyboard(value)?;
                (ui.keyboard.player, ui.seats) = (Some(self.pads.keyboard_player()), self.pads.seats());
            }
            _ => return Err(io::Error::other("unknown command")),
        }
        if what != "show" {
            self.store.save_ui(&ui)?;
        }
        let mut now = self.now.lock().unwrap();
        now.menu = Some(p);
        self.light(&now);
        drop(now);
        Ok(self.view(p, &note))
    }
    /// After a change in the menu "Controllers".
    pub fn save_seats(&self) -> io::Result<()> {
        let mut ui = self.store.ui();
        (ui.keyboard.player, ui.seats) = (Some(self.pads.keyboard_player()), self.pads.seats());
        self.store.save_ui(&ui)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const CONSOLES: [Platform; 5] = [Platform::Ps1, Platform::Ps2, Platform::Ps3, Platform::N64, Platform::Switch];
    #[test]
    fn every_button_has_its_own_key() {
        for p in CONSOLES {
            let k = keys(&Saved::default(), p);
            assert_eq!(k.len(), controls(p).len());
            assert_eq!(k.values().collect::<BTreeSet<_>>().len(), k.len());
            assert!(k.values().all(|c| lights::led(c).is_some()));
            assert!(controls(p).iter().all(|c| crate::pad::press(c.id).is_some()));
            assert!(controls(p).iter().any(|c| c.breathes) && controls(p).iter().any(|c| !c.breathes));
            assert_eq!(scene(&Saved::default(), p).unwrap().keys.len(), k.len());
        }
    }
    #[test]
    fn settings_of_keys() {
        let dir = std::env::temp_dir().join(format!("korogame-keys-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store { fs: dir.clone(), data: dir.clone() };
        // No thread for the lights: tests never touch the real keyboard.
        let k = Keyboard { store: Store { fs: dir.clone(), data: dir.clone() }, pads: Pads::silent(), glow: Glow::default(), now: Mutex::default() };
        let key = |v: &Value, b: &str| v["controls"].as_array().unwrap().iter().find(|c| c["id"] == b).unwrap()["key"].clone();
        let v = k.answer("key", "ps2", "a", "Space").unwrap();
        assert_eq!(key(&v, "a"), "Space");
        let v = k.answer("key", "ps2", "b", "Space").unwrap(); // a key has one button
        assert_eq!((key(&v, "a"), key(&v, "b")), (Value::Null, json!("Space")));
        assert_eq!(v["note"], "This key was Cross, which has none now");
        assert_eq!(key(&k.answer("show", "ps1", "", "").unwrap(), "b"), "KeyL"); // each console its own
        assert!(k.answer("key", "ps2", "a", "Escape").is_err());
        k.answer("all", "ps2", "", "").unwrap();
        assert_eq!(key(&k.answer("show", "switch", "", "").unwrap(), "b"), "Space");
        assert_eq!(key(&k.answer("reset", "ps2", "", "").unwrap(), "b"), "KeyL");
        assert_eq!(k.answer("lights", "ps2", "", "tide").unwrap()["lights"], "tide");
        assert_eq!(k.answer("player", "ps2", "", "2").unwrap()["player"], "2");
        assert_eq!(store.ui().keyboard.player.as_deref(), Some("2"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
