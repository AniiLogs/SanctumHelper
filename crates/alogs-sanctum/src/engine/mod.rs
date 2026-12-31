//! The background engine: finds the game, reads the party screen, tracks the minimap, works out the layout and lines
//! the layout map up while the overlay key is down; what to draw goes out as `OverlayFrame`s. Port of `Engine.cs`
//! (Dev switches at their defaults). Two threads: the main loop owns the run's state (`Core`); the heading loop
//! (heading.rs) reads the facing 30 times a second and hands each HUD-corner copy to the main loop (`Shared`).

pub mod baked_gi;
pub mod grab;
pub mod guess;
pub mod heading;
pub mod map;
pub mod named;
pub mod places;
pub mod portal_path;
pub mod run;
pub mod track;

use crate::capture::{GameWindow, Rect};
use crate::cv::{Mat, MatF};
use crate::detectors::DifficultyDetector;
use crate::features::{ArtFeatureCache, MapMatcher};
pub use crate::game_log::Place;
use crate::game_log::{GameLog, Tells};
use crate::input::{Gamepad, KeyHook};
use crate::lang;
use crate::layout_db::{Layout, LayoutDb};
use crate::ocr::OcrService;
use crate::settings::Settings;
use crate::vision::{self, DoorLocator, FloorRefiner, IslandTracker, MapArtCache, MapPose, MinimapTracker, P2};
use heading::HeadingOut;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const GAME_LOG_SOURCE: &str = "game log";

/// What the overlay should draw right now.
#[derive(Clone, Debug, Default)]
pub struct OverlayFrame {
    /// The game's client area (screen px).
    pub client: Rect,
    pub visible: bool,
    /// The layout's number.
    pub layout: Option<i64>,
    pub pose: Option<MapPose>,
    pub player: Option<P2>,
    pub player_fresh: bool,
    pub difficulty: Option<String>,
    pub status: String,
    pub mini: bool,
    pub floor: usize,
    pub heading: Option<f64>,
    pub big: bool,
    pub velocity: Option<P2>,
    pub stamp: Option<Instant>,
    pub camera: Option<f64>,
}

type FrameFn = Box<dyn Fn(OverlayFrame) + Send + Sync>;
type NotifyFn = Box<dyn Fn(&str, Option<&str>) + Send + Sync>;
type PlainFn = Box<dyn Fn() + Send + Sync>;

/// What both threads (and the hook thread) share.
pub struct Shared {
    pub running: AtomicBool,
    pub settings: Arc<RwLock<Settings>>,
    window: Mutex<(bool, bool, Rect, usize)>,
    pub in_run: AtomicBool,
    pub key_showing: AtomicBool,
    pub mini_showing: AtomicBool,
    pub heading_paused: AtomicBool,
    pub heading_reads: AtomicI64,
    pub toggled: AtomicBool,
    pub in_egg_heist: AtomicBool,
    pub magnifier_said: AtomicBool,
    /// The party-screen hint to turn on the game's Baked Global Illumination is up (baked_gi.rs).
    pub gi_hint: AtomicBool,
    pub heading: Mutex<HeadingOut>,
    corner: Mutex<Corner>,
    corner_ready: Condvar,
    on_frame: Mutex<Vec<FrameFn>>,
    on_status: Mutex<Vec<PlainFn>>,
    on_notify: Mutex<Vec<NotifyFn>>,
    on_capture_fallback: Mutex<Vec<PlainFn>>,
    on_language: Mutex<Vec<PlainFn>>,
}

#[derive(Default)]
struct Corner {
    pic: Option<Mat>,
    at: Option<Instant>,
}

/// A corner copy counts as fresh this long: the heading loop copies one every 33 ms, so two periods and a little.
/// A copy that came a turn late is still used, not copied a second time here.
/// A thread of long work (a round of choosing the layout, a whole-map search, maps read ahead) steps behind the
/// program's other threads: two steps under the program's own priority, which aLogs sets (General › Priority, below
/// normal unless the player chose otherwise). With Priority on High the program runs above the game; these threads
/// then run level with the game and never above it. They are the only work here that takes several processors for
/// tenths of a second at a time. Called by the thread itself as it starts; what it works out is the same.
pub(crate) fn steps_behind() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST};
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
    }
}

/// `work` done by this thread stepped behind the program's others (`steps_behind`), the thread then back where it
/// was: for long work on a thread that has other work after it.
pub(crate) fn behind<T>(work: impl FnOnce() -> T) -> T {
    #[cfg(windows)]
    let was = unsafe { windows_sys::Win32::System::Threading::GetThreadPriority(windows_sys::Win32::System::Threading::GetCurrentThread()) };
    steps_behind();
    let out = work();
    #[cfg(windows)]
    unsafe {
        // (0x7FFFFFFF: Windows could not say what it was; then normal, as a thread starts)
        windows_sys::Win32::System::Threading::SetThreadPriority(windows_sys::Win32::System::Threading::GetCurrentThread(), if was == 0x7FFF_FFFF { 0 } else { was });
    }
    out
}

const CORNER_FRESH: Duration = Duration::from_millis(2 * heading::PERIOD_MS + 14);

/// A position fix on every second corner copy while the map follows the player: 15 a second, the pace they had
/// until 7 Dec 2026, when they ran back to back, one per new corner copy (14 to 17 a second at about 60 ms each on a
/// player's 4K PC). The tracker's filter corrects by a fixed share per fix (vision.rs), so the pace is how soon the
/// marker settles.
pub const FIX_MS: u64 = 2 * heading::PERIOD_MS;
/// A fix may start this long after the last one began; the next corner copy to land then starts it, so it reads a
/// picture that has just been copied. At 30 copies a second that is every second copy (the first lands 31-35 ms
/// after the fix began, the second 62-70 ms).
const FIX_ARMED_MS: u64 = FIX_MS - 20;
/// With no corner copy landing, a fix starts this long after it could have.
const FIX_WAIT_MS: u64 = 40;
/// With the overlay key held: a look at the game and a frame for the map 30 times a second (16 ms until 7 Dec 2026;
/// the map is drawn 30 times a second, and each look asks the app for a picture).
const SHOWN_MS: u64 = 33;

/// Whether a position fix starts now. `armed`: from when it may (None: nothing was fixed yet); `corner_at`: when the
/// heading loop's latest corner copy was begun.
fn fix_due(now: Instant, armed: Option<Instant>, corner_at: Option<Instant>) -> bool {
    let Some(armed) = armed else { return true };
    now >= armed && (corner_at.is_some_and(|c| c >= armed) || now >= armed + Duration::from_millis(FIX_WAIT_MS))
}

/// For the perf line: the heading loop's corner reads and the map window's redraws since the last line (each on a
/// thread of its own, so they are counted here and not in Core).
pub static CORNER_PERF: Mutex<PerfStat> = Mutex::new(PerfStat::new());
pub static REDRAW_PERF: Mutex<PerfStat> = Mutex::new(PerfStat::new());

impl Shared {
    fn new(settings: Arc<RwLock<Settings>>) -> Shared {
        Shared {
            running: AtomicBool::new(false),
            settings,
            window: Mutex::new((false, false, (0, 0, 0, 0), 0)),
            in_run: AtomicBool::new(false),
            key_showing: AtomicBool::new(false),
            mini_showing: AtomicBool::new(false),
            heading_paused: AtomicBool::new(false),
            heading_reads: AtomicI64::new(0),
            toggled: AtomicBool::new(false),
            in_egg_heist: AtomicBool::new(false),
            magnifier_said: AtomicBool::new(false),
            gi_hint: AtomicBool::new(false),
            heading: Mutex::new(HeadingOut::default()),
            corner: Mutex::new(Corner::default()),
            corner_ready: Condvar::new(),
            on_frame: Mutex::new(vec![]),
            on_status: Mutex::new(vec![]),
            on_notify: Mutex::new(vec![]),
            on_capture_fallback: Mutex::new(vec![]),
            on_language: Mutex::new(vec![]),
        }
    }

