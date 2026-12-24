//! The game's own words for what Sanctum Helper reads with OCR outside its party line (which `lang::variants` and
//! game_terms.json cover): the HUD's "Victory Conditions" title. aLogs' shared table of the game's words
//! (alogs-gamedata `gamewords`, shipped as `meter\game_words.json` next to Sanctum Helper's folder), else the installed
//! game's own text, in the game's language (`lang::game_code`). With the game in English, the text as read.
//!
//! The game puts marks no one sees into its texts (`lang::UNSEEN`). They are taken out of both sides: of the game's
//! English by which a phrase's texts are found, of its wordings, and of what is read off the screen.

use crate::lang::unmarked;
use alogs_gamedata::gamewords::{self as gw, Canon};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// What Sanctum Helper matches, in the game's English.
const PHRASES: [&str; 3] = ["Victory Conditions", "Escape Condition", "Victory"];

fn table() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    [dir.join("game_words.json"), dir.join("..").join("meter").join("game_words.json")].into_iter().find(|p| p.exists())
}

/// The wordings of `phrases` in one of the game's languages: of every text of the game whose English is one of them,
/// by its text id. As alogs-gamedata's `build_words` gives them (the phrases in their order, a phrase's wordings in
/// the order of their ids, each once, tags out, none longer than 80 letters), but with the marks no one sees out of
/// the English as well: a phrase whose English text gained one is still found.
fn wordings<'a>(english: impl Iterator<Item = (u32, &'a str)>, wording: impl Fn(u32) -> Option<String>, phrases: &[&str]) -> gw::Words {
    let mut ids: Vec<Vec<u32>> = vec![vec![]; phrases.len()];
    for (id, text) in english {
        let text = unmarked(text);
        if let Some(at) = phrases.iter().position(|p| *p == text.trim()) {
            ids[at].push(id);
        }
    }
    let mut out = gw::Words::new();
    for (phrase, mut ids) in phrases.iter().zip(ids) {
        ids.sort_unstable();
        let mut all: Vec<String> = vec![];
        for w in ids.into_iter().filter_map(&wording).map(|w| gw::plain(&unmarked(&w))) {
            if !w.is_empty() && w.chars().count() <= 80 && !all.contains(&w) {
                all.push(w);
            }
        }
        if !all.is_empty() {
            out.push((phrase.to_string(), all));
        }
    }
    out
}

/// The phrases' wordings in a language, from the installed game's own text tables (LuaScripts.xdf).
fn from_game(xdf: &Path, code: &str) -> Option<gw::Words> {
    let (en, target) = (gw::GameText::from_xdf(xdf, "en").ok()?, gw::GameText::from_xdf(xdf, code).ok()?);
    Some(wordings(en.iter(), |id| target.get(id).map(str::to_string), &PHRASES))
}

fn load(code: &str) -> Option<Arc<Canon>> {
    let words = table().and_then(|t| gw::shipped_words(&t, code)).filter(|w| !w.is_empty()).or_else(|| {
        let log = PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join(r"AppData\LocalLow\Aniimo\Aniimo\Player.log");
        let pm = alogs_gamedata::gamedata::find_game_data(Some(&log))?;
        from_game(&gw::xdf_of(&pm)?, code)
    })?;
    // (aLogs' table holds the wordings as they were when it was made)
    let words: gw::Words = words.into_iter().map(|(english, all)| (unmarked(&english), all.iter().map(|w| unmarked(w)).collect())).collect();
    Canon::new(code, &words).map(Arc::new)
}

