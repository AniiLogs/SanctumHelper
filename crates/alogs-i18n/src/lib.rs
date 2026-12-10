//! aLogs' languages: the text the app, the meter and Sanctum Helper show, in the game's 13 languages.
//!
//! The text lives in `lang/<language>/<area>.json` (built into this crate, see build.rs): flat objects of stable ids
//! ("dps.overlay.show.title") to text, with `{name}` placeholders. English (`lang/en`) has every id; any id missing
//! or empty in another language falls back to the English text, so nothing ever shows blank or as an id. How it all
//! fits together, and how to add a string: docs/languages.md.
//!
//! The language codes are the AniiLogs website's (`SUPPORTED_LANGUAGES` in its localization.js), so the account's
//! language means the same on both. The game's own codes (its text files, its language setting) map onto them.

use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::fmt::Display;
use std::sync::{Arc, Mutex, OnceLock, RwLock};

include!(concat!(env!("OUT_DIR"), "/catalogues.rs"));

/// The languages, as the website names them: (code, the language's own name). English first, then the site's order.
pub const LANGUAGES: [(&str, &str); 13] = [
    ("en", "English"),
    ("de-DE", "Deutsch"),
    ("es-ES", "Español"),
    ("fr-FR", "Français"),
    ("id-ID", "Bahasa Indonesia"),
    ("zh-CN", "简体中文"),
    ("zh-TW", "繁體中文"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("pt-PT", "Português"),
    ("ru-RU", "Русский"),
    ("th-TH", "ไทย"),
    ("vi-VN", "Tiếng Việt"),
];

/// The language every other falls back to.
pub const FALLBACK: &str = "en";

/// The game's code for each language (its text files `Compress_<code>.bin`, Sanctum Helper's `lang/<code>.json`).
const GAME_CODES: [(&str, &str); 13] = [
    ("en", "en"),
    ("de-DE", "de_DE"),
    ("es-ES", "es_ES"),
    ("fr-FR", "fr_FR"),
    ("id-ID", "id_ID"),
    ("zh-CN", "zh_CN"),
    ("zh-TW", "zh_TW"),
    ("ja", "ja_JP"),
    ("ko", "ko_KR"),
    ("pt-PT", "pt_PT"),
    ("ru-RU", "ru_RU"),
    ("th-TH", "th_TH"),
    ("vi-VN", "vi_VN"),
];

/// The game's language setting is an index into this list (Sanctum Helper's `lang.rs` reads it the same way).
const GAME_SETTING_ORDER: [&str; 13] =
    ["zh-CN", "zh-TW", "en", "ko", "ja", "vi-VN", "ru-RU", "de-DE", "fr-FR", "es-ES", "pt-PT", "id-ID", "th-TH"];

/// The language's code as listed in [`LANGUAGES`], from a code as the website, the game or Windows writes it ("de-DE",
/// "de_DE", "de", "ja_JP", "zh-Hant-TW"). None: not one of the game's languages.
pub fn normalize(code: &str) -> Option<&'static str> {
    let code = code.trim();
    if let Some(l) = LANGUAGES.iter().find(|l| l.0 == code) {
        return Some(l.0);
    }
    if let Some(g) = GAME_CODES.iter().find(|g| g.1 == code) {
        return Some(g.0);
    }
    let low = code.replace('_', "-").to_lowercase();
    if low.starts_with("zh") {
        let trad = low.contains("hant") || low.ends_with("-tw") || low.ends_with("-hk") || low.ends_with("-mo");
        return Some(if trad { "zh-TW" } else { "zh-CN" });
    }
    let two = low.split('-').next().unwrap_or("");
    LANGUAGES.iter().map(|l| l.0).find(|c| c.to_lowercase().split('-').next() == Some(two)).filter(|_| !two.is_empty())
}

