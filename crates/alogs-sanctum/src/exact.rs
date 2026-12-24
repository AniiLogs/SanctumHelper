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
        let (xs, ys) = (spans(w, art.w, drawn), spans(h, art.h, drawn));
        // Most of a Sanctum's picture is empty. Where each of its rows has art (a pixel that counts: alpha 128 and
        // up) is found once; and for each pixel of a row, the first and the last of the sheet's columns it is part of
        // (the columns lie side by side from the left; the last pixels of a row can be part of none). A row then
        // only goes over the columns its art reaches: to the others it would add nothing.
        let reach: Vec<Option<(usize, usize)>> = art.data.chunks_exact(art.w.max(1) * 4).map(|row| {
            let first = row.chunks_exact(4).position(|p| p[3] >= 128)?;
            Some((first, row.chunks_exact(4).rposition(|p| p[3] >= 128)?))
        }).collect();
        let covered = xs.last().map_or(0, |(x0, across)| x0 + across.len());
        let (mut first_of, mut last_of) = (vec![usize::MAX; covered], vec![0usize; covered]);
        for (i, (x0, across)) in xs.iter().enumerate() {
            for x in *x0..*x0 + across.len() {
                first_of[x] = first_of[x].min(i);
                last_of[x] = i;
            }
        }
        let mut data = vec![0u8; w * h * 4];
        let mut rows = vec![[0u32; 4]; w];
        for (out, (y0, down)) in data.chunks_exact_mut(w * 4).zip(&ys) {
            rows.fill([0; 4]);
            let (mut whole, mut any) = (0, false);
            for (y, wy) in (*y0..).zip(down) {
                whole += wy;
                let Some((from, to)) = reach[y].filter(|r| r.0 < covered) else { continue };
                let (a, b) = (first_of[from], last_of[to.min(covered - 1)]);
                any = true;
                let row = &art.data[y * art.w * 4..][..art.w * 4];
                for (sum, (x0, across)) in rows[a..=b].iter_mut().zip(&xs[a..=b]) {
                    for (x, wx) in (*x0..).zip(across) {
                        let p = &row[x * 4..][..4];
                        let part = wy * wx * u32::from(p[3] >= 128);
                        (0..3).for_each(|c| sum[c] += part * u32::from(p[c]));
                        sum[3] += part;
                    }
                }
            }
            if !any {
                continue;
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

    /// The same, every row of the picture gone over whole: as it was made until 1.0.23, kept to compare with.
    #[cfg(test)]
    pub fn sanctum_plain(art: &Mat) -> Sheet {
        let drawn = SANCTUM;
        let (w, h) = ((art.w as f64 * drawn) as usize, (art.h as f64 * drawn) as usize);
        let (xs, ys) = (spans(w, art.w, drawn), spans(h, art.h, drawn));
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
                    let share = f64::from(sum[3]) / f64::from(whole * across.iter().sum::<u32>());
                    o[3] = if share > 0.92 { 255 } else if share < 0.08 { 0 } else { 128 };
                }
            }
        }
        Sheet { w, h, art: Art::Parts(data), size: drawn, blocks: std::sync::OnceLock::new() }
    }

    /// Its colours and where it has any (BGRA), for comparing two sheets.
    #[cfg(test)]
    pub fn parts(&self) -> (usize, usize, &[u8]) {
        match &self.art {
            Art::Parts(d) => (self.w, self.h, d),
            Art::Whole(m) => (self.w, self.h, &m.data),
        }
    }
}

