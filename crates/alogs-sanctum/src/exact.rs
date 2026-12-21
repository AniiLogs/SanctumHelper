//! The player's place on a map from the minimap's own colours.
//!
//! Inside its ring the minimap is the map's art, north up, drawn the same way at any hour and everywhere (the open worlds,
//! the Egg Heist island, the Sanctums): 0.70 of the art's colour and an even veil (`Tone`; measured on 250 real pictures of
//! the open worlds and checked on the island and in a Sanctum, 20 Dec 2026). On top lie the camera's white cone, a sprite
//! of known shape (`sprite`), the player's arrow and icons; where a Sanctum's art has nothing the game shows through. So
//! the art's own colours are worked back from the picture (`Look`), the cone taken off, and the place is where the art
//! differs least, **in grey levels**: the right one is off by 2 to 5, others by 10 and more. (The likeness of shapes, as
//! vision.rs compares them, says little on open ground, and the white cone looks like floor to it.)
//!
//! The fog of a Sanctum clears 160 art pixels around the player (dungeon_fog_data: 10 cells of 16), more than the 126 the
//! compared part of the minimap reaches: all of it there is explored.
//!
//! Overworld Map (AniiLogs/OverworldMap, place.rs) follows the same way on the open worlds.

use crate::cv::{self, Interp, Mat};
use crate::vision::P2;
use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use std::sync::Arc;

/// How the minimap is drawn: screen pixels (at 1080p) per art pixel, on the island and in the Sanctums (scene_data's
/// miniMapImageScale, 3 and 1.5, on the game's 2700-high interface).
pub const ISLAND: f64 = 1.2;
pub const SANCTUM: f64 = 0.6;

/// A map's art to compare with. A Sanctum's is kept at the size the minimap draws it at 1080p, the island's as it is.
pub struct Sheet {
    w: usize,
    h: usize,
    art: Art,
    /// Its pixels an art pixel.
    pub size: f64,
    /// Where it has art, by blocks of BLOCK pixels and summed from the corner, worked out when first asked (`bare`).
    blocks: std::sync::OnceLock<(usize, usize, Vec<u32>)>,
}

/// The side of the blocks `Sheet::bare` knows the art by.
const BLOCK: usize = 8;

enum Art {
    /// Art everywhere (BGR), shared with who else has it.
    Whole(Arc<Mat>),
    /// Its colours and where it has any (BGRA).
    Parts(Vec<u8>),
}

impl Sheet {
    /// Its middle, and how far a search from there must reach to cover all of it.
    pub fn middle(&self) -> (P2, i32) {
        ((self.w as f64 / 2.0, self.h as f64 / 2.0), (self.w.max(self.h) / 2) as i32 + 8)
    }

    /// The island's.
    pub fn whole(art: Arc<Mat>) -> Sheet {
        Sheet { w: art.w, h: art.h, art: Art::Whole(art), size: 1.0, blocks: std::sync::OnceLock::new() }
    }

    /// Is there no art at all from (x0, y0) to (x1, y1), the ends in? (Never said of a place that has any: the answer
    /// is by whole blocks, and yes only when every block the box touches is bare. An island's art is everywhere.)
    pub fn bare(&self, x0: i32, y0: i32, x1: i32, y1: i32) -> bool {
        let Art::Parts(data) = &self.art else { return false };
        let (bw, bh, sums) = self.blocks.get_or_init(|| {
            let (bw, bh) = (self.w.div_ceil(BLOCK), self.h.div_ceil(BLOCK));
            let mut has = vec![0u32; bw * bh];
            for (i, p) in data.chunks_exact(4).enumerate() {
                if p[3] >= 200 {
                    has[i / self.w / BLOCK * bw + i % self.w / BLOCK] = 1;
                }
            }
            // summed from the corner, a row and a column of nothing first
            let mut sums = vec![0u32; (bw + 1) * (bh + 1)];
            for y in 0..bh {
                for x in 0..bw {
                    sums[(y + 1) * (bw + 1) + x + 1] = has[y * bw + x] + sums[y * (bw + 1) + x + 1] + sums[(y + 1) * (bw + 1) + x] - sums[y * (bw + 1) + x];
                }
            }
            (bw, bh, sums)
        });
        let block = |v: i32, most: usize| (v.max(0) as usize / BLOCK).min(most);
        if x1 < 0 || y1 < 0 || x0 >= self.w as i32 || y0 >= self.h as i32 {
            return true;
        }
        let (a, b, c, d) = (block(x0, *bw - 1), block(y0, *bh - 1), block(x1, *bw - 1) + 1, block(y1, *bh - 1) + 1);
        let at = |x: usize, y: usize| sums[y * (bw + 1) + x];
        at(c, d) + at(a, b) - at(c, b) - at(a, d) == 0
    }

    /// A Sanctum floor's, from its picture (BGRA).
    pub fn sanctum(art: &Mat) -> Sheet {
        let drawn = SANCTUM;
        // each pixel the mean of what it covers, the art only: no dark of the empty parts at the rooms' edges
        let (w, h) = ((art.w as f64 * drawn) as usize, (art.h as f64 * drawn) as usize);
        let spans = |n: usize, most: usize| -> Vec<(usize, Vec<u32>)> {
            (0..n).map(|i| {
                let (from, to) = (i as f64 / drawn, (i + 1) as f64 / drawn);
                let first = from as usize;
                (first, (first..(to.ceil() as usize).min(most)).map(|k| (((k as f64 + 1.0).min(to) - (k as f64).max(from)) * 64.0).round() as u32).collect())
            }).collect()
        };
        let (xs, ys) = (spans(w, art.w), spans(h, art.h));
        let mut data = vec![0u8; w * h * 4];
        let mut rows = vec![[0u32; 4]; w];
        for (out, (y0, down)) in data.chunks_exact_mut(w * 4).zip(&ys) {
            rows.fill([0; 4]);
            let mut whole = 0;
            for (y, wy) in (*y0..).zip(down) {
                whole += wy;
                let row = &art.data[y * art.w * 4..][..art.w * 4];
                if row.chunks_exact(4).all(|p| p[3] == 0) {
                    continue;
                }
                for (sum, (x0, across)) in rows.iter_mut().zip(&xs) {
                    for (x, wx) in (*x0..).zip(across) {
                        let p = &row[x * 4..][..4];
                        let part = wy * wx * u32::from(p[3] >= 128);
                        (0..3).for_each(|c| sum[c] += part * u32::from(p[c]));
                        sum[3] += part;
                    }
                }
            }
            for ((o, sum), (_, across)) in out.chunks_exact_mut(4).zip(&rows).zip(&xs) {
                if sum[3] > 0 {
                    (0..3).for_each(|c| o[c] = (sum[c] / sum[3]) as u8);
                    // a pixel counts as the art's when nearly all of it is: the rest is a mix with what shows through
                    let share = f64::from(sum[3]) / f64::from(whole * across.iter().sum::<u32>());
                    o[3] = if share > 0.92 { 255 } else if share < 0.08 { 0 } else { 128 };
                }
            }
        }
        Sheet { w, h, art: Art::Parts(data), size: drawn, blocks: std::sync::OnceLock::new() }
    }
}

/// How the art's colours (BGR) look on the minimap: `gain` of them and a veil over them. A screen or a capture that
/// changes colours changes these a little: learned as the player is followed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tone {
    pub gain: f32,
    pub veil: [f32; 3],
}

impl Default for Tone {
    fn default() -> Tone {
        Tone { gain: 0.70, veil: [54.5, 50.5, 50.5] }
    }
}

/// The ring of the minimap compared, in shares of its radius: off the player's arrow, and off the rim, where it fades.
const IN: f64 = 0.17;
const OUT: f64 = 0.72;

/// The camera's cone: how white it is (percent) by distance (from 0.15, every 0.05 of the radius) and direction off its
/// middle (from -56 degrees, every 8), and half its width in degrees by distance. Measured as Tone.
mod sprite {
    pub const FROM: f64 = 0.15;
    pub const STEP: f64 = 0.05;
    pub const WIDE: [f64; 12] = [58.5, 56.5, 54.0, 52.5, 50.5, 48.8, 47.2, 45.3, 43.0, 41.8, 40.5, 38.0];
    pub const WHITE: [[f32; 15]; 12] = [
        [70.0, 70.0, 70.0, 70.0, 70.0, 70.0, 70.0, 70.0, 69.0, 69.0, 69.0, 69.0, 69.0, 69.0, 69.0],
        [68.5, 68.5, 68.5, 68.5, 68.5, 68.5, 68.5, 68.5, 68.0, 67.5, 67.0, 66.5, 66.0, 66.0, 66.0],
        [65.5, 65.5, 65.0, 65.0, 65.0, 65.0, 65.0, 65.0, 64.5, 64.0, 63.0, 62.5, 62.0, 62.0, 62.0],
        [59.5, 59.5, 60.0, 60.0, 60.0, 60.0, 60.0, 59.5, 59.0, 58.0, 57.0, 56.0, 55.5, 55.0, 55.0],
        [53.0, 53.0, 53.0, 53.0, 52.5, 53.0, 53.0, 52.5, 52.0, 51.0, 49.5, 48.5, 47.5, 47.0, 47.0],
        [44.0, 44.0, 44.0, 44.0, 44.0, 44.0, 44.0, 43.5, 43.0, 42.0, 41.0, 39.5, 38.5, 38.0, 38.0],
        [34.5, 34.5, 34.5, 35.0, 35.5, 35.5, 35.5, 35.0, 34.5, 33.5, 32.0, 31.0, 29.5, 29.0, 29.0],
        [25.5, 25.5, 25.5, 26.0, 26.5, 27.5, 27.5, 27.5, 27.0, 25.5, 24.5, 23.0, 21.5, 21.0, 21.0],
        [17.0, 17.0, 17.0, 17.5, 19.0, 19.5, 20.0, 20.0, 19.5, 18.5, 17.5, 16.0, 14.5, 13.0, 13.0],
        [10.0, 10.0, 10.0, 11.0, 12.5, 13.5, 14.0, 14.5, 14.0, 13.0, 12.0, 10.5, 9.0, 8.0, 8.0],
        [5.5, 5.5, 6.0, 7.0, 8.0, 9.0, 9.5, 9.5, 9.0, 8.5, 8.0, 7.0, 5.0, 3.0, 3.0],
        [2.0, 2.0, 2.5, 3.5, 4.5, 5.0, 6.0, 6.0, 5.5, 5.0, 4.5, 3.5, 2.0, 1.0, 1.0],
    ];

