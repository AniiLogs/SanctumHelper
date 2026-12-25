//! Reading the game's maps: the layout art prepared for matching, where the player is on the minimap (Sanctum and
//! island), which layout the open map shows and where (from its door icons), the map's exact placement (from its
//! explored floor), the game's own icons, and which way the player faces. Port of `Vision.cs` with every Dev switch
//! off (Sanctum Helper's default). The ORB matcher (MapMatcher) is in `features.rs`.

use crate::exact::{self, Look, Sheet, Small};
use crate::cv::{self, Interp, Mat, MatF};
use crate::cv2::{self, Kernel, Masked};
use crate::layout_db::{Layout, LayoutDb};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub type P2 = (f64, f64);

// The time made-up walks are followed at (measure.rs).
#[cfg(test)]
thread_local!(pub static CLOCK: std::cell::Cell<Option<f64>> = const { std::cell::Cell::new(None) });

pub(crate) fn now() -> f64 {
    #[cfg(test)]
    if let Some(t) = CLOCK.get() {
        return t;
    }
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// What the colours of the map say of a look at the minimap (exact.rs).
#[derive(Clone, Copy)]
enum Colours {
    /// The player's place, pinned down by what shows.
    Pinned(P2),
    /// The map fits, but what shows doesn't tell one place from the next: nothing is said.
    Unpinned,
    /// Nothing to go by: no minimap, too little of the map on it, or its colours fit nowhere.
    Blind,
}

/// The colours have pinned a place on this screen: they read it right, and the shapes and the likeness (as before
/// 1.0.18, right less often and at times wrong) no longer stand in where the colours say nothing.
static PROVEN: AtomicBool = AtomicBool::new(false);

/// The colours have pinned a place on this screen (since the helper started).
pub(crate) fn colours_proven() -> bool {
    PROVEN.load(Ordering::Relaxed)
}

/// For measure.rs: as on a screen where the colours have pinned a place, or not yet.
#[cfg(test)]
pub(crate) fn prove_colours(proven: bool) {
    PROVEN.store(proven, Ordering::Relaxed);
}

/// Lost for this long on the island, all of it is searched (seconds); a place put from outside is right to this many
/// art pixels (in a Sanctum, on the island); nobody gets further in a second (art pixels); a search that reaches this
/// far in a Sanctum goes over all of it.
const LOST: f64 = 3.0;
const WHOLE: f64 = 1100.0;
/// A pinned place this many art pixels from where the player was expected is taken as it is.
const TURNED: f64 = 5.0;
const SEEDED: f64 = 40.0;
/// Against another room built and turned like the one a found place is in, the place must fit this many times
/// better: two such rooms differ by what lies around them and by what the picture is off by itself, which reached 1.18
/// (measure.rs `portals`: wrong looks at 1.06, 1.12 and 1.18, none at 1.25 on three sets).
const TWINS: f64 = 1.25;
/// A player last pinned within this many art pixels of a key room portal's spot (or its exit) may have gone through
/// it: looked for this far around the places it leads to.
const PORTAL_NEAR: f64 = 70.0;
const I_SEEDED: f64 = 60.0;
const FASTEST: f64 = 100.0;
const FASTEST_RIDE: f64 = 80.0;

/// Where a layout's map image sits on screen: screen = image * scale + (tx, ty), in client pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct MapPose {
    pub layout: i64,
    pub scale: f64,
    pub tx: f64,
    pub ty: f64,
    pub inliers: i64,
    pub rotation: f64,
}

impl MapPose {
    pub fn to_screen(&self, ix: f64, iy: f64) -> P2 {
        (ix * self.scale + self.tx, iy * self.scale + self.ty)
    }
}

/// The game's interface in a client, (x, y, w, h): from edge to edge of the window. On one wider than 16:9 (21:9
/// monitors) it is sized by the window's height and stays pinned to the window's own edges, the minimap at the left one
/// and the party at the right one; on a narrower one it is sized by the width and kept to the top.
pub fn hud(w: usize, h: usize) -> (usize, usize, usize, usize) {
    (0, 0, w, h.min((w as f64 * 9.0 / 16.0).round() as usize))
}

pub fn ui_scale(w: usize, h: usize) -> f64 {
    hud(w, h).3 as f64 / 1080.0
}

/// A PNG as OpenCV's IMREAD_UNCHANGED gives it: BGR or BGRA (8 bits).
pub fn imread(path: &Path) -> Option<Mat> {
    let mut d = png::Decoder::new(std::fs::File::open(path).ok()?);
    d.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = d.read_info().ok()?;
    let mut buf = vec![0; r.output_buffer_size()];
    let info = r.next_frame(&mut buf).ok()?;
    let (w, h) = (info.width as usize, info.height as usize);
    buf.truncate(info.buffer_size());
    // (red and blue change places where the picture lies: a map's picture is 16 MB, the island's 100)
    let (c, out): (usize, Vec<u8>) = match info.color_type {
        png::ColorType::Rgba => {
            buf.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
            (4, buf)
        }
        png::ColorType::Rgb => {
            buf.chunks_exact_mut(3).for_each(|p| p.swap(0, 2));
            (3, buf)
        }
        png::ColorType::GrayscaleAlpha => (4, buf.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect()),
        _ => (1, buf),
    };
    Some(Mat { w, h, c, data: out })
}

/// The map art prepared for matching: on the dark panel the game draws it on (gray and color), and its alpha.
pub struct MapArt {
    pub gray: Mat,
    pub alpha: Mat,
    path: PathBuf,
    pad: (usize, usize),
    bgr: Mutex<Option<Arc<Mat>>>,
}

/// A colour at an alpha on the dark panel: (channel - 20) * alpha / 255 + 20, rounded.
fn on_panel(c: u8, a: u8) -> u8 {
    let s = (1.0 / 255.0) as f32;
    ((f32::from(c) - 20.0) * (f32::from(a) * s) + 20.0).round_ties_even().clamp(0.0, 255.0) as u8
}

/// `on_panel` of every colour at every alpha ([alpha][colour]), worked out once: the same numbers, read instead of
/// rounded again for each of a map's millions of pixels (the island's art took two seconds that way, each run).
static ON_PANEL: std::sync::LazyLock<Vec<[u8; 256]>> = std::sync::LazyLock::new(|| (0..=255u8).map(|a| std::array::from_fn(|c| on_panel(c as u8, a))).collect());

/// out = (channel - 20) * alpha / 255 + 20, rounded.
fn on_background(ch: &[u8], alpha: &[u8]) -> Vec<u8> {
    let table = &*ON_PANEL;
    ch.iter().zip(alpha).map(|(&c, &a)| table[a as usize][c as usize]).collect()
}

/// A picture's colours (BGRA) on the dark panel, as BGR.
fn colours_on_panel(rgba: &Mat) -> Mat {
    let table = &*ON_PANEL;
    let mut data = vec![0u8; rgba.w * rgba.h * 3];
    for (o, p) in data.chunks_exact_mut(3).zip(rgba.data.chunks_exact(4)) {
        let at = &table[p[3] as usize];
        (o[0], o[1], o[2]) = (at[p[0] as usize], at[p[1] as usize], at[p[2] as usize]);
    }
    Mat { w: rgba.w, h: rgba.h, c: 3, data }
}

impl MapArt {
    fn read_padded(path: &Path, pad: (usize, usize)) -> Option<Mat> {
        let raw = imread(path)?;
        let raw = if raw.c == 4 { raw } else {
            let bgr = if raw.c == 1 { cv::gray2bgr(&raw) } else { raw };
            Mat { w: bgr.w, h: bgr.h, c: 4, data: bgr.data.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect() }
        };
        if raw.w >= pad.0 && raw.h >= pad.1 {
            return Some(raw);
        }
        // upper floors can be cropped at the bottom / right: padded to the ground floor's size
        let (w, h) = (raw.w.max(pad.0), raw.h.max(pad.1));
        let mut o = Mat::new(w, h, 4);
        for y in 0..raw.h {
            o.data[y * w * 4..(y * w + raw.w) * 4].copy_from_slice(raw.row(y));
        }
        Some(o)
    }

    pub fn load(path: &Path, pad: (usize, usize)) -> Option<MapArt> {
        Self::load_with(path, pad, false)
    }

    /// `colours`: its colours on the dark panel are made from the same reading of the file (the island's are always
    /// wanted: by themselves they would be a second reading of a picture of 25 million pixels).
    pub fn load_with(path: &Path, pad: (usize, usize), colours: bool) -> Option<MapArt> {
        let rgba = Self::read_padded(path, pad)?;
        let alpha = rgba.channel(3);
        let g = cv::bgr2gray(&rgba);
        let gray = Mat { data: on_background(&g.data, &alpha.data), ..g };
        let bgr = colours.then(|| Arc::new(colours_on_panel(&rgba)));
        Some(MapArt { gray, alpha, path: path.to_path_buf(), pad, bgr: Mutex::new(bgr) })
    }

    /// The file it was read from, and the size it was padded to.
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn pad(&self) -> (usize, usize) {
        self.pad
    }

    /// 1 where the art has walkable floor (gray over 120 and alpha over 128), else 0.
    pub fn floor_binary(&self) -> Mat {
        Mat { data: self.gray.data.iter().zip(&self.alpha.data).map(|(&g, &a)| u8::from(g > 120 && a > 128)).collect(), ..self.gray }
    }

    /// The color art on the map's dark background (made on first use).
    pub fn bgr(&self) -> Arc<Mat> {
        let mut g = self.bgr.lock().unwrap();
        if let Some(b) = g.as_ref() {
            return b.clone();
        }
        let rgba = Self::read_padded(&self.path, self.pad).unwrap_or_else(|| Mat::new(1, 1, 4));
        let m = Arc::new(colours_on_panel(&rgba));
        *g = Some(m.clone());
        m
    }
}

/// One layout's floor as it is kept: read once, by the first who asks; who asks meanwhile waits for that reading
/// (two threads wanting the island's art at once read its 25 million pixels twice before).
type Kept<T> = Arc<std::sync::OnceLock<Option<Arc<T>>>>;

/// The map art of each layout and floor, loaded on first use.
pub struct MapArtCache {
    db: Arc<LayoutDb>,
    art: Mutex<HashMap<(i64, usize), Kept<MapArt>>>,
    /// The Sanctum floors as exact.rs compares them.
    sheets: Mutex<HashMap<(i64, usize), Kept<Sheet>>>,
}

/// What is kept under `key`, read by `read` when nobody has yet. What can't be read is not kept: asked again, it is
/// tried again.
fn kept<T>(all: &Mutex<HashMap<(i64, usize), Kept<T>>>, key: (i64, usize), read: impl FnOnce() -> Option<T>) -> Option<Arc<T>> {
    let cell = all.lock().unwrap().entry(key).or_default().clone();
    let got = cell.get_or_init(|| read().map(Arc::new)).clone();
    if got.is_none() {
        let mut all = all.lock().unwrap();
        if all.get(&key).is_some_and(|c| Arc::ptr_eq(c, &cell)) {
            all.remove(&key);
        }
    }
    got
}

impl MapArtCache {
    pub fn new(db: Arc<LayoutDb>) -> MapArtCache {
        MapArtCache { db, art: Mutex::new(HashMap::new()), sheets: Mutex::new(HashMap::new()) }
    }

    pub fn get(&self, l: &Layout, floor: usize) -> Option<Arc<MapArt>> {
        let pad = (l.image_size.first().copied().unwrap_or(0) as usize, l.image_size.get(1).copied().unwrap_or(0) as usize);
        kept(&self.art, (l.number, floor), || MapArt::load_with(&self.db.floor_path(l, floor), pad, l.is_island()))
    }

    /// A Sanctum floor's art by its colours, read from its file by itself: a third of what the whole art takes.
    pub fn sheet(&self, l: &Layout, floor: usize) -> Option<Arc<Sheet>> {
        kept(&self.sheets, (l.number, floor), || Some(Sheet::sanctum(&MapArt::read_padded(&self.db.floor_path(l, floor), (0, 0))?)))
    }

    /// Lets go of every layout's art but the ones kept.
    pub fn trim(&self, keep: impl Fn(i64) -> bool) {
        self.sheets.lock().unwrap().retain(|k, _| keep(k.0));
        self.art.lock().unwrap().retain(|k, _| keep(k.0));
    }

    pub fn loaded(&self) -> usize {
        self.art.lock().unwrap().len()
    }
}

fn planes_u8(m: &Mat) -> Vec<Vec<f64>> {
    (0..m.c).map(|ch| m.data.iter().skip(ch).step_by(m.c).map(|&v| f64::from(v) / 255.0).collect()).collect()
}

/// The best score and its spot, and a subpixel offset from the neighbours (parabola), in a cleaned score map.
fn peak(res: &MatF) -> (f32, (usize, usize), f64, f64) {
    let (_, max, _, loc) = res.min_max_loc();
    let (x, y) = loc;
    let at = |xx: usize, yy: usize| f64::from(res.data[yy * res.w + xx]);
    let (mut sx, mut sy) = (0.0, 0.0);
    if x > 0 && x + 1 < res.w {
        let d = at(x - 1, y) - 2.0 * at(x, y) + at(x + 1, y);
        if d < 0.0 {
            sx = (0.5 * (at(x - 1, y) - at(x + 1, y)) / d).clamp(-0.5, 0.5);
        }
    }
    if y > 0 && y + 1 < res.h {
        let d = at(x, y - 1) - 2.0 * at(x, y) + at(x, y + 1);
        if d < 0.0 {
            sy = (0.5 * (at(x, y - 1) - at(x, y + 1)) / d).clamp(-0.5, 0.5);
        }
    }
    (max, loc, sx, sy)
}

/// (x, y, w, h) intersection, as OpenCV's Rect.Intersect (empty when they don't meet).
fn intersect(a: (i64, i64, i64, i64), b: (i64, i64, i64, i64)) -> (i64, i64, i64, i64) {
    let (x0, y0) = (a.0.max(b.0), a.1.max(b.1));
    let (x1, y1) = ((a.0 + a.2).min(b.0 + b.2), (a.1 + a.3).min(b.1 + b.3));
    if x1 <= x0 || y1 <= y0 { (0, 0, 0, 0) } else { (x0, y0, x1 - x0, y1 - y0) }
}

/// The colored parts of map icons (blue/cyan doors and eggs, the orange door), dilated.
pub fn icon_mask(hsv: &Mat, margin: usize) -> Mat {
    cv2::dilate(&icon_colours(hsv), &Kernel::rect(margin, margin))
}

/// The biggest icon on the minimap at its 1080p size, either way (the shrine and door icons are about 30 px).
const ICON_MAX_SIDE: f64 = 40.0;

