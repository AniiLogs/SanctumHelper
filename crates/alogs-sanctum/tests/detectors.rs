//! The party screen reader's text rules and region placement.

use alogs_sanctum::detectors::{self, Anchor, RegionF};
use alogs_sanctum::lang;
use std::collections::HashMap;

#[test]
fn english_goal_line() {
    assert_eq!(detectors::parse("Operation: Egg Heist Team Mode Nightmare").as_deref(), Some("Nightmare"));
    assert_eq!(detectors::parse("Operation: Egg He1st Team Mode\nDifficulty: Cha0s").as_deref(), Some("Chaos"));
    assert_eq!(detectors::parse("Egg Heist Team Mode Normal").as_deref(), Some("Normal"));
    assert_eq!(detectors::parse("Egg Heist Solo Hard"), None);
    assert_eq!(detectors::parse("Team Mode Hard"), None);
    assert_eq!(detectors::parse("Egg Heist Team Mode Hardcore"), None);
    // the marks no one sees (the game puts them into its texts): none of the six stands in the way
    for mark in lang::UNSEEN {
        let line = format!("Operation: Egg{mark} He{mark}ist Team{mark} Mode Night{mark}mare");
        assert_eq!(detectors::parse(&line).as_deref(), Some("Nightmare"), "U+{:04X}", mark as u32);
        assert_eq!(detectors::parse_lang(&line, "en").as_deref(), Some("Nightmare"), "U+{:04X}", mark as u32);
    }
}

#[test]
fn other_languages_use_the_game_terms() {
    let mut de = HashMap::new();
    de.insert("EggHeistTeamMode".to_string(), vec!["Eierraub Teammodus".to_string()]);
    de.insert("Hard".to_string(), vec!["Schwer".to_string()]);
    de.insert("Chaos".to_string(), vec!["Chaos".to_string()]);
    let mut terms = HashMap::new();
    terms.insert("de_DE".to_string(), de);
    lang::set_terms(terms);
    assert_eq!(detectors::parse_lang("Operation: EIERRAUB  Team-modus  Schwer", "de_DE").as_deref(), Some("Hard"));
    assert_eq!(detectors::parse_lang("Operation: Egg Heist Team Mode Chaos", "de_DE").as_deref(), Some("Chaos"));
    assert_eq!(detectors::parse_lang("Irgendwas", "de_DE"), None);
    assert_eq!(detectors::norm("Tiếng Việt, ok!"), "tiengvietok");
    // The marks no one sees, on both sides: in the game's wordings as game_terms.json could hold them (the word
    // joiner the game puts into its texts since its build 4238634, the zero-width space its Thai has) and in the
    // line as read
    let mut ru = HashMap::new();
    ru.insert("EggHeistTeamMode".to_string(), vec!["Операция\u{2060}: Кража яиц\u{200B} - Командный режим".to_string()]);
    ru.insert("Nightmare".to_string(), vec!["Кош\u{00AD}мар".to_string(), "Кошмар".to_string()]);
    let mut th = HashMap::new();
    th.insert("EggHeist".to_string(), vec!["ขโมย\u{200B}ไข่".to_string()]);
    th.insert("Chaos".to_string(), vec!["โก\u{200D}ลา\u{200C}หล\u{FEFF}".to_string()]);
    let mut terms = HashMap::new();
    terms.insert("ru_RU".to_string(), ru);
    terms.insert("th_TH".to_string(), th);
    lang::set_terms(terms);
    assert_eq!(lang::variants("ru_RU", "Nightmare"), ["Кошмар"], "taken in without the marks, the same wording once");
    assert_eq!(lang::variants("th_TH", "EggHeist"), ["ขโมยไข่"]);
    assert_eq!(detectors::parse_lang("Операция: Кража яиц - Командный режим Кошмар", "ru_RU").as_deref(), Some("Nightmare"));
    assert_eq!(detectors::parse_lang("Опера\u{2060}ция: Кража\u{200B} яиц - Командный режим Кош\u{2060}мар", "ru_RU").as_deref(), Some("Nightmare"));
    assert_eq!(detectors::parse_lang("ขโมยไข่ โกลาหล", "th_TH").as_deref(), Some("Chaos"));
    assert_eq!(detectors::parse_lang("ขโมย\u{200B}ไข่ โก\u{2060}ลาหล", "th_TH").as_deref(), Some("Chaos"));
    for mark in lang::UNSEEN {
        assert_eq!(detectors::norm(&format!("Кош{mark}мар")), "кошмар", "U+{:04X}", mark as u32);
    }
}

#[test]
fn regions_follow_the_ui_box() {
    let r = RegionF { x: 740.0, y: 6.0, w: 400.0, h: 54.0 };
    assert_eq!(detectors::to_client(r, Anchor::TopCenter, 1920, 1080), (740, 6, 400, 54));
    assert_eq!(detectors::to_client(r, Anchor::TopCenter, 3840, 2160), (1480, 12, 800, 108));
    // 21:9 (3440 x 1440, scale 4/3): each from its own edge of the window, and the middle ones as ever
    let m = RegionF { x: 75.0, y: 32.0, w: 210.0, h: 210.0 };
    assert_eq!(detectors::to_client(m, Anchor::TopLeft, 3440, 1440), (100, 43, 280, 280));
    assert_eq!(detectors::to_client(r, Anchor::TopCenter, 3440, 1440), (1427, 8, 533, 72));
    let right = RegionF { x: 1800.0, y: 0.0, w: 200.0, h: 50.0 };
    assert_eq!(detectors::to_client(right, Anchor::TopRight, 1920, 1080), (1800, 0, 120, 50));
    assert_eq!(detectors::to_client(right, Anchor::TopRight, 3440, 1440), (3280, 0, 160, 67));
}

#[test]
fn windows_ocr_reads_a_blank_picture() {
    let ocr = alogs_sanctum::ocr::OcrService::new(Some("en-US"));
    let mut m = alogs_sanctum::cv::Mat::new(120, 40, 3);
    m.data.fill(255);
    // no text (and no engine on machines without one): nothing read, no failure
    assert_eq!(ocr.read(&m).trim(), "");
    if ocr.available() {
        assert_ne!(ocr.language, "none");
    }
}
