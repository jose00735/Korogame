//! Answers the interface: its own files, covers, the library and starting games.
use crate::{Event, HOME, bluetooth::Bluetooth, desktop, keyboard::Keyboard, music::{self, Music}, pad::Pads, skins, sound, vibration, wifi::Wifi, builder::Builder, display::Formats, session::Session};
use http::{HeaderMap, HeaderValue, StatusCode, header::CONTENT_TYPE};
use korogame_core::{Game, Platform, console, online, run, saves, sheet, steam, store::Store, ubisoft};
use serde_json::{Value, json};
use servo::{WebResourceLoad, WebResourceResponse};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Condvar, Mutex, atomic::{AtomicBool, Ordering}};
use winit::event_loop::EventLoopProxy;

pub struct Reply {
    status: StatusCode,
    kind: &'static str,
    body: Vec<u8>,
}
impl Reply {
    fn ok(kind: &'static str, body: impl Into<Vec<u8>>) -> Reply {
        Reply { status: StatusCode::OK, kind, body: body.into() }
    }
    fn error(status: StatusCode, text: impl ToString) -> Reply {
        Reply { status, kind: "text/plain; charset=utf-8", body: text.to_string().into_bytes() }
    }
    fn json(r: io::Result<Value>) -> Reply {
        match r {
            Ok(v) => Reply::ok("application/json", v.to_string()),
            Err(e) => Reply::error(StatusCode::INTERNAL_SERVER_ERROR, e),
        }
    }
}

pub struct Api {
    pub pads: Pads,
    shared: Arc<Shared>,
    waiting: RefCell<HashMap<u64, WebResourceLoad>>,
    next: Cell<u64>,
}

/// A console game that has its emulator.
#[derive(Clone)]
struct Running {
    id: String,
    title: String,
    platform: Platform,
    pid: u32,
}
/// What the answering threads need.
struct Shared {
    store: Store,
    pads: Pads,
    keyboard: Keyboard,
    bluetooth: Bluetooth,
    wifi: Wifi,
    proxy: EventLoopProxy<Event>,
    formats: Formats,
    size: Mutex<(u32, u32)>,
    music: Music,
    /// A console game is starting.
    starting: AtomicBool,
    /// Console games that run or wait: at most one of each platform, because their emulators share files.
    consoles: Mutex<Vec<Running>>,
    /// Windows games that run now, newest last.
    pc: Mutex<Vec<Game>>,
    /// Brings their windows to the front while they start and run, but not while the player is in the menu.
    raise: Mutex<Option<desktop::Raise>>,
    /// Those behind the menu, and whether they are frozen.
    held: Mutex<Vec<(Game, bool)>>,
    /// The last pictures of paused games, shown behind the menu, with their numbers; and how many there were.
    still: Mutex<(u32, Vec<(u32, Vec<u8>)>)>,
    drawn: (Mutex<u32>, Condvar),
    /// What a start is waiting for, in words.
    progress: Mutex<String>,
    builder: Builder,
    sounds: sound::Sounds,
}

