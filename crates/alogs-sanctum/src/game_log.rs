//! Where the game says the player is, from its own text log (Player.log, read-only and shared). Each area loaded is
//! logged as "createVoxelScene new>>>id:..." right after a connect to that area's server; inside an Egg Heist run the
//! island and the Sanctum keep their ids, and a run starts outside, so the first dungeon area of a run is the island.
//! Port of `GameLog.cs`.

use regex::Regex;
use std::collections::HashSet;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Unknown,
    Elsewhere,
    Island,
    Sanctum,
    Homeland,
}

const PENDING_FOR: f64 = 3.0;
/// The bundle of a Sanctum's level is loaded within this many seconds of its scene being made (1.8 s at most in 46
/// entries of players' logs).
const LOAD_WITHIN: f64 = 6.0;
// The area's server: Americas and Apac name it `worldx-us-prod-dungeon-3000-gate.<domain>`; Europe names its servers
// the other way round (its message server is `eu-prod-ms.worldx-gate.<domain>` in the game's Network/conf.json, build
// 4057889), so the kind is found anywhere in the name. A connect to a server of no area kind (the message server) is
// "other".
static CONNECT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"connect to (?:[a-z0-9.-]*?[-.])?(line|singleworld|dungeon)-\d+\b").unwrap());
// A bare host name only: the game also logs its web downloads as `connect to http://worldx-...` (assets, ClientInfo),
// even inside a match, and those are no change of server.
static CONNECT_ANY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"connect to [a-z0-9.-]*worldx").unwrap());
static SCENE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"createVoxelScene new>>>id:(\S+)").unwrap());
// The Sanctum's scene, in what the game's light-probe loader logs while loading it (it ships no probe data for the
// Sanctums). As first read (9 Nov 2026) the line had scene='Level_FB_Random_Map_20054'. The loader's lines seen since
// (17 Nov, for the lobby) read Scene='<id>', Config='<level>_BakingConfig', ... BrickData='.../<level folder>/XGIProbe/..':
// a Sanctum's own line in that wording hasn't been seen yet, so the level is taken from any of the three.
static SANCTUM_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:scene='|Config='|[\\/](?:Runtime)?)Level_FB_Random_Map_(\d+)(?:'|_BakingConfig'|[\\/]XGIProbe[\\/])").unwrap());
static SANCTUM_MENTION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Level_FB_Random_Map_\d+").unwrap());
// "[ABDIAG] cached scene paths name='mres_level_runtime_exunity_0.uab' count=25": a bundle of scenes loaded, and how
// many scenes it holds. (Most Sanctums' levels are in `mres_level_runtime_exunity_N`; one of build 4192295 is in
// `ar_leve_randomleve_level__10d262df_uni_4`, so any name is read.)
static SCENE_BUNDLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"cached scene paths name='([A-Za-z0-9_]+)\.uab' count=(\d+)").unwrap());
// The level bundle that holds the Egg Heist island (RuntimeLevel_BW_GrabEggs, with other levels; build 4175311).
const ISLAND_BUNDLE: &str = "mres_level_runtime_exunity_1";
/// A level's own light-probe line (`Config='Level_BW_Ark_BakingConfig'`); a Sanctum's has no config (`Config=''`).
static LEVEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Config='Level_\w+_BakingConfig'").unwrap());
const STALE_LEVEL_FOR: f64 = 0.5;
static HOMELAND_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d+-\d+-550$").unwrap());

