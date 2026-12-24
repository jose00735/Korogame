//! Korogame's library: what games exist, where they are and how they can run.
pub mod online;
pub mod pads;
pub mod pc;
pub mod run;
pub mod saves;
pub mod sheet;
pub mod steam;
pub mod store;
pub mod ubisoft;
pub mod xbox;

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// The script that builds and installs: named by whoever started Korogame, else next to the program or in the PATH.
pub fn builder() -> PathBuf {
    let near = || std::env::current_exe().ok().map(|e| e.with_file_name("korogame-build")).filter(|b| b.is_file());
    std::env::var_os("KOROGAME_BUILDER").map(PathBuf::from).or_else(near).unwrap_or_else(|| "korogame-build".into())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Pc,
    Ps2,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Game {
    /// Stable across scans: `steam-2320`, `gog-1836059896`, `pc-<folder>`, `ps2-SLUS-21978`.
    pub id: String,
    pub title: String,
    pub platform: Platform,
    pub year: Option<u16>,
    /// Game folder for PC, disc image for consoles.
    pub path: PathBuf,
    pub exe: Option<PathBuf>,
    pub needs: Vec<Need>,
    /// PS2 discs: names their settings file.
    #[serde(default)]
    pub crc: Option<String>,
}

/// Something outside the game's own files that it depends on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Need {
    /// The program is wrapped in Steam's copy protection and will not start without Steam.
    Steam,
    /// Uses Steam's features. Many such games start without it, some refuse: has to be tried.
    MaybeSteam,
    EaApp,
    Ubisoft,
    Rockstar,
    /// Online play may be refused on Linux.
    AntiCheat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    Name,
    Platform,
    Decade,
}

impl Game {
    pub fn decade(&self) -> Option<u16> {
        self.year.map(|y| y / 10 * 10)
    }
    /// "The Last of Us" sorts under L.
    fn sort_name(&self) -> String {
        let t = self.title.to_lowercase();
        ["the ", "a ", "an "].iter().find_map(|a| t.strip_prefix(a)).unwrap_or(&t).to_string()
    }
}

pub fn sort(games: &mut [Game], by: Sort) {
    games.sort_by_cached_key(|g| {
        let group = match by {
            Sort::Name => 0,
            Sort::Platform => g.platform as u16,
            Sort::Decade => g.decade().unwrap_or(u16::MAX), // unknown last
        };
        (group, g.sort_name())
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    fn game(title: &str, platform: Platform, year: Option<u16>) -> Game {
        Game { id: title.into(), title: title.into(), platform, year, path: "".into(), exe: None, needs: vec![], crc: None }
    }
    fn order(by: Sort) -> Vec<String> {
        let mut g = vec![
            game("Zuma", Platform::Pc, None),
            game("The Last of Us", Platform::Pc, Some(2022)),
            game("God of War", Platform::Ps2, Some(2005)),
            game("Quake II", Platform::Pc, Some(1997)),
        ];
        sort(&mut g, by);
        g.into_iter().map(|g| g.title).collect()
    }
    #[test]
    fn sorts() {
        assert_eq!(order(Sort::Name), ["God of War", "The Last of Us", "Quake II", "Zuma"]);
        assert_eq!(order(Sort::Platform), ["The Last of Us", "Quake II", "Zuma", "God of War"]);
        assert_eq!(order(Sort::Decade), ["Quake II", "God of War", "The Last of Us", "Zuma"]);
    }
}
