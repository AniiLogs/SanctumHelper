//! Where the game log says you are, on a made-up log: an Egg Heist run's island, its Sanctum and the scene it names;
//! an Interlink room in between is elsewhere; a homeland is a homeland.

use alogs_sanctum::game_log::{GameLog, Place};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

#[test]
fn a_run_is_followed_through_the_log() {
    let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sanctum-player.log");
    std::fs::write(&p, "start\n").unwrap();
    let t = Arc::new(Mutex::new(100.0));
    let t2 = t.clone();
    let mut g = GameLog::new(Some(p.clone())).with_clock(Box::new(move || *t2.lock().unwrap()));
    g.poll(); // caught up
    let add = |s: &str| { let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap(); writeln!(f, "{s}").unwrap(); };
    add("connect to worldx-eu-prod-line-01");
    add("createVoxelScene new>>>id:lobby1");
    g.poll();
    assert_eq!(g.place, Place::Elsewhere);
    add("connect to worldx-eu-prod-dungeon-07");
    add("createVoxelScene new>>>id:islandA");
    g.poll();
    assert_eq!(g.place, Place::Elsewhere, "waiting for an Interlink scene that doesn't come");
    *t.lock().unwrap() += 4.0;
    g.poll();
    assert_eq!(g.place, Place::Island);
    assert_eq!(g.run_id(), Some("islandA"));
    add("createVoxelScene new>>>id:sanctumB");
    add("[warn] scene='Level_FB_Random_Map_20032' light probes missing");
    g.poll();
    assert_eq!(g.place, Place::Sanctum);
    assert_eq!(g.sanctum_scene, Some(20032));
    assert_eq!(g.named_sanctum(), Some((20032, 0.0)), "named just now");
    *t.lock().unwrap() += 20.0;
    assert_eq!(g.named_sanctum(), Some((20032, 20.0)));
    add("createVoxelScene new>>>id:islandA");
    g.poll();
    assert_eq!(g.place, Place::Island);
    assert_eq!(g.named_sanctum(), None, "out on the island no Sanctum is named");
    add("connect to worldx-eu-prod-dungeon-03");
    add("createVoxelScene new>>>id:roomZ");
    add("loading fb_bossrush_room_02");
    g.poll();
    assert_eq!(g.place, Place::Elsewhere);
    add("connect to worldx-eu-prod-singleworld-02");
    add("createVoxelScene new>>>id:100-1234-550");
    g.poll();
    assert_eq!(g.place, Place::Homeland);
    assert!(g.changes.contains(&(Place::Island, true)), "{:?}", g.changes);
}

/// The game's light-probe loader names the Sanctum's scene; its wording changed between game builds. The first
/// wording read, and the newer one as seen for the lobby (the scene is an id there, the level is in Config= and in
/// the data's folder), all give the scene. A line that only mentions a Sanctum scene some other way never does: it is
/// kept as words for the helper's log.
#[test]
fn the_scene_is_read_in_each_wording_of_the_loader() {
    let enter = ["connect to worldx-eu-prod-line-01", "createVoxelScene new>>>id:lobby1", "connect to worldx-eu-prod-dungeon-07", "createVoxelScene new>>>id:islandA", "createVoxelScene new>>>id:sanctumB"];
    let named = |name: &str, tag: &str| {
        let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("sanctum-player-wording-{tag}.log"));
        std::fs::write(&p, enter.join("\n") + "\n" + name + "\n").unwrap();
        let mut g = GameLog::new(Some(p));
        g.poll();
        assert_eq!(g.place, Place::Sanctum, "{tag}");
        (g.sanctum_scene, g.sanctum_mention)
    };
    assert_eq!(named("[warn] scene='Level_FB_Random_Map_20054' light probes missing", "first").0, Some(20054));
    let newer = "[98.7158][Error]|[XGIProbe.Load] GI Probe load failed. Scene='0f3a9c', Config='Level_FB_Random_Map_20054_BakingConfig', Platform='PC', BrickData='', Reason=none";
    assert_eq!(named(newer, "config").0, Some(20054));
    let folder = "[98.7158][Error]|[XGIProbe.Load] GI Probe load failed. Scene='0f3a9c', Config='', BrickData='C:/Games/Aniimo/AssetsExtra/raw/xrenderPC/Level_FB_Random_Map_20054/XGIProbe/CellBricksData.bytes'";
    assert_eq!(named(folder, "folder").0, Some(20054));
    let runtime = folder.replace("xrenderPC/Level_FB", "xrenderPC/RuntimeLevel_FB");
    assert_eq!(named(&runtime, "runtime").0, Some(20054));
    // some other line about a Sanctum scene: not the name, kept as words (and of a path, nothing above its folder)
    let (scene, words) = named("Unloading C:/Users/someone/cache/Level_FB_Random_Map_20032_lod.uab (3 objects)", "other");
    assert_eq!(scene, None);
    assert_eq!(words.as_deref(), Some("/Level_FB_Random_Map_20032_lod.uab (3 objects)"));
    // out on the island nothing is read at all
    let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sanctum-player-wording-island.log");
    std::fs::write(&p, enter[..4].join("\n") + "\n" + newer + "\n").unwrap();
    let mut g = GameLog::new(Some(p));
    g.poll();
    assert_eq!((g.sanctum_scene, g.sanctum_mention.clone()), (None, None));
}