pub struct GameLog {
    pub place: Place,
    pub available: bool,
    /// The game scene of this run's Sanctum as the game named it while loading (200NN is Layout NN), or None.
    pub sanctum_scene: Option<i64>,
    pub sanctum_named_at: f64,
    /// A line that names a Sanctum scene in a wording not read as its name (the words around it, for the helper's
    /// log): the first one while in this run's Sanctum with no name read. Never used as the layout.
    pub sanctum_mention: Option<String>,
    pub visit: i64,
    /// Changes seen live (not while catching up at startup): (new place, a new run).
    pub changes: Vec<(Place, bool)>,
    /// Level scene bundles the game said it loaded, live, with where the log had the player then: for the helper's
    /// log.
    pub scene_bundles: Vec<(String, Place)>,
    /// The scene bundles the game said it loaded since the player came into the Sanctum they are in, each with the
    /// number of scenes it gave and when (0: read while catching up on an old log). The Sanctum's level is in one of
    /// them (game_layouts.rs `Levels`): the line comes 0.5 to 1.8 s after the Sanctum's scene is made (46 entries of
    /// players' logs, Dec 2026), with the game's Baked Global Illumination on or off.
    pub sanctum_loads: Vec<(String, usize, f64)>,
    /// When the place last changed (0: while catching up on an old log).
    sanctum_at: f64,
    /// Since the game started, the log has had a line of the game's light-probe loader (`[XGIProbe.Load]`, or a Sanctum
    /// scene it named): written only with the game's "Baked Global Illumination" on, which is what names the Sanctum.
    pub probes_seen: bool,
    /// When the log last said the island's level bundle loaded (`mres_level_runtime_exunity_1`; 0 when read while
    /// catching up on an old log). Beside a run seen on the screen, the island loaded with no light-probe line.
    pub island_bundle_at: Option<f64>,
    interlink: bool,
    pending_id: Option<String>,
    pending_at: f64,
    outside: HashSet<String>,
    path: PathBuf,
    pos: u64,
    partial: Vec<u8>,
    server: Option<String>,
    /// In Egg Heist by the island's level, not by a dungeon server: since the game's 10 Dec 2026 update (build
    /// 4157649) it logs one connect at sign-in (`worldx-<region>-prod-shared-gate`) and none for each area's server.
    egg_level: bool,
    /// Since the game started, the log has said what kind of area a scene is: a connect to an area's server (`line`,
    /// `singleworld`, `dungeon`) or an Egg Heist island's level line. Without either it can't tell a run from anywhere
    /// else (a PC on build 4157649 that logs neither, 11 Dec 2026: no area server, no light-probe level lines), and
    /// the screen decides as with the log switched off.
    tells_areas: bool,
    /// The scene made last, for the level line that follows it, and the game's clock then (seconds since it started).
    last_scene: Option<String>,
    last_scene_up: Option<f64>,
    /// That scene was made as the player left this run's island.
    left_island: bool,
    island_id: Option<String>,
    sanctum_id: Option<String>,
    catching_up: bool,
    clock: Box<dyn Fn() -> f64 + Send>,
}

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// The game's clock at the head of a log line ("[6767.0467][Log]|..."): seconds since it started.
fn up_time(line: &str) -> Option<f64> {
    line.strip_prefix('[')?.split_once(']')?.0.parse().ok()
}

/// A scene's name in a line with the few words on either side of it: plain letters, digits and marks only, and of a
/// file path nothing before the name's own folder (a path can hold the PC's user name).
fn around(line: &str, start: usize, end: usize) -> String {
    let plain = |c: char| if c.is_ascii_graphic() || c == ' ' { c } else { '?' };
    let mut before: String = line[..start].chars().rev().take(28).map(plain).collect::<Vec<_>>().into_iter().rev().collect();
    if let Some(i) = before.rfind(['/', '\\']) {
        before.drain(..i);
    }
    let after: String = line[end..].chars().take(20).map(plain).collect();
    format!("{before}{}{after}", &line[start..end])
}

impl GameLog {
    pub fn new(path: Option<PathBuf>) -> GameLog {
        let path = path.unwrap_or_else(|| PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join("AppData").join("LocalLow").join("Aniimo").join("Aniimo").join("Player.log"));
        GameLog {
            place: Place::Unknown, available: false, sanctum_scene: None, sanctum_named_at: 0.0, sanctum_mention: None, visit: 0, changes: vec![], scene_bundles: vec![], sanctum_loads: vec![], sanctum_at: 0.0,
            probes_seen: false, island_bundle_at: None, interlink: false, pending_id: None, pending_at: 0.0, outside: HashSet::new(),
            path, pos: 0, partial: vec![], server: None, egg_level: false, tells_areas: false, last_scene: None, last_scene_up: None, left_island: false, island_id: None, sanctum_id: None, catching_up: true, clock: Box::new(now),
        }
    }

