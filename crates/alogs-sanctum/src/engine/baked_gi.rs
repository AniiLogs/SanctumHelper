//! The game's "Baked Global Illumination" (Display settings): with it on, the game's light-probe loader names each
//! Sanctum's scene in Player.log while it loads (`missing baking config. scene='Level_FB_Random_Map_<scene>'`: no
//! Sanctum ships a baking config, build 4175311), and the layout is known before the loading screen goes. With it off
//! (the default above the Performance preset) the log names nothing and only the minimap can tell.
//!
//! Known from the game's saved settings (alogs_i18n::game_baked_gi: the value saved for the graphics quality in use,
//! else the game's default for that quality), read at start and every few seconds on the party screen. Where they
//! can't be read, from the game's log: off from an Egg Heist with the island's level bundle loaded and no light-probe
//! line since the game started, on from any light-probe line. Kept in the settings (`baked_gi_off`); while it is off
//! the party screen shows a toast to turn it on, gone once the run starts.

use super::{Core, Place};
use crate::lang;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// A run under way at least this long after the island's level bundle loaded: its light-probe line (written within a
/// second of the bundle when the setting is on) would have come.
pub const ISLAND_SETTLED: f64 = 5.0;
/// The party screen counts as up this long after it was last read (read every 0.5 s while it is up).
pub const PARTY_UP_FOR: Duration = Duration::from_millis(1500);
/// The game's saved settings are read again this often on the party screen (a change shows within this), and this
/// often elsewhere.
pub const REREAD_PARTY: Duration = Duration::from_secs(2);
pub const REREAD: Duration = Duration::from_secs(30);

/// What the game's log says of the setting now: Some(true) off, Some(false) on, None nothing either way.
/// `island_age`: seconds since the island's level bundle loaded (None: not since the game started).
pub fn evidence(probes_seen: bool, in_run: bool, island_age: Option<f64>) -> Option<bool> {
    if probes_seen {
        return Some(false);
    }
    (in_run && island_age.is_some_and(|a| a >= ISLAND_SETTLED)).then_some(true)
}

/// The setting, all told: the game's saved settings when they can be read (they are what the game applies), else the
/// log's evidence (`evidence`); None: nothing new either way.
pub fn known_off(registry_on: Option<bool>, log: Option<bool>) -> Option<bool> {
    registry_on.map(|on| !on).or(log)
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
    /// After each read of the game's log: keeps what the game's saved settings, else its log, say of the setting.
    pub(super) fn check_baked_gi(&mut self) {
        let on_party = self.party_seen.is_some_and(|t| t.elapsed() < PARTY_UP_FOR);
        if self.gi_registry_at.is_none_or(|t| t.elapsed() >= if on_party { REREAD_PARTY } else { REREAD }) {
            self.gi_registry = alogs_i18n::game_baked_gi();
            self.gi_registry_at = Some(std::time::Instant::now());
        }
        let log_ok = self.settings().use_game_log && self.game_log.available;
        let log = if log_ok { evidence(self.game_log.probes_seen, self.in_run(), self.game_log.island_bundle_age()) } else { None };
        // for learning which settings make the game write the Sanctum's name: the saved settings say off, yet the log
        // has the loader's lines
        if self.gi_registry == Some(false) && log_ok && self.game_log.probes_seen && !self.gi_disagree_said {
            self.gi_disagree_said = true;
            crate::log::write("game settings: Baked Global Illumination off, yet the game's log has light-probe lines this game (changed meanwhile?)");
        }
        let Some(off) = known_off(self.gi_registry, log) else { return };
        if self.settings().baked_gi_off == Some(off) {
            return;
        }
        let from = if self.gi_registry.is_some() { "the game's settings" } else { "the game's log" };
        crate::log::write(&if off {
            format!("{from}: Baked Global Illumination is off, so the log can't name the Sanctum")
        } else {
            format!("{from}: Baked Global Illumination is on, the log names the Sanctum")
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
