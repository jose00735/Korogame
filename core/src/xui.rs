//! Reads the layouts in the player's own Xbox 360 files (`.xur`, "XUIB" version 8) and makes of the console's
//! Guide what `ui/guide.js` can draw: `data/original/guide/`. Nothing of it is part of Korogame.
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::sync::OnceLock;

struct Class {
    base: &'static str,
    /// Name, type, and whether it is a list.
    props: Vec<(&'static str, u8, bool)>,
}
fn classes() -> &'static HashMap<&'static str, Class> {
    static ALL: OnceLock<HashMap<&'static str, Class>> = OnceLock::new();
    ALL.get_or_init(|| {
        include_str!("xui-classes.txt").lines().filter(|l| !l.starts_with('#')).filter_map(|l| {
            let mut w = l.split(' ');
            let (name, base) = (w.next()?, w.next()?);
            Some((name, Class { base, props: w.filter_map(|p| p.split_once(':')).map(|(n, t)| (n, t.as_bytes()[0], t.ends_with('*'))).collect() }))
        }).collect()
    })
}
/// A class and what it is made from, the most general one first.
fn chain(name: &str) -> Option<Vec<&'static Class>> {
    let mut out = vec![classes().get(name)?];
    while let Some(c) = classes().get(out[out.len() - 1].base) {
        out.push(c);
    }
    out.reverse();
    Some(out)
}
fn part_of(name: &str) -> Option<&'static Class> {
    classes().get(match name { "Fill" => "XuiFigureFill", "Gradient" => "XuiFigureFillGradient", "Stroke" => "XuiFigureStroke", _ => return None })
}

#[derive(Default)]
struct Reader<'a> {
    b: &'a [u8],
    at: usize,
    strings: Vec<String>,
    floats: Vec<f32>,
    vectors: Vec<f32>,
    turns: Vec<f32>,
    colors: Vec<String>,
    key_values: Vec<u32>,
    /// Frame, kind of movement, its three numbers, first value.
    keys: Vec<(u32, u8, [i8; 3], usize)>,
    frames: Vec<Value>,
    shared: Vec<Value>,
    parts: Vec<Value>,
}
type Props = Map<String, Value>;