impl Api {
    pub fn new(proxy: EventLoopProxy<Event>, formats: Formats, pads: Pads) -> io::Result<Api> {
        let shared = Shared { store: Store::open()?, pads: pads.clone(), keyboard: Keyboard::new(Store::open()?, pads.clone()), bluetooth: Default::default(), wifi: Default::default(), proxy, formats, size: Mutex::default(), starting: AtomicBool::new(false), consoles: Mutex::default(), raise: Mutex::default(), music: Music::default(), pc: Mutex::default(), held: Mutex::default(), still: Mutex::default(), drawn: Default::default(), progress: Mutex::default(), builder: Builder::default(), sounds: Default::default() };
        run::thaw_all(&shared.store);
        pads.quiet(shared.store.ui().no_rumble);
        shared.bluetooth.watch();
        if shared.store.ui().steam && steam::installed() && !steam::status().running {
            let _ = steam::open(true).inspect_err(|e| eprintln!("Steam: {e}"));
        }
        let shared = Arc::new(shared);
        let s = shared.clone();
        std::thread::spawn(move || run::warm(&s.store, || s.pc.lock().unwrap().is_empty() && s.consoles.lock().unwrap().is_empty() && !s.starting.load(Ordering::Relaxed)));
        Ok(Api { pads, shared, waiting: RefCell::default(), next: Cell::new(0) })
    }
    pub fn set_size(&self, size: (u32, u32)) {
        *self.shared.size.lock().unwrap() = size;
    }
    /// Before Korogame closes.
    pub fn leave(&self) {
        self.shared.builder.stop();
        self.shared.raise.lock().unwrap().take();
        run::thaw_all(&self.shared.store);
        self.shared.keyboard.leave();
    }
    pub fn keyboard(&self) -> &Keyboard {
        &self.shared.keyboard
    }
    pub fn has_pc(&self) -> bool {
        !self.shared.pc.lock().unwrap().is_empty()
    }
    pub fn pc_ended(&self, id: &str) {
        self.shared.pc_gone(id);
        self.shared.held.lock().unwrap().retain(|h| h.0.id != id);
    }
    /// The Xbox button in a Windows game: Korogame comes to the front and the game stops.
    pub fn standby(&self, player: usize) {
        let s = self.shared.clone();
        std::thread::spawn(move || {
            s.raise.lock().unwrap().take();
            let pc = s.pc.lock().unwrap().clone();
            // The newest that is not paused already.
            let game = {
                let mut held = s.held.lock().unwrap();
                let game = pc.into_iter().rev().find(|g| !held.iter().any(|h| h.0.id == g.id));
                held.extend(game.iter().map(|g| (g.clone(), false)));
                game
            };
            let Some(game) = game else {
                let _ = desktop::front_korogame().inspect_err(|e| eprintln!("window: {e}"));
                return;
            };
            let picture = desktop::picture().inspect_err(|e| eprintln!("picture of the game: {e}")).unwrap_or_default();
            let n = s.keep(picture);
            let meta = s.store.meta(&game.id);
            let pause = run::can_pause(&game, &meta);
            let info = json!({ "id": game.id, "title": meta.title.as_ref().unwrap_or(&game.title), "platform": "pc", "still": n, "frozen": pause, "player": player });
            let _ = s.proxy.send_event(Event::Standby(info));
            s.wait_drawn(n);
            if let Err(e) = desktop::front_korogame() {
                eprintln!("window: {e}");
            }
            if pause {
                // Ended or continued meanwhile: nothing to stop.
                let mut held = s.held.lock().unwrap();
                if let Some(h) = held.iter_mut().find(|h| h.0.id == game.id) {
                    match run::freeze(&s.store, &game.id, true) {
                        Ok(()) => h.1 = true,
                        Err(e) => eprintln!("pausing {}: {e}", game.id),
                    }
                }
            }
        });
    }
    /// The picture of a console game that was just paused.
    pub fn standby_console(&self, info: Value, picture: impl FnOnce() -> io::Result<Vec<u8>> + Send + 'static) {
        let s = self.shared.clone();
        std::thread::spawn(move || {
            let n = s.keep(picture().inspect_err(|e| eprintln!("picture of the game: {e}")).unwrap_or_default());
            let mut info = info;
            info["still"] = json!(n);
            let _ = s.proxy.send_event(Event::Standby(info));
            s.wait_drawn(n);
            let _ = s.proxy.send_event(Event::Menu);
        });
    }
    pub fn console_started(&self, g: &Session) {
        self.shared.consoles.lock().unwrap().push(Running { id: g.id.clone(), title: g.title.clone(), platform: g.platform, pid: g.pid });
        self.shared.starting.store(false, Ordering::Relaxed);
    }
    pub fn console_ended(&self, id: &str) {
        self.shared.consoles.lock().unwrap().retain(|c| c.id != id);
    }