    /// A clock of its own (tests).
    pub fn with_clock(mut self, clock: Box<dyn Fn() -> f64 + Send>) -> GameLog {
        self.clock = clock;
        self
    }

    /// The log can tell an Egg Heist area from any other (see `tells_areas`): until it can, its place is no news, and
    /// the screen decides whether this is a run.
    pub fn tells_areas(&self) -> bool {
        self.tells_areas
    }

    /// Seconds since the log said the island's level bundle loaded (None: not since the game started).
    pub fn island_bundle_age(&self) -> Option<f64> {
        self.island_bundle_at.map(|t| (self.clock)() - t)
    }

    /// The island id of the current run.
    pub fn run_id(&self) -> Option<&str> {
        self.island_id.as_deref()
    }

    /// The scene the log named for the Sanctum the player is in now, and how many seconds ago it did.
    pub fn named_sanctum(&self) -> Option<(i64, f64)> {
        if self.place != Place::Sanctum {
            return None;
        }
        self.sanctum_scene.map(|s| (s, (self.clock)() - self.sanctum_named_at))
    }

    /// Reads what the game added since last time (the whole log the first time, to know where a run already stands).
    pub fn poll(&mut self) {
        let Ok(mut f) = std::fs::File::open(&self.path) else {
            self.available = false;
            return;
        };
        let len = f.metadata().map_or(0, |m| m.len());
        if len < self.pos {
            // the game restarted and began a new log
            self.pos = 0;
            self.partial.clear();
            self.server = None;
            self.egg_level = false;
            self.tells_areas = false;
            self.last_scene = None;
            self.last_scene_up = None;
            self.left_island = false;
            self.interlink = false;
            self.island_id = None;
            self.sanctum_id = None;
            self.pending_id = None;
            self.probes_seen = false;
            self.island_bundle_at = None;
            self.forget_name();
            self.set(Place::Unknown, false);
        }
        self.available = true;
        if self.pos == 0 && len > 8 << 20 {
            self.pos = catch_up_start(&mut f, len);
        }
        if len == self.pos {
            self.catching_up = false;
            self.settle(false);
            return;
        }
        if f.seek(SeekFrom::Start(self.pos)).is_err() {
            return;
        }
        let mut buf = vec![0u8; (len - self.pos).min(4 << 20) as usize];
        let Ok(n) = f.read(&mut buf) else { return };
        self.pos += n as u64;
        self.partial.extend_from_slice(&buf[..n]);
        let Some(last) = self.partial.iter().rposition(|b| *b == b'\n') else { return };
        let text = String::from_utf8_lossy(&self.partial[..last]).into_owned();
        self.partial.drain(..=last);
        for line in text.split('\n') {
            self.line(line);
        }
        if self.pos >= len {
            self.catching_up = false;
        }
        self.settle(false);
    }

