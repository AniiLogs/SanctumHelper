//! The layout from the minimap (standard; the full map is the fallback). The player comes in at a known door (the
//! orange one, or the blue one when the island's blue door was gone in by), so each candidate layout gets a tracker
//! seeded at that door; the right one keeps matching as the player explores.
//! Rounds run in the background. Port of Engine.cs's ClearGuesses and GuessLayout, plus where-they-differ evidence:
//!
//! Two layouts can share their entrance (20038 and 20039 have the same entrance and exit in the game's
//! digong_config_data, build 4057889), so their minimap scores stay close for as long as the player is near it, and the
//! score margin alone (0.1) took 55 s in a player's run. Each round therefore also compares every two candidates where
//! their maps differ: with both maps placed where their trackers have the player, it counts the minimap's explored floor
//! that lies inside one layout's floor and inside the other's walls. The minimap draws only floor the player has seen,
//! so explored floor on a layout's wall speaks against that layout; floor not yet seen speaks for neither. A layout wins
//! this way only when the other has next to nothing on its side (see `Pair::favours`) and its own map explains the
//! floor seen (`decide`).
//!
//! Two guards make a wrong layout rarer than before, whichever way a layout wins: one whose walls lie under much of the
//! floor seen loses to one whose map explains it (`decide`), and no layout wins while another, walked the same way from
//! its own door, would show the same floor (`lookalike_of`): until the player reaches a part where they differ, the
//! minimap can't tell them apart, and the score margin between them is the trackers' noise.
//!
//! By-hand timings and checks on minimaps made from the map art: tests/guess_bench.rs.

use super::Core;
use crate::cv::{Mat, MatF};
use crate::cv2::{self, Kernel};
use crate::exact;
use crate::lang;
use crate::layout_db::Layout;
use crate::vision::{self, MapArtCache, MinimapTracker, P2};
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub type Guess = Arc<Mutex<(MinimapTracker, Vec<f64>)>>;

/// Scores a candidate needs before it is ranked.
pub const MIN_SCORES: usize = 4;
/// The best average needed to win, and the margin over the next that wins on scores alone (as before).
pub const WIN_SCORE: f64 = 0.55;
pub const WIN_MARGIN: f64 = 0.1;
/// Where-they-differ evidence, in minimap pixels at 1080p (the minimap disc is about 26,000): a round counts for a
/// layout with at least ROUND_MIN pixels on its side and at most 1/RATIO of that on the other's ...
const ROUND_MIN: f64 = 120.0;
/// ... and it wins over the other with TOTAL_MIN pixels on its side over their last PAIR_ROUNDS rounds compared,
/// RATIO times the other's, in at least ROUNDS_MIN of them, none of them for the other.
const TOTAL_MIN: f64 = 600.0;
const RATIO: f64 = 4.0;
const ROUNDS_MIN: u32 = 2;
const PAIR_ROUNDS: usize = 6;
/// Pixels this near a layout's floor edge count for neither side (the trackers place to a pixel or two).
const EDGE: usize = 5;
/// A candidate's map is compared only on rounds its tracker placed the player with at least this score: a tracker
/// that has lost the player would show walls under real floor and speak against its own layout.
const FIT_SCORE: f64 = 0.5;
/// The layout the evidence picks must score at most this much below the best average.
const NEAR_TOP: f64 = 0.03;
/// ... and its own map must explain the explored floor: at most MISFIT_MAX of it on its walls over its last
/// MISFIT_ROUNDS compared rounds (at least MISFIT_ROUNDS_MIN of them).
const MISFIT_MAX: f64 = 0.02;
const MISFIT_ROUNDS: usize = 6;
const MISFIT_ROUNDS_MIN: usize = 3;
/// A layout leaving this much of the explored floor on its walls loses to one that explains it (see `decide`).
const MISFIT_VETO: f64 = 0.1;
/// Evidence older than this many rounds (about 6 s) no longer counts.
const STALE_ROUNDS: u64 = 10;
/// A lookalike needs at least this much explored floor on its own floor to count (minimap px at 1080p).
const GHOST_MIN_FLOOR: f64 = 1500.0;

#[derive(Default)]
pub struct Guesses {
    pub map: BTreeMap<i64, Guess>,
    pub evidence: Arc<Mutex<Evidence>>,
    pub task: Option<JoinHandle<Round>>,
    next: Option<Instant>,
    started: Option<Instant>,
    whole_search: bool,
    widened: bool,
    /// The held-back layout last written to the log.
    held_said: i64,
    /// That a Sanctum these maps lack holds the win back has been written to the log.
    cautious_said: bool,
    lookalike_said: Option<(i64, i64)>,
    /// During a whole-layout search: the layout that won the last rounds on scores, and how many rounds in a row.
    streak: (i64, u32),
}

/// During a whole-layout search, a win on the score margin alone locks the layout only after this many rounds in a row
/// (about 2.5 s apart). That search runs when no layout fit from the door gone in by, which is also what a Sanctum
/// with no map here looks like: a player's report (1.0.6) in such a Sanctum (Chaos, the pool's scenes 20073-20080 have
/// no map yet) had no layout fit for 3.5 minutes, then a passing margin win locked Layout 38, which matched the minimap
/// at 0.09 a second later. The right layout, once found, keeps winning.
pub const WHOLE_SEARCH_WINS: u32 = 3;

/// One round's winner during a whole-layout search (`won`, 0 for none; `by_evidence`: won where the maps differ): may
/// it lock now? Keeps the `streak` of score wins in a row.
pub fn whole_search_lock(streak: &mut (i64, u32), won: i64, by_evidence: bool) -> bool {
    if won == 0 {
        *streak = (0, 0);
        return false;
    }
    if by_evidence {
        return true;
    }
    *streak = if streak.0 == won { (won, streak.1 + 1) } else { (won, 1) };
    streak.1 >= WHOLE_SEARCH_WINS
}

/// What two layouts' maps said where they differ, over their last PAIR_ROUNDS rounds compared: (explored floor on the
/// first's floor and the second's walls, and the other way round). Older rounds drop out, so what a tracker that had
/// not found the player yet said early on is soon forgotten.
#[derive(Clone, Debug, Default)]
pub struct Pair {
    pub rounds: VecDeque<(u64, f64, f64)>,
}

impl Pair {
    fn sums(&self) -> (f64, f64, u32, u32) {
        let counts = |me: f64, other: f64| me >= ROUND_MIN && me >= RATIO * other;
        self.rounds.iter().fold((0.0, 0.0, 0, 0), |s, &(_, a, b)| (s.0 + a, s.1 + b, s.2 + u32::from(counts(a, b)), s.3 + u32::from(counts(b, a))))
    }

    /// Has the first (`a` true) or the second clearly won?
    fn favours(&self, a: bool) -> bool {
        let (fa, fb, ra, rb) = self.sums();
        let (me, other, mine, theirs) = if a { (fa, fb, ra, rb) } else { (fb, fa, rb, ra) };
        me >= TOTAL_MIN && me >= RATIO * other && mine >= ROUNDS_MIN && theirs == 0
    }
}