/// The game's code for a language ("ja" -> "ja_JP"), for its text files.
pub fn game_code(lang: &str) -> &'static str {
    let lang = normalize(lang).unwrap_or(FALLBACK);
    GAME_CODES.iter().find(|g| g.0 == lang).map_or("en", |g| g.1)
}

/// A language's own name ("Deutsch"), or the code itself when it isn't one of them.
pub fn name_of(lang: &str) -> String {
    normalize(lang).and_then(|c| LANGUAGES.iter().find(|l| l.0 == c)).map_or_else(|| lang.to_string(), |l| l.1.to_string())
}

type Catalogue = HashMap<String, String>;

/// One language's own text, as its files have it (no English filled in). Parsed once, when first asked for.
fn own(lang: &str) -> Arc<Catalogue> {
    static CACHE: OnceLock<Mutex<HashMap<String, Arc<Catalogue>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(c) = cache.lock().unwrap().get(lang) {
        return c.clone();
    }
    let mut map = Catalogue::new();
    for (l, area, text) in FILES {
        if *l != lang {
            continue;
        }
        match serde_json::from_str::<Value>(text) {
            Ok(Value::Object(o)) => {
                for (k, v) in o {
                    if let Value::String(s) = v
                        && !s.is_empty()
                    {
                        map.insert(k, s);
                    }
                }
            }
            _ => eprintln!("aLogs i18n: lang/{l}/{area}.json isn't a JSON object of strings"),
        }
    }
    let map = Arc::new(map);
    cache.lock().unwrap().insert(lang.to_string(), map.clone());
    map
}

/// Every id with its text in a language, English filled in wherever the language has none (what the app's pages get).
pub fn strings(lang: &str) -> serde_json::Map<String, Value> {
    let lang = normalize(lang).unwrap_or(FALLBACK);
    let mut out: serde_json::Map<String, Value> = own(FALLBACK).iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect();
    if lang != FALLBACK {
        for (k, v) in own(lang).iter() {
            out.insert(k.clone(), Value::String(v.clone()));
        }
    }
    out
}

/// The text of an id in a language, else in English. None: the id doesn't exist (a test makes sure every id used does).
pub fn lookup(lang: &str, key: &str) -> Option<String> {
    let lang = normalize(lang).unwrap_or(FALLBACK);
    own(lang).get(key).cloned().or_else(|| own(FALLBACK).get(key).cloned())
}

fn current() -> &'static RwLock<&'static str> {
    static C: OnceLock<RwLock<&'static str>> = OnceLock::new();
    C.get_or_init(|| RwLock::new(FALLBACK))
}

/// Sets the language this process shows its text in (a code as [`normalize`] takes it; anything else: English).
pub fn set_language(lang: &str) {
    *current().write().unwrap() = normalize(lang).unwrap_or(FALLBACK);
}

/// The language this process shows its text in.
pub fn language() -> &'static str {
    *current().read().unwrap()
}

/// The text of an id in this process's language. An id that doesn't exist shows as itself (never blank).
pub fn t(key: &str) -> String {
    lookup(language(), key).unwrap_or_else(|| key.to_string())
}

/// [`t`] with its placeholders filled in: `tf("x", &[("n", &3)])` puts 3 for `{n}`.
pub fn tf(key: &str, args: &[(&str, &dyn Display)]) -> String {
    fill(&t(key), args)
}

/// The plural form of an id for a count: `<key>.one`, `.few`, `.many` or `.other` as the language counts (English:
/// one for 1, other for the rest), falling back to `.other`. `{n}` is the count; `args` fill in the rest.
pub fn tn(key: &str, n: i64, args: &[(&str, &dyn Display)]) -> String {
    let lang = language();
    let form = plural_form(lang, n);
    let text = lookup(lang, &format!("{key}.{form}"))
        .or_else(|| lookup(lang, &format!("{key}.other")))
        .unwrap_or_else(|| key.to_string());
    let mut all: Vec<(&str, &dyn Display)> = vec![("n", &n)];
    all.extend_from_slice(args);
    fill(&text, &all)
}

