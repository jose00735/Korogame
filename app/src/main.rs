//! Korogame's window: Servo draws the interface, `api` answers its requests.
mod api;
mod bluetooth;
mod builder;
mod desktop;
mod display;
mod draw;
mod keyboard;
mod lights;
mod music;
mod pad;
mod session;
mod skins;
mod sound;
mod vibration;
mod wifi;

use euclid::Scale;
use servo::{
    Code, DevicePoint, EventLoopWaker, InputEvent, Key, KeyState, KeyboardEvent, Location, Modifiers, MouseButton, MouseButtonAction,
    MouseButtonEvent, MouseMoveEvent, NamedKey, RenderingContext, Servo, ServoBuilder, WebResourceLoad, WebView, WebViewBuilder,
    WebViewDelegate, WheelDelta, WheelEvent, WheelMode, WindowRenderingContext,
};
use std::cell::{Cell, RefCell};
use std::error::Error;
use std::rc::Rc;
use wayland_server::Resource as _;
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton as WinitButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as WinitKey, NamedKey as WinitNamed};
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::platform::wayland::WindowAttributesExtWayland;
use winit::window::{Fullscreen, Window, WindowId};

/// Only exists inside this program: requests to it never reach the network.
pub const HOME: &str = "http://korogame.invalid/";

pub enum Event {
    Wake,
    Reply(u64, api::Reply),
    /// A button for the interface: from a player's controller, or from --press (player 0).
    Button(String, usize),
    Started(session::Session),
    /// These three name the session they come from.
    Picture(u64),
    Emulator(u64, serde_json::Value),
    Ended(u64),
    /// A Windows game ended.
    Pc(serde_json::Value),
    /// A game was paused: what the interface needs to show its menu.
    Standby(serde_json::Value),
    /// The interface shows the last picture of the PS2 game: it may take over.
    Menu,
    /// Output of a core being built, for the interface.
    Build(serde_json::Value),
    /// "full" switches between window and full screen, "quit" closes Korogame.
    Window(String),
    /// resume, stop, save, load for the game with this id: from the in-game menu.
    Game(String, String),
}

type Buffer = Option<wayland_server::protocol::wl_buffer::WlBuffer>;
struct State {
    window: Window,
    servo: Servo,
    context: Rc<WindowRenderingContext>,
    webview: RefCell<Option<WebView>>,
    api: api::Api,
    mouse: Cell<DevicePoint>,
    painter: Option<draw::Painter>,
    /// The console game that has the window, or had it last.
    game: RefCell<Option<session::Session>>,
    /// Paused ones behind it, each with its last picture.
    parked: RefCell<Vec<(session::Session, Buffer)>>,
    /// The picture on the window, which the emulator must not draw over yet.
    shown: RefCell<Buffer>,
    /// The game has the screen and the keyboard, not the interface.
    playing: Cell<bool>,
    /// The PS2 game is paused, but its last picture stays until the menu is ready.
    leaving: Cell<bool>,
    /// No other window is in front.
    focused: Cell<bool>,
    start: std::time::Instant,
}

