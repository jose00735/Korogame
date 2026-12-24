//! The consoles: which emulator runs their games, what it needs, how its games are found and where they save.
use crate::store::Store;
use crate::{Game, Platform};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::{fs, io};

fn err<T>(t: impl Into<String>) -> io::Result<T> {
    Err(io::Error::other(t.into()))
}

pub struct Console {
    pub id: Platform,
    pub engine: &'static str,
    /// What korogame-build calls it, also its folder on Korogame's disk and in the data.
    pub part: &'static str,
    program: &'static str,
    /// Settings for the first start. Afterwards they belong to the player.
    first: &'static [&'static str],
    /// Below its data folder: there after the first start.
    pub config: &'static str,
    /// Can keep the exact spot of a game on the disk.
    pub states: bool,
}
pub const ALL: [Console; 5] = [
    Console { id: Platform::Ps1, engine: "DuckStation", part: "duckstation", program: "duckstation-korogame", config: "settings.ini", states: true,
        first: &["GPU/ResolutionScale=4", "GPU/PGXPEnable=true", "MemoryCards/Card1Type=PerGame"] },
    Console { id: Platform::Ps2, engine: "PCSX2", part: "pcsx2", program: "pcsx2-korogame", config: "PCSX2/inis/PCSX2.ini", states: true,
        first: &["EmuCore/GS/upscale_multiplier=4", "EmuCore/GS/AspectRatio=16:9", "EmuCore/EnableWideScreenPatches=true"] },
    Console { id: Platform::Ps3, engine: "RPCS3", part: "rpcs3", program: "rpcs3-korogame", config: "rpcs3/config.yml", states: false,
        // Its usual way prepares thousands of shaders before the first game: ten minutes and more.
        first: &["Video/Shader Mode=Async Recompiler (multi-threaded)"] },
    Console { id: Platform::N64, engine: "Mupen64Plus", part: "mupen64plus", program: "mupen64plus-korogame", config: "mupen64plus.cfg", states: true, first: &[] },
    Console { id: Platform::Switch, engine: "Eden", part: "eden", program: "eden-korogame", config: "config/config.ini", states: false, first: &[] },
];
/// None for Windows games.
pub fn of(p: Platform) -> Option<&'static Console> {
    ALL.iter().find(|c| c.id == p)
}

impl Console {
    pub fn program(&self, store: &Store) -> PathBuf {
        store.fs.join(self.part).join("current").join(self.program)
    }
    pub fn data(&self, store: &Store) -> PathBuf {
        store.data.join(self.part)
    }
    pub fn config(&self, store: &Store) -> PathBuf {
        self.data(store).join(self.config)
    }
    /// The emulator with what every start needs.
    pub fn command(&self, store: &Store) -> Command {
        let mut c = Command::new(self.program(store));
        c.arg("--data").arg(self.data(store));
        let file = self.config(store);
        if self.id == Platform::Ps3 && !file.exists() {
            // RPCS3 adds everything that is not in there.
            let text = self.first.iter().filter_map(|s| s.split_once('=')).fold(String::new(), |t, (k, v)| put(self.id, &t, k, Some(v)));
            let _ = fs::create_dir_all(file.parent().unwrap()).and_then(|()| fs::write(&file, text));
        } else if !file.exists() {
            c.args(self.first.iter().flat_map(|s| ["--set", s]));
        }
        c
    }
}

/// What the game is called by its console, such as SLUS-00594.
pub fn serial(g: &Game) -> &str {
    g.id.strip_prefix(g.platform.key()).and_then(|r| r.strip_prefix('-')).unwrap_or(&g.id)
}
/// The exact spot where a game was left for another one. Apart from the player's own save states.
pub fn spot(store: &Store, g: &Game) -> Option<PathBuf> {
    let c = of(g.platform).filter(|c| c.states)?;
    let (dir, s) = (c.data(store), serial(g));
    Some(match g.platform {
        Platform::Ps1 => dir.join("savestates").join(format!("{s}_resume.sav")),
        Platform::Ps2 => dir.join("PCSX2/sstates").join(format!("{s} ({:08X}).resume.p2s", u32::from_str_radix(g.crc.as_deref()?.trim_start_matches("0x"), 16).ok()?)),
        _ => dir.join("states").join(format!("{s}_resume.st")),
    })
}
/// Where a game's saved games are: the name of each place, its folder, and the pattern below it.
/// Several PS2 games share a memory card, so those are not listed here.
pub fn saved(store: &Store, g: &Game) -> Vec<(&'static str, PathBuf, String)> {
    let Some(c) = of(g.platform) else { return vec![] };
    let (dir, s) = (c.data(store), serial(g));
    match g.platform {
        Platform::Ps1 => vec![("Save states", dir.join("savestates"), format!("{s}_*.sav")), ("Memory cards", dir.join("memcards"), format!("{s}_*.mcd"))],
        Platform::Ps2 => vec![("Save states", dir.join("PCSX2/sstates"), format!("{s} (*.p2s"))],
        Platform::Ps3 => vec![("Saves", dir.join("rpcs3/dev_hdd0/home/00000001/savedata"), format!("{s}*/**"))],
        Platform::N64 => vec![("Save states", dir.join("states"), format!("{s}_*.st")), ("Saves", dir.join("save"), format!("{s}/**"))],
        Platform::Switch => vec![("Saves", dir.join("nand/user/save/0000000000000000"), format!("*/{s}/**"))],
        Platform::Pc => vec![],
    }
}

