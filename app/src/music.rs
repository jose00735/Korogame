//! The music player: Kororythm's engine runs as a program of its own (music/main.go) and answers in JSON lines.
//! It starts when it is first needed, and keeps playing behind games.
use korogame_core::sheet::{action, careful, choice, open, text};
use korogame_core::store::Store;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Waiting = Arc<Mutex<HashMap<u64, Sender<Result<Value, String>>>>>;
struct Program {
    child: Child,
    input: ChildStdin,
    waiting: Waiting,
    next: u64,
}
#[derive(Default)]
pub struct Music(Mutex<Option<Program>>, /* the last search on YouTube, and what it found */ Mutex<(String, Value)>);

fn other(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(e.to_string())
}
/// Next to the program in the package, or where korogame-build put it.
fn part(store: &Store, name: &str) -> PathBuf {
    let beside = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.join(name)));
    beside.filter(|p| p.exists()).unwrap_or_else(|| store.fs.join("bin").join(name))
}
/// The visuals are made of these two files.
pub fn visuals(store: &Store, name: &str) -> Option<Vec<u8>> {
    ["battery.js", "battery-presets.js"].contains(&name).then(|| std::fs::read(part(store, "visuals").join(name)).ok()).flatten()
}
pub fn installed(store: &Store) -> bool {
    part(store, "korogame-music").is_file()
}

