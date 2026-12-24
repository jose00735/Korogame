//! Xbox controllers that are connected over Bluetooth but that Linux cannot read.
use std::fs;
use std::path::Path;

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