    #[cfg(test)]
    fn for_test() -> Shared {
        Shared::new(Arc::new(RwLock::new(Settings::default())))
    }

    /// (found, in front, client, handle).
    pub fn window(&self) -> (bool, bool, Rect, usize) {
        *self.window.lock().unwrap()
    }

    pub fn put_corner(&self, m: Mat, at: Instant) {
        let mut c = self.corner.lock().unwrap();
        c.pic = Some(m);
        c.at = Some(at);
        self.corner_ready.notify_all();
    }

    /// A copy of the heading loop's latest corner grab when it is fresh and of this size.
    pub fn take_corner(&self, corner: Rect, copied_at: &mut Instant) -> Option<Mat> {
        let c = self.corner.lock().unwrap();
        let at = c.at?;
        let pic = c.pic.as_ref()?;
        if at.elapsed() > CORNER_FRESH || pic.w != corner.2 as usize || pic.h != corner.3 as usize {
            return None;
        }
        *copied_at = at;
        Some(pic.clone())
    }

    /// When the heading loop's latest corner copy was begun.
    pub fn corner_at(&self) -> Option<Instant> {
        self.corner.lock().unwrap().at
    }

    fn wait_corner(&self, ms: u64) {
        let c = self.corner.lock().unwrap();
        let _ = self.corner_ready.wait_timeout(c, Duration::from_millis(ms.clamp(1, 15)));
    }

    /// Waits up to `ms` for a corner copy begun at or after `since` to land (the whole `ms` when none does).
    fn wait_corner_since(&self, since: Instant, ms: u64) {
        let until = Instant::now() + Duration::from_millis(ms.max(1));
        let mut c = self.corner.lock().unwrap();
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() || c.at.is_some_and(|t| t >= since) {
                return;
            }
            c = self.corner_ready.wait_timeout(c, left).unwrap().0;
        }
    }

    /// Every overlay frame goes out here: nothing is shown outside Egg Heist.
    pub fn emit(&self, mut f: OverlayFrame) {
        if f.visible && !self.in_egg_heist.load(Ordering::SeqCst) {
            f.visible = false;
        }
        for cb in self.on_frame.lock().unwrap().iter() {
            cb(f.clone());
        }
    }

    pub fn emit_status(&self) {
        for cb in self.on_status.lock().unwrap().iter() {
            cb();
        }
    }

    pub fn notify(&self, text: &str, difficulty: Option<&str>) {
        for cb in self.on_notify.lock().unwrap().iter() {
            cb(text, difficulty);
        }
    }

    pub fn emit_capture_fallback(&self) {
        for cb in self.on_capture_fallback.lock().unwrap().iter() {
            cb();
        }
    }

    fn emit_language(&self) {
        for cb in self.on_language.lock().unwrap().iter() {
            cb();
        }
    }
}

/// Count and average / max duration of something since the last report.
#[derive(Default)]
pub struct PerfStat {
    n: u64,
    total: Duration,
    max: Duration,
}

impl PerfStat {
    pub const fn new() -> PerfStat {
        PerfStat { n: 0, total: Duration::ZERO, max: Duration::ZERO }
    }

    pub fn add(&mut self, d: Duration) {
        self.n += 1;
        self.total += d;
        self.max = self.max.max(d);
    }

    pub fn report(&mut self) -> String {
        let r = if self.n == 0 {
            "-".to_string()
        } else {
            format!("{:.1}/s avg {:.1} max {:.0} ms", self.n as f64 / 10.0, self.total.as_secs_f64() * 1000.0 / self.n as f64, self.max.as_secs_f64() * 1000.0)
        };
        *self = PerfStat::default();
        r
    }
}

/// What the status display reads (tray tooltip, settings window).
#[derive(Clone, Debug, Default)]
pub struct Status {
    pub game_found: bool,
    pub client: Rect,
    pub detected_difficulty: Option<String>,
    pub layout: Option<i64>,
    pub layout_source: String,
    pub last_match_info: String,
    pub last_ocr_text: String,
    pub ocr_language: String,
    pub ocr_missing_language: Option<String>,
    pub minimap_score: f64,
    pub minimap_info: String,
    pub identifying_layout: bool,
    pub game_log_place: Option<Place>,
    pub in_run: bool,
    pub using_window_capture: bool,
}