impl Music {
    fn start(store: &Store) -> io::Result<Program> {
        let program = part(store, "korogame-music");
        if !program.is_file() {
            return Err(other("the music player is not built yet. In a terminal: korogame-build music"));
        }
        let log = std::fs::File::create(store.data.join("logs/music.log"))?;
        let mut child = Command::new(program).arg(store.data.join("music")).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(log).spawn()?;
        let (input, output) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        let waiting = Waiting::default();
        let answers = waiting.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                let Ok(mut v) = serde_json::from_str::<Value>(&line) else { continue };
                if let Some(to) = v["id"].as_u64().and_then(|id| answers.lock().unwrap().remove(&id)) {
                    let _ = to.send(match v["error"].as_str() { Some(e) => Err(e.into()), None => Ok(v["ok"].take()) });
                }
            }
            answers.lock().unwrap().clear(); // nobody waits for a program that ended
        });
        Ok(Program { child, input, waiting, next: 0 })
    }
    /// It plays or could play: the first question starts it.
    pub fn on(&self) -> bool {
        self.0.lock().unwrap().is_some()
    }
    pub fn ask(&self, store: &Store, mut request: Value) -> io::Result<Value> {
        let (send, receive) = channel();
        {
            let mut program = self.0.lock().unwrap();
            if program.as_mut().is_some_and(|p| !matches!(p.child.try_wait(), Ok(None))) {
                *program = None; // it ended
            }
            if program.is_none() {
                *program = Some(Self::start(store)?);
            }
            let p = program.as_mut().unwrap();
            p.next += 1;
            request["id"] = json!(p.next);
            p.waiting.lock().unwrap().insert(p.next, send);
            writeln!(p.input, "{request}")?;
        }
        receive.recv_timeout(Duration::from_secs(70)).map_err(|_| other("the music player stopped. Its last messages are in Korogame's folder logs"))?.map_err(other)
    }

    /// `what`: the part behind "music-", and for lists the filter as JSON.
    pub fn sheet(&self, store: &Store, sheet: &str, id: &str) -> io::Result<Value> {
        let ask = |v: Value| self.ask(store, v);
        let filter: Value = serde_json::from_str(id).unwrap_or(json!({}));
        let list = |title: &str, note: &str, songs: &Value| {
            let mut rows: Vec<Value> = songs.as_array().into_iter().flatten().take(1500).map(song).collect();
            if rows.len() > 1 {
                let mut all = action("play:", "Play all", "");
                all["player"] = json!(true);
                rows.insert(0, all);
            }
            let empty = if rows.is_empty() { "Nothing here yet" } else { note };
            json!({ "title": title, "lines": if empty.is_empty() { vec![] } else { vec![empty] }, "rows": rows })
        };
        match sheet {
            "music" => {
                let (s, folders) = (ask(json!({ "do": "state" }))?, ask(json!({ "do": "folders" }))?);
                let folder = folders[0].as_str().unwrap_or("").to_string();
                let count = s["songs"].as_u64().unwrap_or(0);
                let mut lines = vec![];
                if folder.is_empty() {
                    lines.push("Choose the folder with your music, or search on YouTube".to_string());
                } else if s["scanning"] == true {
                    lines.push(format!("Reading your music: {count} songs so far"));
                } else {
                    lines.push(format!("{count} songs"));
                }
                let from = if folder.is_empty() { std::env::var("HOME").unwrap_or_default() } else { folder.clone() };
                let mut rows = vec![];
                if s["song"].is_object() {
                    rows.push(json!({ "kind": "player", "label": "Now playing", "shown": s["song"]["title"], "help": "The player with its pictures" }));
                }
                rows.push(open("music-youtube", "Search on YouTube", "Only the sound is played: there are no advertisements in it"));
                rows.push(open("music-recent", "Played from YouTube", ""));
                if count > 0 {
                    rows.extend([
                        open("music-songs", "Songs", ""), open("music-artists", "Artists", ""), open("music-albums", "Albums", ""),
                        open("music-genres", "Genres", ""), {
                            let mut r = text("search", "Search your music", "", "A title, an artist or an album");
                            r["shown"] = json!(" ");
                            r
                        },
                    ]);
                }
                if s["count"].as_u64().unwrap_or(0) > 0 {
                    rows.push(open("music-queue", "What comes next", ""));
                }
                rows.push(json!({ "kind": "file", "key": "folder", "label": "Music folder", "value": folder, "mode": "dir", "from": from, "help": "Folders inside it are read too" }));
                if s["song"].is_object() {
                    rows.push(choice("shuffle", "Mixed order", if s["shuffle"] == true { "1" } else { "0" }, &[("0", "Off"), ("1", "On")], ""));
                    rows.push(choice("repeat", "Repeat", s["repeat"].as_str().unwrap_or("off"), &[("off", "Off"), ("all", "Everything"), ("one", "This song")], ""));
                }
                Ok(json!({ "title": "Music", "lines": lines, "rows": rows, "live": true }))
            }
            "music-youtube" => {
                let what = filter["query"].as_str().unwrap_or("");
                let mut v = if what.is_empty() { json!({ "title": "YouTube", "lines": ["A song, an artist, or a link to a video or playlist"], "rows": [] }) } else {
                    // Another search would find other videos than those on the screen.
                    let mut last = self.1.lock().unwrap();
                    if last.0 != what {
                        *last = (what.to_string(), ask(json!({ "do": "youtube", "text": what }))?);
                    }
                    list("YouTube", "", &last.1)
                };
                v["rows"].as_array_mut().unwrap().insert(0, {
                    let mut r = text("youtube", "Search for", what, "Links can be pasted too");
                    r["shown"] = json!(if what.is_empty() { " " } else { what });
                    r
                });
                Ok(v)
            }
            "music-recent" => Ok(list("Played from YouTube", "", &ask(json!({ "do": "recent" }))?)),
            "music-songs" => {
                let mut q = filter.clone();
                q["do"] = json!("songs");
                let title = ["name", "query"].iter().find_map(|k| filter[*k].as_str()).unwrap_or("Songs");
                Ok(list(title, "", &ask(q)?))
            }
            "music-artists" | "music-genres" | "music-albums" => {
                let (what, key) = match sheet { "music-artists" => ("artists", "artist"), "music-genres" => ("genres", "genre"), _ => ("albums", "album") };
                let found = ask(json!({ "do": what, "artist": filter["artist"].as_str().unwrap_or("") }))?;
                let rows: Vec<Value> = found.as_array().into_iter().flatten().take(1500).filter_map(|e| {
                    let name = e["name"].as_str().or(e["title"].as_str())?;
                    let f = json!({ key: e["key"].as_str().unwrap_or(name), "name": name });
                    let mut r = open("music-songs", name, e["artist"].as_str().unwrap_or(""));
                    r["id"] = json!(f.to_string());
                    r["own"] = json!(true);
                    Some(r)
                }).collect();
                Ok(json!({ "title": match key { "artist" => "Artists", "genre" => "Genres", _ => "Albums" }, "lines": [], "rows": rows }))
            }
            "music-queue" => {
                let q = ask(json!({ "do": "queue" }))?;
                let now = ask(json!({ "do": "state" }))?["place"].as_u64().unwrap_or(0);
                let mut rows: Vec<Value> = q.as_array().into_iter().flatten().enumerate().take(1500).map(|(i, t)| {
                    let mut r = action(&format!("jump:{i}"), t["title"].as_str().unwrap_or("?"), t["artist"].as_str().unwrap_or(""));
                    r["own"] = json!(true);
                    r["player"] = json!(true);
                    if i as u64 == now { r["shown"] = json!("Now") }
                    r
                }).collect();
                rows.push(careful("clear", "Empty this list", "The music stops"));
                Ok(json!({ "title": "What comes next", "lines": [], "rows": rows }))
            }
            _ => Err(other("no such menu")),
        }
    }

    pub fn set(&self, store: &Store, sheet: &str, id: &str, key: &str, value: &str) -> io::Result<Value> {
        let ask = |v: Value| self.ask(store, v);
        let go = |to: &str, f: Value| -> io::Result<Value> {
            let f = f.to_string();
            Ok(json!({ "note": "", "sheet": self.sheet(store, to, &f)?, "name": to, "id": f }))
        };
        match key.split_once(':').unwrap_or((key, "")) {
            ("search", _) => return go("music-songs", json!({ "query": value })),
            // The same menu with other results.
            ("youtube", _) => {
                let f = json!({ "query": value }).to_string();
                return Ok(json!({ "note": "", "sheet": self.sheet(store, sheet, &f)?, "id": f }));
            }
            ("folder", _) => drop(ask(json!({ "do": "folders", "list": [value] }))?),
            ("shuffle", _) => drop(ask(json!({ "do": "shuffle", "text": value }))?),
            ("repeat", _) => drop(ask(json!({ "do": "repeat", "text": value }))?),
            ("clear", _) => drop(ask(json!({ "do": "clear" }))?),
            ("jump", n) => drop(ask(json!({ "do": "jump", "number": n.parse::<u32>().map_err(other)? }))?),
            ("play", song) => {
                // The whole list, from this song on.
                let shown = self.sheet(store, sheet, id)?;
                let list: Vec<&str> = shown["rows"].as_array().into_iter().flatten().filter_map(|r| r["key"].as_str()?.strip_prefix("play:")).filter(|k| !k.is_empty()).collect();
                ask(json!({ "do": "play", "list": list, "text": song }))?;
                return Ok(json!({ "note": "", "sheet": shown }));
            }
            _ => return Err(other("unknown action")),
        }
        Ok(json!({ "note": "", "sheet": self.sheet(store, sheet, id)? }))
    }
}
/// A row for a song. Its texts are nobody's to translate.
fn song(t: &Value) -> Value {
    let s = t["ms"].as_u64().unwrap_or(0) / 1000;
    let time = if s == 0 { String::new() } else if s < 3600 { format!("{}:{:02}", s / 60, s % 60) } else { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) };
    let mut r = action(&format!("play:{}", t["id"].as_str().unwrap_or("")), t["title"].as_str().unwrap_or("?"), t["artist"].as_str().unwrap_or(""));
    r["shown"] = json!(time);
    r["own"] = json!(true);
    r["player"] = json!(true);
    r
}
#[cfg(test)]
mod tests {
    #[test]
    fn writes_times() {
        let row = |ms: u64| super::song(&serde_json::json!({ "id": "a", "title": "T", "ms": ms }))["shown"].as_str().unwrap().to_string();
        assert_eq!([row(0), row(65_000), row(3_725_000)], ["", "1:05", "1:02:05"]);
    }
}