    pub fn handle(&self, load: WebResourceLoad) {
        let url = load.request().url.clone().into_url();
        if url.scheme() == "data" {
            return; // a picture written inside the page: Servo reads it itself
        }
        if !url.as_str().starts_with(HOME) {
            // The interface has no business on the network.
            return send(load, Reply::error(StatusCode::FORBIDDEN, "blocked"));
        }
        let path = url.path().trim_start_matches('/').to_string();
        let file = match path.as_str() {
            "" => Some(("text/html; charset=utf-8", include_str!("../../ui/index.html"))),
            "style.css" => Some(("text/css; charset=utf-8", include_str!("../../ui/style.css"))),
            "guide.js" => Some(("text/javascript; charset=utf-8", include_str!("../../ui/guide.js"))),
            "keys.js" => Some(("text/javascript; charset=utf-8", include_str!("../../ui/keys.js"))),
            "app.js" => Some(("text/javascript; charset=utf-8", include_str!("../../ui/app.js"))),
            "es.js" => Some(("text/javascript; charset=utf-8", include_str!("../../ui/es.js"))),
            _ => None,
        };
        let font: Option<&'static [u8]> = match path.as_str() {
            "fonts/selawik-light.ttf" => Some(include_bytes!("../../ui/fonts/selawik-light.ttf")),
            "fonts/selawik-regular.ttf" => Some(include_bytes!("../../ui/fonts/selawik-regular.ttf")),
            "fonts/selawik-semibold.ttf" => Some(include_bytes!("../../ui/fonts/selawik-semibold.ttf")),
            "fonts/barlow.ttf" => Some(include_bytes!("../../ui/fonts/barlow.ttf")),
            _ => None,
        };
        if let Some(font) = font {
            return send(load, Reply::ok("font/ttf", font));
        }
        if let Some((kind, text)) = file {
            return send(load, Reply::ok(kind, text));
        }
        // Everything else may touch the disk or the network, so it gets its own thread.
        let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
        let id = self.next.replace(self.next.get() + 1);
        self.waiting.borrow_mut().insert(id, load);
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            let _ = shared.proxy.send_event(Event::Reply(id, answer(&shared, &path, &query)));
        });
    }

    pub fn finish(&self, id: u64, reply: Reply) {
        if let Some(load) = self.waiting.borrow_mut().remove(&id) {
            send(load, reply);
        }
    }
}

fn general() -> Value {
    let mut rows = vec![
        sheet::open("sounds", "Sounds", "Volume of the menu sounds, and back to the usual ones"), sheet::open("language", "Language", ""),
        sheet::open("platforms", "Platforms", "Choose what is shown"), sheet::open("steam", "Steam", "For games that need it"),
    ];
    if !alone() {
        rows.push(sheet::action("window", "Window or full screen", "Also with F11"));
    }
    json!({ "title": "Settings", "lines": [], "rows": rows })
}

/// The chosen language, or else that of the system.
fn language(chosen: Option<&str>) -> &'static str {
    let system = || ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty())).unwrap_or_default();
    if chosen.map_or_else(system, Into::into).starts_with("es") { "es" } else { "en" }
}

/// Started from the login screen or GRUB: Korogame is the whole session.
pub fn alone() -> bool {
    std::env::var_os("KOROGAME_SESSION").is_some()
}

impl Shared {
    fn keep(&self, picture: Vec<u8>) -> u32 {
        let mut still = self.still.lock().unwrap();
        still.0 += 1;
        let n = still.0;
        still.1.push((n, picture));
        if still.1.len() > 12 {
            still.1.remove(0);
        }
        n
    }
    /// Until the interface shows that picture, so that nothing flashes in between. Never long.
    fn wait_drawn(&self, n: u32) {
        let drawn = self.drawn.0.lock().unwrap();
        let _ = self.drawn.1.wait_timeout_while(drawn, std::time::Duration::from_millis(700), |d| *d < n);
    }
    fn raise(&self) {
        let mut raise = self.raise.lock().unwrap();
        if raise.is_none() {
            *raise = desktop::Raise::new().inspect_err(|e| eprintln!("window: {e}")).ok();
        }
    }
    fn pc_gone(&self, id: &str) {
        let mut pc = self.pc.lock().unwrap();
        pc.retain(|g| g.id != id);
        if pc.is_empty() {
            self.raise.lock().unwrap().take();
        }
    }
    /// Starts a Windows game. It counts as running from the first moment: two copies in one environment break each other.
    fn play_pc(&self, g: &Game) -> io::Result<()> {
        {
            let mut pc = self.pc.lock().unwrap();
            if pc.iter().any(|p| p.id == g.id) {
                return Err(io::Error::other("this game is starting already: its window opens in a moment"));
            }
            pc.push(g.clone());
        }
        let (store, meta) = (&self.store, self.store.meta(&g.id));
        let say = |t: String| *self.progress.lock().unwrap() = t;
        let start = || {
            if !run::running(store, &g.id) {
                say("Bringing your settings from Windows".into());
                // A game with its own settings is better than none.
                let _ = saves::settings(store, g, false).inspect_err(|e| eprintln!("settings of {}: {e}", g.id));
                say(String::new());
            }
            ubisoft::prepare(store, g, &meta, &say)?;
            self.raise();
            run::start(store, g, &meta)
        };
        let child = start().inspect_err(|_| self.pc_gone(&g.id))?;
        let (store, g, proxy) = (Store { fs: store.fs.clone(), data: store.data.clone() }, g.clone(), self.proxy.clone());
        std::thread::spawn(move || {
            let _ = proxy.send_event(Event::Pc(json!(run::watch(&store, &g, child))));
        });
        Ok(())
    }
    /// Lets a Windows game go on and shows it.
    fn go_on(&self, id: &str) -> io::Result<()> {
        self.held.lock().unwrap().retain(|h| h.0.id != id);
        // The one that has the screen is the last: the Xbox button pauses that one.
        self.pc.lock().unwrap().sort_by_key(|g| g.id == id);
        let _ = run::freeze(&self.store, id, false); // it may not have been frozen
        self.raise();
        desktop::front(&run::numbers(&self.store, id), true)
    }
}

