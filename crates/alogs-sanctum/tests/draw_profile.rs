//! By hand (`cargo test --release --test draw_profile -- --ignored --nocapture`, with ALOGS_SANCTUM_ASSETS set): where
//! the time of one drawing goes at 4K, and what putting it on screen costs, in processor time.

use alogs_sanctum::engine::OverlayFrame;
use alogs_sanctum::layout_db::LayoutDb;
use alogs_sanctum::overlay::canvas::{Canvas, rounded_rect};
use alogs_sanctum::overlay::view::OverlayView;
use alogs_sanctum::settings::Settings;
use std::path::PathBuf;
use std::sync::Arc;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentThread() -> isize;
    fn QueryThreadCycleTime(thread: isize, cycles: *mut u64) -> i32;
}

fn cycles() -> u64 {
    let mut c = 0u64;
    unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut c) };
    c
}

#[test]
#[ignore]
fn where_a_drawing_goes() {
    let Ok(dir) = std::env::var("ALOGS_SANCTUM_ASSETS") else { return };
    let db = Arc::new(LayoutDb::load(&PathBuf::from(dir)).unwrap());
    let (t, c) = (std::time::Instant::now(), unsafe { core::arch::x86_64::_rdtsc() });
    std::thread::sleep(std::time::Duration::from_millis(250));
    let rate = (unsafe { core::arch::x86_64::_rdtsc() } - c) as f64 / (t.elapsed().as_secs_f64() * 1000.0);
    let time = |what: &str, f: &mut dyn FnMut(usize)| {
        f(0);
        let begun = cycles();
        (1..=30).for_each(&mut *f);
        println!("  {what}: {:.2} ms", (cycles() - begun) as f64 / rate / 30.0);
    };
    let client = (0, 0, 3840, 2160);
    let side = 880u32;
    let l = db.by_number(53).unwrap().clone();
    let me = l.orange().map(|o| (o.img[0] + 60.0, o.img[1] + 40.0)).unwrap();
    let frame = |k: usize| OverlayFrame { client, visible: true, layout: Some(53), player: Some((me.0 + k as f64 * 0.8, me.1 + k as f64 * 0.5)), player_fresh: true, mini: true, heading: Some(40.0 + k as f64), camera: Some(60.0), difficulty: Some("Hard".into()), ..Default::default() };
    let mut s = Settings::default();
    s.mini_map_mode = "Corner".into();
    s.mini_map_size = 300.0;
    s.mini_map_zoom = 0.33;
    let mut view = OverlayView::new(db.clone());
    view.offset = (3840.0 - 880.0 - 400.0, 60.0);
    time("the whole drawing", &mut |k| {
        let mut cv = Canvas::new(side, side).unwrap();
        view.render(&mut cv, &s, &frame(k), None, None, None);
        Canvas::done_with(cv.finish());
    });
    println!("  (pictures of the map around the player made so far: {})", view.around_made);
    let mut bare = s.clone();
    for k in ["doors", "key", "challenge", "pile", "pot", "mound", "simple", "exquisite", "luxurious", "legendary", "nest", "portal", "lucky"] {
        bare.layers.insert(k.into(), false);
    }
    time("without the markers", &mut |k| {
        let mut cv = Canvas::new(side, side).unwrap();
        view.render(&mut cv, &bare, &frame(k), None, None, None);
        Canvas::done_with(cv.finish());
    });
    time("a drawing that makes the picture of the map around the player anew (once every few seconds of walking)", &mut |k| {
        let mut cv = Canvas::new(side, side).unwrap();
        let mut far = frame(k);
        far.player = Some((me.0 + (k % 2) as f64 * 700.0, me.1));
        view.render(&mut cv, &s, &far, None, None, None);
        Canvas::done_with(cv.finish());
    });
    let mut plain = s.clone();
    plain.show_view_cone = false;
    time("without the cone", &mut |k| {
        let mut cv = Canvas::new(side, side).unwrap();
        view.render(&mut cv, &plain, &frame(k), None, None, None);
        Canvas::done_with(cv.finish());
    });
    plain.caption_layout = false;
    plain.caption_difficulty = false;
    time("without the cone and the caption", &mut |k| {
        let mut cv = Canvas::new(side, side).unwrap();
        view.render(&mut cv, &plain, &frame(k), None, None, None);
        Canvas::done_with(cv.finish());
    });
    let mut no_heading = frame(0);
    no_heading.heading = None;
    time("without the cone, the caption and the arrow's picture", &mut |k| {
        let mut cv = Canvas::new(side, side).unwrap();
        let mut f = frame(k);
        f.heading = None;
        view.render(&mut cv, &plain, &f, None, None, None);
        Canvas::done_with(cv.finish());
    });
    {
        use alogs_sanctum::overlay::canvas::{Fill, Pen, Rgba};
        let mut big = Canvas::new(1200, 1200).unwrap();
        big.fill(rounded_rect(0.0, 0.0, 1200.0, 1200.0, 0.0), &Fill::Solid(Rgba(14, 16, 26, 215)));
        let big = big.finish();
        let shape = Canvas::new(side, side).unwrap().coverage(&rounded_rect(140.0, 140.0, 600.0, 600.0, 36.0).unwrap()).unwrap();
        time("a 1200 px picture stamped through the panel's shape, at 0.85", &mut |k| {
            let mut cv = Canvas::new(side, side).unwrap();
            cv.push_opacity(0.85);
            cv.stamp(&big, -100 - k as i32, -90, Some(shape.data()), Some((139, 139, 741, 741)));
            cv.pop_layer();
            Canvas::done_with(cv.finish());
        });
        time("the panel's border", &mut |_| {
            let mut cv = Canvas::new(side, side).unwrap();
            cv.stroke(rounded_rect(140.0, 140.0, 600.0, 600.0, 36.0), Pen::new(Rgba(255, 255, 255, 160), 3.0));
            Canvas::done_with(cv.finish());
        });
    }
    time("an empty canvas made and finished", &mut |_| {
        let cv = Canvas::new(side, side).unwrap();
        Canvas::done_with(cv.finish());
    });
    time("two layers pushed and popped (opacity, clip), nothing drawn", &mut |_| {
        let mut cv = Canvas::new(side, side).unwrap();
        cv.push_opacity(0.85);
        if let Some(cl) = rounded_rect(140.0, 140.0, 600.0, 600.0, 36.0) {
            cv.push_clip(&cl);
        }
        cv.pop_layer();
        cv.pop_layer();
        Canvas::done_with(cv.finish());
    });
}

