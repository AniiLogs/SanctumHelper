//! The hint to turn on the game's "Baked Global Illumination" (engine/baked_gi.rs): when the game's log shows it off,
//! when the hint is up, and that a light-probe line clears it.

use alogs_sanctum::engine::baked_gi::{ISLAND_SETTLED, PARTY_UP_FOR, evidence, hint_shows, hint_text, known_off};
use alogs_sanctum::game_log::{GameLog, Place};
use alogs_sanctum::notices::{Toasts, wrap};
use alogs_sanctum::overlay::canvas::Rgba;
use alogs_sanctum::settings::Settings;
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

/// The app's language is one for the whole process: the tests that set it take turns.
static LANG: Mutex<()> = Mutex::new(());

/// Off only from a run under way with the island loaded and no light-probe line; on from any light-probe line, even
/// after it was known off; nothing without a run or before the island has settled.
#[test]
fn the_setting_is_known_off_only_from_a_run_with_the_island_loaded_and_no_probe_line() {
    assert_eq!(evidence(false, true, Some(ISLAND_SETTLED + 1.0)), Some(true), "a run, the island loaded, no probe line");
    assert_eq!(evidence(false, true, Some(ISLAND_SETTLED - 1.0)), None, "the island just loaded: its probe line may still come");
    assert_eq!(evidence(false, false, Some(60.0)), None, "no run on the screen: the bundle may be another level's");
    assert_eq!(evidence(false, true, None), None, "a run but no island load in the log: the log tells no areas");
    assert_eq!(evidence(true, true, Some(60.0)), Some(false), "a probe line: on, whatever else");
    assert_eq!(evidence(true, false, None), Some(false));
}

/// The game's saved settings decide when they can be read: they are what the game applies, whatever the log showed
/// earlier (the player may have changed the switch since). Without them, the log's evidence.
#[test]
fn the_games_saved_settings_decide_and_the_log_is_the_fallback() {
    assert_eq!(known_off(Some(false), None), Some(true), "saved off: the hint, no run needed first");
    assert_eq!(known_off(Some(true), None), Some(false));
    assert_eq!(known_off(Some(true), Some(true)), Some(false), "saved on beats an old run's log evidence");
    assert_eq!(known_off(Some(false), Some(false)), Some(true), "saved off beats probe lines from before a change");
    assert_eq!(known_off(None, Some(true)), Some(true), "unreadable: the log decides");
    assert_eq!(known_off(None, Some(false)), Some(false));
    assert_eq!(known_off(None, None), None, "nothing known: nothing changes");
}

/// The owner's PC as saved on build 4175311 (read-only copy of its values): quality 4 (High) with the switch turned on
/// for it reads on; the same with the per-quality value gone (set back to the default) reads off, whatever the
/// unsuffixed value says (it stayed 1 with the switch off, 8 Dec 2026).
#[test]
fn the_owners_saved_settings_read_as_the_game_applies_them() {
    let v = |extra: &[(&str, i64)]| {
        let mut v: Vec<(String, i64)> = [("CBT2_language_h351251663", 2), ("CBT2_VideoQuality_h3343041345", 4), ("CBT2_xgiConfigRecipeInt_h2455573626", 4),
            ("CBT2_preset_h2765345624", 1), ("CBT2_supportXGIProbe_h3576054414", 1)].iter().map(|(n, x)| (n.to_string(), *x)).collect();
        v.extend(extra.iter().map(|(n, x)| (n.to_string(), *x)));
        v
    };
    assert_eq!(alogs_i18n::baked_gi_from(&v(&[("CBT2_supportXGIProbe4_h2045678714", 1)])), Some(true));
    assert_eq!(alogs_i18n::baked_gi_from(&v(&[])), Some(false));
    assert_eq!(known_off(alogs_i18n::baked_gi_from(&v(&[])), None), Some(true));
}

fn log_file(name: &str) -> PathBuf {
    let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::write(&p, "start\n").unwrap();
    p
}

