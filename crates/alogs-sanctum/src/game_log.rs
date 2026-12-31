//! Where the game says the player is, from its own text log (Player.log, read-only and shared). Each area loaded is
//! logged as "createVoxelScene new>>>id:..." right after a connect to that area's server; inside an Egg Heist run the
//! island and the Sanctum keep their ids, and a run starts outside, so the first dungeon area of a run is the island.
//! Port of `GameLog.cs`.
//!
//! What says that a scene is an Egg Heist island is the level the game loads for it (`Bundles`): since the 10 Dec 2026
//! update no area's server is named any more, and the level's own name is only written with the game's Baked Global
//! Illumination on (13 of 21 logs in players' reports never name a level, most of them with Egg Heists played). The
//! bundle it is loaded from is always written. A Pathfinder Challenge, with the same stopwatch on the screen, is another
//! copy of the open world: no level is loaded for it at all.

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
/// Of a longer log only this much of its end is read at the start.
const CATCH_UP: u64 = 64 << 20;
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
/// The names of the game's level bundles that tell where the player is, of one build of the game.
#[derive(Clone, Debug, PartialEq)]
pub struct Bundles {
    /// The loading screen's: the game loads it before it loads a level, and for nothing else.
    pub loading: String,
    /// The one with the Egg Heist island's level (other levels are in it too: the homeland's, a few Sanctums').
    pub island: String,
    /// Those with a Sanctum's level.
    pub sanctums: Vec<String>,
    /// Read from the installed game (game_layouts.rs `Levels`), not the ones below.
    pub sure: bool,
}

impl Default for Bundles {
    /// As in builds 4157649 to 4263658, for when the installed game's manifest can't be read.
    fn default() -> Bundles {
        Bundles { loading: "xpt21_mres_exunity_0".into(), island: "mres_level_runtime_exunity_1".into(), sanctums: vec![], sure: false }
    }
}

