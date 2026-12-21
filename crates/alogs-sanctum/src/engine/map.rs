//! What the overlay shows: the full map lined up over the game's open map (doors, then the pan, one door or the last
//! pose, refined on the explored floor; features as the last resort), the island map, the on-screen and big maps; and
//! the party screen's difficulty. Port of Engine.cs's ShowMap, ShowIslandMap, ShowMini, ShowBig, HideMini,
//! ReadPartyScreen, MapScreenOpen, PanImage and SaveDebug (Dev switches off).

use super::{Core, GAME_LOG_SOURCE, OverlayFrame};
use crate::cv::{self, Interp, Mat, MatF};
use crate::cv2;
use crate::detectors::{self, Anchor};
use crate::lang;
use crate::layout_db::Layout;
use crate::vision::{self, MapPose, P2};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const PAN_SCALE: f64 = 0.25;
/// The player's place on the on-screen map is drawn faint once it is this old, and the map goes once it is this old
/// (seconds). Before 1.0.19 it stayed for a minute as if it were where the player is. OLD is longer than the game goes
/// without a new picture when the player stops or starts (0.2 to 0.5 s).
const OLD: f64 = 1.5;
/// ...and once looks at the minimap have come to no place for this long: two looks. (A picture that doesn't come at
/// all, as when the player stops or starts, is no such look: the place is then as new as anything known.) It was a
/// quarter second in 1.0.20, four looks: a player setting off at a ride from standing was 3.6 m on by the fourth,
/// whatever their speed had been (held-out set 21, once in 55,219 looks under a panel).
const UNPINNED: f64 = 0.14;
/// ...and, sooner, once the player may be this far (metres) from the place drawn meanwhile: as far as they go at the
/// speed of their last pinned places in the time since the last one, and as far again as the place carried on has
/// moved from it (`carried_is_near`). (Held-out set 9: by 1.0.20's quarter second alone the arrow was drawn full more
/// than 3 m from the player in 11 of 55,858 looks in the Sanctums and 10 of 21,600 on the island, every one a fifth
/// of a second after the last pin at a ride: the place drawn had stayed, the player had gone on 3.2 m.)
const CARRIED_FAR: f64 = 2.0;
/// The player's speed is taken over the pinned places of this long (seconds), and only once they span PIN_LEAST: from
/// one look to the next a place half a metre out reads as 7 m a second.
const PIN_SPAN: f64 = 0.4;
const PIN_LEAST: f64 = 0.15;

/// A place a look pinned, kept for the player's speed: where, and when (seconds).
pub(crate) fn pin(pins: &mut Vec<(P2, f64)>, at: P2, when: f64) {
    if pins.last().is_some_and(|p| p.1 == when) {
        return;
    }
    pins.push((at, when));
    pins.retain(|p| when - p.1 <= PIN_SPAN);
}

/// May the place drawn (`carried`, at `now`) still be drawn as where the player is, no look having pinned one since
/// the last of `pins`? (Map-art pixels; `px_per_metre` of that map.) Not when the speed is not known.
pub(crate) fn carried_is_near(pins: &[(P2, f64)], carried: P2, now: f64, px_per_metre: f64) -> bool {
    let (Some(first), Some(last)) = (pins.first(), pins.last()) else { return false };
    let over = last.1 - first.1;
    if over < PIN_LEAST {
        return false;
    }
    let metres = |a: P2, b: P2| (a.0 - b.0).hypot(a.1 - b.1) / px_per_metre.max(1.0);
    // (the way gone from pin to pin, not the straight line from the first to the last: across a turn the straight
    // line read a ride as 8 m a second, and the arrow stayed full 3.6 m from the player, twice in 55,219 looks under
    // a panel on held-out set 21)
    let gone: f64 = pins.windows(2).map(|w| metres(w[1].0, w[0].0)).sum();
    gone / over * (now - last.1).max(0.0) + metres(carried, last.0) <= CARRIED_FAR
}
const GONE: f64 = 6.0;
/// Longer than this without a party screen read and its next read is a new visit.
pub const PARTY_AWAY_SECONDS: f64 = 3.0;

fn since(t: Option<Instant>) -> f64 {
    t.map_or(f64::MAX, |t| t.elapsed().as_secs_f64())
}