impl Reader<'_> {
    fn byte(&mut self) -> Option<u8> {
        self.at += 1;
        self.b.get(self.at - 1).copied()
    }
    fn u32(&mut self) -> Option<u32> {
        self.at += 4;
        Some(u32::from_be_bytes(self.b.get(self.at - 4..self.at)?.try_into().ok()?))
    }
    /// Small numbers take one byte, larger ones two or five.
    fn num(&mut self) -> Option<u32> {
        Some(match self.byte()? {
            0xff => self.u32()?,
            a @ 0xf0.. => (a as u32 & 15) << 8 | self.byte()? as u32,
            a => a as u32,
        })
    }
    fn value(&self, kind: u8, i: u32) -> Option<Value> {
        let at = i as usize;
        let short = |x: &f32| json!((*x as f64 * 1e4).round() / 1e4);
        Some(match kind {
            b's' => json!(self.strings.get(at)?),
            b'f' => short(self.floats.get(at)?),
            b'v' => self.vectors.get(at * 3..at * 3 + 3)?.iter().map(short).collect(),
            b'q' => self.turns.get(at * 4..at * 4 + 4)?.iter().map(short).collect(),
            b'c' => json!(self.colors.get(at)?),
            b'i' => json!(i as i32),
            b'b' => json!(i != 0),
            b'x' => json!(true), // an outline: all that the Guide uses are rectangles
            _ => json!(i),
        })
    }
    fn one(&mut self, name: &str, kind: u8) -> Option<Value> {
        match kind {
            b'b' => Some(json!(self.byte()? != 0)),
            b'o' => {
                let i = self.num()? as usize;
                if let Some(p) = self.parts.get(i) {
                    return Some(p.clone());
                }
                self.num()?;
                let mut p = Props::new();
                self.masked(part_of(name)?, &mut p)?;
                self.parts.push(json!(p));
                Some(json!(p))
            }
            _ => {
                let i = self.num()?;
                self.value(kind, i)
            }
        }
    }
    /// The properties of one class: a bit for each one that is there, then their values.
    fn masked(&mut self, class: &Class, out: &mut Props) -> Option<()> {
        let mask = self.num()?;
        for (_, (name, kind, list)) in class.props.iter().enumerate().filter(|(i, _)| *i < 32 && mask >> i & 1 == 1) {
            let v = if *list { (0..self.byte()?).map(|_| self.one(name, *kind)).collect::<Option<Value>>()? } else { self.one(name, *kind)? };
            out.insert(name.to_string(), v);
        }
        (class.props.len() >= 32 || mask >> class.props.len() == 0).then_some(())
    }
    /// `c` class, `p` properties, `k` children, `f` named frames, `t` timelines.
    fn object(&mut self, deep: u8) -> Option<Value> {
        if deep > 40 {
            return None;
        }
        let i = self.num()? as usize;
        let (class, flags) = (self.strings.get(i)?.clone(), self.byte()?);
        let mut o = json!({ "c": class, "p": {} });
        if flags & 1 != 0 {
            self.num()?;
            let mut p = Props::new();
            for c in chain(&class)? {
                self.masked(c, &mut p)?;
            }
            self.shared.push(json!(p));
            o["p"] = json!(p);
        } else if flags & 8 != 0 {
            let i = self.num()? as usize;
            o["p"] = self.shared.get(i)?.clone();
        }
        if flags & 2 != 0 {
            o["k"] = (0..self.num()?).map(|_| self.object(deep + 1)).collect::<Option<Value>>()?;
        }
        if flags & 4 != 0 {
            let n = self.num()? as usize;
            if n > 0 {
                let from = self.num()? as usize;
                o["f"] = json!(self.frames.get(from..from + n)?);
            }
            if o["k"].as_array().is_some_and(|k| !k.is_empty()) {
                o["t"] = (0..self.num()?).map(|_| self.timeline(&o["k"])).collect::<Option<Value>>()?;
            }
        }
        Some(o)
    }
    /// One child's movement: `[id, [property, …], [[frame, kind, ease, [value, …]], …]]`.
    fn timeline(&mut self, children: &Value) -> Option<Value> {
        let i = self.num()? as usize;
        let id = self.strings.get(i)?.clone();
        let child = children.as_array()?.iter().find(|k| k["p"]["Id"] == json!(id))?;
        let mut line = chain(child["c"].as_str()?)?;
        line.reverse();
        let mut props = vec![];
        for _ in 0..self.num()? {
            let (depth, class) = (self.byte()?, self.byte()? as usize);
            let (mut class, mut name, mut kind) = (Some(*line.get(class)?), String::new(), 0);
            for _ in 0..depth & 0x7f {
                let p = class?.props.get(self.byte()? as usize)?;
                name = if name.is_empty() { p.0.into() } else { format!("{name}.{}", p.0) };
                (kind, class) = (p.1, part_of(p.0));
            }
            if depth & 0x80 != 0 {
                name = format!("{name}.{}", self.num()?);
            }
            props.push((name, kind));
        }
        let (n, from) = (self.num()? as usize, self.num()? as usize);
        let keys = self.keys.get(from..from + n)?.iter().map(|(frame, how, ease, at)| {
            let values = props.iter().enumerate().map(|(i, p)| self.value(p.1, *self.key_values.get(at + i)?)).collect::<Option<Vec<_>>>()?;
            Some(json!([frame, how, ease, values]))
        }).collect::<Option<Vec<_>>>()?;
        Some(json!([id, props.into_iter().map(|p| p.0).collect::<Vec<_>>(), keys]))
    }
}