/// Where-they-differ evidence for every two candidates (by layout number, the lower first), and how well each
/// candidate's own map explains the floor seen.
#[derive(Default, Debug)]
pub struct Evidence {
    pub pairs: BTreeMap<(i64, i64), Pair>,
    /// Per candidate, its last MISFIT_ROUNDS compared rounds: (round, explored floor on its floor, on its walls).
    pub fit: BTreeMap<i64, VecDeque<(u64, f64, f64)>>,
    /// Rounds weighed so far: what is older than STALE_ROUNDS no longer counts.
    pub round: u64,
    /// By the maps' colours: where each candidate has the player (map-art px), the one that stands out and for
    /// how many rounds in a row, and the way the camera looked.
    pub colours: BTreeMap<i64, P2>,
    pub ahead: (i64, f64),
    /// Since when, for how many looks in a row, a layout has stood out clearly (and which); when the last round that
    /// counted for `ahead` was.
    pub clearly: Option<(f64, u32, i64)>,
    pub last_round: Option<f64>,
    pub cone: Option<f64>,
    /// Rounds the colours were compared, and what the last one said: how far off the best one's map is where it has art
    /// and in all, and the next one's.
    pub colour_rounds: u32,
    /// When the colours were first compared (vision::now).
    pub begun: Option<f64>,
    pub said: (f64, f64, f64),
    /// The shapes alone, as before (measure.rs).
    pub shapes_only: bool,
    /// The game's pools name a Sanctum none of these maps is (LayoutDb::unmapped): the layout ahead may only be the
    /// one most like it. It is taken only by its colours, and only once it has stayed ahead over CAUTIOUS_FAR of the
    /// player's way; where it took the lead.
    pub cautious: bool,
    pub ahead_from: Option<P2>,
    /// The last round's fits, the best first.
    pub fits: Vec<(i64, exact::Fit)>,
    /// When each candidate's place (`colours`) was last told (vision::now).
    pub placed: BTreeMap<i64, f64>,
    /// A layout that is no candidate (another difficulty's) got as far ahead as a winner must.
    pub other_ahead: Option<i64>,
    /// No layout fit from the door gone in by: whole layouts are searched (guess_layout's restart).
    pub whole: bool,
}

impl Evidence {
    /// One round by the colours at time `t` (seconds): layout `n` fits best, standing out clearly, by less, or not.
    /// Is it far enough ahead to win, and did its lead begin with this round?
    ///
    /// As before 1.0.21, a clear round counts for two, one by less for one, and six win: counted on rounds ROUND_APART
    /// apart, as rounds then were. Rounds now come as fast as the looks do, and the looks in between are neither
    /// counted nor do they break the count: six looks in a blink are not six rounds. New is the win at once: clearly
    /// ahead at CLEARLY.0 looks in a row over CLEARLY.1 seconds (measure.rs `rounds`: a look that stood out clearly
    /// was the right layout's every time, on four sets of walks). Not while a Sanctum these maps lack may be the one
    /// (`cautious`): then only as before.
    pub fn stood_out(&mut self, n: i64, clear: bool, less: bool, t: f64) -> (bool, bool) {
        let counted = self.last_round.is_none_or(|last| t - last >= ROUND_APART - 1e-6);
        let mut begins = false;
        if counted {
            self.last_round = Some(t);
            let so_far = if self.ahead.0 == n { self.ahead.1 } else { 0.0 };
            begins = so_far == 0.0;
            self.ahead = (n, if clear { so_far + 2.0 } else if less { so_far + 1.0 } else { 0.0 });
        }
        self.clearly = clear.then(|| self.clearly.filter(|c| c.2 == n).map_or((t, 1, n), |(since, looks, _)| (since, looks + 1, n)));
        let at_once = !as_1020() && !self.cautious && self.clearly.is_some_and(|(since, looks, _)| looks >= CLEARLY.0 && t - since >= CLEARLY.1 - 1e-6);
        ((counted && self.ahead.0 == n && self.ahead.1 >= 6.0) || at_once, begins)
    }

    fn add_fit(&mut self, n: i64, on: f64, off: f64) {
        let r = self.round;
        let f = self.fit.entry(n).or_default();
        f.push_back((r, on, off));
        if f.len() > MISFIT_ROUNDS {
            f.pop_front();
        }
    }

    fn fresh(&self, r: u64) -> bool {
        r + STALE_ROUNDS > self.round
    }

    /// The share of the explored floor that lay on the layout's walls over its last compared rounds (recent ones
    /// only), and how many rounds that is (None without any).
    pub fn misfit(&self, n: i64) -> Option<(f64, usize)> {
        let f: Vec<&(u64, f64, f64)> = self.fit.get(&n)?.iter().filter(|x| self.fresh(x.0)).collect();
        if f.is_empty() {
            return None;
        }
        let (on, off) = f.iter().fold((0.0, 0.0), |a, x| (a.0 + x.1, a.1 + x.2));
        Some((if on + off > 0.0 { off / (on + off) } else { 0.0 }, f.len()))
    }

    fn add(&mut self, a: i64, b: i64, for_a: f64, for_b: f64) {
        let (key, fa, fb) = if a < b { ((a, b), for_a, for_b) } else { ((b, a), for_b, for_a) };
        let r = self.round;
        let p = self.pairs.entry(key).or_default();
        p.rounds.push_back((r, fa, fb));
        if p.rounds.len() > PAIR_ROUNDS {
            p.rounds.pop_front();
        }
    }

    /// A new round: what is older than STALE_ROUNDS goes (a pair or a candidate not compared for a while says
    /// nothing about now).
    fn tick(&mut self) {
        self.round += 1;
        let keep = |r: u64, now: u64| r + STALE_ROUNDS > now;
        let now = self.round;
        for p in self.pairs.values_mut() {
            p.rounds.retain(|x| keep(x.0, now));
        }
        for f in self.fit.values_mut() {
            f.retain(|x| keep(x.0, now));
        }
    }

    /// Has layout `a` clearly won over `b`?
    pub fn favours(&self, a: i64, b: i64) -> bool {
        let key = (a.min(b), a.max(b));
        self.pairs.get(&key).is_some_and(|p| p.favours(a < b))
    }

    /// (pixels for a, pixels for b).
    pub fn tally(&self, a: i64, b: i64) -> (f64, f64) {
        let key = (a.min(b), a.max(b));
        self.pairs.get(&key).map_or((0.0, 0.0), |p| {
            let (fa, fb, _, _) = p.sums();
            if a < b { (fa, fb) } else { (fb, fa) }
        })
    }

    pub fn clear(&mut self) {
        self.pairs.clear();
        self.fit.clear();
        self.colours.clear();
        self.placed.clear();
        self.ahead = (0, 0.0);
        (self.clearly, self.last_round) = (None, None);
        self.ahead_from = None;
        self.colour_rounds = 0;
        self.begun = None;
    }
}

/// One round's outcome.
#[derive(Default, Debug)]
pub struct Round {
    /// The layout that won (0: none yet).
    pub won: i64,
    /// Won on where-they-differ evidence (not on the score margin alone).
    pub by_evidence: bool,
    /// The layout the score margin alone would have taken, held back because its map leaves explored floor on its walls
    /// while another explains it (0: none).
    pub held: i64,
    /// (winner, lookalike): a win held back because another layout, walked the same way from its own door, explains the
    /// floor seen as well.
    pub lookalike: Option<(i64, i64)>,
    pub prune: Vec<i64>,
    /// Candidates with enough scores, best average first.
    pub ranked: Vec<(i64, f64)>,
    /// Time spent on the where-they-differ evidence this round (the rest is the trackers' own looks).
    pub evidence_time: Duration,
    /// The colours were asked alone and said nothing yet: the next round may start on the next picture.
    pub quick: bool,
    /// A layout of another difficulty the colours put as far ahead as a winner (`Evidence::other_ahead`).
    pub other: Option<i64>,
}

