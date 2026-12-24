//! The menus behind a game: rows with values, drawn by the interface and changed one at a time.
use crate::store::Store;
use crate::console::{self, ini_get, ini_put};
use crate::{Game, Platform, online, run, saves, steam};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::{fs, io};

type Res = io::Result<Value>;
fn err<T>(t: impl Into<String>) -> io::Result<T> {
    Err(io::Error::other(t.into()))
}
pub fn choice(key: &str, label: &str, value: &str, options: &[(&str, &str)], help: &str) -> Value {
    json!({ "kind": "choice", "key": key, "label": label, "value": value, "options": options, "help": help })
}
pub fn text(key: &str, label: &str, value: &str, help: &str) -> Value {
    json!({ "kind": "text", "key": key, "label": label, "value": value, "help": help })
}
pub fn action(key: &str, label: &str, help: &str) -> Value {
    json!({ "kind": "action", "key": key, "label": label, "help": help })
}
/// Stands above the rows of one kind. `own`: a name, which is never translated.
pub fn heading(label: &str, own: bool) -> Value {
    json!({ "kind": "head", "label": label, "own": own })
}
/// Asks before it is done.
pub fn careful(key: &str, label: &str, help: &str) -> Value {
    json!({ "kind": "action", "key": key, "label": label, "help": help, "confirm": true })
}
pub fn open(sheet: &str, label: &str, help: &str) -> Value {
    json!({ "kind": "open", "sheet": sheet, "label": label, "help": help })
}
/// mode: dir, exe or image.
fn file(key: &str, label: &str, value: &str, mode: &str, from: &Path, help: &str) -> Value {
    json!({ "kind": "file", "key": key, "label": label, "value": value, "mode": mode, "from": from, "help": help })
}

pub fn show(store: &Store, sheet: &str, game: Option<&Game>) -> Res {
    match (sheet, game) {
        ("settings", Some(g)) if g.platform == Platform::Pc => pc_settings(store, g),
        ("settings", Some(g)) => emulator_settings(store, g.platform, Some(g).filter(|_| console::own_settings(g.platform))),
        ("platforms", _) => Ok(platforms(store)),
        ("sounds", _) => Ok(sounds(store)),
        ("language", _) => Ok(json!({ "title": "Language", "lines": [], "rows": [choice("lang", "Language", store.ui().lang.as_deref().unwrap_or(""), &[("", "Automatic"), ("en", "English"), ("es", "Español")], "Automatic: the language of the system")] })),
        ("data", Some(g)) if g.platform == Platform::Pc => pc_data(store, g),
        ("data", Some(g)) if g.platform == Platform::Ps2 => ps2_data(store, g),
        ("data", Some(g)) => console_data(g),
        ("cover", Some(g)) => cover(store, g),
        ("covers", Some(g)) => covers(store, g, &store.meta(&g.id).title.unwrap_or(g.title.clone())),
        ("steam", _) => Ok(steam_sheet(store)),
        ("log", Some(g)) => log(store, g),
        ("add", _) => Ok(add(store)),
        ("saves", _) => saves_sheet(),
        ("saves-in", _) => err("choose a file first"),
        (s, _) => match (s.strip_prefix("import-").and_then(Platform::from_key), Platform::from_key(s)) {
            (Some(p), _) => Ok(imports(store, p)),
            (_, Some(p)) if p != Platform::Pc => emulator_settings(store, p, None),
            _ => err("no such menu"),
        },
    }
}

pub fn set(store: &Store, sheet: &str, game: Option<&Game>, key: &str, value: &str) -> Res {
    let note = match (sheet, game) {
        ("settings", Some(g)) if g.platform == Platform::Pc => set_pc(store, g, key, value)?,
        ("settings", Some(g)) => set_emulator(store, g.platform, Some(g).filter(|_| console::own_settings(g.platform)), key, value)?,
        ("platforms", _) => set_platform(store, key, value)?,
        ("sounds", _) if key == "volume" => {
            let mut ui = store.ui();
            ui.sound = value.parse().ok();
            store.save_ui(&ui)?;
            String::new()
        }
        ("language", _) => {
            let mut ui = store.ui();
            ui.lang = Some(value.to_string()).filter(|v| !v.is_empty());
            store.save_ui(&ui)?;
            String::new()
        }
        ("data", Some(g)) if g.platform == Platform::Pc => do_pc_data(store, g, key)?,
        ("data", Some(g)) if g.platform == Platform::Ps2 => do_ps2_data(store, g, key, value)?,
        ("data", Some(g)) => do_console_data(store, g, key)?,
        ("cover", Some(g)) => set_cover(store, g, key, value)?,
        ("covers", Some(g)) if key == "search" => return Ok(json!({ "note": "", "sheet": covers(store, g, value)? })),
        ("covers", Some(g)) if key == "found" => {
            online::import_cover(store, &g.id, &online::picture(value)?)?;
            let mut m = store.meta(&g.id);
            // Those pictures show the whole front of the case.
            m.whole = Some(value.contains("/ps2-covers/"));
            store.save_meta(&g.id, &m)?;
            return Ok(json!({ "note": "This is the cover now", "sheet": cover(store, g)? }));
        }
        ("steam", _) => set_steam(store, key, value)?,
        ("saves", _) if key == "import" => return Ok(json!({ "note": "Every file in it is complete", "sheet": saves_in(store, Path::new(value))?, "name": "saves-in" })),
        ("saves", _) => match key {
            "export" => saves::export(store, None, &saves::export_dir())?,
            "open" => match saves::open_windows()? {
                saves::Windows::Open { .. } => "Open, for reading only".into(),
                _ => return err("there is no Windows on that partition"),
            },
            "bring" => bring_all(store)?,
            "folder" => show_folder(&saves::export_dir())?,
            k => match k.strip_prefix("card:") {
                Some(c) => saves::take_card(store, Path::new(c))?,
                None => return err("unknown action"),
            },
        },
        ("saves-in", _) => {
            let only = key.strip_prefix("one:");
            return Ok(json!({ "note": saves::restore(store, Path::new(value), only)?, "sheet": saves_in(store, Path::new(value))? }));
        }
        ("add", _) => {
            let id = store.add(key, Path::new(value))?;
            return Ok(json!({ "note": if id.is_some() { "Added" } else { "Folder added: its games appear in a moment" }, "added": id, "sheet": add(store) }));
        }
        (s, _) => match (s.strip_prefix("import-").and_then(Platform::from_key), Platform::from_key(s)) {
            (Some(p), _) => console::import(store, p, key, Path::new(value))?,
            (_, Some(p)) if p != Platform::Pc => set_emulator(store, p, None, key, value)?,
            _ => return err("no such menu"),
        },
    };
    Ok(json!({ "note": note, "sheet": show(store, sheet, game)? }))
}

