//! Layouts the maps shipped here don't have, built from the player's own installed game.
//!
//! The game picks a Sanctum from its pools (`rob_egg_born_data[3005].DungeonList`). When a pool names one that
//! layouts.json has no map for (the game was updated before Sanctum Helper was), the minimap would be matched against
//! the wrong maps and the one most like it shown. So the missing ones are built here, the way tools/build_data.py and
//! tools/extract_maps.py build the shipped ones: rooms and markers from the game's packed tables (pmdata.bin, which
//! aLogs' game-data crate already reads for the game's words), the map picture from the game's own bundles (found by
//! its package manifest). Read-only, from the install the game's log names; nothing of it leaves this PC. Kept in the
//! helper's own folder (`game-layouts`), and built again only when the game's data changes.

use alogs_gamedata::gamedata::GameText;
use alogs_gamedata::pmdata::PmData;
use alogs_pyval::Value;
use serde_json::{Value as J, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

const MODE: i64 = 3005;
/// `DungeonList` entries of the four difficulties, as the game's UI names them.
pub const DIFFICULTIES: [(usize, &str); 4] = [(2, "Normal"), (3, "Hard"), (4, "Nightmare"), (5, "Chaos")];
// (see tools/build_data.py for what each of these is in the game's data)
const ENTRANCE_PORTAL: &str = "抢蛋关卡_入口传送门";
const KEY_DOOR: &str = "GrabEggDoor";
const NESTS: [i64; 2] = [10, 12];
const BOSS_MONSTER_TYPE: i64 = 2;
const EXIT_PUPPET: i64 = 881085;
const KEY_PORTAL: i64 = 9;
const UNDERWATER: i64 = 1;
/// The Lucky Pouchwisp (`puppet_data`; the game's update of 24 Dec 2026), and how far apart (metres, along the room's
/// x and z) two of a room's spawners of it still are one spot on the map.
const LUCKY_POUCHWISP: i64 = 11063300050;
const LUCKY_NEAR: f64 = 3.0;
/// The Tide Pearl Altar (`puppet_data`), an object of nine of the Crystal Cavern's room templates.
const TIDE_PEARL_ALTAR: i64 = 710050;
/// The island around the Lost Sanctums in team mode: its scene, the puppets that are an Egg Boat, and what the game's
/// own marks on its map are here (map_mark_resource_data).
pub const ISLAND: i64 = 3005;
const BOAT_PUPPETS: [i64; 2] = [999002, 5000018];
const ISLAND_MARKS: [(i64, &str); 4] = [(1009, "entrance_main"), (1008, "entrance_side"), (1007, "boat"), (1013, "rare")];
/// markType of a named place on a map ("Ancient Altar", "Forbidden Peak").
const NAMED_PLACE: f64 = 13.0;

/// What a chest of `rob_egg_chest_data` is on the map. The chests of the Crystal Cavern's rooms (Season 2's Layouts 71
/// to 80: Helmut Cache 40001, Crystal-Crusted Coffin 50001, Treasure Globe 51001, Gleamstone 51002) are the kind whose
/// loot they hold: their `rewardGroup` and `rewardGroup2` are those of the Exquisite Relic Chest 2009, the Deluxe Ruins
/// Chest 2010 and the Legendary Sarcophagus 2011 (game build 4238634; the last three also carry the game's own Rare
/// Chest mark, as 2010 and 2011 do).
fn kind_by_chest(id: i64) -> Option<&'static str> {
    Some(match id {
        10 | 12 => "nest",
        11 => "mound",
        2011 | 51001 | 51002 => "legendary",
        2010 | 2007 | 2004 | 50001 => "luxurious",
        2009 | 2006 | 2003 | 2002 | 2005 | 40001 => "exquisite",
        2008 | 2001 => "simple",
        1000..=1002 => "pot",
        3001 | 3003 | 3004 | 3005 => "pile",
        _ => return None,
    })
}

type Res<T> = Result<T, String>;

/// A table's row by its number (the game's tables are keyed by numbers, a few by their text).
fn row(t: &Value, id: i64) -> Option<&Value> {
    let d = t.as_dict()?;
    d.get(&Value::Int(id)).or_else(|| d.get(&Value::Str(id.to_string())))
}

/// A Lua table's values: a list's items, a dict's values (an array comes as a dict numbered from 1: in that order).
fn rows(v: &Value) -> Vec<&Value> {
    match v {
        Value::Dict(d) => {
            let mut all: Vec<(&Value, &Value)> = d.iter().collect();
            if all.iter().all(|(k, _)| k.is_int()) {
                all.sort_by_key(|(k, _)| k.as_i64());
            }
            all.into_iter().map(|(_, v)| v).collect()
        }
        Value::List(l) => l.iter().collect(),
        _ => vec![],
    }
}

/// A table's rows with their numbers, in the order of the numbers.
fn keyed(v: &Value) -> Vec<(i64, &Value)> {
    match v {
        Value::Dict(d) => {
            let mut all: Vec<(i64, &Value)> = d.iter().map(|(k, v)| (int(k), v)).collect();
            all.sort_by_key(|(k, _)| *k);
            all
        }
        Value::List(l) => l.iter().enumerate().map(|(i, v)| (i as i64 + 1, v)).collect(),
        _ => vec![],
    }
}

fn int(v: &Value) -> i64 {
    v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)).or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(0)
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

/// The three numbers of a position (zeros when there is none).
fn xyz(v: &Value) -> [f64; 3] {
    let l = rows(v);
    [0, 1, 2].map(|i| l.get(i).map_or(0.0, |v| num(v)))
}

/// Rounded as Python's round(v, places): to the nearest, by the number's exact value.
fn round(v: f64, places: usize) -> f64 {
    format!("{v:.places$}").parse().unwrap_or(v)
}

/// Unity yaw (degrees, clockwise seen from above) applied to a local (x, z).
fn rotate(x: f64, z: f64, yaw: f64) -> (f64, f64) {
    let (s, c) = yaw.to_radians().sin_cos();
    (x * c + z * s, -x * s + z * c)
}

fn number(v: &Value) -> J {
    match v {
        Value::Int(i) => json!(i),
        Value::None => J::Null,
        other => other.as_f64().map_or(J::Null, |f| json!(f)),
    }
}

fn list(v: &Value) -> J {
    if v.is_none() { J::Null } else { J::Array(rows(v).into_iter().map(number).collect()) }
}

/// How a scene's world lies on its map picture (ox, oy, sx, sz), from the two points scene_data gives in both: image
/// pixel = (ox + x * sx, oy - z * sz), image y growing downwards.
fn world_to_image(sd: &Value) -> Res<(f64, f64, f64, f64)> {
    let pair = |k: &str| -> Res<(f64, f64)> {
        let l = rows(sd.get(k));
        if l.len() < 2 {
            return Err(format!("no {k}"));
        }
        Ok((num(l[0]), num(l[1])))
    };
    // (the first is the game's own spelling)
    let ((wax, waz), (wbx, wbz)) = (pair("PointAPositon")?, pair("PointBPosition")?);
    let ((max, may), (mbx, mby)) = (pair("MapAPosition")?, pair("MapBPosition")?);
    let (sx, sz) = ((mbx - max) / (wbx - wax), (mby - may) / (wbz - waz));
    Ok((max - wax * sx, -(may - waz * sz), sx, sz))
}

/// The tables every layout is built from.
pub struct Tables {
    scene_data: Value,
    sandboxes: Value,
    spawners: Value,
    entities: Value,
    chests: Value,
    /// `spawner_item_group_data`: what a spawner that names a group instead of an entity spawns, each with its weight.
    item_groups: Value,
    /// The Lucky Pouchwisp's `puppet_data` row's name (a text id).
    lucky_name: Value,
    /// The Tide Pearl Altar's, likewise.
    altar_name: Value,
    key_doors: HashMap<i64, String>,
    bosses: HashSet<i64>,
    text: Option<GameText>,
    chest_names: HashMap<i64, String>,
    /// The scenes of each difficulty's pool.
    pub pools: BTreeMap<&'static str, Vec<i64>>,
}

