//! Starts Windows games through umu and Proton, each in its own environment and with its own log.
use crate::store::{Meta, Store, safe};
use crate::{Game, Need, Platform, console, pc, steam};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use std::{fs, io, io::Write};

pub fn prefix(store: &Store, id: &str) -> PathBuf {
    store.data.join("prefixes").join(safe(id))
}
pub fn log_file(store: &Store, game: &Game) -> PathBuf {
    let name = console::of(game.platform).map_or_else(|| safe(&game.id), |c| c.part.into());
    store.data.join("logs").join(format!("{name}.log"))
}
pub fn exe(game: &Game, meta: &Meta) -> Option<PathBuf> {
    meta.exe.clone().or(game.exe.clone())
}

/// What every start needs; the player's own choices win over it.
fn automatic(game: &Game, meta: &Meta) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    if exe(game, meta).is_some_and(|e| pc::is_32bit(&e)) {
        // Uses the normal 64-bit graphics drivers: Arch has no 32-bit ones without multilib.
        env.insert("PROTON_USE_WOW64".into(), "1".into());
    }
    if own_media_library(exe(game, meta)) {
        env.insert("WINEDLLOVERRIDES".into(), "mf=b".into());
    }
    env
}
/// Some copies bring an old mf.dll that lacks what Proton's video decoders call: the game then crashes at its first video.
fn own_media_library(exe: Option<PathBuf>) -> bool {
    let dir = exe.as_deref().and_then(Path::parent).and_then(|d| fs::read_dir(d).ok());
    dir.into_iter().flatten().flatten().any(|f| f.file_name().eq_ignore_ascii_case("mf.dll"))
}

/// The Steam library a game is in: the folder that holds `steamapps`.
pub fn library(game: &Game) -> Option<&Path> {
    game.path.ancestors().find(|p| p.join("steamapps").is_dir())
}
/// Whether this start goes through the Steam program.
pub fn uses_steam(game: &Game, meta: &Meta) -> bool {
    let wants = game.needs.iter().any(|n| matches!(n, Need::Steam | Need::MaybeSteam));
    game.platform == Platform::Pc && meta.steam_id.is_some() && steam::installed() && meta.steam.unwrap_or(wants && game.id.starts_with("steam-"))
}
fn logging(c: &mut Command, meta: &Meta) {
    c.env("WINEDEBUG", if meta.full_log { "+timestamp,+pid,+tid,+loaddll,+debugstr,+seh,+threadname" } else { "+timestamp,+pid,+loaddll,+debugstr" })
        .env("DXVK_LOG_LEVEL", "info")
        .env("VKD3D_DEBUG", "warn");
}
/// Proton looks for newer upscaler files in the internet at every start, even when none are used: up to ten seconds
/// on a slow connection. Only for games whose player chose one.
fn no_waiting(c: &mut Command, meta: &Meta) {
    let words = ["DLSS", "STREAMLINE", "XESS", "FSR4", "FFX", "MLFG", "OPTISCALER"];
    if !meta.env.keys().any(|k| words.iter().any(|w| k.contains(w))) {
        c.env("PROTONFIXES_DISABLE_UPSCALERS", "1").env("FSR4_UPGRADE", "0").env("MLFG_UPGRADE", "0");
    }
}
/// umu asks for a newer runtime at every start and waits for the answer. Once a week is enough.
fn runtime_is_fresh(store: &Store) -> bool {
    let data = store.fs.join("umu/data");
    // umu's own mark of a complete download. Without it, it must be able to download.
    let Some(mark) = fs::read_dir(data.join("umu")).into_iter().flatten().flatten().map(|d| d.path().join(".installed.ok")).find(|m| m.is_file()) else { return false };
    let stamp = data.join("korogame-asked");
    let fresh = [&mark, &stamp].iter().any(|f| fs::metadata(f).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a < Duration::from_secs(7 * 86400)));
    if !fresh {
        let _ = fs::write(stamp, "");
    }
    fresh
}
/// Proton the way Steam itself starts it: umu would cut the connection to the Steam program.
fn proton_with_steam(store: &Store, game: &Game, meta: &Meta) -> io::Result<Command> {
    let prefix = prefix(store, &game.id);
    fs::create_dir_all(&prefix)?;
    // The same layout as umu's, so both ways share one environment and its saved games.
    if fs::symlink_metadata(prefix.join("pfx")).is_err() {
        std::os::unix::fs::symlink(".", prefix.join("pfx"))?;
    }
    let proton = fs::canonicalize(store.fs.join("proton").join(meta.proton.as_deref().unwrap_or("current")))?;
    let runtime = fs::read_dir(store.fs.join("umu/data/umu"))?.flatten().map(|d| d.path()).filter(|d| d.join("_v2-entry-point").is_file()).max();
    let runtime = runtime.ok_or_else(|| io::Error::other("the PC core is not complete: rebuild it in Cores"))?;
    let id = meta.steam_id.unwrap_or(0).to_string();
    let tools = format!("{}:{}", proton.display(), runtime.display());
    let library = library(game).unwrap_or(&game.path);
    let mut c = Command::new(runtime.join("_v2-entry-point"));
    c.arg("--verb=waitforexitandrun").arg("--").arg(proton.join("proton")).arg("waitforexitandrun");
    c.env("STEAM_COMPAT_DATA_PATH", &prefix)
        .env("STEAM_COMPAT_SHADER_PATH", prefix.join("shadercache"))
        .env("STEAM_COMPAT_CLIENT_INSTALL_PATH", steam::folder())
        .env("STEAM_COMPAT_INSTALL_PATH", &game.path)
        .env("STEAM_COMPAT_LIBRARY_PATHS", library)
        .env("STEAM_COMPAT_TOOL_PATHS", &tools)
        .env("STEAM_COMPAT_MOUNTS", &tools)
        .env("STEAM_COMPAT_APP_ID", &id)
        .env("SteamAppId", &id)
        .env("SteamGameId", &id);
    logging(&mut c, meta);
    no_waiting(&mut c, meta);
    c.env("W_CACHE", crate::ubisoft::downloads(store));
    c.envs(automatic(game, meta)).envs(&meta.env);
    Ok(c)
}

