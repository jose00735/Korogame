//! Covers and release years. Only game titles and ids are sent.
use crate::store::{Store, safe};
use crate::{Game, Platform, console};
use serde_json::{Value, json};
use std::{collections::HashSet, fs, io, time::Duration};

type Res<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(25))).user_agent("korogame/0.1").build().into()
}
fn json(url: &str, query: &[(&str, &str)]) -> Res<Value> {
    let mut r = agent().get(url).header("Accept", "application/json");
    for (k, v) in query {
        r = r.query(k, v);
    }
    Ok(r.call()?.body_mut().read_json()?)
}

/// Fills in what is missing. Returns true when the game has something new to show.
pub fn look_up(store: &Store, game: &Game) -> Res<bool> {
    let mut m = store.meta(&game.id);
    if m.looked_up && (m.cover.is_some() || m.searched) {
        return Ok(false);
    }
    let mut urls = vec![];
    let serial = console::serial(game);
    match game.platform {
        Platform::Ps1 => urls.push(format!("https://raw.githubusercontent.com/xlenore/psx-covers/main/covers/default/{serial}.jpg")),
        Platform::Ps2 => urls.push(format!("https://raw.githubusercontent.com/xlenore/ps2-covers/main/covers/default/{serial}.jpg")),
        // The third letter is the part of the world.
        Platform::Ps3 => urls.extend(match serial.as_bytes().get(2) { Some(b'E') => ["EN", "US"], Some(b'J' | b'A') => ["JA", "US"], _ => ["US", "EN"] }.map(|r| format!("https://art.gametdb.com/ps3/coverHQ/{r}/{serial}.jpg"))),
        // Filed under the names that most collections use for their files.
        Platform::N64 => urls.push(format!("https://thumbnails.libretro.com/Nintendo%20-%20Nintendo%2064/Named_Boxarts/{}.png", escaped(&game.path.file_stem().unwrap_or_default().to_string_lossy()))),
        _ => {}
    }
    if let Some(id) = game.id.strip_prefix("gog-") {
        let v = json(&format!("https://api.gog.com/v2/games/{id}"), &[("locale", "en-US")])?;
        urls.extend(v["_links"]["boxArtImage"]["href"].as_str().map(Into::into));
        m.year = m.year.or(year(v["_embedded"]["product"]["globalReleaseDate"].as_str()));
    }
    if game.platform == Platform::Pc {
        if m.steam_id.is_none() {
            m.steam_id = match game.id.strip_prefix("steam-") {
                Some(id) => id.parse().ok(),
                None => match search_steam(&game.title)? {
                    Some((id, name)) => {
                        if game.id.starts_with("pc-") && m.title.is_none() {
                            m.title = Some(name);
                        }
                        Some(id)
                    }
                    None => None,
                },
            };
        }
        if let Some(id) = m.steam_id {
            urls.push(format!("https://cdn.cloudflare.steamstatic.com/steam/apps/{id}/library_600x900.jpg"));
            urls.push(format!("https://cdn.cloudflare.steamstatic.com/steam/apps/{id}/header.jpg"));
        }
    }
    if !m.own_cover && m.cover.is_none() {
        for u in urls {
            match agent().get(&u).call() {
                Ok(mut r) => {
                    let bytes = r.body_mut().with_config().limit(20_000_000).read_to_vec()?;
                    m.cover = Some(save_cover(store, &game.id, &bytes)?);
                    break;
                }
                Err(ureq::Error::StatusCode(404)) => {}
                Err(e) => return Err(e.into()),
            }
        }
    }
    // Games that no shop sells any more: only a title that fits exactly.
    if !m.own_cover && m.cover.is_none() {
        let title = m.title.clone().unwrap_or(game.title.clone());
        if let Some(f) = search_wikipedia(&title)?.into_iter().find(|f| plain(&f.title) == plain(&title)) {
            m.cover = Some(save_cover(store, &game.id, &picture(&f.url)?)?);
            m.year = m.year.or(f.year);
        }
        m.searched = true;
    }
    m.looked_up = true;
    store.save_meta(&game.id, &m)?;
    Ok(true)
}

/// For an address. That service writes _ for the signs that files cannot have.
fn escaped(name: &str) -> String {
    name.bytes().map(|b| match b {
        b'&' | b'*' | b'/' | b':' | b'`' | b'<' | b'>' | b'?' | b'\\' | b'|' | b'"' => "_".into(),
        b if b.is_ascii_alphanumeric() || b"-_.".contains(&b) => (b as char).to_string(),
        b => format!("%{b:02X}"),
    }).collect()
}