// ---- files from the player's own console
/// Rows for the import menu: key, label, kind of file, help, and whether it is there. None: nothing to show about that.
pub fn needs(store: &Store, p: Platform) -> Vec<(&'static str, &'static str, &'static str, &'static str, Option<String>)> {
    let Some(c) = of(p) else { return vec![] };
    let have = |t: Option<String>| Some(t.unwrap_or_else(|| "Missing".into()));
    match p {
        Platform::Ps1 | Platform::Ps2 => vec![("bios", "BIOS", "bios", "The start-up program of your own console, one .bin file", have(bios(store, p)))],
        Platform::Ps3 => vec![
            ("firmware", "Firmware (PS3UPDAT.PUP)", "pup", "Sony offers it on playstation.com, under PS3 system software", have(firmware(store))),
            ("package", "Game, update or DLC (.pkg)", "pkg", "Installed on RPCS3's own disk", None),
            ("licence", "Licence (.rap)", "rap", "Games from the PlayStation Store need one", None),
        ],
        Platform::Switch => vec![
            ("keys", "Keys (prod.keys)", "keys", "From your own console, made by Lockpick. Add title.keys the same way", have(c.data(store).join("keys/prod.keys").is_file().then(|| "Here".into()))),
            ("firmware", "Firmware (.zip)", "zip", "From your own console. Mario Kart 8 and a few others need it", have(switch_firmware(store).map(|n| format!("Here: {n} parts")))),
            ("folder", "Firmware (a folder with .nca files)", "dir", "", None),
            ("package", "Update or DLC (.nsp)", "nsp", "Installed on Eden's own disk", None),
        ],
        _ => vec![],
    }
}
/// The first one in the emulator's folder.
fn bios(store: &Store, p: Platform) -> Option<String> {
    let all = fs::read_dir(bios_dir(store, p)).into_iter().flatten().flatten();
    all.filter(|f| f.metadata().is_ok_and(|m| bios_size(p, m.len()))).map(|f| f.file_name().to_string_lossy().into_owned()).min()
}
fn bios_dir(store: &Store, p: Platform) -> PathBuf {
    let dir = of(p).expect("a console").data(store);
    dir.join(if p == Platform::Ps1 { "bios" } else { "PCSX2/bios" })
}
fn bios_size(p: Platform, n: u64) -> bool {
    if p == Platform::Ps1 { n == 512 << 10 } else { n >= 4 << 20 }
}
/// The installed version.
fn firmware(store: &Store) -> Option<String> {
    let t = fs::read_to_string(store.data.join("rpcs3/rpcs3/dev_flash/vsh/etc/version.txt")).ok()?;
    let n = t.strip_prefix("release:")?.split(':').next()?;
    Some(format!("Version {}", n.trim_start_matches('0').trim_end_matches("00")))
}
fn switch_firmware(store: &Store) -> Option<usize> {
    Some(fs::read_dir(store.data.join("eden/nand/system/Contents/registered")).ok()?.flatten().count()).filter(|n| *n > 0)
}
/// Whether games of this console can start. The message says what to do.
pub fn ready(store: &Store, p: Platform) -> io::Result<()> {
    let Some(c) = of(p) else { return Ok(()) };
    if !c.program(store).is_file() {
        return err(format!("the {} core is not built yet: System > Cores", p.name()));
    }
    let missing = match p {
        Platform::Ps1 | Platform::Ps2 if bios(store, p).is_none() => "a BIOS",
        Platform::Ps3 if firmware(store).is_none() => "the firmware",
        Platform::Switch if !c.data(store).join("keys/prod.keys").is_file() => "the keys (prod.keys)",
        _ => return Ok(()),
    };
    err(format!("no {} yet: open {} > Import files", missing.trim_start_matches("a ").trim_start_matches("the "), p.name()))
}