/// Processes working in a game's environment, with their names.
fn processes(store: &Store, id: &str) -> Vec<(i32, String)> {
    let prefix = prefix(store, id);
    let mine = |e: &[u8]| {
        let e = String::from_utf8_lossy(e);
        let value = e.strip_prefix("WINEPREFIX=").or(e.strip_prefix("STEAM_COMPAT_DATA_PATH="));
        value.is_some_and(|v| Path::new(v) == prefix || Path::new(v) == prefix.join("pfx"))
    };
    fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|d| {
        let pid = d.file_name().to_str()?.parse().ok()?;
        let env = fs::read(d.path().join("environ")).ok()?;
        env.split(|b| *b == 0).any(mine).then(|| (pid, fs::read_to_string(d.path().join("comm")).unwrap_or_default().trim().to_string()))
    }).collect()
}
/// Reads what every Windows game needs from the disk before one is started: slow on a hard disk.
/// `go_on` is asked all the time: a game that starts needs the disk for itself.
pub fn warm(store: &Store, go_on: impl Fn() -> bool) {
    let proton = store.fs.join("proton/current/files");
    let mut dirs: Vec<PathBuf> = ["lib/wine/x86_64-windows", "lib/wine/i386-windows", "lib/wine/i386-unix", "lib/wine/x86_64-unix", "lib/wine/dxvk", "lib/wine/vkd3d-proton", "bin"].iter().map(|d| proton.join(d)).collect();
    dirs.extend(fs::read_dir(store.fs.join("umu/data/umu")).into_iter().flatten().flatten().map(|d| d.path()).filter(|d| d.join("_v2-entry-point").is_file()));
    let (mut buffer, mut left) = (vec![0u8; 1 << 20], 2u64 << 30);
    while let Some(d) = dirs.pop() {
        for e in fs::read_dir(d).into_iter().flatten().flatten() {
            let Ok(kind) = e.file_type() else { continue }; // links are not followed
            if kind.is_dir() {
                dirs.push(e.path());
            } else if kind.is_file() && let Ok(mut f) = fs::File::open(e.path()) {
                while let Ok(n @ 1..) = io::Read::read(&mut f, &mut buffer) {
                    left = left.saturating_sub(n as u64);
                    if left == 0 || !go_on() {
                        return;
                    }
                }
            }
        }
    }
}
/// What these programs have in memory, in bytes.
pub fn memory(pids: impl IntoIterator<Item = i32>) -> u64 {
    let of = |pid: i32| fs::read_to_string(format!("/proc/{pid}/status")).ok()?.lines().find_map(|l| l.strip_prefix("VmRSS:")?.trim().split(' ').next()?.parse::<u64>().ok());
    pids.into_iter().filter_map(of).sum::<u64>() << 10
}
/// The launcher stays until the game ends; Wine's own services may stay longer and do not count.
pub fn running(store: &Store, id: &str) -> bool {
    processes(store, id).iter().any(|(_, name)| name.starts_with("python") || name.starts_with("umu-run") || name.starts_with("proton"))
}
/// Ends everything in a game's environment: first asked, then forced.
pub fn stop(store: &Store, id: &str) {
    let _ = freeze(store, id, false); // a frozen game cannot close
    for (signal, wait) in [("-TERM", 25), ("-KILL", 10)] {
        let all: Vec<String> = processes(store, id).iter().map(|p| p.0.to_string()).collect();
        if all.is_empty() {
            return;
        }
        let _ = Command::new("kill").arg(signal).args(&all).stderr(Stdio::null()).status();
        for _ in 0..wait {
            std::thread::sleep(Duration::from_millis(200));
            if processes(store, id).is_empty() {
                return;
            }
        }
    }
}