/// A real Player.log replayed line by line with its own clock (ALOGS_PLAYER_LOG; run by hand): prints every change of
/// place with the log's time, each Sanctum name read and each mention not read. Places, times and scene numbers only.
#[test]
#[ignore]
fn replay_of_a_real_log() {
    let Some(src) = std::env::var_os("ALOGS_PLAYER_LOG") else {
        eprintln!("skipped: ALOGS_PLAYER_LOG not set");
        return;
    };
    let text = String::from_utf8_lossy(&std::fs::read(src).unwrap()).into_owned();
    let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sanctum-player-replay.log");
    std::fs::write(&p, "start\n").unwrap();
    let t = Arc::new(Mutex::new(0.0));
    let t2 = t.clone();
    let mut g = GameLog::new(Some(p.clone())).with_clock(Box::new(move || *t2.lock().unwrap()));
    g.poll();
    let stamp = regex::Regex::new(r"^\[(\d+\.\d+)\]\[").unwrap();
    let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
    let (mut named, mut said, mut lines, mut kept) = (None, None, 0, 0);
    for line in text.lines() {
        lines += 1;
        // only the lines the reader acts on are written (the rest is most of a log and changes nothing)
        if !["connect to worldx-", "createVoxelScene", "Level_FB_Random_Map_", "Level_BW_GrabEggs", "fb_bossrush", "fb_roguelike"].iter().any(|k| line.contains(k)) {
            continue;
        }
        kept += 1;
        // the log's own time: what waited (the 3 s an Interlink scene is given to be named) settles before the line
        if let Some(m) = stamp.captures(line) {
            *t.lock().unwrap() = m[1].parse::<f64>().unwrap();
            g.poll();
        }
        writeln!(f, "{line}").unwrap();
        g.poll();
        let at = *t.lock().unwrap();
        for (place, new_run) in std::mem::take(&mut g.changes) {
            eprintln!("{at:9.1} s  {place:?}{}", if new_run { " (new run)" } else { "" });
        }
        if g.sanctum_scene != named {
            named = g.sanctum_scene;
            eprintln!("{at:9.1} s  Sanctum named: {named:?}");
        }
        if g.sanctum_mention != said {
            said = g.sanctum_mention.clone();
            eprintln!("{at:9.1} s  mention not read: {said:?}");
        }
    }
    *t.lock().unwrap() += 3.5;
    g.poll();
    for (place, new_run) in std::mem::take(&mut g.changes) {
        eprintln!("   at the end  {place:?}{}", if new_run { " (new run)" } else { "" });
    }
    eprintln!("{lines} lines, {kept} of them the reader's; it ends in {:?}", g.place);
}

