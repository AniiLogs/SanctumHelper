//! The app's and the game's languages: translations of the app's text, the game's own wording of its terms (to read
//! the party screen and to show difficulties as the game names them), and the game's language setting. Port of
//! `Lang.cs`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

/// The game's languages, in the order of its language setting (0 = zh_CN ...), with their own names.
pub const LANGUAGES: [(&str, &str); 13] = [
    ("zh_CN", "简体中文"), ("zh_TW", "繁體中文"), ("en", "English"), ("ko_KR", "한국어"), ("ja_JP", "日本語"),
    ("vi_VN", "Tiếng Việt"), ("ru_RU", "Русский"), ("de_DE", "Deutsch"), ("fr_FR", "Français"), ("es_ES", "Español"),
    ("pt_PT", "Português"), ("id_ID", "Bahasa Indonesia"), ("th_TH", "ไทย"),
];

#[derive(Default)]
struct State {
    code: String,
    game_code: String,
    detected: Option<String>,
    map: HashMap<String, String>,
    terms: HashMap<String, HashMap<String, Vec<String>>>,
    root: PathBuf,
}

fn state() -> &'static RwLock<State> {
    static S: OnceLock<RwLock<State>> = OnceLock::new();
    S.get_or_init(|| RwLock::new(State { code: "en".into(), game_code: "en".into(), ..Default::default() }))
}

fn known(code: &str) -> bool {
    LANGUAGES.iter().any(|l| l.0 == code)
}

/// The marks in a text that no one sees: the zero-width space, non-joiner and joiner, the word joiner, the byte-order
/// mark and the soft hyphen. The game puts them into its texts (since its build 4238634 into about 2,600 English ones:
/// "CP:" is "CP", a word joiner, ":"), and what is read off the screen has none of them.
pub const UNSEEN: [char; 6] = ['\u{200B}', '\u{200C}', '\u{200D}', '\u{2060}', '\u{FEFF}', '\u{00AD}'];

/// A text without the marks no one sees (`UNSEEN`). Every text of the game is taken in so (its terms, the names of
/// its chests and places, its wordings of what is read by OCR), and so is every text read off the screen: what is
/// compared, kept or drawn never holds one.
pub fn unmarked(text: &str) -> String {
    text.replace(UNSEEN, "")
}

/// The game's terms as they are used: each wording without the marks no one sees, and none twice.
fn unmarked_terms(terms: HashMap<String, HashMap<String, Vec<String>>>) -> HashMap<String, HashMap<String, Vec<String>>> {
    let wordings = |all: Vec<String>| {
        let mut out: Vec<String> = vec![];
        for w in all.iter().map(|w| unmarked(w)) {
            if !out.contains(&w) {
                out.push(w);
            }
        }
        out
    };
    terms.into_iter().map(|(code, by)| (code, by.into_iter().map(|(term, all)| (term, wordings(all))).collect())).collect()
}

/// Picks the languages. Game: the setting, or with "Auto" the game's own setting, then English (never Windows'
/// language). App: the setting, or with "Auto" the game's language (hosted in aLogs: aLogs sets it, sanctum.rs share_language).
pub fn init(assets: &Path, app_setting: &str, game_setting: &str) {
    {
        let mut s = state().write().unwrap();
        s.root = assets.join("lang");
        match std::fs::read_to_string(s.root.join("game_terms.json")).map_err(|e| e.to_string()).and_then(|t| {
            let v: serde_json::Value = serde_json::from_str(&t).map_err(|e| e.to_string())?;
            serde_json::from_value::<HashMap<String, HashMap<String, Vec<String>>>>(v["terms"].clone()).map_err(|e| e.to_string())
        }) {
            Ok(t) => s.terms = unmarked_terms(t),
            Err(e) => crate::log::write(&format!("game terms: {e}")),
        }
    }
    apply(app_setting, game_setting);
}