/// The round map and the see-through one at 4K: what a drawing costs, and where it goes.
#[test]
#[ignore]
fn where_the_round_and_the_see_through_map_go() {
    let Ok(dir) = std::env::var("ALOGS_SANCTUM_ASSETS") else { return };
    let db = Arc::new(LayoutDb::load(&PathBuf::from(dir)).unwrap());
    let (t, c) = (std::time::Instant::now(), unsafe { core::arch::x86_64::_rdtsc() });
    std::thread::sleep(std::time::Duration::from_millis(250));
    let rate = (unsafe { core::arch::x86_64::_rdtsc() } - c) as f64 / (t.elapsed().as_secs_f64() * 1000.0);
    let time = |what: &str, f: &mut dyn FnMut(usize)| {
        f(0);
        let begun = cycles();
        (1..=20).for_each(&mut *f);
        println!("  {what}: {:.2} ms", (cycles() - begun) as f64 / rate / 20.0);
    };
    let client = (0, 0, 3840, 2160);
    let l = db.by_number(53).unwrap().clone();
    let me = l.orange().map(|o| (o.img[0] + 60.0, o.img[1] + 40.0)).unwrap();
    let frame = |k: usize| OverlayFrame { client, visible: true, layout: Some(53), player: Some((me.0 + k as f64 * 0.8, me.1 + k as f64 * 0.5)), player_fresh: true, mini: true, heading: Some(40.0 + k as f64), camera: Some(60.0), difficulty: Some("Hard".into()), ..Default::default() };
    let mut bare_layers = Settings::default();
    for k in ["doors", "key", "challenge", "pile", "pot", "mound", "simple", "exquisite", "luxurious", "legendary", "nest", "portal"] {
        bare_layers.layers.insert(k.into(), false);
    }
    {
        use alogs_sanctum::overlay::canvas::{Fill, Pen, Rgba, ellipse};
        let art = alogs_sanctum::overlay::view::to_pixmap(&alogs_sanctum::vision::imread(&db.floor_path(&l, 0)).unwrap()).unwrap();
        println!("the round map's parts at 4K (the art is {} x {}):", art.width(), art.height());
        time("the art turned, in a clip", &mut |k| {
            let mut cv = Canvas::new(880, 880).unwrap();
            cv.fill(ellipse(440.0, 440.0, 300.0, 300.0), &Fill::Solid(Rgba(14, 16, 26, 215)));
            cv.push_clip(&ellipse(440.0, 440.0, 300.0, 300.0).unwrap());
            cv.push_rotate(-40.0 - k as f64, 440.0, 440.0);
            cv.image(&art, 440.0 - me.0 * 0.66, 440.0 - me.1 * 0.66, f64::from(art.width()) * 0.66, f64::from(art.height()) * 0.66, 0.9);
            cv.pop_transform();
            cv.pop_layer();
            Canvas::done_with(cv.finish());
        });
        time("the same without the art", &mut |_| {
            let mut cv = Canvas::new(880, 880).unwrap();
            cv.fill(ellipse(440.0, 440.0, 300.0, 300.0), &Fill::Solid(Rgba(14, 16, 26, 215)));
            cv.push_clip(&ellipse(440.0, 440.0, 300.0, 300.0).unwrap());
            cv.pop_layer();
            Canvas::done_with(cv.finish());
        });
        time("the lens' dark rim (a round fill fading in)", &mut |_| {
            let mut cv = Canvas::new(880, 880).unwrap();
            cv.fill(ellipse(440.0, 440.0, 300.0, 300.0), &Fill::Radial(440.0, 440.0, 300.0, vec![(0.78, Rgba(8, 10, 18, 0)), (1.0, Rgba(8, 10, 18, 170))]));
            Canvas::done_with(cv.finish());
        });
        time("the round border", &mut |_| {
            let mut cv = Canvas::new(880, 880).unwrap();
            cv.stroke(ellipse(440.0, 440.0, 300.0, 300.0), Pen::new(Rgba(255, 255, 255, 170), 3.0));
            Canvas::done_with(cv.finish());
        });
    }
    for (style, side, offset) in [("Disc", (880u32, 880u32), (3840.0 - 880.0 - 400.0, 60.0)), ("Overlay", {
        let a = alogs_sanctum::overlay::view::see_through_area(3840.0, 2160.0);
        (a.2.ceil() as u32, a.3.ceil() as u32)
    }, {
        let a = alogs_sanctum::overlay::view::see_through_area(3840.0, 2160.0);
        (a.0, a.1)
    })] {
        println!("{style}, a window of {} x {}:", side.0, side.1);
        let mut s = Settings::default();
        s.mini_map_mode = style.into();
        s.mini_map_size = 300.0;
        s.mini_map_zoom = 0.33;
        let mut view = OverlayView::new(db.clone());
        view.offset = offset;
        time("the whole drawing, walking and turning", &mut |k| {
            let mut cv = Canvas::new(side.0, side.1).unwrap();
            view.render(&mut cv, &s, &frame(k), None, None, None);
            Canvas::done_with(cv.finish());
        });
        time("walking, not turning", &mut |k| {
            let mut cv = Canvas::new(side.0, side.1).unwrap();
            let mut f = frame(k);
            f.heading = Some(40.0);
            view.render(&mut cv, &s, &f, None, None, None);
            Canvas::done_with(cv.finish());
        });
        time("standing and turning", &mut |k| {
            let mut cv = Canvas::new(side.0, side.1).unwrap();
            let mut f = frame(0);
            f.heading = Some(40.0 + k as f64);
            view.render(&mut cv, &s, &f, None, None, None);
            Canvas::done_with(cv.finish());
        });
        time("standing still", &mut |_| {
            let mut cv = Canvas::new(side.0, side.1).unwrap();
            view.render(&mut cv, &s, &frame(0), None, None, None);
            Canvas::done_with(cv.finish());
        });
        let mut bare = bare_layers.clone();
        bare.mini_map_mode = style.into();
        bare.mini_map_size = 300.0;
        bare.mini_map_zoom = 0.33;
        time("without the markers", &mut |k| {
            let mut cv = Canvas::new(side.0, side.1).unwrap();
            view.render(&mut cv, &bare, &frame(k), None, None, None);
            Canvas::done_with(cv.finish());
        });
    }
}