impl State {
    fn script(&self, js: String) {
        if let Some(v) = &*self.webview.borrow() {
            v.evaluate_javascript(js, |r| if let Err(e) = r { eprintln!("interface: {e:?}") });
        }
    }
    fn full_screen(&self) {
        // Without a desktop there is nothing next to Korogame.
        if api::alone() {
            return;
        }
        self.window.set_fullscreen(self.window.fullscreen().is_none().then_some(Fullscreen::Borderless(None)));
    }
    fn command(&self, c: &str) {
        if let Some(g) = &mut *self.game.borrow_mut() {
            g.send(c);
        }
    }
    fn button(&self, name: &str, player: usize) {
        if self.leaving.get() {
            return;
        }
        if !self.focused.get() {
            // The controller belongs to the window in front, except for the Xbox button.
            if name == "guide" && self.api.has_pc() {
                self.api.standby(player);
            } else if name == "guide" {
                std::thread::spawn(desktop::front_korogame);
                self.window.focus_window();
            }
            return;
        }
        if !self.playing.get() {
            self.script(format!("korogameInput({}, {player})", serde_json::json!(name)));
        } else if name == "guide" {
            self.menu(player);
        }
    }
    /// Games get the controllers while they have the screen, Korogame's own menus never share them.
    fn share(&self) {
        let console = self.focused.get() && self.playing.get() && !self.leaving.get();
        self.api.pads.pass(!self.focused.get() || console);
        self.api.keyboard().game(self.game.borrow().as_ref().filter(|_| console).map(|g| g.platform));
    }
    /// Pauses the game and shows Korogame over it. Only the player who asked for it moves in it, 0 is the keyboard.
    fn menu(&self, player: usize) {
        self.command("pause");
        let Some(info) = self.game.borrow().as_ref().map(|g| serde_json::json!({ "id": g.id, "title": g.title, "platform": g.platform, "frozen": true, "player": player })) else { return };
        self.leaving.set(true);
        let raw = self.last_picture();
        self.api.standby_console(info, move || {
            let (w, h, raw) = raw?;
            // The graphics card counts rows from below.
            desktop::jpeg(w, h, |x, y| {
                let i = ((h - 1 - y) * w + x) * 4;
                [raw[i], raw[i + 1], raw[i + 2]]
            })
        });
    }
    fn last_picture(&self) -> std::io::Result<(usize, usize, Vec<u8>)> {
        let shown = self.shown.borrow();
        let (Some(b), Some(painter)) = (&*shown, &self.painter) else { return Err(std::io::Error::other("there is none yet")) };
        let size = self.window.inner_size();
        let mut raw = vec![0u8; size.width as usize * size.height as usize * 4];
        let _ = self.context.make_current();
        self.context.prepare_for_rendering();
        let gl = self.context.glow_gl_api();
        painter.draw(&gl, b.data::<display::Picture>().expect("every buffer is a Picture"), size.width as i32, size.height as i32).map_err(std::io::Error::other)?;
        // SAFETY: `raw` holds exactly this many points of 4 bytes.
        unsafe {
            use glow::HasContext;
            gl.read_pixels(0, 0, size.width as i32, size.height as i32, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut raw)));
        }
        Ok((size.width as usize, size.height as usize, raw))
    }
    /// Puts the paused game that has the window aside.
    fn park(&self) {
        let shown = self.shown.take();
        if let Some(g) = self.game.take() {
            self.parked.borrow_mut().push((g, shown));
        }
    }
    /// Brings the console game with this id to the window's place, still paused. False: there is none.
    fn bring(&self, id: &str) -> bool {
        if self.game.borrow().as_ref().is_some_and(|g| g.id == id) {
            return true;
        }
        let Some(i) = self.parked.borrow().iter().position(|(g, _)| g.id == id) else { return false };
        let (mut g, shown) = self.parked.borrow_mut().remove(i);
        self.park();
        let size = self.window.inner_size();
        g.send(&format!("size {} {}", size.width, size.height)); // it may have changed meanwhile
        self.shown.replace(shown);
        self.game.replace(Some(g));
        true
    }
    /// Pictures of paused games are accepted too, or their emulators wait forever.
    fn accept(&self, g: &session::Session, shown: &mut Buffer) {
        let newest = g.server.shared.lock().unwrap().newest.take();
        if let Some(old) = newest.and_then(|n| shown.replace(n)) {
            old.release();
        }
        g.server.shown(self.start.elapsed().as_millis() as u32);
    }
    fn is_front(&self, number: u64) -> bool {
        self.game.borrow().as_ref().is_some_and(|g| g.number == number)
    }
    fn resume(&self) {
        self.playing.set(self.game.borrow().is_some());
        self.command("resume");
    }
    fn paint(&self) {
        let _ = self.context.make_current();
        let game = self.game.borrow();
        if let (true, Some(g), Some(painter)) = (self.playing.get(), &*game, &self.painter) {
            let newest = g.server.shared.lock().unwrap().newest.take();
            let old = newest.and_then(|n| self.shown.replace(Some(n)));
            if let Some(b) = &*self.shown.borrow() {
                let size = self.window.inner_size();
                let picture = b.data::<display::Picture>().expect("every buffer is a Picture");
                self.context.prepare_for_rendering();
                if let Err(e) = painter.draw(&self.context.glow_gl_api(), picture, size.width as i32, size.height as i32) {
                    eprintln!("game picture: {e}");
                }
                self.context.present();
            }
            if let Some(b) = old {
                b.release();
            }
            g.server.shown(self.start.elapsed().as_millis() as u32);
        } else if let Some(v) = &*self.webview.borrow() {
            v.paint();
            self.context.present();
        }
    }
}