/// Sanctum Helper started in the middle of a run: the log already holds the Sanctum and its name. The name still
/// says which layout it is, but not that the player stands at the door: it counts as named long ago.
#[test]
fn a_name_read_while_catching_up_is_old() {
    let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sanctum-player-midrun.log");
    let lines = [
        "connect to worldx-eu-prod-line-01",
        "createVoxelScene new>>>id:lobby1",
        "connect to worldx-eu-prod-dungeon-07",
        "createVoxelScene new>>>id:islandA",
        "createVoxelScene new>>>id:sanctumB",
        "[warn] scene='Level_FB_Random_Map_20054' light probes missing",
    ];
    std::fs::write(&p, lines.join("\n") + "\n").unwrap();
    let t = Arc::new(Mutex::new(5000.0));
    let t2 = t.clone();
    let mut g = GameLog::new(Some(p.clone())).with_clock(Box::new(move || *t2.lock().unwrap()));
    g.poll();
    assert_eq!(g.place, Place::Sanctum);
    let (scene, age) = g.named_sanctum().unwrap();
    assert_eq!(scene, 20054);
    assert!(age > 1000.0, "{age}");
    assert!(g.changes.is_empty(), "what the log already held is the starting point, not news: {:?}", g.changes);
    // the same Sanctum named again, live (gone out and back in): fresh
    let add = |s: &str| { let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap(); writeln!(f, "{s}").unwrap(); };
    add("createVoxelScene new>>>id:islandA");
    add("createVoxelScene new>>>id:sanctumB");
    add("[warn] scene='Level_FB_Random_Map_20054' light probes missing");
    g.poll();
    assert_eq!(g.named_sanctum(), Some((20054, 0.0)));
}

/// Europe's servers are named the other way round (`eu-prod-ms.worldx-gate.<domain>` for the message server in the
/// game's Network/conf.json): a run there is followed the same way.
#[test]
fn a_run_on_europe_servers_is_followed() {
    let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sanctum-player-eu.log");
    std::fs::write(&p, "start\n").unwrap();
    let t = Arc::new(Mutex::new(100.0));
    let t2 = t.clone();
    let mut g = GameLog::new(Some(p.clone())).with_clock(Box::new(move || *t2.lock().unwrap()));
    g.poll();
    let add = |s: &str| { let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap(); writeln!(f, "{s}").unwrap(); };
    add("client 0x1a3 connect to eu-prod-ms.worldx-gate.example.com 10000]");
    add("client 0x1e0 connect to eu-prod-line-2001.worldx-gate.example.com 21000]");
    add("createVoxelScene new>>>id:lobby1");
    g.poll();
    assert_eq!(g.place, Place::Elsewhere);
    add("client 0x1e1 connect to eu-prod-dungeon-3000.worldx-gate.example.com 21000]");
    add("createVoxelScene new>>>id:islandA");
    g.poll();
    *t.lock().unwrap() += 4.0;
    g.poll();
    assert_eq!(g.place, Place::Island);
    add("createVoxelScene new>>>id:sanctumB");
    g.poll();
    assert_eq!(g.place, Place::Sanctum);
    add("client 0x1e2 connect to eu-prod-singleworld-1002.worldx-gate.example.com 21000]");
    add("createVoxelScene new>>>id:100-1234-550");
    g.poll();
    assert_eq!(g.place, Place::Homeland);
}