/// What putting a drawn picture on screen costs: aLogs' overlay window (`alogs_capture::layered`, at the aLogs commit
/// crates/alogs-sanctum/Cargo.toml pins) given the corner map's, the round map's and the see-through map's picture at
/// 4K, in this thread's processor time. Off screen: nothing shows. What Windows does with a picture once it has it
/// is not in the number.
#[cfg(windows)]
#[test]
#[ignore]
fn what_putting_a_picture_on_screen_costs() {
    alogs_capture::win::real_pixels(); // as the helper does at its start: a window's pixels are the screen's
    let Some(win) = alogs_capture::layered::Layered::new() else { return };
    let (t, c) = (std::time::Instant::now(), unsafe { core::arch::x86_64::_rdtsc() });
    std::thread::sleep(std::time::Duration::from_millis(250));
    let rate = (unsafe { core::arch::x86_64::_rdtsc() } - c) as f64 / (t.elapsed().as_secs_f64() * 1000.0);
    let through = alogs_sanctum::overlay::view::see_through_area(3840.0, 2160.0);
    for (what, w, h) in [("the corner map", 740, 740), ("the round map", 880, 880), ("the see-through map", through.2.ceil() as i32, through.3.ceil() as i32)] {
        let picture: Vec<u8> = (0..(w * h * 4) as usize).map(|i| (i % 251) as u8).collect();
        assert!(win.show_premultiplied(&picture, w, h, -32000, -32000), "{what}: not shown");
        let begun = cycles();
        for _ in 0..60 {
            win.show_premultiplied(&picture, w, h, -32000, -32000);
        }
        println!("  {what} ({w} x {h}): {:.2} ms a showing", (cycles() - begun) as f64 / rate / 60.0);
    }
    win.park();
}

