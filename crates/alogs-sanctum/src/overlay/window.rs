//! The overlay's window: a click-through, top-most layered window that covers only the map panel when it can (a
//! whole-screen transparent window costs a full copy per redraw), glides the on-screen map between fixes and turns
//! the arrow and cone at display rate, steps out of screen captures when it must, and lets the player put the
//! on-screen map where they want it, as large as they want it (placing.rs). Port of `OverlayWindow` and OverlayView's
//! Animate (Dev switches off). Runs on the thread that calls `tick` (it pumps the window's messages).

use super::canvas::Canvas;
use super::pane::Pane;
use super::placing::{Did, End, IDLE, Placing, Pointer};
use super::view::{self, OverlayView};
use crate::capture::magnifier;
use crate::engine::OverlayFrame;
use crate::engine::heading::HeadingOut;
use crate::layout_db::LayoutDb;
use crate::settings::Settings;
use crate::vision::{self, P2};
use crate::{own_overlays, shared_capture};
use alogs_capture::layered::{self, Mouse};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

type Rect = (i32, i32, i32, i32);

/// One display-rate step of an angle toward its target (the short way round); true when it moved enough to redraw.
fn turn(shown: &mut Option<f64>, target: Option<f64>, a: f64) -> bool {
    let Some(t) = target else {
        let had = shown.is_some();
        *shown = None;
        return had;
    };
    let Some(cur) = *shown else {
        *shown = Some(t);
        return true;
    };
    let d = ((t - cur) % 360.0 + 540.0) % 360.0 - 180.0;
    if d.abs() < 0.3 {
        return false;
    }
    *shown = Some((cur + d * a + 360.0) % 360.0);
    true
}

#[cfg(windows)]
fn primary_screen() -> Rect {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
    unsafe { (0, 0, GetSystemMetrics(SM_CXSCREEN).max(1), GetSystemMetrics(SM_CYSCREEN).max(1)) }
}

#[cfg(not(windows))]
fn primary_screen() -> Rect {
    (0, 0, 1920, 1080)
}

/// The map is drawn at most 30 times a second: 33 ms steps (up to 60 a second while you moved or turned, until
/// 7 Dec 2026). The main loop looks every 16 ms, so a drawing at least 25 ms after the last one began is every
/// second look; 33 here would be every third on a PC whose sleeps end a little early (31 ms for two looks).
const REDRAW_GAP_MS: u64 = 25;

/// Whether a changed map is drawn at this look. `placing`: the player is dragging it into place (every look, as
/// before); `visible`: it shows (a hide is drawn at once); `since_last`: since the last drawing began.
fn redraw_now(placing: bool, visible: bool, since_last: Duration) -> bool {
    placing || !visible || since_last >= Duration::from_millis(REDRAW_GAP_MS)
}

/// The mouse's place on the screen, and whether one of its buttons is down now (whichever is the main one).
#[cfg(windows)]
fn mouse_now() -> ((i32, i32), bool) {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut p = POINT { x: i32::MIN / 2, y: i32::MIN / 2 };
    unsafe { GetCursorPos(&mut p) };
    ((p.x, p.y), crate::input::key_held(0x01) || crate::input::key_held(0x02))
}

/// The mouse is the window's until its button is let go, wherever it goes.
#[cfg(windows)]
fn keep_the_mouse(hwnd: usize) {
    unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::SetCapture(hwnd as _) };
}

/// What the mouse looks like on the window. The window's procedure is aLogs' own (alogs-capture), and leaves that to
/// Windows, which takes the pointer of the window's class at every move of the mouse: so the class gets another. Set
/// from here at every move instead, the two would take turns. (`now`: also at once, while the mouse stands still or is
/// held.)
#[cfg(windows)]
fn set_pointer(hwnd: usize, looks: Pointer, now: bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let id = match looks {
        Pointer::Plain => IDC_ARROW,
        Pointer::Falls => IDC_SIZENWSE,
        Pointer::Rises => IDC_SIZENESW,
    };
    unsafe {
        let c = LoadCursorW(std::ptr::null_mut(), id);
        if !c.is_null() {
            SetClassLongPtrW(hwnd as _, GCLP_HCURSOR, c as isize);
            if now {
                SetCursor(c);
            }
        }
    }
}

