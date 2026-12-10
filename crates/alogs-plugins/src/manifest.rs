//! The plug-in description: `plugin.json` at the top of a plug-in's folder (and of its download). The built-in
//! entries of crates/alogs-protocol/plugins.json have the same shape; the fields only a plug-in of its own has
//! (`version`, `exe`, `args`) are missing there.
//!
//! ```json
//! {
//!   "id": "sanctum",                       // a-z, 0-9 and -, at most 32: its folder's name too
//!   "name": "Sanctum Helper",
//!   "version": "1.0.0",                    // semver; the approved list names the same
//!   "icon": "icon.png",                    // in its folder, or null
//!   "page": "page/index.html",             // its page: an .html file in its folder (shown in a sandboxed frame), or
//!                                          // the page aLogs keeps for it (Sanctum Helper's "sanctum")
//!   "settings": "page/settings.html",      // its General Settings tab, the same way; null: none
//!   "needs": ["capture"],                  // reader / capture / input
//!   "notices": {"sanctum": null},          // each notice kind it sends, with the setting that turns it off
//!   "min_alogs": "0.1.40",                 // the lowest aLogs it works with
//!   "updates": "approved",                 // where its updates come from: "approved" (the owner's signed list) or
//!                                          // "alogs" (built in: it comes with aLogs' own updates)
//!   "exe": "SanctumHelper.exe",            // its program, started with the game while its switch is on
//!   "args": ["--hosted"],                  // and its arguments (aLogs adds --parent <pid> and --data <folder>)
//!   "switch": "/sanctum/enabled", "default": true, "opt_in": false, "log": "sanctum", "about": "..."
//! }
//! ```

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Where a plug-in's updates come from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Updates {
    /// Built into aLogs: it updates with aLogs.
    #[default]
    Alogs,
    /// The owner's signed list of approved plug-ins.
    Approved,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    pub page: String,
    #[serde(default)]
    pub settings: Option<String>,
    #[serde(default)]
    pub needs: Vec<String>,
    #[serde(default)]
    pub notices: Map<String, Value>,
    #[serde(default)]
    pub min_alogs: Option<String>,
    #[serde(default)]
    pub updates: Updates,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exe: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// A settings.json pointer; for a plug-in of its own `/plugins/<id>/enabled` unless aLogs keeps its switch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switch: Option<String>,
    #[serde(default)]
    pub default: bool,
    #[serde(default)]
    pub opt_in: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
}

/// What a plug-in may ask for.
pub const NEEDS: [&str; 3] = ["reader", "capture", "input"];

/// Plug-ins that moved out of aLogs but whose page and switch aLogs keeps: (id, page, switch). A plug-in of its own
/// may name these only with its own id.
pub const KEPT: [(&str, &str, &str); 1] = [("sanctum", "sanctum", "/sanctum/enabled")];

/// The ids aLogs' own plug-ins have: no plug-in of its own may take them.
pub const BUILT_IN: [&str; 2] = ["dps", "leaderboards"];

impl Manifest {
    pub fn parse(text: &str) -> Result<Manifest, String> {
        serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| format!("plugin.json: {e}"))
    }

    /// Whether the page is an .html file in its folder (shown in a frame) rather than one aLogs keeps.
    pub fn own_page(&self) -> bool {
        self.page.ends_with(".html")
    }

    /// Its switch: the one aLogs keeps for it, or `/plugins/<id>/enabled`.
    pub fn switch(&self) -> String {
        self.switch.clone().unwrap_or_else(|| format!("/plugins/{}/enabled", self.id))
    }

    /// The checks a plug-in of its own passes before aLogs shows or runs it (approved or not): a usable id, a version,
    /// files only inside its folder, known needs, and no page or switch that belongs to aLogs or another plug-in.
    pub fn check_outside(&self) -> Result<(), String> {
        let id = &self.id;
        if id.is_empty() || id.len() > 32 || !id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') {
            return Err(format!("id {id:?}: a-z, 0-9 and - only, at most 32"));
        }
        if BUILT_IN.contains(&id.as_str()) {
            return Err(format!("id {id:?} is one of aLogs' own plug-ins"));
        }
        if self.name.trim().is_empty() || self.name.chars().count() > 40 {
            return Err(format!("{id}: a name of 1 to 40 characters"));
        }
        let version = self.version.as_deref().ok_or_else(|| format!("{id}: no version"))?;
        semver::Version::parse(version).map_err(|e| format!("{id}: version {version:?} ({e})"))?;
        if let Some(min) = &self.min_alogs {
            semver::Version::parse(min).map_err(|e| format!("{id}: min_alogs {min:?} ({e})"))?;
        }
        if self.updates != Updates::Approved {
            return Err(format!("{id}: a plug-in of its own updates from the approved list (\"updates\": \"approved\")"));
        }
        if let Some(need) = self.needs.iter().find(|n| !NEEDS.contains(&n.as_str())) {
            return Err(format!("{id}: unknown need {need:?} (reader, capture or input)"));
        }
        // the meter reads the game for aLogs' own plug-ins only: nothing of it reaches a plug-in of its own yet
        if self.needs.iter().any(|n| n == "reader") {
            return Err(format!("{id}: \"reader\" isn't offered to plug-ins of their own yet (capture and input are)"));
        }
        let kept = KEPT.iter().find(|(k, ..)| k == id);
        if self.own_page() {
            inside(&self.page).map_err(|e| format!("{id}: page {e}"))?;
        } else if kept.is_none_or(|(_, page, _)| *page != self.page) {
            return Err(format!("{id}: page {:?} isn't an .html file in its folder", self.page));
        }
        for (what, file) in [("settings", &self.settings), ("icon", &self.icon), ("exe", &self.exe)] {
            if let Some(file) = file {
                inside(file).map_err(|e| format!("{id}: {what} {e}"))?;
            }
        }
        if let Some(sw) = &self.switch {
            if *sw != format!("/plugins/{id}/enabled") && kept.is_none_or(|(.., s)| s != sw) {
                return Err(format!("{id}: switch {sw:?} isn't its own (/plugins/{id}/enabled)"));
            }
        }
        for kind in self.notices.keys() {
            if ["button", "record"].contains(&kind.as_str()) {
                return Err(format!("{id}: notice kind {kind:?} is aLogs' own"));
            }
        }
        Ok(())
    }
}