/// Takes a file into the emulator, after a look whether it is what it should be. The original stays where it is.
pub fn import(store: &Store, p: Platform, key: &str, from: &Path) -> io::Result<String> {
    let c = of(p).ok_or_else(|| io::Error::other("PC games need no such files"))?;
    let data = c.data(store);
    match (p, key) {
        (Platform::Ps1 | Platform::Ps2, "bios") => {
            let size = fs::metadata(from)?.len();
            let mark: &[u8] = if p == Platform::Ps1 { b"Sony Computer Entertainment" } else { b"ROMDIR" };
            if !bios_size(p, size) || size > 16 << 20 || !contains(&fs::read(from)?, mark) {
                return err(format!("this is not a {} BIOS: that has {}", p.name(), if p == Platform::Ps1 { "exactly 512 KB" } else { "4 MB or more" }));
            }
            add(from, &bios_dir(store, p), &name(from))
        }
        (Platform::Ps3, "firmware" | "package") => {
            let (magic, what): (&[u8], _) = if key == "firmware" { (b"SCEUF", "a PlayStation 3 firmware") } else { (b"\x7fPKG", "a PlayStation 3 package") };
            starts(from, magic, what)?;
            install(c, store, from)
        }
        (Platform::Ps3, "licence") => {
            if fs::metadata(from)?.len() != 16 {
                return err("this is not a licence file: those have 16 bytes");
            }
            add(from, &data.join("rpcs3/dev_hdd0/home/00000001/exdata"), &name(from))
        }
        (Platform::Switch, "keys") => {
            let t = fs::read_to_string(from).map_err(|_| io::Error::other("this is not a file with keys"))?;
            let line = |l: &str| l.split_once('=').is_some_and(|(_, v)| v.trim().len() >= 32 && v.trim().chars().all(|c| c.is_ascii_hexdigit()));
            if !t.lines().any(line) {
                return err("there are no keys in this file");
            }
            // The master keys decide: a file may have been renamed.
            let to = if t.lines().any(|l| l.trim_start().starts_with("header_key")) { "prod.keys" } else if name(from).starts_with("title") { "title.keys" } else { return err("this file lacks the header key: it is not a complete prod.keys") };
            fs::create_dir_all(data.join("keys"))?;
            replace(from, &data.join("keys").join(to))?;
            Ok(format!("{to} is in place"))
        }
        (Platform::Switch, "firmware" | "folder") => {
            let dir = data.join(".firmware-new");
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir)?;
            let r = switch_import(&data, key, from, &dir);
            let _ = fs::remove_dir_all(&dir);
            r
        }
        (Platform::Switch, "package") => {
            starts(from, b"PFS0", "a Switch package (.nsp)")?;
            install(c, store, from)
        }
        _ => err("unknown kind of file"),
    }
}
fn switch_import(data: &Path, key: &str, from: &Path, dir: &Path) -> io::Result<String> {
    if key == "firmware" {
        let out = Command::new("bsdtar").arg("-xf").arg(from).arg("-C").arg(dir).args(["--no-same-owner", "--no-same-permissions"]).stdin(Stdio::null()).output()?;
        if !out.status.success() {
            return err("this zip file is damaged");
        }
    }
    let mut parts = vec![];
    walk(if key == "firmware" { dir } else { from }, 4, &mut |p, is_dir| {
        if !is_dir && p.extension().is_some_and(|e| e == "nca") {
            parts.push(p.to_path_buf());
        }
        true
    });
    // A complete one has more than two hundred.
    if parts.len() < 100 {
        return err(format!("this is not a complete firmware: {} parts found", parts.len()));
    }
    let contents = data.join("nand/system/Contents");
    let new = contents.join("registered.new");
    let _ = fs::remove_dir_all(&new);
    fs::create_dir_all(&new)?;
    for p in &parts {
        // Some programs write folders "name.nca" with a file "00" in them; those have the name one level higher.
        fs::copy(p, new.join(p.file_name().unwrap()))?;
    }
    let old = contents.join("registered");
    let kept = contents.join("registered.old");
    let _ = fs::remove_dir_all(&kept);
    if old.exists() {
        fs::rename(&old, &kept)?;
    }
    fs::rename(&new, &old)?;
    let _ = fs::remove_dir_all(&kept);
    Ok(format!("The firmware is in place: {} parts", parts.len()))
}
fn name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}
fn contains(all: &[u8], part: &[u8]) -> bool {
    all.windows(part.len()).any(|w| w == part)
}
fn starts(p: &Path, magic: &[u8], what: &str) -> io::Result<()> {
    use io::Read;
    let mut b = vec![0; magic.len()];
    let good = fs::File::open(p)?.read_exact(&mut b).is_ok() && b == magic;
    if good { Ok(()) } else { err(format!("this is not {what}")) }
}
/// Written next to its place first, so that a full disk leaves no half file.
fn replace(from: &Path, to: &Path) -> io::Result<()> {
    let tmp = to.with_extension("korogame-new");
    fs::copy(from, &tmp).and_then(|_| fs::rename(&tmp, to)).inspect_err(|_| drop(fs::remove_file(&tmp)))
}
/// Never over another file of the same name.
fn add(from: &Path, dir: &Path, name: &str) -> io::Result<String> {
    fs::create_dir_all(dir)?;
    let to = dir.join(name);
    if to.exists() {
        return if fs::read(&to)? == fs::read(from)? { Ok(format!("{name} is already here")) } else { err(format!("another file called {name} is already here")) };
    }
    replace(from, &to)?;
    Ok(format!("{name} is in place"))
}
/// The emulator itself unpacks these.
fn install(c: &Console, store: &Store, file: &Path) -> io::Result<String> {
    if !c.program(store).is_file() {
        return err(format!("build the {} core first: {} installs this file itself", c.id.name(), c.engine));
    }
    let log = fs::File::create(store.data.join("logs").join(format!("{}-install.log", c.part)))?;
    let out = c.command(store).arg("--install").arg(file).stdin(Stdio::null()).stderr(log).output()?;
    let said = |kind: &str| String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter(|v| v["event"] == kind).filter_map(|v| v["text"].as_str().map(String::from)).last();
    if out.status.success() { Ok(said("info").unwrap_or("Installed".into())) } else { err(said("error").unwrap_or(format!("{} could not install it", c.engine))) }
}