impl Tables {
    pub fn read(pm: &mut PmData, text: Option<GameText>) -> Res<Tables> {
        let mut table = |name: &str| pm.table(name).map_err(|e| format!("{name}: {e}"));
        let born = table("rob_egg_born_data")?;
        let lists = row(&born, MODE).map(|b| b.get("DungeonList")).ok_or("no team-mode row in rob_egg_born_data")?;
        let lists = rows(lists);
        let mut pools = BTreeMap::new();
        for (i, name) in DIFFICULTIES {
            pools.insert(name, lists.get(i).map_or(vec![], |p| rows(p).into_iter().map(int).collect()));
        }
        let key_doors = table("level_item_config_data")?.as_dict().map_or(HashMap::new(), |d| {
            d.iter()
                .filter(|(_, r)| r.get("subType").as_str() == Some(KEY_DOOR))
                .map(|(k, r)| {
                    let prefab = r.get("resId").as_str().unwrap_or("").trim_matches('$').replace(".prefab", "");
                    (int(k), prefab.rsplit('_').next().unwrap_or("").to_lowercase())
                })
                .collect()
        });
        let puppets = table("puppet_data")?;
        let bosses = puppets
            .as_dict()
            .map_or(HashSet::new(), |d| d.iter().filter(|(_, r)| r.get("monsterType").as_i64() == Some(BOSS_MONSTER_TYPE)).map(|(k, _)| int(k)).collect());
        let name_of = |id: i64| row(&puppets, id).map_or(Value::None, |r| r.get("name").clone());
        let (lucky_name, altar_name) = (name_of(LUCKY_POUCHWISP), name_of(TIDE_PEARL_ALTAR));
        Ok(Tables {
            scene_data: table("scene_data")?,
            sandboxes: table("Scene.10000.scene_sandbox_data")?,
            spawners: table("Scene.10000.scene_spawner_data")?,
            entities: table("Scene.10000.scene_entity_data")?,
            chests: table("rob_egg_chest_data")?,
            // (a game without the table has no such spawners: no spots)
            item_groups: table("spawner_item_group_data").unwrap_or(Value::None),
            lucky_name,
            altar_name,
            key_doors,
            bosses,
            text,
            chest_names: HashMap::new(),
            pools,
        })
    }

    /// Every scene some pool names, each once.
    pub fn pool_scenes(&self) -> Vec<i64> {
        let mut all: Vec<i64> = self.pools.values().flatten().copied().collect();
        all.sort();
        all.dedup();
        all
    }

    /// A text of the game in English by its id, without the marks no one sees (`lang::unmarked`: the names kept in
    /// the layouts are compared, looked up for a translation and drawn). None: no such text, or an empty one.
    fn english(&self, id: &Value) -> Option<String> {
        self.text.as_ref()?.en(id).ok().map(|t| crate::lang::unmarked(&t)).filter(|t| !t.is_empty())
    }

    fn chest_name(&mut self, id: i64) -> String {
        if let Some(n) = self.chest_names.get(&id) {
            return n.clone();
        }
        let c = row(&self.chests, id);
        let named = c.and_then(|c| self.english(c.get("name")));
        let name = named
            .or_else(|| c.and_then(|c| c.get("editorName").as_str().map(crate::lang::unmarked)).filter(|n| !n.is_empty()))
            .unwrap_or_else(|| id.to_string());
        self.chest_names.insert(id, name.clone());
        name
    }

    /// The entities one sandbox spawns.
    fn spawned(&self, sandbox: &Value) -> Vec<&Value> {
        let mut out = vec![];
        for sp in rows(sandbox.get("spawners")) {
            let Some(spawner) = row(&self.spawners, int(sp)) else { continue };
            for group in rows(spawner.get("spawnGroups")) {
                out.extend(rows(group.get("spawnIds")).into_iter().filter_map(|e| row(&self.entities, int(e))));
            }
        }
        out
    }

    /// (kind, name, local x, local z, sandbox name) of what one room prefab holds.
    fn room_contents(&mut self, sandbox_ids: &[i64]) -> Vec<(String, String, f64, f64, String)> {
        let mut found = vec![];
        for sid in sandbox_ids {
            let Some(sb) = row(&self.sandboxes, *sid) else { continue };
            let name = sb.get("name").as_str().unwrap_or("").to_string();
            for e in self.spawned(sb) {
                let (p, id) = (xyz(e.get("position")), int(e.get("idInType")));
                match e.get("subType").as_str() {
                    Some("ResourceBox") => found.push((kind_by_chest(id), id, p[0], p[2], name.clone())),
                    Some("Puppet") if id == EXIT_PUPPET => found.push((Some("exit"), -1, p[0], p[2], name.clone())),
                    _ => {}
                }
            }
        }
        found
            .into_iter()
            .filter_map(|(kind, id, x, z, sb)| {
                let kind = kind?;
                let name = if id < 0 { "Lost Sanctum Exit".to_string() } else { self.chest_name(id) };
                Some((kind.to_string(), name, x, z, sb))
            })
            .collect()
    }

    /// (kind, local x, y, z, underwater) of the key room portal spots one room's sandboxes hold.
    fn key_portals(&self, sandbox_ids: &[i64]) -> Vec<(&'static str, f64, f64, f64, bool)> {
        sandbox_ids
            .iter()
            .filter_map(|sid| {
                let sb = row(&self.sandboxes, *sid)?;
                if sb.get("sandBoxConfigType").as_i64() != Some(KEY_PORTAL) {
                    return None;
                }
                let kind = match sb.get("sandBoxLevel").as_i64() {
                    Some(1) => "key_portal",
                    Some(2) => "key_exit",
                    _ => return None,
                };
                let p = xyz(sb.get("position"));
                Some((kind, p[0], p[1], p[2], sb.get("sandBoxTag").as_i64() == Some(UNDERWATER)))
            })
            .collect()
    }

    /// The places in the room (x, y, z) of the Tide Pearl Altars its sandboxes hold.
    fn altars(&self, sandbox_ids: &[i64]) -> Vec<[f64; 3]> {
        let boxes = sandbox_ids.iter().filter_map(|sid| row(&self.sandboxes, *sid));
        boxes.flat_map(|sb| self.spawned(sb))
            .filter(|e| e.get("subType").as_str() == Some("Puppet") && int(e.get("idInType")) == TIDE_PEARL_ALTAR)
            .map(|e| xyz(e.get("position")))
            .collect()
    }

    /// Does this spawner's item group give the Lucky Pouchwisp any of its weight? Such a spawner names a group of
    /// `spawner_item_group_data` (`itemType`, `itemGroupId`) instead of an entity; group (2, 15) gives the Lucky
    /// Pouchwisp all of its weight since the game's build 4238634 (until then it was the Umbral Budclaw's).
    fn spawns_lucky(&self, spawner: &Value) -> bool {
        let (kind, group) = (spawner.get("itemType"), spawner.get("itemGroupId"));
        if kind.is_none() || group.is_none() {
            return false;
        }
        row(&self.item_groups, int(kind))
            .and_then(|of_kind| row(of_kind, int(group)))
            .and_then(|members| row(members, LUCKY_POUCHWISP))
            .is_some_and(|m| num(m.get("probability")) > 0.0)
    }

    /// (local x, y, z; underwater; the difficulties it can be there on) of where one room's sandboxes can spawn a
    /// Lucky Pouchwisp. A room gets one of its monster packs in a run (the game's RandomMapBatchUtils.deploy, by the
    /// reward level the room draws), and each pack has its own spawner of it, within a metre of the others': the
    /// spawners near one another are one spot, at their middle. A spawner's `difficultyLevel` is a mask of the
    /// difficulties it spawns on, bit (hardLv - 1) = the `DungeonList` index of `DIFFICULTIES` (32: Chaos only;
    /// none: every one). No script of the client reads the mask: that reading is from the data (tools/build_data.py).
    fn lucky_spots(&self, sandbox_ids: &[i64]) -> Vec<([f64; 3], bool, Vec<&'static str>)> {
        // (the spawners' places, underwater, their masks)
        let mut spots: Vec<(Vec<[f64; 3]>, bool, Vec<Option<i64>>)> = vec![];
        for sid in sandbox_ids {
            let Some(sb) = row(&self.sandboxes, *sid) else { continue };
            let wet = sb.get("sandBoxTag").as_i64() == Some(UNDERWATER);
            for sp in rows(sb.get("spawners")) {
                let Some(spawner) = row(&self.spawners, int(sp)).filter(|s| self.spawns_lucky(s)) else { continue };
                let p = xyz(spawner.get("position"));
                let mask = spawner.get("difficultyLevel");
                let mask = (!mask.is_none()).then(|| int(mask));
                match spots.iter_mut().find(|s| s.1 == wet && (s.0[0][0] - p[0]).abs() < LUCKY_NEAR && (s.0[0][2] - p[2]).abs() < LUCKY_NEAR) {
                    Some(s) => {
                        s.0.push(p);
                        s.2.push(mask);
                    }
                    None => spots.push((vec![p], wet, vec![mask])),
                }
            }
        }
        spots
            .into_iter()
            .map(|(at, wet, masks)| {
                let middle = [0, 1, 2].map(|i| at.iter().map(|p| p[i]).sum::<f64>() / at.len() as f64);
                let on = DIFFICULTIES.iter().filter(|d| masks.iter().any(|m| m.is_none_or(|m| m & (1 << d.0) != 0))).map(|d| d.1).collect();
                (middle, wet, on)
            })
            .collect()
    }

