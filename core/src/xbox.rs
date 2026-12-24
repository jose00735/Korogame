//! Takes pictures and sounds out of the player's own Xbox 360 system files.
//! Reads what lies open in them; encrypted files are counted and left alone.
use serde::Serialize;
use crate::store::Store;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::{fs, io};

#[derive(Default, Serialize, Debug)]
pub struct Taken {
    pub sounds: usize,
    pub pictures: usize,
    pub other: usize,
    /// Files that are encrypted, so nothing was read from them.
    pub locked: Vec<String>,
}

fn u16b(b: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?) as usize)
}
fn u32b(b: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize)
}
fn u32l(b: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize)
}
fn finds<'a>(b: &'a [u8], what: &'static [u8; 4]) -> impl Iterator<Item = usize> + 'a {
    b.windows(4).enumerate().filter(move |(_, w)| *w == what).map(|(i, _)| i)
}

/// How a program is stored, by its own header: where that says so, encrypted or not, and the kind of packing.
fn stored(b: &[u8]) -> Option<(usize, bool, usize)> {
    if !b.starts_with(b"XEX2") {
        return None;
    }
    let count = u32b(b, 20)?.min(200);
    let at = (0..count).find(|i| u32b(b, 24 + i * 8) == Some(0x3ff)).and_then(|i| u32b(b, 28 + i * 8))?;
    Some((at, u16b(b, at + 4)? != 0, u16b(b, at + 6)?))
}
/// Unpacks a program (Microsoft's LZX, as in Windows' .cab files). Damaged data gives what came before it.
fn unpack(b: &[u8], at: usize) -> Option<Vec<u8>> {
    use lzxd::{Lzxd, WindowSize::*};
    let window = [KB32, KB64, KB128, KB256, KB512, MB1, MB2].into_iter().find(|w| Some(*w as usize) == u32b(b, at + 8))?;
    let (mut lzx, mut out) = (Lzxd::new(window), vec![]);
    let (mut from, mut size) = (u32b(b, 8)?, u32b(b, at + 12)?);
    let whole = u32b(b, u32b(b, 16)? + 4)?.min(100 << 20);
    while size > 24 && out.len() < whole {
        let Some(block) = b.get(from..from.checked_add(size)?) else { break };
        from += size;
        size = u32b(block, 0)?; // of the next block; then its checksum
        let mut i = 24;
        while let Some(n) = u16b(block, i).filter(|n| *n > 0) {
            let Some(d) = block.get(i + 2..i + 2 + n).and_then(|c| lzx.decompress_next(c, (whole - out.len()).min(0x8000)).ok()) else { return Some(out) };
            out.extend_from_slice(d);
            i += 2 + n;
        }
    }
    Some(out)
}
/// The files in a system package: blocks of 4 KB, with checksums in between.
fn package(b: &[u8]) -> Option<Vec<(String, Vec<u8>)>> {
    if !(b.starts_with(b"PIRS") || b.starts_with(b"LIVE") || b.starts_with(b"CON ")) {
        return None;
    }
    let start = (u32b(b, 0x340)? + 0xfff) & !0xfff;
    let copies = if b.get(0x37b)? & 1 == 1 { 1 } else { 2 };
    let block = |n: usize| {
        let sums = n / 170 + 1 + if n >= 170 { n / 28900 + 1 } else { 0 } + if n >= 28900 { 1 } else { 0 };
        let at = start + (n + sums * copies) * 4096;
        b.get(at..(at + 4096).min(b.len()))
    };
    let three = |b: &[u8]| b[0] as usize | (b[1] as usize) << 8 | (b[2] as usize) << 16;
    let (tables, first) = (*b.get(0x37c)? as usize, three(b.get(0x37e..0x381)?));
    let mut out = vec![];
    for t in 0..tables {
        for e in block(first + t)?.chunks_exact(64).filter(|e| e[0] != 0 && e[40] & 0x80 == 0) {
            let (name, n, size) = (&e[..(e[40] & 63).min(40) as usize], three(&e[47..50]), u32b(e, 52)?);
            if e[40] & 0x40 == 0 && size > 4096 || size > 200 << 20 {
                continue; // scattered over the package: does not happen in system updates
            }
            let mut data = Vec::with_capacity(size);
            for i in 0..size.div_ceil(4096) {
                data.extend_from_slice(block(n + i)?);
            }
            if data.len() < size {
                return None; // cut off
            }
            data.truncate(size);
            out.push((String::from_utf8_lossy(name).trim_start_matches("$flash_").to_string(), data));
        }
    }
    Some(out)
}

