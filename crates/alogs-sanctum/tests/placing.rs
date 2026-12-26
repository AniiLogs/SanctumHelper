//! Placing the on-screen map (overlay/placing.rs) as the player does it: moved, pulled larger and smaller by its
//! corners, resized with the wheel, and ended in every way there is. No window is made: the mouse is handed over as
//! window.rs hands it over, and what would be on screen is drawn into a picture. Set OVERLAY_SHOTS=<folder> to keep the
//! pictures for a look (never in the repo: they hold the game's map art).

use alogs_capture::layered::Mouse;
use alogs_sanctum::engine::{Engine, OverlayFrame};
use alogs_sanctum::hosted::Hosted;
use alogs_sanctum::input::KeyHook;
use alogs_sanctum::lang;
use alogs_sanctum::layout_db::LayoutDb;
use alogs_sanctum::overlay::canvas::Canvas;
use alogs_sanctum::overlay::placing::{Did, End, IDLE, LARGEST, Placing, Pointer, SMALLEST, contains, corner_at};
use alogs_sanctum::overlay::view::{self, OverlayView, R};
use alogs_sanctum::settings::Settings;
use alogs_sanctum::vision::{self, P2};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, RwLock};
use std::time::{Duration, Instant};
use tiny_skia::Pixmap;

const STYLES: [&str; 4] = ["Corner", "Disc", "Radar", "Compass"];
const PICTURES: [(i32, i32); 4] = [(1280, 720), (1920, 1080), (3840, 2160), (3440, 1440)];
/// Whether it is a right one, and a lower one.
const CORNERS: [(bool, bool); 4] = [(false, false), (true, false), (false, true), (true, true)];

/// The language is the whole program's: one test at a time looks at what has words in it.
static LANG: Mutex<()> = Mutex::new(());

/// The settings' file is too: one test at a time has one, in a folder of its own.
static FILE: Mutex<()> = Mutex::new(());

fn own_folder() -> (MutexGuard<'static, ()>, PathBuf) {
    let turn = FILE.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("sh-placing-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    unsafe { std::env::set_var("SANCTUM_DIR", &dir) };
    (turn, dir)
}

fn assets() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app/SanctumHelper/Assets")
}

fn db() -> Arc<LayoutDb> {
    static DB: OnceLock<Arc<LayoutDb>> = OnceLock::new();
    DB.get_or_init(|| Arc::new(LayoutDb::load(&assets()).unwrap())).clone()
}

thread_local! {
    /// The view of the last table (its pictures of the map take longer to unpack than all the rest).
    static VIEW: RefCell<Option<OverlayView>> = const { RefCell::new(None) };
}

/// A map being placed on a game's picture of that size.
struct Table {
    view: OverlayView,
    s: Settings,
    placing: Placing,
    now: Instant,
    button: bool,
    /// Windows tells that the button is down (not while a game that runs as administrator is in front).
    told: bool,
}

impl Table {
    fn new(style: &str, (w, h): (i32, i32), s: Settings) -> Table {
        let mut view = VIEW.take().unwrap_or_else(|| OverlayView::new(db()));
        view.placing = true;
        view.placement_client = (0, 0, w, h);
        (view.done_button, view.reset_button, view.cancel_button) = Default::default();
        let s = Settings { mini_map_mode: style.into(), ..s };
        let placing = Placing::new(&s, false, false);
        Table { view, s, placing, now: Instant::now(), button: false, told: true }
    }

    fn map(&self) -> R {
        self.view.placed_panel(&self.s)
    }

    /// The place of that corner of the map.
    fn corner(&self, (right, under): (bool, bool)) -> P2 {
        let r = self.map();
        (if right { r.0 + r.2 } else { r.0 }, if under { r.1 + r.3 } else { r.1 })
    }

    /// The next look of the main loop: the mouse did this, in that order.
    fn mouse(&mut self, did: &[(Mouse, P2)]) -> (bool, Option<End>) {
        for d in did {
            match d.0 {
                Mouse::Down | Mouse::Double => self.button = true,
                Mouse::Up => self.button = false,
                _ => {}
            }
        }
        self.now += Duration::from_millis(16);
        self.placing.look(&Did { mouse: did.to_vec(), button: self.button && self.told, ..Default::default() }, self.now, &self.view, &mut self.s)
    }

    /// What is on screen, the whole of the game's picture (and where the buttons are, for the mouse).
    fn draw(&mut self) -> Pixmap {
        let (_, _, w, h) = self.view.placement_client;
        self.draw_in((0.0, 0.0, f64::from(w), f64::from(h)))
    }

    /// The same in a window over that part of it.
    fn draw_in(&mut self, part: R) -> Pixmap {
        self.view.offset = (part.0, part.1);
        let mut cv = Canvas::new(part.2 as u32, part.3 as u32).unwrap();
        self.view.render(&mut cv, &self.s, &OverlayFrame { client: self.view.placement_client, ..Default::default() }, None, None, None);
        cv.finish()
    }

    fn on(&self) -> (f64, f64, f64) {
        self.view.placed_on()
    }
}

impl Drop for Table {
    fn drop(&mut self) {
        VIEW.set(Some(std::mem::replace(&mut self.view, OverlayView::new(db()))));
    }
}

fn middle(r: R) -> P2 {
    (r.0 + r.2 / 2.0, r.1 + r.3 / 2.0)
}

fn apart(a: P2, b: P2) -> f64 {
    (a.0 - b.0).abs().max((a.1 - b.1).abs())
}

/// Every place a map may be at when a corner of it is taken hold of: the first one (none chosen), in the middle, dragged
/// into every edge and corner of the picture, and pulled to within a few pixels of one (where a dragged one would have
/// been moved to the edge); in every size.
fn starts() -> Vec<Settings> {
    let mut all = vec![];
    for size in [SMALLEST, 215.5, 300.0, 520.0, LARGEST] {
        all.push(Settings { mini_map_size: size, ..Default::default() });
        all.push(Settings { mini_map_size: size, mini_map_corner: "TopCenter".into(), ..Default::default() });
        for (x, y) in [(0.5, 0.5), (0.0, 0.0), (1.0, 1.0), (0.0, 1.0), (1.0, 0.0), (0.5, 0.0), (0.5, 1.0), (0.0, 0.5), (1.0, 0.5), (0.41, 0.63)] {
            all.push(Settings { mini_map_size: size, mini_map_x: Some(x), mini_map_y: Some(y), ..Default::default() });
        }
        for (x, y) in [(0.02, 0.52), (0.98, 0.52), (0.5, 0.98), (0.44, 0.02), (0.97, 0.96), (0.3, 0.4)] {
            // (the middle of a map that is so near to that edge, whatever its size)
            let near = |v: f64, half: f64| if v < 0.1 { v + half } else if v > 0.9 { v - half } else { v };
            let half = size / 1080.0 / 2.0;
            all.push(Settings { mini_map_size: size, mini_map_x: Some(near(x, half * 9.0 / 16.0)), mini_map_y: Some(near(y, half)), mini_map_exact: true, ..Default::default() });
        }
    }
    all
}

