//! Asks KWin, KDE's window manager, for what a program cannot do by itself on Wayland:
//! bringing a window forward, and a picture of the window in front.
use std::io::{self, Read};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::{collections::HashMap, env, fs};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{Fd, OwnedObjectPath, OwnedValue, Value};

fn other(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(e.to_string())
}

/// Runs a few lines inside KWin.
fn script(code: &str) -> io::Result<()> {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let name = format!("korogame-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
    let dir = env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(env::temp_dir);
    let file = dir.join(format!("{name}.js"));
    fs::write(&file, code)?;
    let run = || -> zbus::Result<()> {
        let bus = Connection::session()?;
        let kwin = Proxy::new(&bus, "org.kde.KWin", "/Scripting", "org.kde.kwin.Scripting")?;
        let id: i32 = kwin.call("loadScript", &(file.to_string_lossy().as_ref(), name.as_str()))?;
        let path = OwnedObjectPath::try_from(format!("/Scripting/Script{id}"))?;
        let ran = Proxy::new(&bus, "org.kde.KWin", path, "org.kde.kwin.Script")?.call::<_, _, ()>("run", &());
        let _: bool = kwin.call("unloadScript", &(name.as_str()))?;
        ran
    };
    let result = run();
    let _ = fs::remove_file(&file);
    result.map_err(other)
}

/// Korogame's own window.
pub fn front_korogame() -> io::Result<()> {
    front(&[std::process::id() as i32], false)
}
/// The topmost window of these processes, or else of any Windows game.
pub fn front(processes: &[i32], game: bool) -> io::Result<()> {
    script(&format!(
        "const mine = {processes:?}, all = workspace.stackingOrder.filter(w => w.normalWindow || w.fullScreen);
let w = all.filter(w => mine.includes(w.pid)).pop();
if (!w && {game}) w = all.filter(w => /^steam_app_|\\.exe$/i.test(w.resourceClass)).pop();
if (w) {{ w.minimized = false; workspace.activeWindow = w; }}"
    ))
}

/// While this exists, every new window of a Windows game comes to the front, if Korogame or the game was there:
/// KWin leaves windows that open long after the button was pressed behind. A player who went elsewhere stays there.
pub struct Raise(String);
impl Raise {
    pub fn new() -> io::Result<Raise> {
        let name = "korogame-raise".to_string(); // always the same: a new one replaces what a crash left
        let bus = Connection::session().map_err(other)?;
        let kwin = Proxy::new(&bus, "org.kde.KWin", "/Scripting", "org.kde.kwin.Scripting").map_err(other)?;
        let _: zbus::Result<bool> = kwin.call("unloadScript", &(name.as_str()));
        let dir = env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(env::temp_dir);
        let file = dir.join(format!("{name}.js"));
        fs::write(&file, format!(
            "const game = w => w && /^steam_app_|\\.exe$/i.test(w.resourceClass), steam = w => /^steam(webhelper)?$/i.test(w.resourceClass);
const show = w => {{
  const now = workspace.activeWindow;
  if (!game(w) || !w.normalWindow && !w.fullScreen || now && now.pid !== {} && !game(now) && !steam(now) && !now.desktopWindow) return;
  w.minimized = false;
  workspace.activeWindow = w;
}};
workspace.windowAdded.connect(w => {{
  const begin = Date.now();
  show(w);
  w.windowClassChanged.connect(() => show(w));
  // Full-screen games that open without being in front hide themselves at once.
  w.minimizedChanged.connect(() => {{ if (w.minimized && Date.now() - begin < 8000) show(w); }});
}});", std::process::id()))?;
        let run = || -> zbus::Result<()> {
            let id: i32 = kwin.call("loadScript", &(file.to_string_lossy().as_ref(), name.as_str()))?;
            Proxy::new(&bus, "org.kde.KWin", OwnedObjectPath::try_from(format!("/Scripting/Script{id}"))?, "org.kde.kwin.Script")?.call::<_, _, ()>("run", &())
        };
        let ran = run();
        let _ = fs::remove_file(&file);
        ran.map_err(other)?;
        Ok(Raise(name))
    }
}
impl Drop for Raise {
    fn drop(&mut self) {
        let end = || -> zbus::Result<bool> { Proxy::new(&Connection::session()?, "org.kde.KWin", "/Scripting", "org.kde.kwin.Scripting")?.call("unloadScript", &(self.0.as_str())) };
        if let Err(e) = end() {
            eprintln!("window: {e}");
        }
    }
}

/// The window in front as a JPEG. KWin allows this only to programs that a .desktop file names, see korogame-build.
pub fn picture() -> io::Result<Vec<u8>> {
    let bus = Connection::session().map_err(other)?;
    let kwin = Proxy::new(&bus, "org.kde.KWin", "/org/kde/KWin/ScreenShot2", "org.kde.KWin.ScreenShot2").map_err(other)?;
    let (mut from, to) = io::pipe()?;
    // KWin writes while we wait for its answer.
    let reader = std::thread::spawn(move || {
        let mut b = vec![];
        from.read_to_end(&mut b).map(|_| b)
    });
    let options: HashMap<&str, Value> = HashMap::from([("native-resolution", Value::from(true))]);
    let answer: Result<HashMap<String, OwnedValue>, _> = kwin.call("CaptureActiveWindow", &(options, Fd::from(&to)));
    drop(to);
    let raw = reader.join().map_err(|_| other("reading the picture failed"))??;
    let answer = answer.map_err(other)?;
    let number = |k: &str| answer.get(k).and_then(|v| u32::try_from(v).ok()).unwrap_or(0) as usize;
    let (w, h, stride) = (number("width"), number("height"), number("stride"));
    // Qt's numbers for how a point is stored; screens with HDR use the longer ones.
    let format = number("format");
    let bytes = if (25..=27).contains(&format) { 8 } else { 4 };
    if !matches!(format, 4..=6 | 16..=22 | 25..=27) || w == 0 || h == 0 || stride < w * bytes || raw.len() < stride * h {
        return Err(other(format!("the window's picture has an unknown format: {answer:?}, {} bytes", raw.len())));
    }
    jpeg(w, h, |x, y| {
        let p = &raw[y * stride + x * bytes..][..bytes];
        let ten = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
        match format {
            4..=6 => [p[2], p[1], p[0]],
            16..=18 => [p[0], p[1], p[2]],
            19 | 20 => [(ten >> 2) as u8, (ten >> 12) as u8, (ten >> 22) as u8],
            21 | 22 => [(ten >> 22) as u8, (ten >> 12) as u8, (ten >> 2) as u8],
            _ => [p[1], p[3], p[5]],
        }
    })
}

/// At most 1920 points wide: it is only shown darkened behind a menu.
pub fn jpeg(w: usize, h: usize, at: impl Fn(usize, usize) -> [u8; 3]) -> io::Result<Vec<u8>> {
    let step = w.div_ceil(1920).max(1);
    let (sw, sh) = (w / step, h / step);
    let mut small = Vec::with_capacity(sw * sh * 3);
    for y in 0..sh {
        for x in 0..sw {
            small.extend(at(x * step, y * step));
        }
    }
    let mut out = vec![];
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85).encode(&small, sw as u32, sh as u32, image::ExtendedColorType::Rgb8).map_err(other)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn makes_small_pictures() {
        let j = super::jpeg(3840, 2160, |x, _| [x as u8, 0, 0]).unwrap();
        let i = image::load_from_memory(&j).unwrap();
        assert_eq!((i.width(), i.height()), (1920, 1080));
    }
}