fn icon_colours(hsv: &Mat) -> Mat {
    cv::bitwise_or(&cv::in_range(hsv, &[85, 56, 91], &[130, 255, 255]), &cv::in_range(hsv, &[0, 121, 91], &[22, 255, 255]))
}

/// The minimap's icons only: icon-coloured blobs no bigger than `max_side` px either way, widened by `margin`. Since
/// Season 2 (10 Dec 2026) the minimap shows a dark blue sea around the rooms, which has the blue icons' colours: taken
/// as an icon it erased up to 80% of the minimap (no floor and no "not floor" left there), and two places then fit
/// about as well (players' reports, 1.0.15, 17 Dec 2026). The sea (saturation over 80 or value under 140 in its
/// pictures) stays as "not floor"; pale water inside a room (S 64-65, V 153-161 there) is left out as before, unwidened,
/// since the art may draw it as floor.
pub fn minimap_icon_mask(hsv: &Mat, margin: usize, max_side: usize) -> Mat {
    let raw = icon_colours(hsv);
    let (lab, comps) = cv2::components(&raw);
    let small: Vec<bool> = std::iter::once(false).chain(comps.iter().skip(1).map(|c| c.width <= max_side && c.height <= max_side)).collect();
    let is_small = |l: u32| small.get(l as usize).copied().unwrap_or(false);
    let icons = Mat { data: lab.iter().map(|&l| if is_small(l) { 255 } else { 0 }).collect(), ..raw.clone() };
    let mut out = cv2::dilate(&icons, &Kernel::rect(margin, margin));
    for (i, &l) in lab.iter().enumerate() {
        if l != 0 && !is_small(l) && hsv.data[i * 3 + 1] <= 80 && hsv.data[i * 3 + 2] >= 140 {
            out.data[i] = 255;
        }
    }
    out
}

/// The minimap's explored floor at its 1080p size, as the tracker reads it while following: floor (255 = floor) and
/// the part of the minimap that shows the map (the disc, without the arrow and the icons).
pub fn minimap_floor_1080(minimap: &Mat, ui: f64) -> (Mat, Mat) {
    let small = cv::resize(minimap, 0, 0, TRACK_WORK / ui, TRACK_WORK / ui, Interp::Area);
    let (floor, _, _, disc) = minimap_floor(&small, TRACK_WORK);
    (floor, disc)
}

/// The view cone on the minimap, as an arc around the arrow (start and width, degrees clockwise from north): the
/// brightest 50-130 degree arc of the ring around the arrow, at least 45 brighter than the rest of the ring.
fn view_cone_arc(v: &Mat, r: f64) -> Option<(f64, f64)> {
    const BINS: usize = 72;
    let (cx, cy) = (v.w as f64 / 2.0, v.h as f64 / 2.0);
    let (mut sum, mut n) = ([0f64; BINS], [0f64; BINS]);
    for y in 0..v.h {
        for x in 0..v.w {
            let (dx, dy) = (x as f64 + 0.5 - cx, y as f64 + 0.5 - cy);
            let d = (dx * dx + dy * dy).sqrt();
            if d < r * 0.25 || d > r * 0.75 {
                continue;
            }
            let b = ((dx.atan2(-dy).to_degrees().rem_euclid(360.0) / 5.0) as usize).min(BINS - 1);
            sum[b] += f64::from(v.data[y * v.w + x]);
            n[b] += 1.0;
        }
    }
    let prof: Vec<f64> = (0..BINS).map(|b| if n[b] > 0.0 { sum[b] / n[b] } else { 0.0 }).collect();
    const WIN: usize = 16;
    let best = (0..BINS).max_by(|&a, &b| {
        let s = |i: usize| (0..WIN).map(|j| prof[(i + j) % BINS]).sum::<f64>();
        s(a).total_cmp(&s(b))
    })?;
    let mut inside: Vec<f64> = (0..WIN).map(|j| prof[(best + j) % BINS]).collect();
    inside.sort_by(f64::total_cmp);
    let mut rest: Vec<f64> = (WIN..BINS).map(|j| prof[(best + j) % BINS]).collect();
    rest.sort_by(f64::total_cmp);
    let (plateau, out) = (inside[WIN * 3 / 4], rest[rest.len() / 2]);
    if plateau - out < 45.0 {
        return None;
    }
    let level = out + 0.5 * (plateau - out);
    let mid = (best + WIN / 2) as i64;
    let at = |i: i64| prof[i.rem_euclid(BINS as i64) as usize];
    let (mut lo, mut hi) = (mid, mid);
    while at(lo - 1) >= level && mid - lo < 36 {
        lo -= 1;
    }
    while at(hi + 1) >= level && hi - mid < 36 {
        hi += 1;
    }
    let width = ((hi - lo + 1) * 5) as f64;
    (50.0..=130.0).contains(&width).then(|| (((lo * 5) as f64).rem_euclid(360.0), width))
}

/// The view cone lifts whatever lies under it: over the dark sea (Season 2) or an unlit room the lifted ground passes
/// the floor cut, and the minimap's "floor" became a wedge in front of the arrow that fits many places alike (players'
/// reports, 1.0.15, 17 Dec 2026: Layouts 61 and 75, 9-14% of the minimap read as floor, nearly all of it the cone). The
/// cone fades with distance, so no one cut tells lifted ground from floor under it: the cone's wedge is left out of
/// the comparison (neither floor nor "not floor"), and the rest of the minimap places the player.
fn leave_out_cone(floor: &mut Mat, disc: &mut Mat, v: &Mat, r: f64) {
    let Some((start, width)) = view_cone_arc(v, r) else { return };
    let (cx, cy) = (v.w as f64 / 2.0, v.h as f64 / 2.0);
    for i in 0..floor.data.len() {
        let (dx, dy) = ((i % v.w) as f64 + 0.5 - cx, (i / v.w) as f64 + 0.5 - cy);
        if (dx.atan2(-dy).to_degrees() - start).rem_euclid(360.0) <= width {
            floor.data[i] = 0;
            disc.data[i] = 0;
        }
    }
}

/// Floor shape pixels of the minimap (the Sanctum tracker's reading of it): floor, compare mask, how much floor, and
/// the disc that shows the map (without the arrow and icons).
fn minimap_floor(small: &Mat, work: f64) -> (Mat, Mat, usize, Mat) {
    let hsv = cv::bgr2hsv(small);
    let mut disc = Mat::new(small.w, small.h, 1);
    let (cx, cy) = ((small.w / 2) as i64, (small.h / 2) as i64);
    let r = (small.w.min(small.h) as f64 * 0.44) as i64;
    cv2::circle(&mut disc, cx, cy, r, 255);
    cv2::circle(&mut disc, cx, cy, (r / 6).max(4), 0);
    let grey = cv::bitwise_and(&cv::in_range(&hsv, &[0, 0, 0], &[180, 40, 255]), &disc);
    let v = hsv.channel(2);
    let mut cut = 131.0;
    if grey.count_nonzero() > 50 {
        let sel = Mat { w: grey.count_nonzero(), h: 1, c: 1, data: v.data.iter().zip(&grey.data).filter(|(_, g)| **g != 0).map(|(x, _)| *x).collect() };
        cut = cv::otsu(&sel).max(70.0);
    }
    let lo = |c: f64| (c + 1.0).min(255.0) as u8;
    let mut floor = cv::in_range(&hsv, &[0, 0, lo(cut)], &[180, 40, 255]);
    let mut tan = cv::in_range(&hsv, &[5, 0, lo(cut.max(110.0))], &[30, 95, 255]);
    {
        let vf = v.to_f32(1.0);
        let fw = ((8.0 * work).round() as usize).max(3);
        let mean = cv2::blur(&vf, fw);
        let sqv = MatF { data: vf.data.iter().map(|x| x * x).collect(), ..vf.clone() };
        let sq = cv2::blur(&sqv, fw);
        for i in 0..tan.data.len() {
            let var = sq.data[i] - mean.data[i] * mean.data[i];
            if var > 100.0 {
                tan.data[i] = 0;
            }
        }
    }
    floor = cv::bitwise_and(&cv::bitwise_or(&floor, &tan), &disc);
    leave_out_cone(&mut floor, &mut disc, &v, r as f64);
    let icons = minimap_icon_mask(&hsv, ((15.0 * work) as usize).max(5), ((ICON_MAX_SIDE * work) as usize).max(8));
    for i in 0..floor.data.len() {
        if icons.data[i] != 0 {
            floor.data[i] = 0;
            disc.data[i] = 0;
        }
    }
    let n = floor.count_nonzero();
    let band = (((10.0 * work).round() as usize) | 1).max(1);
    let mask = cv::bitwise_and(&cv2::dilate(&floor, &Kernel::rect(band, band)), &disc);
    (floor, mask, n, disc)
}

/// Finds the player from the minimap once the layout is known: the explored floor's shape against the layout's.
pub struct MinimapTracker {
    arts: Arc<MapArtCache>,
    art_floor: HashMap<(i64, usize, u64, u64), MatF>,
    pub floor: usize,
    pending_floor: usize,
    floor_votes: i64,
    scale: Option<f64>,
    last: Option<P2>,
    jump_candidate: Option<P2>,
    last_ok: f64,
    seeded_at: f64,
    other_floors_at: f64,
    floor_vote_since: f64,
    jump_since: f64,
    pub last_score: f64,
    pub last_info: String,
    /// Where it was last seeded (the door gone in by, for a candidate layout of the guess).
    pub seed_spot: Option<P2>,
    vel: P2,
    filter_time: f64,
    /// The way the camera looked in the last picture, and the checks on the place (exact.rs).
    cone: Option<f64>,
    doubts: exact::Doubts,
    pins: exact::Pins,
    cone_was: Option<f64>,
    /// The best the layout's map fitted in three slices of the minimap anywhere the last search went
    /// (exact::Found::slices3); None since a place was last said.
    pub fits_in_three: Option<f64>,
    /// With it: the least any place searched is off where the map has art, and at the best place how much of the
    /// minimap is map and how far off it is there.
    pub fit_note: (f64, f64, f64),
    /// Where the player was when last pinned, and the key room portal spot they were last pinned beside.
    pinned: Option<P2>,
    entered: Option<P2>,
    /// What the last search by the colours came to.
    sought: Colours,
    /// Off for the shapes alone, as before (measure.rs).
    pub colours: bool,
}

/// The water entrance rooms (Season 2's blue doors, and its orange ones in 20073-20080): the minimap reader's cut
/// adapts to what it shows (Otsu, 70 at least) and takes their grey-purple rubble (gray 100-120 in the art) as floor.
/// Inside these rooms the tracker's art floor takes gray over WATER_ROOM_FLOOR, so that seen floor doesn't lie on the
/// art's walls: at 120 there, the right spot at Sanctum 74's entrance scored below wrong ones and 74 was guessed wrong.
/// Everywhere else the art floor stays gray over 120 (lower everywhere hurt other layouts' guesses).
const WATER_ROOMS: [&str; 2] = ["Level_Room_30_015", "Level_Room_30_021"];
const WATER_ROOM_FLOOR: u8 = 100;

/// The art's floor for the minimap tracker: gray over 120, over WATER_ROOM_FLOOR inside the water entrance rooms of the
/// ground floor.
fn tracker_floor(a: &MapArt, l: &Layout, fl: usize) -> Mat {
    let mut f = a.floor_binary();
    if fl != 0 {
        return f;
    }
    for r in l.rooms.iter().filter(|r| WATER_ROOMS.contains(&r.prefab.trim_start_matches('$'))) {
        let Some(q) = l.room_rect(r) else { continue };
        let (x0, y0) = (q[0].max(0.0) as usize, q[1].max(0.0) as usize);
        let (x1, y1) = ((q[2].max(0.0) as usize).min(f.w), (q[3].max(0.0) as usize).min(f.h));
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * f.w + x;
                if a.gray.data[i] > WATER_ROOM_FLOOR && a.alpha.data[i] > 128 {
                    f.data[i] = 1;
                }
            }
        }
    }
    f
}

const SEARCH_WORK: f64 = 0.5;
const TRACK_WORK: f64 = 1.0;
const SEARCH_SCALES: [f64; 5] = [0.56, 0.58, 0.6, 0.62, 0.64];

impl MinimapTracker {
    pub fn new(arts: Arc<MapArtCache>) -> MinimapTracker {
        MinimapTracker {
            arts, art_floor: HashMap::new(), floor: 0, pending_floor: 0, floor_votes: 0, scale: None, last: None, jump_candidate: None,
            last_ok: 0.0, seeded_at: 0.0, other_floors_at: 0.0, floor_vote_since: 0.0, jump_since: 0.0, last_score: 0.0, last_info: String::new(),
            vel: (0.0, 0.0), filter_time: 0.0, seed_spot: None, cone: None, doubts: Default::default(), pins: Default::default(), cone_was: None, fits_in_three: None, fit_note: (0.0, 0.0, 0.0), pinned: None, entered: None, sought: Colours::Unpinned, colours: true,
        }
    }

    pub fn reset(&mut self) {
        self.scale = None;
        self.last = None;
        (self.pinned, self.entered) = (None, None);
        self.last_score = 0.0;
        self.vel = (0.0, 0.0);
        self.floor = 0;
    }

    pub fn release(&mut self, keep: impl Fn(i64) -> bool) {
        self.art_floor.retain(|k, _| keep(k.0));
    }

    pub fn last_position(&self) -> Option<P2> {
        self.last
    }

    pub fn velocity(&self) -> P2 {
        self.vel
    }

    /// Where the player is carried on to, as they were going, in the moment since the colours last pinned them
    /// (exact::BLIND): for drawing meanwhile, never as a place told.
    pub fn carried(&self) -> Option<P2> {
        self.last.filter(|_| self.colours && now() - self.last_ok < exact::BLIND)
    }

    /// Start tracking from a known spot (the arrow on the full map).
    pub fn seed(&mut self, p: P2) {
        self.last = Some(p);
        self.seed_spot = Some(p);
        self.vel = (0.0, 0.0);
        self.seeded_at = now();
        self.filter_time = self.seeded_at;
        self.pins.seeded();
    }

    /// Start tracking from a known spot at a known scale (replays of saved minimap pictures, which log both).
    pub fn seed_at_scale(&mut self, p: P2, s: f64) {
        self.seed(p);
        self.scale = Some(s);
    }

    /// The scale the tracker settled on (minimap px per map-art px), once it has had a fix.
    pub fn scale(&self) -> Option<f64> {
        self.scale
    }