    /// (the door's place in the room, its colour) of the key door one of a room's sandboxes holds.
    fn key_door(&self, sandbox_ids: &[i64]) -> Option<([f64; 3], String)> {
        let mut found = None;
        for sid in sandbox_ids {
            let Some(sb) = row(&self.sandboxes, *sid) else { continue };
            for item in rows(sb.get("levelItems")) {
                if let Some(colour) = self.key_doors.get(&int(item.get("configId"))) {
                    found = Some((xyz(item.get("position")), colour.clone()));
                }
            }
        }
        found
    }

    /// One of a room's sandboxes spawns a boss, and no egg nest beside it (a nest's guardian is a boss too).
    fn boss_room(&self, sandbox_ids: &[i64]) -> bool {
        sandbox_ids.iter().filter_map(|sid| row(&self.sandboxes, *sid)).any(|sb| {
            let (mut boss, mut nest) = (false, false);
            for e in self.spawned(sb) {
                let id = int(e.get("idInType"));
                match e.get("subType").as_str() {
                    Some("ResourceBox") if NESTS.contains(&id) => nest = true,
                    Some("Puppet") if self.bosses.contains(&id) => boss = true,
                    _ => {}
                }
            }
            boss && !nest
        })
    }

    /// A scene's layout as layouts.json has them, or why it can't be one. `layers`: the keys of its upper levels'
    /// pictures (`<scene>_<a>_<b>_<n>`), the ground level's being `<scene>`.
    pub fn layout(&mut self, pm: &mut PmData, scene: i64, layers: &[String]) -> Res<J> {
        let table = pm.table(&format!("Scene.{scene}.scene_room_data")).map_err(|e| e.to_string())?;
        if !table.truthy() {
            return Err("no rooms in the game's data".into());
        }
        let sd = row(&self.scene_data, scene).ok_or("no scene_data row")?.clone();
        let (ox, oy, sx, sz) = world_to_image(&sd)?;
        let to_img = |x: f64, z: f64| json!([round(ox + x * sx, 1), round(oy - z * sz, 1)]);
        let difficulties: Vec<&str> = DIFFICULTIES.iter().map(|d| d.1).filter(|d| self.pools.get(d).is_some_and(|p| p.contains(&scene))).collect();
        let lucky_name = self.english(&self.lucky_name).unwrap_or_else(|| "Lucky Pouchwisp".to_string());
        let altar_name = self.english(&self.altar_name).unwrap_or_else(|| "Tide Pearl Altar".to_string());
        let (mut rooms, mut markers, mut portals, mut lucky, mut tide): (Vec<J>, Vec<J>, Vec<J>, Vec<J>, Vec<J>) = Default::default();
        for rm in rows(&table) {
            let p = xyz(rm.get("position"));
            let (x, z) = (p[0], p[2]);
            let ids: Vec<i64> = rows(rm.get("sandboxIds")).into_iter().map(int).collect();
            let res = rm.get("resId").as_str().unwrap_or("");
            let kind_no = int(rm.get("roomType"));
            let yaw = rm.get("yaw").as_f64().unwrap_or(0.0);
            let mut kind = match kind_no {
                3 => "orange",
                4 => "blue",
                2 => "corridor",
                6 => "challenge",
                _ => "room",
            };
            // Season 2's 20073-20080 have no Entry room (3): their entrance is an Entry2 room (4) holding the Egg Heist
            // entrance portal, where the map draws the orange door
            let named = |sid: &i64| row(&self.sandboxes, *sid).is_some_and(|sb| sb.get("name").as_str().is_some_and(|n| n.contains(ENTRANCE_PORTAL)));
            if kind_no == 4 && ids.iter().any(named) {
                kind = "orange";
            }
            let door = self.key_door(&ids);
            if res.contains("_Key") || door.is_some() {
                kind = "key";
            } else if self.boss_room(&ids) {
                kind = "boss";
            }
            let pos = rows(rm.get("position"));
            let mut room = json!({
                "id": number(rm.get("id")), "type": kind_no, "kind": kind, "depth": number(rm.get("depth")),
                "prefab": res.trim_matches('$').replace(".prefab", ""), "yaw": if rm.get("yaw").is_none() { json!(0) } else { number(rm.get("yaw")) },
                "world": [pos.first().map_or(J::Null, |v| number(v)), pos.get(2).map_or(J::Null, |v| number(v))], "img": to_img(x, z),
                "links": number(rm.get("connectedCount")),
            });
            if kind == "key" {
                // rooms are squares centred on their position; the prefab's name gives the side in metres
                let size = res.trim_start_matches('$').strip_prefix("Level_Room_").and_then(|r| r.split('_').next()?.parse::<i64>().ok());
                room["size"] = size.map_or(J::Null, |s| json!(s));
                if let Some(s) = size.filter(|s| *s != 0) {
                    let h = s as f64 / 2.0;
                    let (a, b) = (to_img(x - h, z + h), to_img(x + h, z - h));
                    room["imgRect"] = json!([a[0], a[1], b[0], b[1]]);
                }
                if let Some((lp, colour)) = &door {
                    let (dx, dz) = rotate(lp[0], lp[2], yaw);
                    room["door"] = json!({ "world": [round(x + dx, 2), round(z + dz, 2)], "img": to_img(x + dx, z + dz), "color": colour });
                }
            }
            rooms.push(room);
            for (pk, lx, ly, lz, wet) in self.key_portals(&ids) {
                let (dx, dz) = rotate(lx, lz, yaw);
                portals.push(json!({
                    "kind": pk, "name": if pk == "key_portal" { "Key Room Entrance" } else { "Key Room Exit" }, "room": number(rm.get("id")),
                    "world": [round(x + dx, 2), round(z + dz, 2)], "img": to_img(x + dx, z + dz), "group": "", "height": round(ly, 2), "underwater": wet,
                }));
            }
            for (at, wet, on) in self.lucky_spots(&ids) {
                // (the difficulties are this scene's own: a spot of none of them is never one here, a spot of all of
                // them has nothing to say)
                let here: Vec<&str> = on.into_iter().filter(|d| difficulties.is_empty() || difficulties.contains(d)).collect();
                if here.is_empty() {
                    continue;
                }
                let (dx, dz) = rotate(at[0], at[2], yaw);
                let mut mark = json!({
                    "kind": "lucky", "name": lucky_name, "room": number(rm.get("id")),
                    "world": [round(x + dx, 2), round(z + dz, 2)], "img": to_img(x + dx, z + dz), "group": "", "height": round(at[1], 2), "underwater": wet,
                });
                if here.len() != if difficulties.is_empty() { DIFFICULTIES.len() } else { difficulties.len() } {
                    mark["difficulties"] = json!(here);
                }
                lucky.push(mark);
            }
            // (corridors have some too)
            for at in self.altars(&ids) {
                let (dx, dz) = rotate(at[0], at[2], yaw);
                tide.push(json!({
                    "kind": "altar", "name": altar_name, "room": number(rm.get("id")),
                    "world": [round(x + dx, 2), round(z + dz, 2)], "img": to_img(x + dx, z + dz), "group": "", "height": round(at[1], 2),
                }));
            }
            if kind == "corridor" {
                continue;
            }
            let mut seen: Vec<(String, f64, f64)> = vec![];
            for (mk, name, lx, lz, sandbox) in self.room_contents(&ids) {
                let (dx, dz) = rotate(lx, lz, yaw);
                let (wx, wz) = (x + dx, z + dz);
                if seen.iter().any(|s| s.0 == mk && (s.1 - wx).abs() < 0.6 && (s.2 - wz).abs() < 0.6) {
                    continue;
                }
                seen.push((mk.clone(), wx, wz));
                let shown = if mk == "exit" && (kind == "orange" || kind == "blue") { kind.to_string() } else { mk };
                markers.push(json!({
                    "kind": shown, "name": name, "room": number(rm.get("id")), "world": [round(wx, 2), round(wz, 2)], "img": to_img(wx, wz),
                    "group": sandbox.rsplit('_').next().unwrap_or(""),
                }));
            }
        }
        // entrance spots only where there is an exit to come back by; the key rooms beside an exit are reached by portal
        let place = |v: &J| (v["world"][0].as_f64().unwrap_or(0.0), v["world"][1].as_f64().unwrap_or(0.0));
        let exits: Vec<(f64, f64)> = portals.iter().filter(|p| p["kind"] == "key_exit").map(place).collect();
        if !exits.is_empty() {
            markers.append(&mut portals);
            for room in rooms.iter_mut().filter(|r| r["kind"] == "key") {
                let Some(size) = room["size"].as_f64().filter(|s| *s != 0.0) else { continue };
                let (reach, at) = (size / 2.0 + 12.0, place(room));
                if exits.iter().any(|e| (e.0 - at.0).abs() <= reach && (e.1 - at.1).abs() <= reach) {
                    room["portal"] = json!(true);
                }
            }
        }
        markers.append(&mut lucky);
        // the map is placed by its orange-to-blue door line: a scene needs an orange room and a single blue one
        let of = |k: &str| rooms.iter().filter(|r| r["kind"] == k).collect::<Vec<_>>();
        let (orange, blue) = (of("orange"), of("blue"));
        if orange.is_empty() || blue.len() != 1 {
            return Err(format!("{} orange and {} blue rooms: no single pair", orange.len(), blue.len()));
        }
        let (dx, dz) = (place(blue[0]).0 - place(orange[0]).0, place(blue[0]).1 - place(orange[0]).1);
        let size = sd.get("mapUISize");
        Ok(json!({
            "scene": scene, "layout": scene - 20000, "difficulties": difficulties,
            "image": format!("maps/{scene}.png"), "layers": layers.iter().map(|n| format!("maps/{n}.png")).collect::<Vec<_>>(),
            "imageSize": if size.is_none() { json!([2048, 2048]) } else { list(size) },
            "worldToImage": { "ox": ox, "oy": oy, "sx": sx, "sz": sz },
            "doorVector": { "angle": round(dx.atan2(dz).to_degrees().rem_euclid(360.0), 1), "distance": round(dx.hypot(dz), 1) },
            "miniMapImageScale": list(sd.get("miniMapImageScale")), "mapImageScale": list(sd.get("mapImageScale")),
            "rooms": rooms, "markers": markers,
        }))
    }

