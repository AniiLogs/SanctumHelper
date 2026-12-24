//! Every map built from the player's own installed game.
//!
//! The maps that come with Sanctum Helper were made from the game's files when that version was put together. The same
//! files are on the player's PC: here every Lost Sanctum and the Egg Heist island are read from them (game_layouts.rs:
//! rooms and markers from the game's tables, the map pictures from its bundles, as the game has them, in all their
//! colours) and kept in the helper's own folder, `game-maps`. The helper then uses those (main.rs): the game's maps as
//! the player's game has them today, whatever came with the helper. Read-only on the game; nothing is downloaded and
//! nothing leaves the PC.
//!
//! One build at a time, told by `building.json` (who builds and how far it is; one that has not said so for STALE_MS
//! is taken to be gone). The helper builds by itself, behind everything else, when the game's files are not the ones
//! its build is of (`Pace::Behind`); `SanctumHelper.exe --build-maps` (the Build maps button on its page in aLogs)
//! builds at once on all but one of the PC's processors (`Pace::Full`), and a build going on behind makes way for it
//! (`stop.json`: it says no more of itself and ends with the picture it is at; the build at full pace does not wait
//! for that). A build is made in a folder of its own and `current.json`, written last, names it: a build that is
//! stopped or fails leaves the last whole one in use.
//!
//! What the files say (aLogs' Sanctum Helper page reads them too: its Build maps button and the line under it):
//! - `current.json`: `{reader, stamp, folder, version, made, layouts, pictures, files: [[name, bytes]], unmapped,
//!   unmapped_in}`: the build in use, in `folder` (`b-<ms>`), of the game's build `version`.
//! - `building.json`: `{state, pace, pid, began, time, done, total}`, `state` one of `building` (rewritten every
//!   HEARTBEAT_MS, `time` the moment), `done` (with `took`, `version`, `layouts`, `pictures`, `bytes`) or `failed`
//!   (with `error` and `code`). A build that made way for another writes nothing more.
//! - `stop.json`: `{time, pid}`: a build at full pace asked the one going on behind to make way.

use crate::game_layouts::{DIFFICULTIES, Game, ISLAND, Manifest, Tables, Tile, write_png};
use alogs_gamedata::gamedata::GameText;
use alogs_gamedata::pmdata::PmData;
use serde_json::{Value as J, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

type Res<T> = Result<T, String>;

/// Raised when what a build holds changes: a build of another number is made again. (2: the Crystal Cavern's chests.
/// 3: where a Lucky Pouchwisp can appear.)
pub const READER: i64 = 3;
/// A build that has not said how far it is for this long is gone (it says so every HEARTBEAT_MS).
const STALE_MS: i64 = 5000;
const HEARTBEAT_MS: u64 = 400;
/// What one picture being built holds at most, for the count of pictures built side by side: a Sanctum floor (its
/// tiles, the picture, the file being written) and the island (six times the size).
const FLOOR_BYTES: u64 = 96 << 20;
const ISLAND_BYTES: u64 = 520 << 20;

/// Where the builds are kept: `game-maps` in the helper's own folder.
pub fn store() -> PathBuf {
    crate::settings::dir().join("game-maps")
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// How fast a build goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    /// At once, on all but one of the PC's processors (as many pictures side by side as half the free memory holds).
    Full,
    /// One picture at a time, behind everything else on the PC (the game too), its reading of the disk as well.
    Behind,
}

impl Pace {
    fn name(self) -> &'static str {
        if self == Pace::Full { "full" } else { "behind" }
    }
}

/// Why a build did not come to be.
#[derive(Clone, Debug, PartialEq)]
pub enum Failed {
    /// Another build is going on.
    Busy,
    /// It made way for a build at full pace.
    Stopped,
    Error(String),
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failed::Busy => f.write_str("another build is going on"),
            Failed::Stopped => f.write_str("stopped for a build at full pace"),
            Failed::Error(e) => f.write_str(e),
        }
    }
}

/// A file's length and when it was written (seconds since 1970): what tells one copy of it from another.
fn mark(p: &Path) -> Option<(u64, u64)> {
    let m = std::fs::metadata(p).ok()?;
    Some((m.len(), m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())))
}

/// Which of the game's files a build is of: its tables and its newest package manifest, by their length and when
/// they were written (a game update changes both).
pub fn stamp(game: &Game) -> J {
    let manifest = game.manifest();
    let named = manifest.as_deref().and_then(|m| Some((m.file_name()?.to_string_lossy().into_owned(), mark(m)?)));
    json!({ "tables": mark(&game.tables), "manifest": named, "reader": READER })
}

/// A whole build in the store.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kept {
    /// Its folder: `layouts.json` and `maps` in it, as Sanctum Helper's own Assets have them.
    pub root: PathBuf,
    /// The game's build it is of (its package manifest's).
    pub version: String,
    /// When it was made (ms since 1970).
    pub made: i64,
    pub layouts: usize,
    pub pictures: usize,
    pub bytes: u64,
    /// Scenes the game's pools name that could not be built, and why.
    pub unmapped: Vec<(i64, String)>,
    /// ...and the difficulties whose pools name each of them.
    pub unmapped_in: Vec<(i64, Vec<String>)>,
}

