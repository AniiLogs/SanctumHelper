//! The overlay draws each style of map for a real layout (from reference/, skipped without it). Set
//! OVERLAY_SHOTS=<folder> to keep the pictures for a look (never in the repo: they hold the game's map art).

use alogs_sanctum::engine::OverlayFrame;
use alogs_sanctum::layout_db::LayoutDb;
use alogs_sanctum::overlay::canvas::Canvas;
use alogs_sanctum::overlay::view::{self, OverlayView};
use alogs_sanctum::settings::Settings;
use alogs_sanctum::vision::MapPose;
use std::path::PathBuf;
use std::sync::Arc;

#[test]
fn every_style_draws() {
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app/SanctumHelper/Assets");
    if !assets.exists() {
        eprintln!("skipped: reference/ not cloned");
        return;
    }
    let db = Arc::new(LayoutDb::load(&assets).unwrap());
    let l = db.by_number(53).unwrap().clone();
    let me = l.orange().map(|o| (o.img[0] + 60.0, o.img[1] + 40.0)).unwrap();
    let keep = std::env::var_os("OVERLAY_SHOTS").map(PathBuf::from);
    let mut view = OverlayView::new(db.clone());
    let client = (0, 0, 1920, 1080);
    let mut cases: Vec<(String, Settings, OverlayFrame)> = vec![];
    for style in ["Corner", "Disc", "Radar", "Compass", "Overlay"] {
        let mut s = Settings::default();
        s.mini_map_mode = style.into();
        let f = OverlayFrame { client, visible: true, layout: Some(53), player: Some(me), player_fresh: true, mini: true, heading: Some(40.0), camera: Some(60.0), difficulty: Some("Hard".into()), ..Default::default() };
        cases.push((style.into(), s, f));
    }
    let mut s = Settings::default();
    s.show_labels = true;
    let big = OverlayFrame { client, visible: true, layout: Some(53), player: Some(me), mini: true, big: true, heading: Some(200.0), ..Default::default() };
    cases.push(("Big".into(), s.clone(), big));
    let full = OverlayFrame { client, visible: true, layout: Some(53), player: Some(me), pose: Some(MapPose { layout: 53, scale: 0.6, tx: 300.0, ty: 60.0, inliers: 100, rotation: 0.0 }), heading: Some(90.0), difficulty: Some("Chaos".into()), ..Default::default() };
    cases.push(("Full".into(), s.clone(), full));
    let unaligned = OverlayFrame { client, visible: true, layout: Some(53), status: "x".into(), ..Default::default() };
    cases.push(("Unaligned".into(), s, unaligned));
    // the corner map at its window size (the panel plus room for labels), art already decoded: one display frame
    {
        let (s, f) = (&cases[0].1, &cases[0].2);
        let mut cv = Canvas::new(1920, 1080).unwrap();
        view.render(&mut cv, s, f, None, None, None);
        view.offset = (1300.0, 30.0);
        let t = std::time::Instant::now();
        for _ in 0..20 {
            let mut cv = Canvas::new(450, 450).unwrap();
            view.render(&mut cv, s, f, None, None, None);
            let _ = cv.finish();
        }
        eprintln!("corner map frame: {:.1} ms", t.elapsed().as_secs_f64() * 1000.0 / 20.0);
        if std::env::var_os("OVERLAY_PROFILE").is_some() {
            let mut bare = s.clone();
            for k in ["doors", "key", "challenge", "pile", "pot", "mound", "simple", "exquisite", "luxurious", "legendary", "nest", "lucky", "altar"] {
                bare.layers.insert(k.into(), false);
            }
            let t = std::time::Instant::now();
            for _ in 0..20 {
                let mut cv = Canvas::new(450, 450).unwrap();
                view.render(&mut cv, &bare, f, None, None, None);
                let _ = cv.finish();
            }
            eprintln!("  without markers: {:.1} ms", t.elapsed().as_secs_f64() * 1000.0 / 20.0);
            let t = std::time::Instant::now();
            for _ in 0..20 {
                let mut cv = Canvas::new(450, 450).unwrap();
                cv.push_opacity(0.8);
                cv.pop_layer();
                let _ = cv.finish();
            }
            eprintln!("  empty canvas + one layer: {:.1} ms", t.elapsed().as_secs_f64() * 1000.0 / 20.0);
        }
        view.offset = (0.0, 0.0);
    }
    for (name, s, f) in cases {
        let mut cv = Canvas::new(1920, 1080).unwrap();
        view.render(&mut cv, &s, &f, None, None, None);
        let pix = cv.finish();
        let drawn = pix.data().chunks_exact(4).filter(|p| p[3] > 0).count();
        assert!(drawn > 2000, "{name}: only {drawn} pixels drawn");
        if let Some(dir) = &keep {
            std::fs::create_dir_all(dir).unwrap();
            pix.save_png(dir.join(format!("{name}.png"))).unwrap();
        }
    }
}

/// On a window wider than 16:9 the game's minimap is at the window's left edge and the party at its right one: the
/// on-screen map covers the one, or starts beside the other, and a map dragged there stays clear of the minimap.
#[test]
fn the_on_screen_map_of_a_wide_window() {
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app/SanctumHelper/Assets");
    let view = OverlayView::new(Arc::new(LayoutDb::load(&assets).unwrap()));
    let mut s = Settings::default();
    for (w, h) in [(1920.0, 1080.0), (2560.0, 1080.0), (3440.0, 1440.0)] {
        let ui = h / 1080.0;
        s.mini_map_corner = "TopRight".into();
        let r = view.mini_panel(&s, "Corner", w, h, ui);
        assert!((r.0 + r.2 - (w - 240.0 * ui)).abs() < 0.01, "{w} x {h}: {r:?}");
        s.mini_map_corner = "OverGame".into();
        let r = view.mini_panel(&s, "Corner", w, h, ui);
        assert!((r.0 - 75.0 * ui).abs() < 1.0 && (r.1 - 32.0 * ui).abs() < 1.0 && (r.2 - 210.0 * ui).abs() < 1.0, "{w} x {h}: {r:?}");
        let r = view::fit((100.0 * ui, 60.0 * ui, 260.0 * ui, 260.0 * ui), w, h, ui);
        assert!(r.0 >= 300.0 * ui || r.1 >= 260.0 * ui, "{w} x {h}: over the game's minimap at {r:?}");
    }
}