    /// The island around the Lost Sanctums in team mode, as layouts.json has it: where the Egg Boat can come in, and
    /// the game's own marks on its map (tools/build_data.py `build_island`).
    pub fn island(&self, pm: &mut PmData) -> Res<J> {
        let sd = row(&self.scene_data, ISLAND).ok_or("no scene_data row")?.clone();
        let (ox, oy, sx, sz) = world_to_image(&sd)?;
        let to_img = |x: f64, z: f64| json!([round(ox + x * sx, 1), round(oy - z * sz, 1)]);
        let mut table = |name: &str| pm.table(&format!("Scene.{ISLAND}.{name}")).map_err(|e| format!("{name}: {e}"));
        let (entities, spawners, sandboxes, marks) = (table("scene_entity_data")?, table("scene_spawner_data")?, table("scene_sandbox_data")?, table("scene_mark_point_data")?);
        // The Egg Boat comes in at one of five spawn areas, three boats a few metres apart in each (the one mark the
        // game's map has is just one of them): a marker an area, at its middle
        let mut spawner_of: HashMap<i64, i64> = HashMap::new();
        for (k, s) in keyed(&spawners) {
            for group in rows(s.get("spawnGroups")) {
                rows(group.get("spawnIds")).into_iter().for_each(|e| { spawner_of.insert(int(e), k); });
            }
        }
        let mut area_of: HashMap<i64, i64> = HashMap::new();
        for (k, sb) in keyed(&sandboxes) {
            rows(sb.get("spawners")).into_iter().for_each(|s| { area_of.insert(int(s), k); });
        }
        // (the areas in the order of their numbers read as text, as the shipped data has them)
        let mut areas: BTreeMap<String, Vec<[f64; 3]>> = BTreeMap::new();
        for (k, e) in keyed(&entities) {
            if e.get("subType").as_str() == Some("Puppet") && BOAT_PUPPETS.contains(&int(e.get("idInType"))) {
                let area = spawner_of.get(&k).and_then(|s| area_of.get(s)).map_or("None".to_string(), i64::to_string);
                areas.entry(area).or_default().push(xyz(e.get("position")));
            }
        }
        let mut markers: Vec<J> = vec![];
        for boats in areas.values() {
            let n = boats.len() as f64;
            let (x, z) = (boats.iter().map(|p| p[0]).sum::<f64>() / n, boats.iter().map(|p| p[2]).sum::<f64>() / n);
            markers.push(json!({ "kind": "boat", "name": "Egg Boat", "room": 0, "world": [round(x, 2), round(z, 2)], "img": to_img(x, z), "group": "" }));
        }
        for m in rows(&marks) {
            let mut kind = ISLAND_MARKS.iter().find(|k| k.0 == int(m.get("markConfigId"))).map(|k| k.1);
            if kind == Some("boat") && !areas.is_empty() {
                // (covered by the spawn areas above)
                continue;
            }
            let title = m.get("infoTitle");
            let id = title.as_i64().or_else(|| title.as_str().and_then(|t| t.parse().ok()));
            let name = id.and_then(|id| self.english(&Value::Int(id)));
            if kind.is_none() && m.get("markType").as_f64() == Some(NAMED_PLACE) && name.is_some() {
                kind = Some("area");
            }
            let Some(kind) = kind else { continue };
            let p = xyz(m.get("markPosition"));
            markers.push(json!({
                "kind": kind, "name": name.unwrap_or_else(|| kind.to_string()), "room": 0, "world": [round(p[0], 2), round(p[2], 2)], "img": to_img(p[0], p[2]), "group": "",
            }));
        }
        let size = sd.get("mapUISize");
        Ok(json!({
            "scene": ISLAND, "layout": ISLAND, "kind": "island", "difficulties": [],
            "image": format!("maps/{ISLAND}.png"), "layers": [],
            "imageSize": if size.is_none() { json!([6144, 4096]) } else { list(size) },
            "worldToImage": { "ox": ox, "oy": oy, "sx": sx, "sz": sz }, "doorVector": { "angle": 0, "distance": 0 },
            "rooms": [], "markers": markers,
        }))
    }

    /// Does the game's data have rooms for this scene (is it a Sanctum)?
    pub fn has_rooms(pm: &mut PmData, scene: i64) -> bool {
        pm.table(&format!("Scene.{scene}.scene_room_data")).is_ok_and(|t| t.truthy())
    }
}

/// A map tile of the manifest: (column, row, texture name, bundle file name).
pub type Tile = (usize, usize, String, String);

/// The game's package manifest (YooAsset 1.4, as this game writes it): which bundle file holds each map tile.
pub struct Manifest {
    /// The build it is of.
    pub version: String,
    /// Tiles by picture key (`20073`, `20072_1_2_0`).
    pub tiles: BTreeMap<String, Vec<Tile>>,
    /// The bundles that hold a Sanctum's level (by name, without `.uab`): how many scenes each holds in all, and the
    /// Sanctum scenes among them.
    pub levels: BTreeMap<String, (usize, Vec<i64>)>,
    /// The bundle with the Egg Heist island's level, and the loading screen's.
    pub island: Option<String>,
    pub loading: Option<String>,
}

/// The Sanctum scene of a level's path in the manifest (`…/Level_FB_Random_Map_20073.unity`).
pub fn sanctum_level(path: &str) -> Option<i64> {
    path.rsplit('/').next()?.strip_prefix("Level_FB_Random_Map_")?.strip_suffix(".unity")?.parse().ok()
}

impl Manifest {
    /// Read for the tiles of the map pictures (`…/MapRes/Texture/<scene>…/UI_Img_Map…png`).
    pub fn read(path: &Path) -> Res<Manifest> {
        // (the file's name only: its folder can hold the PC's user name, and this is written to the helper's log)
        let d = std::fs::read(path).map_err(|e| format!("{}: {e}", path.file_name().unwrap_or_default().to_string_lossy()))?;
        let mut at = 0usize;
        let take = |at: &mut usize, n: usize| -> Res<&[u8]> {
            let s = d.get(*at..*at + n).ok_or_else(|| "the manifest ends early".to_string())?;
            *at += n;
            Ok(s)
        };
        let u16_ = |at: &mut usize| -> Res<usize> { Ok(u16::from_le_bytes(take(at, 2)?.try_into().unwrap()) as usize) };
        let i32_ = |at: &mut usize| -> Res<i64> { Ok(i64::from(i32::from_le_bytes(take(at, 4)?.try_into().unwrap()))) };
        let text = |at: &mut usize| -> Res<&[u8]> {
            let n = u16_(at)?;
            take(at, n)
        };
        if take(&mut at, 4)? != b"OOY\0" {
            return Err("not a package manifest".into());
        }
        let file_version = String::from_utf8_lossy(text(&mut at)?).into_owned();
        if !file_version.starts_with("1.4") {
            return Err(format!("a manifest of version {file_version}: not one this reads"));
        }
        take(&mut at, 3 + 4)?;
        text(&mut at)?;
        let version = String::from_utf8_lossy(text(&mut at)?).into_owned();
        // assets: path, bundle, the bundles it needs, a number
        let mut wanted: Vec<(String, usize, usize, String, i64)> = vec![];
        // scenes: how many each bundle holds, and the Sanctums' (bundle, scene)
        let mut scenes: HashMap<i64, usize> = HashMap::new();
        let mut sanctums: Vec<(i64, i64)> = vec![];
        let (mut island, mut loading) = (None, None);
        for _ in 0..i32_(&mut at)? {
            let path = text(&mut at)?;
            let tile = (path.len() > 30 && path.ends_with(b".png")).then(|| tile_of(&String::from_utf8_lossy(path))).flatten();
            let level = path.ends_with(b".unity").then(|| sanctum_level(&String::from_utf8_lossy(path)));
            let bundle = i32_(&mut at)?;
            let needs = u16_(&mut at)?;
            take(&mut at, 4 * needs + 4)?;
            if let Some((key, col, tile_row, name)) = tile {
                wanted.push((key, col, tile_row, name, bundle));
            }
            if path.ends_with(b"/RuntimeLevel_BW_GrabEggs.unity") {
                island = Some(bundle);
            } else if path.ends_with(b"/Level_SYS_Loading.unity") {
                loading = Some(bundle);
            }
            if let Some(level) = level {
                *scenes.entry(bundle).or_default() += 1;
                sanctums.extend(level.map(|scene| (bundle, scene)));
            }
        }
        // bundles: name, hash, checksum, size, the bundles that need it. The file is `<name>_<hash>.uab`
        let mut files: Vec<String> = vec![];
        let mut names: Vec<String> = vec![];
        for _ in 0..i32_(&mut at)? {
            let n = take(&mut at, 1)?[0] as usize;
            let name = String::from_utf8_lossy(take(&mut at, n)?).into_owned();
            let hash: String = take(&mut at, 16)?.iter().map(|b| format!("{b:02x}")).collect();
            take(&mut at, 8)?;
            let refs = u16_(&mut at)?;
            take(&mut at, 4 * refs)?;
            files.push(format!("{}_{hash}.uab", name.trim_end_matches(".uab")));
            names.push(name.trim_end_matches(".uab").to_string());
        }
        let mut levels: BTreeMap<String, (usize, Vec<i64>)> = BTreeMap::new();
        for (bundle, scene) in sanctums {
            let name = names.get(bundle as usize).ok_or("a level's bundle is not in the manifest")?;
            let l = levels.entry(name.clone()).or_insert((scenes.get(&bundle).copied().unwrap_or(0), vec![]));
            l.1.push(scene);
        }
        let mut tiles: BTreeMap<String, Vec<Tile>> = BTreeMap::new();
        for (key, col, tile_row, name, bundle) in wanted {
            let file = files.get(bundle as usize).ok_or("a tile's bundle is not in the manifest")?;
            tiles.entry(key).or_default().push((col, tile_row, name, file.clone()));
        }
        let named = |b: Option<i64>| b.and_then(|b| names.get(b as usize)).cloned();
        Ok(Manifest { version, tiles, levels, island: named(island), loading: named(loading) })
    }