/// A resource archive: a list of (size, place, name), then the files. Gives its files and its end.
fn archive(b: &[u8]) -> Option<(Vec<(String, &[u8])>, usize)> {
    let (list, count) = (u32b(b, 16)?, u16b(b, 20)?);
    let base = 22 + list;
    let (mut at, mut out, mut end) = (22, vec![], base);
    for _ in 0..count {
        let (size, place, n) = (u32b(b, at)?, u32b(b, at + 4)?, *b.get(at + 8)? as usize);
        let name = b.get(at + 9..at + 9 + n)?;
        if !name.iter().all(|c| (32..127).contains(c)) {
            return None;
        }
        at += 9 + n;
        let from = base.checked_add(place)?;
        out.push((String::from_utf8_lossy(name).into_owned(), b.get(from..from.checked_add(size)?)?));
        end = end.max(from + size);
    }
    (count > 0 && at <= base).then_some((out, end))
}
/// Pictures and sounds that lie loose between other data.
fn loose(b: &[u8], skip: &[(usize, usize)]) -> Vec<(String, Vec<u8>)> {
    let free = |i: usize| !skip.iter().any(|(a, z)| (*a..*z).contains(&i));
    let mut out = vec![];
    for i in finds(b, b"\x89PNG").filter(|i| free(*i)) {
        let mut at = i + 8;
        while let (Some(n), Some(kind)) = (u32b(b, at), b.get(at + 4..at + 8)) {
            at = at.saturating_add(n).saturating_add(12);
            if kind == b"IEND" && at <= b.len() {
                out.push((format!("{i:08x}.png"), b[i..at].to_vec()));
                break;
            }
        }
    }
    for i in finds(b, b"RIFF").filter(|i| free(*i) && b.get(i + 8..i + 12) == Some(b"WAVE")) {
        if let Some(s) = u32l(b, i + 4).and_then(|n| b.get(i..i + 8 + n)) {
            out.push((format!("{i:08x}.wav"), s.to_vec()));
        }
    }
    out
}

/// The Xbox's own sound format, made playable by ffmpeg.
fn playable(from: &Path, to: &Path) -> bool {
    Command::new("ffmpeg").args(["-v", "error", "-y", "-i"]).arg(from).args(["-ar", "48000", "-ac", "2", "-c:a", "pcm_s16le"]).arg(to).stdin(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}
fn plain(name: &str) -> String {
    let n: String = name.replace('\\', "/").rsplit('/').next().unwrap_or("").chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '_' }).collect();
    n.trim_start_matches('.').to_string()
}