fn dist(a: P2, b: P2) -> f64 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

/// The middle of the map screen, small and gray, for following pans (the title, zoom bar and edges don't move).
pub fn pan_image(frame: &Mat) -> MatF {
    let crop = frame.roi(frame.w / 8, frame.h / 8, frame.w * 3 / 4, frame.h * 3 / 4);
    let small = cv::resize(&cv::bgr2gray(&crop), 0, 0, PAN_SCALE, PAN_SCALE, Interp::Area);
    small.to_f32(1.0)
}

pub fn new_party_visit(last_seen: Option<Instant>, now: Instant) -> bool {
    last_seen.is_none_or(|t| now.saturating_duration_since(t).as_secs_f64() > PARTY_AWAY_SECONDS)
}

impl Core {
    /// Is the in-game map screen showing? `head`: the map title corner of the game window.
    pub fn map_screen_open(&self, head: &Mat) -> bool {
        let c = self.game.client;
        let f = 1.0 / vision::ui_scale(c.2 as usize, c.3 as usize);
        let small = cv::resize(head, 0, 0, f, f, Interp::Area);
        self.doors.is_map_open(&small, 0)
    }

    fn frame(&self, visible: bool, layout: Option<&Layout>, status: &str) -> OverlayFrame {
        OverlayFrame { client: self.game.client, visible, layout: layout.map(|l| l.number), difficulty: self.effective_difficulty(), status: status.into(), ..Default::default() }
    }

    /// The arrow drawn full? `me` is the place drawn and `sure` when a look last pinned one; `unpinned`: the last look
    /// came to no place, and `me` is the place carried on since (`carried_is_near`). A pinned place is kept here.
    fn carried_near(&mut self, me: Option<P2>, sure: Option<Instant>, unpinned: bool, layout: Option<&Layout>) -> bool {
        let (Some(m), Some(at), Some(l)) = (me, sure, layout) else { return true };
        if self.pins_on != Some(l.number) {
            (self.pins_on, self.pins_from) = (Some(l.number), at);
            self.pins.clear();
        }
        let seconds = |t: Instant| t.saturating_duration_since(self.pins_from).as_secs_f64();
        if !unpinned {
            pin(&mut self.pins, m, seconds(at));
            return true;
        }
        carried_is_near(&self.pins, m, seconds(Instant::now()), l.px_per_metre())
    }

