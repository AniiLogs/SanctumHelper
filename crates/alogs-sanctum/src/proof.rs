//! Proof of what the helper saw, for a player's problem report: the minimap as it was at the moments a report asks
//! about (no place found for a while, a layout taken by the minimap or dropped, no layout found, a place that jumped).
//! The minimap alone, as the game drew it, a few of each kind and ten in all, in `report\` beside the log; aLogs'
//! Send logs takes that folder's newest files. Kept only while the helper's own switch or aLogs' Diagnostic mode is
//! on (diagnostics.rs): off, nothing is kept. They are kept at the moment itself, so a player who has the mode on
//! has nothing to reproduce. Each picture has a line in log.txt with the same name and what was read off it.
//!
//! The minimap shows no name and nothing of an account. Nothing else of the screen is ever kept here.

use crate::cv::Mat;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

/// The kinds of moment: how many of each are kept, and the seconds at least between two of them.
const KINDS: [(&str, usize, f64); 5] = [("lost", 4, 5.0), ("layout", 2, 0.0), ("dropped", 1, 0.0), ("no-layout", 1, 20.0), ("jump", 2, 2.0)];

/// The minimap's side at 1080p (pixels): pictures of a bigger screen are kept at this size.
const SIDE: f64 = 210.0;

static LAST: Mutex<Option<HashMap<&'static str, Instant>>> = Mutex::new(None);

/// The folder aLogs reads.
pub fn dir() -> PathBuf {
    crate::settings::dir().join("report")
}

/// The minimap now, kept as proof of `kind` (one of KINDS) on `layout`, with `note` for the log. Returns at once: the
/// picture is written on a thread of its own, behind the others. Not more often than the kind allows.
pub fn keep(kind: &'static str, minimap: &Mat, layout: Option<i64>, note: &str) {
    let Some(&(_, most, every)) = KINDS.iter().find(|k| k.0 == kind) else { return };
    if minimap.w == 0 || minimap.h == 0 || !crate::diagnostics::on() {
        return;
    }
    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        let last = last.get_or_insert_with(HashMap::new);
        if last.get(kind).is_some_and(|t| t.elapsed().as_secs_f64() < every) {
            return;
        }
        last.insert(kind, Instant::now());
    }
    let name = file_name(&chrono::Local::now().format("%Y%m%d_%H%M%S_%3f").to_string(), kind, layout);
    // at 1080p's size: 210 px, under 100 KB (a 4K minimap as it is would be four times that, and ten of them
    // more than a report has room for beside the logs)
    let by = (minimap.w as f64 / SIDE).round().max(1.0);
    crate::log::write(&format!("proof {name}{}: {note}", if by > 1.0 { format!(" (the minimap at 1/{by:.0} of its size)") } else { String::new() }));
    let (picture, dir) = (minimap.clone(), dir());
    std::thread::spawn(move || {
        crate::engine::steps_behind();
        let picture = if by > 1.0 { crate::cv::resize(&picture, 0, 0, 1.0 / by, 1.0 / by, crate::cv::Interp::Area) } else { picture };
        if let Err(e) = write(&dir, &name, &picture, kind, most) {
            crate::log::write(&format!("proof {name} not kept: {e}"));
        }
    });
}

/// `<day>_<time>_<ms>_<kind>[_L<layout>].png`: sorted by name is sorted by time.
fn file_name(stamp: &str, kind: &str, layout: Option<i64>) -> String {
    format!("{stamp}_{kind}{}.png", layout.map_or(String::new(), |l| format!("_L{l}")))
}

/// The kind in a file name of ours.
fn kind_of(name: &str) -> Option<&str> {
    name.strip_suffix(".png")?.split('_').nth(3)
}

/// Writes the picture into `dir` and lets the oldest of its kind go, down to `most`.
fn write(dir: &Path, name: &str, picture: &Mat, kind: &str, most: usize) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    crate::engine::map::write_png(&dir.join(name), picture)?;
    let mut same: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).and_then(kind_of) == Some(kind))
        .collect();
    same.sort();
    let over = same.len().saturating_sub(most);
    for old in same.into_iter().take(over) {
        let _ = std::fs::remove_file(old);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_few_of_each_kind_are_kept_and_ten_in_all() {
        assert_eq!(KINDS.iter().map(|k| k.1).sum::<usize>(), 10, "aLogs takes the newest ten files of the folder");
        assert_eq!(kind_of(&file_name("20261221_143501_250", "no-layout", None)), Some("no-layout"));
        assert_eq!(kind_of(&file_name("20261221_143501_250", "lost", Some(53))), Some("lost"));
        assert_eq!(kind_of("notes.txt"), None);
        let dir = std::env::temp_dir().join(format!("alogs-sanctum-proof-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut picture = Mat::new(8, 8, 3);
        picture.data.iter_mut().enumerate().for_each(|(i, v)| *v = i as u8);
        // more of every kind than is kept, the kinds mixed in time
        for second in 0..8 {
            for &(kind, most, _) in &KINDS {
                write(&dir, &file_name(&format!("20261221_1435{second:02}_000"), kind, Some(53)), &picture, kind, most).unwrap();
            }
        }
        let mut left: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left.len(), 10);
        for &(kind, most, _) in &KINDS {
            let mine: Vec<&String> = left.iter().filter(|n| kind_of(n) == Some(kind)).collect();
            assert_eq!(mine.len(), most, "{kind}");
            // the newest ones
            assert!(mine.iter().all(|n| n[13..15].parse::<usize>().unwrap() >= 8 - most), "{kind}: {mine:?}");
        }
        // a picture kept reads back as it was (BGR in, a PNG out)
        let back = crate::engine::run::read_bgr(&dir.join(&left[0]));
        assert!(back.is_some_and(|b| b.w == 8 && b.h == 8 && b.data == picture.data));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
