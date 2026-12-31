//! The Sanctum by the bundle the game loads its level from (engine/named.rs `layout_from_bundle`). Needs the game
//! installed and Sanctum Helper's own assets, so it is run by hand: `cargo test --test level_bundle -- --ignored`.
//! The engine, with no game window and so no picture at all, takes the one Sanctum of a bundle the game's log names
//! as the Sanctum loads; where the bundle holds several, or its count is not this build's, it takes none.

use alogs_sanctum::engine::Engine;
use alogs_sanctum::game_layouts::Levels;
use alogs_sanctum::game_log::Place;
use alogs_sanctum::input::KeyHook;
use alogs_sanctum::layout_db::LayoutDb;
use alogs_sanctum::settings::Settings;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

fn wait_until(secs: f64, mut ok: impl FnMut() -> bool) -> bool {
    let t = Instant::now();
    while t.elapsed().as_secs_f64() < secs {
        if ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    ok()
}

#[test]
#[ignore]
fn the_engine_takes_the_only_sanctum_of_the_bundle_the_log_names() {
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app/SanctumHelper/Assets");
    let db = Arc::new(LayoutDb::load(&assets).unwrap());
    let levels = Levels::read(None).expect("no installed game");
    let places = levels.places().expect("the island's bundle and the loading screen's in the manifest");
    eprintln!("the island's level is in {}, the loading screen in {}, Sanctums in {:?}", places.island, places.loading, places.sanctums);
    assert!(places.sure);
    let with_maps = |scenes: &[i64]| db.layouts.iter().filter(|l| !l.is_island() && scenes.contains(&l.scene)).map(|l| l.number).collect::<Vec<_>>();
    let (one, &(one_count, ref one_scenes)) = levels.bundles.iter().find(|b| with_maps(&b.1.1).len() == 1).expect("no bundle with one Sanctum");
    let (several, &(several_count, ref several_scenes)) = levels.bundles.iter().find(|b| with_maps(&b.1.1).len() > 1).expect("no bundle with several");
    let wanted = with_maps(one_scenes)[0];
    eprintln!("build {}: {one} holds Layout {wanted} alone, {several} holds {:?}", levels.version, with_maps(several_scenes));

    let dir = std::env::temp_dir().join(format!("alogs-engine-bundle-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // SAFETY: set before any thread of this test binary reads it (the only test here)
    unsafe { std::env::set_var("SANCTUM_DIR", &dir) };
    let log = dir.join("Player.log");
    std::fs::write(&log, "made-up log line\n").unwrap();
    let add = |s: &str| {
        let mut f = std::fs::OpenOptions::new().append(true).open(&log).unwrap();
        writeln!(f, "{s}").unwrap();
    };
    let s = Settings { window_title: "no window is called this 9c1e".into(), ..Default::default() };
    let e = {
        let mut e = Engine::new(db.clone(), Arc::new(RwLock::new(s)), Arc::new(KeyHook::new(0x7B)), Some(log.clone()));
        e.start();
        e
    };
    let read = || std::fs::read_to_string(dir.join("log.txt")).unwrap_or_default();
    let mut run = 0;
    let mut into_a_sanctum = |bundle: &str, count: usize| {
        run += 1;
        add("connect to worldx-eu-prod-line-01");
        add(&format!("createVoxelScene new>>>id:lobby{run}"));
        add(&format!("connect to worldx-eu-prod-dungeon-0{run}"));
        add(&format!("createVoxelScene new>>>id:island{run}"));
        assert!(wait_until(8.0, || e.status().game_log_place == Some(Place::Island) && e.status().layout.is_none()), "run {run}: {:?}", e.status().game_log_place);
        add(&format!("createVoxelScene new>>>id:sanctum{run}"));
        std::thread::sleep(Duration::from_millis(700));
        add("[ABDIAG] cached scene paths name='xpt21_mres_exunity_0.uab' count=1");
        add(&format!("[ABDIAG] cached scene paths name='{bundle}.uab' count={count}"));
        Instant::now()
    };
    // the bundle with one Sanctum: taken as its line comes, with no name and no picture
    let named_at = into_a_sanctum(one, one_count);
    let locked = wait_until(4.0, || e.status().layout == Some(wanted));
    let (took, st) = (named_at.elapsed().as_secs_f64(), e.status());
    // a bundle with several: none is taken, the minimap is to choose among them
    into_a_sanctum(several, several_count);
    let narrowed = wait_until(4.0, || read().matches("the Sanctum's level was loaded from").count() == 2);
    std::thread::sleep(Duration::from_millis(600));
    let st2 = e.status();
    // the first bundle again, but with another count than this build's manifest has for it: it says nothing
    into_a_sanctum(one, one_count + 1);
    std::thread::sleep(Duration::from_millis(2500));
    let st3 = e.status();
    drop(e);
    let written = read();
    std::fs::remove_dir_all(&dir).ok();
    assert!(locked, "layout {:?} via {:?}, wanted {wanted}\n{written}", st.layout, st.layout_source);
    assert_eq!(st.layout_source, "level bundle");
    assert!(took < 3.0, "known {took:.2} s after the log named the bundle");
    assert!(narrowed, "{written}");
    assert_eq!(st2.layout, None, "several Sanctums in the bundle: none taken from the log alone\n{written}");
    assert_eq!(st3.layout, None, "a count that is not this build's: nothing taken\n{written}");
    assert_eq!(written.matches("the Sanctum's level was loaded from").count(), 2, "{written}");
    eprintln!("the layout was known {took:.2} s after the log named the bundle");
}