/// What each of `n` pixels of a sheet covers of a picture `most` wide drawn at `drawn` times its size: the first
/// pixel of the picture it covers, and how much of each it covers from there on (64 for a whole one).
fn spans(n: usize, most: usize, drawn: f64) -> Vec<(usize, Vec<u32>)> {
    (0..n).map(|i| {
        let (from, to) = (i as f64 / drawn, (i + 1) as f64 / drawn);
        let first = from as usize;
        (first, (first..(to.ceil() as usize).min(most)).map(|k| (((k as f64 + 1.0).min(to) - (k as f64).max(from)) * 64.0).round() as u32).collect())
    }).collect()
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
    // The picture on each ring, a spot for every degree: looked at when first asked for. (Following, the cone is
    // looked for close to where it was, which takes a third of the spots; every one of them was read at every look.)
    static WAYS: std::sync::OnceLock<Vec<(f64, f64)>> = std::sync::OnceLock::new();
    let ways = WAYS.get_or_init(|| (0..360).map(|a| f64::from(a).to_radians().sin_cos()).collect());
    let around = std::cell::RefCell::new(vec![None::<[f32; 3]>; RINGS.len() * 360]);
    let spot = |i: usize, a: f64| -> [f32; 3] {
        let way = (a.round() as i64).rem_euclid(360) as usize;
        *around.borrow_mut()[i * 360 + way].get_or_insert_with(|| {
            let ((s, c), d) = (ways[way], RINGS[i]);
            boxed(minimap, cx + s * d * r, cy - c * d * r, side).unwrap_or([0.0; 3])
        })
    };
    let ring: Vec<(f64, f32, f32)> = RINGS.iter().map(|&d| (sprite::wide(d), sprite::white(d, -50.0), sprite::white(d, 50.0))).collect();
    let off = |th: f64| -> f32 {
        let mut sum = 0.0;
        for (i, &(wide, left, right)) in ring.iter().enumerate() {
            for (edge, out, white) in [(th - wide, -OFF, left), (th + wide, OFF, right)] {
                let (o, n) = (spot(i, edge + out), spot(i, edge - out));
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

/// Where a point of the minimap is, and what about it is the same for every picture of one size: worked out once for
/// a size (its direction from the middle alone took as long as reading the picture there).
struct Spot {
    /// From the middle in art pixels (Point's), and in the picture's.
    x: i32,
    y: i32,
    dx: f64,
    dy: f64,
    /// How far from the middle, in shares of the radius, and which way (degrees clockwise from north).
    d: f64,
    way: f64,
    /// Half the cone's width at that distance, and how close to its edge a point is the edge itself.
    wide: f64,
    edge: f64,
    slice: u8,
}

impl Spot {
    /// The spots of a picture w x h with points `every` art pixels apart, `art` picture pixels each: those in the ring
    /// compared (IN to OUT), row by row.
    fn all(w: usize, h: usize, every: i32, art: f64, gap: f64) -> Arc<Vec<Spot>> {
        type Key = (usize, usize, i32, u64, u64);
        static KEPT: std::sync::Mutex<Vec<(Key, Arc<Vec<Spot>>)>> = std::sync::Mutex::new(Vec::new());
        let key = (w, h, every, art.to_bits(), gap.to_bits());
        let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(k) = kept.iter().find(|k| k.0 == key) {
            return k.1.clone();
        }
        let r = (w as f64 / 2.0).min(h as f64 / 2.0);
        let n = (r * OUT / art) as i32 / every;
        let mut out = Vec::with_capacity((4 * n * n) as usize);
        for y in -n..=n {
            for x in -n..=n {
                let (dx, dy) = (f64::from(x * every) * art, f64::from(y * every) * art);
                let d = dx.hypot(dy) / r;
                if !(IN..OUT).contains(&d) {
                    continue;
                }
                let slice = slice_of(&Point { x: x * every, y: y * every, art: [0.0; 3], part: 0.0, not_art: false });
                out.push(Spot { x: x * every, y: y * every, dx, dy, d, way: dx.atan2(-dy).to_degrees(), wide: sprite::wide(d), edge: gap + (art / 2.0 / (d * r)).to_degrees(), slice });
            }
        }
        // (a few sizes at most: the Sanctum's minimap, the island's, and a window resized)
        if kept.len() >= 8 {
            kept.remove(0);
        }
        let out = Arc::new(out);
        kept.push((key, out.clone()));
        out
    }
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
        // an icon's soft rim goes with it
        let wide = (3.0 * ui / CELL as f64).ceil() as i32;
        let (cx, cy) = (m.w as f64 / 2.0, m.h as f64 / 2.0);
        let r = cx.min(cy);
        // (only where a point can ask: a point is within OUT of the middle and asks about the cells up to `wide` from
        // its own, so no further than this; the corners of the picture, half of it, were gone over for nothing)
        let asked = r * OUT + 1.5 * f64::from(wide + 1) * CELL as f64 + 2.0;
        for (y, row) in m.data.chunks_exact(m.w * 3).enumerate() {
            let up = y as f64 - cy;
            if up.abs() > asked {
                continue;
            }
            let half = (asked * asked - up * up).sqrt();
            let (from, to) = ((cx - half).floor().max(0.0) as usize, ((cx + half).ceil() as usize + 1).min(m.w));
            for (x, p) in row[from * 3..to * 3].chunks_exact(3).enumerate() {
                if drawn_on(p) {
                    marked[y / CELL * gw + (from + x) / CELL] = true;
                }
            }
        }
        let near = |x: f64, y: f64| {
            let (x, y) = (x as i32 / CELL as i32, y as i32 / CELL as i32);
            (y - wide..=y + wide).any(|y| (x - wide..=x + wide).any(|x| x >= 0 && y >= 0 && (x as usize) < gw && (y as usize) < gh && marked[y as usize * gw + x as usize]))
        };
        // points `step` screen pixels apart, each the mean of a square as wide as `side`: where they are is the same
        // for every picture of this size (`Spot`)
        let points = |every: i32, art: f64, gap: f64| -> (Vec<Point>, Vec<u8>) {
            let spots = Spot::all(m.w, m.h, every, art, gap);
            let (mut out, mut slices) = (Vec::with_capacity(spots.len()), Vec::with_capacity(spots.len()));
            for s in spots.iter() {
                let mut white = 0.0;
                if let Some(c) = cone {
                    let off = turned(s.way, c);
                    let edge = off.abs() - s.wide;
                    // the edge itself: as wide as the point and what the direction may be off by
                    if edge.abs() < s.edge {
                        continue;
                    }
                    if edge < 0.0 {
                        white = sprite::white(s.d, off);
                    }
                }
                let Some(p) = boxed(m, cx + s.dx, cy + s.dy, art) else { continue };
                if near(cx + s.dx, cy + s.dy) {
                    continue;
                }
                let part = (1.0 - white) * tone.gain;
                let art = [0, 1, 2].map(|c| (p[c] - 255.0 * white - (1.0 - white) * tone.veil[c]) / part);
                let not_art = art.iter().any(|v| *v < -25.0 || *v > 280.0);
                out.push(Point { x: s.x, y: s.y, art, part, not_art });
                slices.push(s.slice);
            }
            (out, slices)
        };
        let (mut fine, slice) = points(EVERY, by, 2.0);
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
        Look { half: (r * OUT / by) as i32 + 1, quarter: if search { points(1, by * QUARTER as f64, 2.0).0 } else { vec![] }, points: fine, beside, slice }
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
        Patch::new(data, side as i32, self.points.iter().map(|p| ((p.y + half) * side as i32 + p.x + half) * 4).collect())
    }

    /// `off_and_share` at each of these places of the patch: the very numbers, eight places at once where the
    /// processor can (`off_eight`). A place's part of a look costs a fifth that way.
    fn offs(&self, p: &Patch, at: &[(i32, i32)]) -> Vec<(f32, f32, f32)> {
        let mut out = Vec::with_capacity(at.len());
        for some in at.chunks(8) {
            match p.shifts(some).filter(|_| some.len() >= 3) {
                #[cfg(target_arch = "x86_64")]
                // SAFETY: the processor has AVX2, and every point at every one of these places is inside the patch
                // (`Patch::shifts`)
                Some(shifts) => out.extend_from_slice(&unsafe { self.off_eight(p, shifts) }[..some.len()]),
                _ => out.extend(some.iter().map(|&(x, y)| self.off_and_share(p, x, y))),
            }
        }
        out
    }

    /// `roughly` at each of these places of the patch, as `offs`.
    fn roughlies(&self, p: &Patch, at: &[(i32, i32)], nth: usize) -> Vec<f32> {
        let mut out = Vec::with_capacity(at.len());
        for some in at.chunks(8) {
            match p.shifts(some).filter(|_| some.len() >= 3) {
                #[cfg(target_arch = "x86_64")]
                // SAFETY: as in `offs`
                Some(shifts) => out.extend_from_slice(&unsafe { self.roughly_eight(p, shifts, nth) }[..some.len()]),
                _ => out.extend(some.iter().map(|&(x, y)| self.roughly(p, x, y, nth))),
            }
        }
        out
    }

    /// `off_and_share` for eight places at once, each place's sums in a lane of its own: the same numbers added in the
    /// same order as one place at a time.
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    unsafe fn off_eight(&self, p: &Patch, shifts: [i32; 8]) -> [(f32, f32, f32); 8] {
        use std::arch::x86_64::*;
        thread_local!(static BUFFER: std::cell::RefCell<Vec<[f32; 8]>> = const { std::cell::RefCell::new(Vec::new()) });
        let n = self.points.len().min(ROOM);
        let lanes = |v: __m256| -> [f32; 8] {
            let mut out = [0.0f32; 8];
            // SAFETY: eight numbers into room for eight
            unsafe { _mm256_storeu_ps(out.as_mut_ptr(), v) };
            out
        };
        // SAFETY: eight numbers read from eight
        let of = |a: &[f32; 8]| unsafe { _mm256_loadu_ps(a.as_ptr()) };
        let (on, nothing, covered) = BUFFER.with_borrow_mut(|buffer| {
            buffer.resize(4 * n.max(1), [0.0; 8]);
            // SAFETY: eight numbers read from eight
            let shift = unsafe { _mm256_loadu_si256(shifts.as_ptr().cast()) };
            let byte = _mm256_set1_epi32(255);
            // each point's difference at every place...
            for ((out, &i), v) in buffer.chunks_exact_mut(4).zip(&p.at).zip(&self.points) {
                // SAFETY: inside the patch (`Patch::shifts`)
                let px = unsafe { _mm256_i32gather_epi32(p.data.as_ptr().cast(), _mm256_add_epi32(_mm256_set1_epi32(i), shift), 1) };
                let part = _mm256_set1_ps(v.part);
                out[0] = lanes(_mm256_mul_ps(_mm256_sub_ps(_mm256_cvtepi32_ps(_mm256_and_si256(px, byte)), _mm256_set1_ps(v.art[0])), part));
                out[1] = lanes(_mm256_mul_ps(_mm256_sub_ps(_mm256_cvtepi32_ps(_mm256_and_si256(_mm256_srli_epi32(px, 8), byte)), _mm256_set1_ps(v.art[1])), part));
                out[2] = lanes(_mm256_mul_ps(_mm256_sub_ps(_mm256_cvtepi32_ps(_mm256_and_si256(_mm256_srli_epi32(px, 16), byte)), _mm256_set1_ps(v.art[2])), part));
                out[3] = lanes(_mm256_cvtepi32_ps(_mm256_srli_epi32(px, 24)));
            }
            // ...then all of them with their neighbours'
            let (mut on, mut nothing, mut covered) = (_mm256_setzero_ps(), _mm256_setzero_ps(), _mm256_setzero_si256());
            let (there, one) = (_mm256_set1_ps(200.0), _mm256_set1_ps(1.0));
            let (most, tint, half) = (_mm256_set1_ps(3.0 * MOST * MOST), _mm256_set1_ps(3.0 * TINTED * TINTED), _mm256_set1_ps(0.5));
            let (bare, bare_seen) = (_mm256_set1_ps(3.0 * (NOTHING * NOTHING)), _mm256_set1_ps(3.0 * (NOTHING_SEEN * NOTHING_SEEN)));
            for (k, (&j, v)) in self.beside.iter().zip(&self.points).take(n).enumerate() {
                let d = [of(&buffer[4 * k]), of(&buffer[4 * k + 1]), of(&buffer[4 * k + 2]), of(&buffer[4 * k + 3])];
                // the seam of the art is neither
                let low = _mm256_cmp_ps(d[3], there, _CMP_LT_OQ);
                covered = _mm256_sub_epi32(covered, _mm256_castps_si256(_mm256_cmp_ps(d[3], there, _CMP_GE_OQ)));
                if v.not_art {
                    nothing = _mm256_add_ps(nothing, _mm256_and_ps(low, _mm256_blendv_ps(bare, bare_seen, _mm256_cmp_ps(d[3], one, _CMP_LT_OQ))));
                    on = _mm256_add_ps(on, _mm256_andnot_ps(low, most));
                    continue;
                }
                nothing = _mm256_add_ps(nothing, _mm256_and_ps(low, bare));
                let o = 4 * (j as usize).min(ROOM - 1);
                let own = _mm256_add_ps(_mm256_add_ps(_mm256_mul_ps(d[0], d[0]), _mm256_mul_ps(d[1], d[1])), _mm256_mul_ps(d[2], d[2]));
                let (a, b, c) = (_mm256_sub_ps(d[0], of(&buffer[o])), _mm256_sub_ps(d[1], of(&buffer[o + 1])), _mm256_sub_ps(d[2], of(&buffer[o + 2])));
                let tinted = _mm256_add_ps(_mm256_mul_ps(_mm256_add_ps(_mm256_add_ps(_mm256_mul_ps(a, a), _mm256_mul_ps(b, b)), _mm256_mul_ps(c, c)), half), tint);
                on = _mm256_add_ps(on, _mm256_andnot_ps(low, _mm256_min_ps(_mm256_min_ps(own, tinted), most)));
            }
            let mut count = [0i32; 8];
            // SAFETY: eight numbers into room for eight
            unsafe { _mm256_storeu_si256(count.as_mut_ptr().cast(), covered) };
            (lanes(on), lanes(nothing), count)
        });
        std::array::from_fn(|k| {
            let covered = covered[k] as usize;
            ((on[k] + nothing[k]) / (3 * n.max(1)) as f32, on[k] / (3 * covered.max(1)) as f32, covered as f32 / n.max(1) as f32)
        })
    }

    /// `roughly` for eight places at once, as `off_eight`.
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    unsafe fn roughly_eight(&self, p: &Patch, shifts: [i32; 8], nth: usize) -> [f32; 8] {
        use std::arch::x86_64::*;
        // SAFETY: eight numbers read from eight
        let shift = unsafe { _mm256_loadu_si256(shifts.as_ptr().cast()) };
        let byte = _mm256_set1_epi32(255);
        let (seen, most) = (_mm256_set1_epi32(200), _mm256_set1_ps(3.0 * MOST * MOST));
        let nothing = [_mm256_set1_ps(3.0 * (NOTHING * NOTHING)), _mm256_set1_ps(3.0 * (NOTHING_SEEN * NOTHING_SEEN))];
        let mut sum = _mm256_setzero_ps();
        for (&i, v) in p.at.iter().zip(&self.points).step_by(nth) {
            // SAFETY: inside the patch (`Patch::shifts`)
            let px = unsafe { _mm256_i32gather_epi32(p.data.as_ptr().cast(), _mm256_add_epi32(_mm256_set1_epi32(i), shift), 1) };
            let low = _mm256_castsi256_ps(_mm256_cmpgt_epi32(seen, _mm256_srli_epi32(px, 24)));
            let on = if v.not_art {
                most
            } else {
                let d0 = _mm256_sub_ps(_mm256_cvtepi32_ps(_mm256_and_si256(px, byte)), _mm256_set1_ps(v.art[0]));
                let d1 = _mm256_sub_ps(_mm256_cvtepi32_ps(_mm256_and_si256(_mm256_srli_epi32(px, 8), byte)), _mm256_set1_ps(v.art[1]));
                let d2 = _mm256_sub_ps(_mm256_cvtepi32_ps(_mm256_and_si256(_mm256_srli_epi32(px, 16), byte)), _mm256_set1_ps(v.art[2]));
                let squares = _mm256_add_ps(_mm256_add_ps(_mm256_mul_ps(d0, d0), _mm256_mul_ps(d1, d1)), _mm256_mul_ps(d2, d2));
                let part = _mm256_set1_ps(v.part);
                _mm256_min_ps(_mm256_mul_ps(_mm256_mul_ps(squares, part), part), most)
            };
            sum = _mm256_add_ps(sum, _mm256_blendv_ps(on, nothing[usize::from(v.not_art)], low));
        }
        let mut out = [0.0f32; 8];
        // SAFETY: eight numbers into room for eight
        unsafe { _mm256_storeu_ps(out.as_mut_ptr(), sum) };
        out.map(|v| v / self.points.len().max(1) as f32)
    }


    /// How far off the art is with the minimap's middle at (x, y) of the patch's: the mean square in grey levels of the
    /// minimap, a point at most MOST.
    #[cfg(test)]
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
    #[cfg(test)]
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
        self.near(art, near, reach, 0.0, false)
    }

    /// As `around`, for a player expected at `near` (HOLD).
    pub fn expected(&self, art: &Sheet, near: P2, reach: i32) -> Fit {
        self.near(art, near, reach, HOLD, false)
    }

    /// As `expected`, for a player who was pinned at the look before by being followed (Pins::following): the place
    /// expected is then a step from the place, and the way down from it is gone as well as the one from the coarse
    /// look (see there). Not after a search or a moment carried on unseen: the place expected can then be a look-alike
    /// a few steps off, and going down from it holds on to that (measure.rs `island_looks`, the ways of set 7 with the
    /// maps that came with the helper: 3.5 m off for two looks more).
    pub fn expected_on(&self, art: &Sheet, near: P2, reach: i32) -> Fit {
        self.near(art, near, reach, HOLD, true)
    }

    fn near(&self, art: &Sheet, near: P2, reach: i32, hold: f32, on: bool) -> Fit {
        // a place is in the art's pixels from its corner: the middle of the first one is 0.5
        let (cx, cy) = ((near.0 - 0.5).round() as i32, (near.1 - 0.5).round() as i32);
        // the coarse look goes `reach` far, the closer ones at most a few pixels further
        let patch = &self.patch(art, (cx, cy), reach + 14);
        let (ox, oy) = ((near.0 - 0.5 - f64::from(cx)) as f32, (near.1 - 0.5 - f64::from(cy)) as f32);
        // (several places at a time, each as ever: `offs`)
        let away = |x: i32, y: i32| hold * (x as f32 - ox).hypot(y as f32 - oy);
        let like = |at: &[(i32, i32)]| -> Vec<f32> { self.offs(patch, at).iter().zip(at).map(|(o, &(x, y))| o.0 + away(x, y)).collect() };
        let step = if reach >= 12 { 4 } else { 2 };
        let mut coarse = vec![(0, 0)];
        let mut y = -reach;
        while y <= reach {
            let mut x = -reach;
            while x <= reach {
                coarse.push((x, y));
                x += step;
            }
            y += step;
        }
        let rough = self.roughlies(patch, &coarse, 3);
        let mut best = (0, 0, rough[0] + away(0, 0));
        for (&(x, y), rough) in coarse.iter().zip(&rough).skip(1) {
            let s = rough + away(x, y);
            if s < best.2 {
                best = (x, y, s);
            }
        }
        // from here on with every point, and never worse than where the player is expected
        let both = like(&[(0, 0), (best.0, best.1)]);
        let expected = both[0];
        best.2 = both[1];
        if expected <= best.2 {
            best = (0, 0, expected);
        }
        // closer by half the step each time, then downhill to the very bottom
        let down = |mut best: (i32, i32, f32), mut step: i32| {
            while step > 1 {
                step /= 2;
                let (bx, by, _) = best;
                let at = NEIGHBOURS.map(|(dx, dy)| (bx + dx * step, by + dy * step));
                for (&(x, y), s) in at.iter().zip(like(&at)) {
                    if s < best.2 {
                        best = (x, y, s);
                    }
                }
            }
            for _ in 0..6 {
                let (bx, by, b) = best;
                let at = [(0, -1), (-1, 0), (1, 0), (0, 1)].map(|(dx, dy)| (bx + dx, by + dy));
                for (&(x, y), s) in at.iter().zip(like(&at)) {
                    if s < best.2 {
                        best = (x, y, s);
                    }
                }
                if best.2 >= b {
                    break;
                }
            }
            best
        };
        let mut best = down(best, step);
        // The coarse look can come down in a dip beside the player's. Where thin lines make the right dip a pixel or
        // two wide, the place expected, a pixel off its bottom, looks worse than a coarse place 4 px on, and the way
        // down from there ends in the wrong dip: a place a step off that fits worse, and that slides off as the player
        // goes on (measure.rs `island_looks`, the ways of set 7: 3.6 m off). So when it ended away from where the
        // player is expected, the way down from there is gone as well, and the lower of the two taken (`expected_on`).
        if on && best.0 * best.0 + best.1 * best.1 > 4 {
            let other = down((0, 0, expected), 4);
            if other.2 < best.2 {
                best = other;
            }
        }
        // (then between the pixels: a parabola through the neighbours)
        let (x, y, s) = best;
        let part = |a: f32, b: f32| {
            let d = a - 2.0 * s + b;
            if d.abs() < 1e-6 { 0.0 } else { f64::from(((a - b) / (2.0 * d)).clamp(-0.5, 0.5)) }
        };
        // the neighbours, the place itself, and how much worse a few pixels off: the least of all ways (along a
        // straight edge it is no worse)
        let mut at = vec![(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1), (x, y)];
        at.extend([(-6, 0), (6, 0), (0, -6), (0, 6), (-4, -4), (4, -4), (-4, 4), (4, 4), (-6, -2), (6, 2), (-2, -6), (2, 6), (-6, 2), (6, -2), (-2, 6), (2, -6)].map(|(dx, dy)| (x + dx, y + dy)));
        let all = self.offs(patch, &at);
        let beside = |k: usize| all[k].0 + away(at[k].0, at[k].1);
        let fx = part(beside(0), beside(1));
        let fy = part(beside(2), beside(3));
        let (off, over, share) = all[4];
        let held = all[5..].iter().map(|o| o.0.sqrt()).fold(f32::MAX, f32::min) - off.sqrt();
        Fit { at: (f64::from(cx + x) + 0.5 + fx, f64::from(cy + y) + 0.5 + fy), off: f64::from(off).sqrt(), held: f64::from(held), over: f64::from(over).sqrt(), share: f64::from(share) }
    }

    /// `near` as it was done one place at a time. Kept to hold `near` against.
    #[cfg(test)]
    fn near_slowly(&self, art: &Sheet, near: P2, reach: i32, hold: f32, on: bool) -> Fit {
        let (cx, cy) = ((near.0 - 0.5).round() as i32, (near.1 - 0.5).round() as i32);
        let patch = &self.patch(art, (cx, cy), reach + 14);
        let (ox, oy) = ((near.0 - 0.5 - f64::from(cx)) as f32, (near.1 - 0.5 - f64::from(cy)) as f32);
        let like = |x: i32, y: i32| self.off(patch, x, y) + hold * (x as f32 - ox).hypot(y as f32 - oy);
        let roughly = |x: i32, y: i32| self.roughly_off(patch, x, y) + hold * (x as f32 - ox).hypot(y as f32 - oy);
        let mut best = (0, 0, roughly(0, 0));
        let step = if reach >= 12 { 4 } else { 2 };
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
        let expected = like(0, 0);
        best.2 = like(best.0, best.1);
        if expected <= best.2 {
            best = (0, 0, expected);
        }
        let down = |mut best: (i32, i32, f32), mut step: i32| {
            while step > 1 {
                step /= 2;
                let (bx, by, _) = best;
                for (dx, dy) in NEIGHBOURS {
                    let (x, y) = (bx + dx * step, by + dy * step);
                    let s = like(x, y);
                    if s < best.2 {
                        best = (x, y, s);
                    }
                }
            }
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
            best
        };
        let mut best = down(best, step);
        if on && best.0 * best.0 + best.1 * best.1 > 4 {
            let other = down((0, 0, expected), 4);
            if other.2 < best.2 {
                best = other;
            }
        }
        let (x, y, s) = best;
        let part = |a: f32, b: f32| {
            let d = a - 2.0 * s + b;
            if d.abs() < 1e-6 { 0.0 } else { f64::from(((a - b) / (2.0 * d)).clamp(-0.5, 0.5)) }
        };
        let fx = part(like(x - 1, y), like(x + 1, y));
        let fy = part(like(x, y - 1), like(x, y + 1));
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
        let places: Vec<(i32, i32)> = (-RIVAL..=RIVAL).step_by(3).flat_map(|y| (-RIVAL..=RIVAL).step_by(3).map(move |x| (x, y))).filter(|(x, y)| (49..=RIVAL * RIVAL).contains(&(x * x + y * y))).collect();
        let mut rough: Vec<(f32, i32, i32)> = self.roughlies(patch, &places, nth).into_iter().zip(&places).map(|(r, &(x, y))| (r, x, y)).collect();
        rough.sort_by(|a, b| a.0.total_cmp(&b.0));
        // the few best of them closely, each downhill as far as it stays away: all of them a step at a time (`offs`).
        // (Asked only whether one is under `under`, it ends at the first that is, with that one's number.)
        let first: Vec<(i32, i32)> = rough.iter().take(kept).map(|r| (r.1, r.2)).collect();
        let mut best: Vec<(f32, i32, i32, bool)> = self.offs(patch, &first).iter().zip(&first).map(|(o, &(x, y))| (o.0, x, y, !under.is_some_and(|u| o.0.sqrt() > u * 1.5))).collect();
        let found = |best: &[(f32, i32, i32, bool)]| under.is_some_and(|u| best.iter().any(|b| b.0.sqrt() < u));
        for _ in 0..4 {
            if found(&best) {
                break;
            }
            let (mut at, mut whose) = (vec![], vec![]);
            for (k, &(_, bx, by, going)) in best.iter().enumerate() {
                if going {
                    for (x, y) in [(0, -1), (-1, 0), (1, 0), (0, 1)].map(|(dx, dy)| (bx + dx, by + dy)) {
                        if x * x + y * y >= 49 && x.abs() <= RIVAL && y.abs() <= RIVAL {
                            at.push((x, y));
                            whose.push(k);
                        }
                    }
                }
            }
            if at.is_empty() {
                break;
            }
            let was: Vec<f32> = best.iter().map(|b| b.0).collect();
            for ((&(x, y), s), &k) in at.iter().zip(self.offs(patch, &at)).zip(&whose) {
                if s.0 < best[k].0 {
                    best[k] = (s.0, x, y, true);
                }
            }
            for (b, was) in best.iter_mut().zip(was) {
                b.3 = b.3 && b.0 < was;
            }
        }
        let least = best.iter().map(|b| b.0).fold(f32::MAX, f32::min);
        least.sqrt().into()
    }

    /// No other place close by fits as well as this one (`rival`, FOUND).
    pub fn alone(&self, art: &Sheet, fit: &Fit) -> bool {
        let least = fit.off * FOUND.1;
        self.rival_under(art, fit.at, Some(least as f32)) >= least
    }

    /// As `rival`, with every place 7 to `far` pixels away gone over, not every third each way. Where thin lines make
    /// a dip a pixel or two wide, `rival` steps over the one place that fits as well: the right one, when this one is
    /// its look-alike a few steps off (measure.rs `island_looks`, the ways of sets 7 and 8 with the maps that came
    /// with the helper: a search sure of a place 3 m off). Some three times `rival`'s work: for a place a search is
    /// about to tell, not for every look.
    pub fn rival_closely(&self, art: &Sheet, at: P2, far: i32) -> f64 {
        let (cx, cy) = ((at.0 - 0.5).round() as i32, (at.1 - 0.5).round() as i32);
        let patch = &self.patch(art, (cx, cy), far);
        let places: Vec<(i32, i32)> = (-far..=far).flat_map(|y| (-far..=far).map(move |x| (x, y))).filter(|(x, y)| (49..=far * far).contains(&(x * x + y * y))).collect();
        let rough = self.roughlies(patch, &places, 3);
        let mut order: Vec<usize> = (0..places.len()).collect();
        order.sort_unstable_by(|a, b| rough[*a].total_cmp(&rough[*b]).then(a.cmp(b)));
        // the best of them, three pixels apart, each looked at with every point and followed downhill as far as it
        // stays away
        let mut first: Vec<(i32, i32)> = vec![];
        for p in order.iter().map(|&i| places[i]) {
            if first.iter().all(|f| (f.0 - p.0).abs().max((f.1 - p.1).abs()) >= 3) {
                first.push(p);
                if first.len() >= 16 {
                    break;
                }
            }
        }
        let mut best: Vec<(f32, i32, i32, bool)> = self.offs(patch, &first).iter().zip(&first).map(|(o, &(x, y))| (o.0, x, y, true)).collect();
        for _ in 0..6 {
            let (mut at, mut whose) = (vec![], vec![]);
            for (k, &(_, bx, by, going)) in best.iter().enumerate() {
                if going {
                    for (x, y) in NEIGHBOURS.map(|(dx, dy)| (bx + dx, by + dy)) {
                        if x * x + y * y >= 49 && x.abs() <= far && y.abs() <= far {
                            at.push((x, y));
                            whose.push(k);
                        }
                    }
                }
            }
            if at.is_empty() {
                break;
            }
            let was: Vec<f32> = best.iter().map(|b| b.0).collect();
            for ((&(x, y), s), &k) in at.iter().zip(self.offs(patch, &at)).zip(&whose) {
                if s.0 < best[k].0 {
                    best[k] = (s.0, x, y, true);
                }
            }
            for (b, was) in best.iter_mut().zip(was) {
                b.3 = b.3 && b.0 < was;
            }
        }
        f64::from(best.iter().map(|b| b.0).fold(f32::MAX, f32::min).sqrt())
    }

    /// No other place within `far` pixels fits as well as one that is `off` at `at` (`rival_closely`, FOUND).
    pub fn alone_closely(&self, art: &Sheet, at: P2, off: f64, far: i32) -> bool {
        self.rival_closely(art, at, far) >= off * FOUND.1
    }
}

/// A pixel's eight neighbours.
const NEIGHBOURS: [(i32, i32); 8] = [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)];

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
    /// The first and the last of those.
    span: (i32, i32),
}