/// The log's side: the island's level bundle is timed, light-probe lines (the island's own, and the line naming a
/// Sanctum) are noted, and a new game (a shorter log) forgets both.
#[test]
fn the_log_notes_the_island_bundle_and_probe_lines() {
    let p = log_file("baked-gi-player.log");
    let t = Arc::new(Mutex::new(100.0));
    let t2 = t.clone();
    let mut g = GameLog::new(Some(p.clone())).with_clock(Box::new(move || *t2.lock().unwrap()));
    g.poll();
    let add = |s: &str| {
        let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
        writeln!(f, "{s}").unwrap();
    };
    add("[1][Log]|[info]\t[PHONESTCORE_HOOK]\t[createVoxelScene new>>>id:islandA 0x1\tref:1]");
    add("[ABDIAG] cached scene paths name='mres_level_runtime_exunity_1.uab' count=40");
    g.poll();
    assert!(!g.probes_seen);
    assert_eq!(g.island_bundle_age(), Some(0.0));
    *t.lock().unwrap() += 8.0;
    assert_eq!(g.island_bundle_age(), Some(8.0));
    // another level's bundle is no island
    add("[ABDIAG] cached scene paths name='mres_level_runtime_exunity_2.uab' count=29");
    g.poll();
    assert_eq!(g.island_bundle_age(), Some(8.0));
    add("[6765.5][Error]|[XGIProbe.Load] GI Probe 数据加载失败。Scene='4109', Config='Level_BW_GrabEggs_BakingConfig', Platform='PC'");
    g.poll();
    assert!(g.probes_seen, "the island's probe line");

    // a new game: a new, shorter log
    std::fs::write(&p, "x\n").unwrap();
    g.poll();
    assert!(!g.probes_seen && g.island_bundle_age().is_none(), "a new game's log starts with nothing seen");
    add("[6796.6][Error]|[XGIProbe.Load] GI Probe 数据加载失败。Scene='a206', Config='', Reason=missing baking config. scene='Level_FB_Random_Map_20056', platform='PC'");
    g.poll();
    assert!(g.probes_seen, "the line naming a Sanctum is a probe line too");
}

/// Up while the setting is known off and the party screen is up; gone once the run starts (the run timer, or the log
/// placing the player on the island or in a Sanctum), once the party screen goes, and while it isn't known off.
#[test]
fn the_hint_is_up_on_the_party_screen_and_goes_when_the_run_starts() {
    let up = Some(Duration::from_millis(400));
    assert!(hint_shows(Some(true), up, false, Place::Unknown));
    assert!(hint_shows(Some(true), up, false, Place::Elsewhere));
    assert!(!hint_shows(Some(true), up, true, Place::Unknown), "the run timer: the run started");
    assert!(!hint_shows(Some(true), up, false, Place::Island), "on the island");
    assert!(!hint_shows(Some(true), up, false, Place::Sanctum));
    assert!(!hint_shows(Some(true), Some(PARTY_UP_FOR + Duration::from_millis(100)), false, Place::Unknown), "the party screen went");
    assert!(!hint_shows(Some(true), None, false, Place::Unknown), "never on the party screen");
    assert!(!hint_shows(Some(false), up, false, Place::Unknown), "known on");
    assert!(!hint_shows(None, up, false, Place::Unknown), "no evidence yet");
}

/// The card stays up while it's wanted and slides off once it isn't; nothing with "Notifications" off or no window.
#[test]
fn the_hint_card_stays_while_wanted() {
    let settings = Arc::new(RwLock::new(Settings::default()));
    let mut toasts = Toasts::new(settings.clone());
    let (accent, client) = (Rgba(0xFF, 0xB0, 0x3B, 255), (0, 0, 1920, 1080));
    let text = "Turn on Baked Global Illumination in Aniimo's Display settings for instant Sanctum maps.";
    toasts.set_hint(Some((text, accent)), client);
    assert!(toasts.hint_up());
    toasts.set_hint(Some((text, accent)), client);
    assert!(toasts.hint_up(), "wanted again each frame: still the same card");
    toasts.set_hint(None, client);
    assert!(!toasts.hint_up(), "let go: sliding off");
    toasts.set_hint(Some((text, accent)), (0, 0, 0, 0));
    assert!(!toasts.hint_up(), "no game window to show it over");
    settings.write().unwrap().show_notifications = false;
    toasts.set_hint(Some((text, accent)), client);
    assert!(!toasts.hint_up(), "Notifications off");
}

