//! Finds Windows games: Steam libraries, GOG installs and portable folders. Only reads.
use crate::{Game, Need, Platform};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

const EXE_DEPTH: usize = 6;

/// Every installed game of a Steam library folder (the one that holds `steamapps`).
pub fn scan_steam(library: &Path) -> Vec<Game> {
    let apps = library.join("steamapps");
    let mut games: Vec<Game> = entries(&apps)
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e == "acf"))
        .filter_map(|p| {
            let text = fs::read_to_string(p).ok()?;
            let id = vdf(&text, "appid")?;
            let dir = apps.join("common").join(vdf(&text, "installdir")?);
            let title = clean_title(&vdf(&text, "name")?);
            dir.is_dir().then(|| build(format!("steam-{id}"), title, dir))
        })
        .collect();
    games.sort_by(|a, b| a.id.cmp(&b.id));
    games
}

/// Imports one folder: a GOG install or any portable game.
/// `None` when no Windows program is inside.
pub fn import(dir: &Path) -> Option<Game> {
    if dir.is_file() {
        // The program itself: the game's name is on the first folder above that is not a technical one.
        let inner = ["bin", "binaries", "win32", "win64", "x64", "x86", "system", "release", "game"];
        let root = dir.ancestors().skip(1).find(|a| a.file_name().is_some_and(|n| !inner.contains(&n.to_string_lossy().to_lowercase().as_str())))?;
        let folder = root.file_name()?.to_string_lossy().into_owned();
        let mut game = build(format!("pc-{}", slug(&folder)), folder, root.into());
        if let Some(name) = product_name(dir).filter(|n| related(n, &game.title)) {
            game.title = name;
        }
        game.exe = Some(dir.into());
        return Some(game);
    }
    let folder = dir.file_name()?.to_string_lossy().into_owned();
    if let Some((id, title, exe)) = gog(dir) {
        let mut game = build(format!("gog-{id}"), title, dir.into());
        game.exe = exe.or(game.exe);
        return Some(game);
    }
    let id = format!("pc-{}", slug(&folder));
    let mut game = build(id, folder, dir.into());
    // Folder names are often short ("GTA IV"): the program knows its full name.
    // Engines write their own name there, so it has to share something with the folder.
    if let Some(name) = product_name(game.exe.as_deref()?).filter(|n| related(n, &game.title)) {
        game.title = name;
    }
    Some(game)
}

fn build(id: String, title: String, dir: PathBuf) -> Game {
    let files = walk(&dir);
    let exe = main_exe(&dir, &title, &files);
    let mut needs = needs(exe.as_deref(), &files);
    if !needs.contains(&Need::Ubisoft) && crate::ubisoft::wanted(&dir) {
        needs.push(Need::Ubisoft);
    }
    Game { id, title, platform: Platform::Pc, year: None, path: dir, exe, needs, crc: None }
}

fn needs(exe: Option<&Path>, files: &[PathBuf]) -> Vec<Need> {
    let mut out = vec![];
    // Other launchers' overlay folders hold copies of these files.
    let has = |names: &[&str]| {
        files.iter().any(|f| {
            !f.components().any(|c| c.as_os_str() == "__overlay")
                && f.file_name().is_some_and(|n| names.iter().any(|x| n.eq_ignore_ascii_case(x)))
        })
    };
    if exe.is_some_and(|e| sections(e).iter().any(|s| s == ".bind") || uses_old_steam(e)) {
        out.push(Need::Steam);
    } else if has(&["steam_api.dll", "steam_api64.dll"]) {
        out.push(Need::MaybeSteam);
    }
    if has(&["Activation.dll", "Activation64.dll"]) {
        out.push(Need::EaApp);
    }
    if has(&["uplay_r1_loader.dll", "uplay_r1_loader64.dll", "upc_r2_loader64.dll", "UbiorbitapiR2_loader.dll", "ubiorbitapi_r2_loader.dll"]) {
        out.push(Need::Ubisoft);
    }
    if has(&["PlayGTAV.exe", "PlayGTAIV.exe"]) {
        out.push(Need::Rockstar);
    }
    if has(&["EasyAntiCheat_Setup.exe", "EasyAntiCheat_EOS_Setup.exe", "BEService.exe", "BEService_x64.exe", "EAAntiCheat.Installer.exe"]) {
        out.push(Need::AntiCheat);
    }
    out
}