/// A boss room gets its dashed frame in the boss colour (with Sanctum Helper's assets, from reference/ or a
/// SanctumHelper/ checkout; skipped without them). Set OVERLAY_SHOTS=<folder> to keep the picture.
#[test]
fn the_boss_room_is_framed() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let Some(assets) = ["reference/SanctumHelper/app/SanctumHelper/Assets", "SanctumHelper/app/SanctumHelper/Assets"].iter().map(|p| root.join(p)).find(|p| p.join("layouts.json").exists()) else {
        eprintln!("skipped: no Sanctum Helper assets");
        return;
    };
    let db = Arc::new(LayoutDb::load(&assets).unwrap());
    let Some(l) = db.layouts.iter().find(|l| l.boss_rooms().next().is_some()).cloned() else { return };
    let r = l.room_rect(l.boss_rooms().next().unwrap()).unwrap();
    let pose = MapPose { layout: l.number, scale: 0.5, tx: 100.0, ty: 20.0, inliers: 100, rotation: 0.0 };
    let at = |x: f64, y: f64| ((x * pose.scale + pose.tx).round() as u32, (y * pose.scale + pose.ty).round() as u32);
    let mut view = OverlayView::new(db.clone());
    let boss_pixels = |s: &Settings, view: &mut OverlayView| {
        let f = OverlayFrame { client: (0, 0, 1920, 1080), visible: true, layout: Some(l.number), pose: Some(pose.clone()), ..Default::default() };
        let mut cv = Canvas::new(1920, 1080).unwrap();
        view.render(&mut cv, s, &f, None, None, None);
        let pix = cv.finish();
        // along the frame's top edge: the boss colour (FF7A6B, premultiplied, so only its hue is compared)
        let ((x0, y0), (x1, _)) = (at(r[0], r[1]), at(r[2], r[3]));
        let n = (x0 + 8..x1 - 8)
            .filter(|&x| (y0.saturating_sub(2)..=y0 + 2).any(|y| pix.pixel(x, y).is_some_and(|p| p.red() > 150 && p.red() > p.green() + 60 && p.green() > p.blue())))
            .count();
        (n, pix)
    };
    let mut s = Settings::default();
    s.show_labels = true;
    let (on, pix) = boss_pixels(&s, &mut view);
    s.layers.insert("challenge".into(), false);
    let (off, _) = boss_pixels(&s, &mut view);
    if let Some(dir) = std::env::var_os("OVERLAY_SHOTS").map(PathBuf::from) {
        std::fs::create_dir_all(&dir).unwrap();
        pix.save_png(dir.join(format!("Boss-{}.png", l.number))).unwrap();
    }
    assert!(on > off + 20, "{}: boss frame {on} px on its top edge, {off} with the Challenge layer off", l.title());
}

/// Where a Lucky Pouchwisp can appear gets its dashed ring (rose; the water's blue under water), on the layer of its
/// own, and by the run's difficulty: a spot whose spawners are all Chaos only is not drawn on a run the helper knows
/// to be on Nightmare, and is while it knows of no difficulty, or only of one the Sanctum is in no pool of. Its label
/// is above the ring, whole, whatever lies beside it. Layout 73 has one spot of every difficulty (room 108)
/// and two of Chaos only (rooms 57 and 109); Layout 71's room 9 has one under water. Set OVERLAY_SHOTS=<folder> to
/// keep the pictures.
#[test]
fn a_possible_lucky_pouchwisp_is_drawn_by_the_difficulty() {
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app/SanctumHelper/Assets");
    if !assets.exists() {
        eprintln!("skipped: reference/ not cloned");
        return;
    }
    let db = Arc::new(LayoutDb::load(&assets).unwrap());
    let keep = std::env::var_os("OVERLAY_SHOTS").map(PathBuf::from);
    let mut view = OverlayView::new(db.clone());
    // the pixels of the ring's colour on the ring of each spot, in the order of the layout's marks: (room, rose,
    // blue), and the pixels of the label's colour just above the ring, from the ring's middle
    let mut look = |n: i64, s: &Settings, difficulty: Option<&str>, name: &str| -> (Vec<(i64, usize, usize)>, Vec<Vec<(i64, i64)>>) {
        let l = db.by_number(n).unwrap();
        let pose = MapPose { layout: n, scale: 0.5, tx: 100.0, ty: 20.0, inliers: 100, rotation: 0.0 };
        let f = OverlayFrame { client: (0, 0, 1920, 1080), visible: true, layout: Some(n), pose: Some(pose.clone()), difficulty: difficulty.map(str::to_string), ..Default::default() };
        let mut cv = Canvas::new(1920, 1080).unwrap();
        view.render(&mut cv, s, &f, None, None, None);
        let pix = cv.finish();
        if let Some(dir) = &keep {
            std::fs::create_dir_all(dir).unwrap();
            pix.save_png(dir.join(format!("Lucky-{n}-{name}.png"))).unwrap();
        }
        // (the ring's radius at this size: 36 px of icon times 0.62)
        let r = 36.0 * 0.62;
        // a pixel of the rose's hue, or of the water's blue (FF9AC8 and 4FC3F7 at the ring's strength: only the hue is
        // compared; as wider numbers, since a level and its margin are more than a byte holds)
        let levels = |p: tiny_skia::PremultipliedColorU8| (i32::from(p.red()), i32::from(p.green()), i32::from(p.blue()));
        let is_rose = |p: tiny_skia::PremultipliedColorU8| {
            let (red, green, blue) = levels(p);
            red > 180 && green > 110 && blue > green + 25 && red > blue + 25
        };
        let is_blue = |p: tiny_skia::PremultipliedColorU8| {
            let (red, green, blue) = levels(p);
            blue > 180 && blue > red + 100 && green > red + 60
        };
        let labels = l.markers.iter().filter(|m| m.kind == "lucky").map(|m| {
            let c = (m.img[0] * pose.scale + pose.tx, m.img[1] * pose.scale + pose.ty);
            // (the label's bottom is 5 px above the ring, its text some 15 px high; as wide as its words)
            let mut rose = vec![];
            for y in (c.1 - r - 24.0) as i64..=(c.1 - r - 4.0) as i64 {
                for x in (c.0 - 160.0) as i64..=(c.0 + 160.0) as i64 {
                    if pix.pixel(x.max(0) as u32, y.max(0) as u32).is_some_and(is_rose) {
                        rose.push((x - c.0.round() as i64, y - c.1.round() as i64));
                    }
                }
            }
            rose
        }).collect();
        let rings = l.markers.iter().filter(|m| m.kind == "lucky").map(|m| {
            let c = (m.img[0] * pose.scale + pose.tx, m.img[1] * pose.scale + pose.ty);
            let (mut rose, mut blue) = (0, 0);
            for y in (c.1 - r - 4.0) as i64..=(c.1 + r + 4.0) as i64 {
                for x in (c.0 - r - 4.0) as i64..=(c.0 + r + 4.0) as i64 {
                    let d = (x as f64 - c.0).hypot(y as f64 - c.1);
                    let Some(p) = pix.pixel(x.max(0) as u32, y.max(0) as u32).filter(|_| (d - r).abs() <= 2.5) else { continue };
                    rose += usize::from(is_rose(p));
                    blue += usize::from(is_blue(p));
                }
            }
            (m.room, rose, blue)
        }).collect();
        (rings, labels)
    };
    let on = Settings::default();
    assert!(on.layer("lucky"), "the layer is on unless the player turns it off");
    let mut off = on.clone();
    off.layers.insert("lucky".into(), false);
    let (bare, no_labels) = look(73, &off, None, "off");
    assert_eq!(bare.iter().map(|b| b.0).collect::<Vec<_>>(), [57, 108, 109], "Layout 73's spots, by their rooms");
    // the label is above its ring, centred on it: drawn once as a picture of its own, then put down (twice here)
    for again in [false, true] {
        let labels = look(73, &on, Some("Chaos"), "Chaos").1;
        for (i, (with, without)) in labels.iter().zip(&no_labels).enumerate() {
            // (the label's own pixels: those of its colour that are not there with the layer off)
            let own: Vec<&(i64, i64)> = with.iter().filter(|p| !without.contains(p)).collect();
            assert!(own.len() > 80, "spot {i}, drawn again: {again}: {} px of the label above the ring", own.len());
            let middle = own.iter().map(|p| p.0 as f64).sum::<f64>() / own.len() as f64;
            assert!(middle.abs() < 8.0, "spot {i}, drawn again: {again}: the label's middle is {middle:.1} px from the ring's");
            let (left, right) = (own.iter().map(|p| p.0).min().unwrap(), own.iter().map(|p| p.0).max().unwrap());
            assert!(left < -40 && right > 40 && left > -110 && right < 110, "spot {i}, drawn again: {again}: the label reaches from {left} to {right} px of the ring's middle");
        }
    }
    let drawn = |got: &[(i64, usize, usize)], bare: &[(i64, usize, usize)]| -> Vec<i64> { got.iter().zip(bare).filter(|(g, b)| g.1 > b.1 + 40).map(|(g, _)| g.0).collect() };
    // (Hard: no Hard run is in Layout 73, so that is a reading left from an earlier run and as good as none)
    for (difficulty, rooms) in [(None, vec![57, 108, 109]), (Some("Chaos"), vec![57, 108, 109]), (Some("Nightmare"), vec![108]), (Some("Hard"), vec![57, 108, 109])] {
        let got = look(73, &on, difficulty, difficulty.unwrap_or("unknown")).0;
        assert_eq!(drawn(&got, &bare), rooms, "Layout 73 on {difficulty:?}: {got:?} against {bare:?} with the layer off");
    }
    assert!(drawn(&look(73, &off, Some("Chaos"), "off-chaos").0, &bare).is_empty(), "nothing with the layer off");
    // under water: the ring is the water's blue, not rose
    let (bare, got) = (look(71, &off, None, "off").0, look(71, &on, None, "unknown").0);
    let wet = db.by_number(71).unwrap().markers.iter().filter(|m| m.kind == "lucky").position(|m| m.underwater).expect("Layout 71's spot under water");
    assert!(got[wet].2 > bare[wet].2 + 40 && got[wet].1 <= bare[wet].1 + 10, "the spot under water: {:?} against {:?}", got[wet], bare[wet]);
    assert!(got.iter().zip(&bare).enumerate().filter(|(i, _)| *i != wet).all(|(_, (g, b))| g.1 > b.1 + 40), "the others are rose: {got:?} against {bare:?}");
}

