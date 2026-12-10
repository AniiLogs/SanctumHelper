//! The game's own words in each of its 13 languages, so its screens are read whatever language it shows.
//!
//! The meter's readers match English: "Battle Data", "Rank Info", "Total Damage Dealt", "Lv.60 Young Omega Sherro".
//! With the game in another language, every text the OCR reads (but a player's name) is first put back into the
//! game's English (`Canon::apply`): each of the game's phrases the readers look for is found in its localized form
//! (fuzzily, per script) and replaced by its English, numbers grouped the English way, full-width forms made plain.
//! The readers then work as they do in English. With the game in English nothing changes (no `Canon` is active).
//!
//! The words come from the player's installed game (`words_from_game`: the game's text tables in LuaScripts.xdf,
//! `Data/I18N/Compress_<lang>.bin` + `NewTextMap_<lang>.json`): every text id whose English is one of `PHRASES` (or
//! of a family in `FAMILIES`, or a name the meter knows: bosses, Aniimo, gizmos) gives that id's text in the
//! player's language. So a game update's new wording follows by itself. A table built the same way from the game
//! files ships with aLogs (`res/game_words.json`, `cargo xtask game-words`) for when the install can't be read.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, RwLock};
use unicode_normalization::UnicodeNormalization;

/// How a language is written: what the matching allows for (word boundaries, spaces, OCR errors).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Script {
    Latin,
    Cyrillic,
    /// Chinese and Japanese: no spaces between words.
    Cjk,
    Hangul,
    Thai,
}

/// One of the game's languages.
#[derive(Debug)]
pub struct Lang {
    /// The game's code (its setting's order, `Compress_<code>.bin`).
    pub code: &'static str,
    /// The site's code.
    pub site: &'static str,
    /// The language's own name.
    pub name: &'static str,
    /// The English name (logs).
    pub english: &'static str,
    /// Windows OCR's language for it (its feature-on-demand tag, `Language.OCR~~~<tag>~0.0.1.0`), or None when
    /// Windows has no OCR for it (Vietnamese, Indonesian, Thai: English OCR is used, see `ocr_language`).
    pub ocr: Option<&'static str>,
    pub script: Script,
}

/// The game's languages, in the order of its language setting (0 = zh_CN ...).
pub const LANGS: [Lang; 13] = [
    Lang { code: "zh_CN", site: "zh-CN", name: "简体中文", english: "Simplified Chinese", ocr: Some("zh-CN"), script: Script::Cjk },
    Lang { code: "zh_TW", site: "zh-TW", name: "繁體中文", english: "Traditional Chinese", ocr: Some("zh-TW"), script: Script::Cjk },
    Lang { code: "en", site: "en", name: "English", english: "English", ocr: Some("en-US"), script: Script::Latin },
    Lang { code: "ko_KR", site: "ko", name: "한국어", english: "Korean", ocr: Some("ko-KR"), script: Script::Hangul },
    Lang { code: "ja_JP", site: "ja", name: "日本語", english: "Japanese", ocr: Some("ja-JP"), script: Script::Cjk },
    Lang { code: "vi_VN", site: "vi-VN", name: "Tiếng Việt", english: "Vietnamese", ocr: None, script: Script::Latin },
    Lang { code: "ru_RU", site: "ru-RU", name: "Русский", english: "Russian", ocr: Some("ru-RU"), script: Script::Cyrillic },
    Lang { code: "de_DE", site: "de-DE", name: "Deutsch", english: "German", ocr: Some("de-DE"), script: Script::Latin },
    Lang { code: "fr_FR", site: "fr-FR", name: "Français", english: "French", ocr: Some("fr-FR"), script: Script::Latin },
    Lang { code: "es_ES", site: "es-ES", name: "Español", english: "Spanish", ocr: Some("es-ES"), script: Script::Latin },
    Lang { code: "pt_PT", site: "pt-PT", name: "Português", english: "Portuguese", ocr: Some("pt-PT"), script: Script::Latin },
    Lang { code: "id_ID", site: "id-ID", name: "Bahasa Indonesia", english: "Indonesian", ocr: None, script: Script::Latin },
    Lang { code: "th_TH", site: "th-TH", name: "ไทย", english: "Thai", ocr: None, script: Script::Thai },
];

/// A language by its game code (also "ja"/"ko", the game's older files, and site codes such as "ja" or "zh-CN").
pub fn lang(code: &str) -> Option<&'static Lang> {
    let c = code.trim();
    LANGS.iter().find(|l| l.code.eq_ignore_ascii_case(c) || l.site.eq_ignore_ascii_case(c)).or_else(|| match c.to_ascii_lowercase().as_str() {
        "ja" => lang("ja_JP"),
        "ko" => lang("ko_KR"),
        _ => None,
    })
}

/// The OCR language the meter asks its helpers for (ALOGS_OCR_LANG): the game language's own when Windows can have
/// OCR for it, "th-TH" for Thai (no Windows OCR: the helper reads it with aLogs' own Thai model), else English
/// (Vietnamese and Indonesian are Latin letters, which English OCR reads, Vietnamese without its marks). Where
/// Windows' pack for the language isn't installed, the helper reads the screens with aLogs' own model for it
/// (app/ocr-helper `screen_model`: Chinese, Japanese, Korean, Russian, Thai) and English OCR for numbers.
pub fn ocr_language(code: &str) -> &'static str {
    match lang(code) {
        Some(l) if l.code == "th_TH" => "th-TH",
        Some(l) => l.ocr.unwrap_or("en-US"),
        None => "en-US",
    }
}