#[test]
fn a_corner_pulls_the_map_and_the_one_across_from_it_stays() {
    let (mut pulls, mut stopped) = (0u32, 0u32);
    for on in PICTURES {
        for style in STYLES {
            for s in starts() {
                for c in CORNERS {
                    // taken right at the corner, a little inside of it, and a little outside
                    for out in [0.0, -0.8, 0.8] {
                        let mut t = Table::new(style, on, s.clone());
                        let (cw, ch, ui) = t.on();
                        let (was, r0) = (t.s.clone(), t.map());
                        let (sx, sy) = (if c.0 { 1.0 } else { -1.0 }, if c.1 { 1.0 } else { -1.0 });
                        let reach = view::corner_reach(r0, ui);
                        let at = t.corner(c);
                        let from = (at.0 + out * reach * sx, at.1 + out * reach * sy);
                        let stays = t.corner((!c.0, !c.1));
                        let what = format!("{on:?} {style} {:?} {:?} size {} exact {}, corner {c:?} taken {out}", s.mini_map_x, s.mini_map_y, s.mini_map_size, s.mini_map_exact);
                        assert_eq!(t.mouse(&[(Mouse::Down, from)]), (false, None), "{what}");
                        assert!(t.placing.holds() && t.s == was, "{what}: taking hold of it changes nothing");
                        let one = if style == "Compass" { view::STRIP * ui } else { ui };
                        // (sideways and down alike, one way only, across the line between the corners; back again; far out)
                        for (dx, dy) in [(1.0, 1.0), (3.0, 2.0), (9.0, 0.0), (0.0, 9.0), (14.0, -14.0), (60.0, 41.0), (-1.0, -1.0), (-37.0, -80.0), (400.0, 390.0), (9000.0, 9000.0), (-9000.0, -9000.0), (2.0, 2.0)] {
                            t.mouse(&[(Mouse::Move, (from.0 + dx * sx, from.1 + dy * sy))]);
                            let r = t.map();
                            let what = format!("{what}, pulled {dx} {dy}: {r0:?} became {r:?}");
                            // the corner across stays (to a hundredth of a pixel), and so does the shape
                            assert!(apart(t.corner((!c.0, !c.1)), stays) < 0.01, "{what}");
                            assert!(if style == "Compass" { (r.3 - 62.0 * ui).abs() < 1e-6 && (r.1 - r0.1).abs() < 0.01 } else { (r.2 - r.3).abs() < 1e-6 }, "{what}");
                            // as large as the mouse is far from there, from where it took hold
                            let far = if style == "Compass" { dx } else { (dx + dy) / 2.0 };
                            let wanted = r0.2 + far;
                            let short = wanted - r.2;
                            // (the size there is, or the edge it cannot pass: the margin a map keeps, or the game's minimap)
                            let area = (vision::hud(on.0 as usize, on.1 as usize).0 as f64, 0.0, 300.0 * ui, 260.0 * ui);
                            let near = |a: f64, b: f64| (a - b).abs() < 0.01;
                            let ends = near(r.2, LARGEST * one)
                                || near(r.0, 12.0 * ui) && !c.0 || near(r.0 + r.2, cw - 12.0 * ui) && c.0
                                || style != "Compass" && (near(r.1, 12.0 * ui) && !c.1 || near(r.1 + r.3, ch - 12.0 * ui) && c.1)
                                || near(r.0, area.0 + area.2) && !c.0 || near(r.0 + r.2, area.0) && c.0 || near(r.1, area.3) && !c.1;
                            if short > 0.51 {
                                assert!(ends, "{what}: smaller than the mouse says, and nothing stops it");
                                stopped += 1;
                            } else if short < -0.51 {
                                assert!(near(r.2, SMALLEST * one), "{what}: larger than the mouse says");
                                stopped += 1;
                            }
                            assert!(r.2 >= SMALLEST * one - 0.01 && r.2 <= LARGEST * one + 0.01, "{what}");
                            // never past the edge of the game's picture, nor over its minimap
                            assert!(r.0 >= 12.0 * ui - 0.01 && r.1 >= 12.0 * ui - 0.01 && r.0 + r.2 <= cw - 12.0 * ui + 0.01 && r.1 + r.3 <= ch - 12.0 * ui + 0.01, "{what}");
                            assert!(r.0 + 0.01 >= area.0 + area.2 || r.0 + r.2 <= area.0 + 0.01 || r.1 + 0.01 >= area.3, "{what}: over the minimap");
                            // what the settings say is what is drawn
                            assert!((t.s.mini_map_size * one - r.2).abs() < 0.01, "{what}");
                            pulls += 1;
                        }
                        // back where it took hold: as it was, to the last figure
                        t.mouse(&[(Mouse::Move, from)]);
                        assert!(t.s == was, "{what}: back where it was taken");
                        t.mouse(&[(Mouse::Move, (from.0 + 30.0 * sx, from.1 + 30.0 * sy)), (Mouse::Up, from)]);
                        let left = t.s.clone();
                        assert!(!t.placing.holds());
                        assert_eq!(t.mouse(&[(Mouse::Move, (from.0 - 90.0, from.1 - 70.0))]), (false, None));
                        assert!(t.s == left, "{what}: let go of, nothing moves it");
                    }
                }
            }
        }
    }
    println!("{pulls} pulls, {stopped} of them stopped at a size or an edge");
    assert!(stopped > pulls / 10);
}

/// From one pixel to the next the corner that is held goes with the mouse: no jump when it takes hold, none on the way.
#[test]
fn a_corner_goes_with_the_mouse_pixel_by_pixel() {
    for on in PICTURES {
        for style in STYLES {
            for c in CORNERS {
                let mut t = Table::new(style, on, Settings { mini_map_x: Some(0.5), mini_map_y: Some(0.55), ..Default::default() });
                let (sx, sy) = (if c.0 { 1.0 } else { -1.0 }, if c.1 { 1.0 } else { -1.0 });
                let at = t.corner(c);
                t.mouse(&[(Mouse::Down, at)]);
                for k in 1..=100 {
                    let k = f64::from(k);
                    t.mouse(&[(Mouse::Move, (at.0 + k * sx, at.1 + k * sy))]);
                    let now = t.corner(c);
                    assert!((now.0 - at.0 - k * sx).abs() < 0.01, "{on:?} {style} {c:?}: after {k} pixels at {now:?}, from {at:?}");
                    if style != "Compass" {
                        assert!((now.1 - at.1 - k * sy).abs() < 0.01, "{on:?} {style} {c:?}: after {k} pixels at {now:?}, from {at:?}");
                    }
                }
            }
        }
    }
}