/// The Tide Pearl Altars are drawn with their icon on a layer of their own, on unless the player turns it off. Set
/// OVERLAY_SHOTS=<folder> to keep the pictures.
#[test]
fn the_tide_pearl_altars_are_drawn_on_their_own_layer() {
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app/SanctumHelper/Assets");
    if !assets.exists() {
        eprintln!("skipped: reference/ not cloned");
        return;
    }
    let db = Arc::new(LayoutDb::load(&assets).unwrap());
    let l = db.by_number(71).unwrap();
    let pose = MapPose { layout: 71, scale: 0.5, tx: 100.0, ty: 20.0, inliers: 100, rotation: 0.0 };
    let f = OverlayFrame { client: (0, 0, 1920, 1080), visible: true, layout: Some(71), pose: Some(pose.clone()), ..Default::default() };
    let mut view = OverlayView::new(db.clone());
    let mut look = |s: &Settings, name: &str| {
        let mut cv = Canvas::new(1920, 1080).unwrap();
        view.render(&mut cv, s, &f, None, None, None);
        let pix = cv.finish();
        if let Some(dir) = std::env::var_os("OVERLAY_SHOTS").map(PathBuf::from) {
            std::fs::create_dir_all(&dir).unwrap();
            pix.save_png(dir.join(format!("Altars-71-{name}.png"))).unwrap();
        }
        pix
    };
    let on = Settings::default();
    assert!(on.layer("altar"));
    let mut off = on.clone();
    off.layers.insert("altar".into(), false);
    let (with, without) = (look(&on, "on"), look(&off, "off"));
    let altars: Vec<_> = l.markers.iter().filter(|m| m.kind == "altar").collect();
    assert_eq!(altars.len(), 9);
    for m in altars {
        let (x, y) = ((m.img[0] * pose.scale + pose.tx) as i64, (m.img[1] * pose.scale + pose.ty) as i64);
        let changed = (-12..=12).flat_map(|dy| (-12..=12).map(move |dx| (x + dx, y + dy))).filter(|(x, y)| with.pixel(*x as u32, *y as u32) != without.pixel(*x as u32, *y as u32)).count();
        assert!(changed > 200, "the altar of room {}: {changed} of 625 px differ with its layer on", m.room);
    }
}

/// What such a spot is called: by the game's own name for the Aniimo (the name the layouts hold, where the game's
/// words for this language have none), that it is only possible, that it is under water, and the difficulties a spot
/// of some only is one on, while the helper knows of none.
#[test]
fn a_possible_lucky_pouchwisp_is_called_what_it_is() {
    use alogs_sanctum::layout_db::Marker;
    use alogs_sanctum::overlay::view::lucky_label;
    let spot = |underwater: bool, difficulties: &[&str]| Marker { kind: "lucky".into(), name: "Lucky Pouchwisp".into(), underwater, difficulties: difficulties.iter().map(|d| d.to_string()).collect(), ..Default::default() };
    assert_eq!(lucky_label(&spot(false, &[]), None), "Possible Lucky Pouchwisp");
    assert_eq!(lucky_label(&spot(false, &[]), Some("Nightmare")), "Possible Lucky Pouchwisp");
    assert_eq!(lucky_label(&spot(true, &[]), None), "Possible Lucky Pouchwisp (underwater)");
    assert_eq!(lucky_label(&spot(false, &["Chaos"]), None), "Possible Lucky Pouchwisp  ·  Chaos");
    assert_eq!(lucky_label(&spot(false, &["Chaos"]), Some("Chaos")), "Possible Lucky Pouchwisp", "known to be on Chaos: nothing to add");
    assert_eq!(lucky_label(&spot(true, &["Nightmare", "Chaos"]), None), "Possible Lucky Pouchwisp (underwater)  ·  Nightmare, Chaos");
    assert_eq!(lucky_label(&Marker { kind: "lucky".into(), ..Default::default() }, None), "Possible Lucky Pouchwisp", "a mark without a name");
}