/// Since the game's 10 Dec 2026 update (build 4157649) the only connects are at sign-in (the message servers and
/// `worldx-us-prod-shared-gate`); no area's server is named. The island is known by its level loading right after its
/// scene, the Sanctum is the next scene, and a scene that is neither ends the run. Order and wording as in a run on
/// that build (11 Dec), ids made up.
#[test]
fn a_run_with_no_server_connects_is_followed() {
    let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sanctum-player-4157649.log");
    std::fs::write(&p, "start\n").unwrap();
    let t = Arc::new(Mutex::new(100.0));
    let t2 = t.clone();
    let mut g = GameLog::new(Some(p.clone())).with_clock(Box::new(move || *t2.lock().unwrap()));
    g.poll();
    let add = |s: &str| { let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap(); writeln!(f, "{s}").unwrap(); };
    let scene = |id: &str| format!("[info]\t[PHONESTCORE_HOOK]\t[createVoxelScene new>>>id:{id} 0x23ca7082dd0\tref:1]\t[SpaceManagerC.cpp:78(logic::SpaceManagerC::createVoxelScene)]");
    add("[client 0x17c10fee8a0 connect to 47.245.180.147 10000]");
    add("[client 0x17c10fee6a0 connect to worldx-us-prod-ms-gate-close.example.com 10000]");
    add("[client 0x17c10fee6a0 connect to worldx-us-prod-shared-gate.example.com 20000]");
    add(&scene("axWorld1"));
    g.poll();
    *t.lock().unwrap() += 4.0;
    g.poll();
    assert_eq!(g.place, Place::Elsewhere);
    add(&scene("axIsland1"));
    add("[ABDIAG] cached scene paths name='mres_level_runtime_exunity_1.uab' count=40");
    add("[89.0860][Error]|[XGIProbe.Load] GI Probe load failed. Scene='410983af', Config='Level_BW_GrabEggs_BakingConfig', Platform='PC'");
    g.poll();
    *t.lock().unwrap() += 4.0;
    g.poll();
    assert_eq!(g.place, Place::Island);
    assert_eq!(g.run_id(), Some("axIsland1"));
    add(&scene("axSanctum1"));
    add("[113.6826][Error]|[XGIProbe.Load] GI Probe load failed. Scene='a2065929', Config='', Reason=missing baking config. scene='Level_FB_Random_Map_20056'");
    g.poll();
    assert_eq!(g.place, Place::Sanctum);
    assert_eq!(g.sanctum_scene, Some(20056));
    add(&scene("axIsland1"));
    g.poll();
    assert_eq!(g.place, Place::Island, "back out on the same island: no level line this time");
    add(&scene("axWorld2"));
    g.poll();
    *t.lock().unwrap() += 4.0;
    g.poll();
    assert_eq!(g.place, Place::Elsewhere, "a scene that is neither the island nor the Sanctum ends the run");
    add(&scene("axIsland2"));
    add("Config='Level_BW_GrabEggs_BakingConfig'");
    g.poll();
    *t.lock().unwrap() += 4.0;
    g.poll();
    assert_eq!(g.place, Place::Island);
    assert_eq!(g.run_id(), Some("axIsland2"), "the next run");
    add(&scene("100-1234-550"));
    g.poll();
    assert_eq!(g.place, Place::Homeland);
    assert_eq!(g.changes.iter().filter(|c| **c == (Place::Island, true)).count(), 2, "{:?}", g.changes);
}

/// The game logs its web downloads as `connect to http://worldx-...` too, even inside a match (assets, ClientInfo):
/// those are no change of server, so the Sanctum after one is still the run's Sanctum.
#[test]
fn web_downloads_in_a_run_are_no_server_change() {
    let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sanctum-player-http.log");
    std::fs::write(&p, "start\n").unwrap();
    let t = Arc::new(Mutex::new(100.0));
    let t2 = t.clone();
    let mut g = GameLog::new(Some(p.clone())).with_clock(Box::new(move || *t2.lock().unwrap()));
    g.poll();
    let add = |s: &str| { let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap(); writeln!(f, "{s}").unwrap(); };
    add("client 0x1e1 connect to worldx-ap-prod-dungeon-3000-gate.example.com 21000]");
    add("createVoxelScene new>>>id:islandA");
    g.poll();
    *t.lock().unwrap() += 4.0;
    g.poll();
    assert_eq!(g.place, Place::Island);
    add("[0x7a1 connect to http://worldx-global-assets.example.com/prod/ClientInfo/x_client_info_bin]");
    add("[0x7a2 connect to http://worldx-office-api.example.com/api/information/list]");
    add("createVoxelScene new>>>id:sanctumB");
    g.poll();
    assert_eq!(g.place, Place::Sanctum);
}

