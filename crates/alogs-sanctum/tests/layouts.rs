//! The layout database and chest sets on Sanctum Helper's own layouts.json (from reference/, skipped without it).

use alogs_sanctum::layout_db::{LayoutDb, Run, allowed, grade};
use std::collections::HashMap;
use std::path::PathBuf;

#[test]
fn layouts_load_and_chest_sets_narrow() {
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app/SanctumHelper/Assets");
    if !assets.exists() { eprintln!("skipped: app/SanctumHelper/Assets missing"); return; }
    let db = LayoutDb::load(&assets).unwrap();
    assert_eq!(db.layouts.len(), 45, "this repository's layouts (Season 2, game build 4238634: 44 Sanctums and the island)");
    assert!(db.island().is_some());
    assert!(!db.candidates(None).is_empty());
    assert_eq!(grade("G4宝箱"), 4);
    assert_eq!(grade("key"), 0);
    let mut g: HashMap<String, HashMap<String, Vec<i64>>> = HashMap::new();
    g.insert("Hard".into(), [("room".to_string(), vec![4, 5]), ("hallway".to_string(), vec![2])].into_iter().collect());
    assert_eq!(allowed(&g, [4, 5, 6], Some("Hard")), vec![4, 5]);
    assert_eq!(allowed(&g, [1, 2, 3], Some("Hard")), vec![2]);
    assert_eq!(allowed(&g, [4, 6], Some("Unknown")), vec![4, 6], "a name the table lacks rules nothing out");
    // a chest seen where only one set of its room has one: that room's set is known
    let far = |a: &[f64], b: &[f64]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt() > 1.5;
    let mut found = None;
    'outer: for l in &db.layouts {
        for (room, by) in alogs_sanctum::layout_db::sets_of(l) {
            if by.len() < 2 { continue; }
            for (g, cs) in &by {
                for c in cs {
                    // unique in its room, and no other room's chest near it either
                    let alone = l.markers.iter().filter(|m| alogs_sanctum::layout_db::is_chest(m) && alogs_sanctum::layout_db::grade(&m.group) != 0)
                        .all(|m| (m.room == room && alogs_sanctum::layout_db::grade(&m.group) == *g) || far(&m.world, &c.world));
                    if alone { found = Some((l, room, *g, c.clone())); break 'outer; }
                }
            }
        }
    }
    let (l, room, g1, c) = found.expect("a chest of one set only");
    let mut run = Run::new(&db.grades, l, None);
    assert!(run.saw(c.world[0], c.world[1], None));
    assert_eq!(run.possible(room), vec![g1]);
    assert!(run.confirmed(room));
}

#[test]
fn settings_keep_what_alogs_changed_meanwhile() {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sanctum-settings");
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    // SAFETY: this test alone sets it, before anything reads it
    unsafe { std::env::set_var("SANCTUM_DIR", &d) };
    std::fs::write(d.join("settings.json"), r#"{"HoldKey": 20, "Difficulty": "Beginner", "WindowTitle": "Aniimo"}"#).unwrap();
    let mut s = alogs_sanctum::settings::Settings::load();
    assert_eq!(s.hold_key, 0xA2, "v1's Caps Lock moves to Left Ctrl");
    assert_eq!(s.difficulty, "Normal");
    assert_eq!(s.version, 5);
    // aLogs changes the window title in the file; this process changes the opacity: both survive the save
    let mut on_disk: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(d.join("settings.json")).unwrap()).unwrap();
    on_disk["WindowTitle"] = "Aniimo2".into();
    std::fs::write(d.join("settings.json"), on_disk.to_string()).unwrap();
    s.map_opacity = 0.3;
    s.save();
    let back: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(d.join("settings.json")).unwrap()).unwrap();
    assert_eq!(back["WindowTitle"], "Aniimo2");
    assert_eq!(back["MapOpacity"], 0.3);
}