fn read_json(path: &Path) -> Option<J> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// Written whole: to a file beside it, then renamed (someone may be reading the old one at that moment: tried again).
fn write_json(path: &Path, v: &J) -> Res<()> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, v.to_string()).map_err(|e| e.to_string())?;
    for attempt in 1.. {
        match std::fs::rename(&tmp, path) {
            Ok(()) => break,
            Err(_) if attempt < 8 => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}

/// A build's folder as `current.json` may name it: `b-` and digits, nothing that leads out of the store.
fn folder_name(name: &str) -> bool {
    name.strip_prefix("b-").is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

/// The build `current.json` names, when all of it is there as it was written and, with `game`, it is of the game's
/// files as they are now.
pub fn kept(store: &Path, game: Option<&Game>) -> Option<Kept> {
    let index = read_json(&store.join("current.json"))?;
    if index["reader"].as_i64() != Some(READER) || game.is_some_and(|g| index["stamp"] != stamp(g)) {
        return None;
    }
    let folder = index["folder"].as_str().filter(|f| folder_name(f))?;
    let root = store.join(folder);
    let files = index["files"].as_array()?;
    for f in files {
        let (name, size) = (f[0].as_str()?, f[1].as_u64()?);
        if name.contains("..") || name.contains(':') || std::fs::metadata(root.join(name.replace('/', std::path::MAIN_SEPARATOR_STR))).ok()?.len() != size {
            return None;
        }
    }
    let pair = |x: &J| (x[0].as_i64().unwrap_or(0), x[1].as_str().unwrap_or("").to_string());
    let pools = |x: &J| (x[0].as_i64().unwrap_or(0), x[1].as_array().map_or(vec![], |d| d.iter().filter_map(|s| s.as_str().map(str::to_string)).collect()));
    Some(Kept {
        root,
        version: index["version"].as_str().unwrap_or("").to_string(),
        made: index["made"].as_i64().unwrap_or(0),
        layouts: index["layouts"].as_u64().unwrap_or(0) as usize,
        pictures: index["pictures"].as_u64().unwrap_or(0) as usize,
        bytes: files.iter().filter_map(|f| f[1].as_u64()).sum(),
        unmapped: index["unmapped"].as_array().map_or(vec![], |u| u.iter().map(pair).collect()),
        unmapped_in: index["unmapped_in"].as_array().map_or(vec![], |u| u.iter().map(pools).collect()),
    })
}

/// When `current.json` was last written (None: no build yet): the helper looks at this to see a new build.
pub fn index_written(store: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(store.join("current.json")).and_then(|m| m.modified()).ok()
}

/// The build going on, as `building.json` tells it: (its pace, done, of how many), or None when none is.
pub fn going(store: &Path) -> Option<(Pace, usize, usize)> {
    let b = read_json(&store.join("building.json"))?;
    if b["state"] != "building" || now_ms() - b["time"].as_i64()? > STALE_MS {
        return None;
    }
    let pace = if b["pace"] == "full" { Pace::Full } else { Pace::Behind };
    Some((pace, b["done"].as_u64().unwrap_or(0) as usize, b["total"].as_u64().unwrap_or(0) as usize))
}

/// A build's say in `building.json` while it goes, and its last word when it ends.
struct Saying {
    store: PathBuf,
    pace: Pace,
    began: i64,
    done: AtomicUsize,
    total: AtomicUsize,
    over: AtomicBool,
}

impl Saying {
    fn tell(&self, state: &str, more: J) {
        let mut v = json!({
            "state": state, "pace": self.pace.name(), "pid": std::process::id(), "began": self.began, "time": now_ms(),
            "done": self.done.load(Ordering::SeqCst), "total": self.total.load(Ordering::SeqCst),
        });
        if let (Some(v), Some(more)) = (v.as_object_mut(), more.as_object()) {
            more.iter().for_each(|(k, x)| { v.insert(k.clone(), x.clone()); });
        }
        let _ = write_json(&self.store.join("building.json"), &v);
    }

    /// Has a build at full pace asked this one to make way? (Only one behind does, and only one that began before
    /// it was asked: `stop.json` stays where it is, and says nothing to a build begun later.)
    fn stopped(&self) -> bool {
        self.pace == Pace::Behind && read_json(&self.store.join("stop.json")).is_some_and(|s| s["time"].as_i64().is_some_and(|t| t >= self.began))
    }
}

/// Takes the store for a build, or says who has it. A build at full pace asks one going on behind to make way, and
/// goes on without waiting for it: that one says no more of itself from its next word on, ends with the picture it is
/// at (behind everything else, that can take a while) and takes its half-made folder with it. Told with it: whether
/// another build was asked to make way.
fn claim(store: &Path, pace: Pace) -> Result<(Saying, bool), Failed> {
    std::fs::create_dir_all(store).map_err(|e| Failed::Error(e.to_string()))?;
    let mut made_way = false;
    if let Some((theirs, _, _)) = going(store) {
        if pace == Pace::Behind || theirs == Pace::Full {
            return Err(Failed::Busy);
        }
        write_json(&store.join("stop.json"), &json!({ "time": now_ms(), "pid": std::process::id() })).map_err(Failed::Error)?;
        // (its next word would have come by now: from here on `building.json` is this build's alone)
        std::thread::sleep(Duration::from_millis(2 * HEARTBEAT_MS));
        made_way = true;
    }
    let saying = Saying { store: store.to_path_buf(), pace, began: now_ms(), done: AtomicUsize::new(0), total: AtomicUsize::new(0), over: AtomicBool::new(false) };
    saying.tell("building", json!({}));
    Ok((saying, made_way))
}

/// The island's picture at half size, as the on-screen map draws it (overlay/view.rs `art`: the mean of what each
/// pixel covers): kept beside the picture, so that the map is not held up by reading 25 million pixels and shrinking
/// them the first time it shows. `wide`: the island's width by its layout.
pub fn half_size(w: usize, h: usize, rgba: Vec<u8>, wide: i64) -> crate::cv::Mat {
    let half_w = ((wide / 2).max(1)) as usize;
    let half_h = ((h as f64) * half_w as f64 / w as f64).round().max(1.0) as usize;
    crate::cv::resize(&crate::cv::Mat { w, h, c: 4, data: rgba }, half_w, half_h, 0.0, 0.0, crate::cv::Interp::Area)
}

/// Where a build keeps the island's picture at half size: beside the picture itself.
pub fn half_path(picture: &Path) -> PathBuf {
    picture.with_extension("half.png")
}

/// Free physical memory, in bytes (None where it can't be asked).
fn free_memory() -> Option<u64> {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut m: MEMORYSTATUSEX = std::mem::zeroed();
        m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        (GlobalMemoryStatusEx(&mut m) != 0).then_some(m.ullAvailPhys)
    }
    #[cfg(not(windows))]
    None
}

/// How many pictures are built side by side: one behind; at full pace all but one of the processors, and no more
/// than half the free memory holds beside the island's own.
fn workers(pace: Pace, processors: usize, free: Option<u64>) -> usize {
    if pace == Pace::Behind {
        return 1;
    }
    let by_memory = free.map_or(4, |f| ((f / 2).saturating_sub(ISLAND_BYTES) / FLOOR_BYTES) as usize);
    processors.saturating_sub(1).min(by_memory).max(1)
}

/// The thread steps behind everything on the PC, its reading and writing of the disk too (Windows' background mode).
fn step_behind_all() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};
        SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
    }
}

/// The scenes of the map pictures the game's files hold (a scene's own number names its ground level's).
fn pictured(manifest: &Manifest) -> Vec<i64> {
    manifest.tiles.keys().filter_map(|k| k.parse().ok()).collect()
}

/// Builds every map from the installed game into `store` and makes it the build in use. What it tells: how many maps
/// it has, and what could not be built.
pub fn build(game: &Game, store: &Path, pace: Pace) -> Result<(Kept, Vec<String>), Failed> {
    let (saying, made_way) = claim(store, pace)?;
    let begun = Instant::now();
    let tmp = store.join(format!("tmp-{}-{}", std::process::id(), saying.began));
    let made = std::thread::scope(|s| {
        // how far it is, said as it goes: by a thread of its own, so that a build behind everything still says it
        // (and says no more once it is asked to make way: the build at full pace says its own from then on)
        s.spawn(|| {
            while !saying.over.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(HEARTBEAT_MS));
                if !saying.over.load(Ordering::SeqCst) && !saying.stopped() {
                    saying.tell("building", json!({}));
                }
            }
        });
        let made = make(game, store, &tmp, &saying, made_way);
        saying.over.store(true, Ordering::SeqCst);
        made
    });
    let took = begun.elapsed().as_secs_f64();
    match made {
        Ok((kept, told)) => {
            saying.tell("done", json!({ "took": took, "version": kept.version, "layouts": kept.layouts, "pictures": kept.pictures, "bytes": kept.bytes }));
            Ok((kept, told))
        }
        Err(e) => {
            let _ = std::fs::remove_dir_all(&tmp);
            // (a build that made way says nothing more: `building.json` is the other build's by now. `code`: what
            // aLogs' page says a failure by, in the player's language: "no_game", else "error")
            if e != Failed::Stopped {
                saying.tell("failed", json!({ "took": took, "error": e.to_string(), "code": "error" }));
            }
            Err(e)
        }
    }
}