/// Proton with this game's environment; the program and its arguments are still missing.
fn proton(store: &Store, game: &Game, meta: &Meta) -> io::Result<Command> {
    let prefix = prefix(store, &game.id);
    fs::create_dir_all(&prefix)?;
    let proton = store.fs.join("proton").join(meta.proton.as_deref().unwrap_or("current"));
    // Proton files its fixes under the plain Steam number.
    let id = meta.steam_id.map(|i| i.to_string()).unwrap_or_else(|| "umu-default".into());
    let mut c = Command::new(store.fs.join("umu/current/umu-run"));
    c.env("WINEPREFIX", prefix)
        .env("PROTONPATH", fs::canonicalize(proton)?)
        .env("GAMEID", id)
        .env("STORE", if meta.steam_id.is_some() { "steam" } else { "none" })
        // umu's runtime is large: keep it off the system partition.
        .env("XDG_DATA_HOME", store.fs.join("umu/data"));
    if runtime_is_fresh(store) {
        c.env("UMU_HTTP_TIMEOUT", "0.05").env("UMU_HTTP_RETRIES", "0"); // it has no switch that saves the question itself
    }
    logging(&mut c, meta);
    no_waiting(&mut c, meta);
    c.env("W_CACHE", crate::ubisoft::downloads(store));
    c.envs(automatic(game, meta)).envs(&meta.env);
    Ok(c)
}

pub fn command(store: &Store, game: &Game, meta: &Meta) -> io::Result<Command> {
    let exe = exe(game, meta).ok_or_else(|| io::Error::other("no program chosen: pick one in Proton settings"))?;
    if !exe.is_file() {
        return Err(io::Error::other(format!("{} is missing", exe.display())));
    }
    let mut c = if uses_steam(game, meta) { proton_with_steam(store, game, meta)? } else { proton(store, game, meta)? };
    c.current_dir(exe.parent().unwrap_or(&game.path)).arg(exe).args(&meta.args);
    Ok(c)
}

/// winecfg, winetricks and the like, inside the game's environment.
pub fn tool(store: &Store, game: &Game, meta: &Meta, args: &[&str]) -> io::Result<Child> {
    let mut c = proton(store, game, meta)?;
    c.args(args);
    launch(store, game, meta, c)
}

pub fn start(store: &Store, game: &Game, meta: &Meta) -> io::Result<Child> {
    if running(store, &game.id) {
        return Err(io::Error::other("this game is already running"));
    }
    let c = command(store, game, meta)?;
    launch(store, game, meta, c)
}