impl WebViewDelegate for State {
    fn notify_new_frame_ready(&self, _: WebView) {
        self.window.request_redraw();
    }
    fn load_web_resource(&self, _: WebView, load: WebResourceLoad) {
        self.api.handle(load);
    }
    fn request_navigation(&self, _: WebView, request: servo::NavigationRequest) {
        if request.url.as_str().starts_with(HOME) { request.allow() } else { request.deny() }
    }
    fn show_console_message(&self, _: WebView, _: servo::ConsoleLogLevel, message: String) {
        eprintln!("interface: {message}");
    }
}

struct App {
    proxy: EventLoopProxy<Event>,
    pads: pad::Pads,
    windowed: bool,
    state: Option<Rc<State>>,
}

impl ApplicationHandler<Event> for App {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.state.is_none() {
            match self.open(events) {
                Ok(s) => self.state = Some(s),
                Err(e) => {
                    eprintln!("korogame: {e}");
                    events.exit();
                }
            }
        }
    }

    fn user_event(&mut self, events: &ActiveEventLoop, event: Event) {
        let Some(s) = &self.state else { return };
        match event {
            Event::Wake => {}
            Event::Reply(id, reply) => s.api.finish(id, reply),
            // For tests: --press "5:key=a" types.
            Event::Button(name, _) if name.starts_with("key=") => {
                let key = match &name[4..] { "Enter" => Key::Named(NamedKey::Enter), "Backspace" => Key::Named(NamedKey::Backspace), c => Key::Character(c.into()) };
                if let Some(v) = &*s.webview.borrow() {
                    for state in [KeyState::Down, KeyState::Up] {
                        v.notify_input_event(InputEvent::Keyboard(KeyboardEvent::new_without_event(state, key.clone(), Code::Unidentified, Location::Standard, Modifiers::default(), false, false)));
                    }
                }
            }
            // And "5:game=<id>" opens a game's menu.
            Event::Button(name, _) if name.starts_with("game=") => s.script(format!("openDisc(games.find(g => g.id === {:?}))", &name[5..])),
            Event::Button(name, player) => s.button(&name, player),
            Event::Started(g) => {
                s.park();
                s.api.console_started(&g);
                *s.game.borrow_mut() = Some(g);
                s.window.focus_window();
            }
            Event::Picture(n) if !s.is_front(n) => {
                if let Some((g, shown)) = s.parked.borrow_mut().iter_mut().find(|(g, _)| g.number == n) {
                    s.accept(g, shown);
                }
            }
            Event::Picture(_) => {
                // The first picture ends the "reading disc" animation.
                if !s.playing.get() && s.shown.borrow().is_none() {
                    s.playing.set(true);
                }
                if s.playing.get() {
                    s.window.request_redraw();
                } else if let Some(g) = &*s.game.borrow() {
                    s.accept(g, &mut s.shown.borrow_mut()); // behind the menu
                }
            }
            Event::Emulator(n, v) if !s.is_front(n) => eprintln!("a game in the background: {v}"),
            Event::Emulator(_, v) => {
                if v["event"] == "error" {
                    eprintln!("{}: {v}", s.game.borrow().as_ref().map_or("emulator", |g| g.engine));
                    // Once there is a picture, problems are not fatal (no sound, for example).
                    if s.shown.borrow().is_none() && !v["text"].as_str().is_some_and(|t| t.contains("audio stream")) {
                        s.script(format!("korogameError({})", v["text"]));
                    }
                } else if v["event"] == "progress" {
                    if s.shown.borrow().is_none() {
                        s.script(format!("korogameProgress({v})"));
                    }
                } else if v["event"] == "info" {
                    eprintln!("emulator: {v}");
                    s.script(format!("say({})", v["text"]));
                }
            }
            Event::Standby(v) => s.script(format!("korogameStandby({v})")),
            Event::Menu => {
                s.leaving.set(false);
                s.playing.set(false);
                s.window.request_redraw();
            }
            Event::Ended(n) if !s.is_front(n) => {
                let i = s.parked.borrow().iter().position(|(g, _)| g.number == n);
                if let Some(i) = i {
                    let (g, _) = s.parked.borrow_mut().remove(i);
                    let id = g.id.clone();
                    g.finish();
                    s.api.console_ended(&id);
                    s.script(format!("korogameSession({})", serde_json::json!(id)));
                }
            }
            Event::Ended(_) => {
                s.leaving.set(false);
                s.playing.set(false);
                s.shown.replace(None);
                if let Some(g) = s.game.take() {
                    let id = g.id.clone();
                    g.finish();
                    s.api.console_ended(&id);
                    s.script(format!("korogameSession({})", serde_json::json!(id)));
                }
                s.window.request_redraw();
            }
            Event::Window(c) if c == "full" => s.full_screen(),
            Event::Window(_) => {
                s.api.leave();
                events.exit();
            }
            Event::Pc(v) => {
                s.api.pc_ended(v["id"].as_str().unwrap_or(""));
                s.script(format!("korogamePc({v})"));
            }
            Event::Build(v) => s.script(format!("korogameBuild({v})")),
            // Event::Ended follows
            Event::Game(c, id) if c == "stop" || c == "park" => {
                let mut front = s.game.borrow_mut();
                let mut parked = s.parked.borrow_mut();
                match front.as_mut().filter(|g| g.id == id).or(parked.iter_mut().map(|p| &mut p.0).find(|g| g.id == id)) {
                    Some(g) => g.end(&c),
                    None => s.script(format!("korogameSession({})", serde_json::json!(id))), // it ended meanwhile
                }
            }
            Event::Game(c, id) => {
                if s.bring(&id) {
                    if c != "resume" {
                        s.command(&c);
                    }
                    s.resume(); // the emulator only works on commands while it runs
                }
            }
        }
        s.share();
        s.servo.spin_event_loop();
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(s) = self.state.clone() else { return };
        let Some(view) = s.webview.borrow().clone() else { return };
        match event {
            // Dropping the session closes its input: PCSX2 saves the memory cards and leaves.
            WindowEvent::CloseRequested => {
                s.api.leave();
                events.exit()
            }
            WindowEvent::RedrawRequested => s.paint(),
            // Behind another window, such as a game, nothing has to move.
            WindowEvent::Focused(on) => {
                s.focused.set(on);
                // Fails while the page is still loading, which does not matter.
                view.evaluate_javascript(format!("window.korogameFocus && korogameFocus({on})"), |_| {});
            },
            WindowEvent::Resized(size) if size.width > 0 && size.height > 0 => {
                view.resize(size);
                s.api.set_size((size.width, size.height));
                s.command(&format!("size {} {}", size.width, size.height));
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => view.set_hidpi_scale_factor(Scale::new(scale_factor as f32)),
            WindowEvent::CursorMoved { position, .. } => {
                let p = DevicePoint::new(position.x as f32, position.y as f32);
                s.mouse.set(p);
                view.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(p.into())));
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let button = match button {
                    WinitButton::Left => MouseButton::Primary,
                    WinitButton::Right => MouseButton::Secondary,
                    _ => return,
                };
                let action = if state == ElementState::Pressed { MouseButtonAction::Down } else { MouseButtonAction::Up };
                view.notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(action, button, s.mouse.get().into())));
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let (x, y, mode) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (x as f64 * 76.0, y as f64 * 76.0, WheelMode::DeltaLine),
                    MouseScrollDelta::PixelDelta(d) => (d.x, d.y, WheelMode::DeltaPixel),
                };
                view.notify_input_event(InputEvent::Wheel(WheelEvent::new(WheelDelta { x, y, z: 0.0, mode }, s.mouse.get().into(), Modifiers::default())));
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let down = event.state == ElementState::Pressed;
                if event.logical_key == WinitKey::Named(WinitNamed::F11) {
                    if down && !event.repeat {
                        s.full_screen();
                    }
                    return;
                }
                if s.playing.get() {
                    use winit::keyboard::{KeyCode, PhysicalKey};
                    match event.physical_key {
                        PhysicalKey::Code(KeyCode::Escape) if down => s.menu(0),
                        PhysicalKey::Code(k) if !event.repeat => {
                            if !s.api.keyboard().key(&format!("{k:?}"), down) && let Some(g) = &mut *s.game.borrow_mut() {
                                g.key(k, down);
                            }
                        }
                        _ => {}
                    }
                    return;
                }
                // By its place too, for the menu with the keys. Those without a name of their own only count there.
                let code = match event.physical_key {
                    winit::keyboard::PhysicalKey::Code(k) => format!("{k:?}").parse().unwrap_or(Code::Unidentified),
                    _ => Code::Unidentified,
                };
                let key = key(&event.logical_key).or((code != Code::Unidentified).then_some(Key::Named(NamedKey::Unidentified)));
                if let Some(key) = key {
                    let state = if down { KeyState::Down } else { KeyState::Up };
                    view.notify_input_event(InputEvent::Keyboard(KeyboardEvent::new_without_event(
                        state, key, code, Location::Standard, Modifiers::default(), event.repeat, false,
                    )));
                }
            }
            _ => {}
        }
        s.share();
        s.servo.spin_event_loop();
    }
}

