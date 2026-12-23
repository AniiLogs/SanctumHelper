//! SanctumHelper.exe: the Lost Sanctum map over the game. Run by the aLogs app with `--hosted --parent <pid>` (it is
//! the drop-in for the C# build); standalone it runs the same way without the app's window (the C# tray icon and
//! settings window aren't part of the port: the aLogs app is the settings UI). Port of `App.xaml.cs`.
//!
//! Other arguments: `--assets <dir>` (Assets beside the exe otherwise), `--player-log <file>` (the game's own
//! otherwise), `--place-test` (placement of the on-screen map without the engine), `--challenge-test <png> <out>`
//! (does a saved screen show a challenge's "Victory Conditions"?), `--render-layout <n> <out.png>` (a layout as the
//! layout browser draws it), `--build-maps` (every map built from the installed game now, at full pace: build.rs).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use alogs_sanctum::build;
use alogs_sanctum::cv::{self, Interp};
use alogs_sanctum::engine::{Engine, OverlayFrame, Place};
use alogs_sanctum::game_layouts::Game;
use alogs_sanctum::hosted::{self, Hosted};
use alogs_sanctum::input::KeyHook;
use alogs_sanctum::layout_db::LayoutDb;
use alogs_sanctum::notices::Toasts;
use alogs_sanctum::ocr::OcrService;
use alogs_sanctum::overlay::canvas::Rgba;
use alogs_sanctum::overlay::view::difficulty_color;
use alogs_sanctum::overlay::window::OverlayWindow;
use alogs_sanctum::settings::{self, Settings};
use alogs_sanctum::web_map::WebMap;
use alogs_sanctum::{engine, lang, log, vision};
use std::path::PathBuf;
use std::sync::mpsc::channel;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

fn arg_after(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

/// One Sanctum Helper at a time (`Local\SanctumHelper.Single`, as the C# build): false when another runs.
#[cfg(windows)]
fn single_instance() -> bool {
    use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    let name: Vec<u16> = "Local\\SanctumHelper.Single".encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let h = CreateMutexW(std::ptr::null(), 1, name.as_ptr());
        // (the handle is kept for the life of the process)
        !h.is_null() && GetLastError() != ERROR_ALREADY_EXISTS
    }
}

#[cfg(not(windows))]
fn single_instance() -> bool {
    true
}

/// The game's own log, where the game keeps it.
fn game_log() -> PathBuf {
    PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join("AppData").join("LocalLow").join("Aniimo").join("Aniimo").join("Player.log")
}