fn launch(store: &Store, game: &Game, meta: &Meta, c: Command) -> io::Result<Child> {
    let path = log_file(store, game);
    let _ = fs::rename(&path, path.with_extension("old.log"));
    // Appending: `watch` may shorten the file while the game writes.
    let mut log = fs::File::options().create(true).append(true).open(&path)?;
    writeln!(log, "=== Korogame: {}  ({})", meta.title.as_ref().unwrap_or(&game.title), game.id)?;
    writeln!(log, "=== started {}", chrono_now())?;
    writeln!(log, "=== folder  {}", game.path.display())?;
    writeln!(log, "=== needs   {:?}", game.needs)?;
    writeln!(log, "=== command {:?} {:?}", c.get_program(), c.get_args().collect::<Vec<_>>())?;
    for (k, v) in c.get_envs() {
        writeln!(log, "=== env     {}={}", k.display(), v.unwrap_or_default().display())?;
    }
    let mut c = in_group(store, &game.id, c);
    c.stdin(Stdio::null()).stdout(log.try_clone()?).stderr(log).spawn()
}

// ---- pausing: every start is one group of processes (a systemd scope), which Linux can freeze as a whole
const GROUP: &str = "korogame-game-";
/// Tells the groups of a test copy from those of the real Korogame.
fn group_prefix(store: &Store) -> String {
    let n = store.data.to_string_lossy().bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    format!("{GROUP}{:08x}-", n as u32)
}
fn user_runtime() -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let dir = PathBuf::from(format!("/run/user/{}", fs::metadata("/proc/self").ok()?.uid()));
    dir.join("systemd/private").exists().then_some(dir)
}
fn in_group(store: &Store, id: &str, mut c: Command) -> Command {
    crate::pads::only_ours(&mut c);
    let Some(runtime) = user_runtime() else { return c }; // starts all the same, but cannot be paused
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let mut g = Command::new("systemd-run");
    g.args(["--user", "--scope", "--collect", "--quiet"]).arg(format!("--unit={}{}-{now}", group_prefix(store), safe(id)));
    // systemd-run needs the login's own folder; the game gets back what Korogame has.
    g.arg("env").arg(match std::env::var("XDG_RUNTIME_DIR") {
        Ok(d) => format!("XDG_RUNTIME_DIR={d}"),
        Err(_) => "--unset=XDG_RUNTIME_DIR".into(),
    });
    g.arg(c.get_program()).args(c.get_args());
    for (k, v) in c.get_envs() {
        match v {
            Some(v) => g.env(k, v),
            None => g.env_remove(k),
        };
    }
    g.env("XDG_RUNTIME_DIR", runtime);
    if let Some(d) = c.get_current_dir() {
        g.current_dir(d);
    }
    g
}
/// The folder of a process's group, if Korogame made it.
fn group_of(store: &Store, cgroup: &str) -> Option<PathBuf> {
    let path = cgroup.lines().find_map(|l| l.strip_prefix("0::/"))?;
    let mut out = PathBuf::from("/sys/fs/cgroup");
    for part in path.split('/') {
        out.push(part);
        if part.starts_with(&group_prefix(store)) {
            return Some(out);
        }
    }
    None
}
fn set_frozen(group: &Path, on: bool) -> io::Result<()> {
    fs::write(group.join("cgroup.freeze"), if on { "1" } else { "0" })?;
    let want = if on { "frozen 1" } else { "frozen 0" };
    for _ in 0..200 {
        if fs::read_to_string(group.join("cgroup.events"))?.contains(want) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Err(io::Error::other("the game did not stop in time"))
}
/// Stops a game in the middle of what it does, or lets it go on.
pub fn freeze(store: &Store, id: &str, on: bool) -> io::Result<()> {
    let mut groups: Vec<PathBuf> = processes(store, id).iter().filter_map(|p| group_of(store, &fs::read_to_string(format!("/proc/{}/cgroup", p.0)).ok()?)).collect();
    groups.sort();
    groups.dedup();
    if groups.is_empty() {
        return Err(io::Error::other("this game cannot be paused"));
    }
    for g in &groups {
        if let Err(e) = set_frozen(g, on) {
            if on {
                groups.iter().for_each(|g| drop(set_frozen(g, false)));
            }
            return Err(e);
        }
    }
    guard(id, on.then_some(groups));
    Ok(())
}
/// A small shell that waits for the end of Korogame, however that comes, and then wakes the games that are paused.
fn guard(id: &str, groups: Option<Vec<PathBuf>>) {
    use std::os::unix::process::CommandExt;
    type Paused = std::collections::BTreeMap<String, Vec<PathBuf>>;
    static GUARD: std::sync::Mutex<(Option<Child>, Paused)> = std::sync::Mutex::new((None, Paused::new()));
    let mut now = GUARD.lock().unwrap();
    match groups {
        Some(g) => drop(now.1.insert(id.to_string(), g)),
        None => drop(now.1.remove(id)),
    }
    now.1.retain(|_, g| g.iter().any(|g| g.exists()));
    // The new one starts before the old one ends. An old one that ends wakes all it knew, so it is killed instead.
    let new = (!now.1.is_empty()).then(|| {
        let mut c = Command::new("sh");
        c.args(["-c", r#"read -r x; for g; do [ -e "$g/cgroup.freeze" ] && echo 0 >"$g/cgroup.freeze"; done"#, "korogame-guard"]).args(now.1.values().flatten());
        c.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0).spawn().ok()
    });
    if let Some(mut old) = std::mem::replace(&mut now.0, new.flatten()) {
        let _ = old.kill();
        let _ = old.wait();
    }
}
/// Nothing may stay frozen without Korogame: also after a crash.
pub fn thaw_all(store: &Store) {
    let mut dirs = vec![];
    if let Some(r) = user_runtime() {
        let uid = r.file_name().unwrap_or_default().to_string_lossy().into_owned();
        dirs.push(PathBuf::from(format!("/sys/fs/cgroup/user.slice/user-{uid}.slice/user@{uid}.service")));
    }
    while let Some(d) = dirs.pop() {
        for e in fs::read_dir(d).into_iter().flatten().flatten().filter(|e| e.path().is_dir()) {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with(&group_prefix(store)) {
                let _ = set_frozen(&e.path(), false);
            } else if name.ends_with(".slice") {
                dirs.push(e.path());
            }
        }
    }
}
/// Games that talk to others all the time break when they stop.
pub fn can_pause(game: &Game, meta: &Meta) -> bool {
    meta.pause.unwrap_or(!game.needs.contains(&Need::AntiCheat))
}
/// Numbers of the processes of a game, for finding its window.
pub fn numbers(store: &Store, id: &str) -> Vec<i32> {
    processes(store, id).into_iter().map(|p| p.0).collect()
}
/// A warning when another game may not fit beside a paused one.
pub fn room() -> Option<String> {
    let gb = |n: u64| n as f64 / (1u64 << 30) as f64;
    let memory = fs::read_to_string("/proc/meminfo").ok()?.lines().find_map(|l| l.strip_prefix("MemAvailable:")?.trim().split(' ').next()?.parse::<u64>().ok())? << 10;
    let mut out = vec![];
    if gb(memory) < 8.0 {
        out.push(format!("{:.0} GB of memory", gb(memory)));
    }
    let number = |d: &Path, f: &str| fs::read_to_string(d.join("device").join(f)).ok()?.trim().parse::<u64>().ok();
    let cards = fs::read_dir("/sys/class/drm").into_iter().flatten().flatten();
    let free = cards.filter_map(|c| Some((number(&c.path(), "mem_info_vram_total")?, number(&c.path(), "mem_info_vram_used")?))).max().map(|(t, u)| t.saturating_sub(u));
    if let Some(f) = free.filter(|f| gb(*f) < 5.0) {
        out.push(format!("{:.0} GB of graphics memory", gb(f)));
    }
    (!out.is_empty()).then(|| format!("Only {} left beside the paused game", out.join(" and ")))
}

fn chrono_now() -> String {
    Command::new("date").arg("+%F %T").output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}

#[derive(Serialize)]
pub struct Ended {
    pub id: String,
    pub seconds: u64,
    pub text: Vec<String>,
}

/// Waits for a game to end and says what its log shows.
pub fn watch(store: &Store, game: &Game, mut child: Child) -> Ended {
    let begin = Instant::now();
    let path = log_file(store, game);
    let status = loop {
        match child.try_wait() {
            Ok(None) => {}
            Ok(Some(s)) => break s.to_string(),
            Err(e) => break e.to_string(),
        }
        if fs::metadata(&path).is_ok_and(|m| m.len() > 200 << 20) {
            let _ = fs::File::options().write(true).open(&path).and_then(|f| f.set_len(0)); // a game that floods its log
        }
        std::thread::sleep(Duration::from_millis(500));
    };
    let seconds = begin.elapsed().as_secs();
    let text = diagnose(&read_log(&path));
    if let Ok(mut f) = fs::File::options().append(true).open(&path) {
        let _ = writeln!(f, "\n=== ended after {seconds} s, {status}");
        for t in &text {
            let _ = writeln!(f, "=== {t}");
        }
    }
    Ended { id: game.id.clone(), seconds, text }
}

pub fn read_log(path: &Path) -> String {
    String::from_utf8_lossy(&fs::read(path).unwrap_or_default()).into_owned()
}

/// Known causes in a log, in words.
pub fn diagnose(log: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut say = |t: String| if !out.contains(&t) { out.push(t) };
    for l in log.lines().filter(|l| !l.starts_with("===")) {
        let has = |t: &str| l.contains(t);
        if has("Failed to create Vulkan instance") || has("Unable to initialize OpenGL") || has("suitable pixel format") {
            say("The game found no graphics driver. For a 32-bit game, set \"32-bit games\" to 64-bit drivers".into());
        } else if has("Unable to load Steam") || has("SteamAPI_Init(): ") && has("failed") || has("SteamAPI_Init() failed") {
            say("The game asked for Steam and did not find it".into());
        } else if has("LaunchGTAIV.exe") && has("RMN60") {
            say("The game must be started with LaunchGTAIV.exe".into());
        } else if has("import_dll Library ") && has(" not found") && !has("steamclient") {
            let name = l.split("Library ").nth(1).and_then(|r| r.split(' ').next()).unwrap_or("?");
            say(format!("The file {name} is missing: a component from Game environment may bring it"));
        } else if has("Unhandled exception: ") && !has("handling") {
            say(format!("The game crashed: {}", l.split("Unhandled exception: ").nth(1).unwrap_or("").trim()));
        } else if has("failed to delay load ") {
            let name = l.split("delay load ").nth(1).and_then(|r| r.split(".dll").next()).unwrap_or("?");
            say(format!("The game brings its own {name}.dll, which is too old. Under Other variables, add WINEDLLOVERRIDES={name}=b"));
        } else if has("No space left on device") {
            say("The disk is full".into());
        } else if has("umu has not been setup") {
            say("The PC core is not complete: rebuild it in Cores".into());
        }
    }
    if log.contains("Rockstar Games\\\\Launcher\\\\Launcher.exe") && !["GTA5.exe", "RDR2.exe", "GTAIV.exe"].iter().any(|e| log.contains(&format!("\\\\{e}\" at"))) {
        out.push("Only the Rockstar launcher ran, not the game: sign in there, and start a Steam copy through Steam".into());
    }
    out.truncate(5);
    out
}

#[derive(Serialize)]
pub struct Advice {
    /// 0 to 3: unknown, guess, likely, confirmed.
    pub confidence: u8,
    pub text: Vec<String>,
    /// Settings that differ from the automatic ones.
    pub env: BTreeMap<String, String>,
}

/// Started with Korogame in its test desktop on 2026-12-23, by Steam number (0: by id) .
const TRIED: [(&str, &str); 7] = [
    ("12210", "ran for minutes and closed without errors"),
    ("367520", "reached its menu, without Steam"),
    ("8870", "played its opening, without Steam"),
    ("233270", "reached its title screen, without Ubisoft Connect"),
    ("238320", "reached its first screen, without Steam"),
    ("2210", "reached its first screen"),
    ("pc-halo2", "played its opening and reached its title screen"),
];

/// The best known settings for this game, why, and how sure that is.
pub fn advice(store: &Store, game: &Game, meta: &Meta) -> Advice {
    let (mut text, mut env, mut confidence) = (vec![], BTreeMap::new(), 0);
    let exe = exe(game, meta);
    if exe.as_ref().is_some_and(|e| pc::is_32bit(e)) {
        text.push("32-bit game: runs on the 64-bit graphics drivers (automatic)".into());
        confidence = 1;
    }
    if own_media_library(exe.clone()) {
        text.push("Brings an old copy of a Windows media library: Korogame uses Proton's instead (automatic)".into());
        confidence = 1;
    }
    let number = meta.steam_id.map(|i| i.to_string());
    if let Some((_, how)) = TRIED.iter().find(|(id, _)| Some(*id) == number.as_deref() || *id == game.id) {
        text.push(format!("Tested with Korogame: {how}"));
        confidence = 2;
    }
    if let Some(id) = &number {
        let fix = store.fs.join("proton/current/protonfixes/gamefixes-steam").join(format!("{id}.py"));
        if let Ok(code) = fs::read_to_string(fix) {
            let what: Vec<String> = code.lines().map(str::trim).filter_map(|l| l.strip_prefix("util.")).map(|l| l.replace(['\'', '"', ')'], "").replace('(', " ").replace('_', " ")).take(3).collect();
            text.push(format!("Proton has a fix for this game and applies it by itself{}", if what.is_empty() { String::new() } else { format!(": {}", what.join(", ")) }));
            confidence = 2;
        }
        let url = format!("https://www.protondb.com/api/v1/reports/summaries/{id}.json");
        let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(8))).user_agent("korogame/0.1").build().into();
        if let Some(v) = agent.get(&url).call().ok().and_then(|mut r| r.body_mut().read_json::<serde_json::Value>().ok()) {
            let (tier, total) = (v["tier"].as_str().unwrap_or("pending"), v["total"].as_u64().unwrap_or(0));
            text.push(format!("ProtonDB: {tier}, from {total} players"));
            if matches!(tier, "platinum" | "gold" | "native") && total >= 10 {
                confidence = 2;
            }
        }
    }
    // Programs of that time were never tried with this many processor threads.
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    if threads > 16 && meta.year.or(game.year).is_some_and(|y| y < 2012) {
        text.push(format!("Older than 2012: shows the game 8 of your {threads} processor threads, more can crash such games"));
        env.insert("WINE_CPU_TOPOLOGY".into(), topology(8));
        confidence = confidence.max(1);
    }
    let last = read_log(&log_file(store, game));
    text.extend(diagnose(&last).into_iter().map(|t| format!("Last start: {t}")));
    match meta.works {
        Some(true) => {
            confidence = 3;
            text.insert(0, "You confirmed the present settings".into());
        }
        Some(false) => text.push("You marked it as not working: try the settings below one at a time".into()),
        None => {}
    }
    if game.needs.contains(&Need::Steam) {
        if uses_steam(game, meta) {
            text.push("Protected by Steam: Korogame starts it through the Steam program".into());
        } else {
            confidence = 0;
            text.push("Protected by Steam: install the Steam program in System > Settings > Steam".into());
        }
    }
    if text.is_empty() {
        text.push("Nothing known yet: start it, then mark the result below".into());
    }
    Advice { confidence, text, env }
}