impl App {
    fn open(&self, events: &ActiveEventLoop) -> Result<Rc<State>, Box<dyn Error>> {
        let mut attributes = Window::default_attributes().with_title("Korogame").with_name("korogame", "korogame").with_inner_size(winit::dpi::LogicalSize::new(1280, 720));
        if !self.windowed || api::alone() {
            attributes = attributes.with_fullscreen(Some(Fullscreen::Borderless(None)));
        }
        let window = events.create_window(attributes)?;
        let context = WindowRenderingContext::new(events.display_handle()?, window.window_handle()?, window.inner_size())
            .map_err(|e| format!("no graphics: {e:?}"))?;
        let _ = context.make_current();
        let painter = draw::Painter::new(&context.glow_gl_api()).inspect_err(|e| eprintln!("console games cannot be shown: {e}")).ok();
        let formats = painter.as_ref().map(|p| p.formats.clone()).unwrap_or_default();
        let api = api::Api::new(self.proxy.clone(), formats, self.pads.clone())?;
        api.set_size(window.inner_size().into());
        let servo = ServoBuilder::default().preferences(servo::Preferences { dom_webgl2_enabled: true, ..Default::default() }).event_loop_waker(Box::new(Waker(self.proxy.clone()))).build();
        let scale = window.scale_factor() as f32;
        let s = Rc::new(State { window, servo, context: Rc::new(context), webview: RefCell::default(), api, mouse: Cell::default(), painter, game: RefCell::default(), parked: RefCell::default(), shown: RefCell::default(), playing: Cell::default(), leaving: Cell::default(), focused: Cell::new(true), start: std::time::Instant::now() });
        let view = WebViewBuilder::new(&s.servo, s.context.clone())
            .url(HOME.parse()?)
            .hidpi_scale_factor(Scale::new(scale))
            .delegate(s.clone())
            .build();
        view.set_focused(true);
        view.show();
        *s.webview.borrow_mut() = Some(view);
        Ok(s)
    }
}