/// The corner map drawn from its picture of the map around the player (overlay/view.rs `panel_from_around`) is the map
/// drawn the long way: with the map on whole screen pixels, to within a few levels; anywhere, but for the map's edges
/// up to half a pixel off.
#[test]
fn the_corner_map_from_its_picture_is_the_map_drawn_the_long_way() {
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app/SanctumHelper/Assets");
    if !assets.exists() {
        eprintln!("skipped: reference/ not cloned");
        return;
    }
    let db = Arc::new(LayoutDb::load(&assets).unwrap());
    let l = db.by_number(53).unwrap().clone();
    let client = (0, 0, 1920, 1080);
    let mut s = Settings::default();
    s.mini_map_mode = "Corner".into();
    let frame = |me: (f64, f64), fresh: bool| OverlayFrame { client, visible: true, layout: Some(53), player: Some(me), player_fresh: fresh, mini: true, heading: Some(40.0), camera: Some(60.0), difficulty: Some("Hard".into()), ..Default::default() };
    let door = l.orange().map(|o| (o.img[0] + 60.0, o.img[1] + 40.0)).unwrap();
    let draw = |view: &mut OverlayView, me: (f64, f64), fresh: bool| {
        // (each of these is looked at by itself: none is left out for showing what the one before showed)
        view.forget_shown();
        let mut cv = Canvas::new(1920, 1080).unwrap();
        view.render(&mut cv, &s, &frame(me, fresh), None, None, None);
        cv.finish()
    };
    let (mut quick, mut long) = (OverlayView::new(db.clone()), OverlayView::new(db.clone()));
    // (the settings' preview draws the long way)
    long.preview = true;
    let _ = draw(&mut quick, door, true);
    let panel = quick.panel_rect;
    let scale = s.mini_map_zoom * (6.1 / l.px_per_metre().max(1.0));
    // a place that puts the map on whole screen pixels, then places a little further on (the same picture is moved),
    // then one far off (a new picture is made)
    let whole = |me: (f64, f64)| {
        let c = (panel.0 + panel.2 / 2.0, panel.1 + panel.3 / 2.0);
        ((c.0 - (c.0 - me.0 * scale).round()) / scale, (c.1 - (c.1 - me.1 * scale).round()) / scale)
    };
    let mut worst = (0u8, 0.0f64);
    for (i, me) in [door, (door.0 + 17.0, door.1 - 9.0), (door.0 + 40.0, door.1 + 31.0), (door.0 + 420.0, door.1 + 260.0)].into_iter().enumerate() {
        let me = whole(me);
        let (a, b) = (draw(&mut quick, me, i != 2), draw(&mut long, me, i != 2));
        let most = a.data().iter().zip(b.data()).map(|(x, y)| x.abs_diff(*y)).max().unwrap();
        let off = a.data().iter().zip(b.data()).filter(|(x, y)| x.abs_diff(**y) > 3).count() as f64 / a.data().len() as f64;
        worst = (worst.0.max(most), worst.1.max(off));
        assert!(a.data().iter().any(|v| *v != 0), "something is drawn");
    }
    eprintln!("the corner map from its picture against the long way: off by {} levels at most, {:.4}% of the picture by more than 3", worst.0, worst.1 * 100.0);
    // (a handful of pixels on the panel's rounded edge differ by a few levels: the edge was a layer's clip, and is now
    // the coverage the map is put down through)
    assert!(worst.0 <= 16 && worst.1 < 0.0001, "off by {} levels at most, {:.4}% by more than 3", worst.0, worst.1 * 100.0);
    // between whole pixels the map is up to half a pixel off: only its edges differ
    let me = (door.0 + 3.3, door.1 + 1.7);
    let (a, b) = (draw(&mut quick, me, true), draw(&mut long, me, true));
    let mean = a.data().iter().zip(b.data()).map(|(x, y)| f64::from(x.abs_diff(*y))).sum::<f64>() / a.data().len() as f64;
    assert!(mean < 1.0, "half a pixel off at most: {mean:.2} levels on average");
    // A drawing that would show the very picture on screen is not made: the same place again, or one a fraction of a
    // screen pixel on with the arrow turned less than half a degree. A whole pixel on, or half a degree round, it is.
    let again = |view: &mut OverlayView, me: (f64, f64), heading: f64| {
        let mut cv = Canvas::new(1920, 1080).unwrap();
        let f = OverlayFrame { heading: Some(heading), ..frame(me, true) };
        view.render(&mut cv, &s, &f, None, None, None);
        (view.unchanged, cv.finish().data().iter().any(|v| *v != 0))
    };
    let at = whole((door.0 + 80.0, door.1 + 20.0));
    quick.forget_shown();
    assert_eq!(again(&mut quick, at, 40.0), (false, true), "the first drawing of a place");
    assert_eq!(again(&mut quick, at, 40.0), (true, false), "the same again: nothing drawn, the picture stays");
    assert_eq!(again(&mut quick, (at.0 + 0.2 / scale, at.1), 40.1), (true, false), "a fifth of a pixel on, a tenth of a degree round");
    assert_eq!(again(&mut quick, (at.0 + 1.2 / scale, at.1), 40.1), (false, true), "a pixel on");
    assert_eq!(again(&mut quick, (at.0 + 1.2 / scale, at.1), 41.0), (false, true), "a degree round");
    quick.forget_shown();
    assert_eq!(again(&mut quick, (at.0 + 1.2 / scale, at.1), 41.0), (false, true), "the picture on screen gone: drawn whatever it shows");
    // (the long way never leaves a drawing out)
    assert!(!again(&mut long, at, 40.0).0 && !again(&mut long, at, 40.0).0);
}