/// A whole layout. Nothing when it is damaged or of an unknown kind.
pub fn read(b: &[u8]) -> Option<Value> {
    if b.get(..8)? != b"XUIB\0\0\0\x08" {
        return None;
    }
    let mut r = Reader { b, at: 18, ..Default::default() };
    let count = r.byte()? as usize * 256 + r.byte()? as usize;
    for _ in 0..12 {
        r.num()?; // counts, only of use to the console
    }
    let mut parts = HashMap::new();
    for _ in 0..count {
        let name = b.get(r.at..r.at + 4)?;
        r.at += 4;
        let (from, size) = (r.u32()? as usize, r.u32()? as usize);
        b.get(from..from.checked_add(size)?)?;
        parts.insert(name, from..from + size);
    }
    let part = |n: &[u8; 4]| parts.get(&n[..]).cloned().unwrap_or(0..0);
    let floats = |n| b[part(n)].chunks_exact(4).map(|c| f32::from_be_bytes([c[0], c[1], c[2], c[3]])).collect::<Vec<_>>();
    (r.floats, r.vectors, r.turns) = (floats(b"FLOT"), floats(b"VECT"), floats(b"QUAT"));
    r.colors = b[part(b"COLR")].chunks_exact(4).map(|c| format!("{:02x}{:02x}{:02x}{:02x}", c[0], c[1], c[2], c[3])).collect();
    r.strings.push(String::new());
    r.strings.extend(b[part(b"STRN")].get(6..)?.split(|c| *c == 0).map(|s| s.iter().map(|c| *c as char).collect::<String>()));
    let p = part(b"KEYP");
    r.at = p.start;
    while r.at < p.end {
        let v = r.num()?;
        r.key_values.push(v);
    }
    let p = part(b"KEYD");
    r.at = p.start;
    while r.at < p.end {
        let (frame, how, mut ease) = (r.num()?, r.byte()? & 0x3f, [0; 3]);
        match how {
            2 => for e in &mut ease { *e = r.byte()? as i8 },
            0xa => drop(r.num()?),
            0xb => drop(r.byte()?),
            _ => {}
        }
        let at = r.num()? as usize;
        r.keys.push((frame, how, ease, at));
    }
    let p = part(b"NAME");
    r.at = p.start;
    while r.at < p.end {
        let (name, frame, then) = (r.num()? as usize, r.num()?, r.byte()?);
        let to = if then >= 2 { r.num()? as usize } else { 0 };
        let f = json!([r.strings.get(name)?, frame, then, r.strings.get(to)?]);
        r.frames.push(f);
    }
    r.at = part(b"DATA").start;
    r.object(0)
}

/// The parts of the skin that the Guide is made of.
const LOOKS: [&str; 9] = ["HUD_Bladegrey", "HUD_Bladedark", "XuiButtonGuide", "btn_Count", "Label_Head", "xuiButtonImageCenteredMusic", "Slider_Volume", "ringOfLight_Group", "btn_image64"];
/// Pictures under the name the layout uses, where the update has them only under another one.
const OTHER: [(&str, &str); 4] = [("mediaPlay.png", "btn_32x_play.png"), ("mediaPause.png", "btn_32x_pause.png"), ("mediaShufflePlayback.png", "ico_32x_inorder.png"), ("mediaNormalPlayback.png", "ico_32x_shuffle.png")];
const SOUNDS: [&str; 10] = ["btn_focusG", "btn_selectG", "btn_Back", "HUD_open", "HUD_close", "BladeOpen", "BladeSwitch_1", "BladeSwitch_2", "BladeSwitch_3", "BladeSwitch_4"];