fn sounds(store: &Store) -> Value {
    let volume = store.ui().sound.unwrap_or(2).to_string();
    json!({ "title": "Sounds", "lines": [], "rows": [
        choice("volume", "Menu sounds", &volume, &[("0", "Off"), ("1", "Quiet"), ("2", "On")], ""),
        careful("reset", "Reset sounds to default", "The usual sound for every moment, in every skin"),
    ] })
}

// ---- PC
const ENVS: [(&str, &str, &[(&str, &str)], &str); 6] = [
    ("PROTON_USE_WOW64", "32-bit games", &[("", "Automatic"), ("1", "64-bit drivers"), ("0", "32-bit drivers")], "32-bit drivers need Arch's multilib packages"),
    ("PROTON_USE_WINED3D", "DirectX through", &[("", "Vulkan (fast)"), ("1", "OpenGL (compatible)")], "OpenGL helps some old games with wrong or missing pictures"),
    ("PROTON_ENABLE_WAYLAND", "Window system", &[("", "X11"), ("1", "Wayland")], "OpenGL games need X11"),
    ("PROTON_PREFER_SDL", "Controllers", &[("", "Automatic"), ("1", "Always as an Xbox controller")], "Try this when a controller is ignored"),
    ("DXVK_HUD", "Show on the game", &[("", "Nothing"), ("fps", "Frames per second"), ("fps,frametimes,gpuload,version", "Everything")], ""),
    ("PROTON_NO_FSYNC", "Fast synchronisation", &[("", "On"), ("1", "Off")], "Off is slower, but helps games that freeze"),
];
const SURE: [&str; 4] = ["Not known yet", "A guess", "Likely to work", "Confirmed by you"];

fn pc_settings(store: &Store, g: &Game) -> Res {
    let m = store.meta(&g.id);
    let a = run::advice(store, g, &m);
    let mut lines = vec![format!("Recommendation: {}", SURE[a.confidence as usize])];
    lines.extend(a.text);
    let mut versions = vec![(String::new(), "Newest installed".to_string())];
    versions.extend(names(&store.fs.join("proton")).into_iter().filter(|n| n != "current" && !n.starts_with('.')).map(|n| (n.clone(), n)));
    let versions: Vec<(&str, &str)> = versions.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let exe = run::exe(g, &m).unwrap_or_default();
    let shown = exe.strip_prefix(&g.path).unwrap_or(&exe).to_string_lossy().into_owned();
    let cores = m.env.get("WINE_CPU_TOPOLOGY").and_then(|t| t.split(':').next()).unwrap_or("");
    let own: Vec<String> = m.env.iter().filter(|(k, _)| k.as_str() != "WINE_CPU_TOPOLOGY" && !ENVS.iter().any(|e| e.0 == k.as_str())).map(|(k, v)| format!("{k}={v}")).collect();
    let mut rows = vec![
        action("recommended", "Use the recommended settings", "Replaces the choices below"),
        choice("works", "Does it run?", match m.works { Some(true) => "yes", Some(false) => "no", None => "" }, &[("", "Not tried yet"), ("yes", "Runs well"), ("no", "Does not run")], "Korogame remembers the settings as good, and stops warning"),
        open("log", "What happened at the last start", "The game's own log, with the known causes first"),
        file("exe", "Program", &shown, "exe", &g.path, "The file that starts the game"),
        action("windows-settings", "Take the settings from Windows", "Graphics and the like, as you have them there. Those of here are kept beside them"),
        text("args", "Start options", &m.args.join(" "), "Added after the program, for example -windowed"),
        choice("steam", "Start through Steam", match m.steam { Some(true) => "1", Some(false) => "0", None => "" }, &[("", "When the game needs it"), ("1", "Always"), ("0", "Never")], "Steam must be installed and own the game: System > Settings > Steam"),
        choice("pause", "Pause behind the menu", match m.pause { Some(true) => "1", Some(false) => "0", None => "" }, &[("", "Automatic"), ("1", "Always"), ("0", "Never")], "The Xbox button freezes the game. Choose Never when it wakes up badly, or for online play"),
        choice("proton", "Proton version", m.proton.as_deref().unwrap_or(""), &versions, "More versions: System > Cores"),
        choice("cores", "Processor threads the game sees", cores, &[("", "All"), ("16", "16"), ("8", "8"), ("4", "4"), ("2", "2"), ("1", "1")], "Fewer helps old games that crash at the start"),
    ];
    rows.extend(ENVS.iter().map(|(k, label, options, help)| choice(k, label, m.env.get(*k).map(String::as_str).unwrap_or(""), options, help)));
    rows.push(text("env", "Other variables", &own.join(" "), "NAME=value, separated by spaces"));
    rows.push(choice("full_log", "Log", if m.full_log { "1" } else { "" }, &[("", "Normal"), ("1", "Everything (slower)")], ""));
    Ok(json!({ "title": "Proton settings", "lines": lines, "rows": rows }))
}

