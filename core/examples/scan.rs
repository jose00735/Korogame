//! cargo run --example scan -- steam <library> | folder <game>...
use korogame_core::{Sort, pc, sort};
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut games = match args.split_first() {
        Some((k, dirs)) if k == "steam" => dirs.iter().flat_map(|d| pc::scan_steam(d.as_ref())).collect(),
        Some((k, dirs)) if k == "folder" => dirs.iter().filter_map(|d| pc::import(d.as_ref())).collect::<Vec<_>>(),
        _ => return eprintln!("usage: scan steam <library> | folder <game>..."),
    };
    sort(&mut games, Sort::Name);
    for g in games {
        let exe = g.exe.as_deref().and_then(|e| e.strip_prefix(&g.path).ok()).map(|e| e.display().to_string());
        println!("{:<38} {:<58} {:?}", g.title, exe.unwrap_or("-".into()), g.needs);
    }
}