fn key(k: &WinitKey) -> Option<Key> {
    Some(match k {
        WinitKey::Character(c) => Key::Character(c.to_string()),
        WinitKey::Named(n) => Key::Named(match n {
            WinitNamed::Space => return Some(Key::Character(" ".into())),
            WinitNamed::ArrowLeft => NamedKey::ArrowLeft,
            WinitNamed::ArrowRight => NamedKey::ArrowRight,
            WinitNamed::ArrowUp => NamedKey::ArrowUp,
            WinitNamed::ArrowDown => NamedKey::ArrowDown,
            WinitNamed::Enter => NamedKey::Enter,
            WinitNamed::Escape => NamedKey::Escape,
            WinitNamed::Backspace => NamedKey::Backspace,
            WinitNamed::Delete => NamedKey::Delete,
            WinitNamed::Tab => NamedKey::Tab,
            WinitNamed::PageUp => NamedKey::PageUp,
            WinitNamed::PageDown => NamedKey::PageDown,
            WinitNamed::Home => NamedKey::Home,
            WinitNamed::End => NamedKey::End,
            _ => return None,
        }),
        _ => return None,
    })
}

#[derive(Clone)]
struct Waker(EventLoopProxy<Event>);
impl EventLoopWaker for Waker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }
    fn wake(&self) {
        let _ = self.0.send_event(Event::Wake);
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    // For korogame-build: takes sounds and pictures out of a system update, without a window.
    if let Some(from) = std::env::args().skip_while(|a| a != "--import-xbox").nth(1) {
        let store = korogame_core::store::Store::open()?;
        let skin = store.ui().skin.unwrap_or_else(|| "metro".into());
        println!("{}", korogame_core::xbox::import(&store, from.as_ref(), &skin)?);
        return Ok(());
    }
    // The same: all saved games into one zip file, or back.
    if let Some(what) = std::env::args().skip_while(|a| a != "--saves").nth(1) {
        use korogame_core::saves;
        let store = korogame_core::store::Store::open()?;
        let path = std::env::args().skip_while(|a| a != "--saves").nth(2).map(std::path::PathBuf::from);
        match (what.as_str(), path) {
            ("export", dir) => println!("{}", saves::export(&store, None, &dir.unwrap_or_else(saves::export_dir))?),
            ("show", Some(zip)) => for g in &saves::look(&store, &zip)?.games {
                println!("{:5} files  {:20}  {}", g.count(), saves::day(g.last()), g.title);
            },
            ("import", Some(zip)) => println!("{}", saves::restore(&store, &zip, None)?),
            _ => return Err("--saves export [folder] | show <file> | import <file>".into()),
        }
        return Ok(());
    }
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let events = EventLoop::<Event>::with_user_event().build()?;
    let proxy = events.create_proxy();
    let pads = pad::start(std::env::var("KOROGAME_PADS").ok(), move |name, player| drop(proxy.send_event(Event::Button(name.into(), player))));
    // For tests: --press "4:right 5:a@2" presses buttons at those seconds, with @ as that player.
    if let Some(list) = std::env::args().skip_while(|a| a != "--press").nth(1) {
        let proxy = events.create_proxy();
        std::thread::spawn(move || {
            let start = std::time::Instant::now();
            for (at, name) in list.split(' ').filter_map(|p| p.split_once(':')) {
                let at = std::time::Duration::from_secs_f32(at.parse().unwrap_or(0.0));
                std::thread::sleep(at.saturating_sub(start.elapsed()));
                let (name, player) = name.split_once('@').map_or((name, 0), |(n, p)| (n, p.parse().unwrap_or(0)));
                let _ = proxy.send_event(Event::Button(name.into(), player));
            }
        });
    }
    let mut app = App { proxy: events.create_proxy(), pads, windowed: std::env::args().any(|a| a == "--window"), state: None };
    let result = events.run_app(&mut app);
    // Games are closed and saved here. What Servo's script engine does when a program ends normally crashes.
    drop(app);
    if let Err(e) = &result {
        eprintln!("{e}");
    }
    use std::io::Write;
    let _ = std::io::stdout().flush();
    // SAFETY: ends the process without those handlers.
    unsafe { libc::_exit(result.is_err() as i32) }
}