    /// A scene's pictures: its ground level's key, then its other levels'.
    pub fn keys_of(&self, scene: i64) -> Vec<String> {
        let own = scene.to_string();
        self.tiles.keys().filter(|k| **k == own || k.starts_with(&format!("{own}_"))).cloned().collect()
    }
}

/// (picture key, column, row, texture name) of a map tile's asset path:
/// `…/MapRes/Texture/20073/UI_Img_Map_20073_0_4.png`, `…/Texture/20072_1/2/UI_Img_Map_Layer_20072_1_2_0_7_2.png`.
fn tile_of(path: &str) -> Option<(String, usize, usize, String)> {
    let rest = path.split_once("/MapRes/Texture/")?.1;
    if rest.contains("/Mini/") {
        return None;
    }
    let parts: Vec<&str> = rest.split('/').collect();
    let stem = parts.last()?.strip_suffix(".png")?;
    if !stem.starts_with("UI_Img_Map") {
        return None;
    }
    let numbers: Vec<&str> = stem.split('_').collect();
    let (col, tile_row) = (numbers.get(numbers.len().checked_sub(2)?)?.parse().ok()?, numbers.last()?.parse().ok()?);
    let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    let key = match parts.as_slice() {
        [scene, _] if digits(scene) => scene.to_string(),
        [level, sub, _] => {
            let (scene, a) = level.split_once('_')?;
            if !digits(scene) || !digits(a) || !digits(sub) {
                return None;
            }
            format!("{scene}_{a}_{sub}_{}", numbers.get(numbers.len().checked_sub(3)?)?)
        }
        _ => return None,
    };
    Some((key, col, tile_row, stem.to_string()))
}

/// The installed game: its data folder and its tables.
#[derive(Clone, Debug, PartialEq)]
pub struct Game {
    /// `…/Aniimo_Data`.
    pub data: PathBuf,
    pub tables: PathBuf,
}

impl Game {
    /// The install the game's log names (else Steam's), as aLogs finds it.
    pub fn find(player_log: Option<&Path>) -> Option<Game> {
        let tables = alogs_gamedata::gamedata::find_game_data(player_log)?;
        let data = tables.ancestors().nth(7)?.to_path_buf();
        Some(Game { data, tables })
    }

    fn packages(&self) -> [PathBuf; 2] {
        let rel = Path::new("cvs").join("res").join("uab").join("win").join("DefaultPackage");
        [self.data.join(&rel), self.data.join("StreamingAssets").join(&rel)]
    }

    /// The newest package manifest: a patched install keeps newer ones beside the one it shipped with.
    pub fn manifest(&self) -> Option<PathBuf> {
        let mut found: Vec<(u64, PathBuf)> = vec![];
        for dir in self.packages().iter().flat_map(|p| [p.clone(), p.join("ManifestFiles")]) {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if let Some(v) = name.strip_prefix("PackageManifest_DefaultPackage_").and_then(|n| n.strip_suffix(".bytes")).and_then(|n| n.parse().ok()) {
                    found.push((v, e.path()));
                }
            }
        }
        found.into_iter().max_by_key(|f| f.0).map(|f| f.1)
    }

    /// A bundle's file: the patched copy first (the download cache keeps each under a folder of its own), else the
    /// one the game shipped with.
    pub fn bundle(&self, file: &str) -> Option<PathBuf> {
        let [patched, shipped] = self.packages();
        let hash = file.rsplit('_').next()?.strip_suffix(".uab")?;
        let mut stack = vec![(patched.join("CacheBundleFiles"), 0)];
        while let Some((dir, depth)) = stack.pop() {
            for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let (path, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
                if path.is_dir() {
                    // (folders are named by the first two letters of the hash, then the hash)
                    if depth < 3 && (name.len() <= 2 && hash.starts_with(&name) || name == hash) {
                        stack.push((path, depth + 1));
                    }
                } else if name == file || (name.ends_with(".uab") || name == "__data") && path.to_string_lossy().contains(hash) {
                    return Some(path);
                }
            }
        }
        Some(shipped.join(file)).filter(|p| p.exists())
    }

    /// A map picture put together from its tiles (RGBA, top row first), or why not.
    pub fn picture(&self, tiles: &[Tile]) -> Res<(usize, usize, Vec<u8>)> {
        let mut by_bundle: BTreeMap<&str, Vec<&Tile>> = BTreeMap::new();
        tiles.iter().for_each(|t| by_bundle.entry(t.3.as_str()).or_default().push(t));
        let mut read: Vec<(usize, usize, alogs_pil::Image)> = vec![];
        for (file, wanted) in by_bundle {
            let path = self.bundle(file).ok_or(format!("the bundle {file} is not in the install"))?;
            // (said without the reader's own words: they may hold the file's whole path, and this goes to the helper's log)
            let env = alogs_unity::Env::load(&[path]).map_err(|_| format!("the bundle {file} could not be read"))?;
            let names: HashMap<&str, (usize, usize)> = wanted.iter().map(|t| (t.2.as_str(), (t.0, t.1))).collect();
            for o in env.objects().filter(|o| env.class_id(*o) == alogs_unity::CLASS_TEXTURE2D) {
                if let Some(at) = env.peek_name(o).and_then(|n| names.get(n.as_str()).copied()) {
                    read.push((at.0, at.1, env.texture(o)?.convert(alogs_pil::Mode::Rgba)));
                }
            }
        }
        if read.len() != tiles.len() || read.is_empty() {
            return Err(format!("{} of {} tiles found", read.len(), tiles.len()));
        }
        let (tw, th) = read[0].2.size();
        let (cols, tile_rows) = (read.iter().map(|t| t.0).max().unwrap_or(0) + 1, read.iter().map(|t| t.1).max().unwrap_or(0) + 1);
        if cols > 64 || tile_rows > 64 || tw == 0 || tw > 1024 || read.iter().any(|t| t.2.size() != (tw, th)) {
            return Err("tiles of unexpected sizes".into());
        }
        // tile names are <column>_<row>, row 0 at the top
        let (w, h) = (cols * tw, tile_rows * th);
        let mut out = vec![0u8; w * h * 4];
        for (col, tile_row, im) in &read {
            let bytes = im.tobytes();
            for y in 0..th {
                let to = ((tile_row * th + y) * w + col * tw) * 4;
                out[to..to + tw * 4].copy_from_slice(&bytes[y * tw * 4..(y + 1) * tw * 4]);
            }
        }
        Ok((w, h, out))
    }
}

/// Writes an RGBA picture as a PNG.
pub fn write_png(path: &Path, w: usize, h: usize, rgba: &[u8]) -> Res<()> {
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w as u32, h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().and_then(|mut wr| wr.write_image_data(rgba)).map_err(|e| e.to_string())
}

