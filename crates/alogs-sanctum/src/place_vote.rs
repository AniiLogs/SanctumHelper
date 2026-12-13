//! On the island or in a Sanctum, when only the minimap can tell: a fix against the other place's map changes the
//! place only once that place has won most fixes for a while.
//!
//! With a game log that names areas, the log says where the player is. On PCs whose log names none (game build
//! 4157649 and later, SanctumHelper PR 39), the minimap decides, and a single look-alike fix flipped the map between the
//! island and the Sanctum several times a second (a player's report, 1.0.3: 70 flips in about 4 minutes).
//!
//! 1.0.4 asked for 3 fixes in a row with no fix for the place shown in between: a look-alike now and then for the
//! place shown could hold the switch off for good, and fixes more than 1.5 s apart never counted. Now it is a
//! majority over the last [`WINDOW_S`] seconds: the other place switches in once it has at least [`MIN_FIXES`] fixes
//! there, [`SHARE`] of them or more, and has been winning for [`SETTLE_S`] seconds. Fixes back and forth (about half
//! each) switch nothing; a sparse but steady run of fixes for the other place does. Strong evidence (the game log, a
//! portal icon, an arrival spot, a confirmed island search) still switches at once.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// The fixes looked at: those of the last few seconds.
pub const WINDOW_S: f64 = 4.0;
/// Fixes for the other place, at least, in the window.
pub const MIN_FIXES: usize = 2;
/// The other place's share of the window's fixes, at least.
pub const SHARE: f64 = 2.0 / 3.0;
/// How long ago the other place's first fix in the window must be.
pub const SETTLE_S: f64 = 1.0;

#[derive(Debug, Default, Clone)]
pub struct PlaceVote {
    /// The last few seconds of fixes: when, and island or not.
    fixes: VecDeque<(Instant, bool)>,
    /// Left the island for a Sanctum: island fixes from local tracking no longer count. A Sanctum's minimap has
    /// island-like patches, and the island tracker, still following, took them for the island: the island (beach) map
    /// came back whenever the Sanctum's layout was lost or not yet found. Only strong evidence puts the player back on
    /// the island ([`PlaceVote::confirmed_island`]).
    island_needs_proof: bool,
    /// The game is out of front (alt-tab): nothing seen counts until it has been back for [`FOCUS_SETTLE_S`].
    out_of_front: bool,
    /// When the game came back in front.
    back_in_front: Option<Instant>,
    /// Sanctum checks in a row that matched the Sanctum's layout while on the island: (how many, the first, the last).
    sanctum_run: Option<(u32, Instant, Instant)>,
    /// When the Sanctum's layout last matched the minimap.
    sanctum_match: Option<Instant>,
}

/// In a Sanctum, nothing puts the player on the island within this long of the Sanctum's layout matching the minimap
/// ([`PlaceVote::island_vetoed`]). A player's report (1.0.6): in a Sanctum whose minimap looks island-like, whole-island
/// searches found near ties (0.70, 2nd 0.68) that local tracking confirmed, and a blue-door icon inside the Sanctum was
/// taken for the island's portal; each put the island map up while the Sanctum's own layout matched at 0.75+, and the
/// Sanctum check took it back 1-3 s later, over and over. A wrong layout never matches the minimap: a match is the
/// Sanctum.
pub const SANCTUM_VETO_S: f64 = 1.5;

/// In a Sanctum, a whole-island search's hit counts only when its runner-up elsewhere on the island scores under this
/// share of it ([`clear_island_win`]). A player's report (1.0.7): in a Sanctum whose layout was still being worked
/// out (so nothing could veto the island, [`SANCTUM_VETO_S`]), two searches in a row found the same near tie (0.59,
/// 2nd 0.56; then 0.58, 2nd 0.56), local tracking confirmed it, and the island map stayed up for the rest of the run.
/// In that player's logs the island hits that were the island won clearly (0.82, 2nd 0.64; 0.81, 2nd 0.66), the
/// wrong ones inside Sanctums were near ties (0.86, 2nd 0.83; 0.59, 2nd 0.58).
pub const ISLAND_CLEAR_SHARE: f64 = 0.9;

/// Does a whole-island hit (`best`) clearly beat its runner-up (`second`)? See [`ISLAND_CLEAR_SHARE`].
pub fn clear_island_win(best: f64, second: f64) -> bool {
    second < best * ISLAND_CLEAR_SHARE
}

/// While on the island with a Sanctum layout known, the Sanctum's own minimap match runs about once a second even on
/// island-like frames ([`PlaceVote::sanctum_check`]): a Sanctum whose minimap looks island-like never ran it, so a wrong
/// island stayed for the rest of the run (a player's report, 1.0.5). A wrong layout never matches the minimap, so this
/// many matches in a row put the player back in the Sanctum...
pub const SANCTUM_CHECKS: u32 = 3;
/// ...spread over at least this long...
pub const SANCTUM_CHECK_SPAN_S: f64 = 2.0;
/// ...each within this long of the one before.
pub const SANCTUM_CHECK_GAP_S: f64 = 3.0;