/// "8:0,1,2,3,4,5,6,7"
pub fn topology(n: usize) -> String {
    format!("{n}:{}", (0..n).map(|i| i.to_string()).collect::<Vec<_>>().join(","))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explains_logs() {
        let d = diagnose("=== Failed to create Vulkan instance\n12:err:module:import_dll Library xlive.dll (which is needed by L\"C:\") not found\nUnhandled exception: page fault on read access\nerr: DxvkInstance::createInstance: Failed to create Vulkan instance\n");
        assert_eq!(d.len(), 3);
        assert!(d[0].contains("xlive.dll") && d[1].contains("page fault") && d[2].contains("graphics driver"));
        assert!(diagnose("[0140:] EXCEPTION handling: System.ComponentModel.Win32Exception").is_empty());
        assert!(diagnose("1:err:module:DelayLoadFailureHook failed to delay load mf.dll.MFCreate")[0].contains("WINEDLLOVERRIDES=mf=b"));
        assert!(diagnose(r#"Loaded L"C:\\Program Files\\Rockstar Games\\Launcher\\Launcher.exe" at 0"#)[0].contains("Rockstar"));
        assert_eq!(topology(4), "4:0,1,2,3");
    }
    #[test]
    fn finds_groups() {
        let s = Store { fs: "/a".into(), data: "/a/data".into() };
        let unit = format!("{}pc-x-1.scope", group_prefix(&s));
        assert_eq!(group_of(&s, &format!("0::/user.slice/app.slice/{unit}/inner\n")), Some(PathBuf::from(format!("/sys/fs/cgroup/user.slice/app.slice/{unit}"))));
        assert_eq!(group_of(&s, "0::/user.slice/app-firefox.scope\n"), None);
        let other = Store { fs: "/a".into(), data: "/b/data".into() };
        assert_eq!(group_of(&other, &format!("0::/{unit}\n")), None);
    }
    #[test]
    fn keeps_several_games_paused() {
        let dir = std::env::temp_dir().join(format!("korogame-several-{}", std::process::id()));
        let s = Store { fs: dir.clone(), data: dir.join("data") };
        if user_runtime().is_none() {
            return;
        }
        let ids = ["pc-one", "pc-two"];
        let mut children = ids.map(|id| {
            let mut c = Command::new("sleep");
            c.arg("30").env("WINEPREFIX", prefix(&s, id));
            in_group(&s, id, c).spawn().unwrap()
        });
        let group = |c: &Child| group_of(&s, &fs::read_to_string(format!("/proc/{}/cgroup", c.id())).unwrap_or_default());
        for _ in 0..100 {
            if children.iter().all(|c| group(c).is_some()) && ids.iter().all(|id| !numbers(&s, id).is_empty()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let events = [0, 1].map(|i| group(&children[i]).unwrap().join("cgroup.events"));
        let frozen = || {
            std::thread::sleep(Duration::from_millis(150));
            [0, 1].map(|i| fs::read_to_string(&events[i]).unwrap_or_default().contains("frozen 1"))
        };
        freeze(&s, ids[0], true).unwrap();
        freeze(&s, ids[1], true).unwrap();
        let both = frozen();
        freeze(&s, ids[1], false).unwrap();
        let first = frozen();
        thaw_all(&s);
        ids.iter().for_each(|id| stop(&s, id));
        children.iter_mut().for_each(|c| drop(c.wait()));
        assert_eq!((both, first), ([true, true], [true, false]));
    }
    #[test]
    fn freezes_and_thaws() {
        let dir = std::env::temp_dir().join(format!("korogame-freeze-{}", std::process::id()));
        let s = Store { fs: dir.clone(), data: dir.join("data") };
        if user_runtime().is_none() {
            return;
        }
        let mut c = Command::new("sleep");
        c.arg("30").env("WINEPREFIX", prefix(&s, "pc-test"));
        let mut child = in_group(&s, "pc-test", c).spawn().unwrap();
        let state = |id: u32| fs::read_to_string(format!("/proc/{id}/cgroup")).unwrap_or_default();
        for _ in 0..100 {
            if group_of(&s, &state(child.id())).is_some() && !numbers(&s, "pc-test").is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let events = group_of(&s, &state(child.id())).unwrap().join("cgroup.events");
        freeze(&s, "pc-test", true).unwrap();
        let frozen = fs::read_to_string(&events).unwrap();
        thaw_all(&s);
        let thawed = fs::read_to_string(&events).unwrap();
        stop(&s, "pc-test");
        let _ = child.wait();
        assert!(frozen.contains("frozen 1") && thawed.contains("frozen 0"));
        assert!(freeze(&s, "pc-test", true).is_err());
    }
}