    /// The on-screen map while the full map is closed, only while the minimap keeps finding the player.
    /// (The game sends no new picture for up to half a second when the player stops or starts: under OLD.)
    pub fn show_mini(&mut self) {
        let mut layout = self.shown_layout();
        let (mut me, mut when, mut floor) = (self.player, self.player_time, self.minimap.floor);
        // when the place was last one the minimap pinned: on the island the place is also carried on by the minimap's
        // scroll between pins (track_island), which over open water reads as standing still: that is no certain place
        let (mut sure, mut unpinned) = (self.player_time, self.unpinned_since);
        let island_map = self.settings().island_map;
        if self.on_island && island_map
            && let Some(isl) = self.db.island()
        {
            layout = Some(isl.clone());
            me = self.island_player;
            when = self.island_time;
            (sure, unpinned) = (self.island_sure, self.island_unpinned_since);
            floor = 0;
        }
        // outside the Sanctum the Sanctum map is wrong: step aside
        if self.outside_streak >= 3 && !island_map {
            self.mini_why(Some("outside the Sanctum, the island map turned off"));
            return self.hide_mini();
        }
        // The Sanctum just became known and no look has pinned a place in it yet: the map is up at once where the
        // player is expected (the door gone in by, or where the minimap had them as it told the layout), the arrow
        // faint until a look pins the place. Gone again after GONE with still no place, like any place that old.
        let mut expected = false;
        if !self.on_island && me.is_none() && layout.is_some() && self.hud_visible && self.in_run() && let Some(e) = self.expected {
            let shown = *self.expected_shown.get_or_insert_with(Instant::now);
            (me, when, sure, unpinned, expected) = (Some(e), None, Some(shown), None, true);
        }
        // while the HUD is up the last place stays a moment, drawn faint once it is older than a picture or two can
        // explain (OLD), and goes after GONE: where the player was is not where they are. Hidden in menus and on the map
        let fresh = me.is_some() && self.hud_visible && self.in_run() && since(sure) < GONE;
        if self.settings().mini_map_mode == "Off" || layout.is_none() || !fresh {
            let why = if self.settings().mini_map_mode == "Off" {
                "turned off in the settings".to_string()
            } else if layout.is_none() {
                "no layout known".to_string()
            } else if !self.in_run() {
                "no run on screen".to_string()
            } else if !self.hud_visible {
                "the game's HUD is not showing".to_string()
            } else if me.is_none() {
                "no place found yet".to_string()
            } else {
                format!("no place found for {GONE:.0} s")
            };
            self.mini_why(Some(&why));
            return self.hide_mini();
        }
        self.mini_why(None);
        self.sh.mini_showing.store(true, Ordering::SeqCst);
        // once for each time the player goes into a Sanctum: how long the map took to come up (seconds only)
        if !self.map_up_said && !self.on_island && let Some(entered) = self.sanctum_entered.filter(|_| self.game_log_place() == super::Place::Sanctum) {
            self.map_up_said = true;
            let (came, known) = (entered.elapsed().as_secs_f64(), self.layout_known_at.map(|k| k.saturating_duration_since(entered).as_secs_f64()));
            crate::log::write(&format!(
                "map: up {came:.1} s after going into the Sanctum{}; its layout was known {} (via {}); {}",
                self.sanctum_screen.map_or(String::new(), |s| format!(", {:.2} s after the game's screen came back", s.elapsed().as_secs_f64())),
                known.map_or("before".to_string(), |k| if k <= 0.0 { "before".to_string() } else { format!("after {k:.1} s") }),
                self.layout_source,
                if expected { "at the place expected, no look has pinned one yet" } else { "at a place a look pinned" }
            ));
        }
        let h = *self.sh.heading.lock().unwrap();
        let vel = if self.on_island { self.island_tracker.try_lock().map_or((0.0, 0.0), |t| t.velocity()) } else { self.minimap.velocity() };
        let near = expected || self.carried_near(me, sure, unpinned.is_some(), layout.as_ref());
        let f = OverlayFrame {
            player: me,
            player_fresh: !expected && near && since(sure) < OLD && unpinned.is_none_or(|u| u.elapsed().as_secs_f64() < UNPINNED),
            mini: true,
            floor,
            heading: h.current_heading(),
            velocity: Some(if expected { (0.0, 0.0) } else { vel }),
            stamp: when,
            camera: h.current_camera(),
            ..self.frame(true, layout.as_ref(), "")
        };
        self.emit(f);
    }

    /// Key held with the in-game map closed: a big map centred on the player, following them live (Sanctum only).
    pub fn show_big(&mut self) {
        let layout = self.shown_layout();
        let fresh = self.player.is_some() && since(self.player_time) < 60.0;
        let Some(layout) = layout.filter(|_| fresh) else {
            let f = self.frame(false, None, "");
            return self.emit(f);
        };
        let h = *self.sh.heading.lock().unwrap();
        let near = self.carried_near(self.player, self.player_time, self.unpinned_since.is_some(), Some(&layout));
        let f = OverlayFrame {
            player: self.player,
            // (the big map stays up for where the player was; the arrow is drawn faint once that is old)
            player_fresh: near && since(self.player_time) < OLD && self.unpinned_since.is_none_or(|u| u.elapsed().as_secs_f64() < UNPINNED),
            mini: true,
            floor: self.minimap.floor,
            heading: h.current_heading(),
            big: true,
            velocity: Some(self.minimap.velocity()),
            stamp: self.player_time,
            camera: h.current_camera(),
            ..self.frame(true, Some(&layout), "")
        };
        self.emit(f);
    }

    /// The game left the front or its window went: every map goes at once, whatever was thought to be showing. The
    /// owner's report (1.0.8, 13 Dec 2026): the map stayed up over other windows after an alt-tab; a hide sent only when
    /// the on-screen map was flagged as showing can miss a map that is up.
    pub fn hide_all(&mut self, why: &str) {
        self.was_in_front = false;
        self.sh.mini_showing.store(false, Ordering::SeqCst);
        self.sh.key_showing.store(false, Ordering::SeqCst);
        crate::log::write(&format!("{why}: hiding the map"));
        let f = OverlayFrame { client: self.game.client, ..Default::default() };
        self.emit(f);
    }

