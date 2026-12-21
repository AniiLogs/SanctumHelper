//! The layout from the game's own log. The game names the Sanctum's scene as it loads it (200NN is Layout NN), so the
//! layout is known at once: nothing to work out from the minimap, and no wrong guess. With no name (it's a warning
//! the game logs, a patch could take it away) the minimap decides as before. A scene no layout here has (one new in
//! the game, or a layouts.json older than the game) is none of ours: nothing is matched to it, and the map says so.
//! Engine.cs's log-layout and log-candidates, as normal behaviour.

use super::{Core, GAME_LOG_SOURCE, Place};
use crate::layout_db::Layout;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, AtomicI64, Ordering};
use std::time::{Duration, Instant};

/// How long the candidates' maps wait for the log's name before they're loaded.
pub const NAME_WAIT: Duration = Duration::from_millis(1500);
/// A name this fresh (seconds): the player is still at the door gone in by.
pub const AT_THE_DOOR_S: f64 = 15.0;
/// The source of a layout taken as the only Sanctum of the bundle the game's log named (`Core::layout_from_bundle`).
pub const BUNDLE_SOURCE: &str = "level bundle";
/// What a load of candidates is told when no layout is wanted any more (a new run): no layout has this number.
const NONE_WANTED: i64 = -1;
/// ...and when it is to stop with what it has read kept (another load takes over).
const KEEP_ALL: i64 = -2;
/// How long the candidates' maps wait for the line that names the Sanctum's level bundle (it comes 0.5 to 1.8 s after
/// the player goes in), where the installed game's bundles could be read: then only that bundle's maps are loaded.
pub const BUNDLE_WAIT: Duration = Duration::from_millis(2000);

impl Core {
    /// Takes the layout the log names for the Sanctum the player is in. Looked at after every read of the log, with or
    /// without a picture of the game.
    pub fn layout_from_log(&mut self) {
        if self.reset_requested || self.settings().forced_layout != 0 {
            return;
        }
        let Some((scene, age)) = self.game_log.named_sanctum() else {
            self.unknown_scene = None;
            // a line names a Sanctum scene in a wording this doesn't read: said once, to learn the game's new wording
            if let Some(m) = self.game_log.sanctum_mention.clone().filter(|m| self.unread_mention.as_ref() != Some(m)) {
                crate::log::write(&format!("game log: a Sanctum scene named in a wording not read as the layout: {m}"));
                self.unread_mention = Some(m);
            }
            // no name: the bundle its level is loaded from narrows it down, to the one Sanctum at best
            self.layout_from_bundle();
            return;
        };
        let Some(told) = self.db.by_scene(scene).cloned() else {
            if self.unknown_scene != Some(scene) {
                self.unknown_scene = Some(scene);
                crate::log::write(&format!("game log: the Sanctum is scene {scene}, which no layout here has: no map for it, and no other layout is matched"));
                self.end_preload(None);
                self.clear_guesses();
                if let Some(c) = self.current_layout.take() {
                    crate::log::write(&format!("game log: so it isn't {} (via {})", c.title(), self.layout_source));
                    self.layout_source.clear();
                    self.last_pose = None;
                    self.player = None;
                    (self.expected, self.expected_shown) = (None, None);
                    self.minimap.reset();
                    {
                        let mut s = self.settings_mut();
                        s.run_layout = 0;
                        s.save();
                    }
                    self.sh.emit_status();
                }
            }
            return;
        };
        if self.current_layout.as_ref().is_some_and(|c| c.number == told.number) {
            // found from pictures first, or kept from before a restart, and the log agrees: nothing to look for again
            if self.layout_source != GAME_LOG_SOURCE {
                crate::log::write(&format!("game log: names Layout {} too (it came via {})", told.number, self.layout_source));
                self.layout_source = GAME_LOG_SOURCE.into();
                self.sh.emit_status();
            }
            return;
        }
        self.lock_layout(&told, GAME_LOG_SOURCE);
        self.clear_guesses();
        self.last_pose = None;
        self.player = None;
        self.minimap.reset();
        // just loaded: at the door gone in by. Named long ago (the helper started mid-run): the whole map is searched.
        if age < AT_THE_DOOR_S {
            let e = self.sanctum_entry(&told);
            self.minimap.seed(e);
            // ...and the map is up there as soon as the loading screen goes, ahead of the first look that pins a place
            self.expected = self.sure_entry(&told);
        }
    }

