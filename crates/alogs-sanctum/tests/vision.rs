//! vision.rs on made-up pictures: where the game's interface is, PNG loading as OpenCV loads it, and the view-cone
//! heading.

use alogs_sanctum::cv::{self, Interp, Mat};
use alogs_sanctum::vision;

#[test]
fn the_interface_goes_from_edge_to_edge() {
    assert_eq!(vision::hud(1920, 1080), (0, 0, 1920, 1080));
    assert_eq!(vision::hud(1280, 1024), (0, 0, 1280, 720));
    assert!((vision::ui_scale(3840, 2160) - 2.0).abs() < 1e-9);
    // 21:9: as tall as the window, and as wide
    assert_eq!(vision::hud(2560, 1080), (0, 0, 2560, 1080));
    assert_eq!(vision::hud(3440, 1440), (0, 0, 3440, 1440));
    assert!((vision::ui_scale(3440, 1440) - 4.0 / 3.0).abs() < 1e-9);
}

#[test]
fn png_loads_as_bgra() {
    let dir = std::env::temp_dir().join(format!("alogs-vision-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("t.png");
    {
        let f = std::fs::File::create(&p).unwrap();
        let mut e = png::Encoder::new(f, 2, 1);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(&[10, 20, 30, 40, 50, 60, 70, 80]).unwrap();
    }
    let m = vision::imread(&p).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    assert_eq!((m.w, m.h, m.c), (2, 1, 4));
    assert_eq!(m.data, vec![30, 20, 10, 40, 70, 60, 50, 80]);
}

/// A dark minimap with a white 70-degree wedge centred on `deg` (clockwise from north).
fn cone(deg: f64) -> Mat {
    let n = 210;
    let mut m = Mat::new(n, n, 3);
    m.data.fill(40);
    let c = n as f64 / 2.0;
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = (x as f64 + 0.5 - c, y as f64 + 0.5 - c);
            let r = (dx * dx + dy * dy).sqrt();
            let a = (dx.atan2(-dy).to_degrees() + 360.0) % 360.0;
            let d = ((a - deg + 540.0) % 360.0 - 180.0).abs();
            if r < 80.0 && d < 35.0 {
                let i = (y * n + x) * 3;
                m.data[i..i + 3].fill(240);
            }
        }
    }
    m
}

#[test]
fn view_cone_gives_the_heading() {
    for deg in [0.0, 45.0, 137.0, 270.0, 350.0] {
        let (h, conf) = vision::from_view_cone(&cone(deg), 1.0);
        let h = h.unwrap_or_else(|| panic!("no heading for {deg}"));
        let err = ((h - deg + 540.0) % 360.0 - 180.0).abs();
        assert!(err < 3.0, "{deg}: got {h}");
        assert!(conf > 0.5);
        let (c, _) = vision::from_view_cone_centroid(&cone(deg), 1.0);
        let err = ((c.unwrap() - deg + 540.0) % 360.0 - 180.0).abs();
        assert!(err < 5.0, "centroid {deg}: got {c:?}");
    }
    let mut dark = Mat::new(210, 210, 3);
    dark.data.fill(40);
    assert!(vision::from_view_cone(&dark, 1.0).0.is_none());
}

use alogs_sanctum::detectors::{self, Anchor};
use alogs_sanctum::engine::heading::{corner_rect, in_corner};
use alogs_sanctum::layout_db::{Layout, LayoutDb};
use alogs_sanctum::settings::Settings;
use alogs_sanctum::vision::{DoorLocator, MapArtCache, MinimapTracker};
use std::path::PathBuf;
use std::sync::Arc;