    /// One line in the log each time the on-screen map comes up or goes, with why it is not up: a report of "no
    /// map" is then answered by the log alone.
    fn mini_why(&mut self, why: Option<&str>) {
        if self.mini_said.as_deref() == why {
            return;
        }
        self.mini_said = why.map(str::to_string);
        crate::log::write(&match why {
            Some(w) => format!("on-screen map: not up ({w})"),
            None => format!("on-screen map: up ({})", self.current_layout.as_ref().map_or(if self.on_island { "the island".to_string() } else { "no layout".to_string() }, |l| format!("{} via {}", l.title(), self.layout_source))),
        });
    }

    pub fn hide_mini(&mut self) {
        if !self.sh.mini_showing.swap(false, Ordering::SeqCst) {
            return;
        }
        let f = OverlayFrame { client: self.game.client, ..Default::default() };
        self.emit(f);
    }

    /// Reads the party screen's difficulty; true while the party screen is up.
    pub fn read_party_screen(&mut self) -> bool {
        let c = self.game.client;
        let region = self.settings().party_goal_region;
        let rc = detectors::to_client(region, Anchor::TopCenter, c.2 as usize, c.3 as usize);
        if rc.2 < 20 || rc.3 < 10 {
            return false;
        }
        let goal = self.grab((rc.0 as i32, rc.1 as i32, rc.2 as i32, rc.3 as i32), false);
        let Some(d) = self.difficulty.detect_goal(&self.ocr, &goal) else { return false };
        // being on the party screen means any previous run is over
        if self.current_layout.is_some() && self.settings().forced_layout == 0 {
            self.reset_run();
        }
        self.difficulty_doubted = false;
        // the notice says the difficulty each time the party screen comes up, and whenever it changes there
        let now = Instant::now();
        let came_back = new_party_visit(self.party_seen, now);
        self.party_seen = Some(now);
        if Some(&d) != self.detected_difficulty.as_ref() || came_back {
            if Some(&d) != self.detected_difficulty.as_ref() {
                crate::log::write(&format!("difficulty: {d} (\"{}\")", self.difficulty.last_text));
            } else {
                crate::log::write(&format!("party screen again: {d}"));
            }
            self.detected_difficulty = Some(d.clone());
            self.sh.notify(&lang::f("{0} Mode chosen.", &[&lang::difficulty(Some(&d))]), Some(&d));
            self.sh.emit_status();
        }
        true
    }