/// The main loop's state.
pub struct Core {
    pub sh: Arc<Shared>,
    pub db: Arc<LayoutDb>,
    hook: Arc<KeyHook>,
    pub ocr: OcrService,
    pub difficulty: DifficultyDetector,
    pub arts: Arc<MapArtCache>,
    features: Arc<ArtFeatureCache>,
    pub matcher: MapMatcher,
    pub doors: DoorLocator,
    pub island_tracker: Arc<Mutex<IslandTracker>>,
    pub refiner: FloorRefiner,
    pub minimap: MinimapTracker,
    pub game: GameWindow,
    pub game_log: GameLog,
    pad: Gamepad,
    pub grabber: grab::Grabber,
    reset_requested: bool,
    game_gone_since: Option<Instant>,
    /// The game was in front at the last look: leaving the front hides every map at once (`hide_all`).
    was_in_front: bool,
    debug_cleared: bool,
    toggle_mode_was: bool,
    pad_polled: bool,
    pad_was_down: bool,
    pub game_found: bool,
    pub current_layout: Option<Layout>,
    pub layout_source: String,
    pub last_match_info: String,
    pub detected_difficulty: Option<String>,
    pub difficulty_doubted: bool,
    pub player: Option<P2>,
    pub player_time: Option<Instant>,
    pub last_pose: Option<MapPose>,
    pub last_pose_time: Option<Instant>,
    pub minimap_time: Option<Instant>,
    pub outside_streak: i32,
    pub inside_streak: i32,
    pub on_island: bool,
    /// With only the minimap to tell: a fix for the other place changes `on_island` once it has won a while.
    pub place_vote: crate::place_vote::PlaceVote,
    pub island_player: Option<P2>,
    pub island_time: Option<Instant>,
    /// When the island place was last one the minimap itself pinned (or a portal icon, an arrival spot, the full
    /// map's arrow): not one carried on by the minimap's scroll.
    pub island_sure: Option<Instant>,
    /// Since when looks at the minimap have come to no place (in the Sanctum, on the island): None while pinned.
    pub unpinned_since: Option<Instant>,
    /// The places looks pinned in the last moments, as the on-screen map drew them (map.rs carried_near): where and
    /// when (seconds from `pins_from`), and the layout they are on.
    /// Why the on-screen map is not up, as last written to the log (None: it is up); map.rs mini_why.
    pub mini_said: Option<String>,
    /// How many timing lines in a row had nothing to say (the log gets one in thirty of those).
    pub perf_quiet: u32,
    pub pins: Vec<(P2, f64)>,
    pub pins_on: Option<i64>,
    pub pins_from: Instant,
    pub island_unpinned_since: Option<Instant>,
    /// The Sanctum just became known and no look has pinned a place in it yet: where the player is expected (the door
    /// gone in by, or where the minimap had them as it told the layout), and since when the map is up on that.
    pub expected: Option<P2>,
    pub expected_shown: Option<Instant>,
    /// The island door of this entry into a Sanctum is known (track.rs remember_entry_door).
    pub entry_fresh: bool,
    /// For the helper's log: when the game's log last said the player went into a Sanctum, when the game's screen came
    /// back after that, when the layout became known, and whether the map coming up has been written down.
    pub sanctum_entered: Option<Instant>,
    pub sanctum_screen: Option<Instant>,
    pub layout_known_at: Option<Instant>,
    pub map_up_said: bool,
    pub sanctum_ok_time: Option<Instant>,
    pub island_pose: Option<MapPose>,
    pub last_island_search: Option<Instant>,
    /// The last Sanctum check made on the island (track.rs, place_vote.rs sanctum_check).
    pub last_sanctum_check: Option<Instant>,
    pub island_probation: i32,
    pub island_arrival: Option<String>,
    pub island_arrival_tries: i32,
    pub island_spawn: Option<P2>,
    pub island_door: Option<P2>,
    pub island_door_kind: Option<String>,
    pub island_search: Option<JoinHandle<Option<P2>>>,
    /// The island's art ready for the paths search (island_paths.rs): made by the first search of a run, let go with
    /// the run's maps.
    pub island_paths: Arc<std::sync::OnceLock<crate::island_paths::IslandPaths>>,
    /// A paths search under way (started while the colour match is weak), and when the last one began.
    pub paths_search: Option<JoinHandle<Option<crate::island_paths::Found>>>,
    pub last_paths_search: Option<Instant>,
    /// When the paths last said clearly where on the island the player is.
    pub paths_fix_at: Option<Instant>,
    /// The game left the front: the island tracker forgets its last whole-island search before the next one.
    pub forget_island_searches: bool,
    pub island_search_run: Option<String>,
    /// The island's art being made ready ahead of the first look at its minimap (track.rs `prepare_island`).
    pub island_ready: Option<JoinHandle<()>>,
    pub portal_icon: Option<Option<Mat>>,
    /// The blue door the paths last said a portal icon is (portal_path.rs), and when; when they were last compared.
    pub portal_door: Option<(P2, Instant)>,
    pub portal_paths_at: Option<Instant>,
    pub last_landmark: P2,
    pub last_landmark_at: Option<Instant>,
    pub odo_prev: Option<MatF>,
    /// The last minimap_step saw the minimap stand still (nothing to measure, nothing changed): the player stands.
    pub odo_still: bool,
    pub last_slow_tick: Option<Instant>,
    pub hud_visible: bool,
    pub hud_last_seen: Option<Instant>,
    pub hud_template: Option<Option<Mat>>,
    pub last_map_page_look: Option<Instant>,
    pub last_minimap_log: Option<Instant>,
    pub misfit_since: Option<Instant>,
    pub nowhere_since: Option<Instant>,
    /// The layout taken by the minimap being told wrong (guess.rs), the last look that counted, and the layouts
    /// disproven in this run, with when.
    pub disproof: guess::Disproof,
    pub disproof_at: Option<Instant>,
    pub disproven: Vec<(i64, Instant)>,
    /// The player was told once that the game has a Sanctum these maps lack.
    pub unmapped_told: bool,
    pub guesses: guess::Guesses,
    pub guess_task: Option<()>,
    /// When the candidates' maps are loaded, unless the log names the Sanctum first (named.rs).
    pub preload_due: Option<Instant>,
    /// Tells a load of candidates under way which layout became known.
    pub preload_known: Option<Arc<AtomicI64>>,
    /// The game's Player.log as given at the start (None: where the game keeps it), for finding the installed game.
    pub player_log: Option<std::path::PathBuf>,
    /// Which Sanctums each of the game's level bundles holds (named.rs `layout_from_bundle`): read from the installed
    /// game once a visit to a Sanctum, in the background.
    pub levels: Option<crate::game_layouts::Levels>,
    pub levels_read: Option<(i64, JoinHandle<Result<crate::game_layouts::Levels, String>>)>,
    pub levels_visit: i64,
    pub levels_said: String,
    /// The Sanctum scenes of the bundle the game's log named for this visit: (the visit, the scenes).
    pub bundle_scenes: Option<(i64, Vec<i64>)>,
    /// A layout taken with the bundle's help did not match the minimap: for the rest of that visit the bundle says
    /// nothing.
    pub bundle_doubted: Option<i64>,
    /// A scene the log named that no layout has: said once.
    pub unknown_scene: Option<i64>,
    /// A line naming a Sanctum scene in a wording not read: said once.
    pub unread_mention: Option<String>,
    pub timer_template: Option<Option<Mat>>,
    pub red_timer: Option<Option<(Mat, Mat)>>,
    pub last_run_seen: Option<Instant>,
    pub last_no_run_check: Instant,
    pub last_timer_score: f64,
    pub last_timer_seen: bool,
    pub challenge_area: Option<String>,
    /// The names of the game's level bundles being read, and for which of the game's starts (`read_bundles`).
    pub bundles_read: Option<JoinHandle<Result<crate::game_layouts::Levels, String>>>,
    pub bundles_for: Option<u64>,
    pub blind_said: Option<u64>,
    /// Without a game log: what the screen has said of the place with the run timer now on it.
    pub screen_place: run::ScreenPlace,
    pub screen_arrow: Option<vision::HeadingDetector>,
    pub challenge_area_at: Instant,
    pub next_challenge_read: Instant,
    pub party_seen: Option<Instant>,
    /// The game's Baked Global Illumination as its saved settings last said (None: not readable), and when read.
    pub gi_registry: Option<bool>,
    pub gi_registry_at: Option<Instant>,
    /// The registry said off while the log had light-probe lines: written to the helper's log once.
    pub gi_disagree_said: bool,
    pub held_since: Option<Instant>,
    pub last_match_log: Option<Instant>,
    pub last_wide_search: Option<Instant>,
    /// From when the next position fix may start while the map follows the player (fix_due).
    pub fix_armed: Option<Instant>,
    pub fit: Option<MapPose>,
    pub fit_o: Option<P2>,
    pub fit_b: Option<P2>,
    pub prev_door_o: Option<P2>,
    pub fit_at: Option<Instant>,
    pub prev_gray: Option<MatF>,
    pub prev_gray_pose: Option<MapPose>,
    pub last_debug_save: Option<Instant>,
    /// `record_minimap`: when it began and where the pictures go, and how many so far.
    pub recorder: Option<(Instant, std::sync::mpsc::Sender<(u128, Mat)>)>,
    pub recorded: usize,
    pub perf_track: PerfStat,
    pub perf_locate: PerfStat,
    pub perf_ocr: PerfStat,
}

fn utc_now_text() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Micros, true)
}

/// Minutes since a time saved as text (C#'s DateTime round-trip), or None when it can't be read.
fn minutes_since(text: &str) -> Option<f64> {
    let t = chrono::DateTime::parse_from_rfc3339(text).ok()?;
    Some((chrono::Utc::now() - t.with_timezone(&chrono::Utc)).num_seconds() as f64 / 60.0)
}