fn set_pc(store: &Store, g: &Game, key: &str, value: &str) -> io::Result<String> {
    let mut m = store.meta(&g.id);
    let some = || (!value.is_empty()).then(|| value.to_string());
    let mut note = "Saved";
    match key {
        "windows-settings" => return Ok(match crate::saves::settings(store, g, true)? { 0 => "Korogame found no settings of this game in Windows".into(), 1 => "1 file brought from Windows".into(), n => format!("{n} files brought from Windows") }),
        "recommended" => {
            m.env = run::advice(store, g, &m).env;
            m.proton = None;
            m.works = None;
            note = "The recommended settings are in use";
        }
        "works" => m.works = match value { "yes" => Some(true), "no" => Some(false), _ => None },
        "exe" => m.exe = some().map(PathBuf::from),
        "args" => m.args = value.split_whitespace().map(Into::into).collect(),
        "proton" => m.proton = some(),
        "cores" => match value.parse::<usize>() {
            Ok(n @ 1..=64) => drop(m.env.insert("WINE_CPU_TOPOLOGY".into(), run::topology(n))),
            _ => drop(m.env.remove("WINE_CPU_TOPOLOGY")),
        },
        "steam" => m.steam = some().map(|v| v == "1"),
        "pause" => m.pause = some().map(|v| v == "1"),
        "full_log" => m.full_log = value == "1",
        "env" => {
            m.env.retain(|k, _| k == "WINE_CPU_TOPOLOGY" || ENVS.iter().any(|e| e.0 == k));
            for part in value.split_whitespace() {
                match part.split_once('=') {
                    Some((k, v)) if !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') => m.env.insert(k.into(), v.into()),
                    _ => return err(format!("\"{part}\" is not NAME=value")),
                };
            }
        }
        k if ENVS.iter().any(|e| e.0 == k) => match some() {
            Some(v) => drop(m.env.insert(k.into(), v)),
            None => drop(m.env.remove(k)),
        },
        _ => return err("unknown setting"),
    }
    store.save_meta(&g.id, &m)?;
    Ok(note.into())
}

const PARTS: [(&str, &str); 7] = [
    ("vcrun2022", "Visual C++ 2015-2022"), ("d3dx9", "DirectX 9 extras"), ("d3dcompiler_47", "DirectX shader compiler"), ("xact", "DirectX sound (XACT)"),
    ("physx", "PhysX"), ("dotnet48", ".NET 4.8 (takes long)"), ("corefonts", "Windows fonts"),
];
fn pc_data(store: &Store, g: &Game) -> Res {
    let p = run::prefix(store, &g.id);
    let made = p.join("drive_c").is_dir() || p.join("pfx").is_dir();
    let mut rows = vec![
        action("winecfg", "Windows configuration", "Wine's own menu: Windows version, libraries, screen, sound"),
        action("regedit", "Registry editor", ""),
        action("folder", "Open the environment's folder", "Saved games are usually in drive_c/users/steamuser"),
        action("game", "Open the game's folder", ""),
        action("export", "Save this game's saves to a zip file", "Into the folder Korogame saves"),
        careful("windows", "Use the saves from Windows", "The ones here go into a backup first"),
    ];
    rows.extend(PARTS.iter().map(|(k, l)| action(&format!("part:{k}"), &format!("Install {l}"), "Downloaded from its maker into this environment only")));
    rows.push(careful("fresh", "Start with a fresh environment", "The old one, with its saved games, is kept next to it and not deleted"));
    Ok(json!({ "title": "Game environment", "lines": [if made { format!("This game has its own Windows environment: {}", p.display()) } else { "This game's own Windows environment is made at the first start".into() }], "rows": rows }))
}
fn do_pc_data(store: &Store, g: &Game, key: &str) -> io::Result<String> {
    let m = store.meta(&g.id);
    let run_tool = |args: &[&str], note: &str| {
        let mut child = run::tool(store, g, &m, args)?;
        std::thread::spawn(move || child.wait());
        Ok(note.to_string())
    };
    match key {
        "winecfg" | "regedit" => run_tool(&[key], "It opens in its own window"),
        "folder" => show_folder(&run::prefix(store, &g.id)),
        "game" => show_folder(&g.path),
        "export" => saves::export(store, Some(g), &saves::export_dir()),
        "windows" => saves::take(store, g).map(|n| if n == 0 { "None found in Windows".into() } else { format!("{n} files copied from Windows") }),
        "fresh" => {
            let p = run::prefix(store, &g.id);
            if !p.exists() {
                return Ok("There is none yet".into());
            }
            let old = (1..).map(|i| p.with_extension(format!("old{i}"))).find(|o| !o.exists()).unwrap();
            fs::rename(&p, &old)?;
            Ok(format!("The old one is now {}", old.display()))
        }
        k => match k.strip_prefix("part:").filter(|k| PARTS.iter().any(|p| p.0 == *k)) {
            Some(part) => run_tool(&["winetricks", part], "Installing: the log shows when it is done"),
            None => err("unknown action"),
        },
    }
}
fn show_folder(p: &Path) -> io::Result<String> {
    fs::create_dir_all(p)?;
    let mut c = std::process::Command::new("xdg-open").arg(p).spawn()?;
    std::thread::spawn(move || c.wait());
    Ok("Opened in the file manager".into())
}