/// What the game's log can say of where the player is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tells {
    /// Whether this is an Egg Heist: `place` is what counts, and "elsewhere" means just that.
    Areas,
    /// It names the scenes the game makes, but no level loaded for any (a game update changed its wording).
    Blind,
    /// Nothing: no such line since the game started.
    Nothing,
}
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
    /// How often the game began a new log.
    pub restarts: u64,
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
    /// When the log last said the island's level bundle loaded (`Bundles::island`; 0 when read while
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
    /// Since the game started, the log has said what kind of area a scene is: a level loading, a connect to an area's
    /// server (`line`, `singleworld`, `dungeon`) or an Egg Heist island's level line.
    tells_areas: bool,
    /// ...and has named a scene the game made.
    scenes_seen: bool,
    /// The game's Baked Global Illumination is known to be off (its saved settings): it names no level then.
    pub gi_off: bool,
    bundles: Bundles,
    /// The bundle of the level the player is in (it stays loaded, and isn't named again when the next level is in it
    /// too); whether the scene made last had the loading screen, and whether the bundle after that is still to come.
    level: Option<String>,
    scene_loads: bool,
    loading: bool,
    /// The loading screen came up with no scene waiting for a level (signing in): the next scene's level follows without
    /// another.
    loads_ahead: bool,
    scene_at: f64,
    /// The log named the island's level for the scene made last; and for this run's island.
    level_named: bool,
    island_named: bool,
    /// A scene the screen showed not to be Egg Heist (`not_egg_heist`).
    refused: Option<String>,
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
            place: Place::Unknown, available: false, sanctum_scene: None, sanctum_named_at: 0.0, sanctum_mention: None, visit: 0, restarts: 0, changes: vec![], scene_bundles: vec![], sanctum_loads: vec![], sanctum_at: 0.0,
            probes_seen: false, island_bundle_at: None, interlink: false, pending_id: None, pending_at: 0.0, outside: HashSet::new(),
            path, pos: 0, partial: vec![], server: None, egg_level: false, tells_areas: false, scenes_seen: false, gi_off: false, bundles: Bundles::default(), level: None, scene_loads: false, loading: false, loads_ahead: false,
            scene_at: 0.0, level_named: false, island_named: false, refused: None, last_scene: None, last_scene_up: None, left_island: false, island_id: None, sanctum_id: None, catching_up: true, clock: Box::new(now),
        }
    }

    /// A clock of its own (tests).
    pub fn with_clock(mut self, clock: Box<dyn Fn() -> f64 + Send>) -> GameLog {
        self.clock = clock;
        self
    }

    /// What the log can say of where the player is.
    pub fn tells(&self) -> Tells {
        match (self.tells_areas, self.scenes_seen) {
            (true, _) => Tells::Areas,
            (false, true) => Tells::Blind,
            (false, false) => Tells::Nothing,
        }
    }

    /// The level bundles' names in the installed game. Other ones than the log was read with so far: it is read again
    /// from its beginning, as at the start.
    pub fn set_bundles(&mut self, bundles: Bundles) {
        let other = (&bundles.loading, &bundles.island) != (&self.bundles.loading, &self.bundles.island);
        self.bundles = bundles;
        if other && self.pos > 0 {
            self.catching_up = true;
            self.start_over();
        }
    }

    /// The log itself named the level of this run's island: Egg Heist beyond doubt.
    pub fn island_is_named(&self) -> bool {
        self.island_named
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
            self.start_over();
            self.restarts += 1;
        }
        self.available = true;
        // (a long log, 19 hours of play are 5 MB: its last part, which holds more than any run)
        if self.pos == 0 && len > CATCH_UP {
            self.pos = len - CATCH_UP;
        }
        if len == self.pos {
            self.catching_up = false;
            self.settle(false);
            return;
        }
        // (all there is, a few MB at a time: at the start the whole log, to know where the player is)
        while self.pos < len {
            if f.seek(SeekFrom::Start(self.pos)).is_err() {
                return;
            }
            let mut buf = vec![0u8; (len - self.pos).min(4 << 20) as usize];
            let Ok(n) = f.read(&mut buf) else { return };
            if n == 0 {
                break;
            }
            self.pos += n as u64;
            self.partial.extend_from_slice(&buf[..n]);
            let Some(last) = self.partial.iter().rposition(|b| *b == b'\n') else { continue };
            let text = String::from_utf8_lossy(&self.partial[..last]).into_owned();
            self.partial.drain(..=last);
            for line in text.split('\n') {
                self.line(line);
            }
        }
        self.catching_up = false;
        self.settle(false);
    }

    /// Nothing is known any more: the log is read from its beginning.
    fn start_over(&mut self) {
        self.pos = 0;
        self.partial.clear();
        self.server = None;
        self.egg_level = false;
        self.tells_areas = false;
        self.scenes_seen = false;
        self.level = None;
        self.scene_loads = false;
        self.loading = false;
        self.loads_ahead = false;
        self.level_named = false;
        self.island_named = false;
        self.refused = None;
        self.outside.clear();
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

    /// A bundle of scenes loaded. After the loading screen's comes the one of the level loaded for the scene made last;
    /// none when it is in the bundle of the level just left (as in 50 scenes of players' logs). One without a
    /// loading screen is something else's.
    fn bundle(&mut self, name: &str, t: f64) {
        if name == self.bundles.loading {
            self.tells_areas = true;
            self.loads_ahead = self.last_scene.is_none() || (self.scene_loads && !self.loading);
            self.scene_loads = true;
            self.loading = true;
        } else if self.loading || self.level.is_none() {
            self.loading = false;
            self.level = Some(name.to_string());
        } else {
            return;
        }
        self.level_known(t);
    }

    /// The scene made last has a level loaded for it, from the bundle `level` as far as the log has said: the island's
    /// or not. (Not while the log names the area's servers, as it did before the 10 Dec 2026 update.)
    fn level_known(&mut self, t: f64) {
        if self.server.as_deref() == Some("dungeon") || !self.scene_loads {
            return;
        }
        let (Some(id), Some(level)) = (self.last_scene.clone(), self.level.clone()) else { return };
        if level == self.bundles.island {
            if !self.egg_level && !HOMELAND_ID.is_match(&id) && self.refused.as_ref() != Some(&id) {
                self.egg_level = true;
                self.interlink = false;
                self.outside.remove(&id);
                self.scene(id, t);
            }
        } else if self.egg_level && !self.loading {
            // another level's: what was taken for this run's island or Sanctum is neither
            let named = self.level_named || (self.island_id.as_ref() == Some(&id) && self.island_named);
            let island = !named && (self.pending_id.as_ref() == Some(&id) || self.island_id.as_ref() == Some(&id));
            let sanctum = self.sanctum_id.as_ref() == Some(&id) && self.bundles.sure && !self.bundles.sanctums.contains(&level);
            if island || sanctum {
                self.egg_level = false;
                self.scene(id, t);
            }
        }
    }

    /// The scene taken for this run's Sanctum had no level loaded for it: it is another copy of a world, not a Sanctum.
    fn sanctum_never_loaded(&mut self, t: f64) {
        if self.egg_level
            && !self.scene_loads
            && self.bundles.sure
            && self.server.as_deref() != Some("dungeon")
            && let Some(id) = self.last_scene.clone().filter(|id| self.sanctum_id.as_ref() == Some(id))
        {
            self.egg_level = false;
            self.scene(id, t);
        }
    }

    /// The game names its levels (its Baked Global Illumination is on, and it has named one since it started): an
    /// island it does not name is none.
    fn names_levels(&self) -> bool {
        self.probes_seen && !self.gi_off
    }

    fn line(&mut self, line: &str) {
        let t = (self.clock)();
        if line.contains("connect to ")
            && let Some(s) = CONNECT.captures(line).map(|c| c[1].to_string()).or_else(|| CONNECT_ANY.is_match(line).then(|| "other".to_string()))
        {
            // (a message server's connect is no change of place: where the levels loaded are known, they say it)
            if s != "other" || !self.bundles.sure {
                self.egg_level = false;
            }
            self.interlink = false;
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
            if m[1] == self.bundles.island {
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
            self.bundle(&m[1], t);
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
            if !stale {
                self.level_named = true;
                self.refused = None;
                self.island_named |= self.island_id.is_some() && self.island_id == self.last_scene;
                // (with the installed game's own names not read: learned from this one)
                if !self.bundles.sure && self.scene_loads && !self.loading && let Some(level) = &self.level {
                    self.bundles.island.clone_from(level);
                }
            }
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
        self.sanctum_never_loaded(t);
        self.scenes_seen = true;
        if self.pending_id.as_ref() != Some(&id) {
            self.visit += 1;
        }
        self.left_island = self.island_id.is_some() && self.island_id == self.last_scene && self.last_scene.as_ref() != Some(&id);
        self.last_scene = Some(id.clone());
        self.last_scene_up = up_time(line);
        // (settled with what was known of it, before the next one's own lines count)
        if self.pending_id.is_some() && self.pending_id != self.last_scene {
            self.settle(true);
        }
        if std::mem::take(&mut self.loads_ahead) {
            self.level = None;
        }
        (self.scene_loads, self.loading, self.level_named, self.scene_at) = (self.level.is_none(), false, false, t);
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
        self.refused = self.last_scene.clone();
        self.egg_level = false;
        self.pending_id = None;
        self.interlink = true;
        self.island_id = None;
        self.sanctum_id = None;
        self.set(Place::Elsewhere, false);
    }

    fn settle(&mut self, force: bool) {
        if !self.catching_up && !force && (self.clock)() - self.scene_at > LOAD_WITHIN {
            let t = (self.clock)();
            self.sanctum_never_loaded(t);
        }
        let Some(p) = self.pending_id.clone() else { return };
        if !force && (self.clock)() - self.pending_at < PENDING_FOR {
            return;
        }
        // The island's bundle holds other levels too: with the game naming its levels, only the island's own name counts.
        // (The name can come later still: it is taken then, see `line`.)
        if self.egg_level && self.server.as_deref() != Some("dungeon") && !self.level_named && self.names_levels() {
            self.egg_level = false;
            self.pending_id = None;
            self.outside.insert(p);
            return;
        }
        self.island_named = self.level_named;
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