impl Core {
    pub fn settings(&self) -> RwLockReadGuard<'_, Settings> {
        self.sh.settings.read().unwrap()
    }

    pub fn settings_mut(&self) -> RwLockWriteGuard<'_, Settings> {
        self.sh.settings.write().unwrap()
    }

    pub fn island_tracker(&self) -> MutexGuard<'_, IslandTracker> {
        self.island_tracker.lock().unwrap()
    }

    /// A whole-island search may hold the tracker for a second: not waited for here.
    pub fn island_tracker_tracking(&self) -> bool {
        self.island_tracker.try_lock().is_ok_and(|t| t.tracking())
    }

    pub fn emit(&self, f: OverlayFrame) {
        self.sh.emit(f);
    }

    /// The layout to show: the one picked by hand, else the run's.
    pub fn shown_layout(&self) -> Option<Layout> {
        let forced = self.settings().forced_layout;
        if forced != 0 { self.db.by_number(forced).cloned() } else { self.current_layout.clone() }
    }

    /// Whether the game's log says this is an Egg Heist. None: it can't be read at all (switched off, no file, nothing
    /// of the game's scenes in it), so the screen has to decide, and it is asked for more than the run timer
    /// (`screen_says_egg_heist`): a Pathfinder Challenge has the same one.
    pub fn log_says(&self) -> Option<bool> {
        if !self.settings().use_game_log || !self.game_log.available {
            return None;
        }
        match self.game_log.tells() {
            Tells::Areas => Some(matches!(self.game_log.place, Place::Island | Place::Sanctum)),
            // The log is there, but its wording is not the one known: no map rather than a wrong one, unless the player
            // picked the layout by hand.
            Tells::Blind => (self.settings().forced_layout == 0).then_some(false),
            Tells::Nothing => None,
        }
    }

    /// Is this an Egg Heist area, or can it be one? What the game's log says; without a log the screen decides, once
    /// it is looked at.
    pub fn in_egg_heist(&self) -> bool {
        self.log_says().unwrap_or(true)
    }

    /// The installed game's level bundles by name, read behind at the start and each time the game begins a new log
    /// (it may have been updated in between): by them the log tells an island from any other place.
    fn read_bundles(&mut self) {
        if self.bundles_for != Some(self.game_log.restarts) && self.bundles_read.is_none() {
            self.bundles_for = Some(self.game_log.restarts);
            let log = self.player_log.clone();
            self.bundles_read = Some(std::thread::spawn(move || crate::game_layouts::Levels::read(log.as_deref())));
        }
        if self.bundles_read.as_ref().is_some_and(JoinHandle::is_finished) {
            match self.bundles_read.take().unwrap().join().unwrap_or_else(|_| Err("reading it failed".into())).and_then(|l| l.places().ok_or("the island's level is not in it".into())) {
                Ok(b) => self.game_log.set_bundles(b),
                Err(e) => crate::log::write(&format!("game files: the island's level bundle is not known ({e}): going by the name it had before")),
            }
        }
    }

    /// In a run: the run timer was seen in the last 15 s (it dips over bright grass on the island).
    pub fn in_run(&self) -> bool {
        self.in_egg_heist() && self.last_run_seen.is_some_and(|t| t.elapsed() < Duration::from_secs(15))
    }

    /// Where the game's log says the player is (Unknown without it, or while it can't tell).
    pub fn game_log_place(&self) -> Place {
        if self.settings().use_game_log && self.game_log.available && self.game_log.tells() == Tells::Areas { self.game_log.place } else { Place::Unknown }
    }

    pub fn effective_difficulty(&self) -> Option<String> {
        let d = self.settings().difficulty.clone();
        if d == "Auto" { self.detected_difficulty.clone() } else { Some(d) }
    }

    pub fn all_candidates(&self) -> Vec<Layout> {
        let forced = self.settings().forced_layout;
        if forced != 0
            && let Some(l) = self.db.by_number(forced)
        {
            return vec![l.clone()];
        }
        if self.layout_source == GAME_LOG_SOURCE
            && let Some(l) = &self.current_layout
        {
            return vec![l.clone()];
        }
        self.difficulty_candidates()
    }

    pub fn candidates(&self) -> Vec<Layout> {
        let forced = self.settings().forced_layout;
        if forced != 0
            && let Some(l) = self.db.by_number(forced)
        {
            return vec![l.clone()];
        }
        if let Some(l) = &self.current_layout {
            return vec![l.clone()];
        }
        self.difficulty_candidates()
    }

    fn difficulty_candidates(&self) -> Vec<Layout> {
        let c: Vec<Layout> = self.db.candidates(self.effective_difficulty().as_deref()).into_iter().cloned().collect();
        if c.is_empty() { self.db.candidates(None).into_iter().cloned().collect() } else { c }
    }

    /// Lets go of every layout's maps but the ones kept.
    pub fn release_maps(&mut self, keep: impl Fn(i64) -> bool + Copy) {
        self.arts.trim(keep);
        self.refiner.trim(keep);
        self.minimap.release(keep);
        self.features.trim(keep);
    }

    /// Forget the current run's layout (new run, or a wrong lock).
    pub fn reset_run(&mut self) {
        self.reset_requested = true;
    }

    pub fn grab(&mut self, sub: Rect, still: bool) -> Mat {
        let recordable = self.settings().recordable_overlay;
        let sh = self.sh.clone();
        self.grabber.grab(&sh, sub, still, recordable)
    }

    fn prepare_features(&self, l: &Layout) {
        let (f, l) = (self.features.clone(), l.clone());
        std::thread::spawn(move || {
            steps_behind();
            f.prepare([&l])
        });
    }

    pub fn lock_layout(&mut self, l: &Layout, source: &str) {
        if self.current_layout.as_ref().is_some_and(|c| c.number == l.number) {
            return;
        }
        if self.current_layout.is_some() {
            // a different layout = a new run: forget everything tied to the old one
            self.last_pose = None;
            self.player = None;
            self.minimap.reset();
            self.prev_gray = None;
            self.prev_gray_pose = None;
        }
        self.current_layout = Some(l.clone());
        self.layout_source = source.to_string();
        self.layout_known_at = Some(Instant::now());
        (self.expected, self.expected_shown) = (None, None);
        self.disproof.clear();
        (self.misfit_since, self.nowhere_since) = (None, None);
        self.end_preload(Some(l.number));
        // the layout says the difficulty when it belongs to just one: corrects a stale reading
        if self.settings().difficulty == "Auto" && l.difficulties.len() == 1 && Some(&l.difficulties[0]) != self.detected_difficulty.as_ref() {
            let d = l.difficulties[0].clone();
            crate::log::write(&format!("difficulty: {d} (from {}; was {})", l.title(), self.detected_difficulty.as_deref().unwrap_or("unknown")));
            self.detected_difficulty = Some(d.clone());
            self.sh.notify(&lang::f("{0} Mode chosen.", &[&lang::difficulty(Some(&d))]), Some(&d));
        }
        {
            let run_id = self.game_log.run_id().map(str::to_string);
            let mut s = self.settings_mut();
            s.run_layout = l.number;
            s.run_layout_time = utc_now_text();
            s.run_id = run_id;
            s.save();
        }
        crate::log::write(&format!("layout locked: {} via {source}", l.number));
        let n = l.number;
        self.release_maps(move |k| k == n);
        self.prepare_features(l);
        self.sh.notify(&lang::f("Sanctum found #{0}", &[&l.number]), None);
        self.sh.emit_status();
    }

    fn do_reset(&mut self) {
        self.reset_requested = false;
        self.disproven.clear();
        self.disproof.clear();
        self.sh.toggled.store(false, Ordering::SeqCst); // a new run starts with the overlay off in toggle mode
        self.current_layout = None;
        (self.expected, self.expected_shown) = (None, None);
        self.last_pose = None;
        self.player = None;
        self.minimap.reset();
        self.on_island = false;
        self.island_player = None;
        self.place_vote.clear();
        self.island_pose = None;
        // the run's boat landing and the door gone in by belong to the run that's over
        self.island_spawn = None;
        self.island_door = None;
        self.island_door_kind = None;
        places::RunPlaces::forget();
        // The island's art is the same for every run: it stays while the game's log has the player on the island (a
        // new run begins there, and letting it go here had it read again at once).
        let island = Some(self.game_log_place()).filter(|p| *p == Place::Island).and(self.db.island().map(|l| l.number));
        {
            let mut t = self.island_tracker();
            t.reset();
            if island.is_none() {
                t.release();
            }
        }
        self.clear_guesses();
        self.end_preload(None);
        self.release_maps(move |n| Some(n) == island);
        {
            let mut s = self.settings_mut();
            s.run_layout = 0;
            s.save();
        }
        self.sh.emit_status();
    }

    fn status(&self) -> Status {
        Status {
            game_found: self.game_found,
            client: self.game.client,
            detected_difficulty: self.detected_difficulty.clone(),
            layout: self.current_layout.as_ref().map(|l| l.number),
            layout_source: self.layout_source.clone(),
            last_match_info: self.last_match_info.clone(),
            last_ocr_text: self.difficulty.last_text.clone(),
            ocr_language: self.ocr.language.clone(),
            ocr_missing_language: self.ocr.missing_language.clone(),
            minimap_score: self.minimap.last_score,
            minimap_info: self.minimap.last_info.clone(),
            identifying_layout: self.identifying_layout(),
            game_log_place: Some(self.game_log_place()),
            in_run: self.in_run(),
            using_window_capture: self.settings().recordable_overlay && !self.grabber.print_window_failed,
        }
    }

    fn update_window_share(&self) {
        *self.sh.window.lock().unwrap() = (self.game_found, self.game.is_foreground(), self.game.client, self.game.handle);
        self.sh.in_egg_heist.store(self.in_egg_heist(), Ordering::SeqCst);
    }

    /// The main loop. `status`: refreshed for the display after every tick.
    fn run_loop(mut self, status: Arc<Mutex<Status>>, commands: Arc<Mutex<Vec<Command>>>) {
        let t0 = Instant::now();
        let ms = || t0.elapsed().as_millis() as u64;
        let (mut next_window, mut next_ocr, mut next_minimap, mut next_game_log, mut next_lang_check, mut next_perf_log) = (0u64, 0u64, 0u64, 0u64, 5000u64, 10000u64);
        let mut was_showing = false;
        while self.sh.running.load(Ordering::SeqCst) {
            let now = ms();
            for c in std::mem::take(&mut *commands.lock().unwrap()) {
                match c {
                    Command::ResetRun => self.reset_run(),
                    Command::GameLanguageChanged => {
                        let o = OcrService::new(lang::ocr_tag(&lang::game_code()));
                        crate::log::write(&format!(
                            "game language {}, OCR {}{}",
                            lang::game_code(),
                            o.language,
                            o.missing_language.as_ref().map_or(String::new(), |m| format!(" ({m} not installed)"))
                        ));
                        self.difficulty = DifficultyDetector::default();
                        self.ocr = o;
                    }
                }
            }
            if self.reset_requested {
                self.do_reset();
            }
            self.tick(now, &ms, &mut was_showing, &mut next_window, &mut next_ocr, &mut next_minimap, &mut next_game_log, &mut next_lang_check, &mut next_perf_log);
            *status.lock().unwrap() = self.status();
        }
    }

    /// A position fix starts now (fix_due); the next may start FIX_ARMED_MS from here.
    fn fix_starts(&mut self) -> bool {
        let now = Instant::now();
        if !fix_due(now, self.fix_armed, self.sh.corner_at()) {
            return false;
        }
        self.fix_armed = Some(now + Duration::from_millis(FIX_ARMED_MS));
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn tick(
        &mut self,
        now: u64,
        ms: &dyn Fn() -> u64,
        was_showing: &mut bool,
        next_window: &mut u64,
        next_ocr: &mut u64,
        next_minimap: &mut u64,
        next_game_log: &mut u64,
        next_lang_check: &mut u64,
        next_perf_log: &mut u64,
    ) {
        let sleep = |m: u64| std::thread::sleep(Duration::from_millis(m));
        let s = self.settings().clone();
        // pictures for a problem report are kept while the helper's own switch or aLogs' Diagnostic mode is on
        // (diagnostics.rs); both off: the ones kept go
        crate::diagnostics::set_own(s.save_debug_frames);
        if crate::diagnostics::on() {
            self.debug_cleared = false;
        } else if !self.debug_cleared {
            self.debug_cleared = true;
            for dir in [crate::settings::dir().join("debug"), crate::proof::dir()] {
                if dir.exists() {
                    std::thread::spawn(move || match std::fs::remove_dir_all(&dir) {
                        Ok(()) => crate::log::write("diagnostic pictures off: removed the kept ones"),
                        Err(e) => crate::log::write(&format!("diagnostic pictures: {e}")),
                    });
                }
            }
        }
        self.hook.poll();
        if s.toggle_mode != self.toggle_mode_was {
            self.toggle_mode_was = s.toggle_mode;
            self.sh.toggled.store(false, Ordering::SeqCst);
        }
        // the controller button works like the overlay key; read only with the game in front and in Egg Heist
        let mut pad_down = false;
        let pad_live = s.hold_button != 0 && self.game.is_foreground() && self.in_egg_heist();
        if pad_live {
            self.pad.poll();
            pad_down = self.pad.is_down(s.hold_button as i32);
            if pad_down && !self.pad_was_down && self.pad_polled && s.toggle_mode {
                self.sh.toggled.fetch_xor(true, Ordering::SeqCst);
            }
        }
        self.pad_was_down = pad_down;
        self.pad_polled = pad_live;
        // the game's language can be changed in game: follow it when set to Auto
        if now >= *next_lang_check {
            *next_lang_check = now + 5000;
            if s.game_language == "Auto"
                && let Some(gl) = lang::read_game_language()
                && Some(&gl) != lang::detected_game_code().as_ref()
            {
                crate::log::write(&format!("game language changed to {gl}"));
                self.sh.emit_language();
            }
        }
        if now >= *next_perf_log {
            *next_perf_log = now + 10000;
            // corner: the heading loop's reads (the copy, the arrow and the cone); redraw: the map window's
            let (track, locate, corner, redraw) = (self.perf_track.report(), self.perf_locate.report(), CORNER_PERF.lock().unwrap().report(), REDRAW_PERF.lock().unwrap().report());
            let ocr = self.perf_ocr.report();
            // with nothing followed or drawn the line says nothing new: once in five minutes then (it was every 10 s,
            // and a day of the game open in the background filled the log with it and pushed a run's lines out)
            self.perf_quiet = if [&track, &locate, &corner, &redraw].iter().all(|r| r.as_str() == "-") { self.perf_quiet + 1 } else { 0 };
            if self.perf_quiet == 0 || self.perf_quiet % 30 == 1 {
                crate::log::write(&format!(
                    "perf: track {track} · locate {locate} · corner {corner} · redraw {redraw} · ocr {ocr} · capture {}{} · run timer {:.2}{}",
                    self.grabber.source,
                    if self.grabber.source.starts_with("shared") { format!(" ({:.1} ms)", crate::shared_capture::copy_ms()) } else { String::new() },
                    self.last_timer_score,
                    if self.in_run() { " (in a run)" } else { "" }
                ));
            }
        }
        if s.use_game_log && now >= *next_game_log {
            *next_game_log = now + 250;
            self.read_bundles();
            self.game_log.gi_off = self.gi_registry == Some(false);
            self.game_log.poll();
            if self.game_log.tells() == Tells::Blind && self.blind_said != Some(self.game_log.restarts) && self.game_log.visit >= 3 {
                self.blind_said = Some(self.game_log.restarts);
                crate::log::write("game log: it names the game's scenes but no level loaded for any, so it can't tell an Egg Heist from elsewhere: no maps, unless a layout is picked by hand");
            }
            for (place, new_run) in std::mem::take(&mut self.game_log.changes) {
                self.on_game_log_changed(place, new_run);
            }
            // for learning only (game_log.rs scene_bundles): which level bundle the game loaded, beside the layout
            for (bundle, place) in std::mem::take(&mut self.game_log.scene_bundles) {
                let layout = self.current_layout.as_ref().map_or("no layout yet".to_string(), |l| format!("{} via {}", l.title(), self.layout_source));
                crate::log::write(&format!("game log: scene bundle {bundle} loaded (place {place:?}, {layout})"));
            }
            // the log names the Sanctum as it loads: its layout is taken here, before any picture is looked at
            self.layout_from_log();
        }
        self.check_baked_gi();
        self.update_gi_hint();
        self.preload_when_due();
        if now >= *next_window {
            *next_window = now + 1000;
            let found = self.game.refresh(&s.window_title);
            if found != self.game_found {
                self.game_found = found;
                let c = self.game.client;
                crate::log::write(&if found { format!("game window found: {}x{} at {},{}", c.2, c.3, c.0, c.1) } else { "game window lost".into() });
                self.sh.emit_status();
            }
            // the overlay key's hooks only while the game's window is there, minimized too (1 Dec): off within a
            // second or so of the game closing, not when this process stops a minute later
            self.hook.set_active(found || self.game.is_minimized());
        }
        self.update_window_share();
        if !self.game_found {
            if *was_showing || self.was_in_front {
                self.hide_all("game window lost");
                *was_showing = false;
            }
            self.sh.toggled.store(false, Ordering::SeqCst);
            // the game closed for a minute: the run is over, let its maps go (a minimized game isn't closed)
            if self.game.is_minimized() {
                self.game_gone_since = None;
            } else if self.game_gone_since.is_none() {
                self.game_gone_since = Some(Instant::now());
            }
            if self.game_gone_since.is_some_and(|t| t.elapsed() > Duration::from_secs(60)) && (self.current_layout.is_some() || self.arts.loaded() > 0) && !self.reset_requested {
                crate::log::write("game closed for a minute: forgetting the run and its maps");
                self.reset_requested = true;
            }
            return sleep(400);
        }
        self.game_gone_since = None;
        if !self.in_egg_heist() {
            self.sh.toggled.store(false, Ordering::SeqCst);
        }
        let held = if s.toggle_mode { self.sh.toggled.load(Ordering::SeqCst) } else { self.hook.is_down() || pad_down };
        let show = held && self.game.is_foreground() && self.in_egg_heist();
        self.sh.key_showing.store(show, Ordering::SeqCst);
        if show && !*was_showing {
            self.sh.mini_showing.store(false, Ordering::SeqCst);
            self.held_since = Some(Instant::now());
            let what = if pad_down { format!("controller {}", crate::input::button_name(s.hold_button as i32)) } else { crate::input::key_name(self.hook.key()) };
            crate::log::write(&format!("overlay key down ({what})"));
            // with no on-screen map the facing isn't read until the key shows something: wait for two fresh reads (two of
            // the heading loop's periods and a little: up to 80 ms; it was 50 ms for two 16 ms periods)
            if self.sh.heading_paused.load(Ordering::SeqCst) && self.in_run() {
                let want = self.sh.heading_reads.load(Ordering::SeqCst) + 2;
                for _ in 0..(2 * heading::PERIOD_MS + 14) / 2 {
                    if self.sh.heading_reads.load(Ordering::SeqCst) >= want {
                        break;
                    }
                    sleep(2);
                }
            }
        }
        if show {
            // the in-game map open: one window capture for the full-map overlay; closed: the big map
            let c0 = self.game.client;
            let big_ok = !self.on_island && (s.forced_layout != 0 || self.current_layout.is_some()) && self.in_run();
            let mut map_open = !big_ok && self.doors.last_map_open;
            let whole = (0, 0, c0.2, c0.3);
            if !map_open {
                let head = self.grab(grab::map_title_rect(c0.2, c0.3), true);
                // no picture yet is not "the map is closed": look again next tick
                if self.grabber.no_picture {
                    *was_showing = true;
                    return sleep(10);
                }
                map_open = self.map_screen_open(&head);
                if !map_open {
                    crate::shared_capture::forget(c0.2, c0.3, whole);
                }
            }
            if map_open {
                let frame = self.grab(whole, true);
                if self.grabber.no_picture {
                    *was_showing = true;
                    return sleep(10);
                }
                self.minimap.hold_still();
                self.show_map(Some(&frame));
            } else if !big_ok {
                self.show_map(None);
            } else {
                // 15 fixes a second, each on a corner copy as it lands
                if self.fix_starts() {
                    self.track_minimap(None);
                }
                self.show_big();
                *was_showing = true;
                // the next look SHOWN_MS after this one started, or as the corner copy the next fix waits for lands
                let left = SHOWN_MS.saturating_sub(ms().saturating_sub(now)).max(1);
                match self.fix_armed {
                    Some(armed) => self.sh.wait_corner_since(armed, left),
                    None => sleep(left),
                }
                return;
            }
            *was_showing = true;
            // next look SHOWN_MS after this one started
            let spent = ms().saturating_sub(now);
            return sleep(SHOWN_MS.saturating_sub(spent).max(1));
        }
        if *was_showing {
            let f = OverlayFrame { client: self.game.client, layout: self.current_layout.as_ref().map(|l| l.number), difficulty: self.effective_difficulty(), ..Default::default() };
            self.emit(f);
            *was_showing = false;
            let c = self.game.client;
            crate::shared_capture::forget(c.2, c.3, (0, 0, c.2, c.3));
        }
        // The party screen only exists outside a run: read it often there and never during one (also with the game
        // behind another window; not while minimized).
        let in_run_now = self.in_run() || matches!(self.game_log_place(), Place::Island | Place::Sanctum);
        if now >= *next_ocr && s.difficulty == "Auto" && self.ocr.available() && !in_run_now && !self.game.is_minimized() {
            let t = Instant::now();
            let on_party = self.read_party_screen();
            self.perf_ocr.add(t.elapsed());
            *next_ocr = now + if on_party { 500 } else if self.game.is_foreground() { 1000 } else { 1500 };
        }
        // the run's maps go once you've left, whatever is in front
        if !self.in_egg_heist() && (self.current_layout.is_some() || self.arts.loaded() > 0) && !self.reset_requested && self.last_run_seen.is_none_or(|t| t.elapsed() > Duration::from_secs(90)) {
            crate::log::write("out of Egg Heist for 90 s: letting the run's maps go");
            self.island_paths = Arc::default();
            self.reset_run();
        }
        if !self.game.is_foreground() {
            // alt-tabbed: a search or confirmation under way, and the last search's spot, belong to the old picture
            self.place_vote.game_left_front();
            self.island_search = None;
            self.paths_search = None;
            self.island_probation = 0;
            self.forget_island_searches = true;
            if self.was_in_front {
                self.hide_all(&format!("the game left the front (alt-tab, {} in front)", crate::capture::GameWindow::front_owner()));
            } else {
                self.hide_mini();
            }
            return sleep(250);
        }
        if !self.was_in_front {
            self.was_in_front = true;
            crate::log::write("the game is in front again");
        }
        self.place_vote.game_in_front(Instant::now());
        if !self.in_egg_heist() && self.sh.mini_showing.load(Ordering::SeqCst) {
            crate::log::write("left Egg Heist: hiding the on-screen map");
            self.hide_mini();
        }
        // faster while the on-screen map follows the player, and in a run with the layout still unknown
        let following = s.mini_map_mode != "Off" && (self.current_layout.is_some() || self.on_island);
        let fast = following || self.in_run();
        // fast: 15 fixes a second, each on a corner copy as it lands (fix_due)
        if now >= *next_minimap && s.track_minimap && self.in_egg_heist() && (!fast || self.fix_starts()) {
            *next_minimap = now + if fast { FIX_ARMED_MS } else { 350 };
            let t = Instant::now();
            self.track_minimap(None);
            self.show_mini();
            self.perf_track.add(t.elapsed());
        }
        // sleep until the next fix is due, or (while fast) until a new corner copy lands
        let t = ms();
        let due = if t < *next_minimap { *next_minimap } else { *next_minimap + FIX_WAIT_MS };
        if !self.in_egg_heist() {
            sleep(100);
        } else if fast && s.track_minimap {
            self.sh.wait_corner(due.saturating_sub(t));
        } else {
            sleep(15);
        }
    }
}