/// What the marks of where a Lucky Pouchwisp can appear cost at 4K, with Layout 75's five (the most a Sanctum has), in
/// this thread's processor time: in a drawing of the full map lined up over the game's (the marks are drawn anew each
/// time there), the first time (the face's picture is read then), in the corner map's picture of the map around the
/// player (made once every few seconds of walking, then only moved) and in a drawing of the corner map from that
/// picture. Each with the layer on and off, in turn.
#[test]
#[ignore]
fn what_the_lucky_pouchwisp_marks_cost() {
    let Ok(dir) = std::env::var("ALOGS_SANCTUM_ASSETS") else { return };
    let db = Arc::new(LayoutDb::load(&PathBuf::from(dir)).unwrap());
    let (t, c) = (std::time::Instant::now(), unsafe { core::arch::x86_64::_rdtsc() });
    std::thread::sleep(std::time::Duration::from_millis(250));
    let rate = (unsafe { core::arch::x86_64::_rdtsc() } - c) as f64 / (t.elapsed().as_secs_f64() * 1000.0);
    let client = (0, 0, 3840, 2160);
    let l = db.by_number(75).unwrap().clone();
    let spots: Vec<(f64, f64)> = l.markers.iter().filter(|m| m.kind == "lucky").map(|m| (m.img[0], m.img[1])).collect();
    let on = Settings::default();
    let mut off = on.clone();
    off.layers.insert("lucky".into(), false);
    let one = |view: &mut OverlayView, s: &Settings, f: &OverlayFrame, w: u32, h: u32| {
        let begun = cycles();
        let mut cv = Canvas::new(w, h).unwrap();
        view.render(&mut cv, s, f, None, None, None);
        Canvas::done_with(cv.finish());
        (cycles() - begun) as f64 / rate
    };
    let middle = |v: &mut Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    // the full map as large as the game's own at 4K
    let pose = alogs_sanctum::vision::MapPose { layout: 75, scale: 0.98, tx: 900.0, ty: 60.0, inliers: 100, rotation: 0.0 };
    let full = OverlayFrame { client, visible: true, layout: Some(75), pose: Some(pose), difficulty: Some("Chaos".into()), ..Default::default() };
    let mut view = OverlayView::new(db.clone());
    // (the map's own picture and the other marks' are read by this one)
    let cold = one(&mut view, &off, &full, 3840, 2160);
    let first = one(&mut view, &on, &full, 3840, 2160);
    let (mut with, mut without) = (vec![], vec![]);
    for _ in 0..40 {
        with.push(one(&mut view, &on, &full, 3840, 2160));
        without.push(one(&mut view, &off, &full, 3840, 2160));
    }
    let (a, b) = (middle(&mut with), middle(&mut without));
    println!("  Layout 75, {} spots, the full map at 4K: {a:.2} ms a drawing with them, {b:.2} ms without: {:+.3} ms ({:+.1}%)", spots.len(), a - b, (a - b) / b * 100.0);
    println!("  the first drawing with them (the face's picture is read): {first:.2} ms, {:+.2} ms over a later one; the very first drawing of the map, without them: {cold:.1} ms", first - a);
    // (without the labels: the ring and the face alone)
    let (mut bare_on, mut bare_off) = (on.clone(), off.clone());
    bare_on.show_labels = false;
    bare_off.show_labels = false;
    let (mut with, mut without) = (vec![], vec![]);
    for _ in 0..40 {
        with.push(one(&mut view, &bare_on, &full, 3840, 2160));
        without.push(one(&mut view, &bare_off, &full, 3840, 2160));
    }
    let (a, b) = (middle(&mut with), middle(&mut without));
    println!("  the same without any label: {a:.2} ms with them, {b:.2} ms without: {:+.3} ms ({:+.1}%)", a - b, (a - b) / b * 100.0);
    // the marks by themselves (no art, no other mark): what the difference is to a few hundredths of a millisecond
    let alone = |labels: bool, lucky: bool| {
        let mut s = Settings::default();
        for k in ["doors", "key", "challenge", "pile", "pot", "mound", "simple", "exquisite", "luxurious", "legendary", "nest"] {
            s.layers.insert(k.into(), false);
        }
        s.layers.insert("lucky".into(), lucky);
        s.show_map_image = false;
        s.show_labels = labels;
        s
    };
    for labels in [true, false] {
        let (alone_on, alone_off) = (alone(labels, true), alone(labels, false));
        let (mut with, mut without) = (vec![], vec![]);
        for _ in 0..80 {
            with.push(one(&mut view, &alone_on, &full, 3840, 2160));
            without.push(one(&mut view, &alone_off, &full, 3840, 2160));
        }
        let (a, b) = (middle(&mut with), middle(&mut without));
        println!("  the {} marks by themselves{}: {a:.3} ms a drawing with them, {b:.3} ms without: {:+.3} ms, {:.3} ms a mark", spots.len(), if labels { "" } else { ", without their labels" }, a - b, (a - b) / spots.len() as f64);
    }
    // (for scale: the possible key room portals and the key rooms' frames, the layer they are on)
    let mut no_keys = on.clone();
    no_keys.layers.insert("key".into(), false);
    let portals = l.markers.iter().filter(|m| m.kind == "key_portal" || m.kind == "key_exit").count();
    let (mut with, mut without) = (vec![], vec![]);
    for _ in 0..40 {
        with.push(one(&mut view, &on, &full, 3840, 2160));
        without.push(one(&mut view, &no_keys, &full, 3840, 2160));
    }
    let (a, b) = (middle(&mut with), middle(&mut without));
    println!("  for scale, the key layer ({portals} portal spots and exits, {} key rooms): {:+.3} ms", l.key_rooms().count(), a - b);
    // the corner map: its picture of the map around the player holds the marks; at a spot, then at another
    let mut corner_on = on.clone();
    corner_on.mini_map_mode = "Corner".into();
    corner_on.mini_map_size = 300.0;
    corner_on.mini_map_zoom = 0.33;
    let mut corner_off = corner_on.clone();
    corner_off.layers.insert("lucky".into(), false);
    let at = |me: (f64, f64)| OverlayFrame { client, visible: true, layout: Some(75), player: Some(me), player_fresh: true, mini: true, heading: Some(40.0), camera: Some(60.0), difficulty: Some("Chaos".into()), ..Default::default() };
    let mut view = OverlayView::new(db.clone());
    view.offset = (3840.0 - 880.0 - 400.0, 60.0);
    one(&mut view, &corner_on, &at(spots[0]), 880, 880);
    let (mut with, mut without) = (vec![], vec![]);
    for k in 1..=40 {
        // (the layers differ from the drawing before: the picture is made anew each time)
        let me = spots[k % spots.len()];
        with.push(one(&mut view, &corner_on, &at(me), 880, 880));
        without.push(one(&mut view, &corner_off, &at(me), 880, 880));
    }
    let made = view.around_made;
    let (a, b) = (middle(&mut with), middle(&mut without));
    println!("  the corner map's picture of the map around the player made anew at a spot ({made} made): {a:.2} ms with them, {b:.2} ms without: {:+.3} ms ({:+.1}%)", a - b, (a - b) / b * 100.0);
    let (mut with, mut without) = (vec![], vec![]);
    for (s, times) in [(&corner_on, &mut with), (&corner_off, &mut without)] {
        one(&mut view, s, &at(spots[0]), 880, 880);
        for k in 1..=40 {
            times.push(one(&mut view, s, &at((spots[0].0 + k as f64 * 0.8, spots[0].1 + k as f64 * 0.5)), 880, 880));
        }
    }
    let (a, b) = (middle(&mut with), middle(&mut without));
    println!("  a drawing of the corner map from that picture, walking beside a spot: {a:.2} ms with them, {b:.2} ms without: {:+.3} ms ({} more pictures made)", a - b, view.around_made - made);
}