/// Everything readable in a file or folder, sorted into `to/<file>/<archive>/`.
pub fn take(from: &Path, to: &Path, say: &dyn Fn(&str)) -> io::Result<Taken> {
    let mut files: Vec<PathBuf> = vec![];
    let mut dirs = vec![from.to_path_buf()];
    while let Some(d) = dirs.pop() {
        if d.is_file() {
            files.push(d);
        } else {
            dirs.extend(fs::read_dir(&d)?.flatten().filter(|e| e.file_type().is_ok_and(|t| !t.is_symlink())).map(|e| e.path()));
        }
        if files.len() > 5000 {
            return Err(io::Error::other("too many files: choose the folder with the system update"));
        }
    }
    files.sort();
    let (mut t, mut seen) = (Taken::default(), HashSet::new());
    for f in &files {
        if fs::metadata(f)?.len() > 200 << 20 {
            continue;
        }
        let (name, b) = (f.file_name().unwrap_or_default().to_string_lossy().into_owned(), fs::read(f)?);
        match package(&b) {
            Some(list) => {
                // Loose sounds and pictures carry their own name.
                let (programs, rest): (Vec<_>, Vec<_>) = list.into_iter().partition(|(_, d)| d.starts_with(b"XEX2"));
                for (n, d) in programs {
                    sort(&n, d, vec![], to, &mut t, &mut seen, say)?;
                }
                let rest = rest.into_iter().enumerate().map(|(i, (n, d))| (format!("{:02}-{}", i + 1, plain(&n)), d)).filter(|(_, d)| is_media(d)).collect();
                sort(&name, vec![], rest, to, &mut t, &mut seen, say)?;
            }
            None => sort(&name, b, vec![], to, &mut t, &mut seen, say)?,
        }
    }
    Ok(t)
}
fn is_media(d: &[u8]) -> bool {
    [&b"RIFF"[..], b"\x89PNG", b"\xff\xd8"].iter().any(|m| d.starts_with(m))
}
/// One program or data file, and parts of it that are known already.
fn sort(name: &str, mut b: Vec<u8>, mut parts: Vec<(String, Vec<u8>)>, to: &Path, t: &mut Taken, seen: &mut HashSet<Vec<u8>>, say: &dyn Fn(&str)) -> io::Result<()> {
    if let Some((at, locked, packing)) = stored(&b) {
        if locked {
            t.locked.push(name.to_string());
            return Ok(());
        }
        match packing {
            2 => b = unpack(&b, at).unwrap_or_default(),
            3 => return Ok(()), // differences against an older update: of no use alone
            _ => {}
        }
    }
    if b.starts_with(b"BDES") {
        return Ok(());
    }
        let (mut used, mut n) = (vec![], 0);
        for i in finds(&b, b"XUIZ") {
            if let Some((list, end)) = archive(&b[i..]) {
                n += 1;
                used.push((i, i + end));
                parts.extend(list.into_iter().map(|(file, data)| (format!("{n:02}-{}", plain(&file)), data.to_vec())));
            }
        }
        parts.extend(loose(&b, &used).into_iter().map(|(file, data)| {
            // The start animation holds one sound: the one everybody knows.
            let start = name == "bootanim.xex" && file.ends_with(".wav");
            (if start { "startup.wav".into() } else { file }, data)
        }));
        let dir = to.join(plain(name));
        let mut here = 0;
        for (file, data) in parts {
            if data.is_empty() || !seen.insert(data.clone()) {
                continue; // the same picture is in many programs
            }
            fs::create_dir_all(&dir)?;
            let path = dir.join(&file);
            if data.starts_with(b"RIFF") {
                let raw = path.with_extension("xma");
                fs::write(&raw, &data)?;
                if playable(&raw, &path.with_extension("wav")) {
                    t.sounds += 1;
                    fs::remove_file(raw)?;
                }
            } else {
                fs::write(&path, &data)?;
                if data.starts_with(b"\x89PNG") || data.starts_with(b"\xff\xd8") { t.pictures += 1 } else { t.other += 1 }
            }
            here += 1;
        }
        if here > 0 {
            say(&format!("{name}: {here} files"));
        }
        Ok(())
}

/// Korogame's moments, and the recordings that fit, best first (parts of their names).
const MOMENTS: [(&str, &[&str]); 14] = [
    ("blade-left", &["snd_pageleft"]),
    ("blade-right", &["snd_pageright"]),
    ("move-left", &["snd_panelleft", "btn_focus."]),
    ("move-right", &["snd_panelright", "btn_focus."]),
    ("move-up", &["snd_channelup", "btn_focus."]),
    ("move-down", &["snd_channeldown", "btn_focus."]),
    ("select", &["snd_buttonselect", "btn_select."]),
    ("back", &["snd_buttonback", "btn_back."]),
    ("open", &["snd_panelunfold"]),
    ("close", &["snd_panelfold"]),
    ("error", &["btn_inactivefocus", "btn_inactiveselect"]),
    ("ready", &["successsound", "completedsound"]),
    ("start", &["bootanim.xex/startup"]),
    ("move", &["btn_focus.", "snd_panelright"]),
];
/// Metro's own pictures: ours, and the end of theirs.
const PICTURES: [(&str, &str); 17] = [
    ("icon-disc", "ico_96x_opticalmedia.png"), ("icon-grid", "ico_96x_apps.png"), ("icon-clock", "ico_64x_clock.png"), ("icon-chip", "ico_64x_console.png"),
    ("icon-brush", "ico_96x_changetheme.png"), ("icon-window", "ico_64x_tv.png"), ("icon-power", "ico_64x_turnoff.png"), ("icon-note", "ico_96x_songfile.png"),
    ("icon-plus", "ico_96x_gameaddon.png"), ("icon-pad", "ico_96x_controller.png"), ("icon-globe", "ico_96x_globe.png"),
    ("button-A", "legend_a.png"), ("button-B", "legend_b.png"), ("button-X", "legend_x.png"), ("button-Y", "legend_y.png"),
    ("button-LB", "ico_32x_lb.png"), ("button-RB", "ico_32x_rb.png"),
];