fn pictures(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(o) => for (k, v) in o {
            match v.as_str() {
                Some(s) if (k == "ImagePath" || k == "TextureFileName") && s.ends_with(".png") => out.push(s.rsplit('/').next().unwrap_or(s).to_string()),
                _ => pictures(v, out),
            }
        },
        Value::Array(a) => a.iter().for_each(|v| pictures(v, out)),
        _ => {}
    }
}
/// Makes the Guide from the files that were taken out (`all`: paths below `base`). False: they are not all there.
pub fn make_guide(base: &std::path::Path, all: &[String]) -> std::io::Result<bool> {
    // "hud.xex/01-GuideMain.xur": the number is only the archive it was in.
    let find = |program: &str, name: &str| all.iter().find(|p| {
        let mut parts = p.rsplit('/');
        parts.next().is_some_and(|n| n.split_once('-').is_some_and(|(_, n)| n.eq_ignore_ascii_case(name))) && (program.is_empty() || parts.next().is_some_and(|d| d.eq_ignore_ascii_case(program)))
    }).map(|p| base.join(p));
    let layout = |program, name| std::fs::read(find(program, name)?).ok().and_then(|b| read(&b));
    let (Some(main), Some(back), Some(player), Some(skin)) = (layout("hud.xex", "GuideMain.xur"), layout("xam.xex", "hudbkgnd.xur"), layout("hud.xex", "MiniMediaPlayer.xur"), layout("huduiskin.xex", "skin.xur")) else { return Ok(false) };
    let looks: Props = skin["k"].as_array().into_iter().flatten().filter_map(|v| Some((v["p"]["Id"].as_str().filter(|n| LOOKS.contains(n))?.to_string(), v.clone()))).collect();
    let all = json!({ "main": main, "back": back, "player": player, "skin": looks });
    let mut names = vec!["mediaPause.png".into(), "mediaNormalPlayback.png".into()];
    pictures(&all, &mut names);
    names.sort();
    names.dedup();
    let to = base.join("guide");
    std::fs::create_dir_all(&to)?;
    let mut there = vec![];
    for n in names {
        let other = OTHER.iter().find(|o| o.0 == n).map_or(n.as_str(), |o| o.1);
        if let Some(p) = ["xam.xex", "hud.xex", ""].iter().find_map(|d| find(d, other)) {
            std::fs::copy(p, to.join(&n))?;
            there.push(n);
        }
    }
    for n in SOUNDS {
        if let Some(p) = ["xam.xex", "hud.xex", ""].iter().find_map(|d| find(d, &format!("{n}.wav"))) {
            std::fs::copy(p, to.join(format!("{n}.wav")))?;
        }
    }
    let mut all = all;
    all["pictures"] = json!(there);
    let tmp = to.join("guide.tmp");
    std::fs::write(&tmp, all.to_string())?;
    std::fs::rename(tmp, to.join("guide.json"))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A small layout of our own: one box that moves.
    #[test]
    fn reads_a_layout() {
        let names = ["XuiElement", "Box", "Go"];
        let mut strings = vec![0, 0, 0, 0, 0, names.len() as u8];
        names.iter().for_each(|n| strings.extend(n.bytes().chain([0])));
        let props = &classes()["XuiElement"].props;
        let bit = |n: &str| props.iter().position(|p| p.0 == n).unwrap();
        let mask = |n: &[&str]| n.iter().fold(0u32, |m, n| m | 1 << bit(n));
        let long = |v: u32| [&[0xff][..], &v.to_be_bytes()].concat();
        // The outer box holds a box with a name and a width, whose width changes.
        let inner = [&[1, 1, 2][..], &long(mask(&["Id", "Width"])), &[2, 0]].concat();
        let data = [&[1, 6, 1][..], &inner, &[1, 0, 1, 2, 1, 1, 0, bit("Width") as u8, 2, 0]].concat();
        let parts: [(&[u8; 4], Vec<u8>); 6] = [(b"STRN", strings), (b"FLOT", [2f32, 8.5].iter().flat_map(|f| f.to_be_bytes()).collect()), (b"KEYP", vec![0, 1]), (b"KEYD", vec![0, 0, 0, 9, 1, 1]), (b"NAME", vec![3, 4, 1]), (b"DATA", data)];
        let head = 20 + 12 + parts.len() * 12;
        let mut b = [&b"XUIB\0\0\0\x08"[..], &[0; 10], &[0, parts.len() as u8], &[0; 12]].concat();
        let mut at = head;
        for (n, d) in &parts {
            b.extend_from_slice(*n);
            b.extend((at as u32).to_be_bytes());
            b.extend((d.len() as u32).to_be_bytes());
            at += d.len();
        }
        parts.iter().for_each(|(_, d)| b.extend(d));
        let r = read(&b).unwrap();
        assert_eq!(r["k"][0]["p"], json!({ "Id": "Box", "Width": 2.0 }));
        assert_eq!(r["f"], json!([["Go", 4, 1, ""]]));
        assert_eq!(r["t"], json!([["Box", ["Width"], [[0, 0, [0, 0, 0], [2.0]], [9, 1, [0, 0, 0], [8.5]]]]]));
        for cut in 0..b.len() {
            let _ = read(&b[..cut]); // damaged files must not stop the program
        }
    }
}
