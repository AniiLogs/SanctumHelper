//! Whether pictures of what the helper saw are kept for a problem report. Two switches, either is enough:
//! - Sanctum Helper's own "Save screenshots when matching fails" (Settings::save_debug_frames);
//! - aLogs' Diagnostic mode for plug-ins (General Settings › Performance › Diagnostics, off unless the player turns it
//!   on): aLogs writes `hosted\diagnostics.json`, `{"on": true}`, into this folder at its start and whenever its
//!   settings are saved, and starts the helper with ALOGS_DIAGNOSTICS=1 or 0 for the moment before the file is there.
//!
//! With both off no picture is kept and the ones kept go (`debug\` and `report\`). The log is written either way.

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

static OWN: AtomicBool = AtomicBool::new(false);
/// aLogs' switch as last read, and when.
static MODE: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
/// The file is looked at this often at most (seconds).
const EVERY: f64 = 2.0;

/// The helper's own switch, as the engine reads it from the settings on every turn of its loop.
pub fn set_own(on: bool) {
    OWN.store(on, Ordering::Relaxed);
}

/// Are pictures kept?
pub fn on() -> bool {
    OWN.load(Ordering::Relaxed) || mode()
}

/// aLogs' Diagnostic mode.
pub fn mode() -> bool {
    let mut last = MODE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, on)) = *last
        && at.elapsed().as_secs_f64() < EVERY
    {
        return on;
    }
    let on = read(&crate::settings::dir(), std::env::var("ALOGS_DIAGNOSTICS").ok().as_deref());
    *last = Some((Instant::now(), on));
    on
}

/// `hosted\diagnostics.json` in the helper's folder; without the file (aLogs has not written it yet, or the helper
/// runs by itself), what it was started with.
fn read(folder: &Path, started_with: Option<&str>) -> bool {
    match std::fs::read_to_string(folder.join("hosted").join("diagnostics.json")) {
        Ok(text) => serde_json::from_str::<serde_json::Value>(&text).ok().and_then(|v| v["on"].as_bool()).unwrap_or(false),
        Err(_) => started_with == Some("1"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_decides_and_the_start_only_until_it_is_there() {
        let dir = std::env::temp_dir().join(format!("alogs-sanctum-diagnostics-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("hosted")).unwrap();
        let file = dir.join("hosted").join("diagnostics.json");
        // no file: as started (by itself: off)
        assert!(!read(&dir, None) && !read(&dir, Some("0")) && read(&dir, Some("1")));
        std::fs::write(&file, r#"{"on":true}"#).unwrap();
        assert!(read(&dir, None) && read(&dir, Some("0")));
        std::fs::write(&file, r#"{"on":false}"#).unwrap();
        assert!(!read(&dir, Some("1")), "turned off since the start");
        // a file that says nothing readable: off
        std::fs::write(&file, "{").unwrap();
        assert!(!read(&dir, Some("1")));
        std::fs::write(&file, r#"{"on":"yes"}"#).unwrap();
        assert!(!read(&dir, Some("1")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