/// A made-up floor plan: random rooms joined by corridors, grey floor on a transparent sheet.
fn floor_plan(w: usize, h: usize) -> Vec<u8> {
    let mut seed = 12345u64;
    let mut rnd = |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((seed >> 33) as usize) % n
    };
    let mut a = vec![0u8; w * h * 4];
    let fill = |a: &mut Vec<u8>, x0: usize, y0: usize, x1: usize, y1: usize| {
        for y in y0..y1.min(h) {
            for x in x0..x1.min(w) {
                a[(y * w + x) * 4..(y * w + x) * 4 + 4].copy_from_slice(&[200, 200, 200, 255]);
            }
        }
    };
    let mut prev: Option<(usize, usize)> = None;
    for _ in 0..40 {
        let (rw, rh) = (30 + rnd(90), 30 + rnd(90));
        let (x, y) = (rnd(w - rw), rnd(h - rh));
        fill(&mut a, x, y, x + rw, y + rh);
        let c = (x + rw / 2, y + rh / 2);
        if let Some(p) = prev {
            fill(&mut a, p.0.min(c.0), p.1, p.0.max(c.0) + 12, p.1 + 12);
            fill(&mut a, c.0, p.1.min(c.1), c.0 + 12, p.1.max(c.1) + 12);
        }
        prev = Some(c);
    }
    a
}

/// The minimap the game would draw around art spot p at `s` screen px per art px (dark ground, grey floor).
fn minimap(art: &[u8], w: usize, h: usize, p: (f64, f64), s: f64, n: usize) -> Mat {
    let mut m = Mat::new(n, n, 3);
    m.data.fill(22);
    for y in 0..n {
        for x in 0..n {
            let ax = (p.0 + (x as f64 + 0.5 - n as f64 / 2.0) / s) as i64;
            let ay = (p.1 + (y as f64 + 0.5 - n as f64 / 2.0) / s) as i64;
            if ax >= 0 && ay >= 0 && (ax as usize) < w && (ay as usize) < h && art[(ay as usize * w + ax as usize) * 4 + 3] > 0 {
                m.data[(y * n + x) * 3..(y * n + x) * 3 + 3].fill(200);
            }
        }
    }
    m
}