/// Which plural form a count takes in a language (the CLDR rules for whole numbers, for the forms aLogs uses).
pub fn plural_form(lang: &str, n: i64) -> &'static str {
    let n = n.unsigned_abs();
    match normalize(lang).unwrap_or(FALLBACK) {
        // no plural forms
        "zh-CN" | "zh-TW" | "ja" | "ko" | "id-ID" | "th-TH" | "vi-VN" => "other",
        "ru-RU" => {
            let (m10, m100) = (n % 10, n % 100);
            if m10 == 1 && m100 != 11 {
                "one"
            } else if (2..=4).contains(&m10) && !(12..=14).contains(&m100) {
                "few"
            } else {
                "many"
            }
        }
        // French counts 0 and 1 as one
        "fr-FR" if n <= 1 => "one",
        _ if n == 1 => "one",
        _ => "other",
    }
}

/// A message from the AniiLogs server (its reply's body) in a language: its `code` as the catalogue says it
/// (`server.<code>` in lang/<language>/server.json; the reply's `params` and its other plain fields fill the
/// placeholders), else the server's own English `error` (an older server, or a code this build doesn't know). None
/// when the body says neither. The pages do the same (`serverText` in ui/i18n.js).
pub fn server_message_in(lang: &str, body: &str) -> Option<String> {
    let reply: Value = serde_json::from_str(body).ok()?;
    let error = reply.get("error").and_then(Value::as_str).map(str::trim).filter(|e| !e.is_empty()).map(str::to_string);
    let text = reply.get("code").and_then(Value::as_str).and_then(|code| lookup(lang, &format!("server.{code}")));
    let Some(text) = text else { return error };
    let mut args: Vec<(String, String)> = Vec::new();
    for fields in [reply.as_object(), reply.get("params").and_then(Value::as_object)].into_iter().flatten() {
        for (k, v) in fields {
            let v = match v {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => continue,
            };
            args.retain(|(name, _)| name != k);
            args.push((k.clone(), v));
        }
    }
    let refs: Vec<(&str, &dyn Display)> = args.iter().map(|(k, v)| (k.as_str(), v as &dyn Display)).collect();
    Some(fill(&text, &refs))
}

/// [`server_message_in`] in this process's language.
pub fn server_message(body: &str) -> Option<String> {
    server_message_in(language(), body)
}

/// Puts each `{name}` of `args` into a text.
pub fn fill(text: &str, args: &[(&str, &dyn Display)]) -> String {
    let mut s = text.to_string();
    for (name, value) in args {
        s = s.replace(&format!("{{{name}}}"), &value.to_string());
    }
    s
}

/// The placeholders (`{name}`) a text has.
pub fn placeholders(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut rest = text;
    while let Some(a) = rest.find('{') {
        let after = &rest[a + 1..];
        match after.find('}') {
            Some(b) if b > 0 && after[..b].chars().all(|c| c.is_ascii_alphanumeric() || c == '_') => {
                out.insert(after[..b].to_string());
                rest = &after[b + 1..];
            }
            _ => rest = after,
        }
    }
    out
}

/// The language the picker's setting (`app.language`, the AniiLogs account's language when signed in) means: one of
/// the languages as it is; "auto" (nothing picked) English. Windows' own language is never used (the owner's call,
/// 8 Dec 2026): aLogs goes by the game, the account, or what was picked in it.
pub fn resolve(setting: &str) -> &'static str {
    normalize(setting).unwrap_or(FALLBACK)
}

/// The language aLogs shows, from its two settings: with "Use the game's language" on (`app.language_follow_game`,
/// on unless turned off) the language picked in Aniimo, whenever its setting can be read; otherwise (or when it
/// can't) the picker's (`app.language`, which follows the AniiLogs account when signed in), else English.
pub fn choose(follow_game: bool, setting: &str) -> &'static str {
    if let Some(forced) = *forced().read().unwrap() {
        return forced;
    }
    follow_game.then(game_language).flatten().unwrap_or_else(|| resolve(setting))
}