/// How well a game language's screens can be read: (all of it, the reason when not).
pub fn readable(code: &str) -> (bool, Option<&'static str>) {
    match lang(code).map(|l| l.code) {
        Some("th_TH") => (true, Some("Windows has no OCR for Thai: aLogs' own Thai model reads it")),
        Some("vi_VN") => (true, Some("Windows has no OCR for Vietnamese: English OCR reads it without its accents")),
        Some("id_ID") => (true, Some("Windows has no OCR for Indonesian: English OCR reads it")),
        _ => (true, None),
    }
}

/// Does a Windows OCR language tag (as the engine gives it: "ja", "zh-Hans-CN", "en-US") read `want` (a tag as in
/// `Lang::ocr`)? Same language, and for Chinese the same script (Simplified: zh-CN/zh-Hans, Traditional:
/// zh-TW/zh-HK/zh-Hant).
pub fn same_ocr_language(have: &str, want: &str) -> bool {
    let parts = |t: &str| t.to_ascii_lowercase().split(['-', '_']).map(str::to_string).collect::<Vec<_>>();
    let (a, b) = (parts(have), parts(want));
    if a.first().is_none_or(|x| x.is_empty()) || a.first() != b.first() {
        return false;
    }
    if a[0] != "zh" {
        return true;
    }
    let trad = |p: &[String]| p.iter().any(|x| matches!(x.as_str(), "hant" | "tw" | "hk" | "mo"));
    trad(&a) == trad(&b)
}

/// The game's language setting now, as a game code: the one registry read aLogs has for it,
/// `alogs_i18n::game_language` (HKCU\Software\Aniimo\Aniimo, the `*_language_h*` value; the app's language follows
/// the same read). `ALOGS_GAME_LANG` (a game or site code) takes its place, for tests. None: not found (the game
/// never ran on this Windows user). Never Windows' own language.
pub fn game_language() -> Option<String> {
    if let Ok(v) = std::env::var("ALOGS_GAME_LANG")
        && let Some(l) = lang(&v)
    {
        return Some(l.code.to_string());
    }
    alogs_i18n::game_language().and_then(lang).map(|l| l.code.to_string())
}

/// The game's English phrases the meter and Sanctum Helper look for on its screens, exactly as the game's English
/// text has them (each was checked against the game's text, build 4157649). `{0}`, `%s` and `%d` are the game's
/// own placeholders: those phrases are templates whose number is carried over. The order is the priority when one
/// localized wording stands for two phrases.
pub const PHRASES: &[&str] = &[
    // screen titles and the words that spot a screen (screens.rs screen_spotted, party_up, rank_line)
    "Battle Data", "View Battle Data", "Holo-Battle Interlink", "Rank Info", "Training Details", "Start Training",
    "Catch Countdown", "Challenge Stats", "Challenge Complete", "Challenge Complete!", "Challenge Score",
    "Challenge Completion Time", "Score:", "Time", "Battle time {0}", "Tap anywhere to continue", "Press anywhere to close",
    "Party", "Profile", "Environment",
    // the Interlink battle prep's slot label (party.rs prep_screen)
    "Holo-Battle Interlink - Left", "Holo-Battle Interlink - Center", "Holo-Battle Interlink - Right", "Left", "Center", "Right",
    // Egg Heist (egg.rs, eggheist.rs, party.rs; Sanctum Helper's party line)
    "Adventure Successful", "Adventure Failed", "Loot This Match", "Rank Points", "Egg Heist", "Operation: Egg Heist",
    "Operation: Egg Heist Team Mode", "Rookie Egg Hunter", "Rising Egg Scout", "Pro Egg Snatcher", "Elite Egg Seeker",
    "Expert Egg Raider", "Egg Heist Master", "Egg Emperor",
    // the result screen's highlights and banner (results_parse.rs RESULT_STATS, LAST_STRIKE; results.rs)
    "Total Damage Dealt", "Total BREAK Damage", "Targets Defeated", "Most Healing", "Most Damage Taken", "Most Hits Taken",
    "Most Support Provided", "Best Strike Damage", "Dealt the Last Strike", "New Best Record", "Best Record",
    "The team leader has ended the challenge.",
    // Battle Data's cards (results_parse.rs parse_battle_data)
    "Average DPS", "BREAK Value", "Damage Taken", "Heal Amount", "Healing Done", "BREAK",
    // Holo-Battle Sim (sim.rs, sim_tour.rs, sim_details.rs)
    "Victory", "Defeat", "End Holo-Battle Sim", "Holo-Battle Sim", "Gizmo", "Uncommon", "Core", "Final",
    // Sanctum Helper (its "Victory Conditions" panel; Egg Heist's own is "Escape Condition")
    "Victory Conditions", "Escape Condition",
    // buttons
    "View", "Close", "Next", "Confirm", "Reset", "All",
    // levels and CP (boss titles "Lv.60 ...", cards "Lv.70 ...", Party cards "CP 1990"). The EXP card's "Level 64" is
    // the game's "Level %d", which several languages write as they write "Lv. {0}" (Chinese "64级", German "Level 64"):
    // every level reads "Lv. 64" in them, and the EXP card takes that (screens.rs exp_level_line)
    "Lv. {0}", "Lv.%s", "Level %d", "Level {0}", "CP:", "Sparkling",
    // difficulties (Egg Heist's and the Sim's, last: short words)
    "Chaos", "Nightmare", "Expert", "Hard", "Normal", "Easy", "Beginner", "Common", "Challenge", "Trial",
];

