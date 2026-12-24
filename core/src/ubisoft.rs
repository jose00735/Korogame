//! Ubisoft Connect for the games whose Proton fix installs it: the fix downloads 250 MB without showing it,
//! and takes a download that broke off for a complete one. So Korogame fetches it first, and checks it.
use crate::store::{Meta, Store};
use crate::{Game, pc, run};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

const URL: &str = "https://ubistatic3-a.akamaihd.net/orbit/launcher_installer/UbisoftConnectInstaller.exe";

/// Where winetricks looks for downloads (W_CACHE). In the storage image: large files do not belong on the system partition.
pub fn downloads(store: &Store) -> PathBuf {
    store.fs.join("downloads/winetricks")
}
/// Whether Proton brings Ubisoft Connect for this game.
pub fn provided(store: &Store, meta: &Meta) -> bool {
    let fix = |id| store.fs.join("proton").join(meta.proton.as_deref().unwrap_or("current")).join(format!("protonfixes/gamefixes-steam/{id}.py"));
    meta.steam_id.is_some_and(|id| fs::read_to_string(fix(id)).is_ok_and(|t| t.contains("ubisoftconnect")))
}
fn installed(prefix: &Path) -> bool {
    let c = if prefix.join("drive_c").is_dir() { prefix.join("drive_c") } else { prefix.join("pfx/drive_c") };
    let dir = c.join("Program Files (x86)/Ubisoft/Ubisoft Game Launcher");
    dir.join("UbisoftConnect.exe").is_file() || dir.join("upc.exe").is_file()
}

/// Before a game starts. Does nothing when all is there.
pub fn prepare(store: &Store, game: &Game, meta: &Meta, say: &dyn Fn(String)) -> io::Result<()> {
    if !provided(store, meta) {
        return Ok(());
    }
    let prefix = run::prefix(store, &game.id);
    if !installed(&prefix) {
        download(&downloads(store).join("ubisoftconnect/UbisoftConnectInstaller.exe"), say)?;
    }
    let done = prefix.join("korogame-registry");
    let entries = fs::read_dir(&game.path)?.flatten().map(|f| f.path()).filter(|p| p.to_string_lossy().ends_with("_install.vdf")).filter_map(|p| registry(&fs::read_to_string(p).ok()?, &game.path, run::exe(game, meta).is_some_and(|e| pc::is_32bit(&e)))).collect::<String>();
    if !entries.is_empty() && !done.exists() || !installed(&prefix) {
        say("Installing Ubisoft Connect".into());
        let text = format!("Windows Registry Editor Version 5.00\r\n{entries}");
        fs::create_dir_all(&prefix)?;
        let file = prefix.join("korogame.reg");
        // Windows' own 16-bit text, so that names with accents survive.
        fs::write(&file, [0xfeffu16].into_iter().chain(text.encode_utf16()).flat_map(u16::to_le_bytes).collect::<Vec<u8>>())?;
        // Any start of Proton also applies the game's fix, which installs Ubisoft Connect.
        let status = run::tool(store, game, meta, &["regedit", "/S", &format!("Z:{}", file.display()).replace('/', "\\")])?.wait()?;
        if !installed(&prefix) {
            return Err(io::Error::other("Ubisoft Connect could not be installed. The log in Proton settings says more"));
        }
        if status.success() {
            fs::write(done, "")?;
        }
    }
    Ok(())
}

fn download(to: &Path, say: &dyn Fn(String)) -> io::Result<()> {
    let web = |e: ureq::Error| io::Error::other(format!("Ubisoft Connect could not be downloaded: {e}"));
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_connect(Some(Duration::from_secs(15))).timeout_recv_body(Some(Duration::from_secs(1800))).user_agent("korogame/0.1").build().into();
    let size = |r: &ureq::http::Response<ureq::Body>, k: &str| r.headers().get(k).and_then(|v| v.to_str().ok()?.rsplit('/').next()?.parse::<u64>().ok());
    let have = |p: &Path| fs::metadata(p).map_or(0, |m| m.len());
    let whole = match agent.head(URL).call() {
        Ok(r) => size(&r, "content-length").ok_or_else(|| io::Error::other("Ubisoft's server does not say how large its program is"))?,
        Err(_) if have(to) > 0 => return Ok(()), // offline: it was complete when it got its name
        Err(e) => return Err(web(e)),
    };
    if have(to) == whole {
        return Ok(());
    }
    fs::create_dir_all(to.parent().unwrap())?;
    let part = to.with_extension("part");
    for _ in 0..5 {
        let mut at = have(&part);
        if at > whole {
            fs::remove_file(&part)?;
            at = 0;
        }
        if at < whole {
            let r = agent.get(URL).header("range", format!("bytes={at}-")).call().map_err(web)?;
            let fresh = r.status() != 206;
            let mut file = fs::File::options().create(true).write(true).append(!fresh).truncate(fresh).open(&part)?;
            let mut from = r.into_body().into_reader();
            let mut buf = vec![0; 1 << 17];
            if fresh {
                at = 0;
            }
            // A connection that breaks off: go on from there in the next round.
            while let Ok(n @ 1..) = from.read(&mut buf) {
                file.write_all(&buf[..n])?;
                at += n as u64;
                say(format!("Downloading Ubisoft Connect: {} of {} MB. Only the first time", at >> 20, whole >> 20));
            }
        }
        if have(&part) == whole {
            return fs::rename(&part, to);
        }
    }
    Err(io::Error::other("the download of Ubisoft Connect keeps breaking off. Try again later: it goes on from there"))
}