    /// The layout's floor (1 = floor, 0 = not) in a w x h window centred on the last fix, at the settled scale and the
    /// minimap's 1080p size: pixel for pixel over what `minimap_floor_1080` reads from the minimap. Outside the art is
    /// 0. None before a fix. Uses the scaled art this tracker already keeps for following the player.
    pub fn floor_window(&mut self, layout: &Layout, w: usize, h: usize) -> Option<MatF> {
        let (p, s) = (self.last?, self.scale?);
        self.floor_window_at(layout, p, s, self.floor, w, h)
    }

    /// The same window of a layout's floor `fl` (falling back to the ground floor when it has no such floor) around
    /// map-art spot p at scale s, from this tracker's art.
    pub fn floor_window_at(&mut self, layout: &Layout, p: P2, s: f64, fl: usize, w: usize, h: usize) -> Option<MatF> {
        let fl = if fl < LayoutDb::floor_count(layout) { fl } else { 0 };
        let map = self.art_floor(layout, fl, s, TRACK_WORK)?;
        let x0 = (p.0 * s).round() as i64 - (w / 2) as i64;
        let y0 = (p.1 * s).round() as i64 - (h / 2) as i64;
        let mut o = MatF::new(w, h, 1);
        for y in 0..h as i64 {
            let my = y0 + y;
            if my < 0 || my >= map.h as i64 {
                continue;
            }
            for x in 0..w as i64 {
                let mx = x0 + x;
                if mx >= 0 && mx < map.w as i64 {
                    o.data[(y * w as i64 + x) as usize] = map.data[my as usize * map.w + mx as usize];
                }
            }
        }
        Some(o)
    }

    /// The map screen is up: the player can't move, so the last fix stays good.
    pub fn hold_still(&mut self) {
        if self.last.is_none() {
            return;
        }
        self.vel = (0.0, 0.0);
        self.last_ok = now();
        self.filter_time = self.last_ok;
    }

    fn art_floor(&mut self, l: &Layout, fl: usize, s: f64, work: f64) -> Option<MatF> {
        let key = (l.number, fl, s.to_bits(), work.to_bits());
        if let Some(m) = self.art_floor.get(&key) {
            return Some(m.clone());
        }
        let a = self.arts.get(l, fl)?;
        let f = tracker_floor(&a, l, fl).to_f32(1.0);
        let small = cv2::resize_f(&f, 0, 0, s * work, s * work, false);
        self.art_floor.insert(key, small.clone());
        Some(small)
    }

    /// Pinned beside a spot a key room portal can stand at: remembered as the way in.
    fn beside_portal(&mut self, layout: &Layout) {
        if let Some(p) = self.pinned
            && let Some(m) = layout.markers.iter().find(|m| m.kind == "key_portal" && (m.img[0] - p.0).hypot(m.img[1] - p.1) < PORTAL_NEAR)
        {
            self.entered = Some((m.img[0], m.img[1]));
        }
    }

    /// Follows the player by the art's own colours (exact.rs): right to a fraction of a pixel, and said only while the
    /// place is pinned (exact::Pins). Lost, or just put somewhere (`seed`), the player is looked for around where they
    /// may have got to, on every level; after LOST seconds over all of the layout.
    fn by_colours(&mut self, minimap: &Mat, layout: &Layout, ui: f64) -> Colours {
        if !self.colours {
            return Colours::Blind;
        }
        let t = now();
        self.cone = exact::camera(minimap, self.cone);
        let since = (t - self.last_ok.max(self.seeded_at)).max(0.0);
        let gap = (t - self.filter_time).clamp(0.005, 0.5);
        let pred = self.last.map(|l| (l.0 + self.vel.0 * gap, l.1 + self.vel.1 * gap));
        let following = !self.pins.sought && t - self.last_ok < exact::BLIND;
        // the cone's edges don't show over a white floor: then by what fits where the player is followed
        if self.cone.is_none()
            && let (Some(was), Some(pred), true) = (self.cone_was, pred, following)
            && let Some(sheet) = self.arts.sheet(layout, self.floor)
        {
            self.cone = exact::camera_by_fit(minimap, ui, 1.0, was, &sheet, (pred.0 * sheet.size, pred.1 * sheet.size));
        }
        let Some(cone) = self.cone else {
            self.last_info = "minimap: too little to go by (no view cone)".into();
            return Colours::Blind;
        };
        self.cone_was = Some(cone);
        let look = Look::new(minimap, ui, 1.0, Some(cone));
        if !look.useful() {
            self.last_info = "minimap: too little of the map shows".into();
            return Colours::Blind;
        }
        if let (Some(pred), Some(last)) = (pred, self.last)
            && following
            && let Some(sheet) = self.arts.sheet(layout, self.floor)
            // as far as anyone gets between two looks; after a longer gap the player is looked for
            && ((15.0 + 260.0 * gap) * sheet.size) as i32 <= 24
        {
            let size = sheet.size;
            let near = (pred.0 * size, pred.1 * size);
            let mut fit = look.expected(&sheet, near, ((15.0 + 260.0 * gap) * size) as i32);
            if self.pins.follows(&look, &sheet, &fit, near, t) {
                let moved = self.doubts.better(&look, &sheet, &fit, 140, t);
                if let Some(b) = moved {
                    fit = b;
                }
                let at = (fit.at.0 / size, fit.at.1 / size);
                let miss = (at.0 - pred.0, at.1 - pred.1);
                if moved.is_none() && miss.0.hypot(miss.1) < 60.0 {
                    // a pinned place well off where the player was expected is where they are: they turned or stopped
                    let trust = if miss.0.hypot(miss.1) > TURNED { 1.0 } else { (0.15 + fit.held * 0.6).clamp(0.15, 0.75) };
                    let to = (pred.0 + trust * miss.0, pred.1 + trust * miss.1);
                    let ease = (gap / 0.2 * trust / 0.75).min(1.0).max(if trust >= 1.0 { 0.6 } else { 0.0 });
                    for (v, (n, o)) in [(&mut self.vel.0, (to.0, last.0)), (&mut self.vel.1, (to.1, last.1))] {
                        *v = (*v + ((n - o) / gap - *v) * ease).clamp(-200.0, 200.0);
                    }
                    self.last = Some(to);
                } else {
                    (self.last, self.vel) = (Some(at), (0.0, 0.0));
                }
                self.last_score = fit.score();
                self.last_info = format!("minimap {:.2} by its colours, off {:.1}, holds by {:.2}, at ({:.0},{:.0}) level {}, {:.0}% of it map", fit.score(), fit.over, fit.held, at.0, at.1, self.floor, fit.share * 100.0);
                (self.last_ok, self.filter_time, self.scale) = (t, t, Some(exact::SANCTUM));
                (self.jump_candidate, self.floor_votes) = (None, 0);
                PROVEN.store(true, Ordering::Relaxed);
                self.fits_in_three = None;
                self.pinned = self.last;
                self.beside_portal(layout);
                return Colours::Pinned(self.last.unwrap_or(at));
            }
            if fit.followed() {
                // carried on unseen as the player was going
                (self.last, self.filter_time, self.last_score) = (Some(pred), t, fit.score());
                self.last_info = format!("minimap: fits, but the place is not told apart (off {:.1}, holds by {:.2}, at ({:.0},{:.0}) level {})", fit.over, fit.held, fit.at.0 / size, fit.at.1 / size, self.floor);
                return Colours::Unpinned;
            }
        }
        self.pins.sought = true;
        // as far as the player can have got: a room built like this one further off than that is not where they are.
        // All of the layout once that covers it, or when nothing within reach fits at all
        let reach = SEEDED + FASTEST * since;
        let pred = pred.filter(|_| reach < WHOLE && !matches!(self.sought, Colours::Blind));
        if !self.pins.search_due(t, if pred.is_none() { i32::MAX } else { (reach * exact::SANCTUM) as i32 }) {
            if let Some(p) = pred.filter(|_| t - self.last_ok < exact::BLIND) {
                (self.last, self.filter_time) = (Some(p), t);
            }
            return self.sought;
        }
        self.filter_time = t;
        // every level's best place; the best of them must stand clear of the others' too
        let floors = LayoutDb::floor_count(layout);
        let mut all: Vec<(exact::Found, usize, Arc<Sheet>)> = (0..floors).map(|f| (f + self.floor) % floors).filter_map(|fl| {
            let sheet = self.arts.sheet(layout, fl)?;
            let (near, reach) = match pred {
                Some(p) => ((p.0 * sheet.size, p.1 * sheet.size), (reach * sheet.size) as i32),
                None => sheet.middle(),
            };
            Some((look.search_around(&sheet, near, reach)?, fl, sheet))
        }).collect();
        // a key room portal takes the player from one of its spots to a key room's exit, and that exit back to a spot:
        // last seen beside one of them, they may be at any of the others (in the exit rooms of two key rooms built
        // alike nothing pins them, so from a spot they can be back at a spot)
        let portal = |m: &&crate::layout_db::Marker| m.kind == "key_portal" || m.kind == "key_exit";
        let mut jumps: Vec<P2> = vec![];
        if let (Some(was), Some(sheet)) = (self.pinned, self.arts.sheet(layout, 0))
            && layout.markers.iter().filter(portal).any(|m| (m.img[0] - was.0).hypot(m.img[1] - was.1) < PORTAL_NEAR)
        {
            // (back from a key room it is the spot they went in by, when that is known: never another one)
            let spots = layout.markers.iter().filter(portal).map(|m| (m.kind == "key_exit", (m.img[0], m.img[1])));
            for (_, p) in spots.filter(|(exit, p)| *exit || self.entered.is_none_or(|e| (e.0 - p.0).hypot(e.1 - p.1) < 1.0)) {
                jumps.push(p);
                if let Some(f) = look.search_around(&sheet, (p.0 * sheet.size, p.1 * sheet.size), (PORTAL_NEAR * sheet.size) as i32) {
                    all.push((f, 0, sheet.clone()));
                }
            }
        }
        all.sort_by(|a, b| a.0.off.total_cmp(&b.0.off));
        self.fits_in_three = Some(all.iter().map(|a| a.0.slices3).fold(f64::MAX, f64::min));
        self.fit_note = (all.iter().map(|a| a.0.least_over).fold(f64::MAX, f64::min), all.first().map_or(0.0, |a| a.0.share), all.first().map_or(0.0, |a| a.0.over));
        // where two levels are drawn alike the same place fits on both: the level the player was on, unless the other
        // fits clearly better
        let same = |a: &exact::Found, b: &exact::Found| (a.at.0 - b.at.0).hypot(a.at.1 - b.at.1) < 12.0;
        if let Some(i) = all.iter().position(|a| a.1 == self.floor)
            && i > 0
            && same(&all[i].0, &all[0].0)
            && all[i].0.off <= all[0].0.off * 1.06
        {
            all.swap(0, i);
        }
        let Some((mut found, fl, sheet)) = all.first().cloned() else {
            self.last_info = "minimap: too little of the map shows".into();
            self.sought = Colours::Blind;
            return Colours::Blind;
        };
        let size = sheet.size;
        if let Some(other) = all.iter().skip(1).filter(|o| !same(&o.0, &found)).map(|o| o.0.off).min_by(f64::total_cmp) {
            found.next = found.next.min(other);
        }
        // a Sanctum is built of rooms used over and over: in another room built and turned like this one the map fits as
        // well but for what the picture itself is off by, so against those the place must stand TWINS times clear
        let at = (found.at.0 / size, found.at.1 / size);
        // (only those the player can have got to: followed until a moment ago, they are not in a copy across the layout)
        let within = |p: &P2| pred.is_none_or(|c| (p.0 - c.0).hypot(p.1 - c.1) <= reach + 20.0) || jumps.iter().any(|j| (p.0 - j.0).hypot(p.1 - j.1) <= PORTAL_NEAR + 20.0);
        let twin = if found.passes_but_next() { layout.same_spots(at).into_iter().filter(within).map(|p| look.around(&sheet, (p.0 * size, p.1 * size), 6).off).fold(f64::MAX, f64::min) } else { f64::MAX };
        // ...unless it is the portal spot the player went into a key room by: its exit brings them back there, not to
        // another room built like it (the owner, 20 Dec 2026: the same portal)
        let detached = |p: P2| layout.room_at(p).is_some_and(|r| r.portal) || layout.markers.iter().any(|m| m.kind == "key_exit" && (m.img[0] - p.0).hypot(m.img[1] - p.1) < PORTAL_NEAR);
        let back = self.entered.is_some_and(|e| (e.0 - at.0).hypot(e.1 - at.1) < PORTAL_NEAR && self.pinned.is_some_and(|p| detached(p) || (p.0 - e.0).hypot(p.1 - e.1) < PORTAL_NEAR));
        let alike = twin < found.off * TWINS && !back;
        let sure = found.sure() && !alike;
        self.last_score = 1.0 - found.over / 20.0;
        let next = found.other.map_or(String::new(), |o| format!(" at ({:.0},{:.0})", o.0 / size, o.1 / size));
        let twins = if twin < f64::MAX { format!(", a room built alike {twin:.1}") } else { String::new() };
        let rival = found.rival.min(99.0);
        let told = format!("off {:.1} (next {:.1}{next}, close by {:.1}{twins}), holds by {:.2}, at ({:.0},{:.0}) level {fl}, {:.0}% of it map", found.off, found.next, rival, found.held, at.0, at.1, found.share * 100.0);
        // (a room built alike counts against two looks too: its copy of the place moves as the player does)
        if self.pins.found(&if alike { exact::Found { next: 0.0, ..found } } else { found }, sure, fl, t, FASTEST * size) {
            (self.last, self.vel, self.floor) = (Some(at), (0.0, 0.0), fl);
            self.last_info = format!("minimap {:.2} by its colours, found: {told}", self.last_score);
            (self.last_ok, self.scale) = (t, Some(exact::SANCTUM));
            (self.jump_candidate, self.floor_votes) = (None, 0);
            PROVEN.store(true, Ordering::Relaxed);
            self.fits_in_three = None;
            self.pinned = Some(at);
            self.beside_portal(layout);
            return Colours::Pinned(at);
        }
        // something fits, but not surely: nothing is said. Nothing fits at all: the colours can't tell here
        self.sought = if found.over <= exact::FOLLOWED { Colours::Unpinned } else { Colours::Blind };
        self.last_info = if found.over <= exact::FOLLOWED { format!("minimap: fits, but the place is not told apart ({told})") } else { format!("minimap: its colours fit nowhere ({told})") };
        self.sought
    }

