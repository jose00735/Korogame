//! The Steam program: found, started in the background, and asked whether the player is signed in.
use serde::Serialize;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use std::{env, fs, io};

#[derive(Serialize, Clone, Copy, PartialEq, Debug)]
pub struct Status {
    pub installed: bool,
    pub running: bool,
    pub signed_in: bool,
}

fn home() -> PathBuf {
    env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}
fn program() -> Option<PathBuf> {
    env::split_paths(&env::var_os("PATH")?).map(|d| d.join("steam")).find(|p| p.is_file())
}
/// Steam's own folder; it exists after its first start.
pub fn folder() -> PathBuf {
    let usual = home().join(".steam/root");
    fs::canonicalize(&usual).unwrap_or_else(|_| home().join(".local/share/Steam"))
}
pub fn installed() -> bool {
    program().is_some()
}
pub fn status() -> Status {
    let pid = fs::read_to_string(home().join(".steam/steam.pid")).unwrap_or_default();
    let name = pid.trim().parse::<u32>().ok().and_then(|p| fs::read_to_string(format!("/proc/{p}/comm")).ok());
    let running = name.is_some_and(|n| n.trim_end().starts_with("steam"));
    Status { installed: installed(), running, signed_in: running && signed_in(&fs::read(folder().join("logs/connection_log.txt")).unwrap_or_default()) }
}
/// Every line of Steam's connection log starts with a time and its state: "[...] [Logged On, 4, 1] ...".
fn signed_in(log: &[u8]) -> bool {
    let end = &log[log.len().saturating_sub(64 << 10)..];
    String::from_utf8_lossy(end).lines().rev().find_map(|l| Some(l.split("] [").nth(1)?.starts_with("Logged On"))).unwrap_or(false)
}

/// Opens Steam. Silent: without its window, unless it has to ask for the password.
pub fn open(silent: bool) -> io::Result<()> {
    let mut c = Command::new(program().ok_or_else(|| io::Error::other("Steam is not installed"))?);
    if silent {
        c.arg("-silent");
    }
    crate::pads::only_ours(&mut c);
    // Its own group: it stays when Korogame closes.
    let mut child = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0).spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

