//! The game's text in its other languages (docs/languages.md), read from the installed game. By hand, with Aniimo
//! installed: `cargo test -p alogs-gamedata --test game_text -- --ignored --nocapture`

use alogs_gamedata::gamedata::{boss_names, find_game_data, GameText};

#[test]
#[ignore = "by hand: needs the game installed"]
fn bosses_have_names_in_every_language() {
    let log = std::env::var("USERPROFILE").map(|u| std::path::PathBuf::from(u).join(r"AppData\LocalLow\Aniimo\Aniimo\Player.log")).ok();
    let pm = find_game_data(log.as_deref()).expect("the game's data");
    for code in ["de_DE", "es_ES", "fr_FR", "id_ID", "zh_CN", "zh_TW", "ja_JP", "ko_KR", "pt_PT", "ru_RU", "th_TH", "vi_VN"] {
        let names = boss_names(&pm, code).unwrap_or_else(|e| panic!("{code}: {}", e.0));
        assert!(names.len() > 20, "{code}: only {} names", names.len());
        println!("{code}: {} names", names.len());
    }
    assert!(GameText::open_lang(&pm, "../x").is_err());
}
