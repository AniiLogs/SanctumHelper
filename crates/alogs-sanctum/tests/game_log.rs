//! Where the game log says you are, on a made-up log: an Egg Heist run's island, its Sanctum and the scene it names;
//! an Interlink room in between is elsewhere; a homeland is a homeland.

use alogs_sanctum::game_log::{Bundles, GameLog, Place, Tells};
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

/// A made-up log and its own clock.
struct Made {
    path: PathBuf,
    clock: Arc<Mutex<f64>>,
    log: GameLog,
}

const LOADING: &str = "xpt21_mres_exunity_0";
const WORLD: &str = "xpt26_mres_exunity_0";
const ISLAND: &str = "mres_level_runtime_exunity_1";
const SANCTUM: &str = "mres_level_runtime_exunity_2";

impl Made {
    fn new(tag: &str, sure: bool) -> Made {
        let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("sanctum-player-{tag}.log"));
        std::fs::write(&path, "start\n").unwrap();
        let clock = Arc::new(Mutex::new(100.0));
        let c = clock.clone();
        let mut log = GameLog::new(Some(path.clone())).with_clock(Box::new(move || *c.lock().unwrap()));
        if sure {
            log.set_bundles(installed());
        }
        log.poll();
        Made { path, clock, log }
    }
    fn add(&self, line: &str) {
        writeln!(std::fs::OpenOptions::new().append(true).open(&self.path).unwrap(), "{line}").unwrap();
    }
    /// A scene made, then the bundles loaded for it, each read as it comes; and the place seconds later.
    fn scene(&mut self, id: &str, bundles: &[&str], named: &str) -> Place {
        self.add(&format!("[info]\t[createVoxelScene new>>>id:{id} 0x1\tref:1]"));
        self.log.poll();
        for b in bundles {
            self.add(&format!("[ABDIAG] cached scene paths name='{b}.uab' count=9"));
            self.log.poll();
        }
        if !named.is_empty() {
            self.add(&format!("[XGIProbe.Load] GI Probe load failed. Config='{named}_BakingConfig'"));
        }
        self.wait(8.0)
    }
    fn wait(&mut self, s: f64) -> Place {
        self.log.poll();
        *self.clock.lock().unwrap() += s;
        self.log.poll();
        self.log.place
    }
}

fn installed() -> Bundles {
    // (as in build 4263658)
    let sanctums = (0..=5).map(|n| format!("mres_level_runtime_exunity_{n}")).chain(["ar_leve_randomleve_level__10d262df_uni_4".to_string()]).collect();
    Bundles { sanctums, sure: true, ..Bundles::default() }
}

