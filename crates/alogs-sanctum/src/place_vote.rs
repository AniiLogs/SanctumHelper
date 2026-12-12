//! On the island or in a Sanctum, when only the minimap can tell: a fix against the other place's map changes the
//! place only once that place has won for a while.
//!
//! With a game log that names areas, the log says where the player is. On PCs whose log names none (game build
//! 4157649 and later, SanctumHelper PR 39), the minimap decides, and a single look-alike fix flipped the map between the
//! island and the Sanctum several times a second (a player's report, 1.0.3: 70 flips in about 4 minutes). Now a fix
//! for the other place only counts once [`FIXES`] of them have come in a row, without a fix for the place shown in
//! between, over at least [`SETTLE_S`] seconds. Strong evidence (the game log, a portal icon, an arrival spot) still
//! switches at once.

use std::time::{Duration, Instant};

/// Fixes in a row for the other place before the place changes.
pub const FIXES: u32 = 3;
/// How long the other place must have won before the place changes.
pub const SETTLE_S: f64 = 1.0;
/// A pause longer than this between two fixes for the other place starts the count again.
pub const GAP_S: f64 = 1.5;

#[derive(Debug, Default, Clone)]
pub struct PlaceVote {
    /// The other place's run: island or not, since when, the last fix, how many fixes.
    challenger: Option<Challenger>,
}

#[derive(Debug, Clone, Copy)]
struct Challenger {
    island: bool,
    since: Instant,
    last: Instant,
    fixes: u32,
}

impl PlaceVote {
    /// A fix that has the player on the island (`island`) or in the Sanctum, while the place shown is `on_island`.
    /// True when the place should change to the fix's place now.
    pub fn fix(&mut self, island: bool, on_island: bool, now: Instant) -> bool {
        if island == on_island {
            self.challenger = None;
            return false;
        }
        let c = match self.challenger {
            Some(c) if c.island == island && now.saturating_duration_since(c.last) <= Duration::from_secs_f64(GAP_S) => {
                Challenger { last: now, fixes: c.fixes + 1, ..c }
            }
            _ => Challenger { island, since: now, last: now, fixes: 1 },
        };
        if c.fixes >= FIXES && now.saturating_duration_since(c.since) >= Duration::from_secs_f64(SETTLE_S) {
            self.challenger = None;
            return true;
        }
        self.challenger = Some(c);
        false
    }

    /// The place was set by strong evidence (or a run ended): any count so far is void.
    pub fn clear(&mut self) {
        self.challenger = None;
    }
}
