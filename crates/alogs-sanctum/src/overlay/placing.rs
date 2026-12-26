//! Placing the on-screen map: the mouse moves it, pulls it larger and smaller by a corner of its frame as it would a
//! window, and resizes it with the wheel; Done, Enter, a right click or leaving it alone keep it so, Cancel and Esc put
//! it back. What the mouse and the keys come to is worked out here, from the settings and from where the view draws the
//! map and the buttons, so that all of it can be tried without a window; window.rs hands them over and shows the map.

use super::view::{self, OverlayView, R};
use crate::settings::Settings;
use crate::vision::P2;
use alogs_capture::layered::Mouse;
use std::time::{Duration, Instant};

/// Placing the on-screen map with nothing touched for this long is saved and ended.
pub const IDLE: Duration = Duration::from_secs(60);

/// How small and how large the map can be made (its size in the settings: pixels at 1080p).
pub const SMALLEST: f64 = 160.0;
pub const LARGEST: f64 = 720.0;

/// What one notch of the wheel is.
const NOTCH: f64 = 20.0;

pub fn contains(r: R, p: P2) -> bool {
    p.0 >= r.0 && p.0 <= r.0 + r.2 && p.1 >= r.1 && p.1 <= r.1 + r.3
}

/// Where the map is and how large, as the settings keep it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    x: Option<f64>,
    y: Option<f64>,
    size: f64,
    exact: bool,
}

impl Place {
    pub fn of(s: &Settings) -> Place {
        Place { x: s.mini_map_x, y: s.mini_map_y, size: s.mini_map_size, exact: s.mini_map_exact }
    }

    /// Into the settings: whether that changed anything.
    pub fn put(self, s: &mut Settings) -> bool {
        let new = self != Place::of(s);
        (s.mini_map_x, s.mini_map_y, s.mini_map_size, s.mini_map_exact) = (self.x, self.y, self.size, self.exact);
        new
    }

    /// The settings keep the map's middle, as shares of the game's picture (`on`).
    fn at(r: R, size: f64, exact: bool, on: P2) -> Place {
        Place { x: Some((r.0 + r.2 / 2.0) / on.0), y: Some((r.1 + r.3 / 2.0) / on.1), size, exact }
    }
}

/// What the mouse has hold of.
#[derive(Clone, Copy, Debug)]
struct Held {
    /// The corner of the map's frame (whether it is a right one, and a lower one), or None: the map, to move it.
    corner: Option<(bool, bool)>,
    /// Where the mouse took hold; the map as it was then, on the game's picture and in the settings.
    from: P2,
    map: R,
    was: Place,
    /// Whether the button was seen down since (`Did::button`).
    seen: bool,
}

impl Held {
    /// The map with the mouse at `p`. `size`: the settings' own now.
    fn with(&self, p: P2, size: f64, view: &OverlayView, strip: bool) -> Place {
        let (cw, ch, ui) = view.placed_on();
        let (dx, dy) = (p.0 - self.from.0, p.1 - self.from.1);
        let r = self.map;
        let Some((right, under)) = self.corner else {
            // (where it was taken: as it was, not snapped to an edge that is near)
            return if (dx, dy) == (0.0, 0.0) { self.was } else { Place::at(view::fit((r.0 + dx, r.1 + dy, r.2, r.3), cw, ch, ui), size, false, (cw, ch)) };
        };
        // As with a window the corner across from the one held stays where it is, and the map is as large as the mouse is
        // far from there along the line between the two: what counts is how far it is from where it took hold, so nothing
        // jumps when it does. The compass only gets wider, by how far the mouse is sideways. In whole pixels.
        let (across, down) = (if right { dx } else { -dx }, if under { dy } else { -dy });
        let far = if strip { across } else { (across + down) / 2.0 }.round();
        if far == 0.0 {
            return self.was;
        }
        let stays = (if right { r.0 } else { r.0 + r.2 }, if under { r.1 } else { r.1 + r.3 });
        // (no further than the smallest and the largest there are, nor than there is room: past that the corner that
        // stays would have to give way. A map that is outside of them already is not forced in)
        let one = if strip { view::STRIP * ui } else { ui };
        let room = view::room(stays, right, under, strip.then_some(r.3), cw, ch, ui).max(r.2);
        let w = (r.2 + far).clamp((SMALLEST * one).min(r.2), (LARGEST * one).max(r.2)).min(room);
        let h = if strip { r.3 } else { w };
        Place::at((if right { stays.0 } else { stays.0 - w }, if under { stays.1 } else { stays.1 - h }, w, h), w / one, true, (cw, ch))
    }
}