/// The scene bundle the game says it loaded is kept, with the place, for the helper's log (live lines only).
#[test]
fn scene_bundles_are_noted_with_the_place() {
    let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sanctum-player-bundles.log");
    std::fs::write(&p, "[ABDIAG] cached scene paths name='mres_level_runtime_exunity_2.uab' count=29\n").unwrap();
    let t = Arc::new(Mutex::new(100.0));
    let t2 = t.clone();
    let mut g = GameLog::new(Some(p.clone())).with_clock(Box::new(move || *t2.lock().unwrap()));
    g.poll();
    assert!(g.scene_bundles.is_empty(), "lines read while catching up are old");
    let add = |s: &str| { let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap(); writeln!(f, "{s}").unwrap(); };
    add("connect to worldx-eu-prod-dungeon-07");
    add("createVoxelScene new>>>id:islandA");
    g.poll();
    *t.lock().unwrap() += 4.0;
    g.poll();
    add("createVoxelScene new>>>id:sanctumB");
    add("[ABDIAG] cached scene paths name='mres_level_runtime_exunity_0.uab' count=25");
    add("[ABDIAG] cached scene paths name='xpt21_mres_exunity_0.uab' count=1");
    g.poll();
    assert_eq!(g.place, Place::Sanctum);
    assert_eq!(g.scene_bundles, vec![("mres_level_runtime_exunity_0".to_string(), Place::Sanctum)]);
    // every bundle of scenes loaded since the player came into this Sanctum, with the count the game gave: its level is
    // in one of them (one Sanctum's of build 4192295 is in a bundle with another kind of name)
    add("[ABDIAG] cached scene paths name='ar_leve_randomleve_level__10d262df_uni_4.uab' count=1");
    g.poll();
    let loads: Vec<(&str, usize)> = g.sanctum_loads.iter().map(|l| (l.0.as_str(), l.1)).collect();
    assert_eq!(loads, vec![("mres_level_runtime_exunity_0", 25), ("xpt21_mres_exunity_0", 1), ("ar_leve_randomleve_level__10d262df_uni_4", 1)]);
    assert!(g.sanctum_loads.iter().all(|l| l.2 == 104.0), "when the log said so");
    // a bundle loaded later in the visit is something else's
    *t.lock().unwrap() += 10.0;
    add("[ABDIAG] cached scene paths name='mres_level_runtime_exunity_2.uab' count=29");
    g.poll();
    assert_eq!(g.sanctum_loads.len(), 3);
    // out on the island again: what was loaded for the Sanctum says nothing of the next place
    add("createVoxelScene new>>>id:islandA");
    add("[ABDIAG] cached scene paths name='mres_level_runtime_exunity_1.uab' count=40");
    g.poll();
    assert_eq!(g.place, Place::Island);
    assert!(g.sanctum_loads.is_empty());
}

/// A PC on build 4157649 whose log names no area's server and writes no light-probe level lines (11 Dec 2026): the log
/// can't tell a run from anywhere else, so its "elsewhere" is no news and the screen decides. A level line, or a connect
/// to an area's server, makes it tell again; a new log (the game restarted) starts over. Order and wording as in such a
/// log, ids made up.
#[test]
fn a_log_that_names_no_area_leaves_it_to_the_screen() {
    let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sanctum-player-blind.log");
    std::fs::write(&p, "start\n").unwrap();
    let t = Arc::new(Mutex::new(100.0));
    let t2 = t.clone();
    let mut g = GameLog::new(Some(p.clone())).with_clock(Box::new(move || *t2.lock().unwrap()));
    g.poll();
    let add = |s: &str| { let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap(); writeln!(f, "{s}").unwrap(); };
    let scene = |id: &str| format!("[info]\t[PHONESTCORE_HOOK]\t[createVoxelScene new>>>id:{id} 0x24e1b763490\tref:1]\t[SpaceManagerC.cpp:78(logic::SpaceManagerC::createVoxelScene)]");
    add("[client 0x24feba43610 connect to worldx-us-prod-ms-gate-close.example.com 10000]");
    add("[client 0x24f4778e9d0 connect to worldx-us-prod-shared-gate.example.com 20000]");
    add("[0x254c53aa970 connect to http://worldx-global-assets.example.com:443/…]");
    add(&scene("100-1234-550"));
    add("[ABDIAG] cached scene paths name='mres_level_runtime_exunity_1.uab' count=40");
    add(&scene("axIsland1"));
    add(&scene("axSanctum1"));
    add("[ABDIAG] cached scene paths name='mres_level_runtime_exunity_4.uab' count=8");
    g.poll();
    *t.lock().unwrap() += 4.0;
    g.poll();
    assert!(!g.tells_areas(), "no area server and no level line: the log can't tell");
    assert_eq!(g.place, Place::Elsewhere);
    add(&scene("axIsland2"));
    add("Config='Level_BW_GrabEggs_BakingConfig'");
    g.poll();
    *t.lock().unwrap() += 4.0;
    g.poll();
    assert!(g.tells_areas(), "the island's level line");
    assert_eq!(g.place, Place::Island);
    // the game restarts: a new, shorter log
    std::fs::write(&p, "start\n").unwrap();
    g.poll();
    assert!(!g.tells_areas(), "a new log starts over");
    add("[client 0x1 connect to worldx-us-prod-line-01-gate.example.com 21000]");
    g.poll();
    assert!(g.tells_areas(), "an area's server named");
}