/// With the game's Baked Global Illumination off its log names no level at all, only the bundles loaded (order as in
/// players' logs of December 2026, ids made up): a run is followed by those. Nothing else is taken for one.
#[test]
fn a_run_is_known_by_the_levels_loaded() {
    let mut m = Made::new("by-levels", true);
    assert_eq!(m.log.tells(), Tells::Nothing);
    // signing in: the loading screen comes before the first scene, whose level follows it (here the homeland's)
    m.add(&format!("[ABDIAG] cached scene paths name='{LOADING}.uab' count=1\n[ABDIAG] cached scene paths name='xpt22_mres_exunity_0.uab' count=1"));
    m.add("[client 0x1 connect to worldx-us-prod-shared-gate.example.com 20000]");
    assert_eq!(m.scene("100-1234-550", &[ISLAND], ""), Place::Homeland);
    assert_eq!(m.scene("axIsland0", &[LOADING], ""), Place::Island);
    assert_eq!(m.scene("axSanctum0", &[LOADING, SANCTUM], ""), Place::Sanctum);
    // signed out, and in again on the island
    m.add(&format!("[ABDIAG] cached scene paths name='{LOADING}.uab' count=1\n[ABDIAG] cached scene paths name='xpt22_mres_exunity_0.uab' count=1"));
    assert_eq!(m.scene("axIsland0", &[ISLAND], ""), Place::Island);
    assert_eq!(m.scene("axWorld", &[LOADING, WORLD], ""), Place::Elsewhere);
    assert_eq!(m.log.tells(), Tells::Areas);
    // Pathfinder Challenges, one after another: copies of the open world, no level loaded
    for i in 0..5 {
        assert_eq!(m.scene(&format!("azChallenge{i}"), &[], ""), Place::Elsewhere, "a challenge");
        assert_eq!(m.scene("100-1-3003", &[], ""), Place::Elsewhere);
    }
    // Interlink: its own level, then scene after scene without one
    assert_eq!(m.scene("azInterlink", &[LOADING, "aexp_roguentlv_fb_roguelike_uni_8"], ""), Place::Elsewhere);
    assert_eq!(m.scene("azInterlink", &[], ""), Place::Elsewhere);
    // the homeland is in the island's bundle; so the island after it has only the loading screen
    assert_eq!(m.scene("100-1234-550", &[LOADING, ISLAND], ""), Place::Homeland);
    assert_eq!(m.scene("100-9999-550", &[], ""), Place::Homeland, "another's homeland");
    assert_eq!(m.scene("axIsland1", &[LOADING], ""), Place::Island);
    assert_eq!(m.log.run_id(), Some("axIsland1"));
    assert_eq!(m.scene("axSanctum1", &[LOADING, SANCTUM], ""), Place::Sanctum);
    assert_eq!(m.scene("axIsland1", &[LOADING, ISLAND], ""), Place::Island);
    // a message server connects anew in the middle of it
    m.add("[client 0x1 connect to worldx-us-prod-ms-gate-close.example.com 10000]");
    assert_eq!(m.scene("axSanctum1", &[LOADING, SANCTUM], ""), Place::Sanctum);
    assert_eq!(m.scene("axIsland1", &[LOADING, ISLAND], ""), Place::Island);
    assert_eq!(m.scene("axWorld", &[LOADING, WORLD], ""), Place::Elsewhere);
    // from the world, a Sanctum in the island's own bundle, and home
    assert_eq!(m.scene("axIsland2", &[LOADING, ISLAND], ""), Place::Island);
    assert_eq!(m.scene("axSanctum2", &[LOADING], ""), Place::Sanctum);
    assert_eq!(m.scene("axIsland2", &[LOADING], ""), Place::Island);
    assert_eq!(m.scene("100-1234-550", &[LOADING], ""), Place::Homeland);
    // left before any Sanctum: neither the world nor a copy of one is this run's Sanctum
    assert_eq!(m.scene("axIsland3", &[LOADING], ""), Place::Island);
    assert_eq!(m.scene("axWorld", &[LOADING, WORLD], ""), Place::Elsewhere);
    assert_eq!(m.scene("axIsland4", &[LOADING, ISLAND], ""), Place::Island);
    assert_eq!(m.scene("azCopy", &[], ""), Place::Elsewhere);
    assert_eq!(m.log.changes.iter().filter(|c| **c == (Place::Island, true)).count(), 6, "{:?}", m.log.changes);
}

/// With it on, the island's level is named: another level of the same bundle is not the island, whatever the screen
/// shows. Switched off since (the game's saved settings), the bundle has to do.
#[test]
fn where_levels_are_named_an_unnamed_one_is_no_island() {
    let mut m = Made::new("named-levels", true);
    assert_eq!(m.scene("axWorld", &[LOADING, WORLD], "Level_BW_Ark"), Place::Elsewhere);
    assert_eq!(m.scene("axTemple", &[LOADING, ISLAND], ""), Place::Elsewhere, "another level of that bundle");
    assert_eq!(m.scene("axWorld", &[LOADING, WORLD], ""), Place::Elsewhere);
    assert_eq!(m.scene("axIsland1", &[LOADING, ISLAND], "Level_BW_GrabEggs"), Place::Island);
    assert!(m.log.island_is_named());
    assert_eq!(m.scene("axSanctum1", &[LOADING, SANCTUM], ""), Place::Sanctum);
    assert_eq!(m.scene("axIsland1", &[LOADING, ISLAND], ""), Place::Island, "back: not named again");
    assert_eq!(m.scene("axWorld", &[LOADING, WORLD], ""), Place::Elsewhere);
    // the name late, on a slow PC
    assert_eq!(m.scene("axIsland2", &[LOADING, ISLAND], ""), Place::Elsewhere);
    m.add("Config='Level_BW_GrabEggs_BakingConfig'");
    assert_eq!(m.wait(4.0), Place::Island);
    assert_eq!(m.scene("axWorld", &[LOADING, WORLD], ""), Place::Elsewhere);
    m.log.gi_off = true;
    assert_eq!(m.scene("axIsland3", &[LOADING, ISLAND], ""), Place::Island);
    assert!(!m.log.island_is_named());
    // a challenge's panel read on the screen: not this one, and the next run is followed all the same
    m.log.not_egg_heist();
    m.add(&format!("[ABDIAG] cached scene paths name='{ISLAND}.uab' count=40"));
    assert_eq!(m.wait(4.0), Place::Elsewhere);
    assert_eq!(m.scene("axWorld", &[LOADING, WORLD], ""), Place::Elsewhere);
    assert_eq!(m.scene("axIsland4", &[LOADING, ISLAND], ""), Place::Island);
}