fn main() {
    alogs_capture::win::real_pixels();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let log_path = arg_after(&args, "--player-log").map(PathBuf::from).unwrap_or_else(game_log);
    if args.iter().any(|a| a == "--build-maps") {
        // (beside a helper that runs, or with none: it takes no part in what that one does)
        std::process::exit(build::now(&log_path));
    }
    let assets = hosted::assets_dir(&args);
    if args.first().map(String::as_str) == Some("--challenge-test") && args.len() >= 3 {
        let text = vision::imread(&PathBuf::from(&args[1])).map_or("(no picture)".to_string(), |shot| {
            let shot = if shot.c == 4 { cv::bgra2bgr(&shot) } else { shot };
            let f = 1080.0 / shot.h as f64;
            let small = cv::resize(&shot, 0, 0, f, f, Interp::Area);
            engine::run::challenge_text(&OcrService::new(None), &small).unwrap_or_else(|| "(none)".into())
        });
        let _ = std::fs::write(&args[2], text);
        return;
    }
    let settings = Settings::load();
    let store = build::store();
    // (is every map still to be built from the installed game? the build whose maps are in use)
    let (mut build_maps, mut maps_in_use): (bool, Option<PathBuf>) = (false, None);
    let mut game = None;
    let db = match LayoutDb::load(&assets) {
        Ok(mut d) => {
            if !args.iter().any(|a| a == "--place-test") {
                let drawing = args.iter().any(|a| a == "--render-layout");
                game = Game::find(Some(&log_path));
                // every map as the player's own game has it, when a build of the game's files as they are now is
                // kept (build.rs): in place of the ones that came with the helper
                let kept = game.as_ref().and_then(|g| build::kept(&store, Some(g)));
                match kept.as_ref().map(|k| d.take_from_game(k)) {
                    Some(Ok((replaced, added))) => {
                        let k = kept.unwrap();
                        if !drawing {
                            log::write(&format!("maps: the game's own (its build {}), built from its files on this PC: {replaced} in place of the ones that came with the helper, {added} more", k.version));
                            build::tidy(&store, Some(&k.root));
                        }
                        maps_in_use = Some(k.root);
                    }
                    other if !drawing => {
                        // as before there were builds: Sanctums the game's pools name that these maps lack are built at
                        // once (a second, once a game update)...
                        let have: Vec<i64> = d.layouts.iter().map(|l| l.scene).collect();
                        let found = alogs_sanctum::game_layouts::missing(&have, Some(&log_path), &settings::dir().join("game-layouts"));
                        found.told.iter().for_each(|t| log::write(t));
                        d.add_from_game(found);
                        match other {
                            // (a whole build that can't be read: building it again would make the same)
                            Some(Err(e)) => log::write(&format!("maps: the build from the game's files could not be read ({e}): the ones that came with the helper are used")),
                            // ...then every map, behind everything else (below)
                            _ => build_maps = game.is_some(),
                        }
                    }
                    _ => {}
                }
            }
            Arc::new(d)
        }
        Err(e) => {
            log::write(&format!("could not load the layout data from {}: {e}", assets.display()));
            std::process::exit(2);
        }
    };
    lang::init(&assets, &settings.language, &settings.game_language);
    if args.first().map(String::as_str) == Some("--render-layout") && args.len() >= 3 {
        if let Some(layout) = args[1].parse::<i64>().ok().and_then(|n| db.by_number(n))
            && let Some(p) = hosted::render_preview(&db, &settings, layout, 900, 600)
        {
            let _ = p.save_png(&args[2]);
        }
        return;
    }
    let settings = Arc::new(RwLock::new(settings));
    if args.iter().any(|a| a == "--place-test") {
        // placement of the on-screen map without the engine (works beside a running copy)
        let Some(mut ov) = OverlayWindow::new(db, settings) else { return };
        ov.begin_placement();
        while ov.is_placing() {
            ov.tick(Default::default());
            std::thread::sleep(Duration::from_millis(16));
        }
        return;
    }
    let hosted_mode = args.iter().any(|a| a == "--hosted");
    if !single_instance() {
        log::write(if hosted_mode { "hosted: another Sanctum Helper is already running" } else { "another Sanctum Helper is already running" });
        std::process::exit(if hosted_mode { 3 } else { 0 });
    }
    {
        let s = settings.read().unwrap();
        log::write(&format!(
            "start v{} (Rust), {} layouts, key {}, difficulty {}, language {} (game {})",
            env!("CARGO_PKG_VERSION"),
            db.layouts.len(),
            alogs_sanctum::input::key_name(s.hold_key as i32),
            s.difficulty,
            lang::code(),
            lang::game_code()
        ));
    }
    let first_run = !settings::dir().join("settings.json").exists();
    if first_run {
        settings.read().unwrap().save();
    }
    let hook = Arc::new(KeyHook::new(settings.read().unwrap().hold_key as i32));
    let Some(mut overlay) = OverlayWindow::new(db.clone(), settings.clone()) else {
        log::write("could not make the overlay window");
        std::process::exit(2);
    };
    let mut toasts = Toasts::new(settings.clone());
    let player_log = arg_after(&args, "--player-log").map(PathBuf::from);
    let mut eng = Engine::new(db.clone(), settings.clone(), hook.clone(), player_log);
    // The helper's own maps as it runs (build.rs `Watch`): built from the installed game behind everything else when
    // no build of the game's files as they are was there to take, and the helper started again for a new build.
    let mut maps = build::Watch::new(store.clone(), game.clone(), build_maps, maps_in_use.clone(), Instant::now());
    let mut next_maps_look = Instant::now() + Duration::from_secs(5);
    let (ftx, frames) = channel::<OverlayFrame>();
    eng.on_frame(move |f| {
        let _ = ftx.send(f);
    });
    let (ntx, notes) = channel::<(String, Option<String>)>();
    eng.on_notify(move |t, d| {
        let _ = ntx.send((t.to_string(), d.map(str::to_string)));
    });
    let (ctx, fallbacks) = channel::<()>();
    eng.on_capture_fallback(move || {
        let _ = ctx.send(());
    });
    let (ltx, languages) = channel::<()>();
    eng.on_language_detected(move || {
        let _ = ltx.send(());
    });
    eng.start();
    // the live map page for a browser (this PC; other devices with the network switch on)
    let web = WebMap::start(db.clone(), settings.clone());
    web.ensure_code();
    let mut host = if hosted_mode {
        let parent = arg_after(&args, "--parent").and_then(|p| p.parse::<u32>().ok());
        log::write("hosted by the aLogs app");
        Some(Hosted::new(settings.clone(), db.clone(), hook.clone(), parent))
    } else {
        None
    };
    let mut next_host = Instant::now();
    loop {
        let t0 = Instant::now();
        for f in frames.try_iter() {
            web.frame(&f);
            overlay.apply(f);
        }
        for (text, diff) in notes.try_iter() {
            let accent = diff.as_deref().map_or(Rgba::rgb(0x5C, 0xB8, 0xFF), |d| difficulty_color(Some(d)));
            toasts.notify(&text, accent, eng.status().client);
        }
        if fallbacks.try_iter().count() > 0 {
            overlay.apply_capture_mode(true);
        }
        let mut language = languages.try_iter().count() > 0;
        if let Some(h) = host.as_mut()
            && Instant::now() >= next_host
        {
            next_host = Instant::now() + Duration::from_millis(250);
            let asks = h.tick(&eng);
            if asks.quit {
                break;
            }
            if asks.position_map {
                overlay.begin_placement();
            }
            if asks.settings_changed {
                overlay.apply_capture_mode(false);
                web.ensure_code();
            }
            language |= asks.language_changed;
        }
        if language {
            let (al, gl) = {
                let s = settings.read().unwrap();
                (s.language.clone(), s.game_language.clone())
            };
            lang::apply(&al, &gl);
            eng.game_language_changed();
            if let Some(h) = &host {
                h.write_info();
            }
        }
        // A new build of the maps is there (the helper's own, behind; or the Build maps button's): hosted, the helper
        // ends between runs and aLogs starts it again within seconds, with the new maps. On its own it uses them
        // the next time it starts.
        if Instant::now() >= next_maps_look {
            next_maps_look = Instant::now() + Duration::from_secs(3);
            let st = eng.status();
            let in_egg_heist = st.in_run || st.layout.is_some() || matches!(st.game_log_place, Some(Place::Island | Place::Sanctum));
            match maps.look(in_egg_heist, host.is_some(), Instant::now()) {
                build::Wanted::Build(game) => build::behind(game, store.clone()),
                build::Wanted::StartAgain => {
                    log::write("maps: a new build from the game's files is there: ending to start again with it (aLogs starts the helper again)");
                    break;
                }
                build::Wanted::Nothing => {}
            }
        }
        overlay.tick(eng.heading());
        let hint = eng.gi_hint();
        toasts.set_hint(hint.as_deref().map(|t| (t, Rgba::rgb(0xFF, 0xB0, 0x3B))), eng.status().client);
        toasts.tick();
        let spent = t0.elapsed();
        if spent < Duration::from_millis(16) {
            std::thread::sleep(Duration::from_millis(16) - spent);
        }
    }
    log::write("closing");
    drop(eng);
    settings.read().unwrap().save();
}