fn log(store: &Store, g: &Game) -> Res {
    let path = run::log_file(store, g);
    let all = run::read_log(&path);
    if all.is_empty() {
        return Ok(json!({ "title": "Log", "lines": ["This game was not started yet"], "rows": [] }));
    }
    let mut lines = run::diagnose(&all);
    if lines.is_empty() {
        lines.push("No known problem found".into());
    }
    lines.push(format!("File: {}", path.display()));
    let last: Vec<&str> = all.lines().filter(|l| !l.trim().is_empty()).collect();
    Ok(json!({ "title": "Last start", "lines": lines, "rows": [], "log": last[last.len().saturating_sub(300)..] }))
}

// ---- covers and adding
fn cover(store: &Store, g: &Game) -> Res {
    let m = store.meta(&g.id);
    let tag = m.tag.unwrap_or(g.platform).key();
    let cases = Platform::ALL.map(|p| (p.key(), p.name()));
    let pictures = home().join("Pictures");
    let mut rows = vec![
        open("covers", "Find a cover online", "Shows covers of games with a similar name"),
        file("file", "Choose a picture", "", "image", if pictures.is_dir() { &pictures } else { Path::new("/home") }, "JPEG, PNG or WebP; upright pictures fit best"),
        choice("tag", "Case", tag, &cases, "The kind of case and the name on its top"),
        choice("band", "Name on top of the case", if m.whole.unwrap_or(g.platform != Platform::Pc && !m.own_cover) { "" } else { "1" }, &[("1", "Drawn by Korogame"), ("", "Already in the picture")], ""),
        text("title", "Title", m.title.as_ref().unwrap_or(&g.title), ""),
        text("year", "Year", &m.year.or(g.year).map(|y| y.to_string()).unwrap_or_default(), "For sorting by decade"),
        action("online", "Back to the automatic cover", "Replaces your own picture"),
    ];
    rows.push(careful("remove", "Remove from Korogame", "The game's files stay where they are; add it again any time"));
    Ok(json!({ "title": "Cover and title", "lines": [], "rows": rows }))
}
fn covers(store: &Store, g: &Game, name: &str) -> Res {
    let m = store.meta(&g.id);
    let found = online::search(store, name, m.tag.unwrap_or(g.platform));
    let mut rows = vec![text("search", "Name", name, "Change the name to find other covers")];
    rows.extend(online::as_json(&found));
    let line = match found.len() { 0 => "Nothing found: try a shorter name, or check the connection".into(), 1 => "1 cover".into(), n => format!("{n} covers, the closest names first") };
    Ok(json!({ "title": "Find a cover", "lines": [line], "rows": rows }))
}