fn avg(v: &[f64]) -> f64 {
    if v.is_empty() { 0.0 } else { v.iter().sum::<f64>() / v.len() as f64 }
}

/// 1 where a floor window is surely floor (or surely not, `floor` false), EDGE px in from its edges.
fn inside(win: &MatF, floor: bool) -> Mat {
    let m = Mat { w: win.w, h: win.h, c: 1, data: win.data.iter().map(|&v| if (v >= 0.5) == floor { 255 } else { 0 }).collect() };
    cv2::erode(&m, &Kernel::rect(2 * EDGE + 1, 2 * EDGE + 1))
}

/// Adds what this minimap says where each two candidates differ. `wins`: each candidate's floor window at its tracker's
/// fix (None without a fix this round). Cheap: a few erosions and counts over the 1080p minimap per candidate and pair.
fn weigh(ev: &mut Evidence, floor: &Mat, disc: &Mat, wins: &[(i64, Option<MatF>)]) {
    let seen: Vec<bool> = floor.data.iter().zip(&disc.data).map(|(f, d)| *f != 0 && *d != 0).collect();
    let parts: Vec<(i64, Mat, Mat)> = wins
        .iter()
        .filter_map(|(n, w)| {
            let w = w.as_ref()?;
            (w.w == floor.w && w.h == floor.h).then(|| (*n, inside(w, true), inside(w, false)))
        })
        .collect();
    for (n, a_in, a_out) in &parts {
        let (mut on, mut off) = (0usize, 0usize);
        for k in 0..seen.len() {
            if seen[k] {
                if a_in.data[k] != 0 {
                    on += 1;
                } else if a_out.data[k] != 0 {
                    off += 1;
                }
            }
        }
        ev.add_fit(*n, on as f64, off as f64);
    }
    for i in 0..parts.len() {
        for j in i + 1..parts.len() {
            let (a, a_in, a_out) = &parts[i];
            let (b, b_in, b_out) = &parts[j];
            let (mut fa, mut fb) = (0usize, 0usize);
            for k in 0..seen.len() {
                if seen[k] {
                    if a_in.data[k] != 0 && b_out.data[k] != 0 {
                        fa += 1;
                    } else if b_in.data[k] != 0 && a_out.data[k] != 0 {
                        fb += 1;
                    }
                }
            }
            ev.add(*a, *b, fa as f64, fb as f64);
        }
    }
}

/// The winner, if any. On scores alone (as before): the best average WIN_SCORE+ and WIN_MARGIN over the next. On
/// evidence: a layout scoring WIN_SCORE+ and within NEAR_TOP of the best, whose own map explains the explored floor
/// (MISFIT_MAX), and that the where-they-differ evidence puts above every candidate within twice WIN_MARGIN of the
/// best: twice, so that a right layout whose tracker briefly lost the player and dropped just past the margin still
/// has to be beaten on evidence, not merely outscored.
///
/// Neither way wins for a layout whose map leaves MISFIT_VETO+ of the explored floor on its walls while another
/// candidate's map explains it (MISFIT_MAX): the scores can favour a wrong layout when the right one's tracker has lost
/// the player, and the floor seen still tells. With no candidate explaining it (a minimap the art doesn't match well)
/// this never holds a decision up.
pub fn decide(ranked: &[(i64, f64)], ev: &Evidence) -> (i64, bool) {
    let Some(&(top, best)) = ranked.first() else { return (0, false) };
    let explains = |n: i64| ev.misfit(n).is_some_and(|(m, rounds)| m <= MISFIT_MAX && rounds >= MISFIT_ROUNDS_MIN);
    let vetoed = |n: i64| {
        ev.misfit(n).is_some_and(|(m, rounds)| m >= MISFIT_VETO && rounds >= MISFIT_ROUNDS_MIN) && ranked.iter().any(|x| x.0 != n && explains(x.0))
    };
    let close: Vec<(i64, f64)> = ranked.iter().copied().filter(|x| x.1 > best - WIN_MARGIN).collect();
    if best >= WIN_SCORE && close.len() == 1 {
        return if vetoed(top) { (0, false) } else { (top, false) };
    }
    let rivals: Vec<(i64, f64)> = ranked.iter().copied().filter(|x| x.1 > best - 2.0 * WIN_MARGIN).collect();
    for &(n, s) in &close {
        // its own map explains what was seen: hardly any explored floor on its walls, over enough rounds
        if s >= WIN_SCORE && s >= best - NEAR_TOP && explains(n) && rivals.iter().all(|&(m, _)| m == n || ev.favours(n, m)) {
            return (n, true);
        }
    }
    (0, false)
}

/// Tells a layout taken by the minimap that is not the one the player is in, while the game's pools name a Sanctum
/// none of these maps is (`LayoutDb::unmapped`: then the layout most like it wins). Where the two are built alike its
/// map fits and places are said; elsewhere no place is said, and nowhere the tracker searches does its map fit: not in
/// three slices of the minimap (exact::Look::slices), not where it has art, though most of the minimap is map there.
/// Seconds of that are counted against seconds with a place said; DISPROVEN of them ahead and the layout is dropped.
///
/// Only then: on 256 walks through the right layouts this dropped none, on 62 through a wrong one 56 (after 8 s); but
/// with a quarter of the minimap under a panel and thirty marks on it, it dropped the right layout in 36 of 128
/// (measure.rs, sets 0 to 2). With every Sanctum of the pools on the maps a wrong layout is too rare to risk that.
#[derive(Default)]
pub struct Disproof {
    ahead: f64,
}

/// A look with no place said counts against the layout when its map is off by this many grey levels at best (in three
/// slices, and where it has art) with at least this much of the minimap map there; this many seconds of such looks
/// ahead of the looks with a place disprove it.
const OFF_ALL_ROUND: f64 = 4.5;
const MAP_SHOWS: f64 = 0.5;
const DISPROVEN: f64 = 2.0;
/// A disproven layout is not tried again for this many seconds.
const BANNED: u64 = 90;

impl Disproof {
    /// One look `dt` seconds after the last: a place said, or how the map fits at best anywhere the tracker searched
    /// (in three slices; where it has art, and how much of the minimap is map at the best place; `nowhere`: nothing
    /// fits at all). True when the layout is disproven.
    pub fn look(&mut self, dt: f64, said: bool, fits_in_three: Option<f64>, (over, map): (f64, f64), nowhere: bool) -> bool {
        let dt = dt.clamp(0.0, 1.0);
        if said {
            self.ahead = (self.ahead - dt).max(0.0);
        } else if nowhere || fits_in_three.is_some_and(|f| (OFF_ALL_ROUND..11.9).contains(&f) && over >= OFF_ALL_ROUND && map >= MAP_SHOWS) {
            self.ahead += dt;
        }
        self.ahead >= DISPROVEN
    }

    pub fn clear(&mut self) {
        self.ahead = 0.0;
    }
}

