//! What the overlay draws: the full map lined up over the game's map (or a centred panel with a legend), and the
//! on-screen map while it's closed (corner, round, radar, compass, see-through, or the big map). Port of
//! `OverlayView` in OverlayWindow.cs (Dev switches off: no retained map, no chest sets, no boss rooms).

use super::canvas::{Canvas, Fill, Part, Pen, Rgba, Sparse, ellipse, line, polygon, rounded_rect};
use super::text;
use crate::cv::{self, Interp};
use crate::cv2::{self, Kernel};
use crate::detectors::{self, Anchor};
use crate::engine::OverlayFrame;
use crate::lang;
use crate::layout_db::{Layout, LayoutDb, Marker, Room};
use crate::settings::Settings;
use crate::vision::{self, P2};
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Arc;
use tiny_skia::Pixmap;


pub fn color(name: &str) -> Rgba {
    match name {
        "orange" => Rgba::rgb(0xFF, 0x8A, 0x1E),
        "blue" => Rgba::rgb(0x3D, 0x8B, 0xFF),
        "nest" => Rgba::rgb(0xFF, 0x4F, 0xD8),
        "key" | "legendary" => Rgba::rgb(0xFF, 0xD3, 0x3A),
        "luxurious" => Rgba::rgb(0xFF, 0x9F, 0x43),
        "exquisite" => Rgba::rgb(0x5C, 0xC8, 0xFF),
        "simple" => Rgba::rgb(0xC8, 0xC8, 0xC8),
        "pot" => Rgba::rgb(0xC9, 0x8B, 0x5A),
        "pile" => Rgba::rgb(0x9B, 0xE5, 0x6A),
        "mound" => Rgba::rgb(0x9B, 0x86, 0x6A),
        "player" => Rgba::rgb(0x40, 0xFF, 0xD0),
        _ => Rgba::WHITE,
    }
}

const PANEL_FILL: Rgba = Rgba(14, 16, 26, 215);
const RADAR_FILL: Rgba = Rgba(6, 18, 28, 200);
const RADAR_RING: Rgba = Rgba(120, 210, 255, 70);
const DISC: Rgba = Rgba(24, 27, 40, 225);
const DISC_RING: Rgba = Rgba(255, 255, 255, 150);
const BOAT: Rgba = Rgba::rgb(0xB8, 0xF5, 0x6E);
const PALE: Rgba = Rgba::rgb(0xE9, 0xEA, 0xF2);
/// A key room portal's spot under water.
const WATER: Rgba = Rgba::rgb(0x4F, 0xC3, 0xF7);
/// Boss rooms (their frame, label and mark), as Sanctum Helper's OverlayWindow.cs draws them.
const BOSS: Rgba = Rgba::rgb(0xFF, 0x7A, 0x6B);
/// Where a Lucky Pouchwisp can appear (the rose of the Aniimo itself).
const LUCKY: Rgba = Rgba::rgb(0xFF, 0x9A, 0xC8);
/// A Tide Pearl Altar's name (paler than WATER, which says that something is under water).
const TIDE: Rgba = Rgba::rgb(0xA8, 0xEC, 0xFF);

/// The on-screen map styles, in the order the settings list them: (value, name, description).
pub const MINI_MAP_STYLES: [(&str, &str, &str); 6] = [
    ("Corner", "Corner map", "A framed north-up map of the area around you, like Path of Exile. Drag it anywhere."),
    ("Disc", "Round minimap", "A round map that turns with you, so up is always the way you face."),
    ("Radar", "Radar", "Just the doors, key rooms and nests around you on a faint outline, with arrows and distances to the ones out of range."),
    ("Compass", "Compass strip", "A strip along the top of the screen showing which way, and how far, the doors, key rooms and nests are."),
    ("Overlay", "See-through (Diablo)", "Faint wall outlines over the middle of the screen, centered on your character."),
    ("Off", "Off", "No on-screen map while the full map is closed."),
];

/// The top of the game the meter reads: the big map and the see-through outlines stay below it.
pub const METER_BAND: f64 = 0.13;

/// (x, y, w, h).
pub type R = (f64, f64, f64, f64);

fn meets(a: R, b: R) -> bool {
    a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
}

pub fn difficulty_color(d: Option<&str>) -> Rgba {
    match d {
        Some("Normal") => Rgba::rgb(0x9B, 0xE8, 0x8F),
        Some("Hard") => Rgba::rgb(0xFF, 0xC8, 0x5C),
        Some("Nightmare") => Rgba::rgb(0xFF, 0x7A, 0x6B),
        Some("Chaos") => Rgba::rgb(0xD3, 0x8B, 0xFF),
        _ => PALE,
    }
}

fn key_color(r: &Room) -> Rgba {
    match r.door.as_ref().map(|d| d.color.as_str()) {
        Some("purple") => Rgba::rgb(0xC0, 0x7C, 0xFF),
        Some("blue") => Rgba::rgb(0x5C, 0xB8, 0xFF),
        _ => color("key"),
    }
}

/// What a spot a Lucky Pouchwisp can appear at is called on the map: the Aniimo by the game's own name for it, that
/// it is only possible, that it is under water, and, while the run's difficulty is not known, the difficulties a spot
/// of some only is one on.
pub fn lucky_label(m: &Marker, difficulty: Option<&str>) -> String {
    let who = lang::term("LuckyPouchwisp", Some(if m.name.is_empty() { "Lucky Pouchwisp" } else { &m.name }));
    let name = lang::f(if m.underwater { "Possible {0} (underwater)" } else { "Possible {0}" }, &[&who]);
    if difficulty.is_some() || m.difficulties.is_empty() {
        return name;
    }
    let on: Vec<String> = m.difficulties.iter().map(|d| lang::difficulty(Some(d))).collect();
    format!("{name}  ·  {}", on.join(", "))
}

fn dist(img: &[f64], me: P2) -> f64 {
    ((img[0] - me.0).powi(2) + (img[1] - me.1).powi(2)).sqrt()
}

/// Big map: a large panel in the middle, below the meter's band and above the game's bar at the bottom.
pub fn big_panel(s: &Settings, w: f64, h: f64, ui: f64) -> R {
    let (top, bottom) = (METER_BAND * h + 24.0 * ui, 0.9 * h);
    let size = (s.big_map_size * h).min(w - 2.0 * 340.0 * ui).min(bottom - top).max(1.0);
    let y = ((h - size) / 2.0).clamp(top, top.max(bottom - size));
    ((w - size) / 2.0, y, size, size)
}

/// Where the see-through outlines can show: the circle they fade out in, from the meter's band down.
pub fn see_through_area(w: f64, h: f64) -> R {
    let (r, cx, cy, top) = (h * 0.55, w / 2.0, h * 0.56, METER_BAND * h);
    let (x0, y0) = ((cx - r).max(0.0), top.max(0.0));
    let (x1, y1) = ((cx + r).min(w), (cy + r).min(h));
    if x1 <= x0 || y1 <= y0 { (0.0, top, w, h - top) } else { (x0, y0, x1 - x0, y1 - y0) }
}

/// The room a panel keeps from the edges of the game's picture, and how near to that it is snapped to it (at 1080p).
const MARGIN: f64 = 12.0;
const SNAP: f64 = 28.0;

/// The game's minimap and quests: no panel is put over them.
fn minimap_area(cw: f64, ch: f64, ui: f64) -> R {
    (vision::hud(cw as usize, ch as usize).0 as f64, 0.0, 300.0 * ui, 260.0 * ui)
}

/// Keeps a panel on screen, snaps it to a near edge, and moves it out of the game's minimap / quest area.
pub fn fit(r: R, cw: f64, ch: f64, ui: f64) -> R {
    fit_by(r, SNAP * ui, cw, ch, ui)
}

/// `fit`, snapping a panel that is less than `snap` from an edge's margin (0: it stays as near to an edge as it is).
fn fit_by(r: R, snap: f64, cw: f64, ch: f64, ui: f64) -> R {
    let m = MARGIN * ui;
    let mut x = r.0.clamp(m, m.max(cw - r.2 - m));
    let mut y = r.1.clamp(m, m.max(ch - r.3 - m));
    if x - m < snap {
        x = m;
    }
    if cw - m - (x + r.2) < snap {
        x = cw - m - r.2;
    }
    if y - m < snap {
        y = m;
    }
    if ch - m - (y + r.3) < snap {
        y = ch - m - r.3;
    }
    let hud = minimap_area(cw, ch, ui);
    // (a panel whose corner was pulled as far as the area touches it: that is not over it, however it is rounded)
    if meets((x + 0.01, y + 0.01, r.2 - 0.02, r.3 - 0.02), hud) {
        let (right, down) = (hud.0 + hud.2 + m - x, hud.1 + hud.3 + m - y);
        // (a compass nearly as wide as the picture has no room beside the minimap: it goes under it)
        if right <= down && x + right + r.2 <= cw - m + 0.5 {
            x += right;
        } else {
            y += down;
        }
    }
    (x, y, r.2, r.3)
}

/// How wide a panel can get that grows from one of its corners before `fit` would have to move it: to the margin it
/// keeps from the picture's edges, and to the game's minimap / quest area. `from`: the corner that stays; it grows to
/// the right of it and under it, or the other way. `strip`: its height, for one that only gets wider (the compass).
pub fn room(from: P2, right: bool, under: bool, strip: Option<f64>, cw: f64, ch: f64, ui: f64) -> f64 {
    let m = MARGIN * ui;
    let across = if right { cw - m - from.0 } else { from.0 - m };
    let down = if under { ch - m - from.1 } else { from.1 - m };
    // how far it can go one way before the area (from `a` to `b` that way) is beside it; it never is where it lies behind
    let until = |from: f64, on: bool, a: f64, b: f64| {
        if on && from < b {
            (a - from).max(0.0)
        } else if !on && from > a {
            (from - b).max(0.0)
        } else {
            f64::MAX
        }
    };
    let area = minimap_area(cw, ch, ui);
    let (x, y) = (until(from.0, right, area.0, area.0 + area.2), until(from.1, under, area.1, area.1 + area.3));
    // (over the area is what is beside it both ways)
    match strip {
        Some(h) => across.min(if y < h { x } else { f64::MAX }),
        None => across.min(down).min(x.max(y)),
    }
}

/// The style a map is placed in: the see-through outlines and no map at all have no panel to take hold of.
pub fn placed_style(s: &Settings) -> &str {
    match s.mini_map_mode.as_str() {
        m @ ("Disc" | "Radar" | "Compass") => m,
        _ => "Corner",
    }
}

/// How wide the compass strip is, for its size.
pub const STRIP: f64 = 2.4;

/// The room round a panel for what stands there: labels, the arrows on a round map's rim, the caption (at 1080p).
pub const LABELS_ROUND: f64 = 70.0;

/// The frame round a map that is being placed, and the least cover the window takes the mouse on (nobody sees it).
const FRAME: Rgba = Rgba::rgb(98, 217, 179);
const LEAST: u8 = 2;

/// Done, Reset and Cancel: how wide and high each is, and how far apart (at 1080p).
const BUTTON: (f64, f64, f64) = (84.0, 30.0, 8.0);

/// How near to a corner of its frame the mouse has a map that is being placed by it, inside the frame and outside of
/// it. (The middle of a small one is still for moving it.)
pub fn corner_reach(r: R, ui: f64) -> f64 {
    (22.0 * ui).max(14.0).min(r.2.min(r.3) * 0.3)
}

/// As far around a map that is being placed the mouse can still take hold of it to move it.
pub fn around(ui: f64) -> f64 {
    (6.0 * ui).max(8.0)
}