// ---- libraries: Steam says that a game's DLC is not installed when it does not know the folder the game is in
fn library_files() -> [PathBuf; 2] {
    ["config", "steamapps"].map(|d| folder().join(d).join("libraryfolders.vdf"))
}
fn listed(text: &str, library: &Path) -> bool {
    let real = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.into());
    text.lines().filter_map(|l| l.trim().strip_prefix("\"path\"")).any(|v| real(Path::new(&v.trim().trim_matches('"').replace("\\\\", "\\"))) == real(library))
}
/// The list with one more library. None: the text is not such a list.
fn with_library(text: &str, library: &Path, content: &str) -> Option<String> {
    let end = text.trim_end().strip_suffix('}')?;
    let used = text.lines().filter_map(|l| l.strip_prefix("\t\"")?.strip_suffix('"')?.parse::<u32>().ok()).max();
    let path = library.to_str()?.replace('\\', "\\\\").replace('"', "\\\"");
    Some(format!("{end}\t\"{}\"\n\t{{\n\t\t\"path\"\t\t\"{path}\"\n\t\t\"label\"\t\t\"\"\n\t\t\"contentid\"\t\t\"{content}\"\n\t\t\"totalsize\"\t\t\"0\"\n\t\t\"apps\"\n\t\t{{\n\t\t}}\n\t}}\n}}\n", used.map_or(0, |n| n + 1)))
}
/// Whether Steam has this library. True before Steam's first start: there is no list to add it to yet.
pub fn knows(library: &Path) -> bool {
    library_files().iter().filter_map(|f| fs::read_to_string(f).ok()).all(|t| listed(&t, library))
}
/// Only while Steam is closed: it writes its own list when it ends.
fn add_library(library: &Path) -> io::Result<()> {
    let own = fs::read_to_string(library.join("libraryfolder.vdf")).unwrap_or_default();
    let content = own.lines().find_map(|l| l.trim().strip_prefix("\"contentid\"")).map_or("0", |v| v.trim().trim_matches('"'));
    for f in library_files() {
        let Ok(text) = fs::read_to_string(&f) else { continue };
        if listed(&text, library) {
            continue;
        }
        let new = with_library(&text, library, content).ok_or_else(|| io::Error::other(format!("{} has an unknown form", f.display())))?;
        let kept = f.with_extension("vdf.before-korogame");
        if !kept.exists() {
            fs::copy(&f, kept)?;
        }
        let tmp = f.with_extension("tmp");
        fs::write(&tmp, new)?;
        fs::rename(tmp, f)?;
    }
    Ok(())
}
/// A game that Steam looks after now, started by Korogame or not.
fn game_running() -> bool {
    fs::read_dir("/proc").into_iter().flatten().flatten().any(|d| fs::read(d.path().join("environ")).is_ok_and(|e| e.split(|b| *b == 0).any(|v| v.strip_prefix(b"SteamGameId=").is_some_and(|n| !n.is_empty() && n != b"0"))))
}
fn close() -> io::Result<()> {
    if game_running() {
        return Err(io::Error::other("Steam has to restart once to find this game's library: quit the other Steam game first"));
    }
    let mut c = Command::new(program().ok_or_else(|| io::Error::other("Steam is not installed"))?);
    let mut child = c.arg("-shutdown").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0).spawn()?;
    std::thread::spawn(move || child.wait());
    let begin = Instant::now();
    while status().running {
        if begin.elapsed() > Duration::from_secs(60) {
            return Err(io::Error::other("Steam did not close. Close it yourself, then start the game again"));
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    std::thread::sleep(Duration::from_secs(2)); // its last files
    Ok(())
}

/// Starts Steam when needed, with the game's library in its list, and waits until the player is signed in.
pub fn ready(wait: Duration, library: Option<&Path>) -> io::Result<()> {
    if let Some(l) = library.filter(|l| !knows(l)) {
        if status().running {
            close()?;
        }
        add_library(l)?;
    }
    let begin = Instant::now();
    let mut s = status();
    if !s.running {
        open(true)?;
    }
    while !s.signed_in {
        if begin.elapsed() > wait {
            return Err(io::Error::other("Steam is not signed in yet. Sign in to its window, then start the game again"));
        }
        std::thread::sleep(Duration::from_millis(500));
        s = status();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn adds_a_library() {
        use std::path::Path;
        let old = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"/a/steam\"\n\t\t\"apps\"\n\t\t{\n\t\t\t\"149\"\t\t\"5\"\n\t\t}\n\t}\n}\n";
        let (first, second) = (Path::new("/a/steam"), Path::new("/b/Steam Library"));
        assert!(super::listed(old, first) && !super::listed(old, second));
        let new = super::with_library(old, second, "77").unwrap();
        assert!(super::listed(&new, first) && super::listed(&new, second));
        assert!(new.contains("\t\"1\"\n\t{") && new.contains("\"contentid\"\t\t\"77\""));
        assert_eq!(new.matches('{').count(), new.matches('}').count());
        assert!(super::with_library("", second, "0").is_none());
    }
    #[test]
    fn reads_the_connection() {
        let on = "[2026-12-23 02:00:00] [Logging On, 0, 0] [U:1:1] x\n[2026-12-23 02:00:01] [Logged On, 4, 1] [U:1:1] done\nnoise\n";
        assert!(super::signed_in(on.as_bytes()));
        assert!(!super::signed_in(format!("{on}[2026-12-23 03:00:00] [Logged Off, 4, 1] [U:1:1] bye\n").as_bytes()));
        assert!(!super::signed_in(b""));
    }
}