fn make(game: &Game, store: &Path, tmp: &Path, saying: &Saying, made_way: bool) -> Result<(Kept, Vec<String>), Failed> {
    let error = |e: String| Failed::Error(e);
    let behind = saying.pace == Pace::Behind;
    if behind {
        step_behind_all();
    }
    if saying.stopped() {
        return Err(Failed::Stopped);
    }
    let of = stamp(game);
    let previous = read_json(&store.join("current.json")).and_then(|c| c["folder"].as_str().map(str::to_string));
    // what an earlier build left half made (not the folder of a build that is just making way: it takes its own)
    for e in std::fs::read_dir(store).into_iter().flatten().flatten().filter(|_| !made_way) {
        if e.file_name().to_string_lossy().starts_with("tmp-") {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    std::fs::create_dir_all(tmp.join("maps")).map_err(|e| error(e.to_string()))?;
    // the game's tables and its package manifest
    let mut pm = PmData::open(&game.tables).map_err(|e| error(format!("the game's tables could not be read ({e})")))?;
    let mut tables = Tables::read(&mut pm, GameText::open(&game.tables).ok()).map_err(error)?;
    let manifest = game.manifest().ok_or("no package manifest".to_string()).and_then(|m| Manifest::read(&m)).map_err(error)?;
    if saying.stopped() {
        return Err(Failed::Stopped);
    }
    // every Sanctum a pool names, and every other scene the game has both rooms and a map picture for; then the island
    let pools = tables.pool_scenes();
    let mut scenes = pools.clone();
    scenes.extend(pictured(&manifest).into_iter().filter(|s| *s != ISLAND && !pools.contains(s) && Tables::has_rooms(&mut pm, *s)));
    scenes.sort();
    let mut told = vec![];
    let mut layouts: Vec<(i64, J, Vec<String>)> = vec![];
    let mut unmapped: Vec<(i64, String)> = vec![];
    for scene in scenes {
        let keys = manifest.keys_of(scene);
        let built = if keys.contains(&scene.to_string()) {
            let layers: Vec<String> = keys.iter().filter(|k| **k != scene.to_string()).cloned().collect();
            tables.layout(&mut pm, scene, &layers)
        } else {
            Err("no map picture in the game's files".to_string())
        };
        match built {
            Ok(l) => layouts.push((scene, l, keys)),
            Err(e) if pools.contains(&scene) => unmapped.push((scene, e)),
            // (a scene of rooms no pool names and no map can be made of: nothing a player can be in)
            Err(_) => {}
        }
    }
    let island = tables.island(&mut pm).map_err(|e| error(format!("the island: {e}")))?;
    let island_tiles = manifest.tiles.get(&ISLAND.to_string()).ok_or_else(|| error("the island: no map picture in the game's files".into()))?;
    // the pictures: the island's by this thread, the Sanctums' floors side by side
    let tiles = &manifest.tiles;
    let jobs: Vec<(i64, &String, &Vec<Tile>)> = layouts.iter().flat_map(|(scene, _, keys)| keys.iter().map(move |k| (*scene, k, &tiles[k]))).collect();
    saying.total.store(jobs.len() + 2, Ordering::SeqCst);
    saying.done.store(1, Ordering::SeqCst);
    let failed: Mutex<Vec<(i64, String)>> = Mutex::new(vec![]);
    // (what could not be written to the helper's own folder: no build then, rather than one with holes)
    let unwritten: Mutex<Option<String>> = Mutex::new(None);
    let (next, stop) = (AtomicUsize::new(0), AtomicBool::new(false));
    // a picture read from the game (Err: it can't be, which is that map's loss alone) and written (the Err within)
    let picture = |key: &str, tiles: &[Tile]| -> Res<Res<()>> {
        let (w, h, rgba) = game.picture(tiles)?;
        Ok(write_png(&tmp.join("maps").join(format!("{key}.png")), w, h, &rgba))
    };
    let island_wide = island["imageSize"][0].as_i64().unwrap_or(0);
    let island_picture = || -> Result<(), Failed> {
        let (w, h, rgba) = game.picture(island_tiles).map_err(|e| error(format!("the island's picture: {e}")))?;
        let at = tmp.join("maps").join(format!("{ISLAND}.png"));
        write_png(&at, w, h, &rgba).map_err(|e| error(format!("the island's picture could not be written ({e})")))?;
        // ...and at half size, ready for the on-screen map
        let half = half_size(w, h, rgba, if island_wide > 0 { island_wide } else { w as i64 });
        write_png(&half_path(&at), half.w, half.h, &half.data).map_err(|e| error(format!("the island's picture could not be written ({e})")))
    };
    let side_by_side = workers(saying.pace, std::thread::available_parallelism().map_or(2, |n| n.get()), free_memory());
    let mut island_made = std::thread::scope(|s| {
        for _ in 0..side_by_side {
            s.spawn(|| {
                if behind {
                    step_behind_all();
                }
                while let Some((scene, key, tiles)) = jobs.get(next.fetch_add(1, Ordering::SeqCst)).filter(|_| !stop.load(Ordering::SeqCst)) {
                    if saying.stopped() {
                        stop.store(true, Ordering::SeqCst);
                        break;
                    }
                    match picture(key, tiles) {
                        Ok(Ok(())) => {}
                        Ok(Err(e)) => {
                            unwritten.lock().unwrap().get_or_insert(e);
                            stop.store(true, Ordering::SeqCst);
                            break;
                        }
                        Err(e) => failed.lock().unwrap().push((*scene, e)),
                    }
                    saying.done.fetch_add(1, Ordering::SeqCst);
                }
            });
        }
        // at full pace the island's is made beside them by this thread; behind, once they are done: one at a time
        (!behind).then(island_picture)
    });
    if let Some(e) = unwritten.into_inner().unwrap() {
        return Err(error(format!("a picture could not be written ({e})")));
    }
    if stop.load(Ordering::SeqCst) || saying.stopped() {
        return Err(Failed::Stopped);
    }
    island_made.get_or_insert_with(island_picture).clone()?;
    saying.done.fetch_add(1, Ordering::SeqCst);
    // a Sanctum one of whose pictures could not be made has no map here
    let failed = failed.into_inner().unwrap();
    layouts.retain(|(scene, _, _)| !failed.iter().any(|f| f.0 == *scene));
    for (scene, e) in failed {
        if pools.contains(&scene) && !unmapped.iter().any(|u| u.0 == scene) {
            unmapped.push((scene, e));
        }
    }
    unmapped.sort();
    for (scene, e) in &unmapped {
        told.push(format!("maps from the game: Layout {} is in the game's pools and could not be built ({e})", scene - 20000));
    }
    let unmapped_in: Vec<(i64, Vec<String>)> = unmapped
        .iter()
        .map(|(scene, _)| (*scene, DIFFICULTIES.iter().map(|d| d.1).filter(|d| tables.pools.get(d).is_some_and(|p| p.contains(scene))).map(str::to_string).collect()))
        .collect();
    // the layouts as layouts.json has them, the island last
    let pools_by_name: BTreeMap<&str, &Vec<i64>> = tables.pools.iter().map(|(k, v)| (*k, v)).collect();
    let mut all: Vec<J> = layouts.iter().map(|l| l.1.clone()).collect();
    all.push(island);
    let db = json!({
        "gameDataVersion": manifest.version, "mode": ISLAND, "difficulties": DIFFICULTIES.iter().map(|d| d.1).collect::<Vec<_>>(),
        "pools": pools_by_name, "layouts": all,
    });
    std::fs::write(tmp.join("layouts.json"), db.to_string()).map_err(|e| error(e.to_string()))?;
    // what it holds, by name and length
    let mut files: Vec<(String, u64)> = vec![("layouts.json".to_string(), 0)];
    files.extend(layouts.iter().flat_map(|l| l.2.iter()).chain(std::iter::once(&ISLAND.to_string())).map(|k| (format!("maps/{k}.png"), 0)));
    let pictures = files.len() - 1;
    files.push((format!("maps/{ISLAND}.half.png"), 0));
    for f in files.iter_mut() {
        f.1 = std::fs::metadata(tmp.join(f.0.replace('/', std::path::MAIN_SEPARATOR_STR))).map_err(|e| error(format!("{}: {e}", f.0)))?.len();
    }
    // into its own folder, then the word that it is the one in use
    let folder = format!("b-{}", now_ms());
    let root = store.join(&folder);
    std::fs::rename(tmp, &root).map_err(|e| error(e.to_string()))?;
    let made = now_ms();
    let index = json!({
        "reader": READER, "stamp": of, "folder": folder, "version": manifest.version, "made": made, "layouts": all.len(), "pictures": pictures,
        "files": files, "unmapped": unmapped, "unmapped_in": unmapped_in,
    });
    write_json(&store.join("current.json"), &index).map_err(error)?;
    // older builds go, but for the one that was in use until now: a helper that began with it may still read from it
    for e in std::fs::read_dir(store).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if folder_name(&name) && name != folder && Some(&name) != previous.as_ref() {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    let kept = Kept { root, version: manifest.version.clone(), made, layouts: all.len(), pictures, bytes: files.iter().map(|f| f.1).sum(), unmapped, unmapped_in };
    Ok((kept, told))
}

/// Builds that are no longer in use go: every folder but the one `current.json` names (called by the helper as it
/// starts, with the build it took; never while it may still read from another).
pub fn tidy(store: &Path, in_use: Option<&Path>) {
    if going(store).is_some() {
        return;
    }
    for e in std::fs::read_dir(store).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if (folder_name(&name) && in_use != Some(&e.path())) || name.starts_with("tmp-") {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// What the helper does about its maps as it runs (main.rs looks every few seconds): it builds them itself, behind
/// everything else, when no build of the game's files as they are is kept; and once a new build is there (its own,
/// or the Build maps button's), hosted, it ends between runs so that aLogs starts it again with the new maps. On its
/// own it has them the next time it starts. Neither happens while the player is in Egg Heist: a build is no use
/// before the helper starts again, and a run is when the game needs the PC most.
///
/// The game brings its own data up to date as it starts (its patch step begins 13 to 27 s in, by its log), and aLogs
/// starts the helper as soon as the game's window shows: on the day of a game update the helper sees the old tables
/// first. So it also looks at the tables as it runs: when they are other ones than it last saw, the maps it has, and
/// a build it began before, are of the old ones, and every map is built again.
pub struct Watch {
    store: PathBuf,
    game: Option<Game>,
    /// The installed game, while every map is still to be built from it here.
    build_from: Option<Game>,
    /// From when that build may start by the clock (an older build is there to bring up to date: a while after the
    /// helper's start, while the game starts too). None: once the player has been in Egg Heist for the first time:
    /// the maps are 170 MB that a player who never goes there has no use for.
    due: Option<Instant>,
    /// The player has been in Egg Heist since the helper started.
    been_there: bool,
    index_seen: Option<std::time::SystemTime>,
    /// The build whose maps the helper took as it started.
    in_use: Option<PathBuf>,
    new_maps: bool,
    /// The game's tables as the helper last saw them (`mark`).
    tables_seen: Option<(u64, u64)>,
}

/// How long after the helper's start it brings an older build up to date.
const BUILD_AFTER: Duration = Duration::from_secs(30);

#[derive(Debug, PartialEq)]
pub enum Wanted {
    Nothing,
    /// Every map is to be built from this game now, behind everything else (`behind`).
    Build(Game),
    /// A new build is there and no run is on: the helper ends, and aLogs starts it again.
    StartAgain,
}

impl Watch {
    /// `build`: no build of the game's files as they are was there to take (`in_use`: the one taken).
    pub fn new(store: PathBuf, game: Option<Game>, build: bool, in_use: Option<PathBuf>, now: Instant) -> Watch {
        let index_seen = index_written(&store);
        let tables_seen = game.as_ref().and_then(|g| mark(&g.tables));
        Watch { build_from: game.clone().filter(|_| build), due: index_seen.is_some().then(|| now + BUILD_AFTER), been_there: false, index_seen, store, game, in_use, new_maps: false, tables_seen }
    }

    /// `in_egg_heist`: a run is on, or the player is on the island or in a Sanctum. `hosted`: aLogs runs the helper,
    /// and starts it again when it ends.
    pub fn look(&mut self, in_egg_heist: bool, hosted: bool, now: Instant) -> Wanted {
        self.been_there |= in_egg_heist;
        // The game's tables are other ones than the helper last saw (the game brought itself up to date): unless a
        // build of its files as they are now is there already, every map is to be built again, half a minute after
        // the tables were last written (the game is still starting, and may still be writing them). With no build
        // made yet, as before: once the player has been in Egg Heist.
        let tables = self.game.as_ref().and_then(|g| mark(&g.tables));
        if tables != self.tables_seen {
            self.tables_seen = tables;
            if let Some(game) = self.game.as_ref().filter(|_| tables.is_some() && self.index_seen.is_some())
                && kept(&self.store, Some(game)).is_none()
            {
                self.build_from = Some(game.clone());
                self.due = Some(now + BUILD_AFTER);
            }
        }
        // (not while a build is going on: this helper's own from before the tables changed, or the Build maps
        // button's, whose maps the helper then takes instead)
        if self.build_from.is_some() && !in_egg_heist && self.due.map_or(self.been_there, |t| now >= t) && going(&self.store).is_none() {
            return Wanted::Build(self.build_from.take().unwrap());
        }
        let written = index_written(&self.store);
        if written != self.index_seen {
            self.index_seen = written;
            // (one of the game's files as they are, so that the helper that starts takes it: no starting over and over)
            let whole = self.game.as_ref().and_then(|g| kept(&self.store, Some(g)));
            if whole.is_some() {
                // (built meanwhile by the Build maps button: nothing left to build here)
                self.build_from = None;
            }
            self.new_maps = whole.is_some_and(|k| Some(&k.root) != self.in_use.as_ref());
        }
        if hosted && self.new_maps && !in_egg_heist { Wanted::StartAgain } else { Wanted::Nothing }
    }
}

/// Every map built from the installed game by a thread of its own, behind everything else on the PC; what came of it
/// goes to the helper's log.
pub fn behind(game: Game, store: PathBuf) {
    std::thread::spawn(move || {
        let begun = Instant::now();
        match build(&game, &store, Pace::Behind) {
            Ok((kept, told)) => {
                told.iter().for_each(|t| crate::log::write(t));
                crate::log::write(&said(&kept, begun.elapsed().as_secs_f64(), Pace::Behind));
            }
            // (the Build maps button's build is going on, or took over: it says its own)
            Err(Failed::Busy | Failed::Stopped) => crate::log::write("maps from the game: left to the build at full pace"),
            Err(e) => crate::log::write(&format!("maps from the game: not built ({e})")),
        }
    });
}

/// `SanctumHelper.exe --build-maps`: every map built now, at full pace, from the install the game's log names. What it
/// ends with: 0 built, 4 another build at full pace is going on, 5 it could not be built.
pub fn now(player_log: &Path) -> i32 {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{ABOVE_NORMAL_PRIORITY_CLASS, GetCurrentProcess, SetPriorityClass};
        SetPriorityClass(GetCurrentProcess(), ABOVE_NORMAL_PRIORITY_CLASS);
    }
    let store = store();
    let Some(game) = Game::find(Some(player_log)) else {
        crate::log::write("maps from the game: no installed game found, nothing built");
        let _ = std::fs::create_dir_all(&store);
        let said = json!({ "state": "failed", "pace": "full", "pid": std::process::id(), "time": now_ms(), "done": 0, "total": 0, "error": "no installed game found", "code": "no_game" });
        let _ = write_json(&store.join("building.json"), &said);
        return 5;
    };
    let begun = Instant::now();
    match build(&game, &store, Pace::Full) {
        Ok((kept, told)) => {
            told.iter().for_each(|t| crate::log::write(t));
            crate::log::write(&said(&kept, begun.elapsed().as_secs_f64(), Pace::Full));
            0
        }
        Err(Failed::Busy) => 4,
        Err(e) => {
            crate::log::write(&format!("maps from the game: not built ({e})"));
            5
        }
    }
}

/// A build's line for the helper's log.
pub fn said(kept: &Kept, seconds: f64, pace: Pace) -> String {
    format!(
        "maps from the game: built in {seconds:.1} s{}: {} maps and {} pictures of the game's build {}, {:.0} MB{}",
        if pace == Pace::Behind { " (behind everything else)" } else { "" },
        kept.layouts,
        kept.pictures,
        kept.version,
        kept.bytes as f64 / 1e6,
        if kept.unmapped.is_empty() { String::new() } else { format!("; {} without a map", kept.unmapped.len()) }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store_for(test: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("sanctum-build-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A build as `make` leaves one: a folder with two files and the index naming them.
    fn a_build(store: &Path, folder: &str) -> J {
        let root = store.join(folder);
        std::fs::create_dir_all(root.join("maps")).unwrap();
        std::fs::write(root.join("layouts.json"), "{\"layouts\":[]}").unwrap();
        std::fs::write(root.join("maps").join("20031.png"), [1u8; 40]).unwrap();
        let index = json!({
            "reader": READER, "stamp": { "tables": [1, 2], "manifest": ["m", [3, 4]], "reader": READER }, "folder": folder, "version": "4192295", "made": 5, "layouts": 1,
            "pictures": 1, "files": [["layouts.json", 14], ["maps/20031.png", 40]], "unmapped": [[20063, "no map picture in the game's files"]], "unmapped_in": [[20063, ["Chaos"]]],
        });
        write_json(&store.join("current.json"), &index).unwrap();
        index
    }

    #[test]
    fn a_build_counts_only_when_all_of_it_is_there() {
        let store = store_for("kept");
        assert_eq!(kept(&store, None), None, "no build yet");
        let index = a_build(&store, "b-17");
        let k = kept(&store, None).expect("a whole build");
        assert_eq!((k.root.clone(), k.version.as_str(), k.layouts, k.pictures, k.bytes), (store.join("b-17"), "4192295", 1, 1, 54));
        assert_eq!((k.unmapped.clone(), k.unmapped_in.clone()), (vec![(20063, "no map picture in the game's files".to_string())], vec![(20063, vec!["Chaos".to_string()])]));
        // a picture cut short, or gone: not a build to use
        std::fs::write(store.join("b-17").join("maps").join("20031.png"), [1u8; 39]).unwrap();
        assert_eq!(kept(&store, None), None);
        std::fs::remove_file(store.join("b-17").join("maps").join("20031.png")).unwrap();
        assert_eq!(kept(&store, None), None);
        std::fs::write(store.join("b-17").join("maps").join("20031.png"), [1u8; 40]).unwrap();
        assert!(kept(&store, None).is_some());
        // made by another version's reader, or named by a folder that leads elsewhere: not used
        for (key, value) in [("reader", json!(READER + 1)), ("folder", json!("..\\b-17")), ("folder", json!("b-17/../b-17")), ("folder", json!("tmp-1"))] {
            let mut other = index.clone();
            other[key] = value;
            write_json(&store.join("current.json"), &other).unwrap();
            assert_eq!(kept(&store, None), None, "{key}");
        }
        let mut out = index.clone();
        out["files"] = json!([["layouts.json", 14], ["..\\..\\maps\\20031.png", 40]]);
        write_json(&store.join("current.json"), &out).unwrap();
        assert_eq!(kept(&store, None), None);
        let _ = std::fs::remove_dir_all(&store);
    }

    #[test]
    fn one_build_at_a_time_and_one_behind_makes_way() {
        let store = store_for("claim");
        assert_eq!(going(&store), None);
        // a build behind has the store: another behind does not start
        let (behind, made_way) = claim(&store, Pace::Behind).ok().expect("the store was free");
        behind.total.store(90, Ordering::SeqCst);
        behind.done.store(7, Ordering::SeqCst);
        behind.tell("building", json!({}));
        assert_eq!((going(&store), made_way), (Some((Pace::Behind, 7, 90)), false));
        assert!(matches!(claim(&store, Pace::Behind), Err(Failed::Busy)));
        assert!(!behind.stopped());
        // one at full pace asks it to make way and has the store at once, however long the other takes to end
        let asked = Instant::now();
        let (full, made_way) = claim(&store, Pace::Full).ok().expect("a build at full pace does not wait for one behind");
        assert!(made_way && behind.stopped() && asked.elapsed() < Duration::from_secs(3));
        assert_eq!(going(&store).map(|g| g.0), Some(Pace::Full));
        // while it goes, neither another at full pace nor one behind starts; and it is never asked to make way
        assert!(matches!(claim(&store, Pace::Full), Err(Failed::Busy)));
        assert!(matches!(claim(&store, Pace::Behind), Err(Failed::Busy)));
        assert!(!full.stopped());
        full.tell("done", json!({}));
        assert_eq!(going(&store), None, "a build that is done holds nothing");
        // the word to make way stays, and says nothing to a build behind that begins after it
        std::thread::sleep(Duration::from_millis(5));
        let (later, _) = claim(&store, Pace::Behind).ok().expect("the store is free again");
        assert!(store.join("stop.json").exists() && !later.stopped() && behind.stopped());
        later.tell("done", json!({}));
        // a build that stopped saying how far it is, is gone: the store is free again
        let gone = json!({ "state": "building", "pace": "full", "pid": 1, "time": now_ms() - STALE_MS - 1, "done": 3, "total": 90 });
        write_json(&store.join("building.json"), &gone).unwrap();
        assert_eq!(going(&store), None);
        assert!(claim(&store, Pace::Behind).is_ok());
        let _ = std::fs::remove_dir_all(&store);
    }

    /// A build that made way ends without a word (`building.json` is the other build's by then) and takes its
    /// half-made folder with it; one that fails says why.
    #[test]
    fn a_build_that_made_way_says_no_more() {
        let store = store_for("made-way");
        // no such game: the build fails as soon as it reads the game's tables
        let game = Game { data: store.join("no-such-game"), tables: store.join("no-such-game").join("pmdata.bin") };
        assert!(matches!(build(&game, &store, Pace::Full), Err(Failed::Error(_))));
        let said = read_json(&store.join("building.json")).unwrap();
        assert_eq!((said["state"].as_str(), said["code"].as_str(), said["pace"].as_str()), (Some("failed"), Some("error"), Some("full")));
        assert!(std::fs::read_dir(&store).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().starts_with("tmp-")), "no half-made folder is left");
        // a build behind that is asked to make way (here: as it begins) ends without reading anything and without
        // another word: its last was that it was building, as it took the store
        let _ = std::fs::remove_file(store.join("building.json"));
        write_json(&store.join("stop.json"), &json!({ "time": now_ms() + 60_000, "pid": 1 })).unwrap();
        assert_eq!(build(&game, &store, Pace::Behind).err(), Some(Failed::Stopped));
        let said = read_json(&store.join("building.json")).unwrap();
        assert_eq!((said["state"].as_str(), said["pace"].as_str()), (Some("building"), Some("behind")));
        assert!(std::fs::read_dir(&store).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().starts_with("tmp-")));
        // ...and one at full pace is never asked to
        assert!(matches!(build(&game, &store, Pace::Full), Err(Failed::Error(_))));
        let _ = std::fs::remove_dir_all(&store);
    }

    #[test]
    fn pictures_side_by_side_by_processors_and_memory() {
        let gb = 1u64 << 30;
        assert_eq!(workers(Pace::Behind, 16, Some(64 * gb)), 1);
        assert_eq!(workers(Pace::Full, 16, Some(64 * gb)), 15, "all but one processor");
        assert_eq!(workers(Pace::Full, 1, Some(64 * gb)), 1);
        // half of 4 GB free, less the island's: (2048 - 520) / 96 = 15 at most; of 2 GB: 5; of 1 GB: none to spare, still one
        assert_eq!(workers(Pace::Full, 32, Some(4 * gb)), 15);
        assert_eq!(workers(Pace::Full, 32, Some(2 * gb)), 5);
        assert_eq!(workers(Pace::Full, 32, Some(gb)), 1);
        assert_eq!(workers(Pace::Full, 32, None), 4);
    }

    #[test]
    fn builds_no_longer_in_use_go() {
        let store = store_for("tidy");
        a_build(&store, "b-17");
        for old in ["b-3", "tmp-1-2"] {
            std::fs::create_dir_all(store.join(old).join("maps")).unwrap();
        }
        std::fs::create_dir_all(store.join("notes")).unwrap();
        tidy(&store, Some(&store.join("b-17")));
        assert!(store.join("b-17").join("layouts.json").exists() && store.join("notes").exists());
        assert!(!store.join("b-3").exists() && !store.join("tmp-1-2").exists());
        // not while a build is going on: its half-made folder is its own
        std::fs::create_dir_all(store.join("tmp-9-9")).unwrap();
        let (building, _) = claim(&store, Pace::Behind).ok().unwrap();
        tidy(&store, Some(&store.join("b-17")));
        assert!(store.join("tmp-9-9").exists());
        building.tell("done", json!({}));
        let _ = std::fs::remove_dir_all(&store);
    }

    /// The helper builds its maps itself only when it should, and ends to start again only for a new build of the
    /// game's files as they are, between runs, with aLogs there to start it.
    #[test]
    fn the_helper_builds_and_starts_again_only_when_it_should() {
        let store = store_for("watch");
        // a game whose files are these (no package manifest: its tables alone say which files a build is of)
        std::fs::write(store.join("pmdata.bin"), [7u8; 9]).unwrap();
        let game = Game { data: store.join("no-such-game"), tables: store.join("pmdata.bin") };
        let now = Instant::now();
        let after = |s: u64| now + Duration::from_secs(s);
        // no build was ever made: none until the player has been in Egg Heist and is out of it again; then one, once
        let mut w = Watch::new(store.clone(), Some(game.clone()), true, None, now);
        assert_eq!((w.look(false, true, now), w.look(false, true, after(3600))), (Wanted::Nothing, Wanted::Nothing));
        assert_eq!((w.look(true, true, after(3601)), w.look(true, true, after(4200))), (Wanted::Nothing, Wanted::Nothing), "a run is on");
        assert_eq!(w.look(false, true, after(4203)), Wanted::Build(game.clone()));
        assert_eq!((w.look(false, true, after(4206)), w.look(true, true, after(4209))), (Wanted::Nothing, Wanted::Nothing));
        // a build of other files of the game is there: brought up to date half a minute after the start, between runs
        let index = a_build(&store, "b-17");
        let mut w = Watch::new(store.clone(), Some(game.clone()), true, None, now);
        assert_eq!((w.look(false, true, after(3)), w.look(false, true, after(29)), w.look(true, true, after(31))), (Wanted::Nothing, Wanted::Nothing, Wanted::Nothing));
        assert_eq!(w.look(false, true, after(34)), Wanted::Build(game.clone()));
        // that build done (the index written anew, of the game's files as they are): the helper ends to start again
        // with it, but not while a run is on, and not on its own (nobody would start it again)
        let whole = |folder: &str| {
            let mut i = a_build(&store, folder);
            i["stamp"] = stamp(&game);
            // (written a moment later than the one before, as a build is)
            std::thread::sleep(Duration::from_millis(30));
            write_json(&store.join("current.json"), &i).unwrap();
        };
        whole("b-18");
        assert!(kept(&store, Some(&game)).is_some());
        assert_eq!(w.look(true, true, after(40)), Wanted::Nothing, "a run is on");
        assert_eq!(w.look(false, false, after(43)), Wanted::Nothing, "on its own");
        assert_eq!(w.look(false, true, after(46)), Wanted::StartAgain);
        // the helper that starts then has taken it: nothing to build, nothing to start again for
        let mut w = Watch::new(store.clone(), Some(game.clone()), false, Some(store.join("b-18")), now);
        assert_eq!((w.look(true, true, after(31)), w.look(false, true, after(3600))), (Wanted::Nothing, Wanted::Nothing));
        // ...until the Build maps button makes a new one
        whole("b-19");
        assert_eq!((w.look(true, true, after(3603)), w.look(false, true, after(3606))), (Wanted::Nothing, Wanted::StartAgain));
        // the button's build made while this helper still had its own to make: that one is dropped
        std::thread::sleep(Duration::from_millis(30));
        write_json(&store.join("current.json"), &index).unwrap();
        let mut w = Watch::new(store.clone(), Some(game.clone()), true, None, now);
        whole("b-20");
        assert_eq!(w.look(false, true, after(3)), Wanted::StartAgain);
        assert_eq!(w.look(false, true, after(31)), Wanted::StartAgain, "nothing left to build: it only waits to start again");
        // a new build that is not of the game's files as they are (the game was updated while it was made): the
        // helper that started again would not take it, so it does not end for it; it still builds its own
        std::thread::sleep(Duration::from_millis(30));
        write_json(&store.join("current.json"), &index).unwrap();
        let mut w = Watch::new(store.clone(), Some(game.clone()), true, None, now);
        std::thread::sleep(Duration::from_millis(30));
        let mut other = index.clone();
        other["made"] = json!(6);
        write_json(&store.join("current.json"), &other).unwrap();
        assert_eq!(w.look(false, true, after(3)), Wanted::Nothing);
        assert_eq!(w.look(false, true, after(31)), Wanted::Build(game.clone()));
        // The game brings its tables up to date as it starts, after the helper has started (the day of a game
        // update). Before the helper's build is due: the build waits until half a minute after they were written
        let rewrite = |n: usize| std::fs::write(store.join("pmdata.bin"), vec![7u8; n]).unwrap();
        let mut w = Watch::new(store.clone(), Some(game.clone()), true, None, now);
        assert_eq!(w.look(false, true, after(6)), Wanted::Nothing);
        rewrite(10);
        assert_eq!((w.look(false, true, after(20)), w.look(false, true, after(31)), w.look(false, true, after(49))), (Wanted::Nothing, Wanted::Nothing, Wanted::Nothing));
        assert_eq!(w.look(false, true, after(51)), Wanted::Build(game.clone()));
        // ...and while that build goes on: it is of the old tables by then, so another is made once it has ended
        let (building, _) = claim(&store, Pace::Behind).ok().expect("the store was free");
        rewrite(11);
        assert_eq!((w.look(false, true, after(60)), w.look(false, true, after(95))), (Wanted::Nothing, Wanted::Nothing), "one build at a time");
        building.tell("done", json!({}));
        assert_eq!(w.look(false, true, after(98)), Wanted::Build(game.clone()));
        assert_eq!(w.look(false, true, after(200)), Wanted::Nothing);
        // The helper took a build of the game's files as it started, and the game changes its tables after that:
        // the maps in use are the old tables', so every map is built again, and the helper starts again with them
        whole("b-22");
        let mut w = Watch::new(store.clone(), Some(game.clone()), false, Some(store.join("b-22")), now);
        assert_eq!((w.look(false, true, after(3)), w.look(false, true, after(600))), (Wanted::Nothing, Wanted::Nothing));
        rewrite(12);
        assert_eq!((w.look(false, true, after(603)), w.look(true, true, after(640))), (Wanted::Nothing, Wanted::Nothing), "half a minute on, and not in a run");
        assert_eq!(w.look(false, true, after(643)), Wanted::Build(game.clone()));
        whole("b-23");
        assert_eq!(w.look(false, true, after(700)), Wanted::StartAgain);
        // tables written anew that a build is there for already (the Build maps button's): nothing to build
        let mut w = Watch::new(store.clone(), Some(game.clone()), false, Some(store.join("b-23")), now);
        rewrite(13);
        whole("b-24");
        assert_eq!((w.look(false, true, after(3)), w.look(false, true, after(40))), (Wanted::StartAgain, Wanted::StartAgain));
        // no game found: nothing to build from, nothing to compare a build with
        let mut w = Watch::new(store.clone(), None, true, None, now);
        assert_eq!((w.look(true, true, after(31)), w.look(false, true, after(60))), (Wanted::Nothing, Wanted::Nothing));
        // with no build yet, the helper on its own builds after the first visit too, and never ends for it
        let _ = std::fs::remove_file(store.join("current.json"));
        let mut w = Watch::new(store.clone(), Some(game.clone()), true, None, now);
        assert_eq!((w.look(true, false, after(3)), w.look(false, false, after(6))), (Wanted::Nothing, Wanted::Build(game.clone())));
        whole("b-21");
        assert_eq!(w.look(false, false, after(60)), Wanted::Nothing);
        let _ = std::fs::remove_dir_all(&store);
    }

    /// The helper's layouts take a build in: the game's in place of the ones of the same scenes that came with it,
    /// the others added before the island; what the build could not make stays without a map only where no map came
    /// with the helper either.
    #[test]
    fn the_helpers_layouts_take_a_build_in() {
        let dir = store_for("take");
        let layout = |scene: i64, kind: &str, rooms: usize| json!({ "scene": scene, "layout": if kind == "island" { scene } else { scene - 20000 }, "kind": kind, "difficulties": if kind == "island" { json!([]) } else { json!(["Hard"]) },
            "image": format!("maps/{scene}.png"), "layers": [], "imageSize": [2048, 2048], "rooms": (0..rooms).map(|i| json!({ "id": i })).collect::<Vec<_>>(), "markers": [] });
        let (shipped, built) = (dir.join("shipped"), dir.join("b-9"));
        std::fs::create_dir_all(&shipped).unwrap();
        std::fs::create_dir_all(&built).unwrap();
        std::fs::write(shipped.join("layouts.json"), json!({ "gameDataVersion": "lua", "layouts": [layout(20031, "", 3), layout(20032, "", 4), layout(20064, "", 2), layout(3005, "island", 0)] }).to_string()).unwrap();
        std::fs::write(built.join("layouts.json"), json!({ "gameDataVersion": "4192295", "layouts": [layout(20031, "", 5), layout(20081, "", 6), layout(3005, "island", 0)] }).to_string()).unwrap();
        let mut db = crate::layout_db::LayoutDb::load(&shipped).unwrap();
        assert_eq!(db.from_game, None);
        let kept = Kept { root: built.clone(), version: "4192295".into(), unmapped: vec![(20063, "no map picture".into()), (20064, "no rooms".into())], unmapped_in: vec![(20063, vec!["Chaos".into()]), (20064, vec!["Chaos".into()])], ..Kept::default() };
        assert_eq!(db.take_from_game(&kept), Ok((2, 1)));
        assert_eq!(db.layouts.iter().map(|l| (l.scene, l.rooms.len(), l.root.is_some())).collect::<Vec<_>>(), vec![(20031, 5, true), (20032, 4, false), (20064, 2, false), (20081, 6, true), (3005, 0, true)]);
        assert!(db.layouts.last().unwrap().is_island() && db.floor_path(db.by_scene(20081).unwrap(), 0) == built.join("maps").join("20081.png") && db.floor_path(db.by_scene(20032).unwrap(), 0) == shipped.join("maps").join("20032.png"));
        assert_eq!((db.from_game.as_deref(), db.game_data_version.as_str()), (Some("4192295"), "4192295"));
        // 20064 has a map that came with the helper: only 20063 is without one
        assert_eq!((db.unmapped.clone(), db.unmapped_in.clone()), (vec![20063], vec![(20063, vec!["Chaos".to_string()])]));
        // a build whose layouts can't be read changes nothing
        std::fs::write(built.join("layouts.json"), "{").unwrap();
        let mut other = crate::layout_db::LayoutDb::load(&shipped).unwrap();
        assert!(other.take_from_game(&kept).is_err() && other.layouts.len() == 4 && other.from_game.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// By hand, with the game installed and two copies of its tables (`ALOGS_SANCTUM_TABLES`: an older build's,
    /// `ALOGS_SANCTUM_TABLES_NEW`: a newer one's, each a pmdata.bin with LuaScripts.xdf four folders up): the day of a
    /// game update as the helper lives it. It has a build of the old tables and takes it as it starts; the game then
    /// brings its tables up to date while the helper runs; half a minute on the helper builds every map again, starts
    /// again for that build, and it is the one of the new tables. Told: which Sanctums' layouts the two builds differ in.
    #[test]
    #[ignore]
    fn the_maps_follow_the_games_tables_as_the_helper_runs() {
        let (Ok(old), Ok(new)) = (std::env::var("ALOGS_SANCTUM_TABLES"), std::env::var("ALOGS_SANCTUM_TABLES_NEW")) else { return };
        let dir = store_for("follow");
        // the game's tables where the helper finds them: a copy that is written over, as the game does it
        let lua = dir.join("lua");
        let tables = lua.join("LuaScripts").join("Common").join("Data").join("pmdata.bin");
        std::fs::create_dir_all(tables.parent().unwrap()).unwrap();
        let put = |from: &str| {
            let from = Path::new(from);
            std::fs::copy(from, &tables).unwrap();
            std::fs::copy(from.ancestors().nth(4).unwrap().join("LuaScripts.xdf"), lua.join("LuaScripts.xdf")).unwrap();
        };
        put(&old);
        let game = Game { tables: tables.clone(), ..Game::for_tests() };
        let store = dir.join("game-maps");
        let (first, _) = build(&game, &store, Pace::Full).unwrap();
        assert_eq!(kept(&store, Some(&game)).as_ref(), Some(&first));
        let now = Instant::now();
        let after = |s: u64| now + Duration::from_secs(s);
        let mut w = Watch::new(store.clone(), Some(game.clone()), false, Some(first.root.clone()), now);
        assert_eq!((w.look(false, true, after(5)), w.look(false, true, after(3600))), (Wanted::Nothing, Wanted::Nothing));
        // the game brings its tables up to date
        put(&new);
        assert_eq!(kept(&store, Some(&game)), None, "the build is of the old tables");
        assert_eq!(w.look(false, true, after(3603)), Wanted::Nothing, "not at once: the game may still be writing them");
        assert_eq!(w.look(true, true, after(3640)), Wanted::Nothing, "not in a run");
        assert_eq!(w.look(false, true, after(3643)), Wanted::Build(game.clone()));
        let begun = Instant::now();
        let (second, _) = build(&game, &store, Pace::Full).unwrap();
        println!("{}", said(&second, begun.elapsed().as_secs_f64(), Pace::Full));
        assert_eq!(w.look(true, true, after(3700)), Wanted::Nothing, "not in a run");
        assert_eq!(w.look(false, true, after(3703)), Wanted::StartAgain);
        assert_eq!(kept(&store, Some(&game)).as_ref(), Some(&second), "the helper that starts again takes the new build");
        assert!(first.root.exists(), "the build the running helper reads from stays until it has started again");
        // what the two builds differ in
        let layouts = |k: &Kept| -> BTreeMap<i64, J> {
            let all: J = serde_json::from_str(&std::fs::read_to_string(k.root.join("layouts.json")).unwrap()).unwrap();
            all["layouts"].as_array().unwrap().iter().map(|l| (l["scene"].as_i64().unwrap(), l.clone())).collect()
        };
        let (was, is) = (layouts(&first), layouts(&second));
        let changed: Vec<i64> = is.iter().filter(|(scene, l)| was.get(*scene) != Some(*l)).map(|(scene, _)| *scene).collect();
        println!("{} maps before, {} after; the layouts of {} scenes differ: {changed:?}", was.len(), is.len(), changed.len());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// With the game installed (`ALOGS_SANCTUM_ASSETS` set, as for measure.rs): every map built from the game into a
    /// folder (`ALOGS_SANCTUM_BUILD_TO` keeps it there; else it goes again), at full pace unless `ALOGS_SANCTUM_BEHIND`
    /// is set. Every layout that comes with the helper, the island too, is built as layouts.json has it.
    #[test]
    #[ignore]
    fn every_map_is_built_from_the_game() {
        let Ok(assets) = std::env::var("ALOGS_SANCTUM_ASSETS") else { return };
        let keep = std::env::var("ALOGS_SANCTUM_BUILD_TO").ok().map(PathBuf::from);
        let store = keep.clone().unwrap_or_else(|| store_for("whole"));
        let game = Game::for_tests();
        let pace = if std::env::var("ALOGS_SANCTUM_BEHIND").is_ok() { Pace::Behind } else { Pace::Full };
        let begun = Instant::now();
        let (built, told) = build(&game, &store, pace).unwrap();
        println!("{}", said(&built, begun.elapsed().as_secs_f64(), pace));
        told.iter().for_each(|t| println!("  {t}"));
        assert_eq!(kept(&store, Some(&game)).as_ref(), Some(&built), "the build is the one in use, and of the game's files as they are");
        let shipped: J = serde_json::from_str(&std::fs::read_to_string(Path::new(&assets).join("layouts.json")).unwrap()).unwrap();
        let made: J = serde_json::from_str(&std::fs::read_to_string(built.root.join("layouts.json")).unwrap()).unwrap();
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
        let by_scene = |all: &J| -> BTreeMap<i64, J> { all["layouts"].as_array().unwrap().iter().map(|l| (l["scene"].as_i64().unwrap(), l.clone())).collect() };
        let (ours, theirs) = (by_scene(&made), by_scene(&shipped));
        let mut same = 0;
        for (scene, l) in &theirs {
            let Some(here) = ours.get(scene) else { println!("  scene {scene}: shipped, not built"); continue };
            let mut diffs = vec![];
            differ(here, l, "", &mut diffs);
            same += usize::from(diffs.is_empty());
            if !diffs.is_empty() {
                println!("  scene {scene}: {} differences, the first: {}", diffs.len(), diffs.iter().take(4).cloned().collect::<Vec<_>>().join(" | "));
            }
        }
        println!("{same} of {} shipped layouts come out as shipped; built besides: {:?}", theirs.len(), ours.keys().filter(|s| !theirs.contains_key(s)).collect::<Vec<_>>());
        // each picture is there, of the size its layout says
        for l in made["layouts"].as_array().unwrap() {
            for (i, p) in std::iter::once(&l["image"]).chain(l["layers"].as_array().unwrap()).enumerate() {
                let m = crate::vision::imread(&built.root.join(p.as_str().unwrap())).unwrap();
                assert!(m.c == 4 && (i > 0 || (m.w as i64, m.h as i64) == (l["imageSize"][0].as_i64().unwrap(), l["imageSize"][1].as_i64().unwrap())), "{p}: {} x {} x {}", m.w, m.h, m.c);
            }
        }
        assert_eq!(same, theirs.len());
        // the island at half size is the one the on-screen map would make of the picture itself
        let island = made["layouts"].as_array().unwrap().iter().find(|l| l["kind"] == "island").unwrap();
        let at = built.root.join(island["image"].as_str().unwrap());
        let (whole, half) = (crate::vision::imread(&at).unwrap(), crate::vision::imread(&half_path(&at)).unwrap());
        let wide = island["imageSize"][0].as_i64().unwrap();
        let shrunk = half_size(whole.w, whole.h, whole.data, wide);
        assert!((half.w, half.h, half.c) == (shrunk.w, shrunk.h, 4) && half.w as i64 == wide / 2 && half.data == shrunk.data, "{} x {}", half.w, half.h);
        // the helper's layouts take them in: every scene's map from the build
        let mut db = crate::layout_db::LayoutDb::load(Path::new(&assets)).unwrap();
        let before = db.layouts.len();
        let (replaced, added) = db.take_from_game(&built).unwrap();
        println!("taken into the helper's layouts: {replaced} in place of shipped ones, {added} more");
        assert_eq!((replaced, db.layouts.len()), (before, before + added));
        assert!(db.layouts.iter().all(|l| db.floor_path(l, 0).starts_with(&built.root)) && db.layouts.last().is_some_and(|l| l.is_island()));
        if keep.is_none() {
            let _ = std::fs::remove_dir_all(&store);
        }
    }
}