    /// Where a distance lies in the tables: a row and how far to the next.
    fn row(d: f64) -> (usize, f64) {
        let at = ((d - FROM) / STEP).clamp(0.0, 10.999);
        (at as usize, at.fract())
    }

    pub fn wide(d: f64) -> f64 {
        let (r, f) = row(d);
        WIDE[r] * (1.0 - f) + WIDE[r + 1] * f
    }

    /// 0 to 1, for a direction inside the cone.
    pub fn white(d: f64, off: f64) -> f32 {
        let (r, f) = row(d);
        let at = ((off + 56.0) / 8.0).clamp(0.0, 13.999);
        let (c, g) = (at as usize, at.fract() as f32);
        let on = |r: usize| WHITE[r][c] * (1.0 - g) + WHITE[r][c + 1] * g;
        (on(r) * (1.0 - f as f32) + on(r + 1) * f as f32) / 100.0
    }
}

/// Degrees from `to` to `from`, -180 to 180.
fn turned(from: f64, to: f64) -> f64 {
    (from - to + 540.0).rem_euclid(360.0) - 180.0
}

/// The mean colour of a square of the picture `side` wide around (x, y).
fn boxed(m: &Mat, x: f64, y: f64, side: f64) -> Option<[f32; 3]> {
    let edge = |v: f64| v.round() as i64;
    let (x0, y0) = (edge(x - side / 2.0), edge(y - side / 2.0));
    let (x1, y1) = (edge(x + side / 2.0).max(x0 + 1), edge(y + side / 2.0).max(y0 + 1));
    if x0 < 0 || y0 < 0 || x1 > m.w as i64 || y1 > m.h as i64 {
        return None;
    }
    let mut s = [0u32; 3];
    for y in y0..y1 {
        for p in m.data[(y as usize * m.w + x0 as usize) * 3..(y as usize * m.w + x1 as usize) * 3].chunks_exact(3) {
            (0..3).for_each(|c| s[c] += u32::from(p[c]));
        }
    }
    let n = ((x1 - x0) * (y1 - y0)) as f32;
    Some(s.map(|v| v as f32 / n))
}

/// The way the camera looks, from the white cone: both its edges must be there, as bright a step as the cone makes at
/// each distance, whatever the map under it. Degrees clockwise from north, or None when no cone shows. `near`: the way it
/// looked a moment ago, where it is looked for first.
pub fn camera(minimap: &Mat, near: Option<f64>) -> Option<f64> {
    const RINGS: [f64; 9] = [0.21, 0.24, 0.27, 0.30, 0.33, 0.36, 0.40, 0.44, 0.48];
    const OFF: f64 = 4.0;
    const MOST: f32 = 45.0;
    let r = minimap.w.min(minimap.h) as f64 / 2.0;
    let (cx, cy) = (minimap.w as f64 / 2.0, minimap.h as f64 / 2.0);
    let side = (r / 60.0).max(1.0);
    let around: Vec<[f32; 3]> = RINGS.iter().flat_map(|d| (0..360).map(move |a| {
        let (s, c) = f64::from(a).to_radians().sin_cos();
        (cx + s * d * r, cy - c * d * r)
    })).map(|(x, y)| boxed(minimap, x, y, side).unwrap_or([0.0; 3])).collect();
    let ring: Vec<(f64, f32, f32)> = RINGS.iter().map(|&d| (sprite::wide(d), sprite::white(d, -50.0), sprite::white(d, 50.0))).collect();
    let off = |th: f64| -> f32 {
        let mut sum = 0.0;
        for (i, &(wide, left, right)) in ring.iter().enumerate() {
            for (edge, out, white) in [(th - wide, -OFF, left), (th + wide, OFF, right)] {
                let at = |a: f64| &around[i * 360 + (a.round() as i64).rem_euclid(360) as usize];
                let (o, n) = (at(edge + out), at(edge - out));
                let e = (0..3).map(|c| (n[c] - (o[c] * (1.0 - white) + 255.0 * white)).abs()).sum::<f32>() / 3.0;
                // white on white is no edge
                let step = (0..3).map(|c| n[c] - o[c]).sum::<f32>() / 3.0;
                sum += if step < 8.0 { MOST } else { e.min(MOST) };
            }
        }
        sum / (RINGS.len() * 2) as f32
    };
    let least = |ways: &mut dyn Iterator<Item = i64>| ways.map(|a| (a, off(a as f64))).min_by(|a, b| a.1.total_cmp(&b.1)).filter(|b| b.1 <= SEEN);
    const SEEN: f32 = 17.0;
    // every third way first: the dip is wider than that
    let rough = near.and_then(|n| least(&mut (-8..=8).map(|d| n.round() as i64 + d * 3))).or_else(|| {
        (0..120).map(|a| (a * 3, off((a * 3) as f64))).min_by(|a, b| a.1.total_cmp(&b.1)).filter(|b| b.1 <= SEEN + 10.0)
    })?;
    let best = least(&mut (rough.0 - 3..=rough.0 + 3))?;
    // the middle of the dip: it is as wide as the gap at the edges
    let (mut sum, mut by) = (0.0, 0.0);
    for d in -8i64..=8 {
        let w = f64::from((best.1 + 12.0 - off((best.0 + d) as f64)).max(0.0));
        (sum, by) = (sum + w * d as f64, by + w);
    }
    Some((best.0 as f64 + sum / by).rem_euclid(360.0))
}

/// The way the camera looks where the cone's edges don't show (white on a white floor, `camera`): of the ways near
/// `was`, the one with which the art fits best where the player is followed (`near`), if it fits at all.
pub fn camera_by_fit(minimap: &Mat, ui: f64, zoom: f64, was: f64, art: &Sheet, near: P2) -> Option<f64> {
    let fits = |way: f64| Look::new(minimap, ui, zoom, Some(way)).expected(art, near, 6);
    let mut best = (-4..=4).map(|k| was + f64::from(k) * 12.0).map(|w| (w, fits(w))).min_by(|a, b| a.1.off.total_cmp(&b.1.off))?;
    for way in [best.0 - 6.0, best.0 + 6.0] {
        let fit = fits(way);
        if fit.off < best.1.off {
            best = (way, fit);
        }
    }
    best.1.followed().then_some(best.0.rem_euclid(360.0))
}

/// Surely drawn over the map: darker than the veil lets anything be, as white as no art under it, or a colour stronger
/// than any of the art's through it (icons, their frames, the player's arrow). What is missed here is off by more than
/// MOST and counts little.
fn drawn_on(p: &[u8]) -> bool {
    let (most, least) = (p[0].max(p[1]).max(p[2]), p[0].min(p[1]).min(p[2]));
    least < 40 || least >= 248 || (most >= 150 && u32::from(most - least) * 100 >= u32::from(most) * 72)
}

/// A point further off than this many grey levels counts as this: something is drawn there.
const MOST: f32 = 12.0;
/// ...but where only a tint lies over the map (a quest's circle), a point still differs from its neighbour as the art
/// does: it counts as off by that and this much more.
const TINTED: f32 = 6.0;
/// Where the art has nothing a point counts as this far off: it could be anything. Less when it is surely no art.
const NOTHING: f32 = 8.0;
const NOTHING_SEEN: f32 = 3.0;
/// Points are this many art pixels apart, and never more than ROOM of them.
const EVERY: i32 = 3;
const ROOM: usize = 2048;

/// A point of the minimap: where it is from the middle in art pixels, the art's colour worked back from it, and how
/// much of that colour the picture holds (less under the cone).
#[derive(Clone, Copy)]
struct Point {
    x: i32,
    y: i32,
    art: [f32; 3],
    part: f32,
    /// No colour of the art looks like this: what shows through where it has nothing, or something drawn over it.
    not_art: bool,
}

fn slice_of(p: &Point) -> u8 {
    let way = f64::from(p.x).atan2(f64::from(p.y)).to_degrees().rem_euclid(360.0);
    ((way / (360.0 / PARTS as f64)) as usize % PARTS) as u8
}

/// The minimap's points, ready to compare.
pub struct Look {
    points: Vec<Point>,
    /// For each point one two steps on, or itself.
    beside: Vec<u32>,
    /// The slice of the minimap each point is in (PARTS of them, like a cake's).
    slice: Vec<u8>,
    /// The furthest one, in art pixels.
    half: i32,
    /// The same at a quarter of the size, for the whole map.
    quarter: Vec<Point>,
}