enum Command {
    ResetRun,
    GameLanguageChanged,
}

/// The engine: started once, runs until dropped.
pub struct Engine {
    sh: Arc<Shared>,
    status: Arc<Mutex<Status>>,
    commands: Arc<Mutex<Vec<Command>>>,
    core: Option<Core>,
    threads: Vec<JoinHandle<()>>,
}

impl Engine {
    /// `player_log`: the game's Player.log (None: where the game keeps it).
    pub fn new(db: Arc<LayoutDb>, settings: Arc<RwLock<Settings>>, hook: Arc<KeyHook>, player_log: Option<std::path::PathBuf>) -> Engine {
        let sh = Arc::new(Shared::new(settings.clone()));
        let ocr = OcrService::new(lang::ocr_tag(&lang::game_code()));
        if !ocr.available() {
            crate::log::write("Windows OCR is not available: difficulty must be set by hand");
        }
        let arts = Arc::new(MapArtCache::new(db.clone()));
        let features = Arc::new(ArtFeatureCache::new(arts.clone()));
        let icons = db.root.join("icons");
        let read = |n: &str| vision::imread(&icons.join(n)).map(|m| if m.c == 4 { crate::cv::bgra2bgr(&m) } else { m });
        let doors = DoorLocator::new(arts.clone(), read("map_header.png"), read("screen_door_orange.png"), read("screen_door_blue.png"));
        // toggle mode: only a press with the game in front and in Egg Heist flips it
        {
            let sh2 = sh.clone();
            hook.on_state_changed(move |down| {
                let (_, fg, _, _) = sh2.window();
                let toggle = sh2.settings.read().map(|s| s.toggle_mode).unwrap_or(false);
                if down && toggle && fg && sh2.in_egg_heist.load(Ordering::SeqCst) {
                    sh2.toggled.fetch_xor(true, Ordering::SeqCst);
                }
            });
        }
        let use_log = settings.read().unwrap().use_game_log;
        let mut game_log = GameLog::new(player_log.clone());
        // (first: whether the game names its levels in its log at all)
        let gi_registry = alogs_i18n::game_baked_gi();
        game_log.gi_off = gi_registry == Some(false);
        if use_log {
            game_log.poll();
            game_log.changes.clear(); // what it already held is the starting point, not news
        }
        let mut core = Core {
            sh: sh.clone(),
            db: db.clone(),
            hook,
            ocr,
            difficulty: DifficultyDetector::default(),
            arts: arts.clone(),
            features: features.clone(),
            matcher: MapMatcher::new(features),
            doors,
            island_tracker: Arc::new(Mutex::new(IslandTracker::new(arts.clone()))),
            refiner: FloorRefiner::new(arts.clone()),
            minimap: MinimapTracker::new(arts),
            game: GameWindow::default(),
            game_log,
            pad: Gamepad::default(),
            grabber: grab::Grabber::default(),
            reset_requested: false,
            game_gone_since: None,
            was_in_front: false,
            debug_cleared: false,
            toggle_mode_was: false,
            pad_polled: false,
            pad_was_down: false,
            game_found: false,
            current_layout: None,
            layout_source: String::new(),
            last_match_info: String::new(),
            detected_difficulty: None,
            difficulty_doubted: false,
            player: None,
            player_time: None,
            last_pose: None,
            last_pose_time: None,
            minimap_time: None,
            outside_streak: 0,
            inside_streak: 0,
            on_island: false,
            place_vote: Default::default(),
            island_player: None,
            island_time: None,
            island_sure: None,
            unpinned_since: None,
            mini_said: Some(String::new()),
            perf_quiet: 0,
            pins: Vec::new(),
            pins_on: None,
            pins_from: Instant::now(),
            island_unpinned_since: None,
            expected: None,
            expected_shown: None,
            entry_fresh: false,
            sanctum_entered: None,
            sanctum_screen: None,
            layout_known_at: None,
            map_up_said: false,
            sanctum_ok_time: None,
            island_pose: None,
            last_island_search: None,
            last_sanctum_check: None,
            island_probation: 0,
            island_arrival: None,
            island_arrival_tries: 0,
            island_spawn: None,
            island_door: None,
            island_door_kind: None,
            island_search: None,
            island_paths: Arc::default(),
            paths_search: None,
            last_paths_search: None,
            paths_fix_at: None,
            forget_island_searches: false,
            island_search_run: None,
            island_ready: None,
            portal_icon: None,
            portal_door: None,
            portal_paths_at: None,
            last_landmark: (0.0, 0.0),
            last_landmark_at: None,
            odo_prev: None,
            odo_still: false,
            last_slow_tick: None,
            hud_visible: false,
            hud_last_seen: None,
            hud_template: None,
            last_map_page_look: None,
            last_minimap_log: None,
            misfit_since: None,
            nowhere_since: None,
            disproof: Default::default(),
            disproof_at: None,
            disproven: vec![],
            unmapped_told: false,
            guesses: guess::Guesses::default(),
            guess_task: None,
            preload_due: None,
            preload_known: None,
            player_log,
            levels: None,
            levels_read: None,
            levels_visit: -1,
            levels_said: String::new(),
            bundle_scenes: None,
            bundle_doubted: None,
            unknown_scene: None,
            unread_mention: None,
            timer_template: None,
            red_timer: None,
            last_run_seen: None,
            last_no_run_check: Instant::now(),
            last_timer_score: 0.0,
            last_timer_seen: false,
            challenge_area: None,
            bundles_read: None,
            bundles_for: None,
            blind_said: None,
            screen_place: run::ScreenPlace::default(),
            screen_arrow: None,
            challenge_area_at: Instant::now(),
            next_challenge_read: Instant::now(),
            party_seen: None,
            gi_registry,
            gi_registry_at: Some(Instant::now()),
            gi_disagree_said: false,
            held_since: None,
            last_match_log: None,
            last_wide_search: None,
            fix_armed: None,
            fit: None,
            fit_o: None,
            fit_b: None,
            prev_door_o: None,
            fit_at: None,
            prev_gray: None,
            prev_gray_pose: None,
            last_debug_save: None,
            recorder: None,
            recorded: 0,
            perf_track: PerfStat::default(),
            perf_locate: PerfStat::default(),
            perf_ocr: PerfStat::default(),
        };
        core.toggle_mode_was = settings.read().unwrap().toggle_mode;
        // restarted mid-run: pick the run's layout back up (runs last at most 20 minutes)
        {
            let s = settings.read().unwrap();
            let same_run = s.run_id.is_none() || core.game_log.run_id().is_none() || s.run_id.as_deref() == core.game_log.run_id();
            if !same_run {
                crate::log::write("game log: a different run than the saved layout's, not restoring it");
            }
            let age = minutes_since(&s.run_layout_time);
            if same_run
                && s.run_layout != 0
                && let (Some(a), Some(saved)) = (age.filter(|a| *a < 25.0), db.by_number(s.run_layout))
            {
                core.current_layout = Some(saved.clone());
                core.layout_source = "saved run".into();
                crate::log::write(&format!("layout restored: {} (saved {a:.0} min ago)", saved.number));
            }
        }
        core.restore_run_places();
        Engine { sh, status: Arc::new(Mutex::new(Status::default())), commands: Arc::new(Mutex::new(vec![])), core: Some(core), threads: vec![] }
    }

