//! Sanctum Helper in Rust: the Lost Sanctum map over the game, run as a module of aLogs (`--hosted`). Port of
//! AniiLogs/SanctumHelper (C# .NET 9 WPF + OpenCvSharp) at `alogs-integration` 8cd1c6a, one part at a time.

/// This version of the plug-in, plugin.json's (build.rs). The workspace's own number is not kept up.
pub const VERSION: &str = env!("SANCTUM_HELPER_VERSION");

pub mod cv;
pub mod cv2;
pub mod game_layouts;
pub mod build;
pub mod game_log;
pub mod place_vote;
pub mod layout_db;
pub mod settings;
pub mod vision;
pub mod exact;
pub mod features;
pub mod lang;
pub mod game_words;
pub mod log;
pub mod ocr;
pub mod detectors;
pub mod shared_capture;
pub mod capture;
pub mod input;
pub mod island_paths;
pub mod own_overlays;
pub mod engine;
pub mod overlay;
pub mod notices;
pub mod diagnostics;
pub mod proof;
pub mod hosted;
pub mod web_map;
#[cfg(test)]
mod measure;