impl Look {
    /// From the minimap as captured (BGR), `ui` screen pixels a 1080p pixel, drawn at `zoom`. `cone`: the way the camera
    /// looks (`camera`).
    pub fn new(minimap: &Mat, ui: f64, zoom: f64, cone: Option<f64>) -> Look {
        Look::with(minimap, ui, zoom, cone, &Tone::default(), false)
    }

    /// As `new`, ready for `places` too.
    pub fn whole(minimap: &Mat, ui: f64, zoom: f64, cone: Option<f64>) -> Look {
        Look::with(minimap, ui, zoom, cone, &Tone::default(), true)
    }

    fn with(m: &Mat, ui: f64, zoom: f64, cone: Option<f64>, tone: &Tone, search: bool) -> Look {
        const CELL: usize = 4;
        let by = zoom * ui;
        let (gw, gh) = (m.w.div_ceil(CELL), m.h.div_ceil(CELL));
        let mut marked = vec![false; gw * gh];
        for (y, row) in m.data.chunks_exact(m.w * 3).enumerate() {
            for (x, p) in row.chunks_exact(3).enumerate() {
                if drawn_on(p) {
                    marked[y / CELL * gw + x / CELL] = true;
                }
            }
        }
        // an icon's soft rim goes with it
        let wide = (3.0 * ui / CELL as f64).ceil() as i32;
        let near = |x: f64, y: f64| {
            let (x, y) = (x as i32 / CELL as i32, y as i32 / CELL as i32);
            (y - wide..=y + wide).any(|y| (x - wide..=x + wide).any(|x| x >= 0 && y >= 0 && (x as usize) < gw && (y as usize) < gh && marked[y as usize * gw + x as usize]))
        };
        let (cx, cy) = (m.w as f64 / 2.0, m.h as f64 / 2.0);
        let r = cx.min(cy);
        // points `step` screen pixels apart, each the mean of a square as wide as `side`
        let points = |every: i32, art: f64, gap: f64| -> Vec<Point> {
            let n = (r * OUT / art) as i32 / every;
            let mut out = Vec::with_capacity((4 * n * n) as usize);
            for y in -n..=n {
                for x in -n..=n {
                    let (dx, dy) = (f64::from(x * every) * art, f64::from(y * every) * art);
                    let d = dx.hypot(dy) / r;
                    if !(IN..OUT).contains(&d) {
                        continue;
                    }
                    let mut white = 0.0;
                    if let Some(c) = cone {
                        let off = turned(dx.atan2(-dy).to_degrees(), c);
                        let edge = off.abs() - sprite::wide(d);
                        // the edge itself: as wide as the point and what the direction may be off by
                        if edge.abs() < gap + (art / 2.0 / (d * r)).to_degrees() {
                            continue;
                        }
                        if edge < 0.0 {
                            white = sprite::white(d, off);
                        }
                    }
                    let Some(p) = boxed(m, cx + dx, cy + dy, art) else { continue };
                    if near(cx + dx, cy + dy) {
                        continue;
                    }
                    let part = (1.0 - white) * tone.gain;
                    let art = [0, 1, 2].map(|c| (p[c] - 255.0 * white - (1.0 - white) * tone.veil[c]) / part);
                    let not_art = art.iter().any(|v| *v < -25.0 || *v > 280.0);
                    out.push(Point { x: x * every, y: y * every, art, part, not_art });
                }
            }
            out
        };
        let mut fine = points(EVERY, by, 2.0);
        fine.shrink_to_fit();
        let side = 2 * (r * OUT / by) as i32 / EVERY + 5;
        let mut index = vec![u32::MAX; (side * side) as usize];
        let spot = |x: i32, y: i32| ((y / EVERY + side / 2) * side + x / EVERY + side / 2) as usize;
        for (i, p) in fine.iter().enumerate() {
            index[spot(p.x, p.y)] = i as u32;
        }
        let beside = fine.iter().enumerate().map(|(i, p)| {
            // across and down by turns, so lines of every way count
            let ways = if i % 2 == 0 { [(2, 0), (0, 2)] } else { [(0, 2), (2, 0)] };
            ways.iter().map(|(x, y)| index[spot(p.x + x * EVERY, p.y + y * EVERY)]).find(|i| *i != u32::MAX).unwrap_or(i as u32)
        }).collect();
        let slice = fine.iter().map(slice_of).collect();
        Look { half: (r * OUT / by) as i32 + 1, quarter: if search { points(1, by * QUARTER as f64, 2.0) } else { vec![] }, points: fine, beside, slice }
    }

    /// Enough of the map shows to compare.
    pub fn useful(&self) -> bool {
        self.points.iter().filter(|p| !p.not_art).count() >= 250
    }

    /// The art around a place, close together in memory, for comparing with it many times: `reach` pixels each way.
    fn patch(&self, sheet: &Sheet, (cx, cy): (i32, i32), reach: i32) -> Patch {
        let half = self.half + 1 + reach;
        let side = (2 * half + 1) as usize;
        let mut data = vec![0u8; side * side * 4];      // past the art's edges there is nothing
        let (x0, y0) = (cx - half, cy - half);
        let (from, to) = (x0.max(0), (x0 + side as i32).min(sheet.w as i32));
        if from < to {
            for y in y0.max(0)..(y0 + side as i32).min(sheet.h as i32) {
                let (a, b) = (y as usize * sheet.w + from as usize, y as usize * sheet.w + to as usize);
                let into = &mut data[((y - y0) as usize * side + (from - x0) as usize) * 4..][..(b - a) * 4];
                match &sheet.art {
                    Art::Parts(p) => into.copy_from_slice(&p[a * 4..b * 4]),
                    Art::Whole(m) => for (o, p) in into.chunks_exact_mut(4).zip(m.data[a * 3..b * 3].chunks_exact(3)) {
                        o[..3].copy_from_slice(p);
                        o[3] = 255;
                    },
                }
            }
        }
        let at = self.points.iter().map(|p| ((p.y + half) * side as i32 + p.x + half) * 4).collect();
        Patch { data, side: side as i32, at }
    }

    /// How far off the art is with the minimap's middle at (x, y) of the patch's: the mean square in grey levels of the
    /// minimap, a point at most MOST.
    fn off(&self, p: &Patch, x: i32, y: i32) -> f32 {
        self.off_and_share(p, x, y).0
    }

    /// `off`, and how it is over the points where the map has art, and what share of all those are.
    fn off_and_share(&self, p: &Patch, x: i32, y: i32) -> (f32, f32, f32) {
        let shift = (y * p.side + x) * 4;
        // each point's difference, then all of them with their neighbours'
        let mut buffer = [[0.0f32; 4]; ROOM];
        let n = self.points.len().min(ROOM);
        for ((out, &i), v) in buffer.iter_mut().zip(&p.at).zip(&self.points) {
            let c = &p.data[(i + shift) as usize..][..4];
            for k in 0..3 {
                out[k] = (f32::from(c[k]) - v.art[k]) * v.part;
            }
            out[3] = f32::from(c[3]);
        }
        let (mut on, mut nothing, mut covered) = (0.0f32, 0.0f32, 0usize);
        for ((d, &j), v) in buffer[..n].iter().zip(&self.beside).zip(&self.points) {
            if d[3] < 200.0 {
                // the seam of the art is neither
                nothing += 3.0 * if v.not_art && d[3] < 1.0 { NOTHING_SEEN * NOTHING_SEEN } else { NOTHING * NOTHING };
                continue;
            }
            covered += 1;
            if v.not_art {
                on += 3.0 * MOST * MOST;
                continue;
            }
            let other = &buffer[(j as usize).min(ROOM - 1)];
            let own = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
            let (a, b, c) = (d[0] - other[0], d[1] - other[1], d[2] - other[2]);
            let tinted = (a * a + b * b + c * c) * 0.5 + 3.0 * TINTED * TINTED;
            on += own.min(tinted).min(3.0 * MOST * MOST);
        }
        ((on + nothing) / (3 * n.max(1)) as f32, on / (3 * covered.max(1)) as f32, covered as f32 / n.max(1) as f32)
    }

    /// As `off`, from every third point and by colour alone: enough to choose where to look closely.
    fn roughly_off(&self, p: &Patch, x: i32, y: i32) -> f32 {
        self.roughly(p, x, y, 3)
    }

