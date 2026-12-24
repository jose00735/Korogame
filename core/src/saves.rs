//! Saved games: where each game keeps them, those that already exist in Windows, and all of them in one zip file.
//! The places come from the open Ludusavi list. The Windows partition is only ever read.
use crate::store::{Store, safe};
use crate::{Game, Platform, console, run};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use std::{fs, io};

fn err<T>(t: impl Into<String>) -> io::Result<T> {
    Err(io::Error::other(t.into()))
}

// ---- where a game saves
const LIST: &str = "https://raw.githubusercontent.com/mtkennerly/ludusavi-manifest/master/data/manifest.yaml";
/// The folders a saved game can be in. The names are also the folders inside the zip file, without any user's name.
const ROOTS: [&str; 7] = ["Documents", "User", "Public", "ProgramData", "Ubisoft Connect", "Steam userdata", "Game folder"];
/// A root, and the pattern below it.
type Place = (&'static str, String);

/// Newest list, at most a month old. Without a connection the old one is good enough.
fn list(store: &Store) -> io::Result<String> {
    let path = store.fs.join("downloads/save-places.yaml");
    let age = fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
    if age.is_none_or(|a| a > Duration::from_secs(30 * 86400)) {
        fs::create_dir_all(path.parent().unwrap())?;
        let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(90))).user_agent("korogame/0.1").build().into();
        let new = agent.get(LIST).call().and_then(|mut r| r.body_mut().with_config().limit(200 << 20).read_to_string());
        match new {
            Ok(t) if t.len() > 1 << 20 => {
                fs::write(path.with_extension("part"), &t)?;
                fs::rename(path.with_extension("part"), &path)?;
                return Ok(t);
            }
            Err(e) if age.is_none() => return err(format!("the list of save places could not be downloaded: {e}")),
            _ => {}
        }
    }
    fs::read_to_string(path)
}

fn yaml_text(t: &str) -> String {
    let t = t.trim();
    if let Some(t) = t.strip_prefix('"').and_then(|t| t.strip_suffix('"')) {
        t.replace("\\\"", "\"").replace("\\\\", "\\")
    } else if let Some(t) = t.strip_prefix('\'').and_then(|t| t.strip_suffix('\'')) {
        t.replace("''", "'")
    } else {
        t.into()
    }
}
fn plain(t: &str) -> String {
    t.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}
/// How sure an entry of the list is this game: by its number in a shop, or by its name.
fn fits(name: &str, entry: &[&str], game: &Game, steam: Option<u32>, title: &str) -> u8 {
    let steam = steam.map(|n| n.to_string());
    let gog = game.id.strip_prefix("gog-");
    let (mut section, mut sub, mut best) = ("", "", 0);
    for l in entry {
        let (deep, t) = (l.len() - l.trim_start().len(), l.trim());
        match deep {
            2 => (section, sub) = (t, ""),
            4 if t.ends_with(':') => sub = t,
            4 if section == "steam:" && t.strip_prefix("id: ") == steam.as_deref() && steam.is_some() => best = best.max(4),
            4 if section == "gog:" && t.strip_prefix("id: ") == gog && gog.is_some() => best = best.max(4),
            6 if section == "id:" => {
                let n = t.strip_prefix("- ");
                if n.is_some() && (sub == "steamExtra:" && n == steam.as_deref() || sub == "gogExtra:" && n == gog) {
                    best = best.max(3);
                }
            }
            _ => {}
        }
    }
    if best == 0 && plain(name) == plain(title) { 2 } else { best }
}
/// The saved games of one entry, or only its settings, and only what the Windows version writes.
fn places(entry: &[&str], settings: bool) -> Vec<Place> {
    let mut out: Vec<Place> = vec![];
    let (mut files, mut path, mut save, mut windows, mut os) = (false, None::<String>, (false, false), false, false);
    let mut end = |path: &mut Option<String>, save: &mut (bool, bool), windows: &mut bool, os: &mut bool| {
        if let Some(p) = path.take().filter(|_| *save == (!settings, settings) || !settings && save.0).filter(|_| *windows || !*os) {
            out.extend(place(&p).filter(|p| !p.1.is_empty()));
        }
        (*save, *windows, *os) = ((false, false), false, false);
    };
    for l in entry {
        let (deep, t) = (l.len() - l.trim_start().len(), l.trim());
        if deep == 2 {
            end(&mut path, &mut save, &mut windows, &mut os);
            files = t == "files:";
        } else if files && deep == 4 {
            end(&mut path, &mut save, &mut windows, &mut os);
            path = Some(yaml_text(t.trim_end_matches("{}").trim_end().trim_end_matches(':')));
        } else if files {
            save.0 |= t == "- save";
            save.1 |= t == "- config";
            if let Some(o) = t.trim_start_matches("- ").strip_prefix("os: ") {
                os = true;
                windows |= o == "windows";
            }
        }
    }
    end(&mut path, &mut save, &mut windows, &mut os);
    out.sort();
    out.dedup();
    out
}
fn place(p: &str) -> Option<Place> {
    let (first, rest) = p.split_once('/').unwrap_or((p, ""));
    let rest = ["<storeUserId>", "<osUserName>", "<storeGameId>", "<game>"].iter().fold(rest.to_string(), |r, k| r.replace(k, "*"));
    let (root, rest) = match first {
        "<base>" => ("Game folder", rest),
        "<home>" => match rest.split_once('/') {
            Some(("Documents", r)) => ("Documents", r.into()),
            _ => ("User", rest),
        },
        "<winDocuments>" => ("Documents", rest),
        "<winAppData>" => ("User", format!("AppData/Roaming/{rest}")),
        "<winLocalAppData>" => ("User", format!("AppData/Local/{rest}")),
        "<winLocalAppDataLow>" => ("User", format!("AppData/LocalLow/{rest}")),
        "<winPublic>" => ("Public", rest),
        "<winProgramData>" => ("ProgramData", rest),
        "<root>" if rest.starts_with("savegames/") => ("Ubisoft Connect", rest),
        "<root>" if rest.starts_with("userdata/") => ("Steam userdata", rest["userdata/".len()..].into()),
        _ => return None,
    };
    // A pattern that is only a system folder would take everything in it.
    let rest = rest.trim_end_matches('/').to_string();
    let deep = rest.split('/').filter(|p| !p.is_empty() && p.trim_matches('*') != "").count();
    let least = if rest.starts_with("AppData/") { 3 } else { 1 };
    (deep >= least && !rest.contains('<') && !rest.split('/').any(|p| p == "..")).then_some((root, rest))
}
/// Games the list does not know.
fn own(game: &Game) -> Vec<Place> {
    match game.id.as_str() {
        id if id.contains("gears-of-war-2") => vec![("User", "AppData/Local/GearsOfWar2PC/user".into()), ("Documents", "My Games/Gears of War 2".into())],
        id if id.contains("gears-of-war-3") => vec![("User", "AppData/Local/GearsOfWar3PC/user".into()), ("Documents", "My Games/Gears of War 3".into())],
        _ => vec![],
    }
}
/// The places of all these games in one reading of the list.
pub fn find(store: &Store, games: &[&Game]) -> io::Result<HashMap<String, Vec<Place>>> {
    let text = list(store)?;
    Ok(find_in(&text, false, &games.iter().map(|g| (*g, store.meta(&g.id))).map(|(g, m)| (g, m.steam_id.or(g.id.strip_prefix("steam-").and_then(|n| n.parse().ok())), m.title.unwrap_or(g.title.clone()))).collect::<Vec<_>>()))
}
fn find_in(text: &str, settings: bool, games: &[(&Game, Option<u32>, String)]) -> HashMap<String, Vec<Place>> {
    let mut best: HashMap<&str, (u8, Vec<Place>)> = HashMap::new();
    // Quick tests first: 50,000 games are in there.
    let numbers: BTreeSet<String> = games.iter().filter_map(|g| g.1.map(|n| n.to_string()).or(g.0.id.strip_prefix("gog-").map(Into::into))).chain(games.iter().filter_map(|g| g.0.id.strip_prefix("gog-").map(Into::into))).collect();
    let names: BTreeSet<String> = games.iter().map(|g| plain(&g.2)).collect();
    let mut look = |name: &str, entry: &[&str]| {
        let number = |l: &&str| { let t = l.trim(); numbers.contains(t.strip_prefix("id: ").or(t.strip_prefix("- ")).unwrap_or("")) };
        let name = yaml_text(name.trim_end().trim_end_matches(':'));
        if !entry.iter().any(number) && !names.contains(&plain(&name)) {
            return;
        }
        for (g, steam, title) in games {
            let sure = fits(&name, entry, g, *steam, title);
            if sure > best.get(g.id.as_str()).map_or(0, |b| b.0) {
                best.insert(&g.id, (sure, places(entry, settings)));
            }
        }
    };
    let (mut name, mut entry) = ("", vec![]);
    for l in text.lines() {
        if l.starts_with(' ') {
            entry.push(l);
        } else {
            look(name, &entry);
            (name, entry) = (l, vec![]);
        }
    }
    look(name, &entry);
    games.iter().map(|(g, ..)| {
        let mut p = best.remove(g.id.as_str()).map(|b| b.1).unwrap_or_default();
        if !settings {
            p.extend(own(g));
        }
        (g.id.clone(), p)
    }).collect()
}