/// How far off the colours of a layout's map may be to win by them, and how much further off the next candidate's must
/// be: by this many times and levels (exact.rs Fit::off), three rounds in a row; or by less, six in a row.
const COLOURS: (f64, f64, f64) = (7.0, 1.2, 0.5);
const COLOURS_LESS: (f64, f64, f64) = (7.5, 1.1, 0.3);
/// What a round counts for is measured against rounds this far apart (seconds), as they were before 1.0.21.
const ROUND_APART: f64 = 0.6;
/// A layout clearly ahead (COLOURS) at this many looks in a row, over at least this many seconds, wins at once.
const CLEARLY: (u32, f64) = (3, 0.2);
/// A layout of another difficulty clearly ahead at this many looks in a row, over this many seconds, says the
/// difficulty was read wrong: every layout is then tried.
const OTHER: (u32, f64) = (8, 0.5);
/// With a Sanctum in the game's pools that these maps lack (`Evidence::cautious`), a layout must stay ahead over this
/// much of the player's way (map-art px; 50 m): past the rooms it may share with the one that is missing.
const CAUTIOUS_FAR: f64 = 300.0;
/// For this long (seconds) the colours are asked alone, a round on every new picture: they mostly know at once, and the
/// shapes of every candidate take half a second of a core a round, and their art some 400 MB. (It was five rounds 0.6 s
/// apart.) After that a round every 0.6 s, as before.
const COLOURS_ALONE: f64 = 3.0;
/// How far anyone gets between two rounds (map-art px), and from the door before the first.
const ROUND_REACH: f64 = 130.0;
/// ...between rounds a moment apart: this far from where the layout last had the player and this much a second (as
/// vision.rs has it for its own tracker), never more than ROUND_REACH.
const ROUND_NEAR: (f64, f64) = (40.0, 100.0);
/// A round's maps are compared on this many threads at once.
const ROUND_THREADS: usize = 3;