    /// ...from every `nth` point.
    fn roughly(&self, p: &Patch, x: i32, y: i32, nth: usize) -> f32 {
        let shift = (y * p.side + x) * 4;
        let mut sum = 0.0f32;
        for (&i, v) in p.at.iter().zip(&self.points).step_by(nth) {
            let c = &p.data[(i + shift) as usize..][..4];
            let d = [0, 1, 2].map(|k| f32::from(c[k]) - v.art[k]);
            sum += if c[3] < 200 {
                3.0 * if v.not_art { NOTHING_SEEN * NOTHING_SEEN } else { NOTHING * NOTHING }
            } else if v.not_art {
                3.0 * MOST * MOST
            } else {
                ((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]) * v.part * v.part).min(3.0 * MOST * MOST)
            };
        }
        sum / self.points.len().max(1) as f32
    }

    /// The best place within `reach` art pixels of `near`, to a fraction of a pixel.
    pub fn around(&self, art: &Sheet, near: P2, reach: i32) -> Fit {
        self.near(art, near, reach, 0.0)
    }

    /// As `around`, for a player expected at `near` (HOLD).
    pub fn expected(&self, art: &Sheet, near: P2, reach: i32) -> Fit {
        self.near(art, near, reach, HOLD)
    }

    fn near(&self, art: &Sheet, near: P2, reach: i32, hold: f32) -> Fit {
        // a place is in the art's pixels from its corner: the middle of the first one is 0.5
        let (cx, cy) = ((near.0 - 0.5).round() as i32, (near.1 - 0.5).round() as i32);
        // the coarse look goes `reach` far, the closer ones at most a few pixels further
        let patch = &self.patch(art, (cx, cy), reach + 14);
        let (ox, oy) = ((near.0 - 0.5 - f64::from(cx)) as f32, (near.1 - 0.5 - f64::from(cy)) as f32);
        let like = |x: i32, y: i32| self.off(patch, x, y) + hold * (x as f32 - ox).hypot(y as f32 - oy);
        let roughly = |x: i32, y: i32| self.roughly_off(patch, x, y) + hold * (x as f32 - ox).hypot(y as f32 - oy);
        let mut best = (0, 0, roughly(0, 0));
        let mut step = if reach >= 12 { 4 } else { 2 };
        let mut y = -reach;
        while y <= reach {
            let mut x = -reach;
            while x <= reach {
                let s = roughly(x, y);
                if s < best.2 {
                    best = (x, y, s);
                }
                x += step;
            }
            y += step;
        }
        // from here on with every point, and never worse than where the player is expected
        let expected = like(0, 0);
        best.2 = like(best.0, best.1);
        if expected <= best.2 {
            best = (0, 0, expected);
        }
        while step > 1 {
            step /= 2;
            let (bx, by, _) = best;
            for (dx, dy) in [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
                let (x, y) = (bx + dx * step, by + dy * step);
                let s = like(x, y);
                if s < best.2 {
                    best = (x, y, s);
                }
            }
        }
        // downhill to the very bottom, then between the pixels (a parabola through the neighbours)
        for _ in 0..6 {
            let (bx, by, b) = best;
            for (dx, dy) in [(0, -1), (-1, 0), (1, 0), (0, 1)] {
                let s = like(bx + dx, by + dy);
                if s < best.2 {
                    best = (bx + dx, by + dy, s);
                }
            }
            if best.2 >= b {
                break;
            }
        }
        let (x, y, s) = best;
        let part = |a: f32, b: f32| {
            let d = a - 2.0 * s + b;
            if d.abs() < 1e-6 { 0.0 } else { f64::from(((a - b) / (2.0 * d)).clamp(-0.5, 0.5)) }
        };
        let fx = part(like(x - 1, y), like(x + 1, y));
        let fy = part(like(x, y - 1), like(x, y + 1));
        // how much worse a few pixels off: the least of all ways (along a straight edge it is no worse)
        let (off, over, share) = self.off_and_share(patch, x, y);
        let held = [(-6, 0), (6, 0), (0, -6), (0, 6), (-4, -4), (4, -4), (-4, 4), (4, 4), (-6, -2), (6, 2), (-2, -6), (2, 6), (-6, 2), (6, -2), (-2, 6), (2, -6)].map(|(dx, dy)| self.off(patch, x + dx, y + dy).sqrt()).into_iter().fold(f32::MAX, f32::min) - off.sqrt();
        Fit { at: (f64::from(cx + x) + 0.5 + fx, f64::from(cy + y) + 0.5 + fy), off: f64::from(off).sqrt(), held: f64::from(held), over: f64::from(over).sqrt(), share: f64::from(share) }
    }

    /// How far off the art is at `at` in each slice of the minimap (PARTS of them, like a cake's), the best first, in
    /// grey levels. Something lying over part of the minimap spoils the slices it lies on and leaves the others as good
    /// as ever; another Sanctum's map is off in all of them.
    pub fn slices(&self, art: &Sheet, at: P2) -> [f64; PARTS] {
        let (cx, cy) = ((at.0 - 0.5).round() as i32, (at.1 - 0.5).round() as i32);
        let p = &self.patch(art, (cx, cy), 2);
        let mut sums = [(0.0f32, 0.0f32); PARTS];
        for ((&i, v), &part) in p.at.iter().zip(&self.points).zip(&self.slice) {
            let c = &p.data[i as usize..][..4];
            let d = [0, 1, 2].map(|k| (f32::from(c[k]) - v.art[k]) * v.part);
            // where the map has art: what shows through elsewhere says little either way
            if c[3] < 200 {
                continue;
            }
            let s = &mut sums[part as usize];
            s.0 += if v.not_art { 3.0 * MOST * MOST } else { (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).min(3.0 * MOST * MOST) };
            s.1 += 3.0;
        }
        // (a slice with hardly any of the map in it counts as off: nothing to tell by)
        let mut out = sums.map(|s| if s.1 >= 90.0 { f64::from(s.0 / s.1).sqrt() } else { f64::from(MOST) });
        out.sort_by(f64::total_cmp);
        out
    }

    /// How far off the art is at the best other place close by, 7 to RIVAL pixels from `at`: a search takes places this
    /// close for one, yet a row of pillars or a long wall can fit as well a few metres on.
    pub fn rival(&self, art: &Sheet, at: P2) -> f64 {
        self.rival_under(art, at, None)
    }

    /// As `rival`, when all that is asked is whether one is off by less than `under`: looked for with fewer points, and
    /// one far above it is not followed downhill. Half the work, for every fourth look while following.
    fn rival_under(&self, art: &Sheet, at: P2, under: Option<f32>) -> f64 {
        let (nth, kept) = if under.is_some() { (6, 12) } else { (3, 8) };
        let (cx, cy) = ((at.0 - 0.5).round() as i32, (at.1 - 0.5).round() as i32);
        let patch = &self.patch(art, (cx, cy), RIVAL);
        let mut rough: Vec<(f32, i32, i32)> = (-RIVAL..=RIVAL).step_by(3).flat_map(|y| (-RIVAL..=RIVAL).step_by(3).map(move |x| (x, y)))
            .filter(|(x, y)| (49..=RIVAL * RIVAL).contains(&(x * x + y * y))).map(|(x, y)| (self.roughly(patch, x, y, nth), x, y)).collect();
        rough.sort_by(|a, b| a.0.total_cmp(&b.0));
        // the few best of them closely, each downhill as far as it stays away
        let mut least = f32::MAX;
        for &(_, x, y) in rough.iter().take(kept) {
            let mut best = (self.off(patch, x, y), x, y);
            let far = under.is_some_and(|u| best.0.sqrt() > u * 1.5);
            for _ in 0..if far { 0 } else { 4 } {
                let (b, bx, by) = best;
                for (dx, dy) in [(0, -1), (-1, 0), (1, 0), (0, 1)] {
                    let (x, y) = (bx + dx, by + dy);
                    if x * x + y * y >= 49 && x.abs() <= RIVAL && y.abs() <= RIVAL {
                        let s = self.off(patch, x, y);
                        if s < best.0 {
                            best = (s, x, y);
                        }
                    }
                }
                if best.0 >= b {
                    break;
                }
            }
            least = least.min(best.0);
            if under.is_some_and(|u| least.sqrt() < u) {
                break;
            }
        }
        least.sqrt().into()
    }

    /// No other place close by fits as well as this one (`rival`, FOUND).
    pub fn alone(&self, art: &Sheet, fit: &Fit) -> bool {
        let least = fit.off * FOUND.1;
        self.rival_under(art, fit.at, Some(least as f32)) >= least
    }
}

/// How far a rival close by is looked for (`rival`), in the sheet's pixels: as far as a search takes for one place.
const RIVAL: i32 = 30;

/// While following, a place is worth this much less a pixel away from where the player is expected: on bare ground,
/// where everything looks alike, the map then keeps still instead of jumping about.
const HOLD: f32 = 0.03;

struct Patch {
    data: Vec<u8>,
    side: i32,
    /// Where each of the look's points is with the minimap's middle on the patch's.
    at: Vec<i32>,
}

/// A place and how well it fits.
#[derive(Clone, Copy, Debug)]
pub struct Fit {
    pub at: P2,
    /// How far off the art is there, in grey levels of the minimap (0 to MOST): 2 to 5 at the right place.
    pub off: f64,
    /// How much more a few pixels away: near 0 the ground looks alike all around.
    pub held: f64,
    /// `off` where the map has art, and the share of the minimap that is.
    pub over: f64,
    pub share: f64,
}

impl Fit {
    /// Still the player's place: enough of the map's art shows there, and it looks like it.
    pub fn followed(&self) -> bool {
        self.over <= FOLLOWED && self.share >= SHOWS
    }

    /// The ground pins the place down (HOLDS): it is held by what shows, not only by where it was.
    pub fn holds(&self) -> bool {
        self.held >= HOLDS.0 + HOLDS.1 * (self.off - 2.0).max(0.0)
    }

    /// As the scores of vision.rs' trackers go: 1 the same, about 0.8 the usual right place, 0.4 nothing alike.
    pub fn score(&self) -> f64 {
        1.0 - self.over / 20.0
    }
}

/// Followed while the art is no further off than this: half the minimap may be covered (fog over land not yet explored).
pub const FOLLOWED: f64 = 8.5;
/// The least of the minimap that must show the map's art.
const SHOWS: f64 = 0.2;