fn send(load: WebResourceLoad, reply: Reply) {
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static(reply.kind));
    let response = WebResourceResponse::new(load.request().url.clone().into_url()).headers(headers).status_code(reply.status);
    let mut out = load.intercept(response);
    out.send_body_data(reply.body);
    out.finish();
}

/// Every game that has a program now, paused or not.
fn running_games(s: &Shared) -> Vec<Value> {
    let held = s.held.lock().unwrap().clone();
    let gb = |b: u64| format!("{:.1} GB", b as f64 / (1u64 << 30) as f64);
    let name = |id: &str, title: &str| s.store.meta(id).title.unwrap_or_else(|| title.to_string());
    let consoles = s.consoles.lock().unwrap().clone();
    let pc = s.pc.lock().unwrap().clone();
    consoles.iter().map(|c| json!({ "id": c.id, "title": name(&c.id, &c.title), "platform": c.platform, "paused": true, "memory": gb(run::memory([c.pid as i32])) }))
        .chain(pc.iter().map(|g| json!({ "id": g.id, "title": name(&g.id, &g.title), "platform": g.platform, "paused": held.iter().any(|h| h.0.id == g.id && h.1), "memory": gb(run::memory(run::numbers(&s.store, &g.id))) })))
        .collect()
}
/// The menu that shows them. ui/app.js does what its rows say.
fn running_sheet(s: &Shared) -> Value {
    let list = running_games(s);
    let mut rows = vec![];
    for g in &list {
        let (id, title, platform) = (g["id"].as_str().unwrap_or(""), g["title"].as_str().unwrap_or(""), Platform::from_key(g["platform"].as_str().unwrap_or("")));
        let state = format!("{}, {} of memory", if g["paused"] == true { "Paused" } else { "Running" }, g["memory"].as_str().unwrap_or(""));
        let keeps = platform.and_then(console::of).is_some_and(|c| c.states);
        rows.push(sheet::heading(title, true));
        let mut go = sheet::action(&format!("go:{id}"), "Go to this game", &state);
        go["shown"] = json!(state);
        rows.push(go);
        rows.push(sheet::careful(&format!("end:{id}"), "Close this game", if keeps { "Your exact spot is kept for the next time" } else { "What you did not save in the game is lost" }));
    }
    if list.len() > 1 {
        rows.push(sheet::heading("All of them", false));
        rows.push(sheet::careful("end-all", "Close all games", "What you did not save in the games is lost"));
    }
    let lines = if list.is_empty() { vec!["No game is running".to_string()] } else { std::iter::once("Close the ones you do not need: they take memory even while they are paused".to_string()).chain(run::room()).collect() };
    json!({ "title": "Running games", "lines": lines, "rows": rows, "live": true })
}

fn play_console(s: &Shared, g: &Game, spot: bool) -> io::Result<Value> {
    if s.formats.list.is_empty() {
        return Err(io::Error::other("this graphics driver cannot share pictures between programs"));
    }
    if s.consoles.lock().unwrap().iter().any(|c| c.platform == g.platform) {
        return Err(io::Error::other("another game of this console is still running"));
    }
    if s.starting.swap(true, Ordering::Relaxed) {
        return Err(io::Error::other("another console game is still starting"));
    }
    s.pads.ready();
    let size = *s.size.lock().unwrap();
    match Session::start(&s.store, g, spot, size, s.formats.clone(), s.proxy.clone()) {
        Ok(session) => {
            let _ = s.proxy.send_event(Event::Started(session));
            Ok(json!({}))
        }
        Err(e) => {
            s.starting.store(false, Ordering::Relaxed);
            Err(e)
        }
    }
}