#[derive(Debug)]
enum Node {
    Text(String),
    List(Vec<(String, Node)>),
}
/// Valve's text format: names and values in quotes, lists in braces.
fn vdf(t: &str) -> Vec<(String, Node)> {
    let (mut stack, mut name): (Vec<(String, Vec<(String, Node)>)>, Option<String>) = (vec![(String::new(), vec![])], None);
    let mut chars = t.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                let mut s = String::new();
                while let Some(c) = chars.next().filter(|c| *c != '"') {
                    s.push(if c == '\\' { chars.next().unwrap_or('\\') } else { c });
                }
                match name.take() {
                    Some(n) => stack.last_mut().unwrap().1.push((n, Node::Text(s))),
                    None => name = Some(s),
                }
            }
            '{' => stack.push((name.take().unwrap_or_default(), vec![])),
            '}' if stack.len() > 1 => {
                let (n, list) = stack.pop().unwrap();
                stack.last_mut().unwrap().1.push((n, Node::List(list)));
            }
            _ => {}
        }
    }
    stack.swap_remove(0).1
}
/// What Steam writes into Windows' registry when it installs a game, as a .reg file without its first line.
fn registry(script: &str, folder: &Path, old: bool) -> Option<String> {
    let find = |l: &[(String, Node)], k: &str| l.iter().position(|(n, _)| n.eq_ignore_ascii_case(k));
    let root = vdf(script);
    let Node::List(all) = &root[find(&root, "InstallScript")?].1 else { return None };
    let Node::List(keys) = &all[find(all, "Registry")?].1 else { return None };
    let windows = format!("Z:{}", folder.display()).replace('/', "\\");
    let mut out = String::new();
    for (key, kinds) in keys {
        let Node::List(kinds) = kinds else { continue };
        let mut lines = String::new();
        for (kind, values) in kinds {
            let Node::List(values) = values else { continue };
            let english = values.iter().filter_map(|(n, v)| match v { Node::List(l) if n == "english" => Some(l), _ => None }).flatten();
            for (n, v) in values.iter().chain(english) {
                let Node::Text(v) = v else { continue };
                let name = if n == "(Default)" { "@".into() } else { format!("\"{n}\"") };
                if kind.eq_ignore_ascii_case("dword") {
                    lines += &format!("{name}=dword:{:08x}\r\n", v.parse::<u32>().unwrap_or(0));
                } else {
                    let v = v.replace("%INSTALLDIR%", &windows).replace("\\\\", "\\").replace('\\', "\\\\").replace('"', "\\\"");
                    lines += &format!("{name}=\"{v}\"\r\n");
                }
            }
        }
        out += &format!("\r\n[{key}]\r\n{lines}");
        // 32-bit programs see their own half of the registry.
        if let Some(rest) = key.strip_prefix("HKEY_LOCAL_MACHINE\\SOFTWARE\\").filter(|_| old) {
            out += &format!("\r\n[HKEY_LOCAL_MACHINE\\SOFTWARE\\Wow6432Node\\{rest}]\r\n{lines}");
        }
    }
    Some(out)
}

/// Older games name the launcher only in Steam's install script.
pub fn wanted(folder: &Path) -> bool {
    fs::read_dir(folder).into_iter().flatten().flatten().any(|f| f.file_name().to_string_lossy().ends_with("_install.vdf") && fs::read_to_string(f.path()).is_ok_and(|t| t.to_lowercase().contains("ubisoft\\\\launcher")))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn writes_the_registry() {
        let t = r#""InstallScript" { "Registry" { "HKEY_LOCAL_MACHINE\\SOFTWARE\\UBISOFT\\A's" { "string" { "installdir" "%INSTALLDIR%\\" "english" { "language" "English" } "french" { "language" "French" } } "dword" { "n" "255" } } } }"#;
        let r = registry(t, Path::new("/home/a/G"), true).unwrap();
        assert!(r.contains("[HKEY_LOCAL_MACHINE\\SOFTWARE\\Wow6432Node\\UBISOFT\\A's]"));
        assert!(r.contains(r#""installdir"="Z:\\home\\a\\G\\""#) && r.contains("\"language\"=\"English\"") && !r.contains("French") && r.contains("dword:000000ff"), "{r}");
        assert!(registry("\"x", Path::new("/"), false).is_none());
    }
}