/// Which Sanctums' levels each of the game's level bundles holds (`Manifest::levels`), of one build of the game. The
/// game's log names the bundle it loads as the player goes into a Sanctum, with how many scenes are in it
/// (`[ABDIAG] cached scene paths name='mres_level_runtime_exunity_3.uab' count=5`, half a second to two seconds after
/// the Sanctum's scene is made, whatever the game's settings): the Sanctum is one of that bundle's. In 41 of 41
/// entries of players' logs where the game also named the Sanctum itself, it was one of them (19 Dec 2026, build
/// 4192295: 44 pool Sanctums over seven bundles, one to six of a difficulty in each).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Levels {
    pub version: String,
    pub bundles: BTreeMap<String, (usize, Vec<i64>)>,
    pub island: Option<String>,
    pub loading: Option<String>,
}

impl Levels {
    /// Read from the installed game's newest manifest, or why not.
    pub fn read(player_log: Option<&Path>) -> Res<Levels> {
        let game = Game::find(player_log).ok_or("no installed game found")?;
        let m = Manifest::read(&game.manifest().ok_or("no package manifest")?)?;
        Ok(Levels { version: m.version, bundles: m.levels, island: m.island, loading: m.loading })
    }

    /// The names of the bundles that tell where the player is (game_log.rs), when the manifest has them all.
    pub fn places(&self) -> Option<crate::game_log::Bundles> {
        let (island, loading) = (self.island.clone()?, self.loading.clone()?);
        (!self.bundles.is_empty()).then(|| crate::game_log::Bundles { loading, island, sanctums: self.bundles.keys().cloned().collect(), sure: true })
    }

    /// The Sanctum scenes of the bundle the game's log named, with the count it gave. None when this build's manifest
    /// has no such bundle of levels or another count for it: then the manifest read is not the running game's, and
    /// says nothing.
    pub fn sanctums(&self, bundle: &str, count: usize) -> Option<&[i64]> {
        self.bundles.get(bundle).filter(|b| b.0 == count && !b.1.is_empty()).map(|b| &b.1[..])
    }
}

/// What a look at the installed game came to.
#[derive(Default)]
pub struct Found {
    /// Layouts built here, as layouts.json has them, with their pictures under `root`.
    pub layouts: Vec<J>,
    pub root: PathBuf,
    /// Scenes a pool names that have no map, neither shipped nor built, and why not.
    pub unmapped: Vec<(i64, String)>,
    /// ...and the difficulties whose pools name each of them.
    pub unmapped_in: Vec<(i64, Vec<String>)>,
    /// What was done, for the helper's log.
    pub told: Vec<String>,
}

/// The layouts the game's pools name that `have` (the shipped ones' scenes) lacks, built under `store` (the helper's
/// own folder). Kept from one start to the next: built again only when the game's tables or its manifest change.
pub fn missing(have: &[i64], player_log: Option<&Path>, store: &Path) -> Found {
    let mut out = Found { root: store.to_path_buf(), ..Found::default() };
    let Some(game) = Game::find(player_log) else {
        out.told.push("game layouts: no installed game found, the shipped maps are used as they are".into());
        return out;
    };
    let manifest = game.manifest();
    let meta = |p: &Path| {
        let m = std::fs::metadata(p).ok()?;
        Some((m.len(), m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())))
    };
    let named = manifest.as_deref().and_then(|m| Some((m.file_name()?.to_string_lossy().into_owned(), meta(m)?)));
    let stamp = json!({ "tables": meta(&game.tables), "manifest": named, "have": have, "reader": 5 });
    let kept = store.join("built.json");
    if let Some(k) = std::fs::read_to_string(&kept).ok().and_then(|t| serde_json::from_str::<J>(&t).ok())
        && k["stamp"] == stamp
    {
        out.layouts = k["layouts"].as_array().cloned().unwrap_or_default();
        let pair = |x: &J| (x[0].as_i64().unwrap_or(0), x[1].as_str().unwrap_or("").to_string());
        out.unmapped = k["unmapped"].as_array().map_or(vec![], |u| u.iter().map(pair).collect());
        let pools = |x: &J| (x[0].as_i64().unwrap_or(0), x[1].as_array().map_or(vec![], |d| d.iter().filter_map(|s| s.as_str().map(str::to_string)).collect()));
        out.unmapped_in = k["unmapped_in"].as_array().map_or(vec![], |u| u.iter().map(pools).collect());
        return out;
    }
    let begun = std::time::Instant::now();
    // (a second and more of one processor, as the helper starts after a game update: behind everything else)
    if let Err(e) = crate::engine::behind(|| build(&game, manifest.as_deref(), have, store, &mut out)) {
        out.told.push(format!("game layouts: the game's data could not be read ({e}): the shipped maps are used as they are"));
        return out;
    }
    let _ = std::fs::create_dir_all(store);
    let _ = std::fs::write(&kept, json!({ "stamp": stamp, "layouts": out.layouts, "unmapped": out.unmapped, "unmapped_in": out.unmapped_in }).to_string());
    out.told.push(format!(
        "game layouts: the game's pools read in {:.1} s: {} built here, {} without a map",
        begun.elapsed().as_secs_f64(),
        out.layouts.len(),
        out.unmapped.len()
    ));
    out
}