/// A place found by a search is taken when the art is no further off than this, the next best place further by this many
/// times, and the place holds (HOLDS) by this many times what it must.
const FOUND: (f64, f64, f64) = (8.5, 1.06, 1.0);
/// ...or by this much, when two searches a little way apart agree (Found::again).
const LIKELY: (f64, f64, f64) = (9.0, 1.06, 0.6);
/// A place holds when the art is further off a few pixels away (Fit::held) by this much, and this much more for each
/// level it is off beyond 2. This is what tells a right place from a wrong one (measure.rs `margins`).
const HOLDS: (f64, f64) = (0.2, 0.03);
/// The small copy for a whole search is this many times smaller.
const QUARTER: usize = 4;

/// A world's art as a whole search goes over it: a quarter of its size, transformed once.
pub struct Small {
    w: usize,
    h: usize,
    grid: Grid,
    /// Blue and green as one complex picture; red, and the colours' squares.
    bg: Vec<Complex32>,
    rs: Vec<Complex32>,
}

/// Two-dimensional Fourier transforms of one size.
struct Grid {
    w: usize,
    h: usize,
    rows: [Arc<dyn Fft<f32>>; 2],
    columns: [Arc<dyn Fft<f32>>; 2],
}

impl Grid {
    /// At least this large: sizes of small factors, which go fast.
    fn new(w: usize, h: usize) -> Grid {
        let fast = |n: usize| (n..).find(|m| [2, 3, 5].iter().fold(*m, |mut m, p| { while m % p == 0 { m /= p; } m }) == 1).unwrap();
        let (w, h) = (fast(w), fast(h));
        let mut p = FftPlanner::new();
        Grid { w, h, rows: [p.plan_fft_forward(w), p.plan_fft_inverse(w)], columns: [p.plan_fft_forward(h), p.plan_fft_inverse(h)] }
    }

    /// Rows and columns changed over, in blocks that stay in the cache.
    fn over(a: &[Complex32], w: usize, h: usize) -> Vec<Complex32> {
        const B: usize = 16;
        let mut out = vec![Complex32::default(); w * h];
        for (y0, x0) in (0..h).step_by(B).flat_map(|y| (0..w).step_by(B).map(move |x| (y, x))) {
            for y in y0..(y0 + B).min(h) {
                for x in x0..(x0 + B).min(w) {
                    out[x * h + y] = a[y * w + x];
                }
            }
        }
        out
    }

    /// (A look is a few rows of the grid: the empty ones stay empty.)
    fn forward(&self, mut a: Vec<Complex32>) -> Vec<Complex32> {
        for row in a.chunks_exact_mut(self.w).filter(|r| r.iter().any(|v| v.re != 0.0 || v.im != 0.0)) {
            self.rows[0].process(row);
        }
        let mut t = Grid::over(&a, self.w, self.h);
        self.columns[0].process(&mut t);
        t
    }

    fn back(&self, mut t: Vec<Complex32>) -> Vec<Complex32> {
        self.columns[1].process(&mut t);
        let mut a = Grid::over(&t, self.h, self.w);
        self.rows[1].process(&mut a);
        a
    }
}

/// Colours in the small copy are kept around 0 and 1: single numbers stay exact enough.
const MIDDLE: f32 = 110.0;
const SCALE: f32 = 64.0;

impl Small {
    /// Of a map whose art is everywhere (the island).
    pub fn new(art: &Mat) -> Small {
        let s = cv::resize(art, (art.w / QUARTER).max(1), (art.h / QUARTER).max(1), 0.0, 0.0, Interp::Area);
        // room around it for half a minimap to hang over the edges, where the sea goes on
        let grid = Grid::new(s.w + 2 * PAD, s.h + 2 * PAD);
        let (mut bg, mut rs) = (vec![Complex32::default(); grid.w * grid.h], vec![Complex32::default(); grid.w * grid.h]);
        for y in 0..grid.h {
            for x in 0..grid.w {
                let within = |v: usize, n: usize| v.saturating_sub(PAD).min(n - 1);
                let p = &s.data[(within(y, s.h) * s.w + within(x, s.w)) * 3..][..3];
                let v = [0, 1, 2].map(|c| (f32::from(p[c]) - MIDDLE) / SCALE);
                bg[y * grid.w + x] = Complex32::new(v[0], v[1]);
                rs[y * grid.w + x] = Complex32::new(v[2], v.iter().map(|v| v * v).sum());
            }
        }
        Small { w: s.w, h: s.h, bg: grid.forward(bg), rs: grid.forward(rs), grid }
    }
}

const PAD: usize = 20;

/// What a whole search found: the best place, and how far off the next best one is.
#[derive(Clone, Copy, Debug)]
pub struct Found {
    pub at: P2,
    pub off: f64,
    pub next: f64,
    /// As Fit's.
    pub held: f64,
    pub over: f64,
    pub share: f64,
    /// Where the next best place is, and how far off the best other place close by (`Look::rival`; looked for only when
    /// all else is sure).
    pub other: Option<P2>,
    pub rival: f64,
    /// How far off the next best place is where the map has art (Fit::over).
    pub next_over: f64,
    /// The best that any place looked at fits in its third best slice of the minimap (`Look::slices`): low when the
    /// map fits somewhere in at least three slices, whatever lies over the others.
    pub slices3: f64,
    /// The least any place looked at is off where the map has art (Fit::over), among those showing enough of it.
    pub least_over: f64,
}

impl Found {
    fn of(all: &[Fit]) -> Option<Found> {
        let best = all.first()?;
        let next = all.iter().find(|s| (s.at.0 - best.at.0).hypot(s.at.1 - best.at.1) > 24.0);
        Some(Found { at: best.at, off: best.off, held: best.held, over: best.over, share: best.share, next: next.map_or(f64::from(MOST), |n| n.off), other: next.map(|n| n.at), rival: f64::MAX, next_over: next.map_or(f64::from(MOST), |n| n.over), slices3: f64::MAX, least_over: f64::MAX })
    }

    /// With the best other place close by looked at, when all else is sure.
    fn alone(self, look: &Look, art: &Sheet) -> Found {
        if self.sure() { Found { rival: look.rival(art, self.at), ..self } } else { self }
    }

    fn passes(&self, (off, times, holds): (f64, f64, f64)) -> bool {
        self.off <= off && self.over <= off && self.share >= SHOWS && self.next >= self.off * times && self.held >= holds * (HOLDS.0 + HOLDS.1 * (self.off - 2.0).max(0.0))
    }

    pub fn sure(&self) -> bool {
        self.passes(FOUND) && self.rival >= self.off * FOUND.1
    }


    /// Not sure by itself, but an earlier search `dt` seconds before said the same, seen from somewhere else: a look-alike
    /// would have to lie the same way from a second look-alike. `fastest`: the sheet's pixels anyone gets in a second.
    pub fn again(&self, before: &Found, dt: f64, fastest: f64) -> bool {
        let gone = (self.at.0 - before.at.0).hypot(self.at.1 - before.at.1);
        self.passes(LIKELY) && before.passes(LIKELY) && (APART..APART + fastest * dt).contains(&gone)
    }

    /// Fits and holds, whatever else fits as well: worth asking what else does.
    pub fn passes_but_next(&self) -> bool {
        Found { next: f64::MAX, ..*self }.passes(LIKELY)
    }

    /// Could be the place: counts with a second look (`again`).
    pub fn likely(&self) -> bool {
        self.passes(LIKELY)
    }
}

/// Two searches that count as two: this many pixels apart.
const APART: f64 = 10.0;

impl Look {
    /// The places within `reach` pixels of `near` that fit best, a minimap's width of look-alikes apart, the best first.
    pub fn places_around(&self, art: &Sheet, near: P2, reach: i32) -> Vec<Fit> {
        self.best_around(art, near, reach, 5, false)
    }

    /// The best place within `reach` pixels of `near`, looked for both plainly and in slices (as `search_around` looks):
    /// with something lying over part of the minimap the plain look alone can miss the right place and take one a
    /// hundred pixels off that fits worse, and a layout that is not the Sanctum then fits better than the one that is
    /// (measure.rs `rounds`, under a panel and thirty marks).
    pub fn best_place(&self, art: &Sheet, near: P2, reach: i32) -> Option<Fit> {
        let (mut all, sliced) = self.best_both(art, near, reach, 5);
        all.extend(sliced);
        all.into_iter().min_by(|a, b| a.off.total_cmp(&b.off))
    }

    /// ...the `most` best of them; `sliced`: chosen with the minimap in PARTS slices like a cake's, a slice off by CAPPED at
    /// most. Something lying over part of it then spoils those slices alone; as one, the right place can be worse than a
    /// wrong one.
    fn best_around(&self, art: &Sheet, near: P2, reach: i32, most: usize, sliced: bool) -> Vec<Fit> {
        let (cx, cy) = ((near.0 - 0.5).round() as i32, (near.1 - 0.5).round() as i32);
        let patch = &self.patch(art, (cx, cy), reach);
        let n = reach / 4;
        let mut rough: Vec<(f32, i32, i32)> = (-n..=n).flat_map(|y| (-n..=n).map(move |x| (x * 4, y * 4))).map(|(x, y)| (if sliced { self.roughly_sliced(patch, x, y) } else { self.roughly_off(patch, x, y) }, x, y)).collect();
        rough.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut kept: Vec<(i32, i32)> = vec![];
        for &(_, x, y) in &rough {
            if kept.iter().all(|k| (k.0 - x).abs().max((k.1 - y).abs()) >= 10) {
                kept.push((x, y));
                if kept.len() >= most {
                    break;
                }
            }
        }
        let mut out: Vec<Fit> = kept.into_iter().map(|(x, y)| self.around(art, (near.0 + f64::from(x), near.1 + f64::from(y)), 5)).collect();
        out.sort_by(|a, b| a.off.total_cmp(&b.off));
        out
    }