/// `text` (OCR read in the game's language) with the game's words put back into its English, without the marks no
/// one sees.
pub fn to_english(text: &str) -> String {
    static HELD: Mutex<Option<(String, Option<Arc<Canon>>)>> = Mutex::new(None);
    let text = unmarked(text);
    let code = crate::lang::game_code();
    if code == "en" {
        return text;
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
        Some(c) => c.apply(&text),
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// A phrase's texts are found by the game's English and its wordings taken, with marks no one sees in either:
    /// the word joiner in the English (as "CP:" has one since the game's build 4238634), the zero-width space, the
    /// soft hyphen and the byte-order mark in the wordings. A text read off the screen then goes back into English.
    #[test]
    fn the_games_wordings_are_found_through_marks_no_one_sees() {
        let english = [(7u32, "Victory\u{2060} Conditions"), (9, "Victory Conditions"), (3, "Escape\u{200B} Condition "), (5, "\u{FEFF}Victory"), (6, "Victory lap"), (8, "Escape")];
        let russian: HashMap<u32, &str> =
            [(7, "Условия\u{2060} победы"), (9, "Условия победы"), (3, "<color=#fff>Условие\u{00AD} побега</color>"), (5, "Победа\u{FEFF}"), (6, "Круг почёта"), (8, "Побег")].into_iter().collect();
        let words = wordings(english.iter().copied(), |id| russian.get(&id).map(|w| w.to_string()), &PHRASES);
        let want = |english: &str, wording: &str| (english.to_string(), vec![wording.to_string()]);
        assert_eq!(words, vec![want("Victory Conditions", "Условия победы"), want("Escape Condition", "Условие побега"), want("Victory", "Победа")]);
        assert!(words.iter().all(|(english, all)| !english.contains(crate::lang::UNSEEN) && all.iter().all(|w| !w.contains(crate::lang::UNSEEN))));
        // a phrase the game has no text for is left out; one whose wording is empty too
        let none = wordings([(1u32, "Victory")].into_iter(), |_| Some("\u{200B}".to_string()), &PHRASES);
        assert!(none.is_empty());
        // what the HUD's title reads as, with a mark of its own, is the English again
        let canon = Canon::new("ru_RU", &words).expect("Russian is one of the game's languages");
        let read = unmarked("Условия\u{2060} победы");
        assert!(canon.apply(&read).to_lowercase().contains("victory"), "{}", canon.apply(&read));
    }

    /// By hand, with a copy of the game's tables (`ALOGS_SANCTUM_TABLES`: a pmdata.bin with LuaScripts.xdf four
    /// folders up, as the install has them): in each of the game's other languages the helper's own lookup gives the
    /// wordings alogs-gamedata's gives for the three phrases, but for the marks no one sees, and none of its own
    /// holds one. Told: the wordings, and which of the shared crate's held a mark.
    #[test]
    #[ignore]
    fn the_lookup_gives_the_shared_crates_wordings_of_the_installed_game() {
        let Ok(tables) = std::env::var("ALOGS_SANCTUM_TABLES") else { return };
        let xdf = gw::xdf_of(Path::new(&tables)).expect("LuaScripts.xdf four folders up");
        let phrases: Vec<String> = PHRASES.iter().map(|p| p.to_string()).collect();
        let mut marked = vec![];
        for (code, _) in crate::lang::LANGUAGES.iter().filter(|l| l.0 != "en") {
            let own = from_game(&xdf, code).unwrap_or_else(|| panic!("{code}: no text"));
            let shared: gw::Words = gw::words_from_game(&xdf, code, &phrases).unwrap().into_iter().filter(|w| PHRASES.contains(&w.0.as_str())).collect();
            marked.extend(shared.iter().flat_map(|w| &w.1).filter(|w| w.contains(crate::lang::UNSEEN)).map(|w| format!("{code}: {}", w.escape_unicode())));
            let unmarked_shared: gw::Words = shared
                .iter()
                .map(|(english, all)| {
                    let mut out: Vec<String> = vec![];
                    all.iter().map(|w| unmarked(w)).for_each(|w| if !out.contains(&w) { out.push(w) });
                    (english.clone(), out)
                })
                .collect();
            assert_eq!(own, unmarked_shared, "{code}");
            assert_eq!(own.len(), PHRASES.len(), "{code}: a wording of each phrase");
            assert!(own.iter().all(|w| !w.1.is_empty() && w.1.iter().all(|x| !x.contains(crate::lang::UNSEEN))), "{code}");
            assert!(Canon::new(code, &own).is_some_and(|c| !c.is_empty()), "{code}");
            println!("  {code}: {}", own.iter().map(|w| format!("{} = {}", w.0, w.1.join(" | "))).collect::<Vec<_>>().join("; "));
        }
        println!("wordings of the shared crate's that held a mark no one sees: {}: {:?}", marked.len(), marked);
    }
}