/// Phrases read as another: every level is "Lv. 60" (see `PHRASES`).
pub const ALIASES: [(&str, &str); 2] = [("Level %d", "Lv. {0}"), ("Level {0}", "Lv. {0}")];

/// Whole families of the game's English phrases the readers match, as regular expressions over every English text:
/// the Sim's stages ("Earth Training - Hard", "Trial of Fire - Challenge") and Egg Heist's modes.
pub const FAMILIES: &[&str] = &[
    r"^(?:[A-Z][a-z]+ Training|Training of [A-Z][a-z]+|Trial of [A-Z][a-z]+|Crucible of [A-Z][a-z]+)(?: - (?:Easy|Common|Normal|Hard|Challenge|Trial))?$",
    r"^Operation: Egg Heist(?: Team Mode)?(?: (?:-|·) [A-Z][a-z]+)?$",
];

/// One language's text from the game's text tables: text id -> text.
pub struct GameText {
    text: Vec<u8>,
    at: HashMap<u32, (usize, usize)>,
}

fn io(e: impl std::fmt::Display) -> String {
    e.to_string()
}

impl GameText {
    /// From LuaScripts.xdf (a zip): `Data/I18N/Compress_<lang>.bin` and its `NewTextMap_<lang>.json` (id ->
    /// [start, length] in it). `lang` is the game code; "ja_JP"/"ko_KR" fall back to the older "ja"/"ko" files.
    pub fn from_xdf(xdf: &Path, lang: &str) -> Result<GameText, String> {
        let file = std::fs::File::open(xdf).map_err(io)?;
        let mut z = zip::ZipArchive::new(file).map_err(io)?;
        let names: Vec<String> = (0..z.len()).filter_map(|i| z.by_index_raw(i).ok().map(|f| f.name().to_string())).collect();
        let find = |code: &str| names.iter().find(|n| n.to_lowercase().ends_with(&format!("i18n/compress_{}.bin", code.to_lowercase()))).cloned();
        let short = lang.split('_').next().unwrap_or(lang);
        let name = find(lang).or_else(|| find(short)).ok_or_else(|| format!("no text for {lang} in {}", xdf.display()))?;
        let read = |z: &mut zip::ZipArchive<std::fs::File>, n: &str| -> Result<Vec<u8>, String> {
            use std::io::Read;
            let mut f = z.by_name(n).map_err(io)?;
            let mut buf = Vec::new();
            f.read_to_end(&mut buf).map_err(io)?;
            Ok(buf)
        };
        let text = read(&mut z, &name)?;
        let cut = name.to_lowercase().rfind("compress_").unwrap_or(0);
        let (stem, code) = (&name[..cut], &name[cut + "compress_".len()..name.len() - ".bin".len()]);
        let map = read(&mut z, &format!("{stem}NewTextMap_{code}.json"))?;
        let j: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(&map).map_err(io)?;
        let mut at = HashMap::with_capacity(j.len());
        for (k, v) in j {
            let (Ok(id), Some(a)) = (k.parse::<i64>(), v.as_array()) else { continue };
            let (Some(s), Some(n)) = (a.first().and_then(|x| x.as_i64()), a.get(1).and_then(|x| x.as_i64())) else { continue };
            if s >= 0 && n >= 0 && (s + n) as usize <= text.len() {
                at.insert((id & 0xffff_ffff) as u32, (s as usize, n as usize));
            }
        }
        Ok(GameText { text, at })
    }

    /// From a dumped copy: a JSON object text id -> text (the game-data store's `text/<lang>.json`).
    pub fn from_dump(json: &Path) -> Result<GameText, String> {
        let j: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(&std::fs::read(json).map_err(io)?).map_err(io)?;
        let mut t = GameText { text: Vec::new(), at: HashMap::with_capacity(j.len()) };
        for (k, v) in j {
            let (Ok(id), Some(s)) = (k.parse::<i64>(), v.as_str()) else { continue };
            t.at.insert((id & 0xffff_ffff) as u32, (t.text.len(), s.len()));
            t.text.extend_from_slice(s.as_bytes());
        }
        Ok(t)
    }

    pub fn get(&self, id: u32) -> Option<&str> {
        let (s, n) = *self.at.get(&id)?;
        std::str::from_utf8(&self.text[s..s + n]).ok()
    }

    pub fn iter(&self) -> impl Iterator<Item = (u32, &str)> {
        self.at.keys().filter_map(|id| self.get(*id).map(|t| (*id, t)))
    }

    pub fn len(&self) -> usize {
        self.at.len()
    }

    pub fn is_empty(&self) -> bool {
        self.at.is_empty()
    }
}

/// English phrase -> its wordings in one language (all of them: one English text can have several ids, each
/// translated on its own), in the order the phrases were asked for.
pub type Words = Vec<(String, Vec<String>)>;

