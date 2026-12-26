"""Build the app's layout database from the Aniimo install (read-only).

Writes app/SanctumHelper/Assets/layouts.json and copies the stitched map images
(build/maps, made by extract_maps.py) next to it.

    python tools/extract_maps.py
    python tools/build_data.py [--game D:/PawPrint/Aniimo]

Facts this relies on (checked against the game, 2026-10-24, data patch 3746914):
- Team-mode Egg Heist is rob_egg_born_data[3005]. DungeonList[2..5] are the
  layout pools for Normal, Hard, Nightmare, Chaos ("Layout NN" = scene 200NN).
  A pool can name a scene more than once (since build 4238634 the Nightmare and
  Chaos pools name 20031/33/38/61/62 twice): written to "pools" as the game has it.
- Scene.<id>.scene_room_data lists the rooms: roomType 3 = orange door (start),
  4 = blue door, 2 = corridor, 6 = Limited-Time Challenge (octagonal room),
  (Season 2's 20073-20080 have no roomType 3: their orange door is the type-4 room
  holding the Egg Heist entrance portal, see ENTRANCE_PORTAL).
- Key rooms: a room one of whose sandboxes holds a key door, a level item whose
  level_item_config row has subType GrabEggDoor (463 blue, 464 purple, 465 golden),
  whatever the prefab is called: besides the _Key prefabs, Season 2's 20071-20080
  each have one in a Level_Room_30_017 room (build 4175311).
- Boss rooms: a room one of whose sandboxes spawns a boss (puppet_data monsterType 2)
  and no egg nest (the nest guardian is monsterType 2 too, beside its nest): the
  Level_Room_30_BOSS rooms. In 20031/33/38/61/62 that room was a second roomType 3;
  it is "boss", the start room stays the one "orange". Since build 4238634 (24 Dec 2026)
  those five are Level_Room_30_BOSS_002 rooms of roomType 1 (Alpha Snowfield Bouldus,
  sandbox "…_雪天BOSS"), found by the same rule; 20071/73/74/75/77-80 keep Level_Room_30_BOSS.
- Room contents live in the room-template scene 10000: sandbox -> spawner ->
  entity, with positions local to the room prefab (rotated by the room's yaw).
- scene_data[<id>] maps world (x, z) to the 2048x2048 map image with two
  reference points (PointA/B world <-> MapA/B image, image y is negative).
- Key room portals (Season 2, build 4175311 on): sandboxes with sandBoxConfigType 9
  (RandomMapBatchUtils.sandBoxConfigType.KeyRoomPortal). sandBoxLevel 1 is a spot where
  the entrance portal (puppet 710048, "Key Room Entrance") can appear, 2 the exit portal
  (710049) in the small room beside a key room that no corridor leads to. Their place
  is the sandbox's own position (most have no spawner). sandBoxTag 1 = underwater.
  Which of a layout's entrance spots get a portal in a run is not in the client's files.
  Entrance sandboxes also sit in rooms of layouts that have no exit portal (20031,
  20033, 20038, 20061, 20062): nothing to lead to there, so they are left out.
- The Lucky Pouchwisp (build 4238634, 24 Dec 2026: puppet 11063300050, the Aniimo that blesses a
  team for a Legendary Ancient Relic) is placed by no scene. It comes from spawners that name a
  group of spawner_item_group_data (itemType, itemGroupId) instead of an entity: group (2, 15)
  gives it all of the group's weight ("probability" 10 of 10; until that build the weight was
  Umbral Budclaw's). Eight spawners of the room-template scene name that group, in the monster
  packs (sandBoxConfigType 5) of Level_Room_40_009, 40_013, 50_013 and 30_020_UniqueBulid: 32
  rooms of 20071-20080, 2 to 5 a scene. Their place is the spawner's own position, local to the
  room as an entity's is.
  A room gets one of its packs in a run (RandomMapBatchUtils.deploy: by the reward level the
  room draws, M0 to M4 = the pack's sandBoxLevel), so a spot is only possible; the spots of a
  room's packs lie within a metre of one another and are one mark.
  A spawner's difficultyLevel is a mask of the difficulties it spawns on, bit (hardLv - 1) with
  hardLv 3 Normal to 6 Chaos, the DungeonList index: 32 = Chaos only, 48 = Nightmare and Chaos,
  none = every one. No script of the client reads it; the reading is from the data (the masks
  are 32, 48 and 56 on 466 of 471 spawners; an egg nest sandbox of hardLv 4 carries 8; test
  sandboxes from before Chaos carry 31). 15 of the 32 rooms have only Chaos spawners.
- The Tide Pearl Altar (puppet 710050, build 4238634): an object of nine room templates, one a room, its spawner of
  one set-up with nothing else in it. Only 20071-20080 use those rooms (95 of them, 7 to 12 a scene; one template
  is a corridor). The files say nowhere whether every altar stands in every run. The game has no map mark and no
  picture for it.
"""
import argparse, glob, json, math, os, re, sys, zipfile
from PIL import Image

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, HERE)
from bdd import Bdd, Table  # noqa: E402