/// Boss rooms (Level_Room_30_BOSS, tagged "boss" by Sanctum Helper's builder) are framed like key rooms: their square
/// comes from the side the prefab names, as a key room's imgRect does, and their Legendary chest is certain. Layout 38's
/// own numbers (game build 4047363).
#[test]
fn boss_rooms_are_framed_and_their_legendary_is_sure() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("boss-layouts");
    std::fs::create_dir_all(&dir).unwrap();
    let json = r#"{"layouts": [{"scene": 20038, "layout": 38, "difficulties": ["Nightmare", "Chaos"],
        "worldToImage": {"ox": -1222.779848101266, "oy": -834.2470092226613, "sx": 6.572151898734178, "sz": 6.566534914361},
        "rooms": [
            {"id": 47, "type": 3, "kind": "boss", "prefab": "Level_Room_30_BOSS", "world": [429, -387], "img": [1596.7, 1707.0]},
            {"id": 62, "type": 5, "kind": "key", "prefab": "Level_Room_40_004_Key", "world": [400, -174], "img": [1406.1, 308.3],
             "size": 40, "imgRect": [1274.6, 177.0, 1537.5, 439.7]},
            {"id": 5, "type": 1, "kind": "room", "prefab": "Level_Room_30_007", "world": [0, 0], "img": [0, 0]}
        ],
        "markers": [{"kind": "legendary", "room": 47, "group": "BOSS", "world": [429.03, -387.28], "img": [1596.9, 1707.0]}]}]}"#;
    std::fs::write(dir.join("layouts.json"), json).unwrap();
    let db = LayoutDb::load(&dir).unwrap();
    let l = db.by_number(38).unwrap();
    let boss: Vec<_> = l.boss_rooms().collect();
    assert_eq!(boss.len(), 1);
    let r = l.room_rect(boss[0]).expect("a boss room's square from its prefab's 30 m");
    for (got, want) in r.iter().zip([1498.09, 1608.50, 1695.26, 1805.50]) {
        assert!((got - want).abs() < 0.05, "{r:?}");
    }
    // the side from the prefab gives what the builder wrote for a key room's imgRect
    let mut key = l.rooms[1].clone();
    key.img_rect = None;
    key.size = None;
    for (got, want) in l.room_rect(&key).unwrap().iter().zip([1274.6, 177.0, 1537.5, 439.7]) {
        assert!((got - want).abs() < 0.05);
    }
    assert!(l.sure_room(47) && l.sure_room(62), "the boss room's and the key room's Legendary are always there");
    assert!(!l.sure_room(5), "elsewhere only a chance");
    assert_eq!(grade("BOSS"), 0, "the boss room's chests are in no graded set: never ruled out");
}

/// Every boss room in Sanctum Helper's shipped layouts.json gets a frame (with its assets, from reference/ or a
/// SanctumHelper/ checkout; skipped without them).
#[test]
fn every_shipped_boss_room_has_a_frame() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let Some(assets) = ["app/SanctumHelper/Assets", "reference/SanctumHelper/app/SanctumHelper/Assets", "SanctumHelper/app/SanctumHelper/Assets"].iter().map(|p| root.join(p)).find(|p| p.join("layouts.json").exists()) else {
        eprintln!("skipped: no Sanctum Helper assets");
        return;
    };
    let db = LayoutDb::load(&assets).unwrap();
    let mut n = 0;
    for l in &db.layouts {
        for r in l.boss_rooms() {
            let q = l.room_rect(r).unwrap_or_else(|| panic!("{} room {}", l.title(), r.id));
            assert!(q[0] < r.img[0] && r.img[0] < q[2] && q[1] < r.img[1] && r.img[1] < q[3], "{} room {}: {q:?} around {:?}", l.title(), r.id, r.img);
            n += 1;
        }
    }
    eprintln!("{n} boss rooms");
}

fn shipped_assets() -> Option<PathBuf> {
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app/SanctumHelper/Assets");
    assets.join("layouts.json").exists().then_some(assets)
}

/// Season 2's 20073-20080 have no Entry room (roomType 3) and two Entry2 rooms (4): the one with the Egg Heist entrance
/// portal (Level_Room_30_021) is where the map draws the orange door, the other (Level_Room_30_015) the blue one. With
/// that pair they load like every other layout, and both the full map's door line and the minimap guess's start at
/// the door have what they need.
#[test]
fn season_2_scenes_without_an_entry_room_load_with_their_doors() {
    let Some(assets) = shipped_assets() else { eprintln!("skipped: app/SanctumHelper/Assets missing"); return };
    let db = LayoutDb::load(&assets).unwrap();
    for n in 73..=80 {
        let l = db.by_scene(20000 + n).unwrap_or_else(|| panic!("scene 200{n} has a layout"));
        assert_eq!(l.number, n);
        assert_eq!(l.difficulties, ["Nightmare", "Chaos"], "layout {n}");
        for d in ["Nightmare", "Chaos"] {
            assert!(db.candidates(Some(d)).iter().any(|c| c.number == n), "layout {n} is a {d} candidate");
        }
        assert!(!db.candidates(Some("Normal")).iter().any(|c| c.number == n));
        assert!(l.has_doors(), "layout {n}");
        let (o, b) = (l.orange().unwrap(), l.blue().unwrap());
        assert_eq!((o.prefab.as_str(), o.kind_no), ("Level_Room_30_021", 4), "layout {n}: the entrance portal's room is the orange door");
        assert_eq!((b.prefab.as_str(), b.kind_no), ("Level_Room_30_015", 4), "layout {n}");
        assert_eq!(l.rooms.iter().filter(|r| r.kind == "orange").count(), 1, "layout {n}");
        assert_eq!(l.rooms.iter().filter(|r| r.kind == "blue").count(), 1, "layout {n}");
        // the door line the full map is placed by: from the orange room to the blue one, in metres and compass degrees
        let (dx, dz) = (b.world[0] - o.world[0], b.world[1] - o.world[1]);
        assert!((l.door_vector.distance - dx.hypot(dz)).abs() < 0.1, "layout {n}: {:?}", l.door_vector);
        assert!(l.door_vector.distance > 30.0, "layout {n}: the doors are apart on the map");
        let a = dx.atan2(dz).to_degrees().rem_euclid(360.0);
        assert!(((l.door_vector.angle - a + 540.0) % 360.0 - 180.0).abs() < 0.1, "layout {n}: {:?}", l.door_vector);
        // the image map-art px of the doors agree with the world ones
        let w = &l.world_to_image;
        for r in [o, b] {
            assert!((w.ox + r.world[0] * w.sx - r.img[0]).abs() < 0.1 && (w.oy - r.world[1] * w.sz - r.img[1]).abs() < 0.1, "layout {n} room {}", r.id);
        }
        // their door markers, as the other layouts have
        assert!(l.markers.iter().any(|m| m.kind == "orange" && m.room == o.id), "layout {n}");
        assert!(l.markers.iter().any(|m| m.kind == "blue" && m.room == b.id), "layout {n}");
        // map art, the size the layout says, with the doors on it
        let art = alogs_sanctum::vision::imread(&db.image_path(l)).unwrap_or_else(|| panic!("layout {n}: {}", l.image));
        assert_eq!([art.w as i64, art.h as i64], [l.image_size[0], l.image_size[1]], "layout {n}");
        for r in [o, b] {
            assert!(r.img[0] > 0.0 && r.img[1] > 0.0 && r.img[0] < art.w as f64 && r.img[1] < art.h as f64, "layout {n} room {}", r.id);
        }
    }
}