// ---- finding games
/// Calls `f` for everything below a folder, down to a certain depth; false: do not look into this one.
fn walk(dir: &Path, deep: u8, f: &mut dyn FnMut(&Path, bool) -> bool) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let (p, is_dir) = (e.path(), e.file_type().is_ok_and(|t| t.is_dir()));
        if f(&p, is_dir) && is_dir && deep > 0 {
            walk(&p, deep - 1, f);
        }
    }
}
pub fn scan(store: &Store, c: &Console, dirs: &[PathBuf]) -> io::Result<Vec<Game>> {
    if c.id == Platform::Ps3 {
        return Ok(scan_ps3(store, dirs));
    }
    if dirs.is_empty() {
        return Ok(vec![]);
    }
    if !c.program(store).is_file() {
        return Ok(store.games().into_iter().filter(|g| g.platform == c.id).collect());
    }
    #[derive(Deserialize)]
    struct Disc {
        path: PathBuf,
        serial: String,
        title: String,
        title_en: String,
        crc: String,
        platform: String,
    }
    // Its own settings folder: listing must not touch the ones used for playing. Eden needs its keys to read names.
    let data = if c.id == Platform::Switch { c.data(store) } else { store.data.join(format!("{}-list", c.part)) };
    let mut cmd = Command::new(c.program(store));
    cmd.arg("--data").arg(data).arg("--list");
    for d in dirs {
        cmd.arg("--dir").arg(d);
    }
    let out = cmd.stdin(Stdio::null()).stderr(Stdio::null()).output()?;
    if !out.status.success() {
        return err(format!("{} could not list the games: {}", c.engine, String::from_utf8_lossy(&out.stdout).trim()));
    }
    let key = c.id.key();
    Ok(String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| serde_json::from_str::<Disc>(l).ok()).filter(|d| d.platform == key).map(|d| {
        let own = if !d.serial.is_empty() { d.serial } else if !d.crc.is_empty() { d.crc.clone() } else { name(&d.path) };
        let title = if !d.title_en.is_empty() { d.title_en } else if !d.title.is_empty() { d.title } else { d.path.file_stem().unwrap_or_default().to_string_lossy().into_owned() };
        Game { id: format!("{key}-{own}"), title, platform: c.id, year: None, path: d.path, exe: None, needs: vec![], crc: (!d.crc.is_empty()).then_some(d.crc) }
    }).collect())
}

