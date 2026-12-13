//! The game's "Baked Global Illumination" (Display settings): with it on, the game's light-probe loader names each
//! Sanctum's scene in Player.log while it loads (`missing baking config. scene='Level_FB_Random_Map_<scene>'`: no
//! Sanctum ships a baking config, build 4175311), and the layout is known before the loading screen goes. With it off
//! (the default above the Performance preset) the log names nothing and only the minimap can tell.
//!
//! Off is known from an Egg Heist: a run under way on the screen, the island's level bundle loaded in the log, and no
//! light-probe line since the game started. On is known from any light-probe line. Either is kept in the settings
//! (`baked_gi_off`), and while it is off the party screen shows a toast to turn it on, gone once the run starts.

use super::{Core, Place};
use crate::lang;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// A run under way at least this long after the island's level bundle loaded: its light-probe line (written within a
/// second of the bundle when the setting is on) would have come.
pub const ISLAND_SETTLED: f64 = 5.0;
/// The party screen counts as up this long after it was last read (read every 0.5 s while it is up).
pub const PARTY_UP_FOR: Duration = Duration::from_millis(1500);

/// What the game's log says of the setting now: Some(true) off, Some(false) on, None nothing either way.
/// `island_age`: seconds since the island's level bundle loaded (None: not since the game started).
pub fn evidence(probes_seen: bool, in_run: bool, island_age: Option<f64>) -> Option<bool> {
    if probes_seen {
        return Some(false);
    }
    (in_run && island_age.is_some_and(|a| a >= ISLAND_SETTLED)).then_some(true)
}

/// Is the hint up: the setting known off, the party screen up (last read `party_age` ago), and no run started yet.
pub fn hint_shows(off: Option<bool>, party_age: Option<Duration>, in_run: bool, place: Place) -> bool {
    off == Some(true) && party_age.is_some_and(|a| a < PARTY_UP_FOR) && !in_run && !matches!(place, Place::Island | Place::Sanctum)
}

/// The hint, quoting the switch and its tab as the game names them in its own language.
pub fn hint_text() -> String {
    lang::f(
        "Turn on {0} in Aniimo's {1} settings for instant Sanctum maps.",
        &[&lang::game_term("BakedGlobalIllumination", "Baked Global Illumination"), &lang::game_term("DisplaySettingsTab", "Display")],
    )
}

impl Core {
    /// After each read of the game's log: keeps what it says of the setting.
    pub(super) fn check_baked_gi(&mut self) {
        if !self.settings().use_game_log || !self.game_log.available {
            return;
        }
        let Some(off) = evidence(self.game_log.probes_seen, self.in_run(), self.game_log.island_bundle_age()) else { return };
        if self.settings().baked_gi_off == Some(off) {
            return;
        }
        crate::log::write(if off {
            "game log: the island loaded with no light-probe line: the game's Baked Global Illumination is off, so the log can't name the Sanctum"
        } else {
            "game log: a light-probe line: the game's Baked Global Illumination is on, the log names the Sanctum"
        });
        let mut s = self.settings_mut();
        s.baked_gi_off = Some(off);
        s.save();
    }

    /// Each round: whether the hint is up now (for the window thread's toast).
    pub(super) fn update_gi_hint(&mut self) {
        let shows = self.settings().show_notifications
            && hint_shows(self.settings().baked_gi_off, self.party_seen.map(|t| t.elapsed()), self.in_run(), self.game_log_place());
        if self.sh.gi_hint.swap(shows, Ordering::SeqCst) != shows {
            crate::log::write(if shows { "party screen: hint to turn on Baked Global Illumination shown" } else { "hint to turn on Baked Global Illumination gone" });
        }
    }
}