/// The most likely program to start: named like the game, large, and not a tool.
fn main_exe(dir: &Path, title: &str, files: &[PathBuf]) -> Option<PathBuf> {
    const TOOLS: [&str; 25] = [
        "unins", "setup", "install", "redist", "crash", "report", "dxweb", "directx", "dotnet", "touchup", "cleanup",
        "helper", "server", "ded", "editor", "config", "settings", "activation", "easyanticheat", "beservice", "benchmark", "test", "update", "language", "check",
    ];
    let words: Vec<String> = title.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() > 1).map(Into::into).collect();
    let want = squash(title);
    let initials: String = title.split_whitespace().filter_map(|w| w.chars().next()).filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    let best = files
        .iter()
        .filter(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")))
        .filter_map(|f| {
            let rel = f.strip_prefix(dir).ok()?;
            let name = f.file_stem()?.to_string_lossy().to_lowercase();
            let folder = rel.parent()?.to_string_lossy().to_lowercase();
            let mut score = 0i64;
            if TOOLS.iter().any(|t| name.contains(t) && !want.contains(t)) {
                score -= 100;
            }
            if ["redist", "installer", "__overlay", "support", "directx"].iter().any(|t| folder.contains(t)) {
                score -= 100;
            }
            if name.contains("launcher") {
                score -= 25;
            }
            let short = squash(&name);
            if short == want {
                score += 60;
            } else if short.len() > 2 && (want.contains(&short) || short.contains(&want)) {
                score += 40;
            }
            if initials.len() > 1 && short.starts_with(&initials) {
                score += 30;
            }
            score += 10 * words.iter().filter(|w| short.contains(*w)).count() as i64;
            let mb = fs::metadata(f).ok()?.len() / 1_000_000;
            score += (mb.min(60) / 3) as i64;
            if short.ends_with("shipping") {
                score += 20; // Unreal's real program, next to a small starter
            }
            score -= 3 * rel.components().count() as i64;
            Some((score, std::cmp::Reverse(rel.as_os_str().len()), f.clone()))
        })
        .max()
        .filter(|(score, ..)| *score > -60)
        .map(|(.., f)| f)?;
    // Some games refuse to run unless their own starter is used: LaunchGTAIV.exe, PlayGTAV.exe.
    let stem = best.file_stem()?.to_string_lossy().to_lowercase();
    let starter = files.iter().find(|f| {
        let name = f.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        f.parent() == best.parent() && (name == format!("launch{stem}.exe") || (stem == "gta5" && name == "playgtav.exe"))
    });
    Some(starter.cloned().unwrap_or(best))
}

fn gog(dir: &Path) -> Option<(String, String, Option<PathBuf>)> {
    // DLC files name their base game in rootGameId.
    entries(dir).into_iter().find_map(|p| {
        let name = p.file_name()?.to_str()?;
        if !(name.starts_with("goggame-") && name.ends_with(".info")) {
            return None;
        }
        let j: serde_json::Value = serde_json::from_str(fs::read_to_string(&p).ok()?.trim_start_matches('\u{feff}')).ok()?;
        let id = j["gameId"].as_str()?;
        if j["rootGameId"].as_str().is_some_and(|r| r != id) {
            return None;
        }
        let task = j["playTasks"].as_array().and_then(|t| t.iter().find(|t| t["isPrimary"] == true));
        let exe = task.and_then(|t| t["path"].as_str()).and_then(|p| find_ci(dir, p));
        Some((id.into(), clean_title(j["name"].as_str()?), exe))
    })
}

/// Windows paths ignore case, Linux ones do not.
fn find_ci(dir: &Path, windows_path: &str) -> Option<PathBuf> {
    windows_path.split(['\\', '/']).filter(|s| !s.is_empty()).try_fold(dir.to_path_buf(), |at, part| {
        if part == ".." {
            return None;
        }
        entries(&at).into_iter().find(|p| p.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase() == part.to_lowercase()))
    })
}

/// Early Steam games load Steam.dll, which only the Steam program provides.
fn uses_old_steam(exe: &Path) -> bool {
    if fs::metadata(exe).map_or(true, |m| m.len() > 60_000_000) {
        return false; // later games are larger and use steam_api instead
    }
    fs::read(exe).is_ok_and(|d| d.to_ascii_lowercase().windows(10).any(|w| w == b"\0steam.dll"))
}

pub fn is_32bit(exe: &Path) -> bool {
    let mut head = vec![];
    if fs::File::open(exe).and_then(|f| f.take(4096).read_to_end(&mut head)).is_err() {
        return false;
    }
    let at = |i: usize| head.get(i).copied().unwrap_or(0) as usize;
    let pe = at(0x3c) | at(0x3d) << 8;
    head.get(pe..pe + 6) == Some(b"PE\0\0\x4c\x01")
}