    /// The full map: `frame` is the game window, or None when its map screen is known to be closed.
    pub fn show_map(&mut self, frame: Option<&Mat>) {
        let c = self.game.client;
        if frame.is_none() {
            self.doors.mark_closed();
        }
        let (island_map, forced) = {
            let s = self.settings();
            (s.island_map, s.forced_layout)
        };
        // out on the island the island map has door icons too (Sanctum entrances): the door method must not run
        if island_map
            && self.on_island
            && let Some(isl) = self.db.island().cloned()
        {
            if !self.show_island_map(frame, &isl) {
                let f = self.frame(false, None, "");
                self.emit(f);
            }
            return;
        }
        if !island_map && self.outside_streak >= 3 {
            let f = self.frame(false, None, "");
            return self.emit(f);
        }
        // a Sanctum the log names that no layout here has: no layout is matched to it, and the map says so
        if let Some(scene) = self.unmapped_scene() {
            let visible = self.in_run() && since(self.held_since) > 0.7;
            let status = lang::f("Sanctum {0} has no map in Sanctum Helper yet", &[&(scene - 20000)]);
            let f = self.frame(visible, None, &status);
            return self.emit(f);
        }
        let cands: Vec<Layout> = self.candidates();
        // every layout is checked (a difficulty read stale); in a tie the difficulty's own layouts win
        let all: Vec<Layout> = if forced == 0 { self.db.candidates(None).into_iter().cloned().collect() } else { self.all_candidates() };
        let tracked = self.current_layout.as_ref().filter(|_| since(self.sanctum_ok_time) < 10.0).map(|l| l.number);
        let diff = self.effective_difficulty();
        let favoured: Option<Vec<i64>> = if self.difficulty_doubted || diff.is_none() { None } else { Some(self.db.candidates(diff.as_deref()).iter().map(|l| l.number).collect()) };
        let mut arrow = None;
        let all_refs: Vec<&Layout> = all.iter().collect();
        let mut pose = frame.and_then(|f| self.doors.locate(f, &all_refs, &mut arrow, tracked, favoured.as_deref()));
        self.last_match_info = self.doors.last_info.clone();
        if pose.is_none()
            && all.len() > 1
            && self.doors.last_map_open
            && self.doors.last_orange.is_some()
            && self.doors.last_blue.is_some()
            && let (Some(cur), Some(f)) = (self.current_layout.clone(), frame)
        {
            pose = self.doors.locate(f, &[&cur], &mut arrow, None, None);
            if pose.is_some() {
                self.last_match_info += &format!(" | kept {}", cur.title());
            }
        }
        let log_match = self.last_match_log.is_none_or(|t| t.elapsed() > Duration::from_secs(1));
        if log_match {
            self.last_match_log = Some(Instant::now());
        }
        // 1. a first guess: both doors > the pan since the last frame > one door at the last zoom > the last pose
        // 2. refine it on the explored floor; feature matching is the last resort
        let door_pose = pose.clone();
        let mut guess = door_pose.clone();
        let mut src = if door_pose.is_some() { "doors" } else { "" };
        let pan_now = if self.doors.last_map_open { frame.map(pan_image) } else { None };
        if guess.is_none()
            && let (Some(pn), Some(pg), Some(pp)) = (&pan_now, &self.prev_gray, &self.prev_gray_pose)
            && (pg.w, pg.h) == (pn.w, pn.h)
        {
            let (sx, sy, response) = cv2::phase_correlate(pg, pn, None::<&MatF>);
            if response > 0.08 {
                guess = Some(MapPose { tx: pp.tx + sx / PAN_SCALE, ty: pp.ty + sy / PAN_SCALE, inliers: 30, rotation: 0.0, ..pp.clone() });
                src = "pan";
            }
        }
        if guess.is_none()
            && self.doors.last_map_open
            && (self.doors.last_orange.is_some() || self.doors.last_blue.is_some())
            && let Some(lp) = self.last_pose.clone()
            && self.current_layout.as_ref().is_none_or(|c| c.number == lp.layout)
            && let Some(l) = self.db.by_number(lp.layout)
        {
            let seen_img = match self.doors.last_blue {
                Some(bp) => l.blue().map(|r| (bp, r.img.clone())),
                None => l.orange().map(|r| (self.doors.last_orange.unwrap(), r.img.clone())),
            };
            if let Some((seen, img)) = seen_img {
                guess = Some(MapPose { tx: seen.0 - lp.scale * img[0], ty: seen.1 - lp.scale * img[1], inliers: 30, rotation: 0.0, ..lp });
                src = "one door";
            }
        }
        if guess.is_none() && self.doors.last_map_open && self.last_pose.is_some() {
            guess = self.last_pose.clone();
            src = "last";
        }
        // While the doors stay put the last fit holds (checked again every 1.5 s); while they move at the same zoom
        // the fit moves with them; once they stop somewhere new or the zoom changes, a new fit is made.
        let mut reused = false;
        // a pan / one-door guess the floor fit didn't confirm doesn't place the player
        let mut seed_ok = true;
        let door_o = self.doors.last_orange;
        if src == "doors"
            && let (Some(fit), Some(dp), Some(o), Some(bl), Some(fo), Some(fb)) = (self.fit.clone(), &door_pose, door_o, self.doors.last_blue, self.fit_o, self.fit_b)
            && fit.layout == dp.layout
        {
            let tol = 2.5 * vision::ui_scale(c.2 as usize, c.3 as usize); // door icons are found in 2 px steps
            let same_zoom = (dist(o, bl) / dist(fo, fb).max(1.0) - 1.0).abs() < 0.015;
            let still = dist(o, fo) <= tol;
            let moving = self.prev_door_o.is_some_and(|po| dist(o, po) > tol);
            if same_zoom && still && since(self.fit_at) < 1.5 {
                pose = Some(fit);
                reused = true;
                self.last_match_info += " | doors still: last fit";
            } else if same_zoom && !still && moving {
                pose = Some(MapPose { tx: fit.tx + o.0 - fo.0, ty: fit.ty + o.1 - fo.1, ..fit });
                reused = true;
                self.last_match_info += " | doors moving: last fit moved along";
            }
        }
        self.prev_door_o = if src == "doors" { door_o } else { None };
        if let (Some(g), true, false, Some(f)) = (guess.clone(), self.doors.last_map_open, reused, frame)
            && let Some(gl) = self.db.by_number(g.layout).cloned()
        {
            let sure = src == "doors";
            let mut refined = self.refiner.refine(f, &g, &gl, if sure { 0.06 } else { 0.15 }, if sure { 40 } else { 120 });
            let need = if sure { 0.5 } else { 0.45 };
            if (refined.is_none() || self.refiner.last_score < need) && !sure && self.last_wide_search.is_none_or(|t| t.elapsed() > Duration::from_millis(500)) {
                // zoomed or panned a lot since the last fit: search much wider (slower, so not every frame)
                self.last_wide_search = Some(Instant::now());
                refined = self.refiner.refine(f, &g, &gl, 0.45, 320);
            }
            if let Some(r) = refined.filter(|_| self.refiner.last_score >= need) {
                self.last_match_info += &format!(" | {src} + {}", self.refiner.last_info);
                if sure {
                    self.fit = Some(r.clone());
                    self.fit_o = self.doors.last_orange;
                    self.fit_b = self.doors.last_blue;
                    self.fit_at = Some(Instant::now());
                }
                pose = Some(r);
            } else if sure {
                pose = door_pose.clone();
                self.fit = None;
                self.last_match_info += &format!(" | doors only ({})", self.refiner.last_info);
            } else if src == "pan" || src == "one door" {
                pose = Some(g);
                seed_ok = false;
                self.last_match_info += &format!(" | {src} only ({})", self.refiner.last_info);
            } else {
                self.last_match_info += &format!(" | lost ({})", self.refiner.last_info);
            }
        }
        if pose.is_none()
            && self.doors.last_map_open
            && cands.len() == 1
            && let Some(f) = frame
        {
            let refs: Vec<&Layout> = cands.iter().collect();
            pose = self.matcher.match_map(f, &refs, self.last_pose.as_ref());
            self.last_match_info += &format!(" | features {}", self.matcher.last_info);
        }
        if let (Some(p), Some(pn)) = (&pose, pan_now) {
            self.prev_gray = Some(pn);
            self.prev_gray_pose = Some(p.clone());
        }
        if log_match {
            let what = match &pose {
                None => "no match".to_string(),
                Some(p) => format!("{} scale {:.3}", self.db.by_number(p.layout).map_or(String::new(), |l| l.title()), p.scale),
            };
            crate::log::write(&format!("map: {what} | {} | candidates {}", self.last_match_info, cands.iter().map(|x| x.number.to_string()).collect::<Vec<_>>().join(",")));
        }
        if let (Some(p), true, Some(a)) = (&pose, seed_ok, arrow)
            && p.inliers >= 30
        {
            // the yellow arrow on the full map is the most exact player position there is
            let pl = ((a.0 - p.tx) / p.scale, (a.1 - p.ty) / p.scale);
            self.player = Some(pl);
            self.player_time = Some(Instant::now());
            self.minimap.seed(pl);
        }
        if let Some(p) = &pose {
            self.last_pose = Some(p.clone());
            self.last_pose_time = Some(Instant::now());
            if forced == 0
                && self.layout_source != GAME_LOG_SOURCE
                && let Some(l) = self.db.by_number(p.layout).cloned()
            {
                self.lock_layout(&l, "map");
            }
        } else if self.last_pose.is_some() && self.doors.last_map_open && since(self.last_pose_time) < 0.4 {
            pose = self.last_pose.clone(); // brief miss (animation, cursor over the map): keep the last fit
        } else if self.settings().save_debug_frames
            && let Some(f) = frame
        {
            self.save_debug(f, "nomatch");
        }
        let layout: Option<Layout> = pose
            .as_ref()
            .and_then(|p| self.db.by_number(p.layout).cloned())
            .or_else(|| self.current_layout.clone())
            .or_else(|| if cands.len() == 1 { Some(cands[0].clone()) } else { None });
        let status = if let Some(p) = &pose {
            lang::f("{0}  ·  aligned", &[&self.db.by_number(p.layout).map_or(String::new(), |l| l.display_title())])
        } else if let Some(l) = &layout {
            lang::f("{0}  ·  open the full map to align", &[&l.display_title()])
        } else {
            match self.effective_difficulty() {
                None => lang::t("Open the in-game map. Tip: open the party screen once so I can read the difficulty."),
                Some(d) => lang::f("{0}: open the in-game map so I can find the layout", &[&lang::difficulty(Some(&d))]),
            }
        };
        let fresh = self.player.is_some() && since(self.player_time) < 5.0;
        // without the map on screen stay invisible for a moment: the key may just be part of normal play
        let visible = pose.is_some() || (self.in_run() && since(self.held_since) > 0.7);
        let h = *self.sh.heading.lock().unwrap();
        let f = OverlayFrame {
            pose,
            player: self.player,
            player_fresh: fresh,
            floor: self.refiner.floor,
            heading: h.current_heading(),
            ..self.frame(visible, layout.as_ref(), &status)
        };
        self.emit(f);
    }