/// A game text as it shows: rich-text tags (`<style=...>`, `<color=...>`) out, zero-width spaces out, trimmed.
pub fn plain(s: &str) -> String {
    static TAG: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"</?[a-zA-Z][^>]{0,60}>").unwrap());
    TAG.replace_all(s, "").replace(['\u{200b}', '\u{feff}'], "").trim().to_string()
}

/// The wordings in `target` of `phrases` and of every English text matching one of `families`, found by text id
/// through `en`. Phrases first, in their order, then the families' phrases (sorted); a phrase without any id is left
/// out. With `en` and `target` the same language every phrase stands for itself.
pub fn build_words(en: &GameText, target: &GameText, phrases: &[String], families: &[&str]) -> Words {
    let wanted: HashSet<&str> = phrases.iter().map(String::as_str).collect();
    let fams: Vec<regex::Regex> = families.iter().filter_map(|f| regex::Regex::new(f).ok()).collect();
    let mut ids: HashMap<String, Vec<u32>> = HashMap::new();
    let mut family: std::collections::BTreeSet<String> = Default::default();
    for (id, s) in en.iter() {
        let t = s.trim();
        if wanted.contains(t) {
            ids.entry(t.to_string()).or_default().push(id);
        } else if !t.is_empty() && t.len() <= 80 && fams.iter().any(|f| f.is_match(t)) {
            ids.entry(t.to_string()).or_default().push(id);
            family.insert(t.to_string());
        }
    }
    let mut out = Words::new();
    let mut seen = HashSet::new();
    for p in phrases.iter().chain(family.iter()) {
        if !seen.insert(p.clone()) {
            continue;
        }
        let Some(list) = ids.get_mut(p) else { continue };
        list.sort_unstable();
        let mut vs: Vec<String> = Vec::new();
        for id in list.iter() {
            if let Some(v) = target.get(*id).map(plain).filter(|v| !v.is_empty() && v.chars().count() <= 80)
                && !vs.contains(&v)
            {
                vs.push(v);
            }
        }
        if !vs.is_empty() {
            out.push((p.clone(), vs));
        }
    }
    out
}

/// LuaScripts.xdf of the install whose game data (pmdata.bin, `gamedata::find_game_data`) is at `pm_path`.
pub fn xdf_of(pm_path: &Path) -> Option<PathBuf> {
    let up = (0..4).try_fold(pm_path.to_path_buf(), |p, _| p.parent().map(Path::to_path_buf))?;
    let x = up.join("LuaScripts.xdf");
    x.exists().then_some(x)
}

/// The phrases' wordings in `lang` read from the installed game's text tables (see `build_words`).
pub fn words_from_game(xdf: &Path, lang: &str, phrases: &[String]) -> Result<Words, String> {
    let en = GameText::from_xdf(xdf, "en")?;
    let target = if lang == "en" { GameText::from_xdf(xdf, "en")? } else { GameText::from_xdf(xdf, lang)? };
    Ok(build_words(&en, &target, phrases, FAMILIES))
}