/// Folders with PS3_GAME, images of discs, and what is installed on RPCS3's own disk.
fn scan_ps3(store: &Store, dirs: &[PathBuf]) -> Vec<Game> {
    let installed = store.data.join("rpcs3/rpcs3/dev_hdd0/game");
    let mut out: Vec<Game> = vec![];
    let mut add = |sfo: &[u8], path: PathBuf| {
        let get = |k| sfo_value(sfo, k);
        // DG: a disc. HG: an installed game. Others are updates and extras.
        if let (Some("DG" | "HG"), Some(id), Some(title)) = (get("CATEGORY").as_deref(), get("TITLE_ID"), get("TITLE")) {
            let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
            out.push(Game { id: format!("ps3-{id}"), title, platform: Platform::Ps3, year: None, path, exe: None, needs: vec![], crc: None });
        }
    };
    for d in dirs.iter().chain([&installed]) {
        let mut look = |p: &Path, is_dir: bool| {
            if is_dir {
                let game = if p.join("PS3_GAME").is_dir() { p.join("PS3_GAME") } else { p.into() };
                if !game.join("USRDIR/EBOOT.BIN").is_file() {
                    return !p.ends_with("USRDIR");
                }
                if let Ok(sfo) = fs::read(game.join("PARAM.SFO")) {
                    add(&sfo, if game.ends_with("PS3_GAME") { game.parent().unwrap().into() } else { game });
                }
                return false;
            }
            if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("iso")) {
                if let Some(sfo) = iso_file(p, &["PS3_GAME", "PARAM.SFO"]) {
                    add(&sfo, p.into());
                }
            }
            false
        };
        if look(d, true) {
            walk(d, 5, &mut look);
        }
    }
    out
}
/// One text of a PARAM.SFO.
fn sfo_value(b: &[u8], key: &str) -> Option<String> {
    let n16 = |at: usize| Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?) as usize);
    let n32 = |at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize);
    if b.get(..4)? != b"\0PSF" {
        return None;
    }
    let (keys, data, count) = (n32(8)?, n32(12)?, n32(16)?);
    let until0 = |t: &[u8]| String::from_utf8_lossy(t.split(|c| *c == 0).next().unwrap_or(&[])).into_owned();
    (0..count.min(200)).find_map(|i| {
        let e = 20 + i * 16;
        (until0(b.get(keys + n16(e)?..)?) == key).then_some(())?;
        let at = data + n32(e + 12)?;
        Some(until0(b.get(at..at + n32(e + 4)?)?))
    })
}
/// A small file inside a disc image (ISO 9660).
fn iso_file(iso: &Path, parts: &[&str]) -> Option<Vec<u8>> {
    use io::{Read, Seek, SeekFrom};
    let mut f = fs::File::open(iso).ok()?;
    let mut read = |sector: u32, size: u32| {
        let mut b = vec![0; size.min(4 << 20) as usize];
        f.seek(SeekFrom::Start(sector as u64 * 2048)).ok()?;
        f.read_exact(&mut b).ok()?;
        Some(b)
    };
    let place = |r: &[u8]| Some((u32::from_le_bytes(r.get(2..6)?.try_into().ok()?), u32::from_le_bytes(r.get(10..14)?.try_into().ok()?)));
    let first = read(16, 2048)?;
    (first.get(1..6)? == b"CD001").then_some(())?;
    let mut at = place(first.get(156..190)?)?;
    for part in parts {
        let dir = read(at.0, at.1)?;
        let mut i = 0;
        at = loop {
            match *dir.get(i)? as usize {
                0 => i = (i / 2048 + 1) * 2048, // the next sector
                n => {
                    let r = dir.get(i..i + n)?;
                    let name = String::from_utf8_lossy(r.get(33..33 + *r.get(32)? as usize)?).into_owned();
                    if name.split(';').next().unwrap_or("").trim_end_matches('.').eq_ignore_ascii_case(part) {
                        break place(r)?;
                    }
                    i += n;
                }
            }
        };
    }
    read(at.0, at.1)
}