// ---- looking into those places
/// Real folders of the roots, on this system or in Windows.
type Side = Vec<(&'static str, PathBuf)>;

fn here(store: &Store, game: &Game) -> Side {
    let p = run::prefix(store, &game.id);
    let c = if p.join("drive_c").is_dir() || !p.join("pfx").exists() { p.join("drive_c") } else { p.join("pfx/drive_c") };
    let user = c.join("users/steamuser");
    let mut side = vec![
        ("Documents", user.join("Documents")), ("User", user), ("Public", c.join("users/Public")), ("ProgramData", c.join("ProgramData")),
        ("Ubisoft Connect", c.join("Program Files (x86)/Ubisoft/Ubisoft Game Launcher")), ("Game folder", game.path.clone()),
    ];
    if let Some(h) = std::env::var_os("HOME") {
        side.push(("Steam userdata", Path::new(&h).join(".local/share/Steam/userdata")));
    }
    side
}
/// The same folders on a Windows partition, once for each of its users.
fn there(windows: &Path) -> Vec<Side> {
    let users = fs::read_dir(windows.join("Users")).into_iter().flatten().flatten().filter(|u| {
        let n = u.file_name().to_string_lossy().to_lowercase();
        u.file_type().is_ok_and(|t| t.is_dir()) && !["public", "default", "default user", "all users"].contains(&n.as_str())
    });
    let programs = windows.join("Program Files (x86)");
    users.map(|u| {
        let u = u.path();
        let mut s = vec![("User", u.clone()), ("Public", windows.join("Users/Public")), ("ProgramData", windows.join("ProgramData")),
            ("Ubisoft Connect", programs.join("Ubisoft/Ubisoft Game Launcher")), ("Steam userdata", programs.join("Steam/userdata"))];
        s.extend(["Documents", "Documentos", "OneDrive/Documents", "OneDrive/Documentos"].iter().map(|d| ("Documents", u.join(d))));
        s
    }).collect()
}

fn matches(pattern: &[char], name: &[char]) -> bool {
    match pattern.first() {
        None => name.is_empty(),
        Some('*') => (0..=name.len()).any(|i| matches(&pattern[1..], &name[i..])),
        Some(c) => !name.is_empty() && (*c == '?' || *c == name[0]) && matches(&pattern[1..], &name[1..]),
    }
}
/// All files that a pattern means, as paths below the root. Windows does not care about upper and lower case.
/// Links are left out: they could lead anywhere.
fn files(root: &Path, pattern: &str) -> Vec<PathBuf> {
    fn go(root: &Path, at: &Path, parts: &[&str], out: &mut Vec<PathBuf>) {
        if out.len() > 100_000 {
            return;
        }
        let part = parts.first().map(|p| p.to_lowercase().chars().collect::<Vec<char>>());
        for e in fs::read_dir(root.join(at)).into_iter().flatten().flatten() {
            let (Ok(kind), Ok(name)) = (e.file_type(), e.file_name().into_string()) else { continue };
            let next = at.join(&name);
            let any = parts.first() == Some(&"**");
            let lower: Vec<char> = name.to_lowercase().chars().collect();
            if any {
                if kind.is_dir() {
                    go(root, &next, parts, out);
                }
                if let Some(p) = parts.get(1) {
                    if matches(&p.to_lowercase().chars().collect::<Vec<char>>(), &lower) {
                        hit(root, &next, kind, &parts[2..], out);
                    }
                } else if kind.is_file() {
                    out.push(next);
                }
            } else if part.as_ref().is_none_or(|p| matches(p, &lower)) {
                hit(root, &next, kind, parts.get(1..).unwrap_or(&[]), out);
            }
        }
    }
    fn hit(root: &Path, p: &Path, kind: fs::FileType, rest: &[&str], out: &mut Vec<PathBuf>) {
        if kind.is_dir() {
            go(root, p, rest, out);
        } else if kind.is_file() && rest.is_empty() {
            out.push(p.into());
        }
    }
    let parts: Vec<&str> = pattern.split('/').filter(|p| !p.is_empty()).collect();
    let mut out = vec![];
    go(root, Path::new(""), &parts, &mut out);
    out.sort();
    out.dedup();
    out
}
/// Saved files by root and path below it. The real files, and when they changed.
type Found = BTreeMap<(String, PathBuf), (PathBuf, SystemTime)>;
fn collect(side: &Side, places: &[Place]) -> Found {
    let mut out = Found::new();
    for (root, pattern) in places {
        for (_, dir) in side.iter().filter(|(r, _)| r == root) {
            for f in files(dir, pattern) {
                let from = dir.join(&f);
                let time = fs::metadata(&from).and_then(|m| m.modified()).unwrap_or(UNIX_EPOCH);
                out.entry((root.to_string(), f)).or_insert((from, time));
            }
        }
    }
    out
}
fn newest(f: &Found) -> Option<SystemTime> {
    f.values().map(|v| v.1).max()
}
fn ms(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}
fn hash(p: &Path) -> io::Result<String> {
    let mut h = Sha256::new();
    io::copy(&mut fs::File::open(p)?, &mut h)?;
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}
/// Written next to its place first, so that a full disk never leaves half a saved game. Keeps the date.
fn copy(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to.parent().unwrap())?;
    let mut name = to.file_name().unwrap().to_os_string();
    name.push(".korogame-new");
    let tmp = to.with_file_name(name);
    let r = (|| {
        io::copy(&mut fs::File::open(from)?, &mut fs::File::create(&tmp)?)?;
        fs::File::options().write(true).open(&tmp)?.set_modified(fs::metadata(from)?.modified()?)?;
        fs::rename(&tmp, to)
    })();
    if r.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    r
}
/// The path of a file on this side; an existing folder keeps its upper and lower case.
fn target(side: &Side, root: &str, path: &Path) -> Option<PathBuf> {
    let mut at = side.iter().find(|(r, _)| *r == root)?.1.clone();
    for c in path.components() {
        let Component::Normal(name) = c else { return None };
        let same = |n: &std::ffi::OsStr| n.to_string_lossy().to_lowercase() == name.to_string_lossy().to_lowercase();
        let known = if at.join(name).exists() { None } else { fs::read_dir(&at).into_iter().flatten().flatten().map(|e| e.file_name()).find(|n| same(n)) };
        at.push(known.as_deref().unwrap_or(name));
        if fs::symlink_metadata(&at).is_ok_and(|m| m.is_symlink()) {
            return None;
        }
    }
    Some(at)
}