    /// The Sanctum scene the log names when no layout here has it: the player is in a layout none of ours is, so the
    /// minimap and the full map aren't matched to any (a near one would be shown as if it were right).
    pub fn unmapped_scene(&self) -> Option<i64> {
        if self.settings().forced_layout != 0 {
            return None;
        }
        if let Some((scene, _)) = self.game_log.named_sanctum() {
            return self.db.by_scene(scene).is_none().then_some(scene);
        }
        // not named, but its level's bundle holds no Sanctum with a map here and one the game's pools name without one
        let b = self.bundle()?;
        if self.db.layouts.iter().any(|l| !l.is_island() && b.contains(&l.scene)) {
            return None;
        }
        self.db.unmapped.iter().copied().find(|s| b.contains(s))
    }

    /// The Sanctum scenes the player can be in by the bundle the game's log named as it loaded this Sanctum's level
    /// (`layout_from_bundle`); None when the log named none (yet), or the bundle is in doubt.
    pub fn bundle(&self) -> Option<&[i64]> {
        let (visit, scenes) = self.bundle_scenes.as_ref()?;
        let good = self.game_log.place == Place::Sanctum && *visit == self.game_log.visit && self.bundle_doubted != Some(*visit) && self.settings().use_game_log;
        good.then_some(&scenes[..])
    }

    /// Starts reading, in the background, which Sanctums each of the installed game's level bundles holds: once for
    /// each visit to a Sanctum.
    pub fn read_levels(&mut self) {
        let visit = self.game_log.visit;
        // (a read begun for an earlier visit and never asked for is let go: the game may have been updated since)
        if self.levels_visit != visit && self.levels_read.as_ref().is_none_or(|r| r.0 != visit) {
            let log = self.player_log.clone();
            self.levels_read = Some((visit, std::thread::spawn(move || crate::game_layouts::Levels::read(log.as_deref()))));
        }
    }

    /// With no name for the Sanctum in the game's log: the bundle the game loaded its level from, which the log names
    /// half a second to two seconds after the player goes in, whatever the game's settings (game_log.rs
    /// `sanctum_loads`), and the installed game's manifest, which says which Sanctums' levels are in that bundle
    /// (game_layouts.rs `Levels`; read anew each visit, in the background: a game update changes it). The Sanctum is
    /// one of those: the only one is taken at once, during the loading screen; several are all the minimap has to
    /// choose from (guess.rs), instead of every layout of the difficulty.
    pub fn layout_from_bundle(&mut self) {
        let visit = self.game_log.visit;
        if self.game_log.place != Place::Sanctum
            || self.bundle_scenes.as_ref().is_some_and(|b| b.0 == visit)
            || self.bundle_doubted == Some(visit)
            || self.game_log.sanctum_loads.is_empty()
        {
            return;
        }
        if self.levels_visit != visit {
            self.read_levels();
            if !self.levels_read.as_ref().is_some_and(|r| r.1.is_finished()) {
                return;
            }
            self.levels_visit = visit;
            let read = self.levels_read.take().unwrap().1.join().unwrap_or_else(|_| Err("reading it failed".into()));
            let said = match &read {
                Ok(l) => format!("game files: build {}, the Sanctums' levels are in {} bundles", l.version, l.bundles.len()),
                Err(e) => format!("game files: which bundle holds which Sanctum's level is not known ({e}): the minimap chooses among every layout"),
            };
            if said != self.levels_said {
                crate::log::write(&said);
                self.levels_said = said;
            }
            self.levels = read.ok();
        }
        let Some(levels) = &self.levels else { return };
        let Some((bundle, count, at, scenes)) = self.game_log.sanctum_loads.iter().find_map(|(b, n, t)| levels.sanctums(b, *n).map(|s| (b.clone(), *n, *t, s.to_vec()))) else { return };
        self.bundle_scenes = Some((visit, scenes.clone()));
        let mapped: Vec<Layout> = self.db.layouts.iter().filter(|l| !l.is_island() && scenes.contains(&l.scene)).cloned().collect();
        let lacking: Vec<i64> = self.db.unmapped.iter().copied().filter(|s| scenes.contains(s)).collect();
        crate::log::write(&format!(
            "game log: the Sanctum's level was loaded from {bundle} ({count} scenes): Layout {}{}",
            mapped.iter().map(|l| l.number.to_string()).collect::<Vec<_>>().join(", "),
            if lacking.is_empty() { String::new() } else { format!(", or one these maps lack (scene {lacking:?})") }
        ));
        // A layout already taken, this run's from an earlier visit or the minimap's from a moment ago: the bundle has
        // it, or it is not the Sanctum the player is in.
        if let Some(c) = self.current_layout.clone() {
            if scenes.contains(&c.scene) || self.layout_source == GAME_LOG_SOURCE || c.is_island() {
                return;
            }
            crate::log::write(&format!("game log: that bundle has no Layout {} (taken via {}): dropped", c.number, self.layout_source));
            self.current_layout = None;
            (self.expected, self.expected_shown) = (None, None);
            self.layout_source.clear();
            self.last_pose = None;
            self.player = None;
            self.minimap.reset();
            {
                let mut s = self.settings_mut();
                s.run_layout = 0;
                s.save();
            }
            self.sh.emit_status();
        }
        if let [only] = &mapped[..]
            && lacking.is_empty()
        {
            let only = only.clone();
            self.lock_layout(&only, BUNDLE_SOURCE);
            self.clear_guesses();
            self.last_pose = None;
            self.player = None;
            self.minimap.reset();
            // just loaded: at the door gone in by (see `layout_from_log`)
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
            if at > 0.0 && now - at < AT_THE_DOOR_S {
                let e = self.sanctum_entry(&only);
                self.minimap.seed(e);
                self.expected = self.sure_entry(&only);
            }
        } else {
            // the minimap chooses among the bundle's (had it begun with every layout of the difficulty: again), and
            // their maps are loaded now
            if !self.guesses.is_empty() {
                self.clear_guesses();
            }
            self.preload_due = Some(Instant::now());
        }
    }