/// The made-up floor plan as a Sanctum's map in a folder of its own: the folder, the plan, the layout, its art, and a
/// spot on its floor away from the edges.
fn made_up_sanctum(name: &str, w: usize, h: usize) -> (PathBuf, Vec<u8>, Layout, Arc<MapArtCache>, (f64, f64)) {
    let dir = std::env::temp_dir().join(format!("alogs-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let art = floor_plan(w, h);
    {
        let mut e = png::Encoder::new(std::fs::File::create(dir.join("floor.png")).unwrap(), w as u32, h as u32);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(&art).unwrap();
    }
    let json = format!(r#"{{"layouts":[{{"layout":7,"kind":"sanctum","image":"floor.png","imageSize":[{w},{h}]}}]}}"#);
    std::fs::write(dir.join("layouts.json"), json).unwrap();
    let db = Arc::new(LayoutDb::load(&dir).unwrap());
    let layout = db.layouts[0].clone();
    let on_floor = |x: usize, y: usize| art[(y * w + x) * 4 + 3] > 0;
    let p = (300..600).flat_map(|y| (300..600).map(move |x| (x, y))).find(|&(x, y)| on_floor(x, y)).unwrap();
    (dir, art, layout, Arc::new(MapArtCache::new(db)), (p.0 as f64, p.1 as f64))
}

#[test]
fn minimap_tracker_finds_and_follows_the_player() {
    let (w, h) = (900, 700);
    let (dir, art, layout, arts, p) = made_up_sanctum("tracker", w, h);
    let mut t = MinimapTracker::new(arts);
    let got = t.locate(&minimap(&art, w, h, p, 0.6, 240), &layout, 1.0);
    let got = got.unwrap_or_else(|| panic!("not found: {}", t.last_info));
    assert!((got.0 - p.0).abs() + (got.1 - p.1).abs() < 6.0, "found {got:?}, was at {p:?}: {}", t.last_info);
    // walk a little: tracked at full detail near the last fix
    let q = (p.0 + 8.0, p.1 - 5.0);
    let got = t.locate(&minimap(&art, w, h, q, 0.6, 240), &layout, 1.0).unwrap_or_else(|| panic!("lost: {}", t.last_info));
    std::fs::remove_dir_all(&dir).ok();
    assert!((got.0 - q.0).abs() + (got.1 - q.1).abs() < 8.0, "followed to {got:?}, was at {q:?}: {}", t.last_info);
}

/// `m` put on a picture with its corner at (x, y).
fn put(on: &mut Mat, m: &Mat, x: usize, y: usize) {
    for r in 0..m.h {
        let at = ((y + r) * on.w + x) * 3;
        on.data[at..at + m.w * 3].copy_from_slice(m.row(r));
    }
}

/// Windows as wide as 16:9, and two 21:9 ones.
const WINDOWS: [(usize, usize); 4] = [(1920, 1080), (2560, 1440), (2560, 1080), (3440, 1440)];

/// The game draws its minimap at the window's left edge on a window of any width (seen at 3440 x 1440: its middle at
/// 244, 185), sized by the window's height: the player is found on it, the way the engine cuts it out.
#[test]
fn the_minimap_is_found_on_a_wide_window() {
    let (aw, ah) = (900, 700);
    let (dir, art, layout, arts, p) = made_up_sanctum("wide", aw, ah);
    for (w, h) in WINDOWS {
        let ui = h as f64 / 1080.0;
        let px = |v: f64| (v * ui).round() as usize;
        let mut window = Mat::filled(w, h, 3, 90);
        put(&mut window, &minimap(&art, aw, ah, p, 0.6 * ui, px(210.0)), px(75.0), px(32.0));
        let rc = detectors::to_client(Settings::default().minimap_region, Anchor::TopLeft, w, h);
        let corner = corner_rect(rc, w, h);
        let top = window.roi(corner.0 as usize, corner.1 as usize, corner.2 as usize, corner.3 as usize);
        let ic = in_corner(rc, corner);
        let mut t = MinimapTracker::new(arts.clone());
        let got = t.locate(&top.roi(ic.0, ic.1, ic.2, ic.3), &layout, ui).unwrap_or_else(|| panic!("{w} x {h}: not found: {}", t.last_info));
        assert!((got.0 - p.0).abs() + (got.1 - p.1).abs() < 6.0, "{w} x {h}: found {got:?}, was at {p:?}: {}", t.last_info);
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// The open map's title is at the window's left edge too, and a door may show anywhere right of the zoom bar there: the
/// layout is lined up with the game's map.
#[test]
fn the_open_map_is_lined_up_on_a_wide_window() {
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app/SanctumHelper/Assets");
    let icon = |n: &str| vision::imread(&assets.join("icons").join(n)).unwrap();
    let (title, orange, blue) = (icon("map_header.png"), icon("screen_door_orange.png"), icon("screen_door_blue.png"));
    let db = Arc::new(LayoutDb::load(&assets).unwrap());
    let l = db.by_number(31).unwrap().clone();
    let (o, b) = (l.orange().unwrap().img.clone(), l.blue().unwrap().img.clone());
    for (w, h) in WINDOWS {
        let ui = h as f64 / 1080.0;
        // the map at its usual zoom, with the door further left 200 px in (at 1080p) and the higher one 300 px down
        let s = 0.632 * ui;
        let (tx, ty) = (200.0 * ui - s * o[0].min(b[0]), 300.0 * ui - s * o[1].min(b[1]));
        let mut window = Mat::filled(w, h, 3, 25);
        let sized = |m: &Mat| cv::resize(m, 0, 0, ui, ui, Interp::Linear);
        put(&mut window, &sized(&title), (70.0 * ui) as usize, (32.0 * ui) as usize);
        for (door, at) in [(&orange, &o), (&blue, &b)] {
            // (a door's spot is 11 px below its icon's middle)
            let m = sized(door);
            let (x, y) = (s * at[0] + tx - m.w as f64 / 2.0, s * at[1] + ty - 11.0 * ui - m.h as f64 / 2.0);
            put(&mut window, &m, x.round() as usize, y.round() as usize);
        }
        let mut doors = DoorLocator::new(Arc::new(MapArtCache::new(db.clone())), Some(title.clone()), Some(orange.clone()), Some(blue.clone()));
        let pose = doors.locate(&window, &[&l], &mut None, None, None).unwrap_or_else(|| panic!("{w} x {h}: not lined up: {}", doors.last_info));
        assert!((pose.scale / s - 1.0).abs() < 0.02, "{w} x {h}: {pose:?}, drawn at {s:.3}");
        for at in [&o, &b] {
            let (said, drawn) = (pose.to_screen(at[0], at[1]), (s * at[0] + tx, s * at[1] + ty));
            assert!((said.0 - drawn.0).hypot(said.1 - drawn.1) < 4.0 * ui, "{w} x {h}: a door at {said:?}, drawn at {drawn:?}");
        }
    }
}