// ---- saved games
fn saves_sheet() -> Res {
    let mut lines = vec!["Saves only: no settings, no logs".to_string()];
    let mut rows = vec![
        action("export", "Export all saved games", &format!("One new zip file in {}", saves::export_dir().display())),
        file("import", "Import", "", "zip", &saves::export_dir(), "Shows what is in the file before anything changes"),
        action("folder", "Open the folder", ""),
    ];
    match saves::windows() {
        saves::Windows::None => lines.push("No Windows partition found".into()),
        saves::Windows::Closed { .. } => {
            lines.push("The Windows partition is not open".into());
            rows.push(action("open", "Open the Windows partition", "For reading only. The system asks for your password"));
        }
        saves::Windows::Open { asleep, .. } => {
            lines.push("The Windows partition is open, for reading only".into());
            if asleep {
                lines.push("Windows was not shut down completely (Fast Startup), so its newest saves may be missing. In Windows, choose Restart to finish it".into());
            }
            rows.push(action("bring", "Bring the saves from Windows", "For every game that has none here. Where both have some, you choose when you start the game"));
            rows.extend(saves::windows_cards().iter().map(|c| action(&format!("card:{}", c.display()), &format!("Add the PS2 memory card {}", c.file_name().unwrap_or_default().to_string_lossy()), &c.display().to_string())));
        }
    }
    Ok(json!({ "title": "Save games", "lines": lines, "rows": rows }))
}
fn bring_all(store: &Store) -> io::Result<String> {
    let (mut files, mut games, mut both, mut bad) = (0, 0, vec![], vec![]);
    for g in store.games().iter().filter(|g| g.platform == Platform::Pc) {
        match saves::check(store, g) {
            Ok(c) if c.copied > 0 => (files, games) = (files + c.copied, games + 1),
            Ok(c) if c.windows.is_some() => both.push(g.title.clone()),
            Ok(_) => {}
            Err(e) => bad.push(format!("{}: {e}", g.title)),
        }
    }
    let mut out = format!("{files} files for {games} games");
    if !both.is_empty() {
        out += &format!(". Different ones on both sides, asked at the start: {}", both.join(", "));
    }
    if !bad.is_empty() {
        out += &format!(". Not possible: {}", bad.join(", "));
    }
    Ok(out)
}
fn saves_in(store: &Store, zip: &Path) -> Res {
    let c = saves::look(store, zip)?;
    let mut rows = vec![json!({ "kind": "action", "key": "all", "value": zip, "label": "Put everything back", "help": "What is here now goes into a backup first", "confirm": true })];
    rows.extend(c.games.iter().map(|g| json!({ "kind": "action", "key": format!("one:{}", g.id), "value": zip, "label": format!("Only {}", g.title), "help": format!("{} files, last played {}", g.count(), saves::day(g.last())), "confirm": true })));
    Ok(json!({ "title": "Import saved games", "lines": [zip.file_name().unwrap_or_default().to_string_lossy(), format!("{} entries", c.games.len())], "rows": rows }))
}

// ---- Steam
fn steam_sheet(store: &Store) -> Value {
    let s = steam::status();
    let (line, first) = if !s.installed {
        ("Steam is not installed. Some of your games refuse to start without it", action("install", "Install Steam", "Opens a terminal: it asks for your administrator password and shows every step"))
    } else if !s.running {
        ("Steam is installed, but not running", action("start", "Start Steam in the background", "Games that need it also start it by themselves"))
    } else if !s.signed_in {
        ("Steam is running, but not signed in", action("open", "Open Steam to sign in", "Steam remembers you afterwards"))
    } else {
        ("Steam is running and signed in", action("open", "Open Steam's window", ""))
    };
    let mut rows = vec![first];
    if s.installed {
        rows.push(choice("auto", "Start together with Korogame", if store.ui().steam { "1" } else { "" }, &[("", "No, only when a game needs it"), ("1", "Yes, in the background")], "Then games start sooner"));
        rows.push(action("again", "Look again", ""));
    }
    json!({ "title": "Steam", "lines": [line, "Korogame starts the games itself: Steam only has to run in the background"], "rows": rows })
}
fn set_steam(store: &Store, key: &str, value: &str) -> io::Result<String> {
    Ok(match key {
        "install" => {
            let builder = crate::builder();
            let mut c = std::process::Command::new("konsole");
            c.arg("--hold").arg("-e").arg(&builder).arg("steam");
            let mut child = c.spawn().map_err(|_| io::Error::other(format!("no terminal found. Run this yourself: {} steam", builder.display())))?;
            std::thread::spawn(move || child.wait());
            "It continues in the terminal window".into()
        }
        "start" => steam::open(true).map(|()| "Starting. This takes a moment".to_string())?,
        "open" => steam::open(false).map(|()| "It opens in its own window".to_string())?,
        "again" => String::new(),
        "auto" => {
            let mut ui = store.ui();
            ui.steam = value == "1";
            store.save_ui(&ui)?;
            "Saved".into()
        }
        _ => return err("unknown action"),
    })
}
fn set_cover(store: &Store, g: &Game, key: &str, value: &str) -> io::Result<String> {
    if key == "file" {
        if fs::metadata(value)?.len() > 30_000_000 {
            return err("this picture is larger than 30 MB");
        }
        online::import_cover(store, &g.id, &fs::read(value)?)?;
        return Ok("This is the cover now".into());
    }
    let mut m = store.meta(&g.id);
    match key {
        "tag" => m.tag = Platform::from_key(value).filter(|t| *t != g.platform),
        "band" => m.whole = Some(value.is_empty()),
        "title" => m.title = (!value.trim().is_empty()).then(|| value.trim().to_string()),
        "year" => m.year = match value.trim() { "" => None, y => Some(y.parse().ok().filter(|y| (1970..2100).contains(y)).ok_or_else(|| io::Error::other("a year has four digits"))?) },
        "online" => {
            let before = m.clone();
            (m.cover, m.own_cover, m.looked_up, m.whole) = (None, false, false, None);
            store.save_meta(&g.id, &m)?;
            let found = online::look_up(store, g).map_err(|e| e.to_string()).and_then(|_| if store.meta(&g.id).cover.is_some() { Ok(()) } else { Err("no cover found".into()) });
            if let Err(e) = found {
                store.save_meta(&g.id, &before)?;
                return err(format!("{e}: the cover stays as it was"));
            }
            return Ok("Found one".into());
        }
        "remove" => {
            store.remove(g)?;
            return Ok("Removed".into());
        }
        _ => return err("unknown setting"),
    }
    store.save_meta(&g.id, &m)?;
    Ok("Saved".into())
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/home".into())
}
fn add(store: &Store) -> Value {
    let s = store.sources();
    let from = s.pc.last().or(s.ps2.last()).and_then(|p| p.parent()).map(Into::into).unwrap_or_else(home);
    json!({ "title": "Add a game", "lines": ["Nothing is copied or moved: Korogame only remembers where the game is"], "rows": [
        file("pc", "PC game: its folder", "", "dir", &from, "For portable and already installed games; Korogame finds the program"),
        file("exe", "PC game: its program (.exe)", "", "exe", &from, "When the folder alone does not work"),
        file("ps1", "PlayStation: a folder with discs", "", "dir", &from, "BIN with CUE, CHD, PBP and the like, also in folders below it"),
        file("ps2", "PlayStation 2: a folder with discs", "", "dir", &from, "ISO, CHD, CSO and the like, also in folders below it"),
        file("ps3", "PlayStation 3: a folder with games", "", "dir", &from, "Folders with PS3_GAME, or decrypted ISO files"),
        file("n64", "Nintendo 64: a folder with games", "", "dir", &from, "Z64, N64 and V64 files, not packed"),
        file("switch", "Nintendo Switch: a folder with games", "", "dir", &from, "XCI and NSP files. Import your console's keys first, so that Eden can read their names"),
        file("steam", "Steam library", "", "dir", &from, "The folder that contains steamapps"),
    ] })
}