    fn line(&mut self, line: &str) {
        let t = (self.clock)();
        if line.contains("connect to ")
            && let Some(s) = CONNECT.captures(line).map(|c| c[1].to_string()).or_else(|| CONNECT_ANY.is_match(line).then(|| "other".to_string()))
        {
            self.interlink = false;
            self.egg_level = false;
            if s != "other" {
                self.tells_areas = true;
            }
            if s != "dungeon" {
                self.pending_id = None;
                self.forget_name();
            }
            self.server = Some(s);
            return;
        }
        if line.contains("ABDIAG")
            && let Some(m) = SCENE_BUNDLE.captures(line)
        {
            if &m[1] == ISLAND_BUNDLE {
                self.island_bundle_at = Some(if self.catching_up { 0.0 } else { t });
            }
            if !self.catching_up && m[1].contains("_leve") {
                self.scene_bundles.push((m[1].to_string(), self.place));
            }
            // (only soon after going in, or read from an old log in one go: a bundle loaded later in the visit is
            // something else's)
            let soon = self.catching_up || (self.sanctum_at > 0.0 && t - self.sanctum_at <= LOAD_WITHIN);
            if self.place == Place::Sanctum && soon && self.sanctum_loads.len() < 16 {
                self.sanctum_loads.push((m[1].to_string(), m[2].parse().unwrap_or(0), if self.catching_up { 0.0 } else { t }));
            }
            return;
        }
        if line.contains("[XGIProbe") {
            self.probes_seen = true;
        }
        if line.contains("Level_FB_Random_Map_") {
            self.probes_seen = true;
            if self.place != Place::Sanctum {
                return;
            }
            if let Some(n) = SANCTUM_NAME.captures(line).and_then(|m| m[1].parse::<i64>().ok()) {
                self.sanctum_scene = Some(n);
                // read while catching up on an old log, the name is old: the player may be anywhere in the Sanctum
                self.sanctum_named_at = if self.catching_up { 0.0 } else { t };
            } else if self.sanctum_scene.is_none()
                && self.sanctum_mention.is_none()
                && let Some(m) = SANCTUM_MENTION.find(line)
            {
                self.sanctum_mention = Some(around(line, m.start(), m.end()));
            }
            return;
        }
        if line.contains("Level_BW_GrabEggs") {
            self.tells_areas = true;
            // The island's level, loaded for the scene made just before it. With no dungeon server named (every
            // region since the 10 Dec 2026 update) this is what says that scene is an Egg Heist island.
            // The island left can still write its line (its light changing with the time of day) just after the next
            // place's scene was made: that place isn't an island. Seen 18 Dec 2026, 0.14 s after the lobby's scene; a
            // scene's own line comes 0.8 to 2.1 s after it. Taken for the lobby's, the lobby was the "island" of a run,
            // the next match's island its "Sanctum", and the match's Sanctum was followed nowhere.
            let stale = self.left_island && self.last_scene_up.zip(up_time(line)).is_some_and(|(made, t)| t - made < STALE_LEVEL_FOR);
            if self.server.as_deref() != Some("dungeon")
                && !self.egg_level
                && !stale
                && let Some(id) = self.last_scene.clone()
            {
                self.egg_level = true;
                self.interlink = false;
                self.outside.remove(&id);
                self.scene(id, t);
            }
            return;
        }
        // Another level's line for the scene taken for this run's island or Sanctum: it is neither (a Sanctum's line has no
        // config, and the island left before any Sanctum makes the next place look like one).
        if self.egg_level
            && self.server.as_deref() != Some("dungeon")
            && LEVEL.is_match(line)
            && let Some(id) = self.last_scene.clone()
            && (self.pending_id.as_ref() == Some(&id) || self.sanctum_id.as_ref() == Some(&id) || (self.sanctum_id.is_none() && self.island_id.as_ref() == Some(&id)))
        {
            self.egg_level = false;
            self.scene(id, t);
            return;
        }
        if line.contains("fb_bossrush") || line.contains("fb_roguelike") {
            self.pending_id = None;
            self.forget_name();
            if !self.interlink {
                self.interlink = true;
                self.island_id = None;
                self.sanctum_id = None;
                self.set(Place::Elsewhere, false);
            }
            return;
        }
        if !line.contains("createVoxelScene") {
            return;
        }
        let Some(m) = SCENE.captures(line) else { return };
        let id = m[1].to_string();
        if self.pending_id.as_ref() != Some(&id) {
            self.visit += 1;
        }
        self.left_island = self.island_id.is_some() && self.island_id == self.last_scene && self.last_scene.as_ref() != Some(&id);
        self.last_scene = Some(id.clone());
        self.last_scene_up = up_time(line);
        self.scene(id, t);
    }