/// Order, wording and times (the game's clock) as in a report of 18 Dec 2026, ids made up: back in the lobby after a
/// run, the island left still wrote its line 0.14 s after the lobby's scene. The lobby was then this "run's" island, the
/// next match's island its Sanctum, and the match's own Sanctum was followed nowhere.
#[test]
fn the_old_islands_late_line_doesnt_make_the_lobby_an_island() {
    for lobby_names_its_level in [true, false] {
        let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("sanctum-player-late-line-{lobby_names_its_level}.log"));
        std::fs::write(&p, "start\n").unwrap();
        let t = Arc::new(Mutex::new(100.0));
        let t2 = t.clone();
        let mut g = GameLog::new(Some(p.clone())).with_clock(Box::new(move || *t2.lock().unwrap()));
        g.poll();
        let add = |s: &str| { let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap(); writeln!(f, "{s}").unwrap(); };
        let scene = |up: &str, id: &str| format!("[{up}][Log]|[info]\t[PHONESTCORE_HOOK]\t[createVoxelScene new>>>id:{id} 0x1\tref:1]");
        let level = |up: &str, config: &str, reason: &str| format!("[{up}][Error]|[XGIProbe.Load] GI Probe load failed. Scene='1', Config='{config}', Platform='PC'{reason}");
        let island = "Level_BW_GrabEggs_BakingConfig";
        let wait = |g: &mut GameLog| { g.poll(); *t.lock().unwrap() += 4.0; g.poll(); };
        add("[127.8960][Log]|[client 0x1 connect to worldx-us-prod-shared-gate.example.com 21000]");
        add(&scene("5897.9167", "ayIsland1"));
        add(&level("5899.4074", island, ""));
        wait(&mut g);
        assert_eq!(g.place, Place::Island);
        add(&scene("5928.2835", "aySanctum1"));
        wait(&mut g);
        assert_eq!(g.place, Place::Sanctum);
        add(&scene("6725.2173", "ayIsland1"));
        wait(&mut g);
        assert_eq!(g.place, Place::Island);
        add(&scene("6767.0467", "axLobby"));
        add(&level("6767.1834", island, ""));
        if lobby_names_its_level {
            add(&level("6768.3534", "Level_BW_Ark_BakingConfig", ""));
        }
        wait(&mut g);
        assert_eq!(g.place, Place::Elsewhere, "the lobby");
        add(&scene("6977.6996", "ayIsland2"));
        add(&level("6979.6140", island, ""));
        wait(&mut g);
        assert_eq!(g.place, Place::Island);
        assert_eq!(g.run_id(), Some("ayIsland2"));
        add(&scene("7006.6559", "aySanctum2"));
        add(&level("7007.7639", "", ", Reason=missing baking config. scene='Level_FB_Random_Map_20031'"));
        wait(&mut g);
        assert_eq!(g.place, Place::Sanctum);
        assert_eq!(g.sanctum_scene, Some(20031));
    }
}

/// The island left before any Sanctum: the next place isn't the Sanctum when it names a level of its own.
#[test]
fn the_lobby_after_only_the_island_is_no_sanctum() {
    let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sanctum-player-island-only.log");
    std::fs::write(&p, "start\n").unwrap();
    let t = Arc::new(Mutex::new(100.0));
    let t2 = t.clone();
    let mut g = GameLog::new(Some(p.clone())).with_clock(Box::new(move || *t2.lock().unwrap()));
    g.poll();
    let add = |s: &str| { let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap(); writeln!(f, "{s}").unwrap(); };
    add("[10.0][Log]|[createVoxelScene new>>>id:ayIsland1 0x1]");
    add("[12.0][Error]|[XGIProbe.Load] failed. Config='Level_BW_GrabEggs_BakingConfig'");
    g.poll();
    *t.lock().unwrap() += 4.0;
    g.poll();
    assert_eq!(g.place, Place::Island);
    add("[60.0][Log]|[createVoxelScene new>>>id:axLobby 0x1]");
    add("[61.3][Error]|[XGIProbe.Load] failed. Config='Level_BW_Ark_BakingConfig'");
    g.poll();
    assert_eq!(g.place, Place::Elsewhere);
    *t.lock().unwrap() += 4.0;
    g.poll();
    assert_eq!(g.place, Place::Elsewhere);
}