// ---- settings
pub type Setting = (&'static str, &'static str, &'static [(&'static str, &'static str)], &'static str);
const ON: &[(&str, &str)] = &[("false", "Off"), ("true", "On")];
/// Key, name, choices, help. PCSX2's own list is in `sheet`.
pub fn settings(p: Platform) -> &'static [Setting] {
    match p {
        Platform::Ps1 => &[
            ("GPU/ResolutionScale", "Resolution", &[("1", "PlayStation (240p)"), ("2", "2x"), ("4", "4x (1080p)"), ("6", "6x (1440p)"), ("9", "9x (4K)")], ""),
            ("Display/AspectRatio", "Picture shape", &[("Auto (Game Native)", "As the game wants"), ("4:3", "4:3"), ("16:9", "16:9")], ""),
            ("GPU/WidescreenHack", "Widescreen", ON, "Shows more at the sides in 3D games. Choose the shape 16:9 as well"),
            ("GPU/PGXPEnable", "Steady shapes", ON, "Stops the console's trembling edges and bent textures"),
            ("GPU/TextureFilter", "Texture filter", &[("Nearest", "Off"), ("Bilinear", "Bilinear"), ("JINC2", "JINC2 (slow)"), ("xBR", "xBR (very slow)")], ""),
            ("GPU/TrueColor", "Smooth colours", ON, "Without the console's dots"),
            ("GPU/Renderer", "Drawn by", &[("Automatic", "Automatic"), ("Vulkan", "Vulkan"), ("OpenGL", "OpenGL"), ("Software", "Processor (exact)")], ""),
            ("BIOS/PatchFastBoot", "PlayStation start screen", &[("true", "Skip"), ("false", "Show")], ""),
            ("CDROM/ReadSpeedup", "Disc speed", &[("1", "Normal"), ("2", "2x"), ("4", "4x"), ("8", "8x")], "Shorter loading. A few games stop working"),
        ],
        Platform::Ps3 => &[
            ("Video/Resolution Scale", "Resolution", &[("100", "PlayStation 3 (720p)"), ("150", "150% (1080p)"), ("200", "200% (1440p)"), ("300", "300% (4K)")], ""),
            ("Video/Shader Mode", "Shaders", &[("Async Recompiler (multi-threaded)", "While you play"), ("Async Recompiler with Shader Interpreter", "Prepared before the start"), ("Legacy Recompiler (single-threaded)", "Wait for each one")], "Prepared: the very first start takes ten minutes or more, but nothing appears late"),
            ("Video/Anisotropic Filter Override", "Texture filter", &[("0", "Automatic"), ("4", "4x"), ("8", "8x"), ("16", "16x")], ""),
            ("Video/MSAA", "Smooth edges", &[("Auto", "As the game wants"), ("Disabled", "Off")], ""),
            ("Video/Frame limit", "Frame limit", &[("Auto", "Automatic"), ("30", "30"), ("60", "60"), ("Off", "None")], ""),
            ("Video/Write Color Buffers", "Write color buffers", ON, "Repairs missing light and black pictures in some games. Slower"),
            ("Video/Strict Rendering Mode", "Exact drawing", ON, "Repairs some wrong pictures. Slower, and only at the console's resolution"),
            ("Video/Multithreaded RSX", "Graphics on several threads", ON, "Faster with many processor cores"),
            ("Core/SPU Block Size", "Program blocks", &[("Safe", "Safe"), ("Mega", "Larger (often faster)"), ("Giga", "Largest (may crash)")], ""),
            ("Core/SPU loop detection", "Loop detection", ON, "Helps slower processors"),
        ],
        Platform::Switch => &[
            ("Renderer/resolution_setup", "Resolution", &[("3", "Switch (720p or 1080p)"), ("5", "1.5x"), ("6", "2x (4K when docked)"), ("7", "3x")], ""),
            ("System/use_docked_mode", "Console", &[("1", "In its dock (sharper)"), ("0", "In the hand (faster)")], ""),
            ("Renderer/scaling_filter", "Made larger with", &[("1", "Bilinear"), ("2", "Bicubic"), ("5", "ScaleForce"), ("6", "FSR (sharp)")], ""),
            ("Renderer/anti_aliasing", "Smooth edges", &[("0", "Off"), ("1", "FXAA"), ("2", "SMAA")], ""),
            ("Renderer/max_anisotropy", "Texture filter", &[("0", "Automatic"), ("1", "As the game wants"), ("4", "8x"), ("5", "16x")], ""),
            ("Renderer/gpu_accuracy", "Graphics accuracy", &[("0", "Low (fast)"), ("1", "Medium"), ("2", "High")], "High repairs flicker and particles in some games"),
            ("Renderer/use_asynchronous_shaders", "Shaders in the background", ON, "Less stutter; things may appear a moment late"),
            ("System/language_index", "Language", &[("1", "English (America)"), ("12", "English (Britain)"), ("14", "Spanish (Latin America)"), ("5", "Spanish (Spain)"), ("2", "French"), ("3", "German"), ("4", "Italian"), ("9", "Portuguese"), ("17", "Portuguese (Brazil)"), ("0", "Japanese")], "Games that have it use it"),
        ],
        Platform::N64 => &[
            ("Video-GLideN64/UseNativeResolutionFactor", "Resolution", &[("0", "As your screen"), ("1", "Nintendo 64 (240p)"), ("2", "2x"), ("4", "4x")], ""),
            ("Video-GLideN64/AspectRatio", "Picture shape", &[("1", "4:3"), ("2", "16:9 (stretched)"), ("3", "16:9 (shows more)"), ("0", "Fill the screen")], "Shows more: some games leave things out at the sides"),
            ("Video-GLideN64/MultiSampling", "Smooth edges", &[("0", "Off"), ("2", "2x"), ("4", "4x"), ("8", "8x")], ""),
            ("Video-GLideN64/anisotropy", "Texture filter", &[("0", "Off"), ("4", "4x"), ("16", "16x")], ""),
            ("Core/DisableExtraMem", "Expansion Pak", &[("False", "In the console"), ("True", "Taken out")], "A few games want it taken out"),
        ],
        _ => &[],
    }
}
/// Whether a single game can have its own values.
pub fn own_settings(p: Platform) -> bool {
    matches!(p, Platform::Ps1 | Platform::Ps2 | Platform::Ps3)
}
pub fn settings_file(store: &Store, p: Platform, g: Option<&Game>) -> io::Result<PathBuf> {
    let c = of(p).ok_or_else(|| io::Error::other("no such console"))?;
    let dir = c.data(store);
    Ok(match (g, p) {
        (Some(g), Platform::Ps1) => dir.join("gamesettings").join(format!("{}.ini", serial(g))),
        (Some(g), Platform::Ps3) => dir.join("rpcs3/custom_configs").join(format!("config_{}.yml", serial(g))),
        (Some(g), Platform::Ps2) => match &g.crc {
            Some(crc) => dir.join("PCSX2/gamesettings").join(format!("{}_{crc}.ini", serial(g))),
            None => return err("Korogame is still reading this disc: try again in a moment"),
        },
        _ => c.config(store),
    })
}
fn split(key: &str) -> (&str, &str) {
    key.rsplit_once('/').unwrap_or(("", key))
}
pub fn get(p: Platform, text: &str, key: &str) -> Option<String> {
    let (section, name) = split(key);
    if p == Platform::Ps3 { yaml_get(text, section, name) } else { ini_get(text, section, name).map(|v| v.trim_matches('"').to_string()) }
}
pub fn put(p: Platform, text: &str, key: &str, value: Option<&str>) -> String {
    let (section, name) = split(key);
    match p {
        Platform::Ps3 => yaml_put(text, section, name, value),
        // Eden ignores a value as long as this mark says that it is the usual one.
        Platform::Switch => ini_put(&ini_put(text, section, &format!("{name}\\default"), value.map(|_| "false")), section, name, value),
        _ => ini_put(text, section, name, value),
    }
}
/// One value of an ini file.
pub fn ini_get(ini: &str, section: &str, key: &str) -> Option<String> {
    let mut inside = false;
    ini.lines().find_map(|l| {
        let l = l.trim();
        if l.starts_with('[') {
            inside = l.trim_matches(['[', ']']) == section;
        }
        l.split_once('=').filter(|(k, _)| inside && k.trim() == key).map(|(_, v)| v.trim().to_string())
    })
}
/// The file with one value changed or removed; everything else stays as it was.
pub fn ini_put(ini: &str, section: &str, key: &str, value: Option<&str>) -> String {
    let mut out: Vec<String> = vec![];
    let (mut inside, mut done) = (false, value.is_none());
    let line = value.map(|v| format!("{key} = {v}"));
    for l in ini.lines() {
        let t = l.trim();
        if t.starts_with('[') {
            if inside && !done {
                let end = out.iter().rposition(|l| !l.trim().is_empty()).map_or(0, |i| i + 1);
                out.insert(end, line.clone().unwrap());
                done = true;
            }
            inside = t.trim_matches(['[', ']']) == section;
        } else if inside && t.split_once('=').is_some_and(|(k, _)| k.trim() == key) {
            if !done {
                out.push(line.clone().unwrap());
                done = true;
            }
            continue;
        }
        out.push(l.into());
    }
    if !done {
        if !inside {
            out.push(format!("[{section}]"));
        }
        out.push(line.unwrap());
    }
    out.join("\n") + "\n"
}
/// RPCS3's file: sections at the edge, their values two spaces further in.
fn yaml_get(text: &str, section: &str, key: &str) -> Option<String> {
    let mut inside = false;
    text.lines().find_map(|l| {
        if !l.starts_with(' ') {
            inside = l.trim_end().strip_suffix(':') == Some(section);
        }
        l.strip_prefix("  ").filter(|_| inside)?.strip_prefix(key)?.strip_prefix(':').map(|v| v.trim().trim_matches('"').to_string())
    })
}
fn yaml_put(text: &str, section: &str, key: &str, value: Option<&str>) -> String {
    let mut out: Vec<String> = text.lines().map(Into::into).collect();
    let line = value.map(|v| format!("  {key}: {v}"));
    let Some(start) = out.iter().position(|l| l.trim_end().strip_suffix(':') == Some(section)) else {
        if let Some(l) = line {
            out.extend([format!("{section}:"), l]);
        }
        return out.join("\n") + "\n";
    };
    let end = (start + 1..out.len()).find(|i| !out[*i].starts_with(' ')).unwrap_or(out.len());
    let old = (start + 1..end).find(|i| out[*i].strip_prefix("  ").and_then(|l| l.strip_prefix(key)).is_some_and(|r| r.starts_with(':')));
    match (old, line) {
        (Some(i), Some(l)) => out[i] = l,
        (Some(i), None) => drop(out.remove(i)),
        (None, Some(l)) => out.insert(start + 1, l),
        (None, None) => {}
    }
    out.join("\n") + "\n"
}