/// What the mouse looks like: over a corner of the map's frame, and while it pulls one, as over a window's.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Pointer {
    #[default]
    Plain,
    /// The upper left and the lower right corner.
    Falls,
    /// The other two.
    Rises,
}

/// The corner of the map's frame that is under the mouse: whether it is a right one, and a lower one.
pub fn corner_at(map: R, p: P2, ui: f64) -> Option<(bool, bool)> {
    let near = view::corner_reach(map, ui);
    let on = |v: f64, low: f64, high: f64| if (v - high).abs() <= near { Some(true) } else { ((v - low).abs() <= near).then_some(false) };
    Some((on(p.0, map.0, map.0 + map.2)?, on(p.1, map.1, map.1 + map.3)?))
}

/// What there is to see of the keys and the mouse at one look of the main loop.
#[derive(Debug, Default)]
pub struct Did {
    /// Held down now.
    pub enter: bool,
    pub esc: bool,
    /// What the mouse did on the window since the last look, in that order, and where on the game's picture.
    pub mouse: Vec<(Mouse, P2)>,
    /// Whether a button of the mouse is down now. While a game that runs as administrator is in front, Windows says of
    /// each that it is up (no program with fewer rights is told), and what the mouse did is all there is.
    pub button: bool,
}

/// How placing ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum End {
    Kept,
    /// Nothing was touched for `IDLE`: kept as it is.
    LeftAlone,
    Cancelled,
}

/// The on-screen map being placed.
pub struct Placing {
    /// The place before, for Cancel.
    old: Place,
    /// The settings as the last look left them: what is different at the next one was changed on aLogs' page.
    left: Settings,
    held: Option<Held>,
    /// The mouse's button was up at the last look though the map is still held (`let_go`).
    let_go: bool,
    enter_was_down: bool,
    esc_was_down: bool,
    /// The last drag, wheel or click on the panel: placing left alone ends by itself (IDLE), since the map isn't shown
    /// while placing (a player report, 8 Dec 2026: placing opened from the app and never finished kept the map hidden
    /// through the next run).
    last_input: Instant,
}

impl Placing {
    /// `enter`, `esc`: held down as it begins (that is no answer yet).
    pub fn new(s: &Settings, enter: bool, esc: bool) -> Placing {
        Placing { old: Place::of(s), left: s.clone(), held: None, let_go: false, enter_was_down: enter, esc_was_down: esc, last_input: Instant::now() }
    }

    /// The mouse has hold of the map, or of a corner of it.
    pub fn holds(&self) -> bool {
        self.held.is_some()
    }

    /// The mouse has hold of nothing any more (the game's window went elsewhere under it).
    pub fn drop_it(&mut self) {
        self.held = None;
    }

    /// Cancelled: the settings as they were before.
    pub fn back(&self, s: &mut Settings) {
        self.old.put(s);
    }

    /// What the mouse looks like at `p` of the game's picture.
    pub fn pointer(&self, p: P2, view: &OverlayView, s: &Settings) -> Pointer {
        let corner = match &self.held {
            Some(h) => h.corner,
            None => corner_at(view.placed_panel(s), p, view.placed_on().2),
        };
        corner.map_or(Pointer::Plain, |(right, under)| if right == under { Pointer::Falls } else { Pointer::Rises })
    }