/// A canvas and its layers are kept for the next drawing, wiped only where something was drawn. Whatever a drawing
/// does, in any style, nothing of it may be left in them: it would show in a later drawing, on screen.
#[test]
fn nothing_of_a_drawing_is_left_in_the_pictures_kept_for_the_next() {
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app/SanctumHelper/Assets");
    if !assets.exists() {
        eprintln!("skipped: reference/ not cloned");
        return;
    }
    let db = Arc::new(LayoutDb::load(&assets).unwrap());
    let island = db.island().map(|l| l.number);
    let mut drawings = 0;
    for layout in [Some(53), Some(31), island].into_iter().flatten() {
        let l = db.by_number(layout).unwrap().clone();
        let me = if l.is_island() { (l.markers[0].img[0], l.markers[0].img[1]) } else { l.orange().map(|o| (o.img[0] + 60.0, o.img[1] + 40.0)).unwrap() };
        for (client, window) in [((0, 0, 1920, 1080), (440u32, 440u32)), ((0, 0, 3840, 2160), (880, 880)), ((0, 0, 1920, 1080), (1920, 1080))] {
            let mut view = OverlayView::new(db.clone());
            if window.0 < 1920 {
                view.offset = (f64::from(client.2) - f64::from(window.0) - 200.0, 30.0);
            }
            for style in ["Corner", "Disc", "Radar", "Compass", "Overlay", "Big", "Full", "Unaligned"] {
                let mut s = Settings::default();
                s.show_labels = true;
                if !["Big", "Full", "Unaligned"].contains(&style) {
                    s.mini_map_mode = style.into();
                }
                for k in 0..4 {
                    let at = (me.0 + f64::from(k) * 37.3, me.1 - f64::from(k) * 21.7);
                    let f = match style {
                        "Full" => OverlayFrame { client, visible: true, layout: Some(layout), player: Some(at), pose: Some(MapPose { layout, scale: 0.6, tx: 300.0, ty: 60.0, inliers: 100, rotation: 0.0 }), heading: Some(90.0), ..Default::default() },
                        "Unaligned" => OverlayFrame { client, visible: true, layout: Some(layout), status: "x".into(), ..Default::default() },
                        _ => OverlayFrame { client, visible: true, layout: Some(layout), player: Some(at), player_fresh: k != 2, mini: true, big: style == "Big", heading: Some(40.0 + 77.0 * f64::from(k)), camera: Some(300.0 - 50.0 * f64::from(k)), difficulty: Some("Hard".into()), ..Default::default() },
                    };
                    let mut cv = Canvas::new(window.0, window.1).unwrap();
                    view.render(&mut cv, &s, &f, None, None, None);
                    // (as the window does: wiped where it was drawn on only)
                    let (pix, drawn) = cv.finish_part();
                    Canvas::done_with_part(pix, drawn);
                    drawings += 1;
                    assert!(Canvas::kept_are_empty(), "the {style} map of layout {layout} in a {window:?} window, drawing {k}");
                }
            }
        }
    }
    assert!(drawings > 200);
}

/// Every style drawn with the pictures put down by the helper's own code (`Canvas::sample`) is what it is with
/// tiny-skia putting them down, as before 1.0.22: to within three levels in 255 (a picture put down, a group faded
/// where it lies and the round map's rim kept each round a level differently).
#[test]
fn every_style_is_what_it_was_when_tiny_skia_put_the_pictures_down() {
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app/SanctumHelper/Assets");
    if !assets.exists() {
        eprintln!("skipped: reference/ not cloned");
        return;
    }
    let db = Arc::new(LayoutDb::load(&assets).unwrap());
    let island = db.island().map(|l| l.number);
    let mut compared = 0;
    for layout in [Some(53), Some(31), island].into_iter().flatten() {
        let l = db.by_number(layout).unwrap().clone();
        let me = if l.is_island() { (l.markers[0].img[0], l.markers[0].img[1]) } else { l.orange().map(|o| (o.img[0] + 60.0, o.img[1] + 40.0)).unwrap() };
        for (client, window) in [((0, 0, 1920, 1080), (440u32, 440u32)), ((0, 0, 3840, 2160), (880, 880)), ((0, 0, 1920, 1080), (1920, 1080))] {
            for style in ["Corner", "Disc", "Radar", "Compass", "Overlay", "Big", "Full", "Unaligned"] {
                let mut s = Settings::default();
                s.show_labels = true;
                if !["Big", "Full", "Unaligned"].contains(&style) {
                    s.mini_map_mode = style.into();
                }
                for k in 0..3 {
                    let at = (me.0 + f64::from(k) * 37.3, me.1 - f64::from(k) * 21.7);
                    let f = match style {
                        "Full" => OverlayFrame { client, visible: true, layout: Some(layout), player: Some(at), pose: Some(MapPose { layout, scale: 0.6, tx: 300.0, ty: 60.0, inliers: 100, rotation: 0.0 }), heading: Some(90.0), ..Default::default() },
                        "Unaligned" => OverlayFrame { client, visible: true, layout: Some(layout), status: "x".into(), ..Default::default() },
                        _ => OverlayFrame { client, visible: true, layout: Some(layout), player: Some(at), player_fresh: k != 2, mini: true, big: style == "Big", heading: Some(40.0 + 77.0 * f64::from(k)), camera: Some(300.0 - 50.0 * f64::from(k)), difficulty: Some("Hard".into()), ..Default::default() },
                    };
                    let draw = |as_before: bool| {
                        Canvas::pictures_as_before(as_before);
                        let mut view = OverlayView::new(db.clone());
                        if window.0 < 1920 {
                            view.offset = (f64::from(client.2) - f64::from(window.0) - 200.0, 30.0);
                        }
                        let mut cv = Canvas::new(window.0, window.1).unwrap();
                        view.render(&mut cv, &s, &f, None, None, None);
                        Canvas::pictures_as_before(false);
                        cv.finish()
                    };
                    let (was, is) = (draw(true), draw(false));
                    let off = was.data().iter().zip(is.data()).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                    let bad: Vec<(usize, usize, Vec<u8>, Vec<u8>)> = was.data().chunks_exact(4).zip(is.data().chunks_exact(4)).enumerate().filter(|(_, (a, b))| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 3)).map(|(i, (a, b))| (i % window.0 as usize, i / window.0 as usize, a.to_vec(), b.to_vec())).collect();
                    assert!(off <= 3, "the {style} map of layout {layout} in a {window:?} window, drawing {k}: off by {off} levels; {} pixels, the first {:?}, the last {:?}", bad.len(), &bad[..bad.len().min(5)], bad.last());
                    compared += usize::from(was.data().iter().any(|v| *v != 0));
                }
            }
        }
    }
    assert!(compared > 150, "{compared} drawings with something on them");
}

/// The round map and the see-through one are not drawn again while what they show is the very same, and are when
/// anything moves or turns.
#[test]
fn a_round_or_see_through_map_that_shows_the_same_is_not_drawn_again() {
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app/SanctumHelper/Assets");
    if !assets.exists() {
        eprintln!("skipped: reference/ not cloned");
        return;
    }
    let db = Arc::new(LayoutDb::load(&assets).unwrap());
    let l = db.by_number(53).unwrap().clone();
    let me = l.orange().map(|o| (o.img[0] + 60.0, o.img[1] + 40.0)).unwrap();
    for style in ["Disc", "Overlay"] {
        let mut s = Settings::default();
        s.mini_map_mode = style.into();
        let mut view = OverlayView::new(db.clone());
        // (drawn?, left as it is?)
        let again = |view: &mut OverlayView, s: &Settings, at: (f64, f64), heading: f64, camera: f64| {
            let f = OverlayFrame { client: (0, 0, 1920, 1080), visible: true, layout: Some(53), player: Some(at), player_fresh: true, mini: true, heading: Some(heading), camera: Some(camera), ..Default::default() };
            let mut cv = Canvas::new(1920, 1080).unwrap();
            view.render(&mut cv, s, &f, None, None, None);
            (view.unchanged, cv.finish().data().iter().any(|v| *v != 0))
        };
        assert_eq!(again(&mut view, &s, me, 40.0, 10.0), (false, true), "{style}: the first drawing");
        assert_eq!(again(&mut view, &s, me, 40.0, 10.0), (true, false), "{style}: the same again");
        assert_eq!(again(&mut view, &s, (me.0 + 0.01, me.1), 40.0, 10.0), (false, true), "{style}: a hundredth of a pixel on");
        assert_eq!(again(&mut view, &s, (me.0 + 0.01, me.1), 40.01, 10.0), (false, true), "{style}: turned a hundredth of a degree");
        assert_eq!(again(&mut view, &s, (me.0 + 0.01, me.1), 40.01, 10.5), (false, true), "{style}: the camera turned");
        assert_eq!(again(&mut view, &s, (me.0 + 0.01, me.1), 40.01, 10.5), (true, false), "{style}: the same again");
        let mut other = s.clone();
        other.layers.insert("doors".into(), false);
        other.layers.insert("key".into(), false);
        assert_eq!(again(&mut view, &other, (me.0 + 0.01, me.1), 40.01, 10.5), (false, true), "{style}: a kind of mark switched off");
        view.forget_shown();
        assert_eq!(again(&mut view, &other, (me.0 + 0.01, me.1), 40.01, 10.5), (false, true), "{style}: the picture on screen gone");
    }
}