/// Every scene in the Nightmare and Chaos pools (and the others) has a layout: a scene the game can pick but Sanctum
/// Helper lacks shows no map at all.
#[test]
fn every_pooled_scene_has_a_layout() {
    let Some(assets) = shipped_assets() else { eprintln!("skipped: app/SanctumHelper/Assets missing"); return };
    let db = LayoutDb::load(&assets).unwrap();
    let raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(assets.join("layouts.json")).unwrap()).unwrap();
    let pools = raw["pools"].as_object().expect("pools");
    assert_eq!(pools.len(), 4);
    for (d, scenes) in pools {
        for sc in scenes.as_array().unwrap() {
            let sc = sc.as_i64().unwrap();
            let l = db.by_scene(sc).unwrap_or_else(|| panic!("{d}: scene {sc} has no layout"));
            assert!(l.difficulties.iter().any(|x| x == d), "{d}: layout {} lists {:?}", l.number, l.difficulties);
        }
    }
}

/// A walk on a layout's ground floor (`floor`: non-zero = floor, map-art px) from `start` to the floor spot farthest
/// from it along the way, `step` art px a round: the spots the player is at, round by round.
fn walk_from(floor: &alogs_sanctum::cv::Mat, start: (f64, f64), step: f64) -> Vec<(f64, f64)> {
    const CELL: usize = 4;
    let (gw, gh) = (floor.w / CELL, floor.h / CELL);
    let ok = |x: usize, y: usize| floor.data[(y * CELL + CELL / 2) * floor.w + x * CELL + CELL / 2] != 0;
    let s = ((start.0 as usize / CELL).min(gw - 1), (start.1 as usize / CELL).min(gh - 1));
    let flood = |from_cell: usize| {
        let mut dist = vec![u32::MAX; gw * gh];
        let mut from = vec![usize::MAX; gw * gh];
        let mut q = std::collections::VecDeque::from([from_cell]);
        dist[from_cell] = 0;
        while let Some(i) = q.pop_front() {
            let (x, y) = ((i % gw) as i64, (i / gw) as i64);
            for (dx, dy) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)] {
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || ny < 0 || nx >= gw as i64 || ny >= gh as i64 || !ok(nx as usize, ny as usize) {
                    continue;
                }
                let n = ny as usize * gw + nx as usize;
                if dist[n] == u32::MAX {
                    dist[n] = dist[i] + 1;
                    from[n] = i;
                    q.push_back(n);
                }
            }
        }
        (dist, from)
    };
    // the floor cell nearest the door that leads on into the Sanctum: the art's floor is its light grey, and the
    // entrance rooms' blue water cuts their middle off from the corridors
    let mut cells: Vec<usize> = (0..gw * gh).filter(|&i| ok(i % gw, i / gw)).collect();
    cells.sort_by_key(|&i| (i % gw).abs_diff(s.0).pow(2) + (i / gw).abs_diff(s.1).pow(2));
    let (dist, from) = cells.iter().map(|&c| flood(c)).find(|(d, _)| d.iter().filter(|&&x| x != u32::MAX).count() > gw * gh / 20).unwrap();
    let far = (0..gw * gh).filter(|&i| dist[i] != u32::MAX).max_by_key(|&i| dist[i]).unwrap();
    let mut path = vec![far];
    while from[*path.last().unwrap()] != usize::MAX {
        path.push(from[*path.last().unwrap()]);
    }
    path.reverse();
    let every = (step / CELL as f64).max(1.0) as usize;
    path.iter().step_by(every).map(|&i| (((i % gw) * CELL + CELL / 2) as f64, ((i / gw) * CELL + CELL / 2) as f64)).collect()
}