/// Started in the middle: the whole log is read, also one of many MB, and says where the player is.
#[test]
fn started_in_the_middle_the_log_says_where() {
    let mut m = Made::new("middle", true);
    m.scene("axWorld", &[LOADING, WORLD], "");
    m.scene("axIsland1", &[LOADING, ISLAND], "");
    m.scene("axSanctum1", &[LOADING, SANCTUM], "");
    let filler = "Couldn't create a Convex Mesh from source mesh within the maximum polygons limit (256).\n".repeat(120_000);
    m.add(&filler);
    let again = |path: &PathBuf, sure: bool| {
        let mut g = GameLog::new(Some(path.clone()));
        if sure {
            g.set_bundles(installed());
        }
        g.poll();
        assert!(g.changes.is_empty(), "the starting point, no news: {:?}", g.changes);
        (g.place, g.run_id().map(str::to_string))
    };
    assert!(std::fs::metadata(&m.path).unwrap().len() > 8 << 20);
    for sure in [true, false] {
        assert_eq!(again(&m.path, sure), (Place::Sanctum, Some("axIsland1".into())));
    }
    m.scene("axIsland1", &[LOADING, ISLAND], "");
    assert_eq!(again(&m.path, true).0, Place::Island);
    m.scene("axWorld", &[LOADING, WORLD], "");
    m.scene("azChallenge", &[], "");
    assert_eq!(again(&m.path, true), (Place::Elsewhere, None));
}

/// A game update gives the bundles other names: read from the installed game after the log was, they have it read
/// again.
#[test]
fn other_bundle_names_have_the_log_read_again() {
    let mut m = Made::new("renamed", false);
    let new = Bundles { loading: "xpt31_loading".into(), island: "levels_7".into(), sanctums: vec!["levels_8".into()], sure: true };
    m.scene("axWorld", &["xpt31_loading", "xpt36_world"], "");
    m.scene("axIsland1", &["xpt31_loading", "levels_7"], "");
    assert_eq!(m.scene("axSanctum1", &["xpt31_loading", "levels_8"], ""), Place::Elsewhere);
    assert_eq!(m.log.tells(), Tells::Blind);
    m.log.set_bundles(new);
    assert_eq!(m.wait(4.0), Place::Sanctum);
    assert_eq!(m.log.run_id(), Some("axIsland1"));
}

/// A log that can't be read, or names no scene, leaves it to the screen; one that names scenes but no level loaded for
/// any doesn't: it knows of no Egg Heist, and says that it can't tell.
#[test]
fn a_log_without_levels_says_that_it_cannot_tell() {
    let mut none = GameLog::new(Some(PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("no-such-player.log")));
    none.poll();
    assert!(!none.available);
    assert_eq!((none.tells(), none.place), (Tells::Nothing, Place::Unknown));
    let mut m = Made::new("blind", true);
    m.add("[client 0x24f4778e9d0 connect to worldx-us-prod-shared-gate.example.com 20000]");
    m.add("[0x254c53aa970 connect to http://worldx-global-assets.example.com:443/…]");
    m.wait(4.0);
    assert_eq!(m.log.tells(), Tells::Nothing);
    m.scene("axWorld", &[], "");
    m.scene("axIsland1", &[], "");
    assert_eq!((m.log.tells(), m.log.place), (Tells::Blind, Place::Elsewhere));
    // the island's level named: that is enough by itself
    assert_eq!(m.scene("axIsland2", &[], "Level_BW_GrabEggs"), Place::Island);
    assert_eq!(m.log.tells(), Tells::Areas);
    // the game restarts: a new, shorter log
    std::fs::write(&m.path, "start\n").unwrap();
    m.log.poll();
    assert_eq!((m.log.tells(), m.log.place, m.log.restarts), (Tells::Nothing, Place::Unknown, 1));
}