// ---- Windows
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "lowercase", tag = "state")]
pub enum Windows {
    /// No partition with Windows on it.
    None,
    /// There may be one, but it is not mounted: the devices.
    Closed { devices: Vec<String> },
    /// `asleep`: Windows was not shut down completely, so the newest files may be missing.
    Open { at: PathBuf, asleep: bool },
}
pub fn windows() -> Windows {
    if let Some(p) = std::env::var_os("KOROGAME_WINDOWS").map(PathBuf::from) {
        return if p.join("Users").is_dir() { opened(p) } else { Windows::None };
    }
    let Ok(out) = Command::new("lsblk").args(["-J", "-b", "-o", "PATH,FSTYPE,SIZE,MOUNTPOINTS"]).output() else { return Windows::None };
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    let (mut todo, mut closed): (Vec<&serde_json::Value>, _) = (v["blockdevices"].as_array().into_iter().flatten().collect(), vec![]);
    while let Some(d) = todo.pop() {
        todo.extend(d["children"].as_array().into_iter().flatten());
        if d["fstype"] != "ntfs" {
            continue;
        }
        let mounts: Vec<&str> = d["mountpoints"].as_array().into_iter().flatten().filter_map(|m| m.as_str()).collect();
        if let Some(at) = mounts.iter().map(Path::new).find(|m| m.join("Windows/System32").is_dir() && m.join("Users").is_dir()) {
            return opened(at.into());
        }
        // Windows itself does not fit in less.
        if mounts.is_empty() && d["size"].as_u64().is_some_and(|s| s > 20 << 30) {
            closed.extend(d["path"].as_str().map(String::from));
        }
    }
    if closed.is_empty() { Windows::None } else { Windows::Closed { devices: closed } }
}
fn opened(at: PathBuf) -> Windows {
    use std::io::Read;
    let mut b = [0; 4];
    let asleep = fs::File::open(at.join("hiberfil.sys")).and_then(|mut f| f.read_exact(&mut b)).is_ok() && b.eq_ignore_ascii_case(b"hibr");
    Windows::Open { at, asleep }
}
/// Mounts it for reading only. The system asks for the password.
pub fn open_windows() -> io::Result<Windows> {
    if let Windows::Closed { devices } = windows() {
        for d in devices {
            let r = Command::new("udisksctl").args(["mount", "-o", "ro", "-b", &d]).stdin(Stdio::null()).output()?;
            if !r.status.success() {
                let why = String::from_utf8_lossy(&r.stderr).trim().to_string();
                return err(if why.contains("NotAuthorized") { "it was not allowed: the password is needed to open the Windows partition".into() } else { why });
            }
            if let w @ Windows::Open { .. } = windows() {
                return Ok(w);
            }
        }
    }
    Ok(windows())
}