    /// The player's position in map-art pixels from the square minimap crop (centred on the arrow); ui = client
    /// height / 1080.
    pub fn locate(&mut self, minimap: &Mat, layout: &Layout, ui: f64) -> Option<P2> {
        if minimap.w < 40 {
            return None;
        }
        match self.by_colours(minimap, layout, ui) {
            Colours::Pinned(p) => return Some(p),
            Colours::Unpinned => return None,
            // the colours have told a place on this screen before: what they can't tell now, the shapes can't either
            Colours::Blind if self.colours && PROVEN.load(Ordering::Relaxed) => return None,
            Colours::Blind => {}
        }
        let tracking = self.last.is_some();
        let work = if tracking && self.scale.is_some() { TRACK_WORK } else { SEARCH_WORK };
        let small = cv::resize(minimap, 0, 0, work / ui, work / ui, Interp::Area);
        let (floor8, mask, floor_px, _) = minimap_floor(&small, work);
        if floor_px < small.w * small.h / 40 {
            self.last_info = format!("minimap: too little explored floor ({floor_px})");
            return None;
        }
        let tpl = floor8.to_f32(1.0 / 255.0);
        let matcher = Masked::from_f32(&tpl, &mask);
        let scales: Vec<f64> = match (self.scale, tracking) {
            (Some(k), true) => vec![k],
            _ => SEARCH_SCALES.to_vec(),
        };
        let t = now();
        let floors = LayoutDb::floor_count(layout);
        let mut best: Option<(P2, f64, f64, f64, usize, P2)> = None;
        let mut per_floor: HashMap<usize, (P2, f64, f64, f64, usize, P2)> = HashMap::new();
        let mut all_floors = true;
        let others_due = t - self.other_floors_at >= 0.045;
        let mut order: Vec<usize> = (0..floors).collect();
        order.sort_by_key(|&f| if f == self.floor { 0 } else { 1 });
        for &fl in &order {
            for &s in &scales {
                if fl != self.floor && tracking && !others_due && best.is_some_and(|b| b.4 == self.floor && b.1 >= 0.6) {
                    all_floors = false;
                    continue;
                }
                let Some(map) = self.art_floor(layout, fl, s, work) else { continue };
                let kk = s * work;
                let mut roi = (0i64, 0i64, map.w as i64, map.h as i64);
                if tracking {
                    let lost = (t - self.last_ok.max(self.seeded_at)).min(8.0);
                    let half = ((120.0 + 60.0 * lost) * kk) as i64;
                    let l = self.last.unwrap();
                    roi = intersect(((l.0 * kk) as i64 - half - tpl.w as i64 / 2, (l.1 * kk) as i64 - half - tpl.h as i64 / 2, 2 * half + tpl.w as i64, 2 * half + tpl.h as i64), roi);
                }
                if roi.2 <= tpl.w as i64 || roi.3 <= tpl.h as i64 {
                    continue;
                }
                let part = cv2::roi_f(&map, roi.0 as usize, roi.1 as usize, roi.2 as usize, roi.3 as usize);
                let mut res = matcher.run_f32(&part);
                cv2::clean_scores(&mut res);
                let (max, loc, sx, sy) = peak(&res);
                cv2::circle_f(&mut res, loc.0 as i64, loc.1 as i64, (50.0 * kk) as i64, -1.0);
                let (_, m2, _, loc2) = res.min_max_loc();
                let max2 = f64::from(m2);
                // where the 2nd best is: two identical rooms (the twin key rooms) give two equal peaks
                let p2 = ((roi.0 as f64 + loc2.0 as f64 + tpl.w as f64 / 2.0) / kk, (roi.1 as f64 + loc2.1 as f64 + tpl.h as f64 / 2.0) / kk);
                let p = ((roi.0 as f64 + loc.0 as f64 + sx + tpl.w as f64 / 2.0) / kk, (roi.1 as f64 + loc.1 as f64 + sy + tpl.h as f64 / 2.0) / kk);
                let cand = (p, f64::from(max), max2, s, fl, p2);
                if per_floor.get(&fl).is_none_or(|pf| cand.1 > pf.1) {
                    per_floor.insert(fl, cand);
                }
                let bonus = |f: usize| if f == self.floor { 0.03 } else { 0.0 };
                if best.is_none_or(|b| cand.1 + bonus(fl) > b.1 + bonus(b.4)) {
                    best = Some(cand);
                }
            }
        }
        if all_floors {
            self.other_floors_at = t;
        }
        let mut b = best?;
        if b.4 != self.floor && per_floor.contains_key(&self.floor) {
            if self.pending_floor != b.4 || self.floor_votes == 0 {
                self.floor_vote_since = t;
            }
            self.floor_votes = if self.pending_floor == b.4 { self.floor_votes + 1 } else { 1 };
            self.pending_floor = b.4;
            if self.floor_votes < 3 || t - self.floor_vote_since < 0.09 {
                b = per_floor[&self.floor];
            }
        } else if all_floors {
            self.floor_votes = 0;
        }
        // the two best spots tie in two rooms built alike (twin key rooms): the minimap can't tell them apart, so the
        // one nearer the last fix is where the player walked in (they are drawn apart, each with its own door)
        let tie = b.2 >= b.1 * 0.85;
        let twins = tie && layout.twin_rooms(b.0, b.5);
        if twins && let Some(l) = self.last {
            let d = |p: P2| (p.0 - l.0).abs() + (p.1 - l.1).abs();
            if d(b.5) < d(b.0) {
                b.0 = b.5;
            }
        }
        self.last_score = b.1;
        // the second best's place too: where a near tie came from (another room built alike, or a look-alike corridor)
        self.last_info = format!(
            "minimap {:.2} (2nd {:.2}) at ({:.0},{:.0}) s{:.2} level {} floor {floor_px}, 2nd at ({:.0},{:.0}){}",
            b.1, b.2, b.0.0, b.0.1, b.3, b.4, b.5.0, b.5.1, if twins { " (twin rooms)" } else { "" }
        );
        let dt = (t - self.filter_time).clamp(0.005, 0.5);
        let recent = t - self.last_ok < 1.0;
        let pred = self.last.map_or(b.0, |l| (l.0 + self.vel.0 * dt, l.1 + self.vel.1 * dt));
        let near_pred = tracking && recent && (b.0.0 - pred.0).abs() + (b.0.1 - pred.1).abs() < 30.0;
        let lost_for = (t - self.last_ok.max(self.seeded_at)).min(10.0);
        // a tie between twin rooms is settled above (the one nearer the last fix), so it doesn't stop a fix near the
        // last one: Layout 75 (1.0.15, 17 Dec 2026) refused 0.49 there, under the 0.55 asked of a fix far away
        let near_last = tracking && !recent && self.last.is_some_and(|l| (b.0.0 - l.0).abs() + (b.0.1 - l.1).abs() < 120.0 + 40.0 * lost_for) && (b.2 < b.1 * 0.75 || twins);
        // while tracking, a near tie elsewhere (two places fit as well) moves the dot only next to where it was heading,
        // or between twin rooms (settled above by the last fix); never by guessing between two different places
        let ok = if tracking {
            b.1 >= if near_pred { 0.35 } else if recent { 0.45 } else if near_last { 0.38 } else { 0.55 } && (near_pred || twins || !tie)
        } else {
            b.1 >= 0.6 && !tie
        };
        if !ok {
            self.filter_time = t;
            if tracking && recent && t - self.last_ok < 0.6 {
                self.vel = (self.vel.0 * 0.7, self.vel.1 * 0.7);
                self.last_info += " (held where it was heading)";
                self.last = Some(pred);
                return Some(pred);
            }
            self.vel = (0.0, 0.0);
            if tracking && t - self.seeded_at > 60.0 && t - self.last_ok > 60.0 {
                self.last = None;
            }
            return None;
        }
        let miss = (b.0.0 - pred.0).abs() + (b.0.1 - pred.1).abs();
        if tracking && recent && miss > 60.0 {
            let agrees = self.jump_candidate.is_some_and(|j| (j.0 - b.0.0).abs() + (j.1 - b.0.1).abs() < 40.0);
            if !agrees {
                self.jump_since = t;
            }
            self.jump_candidate = Some(b.0);
            if !agrees || t - self.jump_since < 0.03 {
                self.last_info += " (jump, waiting for confirmation)";
                return Some(pred);
            }
            self.vel = (0.0, 0.0);
            self.last = Some(b.0);
        } else if !tracking || !recent {
            self.vel = (0.0, 0.0);
            self.last = Some(b.0);
        } else {
            let (rx, ry) = (b.0.0 - pred.0, b.0.1 - pred.1);
            self.last = Some((pred.0 + 0.55 * rx, pred.1 + 0.55 * ry));
            self.vel = (self.vel.0 + 0.12 * rx / dt, self.vel.1 + 0.12 * ry / dt);
            let sp = (self.vel.0 * self.vel.0 + self.vel.1 * self.vel.1).sqrt();
            if sp > 150.0 {
                self.vel = (self.vel.0 * 150.0 / sp, self.vel.1 * 150.0 / sp);
            }
        }
        self.jump_candidate = None;
        self.last_ok = t;
        self.filter_time = t;
        self.scale = Some(b.3);
        self.floor = b.4;
        self.last
    }
}

/// The biggest blob of a color (dilated 7 x 7): centre and area, between min and max area.
fn blob(hsv: &Mat, lo: [u8; 3], hi: [u8; 3], min_area: usize, max_area: usize, exclude: Option<(usize, usize)>) -> Option<(P2, usize)> {
    let mut m = cv::in_range(hsv, &lo, &hi);
    if let Some((ew, eh)) = exclude {
        for y in 0..eh.min(m.h) {
            for x in 0..ew.min(m.w) {
                m.data[y * m.w + x] = 0;
            }
        }
    }
    let m = cv2::dilate(&m, &Kernel::rect(7, 7));
    let (_, comps) = cv2::components(&m);
    comps.iter().skip(1).filter(|c| c.area >= min_area && c.area <= max_area).max_by_key(|c| c.area).map(|c| ((c.cx, c.cy), c.area))
}

/// Aligns the full map from its two exit icons (orange and blue doors), which the game draws even under fog.
pub struct DoorLocator {
    arts: Arc<MapArtCache>,
    header: Option<Mat>,
    half_orange: Option<Mat>,
    half_blue: Option<Mat>,
    pub last_info: String,
    pub last_orange: Option<P2>,
    pub last_blue: Option<P2>,
    pub last_map_open: bool,
}

const DEFAULT_SCALE: f64 = 0.632;

impl DoorLocator {
    pub fn new(arts: Arc<MapArtCache>, header: Option<Mat>, orange: Option<Mat>, blue: Option<Mat>) -> DoorLocator {
        let half = |m: Option<Mat>| m.filter(|m| m.w > 1).map(|m| cv::resize(&m, 0, 0, 0.5, 0.5, Interp::Area));
        DoorLocator { arts, header, half_orange: half(orange), half_blue: half(blue), last_info: String::new(), last_orange: None, last_blue: None, last_map_open: false }
    }

    pub fn mark_closed(&mut self) {
        self.last_orange = None;
        self.last_blue = None;
        self.last_map_open = false;
        self.last_info = "map not open".into();
    }

    /// The full map screen's title icon (top left).
    pub fn is_map_open(&self, small1080: &Mat, hx: usize) -> bool {
        let Some(h) = &self.header else { return true };
        let (aw, ah) = ((small1080.w - hx.min(small1080.w)).min(400), small1080.h.min(200));
        if aw < h.w || ah < h.h {
            return false;
        }
        let roi = small1080.roi(hx, 0, aw, ah);
        cv2::match_template(&roi, h).min_max_loc().1 >= 0.8
    }

    fn find_icon(half: &Mat, tpl: Option<&Mat>, hx: usize) -> (Option<P2>, f64) {
        const H: f64 = 0.5;
        let Some(t) = tpl else { return (None, 0.0) };
        if half.w < t.w || half.h < t.h {
            return (None, 0.0);
        }
        let mut res = cv2::match_template(half, t);
        let (ew, eh) = ((((hx + 400) as f64) * H) as usize, (120.0 * H) as usize);
        let lw = (((hx + 150) as f64) * H) as usize;
        for y in 0..res.h {
            for x in 0..res.w {
                if (x < ew && y < eh) || x < lw {
                    res.data[y * res.w + x] = -1.0;
                }
            }
        }
        let (_, max, _, loc) = res.min_max_loc();
        let p = if max >= 0.75 { Some(((loc.0 as f64 + t.w as f64 / 2.0) / H, (loc.1 as f64 + t.h as f64 / 2.0) / H)) } else { None };
        (p, f64::from(max))
    }