    /// A scene made: the island, the Sanctum, or somewhere else.
    fn scene(&mut self, id: String, t: f64) {
        // Known by the island's level only, Egg Heist ends at a homeland or at a scene that is neither this run's island
        // nor (once that is known) its Sanctum: no server change says so any more.
        if self.egg_level
            && self.server.as_deref() != Some("dungeon")
            && (HOMELAND_ID.is_match(&id) || (self.sanctum_id.is_some() && self.island_id.as_ref() != Some(&id) && self.sanctum_id.as_ref() != Some(&id)))
        {
            self.egg_level = false;
        }
        let dungeon = self.server.as_deref() == Some("dungeon") || self.egg_level;
        if !dungeon {
            self.outside.insert(id.clone());
        }
        if !dungeon || self.interlink || self.outside.contains(&id) {
            self.island_id = None;
            self.sanctum_id = None;
            self.pending_id = None;
            self.set(if HOMELAND_ID.is_match(&id) { Place::Homeland } else { Place::Elsewhere }, false);
            return;
        }
        if let Some(p) = &self.pending_id {
            if *p == id {
                return;
            }
            self.settle(true);
        }
        let new_run = match (&self.island_id, &self.sanctum_id) {
            (None, _) => true,
            (Some(i), Some(s)) => id != *i && id != *s,
            (Some(_), None) => false,
        };
        if new_run {
            if self.pending_id.as_ref() != Some(&id) {
                self.pending_id = Some(id);
                self.pending_at = t;
            }
            self.set(Place::Elsewhere, false);
        } else if self.island_id.as_ref() == Some(&id) {
            self.set(Place::Island, false);
        } else {
            self.sanctum_id = Some(id);
            self.set(Place::Sanctum, false);
        }
    }

    fn forget_name(&mut self) {
        self.sanctum_scene = None;
        self.sanctum_mention = None;
    }

    /// The screen showed what Egg Heist never has: this dungeon area isn't Egg Heist after all.
    pub fn not_egg_heist(&mut self) {
        self.pending_id = None;
        self.interlink = true;
        self.island_id = None;
        self.sanctum_id = None;
        self.set(Place::Elsewhere, false);
    }

    fn settle(&mut self, force: bool) {
        let Some(p) = self.pending_id.clone() else { return };
        if !force && (self.clock)() - self.pending_at < PENDING_FOR {
            return;
        }
        self.island_id = Some(p);
        self.sanctum_id = None;
        self.pending_id = None;
        self.forget_name();
        self.set(Place::Island, true);
    }

    fn set(&mut self, p: Place, new_run: bool) {
        if p == self.place && !new_run {
            return;
        }
        self.place = p;
        self.sanctum_loads.clear();
        self.sanctum_at = if self.catching_up { 0.0 } else { (self.clock)() };
        if !self.catching_up {
            self.changes.push((p, new_run));
        }
    }
}

/// Where to start reading a long log: the last connect to a server that isn't an Egg Heist instance (at most 256 MB back).
fn catch_up_start(f: &mut std::fs::File, len: u64) -> u64 {
    const BLOCK: u64 = 4 << 20;
    let marker = b"connect to ";
    let stop = len.saturating_sub(256 << 20);
    let mut end = len;
    let mut buf = vec![0u8; BLOCK as usize + 256];
    while end > stop {
        let start = stop.max(end.saturating_sub(BLOCK));
        let want = (buf.len() as u64).min(len - start) as usize;
        if f.seek(SeekFrom::Start(start)).is_err() {
            break;
        }
        let Ok(n) = f.read(&mut buf[..want]) else { break };
        let mut i = n as i64 - marker.len() as i64 - 64;
        while i >= 0 {
            let iu = i as usize;
            if buf[iu] == b'c' && &buf[iu..iu + marker.len()] == marker {
                let after = String::from_utf8_lossy(&buf[iu + marker.len()..(iu + marker.len() + 64).min(n)]).into_owned();
                let server = after.split_whitespace().next().unwrap_or("");
                if server.contains("worldx") && !server.contains("://") && !server.contains("dungeon-") {
                    let mut s = iu;
                    while s > 0 && buf[s - 1] != b'\n' {
                        s -= 1;
                    }
                    return start + s as u64;
                }
            }
            i -= 1;
        }
        end = end.saturating_sub(BLOCK);
    }
    len.saturating_sub(16 << 20)
}