/// A target the radar and compass point at: icon, where (image px), colour, size.
type Target = (&'static str, Vec<f64>, Rgba, f64);

pub struct OverlayView {
    pub db: Arc<LayoutDb>,
    images: HashMap<(i64, usize), Arc<Pixmap>>,
    outlines: HashMap<(i64, usize), Arc<Sparse>>,
    icons: HashMap<String, Option<Arc<Pixmap>>>,
    /// Labels as small pictures of their own (`label_kept`).
    labels: KeptLabels,
    /// How many labels were put on a canvas, and how many pictures of labels were made for it (for the tests).
    pub labels_put: usize,
    pub labels_made: usize,
    /// Drawn inside the settings window: no "not lined up" hint.
    pub preview: bool,
    pub preview_ui: f64,
    /// Where the window sits inside the game client when it only covers the map panel, or what is drawn while placing.
    pub offset: (f64, f64),
    pub placing: bool,
    /// Game client (or screen) the map is placed on.
    pub placement_client: (i32, i32, i32, i32),
    pub panel_rect: R,
    pub done_button: R,
    pub reset_button: R,
    pub cancel_button: R,
    /// Twined with an egg (the player is drawn as the egg marker).
    pub egg: bool,
    /// Drawn for the live map page (web_map.rs): the whole map at full strength, no legend; the page draws the
    /// player itself.
    pub web: bool,
    /// Set while drawing inside a rotated map: icons and labels are turned back by this much.
    spin: f64,
    /// The map around the player as the panel shows it, drawn once and then moved (`panel_from_around`).
    around: Option<Around>,
    /// The round map's dark rim as a picture of the window, what it was made for, and the part of it drawn on.
    disc_rim: Option<(String, Arc<Pixmap>, Option<Part>)>,
    /// The panel's rounded shape as a coverage for each pixel of the window, and what it was made for.
    panel_shape: Option<(String, Arc<tiny_skia::Mask>)>,
    /// How many times a picture of the map around the player was made (for the tests and the log).
    pub around_made: usize,
    /// The panel's border, its N and its caption as a picture of the window, what it was made for, and the part of
    /// the window they are on.
    panel_edge: Option<(String, Arc<Pixmap>, Option<super::canvas::Part>)>,
    /// What the last drawing of the panel showed (`panel_from_around`), and whether the drawing just asked for would
    /// show the very same: then nothing was drawn, and the picture on screen stays. `render` clears `unchanged` as
    /// it begins; whoever shows the drawings calls `forget_shown` when the picture on screen is gone or was
    /// another's.
    shown: Option<String>,
    was_shown: Option<String>,
    pub unchanged: bool,
}

/// A label's text, size, colour and side (above its place or below it).
type LabelKey = (String, u64, (u8, u8, u8, u8), bool);

/// The labels kept as small pictures of their own (`label_kept`): never more than `LABELS_MOST` of them nor more than
/// `LABELS_MOST_BYTES` of pictures; the one longest unused goes first.
#[derive(Default)]
struct KeptLabels {
    by: HashMap<LabelKey, KeptLabel>,
    /// Counts the labels put down: what a label was last used at tells the one longest unused.
    clock: u64,
    /// The pictures' bytes, all together.
    bytes: usize,
}

struct KeptLabel {
    what: Kept,
    used: u64,
}

/// What is kept of a label.
enum Kept {
    /// Its picture, and where the picture's corner lies from the label's place.
    Picture(Pixmap, (f64, f64)),
    /// Nothing to draw (no letter in it, or none of Windows' fonts).
    Nothing,
    /// Too large a picture to keep: drawn as text each time.
    Text,
}

impl Kept {
    fn bytes(&self) -> usize {
        match self {
            Kept::Picture(pix, _) => pix.data().len(),
            _ => 0,
        }
    }
}

/// No more labels are kept than this, nor more than this much of their pictures. A Sanctum's full map has some 15
/// different labels (0.3 MB of pictures at 4K, 0.1 MB at 1080p) and the island's 9; the rest is room for the
/// distances of the radar and the compass, another label at every metre walked: 128 of those are 0.7 MB at 4K. A label
/// whose picture would be more than a quarter of it all is not kept.
const LABELS_MOST: usize = 128;
const LABELS_MOST_BYTES: usize = 4 << 20;

impl KeptLabels {
    /// Keeps a label, letting go of the ones longest unused while there would be too many or too much.
    fn keep(&mut self, key: LabelKey, what: Kept) {
        let bytes = what.bytes();
        while self.by.len() >= LABELS_MOST || (self.bytes + bytes > LABELS_MOST_BYTES && !self.by.is_empty()) {
            let Some(oldest) = self.by.iter().min_by_key(|(_, k)| k.used).map(|(key, _)| key.clone()) else { break };
            if let Some(gone) = self.by.remove(&oldest) {
                self.bytes -= gone.what.bytes();
            }
        }
        self.bytes += bytes;
        self.by.insert(key, KeptLabel { what, used: self.clock });
    }

    fn clear(&mut self) {
        self.by.clear();
        self.bytes = 0;
    }
}

/// How labels are drawn, for the tests (`OverlayView::labels_as`).
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Labels {
    /// From the pictures kept of them, as the helper draws them.
    Kept,
    /// As until 1.0.27: as outlined text in every drawing, wherever they fall between pixels (all but the Lucky
    /// Pouchwisp's, kept since 1.0.27).
    AsBefore,
    /// As outlined text in every drawing, each on the whole pixels its picture is put down on.
    AsTextOnWholePixels,
}

thread_local! {
    static LABELS: Cell<Labels> = const { Cell::new(Labels::Kept) };
}

/// A label's dark outline: how wide.
fn outline(size: f64) -> f64 {
    (size / 4.0).max(2.5)
}

/// A label as a picture of its own: the outlined text and nothing else, and where the picture's corner lies from the
/// label's place (whole pixels: the text is in it as it is on a canvas with the label's place on a whole pixel).
fn label_picture(s: &str, size: f64, c: Rgba, above: bool) -> Kept {
    let Some((path, _, _)) = text::label_path(s, size, above) else { return Kept::Nothing };
    // (the outline reaches half its width beyond the glyphs; a pixel more on every side)
    let (b, grow) = (path.bounds(), outline(size) / 2.0 + 1.0);
    let corner = ((f64::from(b.left()) - grow).floor(), (f64::from(b.top()) - grow).floor());
    let (w, h) = (((f64::from(b.right()) + grow).ceil() - corner.0).max(1.0), ((f64::from(b.bottom()) + grow).ceil() - corner.1).max(1.0));
    if w * h * 4.0 > (LABELS_MOST_BYTES / 4) as f64 {
        return Kept::Text;
    }
    let Some(mut one) = Canvas::new(w as u32, h as u32) else { return Kept::Text };
    one.push_translate(-corner.0, -corner.1);
    one.text_path(&path, c, Some((Rgba(0, 0, 0, 220), outline(size))));
    Kept::Picture(one.finish(), corner)
}

/// The art and the marks around a place, at the size the panel shows them.
struct Around {
    /// What it was drawn for: the layout, the level, the size, the marks chosen, the language.
    key: String,
    pix: Arc<Pixmap>,
    /// Its corner in the map's own pixels at the size shown (art px times the scale), whole pixels.
    corner: (i32, i32),
}

/// A picture of the map around the player is never more than this many pixels (4 bytes each).
const AROUND_MOST: f64 = 4.0e6;

/// How much of the live map page's picture the map fills (web_map.rs).
pub const WEB_FILL: f64 = 0.96;

/// The occupied part of a layout's map (image px: its rooms, else its markers, with 120 px around them):
/// (min x, min y, max x, max y).
pub fn occupied(l: &Layout) -> Option<(f64, f64, f64, f64)> {
    let pts: Vec<&Vec<f64>> = if l.rooms.is_empty() { l.markers.iter().map(|m| &m.img).collect() } else { l.rooms.iter().map(|r| &r.img).collect() };
    if pts.is_empty() {
        return None;
    }
    let min_x = pts.iter().map(|p| p[0]).fold(f64::MAX, f64::min) - 120.0;
    let max_x = pts.iter().map(|p| p[0]).fold(f64::MIN, f64::max) + 120.0;
    let min_y = pts.iter().map(|p| p[1]).fold(f64::MAX, f64::min) - 120.0;
    let max_y = pts.iter().map(|p| p[1]).fold(f64::MIN, f64::max) + 120.0;
    Some((min_x, min_y, max_x, max_y))
}

/// Image px to a `w` x `h` picture with the occupied part filling `fill` of it, centred: (scale, tx, ty).
pub fn fit_map(occ: (f64, f64, f64, f64), w: f64, h: f64, fill: f64) -> (f64, f64, f64) {
    let (min_x, min_y, max_x, max_y) = occ;
    let scale = (w * fill / (max_x - min_x)).min(h * fill / (max_y - min_y));
    (scale, w / 2.0 - (min_x + max_x) / 2.0 * scale, h / 2.0 - (min_y + max_y) / 2.0 * scale)
}

/// A BGRA (or BGR) picture as a premultiplied pixmap.
pub fn to_pixmap(m: &cv::Mat) -> Option<Pixmap> {
    let mut p = Pixmap::new(m.w as u32, m.h as u32)?;
    let out = p.data_mut();
    for (i, px) in m.data.chunks_exact(m.c).enumerate() {
        let (b, g, r, a) = match m.c {
            4 => (px[0], px[1], px[2], px[3]),
            3 => (px[0], px[1], px[2], 255),
            _ => (px[0], px[0], px[0], 255),
        };
        let pm = |c: u8| ((u16::from(c) * u16::from(a) + 127) / 255) as u8;
        out[i * 4..i * 4 + 4].copy_from_slice(&[pm(r), pm(g), pm(b), a]);
    }
    Some(p)
}

impl OverlayView {
    pub fn new(db: Arc<LayoutDb>) -> OverlayView {
        OverlayView {
            db,
            images: HashMap::new(),
            outlines: HashMap::new(),
            icons: HashMap::new(),
            labels: KeptLabels::default(),
            labels_put: 0,
            labels_made: 0,
            preview: false,
            preview_ui: 0.9,
            offset: (0.0, 0.0),
            placing: false,
            placement_client: (0, 0, 0, 0),
            panel_rect: (0.0, 0.0, 0.0, 0.0),
            done_button: (0.0, 0.0, 0.0, 0.0),
            reset_button: (0.0, 0.0, 0.0, 0.0),
            cancel_button: (0.0, 0.0, 0.0, 0.0),
            egg: false,
            web: false,
            spin: 0.0,
            around: None,
            disc_rim: None,
            panel_shape: None,
            around_made: 0,
            panel_edge: None,
            shown: None,
            was_shown: None,
            unchanged: false,
        }
    }

    /// Drops the decoded pictures of other layouts (the island's stay: the player goes back and forth).
    fn forget(&mut self, keep: i64, outlines: bool) {
        let island = self.db.island().map_or(i64::MIN, |l| l.number);
        if outlines {
            self.outlines.retain(|k, _| k.0 == keep || k.0 == island);
        } else {
            self.images.retain(|k, _| k.0 == keep || k.0 == island);
        }
    }

    /// Lets go of every decoded picture (the map hidden for a while).
    pub fn free(&mut self) {
        self.images.clear();
        self.outlines.clear();
        (self.around, self.panel_shape, self.panel_edge, self.shown, self.disc_rim) = (None, None, None, None, None);
        self.labels.clear();
    }

    /// For the tests: labels are drawn this way from here on (on this thread).
    #[doc(hidden)]
    pub fn labels_as(how: Labels) {
        LABELS.set(how);
    }

    /// How many labels are kept as pictures, and the pictures' bytes (for the tests).
    #[doc(hidden)]
    pub fn labels_kept(&self) -> (usize, usize) {
        (self.labels.by.len(), self.labels.bytes)
    }

    /// The picture last drawn is not (or no longer) the one on screen: the next drawing is made whatever it shows.
    pub fn forget_shown(&mut self) {
        self.shown = None;
    }

    /// A floor's art (the island's at half size: plenty for the on-screen map, cheap to redraw).
    fn art(&mut self, l: &Layout, floor: usize) -> Option<Arc<Pixmap>> {
        let floor = floor.min(LayoutDb::floor_count(l) - 1);
        if let Some(p) = self.images.get(&(l.number, floor)) {
            return Some(p.clone());
        }
        let path = self.db.floor_path(l, floor);
        // (the island at half size: a build from the game keeps it ready beside the picture, build.rs `half_size`: the
        // same pixels as shrinking the picture here, without reading its 25 million first)
        let ready = if l.is_island() { vision::imread(&crate::build::half_path(&path)).filter(|m| m.c == 4 && m.w as i64 == (l.image_size.first().copied().unwrap_or(0) / 2).max(1)) } else { None };
        let m = match ready {
            Some(m) => m,
            None => {
                let mut m = vision::imread(&path)?;
                if l.is_island() && m.w > 1 {
                    let w = (l.image_size.first().copied().unwrap_or(m.w as i64) / 2).max(1) as usize;
                    let h = ((m.h as f64) * w as f64 / m.w as f64).round().max(1.0) as usize;
                    m = cv::resize(&m, w, h, 0.0, 0.0, Interp::Area);
                }
                m
            }
        };
        let p = Arc::new(to_pixmap(&m)?);
        self.forget(l.number, false);
        self.images.insert((l.number, floor), p.clone());
        Some(p)
    }

    /// Wall outlines of a layout (Diablo-style): light edges with a faint floor tint, transparent elsewhere.
    fn outline(&mut self, l: &Layout, level: usize) -> Option<Arc<Sparse>> {
        let level = level.min(LayoutDb::floor_count(l) - 1);
        if let Some(p) = self.outlines.get(&(l.number, level)) {
            return Some(p.clone());
        }
        let rgba = vision::imread(&self.db.floor_path(l, level))?;
        let gray = cv::bgr2gray(&rgba);
        let alpha = if rgba.c == 4 { rgba.channel(3) } else { cv::Mat { data: vec![255; gray.data.len()], ..gray.clone() } };
        let floor = cv::bitwise_and(&cv::threshold(&gray, 120.0, 255.0, cv::Thresh::Binary), &alpha);
        let k = Kernel::ellipse(5, 5);
        let floor = cv2::open(&floor, &k);
        let edge = cv2::gradient(&floor, &k);
        let mut p = Pixmap::new(gray.w as u32, gray.h as u32)?;
        let d = p.data_mut();
        for i in 0..gray.data.len() {
            // premultiplied RGBA: faint floor tint, soft blue-white walls
            let px: [u8; 4] = if edge.data[i] != 0 { [190, 225, 235, 235] } else if floor.data[i] != 0 { [22, 26, 30, 34] } else { [0, 0, 0, 0] };
            d[i * 4..i * 4 + 4].copy_from_slice(&px);
        }
        let p = Arc::new(Sparse::new(p));
        self.forget(l.number, true);
        self.outlines.insert((l.number, level), p.clone());
        Some(p)
    }

    fn icon_image(&mut self, name: &str) -> Option<Arc<Pixmap>> {
        if let Some(i) = self.icons.get(name) {
            return i.clone();
        }
        let p = vision::imread(&self.db.root.join("icons").join(format!("{name}.png"))).and_then(|m| to_pixmap(&m)).map(Arc::new);
        self.icons.insert(name.to_string(), p.clone());
        p
    }

    /// Where a floor image goes: the ground floor spans the layout's full image size; upper floors their own size.
    fn image_rect(l: &Layout, floor: usize, bmp: &Pixmap, tx: f64, ty: f64, scale: f64) -> R {
        if floor == 0 || LayoutDb::floor_count(l) == 1 {
            (tx, ty, l.image_size[0] as f64 * scale, l.image_size[1] as f64 * scale)
        } else {
            (tx, ty, f64::from(bmp.width()) * scale, f64::from(bmp.height()) * scale)
        }
    }

    /// The style actually drawn: no see-through on the busy island art, and placing shows a panel to drag.
    pub fn mini_style(&self, s: &Settings, f: &OverlayFrame, l: &Layout) -> String {
        if f.big {
            return "Big".into();
        }
        if self.placing {
            return placed_style(s).into();
        }
        let mut st = s.mini_map_mode.clone();
        if !MINI_MAP_STYLES.iter().any(|x| x.0 == st) {
            st = "Corner".into();
        }
        if (st == "Overlay" || st == "Off") && l.is_island() {
            st = "Corner".into();
        }
        st
    }

    fn covers_game_map(&self, s: &Settings, style: &str) -> bool {
        s.mini_map_corner == "OverGame" && (style == "Corner" || style == "Disc") && !self.placing
    }

    fn mini_opacity(&self, s: &Settings) -> f64 {
        if s.mini_map_corner == "OverGame" && (s.mini_map_mode == "Corner" || s.mini_map_mode == "Disc") && !self.placing { 1.0 } else { s.mini_map_opacity }
    }

    fn panel_size(s: &Settings, style: &str, ui: f64) -> (f64, f64) {
        let size = s.mini_map_size * ui;
        if style == "Compass" { (size * STRIP, 62.0 * ui) } else { (size, size) }
    }

    /// Where the panel goes: the user's spot if placed, else top right clear of the party portraits (or top centre).
    pub fn mini_panel(&self, s: &Settings, style: &str, cw: f64, ch: f64, ui: f64) -> R {
        if self.covers_game_map(s, style) {
            let m = detectors::to_client(s.minimap_region, Anchor::TopLeft, cw as usize, ch as usize);
            let side = m.2.max(m.3) as f64;
            return (m.0 as f64 + m.2 as f64 / 2.0 - side / 2.0, m.1 as f64 + m.3 as f64 / 2.0 - side / 2.0, side, side);
        }
        let sz = Self::panel_size(s, style, ui);
        let c = if let (Some(fx), Some(fy)) = (s.mini_map_x, s.mini_map_y) {
            (fx * cw, fy * ch)
        } else if style == "Compass" {
            (cw / 2.0, 96.0 * ui)
        } else {
            let (hx, _, hw, _) = vision::hud(cw as usize, ch as usize);
            let x = if s.mini_map_corner == "TopCenter" { (cw - sz.0) / 2.0 } else { (hx + hw) as f64 - sz.0 - 240.0 * ui };
            (x + sz.0 / 2.0, 105.0 * ui + sz.1 / 2.0)
        };
        let exact = s.mini_map_exact && s.mini_map_x.is_some() && s.mini_map_y.is_some();
        fit_by((c.0 - sz.0 / 2.0, c.1 - sz.1 / 2.0, sz.0, sz.1), if exact { 0.0 } else { SNAP * ui }, cw, ch, ui)
    }

    /// The map while it is being placed, on the game's picture.
    pub fn placed_panel(&self, s: &Settings) -> R {
        let (cw, ch, ui) = self.placed_on();
        self.mini_panel(s, placed_style(s), cw, ch, ui)
    }

    /// The game's picture a map is placed on: its width and height, and its scale.
    pub fn placed_on(&self) -> (f64, f64, f64) {
        let (w, h) = (self.placement_client.2.max(1), self.placement_client.3.max(1));
        (f64::from(w), f64::from(h), vision::ui_scale(w as usize, h as usize))
    }

    /// A sample frame to drag around when nothing is being tracked.
    fn sample_frame(&self) -> Option<OverlayFrame> {
        let c = self.placement_client;
        let l = self.db.by_number(53).or_else(|| self.db.layouts.iter().find(|x| !x.is_island()))?;
        let at = l.key_rooms().next().and_then(|r| r.door.as_ref().map(|d| d.img.clone())).or_else(|| l.orange().map(|o| o.img.clone()))?;
        Some(OverlayFrame {
            client: (c.0, c.1, c.2.max(1), c.3.max(1)),
            visible: true,
            layout: Some(l.number),
            player: Some((at[0] + 40.0, at[1] + 30.0)),
            player_fresh: true,
            mini: true,
            heading: Some(35.0),
            ..Default::default()
        })
    }

    /// Draws a frame onto a canvas the size of the window. `shown`: where the on-screen map has the player now
    /// (its glide), and the turned arrow and cone.
    pub fn render(&mut self, cv: &mut Canvas, s: &Settings, frame: &OverlayFrame, shown: Option<P2>, shown_heading: Option<f64>, shown_camera: Option<f64>) {
        self.unchanged = false;
        // (only the panel drawn from its picture of the map knows that a drawing would show the same: any other
        // drawing forgets what was shown)
        self.was_shown = self.shown.take();
        let mut f = frame.clone();
        if self.placing {
            let live = f.visible && f.mini && !f.big && f.layout.is_some() && f.player.is_some();
            if !live {
                match self.sample_frame() {
                    Some(sf) => f = sf,
                    None => return,
                }
            } else if self.placement_client.2 > 0 {
                f.client = self.placement_client;
            }
        }
        if !f.visible {
            return;
        }
        let pushed = !self.preview;
        if pushed {
            cv.push_translate(-self.offset.0, -self.offset.1);
        }
        let ui = if self.preview && !f.mini { self.preview_ui } else { vision::ui_scale(f.client.2.max(1) as usize, f.client.3.max(1) as usize) };
        let ms = s.marker_scale * ui;
        if f.mini
            && let (Some(l), Some(me)) = (f.layout.and_then(|n| self.db.by_number(n).cloned()), f.player)
        {
            if !self.preview {
                f.heading = shown_heading.or(f.heading);
                f.camera = shown_camera.or(f.camera);
            }
            let at = if self.preview { me } else { shown.unwrap_or(me) };
            self.render_mini(cv, s, &f, &l, at, ui);
        } else {
            self.render_full(cv, s, &f, ui, ms);
        }
        if pushed {
            cv.pop_transform();
        }
    }

    fn render_full(&mut self, cv: &mut Canvas, s: &Settings, f: &OverlayFrame, ui: f64, ms: f64) {
        let aligned = f.pose.is_some();
        let layout = f.pose.as_ref().map(|p| p.layout).or(f.layout).and_then(|n| self.db.by_number(n).cloned());
        let Some(l) = layout else {
            self.banner(cv, f, ui, &f.status);
            return;
        };
        let (scale, tx, ty);
        if let Some(p) = &f.pose {
            (scale, tx, ty) = (p.scale, p.tx, p.ty);
        } else {
            // fit the occupied part of the map into 80% of the screen
            let Some((min_x, min_y, max_x, max_y)) = occupied(&l) else { return };
            let fill = if self.web { WEB_FILL } else if self.preview { 0.92 } else { 0.8 };
            (scale, tx, ty) = fit_map((min_x, min_y, max_x, max_y), f64::from(f.client.2), f64::from(f.client.3), fill);
            if !self.preview && !self.web {
                let r = rounded_rect(min_x * scale + tx - 16.0, min_y * scale + ty - 16.0, (max_x - min_x) * scale + 32.0, (max_y - min_y) * scale + 32.0, 14.0);
                cv.fill(r, &Fill::Solid(Rgba(12, 14, 22, 200)));
            }
        }
        let p = |img: &[f64]| (img[0] * scale + tx, img[1] * scale + ty);
        if (s.show_map_image && !l.is_island()) || !aligned {
            if let Some(bmp) = self.art(&l, f.floor) {
                let r = Self::image_rect(&l, f.floor, &bmp, tx, ty, scale);
                cv.image(&bmp, r.0, r.1, r.2, r.3, if aligned { s.map_opacity } else { 0.95 });
            }
        }
        self.draw_markers(cv, s, &l, &p, ms, s.show_labels, f.difficulty.as_deref());
        if s.show_player
            && let Some(pl) = f.player
        {
            let at = (pl.0 * scale + tx, pl.1 * scale + ty);
            self.player(cv, at, f.heading, 40.0 * ms, f.player_fresh);
            if s.show_labels {
                self.label(cv, &lang::t("You"), (at.0, at.1 - 22.0 * ms), color("player"), 12.0 * ms, true);
            }
        }
        if !self.web {
            self.legend(cv, f, &l, ui, aligned);
        }
    }

    fn render_mini(&mut self, cv: &mut Canvas, s: &Settings, f: &OverlayFrame, l: &Layout, me: P2, ui: f64) {
        let style = self.mini_style(s, f, l);
        let center = style == "Overlay";
        // same metres per screen pixel on the Sanctum (6.1 px/m art) and the island (4 px/m)
        let zoom = if f.big { s.big_map_zoom } else if center { s.overlay_zoom } else { s.mini_map_zoom };
        let scale = zoom * ui * (6.1 / l.px_per_metre().max(1.0));
        let ms = s.marker_scale * ui * if f.big { 0.85 } else if center { 0.75 } else { 0.6 };
        let (cw, ch) = (f64::from(f.client.2), f64::from(f.client.3));
        let panel = if center {
            (0.0, 0.0, cw, ch)
        } else if f.big {
            big_panel(s, cw, ch, ui)
        } else {
            self.mini_panel(s, &style, cw, ch, ui)
        };
        self.panel_rect = panel;
        match style.as_str() {
            // the character stands a little below the screen centre in the game's camera
            "Overlay" => self.render_see_through(cv, s, f, l, me, (cw / 2.0, ch * 0.56), scale, ms, ui),
            "Disc" => self.render_disc(cv, s, f, l, me, panel, scale, ms, ui),
            "Radar" => self.render_radar(cv, s, f, l, me, panel, scale, ms, ui),
            "Compass" => self.render_compass(cv, s, f, l, me, panel, ui),
            _ => self.render_panel(cv, s, f, l, me, panel, scale, ms, ui),
        }
        if self.placing {
            self.placement_chrome(cv, panel, &style, ui);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_panel(&mut self, cv: &mut Canvas, s: &Settings, f: &OverlayFrame, l: &Layout, me: P2, panel: R, scale: f64, ms: f64, ui: f64) {
        if self.panel_from_around(cv, s, f, l, me, panel, scale, ms, ui).is_some() {
            return;
        }
        let c = (panel.0 + panel.2 / 2.0, panel.1 + panel.3 / 2.0);
        let (tx, ty) = (c.0 - me.0 * scale, c.1 - me.1 * scale);
        let p = |img: &[f64]| (img[0] * scale + tx, img[1] * scale + ty);
        let clip = rounded_rect(panel.0, panel.1, panel.2, panel.3, 18.0 * ui);
        cv.push_opacity(self.mini_opacity(s));
        cv.fill(clip.clone(), &Fill::Solid(PANEL_FILL));
        if let Some(cl) = &clip {
            cv.push_clip(cl);
        }
        if let Some(bmp) = self.art(l, f.floor) {
            let r = Self::image_rect(l, f.floor, &bmp, tx, ty, scale);
            cv.image(&bmp, r.0, r.1, r.2, r.3, 0.9);
        }
        self.draw_markers(cv, s, l, &p, ms, f.big && s.show_labels, f.difficulty.as_deref());
        // you: the game's arrow, turned the way you face, under the camera's view cone
        self.view_cone(cv, s, c, f.camera, if f.big { 130.0 } else { 70.0 } * ui);
        self.player(cv, c, f.heading, if f.big { 44.0 } else { 34.0 } * ui, f.player_fresh);
        if clip.is_some() {
            cv.pop_layer();
        }
        cv.stroke(rounded_rect(panel.0, panel.1, panel.2, panel.3, 18.0 * ui), Pen::new(Rgba(255, 255, 255, 160), 1.5 * ui));
        self.label(cv, &lang::t("N"), (panel.0 + panel.2 / 2.0, panel.1 + 4.0 * ui), Rgba::WHITE, 13.0 * ui, false);
        self.caption(cv, s, f, l, panel, ui, 0.0);
        cv.pop_layer();
    }

    /// The panel drawn from a picture of the map around the player that is made once (the art and the marks, at the
    /// size they show at) and then only put down a little further on each time, with what moves on top (the cone,
    /// the arrow). Drawing the art and every mark anew each time was most of a drawing: 25 ms at 4K, up to thirty
    /// times a second, the same in every version. What shows is the same, the map on whole screen pixels (it was
    /// drawn up to half a pixel between them).
    ///
    /// None where it can't be done this way, and `render_panel` goes the long way: a canvas that turns or scales
    /// (the settings' preview), a map being dragged into place, a panel too small to hold the cone.
    #[allow(clippy::too_many_arguments)]
    fn panel_from_around(&mut self, cv: &mut Canvas, s: &Settings, f: &OverlayFrame, l: &Layout, me: P2, panel: R, scale: f64, ms: f64, ui: f64) -> Option<()> {
        let moved = cv.moved_by()?;
        if self.placing || self.preview {
            return None;
        }
        let c = (panel.0 + panel.2 / 2.0, panel.1 + panel.3 / 2.0);
        // (the cone and the arrow go on after the map, outside its clip: they must lie inside the panel)
        let reach = if f.big { 130.0 } else { 70.0 } * ui;
        if reach > panel.2.min(panel.3) / 2.0 - 2.0 {
            return None;
        }
        let (ox, oy) = (f64::from(moved.0), f64::from(moved.1));
        // where the map's own corner is on the canvas, to a whole pixel, and the panel there
        let (mx, my) = ((c.0 - me.0 * scale + ox).round() as i32, (c.1 - me.1 * scale + oy).round() as i32);
        let view = ((panel.0 + ox).floor() as i32 - 1, (panel.1 + oy).floor() as i32 - 1, (panel.0 + panel.2 + ox).ceil() as i32 + 1, (panel.1 + panel.3 + oy).ceil() as i32 + 1);
        let labels = f.big && s.show_labels;
        // (the difficulty: a spot that is only one on some difficulties is drawn or not by it)
        let key = format!("{} {} {scale:.6} {ms:.4} {labels} {:?} {} {:?}", l.number, f.floor, s.layers, lang::t("Gold key door"), f.difficulty);
        let holds = |a: &Around| {
            let (x0, y0) = (mx + a.corner.0, my + a.corner.1);
            a.key == key && x0 <= view.0 && y0 <= view.1 && x0 + a.pix.width() as i32 >= view.2 && y0 + a.pix.height() as i32 >= view.3
        };
        if !self.around.as_ref().is_some_and(holds) {
            // as far around the panel as half its width, less for a big one
            let side = panel.2.max(panel.3);
            let margin = ((AROUND_MOST.sqrt() - side) / 2.0).min(side / 2.0).max(48.0);
            let (w, h) = ((panel.2 + 2.0 * margin).ceil() as u32, (panel.3 + 2.0 * margin).ceil() as u32);
            let corner = ((me.0 * scale - f64::from(w) / 2.0).round() as i32, (me.1 * scale - f64::from(h) / 2.0).round() as i32);
            let mut all = Canvas::new(w, h)?;
            all.push_translate(-f64::from(corner.0), -f64::from(corner.1));
            // (the panel's own dark ground under all of it: one colour, so it can lie under the picture)
            all.fill(rounded_rect(f64::from(corner.0), f64::from(corner.1), f64::from(w), f64::from(h), 0.0), &Fill::Solid(PANEL_FILL));
            if let Some(bmp) = self.art(l, f.floor) {
                let r = Self::image_rect(l, f.floor, &bmp, 0.0, 0.0, scale);
                all.image(&bmp, r.0, r.1, r.2, r.3, 0.9);
            }
            self.draw_markers(&mut all, s, l, &|img: &[f64]| (img[0] * scale, img[1] * scale), ms, labels, f.difficulty.as_deref());
            self.around = Some(Around { key, pix: Arc::new(all.finish()), corner });
            self.around_made += 1;
        }
        let (pix, corner) = self.around.as_ref().map(|a| (a.pix.clone(), a.corner))?;
        let clip = rounded_rect(panel.0, panel.1, panel.2, panel.3, 18.0 * ui);
        let (cw, ch) = cv.size();
        let shape_key = format!("{cw} {ch} {:.2} {:.2} {:.2} {:.2} {ui:.3}", panel.0 + ox, panel.1 + oy, panel.2, panel.3);
        if !self.panel_shape.as_ref().is_some_and(|p| p.0 == shape_key) {
            self.panel_shape = Some((shape_key.clone(), Arc::new(cv.coverage(clip.as_ref()?)?)));
        }
        let shape = self.panel_shape.as_ref().map(|p| p.1.clone())?;
        // what lies around the map and does not change from one drawing to the next (the border, the N, the caption):
        // drawn once too
        let around_key = format!("{shape_key} {} {} {} {:?} {} {}", s.caption_position, s.caption_layout, s.caption_difficulty, f.difficulty, l.number, lang::t("N"));
        if !self.panel_edge.as_ref().is_some_and(|e| e.0 == around_key) {
            let mut edge = Canvas::new(cw, ch)?;
            edge.push_translate(ox, oy);
            edge.stroke(rounded_rect(panel.0, panel.1, panel.2, panel.3, 18.0 * ui), Pen::new(Rgba(255, 255, 255, 160), 1.5 * ui));
            self.label(&mut edge, &lang::t("N"), (panel.0 + panel.2 / 2.0, panel.1 + 4.0 * ui), Rgba::WHITE, 13.0 * ui, false);
            self.caption(&mut edge, s, f, l, panel, ui, 0.0);
            let (pix, part) = edge.finish_part();
            self.panel_edge = Some((around_key, Arc::new(pix), part));
        }
        let (edge, edge_part) = self.panel_edge.as_ref().map(|e| (e.1.clone(), e.2))?;
        // The arrow and the cone turn in half degrees: the picture is then the same for as long as the map has not
        // moved a whole pixel and nothing has turned half a degree, and it is not drawn (nor sent to Windows) again.
        let half = |a: Option<f64>| a.map(|a| (a * 2.0).round() / 2.0);
        let (heading, camera) = (half(f.heading), half(f.camera));
        let shows = format!("{} {mx} {my} {corner:?} {heading:?} {camera:?} {} {} {:.3} {} {}", self.panel_edge.as_ref().map_or("", |e| &e.0), f.player_fresh, self.egg, self.mini_opacity(s), s.show_view_cone, self.around_made);
        let same = self.was_shown.as_ref() == Some(&shows);
        self.shown = Some(shows);
        if same {
            self.unchanged = true;
            return Some(());
        }
        let inside = |v: i32, most: u32| v.clamp(0, most as i32) as u32;
        cv.push_opacity(self.mini_opacity(s));
        cv.stamp(&pix, mx + corner.0, my + corner.1, Some(shape.data()), Some((inside(view.0, cw), inside(view.1, ch), inside(view.2, cw), inside(view.3, ch))));
        self.view_cone(cv, s, c, camera, reach);
        self.player(cv, c, heading, if f.big { 44.0 } else { 34.0 } * ui, f.player_fresh);
        if edge_part.is_some() {
            cv.stamp(&edge, 0, 0, None, edge_part);
        }
        cv.pop_layer();
        Some(())
    }

    /// Diablo-style: faint outlines fading out towards the screen edges.
    #[allow(clippy::too_many_arguments)]
    fn render_see_through(&mut self, cv: &mut Canvas, s: &Settings, f: &OverlayFrame, l: &Layout, me: P2, c: P2, scale: f64, ms: f64, ui: f64) {
        let (tx, ty) = (c.0 - me.0 * scale, c.1 - me.1 * scale);
        let p = |img: &[f64]| (img[0] * scale + tx, img[1] * scale + ty);
        // the very picture that is on screen (nobody has moved, nothing has turned): not drawn again
        if let (Some(moved), false) = (cv.moved_by(), self.placing || self.preview) {
            let bits = |a: Option<f64>| a.map(f64::to_bits);
            let shows = format!("see-through {} {} {:x} {:x} {scale:.6} {ms:.4} {ui:.4} {:?} {} {:?} {:?} {:?} {:?} {} {} {:.3} {} {:?} {:?}", l.number, f.floor, tx.to_bits(), ty.to_bits(), s.layers, lang::t("Gold key door"), f.client, moved, bits(f.heading), bits(f.camera), f.player_fresh, self.egg, s.overlay_opacity, s.show_view_cone, cv.size(), f.difficulty);
            let same = self.was_shown.as_ref() == Some(&shows);
            self.shown = Some(shows);
            if same {
                self.unchanged = true;
                return;
            }
        }
        let outline = self.outline(l, f.floor);
        let ch = f64::from(f.client.3);
        let r = (ch * 0.55) as f32;
        let black = Rgba(0, 0, 0, 255);
        let clear = Rgba(0, 0, 0, 0);
        let area = see_through_area(f64::from(f.client.2), ch);
        // out towards the top, gone by the meter's band
        cv.push_opacity_mask(&Fill::Linear((0.0, area.1 as f32), (0.0, (area.1 + 0.08 * ch) as f32), vec![(0.0, clear), (1.0, black)]), None);
        cv.push_opacity_mask(&Fill::Radial(c.0 as f32, c.1 as f32, r, vec![(0.0, black), (0.45, black), (1.0, clear)]), None);
        cv.push_opacity(s.overlay_opacity);
        if let Some(o) = outline {
            cv.picture(&o, tx, ty, f64::from(o.pix.width()) * scale, f64::from(o.pix.height()) * scale, 1.0);
        }
        self.draw_markers(cv, s, l, &p, ms, false, f.difficulty.as_deref());
        cv.pop_layer();
        cv.pop_layer();
        cv.pop_layer();
        self.view_cone(cv, s, c, f.camera, 150.0 * ui);
        self.player(cv, c, f.heading, 46.0 * ui, f.player_fresh);
    }

    /// Round minimap that turns with the player (heading up), north marked on the rim.
    #[allow(clippy::too_many_arguments)]
    fn render_disc(&mut self, cv: &mut Canvas, s: &Settings, f: &OverlayFrame, l: &Layout, me: P2, panel: R, scale: f64, ms: f64, ui: f64) {
        let c = (panel.0 + panel.2 / 2.0, panel.1 + panel.3 / 2.0);
        let r = panel.2 / 2.0;
        let turn = f.heading.map_or(0.0, |h| -h);
        let (tx, ty) = (c.0 - me.0 * scale, c.1 - me.1 * scale);
        let p = |img: &[f64]| (img[0] * scale + tx, img[1] * scale + ty);
        // the very picture that is on screen (nobody has moved, nothing has turned): not drawn again
        let straight = cv.moved_by().filter(|_| !(self.placing || self.preview));
        if let Some(moved) = straight {
            let bits = |a: Option<f64>| a.map(f64::to_bits);
            let shows = format!("round {} {} {:x} {:x} {scale:.6} {ms:.4} {ui:.4} {:?} {} {} {panel:?} {:?} {:?} {:?} {} {} {:.3} {} {:?} {} {} {} {:?}", l.number, f.floor, tx.to_bits(), ty.to_bits(), s.layers, lang::t("Gold key door"), lang::t("N"), moved, bits(f.heading), bits(f.camera), f.player_fresh, self.egg, self.mini_opacity(s), s.show_view_cone, cv.size(), s.caption_position, s.caption_layout, s.caption_difficulty, f.difficulty);
            let same = self.was_shown.as_ref() == Some(&shows);
            self.shown = Some(shows);
            if same {
                self.unchanged = true;
                return;
            }
        }
        let clip = ellipse(c.0, c.1, r, r);
        cv.push_opacity(self.mini_opacity(s));
        cv.fill(clip.clone(), &Fill::Solid(PANEL_FILL));
        if let Some(cl) = &clip {
            cv.push_clip(cl);
        }
        cv.push_rotate(turn, c.0, c.1);
        self.spin = -turn; // icons and labels stay upright
        if let Some(bmp) = self.art(l, f.floor) {
            let rr = Self::image_rect(l, f.floor, &bmp, tx, ty, scale);
            cv.image(&bmp, rr.0, rr.1, rr.2, rr.3, 0.9);
        }
        self.draw_markers(cv, s, l, &p, ms, false, f.difficulty.as_deref());
        self.spin = 0.0;
        cv.pop_transform();
        // a soft vignette so the edge reads as a lens, not a cut: the same at every drawing while the map stays where
        // it is on the screen, so drawn once and put down (a fifth of a drawing went into drawing it anew)
        let rim = Fill::Radial(c.0 as f32, c.1 as f32, r as f32, vec![(0.78, Rgba(8, 10, 18, 0)), (1.0, Rgba(8, 10, 18, 170))]);
        let kept = straight.and_then(|moved| {
            let key = format!("{:?} {moved:?} {:x} {:x} {:x}", cv.size(), c.0.to_bits(), c.1.to_bits(), r.to_bits());
            if !self.disc_rim.as_ref().is_some_and(|k| k.0 == key) {
                let (w, h) = cv.size();
                let mut alone = Canvas::new(w, h)?;
                alone.push_translate(f64::from(moved.0), f64::from(moved.1));
                alone.fill(ellipse(c.0, c.1, r, r), &rim);
                let (pix, part) = alone.finish_part();
                self.disc_rim = Some((key, Arc::new(pix), part));
            }
            self.disc_rim.as_ref().map(|k| (k.1.clone(), k.2))
        });
        match kept {
            Some((pix, part)) => {
                if part.is_some() {
                    cv.stamp(&pix, 0, 0, None, part);
                }
            }
            None => cv.fill(ellipse(c.0, c.1, r, r), &rim),
        }
        // the map turns with the heading, so the camera's cone turns with it
        self.view_cone(cv, s, c, f.camera.map(|cam| cam + turn), r * 0.45);
        self.player(cv, c, f.heading.map(|_| 0.0), 34.0 * ui, f.player_fresh);
        if clip.is_some() {
            cv.pop_layer();
        }
        cv.stroke(ellipse(c.0, c.1, r, r), Pen::new(Rgba(255, 255, 255, 170), 1.5 * ui));
        // north on the rim, where north now is
        let a = turn.to_radians();
        let n = (c.0 + a.sin() * r, c.1 - a.cos() * r);
        cv.draw(ellipse(n.0, n.1, 10.0 * ui, 10.0 * ui), Some(&Fill::Solid(DISC)), Some(Pen::new(DISC_RING, 1.2)));
        self.label(cv, &lang::t("N"), (n.0, n.1 - 8.0 * ui), Rgba::rgb(0xFF, 0x6B, 0x5E), 12.0 * ui, false);
        self.caption(cv, s, f, l, panel, ui, 0.0);
        cv.pop_layer();
    }

    /// What the radar and compass point at, honouring the layer toggles.
    fn targets(s: &Settings, l: &Layout) -> Vec<Target> {
        let mut t: Vec<Target> = vec![];
        if l.is_island() {
            for m in &l.markers {
                match m.kind.as_str() {
                    "entrance_main" if s.layer("doors") => t.push(("door_orange", m.img.clone(), color("orange"), 1.0)),
                    "entrance_side" if s.layer("doors") => t.push(("door_blue", m.img.clone(), color("blue"), 1.0)),
                    "boat" => t.push(("boat", m.img.clone(), BOAT, 1.1)),
                    "rare" if s.layer("legendary") => t.push(("treasure", m.img.clone(), color("legendary"), 0.9)),
                    _ => {}
                }
            }
            return t;
        }
        if s.layer("doors")
            && l.has_doors()
            && let (Some(b), Some(o)) = (l.blue(), l.orange())
        {
            t.push(("door_blue", b.img.clone(), color("blue"), 1.1));
            t.push(("door_orange", o.img.clone(), color("orange"), 1.0));
        }
        if s.layer("key") {
            for r in l.key_rooms() {
                t.push(("key", r.door.as_ref().map_or_else(|| r.img.clone(), |d| d.img.clone()), key_color(r), 1.2));
            }
        }
        if s.layer("challenge") {
            for r in l.rooms.iter().filter(|r| r.kind == "challenge") {
                t.push(("challenge", r.img.clone(), PALE, 1.0));
            }
            for r in l.boss_rooms() {
                t.push(("chest_gold", r.img.clone(), BOSS, 1.0));
            }
        }
        if s.layer("nest") {
            for m in l.markers.iter().filter(|m| m.kind == "nest") {
                t.push(("nest", m.img.clone(), color("nest"), 1.0));
            }
        }
        t
    }

    /// On the island only the nearest of each kind (the Sanctum's few are all kept).
    fn nearest(targets: &[Target], me: P2, island: bool) -> Vec<usize> {
        if !island {
            return (0..targets.len()).collect();
        }
        let mut best: HashMap<&str, usize> = HashMap::new();
        for (i, t) in targets.iter().enumerate() {
            let e = best.entry(t.0).or_insert(i);
            if dist(&t.1, me) < dist(&targets[*e].1, me) {
                *e = i;
            }
        }
        let mut v: Vec<usize> = best.into_values().collect();
        v.sort_unstable();
        v
    }

    /// Radar: a faint outline and what matters; anything out of range on the rim with an arrow and its distance.
    #[allow(clippy::too_many_arguments)]
    fn render_radar(&mut self, cv: &mut Canvas, s: &Settings, f: &OverlayFrame, l: &Layout, me: P2, panel: R, scale: f64, ms: f64, ui: f64) {
        let c = (panel.0 + panel.2 / 2.0, panel.1 + panel.3 / 2.0);
        let r = panel.2 / 2.0;
        let (tx, ty) = (c.0 - me.0 * scale, c.1 - me.1 * scale);
        let clip = ellipse(c.0, c.1, r, r);
        cv.push_opacity(self.mini_opacity(s));
        cv.fill(clip.clone(), &Fill::Solid(RADAR_FILL));
        if let Some(cl) = &clip {
            cv.push_clip(cl);
        }
        if l.is_island() {
            if let Some(bmp) = self.art(l, f.floor) {
                let rr = Self::image_rect(l, f.floor, &bmp, tx, ty, scale);
                cv.image(&bmp, rr.0, rr.1, rr.2, rr.3, 0.3);
            }
        } else if let Some(o) = self.outline(l, f.floor) {
            cv.picture(&o, tx, ty, f64::from(o.pix.width()) * scale, f64::from(o.pix.height()) * scale, 0.55);
        }
        // range rings with their distance in metres, and a crosshair
        let mpp = 1.0 / (scale * l.px_per_metre().max(1.0));
        for k in [1.0 / 3.0, 2.0 / 3.0] {
            cv.stroke(ellipse(c.0, c.1, r * k, r * k), Pen::new(RADAR_RING, 1.0));
            self.label(cv, &format!("{:.0} m", r * k * mpp), (c.0, c.1 - r * k - ui), Rgba(180, 230, 255, 150), 9.5 * ui, true);
        }
        cv.stroke(line((c.0 - r, c.1), (c.0 + r, c.1)), Pen::new(RADAR_RING, 1.0));
        cv.stroke(line((c.0, c.1 - r), (c.0, c.1 + r)), Pen::new(RADAR_RING, 1.0));
        if clip.is_some() {
            cv.pop_layer();
        }
        let icon = 36.0 * ms;
        let targets = Self::targets(s, l);
        let rim = Self::nearest(&targets, me, l.is_island());
        for (i, t) in targets.iter().enumerate() {
            let p = (t.1[0] * scale + tx, t.1[1] * scale + ty);
            let (dx, dy) = (p.0 - c.0, p.1 - c.1);
            let d = (dx * dx + dy * dy).sqrt();
            if d <= r - icon * 0.55 {
                self.icon(cv, t.0, p, icon * t.3, 1.0);
                continue;
            }
            if !rim.contains(&i) || d == 0.0 {
                continue;
            }
            // out of range: on the rim, pointing the way, with how far
            let metres = dist(&t.1, me) / l.px_per_metre().max(1.0);
            let (ux, uy) = (dx / d, dy / d);
            let at = (c.0 + ux * (r - icon * 0.45), c.1 + uy * (r - icon * 0.45));
            let tip = (c.0 + ux * (r + 9.0 * ui), c.1 + uy * (r + 9.0 * ui));
            let bl = (c.0 + ux * (r + ui) - uy * 6.0 * ui, c.1 + uy * (r + ui) + ux * 6.0 * ui);
            let br = (c.0 + ux * (r + ui) + uy * 6.0 * ui, c.1 + uy * (r + ui) - ux * 6.0 * ui);
            cv.draw(polygon(&[tip, bl, br]), Some(&Fill::Solid(t.2)), Some(Pen::new(Rgba::BLACK, ui)));
            self.icon(cv, t.0, at, icon * t.3 * 0.8, 0.95);
            self.label(cv, &format!("{metres:.0} m"), (at.0 - ux * icon * 0.55, at.1 - uy * icon * 0.55 + 4.0 * ui), t.2, 10.0 * ui, false);
        }
        self.view_cone(cv, s, c, f.camera, r * 0.45);
        self.player(cv, c, f.heading, 32.0 * ui, f.player_fresh);
        cv.stroke(ellipse(c.0, c.1, r, r), Pen::new(Rgba(120, 210, 255, 170), 1.5 * ui));
        self.label(cv, &lang::t("N"), (c.0, panel.1 + 4.0 * ui), Rgba::WHITE, 12.0 * ui, false);
        self.caption(cv, s, f, l, panel, ui, 0.0);
        cv.pop_layer();
    }

    /// Compass strip: the way you face in the middle, 90 degrees to each side, and where things are with distances.
    #[allow(clippy::too_many_arguments)]
    fn render_compass(&mut self, cv: &mut Canvas, s: &Settings, f: &OverlayFrame, l: &Layout, me: P2, panel: R, ui: f64) {
        let facing = f.heading.unwrap_or(0.0);
        let (cx, half) = (panel.0 + panel.2 / 2.0, panel.2 / 2.0);
        let ppd = half / 90.0;
        let rel = |b: f64| ((b - facing) % 360.0 + 540.0) % 360.0 - 180.0;
        cv.push_opacity(self.mini_opacity(s));
        let (k, clear) = (Rgba(0, 0, 0, 255), Rgba(0, 0, 0, 0));
        let (x0, x1) = (panel.0 as f32, (panel.0 + panel.2) as f32);
        cv.push_opacity_mask(&Fill::Linear((x0, 0.0), (x1, 0.0), vec![(0.0, clear), (0.12, k), (0.88, k), (1.0, clear)]), Some(panel));
        cv.fill(rounded_rect(panel.0, panel.1, panel.2, panel.3, panel.3 / 2.0), &Fill::Solid(PANEL_FILL));
        let bottom = panel.1 + panel.3;
        cv.stroke(line((panel.0, bottom - 1.0), (panel.0 + panel.2, bottom - 1.0)), Pen::new(Rgba(255, 255, 255, 120), ui));
        const NAMES: [&str; 8] = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"];
        for deg in (0..360).step_by(15) {
            let r = rel(f64::from(deg));
            if r.abs() > 90.0 {
                continue;
            }
            let x = cx + r * ppd;
            let major = deg % 45 == 0;
            cv.stroke(
                line((x, panel.1 + 4.0 * ui), (x, panel.1 + if major { 13.0 } else { 9.0 } * ui)),
                Pen::new(Rgba(255, 255, 255, if major { 200 } else { 110 }), if major { 2.0 } else { 1.0 } * ui),
            );
            if major {
                let col = if deg == 0 { Rgba::rgb(0xFF, 0x6B, 0x5E) } else { Rgba::WHITE };
                self.label(cv, &lang::t(NAMES[(deg / 45) as usize]), (x, panel.1 + 14.0 * ui), col, if deg % 90 == 0 { 13.0 } else { 10.5 } * ui, false);
            }
        }
        cv.pop_layer();
        // the way you face: a small marker in the middle
        let mark = polygon(&[(cx, panel.1 + 9.0 * ui), (cx - 6.0 * ui, panel.1 - ui), (cx + 6.0 * ui, panel.1 - ui)]);
        cv.draw(mark, Some(&Fill::Solid(color("player"))), Some(Pen::new(Rgba::BLACK, ui)));
        let icon = 26.0 * ui;
        let (mut pinned_left, mut pinned_right) = (0, 0);
        let mut rows: [Vec<f64>; 2] = [vec![], vec![]];
        let targets = Self::targets(s, l);
        let all: Vec<(usize, f64, f64)> = Self::nearest(&targets, me, l.is_island())
            .into_iter()
            .map(|i| {
                let t = &targets[i];
                (i, rel((t.1[0] - me.0).atan2(-(t.1[1] - me.1)).to_degrees()), dist(&t.1, me))
            })
            .collect();
        // nearest first for the pinned ones (they take the end slots), far to near otherwise
        let mut behind: Vec<_> = all.iter().filter(|x| x.1.abs() > 90.0).copied().collect();
        behind.sort_by(|a, b| a.2.total_cmp(&b.2));
        let mut ahead: Vec<_> = all.iter().filter(|x| x.1.abs() <= 90.0).copied().collect();
        ahead.sort_by(|a, b| b.2.total_cmp(&a.2));
        for (i, r, _) in behind.into_iter().chain(ahead) {
            let t = &targets[i];
            let is_behind = r.abs() > 90.0;
            let mut x = cx + r.clamp(-90.0, 90.0) * ppd;
            if is_behind {
                let n = if r > 0.0 {
                    pinned_right += 1;
                    pinned_right - 1
                } else {
                    pinned_left += 1;
                    pinned_left - 1
                };
                x -= r.signum() * icon * (0.6 + 1.5 * f64::from(n));
            }
            let p = (x, panel.1 + panel.3 * 0.66);
            let metres = dist(&t.1, me) / l.px_per_metre().max(1.0);
            self.icon(cv, t.0, p, icon * t.3, if is_behind { 0.6 } else { 1.0 });
            if is_behind && (if r > 0.0 { pinned_right } else { pinned_left }) == 1 {
                self.label(cv, if r > 0.0 { "›" } else { "‹" }, (x + r.signum() * icon * 0.75, p.1 - 12.0 * ui), Rgba::WHITE, 18.0 * ui, false);
            }
            // distances in up to two rows under the strip; one that fits neither is left out
            let lw = 34.0 * ui;
            let row = if !rows[0].iter().any(|o| (o - x).abs() < lw) {
                0
            } else if !rows[1].iter().any(|o| (o - x).abs() < lw) {
                1
            } else {
                continue;
            };
            rows[row].push(x);
            self.label(cv, &format!("{metres:.0} m"), (x, bottom + (2.0 + 12.0 * row as f64) * ui), t.2, 10.5 * ui, false);
        }
        let gap = if s.caption_position == "Above" { 0.0 } else { 28.0 * ui };
        self.caption(cv, s, f, l, panel, ui, gap);
        cv.pop_layer();
    }

    /// The line above or below a map panel: which Sanctum and the difficulty, as chosen in the settings.
    #[allow(clippy::too_many_arguments)]
    fn caption(&mut self, cv: &mut Canvas, s: &Settings, f: &OverlayFrame, l: &Layout, panel: R, ui: f64, gap: f64) {
        if s.caption_position == "Off" {
            return;
        }
        let mut parts = vec![];
        if s.caption_layout {
            parts.push(l.display_title());
        }
        if s.caption_difficulty
            && let Some(d) = f.difficulty.as_deref().filter(|d| !d.is_empty())
        {
            parts.push(lang::difficulty(Some(d)));
        }
        if parts.is_empty() {
            return;
        }
        let above = s.caption_position == "Above";
        let at = (panel.0 + panel.2 / 2.0, if above { panel.1 - 4.0 * ui - gap } else { panel.1 + panel.3 + 4.0 * ui + gap });
        self.label(cv, &parts.join("  ·  "), at, difficulty_color(f.difficulty.as_deref()), 13.0 * ui, above);
    }

    /// What of the game's picture is drawn on while placing: the map with what stands round it, and the box with the
    /// hint and the buttons. The window is no larger than that (window.rs).
    pub fn placing_part(&self, s: &Settings) -> R {
        let (cw, ch, ui) = self.placed_on();
        let (panel, m) = (self.placed_panel(s), LABELS_ROUND * ui);
        let (b, _, _) = self.hint_box(panel, placed_style(s), ui);
        let (x0, y0) = ((panel.0 - m).min(b.0 - ui).max(0.0).floor(), (panel.1 - m).min(b.1 - ui).max(0.0).floor());
        let (x1, y1) = ((panel.0 + panel.2 + m).max(b.0 + b.2 + ui).min(cw), (panel.1 + panel.3 + m).max(b.1 + b.3 + ui).min(ch));
        // (in steps: while a corner is pulled the next picture then mostly has the size of the last, and goes where that was
        // in memory: 5 to 15 ms less at every step at 4K)
        let step = |v: f64, most: f64| ((v / 64.0).ceil() * 64.0).clamp(1.0, most);
        let (w, h) = (step(x1 - x0, cw), step(y1 - y0, ch));
        (x0.min(cw - w), y0.min(ch - h), w, h)
    }

    /// Where the box with the hint and the buttons goes while placing (under the map, or over it where there is no room;
    /// clear of the frame's corners, which the mouse can take hold of from outside too), the hint, and its size.
    pub fn hint_box(&self, panel: R, style: &str, ui: f64) -> (R, String, (f64, f64)) {
        let hint = format!(
            "{} · {}",
            lang::t(if style == "Compass" { "Drag to move · pull a corner or scroll to change width" } else { "Drag to move · pull a corner or scroll to resize" }),
            lang::t("Enter = done, Esc = cancel")
        );
        let (tw, th) = text::measure(&hint, 13.0 * ui);
        let row_w = (tw + 24.0 * ui).max(3.0 * BUTTON.0 * ui + 2.0 * BUTTON.2 * ui + 24.0 * ui);
        let box_h = th + BUTTON.1 * ui + 26.0 * ui;
        let (cw, ch, _) = self.placed_on();
        // (under the compass are its distances and then the caption)
        let gap = (if style == "Compass" { 56.0 } else { 36.0 } * ui).max(corner_reach(panel, ui) + 4.0);
        let mut top = panel.1 + panel.3 + gap;
        if top + box_h > ch - 8.0 * ui {
            top = panel.1 - box_h - gap; // no room below: above
        }
        let left = (panel.0 + panel.2 / 2.0 - row_w / 2.0).clamp(8.0 * ui, (8.0 * ui).max(cw - row_w - 8.0 * ui));
        ((left, top, row_w, box_h), hint, (tw, th))
    }

    /// The frame round a map that is being placed: a thin line round its square (a round map's too) and a mark at each
    /// corner, which can be pulled. On whole pixels, so that a line is as sharp on every side.
    fn placing_frame(cv: &mut Canvas, panel: R, ui: f64) {
        let mut cover = |x0: f64, y0: f64, x1: f64, y1: f64, a: u8| cv.fill(rounded_rect(x0, y0, x1 - x0, y1 - y0, 0.0), &Fill::Solid(FRAME.with_alpha(a)));
        // (the staying corner's place comes out of a sum that is off by next to nothing: it is not to waver at a half)
        let edge = |v: f64| (v + 1e-4).round();
        let (left, top, right, foot) = (edge(panel.0), edge(panel.1), edge(panel.0 + panel.2), edge(panel.1 + panel.3));
        // The window takes the mouse only where something is drawn, and a round map leaves its corners empty: the least
        // there is, over the whole square and a little round it, and as far round each corner as the mouse has it by it.
        let (out, reach) = (around(ui).ceil() + 1.0, corner_reach(panel, ui).ceil() + 1.0);
        cover(left - out, top - out, right + out, foot + out, LEAST);
        for (x, y) in [(left, top), (right, top), (left, foot), (right, foot)] {
            cover(x - reach, y - reach, x + reach, y + reach, LEAST);
        }
        let thin = (0.9 * ui).round().max(1.0);
        cover(left, top, right, top + thin, 179);
        cover(left, foot - thin, right, foot, 179);
        cover(left, top + thin, left + thin, foot - thin, 179);
        cover(right - thin, top + thin, right, foot - thin, 179);
        let (thick, long) = ((2.8 * ui).round().max(3.0), (17.6 * ui).round().max(12.0));
        let (long_x, long_y) = (long.min(((right - left) / 3.0).floor()), long.min(((foot - top) / 3.0).floor()));
        for (x, dx) in [(left, 1.0), (right, -1.0)] {
            for (y, dy) in [(top, 1.0), (foot, -1.0)] {
                let mut mark = |w: f64, h: f64| cover(x.min(x + dx * w), y.min(y + dy * h), x.max(x + dx * w), y.max(y + dy * h), 255);
                mark(long_x, thick);
                mark(thick, long_y);
            }
        }
    }

    /// While placing: the frame, the hint, and Done / Reset / Cancel.
    fn placement_chrome(&mut self, cv: &mut Canvas, panel: R, style: &str, ui: f64) {
        Self::placing_frame(cv, panel, ui);
        let accent = Rgba::rgb(0x4D, 0xD8, 0xFF);
        let ((left, top, row_w, box_h), hint, (tw, th)) = self.hint_box(panel, style, ui);
        let (bw, bh, gap) = (BUTTON.0 * ui, BUTTON.1 * ui, BUTTON.2 * ui);
        cv.draw(rounded_rect(left, top, row_w, box_h, 10.0 * ui), Some(&Fill::Solid(Rgba(14, 17, 28, 235))), Some(Pen::new(Rgba(255, 255, 255, 90), ui)));
        Self::plain_text(cv, &hint, left + (row_w - tw) / 2.0, top + 8.0 * ui, 13.0 * ui, Rgba::WHITE);
        let (by, bx) = (top + th + 16.0 * ui, left + (row_w - (3.0 * bw + 2.0 * gap)) / 2.0);
        self.done_button = Self::button(cv, (bx, by, bw, bh), &lang::t("Done"), accent, true, ui);
        self.reset_button = Self::button(cv, (bx + bw + gap, by, bw, bh), &lang::t("Reset"), accent, false, ui);
        self.cancel_button = Self::button(cv, (bx + 2.0 * (bw + gap), by, bw, bh), &lang::t("Cancel"), accent, false, ui);
    }

    fn button(cv: &mut Canvas, r: R, label: &str, accent: Rgba, primary: bool, ui: f64) -> R {
        cv.fill(rounded_rect(r.0, r.1, r.2, r.3, 7.0 * ui), &Fill::Solid(if primary { accent } else { Rgba::rgb(40, 45, 62) }));
        let (tw, th) = text::measure(label, 13.0 * ui);
        Self::plain_text(cv, label, r.0 + (r.2 - tw) / 2.0, r.1 + (r.3 - th) / 2.0, 13.0 * ui, if primary { Rgba::rgb(8, 20, 30) } else { Rgba::WHITE });
        r
    }

    fn plain_text(cv: &mut Canvas, s: &str, x: f64, y: f64, size: f64, c: Rgba) {
        if let Some(p) = text::path_at(s, size, x, y) {
            cv.text_path(&p, c, None);
        }
    }

    /// Doors, key rooms, the challenge room, boss rooms, nests and loot with the game's own map icons. `difficulty`:
    /// the run's, as far as the helper knows it (a spot that is only one on some difficulties is left out on another).
    #[allow(clippy::too_many_arguments)]
    fn draw_markers(&mut self, cv: &mut Canvas, s: &Settings, l: &Layout, p: &dyn Fn(&[f64]) -> P2, ms: f64, labels: bool, difficulty: Option<&str>) {
        // (a difficulty this Sanctum is in no pool of is a reading left from an earlier run: as good as none)
        let difficulty = l.marks_difficulty(difficulty);
        let icon = 36.0 * ms;
        // (the Tide Pearl Altars' names, under everything else: there are up to twelve of them, and a nest's name or the
        // challenge room's stays whole; their icons come after the loot)
        if labels && s.layer("altar") {
            for m in l.markers.iter().filter(|m| m.kind == "altar") {
                let q = p(&m.img);
                self.label(cv, &lang::term("TidePearlAltar", Some(&m.name)), (q.0, q.1 + icon * 0.55), TIDE, 11.0 * ms, false);
            }
        }
        if s.layer("key") {
            for r in l.key_rooms() {
                let kc = key_color(r);
                let key_name = lang::t(match r.door.as_ref().map(|d| d.color.as_str()) {
                    _ if r.portal => "Key room, by portal only",
                    Some("purple") => "Purple key door",
                    Some("blue") => "Blue key door",
                    _ => "Gold key door",
                });
                let (a, b) = match &r.img_rect {
                    Some(q) if q.len() == 4 => (p(&[q[0], q[1]]), p(&[q[2], q[3]])),
                    _ => {
                        // older data: frame the room by its contents (plus ~3 m)
                        let mut inside: Vec<&Vec<f64>> = l.markers.iter().filter(|m| m.room == r.id).map(|m| &m.img).collect();
                        inside.push(&r.img);
                        let pad = 18.0 + if inside.len() == 1 { 30.0 } else { 0.0 };
                        let (mnx, mny) = (inside.iter().map(|q| q[0]).fold(f64::MAX, f64::min), inside.iter().map(|q| q[1]).fold(f64::MAX, f64::min));
                        let (mxx, mxy) = (inside.iter().map(|q| q[0]).fold(f64::MIN, f64::max), inside.iter().map(|q| q[1]).fold(f64::MIN, f64::max));
                        (p(&[mnx - pad, mny - pad]), p(&[mxx + pad, mxy + pad]))
                    }
                };
                let rr = (a.0.min(b.0), a.1.min(b.1), (b.0 - a.0).abs(), (b.1 - a.1).abs());
                cv.draw(rounded_rect(rr.0, rr.1, rr.2, rr.3, 6.0), Some(&Fill::Solid(kc.with_alpha(28))), Some(Pen::new(kc.with_alpha(220), (2.5 * ms).max(2.0)).dashed()));
                let at = r.door.as_ref().map_or(((a.0 + b.0) / 2.0, a.1.min(b.1)), |d| p(&d.img));
                self.icon(cv, "key", at, icon * 1.3, 1.0);
                if labels {
                    self.label(cv, &key_name, (at.0, at.1 - icon * 0.6), kc, 13.0 * ms, true);
                }
            }
        }
        if s.layer("challenge") {
            for r in l.rooms.iter().filter(|r| r.kind == "challenge") {
                let c = p(&r.img);
                self.icon(cv, "challenge", c, icon * 1.05, 1.0);
                if labels {
                    self.label(cv, &lang::term("Challenge", Some("Limited-Time Challenge")), (c.0, c.1 + icon * 0.6), PALE, 12.0 * ms, false);
                }
            }
        }
        // a boss room (Level_Room_30_BOSS and Level_Room_30_BOSS_002: 30 m square), framed as key rooms are, under the
        // Challenge layer
        if s.layer("challenge") {
            for r in l.boss_rooms() {
                let Some(q) = l.room_rect(r) else { continue };
                let (a, b) = (p(&[q[0], q[1]]), p(&[q[2], q[3]]));
                let rr = (a.0.min(b.0), a.1.min(b.1), (b.0 - a.0).abs(), (b.1 - a.1).abs());
                cv.draw(rounded_rect(rr.0, rr.1, rr.2, rr.3, 6.0), Some(&Fill::Solid(BOSS.with_alpha(28))), Some(Pen::new(BOSS.with_alpha(220), (2.5 * ms).max(2.0)).dashed()));
                if labels {
                    self.label(cv, &lang::t("Boss room"), ((a.0 + b.0) / 2.0, a.1.min(b.1) - 2.0 * ms), BOSS, 13.0 * ms, true);
                }
            }
        }
        // loot, small first so the important ones draw on top
        for kind in ["pile", "pot", "mound", "simple", "exquisite", "luxurious", "legendary", "nest"] {
            if !s.layer(kind) {
                continue;
            }
            for m in l.markers.iter().filter(|m| m.kind == kind) {
                let q = p(&m.img);
                match kind {
                    "nest" => {
                        self.icon(cv, "nest", q, icon * 1.1, 1.0);
                        if labels {
                            self.label(cv, &lang::term("EggNest", Some("Nest")), (q.0, q.1 + icon * 0.55), color("nest"), 12.0 * ms, false);
                        }
                    }
                    "legendary" => {
                        // always there in a key room or the boss room (its one spawner of it has no alternative);
                        // elsewhere only a chance
                        let sure = l.sure_room(m.room);
                        self.icon(cv, "chest_gold", q, if sure { icon } else { icon * 0.72 }, if sure { 1.0 } else { 0.8 });
                        if sure && labels {
                            self.label(cv, &lang::t("Legendary"), (q.0, q.1 + icon * 0.5), color("legendary"), 11.0 * ms, false);
                        }
                    }
                    "luxurious" => self.icon(cv, "chest_purple", q, icon * 0.75, 1.0),
                    "exquisite" => self.icon(cv, "chest_blue", q, icon * 0.62, 1.0),
                    "simple" => self.icon(cv, "chest_white", q, icon * 0.52, 1.0),
                    _ => self.icon(cv, "chest", q, icon * 0.45, 0.85),
                }
            }
        }
        // The Tide Pearl Altars (Sanctums 71 to 80): each a fixed object of its room. The game has no picture of one for
        // a map: the icon is aniilogs.app's own drawing. Under the spots that are only possible, whose rings are wider.
        if s.layer("altar") {
            for m in l.markers.iter().filter(|m| m.kind == "altar") {
                let q = p(&m.img);
                self.icon(cv, "altar", q, icon, 1.0);
            }
        }
        // Where a Lucky Pouchwisp can appear (the game's update of 24 Dec 2026: in rooms of the Crystal Cavern, Sanctums
        // 71 to 80). Each of a room's monster packs has its own spawner of it and the game picks one pack for a run
        // (not in its files which): every spot is only possible, drawn as the possible portals are. A spot whose
        // spawners are all Chaos only is left out on a run the helper knows is not on Chaos, and says so while the
        // difficulty is not known. Over the loot and under the possible portals: one is often a few metres away, and
        // its key stays whole.
        let lucky_ring = icon * 0.62;
        if s.layer("lucky") {
            for m in l.markers.iter().filter(|m| m.kind == "lucky" && m.possible_on(difficulty)) {
                let q = p(&m.img);
                let c = if m.underwater { WATER } else { LUCKY };
                // (a spot off the canvas costs nothing: the on-screen maps show a small part of the Sanctum)
                if cv.near_view(q.0, q.1, lucky_ring + 2.0 * ms) {
                    cv.draw(ellipse(q.0, q.1, lucky_ring, lucky_ring), Some(&Fill::Solid(c.with_alpha(46))), Some(Pen::new(c.with_alpha(235), (2.0 * ms).max(1.5)).dashed()));
                    self.icon(cv, "lucky", q, lucky_ring * 1.7, 1.0);
                }
            }
        }
        // (over the loot, so a spot beside a nest still shows)
        // Season 2: where a portal to a key room off the corridors can appear, and where that room's exit portal stands.
        // Which of the spots get a portal the game decides for each run (not in its files): every one is only possible
        if s.layer("key") {
            for m in l.markers.iter().filter(|m| m.kind == "key_portal" || m.kind == "key_exit") {
                let q = p(&m.img);
                let exit = m.kind == "key_exit";
                let c = if m.underwater { WATER } else { color("key") };
                let r = icon * if exit { 0.45 } else { 0.62 };
                cv.draw(ellipse(q.0, q.1, r, r), Some(&Fill::Solid(c.with_alpha(46))), Some(Pen::new(c.with_alpha(235), (2.0 * ms).max(1.5)).dashed()));
                self.icon(cv, "key", q, r * 1.3, if exit { 0.6 } else { 0.95 });
                if labels {
                    let name = if exit { "Key room exit" } else if m.underwater { "Possible key room portal (underwater)" } else { "Possible key room portal" };
                    self.label(cv, &lang::t(name), (q.0, q.1 + r + 6.0 * ms), c, 11.0 * ms, false);
                }
            }
        }
        // (a Lucky Pouchwisp spot's label, over the possible portals: a portal's ring across it cut it in half. Above
        // its ring, where the portal beside it has its own below.)
        if labels && s.layer("lucky") {
            for m in l.markers.iter().filter(|m| m.kind == "lucky" && m.possible_on(difficulty)) {
                let q = p(&m.img);
                let c = if m.underwater { WATER } else { LUCKY };
                self.label_kept(cv, &lucky_label(m, difficulty), (q.0, q.1 - lucky_ring - 5.0 * ms), c, 11.0 * ms, true);
            }
        }
        if s.layer("doors")
            && l.has_doors()
            && let (Some(o), Some(b)) = (l.orange(), l.blue())
        {
            self.door(cv, "door_orange", p(&o.img), color("orange"), &lang::t("Orange door"), icon, ms);
            self.door(cv, "door_blue", p(&b.img), color("blue"), &lang::t("Blue door"), icon, ms);
        }
        // island marks: Sanctum entrances, the Egg Boat, rare chests, places
        for m in &l.markers {
            let q = p(&m.img);
            match m.kind.as_str() {
                "entrance_main" if s.layer("doors") => {
                    self.icon(cv, "door_orange", q, icon, 1.0);
                    if labels {
                        self.label(cv, &lang::t("Main entrance"), (q.0, q.1 + icon * 0.6), color("orange"), 12.0 * ms, false);
                    }
                }
                "entrance_side" if s.layer("doors") => {
                    self.icon(cv, "door_blue", q, icon, 1.0);
                    if labels {
                        self.label(cv, &lang::t("Side entrance"), (q.0, q.1 + icon * 0.6), color("blue"), 12.0 * ms, false);
                    }
                }
                "boat" => {
                    self.icon(cv, "boat", q, icon * 1.1, 1.0);
                    if labels {
                        self.label(cv, &lang::term("EggBoat", Some("Egg Boat")), (q.0, q.1 + icon * 0.65), BOAT, 13.0 * ms, false);
                    }
                }
                "rare" if s.layer("legendary") => {
                    self.icon(cv, "treasure", q, icon * 0.9, 1.0);
                    if labels {
                        self.label(cv, &lang::t("Rare chest"), (q.0, q.1 + icon * 0.55), color("legendary"), 11.0 * ms, false);
                    }
                }
                "area" if labels => self.label(cv, &lang::t(&m.name), q, Rgba::rgb(0xF2, 0xEE, 0xE0), 14.0 * ms, true),
                _ => {}
            }
        }
    }

    /// An icon centred on c, fitted into a size x size box; icons without their own backing sit on a dark disc (the
    /// doors', the key's and the altar's have one; the Lucky Pouchwisp's face has its dashed ring).
    fn icon(&mut self, cv: &mut Canvas, name: &str, c: P2, size: f64, opacity: f64) {
        if !cv.near_view(c.0, c.1, size) {
            return;
        }
        let spun = self.spin != 0.0;
        if spun {
            cv.push_rotate(self.spin, c.0, c.1);
        }
        let mut size = size;
        // (the Lucky Pouchwisp's face fills the ring it is drawn in)
        if !name.starts_with("door_") && name != "key" && name != "lucky" && name != "altar" {
            // (faded by its colours' alpha rather than a layer of its own: a whole-canvas layer per faded loot mark
            // was most of a frame)
            let fade = |c: Rgba| c.with_alpha((f64::from(c.3) * opacity).round() as u8);
            cv.draw(ellipse(c.0, c.1, size * 0.56, size * 0.56), Some(&Fill::Solid(fade(DISC))), Some(Pen::new(fade(DISC_RING), 1.2)));
            size *= if name.starts_with("chest_") { 0.9 } else { 0.78 };
        }
        match self.icon_image(name) {
            None => cv.fill(ellipse(c.0, c.1, size / 4.0, size / 4.0), &Fill::Solid(Rgba::WHITE)),
            Some(bmp) => {
                let k = size / f64::from(bmp.width().max(bmp.height()));
                let (w, h) = (f64::from(bmp.width()) * k, f64::from(bmp.height()) * k);
                cv.image(&bmp, c.0 - w / 2.0, c.1 - h / 2.0, w, h, opacity);
            }
        }
        if spun {
            cv.pop_transform();
        }
    }

    /// Where the camera looks: a soft white wedge (80 degrees, fading out with distance).
    fn view_cone(&self, cv: &mut Canvas, s: &Settings, p: P2, camera: Option<f64>, length: f64) {
        let Some(deg) = camera.filter(|_| s.show_view_cone) else { return };
        let half = 40f64.to_radians();
        let a = deg.to_radians();
        let at = |ang: f64| (p.0 + ang.sin() * length, p.1 - ang.cos() * length);
        let mut pts = vec![p];
        for i in 0..=24 {
            pts.push(at(a - half + 2.0 * half * f64::from(i) / 24.0));
        }
        let w = Rgba(255, 255, 255, 0);
        let fill = Fill::Radial(p.0 as f32, p.1 as f32, length as f32, vec![(0.0, w.with_alpha(165)), (0.55, w.with_alpha(95)), (1.0, w)]);
        cv.fill(polygon(&pts), &fill);
    }

    /// The player: the game's own minimap arrow turned the way they face (a plain marker while that isn't known).
    fn player(&mut self, cv: &mut Canvas, p: P2, heading: Option<f64>, size: f64, fresh: bool) {
        if self.egg
            && let Some(egg) = self.icon_image("egg_marker")
        {
            let w = size * 0.95;
            cv.image(&egg, p.0 - w / 2.0, p.1 - w / 2.0, w, w, 1.0);
            return;
        }
        let arrow = self.icon_image("player_arrow");
        match (arrow, heading) {
            (Some(arrow), Some(h)) => {
                cv.push_rotate(h, p.0, p.1);
                cv.image(&arrow, p.0 - size / 2.0, p.1 - size / 2.0, size, size, if fresh { 1.0 } else { 0.55 });
                cv.pop_transform();
            }
            _ => {
                let c = color("player");
                let a = if fresh { 255 } else { 120 };
                cv.fill(ellipse(p.0, p.1, size * 0.6, size * 0.6), &Fill::Solid(c.with_alpha(a / 3)));
                cv.draw(ellipse(p.0, p.1, size * 0.25, size * 0.25), Some(&Fill::Solid(c.with_alpha(a))), Some(Pen::new(Rgba::BLACK, size * 0.08)));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn door(&mut self, cv: &mut Canvas, icon: &str, p: P2, c: Rgba, label: &str, size: f64, ms: f64) {
        if !cv.near_view(p.0, p.1, size * 2.0 + 13.0 * ms * label.chars().count() as f64) {
            return;
        }
        // a ring around the game's own door icon so it stands out above the map art
        cv.stroke(ellipse(p.0, p.1, size * 0.72, size * 0.72), Pen::new(c.with_alpha(200), 3.0 * ms));
        self.icon(cv, icon, p, size * 1.15, 1.0);
        self.label(cv, label, (p.0, p.1 + size * 0.78), c, 13.0 * ms, false);
    }

    /// A label centred on x, its top at y (its bottom when `above`), with a dark outline: put down from the picture
    /// kept of it (`label_kept`).
    fn label(&mut self, cv: &mut Canvas, s: &str, at: P2, c: Rgba, size: f64, above: bool) {
        if LABELS.get() == Labels::AsBefore {
            return self.label_text(cv, s, at, c, size, above);
        }
        self.label_kept(cv, s, at, c, size, above)
    }

    /// A label drawn as outlined text, wherever it falls between pixels: how every label was drawn in every drawing
    /// until 1.0.27, and how one still is on a canvas that scales (none does today).
    fn label_text(&mut self, cv: &mut Canvas, s: &str, at: P2, c: Rgba, size: f64, above: bool) {
        let size = size.max(9.0);
        if !cv.near_view(at.0, at.1, size * (s.chars().count() as f64 + 2.0)) {
            return;
        }
        self.labels_put += 1;
        Self::text_at(cv, self.spin, s, at, c, size, above);
    }

    fn text_at(cv: &mut Canvas, spin: f64, s: &str, at: P2, c: Rgba, size: f64, above: bool) {
        let Some((path, _, _)) = text::label_path(s, size, above) else { return };
        let spun = spin != 0.0;
        if spun {
            cv.push_rotate(spin, at.0, at.1);
        }
        cv.push_translate(at.0, at.1);
        cv.text_path(&path, c, Some((Rgba(0, 0, 0, 220), outline(size))));
        cv.pop_transform();
        if spun {
            cv.pop_transform();
        }
    }

    /// A label drawn once as a small picture of its own and put down from then on, on whole pixels (at most half a
    /// pixel from where `label_text` draws it). The outlined text was most of what a labelled mark cost in a drawing,
    /// each time: 0.29 ms a label at 4K and 0.2 ms at 1080p, a fifth of a drawing of the full map at 4K and more than
    /// a third at 1080p. Putting its picture down is 0.016 ms and 0.005 ms; the first time, when the picture is made,
    /// it is 0.006 ms more than the text was (tests/draw_profile.rs `what_the_labels_cost`).
    ///
    /// Wherever the label stands upright and at its own size on the canvas: one that only moves, and the round map's
    /// turned part, whose marks are turned back by as much (the doors' labels). On a canvas that scales it is drawn as
    /// `label_text` draws it.
    ///
    /// Kept by the text, its size, its colour and its side, so a label that changes (a distance on the radar, the
    /// caption on another difficulty) is another picture; `KeptLabels` says how many are kept.
    fn label_kept(&mut self, cv: &mut Canvas, s: &str, at: P2, c: Rgba, size: f64, above: bool) {
        let size = size.max(9.0);
        let spin = self.spin;
        let Some(on) = cv.upright_at(at.0, at.1, spin) else { return self.label_text(cv, s, at, c, size, above) };
        if !cv.near_view(at.0, at.1, size * (s.chars().count() as f64 + 2.0)) {
            return;
        }
        self.labels_put += 1;
        let key = (s.to_string(), size.to_bits(), (c.0, c.1, c.2, c.3), above);
        self.labels.clock += 1;
        if !self.labels.by.contains_key(&key) {
            self.labels.keep(key.clone(), label_picture(s, size, c, above));
            self.labels_made += 1;
        }
        let now = self.labels.clock;
        let Some(kept) = self.labels.by.get_mut(&key) else { return };
        kept.used = now;
        match &kept.what {
            Kept::Picture(pix, corner) => {
                // the picture's corner on the canvas, to a whole pixel
                let (x, y) = ((on.0 + corner.0).round(), (on.1 + corner.1).round());
                if LABELS.get() == Labels::AsTextOnWholePixels {
                    // (the text itself, its place on the canvas where the picture has it)
                    if let Some((path, _, _)) = text::label_path(s, size, above) {
                        cv.push_moved(x - corner.0, y - corner.1);
                        cv.text_path(&path, c, Some((Rgba(0, 0, 0, 220), outline(size))));
                        cv.pop_transform();
                    }
                } else {
                    cv.stamp(pix, x as i32, y as i32, None, None);
                }
            }
            Kept::Nothing => {}
            Kept::Text => Self::text_at(cv, spin, s, at, c, size, above),
        }
    }

    fn legend(&mut self, cv: &mut Canvas, f: &OverlayFrame, l: &Layout, ui: f64, aligned: bool) {
        let count = |n: usize, one: &str, many: &str| if n == 1 { lang::t(one) } else { lang::f(many, &[&n]) };
        let first = format!("{}{}", l.display_title(), f.difficulty.as_deref().map_or(String::new(), |d| format!("  ·  {}", lang::difficulty(Some(d)))));
        let second = if l.is_island() {
            lang::f("Sanctum entrances: orange = main, blue = side  ·  {0} to escape", &[&lang::term("EggBoat", Some("Egg Boat"))])
        } else {
            format!(
                "{}  ·  {}  ·  {}",
                lang::f("Blue door to the {0}", &[&lang::t(l.compass())]),
                count(l.key_rooms().count(), "1 key room", "{0} key rooms"),
                count(l.nest_count(), "1 possible nest", "{0} possible nests")
            )
        };
        let mut lines = vec![(first, color("key")), (second, Rgba::WHITE)];
        if !aligned && !self.preview {
            lines.push((lang::t("Not lined up: open the full map (M) and hold the key again"), Rgba::rgb(0xFF, 0xB0, 0x60)));
        }
        let size = 15.0 * ui;
        let mut y = 18.0 * ui;
        let sizes: Vec<(f64, f64)> = lines.iter().map(|l| text::measure(&l.0, size)).collect();
        let w = sizes.iter().map(|s| s.0).fold(0.0, f64::max);
        let h: f64 = sizes.iter().map(|s| s.1 + 3.0 * ui).sum();
        // top centre: the game's map keeps its title top-left and zoom bar on the left
        let x = if self.preview { 22.0 * ui } else { (f64::from(f.client.2) - w) / 2.0 };
        cv.fill(rounded_rect(x - 12.0 * ui, y - 8.0 * ui, w + 24.0 * ui, h + 14.0 * ui, 10.0), &Fill::Solid(Rgba(10, 12, 20, 185)));
        for ((t, c), (_, lh)) in lines.iter().zip(sizes) {
            Self::plain_text(cv, t, x, y, size, *c);
            y += lh + 3.0 * ui;
        }
    }

    fn banner(&mut self, cv: &mut Canvas, f: &OverlayFrame, ui: f64, t: &str) {
        let (tw, th) = text::measure(t, 16.0 * ui);
        let (x, y) = ((f64::from(f.client.2) - tw) / 2.0, 90.0 * ui);
        cv.fill(rounded_rect(x - 16.0 * ui, y - 10.0 * ui, tw + 32.0 * ui, th + 20.0 * ui, 10.0), &Fill::Solid(Rgba(10, 12, 20, 200)));
        Self::plain_text(cv, t, x, y, 16.0 * ui, Rgba::WHITE);
    }
}