/// A path inside the plug-in's folder: relative, with no `..`, no drive and nothing odd.
pub fn inside(file: &str) -> Result<(), String> {
    let bad = file.is_empty()
        || file.starts_with(['/', '\\'])
        || file.contains(':')
        || file.split(['/', '\\']).any(|part| part.is_empty() || part == "..")
        || file.chars().any(|c| c.is_control());
    if bad { Err(format!("{file:?} isn't a file inside its folder")) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sanctum() -> Manifest {
        Manifest::parse(r#"{"id": "sanctum", "name": "Sanctum Helper", "version": "1.0.0", "icon": null, "page": "sanctum",
            "settings": null, "needs": ["capture"], "notices": {"sanctum": null}, "min_alogs": "0.1.40", "updates": "approved",
            "exe": "SanctumHelper.exe", "args": ["--hosted"], "switch": "/sanctum/enabled", "default": true}"#).unwrap()
    }

    #[test]
    fn sanctum_helper_passes() {
        let shipped = Manifest::parse(crate::SANCTUM).unwrap();
        shipped.check_outside().unwrap();
        let built_in: Value = serde_json::from_str(include_str!("../../alogs-protocol/plugins.json")).unwrap();
        let kept: Manifest = serde_json::from_value(built_in["plugins"][1].clone()).unwrap();
        assert_eq!((kept.id.as_str(), kept.updates, &kept.notices, &kept.needs, &kept.min_alogs), ("sanctum", Updates::Approved, &shipped.notices, &shipped.needs, &shipped.min_alogs),
            "aLogs' entry for it agrees with its own description");
        sanctum().check_outside().unwrap();
        assert!(!sanctum().own_page());
        assert_eq!(sanctum().switch(), "/sanctum/enabled");
    }

    #[test]
    fn what_a_plugin_may_not_do() {
        let with = |f: &dyn Fn(&mut Manifest)| {
            let mut m = sanctum();
            f(&mut m);
            m.check_outside()
        };
        assert!(with(&|m| m.id = "dps".into()).is_err(), "aLogs' own id");
        assert!(with(&|m| m.id = "Bad Id".into()).is_err());
        assert!(with(&|m| m.version = None).is_err());
        assert!(with(&|m| m.version = Some("one".into())).is_err());
        assert!(with(&|m| m.needs.push("memory".into())).is_err(), "unknown need");
        assert!(with(&|m| m.exe = Some("..\\other\\x.exe".into())).is_err(), "outside its folder");
        assert!(with(&|m| m.exe = Some("C:\\Windows\\x.exe".into())).is_err());
        assert!(with(&|m| m.switch = Some("/leaderboard/submit".into())).is_err(), "another's switch");
        assert!(with(&|m| m.updates = Updates::Alogs).is_err());
        assert!(with(&|m| { m.notices.insert("record".into(), Value::Null); }).is_err());
        // a plug-in that isn't Sanctum Helper can't take its page
        assert!(with(&|m| m.id = "other".into()).is_err());
        assert!(with(&|m| { m.id = "other".into(); m.page = "page/index.html".into(); m.switch = None; }).is_ok());
        assert_eq!(with(&|m| { m.id = "other".into(); m.page = "a.html".into(); m.switch = None; }).map(|_| ()), Ok(()));
    }

    #[test]
    fn the_built_in_list_has_the_same_shape() {
        let list: Value = serde_json::from_str(include_str!("../../alogs-protocol/plugins.json")).unwrap();
        for p in list["plugins"].as_array().unwrap() {
            let m: Manifest = serde_json::from_value(p.clone()).unwrap_or_else(|e| panic!("{}: {e}", p["id"]));
            for key in ["icon", "settings", "min_alogs", "updates"] {
                assert!(p.get(key).is_some(), "{}: no {key}", m.id);
            }
        }
    }
}
