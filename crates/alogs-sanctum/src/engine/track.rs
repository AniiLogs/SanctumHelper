//! Following the player on the minimap: in the Sanctum against the locked layout, on the island against the island
//! art (from the arrival spots, a portal icon, a whole-island search in the background, and the minimap's own scroll
//! between frames). Port of Engine.cs's TrackMinimap, MoveOnIsland, MinimapStep, OnGameLogChanged, RememberEntryDoor,
//! ExpectedExitDoor, SanctumEntry and IslandLandmark (Dev switches at their defaults: exit-same-door on).

use super::heading::{corner_rect, in_corner};
use super::{Core, GAME_LOG_SOURCE, Place};
use crate::cv::{self, Interp, Mat, MatF};
use crate::cv2;
use crate::detectors::{self, Anchor};
use crate::layout_db::Layout;
use crate::vision::{self, P2};
use std::time::{Duration, Instant};

fn since(t: Option<Instant>) -> f64 {
    t.map_or(f64::MAX, |t| t.elapsed().as_secs_f64())
}

pub fn door_name(kind: Option<&str>) -> &'static str {
    match kind {
        Some("entrance_main") => "orange-door",
        Some("entrance_side") => "blue-door",
        _ => "door",
    }
}

fn manhattan(a: P2, b: P2) -> f64 {
    (a.0 - b.0).abs() + (a.1 - b.1).abs()
}

