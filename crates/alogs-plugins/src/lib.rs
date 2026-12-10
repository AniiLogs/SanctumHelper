//! aLogs' plug-ins made outside aLogs (GitHub issue 340, owner's decisions of 10 Dec 2026): what a plug-in says about
//! itself (`plugin.json`, the same shape as the built-in entries of crates/alogs-protocol/plugins.json), the owner's
//! signed list of approved plug-ins, and the checks a download and an installed copy pass before aLogs runs them.
//!
//! - [`manifest`]: the plug-in description.
//! - [`approved`]: the approved list and its signature (minisign, the updater's key: the owner's, kept on his PC).
//! - [`package`]: a plug-in's download (a zip of its folder): its checksum, unpacking it, and checking what's unpacked.
//!
//! aLogs (crates/alogs-app/src/plugin_host.rs) installs and updates from these; `cargo xtask plugin-pack` and
//! `plugin-approve` (crates/xtask) make and sign them. docs/plugins.md and docs/plugin-makers.md explain it all.

pub mod approved;
pub mod manifest;
pub mod package;

pub use approved::{Approved, ApprovedList};
pub use manifest::{Manifest, Updates};

/// Where aLogs fetches the approved list (and `approved.json.sig` beside it). Proposed, 10 Dec 2026: the site's data
/// bucket (R2 `aniilogs-data-prod`, keys `plugins/approved.json`, `plugins/<id>/<id>-<version>.zip`), served read-only
/// by the site's API. Until it is there, aLogs finds no list and runs the copies its installer carried.
pub const LIST_URL: &str = "https://aniilogs.app/api/plugins/approved.json";

/// Where `cargo xtask plugin-approve` says a download will be, unless told otherwise (`--url`).
pub const DOWNLOAD_BASE: &str = "https://aniilogs.app/api/plugins";

/// Sanctum Helper's description (this repository's copy, beside its code; the installer carries it beside the exe).
pub const SANCTUM: &str = include_str!("../../alogs-sanctum/plugin.json");

/// Whether version `a` is newer than `b` (semver; a version that doesn't read is never newer, and anything is newer
/// than one that doesn't read).
pub fn newer(a: &str, b: &str) -> bool {
    match (semver::Version::parse(a), semver::Version::parse(b)) {
        (Ok(a), Ok(b)) => a > b,
        (Ok(_), Err(_)) => true,
        _ => false,
    }
}

/// Whether aLogs `alogs` (its plain version, "0.1.40") is at least `min` (a plug-in's lowest aLogs). A build's
/// "+rc.9" or "-beta" is left out: a beta of 0.1.40 counts as 0.1.40.
pub fn alogs_at_least(alogs: &str, min: &str) -> bool {
    let plain = |v: &str| -> Option<semver::Version> {
        let core = v.split(['+', '-']).next()?;
        semver::Version::parse(core).ok()
    };
    match (plain(alogs), plain(min)) {
        (Some(a), Some(m)) => a >= m,
        (_, None) => true,      // no lowest version: any aLogs
        (None, Some(_)) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare() {
        assert!(newer("1.0.1", "1.0.0"));
        assert!(!newer("1.0.0", "1.0.0"));
        assert!(newer("1.10.0", "1.9.9"), "by number, not by text");
        assert!(newer("1.0.0", "bundled?"));
        assert!(!newer("x", "1.0.0"));
        assert!(alogs_at_least("0.1.40", "0.1.40"));
        assert!(alogs_at_least("0.1.40+rc.9", "0.1.39"));
        assert!(!alogs_at_least("0.1.40", "0.1.41"));
        assert!(alogs_at_least("0.1.40", ""), "no lowest version");
    }
}