    /// One look at the keys and the mouse: whether the map is another now (its place or its size, in `s`, or an option
    /// changed on aLogs' page), and whether that was all.
    pub fn look(&mut self, did: &Did, now: Instant, view: &OverlayView, s: &mut Settings) -> (bool, Option<End>) {
        // aLogs' page changed an option meanwhile (hosted.rs): the map is drawn anew, for the mouse takes hold of it where the
        // settings have it, and that is to be where it is seen (no frame of the game need come, with the page in front). A
        // size set there is not Cancel's to undo, a place picked there ("Top center") is where the map goes, and a map that
        // has another shape by now is let go of.
        let mut new = *s != self.left;
        if s.mini_map_size != self.left.mini_map_size {
            self.old.size = s.mini_map_size;
        }
        let picked = s.mini_map_corner != self.left.mini_map_corner;
        if picked {
            Place { x: None, y: None, exact: false, ..Place::of(s) }.put(s);
        }
        if picked || view::placed_style(s) != view::placed_style(&self.left) {
            self.held = None;
        }
        let (enter, esc) = (did.enter && !self.enter_was_down, did.esc && !self.esc_was_down);
        (self.enter_was_down, self.esc_was_down) = (did.enter, did.esc);
        if enter {
            return (false, Some(End::Kept));
        }
        if esc {
            return (false, Some(End::Cancelled));
        }
        if !did.mouse.is_empty() {
            self.last_input = now;
        } else if !self.held.is_some_and(|h| h.seen) && now.saturating_duration_since(self.last_input) >= IDLE {
            return (false, Some(End::LeftAlone));
        }
        for &(kind, p) in &did.mouse {
            let (changed, end) = self.mouse(kind, p, view, s);
            new |= changed;
            if end.is_some() {
                return (new, end);
            }
        }
        // (the button was let go where the window was not told of it, in front of another program say: the map is not to
        // hang on the mouse. At the second look only: what is told may be on its way at the first. And only a button that
        // was seen down can be seen up)
        if let Some(h) = &mut self.held {
            h.seen |= did.button;
        }
        let gone = self.held.is_some_and(|h| h.seen) && !did.button;
        if gone && self.let_go {
            self.held = None;
        }
        self.let_go = gone && !self.let_go;
        if new {
            self.left = s.clone();
        }
        (new, None)
    }

    fn mouse(&mut self, kind: Mouse, p: P2, view: &OverlayView, s: &mut Settings) -> (bool, Option<End>) {
        let strip = view::placed_style(s) == "Compass";
        match kind {
            // (a press soon after another comes as a double click)
            Mouse::Down | Mouse::Double => {
                self.held = None;
                if contains(view.done_button, p) {
                    return (false, Some(End::Kept));
                }
                if contains(view.cancel_button, p) {
                    return (false, Some(End::Cancelled));
                }
                if contains(view.reset_button, p) {
                    return (Place { x: None, y: None, size: Settings::default().mini_map_size, exact: false }.put(s), None);
                }
                self.held = Self::take(p, view, s);
                (false, None)
            }
            Mouse::Move => (self.held.is_some_and(|h| h.with(p, s.mini_map_size, view, strip).put(s)), None),
            Mouse::Up => {
                self.held = None;
                (false, None)
            }
            // (not while a corner is pulled: the mouse says how large it is)
            Mouse::WheelUp | Mouse::WheelDown if self.held.is_none_or(|h| h.corner.is_none()) => {
                // resize around the panel's centre (the stored position is the centre)
                let ((cw, ch, _), was) = (view.placed_on(), Place::of(s));
                let to = if was.x.is_none() { Place::at(view.placed_panel(s), was.size, was.exact, (cw, ch)) } else { was };
                let step = if kind == Mouse::WheelUp { NOTCH } else { -NOTCH };
                let new = Place { size: (was.size + step).clamp(SMALLEST, LARGEST), ..to }.put(s);
                // (being moved, it goes on from where it is now)
                self.held = self.held.map(|h| Held { from: p, map: view.placed_panel(s), was: Place::of(s), ..h });
                (new, None)
            }
            Mouse::WheelUp | Mouse::WheelDown => (false, None),
            Mouse::Right => (false, Some(End::Kept)),
        }
    }

    /// What the mouse takes hold of at `p`.
    fn take(p: P2, view: &OverlayView, s: &Settings) -> Option<Held> {
        let (map, ui) = (view.placed_panel(s), view.placed_on().2);
        let (corner, out) = (corner_at(map, p, ui), view::around(ui));
        let on = corner.is_some() || contains((map.0 - out, map.1 - out, map.2 + 2.0 * out, map.3 + 2.0 * out), p);
        on.then(|| Held { corner, from: p, map, was: Place::of(s), seen: false })
    }
}