/// [`choose`] from settings.json as the app keeps it.
pub fn from_settings(settings: &Value) -> &'static str {
    let follow = settings.pointer("/app/language_follow_game").and_then(Value::as_bool).unwrap_or(true);
    choose(follow, settings.pointer("/app/language").and_then(Value::as_str).unwrap_or("auto"))
}

fn forced() -> &'static RwLock<Option<&'static str>> {
    static F: OnceLock<RwLock<Option<&'static str>>> = OnceLock::new();
    F.get_or_init(|| RwLock::new(None))
}

/// Fixes this process's language whatever the settings say (the install window: the language picked in the
/// installer). None: the settings decide again.
pub fn force_language(lang: Option<&str>) {
    *forced().write().unwrap() = lang.and_then(normalize);
}

/// The language aLogs starts in when nobody picked one: the game's, else English.
pub fn detect() -> &'static str {
    game_language().unwrap_or(FALLBACK)
}

/// The language Aniimo is set to, from its saved preferences (Unity keeps them in the registry under
/// HKCU\Software\Aniimo\Aniimo, a value named like `..._language_h<hash>`; reading it doesn't touch the game).
#[cfg(windows)]
pub fn game_language() -> Option<&'static str> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, RegType};
    let key = RegKey::predef(HKEY_CURRENT_USER).open_subkey("Software\\Aniimo\\Aniimo").ok()?;
    let name = key.enum_values().filter_map(Result::ok).map(|(n, _)| n).find(|n| {
        let l = n.to_lowercase();
        l.contains("_language_h") && !l.contains("audio")
    })?;
    let raw = key.get_raw_value(&name).ok()?;
    let i: i64 = match raw.vtype {
        RegType::REG_DWORD if raw.bytes.len() >= 4 => i64::from(i32::from_le_bytes([raw.bytes[0], raw.bytes[1], raw.bytes[2], raw.bytes[3]])),
        RegType::REG_QWORD if raw.bytes.len() >= 8 => i64::from_le_bytes(raw.bytes[..8].try_into().ok()?),
        RegType::REG_SZ | RegType::REG_EXPAND_SZ => {
            let w: Vec<u16> = raw.bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            String::from_utf16_lossy(&w).trim_end_matches(['\0', ' ']).trim().parse().ok()?
        }
        _ => String::from_utf8_lossy(&raw.bytes).trim_end_matches(['\0', ' ']).trim().parse().ok()?,
    };
    usize::try_from(i).ok().and_then(|i| GAME_SETTING_ORDER.get(i)).copied()
}

#[cfg(not(windows))]
pub fn game_language() -> Option<&'static str> {
    None
}

/// Whether the game's "Baked Global Illumination" graphics setting is on (Settings › Graphics; the game's
/// video_setting_data row 116, key `supportXGIProbe`, text id 1659295488). Only with it on does the game write the
/// Lost Sanctum's layout to Player.log as the Sanctum loads ("[XGIProbe.Load] ... scene='Level_FB_Random_Map_200NN'"),
/// which Sanctum Helper names the Sanctum from at once. None: the game's settings can't be read.
///
/// From the game's saved preferences (as `game_language`): its graphics quality `<p>VideoQuality_h<hash>` (1-4), then
/// the setting saved for that quality `<p>supportXGIProbe<quality>_h<hash>` (the game saves it only once it differs from
/// the default, and deletes it when set back), else the game's own default for that quality on Windows
/// (video_setting_data row 116: on at 1, off at 2-4). The unsuffixed `<p>supportXGIProbe_h<hash>` is not the live value
/// and is ignored. `<p>` is the prefix the language's value has (`CBT2_`).
pub fn game_baked_gi() -> Option<bool> {
    baked_gi_from(&game_prefs())
}