fn build(game: &Game, manifest: Option<&Path>, have: &[i64], store: &Path, out: &mut Found) -> Res<()> {
    let mut pm = PmData::open(&game.tables).map_err(|e| e.to_string())?;
    let mut tables = Tables::read(&mut pm, GameText::open(&game.tables).ok())?;
    let lacking: Vec<i64> = tables.pool_scenes().into_iter().filter(|s| !have.contains(s)).collect();
    if lacking.is_empty() {
        return Ok(());
    }
    let manifest = manifest.ok_or("no package manifest".to_string()).and_then(Manifest::read);
    for scene in lacking {
        let made = (|| -> Res<J> {
            let manifest = manifest.as_ref().map_err(|e| e.clone())?;
            let keys = manifest.keys_of(scene);
            if !keys.contains(&scene.to_string()) {
                return Err("no map picture in the game's files".into());
            }
            let layers: Vec<String> = keys.iter().filter(|k| **k != scene.to_string()).cloned().collect();
            let layout = tables.layout(&mut pm, scene, &layers)?;
            std::fs::create_dir_all(store.join("maps")).map_err(|e| e.to_string())?;
            for key in &keys {
                let (w, h, rgba) = game.picture(&manifest.tiles[key])?;
                write_png(&store.join("maps").join(format!("{key}.png")), w, h, &rgba)?;
            }
            Ok(layout)
        })();
        match made {
            Ok(l) => {
                out.told.push(format!("game layouts: Layout {} is in the game's pools and not in these maps: built from the installed game", scene - 20000));
                out.layouts.push(l);
            }
            Err(e) => {
                out.told.push(format!("game layouts: Layout {} is in the game's pools and not in these maps, and could not be built ({e})", scene - 20000));
                out.unmapped.push((scene, e));
                out.unmapped_in.push((scene, DIFFICULTIES.iter().map(|d| d.1).filter(|d| tables.pools.get(d).is_some_and(|p| p.contains(&scene))).map(str::to_string).collect()));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
impl Game {
    /// The installed game for the tests run by hand. `ALOGS_SANCTUM_TABLES` names another copy of its tables to read
    /// in their place (a pmdata.bin with LuaScripts.xdf four folders up, as the install has them): right after a game
    /// update the install's own are still the old build's until the game has been started once, while its pictures
    /// are the new build's already.
    pub fn for_tests() -> Game {
        let mut game = Game::find(None).expect("no installed game");
        if let Ok(tables) = std::env::var("ALOGS_SANCTUM_TABLES") {
            game.tables = PathBuf::from(tables);
        }
        game
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tables a room's Lucky Pouchwisp spots are read from, as small ones made by hand.
    fn tables(sandboxes: J, spawners: J, item_groups: J) -> Tables {
        Tables {
            scene_data: Value::None,
            sandboxes: Value::from_json(&sandboxes),
            spawners: Value::from_json(&spawners),
            entities: Value::None,
            chests: Value::None,
            item_groups: Value::from_json(&item_groups),
            lucky_name: Value::None,
            altar_name: Value::None,
            key_doors: HashMap::new(),
            bosses: HashSet::new(),
            text: None,
            chest_names: HashMap::new(),
            pools: BTreeMap::new(),
        }
    }

    /// Where a room can spawn a Lucky Pouchwisp: at the spawners that name a group giving it some of the group's
    /// weight. The spawners of a room's packs, a metre apart, are one spot at their middle; under water is a spot of
    /// its own; a spot is of the difficulties any of its spawners is of (the mask's bit 5 is Chaos, 4 Nightmare; no
    /// mask is every difficulty).
    #[test]
    fn a_lucky_pouchwisps_spots_are_its_groups_spawners() {
        let groups = json!({ "2": {
            "6": { "11016101050": { "probability": 10 } },
            "15": { "11016101050": { "probability": 0 }, "11063300050": { "probability": 10 } },
        } });
        let sandboxes = json!({
            "1": { "spawners": [11, 12], "sandBoxTag": 0 },
            "2": { "spawners": [21], "sandBoxTag": 0 },
            "3": { "spawners": [31], "sandBoxTag": 1 },
            "4": { "spawners": [41, 42] },
            "5": { "spawners": [51, 52] },
        });
        let spawners = json!({
            "11": { "itemType": 2, "itemGroupId": 15, "position": [-9.54, 2.5, 11.52] },
            "12": { "itemType": 2, "itemGroupId": 6, "position": [-9.0, 2.5, 11.0] },
            "21": { "itemType": 2, "itemGroupId": 15, "difficultyLevel": 32, "position": [-9.4, 2.4, 12.01] },
            "31": { "itemType": 2, "itemGroupId": 15, "position": [-9.5, -10.96, 11.5] },
            "41": { "itemType": 2, "itemGroupId": 15, "difficultyLevel": 32, "position": [15.0, 0.5, -15.0] },
            "42": { "itemType": 2, "itemGroupId": 15, "difficultyLevel": 48, "position": [16.0, 0.5, -14.0] },
            "51": { "position": [1.0, 0.0, 1.0], "spawnGroups": [] },
            "52": { "itemType": 2, "itemGroupId": 99, "position": [2.0, 0.0, 2.0] },
        });
        let every = vec!["Normal", "Hard", "Nightmare", "Chaos"];
        let t = tables(sandboxes.clone(), spawners.clone(), groups);
        // (6: a sandbox the game's data doesn't have)
        let spots = t.lucky_spots(&[1, 2, 3, 4, 5, 6]);
        assert_eq!(spots.len(), 3, "{spots:?}");
        assert_eq!(spots[0], ([(-9.54 + -9.4) / 2.0, (2.5 + 2.4) / 2.0, (11.52 + 12.01) / 2.0], false, every.clone()), "two packs' spawners, one of them of every difficulty");
        assert_eq!(spots[1], ([-9.5, -10.96, 11.5], true, every.clone()), "under water: a spot of its own");
        assert_eq!(spots[2], ([15.5, 0.5, -14.5], false, vec!["Nightmare", "Chaos"]), "Chaos only and Nightmare with Chaos");
        assert_eq!(t.lucky_spots(&[2]), [([-9.4, 2.4, 12.01], false, vec!["Chaos"])], "a pack whose spawner is Chaos only");
        assert!(t.lucky_spots(&[5]).is_empty(), "an ordinary spawner, and one of a group there is none of");
        // the group as it was until the game's build 4238634 (all of its weight the Umbral Budclaw's): no spot
        let before = json!({ "2": { "15": { "11016101050": { "probability": 10 }, "11063300050": { "probability": 0 } } } });
        assert!(tables(sandboxes.clone(), spawners.clone(), before).lucky_spots(&[1, 2, 3, 4, 5]).is_empty());
        // a game without the table
        assert!(tables(sandboxes, spawners, J::Null).lucky_spots(&[1, 2, 3, 4, 5]).is_empty());
    }

    /// A room's altars: the puppets 710050 its sandboxes spawn, no other thing.
    #[test]
    fn a_rooms_altars_are_its_own_puppets() {
        let sandboxes = json!({ "1": { "spawners": [11] }, "2": { "spawners": [21, 22] } });
        let spawners = json!({
            "11": { "spawnGroups": [{ "spawnIds": [111, 112] }] },
            "21": { "spawnGroups": [{ "spawnIds": [211] }] },
            "22": { "itemType": 2, "itemGroupId": 15, "position": [1.0, 0.0, 1.0] },
        });
        let mut t = tables(sandboxes, spawners, J::Null);
        t.entities = Value::from_json(&json!({
            "111": { "subType": "Puppet", "idInType": 710050, "position": [21.34, 0.79, -3.96] },
            "112": { "subType": "Puppet", "idInType": 710048, "position": [1.0, 2.0, 3.0] },
            "211": { "subType": "ResourceBox", "idInType": 710050, "position": [4.0, 5.0, 6.0] },
        }));
        assert_eq!(t.altars(&[1, 2, 3]), [[21.34, 0.79, -3.96]]);
        assert!(t.altars(&[2]).is_empty());
    }

    #[test]
    fn a_tile_is_read_from_its_path() {
        let ground = tile_of("Assets/Res/XGUI/Panel/MapRes/Texture/20073/UI_Img_Map_20073_0_4.png");
        assert_eq!(ground, Some(("20073".into(), 0, 4, "UI_Img_Map_20073_0_4".into())));
        let level = tile_of("Assets/Res/XGUI/Panel/MapRes/Texture/20072_1/2/UI_Img_Map_Layer_20072_1_2_0_7_2.png");
        assert_eq!(level, Some(("20072_1_2_0".into(), 7, 2, "UI_Img_Map_Layer_20072_1_2_0_7_2".into())));
        // the small copies and the levels below ground are no map of a floor here
        assert_eq!(tile_of("Assets/Res/XGUI/Panel/MapRes/Texture/20073/Mini/UI_Img_Map_20073_0_0.png"), None);
        assert_eq!(tile_of("Assets/Res/XGUI/Panel/MapRes/Texture/20072_1/-1/UI_Img_Map_Layer_20072_1_-1_0_0_3.png"), None);
        assert_eq!(tile_of("Assets/Res/XGUI/Common/Popup/UI_Node_Popup_Down_Key.prefab"), None);
    }

    /// A manifest as the game writes it: a map tile and something else in two bundles, and three levels (two of them
    /// Sanctums) in a third.
    fn manifest(sign: &[u8]) -> Vec<u8> {
        let text = |s: &str| [&(s.len() as u16).to_le_bytes()[..], s.as_bytes()].concat();
        let mut d = sign.to_vec();
        d.extend(text("1.4.17"));
        d.extend([0, 0, 1, 4, 0, 0, 0]);
        d.extend(text("DefaultPackage"));
        d.extend(text("4192295"));
        d.extend(7i32.to_le_bytes());
        // (path, bundle, the bundles it needs, a number)
        d.extend(text("Assets/Res/XGUI/Common/Popup/UI_Node_Popup_Down_Key.prefab"));
        d.extend([0i32.to_le_bytes().to_vec(), 2u16.to_le_bytes().to_vec(), 1i32.to_le_bytes().to_vec(), 7i32.to_le_bytes().to_vec(), 33i32.to_le_bytes().to_vec()].concat());
        d.extend(text("Assets/Res/XGUI/Panel/MapRes/Texture/20081/UI_Img_Map_20081_3_5.png"));
        d.extend([1i32.to_le_bytes().to_vec(), 0u16.to_le_bytes().to_vec(), 0i32.to_le_bytes().to_vec()].concat());
        for level in ["Level_FB_Random_Map_20073/Level_FB_Random_Map_20073", "Level_FB_Random_Map_20077/Level_FB_Random_Map_20077", "Level_BW_Ark/Level_BW_Ark"] {
            d.extend(text(&format!("Assets/Res/Level/Runtime/{level}.unity")));
            d.extend([2i32.to_le_bytes().to_vec(), 0u16.to_le_bytes().to_vec(), 0i32.to_le_bytes().to_vec()].concat());
        }
        for (level, bundle) in [("Runtime/Level_BW_GrabEggs/RuntimeLevel_BW_GrabEggs", 2i32), ("System/Level_SYS_Loading", 0)] {
            d.extend(text(&format!("Assets/Res/Level/{level}.unity")));
            d.extend([bundle.to_le_bytes().to_vec(), 0u16.to_le_bytes().to_vec(), 0i32.to_le_bytes().to_vec()].concat());
        }
        d.extend(3i32.to_le_bytes());
        // (name, hash, checksum, size, the bundles that need it)
        for (name, hash, refs) in [("ar_xgui_common.uab", 0x11u8, 1u16), ("mres_xgui_panel_expng_8.uab", 0xabu8, 0u16), ("mres_level_runtime_exunity_4.uab", 0xcdu8, 0u16)] {
            d.push(name.len() as u8);
            d.extend(name.as_bytes());
            d.extend([hash; 16]);
            d.extend([0u8; 8]);
            d.extend(refs.to_le_bytes());
            d.extend(vec![0u8; 4 * refs as usize]);
        }
        d
    }

    #[test]
    fn the_manifest_says_which_bundle_holds_a_tile() {
        let file = std::env::temp_dir().join(format!("sanctum-manifest-{}.bytes", std::process::id()));
        std::fs::write(&file, manifest(b"OOY\0")).unwrap();
        let m = Manifest::read(&file).unwrap();
        assert_eq!(m.version, "4192295");
        assert_eq!(m.tiles.len(), 1);
        assert_eq!(m.tiles["20081"], vec![(3, 5, "UI_Img_Map_20081_3_5".to_string(), format!("mres_xgui_panel_expng_8_{}.uab", "ab".repeat(16)))]);
        assert_eq!(m.keys_of(20081), vec!["20081".to_string()]);
        assert!(m.keys_of(2008).is_empty());
        // the bundle of the Sanctums' levels: four scenes in all, two of them Sanctums
        assert_eq!(m.levels.len(), 1);
        assert_eq!(m.levels["mres_level_runtime_exunity_4"], (4, vec![20073, 20077]));
        let levels = Levels { version: m.version.clone(), bundles: m.levels.clone(), island: m.island.clone(), loading: m.loading.clone() };
        assert_eq!(levels.sanctums("mres_level_runtime_exunity_4", 4), Some(&[20073, 20077][..]));
        assert_eq!(levels.sanctums("mres_level_runtime_exunity_4", 5), None, "another build's bundle of that name: not trusted");
        assert_eq!(levels.sanctums("mres_xgui_panel_expng_8", 1), None, "no bundle of levels");
        let places = levels.places().unwrap();
        assert_eq!((places.island.as_str(), places.loading.as_str(), places.sure), ("mres_level_runtime_exunity_4", "ar_xgui_common", true));
        assert!(Levels { island: None, ..levels.clone() }.places().is_none(), "one of them not found: not trusted");
        // another file, or one cut short, is refused rather than half read
        std::fs::write(&file, manifest(b"PK\x03\x04")).unwrap();
        assert!(Manifest::read(&file).is_err());
        let whole = manifest(b"OOY\0");
        std::fs::write(&file, &whole[..whole.len() - 9]).unwrap();
        assert!(Manifest::read(&file).is_err());
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn numbers_round_as_the_shipped_data_was_rounded() {
        assert_eq!((round(2.675, 2), round(1240.04, 1), round(-0.05, 1).abs(), round(680.1499, 1)), (2.67, 1240.0, 0.1, 680.1));
        let (x, z) = rotate(10.0, 0.0, 90.0);
        assert!(x.abs() < 1e-9 && (z + 10.0).abs() < 1e-9, "{x} {z}");
    }

    /// With the game installed (`ALOGS_SANCTUM_ASSETS` set, as for measure.rs): every shipped Sanctum layout built from
    /// the game's own files comes out as layouts.json has it, and a map picture as the shipped one.
    #[test]
    #[ignore]
    fn the_shipped_layouts_are_built_the_same_from_the_game() {
        let Ok(assets) = std::env::var("ALOGS_SANCTUM_ASSETS") else { return };
        let shipped: J = serde_json::from_str(&std::fs::read_to_string(Path::new(&assets).join("layouts.json")).unwrap()).unwrap();
        let game = Game::for_tests();
        let begun = std::time::Instant::now();
        let mut pm = PmData::open(&game.tables).unwrap();
        let mut tables = Tables::read(&mut pm, GameText::open(&game.tables).ok()).unwrap();
        println!("tables read in {:.1} s; pools {:?}", begun.elapsed().as_secs_f64(), tables.pools.iter().map(|p| (p.0, p.1.len())).collect::<Vec<_>>());
        let begun = std::time::Instant::now();
        let manifest = Manifest::read(&game.manifest().unwrap()).unwrap();
        println!("manifest {} read in {:.1} s: {} pictures", manifest.version, begun.elapsed().as_secs_f64(), manifest.tiles.len());
        fn differ(a: &J, b: &J, at: &str, out: &mut Vec<String>) {
            match (a, b) {
                (J::Object(x), J::Object(y)) => {
                    for k in x.keys().chain(y.keys().filter(|k| !x.contains_key(*k))) {
                        differ(x.get(k).unwrap_or(&J::Null), y.get(k).unwrap_or(&J::Null), &format!("{at}.{k}"), out);
                    }
                }
                (J::Array(x), J::Array(y)) if x.len() == y.len() => x.iter().zip(y).enumerate().for_each(|(i, (p, q))| differ(p, q, &format!("{at}[{i}]"), out)),
                (J::Number(x), J::Number(y)) if (x.as_f64().unwrap() - y.as_f64().unwrap()).abs() < 1e-9 => {}
                _ if a == b => {}
                _ => out.push(format!("{at}: {a} here, {b} shipped")),
            }
        }
        let (mut same, mut all) = (0, 0);
        for l in shipped["layouts"].as_array().unwrap().iter().filter(|l| l["kind"] != "island") {
            let scene = l["scene"].as_i64().unwrap();
            let layers: Vec<String> = manifest.keys_of(scene).into_iter().filter(|k| *k != scene.to_string()).collect();
            all += 1;
            match tables.layout(&mut pm, scene, &layers) {
                Ok(built) => {
                    let mut diffs = vec![];
                    differ(&built, l, "", &mut diffs);
                    same += usize::from(diffs.is_empty());
                    if !diffs.is_empty() {
                        println!("  Layout {}: {} differences, the first: {}", scene - 20000, diffs.len(), diffs.iter().take(3).cloned().collect::<Vec<_>>().join(" | "));
                    }
                }
                Err(e) => println!("  Layout {}: not built: {e}", scene - 20000),
            }
        }
        println!("{same} of {all} layouts come out as shipped");
        // a picture, against the shipped one (which is in 256 colours: a few grey levels off)
        for key in ["20073", "20072_1_2_0"] {
            let begun = std::time::Instant::now();
            let (w, h, rgba) = game.picture(&manifest.tiles[key]).unwrap();
            let took = begun.elapsed().as_secs_f64();
            let old = crate::vision::imread(&Path::new(&assets).join("maps").join(format!("{key}.png"))).unwrap();
            assert_eq!((w, h, old.c), (old.w, old.h, 4), "{key}");
            // (the shipped picture is read as BGRA)
            let (mut off, mut seen, mut alpha) = (0u64, 0u64, 0u64);
            for (p, q) in rgba.chunks_exact(4).zip(old.data.chunks_exact(4)) {
                alpha += u64::from((p[3] > 128) != (q[3] > 128));
                if p[3] > 128 && q[3] > 128 {
                    seen += 1;
                    off += u64::from(p[0].abs_diff(q[2]).max(p[1].abs_diff(q[1])).max(p[2].abs_diff(q[0])));
                }
            }
            println!("picture {key}: {w} x {h} in {took:.1} s; off the shipped one by {:.1} levels where both show, {alpha} pixels shown in one only", off as f64 / seen.max(1) as f64);
            assert!(off as f64 / (seen.max(1) as f64) < 8.0 && alpha < (w * h / 500) as u64, "{key}");
        }
        assert_eq!(same, all);
    }

    /// With the game installed: two layouts taken out of what the maps have are built from the game into a folder,
    /// with their pictures, taken into the layouts and kept for the next start.
    #[test]
    #[ignore]
    fn a_layout_these_maps_lack_is_built_from_the_game() {
        let Ok(assets) = std::env::var("ALOGS_SANCTUM_ASSETS") else { return };
        let mut db = crate::layout_db::LayoutDb::load(Path::new(&assets)).unwrap();
        let shipped = db.layouts.clone();
        db.layouts.retain(|l| l.scene != 20073 && l.scene != 20072);
        let have: Vec<i64> = db.layouts.iter().map(|l| l.scene).collect();
        let store = std::env::temp_dir().join(format!("sanctum-game-layouts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&store);
        let begun = std::time::Instant::now();
        let found = missing(&have, None, &store);
        println!("{:.1} s: {:?}", begun.elapsed().as_secs_f64(), found.told);
        assert_eq!((found.layouts.len(), found.unmapped.len()), (2, 0));
        // the next start reads what was kept
        let begun = std::time::Instant::now();
        let again = missing(&have, None, &store);
        println!("kept: {:.3} s", begun.elapsed().as_secs_f64());
        assert!(again.told.is_empty() && again.layouts == found.layouts);
        assert_eq!(db.add_from_game(found), 2);
        for scene in [20072, 20073] {
            let (built, was) = (db.by_scene(scene).unwrap(), shipped.iter().find(|l| l.scene == scene).unwrap());
            assert_eq!(
                (built.rooms.len(), built.markers.len(), built.layers.len(), &built.difficulties),
                (was.rooms.len(), was.markers.len(), was.layers.len(), &was.difficulties)
            );
            for floor in 0..crate::layout_db::LayoutDb::floor_count(built) {
                let p = db.floor_path(built, floor);
                assert!(p.starts_with(&store) && p.exists(), "{}", p.display());
                let m = crate::vision::imread(&p).unwrap();
                assert!(m.c == 4 && m.w == 2048, "{} x {} x {}", m.w, m.h, m.c);
            }
        }
        assert!(db.layouts.last().is_some_and(|l| l.is_island()) && db.unmapped.is_empty());
        let _ = std::fs::remove_dir_all(&store);
    }
}