#[cfg(not(windows))]
fn mouse_now() -> ((i32, i32), bool) {
    ((0, 0), false)
}

#[cfg(not(windows))]
fn keep_the_mouse(_: usize) {}

#[cfg(not(windows))]
fn set_pointer(_: usize, _: Pointer, _: bool) {}

pub struct OverlayWindow {
    win: Pane,
    pub view: OverlayView,
    settings: Arc<RwLock<Settings>>,
    live: Option<OverlayFrame>,
    /// Where the window is (screen px), and what it last drew there.
    want: Rect,
    /// The game's picture on the screen, as of the last frame.
    client: Rect,
    dirty: bool,
    hidden_drawn: bool,
    parked: bool,
    /// Where the window was when the picture now on screen was sent.
    drawn_for: Option<Rect>,
    force_exclude: bool,
    over_game: bool,
    shown: bool,
    placement: Option<Placing>,
    pointer: Pointer,
    // the glide and the turning
    shown_at: Option<P2>,
    shown_layout: Option<i64>,
    shown_heading: Option<f64>,
    shown_camera: Option<f64>,
    last_tick: Instant,
    last_redraw: Instant,
    hidden_since: Option<Instant>,
    /// Called when placement ends (saved or cancelled).
    pub on_placement_ended: Option<Box<dyn Fn() + Send>>,
}

impl OverlayWindow {
    pub fn new(db: Arc<LayoutDb>, settings: Arc<RwLock<Settings>>) -> Option<OverlayWindow> {
        let win = Pane::new("map")?;
        let mut w = OverlayWindow {
            win,
            view: OverlayView::new(db),
            settings,
            live: None,
            want: (0, 0, 0, 0),
            client: (0, 0, 0, 0),
            dirty: false,
            hidden_drawn: true,
            parked: true,
            drawn_for: None,
            force_exclude: false,
            over_game: false,
            shown: false,
            placement: None,
            pointer: Pointer::Plain,
            shown_at: None,
            shown_layout: None,
            shown_heading: None,
            shown_camera: None,
            last_tick: Instant::now(),
            last_redraw: Instant::now(),
            hidden_since: None,
            on_placement_ended: None,
        };
        w.apply_capture_mode(false);
        Some(w)
    }

    pub fn hwnd(&self) -> usize {
        self.win.layered.hwnd
    }

    pub fn is_placing(&self) -> bool {
        self.placement.is_some()
    }

    /// In screenshots and recordings unless the player hid overlays from them; its spot is shared so the meter and
    /// the app cover it, and where it is over what we read we read under it (magnifier). Only where the magnifier
    /// gives nothing does a map over what's read stay out of screen captures. Every overlay steps out while the
    /// meter takes a proof; and a map over the game's pickups does while the plug-in Pickup Feed reads those in copies
    /// of the screen.
    pub fn apply_capture_mode(&mut self, screen_fallback: bool) {
        self.force_exclude |= screen_fallback;
        let s = self.settings.read().unwrap();
        let screen_copy = self.force_exclude || (shared_capture::in_use() && shared_capture::screen_copy());
        let exclude = !s.recordable_overlay
            || shared_capture::clean_now()
            || (screen_copy && self.shown && own_overlays::over_pickups(self.want, self.client) && own_overlays::pickup_feed_runs())
            || (magnifier::failed() && (self.force_exclude || s.mini_map_corner == "OverGame" || (self.over_game && screen_copy)));
        drop(s);
        if self.win.keep_out(exclude) {
            // (the picture goes to the other window: drawn anew at the next look, whether or not it changed)
            (self.drawn_for, self.dirty) = (None, true);
        }
    }