    pub fn on_frame(&self, f: impl Fn(OverlayFrame) + Send + Sync + 'static) {
        self.sh.on_frame.lock().unwrap().push(Box::new(f));
    }

    pub fn on_status_changed(&self, f: impl Fn() + Send + Sync + 'static) {
        self.sh.on_status.lock().unwrap().push(Box::new(f));
    }

    /// A short notice for the player: text, and the difficulty it's about (None for a Sanctum).
    pub fn on_notify(&self, f: impl Fn(&str, Option<&str>) + Send + Sync + 'static) {
        self.sh.on_notify.lock().unwrap().push(Box::new(f));
    }

    /// Window capture failed: the overlay can hide itself from captures again.
    pub fn on_capture_fallback(&self, f: impl Fn() + Send + Sync + 'static) {
        self.sh.on_capture_fallback.lock().unwrap().push(Box::new(f));
    }

    /// The game's own language setting changed (with the game language on Auto).
    pub fn on_language_detected(&self, f: impl Fn() + Send + Sync + 'static) {
        self.sh.on_language.lock().unwrap().push(Box::new(f));
    }

    pub fn start(&mut self) {
        let Some(core) = self.core.take() else { return };
        self.sh.running.store(true, Ordering::SeqCst);
        if let Some(l) = &core.current_layout {
            core.prepare_features(l);
        }
        let icons = core.db.root.join("icons");
        let (status, commands) = (self.status.clone(), self.commands.clone());
        self.threads.push(std::thread::Builder::new().name("SanctumHelper engine".into()).spawn(move || core.run_loop(status, commands)).unwrap());
        let sh = self.sh.clone();
        self.threads.push(std::thread::Builder::new().name("SanctumHelper heading".into()).spawn(move || heading::run(sh, icons)).unwrap());
    }