fn fnv(parts: &[String]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for p in parts {
        for b in p.bytes().chain([0u8]) {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
    h
}

/// `words_from_game`, read again only when the game's text file, the language or the phrases changed: kept in
/// `cache` (a JSON file in the meter's data folder). Returns the words and whether they were read just now.
pub fn cached_words(cache: &Path, xdf: &Path, lang: &str, phrases: &[String]) -> Result<(Words, bool), String> {
    let m = std::fs::metadata(xdf).map_err(io)?;
    let mtime = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    let stamp = format!("v1:{lang}:{}:{mtime}:{:016x}", m.len(), fnv(phrases));
    if let Ok(t) = std::fs::read_to_string(cache)
        && let Ok(j) = serde_json::from_str::<serde_json::Value>(&t)
        && j["stamp"].as_str() == Some(stamp.as_str())
        && let Some(w) = words_of_json(&j["words"])
    {
        return Ok((w, false));
    }
    let w = words_from_game(xdf, lang, phrases)?;
    let j = serde_json::json!({"stamp": stamp, "lang": lang, "words": words_json(&w)});
    let _ = std::fs::write(cache, serde_json::to_string(&j).unwrap_or_default());
    Ok((w, true))
}

/// Words as JSON: `[[english, [wording, ...]], ...]` (the order is kept: it is the priority).
pub fn words_json(w: &Words) -> serde_json::Value {
    serde_json::Value::Array(w.iter().map(|(e, v)| serde_json::json!([e, v])).collect())
}

pub fn words_of_json(j: &serde_json::Value) -> Option<Words> {
    j.as_array()?
        .iter()
        .map(|p| Some((p.get(0)?.as_str()?.to_string(), p.get(1)?.as_array()?.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())))
        .collect()
}

/// The shipped table (`res/game_words.json`, `cargo xtask game-words`): `{"build", "langs": {code: words}}`.
pub fn shipped_words(table: &Path, lang: &str) -> Option<Words> {
    let j: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(table).ok()?).ok()?;
    words_of_json(&j["langs"][lang])
}

/// The phrases the meter asks for: `PHRASES`, then `names` (bosses, Aniimo, gizmos, Training Styles: the game's
/// English names the readers match), without repeats.
pub fn phrases_with(names: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    PHRASES.iter().map(|s| s.to_string()).chain(names.iter().map(|s| s.trim().to_string())).filter(|s| !s.is_empty() && seen.insert(s.clone())).collect()
}

// ---------------------------------------------------------------------------------------------------------------
// Putting a text read in the game's language back into its English

/// One character of a text as matched: folded (`fold_char`), with where it came from in the text.
#[derive(Clone, Copy)]
struct Ch {
    c: char,
    start: usize,
    end: usize,
    /// A word starts here / ends here (Latin and Cyrillic: the match must sit on word bounds).
    ws: bool,
    we: bool,
    /// Which part of the text it is in: OCR lines joined by " / " (and "|") are parts no match spans.
    seg: u16,
}

/// Full-width forms (Ｌｖ．６０, ：) and the ideographic space as plain ASCII; the rest as it is.
pub fn narrow(c: char) -> char {
    match c {
        '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xff01 + 0x21).unwrap_or(c),
        '\u{3000}' | '\u{00a0}' | '\u{202f}' | '\u{2009}' => ' ',
        '\u{2236}' => ':',
        _ => c,
    }
}

fn thai(c: char) -> bool {
    ('\u{0e00}'..='\u{0e7f}').contains(&c)
}

/// A character for matching: lower case, accents off (Latin, Greek, Cyrillic, Vietnamese), full-width forms plain;
/// None for spaces, punctuation and symbols (OCR adds and drops those freely).
fn fold_char(c: char) -> Option<char> {
    let c = narrow(c);
    if c == 'đ' || c == 'Đ' {
        return Some('d');
    }
    if !(c.is_alphanumeric() || thai(c)) || c == '\u{200b}' {
        return None;
    }
    let base = if (c as u32) < 0x0500 || ('\u{1e00}'..='\u{1eff}').contains(&c) { c.nfd().next().unwrap_or(c) } else { c };
    base.to_lowercase().next()
}

fn is_word_char(c: char) -> bool {
    let c = narrow(c);
    c.is_alphanumeric() || thai(c) || c == '\''
}

fn fold_text(s: &str) -> Vec<Ch> {
    let chars: Vec<(usize, char)> = s.char_indices().collect();
    let mut out: Vec<Ch> = Vec::new();
    let mut seg: u16 = 0;
    for (i, &(at, c)) in chars.iter().enumerate() {
        if matches!(c, '/' | '|' | '\n') {
            seg = seg.saturating_add(1);
        }
        let Some(f) = fold_char(c) else { continue };
        let ws = i == 0 || !is_word_char(chars[i - 1].1);
        let we = i + 1 == chars.len() || !is_word_char(chars[i + 1].1);
        // a letter split in two by the fold (rare) is one Ch
        out.push(Ch { c: f, start: at, end: at + c.len_utf8(), ws, we, seg });
    }
    out
}

fn fold_str(s: &str) -> Vec<char> {
    s.chars().filter_map(fold_char).collect()
}

static PLACEHOLDER: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"\{\d\}|%[sd]").unwrap());

/// One wording of a phrase, as matched.
struct Item {
    /// The English it stands for (a template's with its placeholder).
    en: String,
    /// The wording folded; a template's: the part before its placeholder.
    pre: Vec<char>,
    /// A template's part after its placeholder (empty for a plain phrase).
    post: Vec<char>,
    template: bool,
    /// Errors allowed in a fuzzy match (0: exact only).
    k: usize,
    /// Its rank in the phrase list (lower first, when two wordings cover the same text).
    rank: usize,
    /// The wording is the English itself (folded).
    english: bool,
}

/// How a language groups thousands.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Grouping {
    /// 1,359,195 (English, Chinese, Japanese, Korean, Thai): left as read.
    Comma,
    /// 1.359.195 (German, Vietnamese, Indonesian, Portuguese) or 1 359 195 (French, Russian, Spanish): made 1359195.
    DotOrSpace,
}

/// Puts text read in one of the game's languages back into the game's English. See the module's notes.
pub struct Canon {
    pub lang: &'static Lang,
    items: Vec<Item>,
    grouping: Grouping,
}

fn fuzzy_k(script: Script, m: usize) -> usize {
    match script {
        Script::Latin | Script::Cyrillic if m >= 5 => m / 5,
        Script::Cjk | Script::Hangul if m >= 4 => m / 4,
        Script::Thai if m >= 6 => m / 6,
        _ => 0,
    }
}

