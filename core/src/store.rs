//! Where Korogame keeps its data: everything is inside the storage image.
use crate::{Game, Platform, console, pc};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::path::{Path, PathBuf};
use std::{collections::BTreeMap, env, fs, io};

/// Folders to look in.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Sources {
    pub steam: Vec<PathBuf>,
    /// Single portable or GOG games.
    pub pc: Vec<PathBuf>,
    pub ps1: Vec<PathBuf>,
    pub ps2: Vec<PathBuf>,
    pub ps3: Vec<PathBuf>,
    pub n64: Vec<PathBuf>,
    pub switch: Vec<PathBuf>,
    /// Ids the player removed.
    pub hidden: Vec<String>,
}

impl Sources {
    pub fn of(&mut self, p: Platform) -> &mut Vec<PathBuf> {
        match p { Platform::Pc => &mut self.pc, Platform::Ps1 => &mut self.ps1, Platform::Ps2 => &mut self.ps2, Platform::Ps3 => &mut self.ps3, Platform::N64 => &mut self.n64, Platform::Switch => &mut self.switch }
    }
}

/// What Korogame or the player added to a game. Never lost on a new scan.
#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Meta {
    pub title: Option<String>,
    pub year: Option<u16>,
    /// File name inside `covers`.
    pub cover: Option<String>,
    /// Imported by the player: online covers never replace it.
    pub own_cover: bool,
    pub looked_up: bool,
    /// Also looked for in the wider places.
    pub searched: bool,
    /// Steam's number for the same game, for fixes and reports.
    pub steam_id: Option<u32>,
    pub exe: Option<PathBuf>,
    pub proton: Option<String>,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    /// The player confirmed that these settings work.
    pub works: Option<bool>,
    pub full_log: bool,
    /// Start through the Steam program: yes, no, or as the game needs.
    pub steam: Option<bool>,
    /// Freeze the game behind the menu: yes, no, or as Korogame thinks best.
    pub pause: Option<bool>,
    /// Shown on the case instead of the game's platform.
    pub tag: Option<Platform>,
    /// The picture already has the platform's name on top.
    pub whole: Option<bool>,
}

/// The keyboard as a controller for console games.
#[derive(Serialize, Deserialize, Default, Clone, Debug)]
#[serde(default)]
pub struct Keyboard {
    /// "with": together with player 1's controller, a player's number, or "off".
    pub player: Option<String>,
    /// For each console, the key of each button. None: Korogame's own ones.
    pub keys: BTreeMap<String, BTreeMap<String, String>>,
    /// What the lights of the keys do.
    pub lights: Option<String>,
}

/// What the interface remembers.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Ui {
    pub skin: Option<String>,
    /// Game ids, last played first.
    pub recent: Vec<String>,
    /// 0 off, 1 quiet, 2 normal.
    pub sound: Option<u8>,
    /// Start Steam together with Korogame.
    pub steam: bool,
    /// Platforms that the player does not want to see. Nothing is deleted.
    pub hidden: Vec<Platform>,
    /// Do not ask about the Windows partition.
    pub no_windows: bool,
    /// "en" or "es"; none: the language of the system.
    pub lang: Option<String>,
    /// The picture of the music player.
    pub visual: Option<String>,
    /// Addresses of controllers that do not rumble in games.
    pub no_rumble: Vec<String>,
    /// The player number of each controller, by its address.
    pub seats: BTreeMap<String, u8>,
    pub keyboard: Keyboard,
}

pub struct Store {
    pub fs: PathBuf,
    pub data: PathBuf,
}

/// A part that runs the games of one platform.
#[derive(Serialize)]
pub struct Core {
    pub id: Platform,
    pub name: &'static str,
    pub engine: &'static str,
    pub version: Option<String>,
    /// Built.
    pub ready: bool,
    /// What the player still has to bring.
    pub missing: Option<String>,
}

impl Store {
    pub fn cores(&self) -> Vec<Core> {
        let version = |dir: &str| Some(fs::read_link(self.fs.join(dir).join("current")).ok()?.to_string_lossy().into_owned());
        let runtime = fs::read_dir(self.fs.join("umu/data/umu")).into_iter().flatten().flatten().any(|d| {
            fs::read_dir(d.path()).into_iter().flatten().flatten().any(|f| f.file_name().to_string_lossy().contains("_platform_"))
        });
        let proton = self.fs.join("proton/current/proton").is_file() && self.fs.join("umu/current/umu-run").is_file();
        let pc = Core { id: Platform::Pc, name: Platform::Pc.name(), engine: "Proton", version: version("proton"), ready: proton && runtime, missing: None };
        let consoles = Platform::ALL.into_iter().filter_map(console::of).map(|c| {
            let ready = c.program(self).is_file();
            Core { id: c.id, name: c.id.name(), engine: c.engine, version: version(c.part), ready, missing: console::ready(self, c.id).err().filter(|_| ready).map(|e| e.to_string()) }
        });
        std::iter::once(pc).chain(consoles).collect()
    }