    /// `best_around` both ways (plainly, and in slices) from one going over the places: a point's part in how far off
    /// the art is is the same both ways, and was worked out twice. A place with no art anywhere under the minimap is
    /// not gone over point by point: every point there counts for "nothing here", which comes to the same sums for
    /// every such place. The places chosen, and so what a search finds, are those of `best_around` called twice (a
    /// whole level searched took 0.44 s of the processor that way, 1.1 s at most).
    fn best_both(&self, art: &Sheet, near: P2, reach: i32, most: usize) -> (Vec<Fit>, Vec<Fit>) {
        let (cx, cy) = ((near.0 - 0.5).round() as i32, (near.1 - 0.5).round() as i32);
        let patch = &self.patch(art, (cx, cy), reach);
        let n = reach / 4;
        // (what a bare place comes to: the sums over a patch of nothing)
        let nothing = {
            let half = self.half + 1;
            let side = 2 * half + 1;
            let bare = Patch { data: vec![0u8; (side * side * 4) as usize], side, at: self.points.iter().map(|p| ((p.y + half) * side + p.x + half) * 4).collect() };
            self.roughly_both(&bare, 0, 0)
        };
        let around = self.half + 2;
        let mut rough: Vec<(f32, f32, i32, i32)> = Vec::with_capacity(((2 * n + 1) * (2 * n + 1)) as usize);
        for y in (-n..=n).map(|y| y * 4) {
            for x in (-n..=n).map(|x| x * 4) {
                let (plain, sliced) = if art.bare(cx + x - around, cy + y - around, cx + x + around, cy + y + around) { nothing } else { self.roughly_both(patch, x, y) };
                rough.push((plain, sliced, x, y));
            }
        }
        let choose = |sliced: bool| -> Vec<Fit> {
            let mut order: Vec<&(f32, f32, i32, i32)> = rough.iter().collect();
            order.sort_by(|a, b| if sliced { a.1.total_cmp(&b.1) } else { a.0.total_cmp(&b.0) });
            let mut kept: Vec<(i32, i32)> = vec![];
            for &&(_, _, x, y) in &order {
                if kept.iter().all(|k| (k.0 - x).abs().max((k.1 - y).abs()) >= 10) {
                    kept.push((x, y));
                    if kept.len() >= most {
                        break;
                    }
                }
            }
            let mut out: Vec<Fit> = kept.into_iter().map(|(x, y)| self.around(art, (near.0 + f64::from(x), near.1 + f64::from(y)), 5)).collect();
            out.sort_by(|a, b| a.off.total_cmp(&b.off));
            out
        };
        (choose(false), choose(true))
    }

    /// `roughly_off` and `roughly_sliced` at once.
    fn roughly_both(&self, p: &Patch, x: i32, y: i32) -> (f32, f32) {
        let shift = (y * p.side + x) * 4;
        let mut sums = [(0.0f32, 0.0f32); PARTS];
        let mut sum = 0.0f32;
        for ((&i, v), &part) in p.at.iter().zip(&self.points).zip(&self.slice).step_by(3) {
            let c = &p.data[(i + shift) as usize..][..4];
            let d = [0, 1, 2].map(|k| f32::from(c[k]) - v.art[k]);
            let one = if c[3] < 200 {
                3.0 * if v.not_art { NOTHING_SEEN * NOTHING_SEEN } else { NOTHING * NOTHING }
            } else if v.not_art {
                3.0 * MOST * MOST
            } else {
                ((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]) * v.part * v.part).min(3.0 * MOST * MOST)
            };
            sum += one;
            let s = &mut sums[part as usize];
            s.0 += one;
            s.1 += 1.0;
        }
        let points = self.points.len().max(1) as f32;
        (sum / points, sums.iter().map(|s| s.0.min(3.0 * CAPPED * CAPPED * s.1)).sum::<f32>() * 3.0 / points)
    }

    /// As `roughly_off`, the minimap in slices (`best_around`).
    fn roughly_sliced(&self, p: &Patch, x: i32, y: i32) -> f32 {
        let shift = (y * p.side + x) * 4;
        let mut sums = [(0.0f32, 0.0f32); PARTS];
        for ((&i, v), &part) in p.at.iter().zip(&self.points).zip(&self.slice).step_by(3) {
            let c = &p.data[(i + shift) as usize..][..4];
            let d = [0, 1, 2].map(|k| f32::from(c[k]) - v.art[k]);
            let s = &mut sums[part as usize];
            s.0 += if c[3] < 200 {
                3.0 * if v.not_art { NOTHING_SEEN * NOTHING_SEEN } else { NOTHING * NOTHING }
            } else if v.not_art {
                3.0 * MOST * MOST
            } else {
                ((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]) * v.part * v.part).min(3.0 * MOST * MOST)
            };
            s.1 += 1.0;
        }
        sums.iter().map(|s| s.0.min(3.0 * CAPPED * CAPPED * s.1)).sum::<f32>() * 3.0 / self.points.len().max(1) as f32
    }

    /// Within `reach` pixels of `near` (a whole level of a Sanctum, or where the player may have got to): the best place
    /// and how it stands against the others. Plainly first; in slices too when that is not sure.
    pub fn search_around(&self, art: &Sheet, near: P2, reach: i32) -> Option<Found> {
        if !self.useful() {
            return None;
        }
        // both ways, always: with something over part of the minimap the plain look can miss the right place and
        // be sure of another (2 of 1,270 looks under a panel and thirty marks, measure.rs `margins`, hard)
        let (mut all, sliced) = self.best_both(art, near, reach, AROUND);
        all.extend(sliced);
        all.sort_by(|a, b| a.off.total_cmp(&b.off));
        let slices3 = all.iter().map(|f| self.slices(art, f.at)[2]).fold(f64::MAX, f64::min);
        let least_over = all.iter().filter(|f| f.share >= SHOWS).map(|f| f.over).fold(f64::MAX, f64::min);
        // what is sure so far must also be the one place of its kind close by
        Found::of(&all).map(|f| Found { slices3, least_over, ..f.alone(self, art) })
    }
}

/// Places looked at closely by `search_around`.
const AROUND: usize = 12;
/// The slices a search takes the minimap in, and how far off a slice counts at most (grey levels).
const PARTS: usize = 6;
const CAPPED: f32 = 8.0;

/// What following by the colours keeps between looks. A place is said only while it is pinned: the ground holds it
/// (Fit::holds) and no other place close by fits as well (Look::alone). Otherwise it is carried on unseen as the player
/// was going, for BLIND at most; after UNTOLD without a pin it is looked for anew and nothing counts until a search is
/// sure of a place (Found::sure), or two of them a little way apart agree (Found::again).
#[derive(Default)]
pub struct Pins {
    /// Looks since the place was last checked against others close by, and what that said.
    looks: u8,
    alone: bool,
    /// Since when the place has not been pinned.
    loose: Option<f64>,
    /// Looked for anew.
    pub sought: bool,
    /// The last search that was not sure: what it found, when, and on which level.
    before: Option<(Found, f64, usize)>,
    searched: f64,
}

/// A place not pinned is carried on unseen for this long, and looked for anew after this long (seconds).
pub const BLIND: f64 = 1.0;
const UNTOLD: f64 = 0.4;
/// A place this many pixels from where the player was expected is checked against others close by at once.
const HOP: f64 = 3.0;
/// Searches are this far apart (seconds): each costs as much as many looks.
const SEARCH_EVERY: f64 = 0.25;

impl Pins {
    /// A place just set from outside (a door gone in by, the arrow on the full map): about right, to be found exactly.
    pub fn seeded(&mut self) {
        *self = Pins { sought: true, ..Pins::default() };
    }

    /// Followed on from where it was expected: `fit` from Look::expected. True when it is pinned.
    pub fn follows(&mut self, look: &Look, art: &Sheet, fit: &Fit, expected: P2, t: f64) -> bool {
        let hop = (fit.at.0 - expected.0).hypot(fit.at.1 - expected.1) > HOP;
        self.looks = self.looks.saturating_add(1);
        let pinned = fit.followed() && fit.holds() && {
            if hop || self.looks >= 4 || !self.alone {
                (self.alone, self.looks) = (look.alone(art, fit), 0);
            }
            self.alone
        };
        if pinned {
            self.loose = None;
        } else {
            self.alone = false;
            // nothing here looks like the map at all: another level, or the minimap is under something
            if t - *self.loose.get_or_insert(t) > UNTOLD || !fit.followed() {
                self.sought = true;
            }
        }
        pinned
    }

    /// Time for a search: one reaching `far` sheet pixels each way. A small one costs little more than a look and is
    /// made at every look; a larger one SEARCH_EVERY apart, one over a whole level four times that.
    pub fn search_due(&mut self, t: f64, far: i32) -> bool {
        let every = if far <= 40 { 0.0 } else if far <= 250 { SEARCH_EVERY } else { SEARCH_EVERY * 4.0 };
        let due = t - self.searched >= every || t < self.searched;
        if due {
            self.searched = t;
        }
        due
    }

