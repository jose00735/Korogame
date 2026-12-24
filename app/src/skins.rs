//! Skins: built in, or folders in `data/skins`. See ui/skins/README.md.
use korogame_core::store::Store;
use serde_json::{Value, json};
use std::collections::BTreeMap;

macro_rules! built_in {
    ($($id:literal)*) => { &[$(
        (concat!($id, "/skin.json"), include_str!(concat!("../../ui/skins/", $id, "/skin.json"))),
        (concat!($id, "/skin.css"), include_str!(concat!("../../ui/skins/", $id, "/skin.css"))),
        (concat!($id, "/skin.js"), include_str!(concat!("../../ui/skins/", $id, "/skin.js"))),
    )*] };
}
/// Pictures the player took from their own console: `data/original/<name>`.
pub fn original(store: &Store) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(store.data.join("original")).into_iter().flatten().flatten().map(|f| f.file_name().to_string_lossy().into_owned()).filter(|n| plain(n)).collect();
    v.sort();
    v
}

const BUILT_IN: &[(&str, &str)] = built_in!["metro" "blades"];

fn plain(part: &str) -> bool {
    !part.is_empty() && !part.starts_with('.') && part.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
}

/// A file as `<skin>/<path>`: the player's own skin comes before a built-in one with the same id.
pub fn file(store: &Store, path: &str) -> Option<(&'static str, Vec<u8>)> {
    if !path.contains('/') || !path.split('/').all(plain) {
        return None;
    }
    let kind = kind(path)?;
    let own = store.data.join("skins");
    let body = if own.join(path.split('/').next()?).is_dir() {
        std::fs::read(own.join(path)).ok()?
    } else {
        BUILT_IN.iter().find(|(name, _)| *name == path)?.1.into()
    };
    Some((kind, body))
}

pub fn original_file(store: &Store, name: &str) -> Option<(&'static str, Vec<u8>)> {
    if !plain(name.strip_prefix("guide/").unwrap_or(name)) {
        return None;
    }
    Some((kind(name)?, std::fs::read(store.data.join("original").join(name)).ok()?))
}

fn kind(path: &str) -> Option<&'static str> {
    Some(match path.rsplit('.').next()? {
        "css" => "text/css; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "wav" => "audio/wav",
        _ => return None,
    })
}

pub fn list(store: &Store) -> Value {
    let own = std::fs::read_dir(store.data.join("skins")).into_iter().flatten().flatten().map(|d| d.file_name().to_string_lossy().into_owned());
    let built = BUILT_IN.iter().filter_map(|(name, _)| name.strip_suffix("/skin.json").map(String::from));
    let all: BTreeMap<String, Value> = built
        .chain(own)
        .filter_map(|id| {
            let mut v: Value = serde_json::from_slice(&file(store, &format!("{id}/skin.json"))?.1).ok()?;
            v.as_object_mut()?.insert("id".into(), json!(id));
            Some((id, v))
        })
        .collect();
    all.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finds_only_skin_files() {
        let data = std::env::temp_dir().join(format!("kg-skins-{}", std::process::id()));
        std::fs::create_dir_all(data.join("skins/mine")).unwrap();
        std::fs::write(data.join("skins/mine/skin.json"), r#"{"api":1,"name":"Mine"}"#).unwrap();
        std::fs::write(data.join("secret.json"), "{}").unwrap();
        let store = Store { fs: data.clone(), data: data.clone() };
        let ids: Vec<_> = list(&store).as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap().to_string()).collect();
        assert_eq!(ids, ["blades", "metro", "mine"]);
        assert!(file(&store, "metro/skin.css").is_some());
        assert!(file(&store, "mine/../../secret.json").is_none());
        assert!(file(&store, "../secret.json").is_none());
        std::fs::remove_dir_all(data).unwrap();
    }
}