/// A cover the player picked.
pub fn import_cover(store: &Store, id: &str, bytes: &[u8]) -> io::Result<()> {
    let mut m = store.meta(id);
    m.cover = Some(save_cover(store, id, bytes)?);
    m.own_cover = true;
    store.save_meta(id, &m)
}

fn save_cover(store: &Store, id: &str, bytes: &[u8]) -> io::Result<String> {
    let ext = match bytes {
        [0xff, 0xd8, ..] => "jpg",
        [0x89, b'P', b'N', b'G', ..] => "png",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "webp",
        _ => return Err(io::Error::other("this is not a JPEG, PNG or WebP picture")),
    };
    let name = format!("{}.{ext}", safe(id));
    fs::write(store.data.join("covers").join(&name), bytes)?;
    Ok(name)
}

fn year(date: Option<&str>) -> Option<u16> {
    date?.get(..4)?.parse().ok()
}
/// Letters and digits only, with roman numerals as numbers: "Quake IV" = "Quake 4".
fn plain(t: &str) -> String {
    t.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .map(|w| match w {
            "ii" => "2",
            "iii" => "3",
            "iv" => "4",
            "v" => "5",
            w => w,
        })
        .collect()
}

fn search_steam(title: &str) -> Res<Option<(u32, String)>> {
    let v = json("https://store.steampowered.com/api/storesearch/", &[("term", title), ("l", "english"), ("cc", "US")])?;
    // Only an exact match: a wrong cover is worse than none.
    Ok(v["items"].as_array().into_iter().flatten().find_map(|i| {
        let name = i["name"].as_str()?;
        let rest = plain(name).strip_prefix(&plain(title))?.to_string();
        ["", "completeedition", "thecompleteedition", "gameoftheyearedition", "definitiveedition"].contains(&rest.as_str()).then_some((i["id"].as_u64()? as u32, name.to_string()))
    }))
}

/// A cover that may fit.
#[derive(Clone, Debug)]
pub struct Found {
    pub title: String,
    pub year: Option<u16>,
    pub from: &'static str,
    pub url: String,
}