    /// What a search found, on `level`: true when it is the player's place. `fastest`: the sheet's pixels anyone gets in
    /// a second.
    pub fn found(&mut self, f: &Found, sure: bool, level: usize, t: f64, fastest: f64) -> bool {
        let again = self.before.is_some_and(|(b, t0, l)| l == level && t - t0 < 3.0 && f.again(&b, t - t0, fastest));
        if sure || again {
            *self = Pins { alone: true, ..Pins::default() };
            return true;
        }
        // kept until the player has got far enough from it to count as a second look
        let keep = self.before.is_some_and(|(b, t0, l)| l == level && t - t0 < 3.0 && b.likely() && (f.at.0 - b.at.0).hypot(f.at.1 - b.at.1) < APART);
        if !keep {
            self.before = Some((*f, t, level));
        }
        false
    }
}

/// Checks a place followed where it can slide off unnoticed: along a straight corridor, over a bare floor or water, or
/// when it fits only so so. About once a second all around is looked at, and a place that fits clearly better than it
/// and than all others is the right one.
#[derive(Default)]
pub struct Doubts(f64);

impl Doubts {
    const EVERY: f64 = 0.7;

    pub fn better(&mut self, look: &Look, sheet: &Sheet, fit: &Fit, reach: i32, t: f64) -> Option<Fit> {
        if (fit.held >= 0.5 && fit.over < 5.0) || t - self.0 < Self::EVERY {
            return None;
        }
        self.0 = t;
        let all = look.places_around(sheet, fit.at, reach);
        let best = *all.first()?;
        let elsewhere = (best.at.0 - fit.at.0).hypot(best.at.1 - fit.at.1) > 8.0;
        let clear = |than: f64| than >= best.off * 1.2 + 0.2;
        (elsewhere && best.followed() && best.holds() && clear(fit.off) && clear(next_best(&all)) && look.alone(sheet, &best)).then_some(best)
    }
}

/// How far off the next best place is (a different one): far off when there is none.
pub fn next_best(all: &[Fit]) -> f64 {
    let Some(best) = all.first() else { return f64::from(MOST) };
    all.iter().find(|s| (s.at.0 - best.at.0).hypot(s.at.1 - best.at.1) > 16.0).map_or(f64::from(MOST), |n| n.off)
}

/// A whole search's sums over the art for some of the look's points, at every place of the small copy.
struct Sums {
    /// Each place's sum of part² (seen - art)², in the small copy's own units.
    plain: Vec<f32>,
    /// The art's colours summed under the points, and the points' own.
    by: Vec<[f32; 3]>,
    sum: [f32; 3],
    n: f32,
    count: usize,
}

impl Sums {
    /// off(place) = sum of part² (seen - art - shift)², the shift of the colours free but dear: what is needed of the art
    /// at every place are sums of it under the look's points, which are correlations.
    fn new(points: &mut dyn Iterator<Item = &Point>, small: &Small, shifts: bool) -> Sums {
        let g = &small.grid;
        let size = g.w * g.h;
        let (mut a, mut b, mut m) = (vec![Complex32::default(); size], vec![Complex32::default(); size], vec![Complex32::default(); size]);
        let (mut n, mut sum, mut power, mut count) = (0.0f32, [0.0f32; 3], 0.0f32, 0);
        for p in points {
            let w = p.part * p.part;
            let v = p.art.map(|v| (v - MIDDLE) / SCALE);
            let i = p.y.rem_euclid(g.h as i32) as usize * g.w + p.x.rem_euclid(g.w as i32) as usize;
            a[i] = Complex32::new(v[0], v[1]) * w;
            // red with red, and the squares with the points alone
            b[i] = Complex32::new(v[2], -0.5) * w;
            m[i] = Complex32::new(w, 0.0);
            n += w;
            count += 1;
            (0..3).for_each(|c| sum[c] += w * v[c]);
            power += w * v.iter().map(|v| v * v).sum::<f32>();
        }
        let (a, b) = (g.forward(a), g.forward(b));
        let k = 1.0 / size as f32;
        let cross = g.back(small.bg.iter().zip(&a).zip(small.rs.iter().zip(&b)).map(|((x, a), (y, b))| (x * a.conj() + y * b.conj()) * k).collect());
        let at = |o: usize| (o / small.w + PAD) * g.w + o % small.w + PAD;
        let plain = (0..small.w * small.h).map(|o| power - 2.0 * cross[at(o)].re).collect();
        // the sums for a shift cost as much again: left out where it is not forgiven
        let by = if shifts {
            let m = g.forward(m);
            let bg = g.back(small.bg.iter().zip(&m).map(|(x, m)| x * m.conj() * k).collect());
            let r = g.back(small.rs.iter().zip(&m).map(|(x, m)| x * m.conj() * k).collect());
            (0..small.w * small.h).map(|o| { let i = at(o); [bg[i].re, bg[i].im, r[i].re] }).collect()
        } else {
            vec![]
        };
        Sums { plain, by, sum, n, count }
    }

    /// How far off each place is, a shift of all the colours forgiven by `forgiven` of it.
    fn off(&self, forgiven: f32) -> Vec<f32> {
        self.plain.iter().zip(&self.by).map(|(p, by)| p - (0..3).map(|c| (self.sum[c] - by[c]).powi(2)).sum::<f32>() / self.n.max(1e-6) * forgiven).collect()
    }
}

/// The places of the small copy that fit best: with the minimap as one, or (`sliced`) in PARTS slices, a slice off by
/// CAPPED at most (`best_around`).
fn spots(look: &Look, small: &Small, sliced: bool) -> Vec<P2> {
    let mut off = if sliced {
        let mut all = vec![0.0f32; small.w * small.h];
        for part in 0..PARTS {
            let s = Sums::new(&mut look.quarter.iter().filter(|p| slice_of(p) as usize == part), small, false);
            if s.count < 8 {
                continue;
            }
            let most = CAPPED * CAPPED * 3.0 * s.count as f32 / (SCALE * SCALE);
            all.iter_mut().zip(&s.plain).for_each(|(a, o)| *a += o.min(most));
        }
        all
    } else {
        Sums::new(&mut look.quarter.iter(), small, true).off(SHIFTED)
    };
    let mut out = vec![];
    for _ in 0..KEPT {
        let Some((i, _)) = off.iter().enumerate().filter(|v| *v.1 < f32::MAX).min_by(|a, b| a.1.total_cmp(b.1)) else { break };
        let (x, y) = (i % small.w, i / small.w);
        let q = QUARTER as f64;
        out.push(((x as f64 + 0.5) * q, (y as f64 + 0.5) * q));
        // the next one from another part of the map
        for y in y.saturating_sub(5)..(y + 6).min(small.h) {
            off[y * small.w + x.saturating_sub(5)..y * small.w + (x + 6).min(small.w)].fill(f32::MAX);
        }
    }
    out
}

/// Over the whole map: the places that fit best, the best first (`look` from Look::whole). `sliced`: see `spots`.
pub fn places(look: &Look, art: &Sheet, small: &Small, sliced: bool) -> Vec<Fit> {
    if look.quarter.len() < 60 || !look.useful() {
        return vec![];
    }
    let mut out: Vec<Fit> = spots(look, small, sliced).into_iter().map(|at| look.around(art, at, 5)).collect();
    out.sort_by(|a, b| a.off.total_cmp(&b.off));
    out
}

/// Places looked at closely.
const KEPT: usize = 24;
/// How much of a shift of all the colours (Tone off) is forgiven.
const SHIFTED: f32 = 0.5;

/// Over the whole map: the best place and how it stands against the others.
pub fn search(look: &Look, art: &Sheet, small: &Small) -> Option<Found> {
    // what is sure so far must also be the one place of its kind close by
    let mut all = places(look, art, small, false);
    let first = Found::of(&all)?.alone(look, art);
    if first.sure() {
        return Some(first);
    }
    // not sure: something may lie over part of the minimap, and the right place not be among these at all
    all.extend(places(look, art, small, true));
    all.sort_by(|a, b| a.off.total_cmp(&b.off));
    Found::of(&all).map(|f| f.alone(look, art))
}