    /// Full map on the island: feature matching against the island art. False when the screen isn't the island map.
    fn show_island_map(&mut self, frame: Option<&Mat>, isl: &Layout) -> bool {
        if !self.in_egg_heist() {
            self.on_island = false;
            let f = self.frame(false, Some(isl), "");
            self.emit(f);
            return true;
        }
        let mut arrow = None;
        if let Some(f) = frame {
            self.doors.locate(f, &[], &mut arrow, None, None); // map-open check + the player's arrow
        }
        let Some(f) = frame.filter(|_| self.doors.last_map_open) else {
            let fr = self.frame(false, Some(isl), "");
            self.emit(fr);
            return true;
        };
        let pose = self.matcher.match_map(f, &[isl], self.island_pose.as_ref());
        self.last_match_info = format!("island {}", self.matcher.last_info);
        if self.last_match_log.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) {
            self.last_match_log = Some(Instant::now());
            let what = pose.as_ref().map_or("no match".to_string(), |p| format!("island scale {:.3} inliers {}", p.scale, p.inliers));
            crate::log::write(&format!("map: {what} | {}", self.matcher.last_info));
        }
        let Some(pose) = pose.filter(|p| self.on_island || p.inliers >= 25) else { return false };
        self.island_pose = Some(pose.clone());
        if let Some(a) = arrow {
            let ip = ((a.0 - pose.tx) / pose.scale, (a.1 - pose.ty) / pose.scale);
            self.island_player = Some(ip);
            (self.island_time, self.island_sure, self.island_unpinned_since) = (Some(Instant::now()), Some(Instant::now()), None);
            self.island_tracker().seed(ip);
        }
        self.on_island = true;
        let fr = OverlayFrame { pose: Some(pose), player: self.island_player, player_fresh: true, ..self.frame(true, Some(isl), &lang::f("{0}  ·  aligned", &[&lang::t("Egg Heist island")])) };
        self.emit(fr);
        true
    }

    /// A debug picture (PNG) every 3 s at most; the newest 200 stay, info.txt starts over past 2 MB.
    pub fn save_debug(&mut self, frame: &Mat, tag: &str) {
        let info = self.matcher.last_info.clone();
        self.save_debug_with(frame, tag, &info);
    }

    /// As save_debug, with the line for info.txt given (the island tracker's, for an island minimap).
    pub fn save_debug_with(&mut self, frame: &Mat, tag: &str, info_line: &str) {
        if self.last_debug_save.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
            return;
        }
        self.last_debug_save = Some(Instant::now());
        let dir = crate::settings::dir().join("debug");
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(rd) = std::fs::read_dir(&dir) {
            let mut pics: Vec<(std::time::SystemTime, std::path::PathBuf)> = rd
                .filter_map(Result::ok)
                .filter(|e| e.path().extension().is_some_and(|x| x == "png"))
                .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
                .collect();
            pics.sort_by(|a, b| b.0.cmp(&a.0));
            for (_, p) in pics.into_iter().skip(199) {
                let _ = std::fs::remove_file(p);
            }
        }
        let info = dir.join("info.txt");
        if std::fs::metadata(&info).is_ok_and(|m| m.len() > 2_000_000) {
            let _ = std::fs::remove_file(&info);
        }
        let stamp = chrono::Local::now();
        let _ = write_png(&dir.join(format!("{}_{tag}.png", stamp.format("%Y%m%d_%H%M%S"))), frame);
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&info) {
            let _ = writeln!(f, "{} {tag} {info_line}", stamp.format("%H:%M:%S"));
        }
    }
}

