//! The catalogues are whole and consistent: every id in every language, the same placeholders and markup as the
//! English, nothing empty, and every id the app, the meter and Sanctum Helper ask for exists.

use alogs_i18n::{FILES, LANGUAGES, placeholders};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const PLURAL_FORMS: [&str; 4] = ["one", "few", "many", "other"];

fn load(lang: &str) -> BTreeMap<String, (String, String)> {
    let mut out = BTreeMap::new();
    for (l, area, text) in FILES {
        if *l != lang {
            continue;
        }
        let v: serde_json::Value = serde_json::from_str(text).unwrap_or_else(|e| panic!("lang/{l}/{area}.json: {e}"));
        let obj = v.as_object().unwrap_or_else(|| panic!("lang/{l}/{area}.json isn't an object"));
        for (k, v) in obj {
            let s = v.as_str().unwrap_or_else(|| panic!("lang/{l}/{area}.json: {k} isn't text"));
            assert!(out.insert(k.clone(), (area.to_string(), s.to_string())).is_none(), "lang/{l}: {k} is in two files");
        }
    }
    out
}

/// A plural form's base and form ("x.count.few" -> ("x.count", "few")).
fn plural(key: &str) -> Option<(&str, &str)> {
    let (base, form) = key.rsplit_once('.')?;
    PLURAL_FORMS.contains(&form).then_some((base, form))
}

fn tags(text: &str) -> BTreeSet<String> {
    let re = regex::Regex::new(r"</?([a-z]+)\b").unwrap();
    re.captures_iter(text).map(|c| c[0].to_string()).collect()
}

#[test]
fn every_language_has_every_id_with_the_same_placeholders() {
    let en = load("en");
    assert!(!en.is_empty(), "lang/en is empty");
    let mut problems = Vec::new();
    for (key, (_, text)) in &en {
        if text.trim().is_empty() {
            problems.push(format!("en: {key} is empty"));
        }
    }
    for (lang, _) in LANGUAGES.iter().skip(1) {
        let tr = load(lang);
        for (key, (area, _)) in &en {
            // a plural form English has ("one") may be missing where the language has no such form
            if plural(key).is_some_and(|(_, f)| f != "other") {
                continue;
            }
            if !tr.contains_key(key) {
                problems.push(format!("{lang}: {key} missing (lang/en/{area}.json has it)"));
            }
        }
        for (key, (area, text)) in &tr {
            let english = en.get(key).or_else(|| plural(key).and_then(|(b, _)| en.get(&format!("{b}.other"))));
            let Some((en_area, english)) = english else {
                problems.push(format!("{lang}: {key} (lang/{lang}/{area}.json) isn't in English"));
                continue;
            };
            if area != en_area {
                problems.push(format!("{lang}: {key} is in {area}.json, English has it in {en_area}.json"));
            }
            if text.trim().is_empty() {
                problems.push(format!("{lang}: {key} is empty"));
            }
            if placeholders(text) != placeholders(english) {
                problems.push(format!("{lang}: {key} has placeholders {:?}, English {:?}", placeholders(text), placeholders(english)));
            }
            if tags(text) != tags(english) {
                problems.push(format!("{lang}: {key} has markup {:?}, English {:?}", tags(text), tags(english)));
            }
        }
    }
    assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems.join("\n"));
}

fn sources(dir: &Path, exts: &[&str], out: &mut Vec<std::path::PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.filter_map(Result::ok) {
        let p = e.path();
        if p.is_dir() {
            sources(&p, exts, out);
        } else if p.extension().and_then(|x| x.to_str()).is_some_and(|x| exts.contains(&x)) {
            out.push(p);
        }
    }
}

/// Every id the pages (`data-i18n="..."`, `t("...")`) and the Rust code (`i18n::t("...")`) ask for is in English,
/// so a typo never shows an id to a player.
#[test]
fn every_id_asked_for_exists() {
    let en = load("en");
    let has = |k: &str| en.contains_key(k) || en.contains_key(&format!("{k}.other"));
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    sources(&crates.join("alogs-app").join("ui"), &["html", "js"], &mut files);
    let html = regex::Regex::new(r#"data-i18n(?:-[a-z-]+)?="([a-z][a-z0-9_]*(?:\.[a-z0-9_-]+)+)""#).unwrap();
    let js = regex::Regex::new(r#"\bt[nf]?\(\s*["']([a-z][a-z0-9_]*(?:\.[a-z0-9_-]+)+)["']"#).unwrap();
    let rust = regex::Regex::new(r#"i18n::t[nf]?\(\s*"([^"]+)""#).unwrap();
    let mut missing = BTreeSet::new();
    for f in &files {
        let text = std::fs::read_to_string(f).unwrap();
        for c in html.captures_iter(&text).chain(js.captures_iter(&text)) {
            if !has(&c[1]) {
                missing.insert(format!("{}: {}", f.file_name().unwrap().to_string_lossy(), &c[1]));
            }
        }
    }
    let mut rs = Vec::new();
    for c in ["alogs-app", "alogs-meter", "alogs-sanctum", "alogs-protocol"] {
        sources(&crates.join(c).join("src"), &["rs"], &mut rs);
    }
    for f in &rs {
        let text = std::fs::read_to_string(f).unwrap();
        for c in rust.captures_iter(&text) {
            if !has(&c[1]) {
                missing.insert(format!("{}: {}", f.file_name().unwrap().to_string_lossy(), &c[1]));
            }
        }
    }
    assert!(missing.is_empty(), "ids asked for but not in lang/en:\n{}", missing.into_iter().collect::<Vec<_>>().join("\n"));
}