/// What the interface needs to know about each kind of game.
pub fn list() -> Value {
    Platform::ALL.iter().map(|p| {
        let c = of(*p);
        json!({ "id": p, "name": p.name(), "engine": c.map_or("Proton", |c| c.engine), "states": c.is_some_and(|c| c.states), "imports": c.is_some_and(|c| c.id != Platform::N64) })
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edits_settings() {
        let ini = "[A]\nx = 1\n\n[B]\nx = 2\ny = 3\n";
        assert_eq!(ini_get(ini, "B", "x").as_deref(), Some("2"));
        assert_eq!(ini_put(ini, "B", "x", Some("9")), "[A]\nx = 1\n\n[B]\nx = 9\ny = 3\n");
        assert_eq!(ini_put(ini, "A", "z", Some("4")), "[A]\nx = 1\nz = 4\n\n[B]\nx = 2\ny = 3\n");
        assert_eq!(ini_put(ini, "B", "y", None), "[A]\nx = 1\n\n[B]\nx = 2\n");
        assert_eq!(ini_put("", "C/D", "k", Some("v")), "[C/D]\nk = v\n");
        assert_eq!(split("EmuCore/GS/fxaa"), ("EmuCore/GS", "fxaa"));
        let yml = "Core:\n  SPU Block Size: Safe\nVideo:\n  Renderer: Vulkan\n  Vulkan:\n    Adapter: \"\"\n";
        assert_eq!(get(Platform::Ps3, yml, "Video/Renderer").as_deref(), Some("Vulkan"));
        assert_eq!(get(Platform::Ps3, yml, "Core/Renderer"), None);
        assert!(put(Platform::Ps3, yml, "Core/SPU Block Size", Some("Mega")).starts_with("Core:\n  SPU Block Size: Mega\nVideo:"));
        assert_eq!(put(Platform::Ps3, "", "Video/Renderer", Some("Null")), "Video:\n  Renderer: Null\n");
        assert_eq!(put(Platform::Switch, "[System]\n", "System/x", Some("1")), "[System]\nx\\default = false\nx = 1\n");
    }
    #[test]
    fn imports_only_the_right_files() {
        let dir = std::env::temp_dir().join(format!("korogame-import-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("data")).unwrap();
        let store = Store { fs: dir.join("fs"), data: dir.join("data") };
        let file = |name: &str, b: &[u8]| {
            fs::write(dir.join(name), b).unwrap();
            dir.join(name)
        };
        let mut bios = vec![0u8; 512 << 10];
        assert!(import(&store, Platform::Ps1, "bios", &file("empty.bin", &bios)).is_err());
        bios[100..127].copy_from_slice(b"Sony Computer Entertainment");
        let good = file("scph.bin", &bios);
        assert!(import(&store, Platform::Ps2, "bios", &good).is_err()); // the other console's
        import(&store, Platform::Ps1, "bios", &good).unwrap();
        assert_eq!(super::bios(&store, Platform::Ps1).as_deref(), Some("scph.bin"));
        import(&store, Platform::Ps1, "bios", &good).unwrap(); // the same one again
        bios[0] = 1;
        assert!(import(&store, Platform::Ps1, "bios", &file("scph.bin", &bios)).is_err()); // never over another one
        assert_eq!(fs::read(store.data.join("duckstation/bios/scph.bin")).unwrap()[0], 0);

        assert!(import(&store, Platform::Switch, "keys", &file("prod.keys", b"hello = there")).is_err());
        assert!(import(&store, Platform::Switch, "keys", &file("prod.keys", b"master_key_00 = 00112233445566778899aabbccddeeff")).is_err());
        let keys = b"header_key = 00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff\n";
        import(&store, Platform::Switch, "keys", &file("renamed.txt", keys)).unwrap();
        assert_eq!(fs::read(store.data.join("eden/keys/prod.keys")).unwrap(), keys);

        assert!(import(&store, Platform::Ps3, "licence", &file("a.rap", b"short")).is_err());
        import(&store, Platform::Ps3, "licence", &file("a.rap", &[7; 16])).unwrap();
        assert!(import(&store, Platform::Ps3, "firmware", &file("x.pup", b"not one")).unwrap_err().to_string().contains("firmware"));

        // A firmware replaces the older one only when it is complete.
        let parts = |name: &str, n: usize| {
            let d = dir.join(name);
            fs::create_dir_all(&d).unwrap();
            (0..n).for_each(|i| fs::write(d.join(format!("{name}{i}.nca")), b"x").unwrap());
            d
        };
        import(&store, Platform::Switch, "folder", &parts("old", 120)).unwrap();
        assert!(import(&store, Platform::Switch, "folder", &parts("few", 20)).is_err());
        assert_eq!(switch_firmware(&store), Some(120));
        import(&store, Platform::Switch, "folder", &parts("new", 130)).unwrap();
        assert_eq!(switch_firmware(&store), Some(130));
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn reads_ps3_names() {
        // Two texts: CATEGORY and TITLE.
        let mut b = b"\0PSF\x01\x01\0\0".to_vec();
        for n in [52u32, 68, 2] {
            b.extend(n.to_le_bytes());
        }
        for (key, len, at) in [(0u16, 3u32, 0u32), (9, 5, 4)] {
            b.extend(key.to_le_bytes());
            b.extend([4, 2]);
            [len, 8, at].iter().for_each(|n| b.extend(n.to_le_bytes()));
        }
        b.extend(b"CATEGORY\0TITLE\0\0DG\0\0Game\0\0\0\0");
        assert_eq!(sfo_value(&b, "CATEGORY").as_deref(), Some("DG"));
        assert_eq!(sfo_value(&b, "TITLE").as_deref(), Some("Game"));
        assert_eq!(sfo_value(&b, "OTHER"), None);
    }
}