/// After the game comes back in front, no whole-island search or confirmation for this long: the first pictures can
/// still be the one from before the alt-tab. A player's report (1.0.5): 50 ms after the game came back from the
/// Alt-Tab switcher, a whole-island search on the old picture matched the spot of the last search before it (0.52, 2nd
/// 0.51), "two searches at the same spot" took that for proof, and the island map stayed up in a Sanctum.
pub const FOCUS_SETTLE_S: f64 = 1.0;

impl PlaceVote {
    /// The game left the front (alt-tab, another window): what was being confirmed is void.
    pub fn game_left_front(&mut self) {
        self.out_of_front = true;
        self.back_in_front = None;
    }

    /// The game is in front (each tick): notes when it came back.
    pub fn game_in_front(&mut self, now: Instant) {
        if self.out_of_front {
            self.out_of_front = false;
            self.back_in_front = Some(now);
        }
    }

    /// Whole-island searches and their confirmations may run: the game is in front and has been for a moment.
    pub fn island_search_allowed(&self, now: Instant) -> bool {
        !self.out_of_front && self.back_in_front.is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_secs_f64(FOCUS_SETTLE_S))
    }

    /// A Sanctum check while on the island: did the Sanctum's layout match the minimap (`matched`)? True when the
    /// player is back in the Sanctum now ([`SANCTUM_CHECKS`] in a row over [`SANCTUM_CHECK_SPAN_S`]). A miss starts the
    /// count again.
    pub fn sanctum_check(&mut self, matched: bool, now: Instant) -> bool {
        if !matched {
            self.sanctum_run = None;
            return false;
        }
        let gap = Duration::from_secs_f64(SANCTUM_CHECK_GAP_S);
        let (n, first) = match self.sanctum_run {
            Some((n, first, last)) if now.saturating_duration_since(last) <= gap => (n + 1, first),
            _ => (1, now),
        };
        if n >= SANCTUM_CHECKS && now.saturating_duration_since(first) >= Duration::from_secs_f64(SANCTUM_CHECK_SPAN_S) {
            self.sanctum_run = None;
            self.island_needs_proof = true;
            return true;
        }
        self.sanctum_run = Some((n, first, now));
        false
    }

    /// A fix that has the player on the island (`island`) or in the Sanctum, while the place shown is `on_island`.
    /// True when the place should change to the fix's place now.
    pub fn fix(&mut self, island: bool, on_island: bool, now: Instant) -> bool {
        let window = Duration::from_secs_f64(WINDOW_S);
        while self.fixes.front().is_some_and(|&(t, _)| now.saturating_duration_since(t) > window) {
            self.fixes.pop_front();
        }
        self.fixes.push_back((now, island));
        if island == on_island || (island && self.island_needs_proof) {
            return false;
        }
        let other = self.fixes.iter().filter(|f| f.1 == island).count();
        let first = self.fixes.iter().find(|f| f.1 == island).map(|f| f.0).unwrap_or(now);
        // the window is kept after a switch: switching back needs the old place to win most fixes again
        let wins = other >= MIN_FIXES
            && other as f64 >= SHARE * self.fixes.len() as f64
            && now.saturating_duration_since(first) >= Duration::from_secs_f64(SETTLE_S);
        if wins && !island {
            self.island_needs_proof = true;
        }
        wins
    }

    /// The Sanctum's layout matched the minimap now.
    pub fn sanctum_matched(&mut self, now: Instant) {
        self.sanctum_match = Some(now);
    }

    /// In the Sanctum, may nothing put the player on the island now? True within [`SANCTUM_VETO_S`] of a Sanctum match.
    pub fn island_vetoed(&self, now: Instant) -> bool {
        self.sanctum_match.is_some_and(|t| now.saturating_duration_since(t) < Duration::from_secs_f64(SANCTUM_VETO_S))
    }

    /// Left the island for a Sanctum (by the minimap, or the game log): back on the island only by strong evidence.
    pub fn left_island(&mut self) {
        self.island_needs_proof = true;
    }

    /// Strong evidence for the island (a whole-island search confirmed by local tracking, a portal icon, an arrival
    /// spot, the game log): the place is the island, and its local fixes count again.
    pub fn confirmed_island(&mut self) {
        self.island_needs_proof = false;
        self.fixes.clear();
    }

    /// The player left the island and nothing strong has put them back: island fixes from local tracking don't count.
    pub fn island_needs_proof(&self) -> bool {
        self.island_needs_proof
    }

    /// The place was set by strong evidence (or a run ended): the fixes so far are void.
    pub fn clear(&mut self) {
        let (out, back) = (self.out_of_front, self.back_in_front);
        *self = PlaceVote { out_of_front: out, back_in_front: back, ..PlaceVote::default() };
    }
}