    /// May the game's log still name the Sanctum? Not with the game's Baked Global Illumination known to be off
    /// (baked_gi.rs): then there is nothing to wait for.
    pub fn log_names_sanctums(&self) -> bool {
        self.settings().baked_gi_off != Some(true)
    }

    /// Into a Sanctum with its layout unknown: the candidates' map art is loaded in the background, once the log has
    /// had its moment to name the one layout that's needed.
    pub fn preload_when_due(&mut self) {
        if self.preload_due.is_none_or(|t| Instant::now() < t) {
            return;
        }
        self.preload_due = None;
        if self.current_layout.is_some() || self.settings().forced_layout != 0 || self.game_log_place() != Place::Sanctum || self.unmapped_scene().is_some() {
            return;
        }
        // this difficulty's first, then every other layout's: the first round compares them all (guess.rs `others`),
        // and read there, one after another, they were most of its second (measure.rs guess_cost). With the level's
        // bundle named, only that bundle's: a few maps instead of all of them
        let bundle: Option<Vec<i64>> = self.bundle().map(<[i64]>::to_vec);
        let wanted = |l: &&Layout| bundle.as_ref().is_none_or(|b| b.contains(&l.scene));
        let mut cands: Vec<Layout> = self.db.candidates(self.effective_difficulty().as_deref()).into_iter().filter(wanted).cloned().collect();
        let first = cands.len();
        let beside: Vec<&Layout> = if bundle.is_some() { self.db.layouts.iter().filter(|l| !l.is_island()).collect() } else { self.db.candidates(None) };
        let rest: Vec<Layout> = beside.into_iter().filter(wanted).filter(|l| !cands.iter().any(|c| c.number == l.number)).cloned().collect();
        cands.extend(rest);
        let why = if bundle.is_some() {
            " (its level's bundle is named)".to_string()
        } else if self.log_names_sanctums() {
            format!(" after {:.1} s", NAME_WAIT.as_secs_f64())
        } else {
            " (Baked Global Illumination is off)".into()
        };
        crate::log::write(&format!("game log: no name for this Sanctum{why}: loading {first} candidates' maps, then the other {}", cands.len() - first));
        // (a load under way for more than these stops, keeping what it has read)
        if let Some(k) = self.preload_known.take() {
            k.store(KEEP_ALL, Ordering::SeqCst);
        }
        let arts = self.arts.clone();
        let known = Arc::new(AtomicI64::new(0));
        self.preload_known = Some(known.clone());
        std::thread::spawn(move || {
            super::steps_behind();
            // their colours (guess.rs colours_round), a few at once: the player is through the door in a moment. Their
            // whole art only follows when the colours can't tell
            let next = AtomicUsize::new(0);
            std::thread::scope(|s| (0..3).for_each(|_| {
                s.spawn(|| {
                    super::steps_behind();
                    while let Some(l) = cands.get(next.fetch_add(1, Ordering::SeqCst)).filter(|_| known.load(Ordering::SeqCst) == 0) {
                        arts.sheet(l, 0);
                    }
                });
            }));
            // the layout became known while a map was loading: that map came after the others were let go
            let k = known.load(Ordering::SeqCst);
            if k != 0 && k != KEEP_ALL {
                arts.trim(|n| n == k);
            }
        });
    }

    /// The layout is known (or none is wanted any more): a load of candidates stops and keeps only that one.
    pub fn end_preload(&mut self, layout: Option<i64>) {
        self.preload_due = None;
        if let Some(k) = self.preload_known.take() {
            k.store(layout.unwrap_or(NONE_WANTED), Ordering::SeqCst);
        }
    }
}