/// A BGR (or gray) picture as PNG.
pub fn write_png(path: &std::path::Path, m: &Mat) -> Result<(), String> {
    let f = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), m.w as u32, m.h as u32);
    e.set_depth(png::BitDepth::Eight);
    let data: Vec<u8> = match m.c {
        1 => {
            e.set_color(png::ColorType::Grayscale);
            m.data.clone()
        }
        _ => {
            e.set_color(png::ColorType::Rgb);
            m.data.chunks_exact(m.c).flat_map(|p| [p[2], p[1], p[0]]).collect()
        }
    };
    e.write_header().and_then(|mut w| w.write_image_data(&data)).map_err(|e| e.to_string())
}

#[cfg(test)]
mod carried_tests {
    use super::*;

    /// Pins a look apart (15 a second) along x at `speed` metres a second, 6 px a metre; the last at 1.0 s.
    fn pins(speed: f64, looks: usize) -> Vec<(P2, f64)> {
        let mut all = vec![];
        for k in 0..looks {
            let t = 1.0 - (looks - 1 - k) as f64 / 15.0;
            pin(&mut all, (100.0 + speed * 6.0 * t, 50.0), t);
        }
        all
    }

    #[test]
    fn the_arrow_stays_full_only_while_the_player_cannot_be_far_from_it() {
        let last = |p: &[(P2, f64)]| p.last().unwrap().0;
        // standing: the place carried on is the place, for as long as it is asked
        let still = pins(0.0, 8);
        assert!(carried_is_near(&still, last(&still), 1.25, 6.0));
        // at a run (6 m a second) the place that stays is within 2 m for a third of a second
        let run = pins(6.0, 8);
        assert!(carried_is_near(&run, last(&run), 1.0 + 4.0 / 15.0, 6.0));
        assert!(!carried_is_near(&run, last(&run), 1.0 + 6.0 / 15.0, 6.0));
        // at a ride (12 m a second) for two looks, not three: by the third the player is 2.4 m on
        let ride = pins(12.0, 8);
        assert!(carried_is_near(&ride, last(&ride), 1.0 + 2.0 / 15.0, 6.0));
        assert!(!carried_is_near(&ride, last(&ride), 1.0 + 3.0 / 15.0, 6.0));
        // ...and less when the place carried on has itself moved from the last pin
        let moved = (last(&ride).0 - 6.0, 50.0);
        assert!(!carried_is_near(&ride, moved, 1.0 + 2.0 / 15.0, 6.0));
        // the speed not known (one pin, or pins too close in time to tell): not full
        assert!(!carried_is_near(&pins(6.0, 1), last(&run), 1.0, 6.0));
        assert!(!carried_is_near(&pins(6.0, 2), last(&run), 1.0, 6.0));
        assert!(!carried_is_near(&[], (0.0, 0.0), 1.0, 6.0));
        // across a turn the speed is that of the way gone, not of the straight line: a ride out and back
        let mut turn = vec![];
        for k in 0..7 {
            let t = 0.6 + k as f64 / 15.0;
            pin(&mut turn, (100.0 + 4.8 * (3 - (k as i32 - 3).abs()) as f64, 50.0), t);
        }
        assert_eq!(turn.first().unwrap().0, turn.last().unwrap().0);
        assert!(carried_is_near(&turn, turn.last().unwrap().0, 1.0 + 2.0 / 15.0, 6.0) && !carried_is_near(&turn, turn.last().unwrap().0, 1.0 + 3.0 / 15.0, 6.0));
        // only the pins of the last 0.4 s count, and a place pinned twice at one time counts once
        let mut all = pins(6.0, 20);
        assert!(all.len() == 7 && all[0].1 > 0.59);
        let again = *all.last().unwrap();
        pin(&mut all, again.0, again.1);
        assert_eq!(all.len(), 7);
    }
}