    /// Which layout the open map shows and where: the door icons' direction and distance pick it, revealed floor
    /// separates look-alikes. `arrow` gets the player arrow's spot (client px).
    pub fn locate(&mut self, frame: &Mat, candidates: &[&Layout], arrow: &mut Option<P2>, preferred: Option<i64>, favoured: Option<&[i64]>) -> Option<MapPose> {
        *arrow = None;
        let (ux, _, _, uh) = hud(frame.w, frame.h);
        let f = 1080.0 / uh as f64;
        let hx = (ux as f64 * f).round() as usize;
        let small = cv::resize(frame, 0, 0, f, f, if f < 1.0 { Interp::Area } else { Interp::Linear });
        self.last_orange = None;
        self.last_blue = None;
        self.last_map_open = self.is_map_open(&small, hx);
        if !self.last_map_open {
            self.last_info = "map not open".into();
            return None;
        }
        let hsv = cv::bgr2hsv(&small);
        let hud_ex = ((hx + 320).min(small.w), 300.min(small.h));
        let (mut o, mut b);
        let scores;
        if self.half_orange.is_some() && self.half_blue.is_some() {
            let half = cv::resize(&small, 0, 0, 0.5, 0.5, Interp::Area);
            let (oc, os) = Self::find_icon(&half, self.half_orange.as_ref(), hx);
            let (bc, bs) = Self::find_icon(&half, self.half_blue.as_ref(), hx);
            o = oc.map(|c| (c, 1));
            b = bc.map(|c| (c, 1));
            scores = format!("icons o{os:.2} b{bs:.2}");
        } else {
            o = blob(&hsv, [5, 75, 90], [19, 255, 255], 30, 2500, Some(hud_ex));
            b = blob(&hsv, [100, 100, 100], [125, 255, 255], 30, 2500, Some(hud_ex));
            scores = String::new();
        }
        const ANCHOR_Y: f64 = 11.0;
        o = o.map(|(c, a)| ((c.0, c.1 + ANCHOR_Y), a));
        b = b.map(|(c, a)| ((c.0, c.1 + ANCHOR_Y), a));
        self.last_orange = o.map(|(c, _)| (c.0 / f, c.1 / f));
        self.last_blue = b.map(|(c, _)| (c.0 / f, c.1 / f));
        if let Some((c, _)) = blob(&hsv, [20, 70, 100], [35, 255, 255], 150, 4000, Some(hud_ex)) {
            *arrow = Some((c.0 / f, c.1 / f));
        }
        let (Some((oo, _)), Some((bb, _))) = (o, b) else {
            self.last_info = format!("doors: orange {}, blue {} ({scores})", if o.is_none() { "missing" } else { "ok" }, if b.is_none() { "missing" } else { "ok" });
            return None;
        };
        let (wx, wy) = (bb.0 - oo.0, bb.1 - oo.1);
        let dist = (wx * wx + wy * wy).sqrt();
        if dist < 25.0 {
            self.last_info = "doors overlap".into();
            return None;
        }
        let ang = wx.atan2(-wy).to_degrees();
        let mut lit = cv::in_range(&hsv, &[0, 0, 141], &[180, 40, 255]);
        for y in 0..hud_ex.1 {
            for x in 0..hud_ex.0 {
                lit.data[y * lit.w + x] = 0;
            }
        }
        let lit_count = lit.count_nonzero();
        let mut scored: Vec<(&Layout, f64, f64, f64)> = vec![];
        for &l in candidates {
            let (Some(or), Some(bl)) = (l.orange(), l.blue()) else { continue };
            let (oi, bi) = (&or.img, &bl.img);
            let (vx, vy) = (bi[0] - oi[0], bi[1] - oi[1]);
            let vlen = (vx * vx + vy * vy).sqrt();
            let a = vx.atan2(-vy).to_degrees();
            let err = (((a - ang) % 360.0 + 540.0) % 360.0 - 180.0).abs();
            let s = dist / vlen;
            if err > 8.0 || !(0.1..=6.0).contains(&s) {
                continue;
            }
            let mut cover = -1.0;
            if lit_count > 5000
                && let Some(drawn) = self.arts.get(l, 0)
            {
                let m = [s, 0.0, oo.0 - s * oi[0], 0.0, s, oo.1 - s * oi[1]];
                let warped = cv2::warp_affine(&drawn.alpha, m, small.w, small.h, false);
                let both = warped.data.iter().zip(&lit.data).filter(|(w, l)| **w > 128 && **l != 0).count();
                cover = both as f64 / lit_count as f64;
            }
            scored.push((l, err, s, cover));
        }
        self.last_info = format!("doors {ang:.1}° {:.0}px lit {lit_count}: {}", dist / f,
            scored.iter().map(|x| format!("{}:{:.1}° c{:.2} s{:.3}", x.0.number, x.1, x.3, x.2)).collect::<Vec<_>>().join("  "));
        if scored.is_empty() {
            return None;
        }
        let key = |x: &(&Layout, f64, f64, f64)| if x.3 >= 0.0 { x.3 - x.1 * 0.01 } else { -x.1 };
        let mut ranked = scored.clone();
        ranked.sort_by(|a, b| key(b).total_cmp(&key(a)));
        let mut best = ranked[0];
        if best.3 >= 0.0 && best.3 < 0.6 {
            return None;
        }
        if ranked.len() > 1 {
            let next = ranked[1];
            let clear = if best.3 >= 0.0 { best.3 - next.3 > 0.15 } else { next.1 - best.1 > 2.5 };
            if !clear {
                let off = |sc: f64| (sc / DEFAULT_SCALE).ln().abs();
                let mut close: Vec<(&Layout, f64, f64, f64)> = ranked.iter().copied().filter(|x| x.3 < 0.0 || x.3 >= best.3 - 0.15).collect();
                close.sort_by(|a, b| off(a.2).total_cmp(&off(b.2)));
                let pi = preferred.and_then(|p| close.iter().position(|x| x.0.number == p));
                let fav: Vec<_> = favoured.map_or(vec![], |fv| close.iter().copied().filter(|x| fv.contains(&x.0.number)).collect());
                if let Some(i) = pi {
                    best = close[i];
                    self.last_info += &format!("  (tie -> minimap's layout {})", best.0.number);
                } else if fav.len() == 1 {
                    best = fav[0];
                    self.last_info += &format!("  (tie -> difficulty's layout {})", best.0.number);
                } else if off(close[0].2) < 1.05f64.ln() && (close.len() == 1 || off(close[1].2) > 1.12f64.ln()) {
                    best = close[0];
                    self.last_info += &format!("  (tie -> default zoom picks {})", best.0.number);
                } else {
                    self.last_info += "  (ambiguous)";
                    return None;
                }
            }
        }
        let sc = best.2 / f;
        let bo = &best.0.orange().unwrap().img;
        Some(MapPose { layout: best.0.number, scale: sc, tx: oo.0 / f - sc * bo[0], ty: oo.1 / f - sc * bo[1], inliers: 100, rotation: 0.0 })
    }
}

/// Explored floor on the full map (light grey or tan), without the title, zoom bar and icons.
fn screen_floor(frame1080: &Mat, hx: usize) -> Mat {
    let hsv = cv::bgr2hsv(frame1080);
    let mut floor = cv::bitwise_or(&cv::in_range(&hsv, &[0, 0, 141], &[180, 40, 255]), &cv::in_range(&hsv, &[5, 0, 141], &[30, 95, 255]));
    let (w, h) = (floor.w, floor.h);
    for y in 0..h {
        for x in 0..w {
            if (x < (hx + 320).min(w) && y < 300.min(h)) || x < (hx + 140).min(w) {
                floor.data[y * w + x] = 0;
            }
        }
    }
    let icons = cv2::dilate(&cv::in_range(&hsv, &[0, 101, 91], &[180, 255, 255]), &Kernel::rect(25, 25));
    let icons2 = icon_mask(&hsv, 25);
    for i in 0..floor.data.len() {
        if icons.data[i] != 0 || icons2.data[i] != 0 {
            floor.data[i] = 0;
        }
    }
    floor
}

/// Exact placement of the full map: the explored floor on screen against the layout's floor shape, searching zoom
/// and position around a first guess.
pub struct FloorRefiner {
    arts: Arc<MapArtCache>,
    art_floor: HashMap<(i64, usize), MatF>,
    pub last_info: String,
    pub last_score: f64,
    pub floor: usize,
}

const K: f64 = 0.5;

struct Prepared {
    f: f64,
    lit: usize,
    bx: (usize, usize, usize, usize),
    matcher: Option<Masked>,
}

impl FloorRefiner {
    pub fn new(arts: Arc<MapArtCache>) -> FloorRefiner {
        FloorRefiner { arts, art_floor: HashMap::new(), last_info: String::new(), last_score: 0.0, floor: 0 }
    }

    pub fn trim(&mut self, keep: impl Fn(i64) -> bool) {
        self.art_floor.retain(|k, _| keep(k.0));
    }

    fn art(&mut self, l: &Layout, level: usize) -> Option<MatF> {
        if let Some(a) = self.art_floor.get(&(l.number, level)) {
            return Some(a.clone());
        }
        let a = self.arts.get(l, level)?.floor_binary().to_f32(1.0);
        self.art_floor.insert((l.number, level), a.clone());
        Some(a)
    }

    fn prepare(frame: &Mat) -> Prepared {
        let (ux, _, _, uh) = hud(frame.w, frame.h);
        let f = 1080.0 / uh as f64;
        let f1080 = cv::resize(frame, 0, 0, f, f, Interp::Area);
        let fl = screen_floor(&f1080, (ux as f64 * f).round() as usize);
        let lit = fl.count_nonzero();
        let mut p = Prepared { f, lit, bx: (0, 0, 0, 0), matcher: None };
        if lit < 2000 {
            return p;
        }
        let small = cv2::resize_f(&fl.to_f32(1.0 / 255.0), 0, 0, K, K, false);
        let dil = cv2::dilate(&fl, &Kernel::rect(15, 15));
        let mask = cv::resize(&dil, small.w, small.h, 0.0, 0.0, Interp::Nearest);
        p.bx = cv2::bounding_rect(&mask);
        if p.bx.2 >= 20 && p.bx.3 >= 20 {
            let t = cv2::roi_f(&small, p.bx.0, p.bx.1, p.bx.2, p.bx.3);
            let m = mask.roi(p.bx.0, p.bx.1, p.bx.2, p.bx.3);
            p.matcher = Some(Masked::from_f32(&t, &m));
        }
        p
    }

    /// Best pose near the guess, or None: spread = relative zoom range, window = position range (1080p px).
    pub fn refine(&mut self, frame: &Mat, guess: &MapPose, layout: &Layout, spread: f64, window: i64) -> Option<MapPose> {
        let prep = Self::prepare(frame);
        let floors = LayoutDb::floor_count(layout);
        let (mut best_pose, mut best_score, mut best_info, mut best_floor) = (None, -1.0, String::new(), 0);
        let mut order: Vec<usize> = (0..floors).collect();
        order.sort_by_key(|&f| if f == self.floor { 0 } else { 1 });
        for fl in order {
            let p = self.refine_on(&prep, guess, layout, spread, window, fl);
            if self.last_score > best_score {
                best_score = self.last_score;
                best_pose = p;
                best_info = self.last_info.clone();
                best_floor = fl;
            }
            if best_score >= 0.6 {
                break;
            }
        }
        self.last_score = best_score.max(0.0);
        self.last_info = best_info + &if floors > 1 { format!(" level {best_floor}") } else { String::new() };
        if best_pose.is_some() {
            self.floor = best_floor;
        }
        best_pose
    }

    fn refine_on(&mut self, p: &Prepared, guess: &MapPose, layout: &Layout, spread: f64, window: i64, fl: usize) -> Option<MapPose> {
        self.last_score = 0.0;
        if p.lit < 2000 {
            self.last_info = format!("refine: little floor ({})", p.lit);
            return None;
        }
        let tpl = p.matcher.as_ref()?;
        let f = p.f;
        let (s, tx, ty) = (guess.scale * f, guess.tx * f, guess.ty * f);
        let (x0, y0) = (p.bx.0 as f64 / K, p.bx.1 as f64 / K);
        let art = self.art(layout, fl)?;
        let mut best: Option<(f64, f64, f64, f64)> = None;
        let search = |base: f64, bx: f64, by: f64, spr: f64, steps: usize, win: i64, best: &mut Option<(f64, f64, f64, f64)>| {
            for i in 0..steps {
                let sc = base * if steps == 1 { 1.0 } else { ((1.0 - spr).ln() + ((1.0 + spr).ln() - (1.0 - spr).ln()) * i as f64 / (steps - 1) as f64).exp() };
                let a = cv2::resize_f(&art, 0, 0, sc * K, sc * K, false);
                let ex = (x0 - bx) / base * sc * K;
                let ey = (y0 - by) / base * sc * K;
                let w = ((win as f64 * K) as i64).max(2);
                let pp = tpl.w.max(tpl.h) as i64 + w;
                let roi = intersect((ex as i64 + pp - w, ey as i64 + pp - w, tpl.w as i64 + 2 * w, tpl.h as i64 + 2 * w), (0, 0, a.w as i64 + 2 * pp, a.h as i64 + 2 * pp));
                if roi.2 < tpl.w as i64 || roi.3 < tpl.h as i64 {
                    continue;
                }
                let mut part = MatF::new(roi.2 as usize, roi.3 as usize, 1);
                let from = intersect((roi.0 - pp, roi.1 - pp, roi.2, roi.3), (0, 0, a.w as i64, a.h as i64));
                for yy in 0..from.3 {
                    for xx in 0..from.2 {
                        let (sx, sy) = (from.0 + xx, from.1 + yy);
                        let (dx, dy) = (sx - (roi.0 - pp), sy - (roi.1 - pp));
                        part.data[dy as usize * part.w + dx as usize] = a.data[sy as usize * a.w + sx as usize];
                    }
                }
                let mut r = tpl.run_f32(&part);
                cv2::clean_scores(&mut r);
                let (_, mx, _, loc) = r.min_max_loc();
                let mx = f64::from(mx);
                if best.is_none_or(|b| mx > b.0) {
                    let ax = (roi.0 as f64 + loc.0 as f64 - pp as f64) / (sc * K);
                    let ay = (roi.1 as f64 + loc.1 as f64 - pp as f64) / (sc * K);
                    *best = Some((mx, sc, x0 - sc * ax, y0 - sc * ay));
                }
            }
        };
        search(s, tx, ty, spread, if spread > 0.1 { 15 } else { 7 }, window, &mut best);
        let c = best?;
        search(c.1, c.2, c.3, 0.02, 5, 12, &mut best);
        let b = best?;
        self.last_score = b.0;
        self.last_info = format!("refine {:.2} s{:.3} (guess s{:.3}) lit {}", b.0, b.1 / f, guess.scale, p.lit);
        if b.0 < 0.35 {
            return None;
        }
        Some(MapPose { layout: layout.number, scale: b.1 / f, tx: b.2 / f, ty: b.3 / f, inliers: guess.inliers.max(60), rotation: 0.0 })
    }
}

/// Finds the player on the island from the minimap: the island art drawn north-up at 1.2x, matched in color.
pub struct IslandTracker {
    arts: Arc<MapArtCache>,
    art: HashMap<(u64, u64), Arc<Mat>>,
    scale: Option<f64>,
    last_full_best: Option<P2>,
    last: Option<P2>,
    jump_candidate: Option<P2>,
    vel: P2,
    last_ok: f64,
    filter_time: f64,
    jump_since: f64,
    pub last_score: f64,
    /// The best score elsewhere on the island (60+ pixels away) in the last search: a near tie is a look-alike.
    pub last_second: f64,
    pub last_info: String,
    /// What a search of all of the island by its colours needs (exact.rs), and the way the camera looked.
    all: Option<Arc<Small>>,
    cone: Option<f64>,
    doubts: exact::Doubts,
    pins: exact::Pins,
    cone_was: Option<f64>,
    sought: Colours,
    /// When the colours last pinned the place (a place put from outside doesn't count).
    pinned_at: f64,
    pub colours: bool,
}

/// On the island a place pinned look after look stays pinned while the ground holds it by this many times what pins
/// one anew (exact::Pins::follows_keeping). Over the shallows between the islands the art holds a place by a little
/// less than it must, on and off from look to look: the place was right each time, yet it went unsure and sure again,
/// and once unsure for a moment it was looked for anew. Chosen on measure.rs `island_looks` and `island`, sets 0 to 2
/// and 9 (and with the minimap drawn a little otherwise than exact.rs takes the game to draw it), then held against
/// sets 7 and 8: no wrong place. Below 0.5 nothing more is told: a place then no longer stands alone
/// (exact::Look::alone).
const ISLAND_KEEPS: f64 = 0.5;