/// What the player already decided about Windows' saved games: the newest date seen then.
fn seen_file(store: &Store) -> PathBuf {
    store.data.join("windows-saves.json")
}
fn seen(store: &Store) -> BTreeMap<String, u64> {
    fs::read(seen_file(store)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}
fn remember(store: &Store, id: &str, t: SystemTime) -> io::Result<()> {
    let mut s = seen(store);
    s.insert(id.into(), ms(t));
    fs::write(seen_file(store), serde_json::to_vec_pretty(&s)?)
}

#[derive(Serialize, Default, Debug)]
pub struct Check {
    /// Files copied just now.
    pub copied: usize,
    /// Both sides have different ones: when each was last used, in milliseconds.
    pub windows: Option<u64>,
    pub here: Option<u64>,
}
/// The newest Windows user's files, without those in the game's folder: both systems use the same ones there.
fn in_windows(at: &Path, places: &[Place]) -> Found {
    let places: Vec<Place> = places.iter().filter(|p| p.0 != "Game folder").cloned().collect();
    there(at).iter().map(|s| collect(s, &places)).filter(|f| !f.is_empty()).max_by_key(newest).unwrap_or_default()
}
/// Before a start: brings the saved games from Windows when there are none here. Decides nothing when both exist.
pub fn check(store: &Store, game: &Game) -> io::Result<Check> {
    let Windows::Open { at, .. } = windows() else { return Ok(Check::default()) };
    let places = find(store, &[game])?.remove(&game.id).unwrap_or_default();
    let from = in_windows(&at, &places);
    let Some(last) = newest(&from) else { return Ok(Check::default()) };
    if seen(store).get(&game.id).is_some_and(|s| *s >= ms(last)) {
        return Ok(Check::default());
    }
    let side = here(store, game);
    let mine = collect(&side, &places.iter().filter(|p| p.0 != "Game folder").cloned().collect::<Vec<_>>());
    if mine.is_empty() {
        return Ok(Check { copied: take(store, game)?, ..Check::default() });
    }
    let same = from.iter().all(|((r, p), (f, _))| target(&side, r, p).is_some_and(|t| t.is_file() && fs::metadata(&t).map(|m| m.len()).ok() == fs::metadata(f).map(|m| m.len()).ok() && hash(&t).ok() == hash(f).ok()));
    if same {
        remember(store, &game.id, last)?;
        return Ok(Check::default());
    }
    Ok(Check { copied: 0, windows: Some(ms(last)), here: newest(&mine).map(ms) })
}
/// Keeps ours, and does not ask again until Windows has newer ones.
pub fn keep(store: &Store, game: &Game) -> io::Result<()> {
    let Windows::Open { at, .. } = windows() else { return Ok(()) };
    let places = find(store, &[game])?.remove(&game.id).unwrap_or_default();
    newest(&in_windows(&at, &places)).map_or(Ok(()), |t| remember(store, &game.id, t))
}
/// Copies a game's files from Windows. What was here goes into a backup first.
pub fn take(store: &Store, game: &Game) -> io::Result<usize> {
    let Windows::Open { at, .. } = windows() else { return err("the Windows partition is not open") };
    closed(store, &[game])?;
    let places = find(store, &[game])?.remove(&game.id).unwrap_or_default();
    let from = in_windows(&at, &places);
    let Some(last) = newest(&from) else { return Ok(0) };
    prepare(store, game)?;
    backup(store, game)?;
    let side = here(store, game);
    let mut n = 0;
    for ((root, path), (file, _)) in &from {
        // Steam's own folder only if this Steam was used already: it looks after it itself.
        if root == "Steam userdata" && !side.iter().any(|(r, p)| r == root && p.is_dir()) {
            continue;
        }
        let Some(to) = target(&side, root, path) else { return err(format!("{} leads out of the game's environment", path.display())) };
        copy(file, &to)?;
        n += 1;
    }
    remember(store, &game.id, last)?;
    Ok(n)
}
// ---- settings from Windows
/// Games choose low graphics when they meet a computer for the first time, and Proton looks like a new one to them.
/// So the settings the player has in Windows come along, once for each game. Later changes are left alone.
/// What was here stays beside it as *.before-korogame.
pub fn settings(store: &Store, game: &Game, again: bool) -> io::Result<usize> {
    let Windows::Open { at, .. } = windows() else { return if again { err("the Windows partition is not open") } else { Ok(0) } };
    settings_from(store, game, &at, again, || {
        let (m, text) = (store.meta(&game.id), list(store)?);
        let steam = m.steam_id.or(game.id.strip_prefix("steam-").and_then(|n| n.parse().ok()));
        Ok(find_in(&text, true, &[(game, steam, m.title.unwrap_or(game.title.clone()))]).remove(&game.id).unwrap_or_default())
    })
}
fn settings_from(store: &Store, game: &Game, windows: &Path, again: bool, places: impl FnOnce() -> io::Result<Vec<Place>>) -> io::Result<usize> {
    let file = store.data.join("windows-settings.json");
    let mut done: BTreeSet<String> = fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    if done.contains(&game.id) && !again {
        return Ok(0);
    }
    closed(store, &[game])?;
    // Not the shops' folders: those programs look after them.
    let places: Vec<Place> = places()?.into_iter().filter(|p| ["Documents", "User", "Public", "ProgramData"].contains(&p.0)).collect();
    let from: Found = in_windows(windows, &places).into_iter().filter(|(_, (f, _))| fs::metadata(f).is_ok_and(|m| m.len() < 4 << 20)).collect();
    let (side, mut n, mut later) = (here(store, game), 0, false);
    if !from.is_empty() {
        prepare(store, game)?;
    }
    for ((root, path), (file, _)) in &from {
        let Some(to) = target(&side, root, path) else { continue };
        let new = match same_card(&fs::read(file)?, fs::read(&to).ok().as_deref()) {
            Some(new) => new,
            None => {
                later = true; // the game has to write its own first
                continue;
            }
        };
        fs::create_dir_all(to.parent().unwrap())?;
        let beside = |end: &str| {
            let mut name = to.file_name().unwrap().to_os_string();
            name.push(end);
            to.with_file_name(name)
        };
        if to.is_file() && !beside(".before-korogame").exists() {
            copy(&to, &beside(".before-korogame"))?;
        }
        fs::write(beside(".korogame-new"), new)?;
        fs::rename(beside(".korogame-new"), &to)?;
        n += 1;
    }
    if n > 0 && !later {
        done.insert(game.id.clone());
        fs::write(file, serde_json::to_vec_pretty(&done)?)?;
    }
    Ok(n)
}
/// Rockstar's games throw settings away that were made for a graphics card with another name, and the same card has
/// another one in Linux. None: its name here is not known yet.
fn same_card(windows: &[u8], here: Option<&[u8]>) -> Option<Vec<u8>> {
    let (open, close) = (&b"<VideoCardDescription>"[..], &b"</VideoCardDescription>"[..]);
    let find = |t: &[u8]| {
        let a = t.windows(open.len()).position(|w| w == open)? + open.len();
        Some((a, a + t[a..].windows(close.len()).position(|w| w == close)?))
    };
    let Some((a, b)) = find(windows) else { return Some(windows.into()) };
    let here = here?;
    let (c, d) = find(here)?;
    Some([&windows[..a], &here[c..d], &windows[b..]].concat())
}

/// Proton must make a new environment itself: it takes a half-made one for complete.
fn prepare(store: &Store, game: &Game) -> io::Result<()> {
    let p = run::prefix(store, &game.id);
    if !p.join("system.reg").exists() && !p.join("pfx/system.reg").exists() {
        run::tool(store, game, &store.meta(&game.id), &["wineboot", "-u"])?.wait()?;
        if !p.join("system.reg").exists() && !p.join("pfx/system.reg").exists() {
            return err("the game's Windows environment could not be made");
        }
    }
    Ok(())
}
fn closed(store: &Store, games: &[&Game]) -> io::Result<()> {
    match games.iter().find(|g| g.platform == Platform::Pc && run::running(store, &g.id)) {
        Some(g) => err(format!("quit {} first", g.title)),
        None => Ok(()),
    }
}

/// PS2 memory cards in Windows, at the usual places.
pub fn windows_cards() -> Vec<PathBuf> {
    let Windows::Open { at, .. } = windows() else { return vec![] };
    let mut dirs = vec![at.join("Program Files/PCSX2/memcards"), at.join("Program Files (x86)/PCSX2/memcards"), at.join("PCSX2/memcards")];
    for s in there(&at) {
        for (r, d) in s {
            match r {
                "Documents" => dirs.push(d.join("PCSX2/memcards")),
                "User" => dirs.extend(["AppData/Roaming/PCSX2/memcards", "Desktop/PCSX2/memcards", "Downloads/PCSX2/memcards"].map(|p| d.join(p))),
                _ => {}
            }
        }
    }
    let mut out: Vec<PathBuf> = dirs.iter().flat_map(|d| files(d, "*.ps2").into_iter().map(|f| d.join(f))).filter(|f| fs::metadata(f).is_ok_and(|m| m.len() >= 8 << 20)).collect();
    out.sort();
    out.dedup();
    out
}
/// Adds a card under a free name; it can then be chosen in the PS2 games' menu.
pub fn take_card(store: &Store, card: &Path) -> io::Result<String> {
    if !windows_cards().contains(&card.to_path_buf()) {
        return err("this memory card is not there any more");
    }
    let dir = pcsx2(store).join("memcards");
    let stem = card.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let names = [format!("{stem}.ps2")].into_iter().chain((1..).map(|i| format!("{stem} Windows {i}.ps2")));
    for n in names {
        let to = dir.join(&n);
        if !to.exists() {
            copy(card, &to)?;
            return Ok(format!("Added as {n}. Choose it in a PS2 game: Save states and memory cards"));
        }
        if hash(&to)? == hash(card)? {
            return Ok(format!("It is already here as {n}"));
        }
    }
    unreachable!()
}
fn pcsx2(store: &Store) -> PathBuf {
    store.data.join("pcsx2/PCSX2")
}

// ---- one zip file with everything
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Saved {
    /// Inside the zip.
    path: String,
    root: String,
    size: u64,
    modified: u64,
    sha256: String,
}
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Packed {
    pub id: String,
    pub title: String,
    pub platform: Platform,
    steam_id: Option<u32>,
    files: Vec<Saved>,
}
impl Packed {
    pub fn last(&self) -> u64 {
        self.files.iter().map(|f| f.modified).max().unwrap_or(0)
    }
    pub fn count(&self) -> usize {
        self.files.len()
    }
}
#[derive(Serialize, Deserialize, Debug)]
pub struct Contents {
    korogame_saves: u32,
    made: u64,
    pub games: Vec<Packed>,
}
const CARDS: &str = "ps2-memory-cards";

/// What a game has: its files, by root and path.
fn all_of(store: &Store, game: &Game, places: &HashMap<String, Vec<Place>>) -> Found {
    if game.platform == Platform::Pc {
        return collect(&here(store, game), places.get(&game.id).map_or(&[], |p| p));
    }
    console::saved(store, game).into_iter().flat_map(|(root, dir, pattern)| files(&dir, &pattern).into_iter().map(move |f| {
        let from = dir.join(&f);
        let t = fs::metadata(&from).and_then(|m| m.modified()).unwrap_or(UNIX_EPOCH);
        ((root.to_string(), f), (from, t))
    })).collect()
}
fn cards(store: &Store) -> Found {
    let dir = pcsx2(store).join("memcards");
    let mut out = Found::new();
    // A card is one file, or a folder with files.
    for f in fs::read_dir(&dir).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".ps2") && !e.file_type().is_ok_and(|t| t.is_symlink())) {
        let name = PathBuf::from(f.file_name());
        let list = if f.path().is_dir() { files(&f.path(), "**").into_iter().map(|p| name.join(p)).collect() } else { vec![name] };
        for p in list {
            let from = dir.join(&p);
            let t = fs::metadata(&from).and_then(|m| m.modified()).unwrap_or(UNIX_EPOCH);
            out.insert(("Memory cards".into(), p), (from, t));
        }
    }
    out
}
/// Names that every system accepts in a zip file.
fn folder(title: &str) -> String {
    let t: String = title.chars().map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { ' ' } else { c }).collect();
    t.split_whitespace().collect::<Vec<_>>().join(" ").trim_end_matches('.').to_string()
}
fn scratch(store: &Store, name: &str) -> io::Result<PathBuf> {
    // A backup is packed while another file is open.
    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let d = store.data.join(format!(".saves-{name}-{}-{n}", std::process::id()));
    if d.exists() {
        fs::remove_dir_all(&d)?;
    }
    fs::create_dir_all(&d)?;
    Ok(d)
}
/// Removes a working folder at the end, whatever happens.
struct Clean(PathBuf);
impl Drop for Clean {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Packs the saved games into a new zip file and reads it back. None: there is nothing to pack.
fn pack(store: &Store, games: &[&Game], with_cards: bool, to: &Path) -> io::Result<Option<Contents>> {
    let pc: Vec<&Game> = games.iter().copied().filter(|g| g.platform == Platform::Pc).collect();
    let places = if pc.is_empty() { HashMap::new() } else { find(store, &pc)? };
    let stage = Clean(scratch(store, "pack")?);
    let mut contents = Contents { korogame_saves: 1, made: ms(SystemTime::now()), games: vec![] };
    let mut names = BTreeSet::new();
    let mut add = |id: &str, title: &str, platform: Platform, steam_id: Option<u32>, found: Found| -> io::Result<()> {
        if found.is_empty() {
            return Ok(());
        }
        let base = format!("{}/{}", platform.name(), folder(title));
        let base = if names.insert(base.to_lowercase()) { base } else { format!("{base} ({})", folder(id)) };
        let mut files = vec![];
        for ((root, path), (from, time)) in found {
            let inside = format!("{base}/{root}/{}", path.display());
            let there = stage.0.join(&inside);
            copy(&from, &there)?;
            files.push(Saved { path: inside, root, size: fs::metadata(&there)?.len(), modified: ms(time), sha256: hash(&there)? });
        }
        contents.games.push(Packed { id: id.into(), title: title.into(), platform, steam_id, files });
        Ok(())
    };
    for g in games {
        let m = store.meta(&g.id);
        let steam = m.steam_id.or(g.id.strip_prefix("steam-").and_then(|n| n.parse().ok()));
        add(&g.id, m.title.as_ref().unwrap_or(&g.title), g.platform, steam, all_of(store, g, &places))?;
    }
    if with_cards {
        add(CARDS, "Memory cards", Platform::Ps2, None, cards(store))?;
    }
    if contents.games.is_empty() {
        return Ok(None);
    }
    fs::write(stage.0.join("saves.json"), serde_json::to_vec_pretty(&contents)?)?;
    fs::create_dir_all(to.parent().unwrap())?;
    let part = to.with_extension("part");
    let mut top: Vec<_> = fs::read_dir(&stage.0)?.flatten().map(|e| e.file_name()).collect();
    top.sort();
    let done = Command::new("bsdtar").args(["--format", "zip", "--uid", "0", "--gid", "0", "-cf"]).arg(&part).arg("-C").arg(&stage.0).args(top).stdin(Stdio::null()).output()?;
    let good = if done.status.success() { unpack(store, &part).map(drop) } else { err(String::from_utf8_lossy(&done.stderr).trim()) };
    if let Err(e) = good {
        let _ = fs::remove_file(&part);
        return err(format!("the zip file could not be written: {e}"));
    }
    // Never over an existing file.
    fs::hard_link(&part, to).or_else(|e| if e.kind() == io::ErrorKind::AlreadyExists || to.exists() { Err(e) } else { fs::rename(&part, to) })?;
    let _ = fs::remove_file(&part);
    Ok(Some(contents))
}

/// Opens a zip file of saved games in a working folder and checks every file in it.
fn unpack(store: &Store, zip: &Path) -> io::Result<(Clean, Contents)> {
    let list = Command::new("bsdtar").arg("-tvf").arg(zip).stdin(Stdio::null()).output()?;
    if !list.status.success() {
        return err("this is not a complete zip file");
    }
    if String::from_utf8_lossy(&list.stdout).lines().any(|l| !l.starts_with('-') && !l.starts_with('d')) {
        return err("this zip file contains links, which saved games never do");
    }
    let dir = Clean(scratch(store, "open")?);
    // bsdtar itself refuses paths with .. and removes a leading slash.
    let out = Command::new("bsdtar").arg("-xf").arg(zip).arg("-C").arg(&dir.0).args(["--no-same-owner", "--no-same-permissions"]).stdin(Stdio::null()).output()?;
    if !out.status.success() {
        return err("this zip file is damaged");
    }
    let c: Contents = fs::read(dir.0.join("saves.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).ok_or_else(|| io::Error::other("this zip file was not made by Korogame"))?;
    if c.korogame_saves != 1 {
        return err("this zip file comes from a newer Korogame");
    }
    for f in c.games.iter().flat_map(|g| &g.files) {
        let p = Path::new(&f.path);
        let known = ROOTS.contains(&f.root.as_str()) || ["Save states", "Memory cards", "Saves"].contains(&f.root.as_str());
        if !known || inside(f).is_none() || !p.components().all(|c| matches!(c, Component::Normal(_))) || !dir.0.join(p).is_file() {
            return err(format!("the list in this zip file is wrong at {}", f.path));
        }
        if hash(&dir.0.join(p))? != f.sha256 {
            return err(format!("{} is damaged in this zip file", f.path));
        }
    }
    Ok((dir, c))
}
/// The path below the root: platform/game/root/path.
fn inside(f: &Saved) -> Option<&Path> {
    let mut parts = f.path.splitn(4, '/').skip(2);
    (parts.next()? == f.root).then_some(())?;
    parts.next().filter(|p| !p.is_empty()).map(Path::new)
}
pub fn look(store: &Store, zip: &Path) -> io::Result<Contents> {
    unpack(store, zip).map(|u| u.1)
}

fn now() -> String {
    Command::new("date").arg("+%F %H-%M-%S").output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}
/// A day and time for the player.
pub fn day(ms: u64) -> String {
    Command::new("date").args(["-d", &format!("@{}", ms / 1000), "+%-d %b %Y, %H:%M"]).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}
/// Large files belong on the DATA partition when there is one.
pub fn export_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let data = home.join("DATA");
    if data.is_dir() { data } else { home }.join("Korogame saves")
}
/// All saved games, or one game's, into a new file.
pub fn export(store: &Store, one: Option<&Game>, dir: &Path) -> io::Result<String> {
    let all = store.games();
    let games: Vec<&Game> = one.map_or_else(|| all.iter().collect(), |g| vec![g]);
    closed(store, &games)?;
    let name = one.map_or("Saved games".into(), |g| folder(store.meta(&g.id).title.as_ref().unwrap_or(&g.title)));
    let to = dir.join(format!("{name} {}.zip", now()));
    // A memory card holds many games at once, so one PS2 game brings all cards along.
    match pack(store, &games, one.is_none_or(|g| g.platform == Platform::Ps2), &to)? {
        Some(c) => Ok(format!("{} files of {} games: {}", c.games.iter().map(Packed::count).sum::<usize>(), c.games.iter().filter(|g| g.id != CARDS).count(), to.display())),
        None => err("no saved games found"),
    }
}
fn backup(store: &Store, game: &Game) -> io::Result<()> {
    let dir = store.data.join("backups/saves");
    pack(store, &[game], false, &dir.join(format!("{} {}.zip", safe(&game.id), now()))).map(drop)
}
/// Puts saved games back. Games that are not in the library are left out and named.
pub fn restore(store: &Store, zip: &Path, only: Option<&str>) -> io::Result<String> {
    let (dir, contents) = unpack(store, zip)?;
    let library = store.games();
    let (mut n, mut done, mut missing) = (0, 0, vec![]);
    let todo: Vec<(&Packed, Option<&Game>)> = contents.games.iter().filter(|p| only.is_none_or(|o| o == p.id)).map(|p| {
        let same = |g: &&Game| g.platform == p.platform && (p.steam_id.is_some() && store.meta(&g.id).steam_id == p.steam_id);
        (p, library.iter().find(|g| g.id == p.id).or_else(|| library.iter().find(same)))
    }).collect();
    closed(store, &todo.iter().filter_map(|t| t.1).collect::<Vec<_>>())?;
    for (p, game) in todo {
        let side: Side = match game {
            _ if p.id == CARDS => vec![("Memory cards", pcsx2(store).join("memcards"))],
            Some(g) if p.platform == Platform::Pc => {
                prepare(store, g)?;
                here(store, g)
            }
            Some(g) => console::saved(store, g).into_iter().map(|(root, dir, _)| (root, dir)).collect(),
            None => {
                missing.push(p.title.as_str());
                continue;
            }
        };
        let mut files = vec![];
        for f in &p.files {
            let Some(to) = inside(f).and_then(|i| target(&side, &f.root, i)) else { return err(format!("{} leads out of the game's environment", f.path)) };
            if !to.is_file() || hash(&to)? != f.sha256 {
                files.push((dir.0.join(&f.path), to, f.modified));
            }
        }
        if files.is_empty() {
            done += 1;
            continue;
        }
        if p.id == CARDS {
            pack(store, &[], true, &store.data.join("backups/saves").join(format!("memory cards {}.zip", now())))?;
        } else if let Some(g) = game {
            backup(store, g)?;
        }
        for (from, to, time) in files {
            copy(&from, &to)?;
            fs::File::options().write(true).open(&to)?.set_modified(UNIX_EPOCH + Duration::from_millis(time))?;
            n += 1;
        }
        done += 1;
    }
    let rest = if missing.is_empty() { String::new() } else { format!(". Not in the library, so left out: {}", missing.join(", ")) };
    Ok(format!("{n} files put back, {done} games checked{rest}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn game(id: &str, title: &str, platform: Platform, path: &Path) -> Game {
        Game { id: id.into(), title: title.into(), platform, year: None, path: path.into(), exe: None, needs: vec![], crc: Some("0xABCDEF01".into()) }
    }
    const LIST: &str = "\"Other: Game\":\n  files:\n    \"<base>/save\":\n      tags:\n        - save\n  steam:\n    id: 99\nQuest:\n  files:\n    \"<base>/slots/*.sav\":\n      tags:\n        - save\n      when:\n        - os: windows\n    \"<winDocuments>/Quest/<storeUserId>\":\n      tags:\n        - save\n      when:\n        - os: windows\n          store: steam\n    \"<winAppData>/Quest/cfg.ini\":\n      tags:\n        - config\n    \"<xdgData>/Quest\":\n      tags:\n        - save\n      when:\n        - os: linux\n    \"<winLocalAppData>\":\n      tags:\n        - save\n  id:\n    steamExtra:\n      - 7\n  steam:\n    id: 42\n";
    #[test]
    fn reads_the_list() {
        let g = game("steam-42", "Quest HD", Platform::Pc, Path::new("/g"));
        let p = find_in(LIST, false, &[(&g, Some(42), "Quest HD".into())]);
        assert_eq!(p["steam-42"], [("Documents", "Quest/*".to_string()), ("Game folder", "slots/*.sav".into())]);
        let by_name = game("pc-x", "quest", Platform::Pc, Path::new("/g"));
        assert_eq!(find_in(LIST, false, &[(&by_name, None, "quest".into())])["pc-x"].len(), 2);
        assert!(find_in(LIST, false, &[(&by_name, Some(1), "Nothing".into())])["pc-x"].is_empty());
    }
    fn put(p: PathBuf, t: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, t).unwrap();
    }
    #[test]
    fn settings_once() {
        let dir = std::env::temp_dir().join(format!("korogame-settings-{}", std::process::id()));
        let s = Store { fs: dir.clone(), data: dir.join("data") };
        let g = game("pc-v", "V", Platform::Pc, &dir.join("v"));
        let entry = ["  files:", "    \"<winDocuments>/V/settings.xml\":", "      tags:", "        - config", "    \"<winDocuments>/V/slots\":", "      tags:", "        - config", "        - save"];
        assert_eq!(places(&entry, true), [("Documents", "V/settings.xml".to_string())]);
        assert_eq!(places(&entry, false), [("Documents", "V/slots".to_string())]);
        let xml = |q: &str, card: &str| format!("<Q>{q}</Q><VideoCardDescription>{card}</VideoCardDescription>");
        let (windows, user) = (dir.join("win"), run::prefix(&s, "pc-v").join("drive_c/users/steamuser"));
        put(windows.join("Users/Me/Documents/V/settings.xml"), &xml("high", "AMD Radeon RX 6800 XT"));
        put(run::prefix(&s, "pc-v").join("system.reg"), "");
        let bring = |again| settings_from(&s, &g, &windows, again, || Ok(places(&entry, true))).unwrap();
        assert_eq!(settings_from(&s, &g, &windows, false, || Ok(vec![])).unwrap(), 0); // nothing found: asked again next time
        assert_eq!(bring(false), 0); // how the card is called here is not known yet
        put(user.join("Documents/V/settings.xml"), &xml("low", "Radeon"));
        assert_eq!(bring(false), 1);
        let now = || fs::read_to_string(user.join("Documents/V/settings.xml")).unwrap();
        assert_eq!(now(), xml("high", "Radeon"));
        assert_eq!(fs::read_to_string(user.join("Documents/V/settings.xml.before-korogame")).unwrap(), xml("low", "Radeon"));
        put(user.join("Documents/V/settings.xml"), &xml("mine", "Radeon"));
        assert_eq!(bring(false), 0);
        assert_eq!(now(), xml("mine", "Radeon"));
        assert_eq!(bring(true), 1);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn packs_and_brings_back() {
        let base = std::env::temp_dir().join(format!("korogame-saves-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let make = |name: &str| {
            let s = Store { fs: base.join(name), data: base.join(name).join("data") };
            let g = [game("steam-42", "Quest: Two", Platform::Pc, &base.join(name).join("game")), game("ps2-SLUS-1", "Disc", Platform::Ps2, Path::new("/d.iso"))];
            put(s.data.join("games.json"), &serde_json::to_string(&g).unwrap());
            put(s.fs.join("downloads/save-places.yaml"), LIST);
            put(run::prefix(&s, "steam-42").join("system.reg"), "");
            (s, g)
        };
        let (a, _) = make("a");
        let docs = "drive_c/users/steamuser/Documents/quest/123/deep/s.dat";
        put(run::prefix(&a, "steam-42").join(docs), "one");
        put(base.join("a/game/Slots/1.SAV"), "two");
        put(base.join("a/game/Slots/readme.txt"), "no");
        put(a.data.join("pcsx2/PCSX2/memcards/Mcd001.ps2"), "card");
        put(a.data.join("pcsx2/PCSX2/sstates/SLUS-1 (ABCDEF01).01.p2s"), "state");
        std::os::unix::fs::symlink("/etc", run::prefix(&a, "steam-42").join("drive_c/users/steamuser/Documents/quest/456")).unwrap();
        let note = export(&a, None, &base.join("out")).unwrap();
        assert!(note.starts_with("4 files of 2 games"), "{note}");
        let zip = fs::read_dir(base.join("out")).unwrap().next().unwrap().unwrap().path();

        let (b, g) = make("b");
        put(run::prefix(&b, "steam-42").join(docs), "older");
        assert!(restore(&b, &zip, None).unwrap().starts_with("4 files put back, 3 games"));
        assert_eq!(fs::read_to_string(run::prefix(&b, "steam-42").join(docs)).unwrap(), "one");
        assert_eq!(fs::read_to_string(base.join("b/game/Slots/1.SAV")).unwrap(), "two");
        assert_eq!(fs::read_to_string(b.data.join("pcsx2/PCSX2/memcards/Mcd001.ps2")).unwrap(), "card");
        assert_eq!(fs::read_dir(b.data.join("backups/saves")).unwrap().count(), 1); // the older one
        assert!(restore(&b, &zip, None).unwrap().starts_with("0 files"));
        assert!(fs::read_dir(&b.data).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().starts_with(".saves")));

        // Cut off, or changed inside: refused, and nothing is touched.
        let bytes = fs::read(&zip).unwrap();
        fs::write(base.join("cut.zip"), &bytes[..bytes.len() / 2]).unwrap();
        assert!(look(&b, &base.join("cut.zip")).is_err());

        // Saves from Windows: other upper and lower case, a second user, and files that are here already.
        let w = base.join("windows");
        put(w.join("Users/Old/Documents/Quest/1/s.dat"), "old user");
        put(w.join("Users/Me/OneDrive/Documentos/QUEST/123/deep/s.dat"), "from windows");
        fs::File::options().write(true).open(w.join("Users/Old/Documents/Quest/1/s.dat")).unwrap().set_modified(UNIX_EPOCH + Duration::from_secs(9)).unwrap();
        let places = find(&b, &[&g[0]]).unwrap();
        let f = in_windows(&w, &places["steam-42"]);
        assert_eq!(f.len(), 1);
        assert_eq!(target(&here(&b, &g[0]), "Documents", &f.keys().next().unwrap().1).unwrap(), run::prefix(&b, "steam-42").join(docs));
        assert_eq!(target(&here(&b, &g[0]), "Documents", Path::new("../x")), None);
        fs::remove_dir_all(&base).unwrap();
    }
}