pub fn apply(app_setting: &str, game_setting: &str) {
    let detected = read_game_language();
    let mut s = state().write().unwrap();
    s.game_code = if game_setting != "Auto" && known(game_setting) {
        game_setting.to_string()
    } else {
        // (never Windows' own language: the owner's call, 8 Dec 2026; aLogs' docs/languages.md)
        detected.clone().unwrap_or_else(|| "en".into())
    };
    s.detected = detected;
    s.code = if app_setting != "Auto" && known(app_setting) { app_setting.to_string() } else { s.game_code.clone() };
    s.map.clear();
    let file = s.root.join(format!("{}.json", s.code));
    if s.code != "en" && file.exists() {
        match std::fs::read_to_string(&file).map_err(|e| e.to_string()).and_then(|t| serde_json::from_str::<HashMap<String, String>>(&t).map_err(|e| e.to_string())) {
            Ok(m) => s.map = m,
            Err(e) => crate::log::write(&format!("language {}: {e}", s.code)),
        }
    }
    // the texts aLogs' port added, until Sanctum Helper's own files have them (its translations win)
    for (en, text) in added(&s.code) {
        s.map.entry(en).or_insert(text);
    }
}

/// Translations of the texts aLogs' port of Sanctum Helper shows that Sanctum Helper's own lang files don't have yet
/// (crates/alogs-sanctum/lang/<code>.json, the same English-keyed form, built in). Sanctum Helper's author is told
/// which; once its files have them, they can go from here.
fn added(code: &str) -> HashMap<String, String> {
    let json = match code {
        "zh_CN" => include_str!("../lang/zh_CN.json"),
        "zh_TW" => include_str!("../lang/zh_TW.json"),
        "ko_KR" => include_str!("../lang/ko_KR.json"),
        "ja_JP" => include_str!("../lang/ja_JP.json"),
        "vi_VN" => include_str!("../lang/vi_VN.json"),
        "ru_RU" => include_str!("../lang/ru_RU.json"),
        "de_DE" => include_str!("../lang/de_DE.json"),
        "fr_FR" => include_str!("../lang/fr_FR.json"),
        "es_ES" => include_str!("../lang/es_ES.json"),
        "pt_PT" => include_str!("../lang/pt_PT.json"),
        "id_ID" => include_str!("../lang/id_ID.json"),
        "th_TH" => include_str!("../lang/th_TH.json"),
        _ => return HashMap::new(),
    };
    serde_json::from_str(json).unwrap_or_default()
}

pub fn code() -> String {
    state().read().unwrap().code.clone()
}

/// The language the game shows its text in (for reading the party screen).
pub fn game_code() -> String {
    state().read().unwrap().game_code.clone()
}

/// The language the game shows according to its own settings (None: not found).
pub fn detected_game_code() -> Option<String> {
    state().read().unwrap().detected.clone()
}

/// A language's own name ("Deutsch", "日本語").
pub fn name_of(code: &str) -> String {
    LANGUAGES.iter().find(|l| l.0 == code).map_or(code.to_string(), |l| l.1.to_string())
}

/// The text in the current language (the English text when there is no translation).
pub fn t(english: &str) -> String {
    state().read().unwrap().map.get(english).filter(|t| !t.is_empty()).cloned().unwrap_or_else(|| english.to_string())
}

/// A translated format string filled in ({0}, {1} ...).
pub fn f(english: &str, args: &[&dyn std::fmt::Display]) -> String {
    let mut s = t(english);
    for (i, a) in args.iter().enumerate() {
        s = s.replace(&format!("{{{i}}}"), &a.to_string());
    }
    s
}

/// A game term (Normal, Hard, Nightmare, Chaos, EggBoat, ...) in the game's wording for the current language.
pub fn term(key: &str, fallback: Option<&str>) -> String {
    let s = state().read().unwrap();
    s.terms.get(&s.code).and_then(|t| t.get(key)).and_then(|v| v.first()).cloned().unwrap_or_else(|| fallback.unwrap_or(key).to_string())
}

/// A game term as the game shows it in its own language (the game's setting, else what the game itself is set to):
/// for naming something on the game's own screens, whatever language the app shows.
pub fn game_term(key: &str, fallback: &str) -> String {
    let s = state().read().unwrap();
    s.terms.get(&s.game_code).and_then(|t| t.get(key)).and_then(|v| v.first()).cloned().unwrap_or_else(|| fallback.to_string())
}

/// A difficulty's name as the game shows it.
pub fn difficulty(d: Option<&str>) -> String {
    d.map_or_else(|| t("Unknown"), |d| term(d, Some(d)))
}

/// Every wording of a term in a language, for reading it off the screen.
pub fn variants(lang: &str, key: &str) -> Vec<String> {
    state().read().unwrap().terms.get(lang).and_then(|t| t.get(key)).cloned().unwrap_or_default()
}