/// The minimap the game draws at map-art spot p (0.6 minimap px per art px, 210 px square): the art where the fog has
/// cleared (`seen`, at the art's size), the dark panel elsewhere.
fn minimap_at(art: &alogs_sanctum::cv::Mat, small: &alogs_sanctum::cv::Mat, seen: &[bool], p: (f64, f64)) -> alogs_sanctum::cv::Mat {
    const N: usize = 210;
    const SCALE: f64 = 0.6;
    let mut m = alogs_sanctum::cv::Mat::new(N, N, 3);
    m.data.fill(20);
    let (cx, cy) = ((p.0 * SCALE).round() as i64 - (N / 2) as i64, (p.1 * SCALE).round() as i64 - (N / 2) as i64);
    for y in 0..N {
        for x in 0..N {
            let (sx, sy) = (cx + x as i64, cy + y as i64);
            if sx < 0 || sy < 0 || sx as usize >= small.w || sy as usize >= small.h {
                continue;
            }
            let (ax, ay) = (((sx as f64 + 0.5) / SCALE) as usize, ((sy as f64 + 0.5) / SCALE) as usize);
            if ax < art.w && ay < art.h && seen[ay * art.w + ax] {
                let i = sy as usize * small.w + sx as usize;
                m.data[(y * N + x) * 3..(y * N + x) * 3 + 3].copy_from_slice(&small.data[i * 3..i * 3 + 3]);
            }
        }
    }
    m
}

/// By hand (about 45 s a layout in release): the minimap guess picks each of 20073-20080 as the player walks away from
/// the entrance (the fog clearing 60 art px around them), among every Nightmare layout each tried from its own orange
/// door, and no other layout first. 20074 starts in a water room whose grey-purple rubble the minimap reader takes as
/// floor: it is picked since the tracker's art floor takes it too there (vision.rs, WATER_ROOMS).
///
/// `cargo test --release -p alogs-sanctum --test layouts -- --ignored --nocapture`
#[test]
#[ignore]
fn the_minimap_guess_picks_the_season_2_scenes_without_an_entry_room() {
    use alogs_sanctum::engine::guess::{self, Evidence, Guess};
    use alogs_sanctum::vision::{MapArtCache, MinimapTracker};
    use std::sync::{Arc, Mutex};
    let Some(assets) = shipped_assets() else { eprintln!("skipped: app/SanctumHelper/Assets missing"); return };
    let db = Arc::new(LayoutDb::load(&assets).unwrap());
    let arts = Arc::new(MapArtCache::new(db.clone()));
    let cands: Vec<alogs_sanctum::layout_db::Layout> = db.candidates(Some("Nightmare")).into_iter().cloned().collect();
    for n in 73..=80 {
        let t = db.by_number(n).unwrap();
        let a = arts.get(t, 0).unwrap();
        let (art, floor) = (a.bgr(), a.floor_binary());
        let small = alogs_sanctum::cv::resize(&art, 0, 0, 0.6, 0.6, alogs_sanctum::cv::Interp::Area);
        let o = t.orange().unwrap();
        let path = walk_from(&floor, (o.img[0], o.img[1]), 20.0);
        let mut seen = vec![false; art.w * art.h];
        let mut live: Vec<(i64, alogs_sanctum::layout_db::Layout, Guess)> = cands
            .iter()
            .map(|l| {
                let mut tr = MinimapTracker::new(arts.clone());
                let e = l.orange().unwrap();
                tr.seed((e.img[0], e.img[1]));
                (l.number, l.clone(), Arc::new(Mutex::new((tr, vec![]))))
            })
            .collect();
        let ev = Mutex::new(Evidence::default());
        let mut won = None;
        for (round, &p) in path.iter().enumerate() {
            for dy in -60i64..=60 {
                for dx in -60i64..=60 {
                    let (x, y) = (p.0 as i64 + dx, p.1 as i64 + dy);
                    if dx * dx + dy * dy <= 3600 && x >= 0 && y >= 0 && (x as usize) < art.w && (y as usize) < art.h {
                        seen[y as usize * art.w + x as usize] = true;
                    }
                }
            }
            let r = guess::play_round(&live, &[], &ev, &arts, &minimap_at(&art, &small, &seen, p), 1.0);
            live.retain(|x| !r.prune.contains(&x.0));
            if r.won != 0 {
                won = Some((r.won, round + 1, r.ranked.iter().take(3).map(|x| format!("{}:{:.2}", x.0, x.1)).collect::<Vec<_>>()));
                break;
            }
        }
        let (w, rounds, top) = won.unwrap_or_else(|| panic!("layout {n}: no layout picked along a {}-round walk", path.len()));
        eprintln!("layout {n}: picked {w} after {rounds} rounds {top:?}");
        assert_eq!(w, n, "layout {n}: {top:?}");
    }
}