DIFFICULTIES = {2: "Normal", 3: "Hard", 4: "Nightmare", 5: "Chaos"}  # 2 is "Normal" in the game's UI
MODE = "3005"
# RandomMapConst.ROOM_TYPE: 1 Normal, 2 Aisle, 3 Entry, 4 Entry2, 5 Reward, 6 EggNest. The Egg Heist entrance portal's
# sandbox ("全局_抢蛋关卡_入口传送门") marks an entrance room whatever its type; the blue door's is "…_地宫传送门".
ENTRANCE_PORTAL = "抢蛋关卡_入口传送门"
# level_item_config subType of the key doors, and rob_egg_chest_data ids of the egg nests (KIND_BY_CHEST "nest")
KEY_DOOR = "GrabEggDoor"
# scene_sandbox_data: sandBoxConfigType of the key room portals, their sandBoxLevel, and the underwater sandBoxTag
KEY_PORTAL = 9
KEY_PORTAL_KIND = {1: "key_portal", 2: "key_exit"}
UNDERWATER = 1
NESTS = {10, 12}
BOSS_MONSTER_TYPE = 2  # puppet_data.monsterType
# puppet_data id of the Lucky Pouchwisp, and how far apart (metres, along the room's x and z) two of a room's spawners
# of it still are one spot on the map
LUCKY_POUCHWISP = 11063300050
LUCKY_NEAR = 3.0
TIDE_PEARL_ALTAR = 710050  # puppet_data id

# chest id (rob_egg_chest_data) -> marker kind shown in the app
# The chests of the Crystal Cavern's rooms (Season 2's 20071-20080) are the kind whose loot they hold: rewardGroup and
# rewardGroup2 of the Helmut Cache 40001 are the Exquisite Relic Chest 2009's, the Crystal-Crusted Coffin 50001's the
# Deluxe Ruins Chest 2010's, the Treasure Globe 51001's and the Gleamstone 51002's the Legendary Sarcophagus 2011's
# (build 4238634; the last three also carry the game's Rare Chest mark, markConfigId 1013, as 2010 and 2011 do).
KIND_BY_CHEST = {
    10: "nest", 11: "mound", 12: "nest",
    2011: "legendary", 51001: "legendary", 51002: "legendary",
    2010: "luxurious", 2007: "luxurious", 2004: "luxurious", 50001: "luxurious",
    2009: "exquisite", 2006: "exquisite", 2003: "exquisite", 2002: "exquisite", 2005: "exquisite", 40001: "exquisite",
    2008: "simple", 2001: "simple",
    1000: "pot", 1001: "pot", 1002: "pot",
    3001: "pile", 3003: "pile", 3004: "pile", 3005: "pile",
}