/// Players' game logs, as far as reports hold them (ALOGS_AREA_LOGS: files' paths, `;` between them; run by hand):
/// every run the bundles' order shows must be followed, with the levels' names taken out too, and every recorded match
/// (egg_matches.csv beside it) must lie in one. Prints numbers only.
#[test]
#[ignore]
fn runs_in_players_logs() {
    let Ok(files) = std::env::var("ALOGS_AREA_LOGS") else { return };
    let stamp = regex::Regex::new(r"^\[(\d+\.\d+)\]\[.*?\[(\d{4}-\d\d-\d\d \d\d:\d\d:\d\d)").unwrap();
    let at = |s: &str| chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").ok();
    let (mut matches, mut missed) = (std::collections::BTreeSet::new(), std::collections::BTreeSet::new());
    for (what, names) in [("as they are", true), ("no level named", false)] {
        let (mut islands, mut sanctums, mut named, mut scenes, mut lost) = (std::collections::HashSet::new(), std::collections::HashSet::new(), std::collections::HashSet::new(), std::collections::HashSet::new(), 0);
        for file in files.split(';') {
            let text = String::from_utf8_lossy(&std::fs::read(file).unwrap()).into_owned();
            let mut times: Vec<(chrono::NaiveDateTime, Place)> = vec![];
            for part in text.split("\n== ") {
                let mut m = Made::new("replayed", true);
                let (mut scene, mut kept) = (String::new(), String::new());
                let mut feed = |m: &mut Made, kept: &mut String, up: Option<f64>, times: &mut Vec<_>, day: Option<chrono::NaiveDateTime>, scene: &str| {
                    if !kept.is_empty() {
                        m.add(kept.trim_end());
                        m.log.poll();
                        kept.clear();
                    }
                    if let Some(up) = up {
                        *m.clock.lock().unwrap() = up;
                        m.log.poll();
                    }
                    for (p, new) in std::mem::take(&mut m.log.changes) {
                        if new {
                            islands.insert(m.log.run_id().unwrap_or("").to_string());
                        }
                        if p == Place::Sanctum {
                            sanctums.insert(scene.to_string());
                        }
                    }
                    if let Some(d) = day {
                        times.push((d, m.log.place));
                    }
                };
                for line in part.lines() {
                    if !names && line.contains("[XGIProbe") {
                        continue;
                    }
                    if !["connect to ", "createVoxelScene", "ABDIAG", "XGIProbe", "Level_", "fb_bossrush", "fb_roguelike"].iter().any(|k| line.contains(k)) {
                        continue;
                    }
                    let c = stamp.captures(line);
                    let new = line.contains("createVoxelScene new>>>id:");
                    if new {
                        // (what waits is settled just before the next scene, as in play)
                        let c = c.as_ref();
                        feed(&mut m, &mut kept, c.and_then(|c| c[1].parse().ok()), &mut times, c.and_then(|c| at(&c[2])), &scene);
                        scene = line.split("id:").nth(1).unwrap().split_whitespace().next().unwrap().to_string();
                        scenes.insert(scene.clone());
                    }
                    if line.contains("Level_BW_GrabEggs") {
                        named.insert(scene.clone());
                    }
                    kept.push_str(line);
                    kept.push('\n');
                }
                let end = *m.clock.lock().unwrap() + 10.0;
                feed(&mut m, &mut kept, Some(end), &mut times, None, &scene);
            }
            // the matches aLogs recorded meanwhile: the player was on an island or in a Sanctum in the two minutes before
            let Ok(csv) = std::fs::read_to_string(PathBuf::from(file).ancestors().nth(2).unwrap().join("egg_matches.csv")) else { continue };
            for t in csv.lines().skip(1).filter_map(|l| at(l.split(',').next()?)) {
                if times.first().is_none_or(|f| t < f.0) || times.last().is_none_or(|l| t > l.0) {
                    continue;
                }
                let i = times.partition_point(|x| x.0 <= t);
                let mut before = times[..i].iter().rev().take_while(|x| (t - x.0).num_seconds() <= 120).map(|x| x.1).collect::<Vec<_>>();
                before.extend(times.get(i).map(|x| x.1));
                matches.insert(t);
                if !before.iter().any(|p| matches!(p, Place::Island | Place::Sanctum)) {
                    lost += 1;
                    eprintln!("  {t}: {:?}", times[i.saturating_sub(2)..(i + 2).min(times.len())].iter().map(|x| ((x.0 - t).num_seconds(), x.1)).collect::<Vec<_>>());
                    missed.insert(t);
                }
            }
        }
        eprintln!("{what}: {} scenes, {} runs, {} Sanctums, islands the game named {} of them {} followed; matches not in a run {lost}", scenes.len(), islands.len(), sanctums.len(), named.len(), named.intersection(&islands).count());
    }
    eprintln!("{} recorded matches, {} of them in no run", matches.len(), missed.len());
    assert!(missed.is_empty());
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