/// Key and boss rooms as the game's own data has them (game build 4175311), not only by prefab name:
/// - a key room is a room one of whose sandboxes holds a key door (level_item_config 463-465, subType GrabEggDoor):
///   Season 2's Nightmare layouts 71-80 each have a third one in a Level_Room_30_017 room ("…噩梦钥匙房0", a golden
///   door), which the `_Key` prefab rule missed (a player's report on Sanctum 74, 13 Dec 2026);
/// - a boss room spawns a boss (puppet_data monsterType 2) in a sandbox that is not an egg nest's: the 13
///   Level_Room_30_BOSS rooms, of which none was tagged. In 31, 33, 38, 61 and 62 that room was the scene's second
///   roomType 3, so it was tagged "orange"; the start room stays the one orange. Since the game's update of 24 Dec
///   2026 (build 4238634) those five are Level_Room_30_BOSS_002 rooms of roomType 1, Alpha Snowfield Bouldus's; the
///   other eight (in 71, 73 to 75 and 77 to 80) are as they were.
#[test]
fn shipped_key_and_boss_rooms_follow_the_games_data() {
    let Some(assets) = shipped_assets() else { eprintln!("skipped: app/SanctumHelper/Assets missing"); return };
    let db = LayoutDb::load(&assets).unwrap();
    let l = db.by_number(74).unwrap();
    let mut keys: Vec<i64> = l.key_rooms().map(|r| r.id).collect();
    keys.sort();
    assert_eq!(keys, [3, 9, 11], "Sanctum 74's three key rooms");
    assert_eq!(l.boss_rooms().map(|r| r.id).collect::<Vec<_>>(), [44], "Sanctum 74's boss room");
    let k3 = l.rooms.iter().find(|r| r.id == 3).unwrap();
    assert_eq!(k3.door.as_ref().map(|d| d.color.as_str()), Some("golden"));
    assert_eq!(k3.door.as_ref().map(|d| d.world.clone()), Some(vec![509.73, -135.41]), "the door's world spot, rotated by the room's yaw");
    assert!(l.room_rect(k3).is_some_and(|q| q[0] < k3.img[0] && k3.img[0] < q[2]));
    let (mut bosses, mut snowfield) = (0, vec![]);
    for l in &db.layouts {
        if l.is_island() {
            continue;
        }
        for r in &l.rooms {
            if r.prefab.starts_with("Level_Room_30_BOSS") {
                assert_eq!(r.kind, "boss", "{} room {}", l.title(), r.id);
                bosses += 1;
                if r.prefab == "Level_Room_30_BOSS_002" {
                    snowfield.push(l.number);
                }
            }
        }
        assert_eq!(l.boss_rooms().count(), l.rooms.iter().filter(|r| r.prefab.starts_with("Level_Room_30_BOSS")).count(), "{}: no other room is a boss room", l.title());
        assert_eq!(l.rooms.iter().filter(|r| r.kind == "orange").count(), 1, "{}: one orange room", l.title());
        if (71..=80).contains(&l.number) {
            assert!(l.key_rooms().any(|r| r.prefab == "Level_Room_30_017"), "{}: the golden key room in Level_Room_30_017", l.title());
        }
    }
    assert_eq!(bosses, 13);
    assert_eq!(snowfield, [31, 33, 38, 61, 62]);
}

/// The game's update of 24 Dec 2026 (build 4238634) in Layouts 31, 33, 38, 61 and 62, as the game's data has it: the
/// boss room is Alpha Snowfield Bouldus's, with four chests at fixed spots (in the old room three of the four each
/// had two possibilities) and its Legendary Sarcophagus in the middle; and the 10 m pieces at its four doors are all
/// rooms of their own (Level_Room_10_013_UniqueBulid, three Simple chests of the corridor grades in each), where some
/// were plain corridor pieces before.
#[test]
fn the_snowfield_boss_rooms_follow_the_games_data() {
    let Some(assets) = shipped_assets() else { eprintln!("skipped: app/SanctumHelper/Assets missing"); return };
    let db = LayoutDb::load(&assets).unwrap();
    for n in [31, 33, 38, 61, 62] {
        let l = db.by_number(n).unwrap();
        assert_eq!(l.difficulties, ["Nightmare", "Chaos"], "layout {n}");
        let boss: Vec<_> = l.boss_rooms().collect();
        assert_eq!(boss.iter().map(|r| (r.prefab.as_str(), r.kind_no)).collect::<Vec<_>>(), [("Level_Room_30_BOSS_002", 1)], "layout {n}");
        let of = |kind: &str| l.markers.iter().filter(|m| m.room == boss[0].id && m.kind == kind).count();
        assert_eq!((of("legendary"), of("luxurious"), of("exquisite"), of("simple")), (1, 2, 1, 0), "layout {n}: the boss room's chests");
        let legendary = l.markers.iter().find(|m| m.room == boss[0].id && m.kind == "legendary").unwrap();
        assert!((legendary.world[0] - boss[0].world[0]).abs() < 0.01 && (legendary.world[1] - boss[0].world[1]).abs() < 0.01, "layout {n}: {:?}", legendary.world);
        assert!(l.sure_room(boss[0].id) && l.room_rect(boss[0]).is_some(), "layout {n}");
        assert!(l.markers.iter().filter(|m| m.room == boss[0].id).all(|m| grade(&m.group) == 0), "layout {n}: the boss room's chests are in no graded set");
        // the pieces at its doors: 20 m from its middle (15 to its wall, 5 to theirs)
        for (dx, dz) in [(20.0, 0.0), (-20.0, 0.0), (0.0, 20.0), (0.0, -20.0)] {
            let at = (boss[0].world[0] + dx, boss[0].world[1] + dz);
            let r = l.rooms.iter().find(|r| (r.world[0] - at.0).abs() < 0.01 && (r.world[1] - at.1).abs() < 0.01).unwrap_or_else(|| panic!("layout {n}: no room at {at:?}"));
            assert_eq!((r.prefab.as_str(), r.kind.as_str()), ("Level_Room_10_013_UniqueBulid", "room"), "layout {n} room {}", r.id);
            assert_eq!(l.markers.iter().filter(|m| m.room == r.id && m.kind == "simple").count(), 3, "layout {n} room {}", r.id);
        }
    }
}