/// On the island a place a search is about to tell is first held against every place this many pixels around it
/// (exact::Look::alone_closely), not every third each way as a Sanctum's is. With the maps that came with the helper
/// the right place's dip is shallow and a pixel or two wide, and a search was sure of a look-alike 3 m off now and
/// then, or took a second search's word for a place its own check had found a look-alike of (measure.rs
/// `island_looks`, the ways of sets 7 and 8; with the game's minimap drawn a little brighter or darker than taken,
/// built maps too). Held against sets 3 and 4: no wrong place; with built maps hardly a place less told.
const ISLAND_CLOSE: f64 = 30.0;

const I_SEARCH_WORK: f64 = 0.35;
const I_TRACK_WORK: f64 = 0.7;

impl IslandTracker {
    pub fn new(arts: Arc<MapArtCache>) -> IslandTracker {
        IslandTracker { arts, art: HashMap::new(), scale: None, last_full_best: None, last: None, jump_candidate: None, vel: (0.0, 0.0), last_ok: 0.0,
            filter_time: 0.0, jump_since: 0.0, last_score: 0.0, last_second: 0.0, last_info: String::new(),
            all: None, cone: None, doubts: Default::default(), pins: Default::default(), cone_was: None, sought: Colours::Unpinned, pinned_at: 0.0, colours: true }
    }

    /// Followed, or just lost: after a while without a place (longer by the likeness, which loses it more often) the
    /// whole island is searched again.
    pub fn tracking(&self) -> bool {
        self.last.is_some() && now() - self.last_ok < if self.colours && PROVEN.load(Ordering::Relaxed) { LOST } else { 20.0 }
    }

    pub fn velocity(&self) -> P2 {
        self.vel
    }

    /// Where the player is carried on to, as they were going, in the moment since the colours last pinned them
    /// (exact::BLIND): for drawing meanwhile, never as a place told.
    pub fn carried(&self) -> Option<P2> {
        self.last.filter(|_| now() - self.pinned_at < exact::BLIND)
    }

    pub fn reset(&mut self) {
        self.scale = None;
        self.last = None;
        self.vel = (0.0, 0.0);
    }

    /// Forgets the last whole-island search's spot ("two searches at the same spot" may then pass no search made
    /// before): the game was out of front, its next pictures can be the old one.
    pub fn forget_searches(&mut self) {
        self.last_full_best = None;
    }

    pub fn release(&mut self) {
        self.all = None;
        self.art.clear();
    }

    /// What a search of all of the island needs, made ahead of the first look at its minimap (engine: as the game's
    /// log says the island is loading): taken unless a search made its own meanwhile.
    pub fn take_ready(&mut self, all: Arc<Small>) {
        self.all.get_or_insert(all);
    }

    pub fn is_ready(&self) -> bool {
        self.all.is_some()
    }

    pub fn seed(&mut self, p: P2) {
        self.last = Some(p);
        self.vel = (0.0, 0.0);
        self.last_ok = now();
        self.filter_time = self.last_ok;
        self.pins.seeded();
    }

    fn art(&mut self, island: &Layout, s: f64, work: f64) -> Option<Arc<Mat>> {
        let key = (s.to_bits(), work.to_bits());
        if let Some(a) = self.art.get(&key) {
            return Some(a.clone());
        }
        let m = Arc::new(cv::resize(&self.arts.get(island, 0)?.bgr(), 0, 0, s * work, s * work, Interp::Area));
        self.art.insert(key, m.clone());
        Some(m)
    }

    /// The player by the island art's own colours (exact.rs): followed while the place is pinned (exact::Pins), looked
    /// for around where they may have got to when it is not, or (`tracking` false) over all of the island.
    fn by_colours(&mut self, minimap: &Mat, island: &Layout, ui: f64, tracking: bool) -> Colours {
        if !self.colours {
            return Colours::Blind;
        }
        let t = now();
        self.cone = exact::camera(minimap, self.cone);
        let Some(art) = self.arts.get(island, 0).map(|a| a.bgr()) else { return Colours::Blind };
        let sheet = Sheet::whole(art.clone());
        if self.cone.is_none()
            && let (Some(was), Some(last), true) = (self.cone_was, self.last, tracking && !self.pins.sought && t - self.last_ok < exact::BLIND)
        {
            let gap = (t - self.filter_time).clamp(0.005, 0.5);
            self.cone = exact::camera_by_fit(minimap, ui, exact::ISLAND, was, &sheet, (last.0 + self.vel.0 * gap, last.1 + self.vel.1 * gap));
        }
        let Some(cone) = self.cone else {
            self.last_info = "island: too little to go by (no view cone)".into();
            return Colours::Blind;
        };
        self.cone_was = Some(cone);
        let found = |me: &mut IslandTracker, found: exact::Found, whole: bool, look: &Look| {
            me.last_score = 1.0 - found.over / 20.0;
            me.last_second = 1.0 - found.next.min(found.rival) / 12.0;
            let told = format!("off {:.1} (next {:.1}), holds by {:.2}, at ({:.0},{:.0})", found.off, found.next.min(found.rival), found.held, found.at.0, found.at.1);
            // A place a search could tell, by itself or with a second search's word: every place around it is looked
            // at first for one that fits as well. Then it is not told, and is no first word for a second search either.
            let far = exact::limit("TUNE_ISLAND_CLOSE", ISLAND_CLOSE) as i32;
            if far > 0 && found.likely() && !look.alone_closely(&sheet, found.at, found.off, far) {
                me.last_info = format!("island: fits, but another place close by fits as well ({told})");
                return Colours::Unpinned;
            }
            if me.pins.found(&found, found.sure(), 0, t, FASTEST_RIDE) {
                me.last_info = format!("island {:.2} by its colours, found: {told}", me.last_score);
                (me.last, me.vel, me.last_ok, me.filter_time, me.scale) = (Some(found.at), (0.0, 0.0), t, t, Some(exact::ISLAND));
                me.jump_candidate = None;
                if whole {
                    me.last_full_best = Some(found.at);
                }
                PROVEN.store(true, Ordering::Relaxed);
                me.pinned_at = t;
                return Colours::Pinned(found.at);
            }
            let fits = found.over <= exact::FOLLOWED;
            me.last_info = if fits { format!("island: fits, but the place is not told apart ({told})") } else { format!("island: its colours fit nowhere ({told})") };
            if fits { Colours::Unpinned } else { Colours::Blind }
        };
        if !tracking {
            let all = self.all.get_or_insert_with(|| Arc::new(Small::new(&art))).clone();
            let look = Look::whole(minimap, ui, exact::ISLAND, Some(cone));
            let Some(f) = exact::search(&look, &sheet, &all) else {
                self.last_info = "island: too little of the map shows".into();
                return Colours::Blind;
            };
            return found(self, f, true, &look);
        }
        let Some(last) = self.last else { return Colours::Blind };
        let look = Look::new(minimap, ui, exact::ISLAND, Some(cone));
        if !look.useful() {
            self.last_info = "island: too little of the map shows".into();
            return Colours::Blind;
        }
        let since = (t - self.last_ok).clamp(0.0, 8.0);
        let gap = (t - self.filter_time).clamp(0.005, 0.5);
        let pred = (last.0 + self.vel.0 * gap, last.1 + self.vel.1 * gap);
        let wide = (10.0 + 200.0 * gap) as i32;
        if !self.pins.sought && since < exact::BLIND && wide <= 40 {
            // (pinned at the look before, the player is a step from where they are expected: looked for there first)
            let mut fit = if self.pins.following() { look.expected_on(&sheet, pred, wide) } else { look.expected(&sheet, pred, wide) };
            if self.pins.follows_keeping(&look, &sheet, &fit, pred, t, exact::limit("TUNE_ISLAND_KEEPS", ISLAND_KEEPS)) {
                let moved = self.doubts.better(&look, &sheet, &fit, 160, t);
                if let Some(b) = moved {
                    fit = b;
                }
                let miss = (fit.at.0 - pred.0, fit.at.1 - pred.1);
                if moved.is_none() && miss.0.hypot(miss.1) < 60.0 {
                    // a pinned place well off where the player was expected is where they are: they turned or stopped
                    let trust = if miss.0.hypot(miss.1) > TURNED { 1.0 } else { (0.15 + fit.held * 0.6).clamp(0.15, 0.75) };
                    let to = (pred.0 + trust * miss.0, pred.1 + trust * miss.1);
                    let ease = (gap / 0.2 * trust / 0.75).min(1.0).max(if trust >= 1.0 { 0.6 } else { 0.0 });
                    for (v, (n, o)) in [(&mut self.vel.0, (to.0, last.0)), (&mut self.vel.1, (to.1, last.1))] {
                        *v = (*v + ((n - o) / gap - *v) * ease).clamp(-200.0, 200.0);
                    }
                    self.last = Some(to);
                } else {
                    (self.last, self.vel) = (Some(fit.at), (0.0, 0.0));
                }
                (self.last_score, self.last_second) = (fit.score(), 0.0);
                self.last_info = format!("island {:.2} by its colours, off {:.1}, holds by {:.2}, at ({:.0},{:.0})", fit.score(), fit.over, fit.held, fit.at.0, fit.at.1);
                (self.last_ok, self.filter_time, self.scale, self.jump_candidate) = (t, t, Some(exact::ISLAND), None);
                PROVEN.store(true, Ordering::Relaxed);
                self.pinned_at = t;
                return Colours::Pinned(self.last.unwrap_or(fit.at));
            }
            if fit.followed() {
                // carried on unseen as the player was going
                (self.last, self.filter_time, self.last_score) = (Some(pred), t, fit.score());
                self.last_info = format!("island: fits, but the place is not told apart (off {:.1}, holds by {:.2}, at ({:.0},{:.0}))", fit.over, fit.held, fit.at.0, fit.at.1);
                return Colours::Unpinned;
            }
        }
        self.pins.sought = true;
        if !self.pins.search_due(t, (I_SEEDED + 150.0 * since.min(0.6) + 60.0 * since) as i32) {
            if since < exact::BLIND {
                (self.last, self.filter_time) = (Some(pred), t);
            }
            return self.sought;
        }
        self.filter_time = t;
        let Some(f) = look.search_around(&sheet, pred, (I_SEEDED + 150.0 * since.min(0.6) + 60.0 * since) as i32) else {
            self.sought = Colours::Blind;
            return Colours::Blind;
        };
        self.sought = found(self, f, false, &look);
        self.sought
    }