def find_xdf(game):
    # the launcher install keeps its data under game/; Steam's has Aniimo_Data at the top (patched copy first)
    for rel in ("game/Aniimo_Data/cvs/res/lua", "game/Aniimo_Data/StreamingAssets/cvs/res/lua",
                "Aniimo_Data/cvs/res/lua", "Aniimo_Data/StreamingAssets/cvs/res/lua"):
        p = os.path.join(game, rel, "LuaScripts.xdf")
        if os.path.exists(p):
            return p
    sys.exit("LuaScripts.xdf not found under " + game)


# zero-width space, non-joiner and joiner, word joiner, byte-order mark, soft hyphen (lang.rs UNSEEN)
UNSEEN = dict.fromkeys(map(ord, "\u200b\u200c\u200d\u2060\ufeff\u00ad"))


class Text:
    def __init__(self, zf):
        base = "xfs/luascripts/Data/I18N/"
        self.map = json.loads(zf.read(base + "NewTextMap_en.json"))
        self.blob = zf.read(base + "Compress_en.bin")

    def __call__(self, h):
        if not isinstance(h, int):
            return None
        v = self.map.get(str(h)) or self.map.get(str(h & 0xFFFFFFFF))
        # (without the marks no one sees, which the game puts into its texts: the names are compared, looked up and drawn)
        return self.blob[v[0]:v[0] + v[1]].decode("utf8", "replace").translate(UNSEEN) if v else None


def py(v):
    return v.to_py() if isinstance(v, Table) else v


def rows(v):
    v = py(v)
    return list(v.values()) if isinstance(v, dict) else v


def rotate(local, yaw):
    """Unity yaw (degrees, clockwise seen from above) applied to a local (x, z)."""
    a = math.radians(yaw)
    x, z = local
    return x * math.cos(a) + z * math.sin(a), -x * math.sin(a) + z * math.cos(a)


ISLAND = 3005
BOAT_PUPPETS = {999002, 5000018}  # puppet_data rows named "Egg Boat"
# map_mark_resource_data config id -> marker kind on the island
ISLAND_MARKS = {1009: "entrance_main", 1008: "entrance_side", 1007: "boat", 1013: "rare"}