/// What a test of the labels' pictures draws: a frame of each style, as the other tests here draw them.
fn frame_of(style: &str, layout: i64, client: (i32, i32, i32, i32), at: (f64, f64), k: i32) -> OverlayFrame {
    match style {
        "Full" => OverlayFrame { client, visible: true, layout: Some(layout), player: Some(at), player_fresh: true, pose: Some(MapPose { layout, scale: 0.6, tx: 300.0, ty: 60.0, inliers: 100, rotation: 0.0 }), heading: Some(90.0), difficulty: Some("Chaos".into()), ..Default::default() },
        "Unaligned" => OverlayFrame { client, visible: true, layout: Some(layout), status: "x".into(), ..Default::default() },
        _ => OverlayFrame { client, visible: true, layout: Some(layout), player: Some(at), player_fresh: k != 2, mini: true, big: style == "Big", heading: Some(40.0 + 77.0 * f64::from(k)), camera: Some(300.0 - 50.0 * f64::from(k)), difficulty: Some("Chaos".into()), ..Default::default() },
    }
}

/// Every label is put down from a small picture kept of it, on whole pixels (overlay/view.rs `label_kept`); until
/// 1.0.27 each was drawn as outlined text in every drawing, wherever it fell between pixels (all but the Lucky
/// Pouchwisp's). A drawing is what it was but for that. In every style, at every size, three views draw the same
/// frames one after another, each its own way:
///
/// - today's drawing is the one made with every label as text on the whole pixels its picture is put down on: the same
///   to within two levels in 255, but for a few pixels on the letters' edges, a dozen to a label at most and none off
///   by more than 20 levels (tiny-skia sets an edge to a sixteenth of a pixel's cover, and the same letters worked
///   out at another place of the canvas fall on the other side of that now and then);
/// - a view that has not drawn a label yet draws what 1.0.27 drew, bit for bit.
///
/// `a_label_from_its_picture_is_half_a_pixel_at_most_from_where_it_was` holds that those whole pixels are the ones
/// nearest to where the label was.
#[test]
fn a_drawing_with_its_labels_from_their_pictures_is_the_drawing_with_them_as_text() {
    use alogs_sanctum::overlay::view::Labels;
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app/SanctumHelper/Assets");
    if !assets.exists() {
        eprintln!("skipped: reference/ not cloned");
        return;
    }
    let db = Arc::new(LayoutDb::load(&assets).unwrap());
    let island = db.island().map(|l| l.number);
    let ways = [Labels::AsBefore, Labels::AsTextOnWholePixels, Labels::Kept];
    // the most a pixel is off, and the most pixels of one drawing off by more than two levels
    let (mut most, mut most_far) = (0u8, 0usize);
    let (mut labelled, mut plain, mut labels, mut shown) = (0, 0, 0, 0);
    // against 1.0.27's drawing: the pixels that are another now, of all the pixels of the drawings with labels
    let (mut other, mut all) = (0usize, 0usize);
    for layout in [Some(75), Some(53), island].into_iter().flatten() {
        let l = db.by_number(layout).unwrap().clone();
        let me = if l.is_island() { (l.markers[0].img[0], l.markers[0].img[1]) } else { l.orange().map(|o| (o.img[0] + 60.0, o.img[1] + 40.0)).unwrap() };
        for (client, window) in [((0, 0, 1920, 1080), (440u32, 440u32)), ((0, 0, 3840, 2160), (880, 880)), ((0, 0, 1920, 1080), (1920, 1080)), ((0, 0, 3840, 2160), (3840, 2160))] {
            for style in ["Corner", "Disc", "Radar", "Compass", "Overlay", "Big", "Full", "Unaligned"] {
                // (the whole of a 4K screen: the maps that fill it)
                if window.0 == 3840 && !["Big", "Full", "Compass"].contains(&style) {
                    continue;
                }
                let mut s = Settings::default();
                s.show_labels = true;
                if !["Big", "Full", "Unaligned"].contains(&style) {
                    s.mini_map_mode = style.into();
                }
                // a view for each way: each keeps its own pictures from one drawing to the next (of the map around
                // the player, of the labels), as the helper's one view does
                let mut views: Vec<OverlayView> = ways.iter().map(|_| OverlayView::new(db.clone())).collect();
                for v in &mut views {
                    if window.0 < client.2 as u32 {
                        v.offset = (f64::from(client.2) - f64::from(window.0) - 200.0, 30.0);
                    }
                }
                for k in 0..3 {
                    let at = (me.0 + f64::from(k) * 37.3, me.1 - f64::from(k) * 21.7);
                    let f = frame_of(style, layout, client, at, k);
                    let drawn: Vec<tiny_skia::Pixmap> = ways.iter().zip(&mut views).map(|(how, view)| {
                        OverlayView::labels_as(*how);
                        // (each is looked at by itself: none is left out for showing what the one before showed)
                        view.forget_shown();
                        let mut cv = Canvas::new(window.0, window.1).unwrap();
                        view.render(&mut cv, &s, &f, None, None, None);
                        OverlayView::labels_as(Labels::Kept);
                        cv.finish()
                    }).collect();
                    let (before, whole, kept) = (&drawn[0], &drawn[1], &drawn[2]);
                    // (the labels this view has drawn so far: the corner map's and the big map's are in pictures made
                    // by an earlier drawing)
                    let put = views[2].labels_put;
                    let what = format!("the {style} map of layout {layout} in a {window:?} window, drawing {k}, {put} labels so far");
                    shown += usize::from(kept.data().iter().any(|v| *v != 0));
                    // from their pictures, and as text on the same whole pixels
                    let off = whole.data().iter().zip(kept.data()).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                    let far = whole.data().chunks_exact(4).zip(kept.data().chunks_exact(4)).filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 2)).count();
                    (most, most_far) = (most.max(off), most_far.max(far));
                    // (measured: 20 levels at most, a step of tiny-skia's sixteen to a pixel and what putting down
                    // rounds; 35 such pixels in a drawing with three long labels at most)
                    assert!(off <= 32 && far <= 20 * put.max(1), "{what}: off by {off} levels at most, {far} pixels by more than 2");
                    if put == 0 {
                        // no label yet: what 1.0.27 drew, bit for bit
                        assert!(before.data() == kept.data() && whole.data() == kept.data(), "{what}: not the picture it was");
                        plain += 1;
                    } else {
                        other += before.data().chunks_exact(4).zip(kept.data().chunks_exact(4)).filter(|(a, b)| a != b).count();
                        all += (window.0 * window.1) as usize;
                        labelled += 1;
                    }
                }
                labels += views[2].labels_put;
                for v in &views[..2] {
                    assert_eq!(v.labels_put, views[2].labels_put, "the {style} map of layout {layout} in a {window:?} window: as many labels each way");
                }
            }
        }
    }
    eprintln!("{labelled} drawings with labels ({labels} put down), from their pictures against as text on the same whole pixels: off by {most} levels at most, {most_far} pixels of a drawing by more than 2 at most; against 1.0.27's drawings, {:.3}% of their pixels are another. {plain} drawings by a view with no label yet: the same bit for bit", other as f64 / all.max(1) as f64 * 100.0);
    assert!(labelled > 150 && labels > 1000 && shown > 150, "{labelled} drawings by views with labels, {labels} labels, {shown} drawings with something on them");
}