/// Sets the game terms directly (tests): taken in as the ones of game_terms.json are.
pub fn set_terms(terms: HashMap<String, HashMap<String, Vec<String>>>) {
    state().write().unwrap().terms = unmarked_terms(terms);
}

/// The game's language setting as it is right now (a game code: "ja_JP"), from its saved preferences in the registry:
/// the one read aLogs has for it (alogs-gamedata `gamewords::game_language`, through alogs-i18n), the same as the
/// meter's and the app's. None when it isn't there. Never Windows' own language.
pub fn read_game_language() -> Option<String> {
    alogs_gamedata::gamewords::game_language()
}

/// The game language for a culture name such as "de-DE" or "zh-Hant-TW".
pub fn from_culture(name: &str) -> Option<String> {
    if name.starts_with("zh") {
        let trad = name.contains("Hant") || name.ends_with("TW") || name.ends_with("HK") || name.ends_with("MO");
        return Some(if trad { "zh_TW" } else { "zh_CN" }.into());
    }
    let two = name.split('-').next().unwrap_or("").to_lowercase();
    LANGUAGES.iter().map(|l| l.0).find(|c| c.starts_with(&format!("{two}_")) || *c == two).map(str::to_string)
}

/// Windows OCR language tag for a game language (None: Windows has no OCR for it, e.g. Thai).
pub fn ocr_tag(code: &str) -> Option<&'static str> {
    Some(match code {
        "zh_CN" => "zh-Hans-CN",
        "zh_TW" => "zh-Hant-TW",
        "ko_KR" => "ko",
        "ja_JP" => "ja",
        "ru_RU" => "ru",
        "de_DE" => "de-DE",
        "fr_FR" => "fr-FR",
        "es_ES" => "es-ES",
        "pt_PT" => "pt-PT",
        "vi_VN" => "vi",
        "id_ID" => "id",
        "en" => "en-US",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The port's added texts: every language has every one, with the English's placeholders, none empty.
    #[test]
    fn added_texts_are_complete() {
        let de = added("de_DE");
        assert!(de.len() >= 30, "{}", de.len());
        let marks = |s: &str| {
            let mut m: Vec<String> = regex::Regex::new(r"\{\d+\}").unwrap().find_iter(s).map(|x| x.as_str().to_string()).collect();
            m.sort();
            m
        };
        for (code, _) in LANGUAGES.iter().filter(|l| l.0 != "en") {
            let got = added(code);
            assert_eq!(got.len(), de.len(), "{code}");
            for (en, text) in &got {
                assert!(de.contains_key(en), "{code}: {en} isn't in de_DE");
                assert!(!text.trim().is_empty(), "{code}: {en} is empty");
                assert_eq!(marks(text), marks(en), "{code}: {en}");
                assert!(!text.contains('\u{200B}'), "{code}: {en} has a zero-width space");
            }
        }
        assert!(added("en").is_empty());
    }

    /// The marks no one sees go, each of the six, and nothing else does; the game's terms are taken in without them,
    /// two wordings that differ only by one of them being one.
    #[test]
    fn the_marks_no_one_sees_are_taken_out() {
        assert_eq!(unmarked("CP\u{2060}:"), "CP:");
        for mark in UNSEEN {
            assert_eq!(unmarked(&format!("Vic{mark}tory {mark}Conditions{mark}")), "Victory Conditions", "U+{:04X}", mark as u32);
        }
        assert_eq!(UNSEEN.map(|c| c as u32), [0x200B, 0x200C, 0x200D, 0x2060, 0xFEFF, 0x00AD]);
        // spaces that show, hyphens and accents stay
        for kept in ["Opération\u{00A0}: Chasse aux œufs", "Thử Thách Có Thời Hạn", "Limited-Time Challenge", "การท้าทายจํากัดเวลา", "「カオス」"] {
            assert_eq!(unmarked(kept), kept);
        }
        let terms: HashMap<String, HashMap<String, Vec<String>>> = [(
            "th_TH".to_string(),
            [("EggHeist".to_string(), vec!["ขโมย\u{200B}ไข่".to_string(), "ขโมยไข่".to_string(), "คว้า\u{2060}ไข่".to_string()])].into_iter().collect(),
        )]
        .into_iter()
        .collect();
        let taken = unmarked_terms(terms);
        assert_eq!(taken["th_TH"]["EggHeist"], ["ขโมยไข่", "คว้าไข่"]);
    }
}