impl Core {
    /// One fix: the HUD corner (from the heading loop's latest copy when fresh, else copied now), the run timer and
    /// HUD checks, then the Sanctum or island position. `full`: a whole-window frame already at hand.
    pub fn track_minimap(&mut self, full: Option<&Mat>) {
        let layout = self.shown_layout();
        let c = self.game.client;
        let (cw, ch) = (c.2 as usize, c.3 as usize);
        let ui = vision::ui_scale(cw, ch);
        let region = self.settings().minimap_region;
        let rc = detectors::to_client(region, Anchor::TopLeft, cw, ch);
        if rc.2 < 40 {
            return;
        }
        let corner = corner_rect(rc, cw, ch);
        let mut grabbed_at = Instant::now();
        let top = match full {
            Some(f) => f.roi(corner.0 as usize, corner.1 as usize, corner.2 as usize, corner.3 as usize),
            None => match self.sh.take_corner(corner, &mut grabbed_at) {
                Some(m) => m,
                None if crate::shared_capture::app_present() => {
                    let still = self.sh.key_showing.load(std::sync::atomic::Ordering::SeqCst);
                    let m = self.grab(corner, still);
                    // no picture from the app yet: an empty frame says nothing about the screen, and read as "run timer
                    // and HUD gone" it hid the on-screen map until the next picture (the map flickered, 16 Nov)
                    if self.grabber.no_picture {
                        return;
                    }
                    m
                }
                None => super::grab::screen_part(&self.sh, c, corner),
            },
        };
        // "N readings in a row" counts were tuned at ~20 ticks a second: they only advance on ticks 45 ms apart
        let slow_tick = self.last_slow_tick.is_none_or(|t| t.elapsed() >= Duration::from_millis(45));
        if slow_tick {
            self.last_slow_tick = Some(Instant::now());
        }
        {
            let small = super::run::Small::of(&top, ui);
            self.update_in_run(&small);
            // the HUD is up if either the Esc button or the run timer shows; gone only after half a second of neither
            if self.last_timer_seen || self.hud_visible_in(small.whole()) {
                self.hud_last_seen = Some(Instant::now());
                // (for the helper's log: when the game's screen came back after going into the Sanctum)
                if !self.hud_visible && self.sanctum_entered.is_some() && self.sanctum_screen.is_none() && self.game_log_place() == Place::Sanctum {
                    self.sanctum_screen = Some(Instant::now());
                }
                self.hud_visible = true;
            } else if since(self.hud_last_seen) > 0.5 {
                self.hud_visible = false;
            }
        }
        // No run timer: maybe the map screen. Looked at four times a second, only while the minimap has a fix to hold.
        if !self.last_timer_seen && self.minimap.last_position().is_some() && self.last_map_page_look.is_none_or(|t| t.elapsed() >= Duration::from_millis(250)) {
            self.last_map_page_look = Some(Instant::now());
            let head = self.grab(super::grab::map_title_rect(c.2, c.3), true);
            if !self.grabber.no_picture && self.map_screen_open(&head) {
                self.minimap.hold_still();
            }
        }
        if !self.in_run() {
            return;
        }
        // a chest, shop or other screen covering the HUD: the minimap is hidden, skip it instead of counting misses
        if self.last_timer_score < 0.5 && self.timer_template.is_some() {
            return;
        }
        let ic = in_corner(rc, corner);
        let mm = top.roi(ic.0, ic.1, ic.2.min(top.w.saturating_sub(ic.0)), ic.3.min(top.h.saturating_sub(ic.1)));
        let now = Instant::now();
        if self.settings().record_minimap {
            self.record_minimap(&mm);
        }
        let mut log_now = self.last_minimap_log.is_none_or(|t| t.elapsed() > Duration::from_secs(3));
        if log_now {
            self.last_minimap_log = Some(now);
        }
        // Inside the Sanctum or out on the island? The game's log knows; the minimap's look is the fallback.
        let place = self.game_log_place();
        let island_like = if matches!(place, Place::Island | Place::Sanctum) { place == Place::Island } else { looks_outside(&mm) };
        if slow_tick {
            self.inside_streak = if island_like { 0 } else { self.inside_streak + 1 };
        }
        if self.on_island && self.inside_streak >= 3 {
            self.on_island = false;
            self.island_tracker().reset();
            crate::log::write("back in the Sanctum (minimap)");
            self.place_vote.left_island();
        }
        let island_map = self.settings().island_map;
        // a run can start on the island, before any Sanctum layout is known: track there anyway
        let Some(layout) = layout.filter(|_| true) else {
            if !(island_like && island_map) {
                if self.hud_visible && !island_like {
                    self.guess_layout(&mm, ui, log_now);
                } else if island_like && self.outside_streak > 20 && !self.guesses.is_empty() && self.guess_task.is_none() {
                    self.clear_guesses();
                    crate::log::write("guess: reset (left the Sanctum)");
                }
                return;
            }
            return self.track_island(&mm, ui, now, slow_tick, &mut log_now, grabbed_at, island_like, None);
        };
        if slow_tick {
            self.outside_streak = if island_like { self.outside_streak + 1 } else { 0 };
        }
        // On the island with a Sanctum layout known, a Sanctum whose minimap looks island-like never ran the Sanctum
        // match below, so a wrong island stayed for the rest of the run: its match runs about once a second anyway, and
        // a few in a row put the player back in the Sanctum (place_vote.rs sanctum_check).
        // The game log naming the island overrules it: the owner's report (1.0.8, 13 Dec 2026), back out on the island
        // by the game log, three near-tie Sanctum matches on a nearly empty minimap (floor ~2,400 px, 0.56 vs 2nd 0.55)
        // put the Sanctum map back up over the island.
        if island_like && self.on_island && place != Place::Island && self.last_sanctum_check.is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_secs(1)) {
            self.last_sanctum_check = Some(now);
            let t0 = Instant::now();
            let pos = self.minimap.locate(&mm, &layout, ui);
            self.perf_locate.add(t0.elapsed());
            if pos.is_some() || log_now {
                crate::log::write(&format!("Sanctum check on the island: {} -> {} ({})", self.minimap.last_info, if pos.is_none() { "rejected" } else { "ok" }, layout.title()));
            }
            if pos.is_some() {
                self.place_vote.sanctum_matched(now);
            }
            if self.place_vote.sanctum_check(pos.is_some(), now) {
                crate::log::write("back in the Sanctum (Sanctum check)");
                self.island_tracker().reset();
                self.island_probation = 0;
                self.on_island = false;
                self.player = pos;
                self.minimap_time = Some(now);
                self.sanctum_ok_time = Some(now);
                self.player_time = Some(grabbed_at);
                return;
            }
        }
        // Still in the Sanctum but its minimap looks island-like (bright or green rooms): the Sanctum match runs anyway,
        // so the player keeps moving on the map. It used to wait for an un-island-like minimap: a player's report
        // (1.0.10, 13 Dec 2026), Layout 39, the dot stood still for 23 s (16:51:05-16:51:28) while only island searches
        // ran, then matched at 0.80. Not once the game log says the island, nor once on the island (the Sanctum check
        // above takes that).
        let sanctum_match = !island_like || (!self.on_island && place != Place::Island);
        if sanctum_match {
            let t0 = Instant::now();
            let pos = self.minimap.locate(&mm, &layout, ui);
            self.perf_locate.add(t0.elapsed());
            if log_now {
                crate::log::write(&format!("{} -> {} ({})", self.minimap.last_info, if pos.is_none() { "rejected" } else { "ok" }, layout.title()));
            }
            // just lost: drawn on as the player was going for a moment (no pin: the time of the place stays)
            if pos.is_none() && !self.on_island && self.player.is_some() && let Some(c) = self.minimap.carried() {
                self.player = Some(c);
            }
            // (a look that came to no place, since when: a picture that did not come at all is no such look)
            if pos.is_some() {
                self.unpinned_since = None;
            } else {
                self.unpinned_since.get_or_insert(now);
            }
            // no place for a second: the minimap as it is, for a report (proof.rs; again every few seconds of it)
            if self.unpinned_since.is_some_and(|u| now.saturating_duration_since(u).as_secs_f64() >= 1.0) {
                crate::proof::keep("lost", &mm, Some(layout.number), &format!("no place in {} for {:.0} s: {}", layout.title(), since(self.unpinned_since), self.minimap.last_info));
            }
            // A wrong layout never matches. Only frames that show plenty of floor count (and not island-like ones: the
            // player may be walking out onto the island).
            // (The map's colours fitting nowhere at all is the plainest sign of a wrong layout, and unknown in a right
            // one: NOWHERE seconds of that are enough. A place that fits but is not told apart is no misfit by itself.)
            let nowhere = self.minimap.last_info.starts_with("minimap: its colours fit nowhere");
            // a layout the minimap itself took, told wrong by its map being off all round where no place is said
            let says_nothing = island_like || !self.hud_visible || self.minimap.last_info.starts_with("minimap: too little");
            let dt = self.disproof_at.replace(now).map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f64());
            let disproven = self.layout_source == "minimap"
                && self.missing_sanctum_possible(self.effective_difficulty().filter(|_| !self.difficulty_doubted).as_deref())
                && self.settings().forced_layout == 0
                && (pos.is_some() || !says_nothing)
                && self.disproof.look(dt, pos.is_some(), self.minimap.fits_in_three, (self.minimap.fit_note.0, self.minimap.fit_note.1), nowhere);
            if disproven && let Some(l) = self.current_layout.clone() {
                crate::log::write(&format!("{} is not the Sanctum the minimap shows (its map fits nowhere well where no place is told: {}): dropped, identifying the layout again without it", l.title(), self.minimap.last_info));
                crate::proof::keep("dropped", &mm, Some(l.number), &format!("{} dropped as not the Sanctum the minimap shows (it came via {})", l.title(), self.layout_source));
                self.disproven.push((l.number, now));
                self.disproof.clear();
                (self.misfit_since, self.nowhere_since) = (None, None);
                self.current_layout = None;
                (self.expected, self.expected_shown) = (None, None);
                self.layout_source.clear();
                self.last_pose = None;
                self.player = None;
                self.minimap.reset();
                self.settings_mut().run_layout = 0;
                self.clear_guesses();
                self.sh.emit_status();
                return;
            }
            if pos.is_some() {
                (self.misfit_since, self.nowhere_since) = (None, None);
            } else if says_nothing {
                // says nothing about the layout
            } else {
                self.misfit_since.get_or_insert(now);
                if nowhere {
                    self.nowhere_since.get_or_insert(now);
                } else {
                    self.nowhere_since = None;
                }
            }
            if (self.misfit_since.is_some_and(|m| m.elapsed().as_secs_f64() > 30.0) || self.nowhere_since.is_some_and(|m| m.elapsed().as_secs_f64() > NOWHERE))
                && self.settings().forced_layout == 0
                && self.current_layout.is_some()
                && self.layout_source != GAME_LOG_SOURCE
            {
                crate::log::write(&format!("{} hasn't matched the minimap for {:.0} s ({}): identifying the layout again, every difficulty", self.current_layout.as_ref().unwrap().title(), since(self.misfit_since), self.minimap.last_info));
                crate::proof::keep("dropped", &mm, self.current_layout.as_ref().map(|l| l.number), &format!("{} dropped after matching nowhere (it came via {})", self.current_layout.as_ref().unwrap().title(), self.layout_source));
                (self.misfit_since, self.nowhere_since) = (None, None);
                self.current_layout = None;
                (self.expected, self.expected_shown) = (None, None);
                self.layout_source.clear();
                self.last_pose = None;
                self.player = None;
                self.minimap.reset();
                self.settings_mut().run_layout = 0;
                self.difficulty_doubted = true;
                // ...and whatever the level's bundle said of it
                self.bundle_doubted = Some(self.game_log.visit);
                self.clear_guesses();
                self.sh.emit_status();
                return;
            }
            if log_now && crate::diagnostics::on() {
                self.save_debug(&mm, if pos.is_none() { "minimap_rejected" } else { "minimap_ok" });
            }
            if let Some(p) = pos {
                self.place_vote.sanctum_matched(now);
                // out on the island, one Sanctum fix is often a look-alike: the Sanctum must win for a while first
                let switch = self.place_vote.fix(false, self.on_island, now);
                if self.on_island && !switch {
                    return;
                }
                if self.on_island {
                    crate::log::write("back in the Sanctum");
                    // the island tracker stops following: a Sanctum's island-like patches aren't the island (back on
                    // the island only by a whole-island search confirmed by local tracking, place_vote.rs)
                    self.island_tracker().reset();
                    self.island_probation = 0;
                }
                self.on_island = false;
                // a place far from the last one, a moment after it: a portal, or a wrong place. Said, with the minimap
                // (15 m in under half a second is three times the fastest ride)
                if let (Some(was), Some(at)) = (self.player, self.player_time) {
                    let (metres, after) = ((p.0 - was.0).hypot(p.1 - was.1) / layout.px_per_metre().max(1.0), grabbed_at.saturating_duration_since(at).as_secs_f64());
                    if metres > 15.0 && after < 0.5 {
                        crate::proof::keep("jump", &mm, Some(layout.number), &format!("the place moved {metres:.0} m in {after:.2} s, from ({:.0},{:.0}) to ({:.0},{:.0}) in {}: {}", was.0, was.1, p.0, p.1, layout.title(), self.minimap.last_info));
                    }
                }
                self.player = Some(p);
                self.minimap_time = Some(now);
                self.sanctum_ok_time = Some(now);
                self.player_time = Some(grabbed_at); // the overlay leads the fix by the picture's age
                return;
            }
        }
        self.track_island(&mm, ui, now, slow_tick, &mut log_now, grabbed_at, island_like, Some(&layout));
    }

    /// The minimap as it was looked at, kept for checking the matching against real play (Settings::record_minimap): a
    /// PNG a look named by the milliseconds since the first, written on a thread of its own. Stops after RECORD_LOOKS.
    fn record_minimap(&mut self, mm: &Mat) {
        if self.recorded >= RECORD_LOOKS {
            return;
        }
        let (started, to) = self.recorder.get_or_insert_with(|| {
            let dir = crate::settings::dir().join("minimap-record").join(chrono::Local::now().format("%Y%m%d_%H%M%S").to_string());
            let _ = std::fs::create_dir_all(&dir);
            crate::log::write(&format!("recording the minimap of every look into {} (record_minimap in settings.json), {RECORD_LOOKS} looks at most", dir.display()));
            let (tx, rx) = std::sync::mpsc::channel::<(u128, Mat)>();
            std::thread::spawn(move || {
                for (ms, m) in rx {
                    let _ = super::map::write_png(&dir.join(format!("{ms:08}.png")), &m);
                }
            });
            (Instant::now(), tx)
        });
        let _ = to.send((started.elapsed().as_millis(), mm.clone()));
        self.recorded += 1;
        if self.recorded == RECORD_LOOKS {
            crate::log::write("recording the minimap: done");
        }
    }

    /// In the Sanctum (`sanctum`: its layout), about to put the player on the island: true when the Sanctum's layout
    /// matches the minimap (now, or within place_vote.rs SANCTUM_VETO_S), so the player stays in the Sanctum. The game
    /// log naming the island overrules it.
    fn sanctum_vetoes_island(&mut self, mm: &Mat, ui: f64, now: Instant, sanctum: Option<&Layout>, log_now: bool, what: &str) -> bool {
        let Some(layout) = sanctum.filter(|_| !self.on_island && self.game_log_place() != Place::Island) else {
            return false;
        };
        let mut vetoed = self.place_vote.island_vetoed(now);
        if !vetoed && self.last_sanctum_check.is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_secs(1)) {
            self.last_sanctum_check = Some(now);
            let t0 = Instant::now();
            let pos = self.minimap.locate(mm, layout, ui);
            self.perf_locate.add(t0.elapsed());
            if pos.is_some() {
                self.place_vote.sanctum_matched(now);
                vetoed = true;
            }
        }
        if vetoed && log_now {
            crate::log::write(&format!("{what}, but {} matches the minimap: still in the Sanctum", layout.title()));
        }
        vetoed
    }

    #[allow(clippy::too_many_arguments)]
    fn track_island(&mut self, mm: &Mat, ui: f64, now: Instant, slow_tick: bool, log_now: &mut bool, grabbed_at: Instant, island_like: bool, sanctum: Option<&Layout>) {
        let isl = self.db.island().cloned();
        let Some(isl) = isl.filter(|_| self.settings().island_map && self.hud_visible && island_like) else {
            self.odo_prev = None;
            return;
        };
        // just back from an alt-tab: the first pictures can still be the old one, so nothing puts the player on the
        // island yet (place_vote.rs FOCUS_SETTLE_S); then the last search's spot is forgotten
        if !self.on_island && !self.place_vote.island_search_allowed(now) {
            return;
        }
        if self.forget_island_searches && self.island_search.is_none() {
            self.island_tracker().forget_searches();
            self.forget_island_searches = false;
        }
        // how far the player moved since the last frame, from how far the minimap scrolled
        let shrunk = cv::resize(mm, 0, 0, 1.0 / ui, 1.0 / ui, Interp::Area);
        let step = self.minimap_step(&shrunk);
        let dead = match self.island_player {
            Some(cur) if self.on_island && since(self.island_time) < 3.0 => Some((cur.0 + step.map_or(0.0, |s| s.0), cur.1 + step.map_or(0.0, |s| s.1))),
            _ => None,
        };
        if self.paths_step(now, *log_now) {
            return;
        }
        // a Sanctum portal icon in view pins the position exactly, even on open ground
        if self.island_search.is_none()
            && let Some(lm) = self.island_landmark(mm, &shrunk, ui, &isl)
            // the orange door's icon is close enough to the blue one's to be taken for it: not against the paths
            && !(since(self.paths_fix_at) < 5.0 && self.island_player.is_some_and(|p| manhattan(lm, p) > 80.0))
        {
            if self.sanctum_vetoes_island(mm, ui, now, sanctum, *log_now, "island: a portal icon") {
                return;
            }
            if *log_now || !self.on_island {
                crate::log::write(&format!("island: placed by the portal icon at ({:.0},{:.0})", lm.0, lm.1));
            }
            let mut t = self.island_tracker();
            t.reset();
            t.seed(lm);
            drop(t);
            self.island_arrival = None;
            self.island_probation = 0;
            self.on_island = true;
            self.place_vote.confirmed_island();
            self.island_player = Some(lm);
            (self.island_time, self.island_sure, self.island_unpinned_since) = (Some(now), Some(now), None);
            self.last_landmark = lm;
            self.last_landmark_at = Some(now);
            return;
        }
        if self.island_arrival.is_some() && self.island_search.is_none() {
            self.island_arrival_step(mm, ui, &isl, now, slow_tick);
            return;
        }
        // A whole-island search takes a second or two: it runs in the background; its result is picked up first.
        let ip;
        let mut from_search = false;
        if let Some(h) = &self.island_search {
            if !h.is_finished() {
                return;
            }
            ip = self.island_search.take().unwrap().join().ok().flatten();
            from_search = true;
            *log_now = true;
        } else if self.island_tracker().tracking() {
            let t0 = Instant::now();
            ip = self.island_tracker().locate(mm, &isl, ui, false);
            self.perf_locate.add(t0.elapsed());
        } else {
            if self.last_island_search.is_some_and(|t| t.elapsed() < Duration::from_millis(1200)) {
                return;
            }
            self.last_island_search = Some(Instant::now());
            let (shot, tracker, isl2) = (mm.clone(), self.island_tracker.clone(), isl.clone());
            self.island_search_run = self.game_log.run_id().map(str::to_string);
            self.island_search = Some(std::thread::spawn(move || {
                super::steps_behind();
                tracker.lock().unwrap().locate(&shot, &isl2, ui, true)
            }));
            return;
        }
        // the colours don't say it well: what the paths say is looked at beside it
        if self.on_island && (ip.is_none() || self.island_tracker().last_score < WEAK_COLOUR) {
            self.start_paths_search(mm, ui, &isl);
        }
        if *log_now {
            let info = self.island_tracker().last_info.clone();
            crate::log::write(&format!("{info} -> {}{}", if ip.is_none() { "rejected" } else { "ok" }, if self.odo_still { " (standing still)" } else { "" }));
            // the island's weak spots (mostly by the Sanctum doors): their minimap pictures, to see what's there
            let weak = ip.is_none() || self.island_tracker().last_score < WEAK_COLOUR;
            if weak && crate::diagnostics::on() {
                self.save_debug_with(mm, if ip.is_none() { "island_rejected" } else { "island_weak" }, &info);
            }
        }
        let Some(ip) = ip else {
            if self.island_probation > 0 {
                self.island_probation = 0;
                crate::log::write("island candidate dropped (local tracking failed)");
            }
            self.island_unpinned_since.get_or_insert(now);
            if self.on_island && self.island_unpinned_since.is_some_and(|u| now.saturating_duration_since(u).as_secs_f64() >= 1.0) {
                let info = self.island_tracker().last_info.clone();
                crate::proof::keep("lost", mm, Some(isl.number), &format!("no place on the island for {:.0} s: {info}", since(self.island_unpinned_since)));
            }
            // just lost: carried on as the player was going (the tracker's own guess for a moment, drawn but no pin)
            let carried = self.island_tracker().carried();
            if let Some(c) = carried.filter(|_| self.on_island) {
                self.island_player = Some(c);
                self.island_time = Some(now);
            } else if let (Some(d0), Some(_)) = (dead, step) {
                if self.odo_still {
                    self.island_time = Some(now); // standing: held, while the tracker keeps looking wider around it
                } else {
                    self.move_on_island(d0, now);
                }
            }
            return;
        };
        // just placed by a portal icon: an image match far from there is a look-alike, not a move
        if since(self.last_landmark_at) < 2.0 && manhattan(ip, self.last_landmark) > 60.0 {
            let mut t = self.island_tracker();
            t.reset();
            t.seed(self.last_landmark);
            return;
        }
        // the same beside a clear fix by the paths, until the colours match well again
        if since(self.paths_fix_at) < 5.0
            && self.island_tracker().last_score < 0.75
            && let Some(cur) = dead.or(self.island_player)
            && manhattan(ip, cur) > 60.0
        {
            self.move_on_island(cur, now);
            return;
        }
        // a whole-island hit confirmed by its local fixes (below) is the island for sure
        let confirmed = self.island_probation == 1;
        if !self.on_island {
            // a first whole-island hit is confirmed by tracking on from it: the next few local fixes must succeed
            if from_search {
                // in a Sanctum (its layout known or still being worked out), a near tie is one of its island-like
                // patches, not the island (place_vote.rs ISLAND_CLEAR_SHARE)
                let in_sanctum = sanctum.is_some() || self.place_vote.island_needs_proof() || self.identifying_layout();
                // one lock for both: two `island_tracker()` calls in one statement held the first lock while asking
                // for the second, and the engine hung for good (1.0.8: the map froze, stayed up over other windows
                // and after Egg Heist, until aLogs restarted the plug-in)
                let (best, second) = {
                    let t = self.island_tracker();
                    (t.last_score, t.last_second)
                };
                if in_sanctum && self.game_log_place() != Place::Island && !crate::place_vote::clear_island_win(best, second) {
                    crate::log::write(&format!("island candidate dropped: a near tie ({best:.2}, 2nd {second:.2}) in the Sanctum"));
                    self.island_tracker().reset();
                    return;
                }
                self.island_probation = 4;
                crate::log::write("island candidate: confirming by local tracking");
                return;
            }
            if self.island_probation > 1 {
                if slow_tick {
                    self.island_probation -= 1;
                    crate::log::write(&format!("island candidate: local fix {}", self.island_tracker().last_info));
                }
                return;
            }
            self.island_probation = 0;
        }
        if self.on_island
            && let Some(d1) = dead
        {
            let score = self.island_tracker().last_score;
            let agrees = manhattan(ip, d1) < 80.0;
            if !(score >= 0.75 || (score >= 0.5 && agrees)) {
                // a weak match that disagrees with how the player moved is a look-alike: follow the movement (standing
                // still: hold, and let the tracker keep looking wider)
                if self.odo_still {
                    self.island_time = Some(now);
                } else {
                    self.move_on_island(d1, now);
                }
                return;
            }
        }
        // in the Sanctum, one island fix is often a look-alike: the island must win for a while first (the position is
        // kept meanwhile)
        let switch = self.place_vote.fix(true, self.on_island, now);
        if !self.on_island && !confirmed && !switch {
            if self.place_vote.island_needs_proof() {
                // left the island: local fixes don't count, a fresh whole-island search must find it
                self.island_tracker().reset();
            } else {
                self.island_player = Some(ip);
                (self.island_time, self.island_sure, self.island_unpinned_since) = (Some(grabbed_at), Some(grabbed_at), None);
            }
            return;
        }
        if !self.on_island && self.sanctum_vetoes_island(mm, ui, now, sanctum, true, "island candidate confirmed") {
            self.island_probation = 0;
            self.island_tracker().reset();
            return;
        }
        if !self.on_island {
            crate::log::write("on the island");
            self.place_vote.confirmed_island();
        }
        self.on_island = true;
        self.island_player = Some(ip);
        (self.island_time, self.island_sure, self.island_unpinned_since) = (Some(grabbed_at), Some(grabbed_at), None);
    }

    /// Looks where the minimap's paths are on the whole island, in the background: about half a second of one core, at
    /// most every 1.5 s, and only while the colour match is weak.
    fn start_paths_search(&mut self, mm: &Mat, ui: f64, isl: &Layout) {
        if self.paths_search.is_some() || self.last_paths_search.is_some_and(|t| t.elapsed() < Duration::from_millis(1500)) {
            return;
        }
        self.last_paths_search = Some(Instant::now());
        let (shot, arts, isl, paths) = (mm.clone(), self.arts.clone(), isl.clone(), self.island_paths.clone());
        self.paths_search = Some(std::thread::spawn(move || {
            super::steps_behind();
            let art = arts.get(&isl, 0)?.bgr();
            paths.get_or_init(|| crate::island_paths::IslandPaths::new(&art)).find(&shot, ui, &art)
        }));
    }

    /// Picks up a finished paths search: true when it moved the player. Only on the island already: the paths place the
    /// player there, they don't decide between it and the Sanctum.
    fn paths_step(&mut self, now: Instant, log_now: bool) -> bool {
        if !self.paths_search.as_ref().is_some_and(|h| h.is_finished()) {
            return false;
        }
        let found = self.paths_search.take().unwrap().join().ok().flatten();
        let Some(f) = found.filter(|f| f.clear() && self.on_island) else { return false };
        self.paths_fix_at = Some(now);
        let off = self.island_player.map_or(f64::MAX, |p| manhattan(p, f.at));
        // a search takes about half a second: the player moved on a little since its picture
        if off <= 40.0 {
            self.island_time = Some(now);
            return false;
        }
        if log_now || off > 100.0 {
            crate::log::write(&format!("island: placed by its paths at ({:.0},{:.0}), {:.2} (2nd {:.2})", f.at.0, f.at.1, f.score, f.second));
        }
        self.island_arrival = None;
        self.move_on_island(f.at, now);
        true
    }

    /// Just arrived on the island: try the known arrival spots (boat landings at a run's start; out of the Sanctum,
    /// all ten doors, the one gone in by winning a near tie).
    fn island_arrival_step(&mut self, mm: &Mat, ui: f64, isl: &Layout, now: Instant, slow_tick: bool) {
        let arrival = self.island_arrival.clone().unwrap();
        let side = arrival == "entrance_side";
        let expected = if side { self.expected_exit_door(isl) } else { None };
        let spots: Vec<&crate::layout_db::Marker> = if side {
            isl.markers.iter().filter(|m| m.kind == "entrance_main" || m.kind == "entrance_side").collect()
        } else {
            isl.markers.iter().filter(|m| m.kind == arrival).collect()
        };
        let (mut best, mut best_score, mut best_kind, mut best_rank) = (None, 0.0, None::<String>, 0.0);
        let mut scores = String::new();
        {
            let mut t = self.island_tracker();
            for m in spots {
                t.reset();
                let spot = (m.img[0], m.img[1]);
                t.seed(spot);
                let found = t.locate(mm, isl, ui, false).is_some();
                if side {
                    if !scores.is_empty() {
                        scores += ", ";
                    }
                    let s = if found { format!("{:.2}", t.last_score) } else { "-".into() };
                    scores += &format!("{} ({:.0},{:.0}) {s}", door_name(Some(&m.kind)), m.img[0], m.img[1]);
                }
                let rank = t.last_score + if expected.is_some_and(|e| manhattan((m.img[0], m.img[1]), e) < 1.0) { 0.05 } else { 0.0 };
                if found && rank > best_rank {
                    best_rank = rank;
                    // the player stands at the portal / landing itself: start there
                    best = Some(spot);
                    best_score = t.last_score;
                    best_kind = Some(m.kind.clone());
                }
            }
            t.reset();
        }
        // a weak best match waits about a second for a better picture (the minimap fades in)
        if best.is_some() && side && best_score < 0.6 && self.island_arrival_tries < 20 {
            if slow_tick {
                self.island_arrival_tries += 1;
            }
            return;
        }
        if let Some(at) = best {
            self.island_tracker().seed(at);
            if arrival == "boat" {
                self.island_spawn = Some(at);
                self.island_door = None;
                self.island_door_kind = None;
                self.save_run_places();
            }
            if arrival != "boat" {
                let same = best_kind.is_some() && expected.is_some_and(|e| manhattan(e, at) < 1.0);
                crate::log::write(&format!(
                    "island: found at the {} exit ({best_score:.2}){}{}",
                    door_name(best_kind.as_deref()),
                    if same { ", the door you went in by" } else { "" },
                    if scores.is_empty() { String::new() } else { format!(" | {scores}") }
                ));
            } else {
                crate::log::write(&format!("island: found at the boat landing ({best_score:.2})"));
            }
            self.island_arrival = None;
            self.island_probation = 0;
            self.on_island = true;
            self.place_vote.confirmed_island();
            self.island_player = Some(at);
            (self.island_time, self.island_sure, self.island_unpinned_since) = (Some(now), Some(now), None);
            return;
        }
        // not there (yet): loading, or already walked off; fall back to searching after ~3 s
        if slow_tick {
            self.island_arrival_tries += 1;
            if self.island_arrival_tries > 40 {
                self.island_arrival = None;
            }
        }
    }

    fn move_on_island(&mut self, at: P2, now: Instant) {
        let mut t = self.island_tracker();
        t.reset();
        t.seed(at);
        drop(t);
        self.island_player = Some(at);
        self.island_time = Some(now);
    }

    /// The player's movement since the last call (island map px), from the minimap's scroll between frames (phase
    /// correlation of its middle, the player marker and the white cone blanked). `small`: the minimap at 1080p size.
    pub fn minimap_step(&mut self, small: &Mat) -> Option<P2> {
        let (step, still) = scroll_step(&mut self.odo_prev, small);
        self.odo_still = still;
        step
    }

    /// The island's art read, and what a search of all of it needs worked out, ahead of the first look at its minimap:
    /// by a thread of its own behind the others, as the game's log says the island is loading (a loading screen of
    /// seconds). Read at the first look instead, the island's tracker said no place for as long as it took (seconds
    /// until 1.0.23, at the start of each run and again on the way out of each Sanctum).
    pub fn prepare_island(&mut self) {
        if self.island_ready.as_ref().is_some_and(|h| !h.is_finished()) || !self.settings().island_map {
            return;
        }
        let Some(isl) = self.db.island().cloned() else { return };
        let (arts, tracker) = (self.arts.clone(), self.island_tracker.clone());
        self.island_ready = Some(std::thread::spawn(move || {
            super::steps_behind();
            let begun = Instant::now();
            let Some(art) = arts.get(&isl, 0) else { return };
            let colours = art.bgr();
            if !tracker.lock().unwrap().is_ready() {
                let all = std::sync::Arc::new(crate::exact::Small::new(&colours));
                tracker.lock().unwrap().take_ready(all);
            }
            // (said when there was something to read: it stays ready while the player is on the island)
            if begun.elapsed() > Duration::from_millis(20) {
                crate::log::write(&format!("island: its map made ready in {:.2} s, ahead of the first look", begun.elapsed().as_secs_f64()));
            }
        }));
    }

    pub fn on_game_log_changed(&mut self, place: Place, new_run: bool) {
        crate::log::write(&format!("game log: {place:?}{}", if new_run { " (new run)" } else { "" }));
        let forced = self.settings().forced_layout;
        if new_run && forced == 0 && self.current_layout.is_some() && self.settings().run_id.as_deref() != self.game_log.run_id() {
            crate::log::write("game log: new run, forgetting the last layout");
            self.reset_run();
        }
        // Into a Sanctum with its layout still unknown: the candidates' map art is loaded in the background, once the
        // log has had its moment to name the one layout that's needed (named.rs).
        if place == Place::Sanctum && self.current_layout.is_none() && forced == 0 {
            // ...and which Sanctums each level bundle holds is read from the installed game, ready for the line that
            // names this Sanctum's bundle half a second to two seconds from now (named.rs `layout_from_bundle`)
            self.read_levels();
            // (where the game's bundles could be read last time, the line naming this Sanctum's is waited for: then
            // only that bundle's maps are loaded)
            let wait = if self.levels.is_some() { super::named::BUNDLE_WAIT } else if self.log_names_sanctums() { super::named::NAME_WAIT } else { Duration::ZERO };
            self.preload_due = Some(Instant::now() + wait);
        }
        if place == Place::Sanctum {
            (self.sanctum_entered, self.sanctum_screen, self.map_up_said) = (Some(Instant::now()), None, false);
            // which door it was is known again only once `remember_entry_door` finds it
            self.entry_fresh = false;
        }
        match place {
            Place::Sanctum if self.on_island => {
                self.remember_entry_door();
                self.on_island = false;
                self.island_tracker().reset();
                crate::log::write("back in the Sanctum (game log)");
                self.place_vote.left_island();
            }
            Place::Island => {
                self.prepare_island();
                self.inside_streak = 0;
                self.outside_streak = self.outside_streak.max(3);
                // the player arrives somewhere known: out of the blue door at an exit portal, or at a boat landing
                self.island_arrival = Some(if new_run { "boat" } else { "entrance_side" }.into());
                self.island_arrival_tries = 0;
            }
            _ => {}
        }
        self.sh.emit_status();
    }

    /// Going into a Sanctum from the island: the nearest island door to the last position (within 300 px).
    fn remember_entry_door(&mut self) {
        let Some(isl) = self.db.island() else { return };
        let Some(p) = self.island_player.filter(|_| since(self.island_time) <= 30.0) else { return };
        let door = isl
            .markers
            .iter()
            .filter(|m| m.kind == "entrance_main" || m.kind == "entrance_side")
            .min_by(|a, b| manhattan((a.img[0], a.img[1]), p).total_cmp(&manhattan((b.img[0], b.img[1]), p)));
        match door.filter(|d| manhattan((d.img[0], d.img[1]), p) <= 300.0) {
            None => {
                self.island_door = None;
                self.island_door_kind = None;
                crate::log::write(&format!("island: went into the Sanctum away from any door ({:.0},{:.0})", p.0, p.1));
                self.save_run_places();
            }
            Some(d) => {
                self.island_door = Some((d.img[0], d.img[1]));
                self.island_door_kind = Some(d.kind.clone());
                crate::log::write(&format!("island: went into the Sanctum by the {} at ({:.0},{:.0})", door_name(Some(&d.kind)), d.img[0], d.img[1]));
                self.save_run_places();
                self.entry_fresh = true;
                if let Some(l) = self.current_layout.clone().filter(|l| !l.is_island()) {
                    let e = self.sanctum_entry(&l);
                    self.minimap.seed(e);
                    // back into a Sanctum already known: its map is up at that door as soon as the loading screen goes
                    self.player = None;
                    (self.expected, self.expected_shown) = (self.sure_entry(&l), None);
                }
            }
        }
    }

    /// Where an exit should come out: the door gone in by, else this run's spawn's orange door.
    fn expected_exit_door(&self, isl: &Layout) -> Option<P2> {
        if let Some(d) = self.island_door {
            return Some(d);
        }
        let s = self.island_spawn?;
        isl.markers
            .iter()
            .filter(|m| m.kind == "entrance_main")
            .min_by(|a, b| manhattan((a.img[0], a.img[1]), s).total_cmp(&manhattan((b.img[0], b.img[1]), s)))
            .map(|m| (m.img[0], m.img[1]))
    }

    /// Where the Sanctum map starts: its orange door; its blue door when the island's blue door was gone in by.
    pub fn sanctum_entry(&self, l: &Layout) -> P2 {
        self.entry_spot(l).unwrap_or((0.0, 0.0))
    }

    /// The Sanctum door the player surely came in at: `entry_spot`, but None for a layout with both doors when the
    /// island door just gone in by is not known (the island had lost the player): then it is one of two, and a map put
    /// up at the wrong one would show the wrong end of the Sanctum.
    pub fn sure_entry(&self, l: &Layout) -> Option<P2> {
        let both = l.rooms.iter().any(|r| r.kind == "blue") && l.rooms.iter().any(|r| r.kind == "orange");
        if both && !self.entry_fresh {
            return None;
        }
        self.entry_spot(l)
    }

    /// The Sanctum door the player comes in at (sanctum_entry), None when the layout has neither door.
    pub fn entry_spot(&self, l: &Layout) -> Option<P2> {
        let room = if self.island_door_kind.as_deref() == Some("entrance_side") && l.rooms.iter().any(|r| r.kind == "blue") { l.blue() } else { l.orange() };
        room.map(|r| (r.img[0], r.img[1]))
    }

    /// The player's island position from a Sanctum exit-portal icon on the minimap (1.2 minimap px per map px), the
    /// portal that fits the last known position, else the one whose surroundings match clearly best.
    fn island_landmark(&mut self, mm: &Mat, small: &Mat, ui: f64, isl: &Layout) -> Option<P2> {
        let near = self.island_player.filter(|_| since(self.island_time) < 30.0);
        if self.portal_icon.is_none() {
            let p = vision::imread(&self.db.root.join("icons").join("mm_portal_blue.png")).map(|m| if m.c == 4 { cv::bgra2bgr(&m) } else { m });
            self.portal_icon = Some(p);
        }
        let icon = self.portal_icon.as_ref().unwrap().as_ref()?;
        if small.w <= icon.w || small.h <= icon.h {
            return None;
        }
        let res = cv2::match_template(small, icon);
        let (_, max, _, loc) = res.min_max_loc();
        if max < 0.75 {
            return None;
        }
        let dx = loc.0 as f64 + icon.w as f64 / 2.0 - small.w as f64 / 2.0;
        let dy = loc.1 as f64 + icon.h as f64 / 2.0 - small.h as f64 / 2.0;
        // icons of far-off places are pinned to the rim (~88 px out at 1080p)
        let r = (dx * dx + dy * dy).sqrt();
        if !(18.0..=85.0).contains(&r) {
            return None;
        }
        // the paths around the icon pick the door (once a second; slow-ish, and the door doesn't change while it's in view)
        if self.portal_paths_at.is_none_or(|t| t.elapsed() >= Duration::from_secs(1)) {
            self.portal_paths_at = Some(Instant::now());
            if let Some((door, _, fit, next)) = self.portal_by_paths(small, (dx, dy), isl) {
                if self.portal_door.is_none_or(|(d, _)| d != door) {
                    crate::log::write(&format!("island: the portal icon is the blue door at ({:.0},{:.0}) by its paths ({fit:.2}, next {next:.2})", door.0, door.1));
                }
                self.portal_door = Some((door, Instant::now()));
            }
        }
        if let Some((door, at)) = self.portal_door
            && at.elapsed() < Duration::from_secs(5)
        {
            return Some((door.0 - dx / 1.2, door.1 - dy / 1.2));
        }
        let cands: Vec<P2> = isl.markers.iter().filter(|m| m.kind == "entrance_side").map(|m| (m.img[0] - dx / 1.2, m.img[1] - dy / 1.2)).collect();
        if let Some(n) = near {
            let mut best = None;
            let mut best_d = 450.0;
            for p in cands {
                let d = manhattan(p, n);
                if d < best_d {
                    best_d = d;
                    best = Some(p);
                }
            }
            return best;
        }
        let mut t = self.island_tracker();
        let mut scored: Vec<(P2, f64)> = vec![];
        for p in cands {
            t.reset();
            t.seed(p);
            t.locate(mm, isl, ui, false);
            scored.push((p, t.last_score));
        }
        t.reset();
        scored.sort_by(|a, b| b.1.total_cmp(&a.1));
        if scored.is_empty() || scored[0].1 < 0.3 || (scored.len() > 1 && scored[0].1 - scored[1].1 < 0.05) {
            return None;
        }
        Some(scored[0].0)
    }
}