/// The cone's shape, for drawing minimaps as the game does (measure.rs): how white it is there.
#[cfg(test)]
pub fn cone_white(d: f64, off: f64) -> f64 {
    let edge = sprite::wide(d) + 1.0 - off.abs();
    if d > 0.74 { 0.0 } else { f64::from(sprite::white(d, off)) * (edge / 2.0).clamp(0.0, 1.0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_ways_at_once_choose_the_places_each_way_chose() {
        // art in two rooms and nothing elsewhere; any picture does for the minimap: the places chosen and how far
        // off they are must be the very same, to the last bit
        let mut art = Mat::new(400, 300, 4);
        for (i, p) in art.data.chunks_exact_mut(4).enumerate() {
            let (x, y) = (i % 400, i / 400);
            if ((40..160).contains(&x) && (50..150).contains(&y)) || ((250..330).contains(&x) && (180..260).contains(&y)) {
                p.copy_from_slice(&[(x * 3 % 200) as u8 + 30, (y * 5 % 180) as u8 + 40, ((x + y) % 150) as u8 + 60, 255]);
            }
        }
        let sheet = Sheet::sanctum(&art);
        let mut mm = Mat::new(210, 210, 3);
        for (i, p) in mm.data.chunks_exact_mut(3).enumerate() {
            p.copy_from_slice(&[(i * 7 % 200) as u8 + 20, (i * 13 % 190) as u8 + 30, (i * 3 % 170) as u8 + 50]);
        }
        let same = |a: &[Fit], b: &[Fit]| a.len() == b.len() && !a.is_empty() && a.iter().zip(b).all(|(x, y)| x.at == y.at && x.off == y.off && x.held == y.held);
        for cone in [None, Some(40.0)] {
            let look = Look::new(&mm, 1.0, 1.0, cone);
            let (middle, reach) = sheet.middle();
            for (near, reach) in [(middle, reach), ((60.0, 60.0), 40), ((230.0, 20.0), 30)] {
                let (plain, sliced) = look.best_both(&sheet, near, reach, 5);
                assert!(same(&plain, &look.best_around(&sheet, near, reach, 5, false)), "plainly, near {near:?}");
                assert!(same(&sliced, &look.best_around(&sheet, near, reach, 5, true)), "in slices, near {near:?}");
            }
        }
        // (the rooms are at 24..96 x 30..90 and 150..198 x 108..156 of the sheet)
        assert!(sheet.bare(104, 0, 140, 20) && sheet.bare(-50, -50, -1, 400) && sheet.bare(0, 200, 120, 400));
        assert!(!sheet.bare(90, 80, 104, 95) && !sheet.bare(0, 0, 240, 180) && !sheet.bare(197, 155, 300, 300));
    }

    /// A made-up Sanctum at the art's size: rooms of their own look with nothing between them.
    fn rooms(seed: u32) -> Mat {
        let (w, h) = (900usize, 900usize);
        let mut m = Mat::new(w, h, 4);
        let pick = |x: usize, y: usize, k: u32| ((x as u32 * 7919) ^ (y as u32 * 104_729) ^ (k * 1_299_709) ^ (seed * 15_485_863)).wrapping_mul(2_654_435_761) >> 24;
        for y in 0..h {
            for x in 0..w {
                // rooms of 260 px with walls, 300 apart, a door's width of corridor between them
                let (rx, ry) = (x % 300, y % 300);
                let room = (20..280).contains(&rx) && (20..280).contains(&ry);
                let corridor = (130..170).contains(&rx) || (130..170).contains(&ry);
                if !room && !corridor {
                    continue;
                }
                let wall = room && !corridor && !(32..268).contains(&rx) || room && !corridor && !(32..268).contains(&ry);
                let block = room && pick(x / 30, y / 30, 1) < 60;
                let c = if wall || block { [105, 95, 95] } else { [200 - (pick(x / 12, y / 12, 2) / 16) as u8, 195, 205] };
                m.data[(y * w + x) * 4..][..4].copy_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
        m
    }

    /// The minimap the game draws of it, the scene showing where the art has nothing.
    fn minimap(art: &Mat, at: P2, ui: f64, cone: f64) -> Mat {
        let side = (210.0 * ui) as usize;
        let half = side as f64 / 2.0;
        let mut m = Mat::new(side, side, 3);
        for (i, out) in m.data.chunks_exact_mut(3).enumerate() {
            let (dx, dy) = ((i % side) as f64 + 0.5 - half, (i / side) as f64 + 0.5 - half);
            let (x, y) = (at.0 + dx / (SANCTUM * ui), at.1 + dy / (SANCTUM * ui));
            let p = if x >= 0.0 && y >= 0.0 && (x as usize) < art.w && (y as usize) < art.h { &art.data[(y as usize * art.w + x as usize) * 4..][..4] } else { &[0; 4][..] };
            let white = cone_white(dx.hypot(dy) / half, turned(dx.atan2(-dy).to_degrees(), cone)) as f32;
            for (c, o) in out.iter_mut().enumerate() {
                let v = if p[3] > 0 { f32::from(p[c]) * 0.7 + Tone::default().veil[c] } else { 40.0 + 25.0 * ((i % 37) as f32 / 37.0) };
                *o = (v * (1.0 - white) + 255.0 * white).round() as u8;
            }
        }
        m
    }

    #[test]
    fn a_player_in_a_sanctum_is_followed_by_the_colours() {
        let art = rooms(1);
        let sheet = Sheet::sanctum(&art);
        for (ui, cone) in [(1.0, 20.0), (4.0 / 3.0, 140.0), (2.0, 250.0)] {
            let at = (452.0, 389.0);
            let mm = minimap(&art, at, ui, cone);
            let seen = camera(&mm, None).unwrap();
            assert!(turned(seen, cone).abs() < 3.0, "{ui}: looks {seen}, not {cone}");
            let look = Look::new(&mm, ui, 1.0, Some(seen));
            let near = (at.0 * SANCTUM + 5.0, at.1 * SANCTUM - 4.0);
            let fit = look.expected(&sheet, near, 12);
            assert!(fit.followed() && fit.holds() && (fit.at.0 / SANCTUM - at.0).hypot(fit.at.1 / SANCTUM - at.1) < 2.5, "{ui}: {fit:?}");
            // and stands out against everywhere around
            let all = look.places_around(&sheet, near, 70);
            assert!((all[0].at.0 / SANCTUM - at.0).hypot(all[0].at.1 / SANCTUM - at.1) < 2.5 && next_best(&all) > all[0].off * 1.25, "{ui}: {all:?}");
        }
    }

    #[test]
    fn another_sanctum_does_not_fit() {
        let (here, other) = (rooms(1), Sheet::sanctum(&rooms(2)));
        let mm = minimap(&here, (452.0, 389.0), 1.0, 20.0);
        let look = Look::new(&mm, 1.0, 1.0, camera(&mm, None));
        let right = look.places_around(&Sheet::sanctum(&here), (452.0 * SANCTUM, 389.0 * SANCTUM), 70)[0];
        let wrong = look.places_around(&other, (452.0 * SANCTUM, 389.0 * SANCTUM), 70)[0];
        assert!(wrong.off > right.off * 1.3, "{wrong:?} against {right:?}");
    }

    /// A corridor 700 px long with nothing beside it: all the minimap shows in its middle.
    fn corridor() -> Mat {
        let mut m = Mat::new(900, 900, 4);
        for y in 410..490 {
            for x in 100..800 {
                m.data[(y * 900 + x) * 4..][..4].copy_from_slice(&[190, 195, 205, 255]);
            }
        }
        m
    }

    #[test]
    fn a_place_counts_only_where_the_ground_pins_it() {
        // in a room: found over the whole level, sure, and pinned while followed
        let art = rooms(1);
        let sheet = Sheet::sanctum(&art);
        let at = (452.0, 389.0);
        let mm = minimap(&art, at, 1.0, 20.0);
        let look = Look::new(&mm, 1.0, 1.0, camera(&mm, None));
        let (middle, reach) = sheet.middle();
        let found = look.search_around(&sheet, middle, reach).unwrap();
        assert!(found.sure() && (found.at.0 / SANCTUM - at.0).hypot(found.at.1 / SANCTUM - at.1) < 2.5, "{found:?}");
        let near = (at.0 * SANCTUM + 2.0, at.1 * SANCTUM - 1.0);
        let fit = look.expected(&sheet, near, 12);
        let mut pins = Pins::default();
        assert!(pins.follows(&look, &sheet, &fit, near, 0.0) && !pins.sought, "{fit:?}");
        // half way down a long corridor the map fits as well a few steps on: nothing holds the place, and after a
        // moment of that the player is looked for anew
        let art = corridor();
        let sheet = Sheet::sanctum(&art);
        let mm = minimap(&art, (450.0, 450.0), 1.0, 20.0);
        let look = Look::new(&mm, 1.0, 1.0, camera(&mm, None));
        let near = (450.0 * SANCTUM, 450.0 * SANCTUM);
        let fit = look.expected(&sheet, near, 12);
        assert!(fit.followed() && !(fit.holds() && look.alone(&sheet, &fit)), "{fit:?}");
        let mut pins = Pins::default();
        assert!(!pins.follows(&look, &sheet, &fit, near, 0.0) && !pins.sought);
        assert!(!pins.follows(&look, &sheet, &fit, near, 0.5) && pins.sought);
        let found = look.search_around(&sheet, near, 200).unwrap();
        assert!(!found.sure(), "{found:?}");
        assert!(!pins.found(&found, found.sure(), 0, 1.0, 60.0));
    }

    #[test]
    fn a_place_is_found_with_a_quarter_of_the_minimap_covered() {
        let art = rooms(1);
        let sheet = Sheet::sanctum(&art);
        let at = (452.0, 389.0);
        let mut mm = minimap(&art, at, 1.0, 200.0);
        // a panel over the quarter to the east
        let side = mm.w;
        let half = side as f64 / 2.0;
        for (i, p) in mm.data.chunks_exact_mut(3).enumerate() {
            let (dx, dy) = ((i % side) as f64 - half, (i / side) as f64 - half);
            if dx.hypot(dy) > 0.2 * half && turned(dx.atan2(-dy).to_degrees(), 90.0).abs() < 45.0 {
                p.copy_from_slice(&[118, 104, 96]);
            }
        }
        let look = Look::new(&mm, 1.0, 1.0, camera(&mm, None));
        let (middle, reach) = sheet.middle();
        let found = look.search_around(&sheet, middle, reach).unwrap();
        assert!(found.sure() && (found.at.0 / SANCTUM - at.0).hypot(found.at.1 / SANCTUM - at.1) < 2.5, "{found:?}");
    }

    /// A menu or the bare scene shows no cone, and without one nothing is compared (vision.rs, guess.rs).
    #[test]
    fn what_is_no_minimap_says_nothing() {
        for flat in [0, 40, 120, 250] {
            assert_eq!(camera(&Mat::filled(420, 420, 3, flat), None), None);
        }
    }
}