/// The chests of the Crystal Cavern's rooms (Season 2's Layouts 71 to 80) are on the map as the kind whose loot they
/// hold in the game's data (`rob_egg_chest_data` rewardGroup and rewardGroup2: the Helmut Cache's are the Exquisite
/// Relic Chest's, the Crystal-Crusted Coffin's the Deluxe Ruins Chest's, the Treasure Globe's and the Gleamstone's the
/// Legendary Sarcophagus's; game build 4238634). Until 1.0.26 they were on no map: 55 to 89 chests a layout.
#[test]
fn the_crystal_caverns_chests_are_on_the_map_by_their_loot() {
    let Some(assets) = shipped_assets() else { eprintln!("skipped: app/SanctumHelper/Assets missing"); return };
    let db = LayoutDb::load(&assets).unwrap();
    let mut all = 0;
    for l in db.layouts.iter().filter(|l| !l.is_island()) {
        let mut here = 0;
        for (name, kind) in [("Helmut Cache", "exquisite"), ("Crystal-Crusted Coffin", "luxurious"), ("Treasure Globe", "legendary"), ("Gleamstone", "legendary")] {
            let of: Vec<_> = l.markers.iter().filter(|m| m.name == name).collect();
            assert!(of.iter().all(|m| m.kind == kind), "{}: every {name} is {kind}", l.title());
            assert_eq!(!of.is_empty(), (71..=80).contains(&l.number), "{}: {} of {name}", l.title(), of.len());
            here += of.len();
        }
        assert!(here == 0 || (55..=89).contains(&here), "{}: {here} of the Crystal Cavern's chests", l.title());
        all += here;
    }
    assert_eq!(all, 775);
}

/// Where a Lucky Pouchwisp can appear (the game's update of 24 Dec 2026) is on the maps of the Crystal Cavern's
/// layouts and of no other: the spawners that name its group (`spawner_item_group_data` (2, 15), all of whose weight
/// is its) sit in four of the Crystal Cavern's room templates, 32 rooms of Layouts 71 to 80. One spot a room, inside
/// the room's square. The spawners of Level_Room_40_013 and Level_Room_50_013 are Chaos only (`difficultyLevel` 32):
/// those 15 spots are of Chaos, the other 17 of every difficulty; Level_Room_30_020_UniqueBulid's three are under
/// water (their sandbox's own tag).
#[test]
fn the_lucky_pouchwisps_spots_are_on_the_crystal_caverns_maps() {
    let Some(assets) = shipped_assets() else { eprintln!("skipped: app/SanctumHelper/Assets missing"); return };
    let db = LayoutDb::load(&assets).unwrap();
    let mut counts = vec![];
    let (mut chaos, mut wet, mut nightmare) = (0, 0, 0);
    for l in &db.layouts {
        let spots: Vec<_> = l.markers.iter().filter(|m| m.kind == "lucky").collect();
        if !(71..=80).contains(&l.number) {
            assert!(spots.is_empty(), "{}: {} spots outside the Crystal Cavern", l.title(), spots.len());
            assert_eq!(l.marks_difficulty(Some("Chaos")), None, "{}: no mark of it goes by the difficulty", l.title());
            continue;
        }
        counts.push(spots.len());
        assert_eq!(l.difficulties, ["Nightmare", "Chaos"], "{}", l.title());
        assert_eq!(l.marks_difficulty(Some("Nightmare")), spots.iter().any(|m| !m.difficulties.is_empty()).then_some("Nightmare"), "{}", l.title());
        assert_eq!(l.marks_difficulty(None), None);
        assert_eq!(l.marks_difficulty(Some("Hard")), None, "{}: no Hard run is in it: a reading left from an earlier run", l.title());
        let mut rooms: Vec<i64> = spots.iter().map(|m| m.room).collect();
        rooms.dedup();
        assert_eq!(rooms.len(), spots.len(), "{}: one spot a room", l.title());
        for m in spots {
            let room = l.rooms.iter().find(|r| r.id == m.room).unwrap_or_else(|| panic!("{}: a spot in no room", l.title()));
            let q = l.room_rect(room).unwrap();
            assert!(m.img[0] > q[0] && m.img[0] < q[2] && m.img[1] > q[1] && m.img[1] < q[3], "{}: the spot of room {} lies in its square", l.title(), room.id);
            assert_eq!(m.name, "Lucky Pouchwisp");
            let only_chaos = match room.prefab.as_str() {
                "Level_Room_40_013" | "Level_Room_50_013" => true,
                "Level_Room_40_009" | "Level_Room_30_020_UniqueBulid" => false,
                other => panic!("{}: a spot in a {other}", l.title()),
            };
            assert_eq!(m.difficulties, if only_chaos { vec!["Chaos"] } else { vec![] }, "{}: room {} ({})", l.title(), room.id, room.prefab);
            assert_eq!(m.underwater, room.prefab == "Level_Room_30_020_UniqueBulid", "{}: room {}", l.title(), room.id);
            assert!(m.possible_on(None) && m.possible_on(Some("Chaos")), "possible on Chaos, and when no difficulty is known");
            assert_eq!(m.possible_on(Some("Nightmare")), !only_chaos);
            chaos += usize::from(only_chaos);
            wet += usize::from(m.underwater);
            nightmare += usize::from(m.possible_on(Some("Nightmare")));
        }
    }
    assert_eq!(counts, [4, 3, 3, 3, 5, 3, 3, 3, 2, 3], "the spots of Layouts 71 to 80");
    assert_eq!((chaos, nightmare, wet), (15, 17, 3));
}