/// A label put down from its picture is at most half a pixel from where 1.0.27 drew it. Looked at where labels stand
/// by themselves, on a clear ground with no mark under them: the island's place names and its Egg Boat spots' labels
/// on the full map lined up, with no picture of the map. Each is found in the drawing as 1.0.27 made it and in today's
/// as what the drawing has over the one without labels, and the two are weighed: the middle of a label's ink has moved
/// half a pixel at most, across and down (and some have moved: the old drawing had them between pixels). The weighing
/// is good to a tenth of a pixel: tiny-skia places an edge to a quarter of a pixel, so the ink of a label between
/// pixels is itself up to an eighth off.
///
/// And a label 1.0.27 drew on whole pixels has not moved at all: each place name in turn is put on a whole pixel, and
/// is the same picture to within two levels.
#[test]
fn a_label_from_its_picture_is_half_a_pixel_at_most_from_where_it_was() {
    use alogs_sanctum::overlay::view::Labels;
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app/SanctumHelper/Assets");
    if !assets.exists() {
        eprintln!("skipped: reference/ not cloned");
        return;
    }
    let db = Arc::new(LayoutDb::load(&assets).unwrap());
    let Some(l) = db.island().cloned() else { return };
    let mut s = Settings::default();
    s.show_labels = true;
    s.show_player = false;
    for k in ["doors", "legendary"] {
        s.layers.insert(k.into(), false);
    }
    let mut bare = s.clone();
    bare.show_labels = false;
    let (mut looked_at, mut furthest) = (0, (0.0f64, 0.0f64));
    for (client, pose) in [((0, 0, 1920, 1080), (0.27, 130.3, 20.7)), ((0, 0, 3840, 2160), (0.5, 380.0, 40.0)), ((0, 0, 1920, 1080), (0.6131, -900.45, -500.2)), ((0, 0, 3840, 2160), (1.117, -2400.6, -1300.35))] {
        let (w, h) = (client.2 as u32, client.3 as u32);
        let f = OverlayFrame { client, visible: true, layout: Some(l.number), pose: Some(MapPose { layout: l.number, scale: pose.0, tx: pose.1, ty: pose.2, inliers: 100, rotation: 0.0 }), ..Default::default() };
        let draw = |how: Labels, s: &Settings| {
            OverlayView::labels_as(how);
            let mut view = OverlayView::new(db.clone());
            let mut cv = Canvas::new(w, h).unwrap();
            view.render(&mut cv, s, &f, None, None, None);
            OverlayView::labels_as(Labels::Kept);
            // (how solid each pixel is)
            cv.finish().data().chunks_exact(4).map(|p| i32::from(p[3])).collect::<Vec<i32>>()
        };
        let (before, kept, none) = (draw(Labels::AsBefore, &s), draw(Labels::Kept, &s), draw(Labels::Kept, &bare));
        // a label's ink: what a drawing has over the one without labels
        let ink = |with: &[i32], i: usize| (with[i] - none[i]).max(0);
        // the labels, each a patch of pixels that have ink in either drawing or lie within 3 pixels of one that has
        let (w, h) = (w as usize, h as usize);
        let mut near = vec![false; w * h];
        for i in 0..w * h {
            if ink(&before, i) > 0 || ink(&kept, i) > 0 {
                let (x, y) = (i % w, i / w);
                for yy in y.saturating_sub(3)..(y + 4).min(h) {
                    near[yy * w + x.saturating_sub(3)..yy * w + (x + 4).min(w)].fill(true);
                }
            }
        }
        let mut seen = vec![false; w * h];
        for start in 0..w * h {
            if !near[start] || seen[start] {
                continue;
            }
            // (weight, weight times x, weight times y) of the patch in each drawing; does it touch the picture's edge?
            let (mut was, mut is) = ((0.0f64, 0.0f64, 0.0f64), (0.0f64, 0.0f64, 0.0f64));
            let mut cut = false;
            let mut todo = vec![start];
            seen[start] = true;
            while let Some(i) = todo.pop() {
                let (x, y) = (i % w, i / w);
                cut |= x == 0 || y == 0 || x == w - 1 || y == h - 1;
                for (sum, with) in [(&mut was, &before), (&mut is, &kept)] {
                    let v = f64::from(ink(with, i));
                    *sum = (sum.0 + v, sum.1 + v * x as f64, sum.2 + v * y as f64);
                }
                for next in [i.wrapping_sub(1), i + 1, i.wrapping_sub(w), i + w] {
                    if next < w * h && near[next] && !seen[next] && (next / w == y || next % w == x) {
                        seen[next] = true;
                        todo.push(next);
                    }
                }
            }
            // (a label partly off the picture is cut off at another place in each)
            if cut || was.0 < 2000.0 {
                continue;
            }
            let by = (is.1 / is.0 - was.1 / was.0, is.2 / is.0 - was.2 / was.0);
            assert!((is.0 - was.0).abs() < was.0 * 0.01, "a label of {} of ink then has {} now", was.0, is.0);
            assert!(by.0.abs() <= 0.6 && by.1.abs() <= 0.6, "a label moved by {by:?} pixels (the game at {client:?}, the map at {pose:?})");
            furthest = (furthest.0.max(by.0.abs()), furthest.1.max(by.1.abs()));
            looked_at += 1;
        }
    }
    assert!(looked_at >= 20 && furthest.0 > 0.2 && furthest.1 > 0.2, "{looked_at} labels looked at, moved by {furthest:?} at most");
    // on whole pixels already: where it was, the same picture
    let (mut on_whole, mut most) = (0, 0u8);
    for m in l.markers.iter().filter(|m| m.kind == "area") {
        let client = (0, 0, 1920, 1080);
        // (the map as large as its own pixels, this place name's spot at the middle of the screen)
        let f = OverlayFrame { client, visible: true, layout: Some(l.number), pose: Some(MapPose { layout: l.number, scale: 1.0, tx: 960.0 - m.img[0], ty: 540.0 - m.img[1], inliers: 100, rotation: 0.0 }), ..Default::default() };
        let draw = |how: Labels| {
            OverlayView::labels_as(how);
            let mut view = OverlayView::new(db.clone());
            let mut cv = Canvas::new(1920, 1080).unwrap();
            view.render(&mut cv, &s, &f, None, None, None);
            OverlayView::labels_as(Labels::Kept);
            cv.finish()
        };
        let (before, kept) = (draw(Labels::AsBefore), draw(Labels::Kept));
        // (its name is above the spot, centred on it: the part of the picture around it)
        let part = |p: &tiny_skia::Pixmap| -> Vec<u8> { (460..560).flat_map(|y| p.data()[(y * 1920 + 660) * 4..(y * 1920 + 1260) * 4].to_vec()).collect() };
        let (was, is) = (part(&before), part(&kept));
        let ink = is.chunks_exact(4).filter(|p| p[3] > 0).count();
        let off = was.iter().zip(&is).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        let far = was.chunks_exact(4).zip(is.chunks_exact(4)).filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 2)).count();
        assert!(ink > 500 && off <= 48 && far <= 6, "{}: {ink} pixels of ink, off by {off} levels at most, {far} pixels by more than 2", m.name);
        on_whole += 1;
        most = most.max(off);
    }
    eprintln!("{looked_at} labels by themselves: moved by {:.3} px across and {:.3} px down at most from where 1.0.27 drew them; {on_whole} drawn on whole pixels then: where they were, off by {most} levels at most", furthest.0, furthest.1);
    assert!(on_whole >= 5);
}