/// Moving the map and the wheel do what they did until 1.0.29, wherever the mouse is on it but at a corner.
#[test]
fn moving_and_the_wheel_are_as_before() {
    for on in PICTURES {
        for style in STYLES {
            for s in starts().into_iter().filter(|s| !s.mini_map_exact) {
                let mut t = Table::new(style, on, s.clone());
                let (cw, ch, ui) = t.on();
                let r = t.map();
                let from = (middle(r).0 + 3.0, middle(r).1 - 2.0);
                assert_eq!(corner_at(r, from, ui), None);
                t.mouse(&[(Mouse::Down, from)]);
                for (dx, dy) in [(1.0, 0.0), (-55.0, 140.0), (700.0, -300.0), (-4000.0, 10.0), (4000.0, 4000.0)] {
                    t.mouse(&[(Mouse::Move, (from.0 + dx, from.1 + dy))]);
                    let old = view::fit((r.0 + dx, r.1 + dy, r.2, r.3), cw, ch, ui);
                    let to = ((old.0 + old.2 / 2.0) / cw, (old.1 + old.3 / 2.0) / ch);
                    assert!(apart((t.s.mini_map_x.unwrap(), t.s.mini_map_y.unwrap()), to) < 1e-12, "{on:?} {style} moved {dx} {dy}");
                    assert!(t.s.mini_map_size == s.mini_map_size && !t.s.mini_map_exact);
                    assert!(apart((t.map().0, t.map().1), (old.0, old.1)) < 0.01, "{on:?} {style}: {:?} where {old:?} was", t.map());
                }
                t.mouse(&[(Mouse::Up, from)]);
                // the wheel, from where it stands now and from its first place
                for mut t in [t, Table::new(style, on, s.clone())] {
                    for up in [true, true, false, false, false] {
                        let (r, was) = (t.map(), t.s.clone());
                        t.mouse(&[(if up { Mouse::WheelUp } else { Mouse::WheelDown }, middle(r))]);
                        let at = was.mini_map_x.map_or_else(|| (middle(r).0 / cw, middle(r).1 / ch), |x| (x, was.mini_map_y.unwrap()));
                        assert_eq!((t.s.mini_map_x, t.s.mini_map_y), (Some(at.0), Some(at.1)), "{on:?} {style}");
                        assert_eq!(t.s.mini_map_size, (was.mini_map_size + if up { 20.0 } else { -20.0 }).clamp(160.0, 720.0));
                    }
                }
            }
        }
    }
}

/// A map pulled to near an edge stays there: let go of, clicked on, and after the wheel. One that is dragged there is
/// moved to the edge, as before.
#[test]
fn a_pulled_map_is_not_moved_to_an_edge() {
    for on in PICTURES {
        let mut t = Table::new("Corner", on, Settings { mini_map_x: Some(0.6), mini_map_y: Some(0.6), ..Default::default() });
        let (cw, ch, ui) = t.on();
        // the lower right corner to 20 px (at 1080p) from where a map stops
        let (at, up_left) = (t.corner((true, true)), t.corner((false, false)));
        let far = (cw - 32.0 * ui - at.0).min(ch - 32.0 * ui - at.1).floor();
        t.mouse(&[(Mouse::Down, at), (Mouse::Move, (at.0 + far, at.1 + far)), (Mouse::Up, at)]);
        let r = t.map();
        assert!(apart(t.corner((true, true)), (at.0 + far, at.1 + far)) < 0.01 && apart((r.0, r.1), up_left) < 0.01, "{on:?}: {r:?}");
        let near = (cw - 12.0 * ui - r.0 - r.2).min(ch - 12.0 * ui - r.1 - r.3);
        assert!(near > 15.0 * ui && near < 25.0 * ui, "{on:?}: {near} px from where it stops");
        // a click in its middle, and one on a corner, with the mouse not quite still in the hand of Windows
        for p in [middle(r), t.corner((true, true)), t.corner((false, true))] {
            t.mouse(&[(Mouse::Down, p), (Mouse::Move, p), (Mouse::Up, p)]);
            assert_eq!(t.map(), r, "{on:?}: clicked at {p:?}");
        }
        t.mouse(&[(Mouse::WheelDown, middle(r))]);
        let small = t.map();
        assert!(apart(middle(small), middle(r)) < 0.01 && (r.2 - small.2 - 20.0 * ui).abs() < 0.01, "{on:?}: {r:?} became {small:?}");
        // dragged by a pixel: a map so near to the edge goes to it
        t.mouse(&[(Mouse::WheelUp, middle(r)), (Mouse::Down, middle(r)), (Mouse::Move, (middle(r).0 + 1.0, middle(r).1)), (Mouse::Up, middle(r))]);
        assert!(!t.s.mini_map_exact);
        let r = t.map();
        assert!((r.0 + r.2 - (cw - 12.0 * ui)).abs() < 0.01 || (r.1 + r.3 - (ch - 12.0 * ui)).abs() < 0.01, "{on:?}: {r:?}");
    }
}

/// Dragged up beside the game's minimap, a compass as wide as the picture allows goes under it: beside it, it would hang
/// out of the picture.
#[test]
fn a_wide_compass_stays_on_the_picture() {
    for on in PICTURES {
        for size in [600.0, 660.0, 670.0, LARGEST] {
            for k in 0..60 {
                let mut t = Table::new("Compass", on, Settings { mini_map_size: size, mini_map_x: Some(0.5), mini_map_y: Some(0.5), ..Default::default() });
                let (cw, ch, ui) = t.on();
                let from = middle(t.map());
                t.mouse(&[(Mouse::Down, from), (Mouse::Move, (from.0 + (f64::from(k % 10) - 5.0) * 40.0 * ui, f64::from(k / 10) * 50.0 * ui))]);
                let r = t.map();
                assert!(r.0 >= 12.0 * ui - 0.5 && r.0 + r.2 <= cw - 12.0 * ui + 0.5 && r.1 >= 12.0 * ui - 0.5 && r.1 + r.3 <= ch - 12.0 * ui + 0.5, "{on:?} {size}: {r:?}");
            }
        }
    }
}