impl Canon {
    /// For `lang` (a game code) from its words. None for English (nothing to put back) or an unknown language.
    pub fn new(lang: &str, words: &Words) -> Option<Canon> {
        let l = self::lang(lang).filter(|l| l.code != "en")?;
        let mut items = Vec::new();
        for (rank, (en, wordings)) in words.iter().enumerate() {
            let en = ALIASES.iter().find(|a| a.0 == en).map_or_else(|| en.clone(), |a| a.1.to_string());
            let en = &en;
            let en_template = PLACEHOLDER.is_match(en);
            for w in wordings {
                let w = plain(w);
                let ph: Vec<regex::Match> = PLACEHOLDER.find_iter(&w).collect();
                if en_template != !ph.is_empty() || ph.len() > 1 {
                    continue; // a template must keep its one number in both languages
                }
                let (pre, post) = match ph.first() {
                    Some(m) => (fold_str(&w[..m.start()]), fold_str(&w[m.end()..])),
                    None => (fold_str(&w), vec![]),
                };
                if pre.is_empty() && post.is_empty() {
                    continue;
                }
                let k = if en_template { 0 } else { fuzzy_k(l.script, pre.len()) };
                items.push(Item { en: en.clone(), pre, post, template: en_template, k, rank, english: false });
            }
        }
        // a wording that is also the English of another phrase stands for that phrase ("Level {0}" in German is
        // both "Level {0}" and "Lv. {0}": it stays "Level")
        let english: HashMap<(Vec<char>, Vec<char>), usize> = words
            .iter()
            .enumerate()
            .map(|(rank, (en, _))| {
                let (pre, post) = match PLACEHOLDER.find(en) {
                    Some(m) => (fold_str(&en[..m.start()]), fold_str(&en[m.end()..])),
                    None => (fold_str(en), vec![]),
                };
                ((pre, post), rank)
            })
            .collect();
        for it in items.iter_mut() {
            if let Some(&r) = english.get(&(it.pre.clone(), it.post.clone())) {
                it.rank = it.rank.min(r);
                it.en = ALIASES.iter().find(|a| a.0 == words[r].0).map_or_else(|| words[r].0.clone(), |a| a.1.to_string());
            }
        }
        for it in items.iter_mut() {
            let (pre, post) = match PLACEHOLDER.find(&it.en) {
                Some(m) => (fold_str(&it.en[..m.start()]), fold_str(&it.en[m.end()..])),
                None => (fold_str(&it.en), vec![]),
            };
            it.english = pre == it.pre && post == it.post;
        }
        let grouping = match l.code {
            "de_DE" | "vi_VN" | "id_ID" | "pt_PT" | "es_ES" | "fr_FR" | "ru_RU" => Grouping::DotOrSpace,
            _ => Grouping::Comma,
        };
        Some(Canon { lang: l, items, grouping })
    }

    /// How many wordings it knows.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    fn bounded(&self) -> bool {
        matches!(self.lang.script, Script::Latin | Script::Cyrillic)
    }

    /// `text` with every phrase found in the game's language replaced by its English (a template's number carried
    /// over), full-width forms made plain, and thousands grouped as in English.
    pub fn apply(&self, text: &str) -> String {
        if text.trim().is_empty() {
            return text.to_string();
        }
        let mut src: String = text.chars().map(narrow).collect();
        if self.lang.script == Script::Cjk {
            src = close_up(&src);
        }
        let f = fold_text(&src);
        if f.is_empty() {
            return regroup(&src, self.grouping);
        }
        let present: HashSet<char> = f.iter().map(|c| c.c).collect();
        // candidates: (item, first Ch, end Ch, errors, the number of a template)
        let mut found: Vec<(usize, usize, usize, usize, Option<String>)> = Vec::new();
        for (ii, it) in self.items.iter().enumerate() {
            if it.template {
                for (s, e, value) in self.find_template(it, &f, &src) {
                    found.push((ii, s, e, 0, Some(value)));
                }
                continue;
            }
            let m = it.pre.len();
            let have = it.pre.iter().filter(|c| present.contains(c)).count();
            if have + it.k < m {
                continue;
            }
            for (s, e, err) in find(&it.pre, &f, it.k) {
                if self.bounded() && !(f[s].ws && f[e - 1].we) {
                    continue;
                }
                // within one line, and a fuzzy match takes no digit at its ends that its wording hasn't
                if f[s].seg != f[e - 1].seg
                    || (err > 0 && ((f[s].c.is_ascii_digit() && !it.pre[0].is_ascii_digit()) || (f[e - 1].c.is_ascii_digit() && !it.pre[m - 1].is_ascii_digit())))
                {
                    continue;
                }
                found.push((ii, s, e, err, None));
            }
        }
        if found.is_empty() {
            return regroup(&src, self.grouping);
        }
        // the worthiest matches first, then the fewest errors, the phrase listed first, the leftmost
        // (a match's worth: its length less twice its errors, so an exact wording beats a fuzzy longer one)
        let worth = |x: &(usize, usize, usize, usize, Option<String>)| (x.2 - x.1) as i64 - 2 * x.3 as i64;
        found.sort_by(|a, b| {
            worth(b).cmp(&worth(a)).then(a.3.cmp(&b.3)).then(self.items[a.0].rank.cmp(&self.items[b.0].rank)).then(a.1.cmp(&b.1))
        });
        let mut taken = vec![false; f.len()];
        let mut chosen: Vec<(usize, usize, String)> = Vec::new(); // byte start, byte end, English
        for (ii, s, e, err, value) in found {
            if taken[s..e].iter().any(|t| *t) {
                continue;
            }
            taken[s..e].iter_mut().for_each(|t| *t = true);
            let it = &self.items[ii];
            if err == 0 && it.english {
                continue; // the English itself, read right: left as read
            }
            let en = match value {
                Some(v) => PLACEHOLDER.replace(&it.en, regex::NoExpand(&v)).trim().to_string(),
                None => it.en.clone(),
            };
            chosen.push((f[s].start, f[e - 1].end, en));
        }
        chosen.sort_by_key(|c| c.0);
        let mut out = String::new();
        let mut at = 0;
        for (s, e, en) in chosen {
            if s < at {
                continue;
            }
            out.push_str(&src[at..s]);
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
            out.push_str(&en);
            if src[e..].chars().next().is_some_and(|c| !c.is_whitespace()) {
                out.push(' ');
            }
            at = e;
        }
        out.push_str(&src[at..]);
        regroup(&out, self.grouping)
    }

    /// A template's matches: (first Ch, end Ch, its number as written). The number is digits with the separators
    /// between them (":" "." "," and spaces: "00:05:25", "60"), right after `pre` and right before `post`.
    fn find_template(&self, it: &Item, f: &[Ch], src: &str) -> Vec<(usize, usize, String)> {
        let mut out = Vec::new();
        let digit = |i: usize| f.get(i).is_some_and(|c| c.c.is_ascii_digit());
        let starts: Vec<usize> = if it.pre.is_empty() {
            (0..f.len()).filter(|&i| digit(i) && (i == 0 || !digit(i - 1))).collect()
        } else {
            find(&it.pre, f, 0).into_iter().filter(|m| !self.bounded() || f[m.0].ws).map(|m| m.1).collect()
        };
        for v0 in starts {
            if !digit(v0) {
                continue;
            }
            let mut v1 = v0;
            while digit(v1) {
                v1 += 1;
            }
            let e = v1 + it.post.len();
            if e > f.len() || f[v1..e].iter().map(|c| c.c).ne(it.post.iter().copied()) {
                continue;
            }
            if self.bounded() && !it.post.is_empty() && !f[e - 1].we {
                continue;
            }
            let s = v0 - if it.pre.is_empty() { 0 } else { it.pre.len() };
            let value = src[f[v0].start..f[v1 - 1].end].to_string();
            out.push((s, e, value));
        }
        out
    }
}

