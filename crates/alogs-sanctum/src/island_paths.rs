//! Where on the island the player is, by the minimap's paths alone.
//!
//! The island minimap is see-through: bright leaves or sky behind it, and the pale view cone, move its colours by more
//! than the paths stand out, so the colour match (vision.rs IslandTracker) scored 0.23 to 0.38 on pictures that clearly
//! show where they are, and its best spot was a look-alike 470 px away (a report of 19 Dec 2026, by the orange door
//! gone in by). Both pictures are compared by their fine detail instead (each minus its blurred self, as
//! engine/portal_path.rs does for the doors): on that report's 17 pictures the right spot scored 0.36 to 0.71 and the
//! next best anywhere 0.15 to 0.37, never more than 0.6 of it.

use crate::cv::{self, Interp, Mat, MatF};
use crate::cv2::{self, Kernel, Masked};
use crate::vision::P2;

/// The whole island is searched at half the art's size, then the best spot is refined at full size.
const COARSE: f64 = 0.5;
/// Minimap px (1080p) per island-art px.
const MINIMAP_SCALE: f64 = 1.2;
/// Detail past this many grey levels is scenery behind the minimap, not a path.
const CLIP: f32 = 12.0;
/// A spot counts when it scores at least this, and the next best spot 60+ px away at most this share of it.
pub const MIN_SCORE: f64 = 0.34;
pub const MAX_SECOND: f64 = 0.72;

#[derive(Clone, Copy, Debug)]
pub struct Found {
    /// In island-art px.
    pub at: P2,
    pub score: f64,
    pub second: f64,
}

impl Found {
    /// One spot stands out: the paths alone say where this is.
    pub fn clear(&self) -> bool {
        self.score >= MIN_SCORE && self.second <= self.score * MAX_SECOND
    }
}

/// The island's art at COARSE size as detail, ready to be searched (in tenths of a grey level, to fit a byte).
pub struct IslandPaths {
    w: usize,
    h: usize,
    coarse: Vec<i8>,
}

fn detail(gray: &MatF, blur: usize) -> MatF {
    let b = cv2::blur(&cv2::blur(gray, blur), blur);
    MatF { data: gray.data.iter().zip(&b.data).map(|(g, b)| (g - b).clamp(-CLIP, CLIP)).collect(), ..b }
}

fn gray(m: &Mat) -> MatF {
    cv::bgr2gray(m).to_f32(1.0)
}

/// The minimap at `work` times the art's size, as detail, with what may be compared: inside the disc, off the player's
/// marker, off icons and off the white of the view cone.
fn ready(minimap: &Mat, ui: f64, work: f64, blur: usize) -> Masked {
    let k = work / MINIMAP_SCALE / ui;
    let sm = cv::resize(minimap, 0, 0, k, k, Interp::Area);
    let hsv = cv::bgr2hsv(&sm);
    let px = |v: f64| ((v * work) as usize).max(3) | 1;
    let icons = cv2::dilate(&cv::in_range(&hsv, &[0, 121, 91], &[180, 255, 255]), &Kernel::rect(px(9.0), px(9.0)));
    let white = cv2::dilate(&cv::in_range(&hsv, &[0, 0, 201], &[180, 44, 255]), &Kernel::rect(px(7.0), px(7.0)));
    let (cx, cy, r) = (sm.w as f64 / 2.0, sm.h as f64 / 2.0, sm.w.min(sm.h) as f64 * 0.40);
    let mut mask = Mat::new(sm.w, sm.h, 1);
    for i in 0..mask.data.len() {
        let d = ((i % sm.w) as f64 + 0.5 - cx).hypot((i / sm.w) as f64 + 0.5 - cy);
        mask.data[i] = if d < r && d > 12.0 * work && icons.data[i] == 0 && white.data[i] == 0 { 255 } else { 0 };
    }
    Masked::from_f32(&detail(&gray(&sm), blur), &mask)
}

impl IslandPaths {
    /// `art`: the island's map art (BGR).
    pub fn new(art: &Mat) -> IslandPaths {
        let small = cv::resize(art, 0, 0, COARSE, COARSE, Interp::Area);
        let d = detail(&gray(&small), 5);
        IslandPaths { w: d.w, h: d.h, coarse: d.data.iter().map(|v| (v * 10.0).round() as i8).collect() }
    }

    /// The best spot on the whole island for this minimap (`ui`: its px per 1080p px), clear or not. `art`: as in new.
    pub fn find(&self, minimap: &Mat, ui: f64, art: &Mat) -> Option<Found> {
        let m = ready(minimap, ui, COARSE, 5);
        let mut res = m.run(&[self.coarse.iter().map(|&v| f64::from(v) / 10.0).collect()], self.w, self.h);
        if res.data.is_empty() {
            return None;
        }
        cv2::clean_scores(&mut res);
        let (_, top, _, loc) = res.min_max_loc();
        cv2::circle_f(&mut res, loc.0 as i64, loc.1 as i64, (60.0 * COARSE) as i64, -1.0);
        let second = f64::from(res.min_max_loc().1);
        let rough = ((loc.0 as f64 + m.w as f64 / 2.0) / COARSE, (loc.1 as f64 + m.h as f64 / 2.0) / COARSE);
        let fine = ready(minimap, ui, 1.0, 9);
        // 8 px of room to either side, and the blur's border around that
        const PAD: usize = 9;
        let (w, h) = (fine.w + 16 + 2 * PAD, fine.h + 16 + 2 * PAD);
        let (x, y) = (rough.0 - w as f64 / 2.0, rough.1 - h as f64 / 2.0);
        let at = if x >= 0.0 && y >= 0.0 && x as usize + w <= art.w && y as usize + h <= art.h {
            let (x, y) = (x as usize, y as usize);
            let part = detail(&gray(&art.roi(x, y, w, h)), 9);
            let mut r2 = fine.run(&[part.data.iter().map(|&v| f64::from(v)).collect()], w, h);
            cv2::clean_scores(&mut r2);
            let (_, _, _, l) = r2.min_max_loc();
            (x as f64 + l.0 as f64 + fine.w as f64 / 2.0, y as f64 + l.1 as f64 + fine.h as f64 / 2.0)
        } else {
            rough
        };
        Some(Found { at, score: f64::from(top), second })
    }
}