/// The buttons are on the picture and never where the mouse would take hold of a corner; so is all of the box they are
/// in, in every language.
#[test]
fn the_buttons_are_never_under_a_corner() {
    let _turn = LANG.lock().unwrap_or_else(|e| e.into_inner());
    for (code, _) in lang::LANGUAGES {
        lang::init(&assets(), code, code);
        for hint in ["Drag to move · pull a corner or scroll to resize", "Drag to move · pull a corner or scroll to change width"] {
            assert_eq!(lang::t(hint) == hint, code == "en", "{code}: {hint}");
        }
        // (the texts grow with the picture: a wide one and one of the usual shape are all there is to tell apart)
        let (on, styles, few): (&[(i32, i32)], &[&str], usize) = if code == "en" { (&PICTURES, &STYLES, 1) } else { (&[(1280, 720), (3440, 1440)], &["Corner", "Compass"], 5) };
        for &on in on {
            for &style in styles {
                for s in starts().into_iter().step_by(few) {
                    let mut t = Table::new(style, on, s);
                    // (drawn on next to nothing: only where they are)
                    t.draw_in((0.0, 0.0, 8.0, 8.0));
                    let ((cw, ch, ui), map) = (t.on(), t.map());
                    let reach = view::corner_reach(map, ui);
                    let (bx, _, _) = t.view.hint_box(map, style, ui);
                    let what = format!("{code} {on:?} {style} {map:?}");
                    let clear = |b: R| {
                        assert!(b.0 >= 0.0 && b.1 >= 0.0 && b.0 + b.2 <= cw && b.1 + b.3 <= ch, "{what}: off the picture: {b:?}");
                        for c in CORNERS {
                            let at = t.corner(c);
                            let clear = b.0 > at.0 + reach || b.0 + b.2 < at.0 - reach || b.1 > at.1 + reach || b.1 + b.3 < at.1 - reach;
                            assert!(clear, "{what}: {b:?} is within {reach} px of the corner at {at:?}");
                        }
                    };
                    clear(bx);
                    for b in [t.view.done_button, t.view.reset_button, t.view.cancel_button] {
                        clear(b);
                        assert!(b.2 > 40.0 * ui && b.3 > 20.0 * ui && corner_at(map, middle(b), ui).is_none(), "{what}: {b:?}");
                        assert!(contains(bx, (b.0, b.1)) && contains(bx, (b.0 + b.2, b.1 + b.3)), "{what}: {b:?} is not in its box {bx:?}");
                    }
                }
            }
        }
    }
    lang::init(&assets(), "en", "en");
}

/// Every way to end it, each in the middle of a pull: kept as it was pulled, or back as it was before.
#[test]
fn it_ends_cleanly_in_the_middle_of_a_pull() {
    let _turn = LANG.lock().unwrap_or_else(|e| e.into_inner());
    let before = Settings { mini_map_x: Some(0.5), mini_map_y: Some(0.45), mini_map_size: 280.0, ..Default::default() };
    let pulled = |before: &Settings| {
        let mut t = Table::new("Disc", (1920, 1080), before.clone());
        let at = t.corner((true, true));
        t.mouse(&[(Mouse::Down, at), (Mouse::Move, (at.0 + 60.0, at.1 + 60.0))]);
        assert!(t.placing.holds() && t.s.mini_map_size == before.mini_map_size + 60.0 && t.s.mini_map_exact);
        t.draw();
        t
    };
    let key = |t: &mut Table, enter: bool, esc: bool| {
        t.now += Duration::from_millis(16);
        t.placing.look(&Did { enter, esc, button: true, ..Default::default() }, t.now, &t.view, &mut t.s).1
    };
    for (what, end) in [("Done", End::Kept), ("Enter", End::Kept), ("a right click", End::Kept), ("Cancel", End::Cancelled), ("Esc", End::Cancelled)] {
        for before in [before.clone(), Settings::default()] {
            let mut t = pulled(&before);
            let kept = t.s.clone();
            let ended = match what {
                "Done" => t.mouse(&[(Mouse::Down, middle(t.view.done_button))]).1,
                "Cancel" => t.mouse(&[(Mouse::Down, middle(t.view.cancel_button))]).1,
                "a right click" => t.mouse(&[(Mouse::Right, middle(t.map()))]).1,
                _ => key(&mut t, what == "Enter", what == "Esc"),
            };
            assert_eq!(ended, Some(end), "{what}");
            assert!(t.s == kept, "{what}: ending it changes nothing more");
            if end == End::Cancelled {
                t.placing.back(&mut t.s);
                assert!(t.s == Settings { mini_map_mode: "Disc".into(), ..before.clone() }, "{what}: as it was before");
            }
        }
    }
    // Reset: the first place and size, and the corner is not held any more; placing goes on
    let mut t = pulled(&before);
    assert_eq!(t.mouse(&[(Mouse::Down, middle(t.view.reset_button)), (Mouse::Move, (100.0, 100.0))]), (true, None));
    assert!(t.s == Settings { mini_map_mode: "Disc".into(), ..Default::default() } && !t.placing.holds());
    t.placing.back(&mut t.s);
    assert_eq!((t.s.mini_map_x, t.s.mini_map_size), (before.mini_map_x, before.mini_map_size));
    // the key it was opened with, or that was down as it began, is no answer until it is pressed again
    let mut t = pulled(&before);
    t.placing = Placing::new(&t.s, true, true);
    assert_eq!(key(&mut t, true, true), None);
    assert_eq!(key(&mut t, false, false), None);
    assert_eq!(key(&mut t, true, false), Some(End::Kept));
}

/// Left alone for a minute it ends by itself; not while a corner is held, nor sooner for having been pulled.
#[test]
fn a_pull_is_something_done() {
    let mut t = Table::new("Corner", (1920, 1080), Settings { mini_map_x: Some(0.5), mini_map_y: Some(0.5), ..Default::default() });
    let later = |t: &mut Table, by: Duration| {
        t.now += by;
        t.placing.look(&Did { button: t.button, ..Default::default() }, t.now, &t.view, &mut t.s).1
    };
    let at = t.corner((false, true));
    assert_eq!(later(&mut t, IDLE - Duration::from_secs(1)), None);
    t.mouse(&[(Mouse::Down, at)]);
    assert_eq!(later(&mut t, IDLE * 3), None, "a corner is held");
    t.mouse(&[(Mouse::Move, (at.0 - 9.0, at.1 + 9.0)), (Mouse::Up, at)]);
    assert_eq!(later(&mut t, IDLE - Duration::from_secs(1)), None, "a minute from the pull on");
    assert_eq!(later(&mut t, Duration::from_secs(2)), Some(End::LeftAlone));
}

/// A button let go of where the window is not told of it does not leave the map hanging on the mouse, and a press soon
/// after another (Windows calls it a double click) takes hold like any other.
#[test]
fn the_mouse_never_keeps_it() {
    let mut t = Table::new("Corner", (1920, 1080), Settings { mini_map_x: Some(0.5), mini_map_y: Some(0.5), ..Default::default() });
    let at = t.corner((true, true));
    t.mouse(&[(Mouse::Down, at)]);
    t.button = false;
    t.mouse(&[(Mouse::Move, (at.0 + 10.0, at.1 + 10.0))]);
    assert!(t.placing.holds() && t.s.mini_map_size == 310.0, "what is told may still be on its way");
    t.mouse(&[]);
    assert!(!t.placing.holds());
    let was = t.s.clone();
    t.mouse(&[(Mouse::Move, (at.0 + 50.0, at.1 + 50.0))]);
    assert!(t.s == was);
    // (the button down again before the second look: held on to)
    let at = t.corner((true, true));
    t.mouse(&[(Mouse::Double, at)]);
    t.button = false;
    t.mouse(&[]);
    t.button = true;
    t.mouse(&[]);
    t.mouse(&[(Mouse::Move, (at.0 + 5.0, at.1 + 5.0))]);
    assert!(t.placing.holds() && t.s.mini_map_size == 315.0);
    // the wheel does nothing to a map a corner of which is held
    assert_eq!(t.mouse(&[(Mouse::WheelUp, at)]), (false, None));
    assert_eq!(t.s.mini_map_size, 315.0);
    // the game's window went elsewhere: the mouse has nothing any more
    t.placing.drop_it();
    assert_eq!(t.mouse(&[(Mouse::Move, (0.0, 0.0))]), (false, None));
}