/// Where `key` is in `f`: (first Ch, end Ch, errors), exact matches first; with `k` > 0 also matches with up to `k`
/// edits (Sellers' approximate substring search), the best end of each run of ends.
fn find(key: &[char], f: &[Ch], k: usize) -> Vec<(usize, usize, usize)> {
    let m = key.len();
    let n = f.len();
    let mut out = Vec::new();
    if m == 0 || n == 0 {
        return out;
    }
    if m <= n {
        for s in 0..=n - m {
            if f[s].c == key[0] && f[s..s + m].iter().map(|c| c.c).eq(key.iter().copied()) {
                out.push((s, s + m, 0));
            }
        }
    }
    if k == 0 || !out.is_empty() {
        return out;
    }
    // column per end position: cost[i] of matching key[..i] ending here, start[i] where that match starts
    let mut cost: Vec<usize> = (0..=m).collect();
    let mut start: Vec<usize> = vec![0; m + 1];
    let mut ends: Vec<(usize, usize, usize)> = Vec::new();
    for j in 0..n {
        let (mut diag_cost, mut diag_start) = (0usize, j); // cost[0] before this column: 0, starting at j
        cost[0] = 0;
        start[0] = j + 1;
        for i in 1..=m {
            let sub = diag_cost + usize::from(key[i - 1] != f[j].c);
            let del = cost[i] + 1; // f[j] extra
            let ins = cost[i - 1] + 1; // key[i-1] missing
            let (c, s) = if sub <= del && sub <= ins {
                (sub, diag_start)
            } else if ins <= del {
                (ins, start[i - 1])
            } else {
                (del, start[i])
            };
            diag_cost = cost[i];
            diag_start = start[i];
            cost[i] = c;
            start[i] = s;
        }
        if cost[m] <= k {
            ends.push((start[m], j + 1, cost[m]));
        }
    }
    // the best of each overlapping group
    let mut i = 0;
    while i < ends.len() {
        let mut best = ends[i];
        let mut j = i + 1;
        while j < ends.len() && ends[j].0 < best.1 {
            if ends[j].2 < best.2 {
                best = ends[j];
            }
            j += 1;
        }
        if best.0 < best.1 {
            out.push(best);
        }
        i = j;
    }
    out
}

/// Chinese and Japanese as Windows OCR gives them, letters one by one ("戦 闘 時 間 0 0 : 0 8"), closed up: no space
/// next to a Chinese or Japanese letter, nor next to a number's separator ("00 : 08", "1 , 359"). Spaces between Latin
/// words ("Lv. 60") and between numbers ("60 60 60") stay.
fn close_up(s: &str) -> String {
    let cjk = |c: char| matches!(c, '\u{3000}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{ff00}'..='\u{ffef}');
    let num = |c: char| c.is_ascii_digit() || matches!(c, ':' | ',' | '.');
    let cs: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < cs.len() {
        if cs[i] == ' ' {
            let mut j = i;
            while j < cs.len() && cs[j] == ' ' {
                j += 1;
            }
            let (a, b) = (out.chars().last(), cs.get(j).copied());
            let drop = match (a, b) {
                (Some(a), Some(b)) => cjk(a) || cjk(b) || (num(a) && num(b) && a.is_ascii_digit() != b.is_ascii_digit()),
                _ => false,
            };
            if !drop {
                out.push(' ');
            }
            i = j;
            continue;
        }
        out.push(cs[i]);
        i += 1;
    }
    out
}