// For measure.rs: each map searched as far around every round as 1.0.20 searched it.
#[cfg(test)]
thread_local!(pub static AS_1020: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

fn as_1020() -> bool {
    #[cfg(test)]
    return AS_1020.get();
    #[cfg(not(test))]
    false
}

/// The layout by the colours of its map: each candidate's is laid under the minimap near where the player would be on
/// it, gone in by its door, and one must fit clearly better than all others. Layouts that look the same around there
/// (shared entrances, the same room used twice) fit alike, so nothing is said until the player gets to where they
/// differ. `others`: the layouts that are no candidates (another difficulty's) and where their doors are. They can't win,
/// but one that fits as well says the difficulty was read wrong: then nobody wins by this, and the widening in
/// guess_layout brings it in. None when there is nothing to compare, 0 when none stands out yet.
pub fn colours_round(live: &[(i64, Layout, Guess)], others: &[(Layout, P2)], ev: &Mutex<Evidence>, arts: &MapArtCache, shot: &Mat, ui: f64) -> Option<i64> {
    let mut ev = ev.lock().unwrap();
    if ev.shapes_only {
        return None;
    }
    ev.cone = exact::camera(shot, ev.cone);
    let look = exact::Look::new(shot, ui, 1.0, Some(ev.cone?));
    if !look.useful() || live.len() + others.len() < 2 {
        return None;
    }
    let t = vision::now();
    // each layout: near where it last had the player, as far as anyone gets since then (from its door before that)
    let candidates = live.iter().filter_map(|(_, l, g)| Some((l, g.lock().unwrap().0.seed_spot?)));
    let asked: Vec<(&Layout, P2, f64)> = candidates
        .chain(others.iter().map(|(l, d)| (l, *d)))
        .map(|(l, door)| {
            let near = ev.colours.get(&l.number).copied().unwrap_or(door);
            let reach = ev.placed.get(&l.number).filter(|_| !as_1020()).map_or(ROUND_REACH, |at| (ROUND_NEAR.0 + ROUND_NEAR.1 * (t - at).max(0.0)).min(ROUND_REACH));
            (l, near, reach)
        })
        .collect();
    // (a few at once: thirty to forty maps at 5 ms each would be most of the time a win takes)
    let next = AtomicUsize::new(0);
    let fit_one = |(l, near, reach): &(&Layout, P2, f64)| -> Option<(i64, exact::Fit)> {
        // the ground floor, where both doors are
        let sheet = arts.sheet(l, 0)?;
        let at = (near.0 * sheet.size, near.1 * sheet.size);
        let f = if as_1020() { *look.places_around(&sheet, at, (reach * sheet.size) as i32).first()? } else { look.best_place(&sheet, at, (reach * sheet.size) as i32)? };
        Some((l.number, exact::Fit { at: (f.at.0 / sheet.size, f.at.1 / sheet.size), ..f }))
    };
    let mut fits: Vec<(i64, exact::Fit)> = std::thread::scope(|s| {
        let work = || {
            let mut mine = vec![];
            while let Some(a) = asked.get(next.fetch_add(1, Ordering::Relaxed)) {
                mine.extend(fit_one(a));
            }
            mine
        };
        let helpers: Vec<_> = (1..ROUND_THREADS.min(asked.len())).map(|_| s.spawn(move || { super::steps_behind(); work() })).collect();
        let mut all = work();
        helpers.into_iter().for_each(|h| all.extend(h.join().unwrap_or_default()));
        all
    });
    // (the same order whichever thread was first: by how far off, then by number)
    fits.sort_by(|a, b| a.1.off.total_cmp(&b.1.off).then(a.0.cmp(&b.0)));
    let &(n, best) = fits.first()?;
    // the player went where the best one says; one that doesn't fit at all keeps its last place
    for (n, f) in &fits {
        if f.off <= best.off * 1.5 + 1.0 {
            ev.colours.insert(*n, f.at);
            ev.placed.insert(*n, t);
        }
    }
    let next = fits.get(1).map_or(f64::MAX, |f| f.1.off);
    ev.said = (best.over, best.off, next);
    ev.fits.clone_from(&fits);
    let stands_out = |(over, times, more): (f64, f64, f64)| best.over <= over && best.followed() && next >= best.off * times && next >= best.off + more;
    let (clear, less) = (stands_out(COLOURS), stands_out(COLOURS_LESS));
    ev.colour_rounds += 1;
    ev.begun.get_or_insert(t);
    let (ahead, from_here) = ev.stood_out(n, clear, less, t);
    // One that is no candidate clearly ahead for OTHER.0 looks in a row over OTHER.1 seconds: the difficulty was read
    // wrong. (Only clearly, and for longer than a candidate needs: by the count of rounds 0.6 s apart one got ahead,
    // under a panel and thirty marks, that was not the Sanctum; measure.rs `known`, hard.)
    // Not while a Sanctum these maps lack may be the one: another difficulty's layout built like it would be clearly
    // ahead just so (measure.rs `known`, the right layout left out: two of 14 walks took one this way).
    if !ev.cautious && !live.iter().any(|x| x.0 == n) && ev.clearly.is_some_and(|(since, looks, _)| looks >= OTHER.0 && t - since >= OTHER.1 - 1e-6) {
        ev.other_ahead = Some(n);
    }
    if from_here || ev.ahead_from.is_none() {
        ev.ahead_from = Some(best.at);
    }
    let gone = ev.ahead_from.map_or(0.0, |f| (best.at.0 - f.0).hypot(best.at.1 - f.1));
    if !ahead || (ev.cautious && gone < CAUTIOUS_FAR) {
        return Some(0);
    }
    let Some(winner) = live.iter().find(|x| x.0 == n) else { return Some(0) };
    winner.2.lock().unwrap().0.seed(best.at);
    Some(n)
}

/// One round over the live candidates: each tracker looks at the minimap, then the scores and the evidence decide.
pub fn play_round(live: &[(i64, Layout, Guess)], others: &[(Layout, P2)], ev: &Mutex<Evidence>, arts: &MapArtCache, shot: &Mat, ui: f64) -> Round {
    match colours_round(live, others, ev, arts, shot, ui) {
        Some(0) if ev.lock().unwrap().other_ahead.is_some() => return Round { quick: true, other: ev.lock().unwrap().other_ahead.take(), ..Round::default() },
        Some(0) if ev.lock().unwrap().begun.is_some_and(|b| vision::now() - b < COLOURS_ALONE) => return Round { quick: true, ..Round::default() },
        // (no win by the shapes while a Sanctum of the pools is missing here: they tell look-alikes apart worse)
        Some(0) | None if ev.lock().unwrap().cautious => return Round::default(),
        // (nor with one candidate and others beside it, as when the level's bundle holds one Sanctum of this
        // difficulty: alone, its shapes would win on their score without the others being asked)
        Some(0) | None if live.len() < 2 && !others.is_empty() => return Round::default(),
        Some(0) | None => {}
        Some(won) => return Round { won, by_evidence: true, ranked: vec![(won, 1.0)], ..Round::default() },
    }
    let mut found: Vec<(i64, bool)> = Vec::with_capacity(live.len());
    for (n, l, g) in live {
        let mut g = g.lock().unwrap();
        let got = g.0.locate(shot, l, ui);
        // nothing to compare on this frame: it says nothing about the layout
        if g.0.last_info.starts_with("minimap: too little") {
            return Round::default();
        }
        let s = g.0.last_score;
        g.1.push(s);
        if g.1.len() > 8 {
            g.1.remove(0);
        }
        // compared only while its tracker holds the player well: this round and the one before
        let steady = g.1.len() >= 2 && g.1[g.1.len() - 2..].iter().all(|&x| x >= FIT_SCORE);
        found.push((*n, got.is_some() && steady));
    }
    let mut ranked: Vec<(i64, f64)> = live
        .iter()
        .filter_map(|(n, _, g)| {
            let s = &g.lock().unwrap().1;
            (s.len() >= MIN_SCORES).then(|| (*n, avg(s)))
        })
        .collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    // where-they-differ evidence among the candidates still in it (a fixed position this round, near the best)
    let t0 = Instant::now();
    let best = ranked.first().map_or(0.0, |x| x.1);
    let contending = |n: i64| ranked.iter().any(|x| x.0 == n && x.1 > best - 2.0 * WIN_MARGIN);
    let (floor, disc) = vision::minimap_floor_1080(shot, ui);
    let wins: Vec<(i64, Option<MatF>)> = live
        .iter()
        .zip(&found)
        .filter(|((n, _, _), (_, ok))| *ok && contending(*n))
        .map(|((n, l, g), _)| (*n, g.lock().unwrap().0.floor_window(l, floor.w, floor.h)))
        .collect();
    let mut ev = ev.lock().unwrap();
    ev.tick();
    weigh(&mut ev, &floor, &disc, &wins);
    let evidence_time = t0.elapsed();
    if ranked.is_empty() {
        return Round { evidence_time, ..Round::default() };
    }
    // drop layouts that clearly don't fit, so rounds stay cheap with 30 candidates
    let prune: Vec<i64> = if ranked.len() > 3 { ranked.iter().skip(3).filter(|x| x.1 < 0.25 && ranked[0].1 - x.1 > 0.25).map(|x| x.0).collect() } else { vec![] };
    let (won, by_evidence) = decide(&ranked, &ev);
    let whole = ev.whole;
    let held = if won == 0 && ranked[0].1 >= WIN_SCORE && ranked.get(1).is_none_or(|x| ranked[0].1 - x.1 >= WIN_MARGIN) { ranked[0].0 } else { 0 };
    drop(ev);
    // the last word: no other candidate may explain the floor seen as well, had the player walked the same way from
    // its own door (a lookalike around the entrance; 20038 and 20039 share theirs)
    let t1 = Instant::now();
    let lookalike = if won != 0 { lookalike_of(live, won, &floor, &disc) } else { None };
    let evidence_time = evidence_time + t1.elapsed();
    // Once the colours have pinned a place on this screen (they have on the island, before any Sanctum), the shapes
    // don't choose a layout the colours can't tell yet: the colours read it right, and the shapes took a wrong one at
    // times (measure.rs `known`, under a panel and thirty marks: after 16 to 48 s). They still do when no layout fits
    // from the door at all and whole layouts are searched (`whole`): the player is somewhere the colours don't look.
    let colours_first = vision::colours_proven() && !whole;
    let won = if lookalike.is_some() || colours_first { 0 } else { won };
    Round { won, by_evidence, held, lookalike, prune, ranked, evidence_time, quick: false, other: None }
}

/// Explored floor on a window's floor and on its walls (EDGE px in from the edges), inside the disc.
fn on_off(floor: &Mat, disc: &Mat, win: &MatF) -> (f64, f64) {
    let (a_in, a_out) = (inside(win, true), inside(win, false));
    let (mut on, mut off) = (0usize, 0usize);
    for k in 0..floor.data.len() {
        if floor.data[k] != 0 && disc.data[k] != 0 {
            if a_in.data[k] != 0 {
                on += 1;
            } else if a_out.data[k] != 0 {
                off += 1;
            }
        }
    }
    (on as f64, off as f64)
}

/// Another candidate whose map, with the player gone from its door the way the winner's tracker has them gone from
/// the winner's, explains the minimap's explored floor about as well as the winner's own map does: a lookalike the
/// minimap can't tell from the winner yet. (winner, lookalike).
fn lookalike_of(live: &[(i64, Layout, Guess)], won: i64, floor: &Mat, disc: &Mat) -> Option<(i64, i64)> {
    let (_, wl, wg) = live.iter().find(|x| x.0 == won)?;
    let (moved, s, fl, own) = {
        let mut g = wg.lock().unwrap();
        let (p, s, seed) = (g.0.last_position()?, g.0.scale()?, g.0.seed_spot?);
        let fl = g.0.floor;
        let win = g.0.floor_window_at(wl, p, s, fl, floor.w, floor.h)?;
        ((p.0 - seed.0, p.1 - seed.1), s, fl, on_off(floor, disc, &win))
    };
    let share = |(on, off): (f64, f64)| if on + off > 0.0 { off / (on + off) } else { 1.0 };
    let own = share(own);
    for (n, l, g) in live {
        if *n == won {
            continue;
        }
        let mut g = g.lock().unwrap();
        let Some(seed) = g.0.seed_spot else { continue };
        let ghost = (seed.0 + moved.0, seed.1 + moved.1);
        let Some(win) = g.0.floor_window_at(l, ghost, s, fl, floor.w, floor.h) else { continue };
        let (on, off) = on_off(floor, disc, &win);
        if on >= GHOST_MIN_FLOOR && share((on, off)) <= MISFIT_MAX.max(own + 0.01) {
            return Some((won, *n));
        }
    }
    None
}

impl Core {
    /// May the player be in a Sanctum these maps lack (`LayoutDb::unmapped`)? `difficulty`: the one played, None when
    /// it is not known or in doubt.
    pub fn missing_sanctum_possible(&self, difficulty: Option<&str>) -> bool {
        // (with the bundle the game's log named for this Sanctum: only one of that bundle's)
        match self.bundle() {
            Some(b) => b.iter().any(|s| self.db.unmapped_on(*s, difficulty)),
            None => self.db.unmapped_for(difficulty),
        }
    }

    /// True while the layout is being worked out from the minimap.
    pub fn identifying_layout(&self) -> bool {
        self.current_layout.is_none() && !self.guesses.is_empty()
    }

    pub fn clear_guesses(&mut self) {
        let had = !self.guesses.is_empty();
        self.guesses.map.clear();
        self.guesses.task = None;
        self.guesses.evidence = Arc::default();
        if had {
            self.sh.emit_status();
        }
    }

    fn new_guess(&self, l: &Layout) -> Guess {
        let mut t = MinimapTracker::new(self.arts.clone());
        // their scores are compared by the shapes' measure; the colours have a round of their own (colours_round)
        t.colours = false;
        if let Some(e) = self.entry_spot(l) {
            t.seed(e);
        }
        Arc::new(Mutex::new((t, vec![])))
    }

    pub fn guess_layout(&mut self, mm: &Mat, ui: f64, log_now: bool) {
        // the log names a Sanctum no layout here has: none of them is right, so none is tried (named.rs)
        if self.unmapped_scene().is_some() {
            self.clear_guesses();
            return;
        }
        if let Some(task) = &self.guesses.task {
            if !task.is_finished() {
                return;
            }
            let r = match self.guesses.task.take().unwrap().join() {
                Ok(r) => r,
                Err(_) => {
                    crate::log::write("guess: a round failed");
                    Round::default()
                }
            };
            if log_now && !r.ranked.is_empty() {
                crate::log::write(&format!("guess: {}", r.ranked.iter().take(4).map(|x| format!("{}:{:.2}", x.0, x.1)).collect::<Vec<_>>().join("  ")));
            }
            // still no layout after ten seconds of looking: the minimap, for a report of "no map"
            if r.won == 0 && self.current_layout.is_none() && self.guesses.started.is_some_and(|s| s.elapsed().as_secs_f64() >= 10.0) {
                crate::proof::keep(
                    "no-layout",
                    mm,
                    None,
                    &format!("no layout after {:.0} s of looking; ranked {}", self.guesses.started.map_or(0.0, |s| s.elapsed().as_secs_f64()), r.ranked.iter().take(4).map(|x| format!("{}:{:.2}", x.0, x.1)).collect::<Vec<_>>().join("  ")),
                );
            }
            for n in &r.prune {
                self.guesses.map.remove(n);
            }
            if r.quick {
                self.guesses.next = None;
            }
            // a layout of another difficulty fits as a winner would: the difficulty was read wrong, every layout is
            // tried from here on (it was only after 10 s of none fitting by the shapes)
            if let Some(other) = r.other
                && !self.guesses.widened
            {
                self.guesses.widened = true;
                self.difficulty_doubted = true;
                crate::log::write(&format!("guess: Layout {other}, not one of {}, fits the minimap as a winner would: trying every layout", self.effective_difficulty().unwrap_or_default()));
            }
            if r.held != 0 && r.held != self.guesses.held_said {
                self.guesses.held_said = r.held;
                let ev = self.guesses.evidence.lock().unwrap();
                let pct = |n: i64| ev.misfit(n).map_or("?".to_string(), |m| format!("{:.0}%", m.0 * 100.0));
                let better: Vec<String> = r.ranked.iter().filter(|x| x.0 != r.held && ev.misfit(x.0).is_some_and(|m| m.0 <= MISFIT_MAX)).map(|x| format!("{} ({})", x.0, pct(x.0))).collect();
                crate::log::write(&format!(
                    "guess: {} leads on scores, but {} of the floor seen lies on its walls and {} explain it: not taken",
                    r.held,
                    pct(r.held),
                    better.join(", ")
                ));
            }
            if let Some((w, l)) = r.lookalike
                && self.guesses.lookalike_said != Some((w, l))
            {
                self.guesses.lookalike_said = Some((w, l));
                crate::log::write(&format!("guess: {w} would win, but {l} looks the same from its own door so far: waiting for the minimap to show where they differ"));
            }
            let mut won = r.won;
            if self.guesses.whole_search && !whole_search_lock(&mut self.guesses.streak, r.won, r.by_evidence) {
                if r.won != 0 && log_now {
                    crate::log::write(&format!("guess: {} wins on scores ({} of {WHOLE_SEARCH_WINS} rounds in a row needed while searching whole layouts)", r.won, self.guesses.streak.1));
                }
                won = 0;
            }
            if won != 0
                && self.current_layout.is_none()
                && let Some(winner) = self.db.by_number(r.won).cloned()
            {
                let spot = self.guesses.map.get(&r.won).and_then(|g| g.lock().unwrap().0.last_position());
                let took = self.guesses.started.map_or(0.0, |s| s.elapsed().as_secs_f64());
                let how = if r.by_evidence {
                    let ev = self.guesses.evidence.lock().unwrap();
                    let close: Vec<String> = r
                        .ranked
                        .iter()
                        .filter(|x| x.0 != r.won && x.1 > r.ranked[0].1 - WIN_MARGIN)
                        .map(|x| {
                            let (me, them) = ev.tally(r.won, x.0);
                            format!("{} ({me:.0} px for it, {them:.0} against)", x.0)
                        })
                        .collect();
                    format!(", told from {} where their maps differ", close.join(", "))
                } else {
                    String::new()
                };
                crate::log::write(&format!("guess: {} after {took:.1} s{how}", winner.title()));
                crate::proof::keep(
                    "layout",
                    mm,
                    Some(winner.number),
                    &format!("{} taken by the minimap after {took:.1} s, the player at {:?}; ranked {}", winner.title(), spot.map(|s| (s.0.round(), s.1.round())), r.ranked.iter().take(4).map(|x| format!("{}:{:.2}", x.0, x.1)).collect::<Vec<_>>().join("  ")),
                );
                self.lock_layout(&winner, "minimap");
                // hand over to the main tracker from where the guess has the player now
                self.minimap.reset();
                let start = spot.or_else(|| self.entry_spot(&winner)).unwrap_or((0.0, 0.0));
                self.minimap.seed(start);
                // the map is up at once where the guess had the player, ahead of the tracker's first look
                self.expected = spot;
                self.clear_guesses();
                return;
            }
        }
        if self.guesses.next.is_some_and(|t| Instant::now() < t) {
            return;
        }
        self.guesses.next = Some(Instant::now() + Duration::from_millis(600));
        // (not one the minimap has just disproven: BANNED seconds, in case it was dropped wrongly under something lying
        // over the minimap)
        let tried = |l: &&Layout| !self.disproven.iter().any(|d| d.0 == l.number && d.1.elapsed() < Duration::from_secs(BANNED));
        // only the Sanctums of the bundle the game's log named for this one, when it named one (named.rs
        // `layout_from_bundle`): two to six of a difficulty's twenty-two, which the first looks tell apart far sooner
        let bundle: Option<Vec<i64>> = self.bundle().map(<[i64]>::to_vec);
        let in_bundle = |l: &&Layout| bundle.as_ref().is_none_or(|b| b.contains(&l.scene));
        let all: Vec<Layout> = self.db.candidates(None).into_iter().filter(tried).filter(in_bundle).cloned().collect();
        let mut cands: Vec<Layout> = self.db.candidates(self.effective_difficulty().as_deref()).into_iter().filter(tried).filter(in_bundle).cloned().collect();
        if cands.is_empty() {
            cands = all.clone();
        }
        if cands.is_empty() {
            // every layout here is disproven: a Sanctum these maps don't have. No map is better than a wrong one
            self.clear_guesses();
            return;
        }
        if self.guesses.map.is_empty() {
            self.guesses.started = Some(Instant::now());
            self.guesses.whole_search = false;
            self.guesses.widened = false;
            self.guesses.evidence = Arc::default();
            self.guesses.cautious_said = false;
            self.guesses.held_said = 0;
            self.guesses.lookalike_said = None;
            self.guesses.streak = (0, 0);
            crate::log::write(&format!("guess: identifying the layout from the minimap ({} candidates)", cands.len()));
            for l in &cands {
                let g = self.new_guess(l);
                self.guesses.map.insert(l.number, g);
            }
            self.sh.emit_status();
        }
        let elapsed = self.guesses.started.map_or(0.0, |s| s.elapsed().as_secs_f64());
        let poor = |m: &BTreeMap<i64, Guess>| {
            m.values().all(|g| {
                let s = &g.lock().unwrap().1;
                s.len() >= 4 && avg(s) < 0.45
            })
        };
        // none of this difficulty's layouts fits after 10 s: the difficulty reading may be stale, add every layout
        if !self.guesses.widened && cands.len() < all.len() && elapsed > 10.0 && poor(&self.guesses.map) {
            self.guesses.widened = true;
            self.difficulty_doubted = true;
            crate::log::write(&format!("guess: no {} layout fits, trying every layout", self.effective_difficulty().unwrap_or_default()));
        }
        if self.difficulty_doubted {
            self.guesses.widened = true;
        }
        if self.guesses.widened {
            for l in &all {
                if !self.guesses.map.contains_key(&l.number) {
                    let g = self.new_guess(l);
                    self.guesses.map.insert(l.number, g);
                }
            }
            cands = all;
        }
        // A Sanctum these maps lack counts only where the player can be in it: in this difficulty's pool, or in any
        // while every layout is tried. (It was any pool's, whatever the difficulty: a Sanctum missing from Chaos made
        // Normal wait its 50 m too.)
        let difficulty = self.effective_difficulty().filter(|_| !self.guesses.widened);
        let cautious = self.missing_sanctum_possible(difficulty.as_deref());
        self.guesses.evidence.lock().unwrap().cautious = cautious;
        if cautious && !self.guesses.cautious_said {
            self.guesses.cautious_said = true;
            crate::log::write(&format!("guess: the game's pools name {} Sanctum(s) these maps don't have (scene {:?}): a layout is taken only once it has stayed ahead for 50 m", self.db.unmapped.len(), self.db.unmapped));
            if !self.unmapped_told {
                self.unmapped_told = true;
                self.sh.notify(&lang::t("The game has a Sanctum these maps don't have yet: the map may take longer to show, or not show"), None);
            }
        }
        let live: Vec<(i64, Layout, Guess)> = self.guesses.map.iter().filter_map(|(n, g)| cands.iter().find(|c| c.number == *n).map(|l| (*n, l.clone(), g.clone()))).collect();
        if live.is_empty() {
            self.clear_guesses(); // difficulty changed: start over next round
            return;
        }
        // nobody fits after 20 s: the right layout averages 0.55+ within a few rounds from the door gone in by
        let restart = !self.guesses.whole_search
            && elapsed > 20.0
            && live.iter().all(|g| {
                let s = &g.2.lock().unwrap().1;
                s.len() >= 4 && avg(s) < 0.45
            });
        if restart {
            self.guesses.started = Some(Instant::now());
            self.guesses.whole_search = true;
        }
        self.guesses.evidence.lock().unwrap().whole = self.guesses.whole_search;
        // whole-layout searches cost ~0.25 s per layout: slower rounds
        if self.guesses.whole_search {
            self.guesses.next = Some(Instant::now() + Duration::from_millis(2500));
        }
        let shot = mm.clone();
        // (with a bundle named: every layout of it, also one no difficulty's pool has)
        let beside: Vec<&Layout> = if bundle.is_some() { self.db.layouts.iter().filter(|l| !l.is_island()).filter(in_bundle).collect() } else { self.db.candidates(None) };
        let others: Vec<(Layout, P2)> = beside.into_iter().filter(|l| !self.guesses.map.contains_key(&l.number)).filter_map(|l| Some((l.clone(), self.entry_spot(l)?))).collect();
        let (ev, arts) = (self.guesses.evidence.clone(), self.arts.clone());
        self.guesses.task = Some(std::thread::spawn(move || {
            super::steps_behind();
            if restart {
                // the player had left the spawn room before tracking began: every tracker searches its whole layout
                for g in &live {
                    let mut g = g.2.lock().unwrap();
                    g.0.reset();
                    g.1.clear();
                }
                ev.lock().unwrap().clear();
                crate::log::write("guess: no layout fits from the door gone in by, searching whole layouts");
            }
            play_round(&live, &others, &ev, &arts, &shot, ui)
        }));
    }
}

impl Guesses {
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_layout_is_disproven_by_looks_that_fit_nowhere_and_not_by_looks_that_say_nothing() {
        // its map off all round, with most of the minimap map: against it
        let bad = (Some(6.0), (6.0, 0.8));
        let mut d = Disproof::default();
        let looks = (0..40).take_while(|_| !d.look(0.1, false, bad.0, bad.1, false)).count();
        assert_eq!(looks, 19, "2 s of such looks");
        // places said in between take as long off again
        let mut d = Disproof::default();
        for _ in 0..100 {
            assert!(!d.look(0.1, false, bad.0, bad.1, false));
            assert!(!d.look(0.1, true, None, (0.0, 0.0), false));
        }
        // nothing to tell by: a corridor (too little map in three slices, or little of the minimap map), a good fit
        // somewhere, no search made
        let mut d = Disproof::default();
        for note in [(Some(12.0), (6.0, 0.8)), (Some(6.0), (6.0, 0.3)), (Some(3.0), (6.0, 0.8)), (Some(6.0), (3.0, 0.8)), (None, (9.0, 0.9))] {
            (0..100).for_each(|_| assert!(!d.look(0.1, false, note.0, note.1, false), "{note:?}"));
        }
        // the map fitting nowhere at all counts by itself
        assert!((0..40).any(|_| d.look(0.1, false, None, (0.0, 0.0), true)));
        d.clear();
        assert!(!d.look(0.1, false, bad.0, bad.1, false));
    }

    #[test]
    fn rounds_count_by_how_far_apart_they_are_and_clear_looks_win_at_once() {
        // rounds 0.6 s apart count as they did: three clear ones win, six by less, two clear and two by less
        let wins_at = |says: &[(bool, bool)], apart: f64| {
            let mut ev = Evidence::default();
            says.iter().enumerate().position(|(k, (clear, less))| ev.stood_out(7, *clear, *less, 100.0 + apart * k as f64).0).map(|k| k + 1)
        };
        let (c, l, n) = ((true, true), (false, true), (false, false));
        assert_eq!(wins_at(&[l; 8], 0.6), Some(6));
        assert_eq!(wins_at(&[c; 4], 0.6), Some(3));
        assert_eq!(wins_at(&[c, c, l, l, l], 0.6), Some(4), "2 + 2 + 1 + 1");
        assert_eq!(wins_at(&[c, l, c, l, l], 0.6), Some(4), "2 + 1 + 2 + 1");
        assert_eq!(wins_at(&[l, l, l, n, l, l, l, l, l], 0.6), None, "a round that says nothing starts the count again");
        // looks 15 a second: clearly ahead at three in a row over a fifth of a second wins; by less it still takes 3 s
        assert_eq!(wins_at(&[c; 10], 1.0 / 15.0), Some(4), "the fourth look is 0.2 s after the first");
        assert_eq!(wins_at(&[c, c, l, c, c, c, c], 1.0 / 15.0), Some(7), "not clear in between: clearly ahead from the fourth on");
        assert_eq!(wins_at(&[l; 45], 1.0 / 15.0), None, "2.9 s by less");
        assert_eq!(wins_at(&[l; 47], 1.0 / 15.0), Some(46), "3 s by less, as six rounds 0.6 s apart were");
        // a look in between that says nothing does not break the count of the rounds 0.6 s apart, as it was never seen
        let mut flicker = [l; 47];
        flicker[5] = n;
        assert_eq!(wins_at(&flicker, 1.0 / 15.0), Some(46));
        // with a Sanctum these maps lack, nothing at once
        let mut ev = Evidence { cautious: true, ..Evidence::default() };
        assert!((0..8).all(|k| !ev.stood_out(7, true, true, 100.0 + f64::from(k) / 15.0).0));
        // another layout best in between: the count starts again
        let mut ev = Evidence::default();
        assert!(!ev.stood_out(7, true, true, 100.0).0 && !ev.stood_out(7, true, true, 100.1).0);
        assert!(!ev.stood_out(8, true, true, 100.2).0);
        assert!(!ev.stood_out(7, true, true, 100.3).0 && !ev.stood_out(7, true, true, 100.4).0);
        assert!(ev.stood_out(7, true, true, 100.5).0);
    }

    /// Evidence where `a`'s map explained the floor seen and beat `b` where they differ, over `rounds` rounds.
    fn evidence(a: i64, b: i64, rounds: usize, for_a: f64, for_b: f64) -> Evidence {
        let mut ev = Evidence::default();
        for _ in 0..rounds {
            ev.add_fit(a, 5000.0, 20.0);
            ev.add_fit(b, 5000.0, 400.0);
            ev.add(a, b, for_a, for_b);
        }
        ev
    }

    #[test]
    fn a_clear_margin_wins_as_before() {
        let ranked = [(39, 0.86), (38, 0.75)];
        assert_eq!(decide(&ranked, &Evidence::default()), (39, false));
        assert_eq!(decide(&[(39, 0.50), (38, 0.30)], &Evidence::default()), (0, false), "fits too poorly");
    }

    #[test]
    fn lookalikes_are_told_apart_where_their_maps_differ() {
        // a player's run 2 (8 Dec 2026): 39 at 0.86, 38 at 0.78 for 55 s
        let ranked = [(39, 0.86), (38, 0.78), (36, 0.70)];
        assert_eq!(decide(&ranked, &Evidence::default()), (0, false), "no evidence yet: wait, as before");
        let ev = evidence(39, 38, 3, 400.0, 10.0);
        // 36 is within twice the margin and nothing tells 39 from it yet
        assert_eq!(decide(&ranked, &ev), (0, false));
        let mut ev = ev;
        for _ in 0..3 {
            ev.add(36, 39, 0.0, 300.0);
        }
        assert_eq!(decide(&ranked, &ev), (39, true));
    }

    #[test]
    fn evidence_never_picks_a_layout_whose_walls_lie_under_seen_floor() {
        let ranked = [(39, 0.86), (38, 0.80)];
        let mut ev = evidence(39, 38, 3, 400.0, 10.0);
        ev.fit.clear();
        for _ in 0..3 {
            ev.add_fit(39, 5000.0, 300.0); // 6% of the floor seen on its walls
        }
        assert_eq!(decide(&ranked, &ev), (0, false));
    }

    #[test]
    fn a_round_for_the_other_side_spoils_it() {
        let ranked = [(39, 0.86), (38, 0.80)];
        let mut ev = evidence(39, 38, 3, 400.0, 10.0);
        assert_eq!(decide(&ranked, &ev), (39, true));
        ev.add(39, 38, 0.0, 300.0);
        assert_eq!(decide(&ranked, &ev), (0, false));
    }

    #[test]
    fn evidence_only_picks_near_the_top() {
        // the evidence favours 38, but 39 scores well above it: nothing is decided on evidence
        let ranked = [(39, 0.86), (38, 0.80)];
        let ev = evidence(38, 39, 3, 400.0, 10.0);
        assert_eq!(decide(&ranked, &ev), (0, false));
    }

    #[test]
    fn a_margin_win_waits_while_another_map_explains_the_floor_better() {
        // the scores favour 39 (the right layout's tracker lost the player), but 39's walls lie under 12% of the floor
        // seen while 36's map explains it
        let ranked = [(39, 0.80), (36, 0.62)];
        let mut ev = Evidence::default();
        for _ in 0..3 {
            ev.add_fit(39, 5000.0, 700.0);
            ev.add_fit(36, 5000.0, 30.0);
        }
        assert_eq!(decide(&ranked, &ev), (0, false));
        // nobody explains it (a minimap the art doesn't match well): no hold-up
        let mut ev = Evidence::default();
        for _ in 0..3 {
            ev.add_fit(39, 5000.0, 700.0);
        }
        assert_eq!(decide(&ranked, &ev), (39, false));
    }

    #[test]
    fn old_evidence_goes_stale() {
        let ranked = [(39, 0.86), (38, 0.80)];
        let mut ev = evidence(39, 38, 3, 400.0, 10.0);
        assert_eq!(decide(&ranked, &ev), (39, true));
        for _ in 0..STALE_ROUNDS {
            ev.tick();
        }
        assert_eq!(decide(&ranked, &ev), (0, false));
    }
}

#[cfg(test)]
mod whole_search_tests {
    use super::*;

    #[test]
    fn a_passing_margin_win_in_a_whole_search_does_not_lock() {
        // the report (1.0.6): no layout fit for 3.5 minutes (an unmapped Sanctum), then one round's margin win locked 38
        let mut streak = (0, 0);
        assert!(!whole_search_lock(&mut streak, 38, false));
        assert!(!whole_search_lock(&mut streak, 0, false), "next round: no winner");
        assert!(!whole_search_lock(&mut streak, 38, false), "the count started again");
        assert!(!whole_search_lock(&mut streak, 61, false), "another layout: started again");
        assert!(!whole_search_lock(&mut streak, 61, false));
        assert!(whole_search_lock(&mut streak, 61, false), "three rounds in a row: locked");
    }

    #[test]
    fn a_win_on_evidence_locks_at_once() {
        let mut streak = (0, 0);
        assert!(whole_search_lock(&mut streak, 39, true));
    }
}