/// Folders and matching files, for choosing one.
pub fn browse(mode: &str, dir: &str) -> Res {
    let mut dir = PathBuf::from(dir);
    while !dir.is_dir() {
        dir = dir.parent().map(Into::into).unwrap_or_else(home);
    }
    let kinds: &[&str] = match mode {
        "exe" => &["exe"],
        "zip" => &["zip"],
        "bios" => &["bin", "rom", "rom0"],
        "pup" => &["pup"],
        "pkg" => &["pkg"],
        "rap" => &["rap"],
        "keys" => &["keys", "txt"],
        "nsp" => &["nsp"],
        "image" => &["jpg", "jpeg", "png", "webp"],
        _ => &[],
    };
    let (mut dirs, mut files) = (vec![], vec![]);
    for e in fs::read_dir(&dir)?.flatten() {
        let (name, path) = (e.file_name().to_string_lossy().into_owned(), e.path());
        if name.starts_with('.') || name.starts_with('$') && !name.to_lowercase().contains("update") {
            continue;
        }
        if path.is_dir() {
            dirs.push(json!({ "name": name, "path": path, "dir": true }));
        } else if path.extension().is_some_and(|x| kinds.iter().any(|k| x.eq_ignore_ascii_case(k))) {
            files.push(json!({ "name": name, "path": path }));
        }
    }
    for v in [&mut dirs, &mut files] {
        v.sort_by_key(|x| x["name"].as_str().unwrap_or("").to_lowercase());
    }
    dirs.append(&mut files);
    Ok(json!({ "dir": dir, "parent": dir.parent(), "home": home(), "list": dirs }))
}