/// Thousands as the meter's readers take them: "1.359.195" / "1 359 195" -> "1359195" where the language groups so
/// (every reader takes plain digits; English's "1,359,195" too, but the HP number's takes no comma). A number with a
/// decimal part after its groups ("1.359,5") is left alone.
fn regroup(s: &str, g: Grouping) -> String {
    if g == Grouping::Comma {
        return s.to_string();
    }
    let cs: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let sep = |c: char| matches!(c, '.' | ' ' | '\u{a0}' | '\u{202f}');
    while i < cs.len() {
        let c = cs[i];
        if c.is_ascii_digit() && (i == 0 || !(cs[i - 1].is_ascii_digit() || cs[i - 1] == '.' || cs[i - 1] == ',')) {
            let mut j = i;
            while j < cs.len() && cs[j].is_ascii_digit() {
                j += 1;
            }
            let lead = j - i;
            let mut groups = 0;
            let mut k = j;
            let mut kind: Option<char> = None;
            while lead <= 3
                && k + 4 <= cs.len()
                && sep(cs[k])
                && kind.is_none_or(|x| x == cs[k])
                && cs[k + 1..k + 4].iter().all(char::is_ascii_digit)
                && cs.get(k + 4).is_none_or(|c| !c.is_ascii_digit())
            {
                kind = Some(cs[k]);
                groups += 1;
                k += 4;
            }
            let decimal_after = cs.get(k).is_some_and(|c| *c == ',' || *c == '.') && cs.get(k + 1).is_some_and(char::is_ascii_digit);
            if groups > 0 && !decimal_after {
                out.extend(&cs[i..j]);
                let mut p = j;
                while p < k {
                    out.extend(&cs[p + 1..p + 4]);
                    p += 4;
                }
                i = k;
                continue;
            }
            out.extend(&cs[i..j]);
            i = j;
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------
// The one in use

static ACTIVE: RwLock<Option<Arc<Canon>>> = RwLock::new(None);

/// The process's `Canon` (the meter's OCR readers put every text they read through it): None with the game in
/// English.
pub fn set_active(c: Option<Arc<Canon>>) {
    *ACTIVE.write().unwrap() = c;
}

pub fn active() -> Option<Arc<Canon>> {
    ACTIVE.read().unwrap().clone()
}

/// `text` put back into the game's English by the active `Canon`, or as it is.
pub fn to_english(text: &str) -> String {
    match active() {
        Some(c) => c.apply(text),
        None => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(pairs: &[(&str, &[&str])]) -> Words {
        pairs.iter().map(|(e, v)| (e.to_string(), v.iter().map(|s| s.to_string()).collect())).collect()
    }

    #[test]
    fn fold_and_find() {
        let f = fold_text("Kampf daten");
        assert_eq!(find(&fold_str("Kampfdaten"), &f, 0).len(), 1);
        let f = fold_text("Kampfdatem");
        assert_eq!(find(&fold_str("Kampfdaten"), &f, 2).first().map(|m| m.2), Some(1));
    }

    #[test]
    fn regroups() {
        assert_eq!(regroup("1.359.195 / 2 000", Grouping::DotOrSpace), "1359195 / 2000");
        assert_eq!(regroup("12.5% 00:05:25 x60 60", Grouping::DotOrSpace), "12.5% 00:05:25 x60 60");
        assert_eq!(regroup("1.359,5", Grouping::DotOrSpace), "1.359,5");
        assert_eq!(regroup("1.359.195", Grouping::Comma), "1.359.195");
    }

    #[test]
    fn templates_carry_the_number() {
        let c = Canon::new("zh_CN", &w(&[("Battle time {0}", &["战斗时间 {0}"]), ("Lv. {0}", &["{0}级", "Lv.{0}"])])).unwrap();
        assert_eq!(c.apply("战斗时间 00:05:25"), "Battle time 00:05:25");
        assert_eq!(c.apply("60级 年轻的欧米伽"), "Lv. 60 年轻的欧米伽");
        let c = Canon::new("ru_RU", &w(&[("Lv. {0}", &["Ур. {0}"])])).unwrap();
        assert_eq!(c.apply("Ур. 60 Омега"), "Lv. 60 Омега");
    }

    #[test]
    fn an_english_wording_stays_english() {
        let c = Canon::new("es_ES", &w(&[("Normal", &["Normal"]), ("Common", &["Normal", "Común"])])).unwrap();
        assert_eq!(c.apply("Normal"), "Normal");
        // every level is "Lv.": German writes the EXP card's "Level %d" and the boss bar's "Lv. {0}" alike
        let c = Canon::new("de_DE", &w(&[("Lv. {0}", &["Level {0}", "Lv. {0}"]), ("Level %d", &["Level %d"])])).unwrap();
        assert_eq!(c.apply("Level 64"), "Lv. 64");
    }

    #[test]
    fn the_games_setting_reads_as_one_of_its_languages() {
        // the registry's value (REG_BINARY "2\0" on a PC with the game in English), or nothing without the game
        let got = game_language();
        eprintln!("game language here: {got:?}");
        assert!(got.is_none_or(|c| lang(&c).is_some()));
    }

    #[test]
    fn ocr_languages() {
        assert!(same_ocr_language("zh-Hans-CN", "zh-CN"));
        assert!(!same_ocr_language("zh-Hant-TW", "zh-CN"));
        assert!(same_ocr_language("ja", "ja-JP"));
        assert!(!same_ocr_language("en-US", "ja-JP"));
        assert_eq!(ocr_language("th_TH"), "th-TH");
        assert_eq!(ocr_language("vi_VN"), "en-US");
        assert_eq!(ocr_language("ko_KR"), "ko-KR");
        assert_eq!(lang("ja").unwrap().code, "ja_JP");
    }
}