/// The hint wraps at spaces, at Thai's zero-width spaces, and between characters where a language has neither.
#[test]
fn the_hint_wraps_in_every_script() {
    let width = |s: &str, size: f64| s.chars().count() as f64 * size * 0.5;
    let room = 14.0 * 15.0 * 0.5; // fourteen characters: the longest word fits
    let en = wrap("Turn on Baked Global Illumination now", 15.0, room, width);
    assert!(en.iter().all(|l| width(l, 15.0) <= room), "{en:?}");
    assert_eq!(en.join(" "), "Turn on Baked Global Illumination now", "nothing lost at the breaks");
    assert_eq!(en, ["Turn on Baked", "Global", "Illumination", "now"]);
    let zh = wrap("在显示设置中开启烘焙全局光照地宫地图即可立即显示", 15.0, room, width);
    assert!(zh.len() > 1 && zh.iter().all(|l| width(l, 15.0) <= room), "{zh:?}");
    assert_eq!(zh.concat(), "在显示设置中开启烘焙全局光照地宫地图即可立即显示");
    let th = wrap("แสง\u{200b}ถาวร\u{200b}ทั่ว\u{200b}ทั้ง\u{200b}ฉาก", 15.0, room, width);
    assert!(th.len() > 1 && th.iter().all(|l| width(l, 15.0) <= room), "{th:?}");
}

/// The text quotes the switch and its tab as the game names them, in every language the game ships, and every
/// language has the sentence with both.
#[test]
fn the_hint_names_the_games_own_switch_in_every_language() {
    let _turn = LANG.lock().unwrap_or_else(|e| e.into_inner());
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let terms: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("../../app/SanctumHelper/Assets/lang/game_terms.json")).unwrap()).unwrap();
    for (code, _) in alogs_sanctum::lang::LANGUAGES {
        for key in ["BakedGlobalIllumination", "DisplaySettingsTab"] {
            let v = terms["terms"][code][key][0].as_str().unwrap_or_else(|| panic!("{code}: no {key}"));
            assert!(!v.trim().is_empty(), "{code} {key}");
        }
        if code == "en" {
            continue;
        }
        let own: HashMap<String, String> = serde_json::from_str(&std::fs::read_to_string(root.join(format!("lang/{code}.json"))).unwrap()).unwrap();
        let s = own.get("Turn on {0} in Aniimo's {1} settings for instant Sanctum maps.").unwrap_or_else(|| panic!("{code}: no translation"));
        assert!(s.contains("{0}") && s.contains("{1}"), "{code}: {s}");
    }
    assert_eq!(terms["terms"]["en"]["BakedGlobalIllumination"][0], "Baked Global Illumination");
    assert_eq!(terms["terms"]["en"]["DisplaySettingsTab"][0], "Display");
    assert_eq!(terms["terms"]["de_DE"]["BakedGlobalIllumination"][0], "Vorberechnete globale Beleuchtung");
    let mut t: HashMap<String, HashMap<String, Vec<String>>> = HashMap::new();
    t.insert("en".into(), [("BakedGlobalIllumination".to_string(), vec!["Baked Global Illumination".to_string()]), ("DisplaySettingsTab".to_string(), vec!["Display".to_string()])].into_iter().collect());
    alogs_sanctum::lang::set_terms(t);
    assert_eq!(hint_text(), "Turn on Baked Global Illumination in Aniimo's Display settings for instant Sanctum maps.");
}

/// In every language the game ships, the hint (the game's own words for the switch and tab, in the sentence) fits its
/// card: at most four lines at its size. BAKED_GI_PNG=<folder> writes each card as a picture to look at.
#[test]
fn the_hint_fits_its_card_in_every_language() {
    let _turn = LANG.lock().unwrap_or_else(|e| e.into_inner());
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app/SanctumHelper/Assets");
    for (code, _) in alogs_sanctum::lang::LANGUAGES {
        alogs_sanctum::lang::init(&assets, code, code);
        let text = hint_text();
        assert!(!text.contains("{0}") && !text.contains("{1}"), "{code}: {text}");
        let (w, h, px, took) = alogs_sanctum::notices::hint_image(&text, Rgba(0xFF, 0xB0, 0x3B, 255)).unwrap();
        assert!(took <= 4, "{code}: {took} lines: {text}");
        if let Ok(dir) = std::env::var("BAKED_GI_PNG") {
            let mut e = png::Encoder::new(std::fs::File::create(PathBuf::from(dir).join(format!("hint-{code}.png"))).unwrap(), w, h);
            e.set_color(png::ColorType::Rgba);
            e.write_header().unwrap().write_image_data(&px).unwrap();
        }
    }
    alogs_sanctum::lang::init(&assets, "en", "en");
}