/// Looks kept by `record_minimap` in one start: a quarter of an hour of them.
const RECORD_LOOKS: usize = 15_000;

/// The layout's map fitting the minimap nowhere at all for this long (seconds) is a wrong layout.
const NOWHERE: f64 = 8.0;

/// Below this the island's colour match is weak: its spot may be a look-alike, so the paths are looked at too.
const WEAK_COLOUR: f64 = 0.55;

/// The minimap's middle stood still between two pictures: at most this share of its pixels (the cone and marker left
/// out) changed by more than STILL_LEVELS grey levels. A path line scrolling by while walking changes its two edges,
/// ~1.5% of the middle; a picture of the same spot changes nearly nothing.
const STILL_LEVELS: f32 = 10.0;
const STILL_SHARE: f64 = 0.003;

/// The island minimap is almost all map art; the Sanctum's always shows dark void and walls.
pub fn looks_outside(mm: &Mat) -> bool {
    super::run::looks_outside(mm)
}

/// The minimap's scroll since the last call (`Core::minimap_step`): the step in island map px, None where there is
/// nothing to measure it by, and whether the picture stood still. `prev`: the last call's picture, kept between calls.
pub fn scroll_step(prev: &mut Option<MatF>, small: &Mat) -> (Option<P2>, bool) {
    const SIDE: usize = 128;
    let (cx, cy) = (small.w / 2, small.h / 2);
    if cx < SIDE / 2 || cy < SIDE / 2 || cx + SIDE / 2 > small.w || cy + SIDE / 2 > small.h {
        return (None, false);
    }
    let part = small.roi(cx - SIDE / 2, cy - SIDE / 2, SIDE, SIDE);
    let hsv = cv::bgr2hsv(&part);
    let mut blank = cv::in_range(&hsv, &[0, 0, 201], &[180, 44, 255]); // the white cone
    cv2::circle(&mut blank, (SIDE / 2) as i64, (SIDE / 2) as i64, 18, 255); // the player marker
    let gray = cv::bgr2gray(&part);
    let mut cur = gray.to_f32(1.0);
    let (mut sum, mut n) = (0f64, 0usize);
    for (v, b) in cur.data.iter().zip(&blank.data) {
        if *b == 0 {
            sum += f64::from(*v);
            n += 1;
        }
    }
    let mean = if n > 0 { (sum / n as f64) as f32 } else { 0.0 };
    for (v, b) in cur.data.iter_mut().zip(&blank.data) {
        if *b != 0 {
            *v = mean;
        }
    }
    let Some(prev) = prev.replace(cur.clone()) else { return (None, false) };
    let (x, y, response) = cv2::phase_correlate(&prev, &cur, None::<&MatF>);
    if response < 0.08 || x.abs() + y.abs() > 24.0 {
        // open ground (a field, one path): nothing to measure a scroll by. A picture that hasn't changed means the
        // player stands still, not "unknown": the position is held instead of going stale.
        let (mut changed, mut n) = (0usize, 0usize);
        for ((a, b), m) in prev.data.iter().zip(&cur.data).zip(&blank.data) {
            if *m == 0 {
                changed += usize::from((a - b).abs() > STILL_LEVELS);
                n += 1;
            }
        }
        if n > 0 && (changed as f64) <= STILL_SHARE * n as f64 {
            return (Some((0.0, 0.0)), true);
        }
        return (None, false);
    }
    // the map scrolls the opposite way to the player; 1.2 minimap px per island map px
    (Some((-x / 1.2, -y / 1.2)), false)
}