/// The Tide Pearl Altars are on the maps of the Crystal Cavern's layouts and of no other: 95 objects (puppet 710050) of
/// nine room templates, one a room, inside the room's square. Corridors have some too.
#[test]
fn the_tide_pearl_altars_are_on_the_crystal_caverns_maps() {
    let Some(assets) = shipped_assets() else { eprintln!("skipped: app/SanctumHelper/Assets missing"); return };
    let db = LayoutDb::load(&assets).unwrap();
    const ROOMS: [&str; 9] = ["Level_Room_60_008", "Level_Room_30_016", "Level_Room_Set_002", "Level_Room_40_015", "Level_Room_30_020_UniqueBulid",
        "Level_Room_30_018", "Level_Room_40_009", "Level_Room_40_013", "Level_Room_50_013"];
    let mut counts = vec![];
    let mut corridors = 0;
    for l in &db.layouts {
        let altars: Vec<_> = l.markers.iter().filter(|m| m.kind == "altar").collect();
        if !(71..=80).contains(&l.number) {
            assert!(altars.is_empty(), "{}: {} altars outside the Crystal Cavern", l.title(), altars.len());
            continue;
        }
        counts.push(altars.len());
        // (every room of those kinds has its one, and no other room any)
        let mut has: Vec<i64> = altars.iter().map(|m| m.room).collect();
        let mut due: Vec<i64> = l.rooms.iter().filter(|r| ROOMS.contains(&r.prefab.as_str())).map(|r| r.id).collect();
        has.sort();
        due.sort();
        assert_eq!(has, due, "{}", l.title());
        for m in altars {
            let room = l.rooms.iter().find(|r| r.id == m.room).unwrap();
            corridors += usize::from(room.kind == "corridor");
            assert_eq!(m.name, "Tide Pearl Altar");
            assert!(m.possible_on(Some("Nightmare")) && m.possible_on(Some("Chaos")));
            if let Some(q) = l.room_rect(room) {
                assert!(m.img[0] > q[0] && m.img[0] < q[2] && m.img[1] > q[1] && m.img[1] < q[3], "{}: the altar of room {} lies in its square", l.title(), room.id);
            }
        }
    }
    assert_eq!(counts, [9, 8, 9, 10, 10, 7, 10, 10, 10, 12], "the altars of Layouts 71 to 80");
    assert!(corridors > 0);
}

