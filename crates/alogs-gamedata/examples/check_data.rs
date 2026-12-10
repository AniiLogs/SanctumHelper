//! Stops a build when the shipped boss list or Interlink HP-bar table isn't the installed game's (catalog_drift,
//! grades_drift), as the B16 build's `bossbar/build_meter.py` check_data did. A stale boss list (no in_boss_rush on
//! the second bosses of weeks 4003-4005's middle fights) matched bosses to the wrong ones; a stale grade table (16 bars)
//! put every Interlink fight's damage on the wrong bar.
//!
//!     cargo run --release -p alogs-gamedata --example check_data -- <folder with boss_catalog.csv>
//!
//! (aLogs' build, `cargo xtask build-rc`, runs it on `crates/alogs-meter/res`.) Without a game install only what can be checked
//! without it is: every boss in the shipped week schedule has a boss row. Exit code 1 when anything differs.
//!
//! With `--write` it rewrites the two files from the installed game first (gamedata::write_catalog / write_grades: the
//! same columns, quoting and line ends, rows in the shipped order with new ones after), then checks them:
//!
//!     cargo run --release -p alogs-gamedata --example check_data -- crates/alogs-meter/res --write
//!
//! (from the top of the repository). Read the diff before committing it.
use alogs_gamedata::gamedata as g;
use alogs_gamedata::pmdata::PmData;
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let write = args.iter().any(|a| a == "--write");
    let dir = PathBuf::from(args.iter().find(|a| !a.starts_with("--")).cloned().unwrap_or_else(|| ".".into()));
    let game = g::find_game_data(None);
    let place = match &game {
        Some(p) => p.display().to_string(),
        None => "what can be checked without the game (no game install found)".into(),
    };
    if write {
        let Some(p) = &game else {
            eprintln!("--write needs the game installed: no game data found");
            std::process::exit(1);
        };
        match g::write_catalog(p, &dir.join("boss_catalog.csv")) {
            Ok((n, changed)) => println!("boss_catalog.csv written from {place}: {n} rows, {changed} changed"),
            Err(e) => {
                eprintln!("boss_catalog.csv not written: {e}");
                std::process::exit(1);
            }
        }
        match PmData::open(p).map_err(|e| e.to_string()).and_then(|mut pm| g::write_grades(&mut pm, &dir.join("boss_rush_grades.csv")).map_err(|e| e.to_string())) {
            Ok(n) => println!("boss_rush_grades.csv written from {place}: {n} grades"),
            Err(e) => {
                eprintln!("boss_rush_grades.csv not written: {e}");
                std::process::exit(1);
            }
        }
        // the fallback week schedule too (the meter reads the install's at run time; this is what it uses when it can't)
        match PmData::open(p).map_err(|e| e.to_string()).and_then(|mut pm| g::read_cycles(&mut pm).map_err(|e| e.to_string())) {
            Ok(cycles) => match g::write_json(&dir.join("boss_rush_cycles.json"), &cycles) {
                Ok(()) => println!("boss_rush_cycles.json written from {place}"),
                Err(e) => {
                    eprintln!("boss_rush_cycles.json not written: {e}");
                    std::process::exit(1);
                }
            },
            Err(e) => {
                eprintln!("boss_rush_cycles.json not read: {e}");
                std::process::exit(1);
            }
        }
    }
    let catalog = g::catalog_drift(game.as_deref(), &dir.join("boss_catalog.csv"), None);
    let grades = match &game {
        Some(p) => match PmData::open(p) {
            Ok(mut pm) => g::grades_drift(Some(&mut pm), &dir.join("boss_rush_grades.csv")),
            Err(e) => Ok(vec![format!("the game data can't be read: {e}")]),
        },
        None => g::grades_drift(None, &dir.join("boss_rush_grades.csv")),
    };
    let mut stop = false;
    for (name, drift) in [("boss_catalog.csv", catalog), ("boss_rush_grades.csv", grades)] {
        let drift = drift.unwrap_or_else(|e| vec![format!("can't be checked: {e}")]);
        if drift.is_empty() {
            println!("{name} checked against {place}");
            continue;
        }
        println!("{name} differs from {place}:");
        for line in drift.iter().take(40) {
            println!("  {line}");
        }
        println!("  fix: `cargo run --release -p alogs-gamedata --example check_data -- crates/alogs-meter/res --write` from the top of the repository (rewrites {name} and boss_rush_grades.csv in crates/alogs-meter/res from the installed game), then read the diff; or update the game first");
        stop = true;
    }
    if stop {
        eprintln!("build stopped: the shipped game data is out of date");
        std::process::exit(1);
    }
}