/// Covers of games with a similar name, the closest first, and cases of that platform before others.
pub fn search(store: &Store, name: &str, platform: Platform) -> Vec<Found> {
    let ps2 = platform == Platform::Ps2;
    let mut all: Vec<Found> = std::thread::scope(|s| {
        let jobs = [
            s.spawn(|| if ps2 { search_ps2(store, name) } else { Ok(vec![]) }),
            s.spawn(|| shorter(name, steam_covers)),
            s.spawn(|| shorter(name, search_gog)),
            s.spawn(|| search_wikipedia(name)),
        ];
        jobs.into_iter()
            .flat_map(|j| match j.join() {
                Ok(Ok(v)) => v,
                Ok(Err(e)) => { eprintln!("covers: {e}"); vec![] }
                Err(_) => vec![],
            })
            .collect()
    });
    let rank = |f: &Found| ((alike(name, &f.title) + if ps2 && f.from == "PlayStation 2" { 0.3 } else { 0.0 }) * 1000.0) as i32;
    all.retain(|f| alike(name, &f.title) > 0.2);
    all.sort_by_key(|f| -rank(f));
    let mut seen = HashSet::new();
    all.retain(|f| seen.insert(f.url.clone()));
    all.truncate(40);
    all
}
/// Shops find nothing for "Gears of war 3 original": then without the last words.
fn shorter(name: &str, find: fn(&str) -> Res<Vec<Found>>) -> Res<Vec<Found>> {
    let words: Vec<&str> = name.split_whitespace().collect();
    for n in (1..=words.len()).rev().take(4) {
        let found: Vec<Found> = find(&words[..n].join(" "))?.into_iter().filter(|f| alike(name, &f.title) > 0.2).collect();
        if !found.is_empty() {
            return Ok(found);
        }
    }
    Ok(vec![])
}
/// How much two names have in common, 0 to 1, by whole words.
fn alike(a: &str, b: &str) -> f32 {
    let words = |t: &str| -> HashSet<String> { t.split(|c: char| !c.is_alphanumeric()).map(plain).filter(|w| !w.is_empty() && !["the", "of", "a", "and"].contains(&w.as_str())).collect() };
    let (x, y) = (words(a), words(b));
    let same = x.iter().filter(|w| y.contains(*w)).count() as f32;
    if x.is_empty() || y.is_empty() { 0.0 } else { 2.0 * same / (x.len() + y.len()) as f32 }
}
fn there(url: &str) -> bool {
    agent().head(url).call().is_ok()
}
fn checked(list: Vec<(Found, Option<String>)>) -> Vec<Found> {
    std::thread::scope(|s| {
        let jobs: Vec<_> = list.into_iter().map(|(f, other)| s.spawn(move || if there(&f.url) { Some(f) } else { other.map(|url| Found { url, ..f }) })).collect();
        jobs.into_iter().filter_map(|j| j.join().ok().flatten()).collect()
    })
}
fn steam_covers(name: &str) -> Res<Vec<Found>> {
    let v = json("https://store.steampowered.com/api/storesearch/", &[("term", name), ("l", "english"), ("cc", "US")])?;
    let list = v["items"].as_array().into_iter().flatten().take(10).filter_map(|i| {
        let id = i["id"].as_u64()?;
        // The newest games have no upright picture at a known address.
        let small = i["tiny_image"].as_str().map(Into::into);
        Some((Found { title: i["name"].as_str()?.into(), year: None, from: "Steam", url: format!("https://cdn.cloudflare.steamstatic.com/steam/apps/{id}/library_600x900.jpg") }, small))
    });
    Ok(checked(list.collect()))
}
fn search_gog(name: &str) -> Res<Vec<Found>> {
    let v = json("https://catalog.gog.com/v1/catalog", &[("limit", "10"), ("order", "desc:score"), ("productType", "in:game,pack"), ("query", &format!("like:{name}"))])?;
    Ok(v["products"].as_array().into_iter().flatten().filter_map(|p| {
        Some(Found { title: p["title"].as_str()?.into(), year: year(p["releaseDate"].as_str()), from: "GOG", url: p["coverVertical"].as_str()?.into() })
    }).collect())
}
fn search_wikipedia(name: &str) -> Res<Vec<Found>> {
    let v = json("https://en.wikipedia.org/w/api.php", &[("action", "query"), ("generator", "search"), ("gsrsearch", &format!("{name} video game")), ("gsrlimit", "15"),
        ("prop", "pageimages|description"), ("piprop", "original"), ("pilicense", "any"), ("format", "json")])?;
    let pages = v["query"]["pages"].as_object().cloned().unwrap_or_default();
    Ok(pages.values().filter_map(|p| {
        let (about, o) = (p["description"].as_str()?, &p["original"]);
        let url = o["source"].as_str()?.split('?').next()?.to_string();
        let game = about.contains("video game") && !["series", "developer", "publisher", "designer", "character", "festival", "company"].iter().any(|w| about.contains(w));
        // Logos are wide, covers are upright.
        let upright = o["height"].as_f64()? > o["width"].as_f64()? * 0.95;
        let kind = [".jpg", ".jpeg", ".png", ".webp"].iter().any(|x| url.to_lowercase().ends_with(x));
        let title = p["title"].as_str()?.split(" (").next()?.to_string();
        (game && upright && kind).then(|| Found { title, year: year(Some(about)), from: "Wikipedia", url })
    }).collect())
}
/// PCSX2 knows every PS2 disc by name; the covers are filed under the disc's number.
fn search_ps2(store: &Store, name: &str) -> Res<Vec<Found>> {
    let list = fs::read_to_string(store.fs.join("pcsx2/current/resources/GameIndex.yaml"))?;
    let (mut serial, mut found, mut seen) = ("", vec![], HashSet::new());
    let mut own = String::new();
    for l in list.lines() {
        if l.starts_with('S') || l.starts_with('P') {
            serial = l.trim_end_matches(':');
        } else if let Some(t) = l.strip_prefix("  name: ").or(l.strip_prefix("  name-en: ")) {
            own = t.trim_matches('"').to_string();
        } else if let Some(region) = l.strip_prefix("  region: ") {
            let score = alike(name, &own);
            if score > 0.3 && !own.contains("Demo") {
                // American covers first: they are the most complete.
                found.push(((score * 100.0) as i32, region.contains("NTSC-U"), own.clone(), serial.to_string()));
            }
        }
    }
    found.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)));
    found.retain(|f| seen.insert((plain(&f.2), f.1)));
    Ok(checked(found.into_iter().take(16).map(|(_, _, title, serial)| {
        (Found { title, year: None, from: "PlayStation 2", url: format!("https://raw.githubusercontent.com/xlenore/ps2-covers/main/covers/default/{serial}.jpg") }, None)
    }).collect()))
}

