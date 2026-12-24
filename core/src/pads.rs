//! Controllers: what programs are told about them, and those that Linux cannot read.
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

/// Maker and product of Korogame's own controllers: an Xbox 360 controller at its wireless receiver.
/// Not the usual 028e: xpadneo and many others name real controllers so, and then programs would also
/// see those, which are silent while Korogame has them, and take them for the first players.
pub const OURS: (u16, u16) = (0x045e, 0x02a1);
/// Korogame has all controllers and gives programs its own ones, which look like Xbox 360 controllers.
pub static VIRTUAL: AtomicBool = AtomicBool::new(false);
/// Without this, programs that know the real ones would show each controller twice.
pub fn only_ours(c: &mut Command) {
    if VIRTUAL.load(Ordering::Relaxed) {
        for name in ["SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT", "SDL_JOYSTICK_IGNORE_DEVICES_EXCEPT"] {
            c.env(name, format!("{:#06x}/{:#06x}", OURS.0, OURS.1));
        }
        c.env("SDL_JOYSTICK_HIDAPI", "0");
    }
}

/// Some controllers send a broken description of themselves. The kernel then refuses them: they stay
/// connected, but no program sees them. The driver from `korogame-build controller` repairs it.
pub fn refused() -> bool {
    refused_in(Path::new("/sys/bus/hid/devices"))
}
fn refused_in(devices: &Path) -> bool {
    // 0005 is Bluetooth, 045E Microsoft.
    fs::read_dir(devices).into_iter().flatten().flatten().any(|d| d.file_name().to_string_lossy().starts_with("0005:045E:") && !d.path().join("driver").exists())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn programs_see_only_ours() {
        VIRTUAL.store(true, Ordering::Relaxed);
        let mut c = Command::new("true");
        only_ours(&mut c);
        assert!(c.get_envs().any(|(k, v)| k == "SDL_JOYSTICK_IGNORE_DEVICES_EXCEPT" && v.is_some_and(|v| v == "0x045e/0x02a1")));
    }
    #[test]
    fn finds_refused_controllers() {
        let dir = std::env::temp_dir().join(format!("korogame-pads-{}", std::process::id()));
        let pad = dir.join("0005:045E:02FD.0001");
        fs::create_dir_all(dir.join("0003:045E:0001.0001")).unwrap();
        assert!(!refused_in(&dir));
        fs::create_dir_all(&pad).unwrap();
        assert!(refused_in(&dir));
        fs::create_dir(pad.join("driver")).unwrap();
        assert!(!refused_in(&dir));
        fs::remove_dir_all(dir).unwrap();
    }
}