/// The pictures kept of labels: one is made the first time a label is drawn and none after, the drawing is then the
/// same bit for bit, and there are never more than a hundred or so of them, nor more than 4 MB, however many
/// different labels a walk with the radar brings (its distances). The map hidden for a while lets go of them. A label
/// too large to keep is drawn as text, as it always was.
#[test]
fn the_pictures_kept_of_labels_are_made_once_and_stay_few() {
    use alogs_sanctum::overlay::view::Labels;
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app/SanctumHelper/Assets");
    if !assets.exists() {
        eprintln!("skipped: reference/ not cloned");
        return;
    }
    let db = Arc::new(LayoutDb::load(&assets).unwrap());
    let l = db.by_number(75).unwrap().clone();
    let me = l.orange().map(|o| (o.img[0] + 60.0, o.img[1] + 40.0)).unwrap();
    let client = (0, 0, 1920, 1080);
    let mut s = Settings::default();
    s.show_labels = true;
    let draw = |view: &mut OverlayView, s: &Settings, f: &OverlayFrame| {
        let mut cv = Canvas::new(1920, 1080).unwrap();
        view.render(&mut cv, s, f, None, None, None);
        cv.finish()
    };
    // the full map: a picture for each different label, made in the first drawing
    let full = frame_of("Full", 75, client, me, 0);
    let mut view = OverlayView::new(db.clone());
    let first = draw(&mut view, &s, &full);
    let (put, made) = (view.labels_put, view.labels_made);
    assert!(put >= 25 && made >= 8 && made < put, "{put} labels drawn from {made} pictures");
    assert_eq!(view.labels_kept().0, made);
    let again = draw(&mut view, &s, &full);
    assert_eq!((view.labels_put, view.labels_made), (2 * put, made), "the same drawing again: every label from its picture");
    assert!(first.data() == again.data(), "and the same picture");
    // the same labels at another place of the screen are the same pictures
    let mut moved = full.clone();
    moved.pose = Some(MapPose { layout: 75, scale: 0.6, tx: 291.3, ty: 77.8, inliers: 100, rotation: 0.0 });
    draw(&mut view, &s, &moved);
    assert_eq!(view.labels_made, made, "the map moved: no label made anew");
    // the radar on a long walk: its distances are another label at every metre
    let mut radar = s.clone();
    radar.mini_map_mode = "Radar".into();
    let (mut most, mut most_bytes) = (0, 0);
    for k in 0..1500 {
        let at = (me.0 + f64::from(k) * 3.7 - 2000.0, me.1 + f64::from(k % 400) * 5.1 - 800.0);
        let f = frame_of("Radar", 75, client, at, 0);
        draw(&mut view, &radar, &f);
        let (n, bytes) = view.labels_kept();
        (most, most_bytes) = (most.max(n), most_bytes.max(bytes));
    }
    assert!(view.labels_made > made + 300, "the walk brought {} labels", view.labels_made - made);
    assert!(most <= 128 && most_bytes <= 4 << 20, "{most} labels kept at most, {most_bytes} bytes");
    // (and the ones in use stay: the last drawing again makes none)
    let last = frame_of("Radar", 75, client, (me.0 + 1499.0 * 3.7 - 2000.0, me.1 + f64::from(1499 % 400) * 5.1 - 800.0), 0);
    let made_by_then = view.labels_made;
    draw(&mut view, &radar, &last);
    assert_eq!(view.labels_made, made_by_then);
    eprintln!("a full map of Layout 75: {put} labels from {made} pictures; a 1500-step walk with the radar: {} more made, {most} kept at most, {:.0} KB", made_by_then - made, most_bytes as f64 / 1024.0);
    // the map hidden for a while: every picture goes
    view.free();
    assert_eq!(view.labels_kept(), (0, 0));
    // labels so large that a picture of one would be a megabyte and more are drawn as text, as they always were
    let mut huge = s.clone();
    huge.marker_scale = 40.0;
    huge.show_map_image = false;
    let small = |how: Labels, view: &mut OverlayView| {
        OverlayView::labels_as(how);
        // (a part of the game's 1080p screen)
        let mut cv = Canvas::new(640, 400).unwrap();
        view.render(&mut cv, &huge, &frame_of("Full", 75, client, me, 0), None, None, None);
        OverlayView::labels_as(Labels::Kept);
        cv.finish()
    };
    let (mut as_before, mut kept) = (OverlayView::new(db.clone()), OverlayView::new(db.clone()));
    let (a, b) = (small(Labels::AsBefore, &mut as_before), small(Labels::Kept, &mut kept));
    assert!(kept.labels_put > 10 && kept.labels_kept().1 == 0, "{} labels, {} bytes kept", kept.labels_put, kept.labels_kept().1);
    assert!(a.data() == b.data() && a.data().iter().any(|v| *v != 0), "huge labels are drawn as text");
}