/// [`game_baked_gi`] from the game's preferences as (name, number): see there.
pub fn baked_gi_from(values: &[(String, i64)]) -> Option<bool> {
    let lower = |s: &str| s.to_ascii_lowercase();
    // the prefix of the profile the game uses ("CBT2_"), from its language value; none found: any
    let prefix = values.iter().map(|(n, _)| lower(n)).find_map(|n| n.find("language_h").filter(|_| !n.contains("audio")).map(|i| n[..i].to_string()));
    let get = |key: &str| -> Option<i64> {
        let key = lower(key);
        values.iter().find(|(n, _)| {
            let n = lower(n);
            match &prefix {
                Some(p) => n.starts_with(&format!("{p}{key}_h")),
                None => n.contains(&format!("{key}_h")) && !n.contains(&format!("recommend{key}")),
            }
        }).map(|(_, v)| *v)
    };
    let quality = get("VideoQuality");
    if let Some(q) = quality
        && let Some(v) = get(&format!("supportXGIProbe{q}"))
    {
        return Some(v != 0);
    }
    // (the value saved for every quality, `<p>supportXGIProbe_h<hash>`, isn't the live one: the owner's PC kept it at 1
    // with the setting off, 8 Dec 2026)
    quality.map(|q| q == 1)
}

/// The game's saved preferences that are numbers (REG_DWORD, or a number saved as text), by name.
#[cfg(windows)]
fn game_prefs() -> Vec<(String, i64)> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, RegType};
    let Ok(key) = RegKey::predef(HKEY_CURRENT_USER).open_subkey("Software\\Aniimo\\Aniimo") else { return vec![] };
    key.enum_values()
        .filter_map(Result::ok)
        .filter_map(|(name, raw)| {
            let v = match raw.vtype {
                RegType::REG_DWORD if raw.bytes.len() >= 4 => i64::from(i32::from_le_bytes([raw.bytes[0], raw.bytes[1], raw.bytes[2], raw.bytes[3]])),
                RegType::REG_QWORD if raw.bytes.len() >= 8 => i64::from_le_bytes(raw.bytes[..8].try_into().ok()?),
                _ => String::from_utf8_lossy(&raw.bytes).trim_end_matches(['\0', ' ']).trim().parse().ok()?,
            };
            Some((name, v))
        })
        .collect()
}