/// A mark's difficulties come in from the layouts file; without any it is one on every difficulty.
#[test]
fn a_spot_of_some_difficulties_only_goes_by_the_difficulty() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("lucky-layouts");
    std::fs::create_dir_all(&dir).unwrap();
    let json = r#"{"layouts": [{"scene": 20099, "layout": 99, "difficulties": ["Hard", "Nightmare", "Chaos"], "markers": [
        {"kind": "lucky", "name": "Lucky Pouchwisp", "room": 1, "world": [1, 2], "img": [3, 4], "group": "", "height": 0.5, "underwater": false, "difficulties": ["Nightmare", "Chaos"]},
        {"kind": "lucky", "name": "Lucky Pouchwisp", "room": 2, "world": [1, 2], "img": [3, 4], "group": "", "height": -11, "underwater": true},
        {"kind": "nest", "name": "Egg Nest", "room": 3, "world": [1, 2], "img": [3, 4], "group": ""}]}]}"#;
    std::fs::write(dir.join("layouts.json"), json).unwrap();
    let db = LayoutDb::load(&dir).unwrap();
    let m = &db.layouts[0].markers;
    assert_eq!(m[0].difficulties, ["Nightmare", "Chaos"]);
    assert!(m[0].possible_on(None) && m[0].possible_on(Some("Nightmare")) && m[0].possible_on(Some("Chaos")));
    assert!(!m[0].possible_on(Some("Hard")) && !m[0].possible_on(Some("Normal")));
    assert!(m[1].difficulties.is_empty() && m[1].underwater && m[1].possible_on(Some("Hard")) && m[1].possible_on(None));
    assert!(m[2].possible_on(Some("Normal")), "a mark of any other kind has none");
    assert_eq!(db.layouts[0].marks_difficulty(Some("Hard")), Some("Hard"));
    assert_eq!(db.layouts[0].marks_difficulty(None), None);
    assert_eq!(db.layouts[0].marks_difficulty(Some("Normal")), None, "not a difficulty this layout is in a pool of");
}

/// The marks no one sees (the game puts them into its texts: `lang::UNSEEN`) are in no text of the game that comes
/// with the helper: not in a name of layouts.json, not in a wording of game_terms.json. tools/build_data.py and
/// tools/extract_text.py take them out as they read the game's text.
#[test]
fn the_shipped_texts_of_the_game_hold_no_marks_no_one_sees() {
    let Some(assets) = shipped_assets() else { eprintln!("skipped: app/SanctumHelper/Assets missing"); return };
    fn texts(v: &serde_json::Value, out: &mut Vec<String>) {
        match v {
            serde_json::Value::String(s) => out.push(s.clone()),
            serde_json::Value::Array(a) => a.iter().for_each(|x| texts(x, out)),
            serde_json::Value::Object(o) => o.iter().for_each(|(k, x)| {
                out.push(k.clone());
                texts(x, out);
            }),
            _ => {}
        }
    }
    for file in ["layouts.json", "lang/game_terms.json"] {
        let all: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(assets.join(file)).unwrap()).unwrap();
        let mut found = vec![];
        texts(&all, &mut found);
        assert!(found.len() > 100, "{file}: {} texts", found.len());
        let marked: Vec<&String> = found.iter().filter(|t| t.contains(alogs_sanctum::lang::UNSEEN)).collect();
        assert!(marked.is_empty(), "{file}: {} texts with a mark no one sees, the first {:?}", marked.len(), marked.first());
    }
}

/// A layouts file that holds such marks in a name (a build of the maps kept from an earlier version could) is taken
/// in without them: the name is what a place on the island is translated by and drawn as.
#[test]
fn a_name_is_taken_in_without_the_marks_no_one_sees() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("marked-layouts");
    std::fs::create_dir_all(&dir).unwrap();
    let json = "{\"layouts\": [{\"scene\": 3005, \"layout\": 3005, \"kind\": \"island\", \"markers\": [\n        {\"kind\": \"area\", \"name\": \"Ancient\u{2060} Altar\", \"world\": [1, 2], \"img\": [3, 4]},\n        {\"kind\": \"luxurious\", \"name\": \"Crystal\u{00AD}-Crusted\u{200B} Coffin\u{FEFF}\", \"room\": 7, \"group\": \"奖励G6\"},\n        {\"kind\": \"boat\"}]}]}";
    std::fs::write(dir.join("layouts.json"), json).unwrap();
    let db = LayoutDb::load(&dir).unwrap();
    let names: Vec<&str> = db.island().unwrap().markers.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["Ancient Altar", "Crystal-Crusted Coffin", ""]);
    assert_eq!(grade(&db.layouts[0].markers[1].group), 6);
}

#[test]
fn twin_key_rooms_are_found() {
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app/SanctumHelper/Assets");
    if !assets.exists() { eprintln!("skipped: app/SanctumHelper/Assets missing"); return; }
    let db = LayoutDb::load(&assets).unwrap();
    // Layout 76: rooms 4 and 7 are the same key room, same turn, drawn apart
    let l = db.by_number(76).unwrap();
    let centre = |id: i64| { let r = l.rooms.iter().find(|r| r.id == id).unwrap(); (r.img[0], r.img[1]) };
    let (a, b) = (centre(4), centre(7));
    assert!(l.twin_rooms(a, b), "Layout 76's two key rooms");
    assert!(!l.twin_rooms(a, a), "one room is not its own twin");
    assert!(!l.twin_rooms(a, centre(1)), "a key room and the orange room");
    for n in [73, 74] {
        let l = db.by_number(n).unwrap();
        let keys: Vec<_> = l.rooms.iter().filter(|r| r.prefab.ends_with("_Key")).map(|r| (r.img[0], r.img[1])).collect();
        assert!(keys.len() >= 2 && l.twin_rooms(keys[0], keys[1]), "Layout {n}'s key rooms");
    }
}