// ---- PS2
const PS2: [console::Setting; 13] = [
    ("EmuCore/GS/upscale_multiplier", "Resolution", &[("1", "PS2 (480p)"), ("2", "2x (720p)"), ("3", "3x (1080p)"), ("4", "4x (1440p)"), ("6", "6x (4K)"), ("8", "8x (5K)")], ""),
    ("EmuCore/GS/AspectRatio", "Picture shape", &[("Auto 4:3/3:2", "Automatic"), ("4:3", "4:3"), ("16:9", "16:9"), ("Stretch", "Fill the screen")], ""),
    ("EmuCore/EnableWideScreenPatches", "Widescreen patches", &[("false", "Off"), ("true", "On")], "Real 16:9 instead of a stretched picture, where a patch exists"),
    ("EmuCore/EnableNoInterlacingPatches", "No-interlacing patches", &[("false", "Off"), ("true", "On")], "Steadier, sharper picture, where a patch exists"),
    ("EmuCore/GS/Renderer", "Drawn by", &[("-1", "Automatic"), ("14", "Vulkan"), ("12", "OpenGL"), ("13", "Processor (exact, slow)")], ""),
    ("EmuCore/GS/deinterlace_mode", "Deinterlacing", &[("0", "Automatic"), ("1", "Off"), ("4", "Bob"), ("6", "Blend"), ("8", "Adaptive")], "Against flicker and combs"),
    ("EmuCore/GS/MaxAnisotropy", "Texture filter", &[("0", "Off"), ("4", "4x"), ("8", "8x"), ("16", "16x")], ""),
    ("EmuCore/GS/accurate_blending_unit", "Blending accuracy", &[("0", "Minimum"), ("1", "Basic"), ("2", "Medium"), ("3", "High"), ("4", "Full"), ("5", "Maximum")], "Higher fixes shadows and glow, and costs speed"),
    ("EmuCore/GS/fxaa", "Smooth edges", &[("false", "Off"), ("true", "On")], ""),
    ("EmuCore/GS/VsyncEnable", "Vertical sync", &[("false", "Off"), ("true", "On")], ""),
    ("EmuCore/EnableFastBoot", "PS2 start screen", &[("true", "Skip"), ("false", "Show")], ""),
    ("EmuCore/Speedhacks/EECycleRate", "PS2 processor speed", &[("-2", "60%"), ("-1", "75%"), ("0", "Normal"), ("1", "130%"), ("2", "180%")], "More can help games that were slow on the console"),
    ("EmuCore/EnableCheats", "Cheats", &[("false", "Off"), ("true", "On")], "Uses the files in the cheats folder"),
];
fn ps2_dir(store: &Store) -> PathBuf {
    store.data.join("pcsx2/PCSX2")
}
fn table(p: Platform) -> &'static [console::Setting] {
    if p == Platform::Ps2 { &PS2 } else { console::settings(p) }
}
fn emulator_settings(store: &Store, p: Platform, g: Option<&Game>) -> Res {
    let engine = console::of(p).map_or("", |c| c.engine);
    let ini = fs::read_to_string(console::settings_file(store, p, g)?).unwrap_or_default();
    if g.is_none() && ini.is_empty() {
        return err(format!("start a {} game once: {engine} then makes its settings", p.name()));
    }
    let mut rows = vec![];
    if g.is_some() {
        rows.push(open(p.key(), &format!("Settings for all {} games", p.name()), ""));
    }
    let same = format!("As in all {} games", p.name());
    for (key, label, options, help) in table(p) {
        let now = console::get(p, &ini, key);
        let mut o = options.to_vec();
        if g.is_some() {
            o.insert(0, ("-", &same));
        }
        let value = now.unwrap_or(if g.is_some() { "-" } else { "" }.into());
        // "4.0" and "TRUE" are the same as in the list; other values were set elsewhere.
        let value = if value.parse::<f32>().is_ok_and(|v| v.fract() == 0.0) { value.parse::<f32>().unwrap().to_string() } else { value };
        let value = o.iter().find(|x| x.0.eq_ignore_ascii_case(&value)).map_or(value.clone(), |x| x.0.to_string());
        if !o.iter().any(|x| x.0 == value) {
            o.push((&value, if value.is_empty() { "The emulator's own" } else { &value }));
        }
        rows.push(choice(key, label, &value, &o, help));
    }
    if g.is_some() {
        rows.push(careful("reset", "Forget this game's settings", "The file is kept with the ending .old"));
    } else if p == Platform::Ps2 {
        let bios: Vec<String> = names(&ps2_dir(store).join("bios")).into_iter().filter(|n| fs::metadata(ps2_dir(store).join("bios").join(n)).is_ok_and(|m| m.len() >= 4 << 20)).collect();
        let mut o: Vec<(&str, &str)> = vec![("", "The first one found")];
        o.extend(bios.iter().map(|b| (b.as_str(), b.as_str())));
        rows.push(choice("Filenames/BIOS", "BIOS", ini_get(&ini, "Filenames", "BIOS").as_deref().unwrap_or(""), &o, "From your own console"));
    }
    if p != Platform::N64 && g.is_none() {
        rows.push(open(&format!("import-{}", p.key()), "Import files", "What the emulator needs from your own console"));
    }
    Ok(json!({ "title": if g.is_some() { format!("{engine} settings for this game") } else { format!("{engine} settings for all games") }, "lines": ["Used from the next start of a game"], "rows": rows }))
}
fn set_emulator(store: &Store, p: Platform, g: Option<&Game>, key: &str, value: &str) -> io::Result<String> {
    let path = console::settings_file(store, p, g)?;
    if key == "reset" && g.is_some() {
        if path.exists() {
            fs::rename(&path, path.with_added_extension("old"))?;
        }
        return Ok("This game uses the general settings".into());
    }
    if !(table(p).iter().any(|s| s.0 == key) || key == "Filenames/BIOS" && p == Platform::Ps2 && g.is_none()) || value.contains(['\n', '\r']) {
        return err("unknown setting");
    }
    let old = fs::read_to_string(&path).unwrap_or_default();
    let new = console::put(p, &old, key, (value != "-").then_some(value));
    fs::create_dir_all(path.parent().unwrap())?;
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, new)?;
    fs::rename(tmp, path)?;
    Ok("Saved".into())
}