fn original(store: &Store) -> PathBuf {
    store.data.join("original")
}
/// Which recording each skin plays at each moment: a path below `data/original`.
pub type Chosen = BTreeMap<String, BTreeMap<String, String>>;
pub fn chosen(store: &Store) -> Chosen {
    fs::read(original(store).join("sounds.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}
pub fn has_start(store: &Store, skin: &str) -> bool {
    chosen(store).get(skin).and_then(|m| m.get("start")).is_some_and(|p| !p.is_empty())
}
fn save(store: &Store, c: &Chosen) -> io::Result<()> {
    let (path, tmp) = (original(store).join("sounds.json"), original(store).join("sounds.tmp"));
    fs::write(&tmp, serde_json::to_vec_pretty(c)?)?;
    fs::rename(tmp, path)
}
/// Every file that was taken out, as paths below `data/original`.
fn taken(store: &Store) -> Vec<String> {
    let base = original(store);
    let (mut dirs, mut out) = (vec![base.join("firmware")], vec![]);
    while let Some(d) = dirs.pop() {
        for e in fs::read_dir(d).into_iter().flatten().flatten() {
            if e.path().is_dir() {
                dirs.push(e.path());
            } else if let Ok(p) = e.path().strip_prefix(&base) {
                out.push(p.to_string_lossy().into_owned());
            }
        }
    }
    // The dashboard's own program first, then by name.
    out.sort_by_key(|p| (!p.contains("/dash.xex/"), p.to_lowercase()));
    out
}
/// Takes everything out of the player's files and gives the skin in use its sounds, other skins only where they have none.
/// The usual recording for every moment, from one import. `over`: also where there is one already.
fn standard(sounds: &mut BTreeMap<String, String>, all: &[String], from: &str, over: bool) {
    for (moment, names) in MOMENTS {
        if !over && sounds.contains_key(moment) {
            continue;
        }
        let fits = |n: &&str| all.iter().find(|p| p.starts_with(from) && p.ends_with(".wav") && p.to_lowercase().contains(*n));
        if let Some(p) = names.iter().find_map(|n| fits(&n)) {
            sounds.insert(moment.into(), p.clone());
        }
    }
}
/// The sounds as they are right after an import, for every skin.
pub fn reset_sounds(store: &Store) -> io::Result<()> {
    let mut all = taken(store);
    all.sort();
    let mut imports: Vec<String> = all.iter().filter_map(|p| Some(format!("firmware/{}/", p.strip_prefix("firmware/")?.split_once('/')?.0))).collect();
    imports.dedup();
    let mut c = chosen(store);
    c.entry("metro".into()).or_default();
    c.entry("blades".into()).or_default();
    for sounds in c.values_mut() {
        sounds.clear(); // without an import: the skins' own ones, or silence
        for from in &imports {
            standard(sounds, &all, from, false);
        }
    }
    save(store, &c)
}
/// The console's Guide, for the Xbox button: made once from what was taken out. False: the player has no Xbox files.
pub fn guide(store: &Store) -> bool {
    original(store).join("guide/guide.json").is_file() || make_guide(store)
}
fn make_guide(store: &Store) -> bool {
    let base = original(store);
    base.join("firmware").is_dir() && crate::xui::make_guide(&base, &taken(store)).unwrap_or_else(|e| { eprintln!("guide: {e}"); false })
}
pub fn import(store: &Store, from: &Path, skin: &str) -> io::Result<String> {
    if Command::new("ffmpeg").arg("-version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_err() {
        return Err(io::Error::other("ffmpeg is missing: it is needed to read the Xbox's sounds"));
    }
    let zip = from.is_file() && from.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"));
    let name = plain(&if zip { from.file_stem() } else { from.file_name() }.unwrap_or_default().to_string_lossy());
    let to = original(store).join("firmware").join(if name.is_empty() { "files" } else { &name });
    let new = to.with_file_name(".new");
    if new.exists() {
        fs::remove_dir_all(&new)?; // a broken off import
    }
    fs::create_dir_all(&new)?;
    let t = if zip {
        let open = to.with_file_name(".zip");
        if open.exists() {
            fs::remove_dir_all(&open)?;
        }
        fs::create_dir_all(&open)?;
        let good = Command::new("bsdtar").arg("-xf").arg(from).arg("-C").arg(&open).stdin(Stdio::null()).status()?.success();
        let t = if good { take(&open, &new, &|_| {}) } else { Err(io::Error::other("the zip file is damaged or not complete")) };
        fs::remove_dir_all(&open)?;
        t?
    } else {
        take(from, &new, &|_| {})?
    };
    if t.sounds + t.pictures == 0 {
        fs::remove_dir_all(&new)?;
        return Err(io::Error::other(match t.locked.len() {
            0 => "no Xbox 360 sounds or pictures found there".to_string(),
            n => format!("{n} files are encrypted, and nothing else is in there. Korogame does not break encryption: it needs a copy whose files are already open"),
        }));
    }
    if to.exists() {
        fs::remove_dir_all(&to)?; // made by an earlier import of the same files
    }
    fs::rename(&new, &to)?;
    let all = taken(store);
    let mine = format!("firmware/{}/", to.file_name().unwrap_or_default().to_string_lossy());
    let ends = |p: &str, end: &str| p.to_lowercase().rsplit('/').next().is_some_and(|n| n.split_once('-').is_some_and(|(_, n)| n == end));
    for (ours, theirs) in PICTURES {
        let target = original(store).join(format!("metro-{ours}.png"));
        if let Some(p) = all.iter().find(|p| p.starts_with(&mine) && ends(p, theirs)).filter(|_| !target.exists()) {
            fs::copy(original(store).join(p), target)?;
        }
    }
    let mut c = chosen(store);
    for s in ["metro", "blades", skin] {
        standard(c.entry(s.to_string()).or_default(), &all, &mine, s == skin);
    }
    save(store, &c)?;
    make_guide(store);
    let locked = if t.locked.is_empty() { String::new() } else { format!(". {} encrypted files were left alone", t.locked.len()) };
    Ok(format!("{} sounds and {} pictures taken out{locked}", t.sounds, t.pictures))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resets_sounds() {
        let dir = std::env::temp_dir().join(format!("korogame-sounds-{}", std::process::id()));
        let store = Store { fs: dir.clone(), data: dir.clone() };
        let from = dir.join("original/firmware/Update/A.xex");
        fs::create_dir_all(&from).unwrap();
        for n in ["1-snd_pageleft.wav", "2-btn_back.wav"] {
            fs::write(from.join(n), "x").unwrap();
        }
        fs::write(dir.join("original/sounds.json"), r#"{"metro":{"back":"other.wav","select":""},"mine":{"start":"own.wav"}}"#).unwrap();
        reset_sounds(&store).unwrap();
        let c = chosen(&store);
        assert_eq!(c["metro"]["back"], "firmware/Update/A.xex/2-btn_back.wav");
        assert!(!c["metro"].contains_key("select") && !c["mine"].contains_key("start"));
        assert_eq!(c["mine"], c["blades"]);
        fs::remove_dir_all(dir).unwrap();
    }
    fn sample() -> Vec<u8> {
        let mut b = b"XUIZ\0\0\0\x03\0\0\0\0\0\0\0\0\0\0\0\x0f\0\x01".to_vec();
        b.extend(b"\0\0\0\x04\0\0\0\0\x06a\\b.xu");
        b.extend(b"data");
        b
    }
    #[test]
    fn reads_archives() {
        let b = sample();
        let (list, end) = archive(&b).unwrap();
        assert_eq!((list[0].0.as_str(), list[0].1, end), ("a\\b.xu", &b"data"[..], b.len()));
        assert_eq!(plain("a\\..\\b.xu"), "b.xu");
        assert_eq!(plain("../../etc"), "etc");
        // Damaged ones never read outside the file.
        for n in 0..b.len() {
            assert!(archive(&b[..n]).is_none());
        }
        assert!(stored(&b).is_none() && stored(b"XEX2").is_none());
    }
    #[test]
    fn reads_packages() {
        // One table block, one file of 5000 bytes in blocks 1 and 2; the checksums take the first block.
        let mut b = vec![0u8; 0xb000 + 4 * 4096];
        b[..4].copy_from_slice(b"PIRS");
        b[0x342] = 0xad;
        b[0x343] = 0x0e;
        b[0x37b] = 1;
        b[0x37c] = 1;
        let e = 0xb000 + 4096;
        b[e..e + 12].copy_from_slice(b"$flash_a.png");
        b[e + 40] = 12 | 0x40;
        b[e + 47] = 1;
        b[e + 52..e + 56].copy_from_slice(&5000u32.to_be_bytes());
        b[e + 4096..e + 4096 + 5000].fill(7);
        let list = package(&b).unwrap();
        assert_eq!((list.len(), list[0].0.as_str(), &list[0].1), (1, "a.png", &vec![7u8; 5000]));
        for n in [0, 3, 0x340, 0x380, 0xb000, 0xc010, 0xd100, 0xe000] {
            assert!(package(&b[..n]).is_none_or(|l| l.is_empty()), "{n:x}");
        }
    }
}