/// While a game that runs as administrator is in front, Windows says of every button that it is up (it answers no program
/// with fewer rights), but the window is told of the mouse as ever: the map goes with it until it is told of the end.
#[test]
fn a_button_windows_does_not_tell_of() {
    for style in STYLES {
        for pull in [false, true] {
            let mut t = Table::new(style, (1920, 1080), Settings { mini_map_x: Some(0.5), mini_map_y: Some(0.5), ..Default::default() });
            t.told = false;
            let r = t.map();
            let from = if pull { t.corner((true, true)) } else { (middle(r).0 + 20.0, middle(r).1) };
            t.mouse(&[(Mouse::Down, from)]);
            for k in 1..=30 {
                let far = 5.0 * f64::from(k);
                t.mouse(&[(Mouse::Move, (from.0 + far, from.1 + far))]);
                let gone = if pull { t.map().2 - r.2 } else { t.map().0 - r.0 };
                assert!(t.placing.holds() && (gone - far).abs() < 0.01, "{style}, a corner: {pull}: {gone} px after {far} of the mouse");
                // (and it may rest on the way)
                t.mouse(&[]);
            }
            let was = t.s.clone();
            t.mouse(&[(Mouse::Up, from)]);
            assert!(!t.placing.holds());
            t.mouse(&[(Mouse::Move, (0.0, 0.0))]);
            assert!(t.s == was, "{style}: let go of, nothing moves it");
            // one let go of that nobody told of does not keep it open for ever: a minute, as when nothing is held
            t.mouse(&[(Mouse::Down, middle(t.map()))]);
            t.now += IDLE - Duration::from_secs(1);
            assert_eq!(t.mouse(&[]), (false, None));
            t.now += Duration::from_secs(1);
            assert_eq!(t.mouse(&[]), (false, Some(End::LeftAlone)));
        }
    }
}