/// A picture from one of the services above, and from nowhere else.
pub fn picture(url: &str) -> io::Result<Vec<u8>> {
    const HOSTS: [&str; 5] = ["cdn.cloudflare.steamstatic.com", "shared.akamai.steamstatic.com", "images.gog-statics.com", "upload.wikimedia.org", "raw.githubusercontent.com"];
    let host = url.strip_prefix("https://").and_then(|r| r.split('/').next()).unwrap_or("");
    if !HOSTS.contains(&host) {
        return Err(io::Error::other("not a cover service"));
    }
    let mut r = agent().get(url).call().map_err(io::Error::other)?;
    r.body_mut().with_config().limit(20_000_000).read_to_vec().map_err(io::Error::other)
}
pub fn as_json(list: &[Found]) -> Vec<Value> {
    list.iter().map(|f| {
        let sub = f.year.map(|y| format!("{y}  ·  {}", f.from)).unwrap_or(f.from.into());
        json!({ "kind": "cover", "key": "found", "label": f.title, "value": f.url, "sub": sub, "help": format!("{}, from {}", f.title, f.from) })
    }).collect()
}

/// Release years for every game that lacks one, in one question per platform.
pub fn years(store: &Store, games: &[Game]) -> Res<usize> {
    let mut wanted: Vec<(String, String)> = vec![]; // what Wikidata calls it, game id
    let missing: Vec<_> = games.iter().map(|g| (g, store.meta(&g.id))).filter(|(_, m)| m.year.is_none()).collect();
    for (g, m) in &missing {
        match g.platform {
            Platform::Pc => wanted.extend(m.steam_id.map(|i| (i.to_string(), g.id.clone()))),
            _ => {
                // PCSX2 writes "Game - Subtitle", Wikidata "Game: Subtitle" or "Game Subtitle".
                let t = g.title.replace(['"', '\\'], "");
                for n in [t.clone(), t.replace(" - ", ": "), t.replace(" - ", " ")] {
                    wanted.push((n, g.id.clone()));
                }
            }
        }
    }
    let mut found = 0;
    for (platform, number) in [(Platform::Pc, ""), (Platform::Ps1, "Q10677"), (Platform::Ps2, "Q10680"), (Platform::Ps3, "Q10683"), (Platform::N64, "Q184839"), (Platform::Switch, "Q19610114")] {
        let (lang, pattern) = if number.is_empty() { ("", "?g wdt:P1733 ?k".into()) } else { ("@en", format!("?g rdfs:label|skos:altLabel ?k; wdt:P400 wd:{number}")) };
        let mine = |id: &str| games.iter().any(|g| g.id == id && g.platform == platform);
        let keys: Vec<String> = wanted.iter().filter(|(_, id)| mine(id)).map(|(k, _)| format!("\"{k}\"{lang}")).collect();
        if keys.is_empty() {
            continue;
        }
        let q = format!("SELECT ?k (MIN(YEAR(?d)) AS ?y) WHERE {{ VALUES ?k {{ {} }} {pattern} . ?g wdt:P577 ?d }} GROUP BY ?k", keys.join(" "));
        let v = json("https://query.wikidata.org/sparql", &[("query", &q), ("format", "json")])?;
        for row in v["results"]["bindings"].as_array().into_iter().flatten() {
            let (Some(k), Some(y)) = (row["k"]["value"].as_str(), row["y"]["value"].as_str().and_then(|y| y.parse().ok())) else { continue };
            for (_, id) in wanted.iter().filter(|(w, id)| w == k && mine(id)) {
                let mut m = store.meta(id);
                m.year = Some(y);
                store.save_meta(id, &m)?;
                found += 1;
            }
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matches_titles() {
        assert_eq!(plain("Quake IV"), plain("Quake 4"));
        assert_eq!(plain("Far Cry® 3 - Blood Dragon"), plain("Far Cry 3 Blood Dragon"));
        assert_ne!(plain("Halo 2"), plain("Halo 3"));
        assert!(alike("gears of war 3 original", "Gears of War 3") > alike("gears of war 3 original", "Gears of War 4"));
        assert_eq!(alike("Quake II", "Quake 2"), 1.0);
        assert_eq!(alike("Halo 2", "Zuma"), 0.0);
        assert!(picture("https://example.com/https://upload.wikimedia.org/x.png").is_err());
        assert_eq!(year(Some("2005-10-18T00:00")), Some(2005));
    }
}
