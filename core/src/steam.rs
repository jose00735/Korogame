//! The Steam program: found, started in the background, and asked whether the player is signed in.
use serde::Serialize;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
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
    // Its own group: it stays when Korogame closes.
    let mut child = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0).spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Starts Steam when needed and waits until the player is signed in.
pub fn ready(wait: Duration) -> io::Result<()> {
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
    fn reads_the_connection() {
        let on = "[2026-12-23 02:00:00] [Logging On, 0, 0] [U:1:1] x\n[2026-12-23 02:00:01] [Logged On, 4, 1] [U:1:1] done\nnoise\n";
        assert!(super::signed_in(on.as_bytes()));
        assert!(!super::signed_in(format!("{on}[2026-12-23 03:00:00] [Logged Off, 4, 1] [U:1:1] bye\n").as_bytes()));
        assert!(!super::signed_in(b""));
    }
}