    pub fn open() -> io::Result<Store> {
        let fs = env::var_os("KOROGAME_FS").map(PathBuf::from).unwrap_or_else(|| {
            Path::new("/run/media").join(env::var_os("USER").unwrap_or_default()).join("KOROGAME")
        });
        // lost+found marks the mounted image, not the empty folder it is mounted on.
        if env::var_os("KOROGAME_FS").is_none() && !fs.join("lost+found").is_dir() {
            return Err(io::Error::other(format!("Korogame's storage is not mounted at {}. Run: korogame-build storage", fs.display())));
        }
        let data = env::var_os("KOROGAME_DATA").map(PathBuf::from).unwrap_or_else(|| fs.join("data"));
        for d in ["meta", "covers", "prefixes", "logs"].into_iter().chain(console::ALL.iter().map(|c| c.part)) {
            fs::create_dir_all(data.join(d))?;
        }
        Ok(Store { fs, data })
    }

    pub fn sources(&self) -> Sources {
        read(&self.data.join("sources.json")).unwrap_or_default()
    }
    pub fn save_sources(&self, s: &Sources) -> io::Result<()> {
        write(&self.data.join("sources.json"), s)
    }
    /// The result of the last scan, for a quick start.
    pub fn games(&self) -> Vec<Game> {
        read(&self.data.join("games.json")).unwrap_or_default()
    }
    pub fn ui(&self) -> Ui {
        read(&self.data.join("ui.json")).unwrap_or_default()
    }
    pub fn save_ui(&self, ui: &Ui) -> io::Result<()> {
        write(&self.data.join("ui.json"), ui)
    }
    pub fn meta(&self, id: &str) -> Meta {
        read(&self.meta_path(id)).unwrap_or_default()
    }
    pub fn save_meta(&self, id: &str, m: &Meta) -> io::Result<()> {
        write(&self.meta_path(id), m)
    }
    fn meta_path(&self, id: &str) -> PathBuf {
        self.data.join("meta").join(format!("{}.json", safe(id)))
    }
    /// Copies BIOS files, memory cards and per-game settings from an older PCSX2.
    /// The originals stay as they are, and nothing here is replaced.
    pub fn import_pcsx2(&self, old: &Path) -> io::Result<usize> {
        let to = self.data.join("pcsx2/PCSX2");
        let mut n = 0;
        for d in ["bios", "memcards", "gamesettings"] {
            fs::create_dir_all(to.join(d))?;
            for f in fs::read_dir(old.join(d)).into_iter().flatten().flatten().filter(|f| f.path().is_file()) {
                let target = to.join(d).join(f.file_name());
                if !target.exists() {
                    fs::copy(f.path(), target)?;
                    n += 1;
                }
            }
        }
        Ok(n)
    }
    pub fn scan(&self) -> io::Result<Vec<Game>> {
        let s = self.sources();
        let mut games: Vec<Game> = s.steam.iter().flat_map(|d| pc::scan_steam(d)).collect();
        games.extend(s.pc.iter().filter_map(|d| pc::import(d)));
        let mut s = s;
        for c in &console::ALL {
            // One emulator with a problem must not hide the games of the others.
            games.extend(console::scan(self, c, s.of(c.id)).unwrap_or_else(|e| {
                eprintln!("{e}");
                self.games().into_iter().filter(|g| g.platform == c.id).collect()
            }));
        }
        let mut seen = std::collections::HashSet::new();
        games.retain(|g| !s.hidden.contains(&g.id) && seen.insert(g.id.clone()));
        write(&self.data.join("games.json"), &games)?;
        Ok(games)
    }

    /// Remembers a folder: pc, exe, steam or a console. The id for a single game.
    pub fn add(&self, kind: &str, path: &Path) -> io::Result<Option<String>> {
        let path = fs::canonicalize(path)?;
        let mut s = self.sources();
        let mut id = None;
        let list = match kind {
            "pc" | "exe" => {
                let g = pc::import(&path).ok_or_else(|| io::Error::other("no Windows program found there. Choose the game's program instead"))?;
                s.hidden.retain(|h| *h != g.id);
                let mut games = self.games();
                if s.pc.contains(&path) && games.iter().any(|x| x.id == g.id) {
                    return Err(io::Error::other(format!("{} is already here", g.title)));
                }
                id = Some(g.id.clone());
                games.retain(|x| x.id != g.id);
                games.push(g);
                write(&self.data.join("games.json"), &games)?;
                &mut s.pc
            }
            "steam" if !path.join("steamapps").is_dir() => return Err(io::Error::other("this folder has no steamapps in it")),
            "steam" => &mut s.steam,
            k => match Platform::from_key(k) {
                Some(p) => s.of(p),
                None => return Err(io::Error::other("unknown kind")),
            },
        };
        if !list.contains(&path) {
            list.insert(0, path);
        }
        self.save_sources(&s)?;
        Ok(id)
    }
    /// Forgets a game; its files and what the player set stay.
    pub fn remove(&self, g: &Game) -> io::Result<()> {
        let mut s = self.sources();
        s.pc.retain(|p| pc::import(p).is_none_or(|x| x.id != g.id));
        if !s.hidden.contains(&g.id) {
            s.hidden.push(g.id.clone());
        }
        self.save_sources(&s)?;
        let games: Vec<Game> = self.games().into_iter().filter(|x| x.id != g.id).collect();
        write(&self.data.join("games.json"), &games)
    }
}

pub(crate) fn safe(id: &str) -> String {
    id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect()
}
fn read<T: DeserializeOwned>(p: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(p).ok()?).ok()
}
/// Written next to the old file first, so a crash cannot leave half a file.
fn write<T: Serialize + ?Sized>(p: &Path, v: &T) -> io::Result<()> {
    let tmp = p.with_extension("tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(v)?)?;
    fs::rename(tmp, p)
}