    /// Forget the current run's layout (new run, or a wrong lock).
    pub fn reset_run(&self) {
        self.commands.lock().unwrap().push(Command::ResetRun);
    }

    /// The game language setting changed: read the party screen in the new one.
    pub fn game_language_changed(&self) {
        self.commands.lock().unwrap().push(Command::GameLanguageChanged);
    }

    pub fn status(&self) -> Status {
        self.status.lock().unwrap().clone()
    }

    /// The party-screen hint to turn on the game's Baked Global Illumination, when it is up (baked_gi.rs).
    pub fn gi_hint(&self) -> Option<String> {
        self.sh.gi_hint.load(Ordering::SeqCst).then(baked_gi::hint_text)
    }

    /// The latest facing and camera (for the overlay to animate between frames).
    pub fn heading(&self) -> HeadingOut {
        *self.sh.heading.lock().unwrap()
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.sh.running.store(false, Ordering::SeqCst);
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn a_thread_of_long_work_steps_behind_and_only_that_thread() {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadPriority, THREAD_PRIORITY_LOWEST};
        let mine = || unsafe { GetThreadPriority(GetCurrentThread()) };
        let before = mine();
        let (worker, other) = std::thread::scope(|s| (s.spawn(|| { steps_behind(); mine() }).join().unwrap(), s.spawn(mine).join().unwrap()));
        assert_eq!(worker, THREAD_PRIORITY_LOWEST);
        assert_eq!((other, mine()), (0, before), "a thread started beside it, and the one that started it, stay as they were");
    }

