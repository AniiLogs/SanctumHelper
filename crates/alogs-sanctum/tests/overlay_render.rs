//! The overlay draws each style of map for a real layout (from reference/, skipped without it). Set
//! OVERLAY_SHOTS=<folder> to keep the pictures for a look (never in the repo: they hold the game's map art).

use alogs_sanctum::engine::OverlayFrame;
use alogs_sanctum::layout_db::LayoutDb;
use alogs_sanctum::overlay::canvas::Canvas;
use alogs_sanctum::overlay::view::OverlayView;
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
            for k in ["doors", "key", "challenge", "pile", "pot", "mound", "simple", "exquisite", "luxurious", "legendary", "nest", "lucky"] {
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
        let labels = l.markers.iter().filter(|m| m.kind == "lucky").map(|m| {
            let c = (m.img[0] * pose.scale + pose.tx, m.img[1] * pose.scale + pose.ty);
            // (the label's bottom is 5 px above the ring, its text some 15 px high; as wide as its words)
            let mut rose = vec![];
            for y in (c.1 - r - 24.0) as i64..=(c.1 - r - 4.0) as i64 {
                for x in (c.0 - 160.0) as i64..=(c.0 + 160.0) as i64 {
                    if pix.pixel(x.max(0) as u32, y.max(0) as u32).is_some_and(|p| p.red() > 180 && p.green() > 110 && p.blue() > p.green() + 25 && p.red() > p.blue() + 25) {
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
                    // (FF9AC8 and 4FC3F7 at the ring's strength: only the hue is compared)
                    rose += usize::from(p.red() > 180 && p.green() > 110 && p.blue() > p.green() + 25 && p.red() > p.blue() + 25);
                    blue += usize::from(p.blue() > 180 && p.blue() > p.red() + 100 && p.green() > p.red() + 60);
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
