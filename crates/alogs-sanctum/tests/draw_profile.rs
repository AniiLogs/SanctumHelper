//! By hand (`cargo test --release --test draw_profile -- --ignored --nocapture`, with ALOGS_SANCTUM_ASSETS set): where
//! the time of one drawing goes at 4K, and what putting it on screen costs, in processor time.

use alogs_sanctum::engine::OverlayFrame;
use alogs_sanctum::layout_db::LayoutDb;
use alogs_sanctum::overlay::canvas::{Canvas, rounded_rect};
use alogs_sanctum::overlay::view::{Labels, OverlayView};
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
    for k in ["doors", "key", "challenge", "pile", "pot", "mound", "simple", "exquisite", "luxurious", "legendary", "nest", "portal", "lucky", "altar"] {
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

/// How the labels are drawn from here on, for `what_the_labels_cost`.
fn labels(how: Labels) {
    OverlayView::labels_as(how);
}

/// How many labels a view has put on its canvases so far.
fn drawn(view: &OverlayView) -> usize {
    view.labels_put
}

/// What a view keeps of labels, in words.
fn kept(view: &OverlayView) -> String {
    let (n, bytes) = view.labels_kept();
    format!("{n} labels kept as pictures, {:.0} KB ({} made)", bytes as f64 / 1024.0, view.labels_made)
}

/// What the maps' labels cost, in this thread's processor time: every label drawn as outlined text in each drawing, as
/// until 1.0.27 (all but the Lucky Pouchwisp's, kept since 1.0.27), and put down from the picture kept of it
/// (overlay/view.rs `label_kept`), in turn in the same run and in another order each round, each way's middle time.
///
/// At 4K and at 1080p: the full map lined up over the game's (Layout 75, and the island: its 30 marks all have a
/// label), the first drawing with labels, the big map (its picture of the map around the player holds the labels) and
/// the corner map (its picture holds none but the doors'), the round map, the radar and the compass (their distances
/// are another label at every metre walked), a drawing in which every label is new, and the picture of the live map
/// page. With how many labels are kept as pictures after each, and their size.
#[test]
#[ignore]
fn what_the_labels_cost() {
    use alogs_sanctum::overlay::view;
    use alogs_sanctum::vision::{self, MapPose};
    let Ok(dir) = std::env::var("ALOGS_SANCTUM_ASSETS") else { return };
    let db = Arc::new(LayoutDb::load(&PathBuf::from(dir)).unwrap());
    let (t, c) = (std::time::Instant::now(), unsafe { core::arch::x86_64::_rdtsc() });
    std::thread::sleep(std::time::Duration::from_millis(250));
    let rate = (unsafe { core::arch::x86_64::_rdtsc() } - c) as f64 / (t.elapsed().as_secs_f64() * 1000.0);
    let one = |view: &mut OverlayView, s: &Settings, f: &OverlayFrame, w: u32, h: u32| {
        // (each drawing is made, whatever the one before it showed)
        view.forget_shown();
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
    // `n` rounds of the ways in turn, and each way's middle time. `frame`: what a drawing shows, by its round and by
    // how many drawings were made before it.
    let rounds = |view: &mut OverlayView, ways: &[(Labels, &Settings)], w: u32, h: u32, n: usize, frame: &dyn Fn(usize, usize) -> OverlayFrame| -> Vec<f64> {
        let mut times = vec![vec![]; ways.len()];
        let mut order: Vec<usize> = (0..ways.len()).collect();
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        for round in 0..n {
            // (in another order each round: a drawing costs a little more or less by what was drawn before it)
            for i in (1..order.len()).rev() {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                order.swap(i, (seed >> 33) as usize % (i + 1));
            }
            for (i, way) in order.iter().enumerate() {
                let (how, s) = ways[*way];
                labels(how);
                times[*way].push(one(view, s, &frame(round, round * ways.len() + i), w, h));
            }
        }
        labels(Labels::Kept);
        times.iter_mut().map(middle).collect()
    };
    // The same for drawings that make the picture of the map around the player anew: `n` rounds, a round's ways all at
    // the same place and the rounds at the places in turn (a place with more on it costs more: each way's times are of
    // the same places, as many of each), and before each drawing that is timed one that is not, far off the map, so
    // that the picture is made anew whatever was drawn before.
    let anew = |view: &mut OverlayView, ways: &[(Labels, &Settings)], w: u32, h: u32, n: usize, places: &[(f64, f64)], at: &dyn Fn((f64, f64)) -> OverlayFrame| -> Vec<f64> {
        let mut times = vec![vec![]; ways.len()];
        let mut order: Vec<usize> = (0..ways.len()).collect();
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        for round in 0..n {
            for i in (1..order.len()).rev() {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                order.swap(i, (seed >> 33) as usize % (i + 1));
            }
            for way in &order {
                let (how, s) = ways[*way];
                labels(how);
                one(view, s, &at((-30000.0, -30000.0)), w, h);
                times[*way].push(one(view, s, &at(places[round % places.len()]), w, h));
            }
        }
        labels(Labels::Kept);
        times.iter_mut().map(middle).collect()
    };
    // the window the overlay gives a map (overlay/window.rs `apply`): its size, and its corner in the game
    let window = |view: &OverlayView, s: &Settings, style: &str, client: (i32, i32, i32, i32)| -> (u32, u32, (f64, f64)) {
        let (cw, ch) = (f64::from(client.2), f64::from(client.3));
        let ui = vision::ui_scale(client.2 as usize, client.3 as usize);
        let (r, m) = if style == "Big" { (view::big_panel(s, cw, ch, ui), 24.0 * ui) } else { (view.mini_panel(s, style, cw, ch, ui), 70.0 * ui) };
        let (x0, y0) = ((r.0 - m).max(0.0), (r.1 - m).max(0.0));
        let (x1, y1) = ((r.0 + r.2 + m).min(cw), (r.1 + r.3 + m).min(ch));
        ((x1 - x0).ceil() as u32, (y1 - y0).ceil() as u32, (f64::from(x0 as i32), f64::from(y0 as i32)))
    };
    let screens = [("4K", (0, 0, 3840, 2160)), ("1080p", (0, 0, 1920, 1080))];
    let on = Settings::default();
    assert!(on.show_labels, "labels are on unless the player turns them off");
    let mut bare = on.clone();
    bare.show_labels = false;
    let chaos = Some("Chaos".to_string());
    let l = db.by_number(75).unwrap().clone();
    let door = l.orange().map(|o| (o.img[0] + 60.0, o.img[1] + 40.0)).unwrap();
    // places with marks around them, each far from the others (a picture of the map around one never reaches the
    // next): the door, then key rooms' doors, nests, challenge rooms and possible portals
    let mut places = vec![door];
    let marks = l.key_rooms().filter_map(|r| r.door.as_ref()).map(|d| &d.img).chain(l.markers.iter().filter(|m| m.kind == "nest" || m.kind == "key_portal").map(|m| &m.img)).chain(l.rooms.iter().filter(|r| r.kind == "challenge").map(|r| &r.img));
    for m in marks {
        let at = (m[0] + 30.0, m[1] + 20.0);
        if places.len() < 5 && places.iter().all(|p| (p.0 - at.0).hypot(p.1 - at.1) > 420.0) {
            places.push(at);
        }
    }
    assert_eq!(places.len(), 5, "Layout 75 has marks all over");
    // (a step of a drawing: 6 m a second at 30 drawings a second, in the map's own pixels)
    let step = 0.2 * l.px_per_metre();
    let walk = |from: (f64, f64), k: usize| (from.0 + k as f64 * step * 0.8, from.1 + k as f64 * step * 0.6);

    println!("the full map lined up over the game's (every mark and label drawn anew in each drawing):");
    let island = db.island().cloned();
    for (screen, client) in screens {
        let (w, h) = (client.2 as u32, client.3 as u32);
        let k = f64::from(client.2) / 3840.0;
        let mut maps = vec![("Layout 75".to_string(), OverlayFrame { client, visible: true, layout: Some(75), pose: Some(MapPose { layout: 75, scale: 0.98 * k, tx: 900.0 * k, ty: 60.0 * k, inliers: 100, rotation: 0.0 }), player: Some(door), player_fresh: true, heading: Some(40.0), difficulty: chaos.clone(), ..Default::default() })];
        if let Some(i) = &island {
            let at = (i.markers[0].img[0] + 50.0, i.markers[0].img[1] + 30.0);
            maps.push(("the island".to_string(), OverlayFrame { client, visible: true, layout: Some(i.number), pose: Some(MapPose { layout: i.number, scale: 0.5 * k, tx: 380.0 * k, ty: 40.0 * k, inliers: 100, rotation: 0.0 }), player: Some(at), player_fresh: true, heading: Some(40.0), ..Default::default() }));
        }
        for (name, full) in maps {
            let mut view = OverlayView::new(db.clone());
            // (the map's picture and the marks' are read by this one)
            one(&mut view, &bare, &full, w, h);
            let before = drawn(&view);
            one(&mut view, &on, &full, w, h);
            let count = drawn(&view) - before;
            let t = rounds(&mut view, &[(Labels::AsBefore, &on), (Labels::Kept, &on), (Labels::Kept, &bare)], w, h, 30, &|_, _| full.clone());
            println!("  {name} at {screen}, {count} labels: {:.2} ms a drawing with them as text, {:.2} ms from their pictures, {:.2} ms without labels: the labels {:.2} ms, then {:.2} ms ({:.3} ms a label, then {:.3} ms); {}", t[0], t[1], t[2], t[0] - t[2], t[1] - t[2], (t[0] - t[2]) / count.max(1) as f64, (t[1] - t[2]) / count.max(1) as f64, kept(&view));
        }
    }

    println!("the first drawing with labels (the map's and the marks' pictures read before it), Layout 75:");
    for (screen, client) in screens {
        let (w, h) = (client.2 as u32, client.3 as u32);
        let k = f64::from(client.2) / 3840.0;
        let full = OverlayFrame { client, visible: true, layout: Some(75), pose: Some(MapPose { layout: 75, scale: 0.98 * k, tx: 900.0 * k, ty: 60.0 * k, inliers: 100, rotation: 0.0 }), player: Some(door), player_fresh: true, heading: Some(40.0), difficulty: chaos.clone(), ..Default::default() };
        let mut times = [vec![], vec![], vec![]];
        for _ in 0..7 {
            for (i, (how, s)) in [(Labels::AsBefore, &on), (Labels::Kept, &on), (Labels::Kept, &bare)].into_iter().enumerate() {
                let mut view = OverlayView::new(db.clone());
                one(&mut view, &bare, &full, w, h);
                one(&mut view, &bare, &full, w, h);
                labels(how);
                times[i].push(one(&mut view, s, &full, w, h));
            }
        }
        labels(Labels::Kept);
        let t: Vec<f64> = times.iter_mut().map(middle).collect();
        println!("  at {screen}: {:.2} ms with them as text, {:.2} ms with their pictures made in it, {:.2} ms without labels", t[0], t[1], t[2]);
    }

    println!("the big map (labels on), Layout 75: its picture of the map around the player holds the labels");
    for (screen, client) in screens {
        let mut view = OverlayView::new(db.clone());
        let (w, h, offset) = window(&view, &on, "Big", client);
        view.offset = offset;
        let at = |me: (f64, f64)| OverlayFrame { client, visible: true, layout: Some(75), player: Some(me), player_fresh: true, mini: true, big: true, heading: Some(40.0), camera: Some(60.0), difficulty: chaos.clone(), ..Default::default() };
        one(&mut view, &on, &at(places[0]), w, h);
        let (made, before) = (view.around_made, drawn(&view));
        let t = anew(&mut view, &[(Labels::AsBefore, &on), (Labels::Kept, &on), (Labels::Kept, &bare)], w, h, 60, &places, &at);
        let (pictures, count) = (view.around_made - made, (drawn(&view) - before) as f64 / 120.0);
        println!("  at {screen} (a window of {w} x {h}), the picture made anew at each of 5 places in turn ({pictures} made in 360 drawings, {count:.1} labels in one): {:.2} ms with them as text, {:.2} ms from their pictures, {:.2} ms without labels: the labels {:.2} ms, then {:.2} ms", t[0], t[1], t[2], t[0] - t[2], t[1] - t[2]);
        one(&mut view, &on, &at(places[0]), w, h);
        let made = view.around_made;
        let t = rounds(&mut view, &[(Labels::AsBefore, &on), (Labels::Kept, &on)], w, h, 30, &|round, _| at(walk(places[0], round + 1)));
        println!("  at {screen}, a drawing from that picture, walking ({} more made): {:.2} ms, {:.2} ms; {}", view.around_made - made, t[0], t[1], kept(&view));
    }

    println!("the corner map, Layout 75 (its picture of the map around the player holds no label but the doors'; the N and the caption are drawn once, with the border):");
    let mut corner = on.clone();
    corner.mini_map_mode = "Corner".into();
    for (screen, client) in screens {
        let mut view = OverlayView::new(db.clone());
        let (w, h, offset) = window(&view, &corner, "Corner", client);
        view.offset = offset;
        let at = |me: (f64, f64)| OverlayFrame { client, visible: true, layout: Some(75), player: Some(me), player_fresh: true, mini: true, heading: Some(40.0), camera: Some(60.0), difficulty: chaos.clone(), ..Default::default() };
        // a drawing in which the border, the N and the caption are drawn anew (the caption moved from above the map to
        // below it), by a view that has them as it would after another Sanctum: under another caption
        let mut first = [vec![], vec![]];
        for _ in 0..25 {
            for (i, how) in [Labels::AsBefore, Labels::Kept].into_iter().enumerate() {
                let mut fresh = OverlayView::new(db.clone());
                fresh.offset = offset;
                let mut other = corner.clone();
                other.caption_position = "Above".into();
                one(&mut fresh, &other, &at(places[0]), w, h);
                labels(how);
                first[i].push(one(&mut fresh, &corner, &at(walk(places[0], 1)), w, h));
            }
        }
        labels(Labels::Kept);
        one(&mut view, &corner, &at(places[0]), w, h);
        let made = view.around_made;
        let t = anew(&mut view, &[(Labels::AsBefore, &corner), (Labels::Kept, &corner)], w, h, 60, &places, &at);
        let pictures = view.around_made - made;
        let u = rounds(&mut view, &[(Labels::AsBefore, &corner), (Labels::Kept, &corner)], w, h, 30, &|round, _| at(walk(places[0], round + 1)));
        println!("  at {screen} (a window of {w} x {h}): the picture made anew at each of 5 places in turn ({pictures} made in 240 drawings): {:.2} ms, {:.2} ms; a drawing from it, walking: {:.3} ms, {:.3} ms; one that draws the border, the N and the caption anew: {:.2} ms, {:.2} ms; {}", t[0], t[1], u[0], u[1], middle(&mut first[0]), middle(&mut first[1]), kept(&view));
    }

    println!("the round map, the radar and the compass, Layout 75, walking 6 m a second and turning (30 drawings a second):");
    for style in ["Disc", "Radar", "Compass"] {
        let mut s = on.clone();
        s.mini_map_mode = style.into();
        for (screen, client) in screens {
            let mut view = OverlayView::new(db.clone());
            let (w, h, offset) = window(&view, &s, style, client);
            view.offset = offset;
            let at = |me: (f64, f64), turned: f64| OverlayFrame { client, visible: true, layout: Some(75), player: Some(me), player_fresh: true, mini: true, heading: Some(40.0 + turned), camera: Some(60.0 + turned), difficulty: chaos.clone(), ..Default::default() };
            one(&mut view, &s, &at(places[0], 0.0), w, h);
            let before = drawn(&view);
            let t = rounds(&mut view, &[(Labels::AsBefore, &s), (Labels::Kept, &s)], w, h, 90, &|round, _| at(walk(places[0], round + 1), round as f64 * 1.5));
            let count = (drawn(&view) - before) as f64 / 180.0;
            // standing still (the radar and the compass are drawn again whenever asked)
            let still = rounds(&mut view, &[(Labels::AsBefore, &s), (Labels::Kept, &s)], w, h, 30, &|_, _| at(walk(places[0], 91), 135.0));
            // and at a run no player makes: every distance another at each drawing (1.5 m a drawing)
            let fast = rounds(&mut view, &[(Labels::AsBefore, &s), (Labels::Kept, &s)], w, h, 60, &|round, _| at(walk(places[0], 100 + round * 8), 0.0));
            println!("  {style} at {screen} (a window of {w} x {h}), {count:.1} labels a drawing: {:.2} ms a drawing with them as text, {:.2} ms from their pictures; standing still {:.2} ms, {:.2} ms; at 1.5 m a drawing {:.2} ms, {:.2} ms; {}", t[0], t[1], still[0], still[1], fast[0], fast[1], kept(&view));
        }
    }

    println!("a drawing in which every label is new (the radar's first with labels kept; the labels before it were drawn as text):");
    {
        let mut s = on.clone();
        s.mini_map_mode = "Radar".into();
        for (screen, client) in screens {
            let at = |me: (f64, f64)| OverlayFrame { client, visible: true, layout: Some(75), player: Some(me), player_fresh: true, mini: true, heading: Some(40.0), camera: Some(60.0), difficulty: chaos.clone(), ..Default::default() };
            let mut times = [vec![], vec![]];
            let (mut count, mut made) = (0, 0);
            for _ in 0..25 {
                for (i, how) in [Labels::AsBefore, Labels::Kept].into_iter().enumerate() {
                    let mut fresh = OverlayView::new(db.clone());
                    let (w, h, offset) = window(&fresh, &s, "Radar", client);
                    fresh.offset = offset;
                    // (the outline and the marks' pictures are read by these, their labels drawn as text)
                    labels(Labels::AsBefore);
                    one(&mut fresh, &s, &at(places[0]), w, h);
                    one(&mut fresh, &s, &at(places[0]), w, h);
                    let before = (drawn(&fresh), fresh.labels_made);
                    labels(how);
                    times[i].push(one(&mut fresh, &s, &at(places[0]), w, h));
                    (count, made) = (drawn(&fresh) - before.0, fresh.labels_made - before.1);
                }
            }
            labels(Labels::Kept);
            let (a, b) = (middle(&mut times[0]), middle(&mut times[1]));
            println!("  at {screen}, {count} labels, {made} pictures made: {a:.3} ms with them as text, {b:.3} ms with their pictures made in it: {:+.3} ms, {:+.4} ms a picture made", b - a, (b - a) / made.max(1) as f64);
        }
    }

    println!("the picture of the live map page (web_map.rs `draw`: a view of its own for each picture, the map's picture read by it; the PNG is made after):");
    for n in [75, 53].into_iter().chain(island.as_ref().map(|i| i.number)) {
        let l = db.by_number(n).unwrap().clone();
        let occ = view::occupied(&l).unwrap();
        let (bw, bh) = (occ.2 - occ.0, occ.3 - occ.1);
        let scale = (alogs_sanctum::web_map::MAX_SIDE * view::WEB_FILL / bw.max(bh)).min(1.0);
        let (w, h) = ((bw * scale / view::WEB_FILL).ceil().max(64.0), (bh * scale / view::WEB_FILL).ceil().max(64.0));
        let f = OverlayFrame { client: (0, 0, w as i32, h as i32), visible: true, layout: Some(n), difficulty: if l.is_island() { None } else { chaos.clone() }, ..Default::default() };
        let mut times = [vec![], vec![], vec![]];
        let mut count = 0;
        for _ in 0..7 {
            for (i, (how, s)) in [(Labels::AsBefore, &on), (Labels::Kept, &on), (Labels::Kept, &bare)].into_iter().enumerate() {
                labels(how);
                let begun = cycles();
                let mut v = OverlayView::new(db.clone());
                v.preview = true;
                v.web = true;
                v.preview_ui = (w.max(h) / 1600.0).max(1.0);
                let mut cv = Canvas::new(w as u32, h as u32).unwrap();
                v.render(&mut cv, s, &f, None, None, None);
                Canvas::done_with(cv.finish());
                times[i].push((cycles() - begun) as f64 / rate);
                count = count.max(drawn(&v));
            }
        }
        labels(Labels::Kept);
        let t: Vec<f64> = times.iter_mut().map(middle).collect();
        println!("  {} ({} x {}), {count} labels: {:.1} ms with them as text, {:.1} ms from their pictures, {:.1} ms without labels: the labels {:.2} ms, then {:.2} ms", l.display_title(), w as u32, h as u32, t[0], t[1], t[2], t[0] - t[2], t[1] - t[2]);
    }
}
