//! The game's own words for what Sanctum Helper reads with OCR outside its party line (which `lang::variants` and
//! game_terms.json cover): the HUD's "Victory Conditions" title. aLogs' shared table of the game's words
//! (alogs-gamedata `gamewords`, shipped as `meter\game_words.json` next to Sanctum Helper's folder), else the installed
//! game's own text, in the game's language (`lang::game_code`). With the game in English, the text as read.

use alogs_gamedata::gamewords::{self as gw, Canon};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// What Sanctum Helper matches, in the game's English.
const PHRASES: [&str; 3] = ["Victory Conditions", "Escape Condition", "Victory"];

fn table() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    [dir.join("game_words.json"), dir.join("..").join("meter").join("game_words.json")].into_iter().find(|p| p.exists())
}

fn load(code: &str) -> Option<Arc<Canon>> {
    let words = table().and_then(|t| gw::shipped_words(&t, code)).filter(|w| !w.is_empty()).or_else(|| {
        let log = PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join(r"AppData\LocalLow\Aniimo\Aniimo\Player.log");
        let pm = alogs_gamedata::gamedata::find_game_data(Some(&log))?;
        let phrases: Vec<String> = PHRASES.iter().map(|s| s.to_string()).collect();
        gw::words_from_game(&gw::xdf_of(&pm)?, code, &phrases).ok()
    })?;
    Canon::new(code, &words).map(Arc::new)
}

/// `text` (OCR read in the game's language) with the game's words put back into its English.
pub fn to_english(text: &str) -> String {
    static HELD: Mutex<Option<(String, Option<Arc<Canon>>)>> = Mutex::new(None);
    let code = crate::lang::game_code();
    if code == "en" {
        return text.to_string();
    }
    let canon = {
        let mut held = HELD.lock().unwrap();
        if held.as_ref().is_none_or(|h| h.0 != code) {
            let c = load(&code);
            crate::log::write(&format!("game words ({code}): {}", if c.is_some() { "read" } else { "not found: English only" }));
            *held = Some((code.clone(), c));
        }
        held.as_ref().and_then(|h| h.1.clone())
    };
    match canon {
        Some(c) => c.apply(text),
        None => text.to_string(),
    }
}