#[cfg(not(windows))]
fn game_prefs() -> Vec<(String, i64)> {
    vec![]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prefs(v: &[(&str, i64)]) -> Vec<(String, i64)> {
        v.iter().map(|(n, x)| (n.to_string(), *x)).collect()
    }

    #[test]
    fn this_pcs_baked_gi_reads() {
        eprintln!("baked GI here: {:?}", game_baked_gi());   // None without the game; never panics
    }

    #[test]
    fn baked_gi_as_the_game_saves_it() {
        let base = |extra: &[(&str, i64)]| {
            let mut v = prefs(&[("CBT2_language_h351251663", 2), ("VideoQuality_h247548761", 4), ("CBT2_VideoQualityRecommend_h261847701", 4),
                ("CBT2_supportXGIProbe_h3576054414", 1)]);   // the unsuffixed value: never the live one
            v.extend(prefs(extra));
            v
        };
        // saved for the quality in use: that one, on or off
        assert_eq!(baked_gi_from(&base(&[("CBT2_VideoQuality_h3343041345", 4), ("CBT2_supportXGIProbe4_h1", 1)])), Some(true));
        assert_eq!(baked_gi_from(&base(&[("CBT2_VideoQuality_h3343041345", 4), ("CBT2_supportXGIProbe4_h1", 0)])), Some(false));
        // not saved: the game's default for that quality on Windows (the owner's PC with it off: quality 4, no key)
        assert_eq!(baked_gi_from(&base(&[("CBT2_VideoQuality_h3343041345", 4)])), Some(false));
        assert_eq!(baked_gi_from(&base(&[("CBT2_VideoQuality_h3343041345", 1)])), Some(true));
        // a key saved for another quality doesn't count
        assert_eq!(baked_gi_from(&base(&[("CBT2_VideoQuality_h3343041345", 2), ("CBT2_supportXGIProbe4_h1", 1)])), Some(false));
        // no quality of the game's profile: not known
        assert_eq!(baked_gi_from(&base(&[])), None);
        assert_eq!(baked_gi_from(&[]), None);
    }

    #[test]
    fn server_messages_by_code_else_the_servers_english() {
        // no code, or one this build doesn't know: the server's own English
        assert_eq!(server_message_in("de-DE", r#"{"error":"At most 10 records a day."}"#).as_deref(), Some("At most 10 records a day."));
        assert_eq!(server_message_in("de-DE", r#"{"code":"no_such_code_yet","error":"Something new."}"#).as_deref(), Some("Something new."));
        assert_eq!(server_message_in("en", r#"{"ok":false}"#), None);
        assert_eq!(server_message_in("en", "not json"), None);
        assert_eq!(server_message_in("en", r#"{"error":"  "}"#), None);
        // a known code: the catalogue's text, its placeholder filled from params (lang/<code>/server.json)
        let body = r#"{"error":"At most 10 records a day; try again after 00:00 UTC.","code":"at_most_limit_records_a_day_try_again","params":{"limit":10}}"#;
        assert_eq!(server_message_in("en", body).as_deref(), Some("At most 10 records a day; try again after 00:00 UTC."));
        let de = server_message_in("de-DE", body).unwrap();
        assert!(de.contains("10") && !de.contains("{limit}") && de != "At most 10 records a day; try again after 00:00 UTC.", "{de}");
    }

    #[test]
    fn codes_from_the_site_the_game_and_windows() {
        assert_eq!(normalize("de-DE"), Some("de-DE"));
        assert_eq!(normalize("de_DE"), Some("de-DE"));
        assert_eq!(normalize("de"), Some("de-DE"));
        assert_eq!(normalize("ja_JP"), Some("ja"));
        assert_eq!(normalize("ko-KR"), Some("ko"));
        assert_eq!(normalize("zh-Hant-TW"), Some("zh-TW"));
        assert_eq!(normalize("zh-Hans-CN"), Some("zh-CN"));
        assert_eq!(normalize("pt-BR"), Some("pt-PT"));
        assert_eq!(normalize("en-GB"), Some("en"));
        assert_eq!(normalize("auto"), None);
        assert_eq!(normalize(""), None);
        assert_eq!(normalize("nl-NL"), None);
        assert_eq!(game_code("ja"), "ja_JP");
        assert_eq!(game_code("zh-TW"), "zh_TW");
        assert_eq!(game_code("nonsense"), "en");
        assert_eq!(resolve("fr-FR"), "fr-FR");
    }

    #[test]
    fn placeholders_and_plurals() {
        assert_eq!(placeholders("{n} of {total} ({x y}) {}"), ["n", "total"].iter().map(|s| s.to_string()).collect());
        assert_eq!(fill("{a} and {a}, {b}", &[("a", &1), ("b", &"x")]), "1 and 1, x");
        assert_eq!(plural_form("en", 1), "one");
        assert_eq!(plural_form("en", 0), "other");
        assert_eq!(plural_form("fr-FR", 0), "one");
        assert_eq!(plural_form("ru-RU", 21), "one");
        assert_eq!(plural_form("ru-RU", 3), "few");
        assert_eq!(plural_form("ru-RU", 12), "many");
        assert_eq!(plural_form("ja", 1), "other");
    }

    #[test]
    fn missing_text_falls_back_to_english_then_the_id() {
        set_language("de-DE");
        assert_eq!(t("no.such.id"), "no.such.id");
        let en = own(FALLBACK);
        if let Some((k, v)) = en.iter().next() {
            assert!(!lookup("de-DE", k).unwrap().is_empty());
            assert_eq!(lookup("nonsense", k).as_deref(), Some(v.as_str()));
        }
        set_language("en");
    }
}