    /// A new frame from the engine.
    pub fn apply(&mut self, f: OverlayFrame) {
        self.live = Some(f.clone());
        if let Some(p) = self.placement.as_mut() {
            // stay over the game while the player places it; follow it if it shows up or moves meanwhile
            if f.visible && f.client.2 > 0 && f.client != self.view.placement_client {
                self.view.placement_client = f.client;
                p.drop_it();
            }
            self.dirty = true;
            return;
        }
        // A panel-style map only needs a window around the panel.
        let s = self.settings.read().unwrap().clone();
        let mut want = f.client;
        let mut offset = (0.0, 0.0);
        if f.visible
            && f.mini
            && f.client.2 > 0
            && let Some(l) = f.layout.and_then(|n| self.view.db.by_number(n).cloned())
        {
            let st = self.view.mini_style(&s, &f, &l);
            if ["Corner", "Disc", "Radar", "Compass", "Big", "Overlay"].contains(&st.as_str()) {
                let (cw, ch) = (f64::from(f.client.2), f64::from(f.client.3));
                let ui = vision::ui_scale(f.client.2 as usize, f.client.3 as usize);
                let mut m = view::LABELS_ROUND * ui;
                let r = match st.as_str() {
                    "Big" => {
                        m = 24.0 * ui;
                        view::big_panel(&s, cw, ch, ui)
                    }
                    "Overlay" => {
                        m = 0.0;
                        view::see_through_area(cw, ch)
                    }
                    _ => self.view.mini_panel(&s, &st, cw, ch, ui),
                };
                let (x0, y0) = ((r.0 - m).max(0.0), (r.1 - m).max(0.0));
                let (x1, y1) = ((r.0 + r.2 + m).min(cw), (r.1 + r.3 + m).min(ch));
                if x1 > x0 && y1 > y0 {
                    want = (f.client.0 + x0 as i32, f.client.1 + y0 as i32, (x1 - x0).ceil() as i32, (y1 - y0).ceil() as i32);
                    offset = (f64::from(x0 as i32), f64::from(y0 as i32));
                }
            }
        }
        self.view.offset = offset;
        self.over_game = f.visible && want == f.client;
        self.shown = f.visible && want.2 > 0;
        self.client = f.client;
        own_overlays::set("map", if self.shown { Some(want) } else { None });
        self.want = want;
        self.apply_capture_mode(false);
        // hidden now and already drawn hidden: nothing to redraw
        if !f.visible && self.hidden_drawn {
            return;
        }
        self.hidden_drawn = !f.visible;
        self.dirty = true;
    }

    /// One look of the main loop (every 16 ms): the glide and turns, input while placing, a redraw when anything
    /// changed (a moving map at most 30 times a second, redraw_now), messages.
    pub fn tick(&mut self, heading: HeadingOut) {
        layered::pump();
        if self.placement.is_some() {
            self.placement_input();
        }
        self.animate(heading);
        if self.dirty && redraw_now(self.placement.is_some(), self.live.as_ref().is_some_and(|f| f.visible), self.last_redraw.elapsed()) {
            self.dirty = false;
            self.redraw();
        }
        // the map still hidden 90 s on: let go of its pictures (decoded again when next shown)
        if self.hidden_since.is_some_and(|t| t.elapsed() > Duration::from_secs(90)) {
            self.view.free();
            self.hidden_since = None;
        }
    }