    /// The player's position in island-art pixels, or None. A whole-island search is slow; the caller says when.
    pub fn locate(&mut self, minimap: &Mat, island: &Layout, ui: f64, allow_full: bool) -> Option<P2> {
        let tracking = self.tracking();
        if !tracking && !allow_full {
            return None;
        }
        match self.by_colours(minimap, island, ui, tracking) {
            Colours::Pinned(p) => return Some(p),
            Colours::Unpinned => return None,
            Colours::Blind if self.colours && PROVEN.load(Ordering::Relaxed) => return None,
            Colours::Blind => {}
        }
        let work = if tracking && self.scale.is_some() { I_TRACK_WORK } else { I_SEARCH_WORK };
        let small = cv::resize(minimap, 0, 0, work / ui, work / ui, Interp::Area);
        let hsv = cv::bgr2hsv(&small);
        let mut mask = Mat::new(small.w, small.h, 1);
        let (cx, cy) = ((small.w / 2) as i64, (small.h / 2) as i64);
        let r = (small.w.min(small.h) as f64 * 0.42) as i64;
        cv2::circle(&mut mask, cx, cy, r, 255);
        cv2::circle(&mut mask, cx, cy, (r / 4).max(5), 0);
        {
            let k5 = ((9.0 * work) as usize).max(3);
            let icons = cv2::dilate(&cv::in_range(&hsv, &[0, 121, 91], &[180, 255, 255]), &Kernel::rect(k5, k5));
            let k7 = ((7.0 * work) as usize).max(3);
            let white = cv2::dilate(&cv::in_range(&hsv, &[0, 0, 201], &[180, 44, 255]), &Kernel::rect(k7, k7));
            for i in 0..mask.data.len() {
                if icons.data[i] != 0 || white.data[i] != 0 {
                    mask.data[i] = 0;
                }
            }
        }
        let matcher = Masked::from_u8(&small, &mask);
        let scales: Vec<f64> = match (tracking, self.scale) {
            (true, Some(k)) => vec![k],
            _ => vec![1.2],
        };
        let t = now();
        let mut shortlist: Vec<(P2, f64, f64)> = vec![];
        let mut best: Option<(P2, f64, f64, f64)> = None;
        for &s in &scales {
            let kk = s * work;
            let (mut res, roi_x, roi_y);
            if tracking {
                let full = self.arts.get(island, 0)?.bgr();
                let lost = (t - self.last_ok).min(8.0);
                let reach = (100.0 + 60.0 * lost) as i64;
                let half = (reach as f64 + small.w as f64 / 2.0 / kk) as i64;
                let here = self.last.unwrap();
                let from = intersect((here.0 as i64 - half, here.1 as i64 - half, 2 * half, 2 * half), (0, 0, full.w as i64, full.h as i64));
                if from.2 <= 0 || from.3 <= 0 {
                    continue;
                }
                let part = full.roi(from.0 as usize, from.1 as usize, from.2 as usize, from.3 as usize);
                let map = cv::resize(&part, 0, 0, kk, kk, Interp::Area);
                if map.w <= small.w || map.h <= small.h {
                    continue;
                }
                res = matcher.run(&planes_u8(&map), map.w, map.h);
                roi_x = from.0 as f64 * kk;
                roi_y = from.1 as f64 * kk;
            } else {
                let Some(map) = self.art(island, s, work) else { continue };
                if map.w <= small.w || map.h <= small.h {
                    continue;
                }
                res = matcher.run(&planes_u8(&map), map.w, map.h);
                roi_x = 0.0;
                roi_y = 0.0;
            }
            cv2::clean_scores(&mut res);
            let (_, max, _, loc) = res.min_max_loc();
            if !tracking {
                let mut rc = res.clone();
                for _ in 0..5 {
                    let (_, pv, _, pl) = rc.min_max_loc();
                    if pv < 0.35 {
                        break;
                    }
                    shortlist.push((((roi_x + pl.0 as f64 + small.w as f64 / 2.0) / kk, (roi_y + pl.1 as f64 + small.h as f64 / 2.0) / kk), s, f64::from(pv)));
                    cv2::circle_f(&mut rc, pl.0 as i64, pl.1 as i64, (60.0 * kk) as i64, -1.0);
                }
            }
            cv2::circle_f(&mut res, loc.0 as i64, loc.1 as i64, (60.0 * kk) as i64, -1.0);
            let max2 = f64::from(res.min_max_loc().1);
            if best.is_none_or(|b| f64::from(max) > b.1) {
                best = Some((((roi_x + loc.0 as f64 + small.w as f64 / 2.0) / kk, (roi_y + loc.1 as f64 + small.h as f64 / 2.0) / kk), f64::from(max), max2, s));
            }
        }
        if !tracking && !shortlist.is_empty() {
            let fine_small = cv::resize(minimap, 0, 0, I_TRACK_WORK / ui, I_TRACK_WORK / ui, Interp::Area);
            let fine_mask = cv::resize(&mask, fine_small.w, fine_small.h, 0.0, 0.0, Interp::Nearest);
            let fm = Masked::from_u8(&fine_small, &fine_mask);
            let full = self.arts.get(island, 0)?.bgr();
            shortlist.sort_by(|a, b| b.2.total_cmp(&a.2));
            let mut fine: Vec<(P2, f64, f64)> = vec![];
            for &(p, s0, _) in shortlist.iter().take(6) {
                let kk = s0 * I_TRACK_WORK;
                let half = (40.0 + fine_small.w as f64 / 2.0 / kk) as i64;
                let src = intersect((p.0 as i64 - half, p.1 as i64 - half, 2 * half, 2 * half), (0, 0, full.w as i64, full.h as i64));
                if src.2 <= 0 || src.3 <= 0 {
                    continue;
                }
                let crop = cv::resize(&full.roi(src.0 as usize, src.1 as usize, src.2 as usize, src.3 as usize), 0, 0, kk, kk, Interp::Area);
                if crop.w <= fine_small.w || crop.h <= fine_small.h {
                    continue;
                }
                let mut r2 = fm.run(&planes_u8(&crop), crop.w, crop.h);
                cv2::clean_scores(&mut r2);
                let (_, fv, _, fl) = r2.min_max_loc();
                fine.push(((src.0 as f64 + (fl.0 as f64 + fine_small.w as f64 / 2.0) / kk, src.1 as f64 + (fl.1 as f64 + fine_small.h as f64 / 2.0) / kk), f64::from(fv), s0));
            }
            fine.sort_by(|a, b| b.1.total_cmp(&a.1));
            if let Some(top) = fine.first() {
                let second = fine.iter().skip(1).filter(|x| (x.0.0 - top.0.0).abs() + (x.0.1 - top.0.1).abs() > 60.0).map(|x| x.1).fold(0.0, f64::max);
                best = Some((top.0, top.1, second, top.2));
            }
        }
        let b = best?;
        self.last_score = b.1;
        self.last_second = b.2;
        self.last_info = format!("island {:.2} (2nd {:.2}) at ({:.0},{:.0}) s{:.2}", b.1, b.2, b.0.0, b.0.1, b.3);
        let dt = (t - self.filter_time).clamp(0.005, 0.5);
        let near_expected = tracking && t - self.last_ok < 1.5 && self.last.is_some_and(|l| (b.0.0 - (l.0 + self.vel.0 * dt)).abs() + (b.0.1 - (l.1 + self.vel.1 * dt)).abs() < 40.0);
        let mut ok = if tracking { b.1 >= if near_expected { 0.30 } else { 0.42 } } else { b.1 >= 0.6 && b.2 < b.1 * 0.97 };
        if !tracking {
            let repeat = self.last_full_best.is_some_and(|l| (l.0 - b.0.0).abs() + (l.1 - b.0.1).abs() < 80.0 && b.1 >= 0.5);
            self.last_full_best = Some(b.0);
            ok |= repeat;
        }
        if !ok {
            self.filter_time = t;
            return None;
        }
        let pred = match (self.last, tracking) {
            (Some(l), true) => (l.0 + self.vel.0 * dt, l.1 + self.vel.1 * dt),
            _ => b.0,
        };
        if tracking && (b.0.0 - pred.0).abs() + (b.0.1 - pred.1).abs() > 80.0 {
            let agrees = self.jump_candidate.is_some_and(|j| (j.0 - b.0.0).abs() + (j.1 - b.0.1).abs() < 40.0);
            if !agrees {
                self.jump_since = t;
            }
            self.jump_candidate = Some(b.0);
            if !agrees || t - self.jump_since < 0.03 {
                return Some(pred);
            }
            self.last = Some(b.0);
            self.vel = (0.0, 0.0);
        } else if !tracking {
            self.last = Some(b.0);
            self.vel = (0.0, 0.0);
        } else {
            let (rx, ry) = (b.0.0 - pred.0, b.0.1 - pred.1);
            self.last = Some((pred.0 + 0.55 * rx, pred.1 + 0.55 * ry));
            self.vel = (self.vel.0 + 0.12 * rx / dt, self.vel.1 + 0.12 * ry / dt);
            let sp = (self.vel.0 * self.vel.0 + self.vel.1 * self.vel.1).sqrt();
            if sp > 120.0 {
                self.vel = (self.vel.0 * 120.0 / sp, self.vel.1 * 120.0 / sp);
            }
        }
        self.jump_candidate = None;
        self.last_ok = t;
        self.filter_time = t;
        self.scale = Some(b.3);
        self.last
    }
}

/// The game's own map icons on a picture (sprites with their transparency as the mask).
pub struct MapIcons {
    cache: Mutex<HashMap<(PathBuf, usize), Arc<(Mat, Mat, Masked)>>>,
}

impl Default for MapIcons {
    fn default() -> Self {
        MapIcons { cache: Mutex::new(HashMap::new()) }
    }
}

impl MapIcons {
    fn sprite(&self, path: &Path, size: usize) -> Option<Arc<(Mat, Mat, Masked)>> {
        if let Some(s) = self.cache.lock().unwrap().get(&(path.to_path_buf(), size)) {
            return Some(s.clone());
        }
        let rgba = imread(path)?;
        if rgba.c != 4 {
            return None;
        }
        let small = cv::resize(&rgba, size, size, 0.0, 0.0, Interp::Area);
        let bgr = cv::bgra2bgr(&small);
        let mask = cv::threshold(&small.channel(3), 128.0, 255.0, cv::Thresh::Binary);
        let m = Masked::from_u8(&bgr, &mask);
        let s = Arc::new((bgr, mask, m));
        self.cache.lock().unwrap().insert((path.to_path_buf(), size), s.clone());
        Some(s)
    }

    /// Matches of an icon in a 1080p-scaled picture, strongest first, at least `apart` px from each other.
    pub fn find(&self, bgr: &Mat, icon: &Path, sizes: &[usize], min_score: f64, max: usize, apart: i64) -> Vec<(P2, f64, usize)> {
        let mut all = vec![];
        let planes = planes_u8(bgr);
        for &size in sizes {
            let Some(s) = self.sprite(icon, size) else { continue };
            if bgr.w <= size || bgr.h <= size {
                continue;
            }
            let mut res = s.2.run(&planes, bgr.w, bgr.h);
            for v in res.data.iter_mut() {
                if v.is_nan() {
                    *v = -1.0;
                }
                if *v > 1.0 {
                    *v = 0.0;
                }
            }
            for _ in 0..max {
                let (_, v, _, loc) = res.min_max_loc();
                if f64::from(v) < min_score {
                    break;
                }
                all.push(((loc.0 as f64 + size as f64 / 2.0, loc.1 as f64 + size as f64 / 2.0), f64::from(v), size));
                cv2::circle_f(&mut res, loc.0 as i64, loc.1 as i64, apart, -1.0);
            }
        }
        all.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut kept: Vec<(P2, f64, usize)> = vec![];
        for c in all {
            if kept.len() < max && kept.iter().all(|k| (k.0.0 - c.0.0).abs() + (k.0.1 - c.0.1).abs() > apart as f64) {
                kept.push(c);
            }
        }
        kept
    }
}

/// Which way the player faces: the arrow sprite rotated in 2.5 degree steps and matched at the minimap centre; or
/// from the white view cone.
pub struct HeadingDetector {
    bank: Vec<(f64, usize, usize, Masked)>,
    pub last_score: f64,
    eggs: Vec<(usize, usize, Masked)>,
}

impl HeadingDetector {
    pub fn new(sprite: &Path, icons_dir: &Path) -> HeadingDetector {
        let mut bank = vec![];
        if let Some(rgba) = imread(sprite).filter(|m| m.c == 4) {
            let small = cv::resize(&rgba, 0, 0, 0.40, 0.40, Interp::Area);
            let mut a = 0.0;
            while a < 360.0 {
                let m = cv2::rotation_matrix(small.w as f64 / 2.0, small.h as f64 / 2.0, -a, 1.0);
                let r = cv2::warp_affine(&small, m, small.w, small.h, true);
                let bgr = cv::bgra2bgr(&r);
                let mask = cv::threshold(&r.channel(3), 150.0, 255.0, cv::Thresh::Binary);
                bank.push((a, bgr.w, bgr.h, Masked::from_u8(&bgr, &mask)));
                a += 2.5;
            }
        }
        let eggs = ["hud_egg_marker.png", "hud_egg_marker2.png"].iter().filter_map(|n| {
            let t = imread(&icons_dir.join(n))?;
            let t = if t.c == 4 { cv::bgra2bgr(&t) } else { t };
            let mut m = Mat::new(t.w, t.h, 1);
            cv2::circle(&mut m, (t.w / 2) as i64, (t.h / 2) as i64, (t.w / 2) as i64 - 2, 255);
            cv2::circle(&mut m, t.w as i64 - 3, t.h as i64 - 3, (t.w / 3) as i64, 0);
            Some((t.w, t.h, Masked::from_u8(&t, &m)))
        }).collect();
        HeadingDetector { bank, last_score: 0.0, eggs }
    }

    /// How much the minimap's centre looks like the egg marker (0-1).
    pub fn egg_score(&self, minimap: &Mat, ui: f64) -> f64 {
        if self.eggs.is_empty() {
            return 0.0;
        }
        let half = ((15.0 + 12.0) * ui) as i64;
        let (cx, cy) = ((minimap.w / 2) as i64, (minimap.h / 2) as i64);
        let roi = intersect((cx - half, cy - half, 2 * half, 2 * half), (0, 0, minimap.w as i64, minimap.h as i64));
        let crop = cv::resize(&minimap.roi(roi.0 as usize, roi.1 as usize, roi.2 as usize, roi.3 as usize), 0, 0, 1.0 / ui, 1.0 / ui, Interp::Area);
        let planes = planes_u8(&crop);
        let mut best = 0f64;
        for (w, h, m) in &self.eggs {
            if crop.w <= *w || crop.h <= *h {
                continue;
            }
            let mut res = m.run(&planes, crop.w, crop.h);
            for v in res.data.iter_mut() {
                if v.is_nan() {
                    *v = -1.0;
                }
                if *v > 1.0 {
                    *v = 0.0;
                }
            }
            best = best.max(f64::from(res.min_max_loc().1));
        }
        best
    }

    /// Degrees clockwise from north, or None; `hint` = the heading a moment ago (searched around first).
    pub fn detect(&mut self, minimap: &Mat, ui: f64, hint: Option<f64>) -> Option<f64> {
        if self.bank.is_empty() {
            return None;
        }
        let half = (24.0 * ui) as i64;
        let (cx, cy) = ((minimap.w / 2) as i64, (minimap.h / 2) as i64);
        let roi = intersect((cx - half, cy - half, half * 2, half * 2), (0, 0, minimap.w as i64, minimap.h as i64));
        let crop = cv::resize(&minimap.roi(roi.0 as usize, roi.1 as usize, roi.2 as usize, roi.3 as usize), 48, 48, 0.0, 0.0, Interp::Area);
        let planes = planes_u8(&crop);
        let score = |i: usize| -> f64 {
            let (_, w, h, m) = &self.bank[i];
            if crop.w < *w || crop.h < *h {
                return -1.0;
            }
            let mut res = m.run(&planes, crop.w, crop.h);
            for v in res.data.iter_mut() {
                if v.is_nan() {
                    *v = -1.0;
                }
                if *v > 1.0 {
                    *v = 0.0;
                }
            }
            f64::from(res.min_max_loc().1)
        };
        let n = self.bank.len() as i64;
        let (mut best, mut best_score) = (0i64, -1.0);
        if let Some(h0) = hint {
            let c0 = ((h0 / 2.5).round() as i64).rem_euclid(n);
            for d in (-9..=9).step_by(3) {
                let i = (c0 + d).rem_euclid(n);
                let sc = score(i as usize);
                if sc > best_score {
                    best_score = sc;
                    best = i;
                }
            }
            let mid = best;
            for d in [-2, -1, 1, 2] {
                let i = (mid + d).rem_euclid(n);
                let sc = score(i as usize);
                if sc > best_score {
                    best_score = sc;
                    best = i;
                }
            }
            if best_score >= 0.65 {
                self.last_score = best_score;
                return Some(self.bank[best as usize].0);
            }
            best_score = -1.0;
            best = 0;
        }
        let step = 6;
        for i in (0..n).step_by(step as usize) {
            let sc = score(i as usize);
            if sc > best_score {
                best_score = sc;
                best = i;
            }
        }
        let coarse = best;
        for d in -step + 1..step {
            if d == 0 {
                continue;
            }
            let i = (coarse + d).rem_euclid(n);
            let sc = score(i as usize);
            if sc > best_score {
                best_score = sc;
                best = i;
            }
        }
        self.last_score = best_score;
        (best_score >= 0.65).then(|| self.bank[best as usize].0)
    }
}

/// Per-slice mean near-white level of the ring around the player.
fn cone_profile(small: &Mat, bins: usize) -> Vec<f64> {
    let (w, h) = (small.w, small.h);
    let (cx, cy) = (w as f64 / 2.0, h as f64 / 2.0);
    let r_big = cx.min(cy) * 0.84;
    let (r0, r1) = (r_big * 0.14, r_big * 0.55);
    let bx0 = ((cx - r1 - 1.0).floor().max(0.0)) as usize;
    let by0 = ((cy - r1 - 1.0).floor().max(0.0)) as usize;
    let bx1 = ((cx + r1 + 1.0).ceil() as usize).min(w);
    let by1 = ((cy + r1 + 1.0).ceil() as usize).min(h);
    let part = small.roi(bx0, by0, bx1 - bx0, by1 - by0);
    let hsv = cv::bgr2hsv(&part);
    let mut sum = vec![0f64; bins];
    let mut n = vec![0i64; bins];
    for y in by0..by1 {
        for x in bx0..bx1 {
            let (dx, dy) = (x as f64 + 0.5 - cx, y as f64 + 0.5 - cy);
            let r = (dx * dx + dy * dy).sqrt();
            if r < r0 || r > r1 {
                continue;
            }
            let ang = (dx.atan2(-dy).to_degrees() + 360.0) % 360.0;
            let b = ((ang / (360.0 / bins as f64)) as usize) % bins;
            let i = ((y - by0) * part.w + (x - bx0)) * 3;
            let (sat, val) = (hsv.data[i + 1], hsv.data[i + 2]);
            if sat < 50 && val > 205 {
                sum[b] += (f64::from(val - 205) / 35.0).min(1.0);
            }
            n[b] += 1;
        }
    }
    (0..bins).map(|i| if n[i] > 0 { sum[i] / n[i] as f64 } else { 0.0 }).collect()
}