    #[test]
    fn saved_times_and_party_visits() {
        assert!(minutes_since(&utc_now_text()).unwrap().abs() < 0.1);
        assert_eq!(minutes_since("0001-01-01T00:00:00"), None);
        assert!(map::new_party_visit(None, Instant::now()));
        let t = Instant::now();
        assert!(!map::new_party_visit(Some(t), t + Duration::from_secs(2)));
        assert!(map::new_party_visit(Some(t), t + Duration::from_secs(4)));
        let mut p = PerfStat::default();
        assert_eq!(p.report(), "-");
        p.add(Duration::from_millis(4));
        assert!(p.report().starts_with("0.1/s avg 4.0"));
    }

    /// Ten seconds of the engine's loop, a millisecond at a time: a corner copy every `corner_ms` (None: none), a
    /// fix that takes `fix_ms`. (how many fixes started, the oldest corner copy one started on in ms, the shortest
    /// time between two starts in ms)
    fn fixes_in_10_s(corner_ms: Option<u64>, fix_ms: u64) -> (u32, u64, u64) {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let (mut armed, mut corner, mut busy_until, mut last_start) = (None, None, 0u64, None::<u64>);
        let (mut n, mut oldest, mut shortest) = (0u32, 0u64, u64::MAX);
        for ms in 1..=10_000u64 {
            if corner_ms.is_some_and(|c| ms % c == 0) {
                corner = Some(ms);
            }
            if ms < busy_until || !fix_due(at(ms), armed, corner.map(at)) {
                continue;
            }
            armed = Some(at(ms + FIX_ARMED_MS));
            busy_until = ms + fix_ms;
            n += 1;
            // (the very first fix waits for nothing, so the time from it to the second isn't one between two copies)
            if let (Some(c), Some(l)) = (corner, last_start)
                && n > 2
            {
                oldest = oldest.max(ms - c);
                shortest = shortest.min(ms - l);
            }
            last_start = Some(ms);
        }
        (n, oldest, shortest)
    }

    #[test]
    fn a_position_fix_starts_fifteen_times_a_second_on_a_corner_copy_as_it_lands() {
        // 30 copies a second: every second copy, the very millisecond it lands, however long a fix takes under
        // 66 ms (5 ms in a small window, 20 ms, or the 60 ms it took a player's 4K PC until 7 Dec 2026)
        for fix in [5, 20, 60] {
            let (n, oldest, shortest) = fixes_in_10_s(Some(heading::PERIOD_MS), fix);
            assert!((151..=153).contains(&n), "a fix of {fix} ms: {n} fixes in 10 s");
            assert_eq!((oldest, shortest), (0, 2 * heading::PERIOD_MS), "a fix of {fix} ms");
        }
        // the loop's sleep ends a little early or late on some PCs (31 to 35 ms a copy): still every second
        for copy in [31, 32, 34, 35] {
            let (n, oldest, shortest) = fixes_in_10_s(Some(copy), 20);
            assert!((142..=162).contains(&n) && oldest == 0 && shortest == 2 * copy, "a copy every {copy} ms: {n} fixes, {oldest} ms old, {shortest} ms apart");
        }
        // a fix that takes longer than two copies runs back to back, as before, on the newest copy
        let (n, oldest, shortest) = fixes_in_10_s(Some(heading::PERIOD_MS), 150);
        assert!((60..=67).contains(&n) && oldest < heading::PERIOD_MS && shortest >= 150, "{n} fixes, {oldest} ms old, {shortest} ms apart");
        // no corner copies at all (the heading loop stopped): one every 86 ms
        let (n, _, shortest) = fixes_in_10_s(None, 20);
        assert!((114..=117).contains(&n), "{n} fixes without corner copies");
        assert_eq!(shortest, u64::MAX, "no corner, nothing measured");
        // nothing fixed yet: at once
        assert!(fix_due(Instant::now(), None, None));
    }

    #[test]
    fn a_corner_copy_a_turn_late_is_still_fresh() {
        // one missed copy leaves the last one two periods old
        assert!(CORNER_FRESH >= Duration::from_millis(2 * heading::PERIOD_MS));
        // and a fix never reads the copy the fix before it read: with no newer one it starts 86 ms after that fix
        assert!(CORNER_FRESH < Duration::from_millis(FIX_ARMED_MS + FIX_WAIT_MS));
        let sh = Shared::for_test();
        let mut at = Instant::now();
        assert!(sh.take_corner((0, 0, 4, 3), &mut at).is_none(), "no copy yet");
        let copied = Instant::now() - Duration::from_millis(2 * heading::PERIOD_MS);
        sh.put_corner(Mat::new(4, 3, 3), copied);
        assert_eq!(sh.corner_at(), Some(copied));
        assert!(sh.take_corner((0, 0, 4, 3), &mut at).is_some() && at == copied);
        assert!(sh.take_corner((0, 0, 5, 3), &mut at).is_none(), "another size");
        sh.put_corner(Mat::new(4, 3, 3), Instant::now() - CORNER_FRESH - Duration::from_millis(5));
        assert!(sh.take_corner((0, 0, 4, 3), &mut at).is_none(), "too old");
    }

    #[test]
    fn the_wait_for_a_corner_copy_ends_as_one_lands() {
        let sh = Arc::new(Shared::for_test());
        // none lands: the whole wait, no longer
        let t = Instant::now();
        sh.wait_corner_since(t, 30);
        let waited = t.elapsed();
        assert!(waited >= Duration::from_millis(30) && waited < Duration::from_millis(200), "{waited:?}");
        // one begun before `since` doesn't count; one begun after ends the wait at once
        let since = Instant::now();
        sh.put_corner(Mat::new(4, 3, 3), since - Duration::from_millis(10));
        let other = sh.clone();
        let lands = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(40));
            other.put_corner(Mat::new(4, 3, 3), Instant::now());
        });
        let t = Instant::now();
        sh.wait_corner_since(since, 2_000);
        let waited = t.elapsed();
        lands.join().unwrap();
        assert!(waited >= Duration::from_millis(35) && waited < Duration::from_millis(1_000), "{waited:?}");
    }
}