// ---- the other consoles
fn imports(store: &Store, p: Platform) -> Value {
    let from = [home().join("DATA/Downloads"), home().join("Downloads"), home()].into_iter().find(|d| d.is_dir()).unwrap_or_else(home);
    let rows: Vec<Value> = console::needs(store, p).into_iter().map(|(key, label, mode, help, now)| file(key, label, now.as_deref().unwrap_or(""), mode, &from, help)).collect();
    let line = match console::ready(store, p) {
        _ if rows.is_empty() => format!("{} games need no other files", p.name()),
        Ok(()) => "Everything that is needed is here".into(),
        Err(e) => e.to_string(),
    };
    json!({ "title": format!("Files for {}", p.name()), "lines": [line, "Files are copied: the originals stay where they are"], "rows": rows })
}
fn platforms(store: &Store) -> Value {
    let hidden = store.ui().hidden;
    let rows: Vec<Value> = Platform::ALL.iter().map(|p| {
        let n = store.games().iter().filter(|g| g.platform == *p).count();
        choice(p.key(), p.name(), if hidden.contains(p) { "0" } else { "1" }, &[("1", "Shown"), ("0", "Hidden")], &format!("{n} games"))
    }).collect();
    json!({ "title": "Platforms", "lines": ["A hidden platform does not appear anywhere in Korogame. Its games, saves and settings stay as they are"], "rows": rows })
}
fn set_platform(store: &Store, key: &str, value: &str) -> io::Result<String> {
    let p = Platform::from_key(key).ok_or_else(|| io::Error::other("no such platform"))?;
    let mut ui = store.ui();
    ui.hidden.retain(|h| *h != p);
    if value == "0" {
        ui.hidden.push(p);
        if ui.hidden.len() == Platform::ALL.len() {
            return err("one platform has to stay");
        }
    }
    store.save_ui(&ui)?;
    Ok(format!("{} is {}", p.name(), if value == "0" { "hidden" } else { "shown" }))
}
fn console_data(g: &Game) -> Res {
    let c = console::of(g.platform).ok_or_else(|| io::Error::other("no such console"))?;
    let mut rows = vec![action("export", "Save this game's saves to a zip file", "Into the folder Korogame saves"), action("folder", &format!("Open {}'s folder", c.engine), "Saves, settings and everything else it keeps")];
    if g.platform != Platform::N64 {
        rows.push(open(&format!("import-{}", g.platform.key()), "Import files", if g.platform == Platform::Ps1 { "The BIOS of your console" } else { "Updates, DLC and what the emulator needs" }));
    }
    let line = if c.states { "Save and load while playing: Esc or the Xbox button. The game's own saves are kept too" } else { "This console saves inside its games. Korogame keeps those saves" };
    Ok(json!({ "title": "Saved games", "lines": [line], "rows": rows }))
}
fn do_console_data(store: &Store, g: &Game, key: &str) -> io::Result<String> {
    match (key, console::of(g.platform)) {
        ("export", _) => saves::export(store, Some(g), &saves::export_dir()),
        ("folder", Some(c)) => show_folder(&c.data(store)),
        _ => err("unknown action"),
    }
}
fn ps2_data(store: &Store, g: &Game) -> Res {
    let ini = fs::read_to_string(console::settings_file(store, Platform::Ps2, None)?).unwrap_or_default();
    let cards: Vec<String> = names(&ps2_dir(store).join("memcards")).into_iter().filter(|n| n.ends_with(".ps2")).collect();
    let o: Vec<(&str, &str)> = cards.iter().map(|c| (c.as_str(), c.as_str())).collect();
    let mut rows = vec![];
    for n in ["1", "2"] {
        let key = format!("Slot{n}_Filename");
        rows.push(choice(&key, &format!("Memory card {n}"), ini_get(&ini, "MemoryCards", &key).as_deref().unwrap_or(""), &o, "For all PS2 games"));
    }
    rows.push(action("export", "Save this game's saves to a zip file", "Its save states and all memory cards, into the folder Korogame saves"));
    rows.push(action("backup", "Back up cards and save states", "Copied into a new folder with today's date"));
    let serial = g.id.trim_start_matches("ps2-");
    let states: Vec<String> = names(&ps2_dir(store).join("sstates")).into_iter().filter(|n| n.starts_with(serial)).collect();
    rows.extend(states.iter().map(|s| careful(&format!("state:{s}"), &format!("Remove the save state {}", s.rsplit('.').nth(1).unwrap_or(s)), s)));
    rows.push(action("folder", "Open PCSX2's folder", "Cards, save states, cheats, BIOS"));
    Ok(json!({ "title": "Save states and memory cards", "lines": [format!("{} save states of this game. Save and load while playing: Esc or the Xbox button", states.len())], "rows": rows }))
}
fn do_ps2_data(store: &Store, g: &Game, key: &str, value: &str) -> io::Result<String> {
    let dir = ps2_dir(store);
    let day = || -> io::Result<PathBuf> {
        let base = store.data.join("backups").join(String::from_utf8_lossy(&std::process::Command::new("date").arg("+%F-%H%M%S").output()?.stdout).trim());
        fs::create_dir_all(&base)?;
        Ok(base)
    };
    match key {
        "folder" => show_folder(&dir),
        "export" => saves::export(store, Some(g), &saves::export_dir()),
        "backup" => {
            let (to, mut n) = (day()?, 0);
            for d in ["memcards", "sstates"] {
                fs::create_dir_all(to.join(d))?;
                for f in names(&dir.join(d)).iter().filter(|f| dir.join(d).join(f).is_file()) {
                    fs::copy(dir.join(d).join(f), to.join(d).join(f))?;
                    n += 1;
                }
            }
            Ok(format!("{n} files copied to {}", to.display()))
        }
        "Slot1_Filename" | "Slot2_Filename" if names(&dir.join("memcards")).iter().any(|n| n == value) => {
            let path = console::settings_file(store, Platform::Ps2, None)?;
            fs::write(&path, ini_put(&fs::read_to_string(&path)?, "MemoryCards", key, Some(value)))?;
            Ok("Saved".into())
        }
        k => match k.strip_prefix("state:").filter(|s| s.starts_with(g.id.trim_start_matches("ps2-")) && names(&dir.join("sstates")).iter().any(|n| n == s)) {
            Some(s) => {
                let to = day()?.join(s);
                fs::rename(dir.join("sstates").join(s), &to)?;
                Ok(format!("Moved to {}", to.display()))
            }
            None => err("unknown action"),
        },
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}