impl Patch {
    fn new(data: Vec<u8>, side: i32, at: Vec<i32>) -> Patch {
        let span = (at.iter().copied().min().unwrap_or(0), at.iter().copied().max().unwrap_or(0));
        Patch { data, side, at, span }
    }

    /// Where these places (eight at most) are in the patch's data from where its points are, for going over them at
    /// once, the last one again in the lanes left over. None where the processor can't (no AVX2), or a point at one
    /// of the places would be outside the patch.
    fn shifts(&self, at: &[(i32, i32)]) -> Option<[i32; 8]> {
        if !eight_at_once() || at.is_empty() || at.len() > 8 {
            return None;
        }
        let (first, last) = self.span;
        let shift = |k: usize| { let (x, y) = at[k.min(at.len() - 1)]; (y * self.side + x) * 4 };
        let all: [i32; 8] = std::array::from_fn(shift);
        all.iter().all(|s| first + s >= 0 && (last + s) as usize + 4 <= self.data.len()).then_some(all)
    }
}

/// Can eight places be gone over at once? (A processor with AVX2: any since 2015. ALOGS_SANCTUM_NO_AVX2 set says
/// no, to hold the two ways against each other.)
fn eight_at_once() -> bool {
    static CAN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *CAN.get_or_init(|| {
        #[cfg(target_arch = "x86_64")]
        return std::arch::is_x86_feature_detected!("avx2") && std::env::var_os("ALOGS_SANCTUM_NO_AVX2").is_none();
        #[cfg(not(target_arch = "x86_64"))]
        false
    })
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
        self.holds_by(1.0)
    }

    /// ...by `times` what it must.
    pub fn holds_by(&self, times: f64) -> bool {
        self.held >= times * (HOLDS.0 + HOLDS.1 * (self.off - 2.0).max(0.0))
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
        self.best_around(art, near, reach, 5)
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

    /// ...the `most` best of them, chosen plainly (`best_both` without the slices).
    fn best_around(&self, art: &Sheet, near: P2, reach: i32, most: usize) -> Vec<Fit> {
        self.best_of(art, near, reach, most, false).0
    }

    /// As it was done before `best_both`: every place gone over to the end, one way at a time. `sliced`: chosen with
    /// the minimap in PARTS slices like a cake's, a slice off by CAPPED at most. Kept to hold `best_both` against.
    #[cfg(test)]
    fn best_around_slowly(&self, art: &Sheet, near: P2, reach: i32, most: usize, sliced: bool) -> Vec<Fit> {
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

    /// The `most` best places within `reach` both ways (plainly, and in slices: with something lying over part of
    /// the minimap those slices alone are spoilt; as one, the right place can be worse than a wrong one), from one
    /// going over the places.
    fn best_both(&self, art: &Sheet, near: P2, reach: i32, most: usize) -> (Vec<Fit>, Vec<Fit>) {
        self.best_of(art, near, reach, most, true)
    }

    /// The places every fourth pixel within `reach` gone over roughly, the `most` best of them (a minimap's width of
    /// look-alikes apart) then looked at closely: chosen plainly, and in slices too when `sliced`.
    ///
    /// What is chosen is what going over every place one way at a time chooses, to the last bit, for less work:
    /// - a point's part in how far off the art is is the same both ways, and is worked out once;
    /// - a place with no art anywhere under the minimap is not gone over: every point there counts for "nothing
    ///   here", which comes to the same sums for every such place;
    /// - eight places side by side are gone over at once where the processor can (`Eight`): the same sums in the
    ///   same order, each place's in its own lane;
    /// - only as many of the best are put in order as choosing can ever get to: the `most` chosen are among the
    ///   `most + 24 (most - 1)` that fit best (each one chosen rules out the 24 places closer than ten pixels to it,
    ///   no more);
    /// - a place both ways chose is looked at closely once.
    ///
    /// (A whole level searched took 0.44 s of the processor one way at a time, 0.19 s with every place gone over
    /// once, 1.0.21.)
    fn best_of(&self, art: &Sheet, near: P2, reach: i32, most: usize, sliced: bool) -> (Vec<Fit>, Vec<Fit>) {
        let (cx, cy) = ((near.0 - 0.5).round() as i32, (near.1 - 0.5).round() as i32);
        let n = reach / 4;
        // (what a bare place comes to: the sums over a patch of nothing)
        let nothing = {
            let half = self.half + 1;
            let side = 2 * half + 1;
            let bare = Patch::new(vec![0u8; (side * side * 4) as usize], side, self.points.iter().map(|p| ((p.y + half) * side + p.x + half) * 4).collect());
            self.roughly_both(&bare, 0, 0)
        };
        let around = self.half + 2;
        let across = (2 * n + 1) as usize;
        let mut rough: Vec<(f32, f32, i32, i32)> = Vec::with_capacity(across * across);
        match Eight::new(self, art, (cx, cy), reach) {
            Some(eight) => {
                for y in (-n..=n).map(|y| y * 4) {
                    for group in 0..across.div_ceil(8) {
                        let first = (group as i32 * 8 - n) * 4;
                        let all = if art.bare(cx + first - around, cy + y - around, cx + first + 28 + around, cy + y + around) { [nothing; 8] } else { eight.roughly_both((y / 4 + n) as usize, group) };
                        rough.extend(all.iter().zip(0..).take(across - group * 8).map(|(v, k)| (v.0, v.1, first + 4 * k, y)));
                    }
                }
            }
            None => {
                let patch = &self.patch(art, (cx, cy), reach);
                for y in (-n..=n).map(|y| y * 4) {
                    for x in (-n..=n).map(|x| x * 4) {
                        let (plain, slices) = if art.bare(cx + x - around, cy + y - around, cx + x + around, cy + y + around) { nothing } else { self.roughly_both(patch, x, y) };
                        rough.push((plain, slices, x, y));
                    }
                }
            }
        }
        let last = most + 24 * most.saturating_sub(1);
        let mut looked: Vec<((i32, i32), Fit)> = vec![];
        let mut choose = |sliced: bool| -> Vec<Fit> {
            // the best `last` in order (equals as they were gone over)
            let by = |a: &usize, b: &usize| {
                let (p, q) = (&rough[*a], &rough[*b]);
                (if sliced { p.1.total_cmp(&q.1) } else { p.0.total_cmp(&q.0) }).then(a.cmp(b))
            };
            let mut order: Vec<usize> = (0..rough.len()).collect();
            if order.len() > last {
                order.select_nth_unstable_by(last - 1, by);
                order.truncate(last);
            }
            order.sort_unstable_by(by);
            let mut kept: Vec<(i32, i32)> = vec![];
            for &i in &order {
                let (_, _, x, y) = rough[i];
                if kept.iter().all(|k| (k.0 - x).abs().max((k.1 - y).abs()) >= 10) {
                    kept.push((x, y));
                    if kept.len() >= most {
                        break;
                    }
                }
            }
            let mut out: Vec<Fit> = kept.into_iter().map(|at| match looked.iter().find(|l| l.0 == at) {
                Some(l) => l.1,
                None => {
                    let fit = self.around(art, (near.0 + f64::from(at.0), near.1 + f64::from(at.1)), 5);
                    looked.push((at, fit));
                    fit
                }
            }).collect();
            out.sort_by(|a, b| a.off.total_cmp(&b.off));
            out
        };
        let plain = choose(false);
        (plain, if sliced { choose(true) } else { vec![] })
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

    /// As `roughly_off`, the minimap in slices (`best_around_slowly`).
    #[cfg(test)]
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

/// A search's rough going over of the places every fourth pixel (`Look::roughly_both`), eight places side by side
/// at once: the art around the middle laid out so that one of the look's points at eight places four pixels apart is
/// eight pixels side by side (every fourth column of the art in a row of its own), and each place's sums kept in a
/// lane of its own. The very sums of going over the places one at a time: the same numbers added in the same order.
/// For processors with AVX2 (any since 2015); the others go one place at a time.
struct Eight<'a> {
    look: &'a Look,
    /// The art's pixels (BGRA as one number), every fourth column from the first, the second, the third and the
    /// fourth, each `wide` to a row.
    columns: [Vec<u32>; 4],
    wide: usize,
    /// For every third point: which of the four, and where in it the point is for the first place of all.
    at: Vec<(u8, u32)>,
}

impl<'a> Eight<'a> {
    #[cfg(not(target_arch = "x86_64"))]
    fn new(_: &'a Look, _: &Sheet, _: (i32, i32), _: i32) -> Option<Eight<'a>> {
        None
    }

    #[cfg(target_arch = "x86_64")]
    fn new(look: &'a Look, sheet: &Sheet, (cx, cy): (i32, i32), reach: i32) -> Option<Eight<'a>> {
        if !eight_at_once() {
            return None;
        }
        // as `Look::patch`: past the art's edges there is nothing
        let half = look.half + 1 + reach;
        let side = (2 * half + 1) as usize;
        let (x0, y0) = (cx - half, cy - half);
        // (eight places are read at once to the end of a row of places, up to seven past the last)
        let wide = side.div_ceil(4) + 8;
        let mut columns = [(); 4].map(|_| vec![0u32; wide * side]);
        let (from, to) = (x0.max(0), (x0 + side as i32).min(sheet.w as i32));
        if from < to {
            let first = (from - x0) as usize;
            for y in y0.max(0)..(y0 + side as i32).min(sheet.h as i32) {
                let row = (y - y0) as usize * wide;
                let (a, b) = (y as usize * sheet.w + from as usize, y as usize * sheet.w + to as usize);
                // each of the four in turn: every fourth pixel of the art's row, side by side
                for (k, column) in columns.iter_mut().enumerate() {
                    // (the first pixel of the row that goes into this one)
                    let skip = (k + 4 - first % 4) % 4;
                    let into = &mut column[row + (first + skip) / 4..];
                    match &sheet.art {
                        Art::Parts(p) => into.iter_mut().zip(p[a * 4..b * 4].chunks_exact(4).skip(skip).step_by(4)).for_each(|(o, p)| *o = u32::from_le_bytes([p[0], p[1], p[2], p[3]])),
                        Art::Whole(m) => into.iter_mut().zip(m.data[a * 3..b * 3].chunks_exact(3).skip(skip).step_by(4)).for_each(|(o, p)| *o = u32::from_le_bytes([p[0], p[1], p[2], 255])),
                    }
                }
            }
        }
        let n = reach / 4;
        let at: Vec<(u8, u32)> = look.points.iter().step_by(3).map(|p| {
            let (col, row) = ((p.x + half - 4 * n) as usize, (p.y + half - 4 * n) as usize);
            ((col % 4) as u8, (row * wide + col / 4) as u32)
        }).collect();
        // every read stays inside: the last place's row, eight places from the last whole group
        let places = (2 * n + 1) as usize;
        let furthest = at.iter().map(|a| a.1 as usize).max().unwrap_or(0) + 4 * (places - 1) * wide + (places.div_ceil(8) - 1) * 8 + 8;
        (furthest <= wide * side).then_some(Eight { look, columns, wide, at })
    }

    /// `Look::roughly_both` for the eight places from the `group`th eight of the `row`th row of places.
    fn roughly_both(&self, row: usize, group: usize) -> [(f32, f32); 8] {
        #[cfg(target_arch = "x86_64")]
        // (made only where the processor has AVX2, and every read is inside the columns: `new`)
        return unsafe { self.eight(4 * row * self.wide + 8 * group) };
        #[cfg(not(target_arch = "x86_64"))]
        unreachable!()
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    unsafe fn eight(&self, shift: usize) -> [(f32, f32); 8] {
        use std::arch::x86_64::*;
        let byte = _mm256_set1_epi32(255);
        let (seen, most) = (_mm256_set1_epi32(200), _mm256_set1_ps(3.0 * MOST * MOST));
        let nothing = [_mm256_set1_ps(3.0 * (NOTHING * NOTHING)), _mm256_set1_ps(3.0 * (NOTHING_SEEN * NOTHING_SEEN))];
        let mut sum = _mm256_setzero_ps();
        let mut sums = [_mm256_setzero_ps(); PARTS];
        let mut counts = [0.0f32; PARTS];
        for ((&(which, at), v), &part) in self.at.iter().zip(self.look.points.iter().step_by(3)).zip(self.look.slice.iter().step_by(3)) {
            // SAFETY: inside the columns (`new`)
            let px = unsafe { _mm256_loadu_si256(self.columns[which as usize].as_ptr().add(at as usize + shift).cast()) };
            let there = _mm256_castsi256_ps(_mm256_cmpgt_epi32(seen, _mm256_srli_epi32(px, 24)));
            let on = if v.not_art {
                most
            } else {
                let d0 = _mm256_sub_ps(_mm256_cvtepi32_ps(_mm256_and_si256(px, byte)), _mm256_set1_ps(v.art[0]));
                let d1 = _mm256_sub_ps(_mm256_cvtepi32_ps(_mm256_and_si256(_mm256_srli_epi32(px, 8), byte)), _mm256_set1_ps(v.art[1]));
                let d2 = _mm256_sub_ps(_mm256_cvtepi32_ps(_mm256_and_si256(_mm256_srli_epi32(px, 16), byte)), _mm256_set1_ps(v.art[2]));
                let squares = _mm256_add_ps(_mm256_add_ps(_mm256_mul_ps(d0, d0), _mm256_mul_ps(d1, d1)), _mm256_mul_ps(d2, d2));
                let part = _mm256_set1_ps(v.part);
                _mm256_min_ps(_mm256_mul_ps(_mm256_mul_ps(squares, part), part), most)
            };
            let one = _mm256_blendv_ps(on, nothing[usize::from(v.not_art)], there);
            sum = _mm256_add_ps(sum, one);
            sums[part as usize] = _mm256_add_ps(sums[part as usize], one);
            counts[part as usize] += 1.0;
        }
        let lanes = |v: __m256| -> [f32; 8] {
            let mut out = [0.0f32; 8];
            // SAFETY: eight numbers into room for eight
            unsafe { _mm256_storeu_ps(out.as_mut_ptr(), v) };
            out
        };
        let (sum, sums) = (lanes(sum), sums.map(lanes));
        let points = self.look.points.len().max(1) as f32;
        std::array::from_fn(|k| (sum[k] / points, (0..PARTS).map(|s| sums[s][k].min(3.0 * CAPPED * CAPPED * counts[s])).sum::<f32>() * 3.0 / points))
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
/// sure of a place (Found::sure), or two of them a little way apart agree (Found::again). (On the island a place pinned
/// look after look stays pinned on less than pins one anew: `follows_keeping`.)
#[derive(Default)]
pub struct Pins {
    /// Looks since the place was last checked against others close by, and what that said.
    looks: u8,
    alone: bool,
    /// Looks running at which the place followed was pinned.
    run: u8,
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

/// A limit as it was chosen. (While one is being chosen, measure.rs tries others through the environment variable
/// `_name`: in tests only.)
#[inline]
pub fn limit(_name: &str, chosen: f64) -> f64 {
    #[cfg(test)]
    if let Some(tried) = std::env::var(_name).ok().and_then(|v| v.parse().ok()) {
        return tried;
    }
    chosen
}

/// A place this many pixels from where the player was expected is checked against others close by at once.
const HOP: f64 = 3.0;
/// A place counts as pinned look after look from this many looks running (Pins::follows_keeping).
const SOLID: f64 = 5.0;
/// Searches are this far apart (seconds): each costs as much as many looks.
const SEARCH_EVERY: f64 = 0.25;

impl Pins {
    /// A place just set from outside (a door gone in by, the arrow on the full map): about right, to be found exactly.
    pub fn seeded(&mut self) {
        *self = Pins { sought: true, ..Pins::default() };
    }

    /// Followed on from where it was expected: `fit` from Look::expected. True when it is pinned.
    pub fn follows(&mut self, look: &Look, art: &Sheet, fit: &Fit, expected: P2, t: f64) -> bool {
        self.follows_keeping(look, art, fit, expected, t, 1.0)
    }

    /// ...where a place that has been pinned for SOLID looks running stays pinned while the ground holds it by `keeps`
    /// times what it must (Fit::holds_by): the player is a step on from a place told apart look after look, and less
    /// tells this one. Any other place is pinned only when held in full, as ever: one just pinned again after a moment
    /// unseen can be a look-alike a few steps off that holds for a look, and kept on less it slid away with the player
    /// (measure.rs `island`, set 9, a ride over shallow water: 4 m off).
    pub fn follows_keeping(&mut self, look: &Look, art: &Sheet, fit: &Fit, expected: P2, t: f64, keeps: f64) -> bool {
        let hop = (fit.at.0 - expected.0).hypot(fit.at.1 - expected.1) > HOP;
        self.looks = self.looks.saturating_add(1);
        let solid = self.loose.is_none() && self.alone && f64::from(self.run) >= limit("TUNE_SOLID", SOLID);
        let holds = if solid { keeps.min(1.0) } else { 1.0 };
        let pinned = fit.followed() && fit.holds_by(holds) && {
            if hop || self.looks >= 4 || !self.alone {
                (self.alone, self.looks) = (look.alone(art, fit), 0);
            }
            self.alone
        };
        if pinned {
            self.loose = None;
            self.run = self.run.saturating_add(1);
        } else {
            (self.alone, self.run) = (false, 0);
            // nothing here looks like the map at all: another level, or the minimap is under something
            if t - *self.loose.get_or_insert(t) > UNTOLD || !fit.followed() {
                self.sought = true;
            }
        }
        pinned
    }

    /// The place was pinned at the look before by being followed: where the player is expected is a step from it
    /// (Look::expected_on). Not so just after a search found it, or after a look that did not pin it.
    pub fn following(&self) -> bool {
        self.loose.is_none() && self.alone && self.run >= 1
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

    /// A made-up picture: rooms of every kind of pixel on an empty sheet (counted, half there, barely there), some
    /// reaching the picture's edges, rows with nothing that counts in between.
    fn rooms_on_a_sheet(w: usize, h: usize, mut seed: u64) -> Mat {
        let mut next = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 33) as usize) % n.max(1)
        };
        let mut art = Mat::new(w, h, 4);
        for _ in 0..7 {
            let (x0, y0) = (next(w), next(h));
            let (x1, y1) = ((x0 + 3 + next(w / 3)).min(w), (y0 + 3 + next(h / 3)).min(h));
            for y in y0..y1 {
                for x in x0..x1 {
                    let alpha = [255, 254, 255, 200, 128, 127, 90, 1, 0][next(9)];
                    art.data[(y * w + x) * 4..][..4].copy_from_slice(&[next(256) as u8, next(256) as u8, next(256) as u8, alpha]);
                }
            }
        }
        // the corners too: the last pixels of a row are part of none of a sheet's columns
        for (x, y) in [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)] {
            art.data[(y * w + x) * 4..][..4].copy_from_slice(&[10, 200, 90, 255]);
        }
        art
    }

    #[test]
    fn a_sheet_made_by_the_rows_art_alone_is_the_sheet_made_by_whole_rows() {
        for (k, (w, h)) in [(400, 300), (331, 257), (64, 64), (5, 7), (2, 2), (2048, 257), (203, 1792)].into_iter().enumerate() {
            for seed in 0..4 {
                let art = rooms_on_a_sheet(w, h, (k * 10 + seed) as u64);
                assert!(Sheet::sanctum(&art).parts() == Sheet::sanctum_plain(&art).parts(), "{w} x {h}, picture {seed}");
            }
        }
        // nothing on it at all, everything on it, and nothing that counts
        for alpha in [0u8, 255, 127] {
            let mut art = Mat::new(120, 90, 4);
            art.data.chunks_exact_mut(4).enumerate().for_each(|(i, p)| p.copy_from_slice(&[(i % 251) as u8, (i % 13 * 19) as u8, (i % 7 * 36) as u8, alpha]));
            assert!(Sheet::sanctum(&art).parts() == Sheet::sanctum_plain(&art).parts(), "alpha {alpha}");
        }
    }

    /// By hand, with the maps (`ALOGS_SANCTUM_ASSETS`, as for measure.rs; `ALOGS_SANCTUM_GAME_MAPS` for a build from
    /// the game beside them): every floor's sheet is the same made either way, and how long each way takes.
    #[test]
    #[ignore]
    fn every_floors_sheet_is_the_same_made_either_way() {
        let Ok(assets) = std::env::var("ALOGS_SANCTUM_ASSETS") else { return };
        for root in std::iter::once(assets).chain(std::env::var("ALOGS_SANCTUM_GAME_MAPS").ok()) {
            let (mut floors, mut fast, mut plain) = (0, 0.0, 0.0);
            let mut all: Vec<std::path::PathBuf> = std::fs::read_dir(std::path::Path::new(&root).join("maps")).unwrap().flatten().map(|e| e.path()).collect();
            all.sort();
            for path in all.iter().filter(|p| p.extension().is_some_and(|x| x == "png") && !p.to_string_lossy().contains("3005")) {
                let art = crate::vision::imread(path).unwrap();
                if art.c != 4 {
                    continue;
                }
                let t = std::time::Instant::now();
                let a = Sheet::sanctum(&art);
                fast += t.elapsed().as_secs_f64();
                let t = std::time::Instant::now();
                let b = Sheet::sanctum_plain(&art);
                plain += t.elapsed().as_secs_f64();
                assert!(a.parts() == b.parts(), "{}", path.display());
                floors += 1;
            }
            println!("{floors} floors of {root}: every sheet the same; {:.1} ms a floor by the rows' art alone, {:.1} ms by whole rows", fast * 1000.0 / floors as f64, plain * 1000.0 / floors as f64);
            assert!(floors > 80);
        }
    }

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
                assert!(same(&plain, &look.best_around_slowly(&sheet, near, reach, 5, false)), "plainly, near {near:?}");
                assert!(same(&plain, &look.best_around(&sheet, near, reach, 5)), "plainly alone, near {near:?}");
                assert!(same(&sliced, &look.best_around_slowly(&sheet, near, reach, 5, true)), "in slices, near {near:?}");
            }
        }
        // (the rooms are at 24..96 x 30..90 and 150..198 x 108..156 of the sheet)
        assert!(sheet.bare(104, 0, 140, 20) && sheet.bare(-50, -50, -1, 400) && sheet.bare(0, 200, 120, 400));
        assert!(!sheet.bare(90, 80, 104, 95) && !sheet.bare(0, 0, 240, 180) && !sheet.bare(197, 155, 300, 300));
    }

    #[test]
    fn a_whole_level_searched_chooses_what_going_over_every_place_to_the_end_chooses() {
        // made-up Sanctums of rooms built alike, the minimap as the game draws it, something lying over a part of
        // some: the dozen places chosen each way, and how well each fits, to the last bit
        let same = |a: &[Fit], b: &[Fit]| a.len() == b.len() && !a.is_empty() && a.iter().zip(b).all(|(x, y)| x.at == y.at && x.off == y.off && x.held == y.held && x.over == y.over);
        let mut compared = 0;
        for seed in 1..=3u32 {
            let art = rooms(seed);
            let sheet = Sheet::sanctum(&art);
            let (middle, reach) = sheet.middle();
            for (k, at) in [(150.0, 160.0), (455.0, 470.0), (760.0, 150.0), (300.0, 600.0)].into_iter().enumerate() {
                let ui = [1.0, 4.0 / 3.0, 2.0][(k + seed as usize) % 3];
                let mut mm = minimap(&art, at, ui, 30.0 + 80.0 * k as f64);
                if k % 2 == 1 {
                    // a panel over a third of it
                    let (w, h) = (mm.w, mm.h);
                    for y in h / 5..h / 2 {
                        mm.data[(y * w + w / 6) * 3..(y * w + w * 5 / 6) * 3].fill(18);
                    }
                }
                let look = Look::new(&mm, ui, 1.0, Some(30.0 + 80.0 * k as f64));
                for (near, reach, most) in [(middle, reach, AROUND), ((at.0 * SANCTUM + 20.0, at.1 * SANCTUM - 30.0), 140, 5)] {
                    let (plain, sliced) = look.best_both(&sheet, near, reach, most);
                    assert!(same(&plain, &look.best_around_slowly(&sheet, near, reach, most, false)), "plainly, Sanctum {seed}, place {k}, reach {reach}");
                    assert!(same(&sliced, &look.best_around_slowly(&sheet, near, reach, most, true)), "in slices, Sanctum {seed}, place {k}, reach {reach}");
                    assert!(same(&look.best_around(&sheet, near, reach, most), &plain), "plainly alone, Sanctum {seed}, place {k}, reach {reach}");
                    // (and one place at a time, as a processor without AVX2 goes)
                    let patch = &look.patch(&sheet, ((near.0 - 0.5).round() as i32, (near.1 - 0.5).round() as i32), reach);
                    if let Some(eight) = Eight::new(&look, &sheet, ((near.0 - 0.5).round() as i32, (near.1 - 0.5).round() as i32), reach) {
                        let n = reach / 4;
                        for (row, group) in [(0usize, 0usize), (n as usize, n as usize / 8), (2 * n as usize, (2 * n as usize + 1).div_ceil(8) - 1), (n as usize / 3, 1)] {
                            let all = eight.roughly_both(row, group);
                            for (k, got) in all.iter().enumerate().take((2 * n as usize + 1) - group * 8) {
                                let (x, y) = ((group as i32 * 8 + k as i32 - n) * 4, (row as i32 - n) * 4);
                                assert_eq!(*got, look.roughly_both(patch, x, y), "eight at once, Sanctum {seed}, place {k} of group {group}, row {row}, reach {reach}");
                                compared += 1;
                            }
                        }
                    }
                }
            }
        }
        // (on a processor without AVX2 there is nothing to hold against: the places go one at a time)
        assert!(compared > 0 || !cfg!(target_arch = "x86_64") || !std::arch::is_x86_feature_detected!("avx2"));
    }

    #[test]
    fn eight_places_at_once_come_to_what_each_comes_to_alone() {
        // the numbers themselves, and what following and looking for a rival close by make of them: to the last bit
        if !eight_at_once() {
            return;
        }
        let bits = |f: &Fit| [f.at.0, f.at.1, f.off, f.held, f.over, f.share].map(f64::to_bits);
        for seed in 1..=2u32 {
            let art = rooms(seed);
            let sheet = Sheet::sanctum(&art);
            for (k, at) in [(150.0, 160.0), (455.0, 470.0), (760.0, 150.0), (300.0, 600.0), (20.0, 880.0)].into_iter().enumerate() {
                let ui = [1.0, 4.0 / 3.0, 2.0][(k + seed as usize) % 3];
                let mut mm = minimap(&art, at, ui, 300.0 - 70.0 * k as f64);
                if k % 2 == 0 {
                    let (w, h) = (mm.w, mm.h);
                    for y in h / 2..h * 4 / 5 {
                        mm.data[(y * w + w / 3) * 3..(y * w + w * 9 / 10) * 3].fill(240);
                    }
                }
                let look = Look::new(&mm, ui, 1.0, Some(300.0 - 70.0 * k as f64));
                let near = (at.0 * SANCTUM + 3.3, at.1 * SANCTUM - 2.6);
                let patch = &look.patch(&sheet, ((near.0 - 0.5).round() as i32, (near.1 - 0.5).round() as i32), 30);
                assert!(patch.shifts(&[(-30, -30), (30, 30)]).is_some(), "the places are inside the patch");
                let places: Vec<(i32, i32)> = (0..37).map(|i| ((i * 7) % 61 - 30, (i * 13) % 61 - 30)).collect();
                for some in [&places[..], &places[..3], &places[5..16]] {
                    let alone: Vec<_> = some.iter().map(|&(x, y)| look.off_and_share(patch, x, y)).collect();
                    assert_eq!(look.offs(patch, some), alone, "closely, Sanctum {seed}, place {k}");
                    for nth in [3, 6] {
                        let alone: Vec<_> = some.iter().map(|&(x, y)| look.roughly(patch, x, y, nth)).collect();
                        assert_eq!(look.roughlies(patch, some, nth), alone, "roughly, Sanctum {seed}, place {k}");
                    }
                }
                // (a place that would reach past the patch goes alone, and is not read past its end)
                assert!(patch.shifts(&[(0, 0), (0, 4000)]).is_none());
                for (reach, hold, on) in [(5, 0.0, false), (9, HOLD, false), (17, HOLD, false), (24, HOLD, false), (9, HOLD, true), (24, HOLD, true)] {
                    assert_eq!(bits(&look.near(&sheet, near, reach, hold, on)), bits(&look.near_slowly(&sheet, near, reach, hold, on)), "followed, Sanctum {seed}, place {k}, reach {reach}, on {on}");
                }
            }
        }
    }

    /// `camera` as it was: every spot of every ring read at every look.
    fn camera_slowly(minimap: &Mat, near: Option<f64>) -> Option<f64> {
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
                    let step = (0..3).map(|c| n[c] - o[c]).sum::<f32>() / 3.0;
                    sum += if step < 8.0 { MOST } else { e.min(MOST) };
                }
            }
            sum / (RINGS.len() * 2) as f32
        };
        const SEEN: f32 = 17.0;
        let least = |ways: &mut dyn Iterator<Item = i64>| ways.map(|a| (a, off(a as f64))).min_by(|a, b| a.1.total_cmp(&b.1)).filter(|b| b.1 <= SEEN);
        let rough = near.and_then(|n| least(&mut (-8..=8).map(|d| n.round() as i64 + d * 3))).or_else(|| {
            (0..120).map(|a| (a * 3, off((a * 3) as f64))).min_by(|a, b| a.1.total_cmp(&b.1)).filter(|b| b.1 <= SEEN + 10.0)
        })?;
        let best = least(&mut (rough.0 - 3..=rough.0 + 3))?;
        let (mut sum, mut by) = (0.0, 0.0);
        for d in -8i64..=8 {
            let w = f64::from((best.1 + 12.0 - off((best.0 + d) as f64)).max(0.0));
            (sum, by) = (sum + w * d as f64, by + w);
        }
        Some((best.0 as f64 + sum / by).rem_euclid(360.0))
    }

    /// A look's points as they were worked out: every pixel of the picture gone over for what is drawn on it, and
    /// each point's place and direction worked out anew.
    fn points_slowly(m: &Mat, ui: f64, zoom: f64, cone: Option<f64>, every: i32, scale: f64) -> Vec<Point> {
        const CELL: usize = 4;
        let tone = Tone::default();
        let (art, gap) = (zoom * ui * scale, 2.0);
        let (gw, gh) = (m.w.div_ceil(CELL), m.h.div_ceil(CELL));
        let mut marked = vec![false; gw * gh];
        for (y, row) in m.data.chunks_exact(m.w * 3).enumerate() {
            for (x, p) in row.chunks_exact(3).enumerate() {
                if drawn_on(p) {
                    marked[y / CELL * gw + x / CELL] = true;
                }
            }
        }
        let wide = (3.0 * ui / CELL as f64).ceil() as i32;
        let near = |x: f64, y: f64| {
            let (x, y) = (x as i32 / CELL as i32, y as i32 / CELL as i32);
            (y - wide..=y + wide).any(|y| (x - wide..=x + wide).any(|x| x >= 0 && y >= 0 && (x as usize) < gw && (y as usize) < gh && marked[y as usize * gw + x as usize]))
        };
        let (cx, cy) = (m.w as f64 / 2.0, m.h as f64 / 2.0);
        let r = cx.min(cy);
        let n = (r * OUT / art) as i32 / every;
        let mut out = vec![];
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
    }

    /// `rival_under` as it was: each of the few best downhill by itself, one place at a time.
    fn rival_slowly(look: &Look, art: &Sheet, at: P2, under: Option<f32>) -> f64 {
        let (nth, kept) = if under.is_some() { (6, 12) } else { (3, 8) };
        let (cx, cy) = ((at.0 - 0.5).round() as i32, (at.1 - 0.5).round() as i32);
        let patch = &look.patch(art, (cx, cy), RIVAL);
        let mut rough: Vec<(f32, i32, i32)> = (-RIVAL..=RIVAL).step_by(3).flat_map(|y| (-RIVAL..=RIVAL).step_by(3).map(move |x| (x, y)))
            .filter(|(x, y)| (49..=RIVAL * RIVAL).contains(&(x * x + y * y))).map(|(x, y)| (look.roughly(patch, x, y, nth), x, y)).collect();
        rough.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut least = f32::MAX;
        for &(_, x, y) in rough.iter().take(kept) {
            let mut best = (look.off(patch, x, y), x, y);
            let far = under.is_some_and(|u| best.0.sqrt() > u * 1.5);
            for _ in 0..if far { 0 } else { 4 } {
                let (b, bx, by) = best;
                for (dx, dy) in [(0, -1), (-1, 0), (1, 0), (0, 1)] {
                    let (x, y) = (bx + dx, by + dy);
                    if x * x + y * y >= 49 && x.abs() <= RIVAL && y.abs() <= RIVAL {
                        let s = look.off(patch, x, y);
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

    #[test]
    fn a_look_the_camera_and_a_rival_are_what_they_were() {
        let same = |a: &[Point], b: &[Point]| a.len() == b.len() && a.iter().zip(b).all(|(p, q)| (p.x, p.y, p.not_art) == (q.x, q.y, q.not_art) && p.part.to_bits() == q.part.to_bits() && p.art.map(f32::to_bits) == q.art.map(f32::to_bits));
        let (mut cones, mut rivals) = (0, 0);
        for seed in 1..=2u32 {
            let art = rooms(seed);
            let sheet = Sheet::sanctum(&art);
            for (k, at) in [(150.0, 160.0), (455.0, 470.0), (760.0, 150.0), (300.0, 600.0), (600.0, 310.0), (20.0, 880.0)].into_iter().enumerate() {
                let ui = [1.0, 4.0 / 3.0, 2.0, 0.75][(k + seed as usize) % 4];
                let way = (47.0 + 61.0 * k as f64) % 360.0;
                let mut mm = minimap(&art, at, ui, way);
                if k % 3 == 0 {
                    // marks drawn on it, one at the very edge of the ring compared
                    let (w, h) = (mm.w, mm.h);
                    for (x, y) in [(w / 2 + w * 35 / 100, h / 2), (w / 4, h / 3), (w / 2, h / 2 - h * 36 / 100), (3, 3)] {
                        for y in y.saturating_sub(4)..(y + 4).min(h) {
                            mm.data[(y * w + x.saturating_sub(4)) * 3..(y * w + (x + 4).min(w)) * 3].fill(255);
                        }
                    }
                }
                // the camera's way, looked for everywhere and near where it was (and where it was not)
                for near in [None, Some(way), Some(way + 9.0), Some(way - 20.0), Some(way + 150.0)] {
                    let got = camera(&mm, near);
                    assert_eq!(got.map(f64::to_bits), camera_slowly(&mm, near).map(f64::to_bits), "the camera, Sanctum {seed}, place {k}, near {near:?}");
                    cones += usize::from(got.is_some());
                }
                // the points
                for cone in [None, Some(way), Some(way + 0.3)] {
                    let look = Look::whole(&mm, ui, 1.0, cone);
                    assert!(same(&look.points, &points_slowly(&mm, ui, 1.0, cone, EVERY, 1.0)), "the points, Sanctum {seed}, place {k}, cone {cone:?}");
                    assert!(same(&look.quarter, &points_slowly(&mm, ui, 1.0, cone, 1, QUARTER as f64)), "the points of the small copy, Sanctum {seed}, place {k}");
                    assert_eq!(look.slice, look.points.iter().map(slice_of).collect::<Vec<u8>>(), "the slices, Sanctum {seed}, place {k}");
                    // a rival close by: how far off it is, and whether one is under what is asked
                    let fit = look.around(&sheet, (at.0 * SANCTUM, at.1 * SANCTUM), 5);
                    assert_eq!(look.rival(&sheet, fit.at).to_bits(), rival_slowly(&look, &sheet, fit.at, None).to_bits(), "a rival, Sanctum {seed}, place {k}");
                    for under in [fit.off * FOUND.1, fit.off * 1.5, fit.off * 2.5, 6.0, 11.0] {
                        assert_eq!(look.rival_under(&sheet, fit.at, Some(under as f32)) >= under, rival_slowly(&look, &sheet, fit.at, Some(under as f32)) >= under, "a rival under {under}, Sanctum {seed}, place {k}");
                        rivals += 1;
                    }
                }
            }
        }
        assert!(cones >= 20 && rivals > 0, "{cones} cones seen");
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

    /// The island's minimap of an art that is BGR all over, as `minimap` draws a Sanctum's.
    fn island_minimap(art: &Mat, at: P2, ui: f64, cone: f64) -> Mat {
        let side = (210.0 * ui) as usize;
        let half = side as f64 / 2.0;
        let mut m = Mat::new(side, side, 3);
        for (i, out) in m.data.chunks_exact_mut(3).enumerate() {
            let (dx, dy) = ((i % side) as f64 + 0.5 - half, (i / side) as f64 + 0.5 - half);
            let (x, y) = (at.0 + dx / (ISLAND * ui), at.1 + dy / (ISLAND * ui));
            let p = &art.data[(y as usize * art.w + x as usize) * 3..][..3];
            let white = cone_white(dx.hypot(dy) / half, turned(dx.atan2(-dy).to_degrees(), cone)) as f32;
            for (c, o) in out.iter_mut().enumerate() {
                *o = ((f32::from(p[c]) * 0.7 + Tone::default().veil[c]) * (1.0 - white) + 255.0 * white).round() as u8;
            }
        }
        m
    }

    #[test]
    fn the_closer_look_sees_a_look_alike_wherever_it_lies() {
        // ground in patches of 16 px, each of its own shade: a place like no other. And the same ground laid again
        // every 11 px each way: the same map 11 px on.
        let ground = |again: usize| {
            let mut art = Mat::new(600, 600, 3);
            for y in 0..600 {
                for x in 0..600 {
                    let (px, py) = if again > 0 { (x % again / 3, y % again / 3) } else { (x / 16, y / 16) };
                    let shade = (((px as u32 * 7919) ^ (py as u32 * 104_729)).wrapping_mul(2_654_435_761) >> 25) as u8;
                    art.data[(y * 600 + x) * 3..][..3].copy_from_slice(&[90 + shade, 100 + shade / 2, 120 + shade]);
                }
            }
            art
        };
        let at = (300.0, 300.0);
        for (again, alike) in [(0, false), (11, true)] {
            let art = ground(again);
            let mm = island_minimap(&art, at, 1.0, 20.0);
            let look = Look::new(&mm, 1.0, ISLAND, camera(&mm, None));
            let sheet = Sheet::whole(Arc::new(art));
            let fit = look.around(&sheet, at, 4);
            assert!((fit.at.0 - at.0).hypot(fit.at.1 - at.1) < 1.5 && fit.followed(), "{again}: {fit:?}");
            let (coarse, close) = (look.rival(&sheet, fit.at), look.rival_closely(&sheet, fit.at, RIVAL));
            // never less seen than by the look every third pixel
            assert!(close <= coarse + 0.01, "{again}: every third {coarse}, every one {close}");
            assert_eq!(!look.alone_closely(&sheet, fit.at, fit.off, RIVAL), alike, "{again}: {fit:?}, the best other place {close}");
        }
    }

    #[test]
    fn a_pinned_place_stays_pinned_on_less_than_pins_one_anew() {
        let art = rooms(1);
        let sheet = Sheet::sanctum(&art);
        let at = (452.0, 389.0);
        let mm = minimap(&art, at, 1.0, 20.0);
        let look = Look::new(&mm, 1.0, 1.0, camera(&mm, None));
        let near = (at.0 * SANCTUM + 2.0, at.1 * SANCTUM - 1.0);
        let fit = look.expected(&sheet, near, 12);
        // the same place with the ground holding it by this many times what it must (as over shallow water)
        let held = |times: f64| Fit { held: times * (HOLDS.0 + HOLDS.1 * (fit.off - 2.0).max(0.0)), ..fit };
        let island = 0.5;
        // never pinned: three quarters does not pin it
        let mut pins = Pins::default();
        assert!(!pins.follows_keeping(&look, &sheet, &held(0.75), near, 0.0, island));
        // pinned in full for a moment (SOLID looks running), it stays pinned on three quarters, look after look...
        let mut pins = Pins::default();
        let mut t = 0.0;
        let mut at = |pins: &mut Pins, fit: &Fit| { t += 1.0 / 15.0; pins.follows_keeping(&look, &sheet, fit, near, t, island) };
        assert!((0..SOLID as usize).all(|_| at(&mut pins, &fit)));
        assert!(at(&mut pins, &held(0.75)) && at(&mut pins, &held(0.55)) && at(&mut pins, &held(0.75)));
        // ...not on less than it keeps by; and once let go, held in full for a moment again first
        assert!(!at(&mut pins, &held(0.45)));
        assert!(!at(&mut pins, &held(0.75)) && !pins.sought);
        assert!(at(&mut pins, &held(1.0)));
        assert!(!at(&mut pins, &held(0.75)));
        assert!((0..SOLID as usize).all(|_| at(&mut pins, &fit)) && at(&mut pins, &held(0.75)));
        // pinned in full for a look or two only, it is let go as ever: a place just found again may be a look-alike
        let mut pins = Pins::default();
        assert!(at(&mut pins, &fit) && at(&mut pins, &fit) && !at(&mut pins, &held(0.75)));
        // the same found by a search, however sure
        let (middle, reach) = sheet.middle();
        let found = look.search_around(&sheet, middle, reach).unwrap();
        let mut pins = Pins::default();
        assert!(pins.found(&found, found.sure(), 0, 0.0, 60.0));
        assert!(at(&mut pins, &fit) && !at(&mut pins, &held(0.75)));
        // in a Sanctum (keeps by 1) a place is let go as ever
        let mut pins = Pins::default();
        assert!(pins.follows(&look, &sheet, &fit, near, 0.0));
        assert!(!pins.follows(&look, &sheet, &held(0.75), near, 0.07));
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
