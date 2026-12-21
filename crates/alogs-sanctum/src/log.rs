//! Sanctum Helper's own log (log.txt in its settings folder; past 2 MB it becomes log.txt.1 and a new one starts, so a
//! problem report always holds what came before). Lines carry the time; a line of its own gives the day when the log
//! starts and when the day changes. Port of `Log` in Settings.cs.
//! Never write a player's sign-in or other private data here.

use std::io::Write;
use std::sync::Mutex;

/// (Held while writing; what it holds is the day last written.)
static GATE: Mutex<Option<chrono::NaiveDate>> = Mutex::new(None);

pub fn path() -> std::path::PathBuf {
    crate::settings::dir().join("log.txt")
}

pub fn write(msg: &str) {
    let now = chrono::Local::now();
    let mut line = format!("{} {msg}\n", now.format("%H:%M:%S%.3f"));
    let mut day = GATE.lock().unwrap_or_else(|e| e.into_inner());
    let p = path();
    let _ = std::fs::create_dir_all(crate::settings::dir());
    if std::fs::metadata(&p).is_ok_and(|m| m.len() > 2_000_000) {
        // (the one before goes: two files at most)
        let older = p.with_file_name("log.txt.1");
        let _ = std::fs::remove_file(&older);
        if std::fs::rename(&p, &older).is_err() {
            let _ = std::fs::remove_file(&p);
        }
        *day = None;
    }
    if *day != Some(now.date_naive()) {
        *day = Some(now.date_naive());
        line = format!("{} --- {} ---\n{line}", now.format("%H:%M:%S%.3f"), now.format("%Y-%m-%d"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = f.write_all(line.as_bytes());
    }
}