/// aLogs' page changes an option while the map is being placed: it writes the settings' file, which has nothing yet of where
/// the mouse put the map, and that is read again. The map is drawn anew, with the change, where the mouse had put it, and
/// is taken hold of where it is seen. (Until 1.0.30 its new place was gone.)
#[test]
fn an_option_changed_on_the_page_leaves_the_map_in_place() {
    let _turn = LANG.lock().unwrap_or_else(|e| e.into_inner());
    let (_file, dir) = own_folder();
    let file = dir.join("settings.json");
    // (as aLogs does it: what the file has, with the change in it)
    let page = |key: &str, v: &serde_json::Value| {
        let mut all: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        all[key] = v.clone();
        std::fs::write(&file, serde_json::to_string_pretty(&all).unwrap()).unwrap();
    };
    let begin = |style: &str, first: &Settings| {
        std::fs::write(&file, serde_json::to_string_pretty(&Settings { mini_map_mode: style.into(), ..first.clone() }).unwrap()).unwrap();
        let mut t = Table::new(style, (1920, 1080), Settings::load());
        t.draw();
        // moved to the middle of the picture, and a corner of it pulled
        let from = middle(t.map());
        t.mouse(&[(Mouse::Down, from), (Mouse::Move, (900.0, 520.0)), (Mouse::Up, (900.0, 520.0))]);
        let at = t.corner((true, true));
        t.mouse(&[(Mouse::Down, at), (Mouse::Move, (at.0 + 36.0, at.1 + 36.0)), (Mouse::Up, at)]);
        assert!(t.s.mini_map_size > first.mini_map_size && t.s.mini_map_exact);
        t.draw();
        t
    };
    // what window.rs does at the look after: drawn anew, for the look says so
    let seen_anew = |t: &mut Table, what: &str| {
        assert_eq!(t.mouse(&[]), (true, None), "{what}: drawn anew");
        t.draw();
        assert_eq!(t.view.panel_rect, t.map(), "{what}: seen where it is taken hold of");
        assert_eq!(t.mouse(&[]), (false, None), "{what}: and once is enough");
    };
    for (i, style) in STYLES.into_iter().enumerate() {
        let other = STYLES[3 - i];
        for first in [Settings::default(), Settings { mini_map_x: Some(0.8), mini_map_y: Some(0.3), mini_map_size: 280.0, ..Default::default() }] {
            for (key, v) in [("MiniMapZoom", serde_json::json!(0.5)), ("MiniMapOpacity", serde_json::json!(0.4)), ("MiniMapSize", serde_json::json!(210)), ("MiniMapMode", serde_json::json!(other))] {
                let what = format!("{style}, from {:?}, {key} {v}", first.mini_map_x);
                let mut t = begin(style, &first);
                let (was, r) = (t.s.clone(), t.map());
                page(key, &v);
                t.s = t.s.read_again();
                seen_anew(&mut t, &what);
                assert!(apart(middle(t.map()), middle(r)) < 0.01, "{what}: {r:?} became {:?}", t.map());
                let size = if key == "MiniMapSize" { 210.0 } else { was.mini_map_size };
                assert_eq!(t.s.mini_map_size, size, "{what}");
                let on_the_page = serde_json::to_value(&t.s).unwrap();
                assert_eq!(on_the_page[key].as_f64(), v.as_f64(), "{what}");
                assert_eq!(on_the_page[key].as_str(), v.as_str(), "{what}");
                // pressed on where it is seen, and on a corner of it
                let seen = t.view.panel_rect;
                for p in [middle(seen), (seen.0 + seen.2, seen.1 + seen.3)] {
                    t.mouse(&[(Mouse::Down, p)]);
                    assert!(t.placing.holds(), "{what}: pressed at {p:?} of {seen:?}");
                    assert_eq!(t.placing.pointer(p, &t.view, &t.s), if p == middle(seen) { Pointer::Plain } else { Pointer::Falls }, "{what}");
                    t.mouse(&[(Mouse::Up, p)]);
                }
                // kept: both are in the file. Cancelled: as it was before, but for what the page changed
                let mut back = t.s.clone();
                t.placing.back(&mut back);
                assert_eq!((back.mini_map_x, back.mini_map_y, back.mini_map_exact), (first.mini_map_x, first.mini_map_y, false), "{what}");
                assert_eq!(back.mini_map_size, if key == "MiniMapSize" { 210.0 } else { first.mini_map_size }, "{what}");
                t.s.save();
                assert!(Settings::load() == t.s, "{what}: kept");
            }
            // a place picked there is where the map goes, as large as it is
            let mut t = begin(style, &first);
            let size = t.s.mini_map_size;
            page("MiniMapCorner", &serde_json::json!("TopCenter"));
            t.s = t.s.read_again();
            seen_anew(&mut t, "a place picked");
            assert_eq!((t.s.mini_map_x, t.s.mini_map_y, t.s.mini_map_exact, t.s.mini_map_size), (None, None, false, size), "{style}");
            assert_eq!(middle(t.map()).0, 960.0, "{style}: {:?}", t.map());
            t.s.save();
            assert!(Settings::load() == t.s, "{style}: a place picked, and kept");
            t.placing.back(&mut t.s);
            assert_eq!((t.s.mini_map_x, t.s.mini_map_size, t.s.mini_map_corner.as_str()), (first.mini_map_x, first.mini_map_size, "TopCenter"), "{style}");
        }
        // in the middle of a pull: it goes on as if nothing were, but a map of another shape or place is let go of
        for (key, v, holds) in [("MiniMapZoom", serde_json::json!(0.6), true), ("MiniMapMode", serde_json::json!(other), false), ("MiniMapCorner", serde_json::json!("TopCenter"), false)] {
            let mut t = begin(style, &Settings::default());
            let (at, one) = (t.corner((true, true)), t.map().2 / t.s.mini_map_size);
            t.mouse(&[(Mouse::Down, at), (Mouse::Move, (at.0 + 20.0, at.1 + 20.0))]);
            let size = t.s.mini_map_size;
            page(key, &v);
            t.s = t.s.read_again();
            t.mouse(&[(Mouse::Move, (at.0 + 30.0, at.1 + 30.0))]);
            assert_eq!(t.placing.holds(), holds, "{style} {key}");
            assert!((t.s.mini_map_size - size - if holds { 10.0 / one } else { 0.0 }).abs() < 0.01, "{style} {key}: {size} became {}", t.s.mini_map_size);
        }
    }
    // The whole way, by the helper's own look at the file (every 250 ms). The engine writes the file too in the middle of it
    // (when it finds a Sanctum), with the place the map has by then: that is not taken for a change of the page's
    let mut t = begin("Corner", &Settings::default());
    t.s.save();
    let to = middle(t.map());
    t.mouse(&[(Mouse::Down, to), (Mouse::Move, (to.0 - 100.0, to.1 + 40.0)), (Mouse::Up, to)]);
    let r = t.map();
    let s = Arc::new(RwLock::new(t.s.clone()));
    let hook = Arc::new(KeyHook::new(0x7B));
    let engine = Engine::new(db(), s.clone(), hook.clone(), Some(dir.join("Player.log")));
    let mut host = Hosted::new(s.clone(), db(), hook, None);
    page("MiniMapZoom", &serde_json::json!(0.7));
    let read = (0..100).any(|_| {
        std::thread::sleep(Duration::from_millis(50));
        host.tick(&engine).settings_changed
    });
    assert!(read, "the file was not read again");
    t.s = s.read().unwrap().clone();
    seen_anew(&mut t, "read by the helper");
    assert_eq!((t.map(), t.s.mini_map_zoom), (r, 0.7));
    t.placing.back(&mut t.s);
    assert_eq!((t.s.mini_map_x, t.s.mini_map_size), (None, 300.0));
    drop((host, engine));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn over_a_corner_the_mouse_looks_as_over_a_windows() {
    for on in PICTURES {
        for style in STYLES {
            for size in [SMALLEST, 300.0, LARGEST] {
                let mut t = Table::new(style, on, Settings { mini_map_x: Some(0.5), mini_map_y: Some(0.5), mini_map_size: size, ..Default::default() });
                let ui = t.on().2;
                let reach = view::corner_reach(t.map(), ui);
                assert!(reach <= t.map().3 * 0.3 + 1e-9 && (reach >= 14.0 || t.map().3 < 14.0 / 0.3), "{on:?} {style}: {reach} px");
                for c in CORNERS {
                    let (at, looks) = (t.corner(c), if c.0 == c.1 { Pointer::Falls } else { Pointer::Rises });
                    for (dx, dy) in [(0.0, 0.0), (reach - 0.5, 0.5 - reach), (0.5 - reach, 0.5 - reach), (reach - 0.5, reach - 0.5)] {
                        assert_eq!(t.placing.pointer((at.0 + dx, at.1 + dy), &t.view, &t.s), looks, "{on:?} {style} {c:?}");
                    }
                    assert_eq!(t.placing.pointer((at.0 + reach + 1.0, at.1), &t.view, &t.s), Pointer::Plain);
                    // and as long as it is held, wherever the mouse is by then
                    t.mouse(&[(Mouse::Down, at)]);
                    assert_eq!(t.placing.pointer((1.0, 1.0), &t.view, &t.s), looks);
                    t.mouse(&[(Mouse::Up, at)]);
                }
                assert_eq!(t.placing.pointer(middle(t.map()), &t.view, &t.s), Pointer::Plain);
                t.mouse(&[(Mouse::Down, middle(t.map()))]);
                assert_eq!(t.placing.pointer(t.corner((true, true)), &t.view, &t.s), Pointer::Plain, "it is being moved");
            }
        }
    }
}

/// The frame: a thin line round the map's square and a mark at each corner, a round map's too. And wherever the mouse can
/// take hold of the map something is drawn: on a pixel with nothing on it a click goes through the window to the game.
#[test]
fn the_frame_shows_and_takes_the_mouse() {
    let _turn = LANG.lock().unwrap_or_else(|e| e.into_inner());
    for on in [(1280, 720), (1920, 1080), (3840, 2160)] {
        for style in STYLES {
            for (size, x, y) in [(SMALLEST, 0.5, 0.5), (300.0, 0.0, 1.0), (300.0, 0.4137, 0.5291)] {
                let mut t = Table::new(style, on, Settings { mini_map_size: size, mini_map_x: Some(x), mini_map_y: Some(y), ..Default::default() });
                let ((_, _, ui), map) = (t.on(), t.map());
                let pix = t.draw();
                let at = |x: f64, y: f64| pix.pixel(x as u32, y as u32).unwrap();
                let reach = view::corner_reach(map, ui);
                let what = format!("{on:?} {style} {size} at {map:?}");
                let (left, top, right, foot) = (map.0.round(), map.1.round(), (map.0 + map.2).round(), (map.1 + map.3).round());
                for (cx, cy, sx, sy) in [(left, top, 1.0, 1.0), (right - 1.0, top, -1.0, 1.0), (left, foot - 1.0, 1.0, -1.0), (right - 1.0, foot - 1.0, -1.0, -1.0)] {
                    // the mark: from the corner inwards, both ways, thick and in full
                    let (thick, long) = ((2.8 * ui).round().max(3.0), (17.6 * ui).round().max(12.0).min((map.3 / 3.0).floor()));
                    for (dx, dy) in [(0.0, 0.0), (long - 1.0, 0.0), (long - 1.0, thick - 1.0), (0.0, long - 1.0), (thick - 1.0, long - 1.0)] {
                        let p = at(cx + dx * sx, cy + dy * sy);
                        assert_eq!((p.red(), p.green(), p.blue(), p.alpha()), (98, 217, 179, 255), "{what}: {dx} {dy} from the corner {cx} {cy}");
                    }
                }
                // wherever the mouse has a corner, or the map to move it: each pixel of the picture
                let out = view::around(ui);
                let take = (map.0 - out, map.1 - out, map.2 + 2.0 * out, map.3 + 2.0 * out);
                let most = reach.max(out) + 2.0;
                let (mut corners, mut moves) = (0, 0);
                for y in (map.1 - most).max(0.0) as u32..((map.1 + map.3 + most) as u32).min(on.1 as u32) {
                    for x in (map.0 - most).max(0.0) as u32..((map.0 + map.2 + most) as u32).min(on.0 as u32) {
                        let p = (f64::from(x), f64::from(y));
                        let corner = corner_at(map, p, ui).is_some();
                        if corner || contains(take, p) {
                            assert!(pix.pixel(x, y).unwrap().alpha() > 0, "{what}: nothing drawn at {p:?} (a corner: {corner})");
                            *(if corner { &mut corners } else { &mut moves }) += 1;
                        }
                    }
                }
                assert!(corners > 4 * 14 * 14 && moves > corners, "{what}: {corners} pixels for the corners, {moves} to move it");
                // the line, in the middle between the marks
                for (x, y) in [((left + right) / 2.0 - long_way(ui), top), ((left + right) / 2.0 - long_way(ui), foot - 1.0), (left, (top + foot) / 2.0), (right - 1.0, (top + foot) / 2.0)] {
                    let p = at(x, y);
                    assert!(p.alpha() >= 178 && p.green() >= 150 && p.green() > p.red(), "{what}: the line at {x} {y} is {p:?}");
                }
            }
        }
    }
}

/// (beside the middle, where the N and the compass's mark are)
fn long_way(ui: f64) -> f64 {
    27.0 * ui
}

/// `small`, a window's picture with its corner at (x0, y0) of the game's, shows all that `whole` does. (Single pixels of
/// a round edge differ: tiny-skia cuts a pixel into four rows, and a row falls the other way when the numbers are others
/// in their last place.)
fn shows_it_all(small: &Pixmap, whole: &Pixmap, (x0, y0): (usize, usize), what: &str) {
    let (w, h, across) = (small.width() as usize, small.height() as usize, whole.width() as usize);
    let (mut outside, mut most, mut off) = (0, 0u8, 0);
    for (i, p) in whole.data().chunks_exact(4).enumerate() {
        let (x, y) = (i % across, i / across);
        if x < x0 || y < y0 || x >= x0 + w || y >= y0 + h {
            outside += usize::from(p[3] > 0);
        } else {
            let q = &small.data()[((y - y0) * w + x - x0) * 4..][..4];
            let d = p.iter().zip(q).fold(0, |m: u8, (a, b)| m.max(a.abs_diff(*b)));
            most = most.max(d);
            off += usize::from(d > 2);
        }
    }
    assert_eq!(outside, 0, "{what}: pixels that show something outside of the window");
    assert!(most <= 64 && off * 1000 < w * h, "{what}: {off} pixels more than 2 levels off, one of them {most}");
}

/// The window over the map and the buttons alone shows all there is to see: the same picture as one over all of the
/// game's picture, and nothing of it is left outside.
#[test]
fn the_small_window_shows_it_all() {
    let _turn = LANG.lock().unwrap_or_else(|e| e.into_inner());
    for on in [(1280, 720), (1920, 1080), (3440, 1440)] {
        for style in STYLES {
            for (i, s) in starts().into_iter().enumerate().skip(1).step_by(9) {
                let mut t = Table::new(style, on, Settings { caption_position: ["Above", "Below"][i % 2].into(), ..s });
                let part = t.view.placing_part(&t.s);
                let what = format!("{on:?} {style} {:?}, a window at {part:?}", t.map());
                assert!(part.0 >= 0.0 && part.1 >= 0.0 && part.0 + part.2 <= f64::from(on.0) && part.1 + part.3 <= f64::from(on.1), "{what}");
                assert!(part.2 * part.3 < f64::from(on.0 * on.1) * 0.9, "{what}: no smaller than the picture");
                let whole = t.draw();
                shows_it_all(&t.draw_in(part), &whole, (part.0 as usize, part.1 as usize), &what);
            }
        }
    }
}

/// In play the window is only over the map too (window.rs `apply`). The compass's strip and the see-through map fade out to
/// both sides: until 1.0.29 that was worked out for a window that begins at the corner of the game's picture, and in play
/// the compass had no strip at all.
#[test]
fn the_window_shows_it_all_in_play() {
    let _turn = LANG.lock().unwrap_or_else(|e| e.into_inner());
    for on in [(1920, 1080), (3440, 1440)] {
        for style in ["Compass", "Overlay", "Disc", "Radar"] {
            for (x, y) in [(None, None), (Some(0.6), Some(0.7))] {
                let mut t = Table::new(style, on, Settings { mini_map_x: x, mini_map_y: y, ..Default::default() });
                let ((cw, ch, ui), s) = (t.on(), t.s.clone());
                t.view.placing = false;
                let (r, m) = if style == "Overlay" { (view::see_through_area(cw, ch), 0.0) } else { (t.view.mini_panel(&s, style, cw, ch, ui), view::LABELS_ROUND * ui) };
                let (x0, y0) = ((r.0 - m).max(0.0).floor(), (r.1 - m).max(0.0).floor());
                let (x1, y1) = ((r.0 + r.2 + m).min(cw).ceil(), (r.1 + r.3 + m).min(ch).ceil());
                let l = t.view.db.by_number(53).unwrap().clone();
                let f = OverlayFrame { client: (0, 0, on.0, on.1), visible: true, mini: true, layout: Some(l.number), player: Some((l.image_size[0] as f64 / 2.0, l.image_size[1] as f64 / 2.0)), player_fresh: true, heading: Some(35.0), ..Default::default() };
                let mut draw = |at: P2, w: f64, h: f64| {
                    t.view.offset = at;
                    t.view.forget_shown();
                    let mut cv = Canvas::new(w as u32, h as u32).unwrap();
                    t.view.render(&mut cv, &s, &f, None, None, None);
                    cv.finish()
                };
                let (small, whole) = (draw((x0, y0), x1 - x0, y1 - y0), draw((0.0, 0.0), cw, ch));
                shows_it_all(&small, &whole, (x0 as usize, y0 as usize), &format!("{on:?} {style} in play, a window at {x0} {y0}"));
                if style == "Compass" {
                    // (the strip itself is there, between the marks)
                    let dark = small.pixels().iter().filter(|p| p.alpha() > 150 && p.red() < 60).count();
                    assert!(dark as f64 > r.2 * r.3 * 0.4, "{on:?}: {dark} dark pixels of a strip of {} x {}", r.2, r.3);
                }
            }
        }
    }
}

/// Kept, written to the settings' file and read again, as after a restart: the map is where it was pulled, as large, and
/// aLogs' page finds its size in the file.
#[test]
fn a_pulled_map_is_there_after_a_restart() {
    let (_file, dir) = own_folder();
    for on in PICTURES {
        for style in STYLES {
            for c in CORNERS {
                for s in [Settings::default(), Settings { mini_map_x: Some(0.6), mini_map_y: Some(0.7), ..Default::default() }] {
                    let mut t = Table::new(style, on, s);
                    let ui = t.on().2;
                    let (at, stays) = (t.corner(c), t.corner((!c.0, !c.1)));
                    let (sx, sy) = (if c.0 { 1.0 } else { -1.0 }, if c.1 { 1.0 } else { -1.0 });
                    t.mouse(&[(Mouse::Down, at), (Mouse::Move, (at.0 + 41.0 * ui * sx, at.1 + 41.0 * ui * sy)), (Mouse::Up, at)]);
                    let r = t.map();
                    t.s.save();
                    let read = Settings::load();
                    let again = Table::new(style, on, read.clone());
                    assert_eq!(again.map(), r, "{on:?} {style} {c:?}");
                    assert!(apart(again.corner((!c.0, !c.1)), stays) < 0.01 && read.mini_map_exact);
                    let file: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap();
                    assert_eq!(file["MiniMapSize"].as_f64(), Some(t.s.mini_map_size));
                    assert!(t.s.mini_map_size > 300.0 && file["MiniMapX"].is_f64() && file["MiniMapY"].is_f64());
                }
            }
        }
    }
    // a file from before there was a pull: the map is where it was, moved to a near edge as ever
    std::fs::write(dir.join("settings.json"), r#"{"Version":5,"MiniMapX":0.91,"MiniMapY":0.5,"MiniMapSize":300}"#).unwrap();
    let old = Table::new("Corner", (1920, 1080), Settings::load());
    assert!(!old.s.mini_map_exact);
    assert_eq!(old.map().0 + old.map().2, 1908.0);
    std::fs::remove_dir_all(&dir).ok();
}

/// By hand, with OVERLAY_SHOTS=<folder>: placing in each style at 1080p and 4K, on a plain ground instead of the game.
#[test]
fn pictures() {
    let _turn = LANG.lock().unwrap_or_else(|e| e.into_inner());
    let Some(dir) = std::env::var_os("OVERLAY_SHOTS").map(PathBuf::from) else { return };
    std::fs::create_dir_all(&dir).unwrap();
    for (on, name) in [((1920, 1080), "1080p"), ((3840, 2160), "4K")] {
        for style in STYLES {
            let mut t = Table::new(style, on, Settings { mini_map_x: Some(0.5), mini_map_y: Some(0.42), ..Default::default() });
            // (pulled, as a player would)
            let (at, ui) = (t.corner((true, true)), t.on().2);
            t.mouse(&[(Mouse::Down, at), (Mouse::Move, (at.0 + 60.0 * ui, at.1 + 60.0 * ui)), (Mouse::Up, at)]);
            let mut pix = t.draw();
            let (w, h) = (on.0 as usize, on.1 as usize);
            for (i, p) in pix.data_mut().chunks_exact_mut(4).enumerate() {
                let (x, y) = ((i % w) as f64 / w as f64, (i / w) as f64 / h as f64);
                let ground = [70.0 + 60.0 * y + 20.0 * x, 96.0 + 40.0 * (1.0 - y), 84.0 + 50.0 * x];
                let rest = 1.0 - f64::from(p[3]) / 255.0;
                p.iter_mut().zip(ground).for_each(|(v, g)| *v = (f64::from(*v) + g * rest).round().min(255.0) as u8);
                p[3] = 255;
            }
            pix.save_png(dir.join(format!("placing-{style}-{name}.png"))).unwrap();
        }
    }
}

/// By hand (`cargo test --release --test placing what_a_step_costs -- --ignored --nocapture`): what one step of a pull at
/// 4K costs, drawn and put on screen (off screen: nothing shows), in a window over the map and the buttons alone and in
/// one over all of the game's picture, as it was until 1.0.29. This thread's processor time, and by the clock.
#[cfg(windows)]
#[test]
#[ignore]
fn what_a_step_costs() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> isize;
        fn QueryThreadCycleTime(thread: isize, cycles: *mut u64) -> i32;
    }
    let cycles = || {
        let mut c = 0u64;
        unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut c) };
        c
    };
    alogs_capture::win::real_pixels(); // as the helper does at its start: a window's pixels are the screen's
    let Some(win) = alogs_capture::layered::Layered::new() else { return };
    let (t, c) = (Instant::now(), unsafe { core::arch::x86_64::_rdtsc() });
    std::thread::sleep(Duration::from_millis(250));
    let rate = (unsafe { core::arch::x86_64::_rdtsc() } - c) as f64 / (t.elapsed().as_secs_f64() * 1000.0);
    let on = (3840, 2160);
    for style in STYLES {
        for size in [300.0, 660.0] {
            let mut t = Table::new(style, on, Settings { mini_map_size: size, mini_map_x: Some(0.5), mini_map_y: Some(0.42), ..Default::default() });
            let at = t.corner((true, true));
            t.mouse(&[(Mouse::Down, at)]);
            for (whole, what) in [(false, "the map and the buttons"), (true, "all of the game's picture")] {
                let (mut draw, mut show, mut clock, mut most) = (vec![], vec![], vec![], (0u32, 0u32));
                for k in 0..if whole { 8 } else { 40 } {
                    // (the mouse 3 pixels further at each look, there and back)
                    let far = 3.0 * f64::from(if k % 40 < 20 { k % 40 } else { 40 - k % 40 });
                    let (from, a) = (Instant::now(), cycles());
                    t.mouse(&[(Mouse::Move, (at.0 + far, at.1 + far))]);
                    let part = if whole { (0.0, 0.0, 3840.0, 2160.0) } else { t.view.placing_part(&t.s) };
                    t.view.offset = (part.0, part.1);
                    let mut cv = Canvas::new(part.2 as u32, part.3 as u32).unwrap();
                    t.view.render(&mut cv, &t.s, &OverlayFrame { client: t.view.placement_client, ..Default::default() }, None, None, None);
                    let (pix, drawn) = cv.finish_part();
                    let b = cycles();
                    win.show_premultiplied(pix.data(), part.2 as i32, part.3 as i32, -32000, -32000);
                    Canvas::done_with_part(pix, drawn);
                    let e = cycles();
                    draw.push((b - a) as f64 / rate);
                    show.push((e - b) as f64 / rate);
                    clock.push(from.elapsed().as_secs_f64() * 1000.0);
                    most = (most.0.max(part.2 as u32), most.1.max(part.3 as u32));
                }
                let mid = |v: &mut Vec<f64>| {
                    v.sort_by(f64::total_cmp);
                    v[v.len() / 2]
                };
                println!("  {style} {size}, a window over {what} ({} x {}): {:.1} ms drawing, {:.1} ms showing; {:.1} ms by the clock", most.0, most.1, mid(&mut draw), mid(&mut show), mid(&mut clock));
            }
        }
    }
    win.park();
}