    fn animate(&mut self, heading: HeadingOut) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f64().min(0.1);
        self.last_tick = now;
        let Some(fr) = self.live.clone().filter(|f| f.mini && f.visible && self.placement.is_none()) else {
            self.shown_at = None;
            self.shown_heading = None;
            self.shown_camera = None;
            return;
        };
        let Some(fix) = fr.player else {
            self.shown_at = None;
            return;
        };
        // a different map's coordinates aren't a walk: start from the new spot
        if fr.layout != self.shown_layout {
            self.shown_layout = fr.layout;
            self.shown_at = None;
        }
        self.view.egg = heading.egg_now();
        let live = heading.stamp.is_some_and(|t| t.elapsed() < Duration::from_millis(1500));
        // ~15 ms: readings come 30 a second already smoothed, this only bridges display frames
        let ta = 1.0 - (-dt / 0.015).exp();
        let mut moved = turn(&mut self.shown_heading, if live { heading.current_heading() } else { fr.heading }, ta);
        moved |= turn(&mut self.shown_camera, if live { heading.current_camera() } else { fr.camera }, ta);
        // keep moving along the current velocity between fixes (up to 0.15 s ahead)
        let mut target = fix;
        if let (Some(v), Some(stamp)) = (fr.velocity, fr.stamp) {
            let ahead = now.saturating_duration_since(stamp).as_secs_f64().clamp(0.0, 0.15);
            target = (fix.0 + v.0 * ahead, fix.1 + v.1 * ahead);
        }
        match self.shown_at {
            Some(cur) if (cur.0 - target.0).abs() + (cur.1 - target.1).abs() <= 300.0 => {
                if (cur.0 - target.0).abs() + (cur.1 - target.1).abs() >= 0.3 {
                    // ~35 ms: smooths ticks and small corrections; the tracker already filters
                    let a = 1.0 - (-dt / 0.035).exp();
                    self.shown_at = Some((cur.0 + (target.0 - cur.0) * a, cur.1 + (target.1 - cur.1) * a));
                    moved = true;
                }
            }
            _ => {
                self.shown_at = Some(target); // first fix or a confirmed teleport: snap
                moved = true;
            }
        }
        if moved {
            self.dirty = true;
        }
    }

    fn redraw(&mut self) {
        let Some(f) = self.live.clone() else { return };
        let s = self.settings.read().unwrap().clone();
        let placing = self.placement.is_some();
        if !f.visible && !placing {
            if !self.parked {
                self.win.park();
                self.parked = true;
            }
            if self.hidden_since.is_none() {
                self.hidden_since = Some(Instant::now());
            }
            return;
        }
        self.hidden_since = None;
        if placing {
            // Only the map and the buttons, wherever they are now: at 4K putting a window over all of the game's picture on
            // screen took 17 ms at every step of the mouse, and one over these takes 2 to 6.
            let (c, part) = (self.view.placement_client, self.view.placing_part(&s));
            self.view.offset = (part.0, part.1);
            self.want = (c.0 + part.0 as i32, c.1 + part.1 as i32, part.2 as i32, part.3 as i32);
        }
        let want = self.want;
        if want.2 <= 0 || want.3 <= 0 {
            return;
        }
        let began = Instant::now();
        self.last_redraw = began;
        // (the picture on screen is this view's last drawing only while the window is up and where it was)
        if self.parked || self.drawn_for != Some(want) {
            self.view.forget_shown();
        }
        let Some(mut cv) = Canvas::new(want.2 as u32, want.3 as u32) else { return };
        self.view.render(&mut cv, &s, &f, self.shown_at, self.shown_heading, self.shown_camera);
        let (pix, drawn) = cv.finish_part();
        // the very picture that is on screen already (the map has not moved a pixel, nothing has turned): left there
        if !self.view.unchanged {
            self.win.show(pix.data(), drawn, want);
            self.drawn_for = Some(want);
            self.parked = false;
            // for the perf line: how many times the map was drawn, and how long one drawing took
            crate::engine::REDRAW_PERF.lock().unwrap().add(began.elapsed());
        }
        Canvas::done_with_part(pix, drawn);
    }

    // ---- Placement: the player drags the on-screen map where they want it, and pulls it larger or smaller (placing.rs).
    // The window takes the mouse only where it draws something; it never takes keyboard focus (Enter / Esc are read
    // with GetAsyncKeyState).

    pub fn begin_placement(&mut self) {
        if self.placement.is_some() {
            return;
        }
        // over the game when it's up, else over the primary screen (a sample map)
        let area = self.live.as_ref().filter(|f| f.visible && f.client.2 > 0).map_or_else(primary_screen, |f| f.client);
        self.view.placement_client = area;
        // (what the mouse still did as placing last ended is not for this time)
        layered::take_events();
        self.win.take_mouse(true);
        self.view.placing = true;
        self.placement = Some(Placing::new(&self.settings.read().unwrap(), crate::input::key_held(0x0D), crate::input::key_held(0x1B)));
        if self.live.is_none() {
            self.live = Some(OverlayFrame { client: area, ..Default::default() });
        }
        self.dirty = true;
        crate::log::write("mini map placement started");
    }

    pub fn end_placement(&mut self, keep: bool) {
        let Some(p) = self.placement.take() else { return };
        {
            let mut s = self.settings.write().unwrap();
            if keep {
                s.save();
            } else {
                p.back(&mut s);
            }
            let at = match (s.mini_map_x, s.mini_map_y) {
                (Some(x), Some(y)) => format!("{x:.3},{y:.3}"),
                _ => "default".into(),
            };
            crate::log::write(&format!("mini map placement {}: {at} size {:.0}", if keep { "saved" } else { "cancelled" }, s.mini_map_size));
        }
        self.view.placing = false;
        self.point(Pointer::Plain);
        self.win.take_mouse(false);
        self.hidden_drawn = false;
        if let Some(l) = self.live.clone() {
            self.apply(l);
        }
        self.dirty = true;
        if let Some(cb) = &self.on_placement_ended {
            cb();
        }
    }

    fn placement_input(&mut self) {
        let Some(pl) = self.placement.as_mut() else { return };
        let (hwnd, c) = (self.win.layered.hwnd, self.view.placement_client);
        let on = |x: i32, y: i32| (f64::from(x - c.0), f64::from(y - c.1));
        let (at, button) = mouse_now();
        let did = Did {
            enter: crate::input::key_held(0x0D),
            esc: crate::input::key_held(0x1B),
            mouse: layered::take_events().into_iter().filter(|e| e.0 == hwnd).map(|(_, kind, x, y)| (kind, on(x, y))).collect(),
            button,
        };
        let (new, end, looks) = {
            let mut s = self.settings.write().unwrap();
            let (new, end) = pl.look(&did, Instant::now(), &self.view, &mut s);
            (new, end, pl.pointer(on(at.0, at.1), &self.view, &s))
        };
        self.dirty |= new;
        // (the window keeps the mouse by itself when its button goes down, but not when that comes as a double click)
        if pl.holds() && did.mouse.iter().any(|e| e.0 == Mouse::Double) {
            keep_the_mouse(hwnd);
        }
        if end == Some(End::LeftAlone) {
            crate::log::write(&format!("mini map placement left untouched for {} s", IDLE.as_secs()));
        }
        match end {
            Some(end) => self.end_placement(end != End::Cancelled),
            None => self.point(looks),
        }
    }

    /// The mouse looks like this on the window from now on.
    fn point(&mut self, looks: Pointer) {
        if looks != self.pointer {
            self.pointer = looks;
            set_pointer(self.win.layered.hwnd, looks, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alogs_capture::layered::Layered;

    #[test]
    fn turning_takes_the_short_way() {
        let mut a = Some(350.0);
        assert!(turn(&mut a, Some(10.0), 0.5));
        assert!((a.unwrap() - 0.0).abs() < 1e-9);
        assert!(!turn(&mut a, Some(0.1), 0.5));
        assert!(turn(&mut a, None, 0.5) && a.is_none());
    }

    /// The window leaves what the mouse looks like to Windows at every move of it, and Windows takes what `set_pointer`
    /// gave the window's class. (The window is off the screen: the mouse itself is left alone.)
    #[cfg(windows)]
    #[test]
    fn the_mouse_looks_as_the_window_is_told() {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        let Some(win) = Layered::new() else { return };
        for (looks, id) in [(Pointer::Falls, IDC_SIZENWSE), (Pointer::Rises, IDC_SIZENESW), (Pointer::Plain, IDC_ARROW)] {
            let wanted = unsafe { LoadCursorW(std::ptr::null_mut(), id) };
            for now in [false, true] {
                unsafe { SetCursor(std::ptr::null_mut()) };
                set_pointer(win.hwnd, looks, now);
                if !now {
                    unsafe { SendMessageW(win.hwnd as _, WM_SETCURSOR, win.hwnd, (WM_MOUSEMOVE << 16 | HTCLIENT) as isize) };
                }
                assert!(!wanted.is_null() && unsafe { GetCursor() } == wanted, "{looks:?}, at once: {now}");
            }
        }
    }

    /// Ten seconds of the main loop with the map changing at every look (walking): how many drawings, and the
    /// shortest and longest time between two (ms). `look_tenths`: a look every so many tenths of a millisecond.
    fn drawings_in_10_s(look_tenths: u64, placing: bool) -> (u32, u64, u64) {
        let (mut n, mut last, mut shortest, mut longest) = (0u32, None::<u64>, u64::MAX, 0u64);
        let mut t = 0u64;
        while t < 100_000 {
            let since = last.map_or(Duration::from_secs(9), |l| Duration::from_micros((t - l) * 100));
            if redraw_now(placing, true, since) {
                if let Some(l) = last {
                    shortest = shortest.min((t - l) / 10);
                    longest = longest.max((t - l) / 10);
                }
                last = Some(t);
                n += 1;
            }
            t += look_tenths;
        }
        (n, shortest, longest)
    }

    #[test]
    fn a_moving_map_is_drawn_30_times_a_second() {
        // the loop's 16 ms, and what Windows makes of a 16 ms sleep on different PCs (15.6 to 17 ms): every second look
        for look in [156, 160, 165, 170] {
            let (n, shortest, longest) = drawings_in_10_s(look, false);
            assert!((294..=321).contains(&n), "a look every {} ms: {n} drawings in 10 s", look as f64 / 10.0);
            assert!(shortest >= 31 && longest <= 34, "a look every {} ms: {shortest}-{longest} ms apart", look as f64 / 10.0);
        }
        // dragging the map into place is drawn at every look, as before
        assert_eq!(drawings_in_10_s(160, true).0, 625);
        // a hide is never held back, nor the first drawing after a pause
        assert!(redraw_now(false, false, Duration::ZERO));
        assert!(!redraw_now(false, true, Duration::from_millis(16)));
        assert!(redraw_now(false, true, Duration::from_millis(32)));
    }

    /// By hand (a corner map at the top left of the screen for ten seconds; ALOGS_SANCTUM_ASSETS): the switch for
    /// screenshots and recordings takes the map out of copies of the screen and puts it back, while the player stands
    /// still and the map has nothing new to draw; and it is out of them again after a while hidden.
    #[test]
    #[ignore]
    fn the_map_leaves_copies_and_comes_back_by_hand() {
        let Ok(dir) = std::env::var("ALOGS_SANCTUM_ASSETS") else { return };
        let db = Arc::new(LayoutDb::load(std::path::Path::new(&dir)).unwrap());
        let me = db.by_number(71).unwrap().orange().map(|o| (o.img[0] + 60.0, o.img[1] + 40.0)).unwrap();
        let settings = Arc::new(RwLock::new(Settings { mini_map_mode: "Corner".into(), mini_map_x: Some(0.1), mini_map_y: Some(0.2), ..Default::default() }));
        let mut w = OverlayWindow::new(db, settings.clone()).unwrap();
        let frame = |visible| OverlayFrame { client: (0, 0, 1920, 1080), visible, layout: Some(71), player: Some(me), player_fresh: true, mini: true, heading: Some(40.0), ..Default::default() };
        let run = |w: &mut OverlayWindow, f: OverlayFrame| {
            for _ in 0..20 {
                w.apply(f.clone());
                w.tick(HeadingOut::default());
                std::thread::sleep(Duration::from_millis(16));
            }
        };
        run(&mut w, frame(false));
        run(&mut w, frame(true));
        let at = w.want;
        // how much of a copy of the screen is the map: against one taken right after without it (other things on the
        // screen may move: the least of three)
        let shows = |w: &mut OverlayWindow, back: OverlayFrame| {
            let share = |w: &mut OverlayWindow| {
                let with = crate::capture::grab_screen(at);
                w.win.park();
                w.parked = true;
                std::thread::sleep(Duration::from_millis(60));
                let bare = crate::capture::grab_screen(at);
                run(w, back.clone());
                with.data.iter().zip(&bare.data).filter(|(a, b)| a.abs_diff(**b) > 12).count() * 100 / with.data.len()
            };
            (0..3).map(|_| share(w)).min().unwrap()
        };
        for (recordable, visible) in [(true, true), (false, true), (true, true), (false, true), (false, false), (false, true), (true, true)] {
            settings.write().unwrap().recordable_overlay = recordable;
            run(&mut w, frame(visible));
            let share = shows(&mut w, frame(visible));
            println!("recordable {recordable}, shown {visible}: {share} %, kept out: {}", w.win.is_out());
            assert_eq!(share > 15, recordable && visible);
            assert_eq!(w.win.is_out(), !recordable);
        }
    }
}
