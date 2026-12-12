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
}

impl PlaceVote {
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
        *self = PlaceVote::default();
    }
}
