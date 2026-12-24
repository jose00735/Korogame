//! Library from the terminal: add steam|pc|ps2 <folder>..., scan, covers, advice <id>, run <id>, sheet <name> <id>, set <sheet> <id> <key> <value>
use korogame_core::{online, run, sheet, store::Store, xbox};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let s = Store::open()?;
    let find = |id: &str| s.games().into_iter().find(|g| g.id == id).ok_or("no such game");
    match a.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["add", kind, ref dirs @ ..] => {
            let mut src = s.sources();
            let list = match kind { "steam" => &mut src.steam, "pc" => &mut src.pc, "ps2" => &mut src.ps2, _ => return Err("steam, pc or ps2".into()) };
            for d in dirs {
                let d = std::fs::canonicalize(d)?;
                if !list.contains(&d) { list.push(d) }
            }
            s.save_sources(&src)?;
        }
        ["import-pcsx2", old] => println!("{} files copied", s.import_pcsx2(old.as_ref())?),
        ["sheet", sheet, id] => println!("{:#}", sheet::show(&s, sheet, find(id).ok().as_ref())?),
        ["set", sheet, id, key, value] => println!("{}", sheet::set(&s, sheet, find(id).ok().as_ref(), key, value)?["note"]),
        ["xbox", from, to] => println!("{:?}", xbox::take(from.as_ref(), to.as_ref(), &|t| println!("{t}"))?),
        ["import-xbox", from, skin] => println!("{}", xbox::import(&s, from.as_ref(), skin)?),
        ["scan"] => println!("{} games", s.scan()?.len()),
        ["covers"] => {
            for g in s.games() {
                if let Err(e) = online::look_up(&s, &g) { println!("{}: {e}", g.title) }
            }
            println!("years: {:?}", online::years(&s, &s.games()));
            for g in s.games() {
                let m = s.meta(&g.id);
                println!("{:<24} {:<40} {:<5} {}", g.id, m.title.unwrap_or(g.title), m.year.unwrap_or(0), m.cover.unwrap_or("-".into()));
            }
        }
        ["advice", id] => { println!("{}", serde_json::to_string(&run::advice(&s, &find(id)?, &s.meta(id)))?) }
        ["run", id] => { let g = find(id)?; println!("{}", serde_json::to_string_pretty(&run::watch(&s, &g, run::start(&s, &g, &s.meta(id))?))?) }
        _ => println!("add steam|pc|ps2 <folder>..., scan, covers, advice <id>, run <id>"),
    }
    Ok(())
}