/// The best arc of `win` slices (first slice, sum); ties keep the first.
fn best_arc(prof: &[f64], win: usize) -> (usize, f64) {
    let bins = prof.len();
    if prof.iter().all(|&v| v == 0.0) {
        return (0, 0.0);
    }
    let (mut best, mut best_sum) = (0usize, -1.0);
    for i in 0..bins {
        let t: f64 = (0..win).map(|j| prof[(i + j) % bins]).sum();
        if t > best_sum {
            best_sum = t;
            best = i;
        }
    }
    (best, best_sum)
}

fn outside(prof: &[f64], best: usize, win: usize) -> f64 {
    let bins = prof.len();
    let mut rest: Vec<f64> = (0..bins).filter(|&i| (i as i64 - best as i64).rem_euclid(bins as i64) as usize >= win).map(|i| prof[i]).collect();
    rest.sort_by(f64::total_cmp);
    rest[rest.len() / 2]
}

/// Which way the camera looks, from the white view cone the minimap draws: degrees and confidence.
pub fn from_view_cone(minimap: &Mat, ui: f64) -> (Option<f64>, f64) {
    let k = 210.0 / minimap.w.min(minimap.h) as f64;
    let small = cv::resize(minimap, 0, 0, k, k, Interp::Area);
    const BINS: usize = 360;
    let raw = cone_profile(&small, BINS);
    let prof: Vec<f64> = (0..BINS).map(|i| (-2i64..=2).map(|j| raw[(i as i64 + j).rem_euclid(BINS as i64) as usize]).sum::<f64>() / 5.0).collect();
    const WIN: usize = 72;
    let (best, best_sum) = best_arc(&prof, WIN);
    let inside = best_sum / WIN as f64;
    let out = outside(&prof, best, WIN);
    let conf = (inside - out).clamp(0.0, 1.0);
    if inside < 0.25 || inside < out * 2.0 + 0.1 {
        return (None, conf);
    }
    let mut arc: Vec<f64> = (0..WIN).map(|j| prof[(best + j) % BINS]).collect();
    arc.sort_by(f64::total_cmp);
    let plateau = arc[(arc.len() as f64 * 0.75) as usize];
    let level = out + 0.5 * (plateau - out);
    let mid = ((best + WIN / 2) % BINS) as i64;
    let edge = |step: i64| -> Option<f64> {
        for d in 0..100i64 {
            let a = (mid + step * d).rem_euclid(BINS as i64) as usize;
            let b = (mid + step * (d + 1)).rem_euclid(BINS as i64) as usize;
            if prof[a] >= level && prof[b] < level {
                return Some(mid as f64 + step as f64 * (d as f64 + (prof[a] - level) / (prof[a] - prof[b]).max(1e-9)));
            }
        }
        None
    };
    if let (Some(l), Some(r)) = (edge(-1), edge(1))
        && (35.0..=140.0).contains(&(r - l))
    {
        return (Some((((l + r) / 2.0 + 0.5) % 360.0 + 360.0) % 360.0), conf);
    }
    from_view_cone_centroid(minimap, ui)
}

/// The fallback reader: the brightness-weighted centre of the brightest 72-degree arc, at half resolution.
pub fn from_view_cone_centroid(minimap: &Mat, _ui: f64) -> (Option<f64>, f64) {
    let k = 105.0 / minimap.w.min(minimap.h) as f64;
    let small = cv::resize(minimap, 0, 0, k, k, Interp::Area);
    const BINS: usize = 90;
    let prof = cone_profile(&small, BINS);
    const WIN: usize = 18;
    let (best, best_sum) = best_arc(&prof, WIN);
    let inside = best_sum / WIN as f64;
    let out = outside(&prof, best, WIN);
    let conf = (inside - out).clamp(0.0, 1.0);
    if inside < 0.25 || inside < out * 2.0 + 0.1 {
        return (None, conf);
    }
    let (mut sx, mut sy) = (0.0, 0.0);
    for j in 0..WIN {
        let i = (best + j) % BINS;
        let a = ((i * 4 + 2) as f64).to_radians();
        sx += prof[i] * a.sin();
        sy += prof[i] * a.cos();
    }
    (Some((sx.atan2(sy).to_degrees() + 360.0) % 360.0), conf)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A map's colours on the dark panel are the same numbers whichever way they are read: with the art, or later
    /// by themselves; and each is the arithmetic's (the table is only that, worked out once).
    #[test]
    fn a_maps_colours_on_the_panel_are_the_same_read_either_way() {
        let (w, h) = (256usize, 64usize);
        let mut rgba = vec![0u8; w * h * 4];
        for (i, p) in rgba.chunks_exact_mut(4).enumerate() {
            let (x, y) = (i % w, i / w);
            p.copy_from_slice(&[(x * 7 + y * 3) as u8, (x * 13 + y * 5) as u8, (255 - x) as u8 ^ (y as u8).wrapping_mul(37), (x + y * 11) as u8]);
        }
        let path = std::env::temp_dir().join(format!("sanctum-panel-{}.png", std::process::id()));
        crate::game_layouts::write_png(&path, w, h, &rgba).unwrap();
        // read: blue, green, red, alpha
        let read = imread(&path).unwrap();
        assert_eq!((read.w, read.h, read.c), (w, h, 4));
        assert!(read.data.chunks_exact(4).zip(rgba.chunks_exact(4)).all(|(p, q)| p == [q[2], q[1], q[0], q[3]]));
        let (with, later) = (MapArt::load_with(&path, (w, h), true).unwrap(), MapArt::load(&path, (w, h)).unwrap());
        // (the colours read later are read from the file again)
        assert_eq!(with.bgr().data, later.bgr().data);
        let _ = std::fs::remove_file(&path);
        assert_eq!((&with.gray.data, &with.alpha.data), (&later.gray.data, &later.alpha.data));
        let grey = cv::bgr2gray(&read);
        for (i, p) in read.data.chunks_exact(4).enumerate() {
            assert_eq!(with.bgr().data[i * 3..i * 3 + 3], [on_panel(p[0], p[3]), on_panel(p[1], p[3]), on_panel(p[2], p[3])], "pixel {i}");
            assert_eq!((with.gray.data[i], with.alpha.data[i]), (on_panel(grey.data[i], p[3]), p[3]), "pixel {i}");
        }
        // every alpha is in the picture; a colour fully there is itself, one not there at all is the panel's
        assert!((0..=255u8).all(|a| read.data.chunks_exact(4).any(|p| p[3] == a)));
        assert!((0..=255u8).all(|c| (on_panel(c, 255), on_panel(c, 0)) == (c, 20)));
        // a picture without alpha (three colours a pixel) is read the same way round
        let rgb: Vec<u8> = rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        {
            let mut enc = png::Encoder::new(std::fs::File::create(&path).unwrap(), w as u32, h as u32);
            enc.set_color(png::ColorType::Rgb);
            enc.write_header().unwrap().write_image_data(&rgb).unwrap();
        }
        let read = imread(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert!(read.c == 3 && read.data.chunks_exact(3).zip(rgb.chunks_exact(3)).all(|(p, q)| p == [q[2], q[1], q[0]]));
    }
    use crate::cv2::tests::AS_BEFORE;
    use std::time::{Duration, Instant};

    /// A made-up floor's art: rooms joined by corridors, grey floor on a transparent sheet.
    fn floor_art(w: usize, h: usize, mut seed: u64) -> Vec<u8> {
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
        for _ in 0..w * h / 16_000 {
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

    fn paint(m: &mut Mat, x0: usize, y0: usize, x1: usize, y1: usize, bgr: [u8; 3]) {
        for y in y0..y1 {
            for x in x0..x1 {
                m.data[(y * m.w + x) * 3..(y * m.w + x) * 3 + 3].copy_from_slice(&bgr);
            }
        }
    }

    #[test]
    fn the_sea_stays_not_floor_and_only_icons_are_cut() {
        // Season 2's dark blue sea around a grey corridor, and one small bright blue icon on the corridor
        let mut m = Mat::new(210, 210, 3);
        paint(&mut m, 0, 0, 210, 210, [150, 100, 60]);
        paint(&mut m, 95, 0, 115, 210, [180, 180, 180]);
        paint(&mut m, 97, 150, 113, 166, [235, 160, 40]);
        let (floor, _, _, disc) = minimap_floor(&m, 1.0);
        let at = |m: &Mat, x: usize, y: usize| m.data[y * m.w + x] != 0;
        assert!(at(&disc, 40, 105) && !at(&floor, 40, 105), "the sea is compared, as no floor");
        assert!(at(&floor, 105, 40), "the corridor is floor");
        assert!(!at(&disc, 105, 158), "the icon is left out");
    }

    #[test]
    fn the_view_cone_is_left_out() {
        // dark ground, a room south of the arrow, and the pale cone opening north over the ground
        let mut m = Mat::new(210, 210, 3);
        m.data.fill(40);
        paint(&mut m, 60, 130, 150, 190, [180, 180, 180]);
        let (c, n) = (105.0, 210);
        for y in 0..n {
            for x in 0..n {
                let (dx, dy) = (x as f64 + 0.5 - c, y as f64 + 0.5 - c);
                if dy < 0.0 && dx.abs() < -dy * 0.9 && (dx * dx + dy * dy).sqrt() < 92.0 {
                    paint(&mut m, x, y, x + 1, y + 1, [175, 172, 170]);
                }
            }
        }
        let (floor, _, _, disc) = minimap_floor(&m, 1.0);
        let at = |m: &Mat, x: usize, y: usize| m.data[y * m.w + x] != 0;
        assert!(!at(&floor, 105, 50) && !at(&disc, 105, 50), "the cone is neither floor nor compared");
        assert!(at(&floor, 105, 160), "the room is floor");
        assert!(at(&disc, 30, 105), "the rest of the minimap is compared");
    }

    /// The minimap the game would draw around art spot p at `s` screen px per art px (dark ground, grey floor).
    fn minimap_at(art: &[u8], w: usize, h: usize, p: P2, s: f64, n: usize) -> Mat {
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

    /// `cargo test --release -p alogs-sanctum --lib -- --ignored --nocapture how_long_a_position_fix_takes`: a whole
    /// `MinimapTracker::locate` on a layout with two floors, with the matching as it was and as it is. The minimap
    /// is 210 px, which `locate` brings it to at any resolution of the game. Fixes start 66 ms apart, as they do in
    /// a run and did back to back before: the part of the map each floor is matched in is then 348 to 368 px wide,
    /// by the map's scale (358 at 0.60). At 100 ms apart it is 360 px at 0.60, the one size that was fast before.
    #[test]
    #[ignore = "a timing: run it by name, in a release build"]
    fn how_long_a_position_fix_takes() {
        let (w, h) = (1500, 1200);
        let dir = std::env::temp_dir().join(format!("alogs-fix-timing-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let arts = [floor_art(w, h, 12345), floor_art(w, h, 777)];
        for (art, name) in arts.iter().zip(["floor.png", "upper.png"]) {
            let mut e = png::Encoder::new(std::fs::File::create(dir.join(name)).unwrap(), w as u32, h as u32);
            e.set_color(png::ColorType::Rgba);
            e.set_depth(png::BitDepth::Eight);
            e.write_header().unwrap().write_image_data(art).unwrap();
        }
        std::fs::write(dir.join("layouts.json"), format!(r#"{{"layouts":[{{"layout":7,"kind":"sanctum","image":"floor.png","layers":["upper.png"],"imageSize":[{w},{h}]}}]}}"#)).unwrap();
        let db = Arc::new(LayoutDb::load(&dir).unwrap());
        let layout = db.layouts[0].clone();
        assert_eq!(LayoutDb::floor_count(&layout), 2);
        let on_floor = |x: usize, y: usize| arts[0][(y * w + x) * 4 + 3] > 0;
        let p = (500..900).flat_map(|y| (600..1000).map(move |x| (x, y))).find(|&(x, y)| on_floor(x, y)).unwrap();
        let p = (p.0 as f64, p.1 as f64);
        eprintln!("a whole position fix (MinimapTracker::locate), two floors, a 210 px minimap; average of 30 (the longest)");
        // every scale the tracker looks for, at the pace of the fixes; and the one pace at which the old sizes were fast
        for (s, pace) in [(0.56, 66u64), (0.58, 66), (0.60, 66), (0.62, 66), (0.64, 66), (0.60, 100)] {
            let picture = minimap_at(&arts[0], w, h, p, s, 210);
            let part = 2 * ((120.0 + 60.0 * pace as f64 / 1000.0) * s) as i64 + 210;
            for before in [true, false] {
                AS_BEFORE.set(before);
                let mut t = MinimapTracker::new(Arc::new(MapArtCache::new(db.clone())));
                let found = t.locate(&picture, &layout, 1.0).unwrap_or_else(|| panic!("not found: {}", t.last_info));
                assert!((found.0 - p.0).abs() + (found.1 - p.1).abs() < 6.0, "found {found:?}, was at {p:?}: {}", t.last_info);
                let (mut all, mut longest) = (0.0, 0f64);
                let mut next = Instant::now() + Duration::from_millis(pace);
                for _ in 0..30 {
                    std::thread::sleep(next.saturating_duration_since(Instant::now()));
                    next += Duration::from_millis(pace);
                    let t0 = Instant::now();
                    let got = t.locate(&picture, &layout, 1.0).unwrap_or_else(|| panic!("lost: {}", t.last_info));
                    let ms = t0.elapsed().as_secs_f64() * 1000.0;
                    assert!((got.0 - p.0).abs() + (got.1 - p.1).abs() < 6.0, "{got:?}: {}", t.last_info);
                    all += ms;
                    longest = longest.max(ms);
                }
                eprintln!("map scale {s:.2}, fixes {pace} ms apart (map part {part} px), {}: {:.1} ms ({:.1})   [{}]", if before { "before" } else { "now   " }, all / 30.0, longest, t.last_info);
            }
        }
        AS_BEFORE.set(false);
        std::fs::remove_dir_all(&dir).ok();
    }
}