def build_island(r, T, maps_dir):
    """The team-mode island around the Lost Sanctum (scene 3005): map art + its map marks."""
    sd = py(r["scene_data"][ISLAND])
    (wax, waz), (wbx, wbz) = sd["PointAPositon"], sd["PointBPosition"]
    (max_, may), (mbx, mby) = sd["MapAPosition"], sd["MapBPosition"]
    sx = (mbx - max_) / (wbx - wax)
    sz = (mby - may) / (wbz - waz)
    ox, oy = max_ - wax * sx, -(may - waz * sz)
    markers = []
    # The Egg Boat comes in at one of five spawn areas ("区域N-出生点"), three boats a few metres
    # apart in each; the single map mark is just one of them. One marker per area, at its middle.
    ent = r[f"Scene.{ISLAND}.scene_entity_data"]
    boats = {k: py(ent[k]) for k in ent.keys()}
    boats = {k: e for k, e in boats.items() if e.get("subType") == "Puppet" and int(e.get("idInType") or 0) in BOAT_PUPPETS}
    owner = {}
    for k in r[f"Scene.{ISLAND}.scene_spawner_data"].keys():
        s = py(r[f"Scene.{ISLAND}.scene_spawner_data"][k])
        for g in rows(s.get("spawnGroups")) or []:
            for eid in rows(g.get("spawnIds")) or []:
                owner[eid] = k
    area_of = {}
    for k in r[f"Scene.{ISLAND}.scene_sandbox_data"].keys():
        v = py(r[f"Scene.{ISLAND}.scene_sandbox_data"][k])
        for s in v.get("spawners") or []:
            area_of[s] = k
    groups = {}
    for k, e in boats.items():
        groups.setdefault(area_of.get(owner.get(k)), []).append(e["position"])
    for area, ps in sorted(groups.items(), key=lambda kv: str(kv[0])):
        x = sum(p[0] for p in ps) / len(ps)
        z = sum(p[2] for p in ps) / len(ps)
        markers.append({"kind": "boat", "name": "Egg Boat", "room": 0, "world": [round(x, 2), round(z, 2)],
                        "img": [round(ox + x * sx, 1), round(oy - z * sz, 1)], "group": ""})
    for m in rows(r[f"Scene.{ISLAND}.scene_mark_point_data"]):
        cid, (x, _, z) = m.get("markConfigId"), m["markPosition"]
        kind = ISLAND_MARKS.get(cid)
        if kind == "boat" and groups:
            continue  # covered by the spawn areas above
        name = T(int(m["infoTitle"])) if str(m.get("infoTitle", "")).lstrip("-").isdigit() else None
        if kind is None and m.get("markType") == 13 and name:
            kind = "area"  # named places ("Ancient Altar", "Forbidden Peak", ...)
        if kind is None:
            continue
        markers.append({"kind": kind, "name": name or kind, "room": 0, "world": [round(x, 2), round(z, 2)],
                        "img": [round(ox + x * sx, 1), round(oy - z * sz, 1)], "group": ""})
    return {"scene": ISLAND, "layout": ISLAND, "kind": "island", "difficulties": [],
            "image": f"maps/{ISLAND}.png", "layers": [], "imageSize": sd.get("mapUISize", [6144, 4096]),
            "worldToImage": {"ox": ox, "oy": oy, "sx": sx, "sz": sz}, "doorVector": {"angle": 0, "distance": 0},
            "rooms": [], "markers": markers}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--game", default=r"D:\PawPrint\Aniimo")
    ap.add_argument("--maps", default=os.path.join(ROOT, "build", "maps"))
    ap.add_argument("--out", default=os.path.join(ROOT, "app", "SanctumHelper", "Assets"))
    a = ap.parse_args()

    xdf = find_xdf(a.game)
    zf = zipfile.ZipFile(xdf)
    b = Bdd(zf.read("xfs/luascripts/Common/Data/pmdata.bin"))
    r = b.root()
    T = Text(zf)
    version = os.path.basename(os.path.dirname(xdf))

    born = py(r["rob_egg_born_data"])[int(MODE)] if int(MODE) in r["rob_egg_born_data"] else py(r["rob_egg_born_data"])[MODE]
    pools = born["DungeonList"]
    diff_of = {}
    for i, name in DIFFICULTIES.items():
        for sc in pools[i]:
            diff_of.setdefault(sc, [])
            if name not in diff_of[sc]:
                diff_of[sc].append(name)

    scene_data = r["scene_data"]
    chests = r["rob_egg_chest_data"]
    sandboxes = r["Scene.10000.scene_sandbox_data"]
    spawners = r["Scene.10000.scene_spawner_data"]
    entities = r["Scene.10000.scene_entity_data"]
    item_groups = r["spawner_item_group_data"] if "spawner_item_group_data" in r.keys() else None
    lucky_name = T(py(r["puppet_data"][LUCKY_POUCHWISP]).get("name")) if LUCKY_POUCHWISP in r["puppet_data"].keys() else None
    lucky_name = lucky_name or "Lucky Pouchwisp"
    altar_name = T(py(r["puppet_data"][TIDE_PEARL_ALTAR]).get("name")) if TIDE_PEARL_ALTAR in r["puppet_data"].keys() else None
    altar_name = altar_name or "Tide Pearl Altar"
    chest_name = {}

    def chest_info(cid):
        if cid not in chest_name:
            c = py(chests[cid]) if cid in chests.keys() else {}
            chest_name[cid] = T(c.get("name")) or c.get("editorName") or str(cid)
        return chest_name[cid]

    def sandbox_name(sid):
        return py(sandboxes[sid]).get("name", "") if sid in sandboxes.keys() else ""

    def room_contents(sandbox_ids):
        """[(kind, name, local x, local z, sandbox name)] for one room prefab."""
        out = []
        for sid in sandbox_ids:
            if sid not in sandboxes.keys():
                continue
            sb = py(sandboxes[sid])
            for spid in sb.get("spawners") or []:
                if spid not in spawners.keys():
                    continue
                for g in rows(spawners[spid]["spawnGroups"]) or []:
                    for eid in rows(g.get("spawnIds")) or []:
                        if eid not in entities.keys():
                            continue
                        e = py(entities[eid])
                        p = e.get("position") or [0, 0, 0]
                        if e.get("subType") == "ResourceBox":
                            cid = int(e.get("idInType") or 0)
                            kind = KIND_BY_CHEST.get(cid)
                            if kind:
                                out.append((kind, chest_info(cid), p[0], p[2], sb.get("name", "")))
                        elif e.get("subType") == "Puppet" and int(e.get("idInType") or 0) == 881085:
                            out.append(("exit", "Lost Sanctum Exit", p[0], p[2], sb.get("name", "")))
        return out

    def key_portals(sandbox_ids):
        """[(kind, local x, y, z, underwater)] of the key room portal spots one room's sandboxes hold."""
        out = []
        for sid in sandbox_ids:
            if sid not in sandboxes.keys():
                continue
            sb = py(sandboxes[sid])
            kind = KEY_PORTAL_KIND.get(sb.get("sandBoxLevel")) if sb.get("sandBoxConfigType") == KEY_PORTAL else None
            if kind:
                p = sb.get("position") or [0, 0, 0]
                out.append((kind, p[0], p[1], p[2], sb.get("sandBoxTag") == UNDERWATER))
        return out

    def altars(sandbox_ids):
        """[(local x, y, z)] of the Tide Pearl Altars one room's sandboxes hold."""
        out = []
        for sid in sandbox_ids:
            if sid not in sandboxes.keys():
                continue
            for spid in py(sandboxes[sid]).get("spawners") or []:
                if spid not in spawners.keys():
                    continue
                for g in rows(spawners[spid]["spawnGroups"]) or []:
                    for eid in rows(g.get("spawnIds")) or []:
                        e = py(entities[eid]) if eid in entities.keys() else {}
                        if e.get("subType") == "Puppet" and int(e.get("idInType") or 0) == TIDE_PEARL_ALTAR:
                            out.append(tuple(e.get("position") or [0, 0, 0]))
        return out

    def spawns_lucky(sp):
        """Does this spawner's item group give the Lucky Pouchwisp any of its weight?"""
        kind, group = sp.get("itemType"), sp.get("itemGroupId")
        if item_groups is None or kind is None or group is None or kind not in item_groups.keys():
            return False
        of_kind = item_groups[kind]
        if group not in of_kind.keys():
            return False
        return ((py(of_kind[group]) or {}).get(LUCKY_POUCHWISP) or {}).get("probability", 0) > 0

    def lucky_spots(sandbox_ids):
        """[(local x, y, z, underwater, the difficulties it can be there on)] where one room's sandboxes can spawn a
        Lucky Pouchwisp: its spawners near one another are one spot, at their middle."""
        spots = []  # [the spawners' positions, underwater, their difficulty masks]
        for sid in sandbox_ids:
            if sid not in sandboxes.keys():
                continue
            sb = py(sandboxes[sid])
            wet = sb.get("sandBoxTag") == UNDERWATER
            for spid in sb.get("spawners") or []:
                if spid not in spawners.keys():
                    continue
                sp = py(spawners[spid])
                if not spawns_lucky(sp):
                    continue
                p = sp.get("position") or [0, 0, 0]
                for s in spots:
                    if s[1] == wet and abs(s[0][0][0] - p[0]) < LUCKY_NEAR and abs(s[0][0][2] - p[2]) < LUCKY_NEAR:
                        s[0].append(p)
                        s[2].append(sp.get("difficultyLevel"))
                        break
                else:
                    spots.append([[p], wet, [sp.get("difficultyLevel")]])
        out = []
        for at, wet, masks in spots:
            mean = []
            for i in range(3):
                total = 0.0  # (added one by one, as the helper's own builder does: sum() rounds differently)
                for p in at:
                    total += p[i]
                mean.append(total / len(at))
            on = [name for i, name in DIFFICULTIES.items() if any(m is None or m & (1 << i) for m in masks)]
            out.append((mean[0], mean[1], mean[2], wet, on))
        return out

    # key doors by level_item_config id -> the door's colour, from its prefab (P_Item_Build_GrabEggs_LockedDoor_Golden)
    key_doors = {}
    for k, row in r["level_item_config_data"].items():
        row = py(row)
        if row.get("subType") == KEY_DOOR:
            key_doors[int(k)] = (row.get("resId") or "").strip("$").replace(".prefab", "").rsplit("_", 1)[-1].lower()
    bosses = set()
    for k, row in r["puppet_data"].items():
        mt = row.get("monsterType") if isinstance(row, Table) else (row or {}).get("monsterType")
        if mt == BOSS_MONSTER_TYPE:
            bosses.add(int(k))

    def key_door(sandbox_ids):
        """(level item, colour) of the key door one of a room's sandboxes holds, or None."""
        found = None
        for sid in sandbox_ids:
            if sid not in sandboxes.keys():
                continue
            for li in (py(sandboxes[sid]).get("levelItems") or {}).values():
                cid = int(li.get("configId") or 0)
                if cid in key_doors:
                    found = (li, key_doors[cid])
        return found

    def boss_of(sandbox_ids):
        """The boss puppet one of a room's sandboxes spawns (not beside an egg nest, whose guardian is a boss too)."""
        for sid in sandbox_ids:
            if sid not in sandboxes.keys():
                continue
            boss, nest = None, False
            for spid in py(sandboxes[sid]).get("spawners") or []:
                if spid not in spawners.keys():
                    continue
                for g in rows(spawners[spid]["spawnGroups"]) or []:
                    for eid in rows(g.get("spawnIds")) or []:
                        if eid not in entities.keys():
                            continue
                        e = py(entities[eid])
                        iid = int(e.get("idInType") or 0)
                        if e.get("subType") == "ResourceBox" and iid in NESTS:
                            nest = True
                        elif e.get("subType") == "Puppet" and iid in bosses:
                            boss = iid
            if boss and not nest:
                return boss
        return None

    layouts = []
    # every Lost Sanctum scene with map art (tools/extract_maps.py SCENES); Season 2 (1.2.4157649) adds 20061-20062 and 20071-20080
    # (20100 and 29999 are in no pool: see extract_maps.py. 20063 has rooms but no map picture in the files, 20064 neither)
    for sc in list(range(20031, 20063)) + list(range(20071, 20081)) + [20100, 29999]:
        name = f"Scene.{sc}.scene_room_data"
        if name not in r.keys():
            continue
        sd = py(scene_data[sc])
        (wax, waz), (wbx, wbz) = sd["PointAPositon"], sd["PointBPosition"]
        (max_, may), (mbx, mby) = sd["MapAPosition"], sd["MapBPosition"]
        sx = (mbx - max_) / (wbx - wax)
        sz = (mby - may) / (wbz - waz)
        # image pixel = (ox + x * sx, oy - z * sz)   (image y grows downwards)
        ox, oy = max_ - wax * sx, -(may - waz * sz)

        def to_img(x, z):
            return round(ox + x * sx, 1), round(oy - z * sz, 1)

        rooms, markers, portals, lucky, tide = [], [], [], [], []
        for rm in rows(r[name]):
            x, _, z = rm["position"]
            kind = {3: "orange", 4: "blue", 2: "corridor", 6: "challenge"}.get(rm["roomType"], "room")
            if rm["roomType"] == 4 and any(ENTRANCE_PORTAL in sandbox_name(sid) for sid in rm.get("sandboxIds") or []):
                # Season 2's 20073-20080 have no Entry room (roomType 3); their entrance is an Entry2 room (4) holding
                # the Egg Heist entrance portal, Level_Room_30_021, where the map draws the orange door
                kind = "orange"
            door = key_door(rm.get("sandboxIds") or [])
            if "_Key" in rm["resId"] or door:
                kind = "key"
            elif boss_of(rm.get("sandboxIds") or []):
                # the Level_Room_30_BOSS rooms (in 20031/33/38/61/62 a second roomType 3 until build 4238634, not the
                # start) and the Level_Room_30_BOSS_002 ones
                kind = "boss"
            ix, iy = to_img(x, z)
            rooms.append({"id": rm["id"], "type": rm["roomType"], "kind": kind, "depth": rm.get("depth"),
                          "prefab": rm["resId"].strip("$").replace(".prefab", ""), "yaw": rm.get("yaw", 0),
                          "world": [x, z], "img": [ix, iy], "links": rm.get("connectedCount")})
            if kind == "key":
                # Rooms are squares centred on their position; the prefab name gives the side in
                # metres (Level_Room_20_005_Key = 20 m). The locked door is a level item in the
                # room's sandbox, its level_item_config row names the key that opens it (its editor
                # name can end in "(Clone)": Level_Room_30_017's golden door).
                m = re.match(r"\$?Level_Room_(\d+)_", rm["resId"])
                rooms[-1]["size"] = int(m.group(1)) if m else None
                if rooms[-1]["size"]:
                    h = rooms[-1]["size"] / 2
                    rooms[-1]["imgRect"] = [*to_img(x - h, z + h), *to_img(x + h, z - h)]
                if door:
                    li, color = door
                    lp = li.get("position") or [0, 0, 0]
                    dx, dz = rotate((lp[0], lp[2]), rm.get("yaw", 0))
                    rooms[-1]["door"] = {"world": [round(x + dx, 2), round(z + dz, 2)], "img": list(to_img(x + dx, z + dz)),
                                         "color": color}
            for pk, lx, ly, lz, wet in key_portals(rm.get("sandboxIds") or []):
                dx, dz = rotate((lx, lz), rm.get("yaw", 0))
                portals.append({"kind": pk, "name": "Key Room Entrance" if pk == "key_portal" else "Key Room Exit", "room": rm["id"],
                                "world": [round(x + dx, 2), round(z + dz, 2)], "img": list(to_img(x + dx, z + dz)),
                                "group": "", "height": round(ly, 2), "underwater": wet})
            for lx, ly, lz, wet, on in lucky_spots(rm.get("sandboxIds") or []):
                # (the difficulties are this scene's own: a spot of none of them is never one here, a spot of all of
                # them has nothing to say)
                own = diff_of.get(sc, [])
                here = [d for d in on if not own or d in own]
                if not here:
                    continue
                dx, dz = rotate((lx, lz), rm.get("yaw", 0))
                lucky.append({"kind": "lucky", "name": lucky_name, "room": rm["id"],
                              "world": [round(x + dx, 2), round(z + dz, 2)], "img": list(to_img(x + dx, z + dz)),
                              "group": "", "height": round(ly, 2), "underwater": wet})
                if len(here) != (len(own) if own else len(DIFFICULTIES)):
                    lucky[-1]["difficulties"] = here
            for lx, ly, lz in altars(rm.get("sandboxIds") or []):  # (corridors have some too)
                dx, dz = rotate((lx, lz), rm.get("yaw", 0))
                tide.append({"kind": "altar", "name": altar_name, "room": rm["id"],
                             "world": [round(x + dx, 2), round(z + dz, 2)], "img": list(to_img(x + dx, z + dz)),
                             "group": "", "height": round(ly, 2)})
            if kind == "corridor":
                continue
            seen = []
            for mk, mname, lx, lz, sbname in room_contents(rm.get("sandboxIds") or []):
                dx, dz = rotate((lx, lz), rm.get("yaw", 0))
                wx, wz = x + dx, z + dz
                if any(s[0] == mk and abs(s[1] - wx) < 0.6 and abs(s[2] - wz) < 0.6 for s in seen):
                    continue
                seen.append((mk, wx, wz))
                if mk == "exit":
                    mk = kind if kind in ("orange", "blue") else "exit"
                px, py_ = to_img(wx, wz)
                markers.append({"kind": mk, "name": mname, "room": rm["id"], "world": [round(wx, 2), round(wz, 2)],
                                "img": [px, py_], "group": sbname.split("_")[-1]})

        # entrance spots only where there is an exit to come back by; the key rooms beside an exit are reached by portal
        exits = [p for p in portals if p["kind"] == "key_exit"]
        if exits:
            markers += portals
            for kr in rooms:
                if kr["kind"] == "key" and kr.get("size"):
                    reach = kr["size"] / 2 + 12
                    if any(abs(e["world"][0] - kr["world"][0]) <= reach and abs(e["world"][1] - kr["world"][1]) <= reach for e in exits):
                        kr["portal"] = True
        markers += lucky
        markers += tide
        orange = next((x for x in rooms if x["kind"] == "orange"), None)
        blue = next((x for x in rooms if x["kind"] == "blue"), None)
        if orange is None or blue is None or sum(x["kind"] == "blue" for x in rooms) > 1:
            # the map is placed by its orange->blue door line: a scene needs an orange room and a single blue one
            print(sc, "left out: no single orange and blue room pair",
                  {k: sum(x["kind"] == k for x in rooms) for k in ("orange", "blue")})
            continue
        dx, dz = blue["world"][0] - orange["world"][0], blue["world"][1] - orange["world"][1]
        layers = sorted(os.path.basename(p)[:-4] for p in glob.glob(os.path.join(a.maps, f"{sc}_*.png")))
        layouts.append({
            "scene": sc, "layout": sc - 20000, "difficulties": diff_of.get(sc, []),
            "image": f"maps/{sc}.png", "layers": [f"maps/{n}.png" for n in layers],
            "imageSize": sd.get("mapUISize", [2048, 2048]),
            "worldToImage": {"ox": ox, "oy": oy, "sx": sx, "sz": sz},
            "doorVector": {"angle": round(math.degrees(math.atan2(dx, dz)) % 360, 1), "distance": round(math.hypot(dx, dz), 1)},
            "miniMapImageScale": sd.get("miniMapImageScale"), "mapImageScale": sd.get("mapImageScale"),
            "rooms": rooms, "markers": markers,
        })

    layouts.append(build_island(r, T, a.maps))

    os.makedirs(os.path.join(a.out, "maps"), exist_ok=True)
    used = set()
    for L in layouts:
        for p in [L["image"]] + L["layers"]:
            src = os.path.join(a.maps, os.path.basename(p))
            if os.path.exists(src):
                # 256-colour palette with alpha: the art is flat-shaded, so this is lossless
                # to the eye and ~7x smaller than RGBA.
                Image.open(src).convert("RGBA").quantize(colors=256, method=Image.Quantize.FASTOCTREE)                     .save(os.path.join(a.out, "maps", os.path.basename(p)), optimize=True)
                used.add(p)
    db = {"gameDataVersion": version, "mode": int(MODE), "difficulties": list(DIFFICULTIES.values()),
          "pools": {name: pools[i] for i, name in DIFFICULTIES.items()}, "layouts": layouts}
    json.dump(db, open(os.path.join(a.out, "layouts.json"), "w", encoding="utf8"), ensure_ascii=False, indent=1)
    for L in layouts:
        kinds = {}
        for m in L["markers"]:
            kinds[m["kind"]] = kinds.get(m["kind"], 0) + 1
        print(L["layout"], L["difficulties"], L["doorVector"], kinds)
    print(f"{len(layouts)} layouts, {len(used)} images -> {a.out}")


if __name__ == "__main__":
    main()