/// Section names of a Windows program.
fn sections(exe: &Path) -> Vec<String> {
    let mut head = vec![];
    let ok = fs::File::open(exe).and_then(|f| f.take(16 * 1024).read_to_end(&mut head)).is_ok();
    let parse = || -> Option<Vec<String>> {
        let num = |at: usize, len: usize| Some(head.get(at..at + len)?.iter().rev().fold(0usize, |n, b| n << 8 | *b as usize));
        let pe = num(0x3c, 4)?;
        if head.get(pe..pe + 4)? != b"PE\0\0" {
            return None;
        }
        let table = pe + 24 + num(pe + 20, 2)?;
        (0..num(pe + 6, 2)?)
            .map(|i| Some(String::from_utf8_lossy(head.get(table + i * 40..table + i * 40 + 8)?).trim_end_matches('\0').to_string()))
            .collect()
    };
    if ok { parse().unwrap_or_default() } else { vec![] }
}

/// The official name written inside a Windows program.
pub fn product_name(exe: &Path) -> Option<String> {
    if fs::metadata(exe).ok()?.len() > 300_000_000 {
        return None;
    }
    let data = fs::read(exe).ok()?;
    let key: Vec<u8> = "ProductName\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let at = data.windows(key.len()).rposition(|w| w == key)? + key.len();
    let units: Vec<u16> = data[at..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).skip_while(|c| *c == 0).take_while(|c| *c != 0).take(100).collect();
    let name = clean_title(&String::from_utf16(&units).ok()?.replace("(R)", "").replace("(TM)", ""));
    let name = name.trim_end_matches(" Game").split(" for Windows").next()?.replace(" :", ":");
    (name.len() > 2).then_some(name)
}

/// Same words, or one is the initials of the other.
fn related(name: &str, folder: &str) -> bool {
    let initials: String = name.split_whitespace().filter_map(|w| w.chars().next()).filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    let (n, f) = (squash(name), squash(folder));
    if f.len() > n.len() && f.contains(&n) {
        return false; // the folder says more: "FarCry3 blood dragon"
    }
    n.contains(&f) || (initials.len() > 2 && (f.starts_with(&initials[..3]) || initials.starts_with(&f)))
        || folder.to_lowercase().split_whitespace().any(|w| w.len() > 3 && n.contains(w))
}

fn vdf(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let mut parts = l.split('"');
        (parts.nth(1)? == key).then(|| parts.nth(1).map(Into::into))?
    })
}

fn clean_title(t: &str) -> String {
    t.replace(['™', '®', '©'], "").split_whitespace().collect::<Vec<_>>().join(" ")
}
fn squash(t: &str) -> String {
    t.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}
fn slug(t: &str) -> String {
    t.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("-")
}
fn entries(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    v.sort();
    v
}
/// Programs and libraries below `dir`; other files do not matter here.
fn walk(dir: &Path) -> Vec<PathBuf> {
    fn go(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            let Ok(t) = e.file_type() else { continue };
            let p = e.path();
            if t.is_dir() && depth > 0 {
                go(&p, depth - 1, out);
            } else if t.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("exe") || x.eq_ignore_ascii_case("dll")) {
                out.push(p);
            }
        }
    }
    let mut out = vec![];
    go(dir, EXE_DEPTH, &mut out);
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_steam_manifests() {
        let t = "\"AppState\"\n{\n\t\"appid\"\t\t\"2320\"\n\t\"name\"\t\t\"Quake II\"\n}";
        assert_eq!(vdf(t, "appid").as_deref(), Some("2320"));
        assert_eq!(vdf(t, "name").as_deref(), Some("Quake II"));
        assert_eq!(vdf(t, "missing"), None);
    }
    #[test]
    fn relates_names() {
        assert!(related("Grand Theft Auto IV", "GTA IV"));
        assert!(related("Halo 2", "Halo2"));
        assert!(!related("Far Cry 3", "FarCry3 blood dragon"));
        assert!(!related("Unreal Engine", "Outlast wistle"));
    }
    #[test]
    fn finds_copy_protection() {
        let mut pe = vec![0u8; 0x200];
        pe[0x3c] = 0x80;
        pe[0x80..0x84].copy_from_slice(b"PE\0\0");
        pe[0x86] = 2;
        pe[0x94] = 0xe0;
        let table = 0x80 + 24 + 0xe0;
        pe[table..table + 5].copy_from_slice(b".text");
        pe[table + 40..table + 45].copy_from_slice(b".bind");
        let f = std::env::temp_dir().join(format!("korogame-pe-{}", std::process::id()));
        fs::write(&f, &pe).unwrap();
        let found = sections(&f);
        fs::write(&f, b"not a program").unwrap();
        let none = sections(&f);
        fs::remove_file(&f).unwrap();
        assert_eq!(found, [".text", ".bind"]);
        assert!(none.is_empty());
    }
}