fn answer(s: &Shared, path: &str, query: &HashMap<String, String>) -> Reply {
    let store = &s.store;
    let art = path.strip_prefix("original/").map(|f| skins::original_file(store, f));
    if let Some(found) = art.or_else(|| path.strip_prefix("skins/").map(|f| skins::file(store, f))) {
        return match found {
            Some((kind, body)) => Reply::ok(kind, body),
            None => Reply::error(StatusCode::NOT_FOUND, "no such file in this skin"),
        };
    }
    if let Some(name) = path.strip_prefix("covers/") {
        if name.contains(['/', '%']) || name.starts_with('.') {
            return Reply::error(StatusCode::NOT_FOUND, "no such cover");
        }
        let kind = if name.ends_with("png") { "image/png" } else if name.ends_with("webp") { "image/webp" } else { "image/jpeg" };
        return match std::fs::read(store.data.join("covers").join(name)) {
            Ok(b) => Reply::ok(kind, b),
            Err(_) => Reply::error(StatusCode::NOT_FOUND, "no such cover"),
        };
    }
    if path == "api/still" {
        let n = query.get("n").and_then(|n| n.parse().ok()).unwrap_or(0);
        return match s.still.lock().unwrap().1.iter().find(|p| p.0 == n) {
            Some(p) => Reply::ok("image/jpeg", p.1.clone()),
            None => Reply::error(StatusCode::NOT_FOUND, "no such picture"),
        };
    }
    if let Some(name) = path.strip_prefix("visuals/") {
        return match music::visuals(store, name) {
            Some(b) => Reply::ok("text/javascript; charset=utf-8", b),
            None => Reply::error(StatusCode::NOT_FOUND, "the visuals are not installed"),
        };
    }
    if path == "api/picture" {
        return match online::picture(query.get("url").map(String::as_str).unwrap_or("")) {
            Ok(b) => Reply::ok(if b.starts_with(b"\x89PNG") { "image/png" } else if b.starts_with(b"RIFF") { "image/webp" } else { "image/jpeg" }, b),
            Err(e) => Reply::error(StatusCode::NOT_FOUND, e),
        };
    }
    let arg = |k: &str| query.get(k).map(String::as_str).unwrap_or("");
    let game = || {
        let id = query.get("id").map(String::as_str).unwrap_or("");
        store.games().into_iter().find(|g| g.id == id).ok_or_else(|| io::Error::other("this game is no longer in the library"))
    };
    Reply::json(match path {
        "api/games" => Ok(store.games().iter().map(|g| show(store, g)).collect()),
        "api/scan" => store.scan().map(|games| {
            for g in &games {
                if let Err(e) = online::look_up(store, g) {
                    eprintln!("{}: {e}", g.title);
                }
            }
            if let Err(e) = online::years(store, &games) {
                eprintln!("years: {e}");
            }
            games.iter().map(|g| show(store, g)).collect()
        }),
        "api/skins" => Ok(skins::list(store)),
        "api/ui" => {
            let mut ui = store.ui();
            ui.skin = query.get("skin").cloned().or(ui.skin);
            ui.sound = query.get("sound").and_then(|v| v.parse().ok()).or(ui.sound);
            ui.visual = query.get("visual").cloned().or(ui.visual);
            match query.is_empty() {
                false => store.save_ui(&ui).map(|()| json!(ui)),
                true => {
                    let player = std::env::var("USER").unwrap_or_default();
                    Ok(json!({ "skin": ui.skin, "recent": ui.recent, "sound": ui.sound.unwrap_or(2), "player": player, "lang": language(ui.lang.as_deref()), "music": music::installed(store), "words": std::env::var_os("KOROGAME_WORDS").is_some(), "visual": ui.visual, "guide": korogame_core::xbox::guide(store), "padRefused": korogame_core::pads::refused(), "platforms": console::list(), "hidden": ui.hidden, "startSound": korogame_core::xbox::has_start(store, ui.skin.as_deref().unwrap_or("metro")), "original": skins::original(store), "session": alone() }))
                }
            }
        }
        "api/sound" => {
            s.sounds.play(store, arg("skin"), arg("name"), arg("volume").parse().unwrap_or(2));
            Ok(json!({}))
        }
        "api/steam" => match arg("do") {
            "ready" => steam::ready(std::time::Duration::from_secs(120), game().ok().as_ref().and_then(run::library)).map(|()| json!({})),
            _ => {
                let mut v = json!(steam::status());
                v["library"] = json!(game().ok().as_ref().and_then(run::library).is_none_or(steam::knows));
                Ok(v)
            }
        },
        "api/running" => game().map(|g| json!(g.platform == Platform::Pc && (s.pc.lock().unwrap().iter().any(|p| p.id == g.id) || run::running(store, &g.id)))),
        "api/games-running" => Ok(json!(running_games(s))),
        "api/sheet" if arg("sheet") == "running" => Ok(running_sheet(s)),
        "api/drawn" => {
            *s.drawn.0.lock().unwrap() = arg("n").parse().unwrap_or(0);
            s.drawn.1.notify_all();
            Ok(json!({}))
        }
        "api/go-on" => game().and_then(|g| s.go_on(&g.id)).map(|()| json!({})),
        "api/progress" => Ok(json!({ "text": *s.progress.lock().unwrap() })),
        // The saved games from Windows, before a start.
        "api/saves" => game().and_then(|g| match arg("do") {
            "take" => saves::take(store, &g).map(|n| json!({ "copied": n })),
            "keep" => saves::keep(store, &g).map(|()| json!({})),
            _ => saves::check(store, &g).map(|c| json!(c)),
        }),
        "api/windows" => match arg("do") {
            "open" => saves::open_windows().map(|w| json!(w)),
            "never" => {
                let mut ui = store.ui();
                ui.no_windows = true;
                store.save_ui(&ui).map(|()| json!({}))
            }
            _ => Ok(if store.ui().no_windows { json!({ "state": "none" }) } else { json!(saves::windows()) }),
        },
        "api/room" => Ok(json!({ "text": run::room() })),
        "api/spot" => game().map(|g| {
            let time = console::spot(store, &g).and_then(|p| p.metadata().ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok());
            json!({ "time": time.map(|t| t.as_millis() as u64) })
        }),
        "api/forget-spot" => game().and_then(|g| match console::spot(store, &g).filter(|p| p.is_file()) {
            Some(p) => std::fs::remove_file(p).map(|()| json!({})),
            None => Ok(json!({})),
        }),
        "api/stop" => game().map(|g| {
            run::stop(store, &g.id);
            json!({})
        }),
        "api/window" => {
            let _ = s.proxy.send_event(Event::Window(query.get("do").cloned().unwrap_or_default()));
            Ok(json!({}))
        }
        "api/cores" => Ok(json!(store.cores())),
        "api/latest" => crate::builder::latest(store),
        "api/build" => s.builder.start(store, query, s.proxy.clone()).map(|()| json!({})),
        "api/build-stop" => {
            s.builder.stop();
            Ok(json!({}))
        }
        // Everybody's buttons, for the numbers at the bottom and the test.
        "api/pads" => Ok(s.pads.list()),
        "api/keys" => s.keyboard.answer(arg("do"), arg("platform"), arg("button"), arg("value")),
        "api/sheet" if arg("sheet") == "pads" => Ok(s.pads.sheet()),
        "api/sheet" if arg("sheet") == "vibration" => Ok(vibration::sheet(&s.pads)),
        "api/sheet" if arg("sheet") == "bluetooth" => Ok(s.bluetooth.sheet()),
        "api/sheet" if arg("sheet") == "general" => Ok(general()),
        "api/set" if arg("sheet") == "general" => {
            let _ = s.proxy.send_event(Event::Window("full".into()));
            Ok(json!({ "note": "", "sheet": general() }))
        }
        "api/sheet" if arg("sheet") == "wifi" => Ok(s.wifi.sheet()),
        // One question for the player's buttons and pictures, see music/main.go. Looking does not start it.
        "api/music" => match arg("do") {
            "state" | "levels" | "pause" if !s.music.on() => Ok(Value::Null),
            what @ ("state" | "levels" | "pause" | "toggle" | "next" | "prev" | "seek" | "volume" | "shuffle" | "art") => s.music.ask(store, json!({ "do": what, "text": arg("text"), "number": arg("number").parse::<f64>().unwrap_or(0.0) })),
            _ => Err(io::Error::other("unknown command")),
        },
        "api/sheet" if arg("sheet").starts_with("music") => s.music.sheet(store, arg("sheet"), arg("id")),
        "api/set" if arg("sheet").starts_with("music") => s.music.set(store, arg("sheet"), arg("id"), arg("key"), arg("value")),
        "api/set" if arg("sheet") == "sounds" && arg("key") == "reset" => korogame_core::xbox::reset_sounds(store).and_then(|()| {
            s.sounds.forget();
            Ok(json!({ "note": "The sounds are as they were at the start", "sheet": sheet::show(store, "sounds", None)? }))
        }),
        "api/set" if ["pads", "vibration", "bluetooth", "wifi"].contains(&arg("sheet")) => {
            let (key, value) = (arg("key"), arg("value"));
            match arg("sheet") {
                "pads" => s.pads.set(key, value).and_then(|n| s.keyboard.save_seats().map(|()| n)).map(|n| (n, s.pads.sheet())),
                "vibration" => vibration::set(store, &s.pads, key, value).map(|n| (n, vibration::sheet(&s.pads))),
                "wifi" => s.wifi.set(key, value).map(|n| (n, s.wifi.sheet())),
                _ => s.bluetooth.set(key, value).map(|n| (n, s.bluetooth.sheet())),
            }.map(|(note, sheet)| json!({ "note": note, "sheet": sheet }))
        }
        "api/sheet" => sheet::show(store, arg("sheet"), game().ok().as_ref()),
        "api/set" => {
            // Emulators write their settings when they end, over anything changed meanwhile.
            let console = Platform::from_key(arg("sheet").trim_start_matches("import-")).or_else(|| game().ok().map(|g| g.platform).filter(|_| !arg("sheet").starts_with("cover")));
            let running = s.consoles.lock().unwrap().clone();
            if running.iter().any(|c| Some(c.platform) == console || ["saves", "saves-in"].contains(&arg("sheet"))) {
                Err(io::Error::other("quit the running game first"))
            } else {
                sheet::set(store, arg("sheet"), game().ok().as_ref(), arg("key"), arg("value"))
            }
        }
        "api/browse" => sheet::browse(arg("mode"), arg("dir")),
        "api/play" => game().and_then(|g| match g.platform {
            Platform::Pc => s.play_pc(&g).map(|()| json!({})),
            _ => play_console(s, &g, query.contains_key("spot")),
        }.inspect(|_| {
            s.progress.lock().unwrap().clear();
            let mut ui = store.ui();
            ui.recent.retain(|id| *id != g.id);
            ui.recent.insert(0, g.id.clone());
            ui.recent.truncate(30);
            if let Err(e) = store.save_ui(&ui) {
                eprintln!("last played: {e}");
            }
        })),
        "api/game" => match query.get("do").map(String::as_str) {
            Some(c @ ("resume" | "stop" | "reset" | "park")) => Ok(c.to_string()),
            Some(c @ ("save" | "load")) => Ok(format!("{c} 1")),
            _ => Err(io::Error::other("unknown command")),
        }
        .map(|c| {
            let _ = s.proxy.send_event(Event::Game(c, arg("id").into()));
            json!({})
        }),
        _ => return Reply::error(StatusCode::NOT_IMPLEMENTED, "This menu is not ready yet"),
    })
}

fn show(store: &Store, g: &Game) -> Value {
    let m = store.meta(&g.id);
    json!({
        "id": g.id,
        "title": m.title.as_ref().unwrap_or(&g.title),
        "platform": g.platform,
        "year": m.year.or(g.year),
        "cover": m.cover.as_ref().map(|c| format!("covers/{c}")),
        "needs": g.needs,
        "tag": m.tag.unwrap_or(g.platform),
        "works": m.works,
        "steam": run::uses_steam(g, &m),
        "ubisoft": ubisoft::provided(store, &m),
        "scan": m.whole.unwrap_or(g.platform != Platform::Pc && !m.own_cover), // shows the whole front, with its own band
    })
}
