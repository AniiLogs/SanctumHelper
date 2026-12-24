//! How often the player's place and the layout are right, measured by hand: minimaps drawn as the game draws them
//! (exact.rs; checked against real ones, 20 Dec 2026) along made-up walks through every layout and over the island, read
//! by the colours and by the shapes alone as before 1.0.18. Needs Sanctum Helper's Assets:
//!
//! `ALOGS_SANCTUM_ASSETS=<...>/app/SanctumHelper/Assets cargo test --release -p alogs-sanctum --lib measure -- --ignored --nocapture`
//!
//! `MEASURE=sanctum|found|portals|island|guess` for one of them, `MEASURE_WALKS`, `MEASURE_PLACES`, `MEASURE_SECONDS`, `MEASURE_THREADS`;
//! `MEASURE_LAYOUTS=31,33` for some Sanctums only (`sanctum`, `found`),
//! `MEASURE_SET` for other walks and places (limits are chosen on sets 0 to 2 and checked on 9), `MEASURE_HARD=1`,
//! `MEASURE_SHAPES=1` for the shapes alone beside the colours, `MEASURE_TELL` for one layout look by look.

use crate::cv::Mat;
use crate::engine::guess::{self, Evidence, Guess};
use crate::exact;
use crate::layout_db::{Layout, LayoutDb};
use crate::vision::{CLOCK, IslandTracker, MapArt, MapArtCache, MinimapTracker, P2};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

fn number(k: &str, usual: usize) -> usize {
    std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(usual)
}

/// A number that may be below nothing.
fn signed(k: &str, usual: i64) -> i64 {
    std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(usual)
}

/// `MEASURE_SET`: other walks and places altogether. Limits are chosen on sets 0 to 2 and checked on set 9.
fn set() -> usize {
    number("MEASURE_SET", 0) * 1_000_003
}

/// `MEASURE_AS_1019=1`: what is drawn counted as 1.0.19 drew it.
fn as_1019() -> bool {
    number("MEASURE_AS_1019", 0) > 0
}

/// `MEASURE_HARD=1`: three times the marks, and a quarter of the minimap under something drawn over it.
fn hard() -> bool {
    number("MEASURE_HARD", 0) > 0
}

/// `MEASURE_LAYOUTS=31,33,72`: only these Sanctums are walked (`sanctum`, `found`): the ones a game update changed.
fn chosen(l: &Layout) -> bool {
    std::env::var("MEASURE_LAYOUTS").map_or(true, |v| v.split(',').any(|n| n.trim().parse() == Ok(l.number)))
}

/// The same every time for the same number.
struct Rnd(u64);

impl Rnd {
    fn new(n: usize) -> Rnd {
        let mut r = Rnd(((n + set()) as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x5555);
        (0..4).for_each(|_| { r.f(); });
        r
    }

    /// 0 to 1.
    fn f(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Soft noise lying still on (x, y): -1 to 1.
fn noise(x: f64, y: f64, k: i64) -> f64 {
    let at = |x: i64, y: i64| {
        let v = (x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663) ^ (k + 1).wrapping_mul(83_492_791)) as u64;
        let v = (v ^ (v >> 29)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        (((v ^ (v >> 32)).wrapping_mul(0x94D0_49BB_1331_11EB) >> 44) as f64) / 524_287.5 - 1.0
    };
    let (x0, y0, fx, fy) = (x.floor() as i64, y.floor() as i64, x - x.floor(), y - y.floor());
    (at(x0, y0) * (1.0 - fx) + at(x0 + 1, y0) * fx) * (1.0 - fy) + (at(x0, y0 + 1) * (1.0 - fx) + at(x0 + 1, y0 + 1) * fx) * fy
}

struct How {
    zoom: f64,
    ui: f64,
    cone: f64,
    /// Coloured marks lying on the map (doors, keys, chests): where, and their colour.
    icons: Vec<(P2, [f64; 3])>,
    /// The scene behind: its brightness, and a number of its own that changes as the camera turns.
    behind: (f64, i64),
    /// Something lying over a slice of the minimap (a panel, fog): the way to its middle, in degrees.
    cover: Option<f64>,
}

/// `MEASURE_WORLD=<a folder of maps, as Assets is one>`: the walks are made on that folder's pictures and the minimaps
/// drawn from them, while the trackers compare with ALOGS_SANCTUM_ASSETS' own. The game draws from its own art whatever
/// maps the helper has: this is the maps that came with the helper (256 colours) against the game's (build.rs).
fn world(art: Arc<MapArt>) -> Arc<MapArt> {
    static KEPT: Mutex<Option<std::collections::HashMap<std::path::PathBuf, Arc<MapArt>>>> = Mutex::new(None);
    let Ok(root) = std::env::var("MEASURE_WORLD") else { return art };
    let path = std::path::Path::new(&root).join("maps").join(art.path().file_name().unwrap());
    let mut kept = KEPT.lock().unwrap();
    kept.get_or_insert_with(Default::default).entry(path.clone()).or_insert_with(|| Arc::new(MapArt::load_with(&path, art.pad(), true).expect("MEASURE_WORLD lacks a picture"))).clone()
}

/// The minimap the game would draw at a place of the art.
fn drawn(art: &MapArt, at: P2, h: &How) -> Mat {
    let bgr = art.bgr();
    let side = (210.0 * h.ui).round() as usize;
    let half = side as f64 / 2.0;
    let by = h.zoom * h.ui;
    let mut mm = Mat::new(side, side, 3);
    // how far real pictures are off the art by themselves: by 2 at 4K, by 4 in small ones (MEASURE_GRAIN)
    let grain = number("MEASURE_GRAIN", 8) as f64;
    // the game drawing it a little otherwise than exact.rs takes it to: the veil brighter or darker by hundredths of
    // a level (MEASURE_VEIL), the art's share in thousandths (MEASURE_GAIN, 700), the minimap larger or smaller in
    // thousandths (MEASURE_SIZE, 1000). A limit must not give wrong places when it does. (Left alone, the picture is
    // the same to the last bit as it ever was.)
    let (veil, more) = (signed("MEASURE_VEIL", 0) as f64 / 100.0, number("MEASURE_GAIN", 700) as f64 / 1000.0 - 0.70);
    let by = match number("MEASURE_SIZE", 1000) { 1000 => by, size => by * size as f64 / 1000.0 };
    // the art shrunk: the mean of four spots in what a pixel covers
    let spots: &[(f64, f64)] = if by < 1.0 { &[(-0.25, -0.25), (0.25, -0.25), (-0.25, 0.25), (0.25, 0.25)] } else { &[(0.0, 0.0)] };
    for (i, out) in mm.data.chunks_exact_mut(3).enumerate() {
        let (dx, dy) = ((i % side) as f64 + 0.5 - half, (i / side) as f64 + 0.5 - half);
        let d = dx.hypot(dy) / half;
        let (mut c, mut a) = ([0.0; 3], 0.0);
        for (ox, oy) in spots {
            let (x, y) = (at.0 + (dx + ox) / by - 0.5, at.1 + (dy + oy) / by - 0.5);
            let (x0, y0) = (x.floor(), y.floor());
            for (x1, y1, w) in [(x0, y0, (x0 + 1.0 - x) * (y0 + 1.0 - y)), (x0 + 1.0, y0, (x - x0) * (y0 + 1.0 - y)), (x0, y0 + 1.0, (x0 + 1.0 - x) * (y - y0)), (x0 + 1.0, y0 + 1.0, (x - x0) * (y - y0))] {
                if x1 >= 0.0 && y1 >= 0.0 && (x1 as usize) < bgr.w && (y1 as usize) < bgr.h {
                    let j = y1 as usize * bgr.w + x1 as usize;
                    let alpha = f64::from(art.alpha.data[j]) / 255.0 * w / spots.len() as f64;
                    a += alpha;
                    (0..3).for_each(|k| c[k] += f64::from(bgr.data[j * 3 + k]) * alpha);
                }
            }
        }
        let edge = ((0.93 - d) / 0.19).clamp(0.0, 1.0);
        let white = exact::cone_white(d, (dx.atan2(-dy).to_degrees() - h.cone + 540.0).rem_euclid(360.0) - 180.0);
        let (gx, gy) = (at.0 + dx / by, at.1 + dy / by);
        let icon = h.icons.iter().find(|(p, _)| (p.0 - gx).hypot(p.1 - gy) * by < 13.0 * h.ui);
        let covered = d > 0.2 && h.cover.is_some_and(|c| ((dx.atan2(-dy).to_degrees() - c + 540.0).rem_euclid(360.0) - 180.0).abs() < 45.0);
        for (k, o) in out.iter_mut().enumerate() {
            let scene = h.behind.0 * (1.0 + 0.5 * noise(dx / 40.0 / h.ui, dy / 40.0 / h.ui, h.behind.1 + k as i64)) + 20.0 * noise(dx / 7.0 / h.ui, dy / 7.0 / h.ui, h.behind.1 + 9);
            let map = if a > 0.001 { 0.70 * (c[k] / a + grain * noise(gx * h.zoom / 1.5, gy * h.zoom / 1.5, k as i64)) + more * (c[k] / a) + [54.5, 50.5, 50.5][k] + veil } else { 0.0 };
            let v = map * a * edge + scene * (1.0 - a * edge);
            let v = icon.map_or(v, |i| i.1[k]);
            let v = if covered { [118.0, 104.0, 96.0][k] + 6.0 * noise(dx / 9.0 / h.ui, dy / 9.0 / h.ui, 77) } else { v };
            let v = v * (1.0 - white) + 255.0 * white;
            *o = if d < 0.11 { [60, 220, 250][k] } else { v.round().clamp(0.0, 255.0) as u8 };
        }
    }
    mm
}

const CELL: usize = 4;

/// A walk over a floor from `start`, `step` art px a time: to places far off, one after another, the shortest ways.
fn walk(floor: &Mat, start: P2, steps: usize, step: f64, r: &mut Rnd) -> Vec<P2> {
    let (gw, gh) = (floor.w / CELL, floor.h / CELL);
    // two cells off the walls, as a player is
    let free = |x: usize, y: usize| (y.saturating_sub(1)..=(y + 1).min(gh - 1)).all(|y| (x.saturating_sub(1)..=(x + 1).min(gw - 1)).all(|x| floor.data[(y * CELL + CELL / 2) * floor.w + x * CELL + CELL / 2] != 0));
    let open: Vec<bool> = (0..gw * gh).map(|i| free(i % gw, i / gw)).collect();
    let near = |p: P2| (0..gw * gh).filter(|i| open[*i]).min_by_key(|i| (i % gw).abs_diff(p.0 as usize / CELL).pow(2) + (i / gw).abs_diff(p.1 as usize / CELL).pow(2));
    let Some(mut cur) = near(start) else { return vec![] };
    let mut line: Vec<P2> = vec![];
    while (line.len() as f64) * CELL as f64 * 0.8 < steps as f64 * step + 40.0 {
        let (mut from, mut dist, mut queue) = (vec![usize::MAX; gw * gh], vec![u32::MAX; gw * gh], std::collections::VecDeque::from([cur]));
        dist[cur] = 0;
        while let Some(i) = queue.pop_front() {
            let (x, y) = (i % gw, i / gw);
            for (dx, dy) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)] {
                let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                if nx < 0 || ny < 0 || nx as usize >= gw || ny as usize >= gh {
                    continue;
                }
                let j = ny as usize * gw + nx as usize;
                if open[j] && dist[j] == u32::MAX {
                    (dist[j], from[j]) = (dist[i] + 1, i);
                    queue.push_back(j);
                }
            }
        }
        // (a small level has nowhere far off: then as far as it goes)
        let reach = (0..gw * gh).filter(|&i| dist[i] != u32::MAX).map(|i| dist[i]).max().unwrap_or(0);
        let far: Vec<usize> = (0..gw * gh).filter(|&i| dist[i] != u32::MAX && (40.min(reach / 2).max(1)..260).contains(&dist[i])).collect();
        if far.is_empty() {
            break;
        }
        let to = far[(r.f() * far.len() as f64) as usize];
        let mut way = vec![];
        let mut i = to;
        while i != usize::MAX && i != cur {
            way.push(((i % gw * CELL + CELL / 2) as f64, (i / gw * CELL + CELL / 2) as f64));
            i = from[i];
        }
        line.extend(way.into_iter().rev());
        cur = to;
    }
    // corners rounded, then even steps along it
    let smooth: Vec<P2> = (0..line.len()).map(|i| {
        let part = &line[i.saturating_sub(4)..(i + 5).min(line.len())];
        (part.iter().map(|p| p.0).sum::<f64>() / part.len() as f64, part.iter().map(|p| p.1).sum::<f64>() / part.len() as f64)
    }).collect();
    let Some(&first) = smooth.first() else { return vec![] };
    let (mut out, mut at, mut i) = (vec![first], first, 1);
    while out.len() < steps && i < smooth.len() {
        let d = (smooth[i].0 - at.0).hypot(smooth[i].1 - at.1);
        if d < step {
            // not far enough yet: the next bend
            i += 1;
            continue;
        }
        at = (at.0 + (smooth[i].0 - at.0) * step / d, at.1 + (smooth[i].1 - at.1) * step / d);
        out.push(at);
    }
    out
}

fn marks(floor: &[P2], r: &mut Rnd) -> Vec<(P2, [f64; 3])> {
    let colours = [[230.0, 180.0, 60.0], [40.0, 140.0, 240.0], [235.0, 235.0, 235.0], [150.0, 220.0, 120.0]];
    (0..if floor.is_empty() { 0 } else if hard() { 30 } else { 10 }).map(|_| {
        let p = floor[(r.f() * floor.len() as f64) as usize % floor.len().max(1)];
        ((p.0 + (r.f() - 0.5) * 160.0, p.1 + (r.f() - 0.5) * 160.0), colours[(r.f() * 4.0) as usize])
    }).collect()
}

#[derive(Default)]
struct Tally {
    offs: Vec<f64>,
    shakes: Vec<f64>,
    looks: usize,
    unread: usize,
    ms: f64,
    last: Option<P2>,
}

impl Tally {
    /// One look: what was said and the truth, in art px, `metre` of them a metre.
    fn add(&mut self, said: Option<P2>, at: P2, metre: f64, ms: f64) {
        self.looks += 1;
        self.ms += ms;
        let Some(p) = said else {
            (self.unread, self.last) = (self.unread + 1, None);
            return;
        };
        let off = ((p.0 - at.0) / metre, (p.1 - at.1) / metre);
        self.offs.push(off.0.hypot(off.1));
        if let Some(l) = self.last {
            self.shakes.push((off.0 - l.0).hypot(off.1 - l.1));
        }
        self.last = Some(off);
    }

    fn join(&mut self, o: Tally) {
        self.offs.extend(o.offs);
        self.shakes.extend(o.shakes);
        (self.looks, self.unread, self.ms) = (self.looks + o.looks, self.unread + o.unread, self.ms + o.ms);
    }

    fn tell(&mut self, name: &str) {
        let at = |v: &mut Vec<f64>, p: f64| { v.sort_by(f64::total_cmp); if v.is_empty() { f64::NAN } else { v[((v.len() - 1) as f64 * p) as usize] } };
        let share = |n: usize| 100.0 * n as f64 / self.looks.max(1) as f64;
        println!("  {name:<22} {} looks: off by {:.2} m usually, {:.2} m for 1 of 100; more than 3 m off {:.2}%; not read {:.2}%; shakes {:.3} m usually, {:.2} m for 1 of 100; {:.2} ms", self.looks,
            at(&mut self.offs, 0.5), at(&mut self.offs, 0.99), share(self.offs.iter().filter(|o| **o > 3.0).count()), share(self.unread), at(&mut self.shakes, 0.5), at(&mut self.shakes, 0.99), self.ms / self.looks.max(1) as f64);
    }
}

fn each<T: Send>(count: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let (next, all) = (AtomicUsize::new(0), Mutex::new(vec![]));
    std::thread::scope(|s| (0..number("MEASURE_THREADS", 8)).for_each(|_| { s.spawn(|| loop {
        let n = next.fetch_add(1, Ordering::Relaxed);
        if n >= count {
            break;
        }
        let t = f(n);
        all.lock().unwrap().push((n, t));
    }); }));
    let mut all = all.into_inner().unwrap();
    all.sort_by_key(|a| a.0);
    all.into_iter().map(|a| a.1).collect()
}

#[test]
#[ignore]
fn measure() {
    let Ok(dir) = std::env::var("ALOGS_SANCTUM_ASSETS") else {
        eprintln!("ALOGS_SANCTUM_ASSETS not set: nothing to measure");
        return;
    };
    let db = Arc::new(LayoutDb::load(std::path::Path::new(&dir)).unwrap());
    let arts = Arc::new(MapArtCache::new(db.clone()));
    let one = std::env::var("MEASURE").unwrap_or_default();
    let wants = |w: &str| one.is_empty() || one == w;
    if wants("sanctum") {
        sanctums(&db, &arts);
    }
    if wants("portals") {
        portals(&db, &arts);
    }
    if one == "margins" {
        margins(&db, &arts);
    }
    if wants("found") {
        found(&db, &arts);
    }
    if wants("island") {
        island(&db, &arts);
    }
    if wants("guess") {
        guesses(&db, &arts);
    }
    if one == "rounds" {
        rounds(&db, &arts);
    }
    if one == "known" {
        known(&db, &arts);
    }
}

/// The cone held north while the player runs through every Sanctum and rides over the island: how far off it is read,
/// by its edges (exact.rs) and by its white pixels as before 1.0.18, and how it shakes once smoothed.
#[test]
#[ignore]
fn cones() {
    use crate::engine::heading::AngleFilter;
    let Ok(dir) = std::env::var("ALOGS_SANCTUM_ASSETS") else { return };
    let db = Arc::new(LayoutDb::load(std::path::Path::new(&dir)).unwrap());
    let arts = Arc::new(MapArtCache::new(db.clone()));
    let way = |a: f64, b: f64| (a - b + 540.0).rem_euclid(360.0) - 180.0;
    let layouts: Vec<Layout> = db.candidates(None).into_iter().chain(db.island()).cloned().collect();
    let island = db.island().map(|l| l.number);
    let all = each(layouts.len(), |n| {
        let (l, mut r) = (&layouts[n], Rnd::new(n + 9000));
        let on_island = Some(l.number) == island;
        let art = world(arts.get(l, 0).unwrap());
        let (path, zoom) = if on_island {
            let (mut p, mut d) = ((3072.0, 2048.0), 40.0f64);
            ((0..3000).map(|_| { d += (r.f() - 0.5) * 10.0; p = (p.0 + d.to_radians().sin() * 1.2, p.1 - d.to_radians().cos() * 1.2); p }).collect(), exact::ISLAND)
        } else {
            let start = l.orange().map_or((1024.0, 1024.0), |d| (d.img[0], d.img[1]));
            (walk(&art.floor_binary(), start, 450, 36.7 / 30.0, &mut r), exact::SANCTUM)
        };
        let icons = marks(&path, &mut r);
        let (ui, bright, t0) = ([1.0, 4.0 / 3.0, 2.0][n % 3], 30.0 + 120.0 * r.f(), Instant::now());
        let mut near = None;
        let mut filters = [AngleFilter::default(), AngleFilter::default()];
        let mut last = [None::<f64>; 2];
        // off as read, steps once smoothed, not read: the edges, the white
        let mut out: [(Vec<f64>, Vec<f64>, usize); 2] = Default::default();
        for (k, &p) in path.iter().enumerate() {
            let now = t0 + std::time::Duration::from_millis(33 * k as u64);
            let mm = drawn(&art, p, &How { zoom, ui, cone: 0.0, icons: icons.clone(), behind: (bright, n as i64), cover: None });
            near = exact::camera(&mm, near);
            let old = crate::vision::from_view_cone(&mm, ui);
            for (i, read) in [near, old.0.filter(|_| old.1 >= 0.2)].into_iter().enumerate() {
                let Some(a) = read else { out[i].2 += 1; continue };
                out[i].0.push(way(a, 0.0).abs());
                let s = if last[i].is_some() { filters[i].next(a, now) } else { filters[i].reset(a, now) };
                if let Some(b) = last[i] { out[i].1.push(way(s, b).abs()); }
                last[i] = Some(s);
            }
        }
        (on_island, out)
    });
    for (where_, isl) in [("the Sanctums", false), ("the island", true)] {
        for (i, name) in ["by its edges", "by its white"].iter().enumerate() {
            let mine: Vec<_> = all.iter().filter(|a| a.0 == isl).map(|a| &a.1[i]).collect();
            let sorted = |f: &dyn Fn(&(Vec<f64>, Vec<f64>, usize)) -> Vec<f64>| { let mut v: Vec<f64> = mine.iter().flat_map(|m| f(m)).collect(); v.sort_by(f64::total_cmp); v };
            let (off, step) = (sorted(&|m| m.0.clone()), sorted(&|m| m.1.clone()));
            let at = |v: &[f64], p: f64| if v.is_empty() { f64::NAN } else { v[((v.len() - 1) as f64 * p) as usize] };
            println!("  {where_}, {name}: {} looks, not read {}; off {:.2} usually, {:.2} for 1 of 20, {:.2} at most; a step of {:.2} usually, {:.2} for 1 of 20", off.len() + mine.iter().map(|m| m.2).sum::<usize>(), mine.iter().map(|m| m.2).sum::<usize>(),
                at(&off, 0.5), at(&off, 0.95), at(&off, 1.0), at(&step, 0.5), at(&step, 0.95));
        }
    }
}

/// What the parts cost, one after another on one thread.
#[test]
#[ignore]
fn cost() {
    let Ok(dir) = std::env::var("ALOGS_SANCTUM_ASSETS") else { return };
    let db = Arc::new(LayoutDb::load(std::path::Path::new(&dir)).unwrap());
    let arts = Arc::new(MapArtCache::new(db.clone()));
    let layouts: Vec<Layout> = db.candidates(Some("Chaos")).into_iter().cloned().collect();
    let time = |what: &str, n: usize, f: &mut dyn FnMut(usize)| {
        let t = Instant::now();
        (0..n).for_each(&mut *f);
        println!("  {what}: {:.2} ms", t.elapsed().as_secs_f64() * 1000.0 / n as f64);
    };
    time("a map's art read", layouts.len(), &mut |i| { arts.get(&layouts[i], 0).unwrap().bgr(); });
    let mut sheets = vec![];
    time("a map's colours read", layouts.len(), &mut |i| sheets.push(arts.sheet(&layouts[i], 0).unwrap()));
    let door = layouts[0].orange().map(|d| (d.img[0], d.img[1])).unwrap();
    let mm = drawn(&arts.get(&layouts[0], 0).unwrap(), door, &How { zoom: exact::SANCTUM, ui: 2.0, cone: 50.0, icons: vec![], behind: (80.0, 1), cover: None });
    time("the camera", 100, &mut |_| { std::hint::black_box(exact::camera(&mm, Some(49.0))); });
    time("the colours", 100, &mut |_| { std::hint::black_box(exact::Look::new(&mm, 2.0, 1.0, Some(50.0))); });
    let look = exact::Look::new(&mm, 2.0, 1.0, Some(50.0));
    let at = (door.0 * 0.6, door.1 * 0.6);
    time("a place near by", 100, &mut |_| { std::hint::black_box(look.expected(&sheets[0], at, 10)); });
    time("places 78 px around", 100, &mut |_| { std::hint::black_box(look.places_around(&sheets[0], at, 78)); });
    // what a look does before the place: the HUD corner at 4K (570 x 1300) copied, and shrunk to 1080p's size for
    // the run timer and the Esc button
    let corner = Mat::new(570, 1300, 3);
    time("the corner copied", 200, &mut |_| { std::hint::black_box(corner.clone()); });
    time("the corner shrunk", 200, &mut |_| { std::hint::black_box(crate::cv::resize(&corner, 0, 0, 0.5, 0.5, crate::cv::Interp::Area)); });
    time("the run timer's spot of it shrunk (all a look reads while the timer shows)", 200, &mut |_| { std::hint::black_box(crate::engine::run::Small::of(&corner, 2.0).part((15, 340, 140, 310))); });
    time("the minimap cut out of it", 200, &mut |_| { std::hint::black_box(corner.roi(100, 60, 420, 420)); });
}

/// By hand: how long the island's tracker takes to say where the player is at the first look, with its art still to
/// be read (as it was at the start of each run and after each Sanctum until 1.0.23), and with its art made ready
/// ahead (as the engine does while the island loads, track.rs `prepare_island`). At the places a player arrives at:
/// the Egg Boat's landings and the Sanctums' entrances. 4K.
#[test]
#[ignore]
fn island_first_look() {
    let Ok(dir) = std::env::var("ALOGS_SANCTUM_ASSETS") else { return };
    let db = Arc::new(LayoutDb::load(std::path::Path::new(&dir)).unwrap());
    let isl = db.island().unwrap().clone();
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;
    // the minimaps drawn from art read apart: the trackers' own is not read yet
    let pictures: Vec<(P2, Mat)> = {
        let world = MapArtCache::new(db.clone()).get(&isl, 0).unwrap();
        isl.markers.iter().filter(|m| m.kind == "boat" || m.kind.starts_with("entrance")).map(|m| (m.img[0], m.img[1])).enumerate()
            .map(|(k, p)| (p, drawn(&world, p, &How { zoom: exact::ISLAND, ui: 2.0, cone: 40.0 + 30.0 * k as f64, icons: vec![], behind: (150.0, k as i64), cover: None }))).collect()
    };
    let middle = |mut v: Vec<f64>| { v.sort_by(|a, b| a.partial_cmp(b).unwrap()); (v[0], v[v.len() / 2], v[v.len() - 1]) };
    for ready in [false, true] {
        let (mut first, mut ahead, mut right) = (vec![], vec![], 0);
        for (at, mm) in &pictures {
            let arts = Arc::new(MapArtCache::new(db.clone()));
            let mut t = crate::vision::IslandTracker::new(arts.clone());
            CLOCK.set(Some(1000.0));
            if ready {
                let begun = Instant::now();
                let art = arts.get(&isl, 0).unwrap();
                t.take_ready(Arc::new(exact::Small::new(&art.bgr())));
                ahead.push(ms(begun));
            }
            let begun = Instant::now();
            let said = t.locate(mm, &isl, 2.0, true);
            first.push(ms(begun));
            right += usize::from(said.is_some_and(|s| (s.0 - at.0).hypot(s.1 - at.1) < 12.0));
        }
        let (least, mid, most) = middle(first);
        let made = if ready { let (a, b, c) = middle(ahead); format!("; made ready ahead in {a:.0} / {b:.0} / {c:.0} ms") } else { String::new() };
        println!("the island's first look, {}: {least:.0} / {mid:.0} / {most:.0} ms (least, middle, most of {}), the place right in {right}{made}", if ready { "its art made ready ahead" } else { "its art still to be read" }, pictures.len());
    }
}

/// The ways players take on the island: from each landing of the Egg Boat to the Sanctum entrances near it and back,
/// as the places in players' own logs lie (46 reports, 1,000 visits, versions up to 1.0.17: a visit lasts 21 s and goes
/// 84 m in the middle; nine places in ten are within 82 m of a landing, an entrance or a named place, 99 in 100 within
/// 198 m; 3 in 100 have little but water around them, 80 m off the nearest landing in the middle: those the ways here
/// leave out, `island`'s walks have plenty). Each way: where the player is at each look (15 a second), at `pace` art
/// pixels a look, with a stop on the way and a little wandering to the side.
fn ways(isl: &Layout, n: usize, pace: f64) -> Vec<P2> {
    let spots = |kind: &str| -> Vec<P2> { isl.markers.iter().filter(|m| m.kind.starts_with(kind)).map(|m| (m.img[0], m.img[1])).collect() };
    let (boats, doors) = (spots("boat"), spots("entrance"));
    let mut r = Rnd::new(n + 77_000);
    let from = boats[n % boats.len()];
    // one of the three entrances nearest that landing; every other way the other way round
    let mut near = doors.clone();
    near.sort_by(|a, b| (a.0 - from.0).hypot(a.1 - from.1).total_cmp(&(b.0 - from.0).hypot(b.1 - from.1)));
    let to = near[(n / boats.len()) % 3.min(near.len())];
    let (from, to) = if (n / (boats.len() * 3)) % 2 == 0 { (from, to) } else { (to, from) };
    let far = (to.0 - from.0).hypot(to.1 - from.1).max(1.0);
    let (ux, uy) = ((to.0 - from.0) / far, (to.1 - from.1) / far);
    let stop_at = far * (0.2 + 0.6 * r.f());
    let (mut gone, mut side, mut drift, mut out) = (0.0, 0.0, 0.0f64, vec![]);
    let mut stopped = 0;
    while gone < far && out.len() < 15 * 120 {
        if gone >= stop_at && stopped < 30 {
            // a second and more standing: looking around, the map held
            stopped += 1;
        } else {
            gone += pace;
            drift = (drift + (r.f() - 0.5) * 0.25).clamp(-0.6, 0.6);
            side = (side + drift * pace).clamp(-40.0, 40.0);
        }
        // (the wandering to the side goes back to nothing at both ends: the way ends at the door)
        let ease = (gone.min(far - gone) / 60.0).clamp(0.0, 1.0);
        out.push((from.0 + ux * gone - uy * side * ease, from.1 + uy * gone + ux * side * ease));
    }
    out
}

/// Where the player is at each look of walk `n`: as `island` walks (anywhere at all, the open sea too), or with
/// `MEASURE_WAYS=1` along the ways players take (`ways`), or along the ways of a file (`MEASURE_ROUTES=<json>`: a list
/// of ways, each a list of [seconds, x, y]; places in between in a straight line; a way is cut at two minutes. A file
/// made from players' logs stays on the PC it was made on: their logs are private).
fn island_walk(isl: &Layout, routes: Option<&Vec<Vec<[f64; 3]>>>, n: usize, seconds: usize) -> Vec<P2> {
    if let Some(all) = routes {
        let way = &all[n / 2 % all.len()];
        let mut out = vec![];
        for pair in way.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let looks = (((b[0] - a[0]) * 15.0).round() as usize).clamp(1, 15 * 20);
            (0..looks).for_each(|i| { let f = i as f64 / looks as f64; out.push((a[1] + (b[1] - a[1]) * f, a[2] + (b[2] - a[2]) * f)); });
        }
        out.truncate(15 * 120);
        return out;
    }
    let speed = [24.0, 60.0][n % 2] / 15.0;
    if number("MEASURE_WAYS", 0) > 0 {
        return ways(isl, n / 2, speed);
    }
    let spots: Vec<P2> = isl.markers.iter().map(|m| (m.img[0], m.img[1])).collect();
    let mut r = Rnd::new(n + 5000);
    let mut p = spots[(r.f() * spots.len() as f64) as usize];
    let mut way = r.f() * 360.0;
    (0..seconds * 15).map(|_| {
        way += (r.f() - 0.5) * 16.0;
        if p.0 < 300.0 || p.1 < 300.0 || p.0 > 5844.0 || p.1 > 3796.0 {
            way = (3072.0 - p.0).atan2(p.1 - 2048.0).to_degrees();
        }
        let (s, c) = way.to_radians().sin_cos();
        p = (p.0 + s * speed, p.1 - c * speed);
        p
    }).collect()
}

/// A look of `island_looks`: riding or running, how far off the place told was (metres), with none told how far off
/// the one carried on meanwhile, what the minimap gave to go by where the player really was (the art's fit there, and
/// whether it stood alone), and how the tracker stood before the look (f followed, s sought, l lost).
struct Seen {
    pace: usize,
    told: Option<f64>,
    carried: Option<f64>,
    there: Option<(exact::Fit, bool)>,
    stood: char,
}

impl Seen {
    /// Why no place could be told, or that one could.
    fn why(&self) -> &'static str {
        match self.there {
            None => "nothing to go by (no view cone, too little of the map)",
            Some((f, alone)) if f.followed() && f.holds() && alone => "could be told",
            Some((f, _)) if !f.followed() => "the art does not fit (covered)",
            Some((f, _)) if !f.holds() => "plain: the art looks the same a step away",
            Some(_) => "another place close by looks the same",
        }
    }
}

/// By hand: the island's looks sorted by what became of them. Told (and of those, wrong: over 3 m off), carried on
/// (the tracker's own guess for a moment, never a place told; of those, over 3 m off), nothing; then the looks not told
/// by what the minimap gave to go by where the player really was, and what share of all looks was told or could be.
/// Which walks: `island_walk` (`MEASURE_SET`, `MEASURE_WALKS`, `MEASURE_SECONDS`, `MEASURE_HARD`, `MEASURE_WAYS`,
/// `MEASURE_ROUTES`); `MEASURE_WORLD` draws them from the game's art; `MEASURE_VEIL`, `MEASURE_GAIN`, `MEASURE_SIZE`
/// and `MEASURE_GRAIN` draw them a little otherwise than exact.rs takes the game to.
/// `MEASURE_OUT=<a file>`: every look written out as well, one line a look.
/// A line: walk, look, pace (0 running, 1 riding), ui, x, y, said (1/0), metres off, how the tracker stood before the
/// look (f followed, s sought, l lost), what it said of it (the words before its numbers), off, next, held, how far its
/// best place was from the truth in metres, how far the nearest landing, entrance or named place is in metres, how
/// much the art's grey varies in what the minimap compares (its spread in grey levels), marks in view, covered, and
/// with no place said, how far off the place is that the tracker carries on meanwhile (-1: it carries none). Then what
/// the minimap gives to go by where the player really is (the art fitted within 4 px of the truth): 1 when that place
/// would count (it fits, holds and stands alone), how far off the art is there, how it holds, alone or not, and how far
/// that fit is from the truth in metres.
#[test]
#[ignore]
fn island_looks() {
    let Ok(dir) = std::env::var("ALOGS_SANCTUM_ASSETS") else { return };
    let out = std::env::var("MEASURE_OUT").ok();
    let db = Arc::new(LayoutDb::load(std::path::Path::new(&dir)).unwrap());
    let arts = Arc::new(MapArtCache::new(db.clone()));
    let isl = db.island().unwrap().clone();
    let art = world(arts.get(&isl, 0).unwrap());
    let seen = art.bgr();
    // (the tracker's own art: what a place is told by)
    let own = exact::Sheet::whole(arts.get(&isl, 0).unwrap().bgr());
    let routes: Option<Vec<Vec<[f64; 3]>>> = std::env::var("MEASURE_ROUTES").ok().map(|f| serde_json::from_str(&std::fs::read_to_string(f).unwrap()).unwrap());
    let walks = routes.as_ref().map_or(number("MEASURE_WALKS", 1) * 24, |r| r.len().min(number("MEASURE_WALKS", usize::MAX)));
    let seconds = number("MEASURE_SECONDS", 30);
    let spots: Vec<P2> = isl.markers.iter().map(|m| (m.img[0], m.img[1])).collect();
    // what the minimap compares reaches this far around the player, in the art's pixels (exact.rs OUT of a disc 105 px
    // across at 1080p, drawn at 1.2)
    let reach = 0.72 * 105.0 / exact::ISLAND;
    let spread = |p: P2| -> f64 {
        let (mut n, mut sum, mut squares) = (0.0, 0.0, 0.0);
        let r = reach as i64;
        for dy in (-r..=r).step_by(2) {
            for dx in (-r..=r).step_by(2) {
                let (x, y) = (p.0 as i64 + dx, p.1 as i64 + dy);
                if dx * dx + dy * dy > r * r || x < 0 || y < 0 || x >= seen.w as i64 || y >= seen.h as i64 {
                    continue;
                }
                let at = (y as usize * seen.w + x as usize) * 3;
                let grey = 0.114 * f64::from(seen.data[at]) + 0.587 * f64::from(seen.data[at + 1]) + 0.299 * f64::from(seen.data[at + 2]);
                (n, sum, squares) = (n + 1.0, sum + grey, squares + grey * grey);
            }
        }
        if n < 1.0 { 0.0 } else { (squares / n - (sum / n).powi(2)).max(0.0).sqrt() }
    };
    let number_after = |text: &str, word: &str| -> f64 { text.split_once(word).and_then(|(_, rest)| rest.trim_start().split([' ', ',', ')', '(']).next()?.parse().ok()).unwrap_or(-1.0) };
    let lines = each(walks * 2, |n| {
        let path = island_walk(&isl, routes.as_ref(), n, seconds);
        let mut r = Rnd::new(n + 5000);
        let ui = [1.0, 4.0 / 3.0, 2.0][n / 2 % 3];
        let icons: Vec<_> = spots.iter().map(|s| (*s, [230.0, 180.0, 60.0])).collect();
        let mut turn = r.f() * 360.0;
        let cover = hard().then(|| r.f() * 360.0);
        let mut t = IslandTracker::new(arts.clone());
        let (mut out, mut looks) = (String::new(), vec![]);
        // (a file's ways are walked once each: the second of each pair is left out)
        for (k, p) in path.iter().copied().enumerate().filter(|_| routes.is_none() || n % 2 == 0) {
            turn += (r.f() - 0.5) * 24.0;
            CLOCK.set(Some(1000.0 + k as f64 / 15.0));
            let mm = drawn(&art, p, &How { zoom: exact::ISLAND, ui, cone: turn.rem_euclid(360.0), icons: icons.clone(), behind: (150.0, n as i64 * 100 + k as i64 / 5), cover });
            if k == 0 {
                t.seed(p);
            }
            // what the minimap gives to go by where the player really is: the art's fit there, how it holds, alone or not
            let there = exact::camera(&mm, None).map(|c| exact::Look::new(&mm, ui, exact::ISLAND, Some(c))).filter(|l| l.useful()).map(|l| { let f = l.around(&own, p, 4); (f, l.alone(&own, &f)) });
            let stood = if !t.tracking() { 'l' } else if t.last_info.contains("(next") || t.last_info.is_empty() { 's' } else { 'f' };
            let said = t.locate(&mm, &isl, ui, !t.tracking() && k % 18 == 0);
            let info = t.last_info.clone();
            let words = info.split(['(']).next().unwrap_or("").trim().trim_end_matches(|c: char| c.is_ascii_digit() || c == '.' || c == ' ').to_string();
            let at = info.rsplit_once("at (").and_then(|(_, rest)| { let (x, y) = rest.trim_end_matches([')', ' ']).split_once(',')?; Some((x.trim().parse::<f64>().ok()?, y.trim().trim_end_matches(')').parse::<f64>().ok()?)) });
            // (no place said: where the tracker carries the player on to meanwhile, if it does, and how far off that is)
            let carried = if said.is_none() { t.carried().map_or(-1.0, |c| (c.0 - p.0).hypot(c.1 - p.1) / 3.98) } else { -1.0 };
            looks.push(Seen { pace: n % 2, told: said.map(|a| (a.0 - p.0).hypot(a.1 - p.1) / 3.98), carried: (carried >= 0.0).then_some(carried), there, stood });
            let nearest = spots.iter().map(|s| (s.0 - p.0).hypot(s.1 - p.1)).fold(f64::MAX, f64::min) / 3.98;
            let marks = spots.iter().filter(|s| (s.0 - p.0).hypot(s.1 - p.1) < reach + 13.0 / exact::ISLAND).count();
            out.push_str(&format!(
                "{n},{k},{},{ui:.2},{:.0},{:.0},{},{:.2},{stood},{},{:.2},{:.2},{:.2},{:.1},{nearest:.0},{:.1},{marks},{},{carried:.2},{},{:.2},{:.2},{},{:.2}\n",
                n % 2, p.0, p.1, u8::from(said.is_some()), said.map_or(-1.0, |a| (a.0 - p.0).hypot(a.1 - p.1) / 3.98), words.replace(',', ";"),
                number_after(&info, "off "), number_after(&info, "(next "), number_after(&info, "holds by "), at.map_or(-1.0, |a| (a.0 - p.0).hypot(a.1 - p.1) / 3.98), spread(p), u8::from(cover.is_some()),
                there.map_or(-1, |(f, alone)| i32::from(f.followed() && f.holds() && alone)), there.map_or(-1.0, |(f, _)| f.over), there.map_or(-1.0, |(f, _)| f.held), there.map_or(-1, |(_, alone)| i32::from(alone)),
                there.map_or(-1.0, |(f, _)| (f.at.0 - p.0).hypot(f.at.1 - p.1) / 3.98),
            ));
        }
        (out, looks)
    });
    let all: Vec<&Seen> = lines.iter().flat_map(|l| &l.1).collect();
    let share = |n: usize, of: usize| 100.0 * n as f64 / of.max(1) as f64;
    println!(
        "the island's looks{}: {} {}, {} looks, set {}",
        if hard() { ", hard" } else { "" },
        lines.iter().filter(|l| !l.1.is_empty()).count(),
        if routes.is_some() { "ways from a file" } else if number("MEASURE_WAYS", 0) > 0 { "ways from a landing to an entrance" } else { "walks anywhere" },
        all.len(),
        number("MEASURE_SET", 0)
    );
    for (name, pace) in [("running", Some(0)), ("riding", Some(1)), ("all", None)] {
        let mine: Vec<&&Seen> = all.iter().filter(|s| pace.is_none_or(|p| s.pace == p)).collect();
        if mine.is_empty() || (pace.is_some() && routes.is_some()) {
            continue;
        }
        let count = |f: &dyn Fn(&Seen) -> bool| mine.iter().filter(|s| f(s)).count();
        let (told, wrong) = (count(&|s| s.told.is_some()), count(&|s| s.told.is_some_and(|m| m > 3.0)));
        let (carried, astray) = (count(&|s| s.told.is_none() && s.carried.is_some()), count(&|s| s.told.is_none() && s.carried.is_some_and(|m| m > 3.0)));
        let could = count(&|s| s.told.is_some() || s.why() == "could be told");
        println!(
            "  {name}: {} looks; told {:.2}% (WRONG {wrong}); carried on {:.2}% ({astray} of them over 3 m off); nothing {:.2}%; told or could be told where the player was {:.2}%",
            mine.len(), share(told, mine.len()), share(carried, mine.len()), share(mine.len() - told - carried, mine.len()), share(could, mine.len())
        );
    }
    let not: Vec<&&Seen> = all.iter().filter(|s| s.told.is_none()).collect();
    let mut whys: Vec<&str> = not.iter().map(|s| s.why()).collect();
    whys.sort();
    whys.dedup();
    whys.sort_by_key(|w| std::cmp::Reverse(not.iter().filter(|s| s.why() == *w).count()));
    for why in whys {
        let mine: Vec<&&&Seen> = not.iter().filter(|s| s.why() == why).collect();
        let by = |c: char| mine.iter().filter(|s| s.stood == c).count();
        println!("  not told, {} ({:.2}% of all looks): {why}; while following {}, looking around {}, lost {}", mine.len(), share(mine.len(), all.len()), by('f'), by('s'), by('l'));
    }
    let mut off: Vec<f64> = all.iter().filter_map(|s| s.told).collect();
    off.sort_by(f64::total_cmp);
    if !off.is_empty() {
        println!("  places told are off by {:.2} m usually, {:.2} m for 1 of 100, {:.2} m at most", off[off.len() / 2], off[(off.len() - 1) * 99 / 100], off[off.len() - 1]);
    }
    if let Some(out) = out {
        let text: String = lines.iter().map(|l| l.0.as_str()).collect();
        std::fs::write(&out, format!("walk,look,pace,ui,x,y,said,off_m,stood,words,off,next,held,best_m,nearest_m,spread,marks,covered,carried_m,there_ok,there_off,there_held,there_alone,there_m\n{text}")).unwrap();
        println!("{} looks written to {out}", all.len());
    }
}

/// What working out the layout costs as the engine runs it, on one thread at 4K: the candidates' colours read (ahead,
/// during the loading screen), the first round (it reads every other layout's too), then rounds by the colours alone.
#[test]
#[ignore]
fn guess_cost() {
    let Ok(dir) = std::env::var("ALOGS_SANCTUM_ASSETS") else { return };
    for difficulty in ["Normal", "Chaos"] {
        let db = Arc::new(LayoutDb::load(std::path::Path::new(&dir)).unwrap());
        let arts = Arc::new(MapArtCache::new(db.clone()));
        let candidates: Vec<Layout> = db.candidates(Some(difficulty)).into_iter().cloned().collect();
        let door = |l: &Layout| l.orange().map(|o| (o.img[0], o.img[1]));
        let l = &candidates[0];
        let mut r = Rnd::new(1);
        let pictures: Vec<Mat> = {
            let art = world(MapArtCache::new(db.clone()).get(l, 0).unwrap());
            let path = walk(&art.floor_binary(), door(l).unwrap(), 31, 5.0 * 6.12 / 15.0, &mut r);
            path.iter().enumerate().map(|(k, p)| drawn(&art, *p, &How { zoom: exact::SANCTUM, ui: 2.0, cone: 50.0, icons: vec![], behind: (80.0, k as i64), cover: None })).collect()
        };
        let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;
        let t = Instant::now();
        candidates.iter().for_each(|c| { arts.sheet(c, 0); });
        let read = ms(t);
        // MEASURE_PRELOAD=1: every other layout's colours read ahead too, as the engine does since 1.0.21
        if number("MEASURE_PRELOAD", 0) > 0 {
            db.candidates(None).iter().for_each(|c| { arts.sheet(c, 0); });
        }
        let live: Vec<(i64, Layout, Guess)> = candidates.iter().map(|l| {
            let mut t = MinimapTracker::new(arts.clone());
            t.colours = false;
            CLOCK.set(Some(1000.0));
            if let Some(d) = door(l) {
                t.seed(d);
            }
            (l.number, l.clone(), Arc::new(Mutex::new((t, vec![]))))
        }).collect();
        let others: Vec<(Layout, P2)> = db.candidates(None).into_iter().filter(|c| !candidates.iter().any(|x| x.number == c.number)).filter_map(|l| Some((l.clone(), door(l)?))).collect();
        let ev = Mutex::new(Evidence::default());
        let t = Instant::now();
        let won = guess::colours_round(&live, &others, &ev, &arts, &pictures[0], 2.0);
        let first = ms(t);
        let t = Instant::now();
        let mut wins = vec![won];
        for (k, mm) in pictures.iter().enumerate().skip(1) {
            CLOCK.set(Some(1000.0 + k as f64 / 15.0));
            wins.push(guess::colours_round(&live, &others, &ev, &arts, mm, 2.0));
        }
        let later = ms(t) / (pictures.len() - 1) as f64;
        let t = Instant::now();
        (0..30).for_each(|_| { std::hint::black_box(exact::Look::new(&pictures[0], 2.0, 1.0, exact::camera(&pictures[0], Some(49.0)))); });
        let look = ms(t) / 30.0;
        println!(
            "{difficulty}: {} candidates and {} others; the candidates' colours read {read:.0} ms ({:.0} ms each); the first round {first:.0} ms; a round after {later:.1} ms, of which the picture {look:.1} ms; won at round {:?} of rounds {} apart",
            candidates.len(),
            others.len(),
            read / candidates.len() as f64,
            wins.iter().position(|w| w.is_some_and(|w| w != 0)).map(|k| k + 1),
            "1/15 s"
        );
    }
}

/// Real pictures (`MEASURE_PICTURES`: square minimaps, or the top of the game at 1920 wide, as PNG) looked for on the
/// whole island and in every Sanctum. Look at what they say; keep none of them.
#[test]
#[ignore]
fn pictures() {
    let (Ok(dir), Ok(from)) = (std::env::var("ALOGS_SANCTUM_ASSETS"), std::env::var("MEASURE_PICTURES")) else { return };
    let db = Arc::new(LayoutDb::load(std::path::Path::new(&dir)).unwrap());
    let arts = Arc::new(MapArtCache::new(db.clone()));
    let isl = db.island().cloned().unwrap();
    let mut files: Vec<_> = std::fs::read_dir(from).unwrap().flatten().map(|e| e.path()).collect();
    files.sort();
    for file in files {
        let Some(p) = crate::vision::imread(&file) else { continue };
        let p = if p.c == 4 { crate::cv::bgra2bgr(&p) } else { p };
        let mm = if p.w == 1920 { p.roi(75, 32, 210, 210) } else { p };
        let ui = mm.w as f64 / 210.0;
        let cone = exact::camera(&mm, None);
        println!("{} looks {cone:.0?}", file.file_stem().unwrap().to_string_lossy());
        let mut t = IslandTracker::new(arts.clone());
        let at = t.locate(&mm, &isl, ui, true);
        println!("   island: {at:.0?} {}", t.last_info);
        let look = exact::Look::new(&mm, ui, 1.0, cone);
        let mut all: Vec<(exact::Fit, i64, usize)> = db.candidates(None).iter().flat_map(|l| (0..LayoutDb::floor_count(l)).map(move |f| (l, f))).filter_map(|(l, f)| {
            let s = arts.sheet(l, f)?;
            Some((*look.places_around(&s, (1024.0 * s.size, 1024.0 * s.size), 610).first()?, l.number, f))
        }).collect();
        all.sort_by(|a, b| a.0.off.total_cmp(&b.0.off));
        for (f, l, fl) in all.iter().take(3) {
            println!("   Layout {l} level {fl} at ({:.0},{:.0}): off {:.2}, {:.2} over the {:.0}% that is map", f.at.0 / 0.6, f.at.1 / 0.6, f.off, f.over, f.share * 100.0);
        }
    }
}

/// What a walk's looks came to: how many, how many said a place, how many of those more than 3 m off or on another
/// level, and the longest stretch with nothing said (looks).
#[derive(Default, Clone, Copy)]
struct Count {
    looks: usize,
    said: usize,
    wrong: usize,
    gap: usize,
    longest: usize,
}

impl Count {
    fn add(&mut self, said: Option<f64>) {
        self.looks += 1;
        match said {
            Some(off) => (self.said, self.wrong, self.gap) = (self.said + 1, self.wrong + usize::from(off > 3.0), 0),
            None => (self.gap, self.longest) = (self.gap + 1, self.longest.max(self.gap + 1)),
        }
    }

    fn join(&mut self, o: &Count) {
        (self.looks, self.said, self.wrong, self.longest) = (self.looks + o.looks, self.said + o.said, self.wrong + o.wrong, self.longest.max(o.longest));
    }

    fn told(&self) -> String {
        format!("{} looks, said {:.2}%, WRONG {} ({:.3}%), longest without {:.1} s", self.looks, 100.0 * self.said as f64 / self.looks.max(1) as f64, self.wrong, 100.0 * self.wrong as f64 / self.looks.max(1) as f64, self.longest as f64 / 15.0)
    }
}

/// A free spot of a floor to start a walk from: the door on the ground floor, anywhere on the others.
fn start(l: &Layout, art: &MapArt, floor: usize, r: &mut Rnd) -> P2 {
    if floor == 0 && let Some(d) = l.orange() {
        return (d.img[0], d.img[1]);
    }
    let f = art.floor_binary();
    let free: Vec<usize> = (0..f.w * f.h).step_by(97).filter(|i| f.data[*i] != 0).collect();
    if free.is_empty() {
        return (1024.0, 1024.0);
    }
    let i = free[(r.f() * free.len() as f64) as usize % free.len()];
    ((i % f.w) as f64, (i / f.w) as f64)
}

/// Through every layout and each of its levels, 15 looks a second, at a run and at a fast ride.
fn sanctums(db: &Arc<LayoutDb>, arts: &Arc<MapArtCache>) {
    let only = number("MEASURE_TELL", 0) as i64;
    let layouts: Vec<(Layout, usize)> = db.candidates(None).into_iter().filter(|l| (only == 0 || l.number == only) && chosen(l)).flat_map(|l| (0..LayoutDb::floor_count(l)).map(move |f| (l.clone(), f))).collect();
    let (walks, seconds) = (number("MEASURE_WALKS", 1), number("MEASURE_SECONDS", 30));
    let shapes = number("MEASURE_SHAPES", 0) > 0;
    println!("in the Sanctums{}: {} levels of {} layouts, {walks} walks each at a run and at a ride, {seconds} s, set {}", if hard() { ", hard" } else { "" }, layouts.len(), db.candidates(None).len(), number("MEASURE_SET", 0));
    let all = each(layouts.len() * walks * 2, |n| {
        let (l, floor) = &layouts[n / 2 % layouts.len()];
        let mut r = Rnd::new(n);
        let Some(art) = arts.get(l, *floor).map(world) else { return (n % 2, l.number, *floor, [Tally::default(), Tally::default()], [Count::default(); 2], vec![], [0; 5]) };
        let from = start(l, &art, *floor, &mut r);
        // 6 and 12 m a second (6.12 px a metre)
        let path = walk(&art.floor_binary(), from, seconds * 15, [36.7, 73.4][n % 2] / 15.0, &mut r);
        let icons = marks(&path, &mut r);
        let ui = [1.0, 4.0 / 3.0, 2.0][n / 2 % 3];
        let mut turn = r.f() * 360.0;
        let bright = 30.0 + 120.0 * r.f();
        let cover = hard().then(|| r.f() * 360.0);
        let mut trackers = [true, false].map(|colours| { let mut t = MinimapTracker::new(arts.clone()); t.colours = colours; t });
        let mut tallies = [Tally::default(), Tally::default()];
        let mut counts = [Count::default(); 2];
        let mut why: Vec<String> = vec![];
        let mut fits = String::new();
        let (mut disproof, mut dropped) = (guess::Disproof::default(), false);
        let mut causes: Vec<&str> = vec![];
        let (mut shown, mut drawn_as): (Option<(P2, f64, usize)>, [usize; 5]) = (None, [0; 5]);
        let mut unpinned: Option<f64> = None;
        for (k, &p) in path.iter().enumerate() {
            turn += (r.f() - 0.5) * 24.0;
            CLOCK.set(Some(1000.0 + k as f64 / 15.0));
            let mm = drawn(&art, p, &How { zoom: exact::SANCTUM, ui, cone: turn.rem_euclid(360.0), icons: icons.clone(), behind: (bright, n as i64 * 100 + k as i64 / 5), cover });
            for (i, t) in trackers.iter_mut().enumerate().take(if shapes { 2 } else { 1 }) {
                if k == 0 {
                    t.seed(p);
                    t.floor = *floor;
                }
                let begun = Instant::now();
                let said = t.locate(&mm, l, ui);
                // MEASURE_TELL: one layout told look by look
                if t.colours && only == l.number && (k % 5 == 0 || said.is_none_or(|s| (s.0 - p.0).hypot(s.1 - p.1) > 18.0)) {
                    println!("{} level {floor} look {k} at ({:.0},{:.0}) said {:.0?}: {}", l.number, p.0, p.1, said.unwrap_or((0.0, 0.0)), t.last_info);
                }
                tallies[i].add(said, p, 6.12, begun.elapsed().as_secs_f64() * 1000.0);
                counts[i].add(said.map(|s| if t.floor == *floor { (s.0 - p.0).hypot(s.1 - p.1) / 6.12 } else { 99.0 }));
                // as the on-screen map draws it: the last place said, full while it is fresh, then faint, then gone
                if i == 0 {
                    let now = k as f64 / 15.0;
                    if let Some(s) = said {
                        (shown, unpinned) = (Some((s, now, t.floor)), None);
                    } else if let (Some(c), Some(s), false) = (t.carried(), shown, as_1019()) {
                        shown = Some((c, s.1, s.2));
                    }
                    if said.is_none() {
                        unpinned.get_or_insert(now);
                    }
                    match shown.filter(|s| now - s.1 < 6.0) {
                        Some((at, when, level)) => {
                            let off = level != *floor || (at.0 - p.0).hypot(at.1 - p.1) / 6.12 > 3.0;
                            let faint = now - when >= 1.5 || !as_1019() && unpinned.is_some_and(|u| now - u >= 0.25);
                            drawn_as[if faint { 2 } else { 0 }] += 1;
                            drawn_as[if faint { 3 } else { 1 }] += usize::from(off);
                        }
                        None => drawn_as[4] += 1,
                    }
                }
                if said.is_none() && i == 0 {
                    why.push(t.last_info.split(['(', ',']).next().unwrap_or("").trim().to_string());
                }
                // MEASURE_WHY=1: could the picture have told the place where none was said?
                if i == 0 && said.is_none() && number("MEASURE_WHY", 0) > 0 && let Some(sheet) = arts.sheet(l, *floor) {
                    let look = exact::Look::new(&mm, ui, 1.0, exact::camera(&mm, None));
                    let truth = (p.0 * sheet.size, p.1 * sheet.size);
                    let here = look.around(&sheet, truth, 4);
                    let (middle, reach) = sheet.middle();
                    let cause = if !look.useful() || !here.followed() {
                        "too little of the map shows, or it is covered"
                    } else if !here.holds() {
                        "nothing holds the place (a bare corridor, open floor)"
                    } else if look.rival(&sheet, here.at) < here.off * 1.06 {
                        "a place a few steps on fits as well"
                    } else if l.same_spots(p).into_iter().any(|q| look.around(&sheet, (q.0 * sheet.size, q.1 * sheet.size), 6).off < here.off * 1.25) {
                        "a room built alike fits as well"
                    } else if look.search_around(&sheet, middle, reach).is_some_and(|f| (f.at.0 - truth.0).hypot(f.at.1 - truth.1) > 12.0 && f.off < here.off * 1.06) {
                        "another place of the level fits as well"
                    } else {
                        "THE PICTURE TELLS THE PLACE"
                    };
                    causes.push(cause);
                }
                if i == 0 && !dropped && (said.is_some() || !t.last_info.starts_with("minimap: too little")) && disproof.look(1.0 / 15.0, said.is_some(), t.fits_in_three, (t.fit_note.0, t.fit_note.1), t.last_info.contains("fit nowhere")) {
                    dropped = true;
                    println!("  DROPPED: layout {} level {floor} at look {k}: {}", l.number, t.last_info);
                }
                if i == 0 && number("MEASURE_WINS", 0) > 0 {
                    fits.push(if said.is_some() { 'S' } else if t.last_info.contains("fit nowhere") { 'N' } else if t.last_info.contains("not told apart") { 'A' } else { 'L' });
                    if said.is_none() {
                        fits.push_str(&format!("{:.1},{:.1},{:.2},{:.1};", t.fits_in_three.unwrap_or(-1.0).min(99.0), t.fit_note.0.min(99.0), t.fit_note.1, t.fit_note.2));
                    }
                }
            }
        }
        if !fits.is_empty() {
            println!("  right,{},{floor},{fits}", l.number);
        }
        if dropped {
            why.push("DROPPED as a wrong layout".into());
        }
        why.extend(causes.iter().map(|c| format!("why: {c}")));
        (n % 2, l.number, *floor, tallies, counts, why, drawn_as)
    });
    for (fast, pace) in ["running", "riding"].iter().enumerate() {
        let d = all.iter().filter(|a| a.0 == fast).fold([0usize; 5], |s, a| [0, 1, 2, 3, 4].map(|i| s[i] + a.6[i]));
        let looks = (d[0] + d[2] + d[4]).max(1) as f64;
        println!("  {pace}, as the on-screen map draws it: full {:.1}% of looks, of them more than 3 m off {} ({:.3}%); faint {:.1}%, of them off {}; not drawn {:.1}%", 100.0 * d[0] as f64 / looks, d[1], 100.0 * d[1] as f64 / looks, 100.0 * d[2] as f64 / looks, d[3], 100.0 * d[4] as f64 / looks);
    }
    // why nothing was said, the commonest first
    let mut whys: std::collections::HashMap<&str, usize> = Default::default();
    all.iter().flat_map(|a| &a.5).for_each(|w| *whys.entry(w.as_str()).or_default() += 1);
    let mut whys: Vec<_> = whys.into_iter().collect();
    whys.sort_by_key(|w| std::cmp::Reverse(w.1));
    println!("  nothing said: {}", whys.iter().map(|(w, n)| format!("{n} x {w}")).collect::<Vec<_>>().join("; "));
    for (i, name) in ["colours", "shapes"].iter().enumerate().take(if shapes { 2 } else { 1 }) {
        for (fast, pace) in ["running", "riding"].iter().enumerate() {
            let mut whole = Tally::default();
            let mut sum = Count::default();
            for a in all.iter().filter(|a| a.0 == fast) {
                whole.join(Tally { offs: a.3[i].offs.clone(), shakes: a.3[i].shakes.clone(), ..a.3[i] });
                sum.join(&a.4[i]);
            }
            whole.tell(&format!("{pace}, {name}"));
            println!("    {}", sum.told());
        }
        // each layout by itself, both paces and all its levels
        let mut numbers: Vec<i64> = all.iter().map(|a| a.1).collect();
        numbers.dedup();
        let mut rows = vec![];
        for n in numbers {
            let mut sum = Count::default();
            all.iter().filter(|a| a.1 == n).for_each(|a| sum.join(&a.4[i]));
            rows.push(format!("{n}: {:.1}%/{}/{:.1}s", 100.0 * sum.said as f64 / sum.looks.max(1) as f64, sum.wrong, sum.longest as f64 / 15.0));
        }
        println!("    by layout, {name} (said / WRONG / longest without): {}", rows.join("  "));
    }
}

/// A player somewhere in a Sanctum the tracker last knew at the door, 20 s ago (the layout named late, or back from a
/// long menu): two looks half a second and 3 m apart. Right: within 3 m and on the right level.
fn found(db: &Arc<LayoutDb>, arts: &Arc<MapArtCache>) {
    let layouts: Vec<(Layout, usize)> = db.candidates(None).into_iter().filter(|l| chosen(l)).flat_map(|l| (0..LayoutDb::floor_count(l)).map(move |f| (l.clone(), f))).collect();
    let places = number("MEASURE_PLACES", 12);
    println!("found anew in the Sanctums{}: {} levels, {places} places each, set {}", if hard() { ", hard" } else { "" }, layouts.len(), number("MEASURE_SET", 0));
    let all = each(layouts.len(), |n| {
        let (l, floor) = &layouts[n];
        let mut r = Rnd::new(n + 40_000);
        let mut out = vec![];
        let Some(art) = arts.get(l, *floor).map(world) else { return (l.number, out) };
        let from = start(l, &art, *floor, &mut r);
        let path = walk(&art.floor_binary(), from, places * 40 + 8, 36.7 / 15.0, &mut r);
        let icons = marks(&path, &mut r);
        let door = l.orange().map_or((1024.0, 1024.0), |d| (d.img[0], d.img[1]));
        for k in 0..places {
            let ui = [1.0, 4.0 / 3.0, 2.0][(n + k) % 3];
            let cover = hard().then(|| r.f() * 360.0);
            let mut t = MinimapTracker::new(arts.clone());
            CLOCK.set(Some(1000.0));
            t.seed(door);
            let mut said = [None; 2];
            for (i, s) in said.iter_mut().enumerate() {
                let Some(&p) = path.get(k * 40 + 20 + i * 8) else { break };
                CLOCK.set(Some(1020.0 + 0.5 * i as f64));
                let mm = drawn(&art, p, &How { zoom: exact::SANCTUM, ui, cone: r.f() * 360.0, icons: icons.clone(), behind: (30.0 + 120.0 * r.f(), (n * 100 + k) as i64), cover });
                *s = Some(t.locate(&mm, l, ui).map(|q| if t.floor == *floor { (q.0 - p.0).hypot(q.1 - p.1) / 6.12 } else { 99.0 }));
                if number("MEASURE_TELL", 0) as i64 == l.number {
                    println!("{} level {floor} place {k} look {i} at ({:.0},{:.0}): {:.1?} {}", l.number, p.0, p.1, s.unwrap(), t.last_info);
                }
            }
            if said[1].is_some() {
                out.push([said[0].unwrap(), said[1].unwrap()]);
            }
        }
        (l.number, out)
    });
    tell_found(&all.iter().map(|a| (a.0, a.1.clone())).collect::<Vec<_>>(), 3.0);
}

/// One look and two: right, WRONG (said, but more than `far` m off), nothing said; all together and by layout.
fn tell_found(all: &[(i64, Vec<[Option<f64>; 2]>)], far: f64) {
    let counted = |rows: &[&[Option<f64>; 2]]| {
        let n = rows.len().max(1) as f64;
        let first = rows.iter().filter(|s| s[0].is_some_and(|o| o <= far)).count();
        let second = rows.iter().filter(|s| s[0].is_some_and(|o| o <= far) || s[1].is_some_and(|o| o <= far)).count();
        let wrong = rows.iter().filter(|s| s.iter().any(|o| o.is_some_and(|o| o > far))).count();
        (100.0 * first as f64 / n, 100.0 * second as f64 / n, wrong, rows.len())
    };
    let (first, second, wrong, n) = counted(&all.iter().flat_map(|a| &a.1).collect::<Vec<_>>());
    println!("  {n} places: right at the first look {first:.1}%, within two {second:.1}%, WRONG {wrong}");
    let mut numbers: Vec<i64> = all.iter().map(|a| a.0).collect();
    numbers.dedup();
    if numbers.len() > 1 {
        let rows: Vec<String> = numbers.iter().map(|n| {
            let (first, second, wrong, _) = counted(&all.iter().filter(|a| a.0 == *n).flat_map(|a| &a.1).collect::<Vec<_>>());
            format!("{n}: {first:.0}%/{second:.0}%/{wrong}")
        }).collect();
        println!("    by layout (first look / within two / WRONG): {}", rows.join("  "));
    }
}

/// Through a key room portal (`MEASURE=portals`): the player walks up to each spot a portal can stand at, is next at
/// one of the layout's key room exits, walks a little there and comes back by it to the same spot. How long until the
/// place is said again after each jump, and whether anything wrong is said meanwhile.
fn portals(db: &Arc<LayoutDb>, arts: &Arc<MapArtCache>) {
    let layouts: Vec<Layout> = db.candidates(None).into_iter().filter(|l| l.markers.iter().any(|m| m.kind == "key_exit")).cloned().collect();
    println!("through the key room portals: {} layouts, set {}", layouts.len(), number("MEASURE_SET", 0));
    let all = each(layouts.len(), |n| {
        let l = &layouts[n];
        let mut r = Rnd::new(n + 70_000);
        let art = world(arts.get(l, 0).unwrap());
        let spots = |kind: &str| -> Vec<P2> { l.markers.iter().filter(|m| m.kind == kind).map(|m| (m.img[0], m.img[1])).collect() };
        let (ins, outs) = (spots("key_portal"), spots("key_exit"));
        // (seconds until right again, wrong looks) for each jump
        let mut jumps: Vec<(Option<f64>, usize)> = vec![];
        for (i, &spot) in ins.iter().enumerate() {
            let exit = outs[i % outs.len()];
            // (the exit brings the player back to the portal they went in by: the owner, 20 Dec 2026)
            let back = spot;
            let ui = [1.0, 4.0 / 3.0, 2.0][(n + i) % 3];
            let way = r.f() * 360.0;
            let (s, c) = way.to_radians().sin_cos();
            // up to the spot from 12 m off, then 2 s around the exit, then 2 s from the spot come back to
            let mut path: Vec<(P2, bool)> = (0..30).map(|k| ((spot.0 + s * (73.0 - 2.5 * k as f64), spot.1 - c * (73.0 - 2.5 * k as f64)), false)).collect();
            path.extend((0..30).map(|k| ((exit.0 + s * 0.8 * k as f64, exit.1 - c * 0.8 * k as f64), k == 0)));
            path.extend((0..30).map(|k| ((back.0 + s * 2.5 * k as f64, back.1 - c * 2.5 * k as f64), k == 0)));
            let mut t = MinimapTracker::new(arts.clone());
            let bright = 30.0 + 120.0 * r.f();
            let mut since = 0;
            for (k, (p, jumped)) in path.iter().enumerate() {
                CLOCK.set(Some(1000.0 + (n * 1000 + i * 100) as f64 + k as f64 / 15.0));
                if k == 0 {
                    t.seed(*p);
                }
                if *jumped {
                    jumps.push((None, 0));
                    since = 0;
                }
                since += 1;
                let mm = drawn(&art, *p, &How { zoom: exact::SANCTUM, ui, cone: r.f() * 360.0, icons: vec![], behind: (bright, (n * 100 + k / 5) as i64), cover: None });
                let said = t.locate(&mm, l, ui).map(|q| (q.0 - p.0).hypot(q.1 - p.1) / 6.12);
                if number("MEASURE_TELL", 0) as i64 == l.number {
                    println!("{} spot {i} look {k} at ({:.0},{:.0}): {said:.1?} {}", l.number, p.0, p.1, t.last_info);
                    if said.is_some_and(|o| o > 3.0) && let Some(sheet) = arts.sheet(l, 0) {
                        let look = exact::Look::new(&mm, ui, 1.0, exact::camera(&mm, None));
                        println!("    at the true place: {:.2?}", look.search_around(&sheet, (p.0 * sheet.size, p.1 * sheet.size), 40));
                    }
                }
                if let Some(j) = jumps.last_mut() {
                    match said {
                        Some(off) if off <= 3.0 => { j.0.get_or_insert(since as f64 / 15.0); }
                        Some(_) => j.1 += 1,
                        None => {}
                    }
                }
            }
        }
        (l.number, jumps)
    });
    let jumps: Vec<&(Option<f64>, usize)> = all.iter().flat_map(|a| &a.1).collect();
    let mut took: Vec<f64> = jumps.iter().filter_map(|j| j.0).collect();
    took.sort_by(f64::total_cmp);
    let at = |p: f64| if took.is_empty() { f64::NAN } else { took[((took.len() - 1) as f64 * p) as usize] };
    println!("  {} jumps: the place said again after {:.2} s usually, {:.2} s for 9 of 10, {:.2} s at most; never within 2 s: {}; WRONG looks {}", jumps.len(), at(0.5), at(0.9), at(1.0), jumps.iter().filter(|j| j.0.is_none()).count(), jumps.iter().map(|j| j.1).sum::<usize>());
    println!("    by layout (never within 2 s / WRONG looks): {}", all.iter().map(|a| format!("{}: {}/{}", a.0, a.1.iter().filter(|j| j.0.is_none()).count(), a.1.iter().map(|j| j.1).sum::<usize>())).collect::<Vec<_>>().join("  "));
}

/// What tells a right place from a wrong one (`MEASURE=margins`): minimaps looked for over a whole level of their own
/// Sanctum (right when within 3 m), of another Sanctum and on the island, and the island's over the island and over a
/// Sanctum's level: every place found on the wrong map is wrong. The limits of exact.rs (FOUND, HOLDS) are read off this.
fn margins(db: &Arc<LayoutDb>, arts: &Arc<MapArtCache>) {
    let levels: Vec<(Layout, usize)> = db.candidates(None).into_iter().flat_map(|l| (0..LayoutDb::floor_count(l)).map(move |f| (l.clone(), f))).collect();
    let Some(isl) = db.island().cloned() else { return };
    let island = world(arts.get(&isl, 0).unwrap());
    let (sheet, small) = (exact::Sheet::whole(island.bgr()), exact::Small::new(&island.bgr()));
    let spots: Vec<P2> = isl.markers.iter().map(|m| (m.img[0], m.img[1])).collect();
    let places = number("MEASURE_PLACES", 12);
    println!("margins{}: {} levels and the island, {places} places each, set {}", if hard() { ", hard" } else { "" }, levels.len(), number("MEASURE_SET", 0));
    // (what was looked for where, right or not, the place found)
    let all = each(levels.len() + 40, |n| {
        let mut r = Rnd::new(n + 60_000);
        let mut out: Vec<(&str, bool, exact::Found)> = vec![];
        let whole = |s: &exact::Sheet, look: &exact::Look| look.search_around(s, (1024.0 * s.size, 1024.0 * s.size), (1100.0 * s.size) as i32);
        if let Some((l, floor)) = levels.get(n) {
            let Some(art) = arts.get(l, *floor).map(world) else { return out };
            let from = start(l, &art, *floor, &mut r);
            let path = walk(&art.floor_binary(), from, places * 40, 36.7 / 15.0, &mut r);
            let icons = marks(&path, &mut r);
            let own = arts.sheet(l, *floor).unwrap();
            for (k, p) in path.iter().step_by(40).enumerate() {
                let ui = [1.0, 4.0 / 3.0, 2.0][(n + k) % 3];
                let mm = drawn(&art, *p, &How { zoom: exact::SANCTUM, ui, cone: r.f() * 360.0, icons: icons.clone(), behind: (30.0 + 120.0 * r.f(), (n * 100 + k) as i64), cover: hard().then(|| r.f() * 360.0) });
                let cone = exact::camera(&mm, None);
                let look = exact::Look::new(&mm, ui, 1.0, cone);
                if let Some(f) = whole(&own, &look) {
                    out.push(("own level", (f.at.0 / own.size - p.0).hypot(f.at.1 / own.size - p.1) <= 3.0 * 6.12, f));
                }
                // another layout's ground level, and another level of this one
                let (other, _) = &levels[(n + 1 + (r.f() * (levels.len() - 1) as f64) as usize) % levels.len()];
                if other.number != l.number && let Some(f) = arts.sheet(other, 0).and_then(|s| whole(&s, &look)) {
                    out.push(("another Sanctum", false, f));
                }
                if LayoutDb::floor_count(l) > 1 && let Some(f) = arts.sheet(l, (floor + 1) % LayoutDb::floor_count(l)).and_then(|s| whole(&s, &look)) {
                    out.push(("another level", false, f));
                }
                if k % 3 == 0 && let Some(f) = exact::search(&exact::Look::whole(&mm, ui, exact::ISLAND, cone), &sheet, &small) {
                    out.push(("a Sanctum's on the island", false, f));
                }
            }
        } else {
            for k in 0..places * 2 {
                let s = spots[(r.f() * spots.len() as f64) as usize];
                let p = if k % 2 == 0 { ((s.0 + (r.f() - 0.5) * 900.0).clamp(150.0, 5990.0), (s.1 + (r.f() - 0.5) * 900.0).clamp(150.0, 3940.0)) } else { (150.0 + r.f() * 5840.0, 150.0 + r.f() * 3790.0) };
                let ui = [1.0, 4.0 / 3.0, 2.0][(n + k) % 3];
                let icons: Vec<_> = spots.iter().map(|s| (*s, [230.0, 180.0, 60.0])).collect();
                let mm = drawn(&island, p, &How { zoom: exact::ISLAND, ui, cone: r.f() * 360.0, icons, behind: (150.0, (n * 100 + k) as i64), cover: hard().then(|| r.f() * 360.0) });
                let cone = exact::camera(&mm, None);
                if let Some(f) = exact::search(&exact::Look::whole(&mm, ui, exact::ISLAND, cone), &sheet, &small) {
                    out.push((if k % 2 == 0 { "the island, near markers" } else { "the island, anywhere" }, (f.at.0 - p.0).hypot(f.at.1 - p.1) <= 5.0 * 3.98, f));
                }
                if k % 4 == 0 {
                    let (l, _) = &levels[(r.f() * levels.len() as f64) as usize % levels.len()];
                    if let Some(f) = arts.sheet(l, 0).and_then(|s| whole(&s, &exact::Look::new(&mm, ui, 1.0, cone))) {
                        out.push(("the island's in a Sanctum", false, f));
                    }
                }
            }
        }
        out
    });
    let all: Vec<&(&str, bool, exact::Found)> = all.iter().flatten().collect();
    if number("MEASURE_CSV", 0) > 0 {
        for (what, right, f) in &all {
            println!("csv,{what},{right},{:.3},{:.3},{:.3},{:.3},{:.3},{},{:.3}", f.off, f.next, f.held, f.over, f.share, f.sure(), f.next_over);
        }
    }
    let mut kinds: Vec<&str> = all.iter().map(|a| a.0).collect();
    kinds.sort();
    kinds.dedup();
    for kind in kinds {
        type Row<'a> = &'a (&'a str, bool, exact::Found);
        let mine: Vec<Row> = all.iter().copied().filter(|a| a.0 == kind).collect();
        let (right, wrong): (Vec<Row>, Vec<Row>) = mine.iter().copied().partition(|a| a.1);
        let most = |v: &[Row], f: &dyn Fn(&exact::Found) -> f64| v.iter().map(|a| f(&a.2)).fold(f64::MIN, f64::max);
        let sure = |v: &[Row]| v.iter().filter(|a| a.2.sure()).count();
        let mut held: Vec<f64> = right.iter().map(|a| a.2.held).collect();
        held.sort_by(f64::total_cmp);
        let at = |p: f64| if held.is_empty() { f64::NAN } else { held[((held.len() - 1) as f64 * p) as usize] };
        println!("  {kind}: {} looks; right on top {} ({:.1}%), sure of them {} ({:.1}% of all); wrong on top {}, SURE of them {}; wrong ones hold by {:.2} at most, stand {:.2} times clear of the next at most; right ones hold by {:.2} for 1 of 20, {:.2} usually",
            mine.len(), right.len(), 100.0 * right.len() as f64 / mine.len().max(1) as f64, sure(&right), 100.0 * sure(&right) as f64 / mine.len().max(1) as f64, wrong.len(), sure(&wrong),
            most(&wrong, &|f| f.held), most(&wrong, &|f| f.next / f.off.max(0.01)), at(0.05), at(0.5));
        for a in wrong.iter().filter(|a| a.2.sure()).take(6) {
            println!("    SURE and wrong: {:.2?}", a.2);
        }
    }
}

/// Over the island: followed, and found anew.
fn island(db: &Arc<LayoutDb>, arts: &Arc<MapArtCache>) {
    let Some(isl) = db.island().cloned() else { return };
    let art = world(arts.get(&isl, 0).unwrap());
    let (walks, seconds) = (number("MEASURE_WALKS", 1) * 24, number("MEASURE_SECONDS", 30));
    let shapes = number("MEASURE_SHAPES", 0) > 0;
    println!("on the island{}: {walks} walks at a run and at a ride, {seconds} s, set {}", if hard() { ", hard" } else { "" }, number("MEASURE_SET", 0));
    let spots: Vec<P2> = isl.markers.iter().map(|m| (m.img[0], m.img[1])).collect();
    let all = each(walks * 2, |n| {
        let mut r = Rnd::new(n + 5000);
        let mut p = spots[(r.f() * spots.len() as f64) as usize];
        // 6 and 15 m a second (4 px a metre)
        let speed = [24.0, 60.0][n % 2] / 15.0;
        let ui = [1.0, 4.0 / 3.0, 2.0][n / 2 % 3];
        let icons: Vec<_> = spots.iter().map(|s| (*s, [230.0, 180.0, 60.0])).collect();
        let (mut way, mut turn) = (r.f() * 360.0, r.f() * 360.0);
        let cover = hard().then(|| r.f() * 360.0);
        let mut trackers = [true, false].map(|colours| { let mut t = IslandTracker::new(arts.clone()); t.colours = colours; t });
        let mut tallies = [Tally::default(), Tally::default()];
        let mut counts = [Count::default(); 2];
        let mut why: Vec<String> = vec![];
        // as the engine shows the player on the island (track.rs track_island): the tracker's place, or where the
        // minimap's scroll carries the last one; drawn full until looks have come to no place for 0.25 s, faint to 6 s. Looks drawn full, of them
        // more than 3 m off; drawn faint, of them off; not drawn
        let mut engine = IslandTracker::new(arts.clone());
        let (mut shown, mut scroll): (Option<(P2, f64)>, Option<crate::cv::MatF>) = (None, None);
        let mut sure = 1000.0;
        let mut unpinned: Option<f64> = None;
        let mut drawn_as = [0usize; 5];
        for k in 0..seconds * 15 {
            way += (r.f() - 0.5) * 16.0;
            turn += (r.f() - 0.5) * 24.0;
            // towards the middle when near the edge
            if p.0 < 300.0 || p.1 < 300.0 || p.0 > 5844.0 || p.1 > 3796.0 {
                way = (3072.0 - p.0).atan2(p.1 - 2048.0).to_degrees();
            }
            let (s, c) = way.to_radians().sin_cos();
            p = (p.0 + s * speed, p.1 - c * speed);
            CLOCK.set(Some(1000.0 + k as f64 / 15.0));
            let mm = drawn(&art, p, &How { zoom: exact::ISLAND, ui, cone: turn.rem_euclid(360.0), icons: icons.clone(), behind: (150.0, n as i64 * 100 + k as i64 / 5), cover });
            for (i, t) in trackers.iter_mut().enumerate().take(if shapes { 2 } else { 1 }) {
                if k == 0 {
                    t.seed(p);
                }
                let begun = Instant::now();
                // lost for a while, all of the island is searched every 1.2 s, as the engine does
                let said = t.locate(&mm, &isl, ui, !t.tracking() && k % 18 == 0);
                if said.is_none() && i == 0 {
                    why.push(t.last_info.split(['(', ',']).next().unwrap_or("").trim().to_string());
                }
                if t.colours && number("MEASURE_TELL", 0) == n + 1 && (k % 5 == 0 || said.is_none_or(|s| (s.0 - p.0).hypot(s.1 - p.1) > 12.0)) {
                    println!("walk {n} look {k} at ({:.0},{:.0}) said {:.0?}: {}", p.0, p.1, said.unwrap_or((0.0, 0.0)), t.last_info);
                }
                tallies[i].add(said, p, 3.98, begun.elapsed().as_secs_f64() * 1000.0);
                counts[i].add(said.map(|s| (s.0 - p.0).hypot(s.1 - p.1) / 3.98));
            }
            {
                let now = 1000.0 + k as f64 / 15.0;
                if k == 0 {
                    engine.seed(p);
                    shown = Some((p, now));
                }
                let small = crate::cv::resize(&mm, 0, 0, 1.0 / ui, 1.0 / ui, crate::cv::Interp::Area);
                let (step, still) = crate::engine::track::scroll_step(&mut scroll, &small);
                let dead = shown.filter(|s| now - s.1 < 3.0).map(|s| (s.0.0 + step.map_or(0.0, |d| d.0), s.0.1 + step.map_or(0.0, |d| d.1)));
                let place = engine.locate(&mm, &isl, ui, !engine.tracking() && k % 18 == 0);
                // a weak place that disagrees with how the player moved is a look-alike: the movement is followed
                let weak = place.is_some_and(|ip| dead.is_some_and(|d| !(engine.last_score >= 0.75 || (engine.last_score >= 0.5 && (ip.0 - d.0).abs() + (ip.1 - d.1).abs() < 80.0))));
                match place.filter(|_| !weak) {
                    Some(ip) => (shown, sure, unpinned) = (Some((ip, now)), now, None),
                    None => {
                        unpinned.get_or_insert(now);
                        if let (Some(c), false) = (engine.carried(), as_1019()) {
                            shown = Some((c, now));
                        } else if let (Some(d), Some(_)) = (dead, step) {
                            if !still {
                                engine.reset();
                                engine.seed(d);
                            }
                            shown = Some((if still { shown.map_or(d, |s| s.0) } else { d }, now));
                        }
                    }
                }
                // (MEASURE_AS_1019=1: as 1.0.19 drew it, the scroll's place as good as a pinned one, full for 1.5 s)
                let sure = if as_1019() { shown.map_or(sure, |s| s.1) } else { sure };
                match shown.filter(|_| now - sure < 6.0) {
                    Some((at, _)) => {
                        let off = (at.0 - p.0).hypot(at.1 - p.1) / 3.98 > 3.0;
                        let faint = now - sure >= 1.5 || !as_1019() && unpinned.is_some_and(|u| now - u >= 0.25);
                        drawn_as[if faint { 2 } else { 0 }] += 1;
                        drawn_as[if faint { 3 } else { 1 }] += usize::from(off);
                        if off && !faint && number("MEASURE_TELL", 0) == n + 1 {
                            println!("walk {n} look {k} at ({:.0},{:.0}) DRAWN at ({:.0},{:.0}): tracker {place:.0?}, scroll {step:.1?}, {}", p.0, p.1, at.0, at.1, engine.last_info);
                        }
                    }
                    None => drawn_as[4] += 1,
                }
            }
        }
        (n % 2, tallies, counts, why, drawn_as)
    });
    for (fast, pace) in ["running", "riding"].iter().enumerate() {
        let d = all.iter().filter(|a| a.0 == fast).fold([0usize; 5], |s, a| [0, 1, 2, 3, 4].map(|i| s[i] + a.4[i]));
        let looks = (d[0] + d[2] + d[4]).max(1) as f64;
        println!("  {pace}, as the engine draws it: full {:.1}% of looks, of them WRONG {} ({:.3}%); faint {:.1}%, of them off {}; not drawn {:.1}%", 100.0 * d[0] as f64 / looks, d[1], 100.0 * d[1] as f64 / looks, 100.0 * d[2] as f64 / looks, d[3], 100.0 * d[4] as f64 / looks);
    }
    println!("  walks drawn wrong (MEASURE_TELL = the walk + 1): {}", all.iter().enumerate().filter(|(_, a)| a.4[1] > 0).map(|(n, a)| format!("{n}: {}", a.4[1])).collect::<Vec<_>>().join(", "));
    let mut whys: std::collections::HashMap<&str, usize> = Default::default();
    all.iter().flat_map(|a| &a.3).for_each(|w| *whys.entry(w.as_str()).or_default() += 1);
    let mut whys: Vec<_> = whys.into_iter().collect();
    whys.sort_by_key(|w| std::cmp::Reverse(w.1));
    println!("  nothing said: {}", whys.iter().map(|(w, n)| format!("{n} x {w}")).collect::<Vec<_>>().join("; "));
    println!("  walks said least (MEASURE_TELL = the walk + 1): {}", all.iter().enumerate().filter(|(_, a)| a.2[0].said * 10 < a.2[0].looks * 9).map(|(n, a)| format!("{n}: {:.0}%", 100.0 * a.2[0].said as f64 / a.2[0].looks.max(1) as f64)).collect::<Vec<_>>().join(", "));
    for (i, name) in ["colours", "likeness"].iter().enumerate().take(if shapes { 2 } else { 1 }) {
        for (fast, pace) in ["running", "riding"].iter().enumerate() {
            let mut whole = Tally::default();
            let mut sum = Count::default();
            for a in all.iter().filter(|a| a.0 == fast) {
                whole.join(Tally { offs: a.1[i].offs.clone(), shakes: a.1[i].shakes.clone(), ..a.1[i] });
                sum.join(&a.2[i]);
            }
            whole.tell(&format!("{pace}, {name}"));
            println!("    {}", sum.told());
        }
    }
    // found anew: two looks 0.3 s apart, a few metres on
    let places = number("MEASURE_PLACES", 12) * 40;
    let found = each(places, |n| {
        let mut r = Rnd::new(n + 9000);
        let s = spots[(r.f() * spots.len() as f64) as usize];
        // near a marker (where players are), or anywhere at all
        let p = if n % 2 == 0 { ((s.0 + (r.f() - 0.5) * 900.0).clamp(150.0, 5990.0), (s.1 + (r.f() - 0.5) * 900.0).clamp(150.0, 3940.0)) } else { (150.0 + r.f() * 5840.0, 150.0 + r.f() * 3790.0) };
        let ui = [1.0, 4.0 / 3.0, 2.0][n % 3];
        let icons: Vec<_> = spots.iter().map(|s| (*s, [230.0, 180.0, 60.0])).collect();
        let way = r.f() * 360.0;
        let cover = hard().then(|| r.f() * 360.0);
        let mut t = IslandTracker::new(arts.clone());
        let mut said = [None; 2];
        let mut ms = 0.0;
        for (i, s) in said.iter_mut().enumerate() {
            let q = (p.0 + way.to_radians().sin() * 20.0 * i as f64, p.1 - way.to_radians().cos() * 20.0 * i as f64);
            let mm = drawn(&art, q, &How { zoom: exact::ISLAND, ui, cone: r.f() * 360.0, icons: icons.clone(), behind: (150.0, n as i64), cover });
            CLOCK.set(Some(1000.0 + 0.3 * i as f64));
            let begun = Instant::now();
            *s = t.locate(&mm, &isl, ui, i > 0 || !t.tracking()).map(|a| (a.0 - q.0).hypot(a.1 - q.1) / 3.98);
            ms += begun.elapsed().as_secs_f64() * 1000.0;
            if number("MEASURE_TELL", 0) == n + 1 {
                println!("place {n} look {i} at ({:.0},{:.0}): {:.1?} {}", q.0, q.1, s, t.last_info);
            }
        }
        (n % 2, said, ms / 2.0)
    });
    for (kind, name) in ["near the markers", "anywhere"].iter().enumerate() {
        let mine: Vec<[Option<f64>; 2]> = found.iter().filter(|f| f.0 == kind).map(|f| f.1).collect();
        println!("  found anew {name} ({:.0} ms a look):", found.iter().map(|f| f.2).sum::<f64>() / found.len().max(1) as f64);
        tell_found(&[(0, mine)], 5.0);
    }
}

/// `MEASURE_BUNDLES=1`: which Sanctums' levels each of the installed game's level bundles holds (game_layouts.rs).
fn bundles() -> Option<crate::game_layouts::Levels> {
    (number("MEASURE_BUNDLES", 0) > 0).then(|| crate::game_layouts::Levels::read(None).expect("MEASURE_BUNDLES needs the installed game"))
}

/// The layouts the minimap chooses among for a walk through `l` on a difficulty with `pool`, and those beside them that
/// can't win: with `levels`, only the Sanctums of the bundle the game's log would name for `l` (engine/guess.rs).
fn narrowed(db: &LayoutDb, levels: Option<&crate::game_layouts::Levels>, l: &Layout, pool: &[Layout]) -> (Vec<Layout>, Vec<Layout>) {
    let Some(scenes) = levels.and_then(|v| v.bundles.values().find(|b| b.1.contains(&l.scene))).map(|b| &b.1) else {
        return (pool.to_vec(), db.candidates(None).into_iter().filter(|c| !pool.iter().any(|x| x.number == c.number)).cloned().collect());
    };
    let candidates: Vec<Layout> = pool.iter().filter(|c| scenes.contains(&c.scene)).cloned().collect();
    let beside = db.layouts.iter().filter(|c| !c.is_island() && scenes.contains(&c.scene) && !candidates.iter().any(|x| x.number == c.number)).cloned().collect();
    (candidates, beside)
}

/// The colours' rounds from the door on, every one written out, for choosing what a win takes away from the engine: a
/// round every `MEASURE_EVERY_MS` (100) for `MEASURE_SECONDS` (6). An `r,` line a round: the difficulty, the walk, the
/// right layout, the round, the best layout with how far off it is (in all, where it has art), how much of the minimap
/// is its map and how it holds; the next one and how far off; whether the best is a candidate; how far the right one's
/// place is off the true one (art px) and how far off its map is; how far the player has come from the door (art px).
fn rounds(db: &Arc<LayoutDb>, arts: &Arc<MapArtCache>) {
    use std::fmt::Write;
    let every = number("MEASURE_EVERY_MS", 100) as f64 / 1000.0;
    let count = (number("MEASURE_SECONDS", 6) as f64 / every).ceil() as usize;
    let walks = number("MEASURE_WALKS", 1);
    let without = number("MEASURE_WITHOUT", 0) > 0;
    let only = std::env::var("MEASURE_DIFFICULTY").unwrap_or_default();
    for difficulty in ["Normal", "Hard", "Nightmare", "Chaos"].into_iter().filter(|d| only.is_empty() || only.contains(d)) {
        let pool: Vec<Layout> = db.candidates(Some(difficulty)).into_iter().cloned().collect();
        let levels = bundles();
        let lines = each(pool.len() * walks, |n| {
            let l = &pool[n % pool.len()];
            let mut r = Rnd::new(n + 20_000);
            let art = world(arts.get(l, 0).unwrap());
            let door = |l: &Layout| l.orange().map(|o| (o.img[0], o.img[1]));
            let Some(start) = door(l) else { return String::new() };
            // MEASURE_BUNDLES=1: only the Sanctums of the bundle the game's log would name for this one
            let (candidates, beside) = narrowed(db, levels.as_ref(), l, &pool);
            if candidates.len() + beside.len() < 2 {
                return format!("c,{difficulty},{n},{}\n", l.number);
            }
            let path = walk(&art.floor_binary(), start, count, 5.0 * 6.12 * every, &mut r);
            let icons = marks(&path, &mut r);
            let bright = 30.0 + 120.0 * r.f();
            let cover = hard().then(|| r.f() * 360.0);
            let live: Vec<(i64, Layout, Guess)> = candidates.iter().filter(|c| !without || c.number != l.number).map(|l| {
                let mut t = MinimapTracker::new(arts.clone());
                t.colours = false;
                CLOCK.set(Some(1000.0));
                if let Some(d) = door(l) {
                    t.seed(d);
                }
                (l.number, l.clone(), Arc::new(Mutex::new((t, vec![]))))
            }).collect();
            let others: Vec<(Layout, P2)> = beside.iter().filter(|c| c.number != l.number).filter_map(|l| Some((l.clone(), door(l)?))).collect();
            let ev = Mutex::new(Evidence::default());
            let mut out = String::new();
            let mut turn = r.f() * 360.0;
            for (k, p) in path.iter().enumerate() {
                CLOCK.set(Some(1000.0 + every * k as f64));
                // the camera turns as a player turns it: up to 90 degrees a second, now and then
                turn += (r.f() - 0.5) * 180.0 * every;
                let mm = drawn(&art, *p, &How { zoom: exact::SANCTUM, ui: 1.0, cone: turn.rem_euclid(360.0), icons: icons.clone(), behind: (bright, (n * 100 + k) as i64), cover });
                let _ = guess::colours_round(&live, &others, &ev, arts, &mm, 1.0);
                let e = ev.lock().unwrap();
                let came = (p.0 - path[0].0).hypot(p.1 - path[0].1);
                let Some((b, f)) = e.fits.first() else {
                    let _ = writeln!(out, "r,{difficulty},{n},{},{k},0,,,,,,,,,,{came:.0}", l.number);
                    continue;
                };
                let next = e.fits.get(1).map_or((0, 99.0), |x| (x.0, x.1.off));
                let right = e.fits.iter().find(|x| x.0 == l.number).map_or((999.0, 99.0), |x| ((x.1.at.0 - p.0).hypot(x.1.at.1 - p.1), x.1.off));
                let _ = writeln!(out, "r,{difficulty},{n},{},{k},{b},{:.2},{:.2},{:.2},{:.2},{},{:.2},{},{:.1},{:.2},{came:.0}", l.number, f.off, f.over, f.share, f.held, next.0, next.1, u8::from(live.iter().any(|x| x.0 == *b)), right.0, right.1);
            }
            out
        });
        lines.iter().for_each(|l| print!("{l}"));
    }
}

/// From the minimap first showing to the layout known, in seconds as the engine's clock has them: looks come 15 a
/// second; a round starts on the first look after the last round is done (and, when that one said to wait, 0.6 s after
/// it began); it takes `MEASURE_FIRST_MS` (the first one, 80) or `MEASURE_COST_MS` (40), as measured by `guess_cost`;
/// the layout is known when the round that wins is done. `MEASURE_BUNDLES=1`: with the level bundle the game's log
/// names (0 s where it holds one Sanctum). `MEASURE_AS_1020=1`: as 1.0.20 did it: a round every 0.6 s, each map searched
/// 130 px around (give it that version's costs). `MEASURE_WITHOUT=1`: the right layout is none of them;
/// `MEASURE_CAUTIOUS=1`: as with a Sanctum the maps lack.
fn known(db: &Arc<LayoutDb>, arts: &Arc<MapArtCache>) {
    const LOOKS: f64 = 15.0;
    let as_1020 = number("MEASURE_AS_1020", 0) > 0;
    let (first, cost) = (number("MEASURE_FIRST_MS", 80) as f64 / 1000.0, number("MEASURE_COST_MS", 40) as f64 / 1000.0);
    let (walks, seconds) = (number("MEASURE_WALKS", 1), number("MEASURE_SECONDS", 60));
    let (without, cautious) = (number("MEASURE_WITHOUT", 0) > 0, number("MEASURE_CAUTIOUS", 0) > 0);
    let only = std::env::var("MEASURE_DIFFICULTY").unwrap_or_default();
    let levels = bundles();
    // as on a screen where the colours have pinned a place (they have on the island, before any Sanctum): then the
    // shapes don't choose a layout. 1.0.20 let them. `MEASURE_PROVEN=0`: as before any place was pinned
    let proven = !as_1020 && number("MEASURE_PROVEN", 1) > 0;
    crate::vision::prove_colours(proven);
    println!("the layout known{}{}{}{}{}, set {}: the first round {:.0} ms, the others {:.0} ms", if as_1020 { " as 1.0.20 did it" } else { "" }, if levels.is_some() { ", the level bundle named" } else { "" }, if without { ", the right layout left out" } else { "" }, if cautious { ", cautious" } else { "" }, if proven { "" } else { ", the shapes choosing too" }, number("MEASURE_SET", 0), first * 1000.0, cost * 1000.0);
    for difficulty in ["Normal", "Hard", "Nightmare", "Chaos"].into_iter().filter(|d| only.is_empty() || only.contains(d)) {
        let pool: Vec<Layout> = db.candidates(Some(difficulty)).into_iter().cloned().collect();
        // (the layout walked, the one taken or 0, when, rounds played, how many the minimap chose among)
        let all = each(pool.len() * walks, |n| {
            let l = &pool[n % pool.len()];
            let mut r = Rnd::new(n + 20_000);
            let art = world(arts.get(l, 0).unwrap());
            let door = |l: &Layout| l.orange().map(|o| (o.img[0], o.img[1]));
            let Some(start) = door(l) else { return (l.number, 0, -1.0, 0, 0) };
            let (candidates, beside) = narrowed(db, levels.as_ref(), l, &pool);
            // by the bundle alone, before the loading screen goes
            if candidates.len() == 1 && beside.is_empty() && !without {
                return (l.number, l.number, 0.0, 0, 1);
            }
            guess::AS_1020.set(as_1020);
            let path = walk(&art.floor_binary(), start, seconds * LOOKS as usize, 5.0 * 6.12 / LOOKS, &mut r);
            let icons = marks(&path, &mut r);
            let bright = 30.0 + 120.0 * r.f();
            let cover = hard().then(|| r.f() * 360.0);
            // the camera turns as a player turns it: up to 90 degrees a second
            let mut turn = r.f() * 360.0;
            let turns: Vec<f64> = path.iter().map(|_| { turn += (r.f() - 0.5) * 180.0 / LOOKS; turn.rem_euclid(360.0) }).collect();
            let mut live: Vec<(i64, Layout, Guess)> = candidates.iter().filter(|c| !without || c.number != l.number).map(|l| {
                let mut t = MinimapTracker::new(arts.clone());
                t.colours = false;
                CLOCK.set(Some(1000.0));
                if let Some(d) = door(l) {
                    t.seed(d);
                }
                (l.number, l.clone(), Arc::new(Mutex::new((t, vec![]))))
            }).collect();
            let mut others: Vec<(Layout, P2)> = beside.iter().filter(|c| c.number != l.number).filter_map(|l| Some((l.clone(), door(l)?))).collect();
            let ev = Mutex::new(Evidence { cautious, ..Evidence::default() });
            let among = live.len();
            let (mut t, mut rounds) = (0.0f64, 0usize);
            loop {
                // the first look at or after `t`
                let k = (t * LOOKS - 1e-9).ceil().max(0.0) as usize;
                if k >= path.len() {
                    return (l.number, 0, -1.0, rounds, among);
                }
                let begun = k as f64 / LOOKS;
                CLOCK.set(Some(1000.0 + begun));
                let mm = drawn(&art, path[k], &How { zoom: exact::SANCTUM, ui: 1.0, cone: turns[k], icons: icons.clone(), behind: (bright, (n * 100 + k) as i64), cover });
                let round = guess::play_round(&live, &others, &ev, arts, &mm, 1.0);
                rounds += 1;
                live.retain(|x| !round.prune.contains(&x.0));
                // a layout of another difficulty as far ahead as a winner: every layout is tried from here on
                if round.other.is_some() && !as_1020 {
                    for (o, d) in others.drain(..) {
                        let mut t = MinimapTracker::new(arts.clone());
                        t.colours = false;
                        t.seed(d);
                        live.push((o.number, o, Arc::new(Mutex::new((t, vec![])))));
                    }
                }
                let done = begun + if rounds == 1 { first } else { cost };
                if round.won != 0 {
                    return (l.number, round.won, done, rounds, among);
                }
                t = done.max(begun + if round.quick && !as_1020 { 0.0 } else { 0.6 });
            }
        });
        let mut took: Vec<f64> = all.iter().filter(|a| a.1 == a.0).map(|a| a.2).collect();
        took.sort_by(f64::total_cmp);
        let at = |p: f64| if took.is_empty() { f64::NAN } else { took[((took.len() - 1) as f64 * p) as usize] };
        let wrong: Vec<String> = all.iter().filter(|a| a.1 != 0 && a.1 != a.0).map(|a| format!("{} said {} after {:.2} s", a.0, a.1, a.2)).collect();
        let within = |s: f64| took.iter().filter(|t| **t <= s).count();
        println!(
            "  {difficulty}: {} walks, chosen among {:.1} layouts on average; right {}: at once (the bundle alone) {}, within 0.25 s {}, 0.5 s {}, 1 s {}, 2 s {}; {:.2} s usually, {:.2} s for 9 of 10, {:.2} s at most; WRONG {} {}; none in {seconds} s {}",
            all.len(),
            all.iter().map(|a| a.4 as f64).sum::<f64>() / all.len().max(1) as f64,
            took.len(),
            all.iter().filter(|a| a.1 == a.0 && a.3 == 0).count(),
            within(0.25),
            within(0.5),
            within(1.0),
            within(2.0),
            at(0.5),
            at(0.9),
            at(1.0),
            wrong.len(),
            wrong.join(", "),
            all.iter().filter(|a| a.1 == 0).count()
        );
        if number("MEASURE_TELL", 0) > 0 {
            all.iter().for_each(|a| println!("    k,{difficulty},{},{},{:.2},{},{}", a.0, a.1, a.2, a.3, a.4));
        }
    }
}

/// The layout worked out from the door on, a round every 0.6 s.
fn guesses(db: &Arc<LayoutDb>, arts: &Arc<MapArtCache>) {
    const ROUNDS: usize = 100;
    let walks = number("MEASURE_WALKS", 1);
    if number("MEASURE_OTHER", 0) > 0 {
        // the difficulty read wrong: none of the candidates is right, but the right one is among the others
        let all = each(60 * walks, |n| {
            let named = ["Normal", "Hard", "Nightmare"][n % 3];
            let candidates: Vec<Layout> = db.candidates(Some(named)).into_iter().cloned().collect();
            let rest: Vec<Layout> = db.candidates(None).into_iter().filter(|l| !candidates.iter().any(|c| c.number == l.number)).cloned().collect();
            let l = &rest[n * 7 % rest.len()];
            let mut r = Rnd::new(n + 30_000);
            let art = world(arts.get(l, 0).unwrap());
            let door = |l: &Layout| l.orange().map(|o| (o.img[0], o.img[1]));
            let path = walk(&art.floor_binary(), door(l).unwrap(), 17, 5.0 * 6.12 * 0.6, &mut r);
            let live: Vec<(i64, Layout, Guess)> = candidates.iter().map(|l| {
                let mut t = MinimapTracker::new(arts.clone());
                t.colours = false;
                CLOCK.set(Some(1000.0));
                if let Some(d) = door(l) {
                    t.seed(d);
                }
                (l.number, l.clone(), Arc::new(Mutex::new((t, vec![]))))
            }).collect();
            let others: Vec<(Layout, P2)> = rest.iter().filter_map(|l| Some((l.clone(), door(l)?))).collect();
            let ev = Mutex::new(Evidence::default());
            // the 10 s until every layout is tried
            path.iter().enumerate().find_map(|(k, p)| {
                let mm = drawn(&art, *p, &How { zoom: exact::SANCTUM, ui: 1.0, cone: r.f() * 360.0, icons: vec![], behind: (80.0, (n * 100 + k) as i64), cover: None });
                guess::colours_round(&live, &others, &ev, arts, &mm, 1.0).filter(|w| *w != 0).map(|w| (named, l.number, w, k + 1))
            })
        });
        println!("the difficulty read wrong, 10 s: {} of {} took a wrong layout by the colours {:?}", all.iter().flatten().count(), all.len(), all.iter().flatten().collect::<Vec<_>>());
        return;
    }
    let only = std::env::var("MEASURE_DIFFICULTY").unwrap_or_default();
    for difficulty in ["Normal", "Hard", "Nightmare", "Chaos"].into_iter().filter(|d| only.is_empty() || only.contains(d)) {
        let candidates: Vec<Layout> = db.candidates(Some(difficulty)).into_iter().cloned().collect();
        if candidates.len() < 2 {
            continue;
        }
        let all = each(candidates.len() * walks, |n| {
            let l = &candidates[n % candidates.len()];
            let mut r = Rnd::new(n + 20_000);
            let art = world(arts.get(l, 0).unwrap());
            let Some(start) = l.orange().map(|d| (d.img[0], d.img[1])) else { return (l.number, [(0, 0), (0, 0)], [0.0; 2], [0; 6]) };
            // 5 m a second, with stops to open chests
            let path = walk(&art.floor_binary(), start, ROUNDS, 5.0 * 6.12 * 0.6, &mut r);
            let icons = marks(&path, &mut r);
            let bright = 30.0 + 120.0 * r.f();
            let pictures: Vec<Mat> = path.iter().enumerate().map(|(k, p)| drawn(&art, *p, &How { zoom: exact::SANCTUM, ui: 1.0, cone: r.f() * 360.0, icons: icons.clone(), behind: (bright, (n * 100 + k) as i64), cover: None })).collect();
            let mut out = [(0usize, 0i64); 2];
            let mut ms = [0.0; 2];
            // after a wrong layout is taken: looks, with a place said; with the drop rule: said, said off the true place,
            // looks until dropped, dropped
            let mut after = [0usize; 6];
            for (i, shapes_only) in [false, true].into_iter().enumerate().take(if number("MEASURE_QUICK", 0) > 0 { 1 } else { 2 }) {
                // MEASURE_WITHOUT=1: the right layout is none of the candidates, as in a Sanctum newer than the maps here
                let without = number("MEASURE_WITHOUT", 0) > 0;
                let mut live: Vec<(i64, Layout, Guess)> = candidates.iter().filter(|c| !without || c.number != l.number).map(|l| {
                    let mut t = MinimapTracker::new(arts.clone());
                    t.colours = false;
                    CLOCK.set(Some(1000.0));
                    if let Some(o) = l.orange() {
                        t.seed((o.img[0], o.img[1]));
                    }
                    (l.number, l.clone(), Arc::new(Mutex::new((t, vec![]))))
                }).collect();
                let others: Vec<(Layout, P2)> = db.candidates(None).into_iter().filter(|c| c.number != l.number && !candidates.iter().any(|x| x.number == c.number)).filter_map(|l| Some((l.clone(), l.orange().map(|o| (o.img[0], o.img[1]))?))).collect();
                // MEASURE_CAUTIOUS=1: as when the game's pools name a Sanctum these maps lack (LayoutDb::unmapped)
                let ev = Mutex::new(Evidence { shapes_only, cautious: number("MEASURE_CAUTIOUS", 0) > 0, ..Evidence::default() });
                let begun = Instant::now();
                let mut rounds = 0;
                let after = &mut after;
                for (k, mm) in pictures.iter().enumerate() {
                    CLOCK.set(Some(1000.0 + 0.6 * k as f64));
                    let round = guess::play_round(&live, &others, &ev, arts, mm, 1.0);
                    rounds += 1;
                    live.retain(|x| !round.prune.contains(&x.0));
                    if round.won != 0 {
                        // a wrong layout taken: what its map then says of where the player is, to the end of the walk
                        if round.won != l.number && let Some((_, wrong, g)) = live.iter().find(|x| x.0 == round.won) {
                            let mut t = MinimapTracker::new(arts.clone());
                            if let Some(p) = g.lock().unwrap().0.last_position() {
                                t.seed(p);
                            }
                            // S a place said, N its colours fit nowhere, A fits but not told apart, L too little to go by
                            let mut told = String::new();
                            let mut disproof = guess::Disproof::default();
                            // where the two layouts are built alike the wrong one's map is right, moved by the way from door to door
                            let door = |l: &Layout| l.orange().map_or((0.0, 0.0), |o| (o.img[0], o.img[1]));
                            let moved = (door(wrong).0 - door(l).0, door(wrong).1 - door(l).1);
                            for (j, mm) in pictures.iter().enumerate().skip(k + 1) {
                                CLOCK.set(Some(1000.0 + 0.6 * j as f64));
                                after[0] += 1;
                                let place = t.locate(mm, wrong, 1.0);
                                let said = place.is_some();
                                after[1] += usize::from(said);
                                // (the same, with the layout dropped once it is disproven)
                                if after[5] == 0 {
                                    after[2] += usize::from(said);
                                    after[3] += usize::from(place.is_some_and(|q| (q.0 - moved.0 - path[j].0).hypot(q.1 - moved.1 - path[j].1) > 3.0 * 6.12));
                                    if (said || !t.last_info.starts_with("minimap: too little")) && disproof.look(0.6, said, t.fits_in_three, (t.fit_note.0, t.fit_note.1), t.last_info.contains("fit nowhere")) {
                                        after[5] = 1;
                                        after[4] += j - k;
                                    }
                                }
                                told.push(if said { 'S' } else if t.last_info.contains("fit nowhere") { 'N' } else if t.last_info.contains("not told apart") { 'A' } else { 'L' });
                                if !said {
                                    told.push_str(&format!("{:.1},{:.1},{:.2},{:.1};", t.fits_in_three.unwrap_or(-1.0).min(99.0), t.fit_note.0.min(99.0), t.fit_note.1, t.fit_note.2));
                                }
                            }
                            if number("MEASURE_WINS", 0) > 0 {
                                println!("  after,{},{},{told}", l.number, round.won);
                            }
                        }
                        if without || number("MEASURE_WINS", 0) > 0 {
                            let s = ev.lock().unwrap().said;
                            println!("  win,{},{},{},{:.2},{:.2},{:.2}", l.number, round.won, k + 1, s.0, s.1, s.2);
                        }
                        out[i] = (k + 1, round.won);
                        break;
                    }
                }
                ms[i] = begun.elapsed().as_secs_f64() * 1000.0 / f64::from(rounds.max(1));
            }
            (l.number, out, ms, after)
        });
        println!("the layout, {difficulty}: {} candidates, {} walks", candidates.len(), all.len());
        let sum = |i: usize| all.iter().map(|a| a.3[i]).sum::<usize>();
        let (looks, said, taken) = (sum(0), sum(1), all.iter().filter(|a| a.3[0] > 0).count());
        if looks > 0 {
            println!("  on a wrong layout once taken: a place said at {said} of {looks} looks ({:.0}%)", 100.0 * said as f64 / looks as f64);
            println!("  ...dropped once disproven: a place said at {} of {looks} looks ({:.0}%), {} of them off the true place ({:.1}%); {} of {taken} dropped, after {:.1} s on average", sum(2), 100.0 * sum(2) as f64 / looks as f64, sum(3), 100.0 * sum(3) as f64 / looks as f64, sum(5), 0.6 * sum(4) as f64 / sum(5).max(1) as f64);
        }
        for (i, name) in ["colours", "shapes"].iter().enumerate().rev() {
            let mut took: Vec<f64> = all.iter().filter(|a| a.1[i].1 == a.0).map(|a| a.1[i].0 as f64 * 0.6).collect();
            took.sort_by(f64::total_cmp);
            let wrong: Vec<String> = all.iter().filter(|a| a.1[i].1 != 0 && a.1[i].1 != a.0).map(|a| format!("{} said {} after {:.1} s", a.0, a.1[i].1, a.1[i].0 as f64 * 0.6)).collect();
            let at = |p: f64| if took.is_empty() { f64::NAN } else { took[((took.len() - 1) as f64 * p) as usize] };
            println!("  {name}: right {} after {:.1} s usually, {:.1} s for 9 of 10, {:.1} s at most; WRONG {} {}; none {}; {:.0} ms a round", took.len(), at(0.5), at(0.9), at(1.0), wrong.len(), wrong.join(", "), all.iter().filter(|a| a.1[i].1 == 0).count(), all.iter().map(|a| a.2[i]).sum::<f64>() / all.len() as f64);
        }
    }
}

/// A run recorded with `record_minimap` (settings.json) played back through the trackers: `MEASURE_RECORD` its folder,
/// `MEASURE_LAYOUT` the Sanctum it is of (0: the island). There is no truth to compare with: what is told is how often a
/// place is said, why not, and whether the places said follow one another as a player can move (no faster than 16 m
/// a second). Keep none of the pictures.
#[test]
#[ignore]
fn replay() {
    let (Ok(dir), Ok(from)) = (std::env::var("ALOGS_SANCTUM_ASSETS"), std::env::var("MEASURE_RECORD")) else { return };
    let db = Arc::new(LayoutDb::load(std::path::Path::new(&dir)).unwrap());
    let arts = Arc::new(MapArtCache::new(db.clone()));
    let mut files: Vec<(f64, std::path::PathBuf)> = std::fs::read_dir(from).unwrap().flatten().filter_map(|e| {
        let p = e.path();
        Some((p.file_stem()?.to_str()?.parse::<f64>().ok()? / 1000.0, p))
    }).collect();
    files.sort_by(|a, b| a.0.total_cmp(&b.0));
    let number_of = number("MEASURE_LAYOUT", 0) as i64;
    let layout = if number_of == 0 { db.island().cloned() } else { db.by_number(number_of).cloned() }.expect("no such layout");
    let metre = if layout.is_island() { 3.98 } else { 6.12 };
    let (mut sanctum, mut island) = (MinimapTracker::new(arts.clone()), IslandTracker::new(arts.clone()));
    let (mut said, mut jumps, mut longest, mut ms) = (0usize, 0usize, 0.0f64, 0.0f64);
    let mut last: Option<(f64, P2)> = None;
    let mut whys: std::collections::HashMap<String, usize> = Default::default();
    for (k, (t, file)) in files.iter().enumerate() {
        let Some(p) = crate::vision::imread(file) else { continue };
        let mm = if p.c == 4 { crate::cv::bgra2bgr(&p) } else { p };
        let ui = mm.w as f64 / 210.0;
        CLOCK.set(Some(1000.0 + t));
        let begun = Instant::now();
        let place = if layout.is_island() {
            island.locate(&mm, &layout, ui, !island.tracking() && k % 18 == 0)
        } else {
            if k == 0 && let Some(d) = layout.orange() {
                sanctum.seed((d.img[0], d.img[1]));
            }
            sanctum.locate(&mm, &layout, ui)
        };
        ms += begun.elapsed().as_secs_f64() * 1000.0;
        let info = if layout.is_island() { &island.last_info } else { &sanctum.last_info };
        match place {
            Some(at) => {
                said += 1;
                if let Some((t0, was)) = last
                    && (at.0 - was.0).hypot(at.1 - was.1) / metre > 16.0 * (t - t0).max(0.05) + 3.0
                {
                    jumps += 1;
                    println!("  jump at {t:.2} s: {:.1} m in {:.2} s: {info}", (at.0 - was.0).hypot(at.1 - was.1) / metre, t - t0);
                }
                last = Some((*t, at));
            }
            None => {
                longest = longest.max(t - last.map_or(files[0].0, |l| l.0));
                *whys.entry(info.split(['(', ',']).next().unwrap_or("").trim().to_string()).or_default() += 1;
            }
        }
        if number("MEASURE_TELL", 0) > 0 && k % 15 == 0 {
            println!("  {t:.2} s: {place:.0?} {info}");
        }
    }
    let mut whys: Vec<_> = whys.into_iter().collect();
    whys.sort_by_key(|w| std::cmp::Reverse(w.1));
    println!("{} looks over {:.0} s of {}: a place said at {:.1}%, {jumps} jumps no player can make, longest without a place {longest:.1} s; {:.2} ms a look", files.len(), files.last().map_or(0.0, |f| f.0 - files[0].0), layout.title(), 100.0 * said as f64 / files.len().max(1) as f64, ms / files.len().max(1) as f64);
    println!("  nothing said: {}", whys.iter().map(|(w, n)| format!("{n} x {w}")).collect::<Vec<_>>().join("; "));
}

/// By hand: what following costs in the matcher itself, on one thread at 4K, to be taken alone: the minimap read
/// (Look::new) and the place fitted a step on from where the player was (Look::expected in a Sanctum, Look::expected_on
/// on the island, as their trackers follow a pinned place), along a ride with a stop in it. A change to the matcher is
/// held against this.
#[test]
#[ignore]
fn fit_cost() {
    let Ok(dir) = std::env::var("ALOGS_SANCTUM_ASSETS") else { return };
    let db = Arc::new(LayoutDb::load(std::path::Path::new(&dir)).unwrap());
    let arts = Arc::new(MapArtCache::new(db.clone()));
    let mut r = Rnd::new(4242);
    let ui = 2.0;
    // the pictures of a ride, each with where the player was the look before and is now, in the sheet's pixels
    let ride = |art: &MapArt, path: &[P2], zoom: f64, by: f64, r: &mut Rnd| -> Vec<(Mat, P2, P2)> {
        let mut turn = 0.0;
        let mut looks = vec![];
        for (k, w) in path.windows(2).enumerate() {
            turn += (r.f() - 0.5) * 24.0;
            let mm = drawn(art, w[1], &How { zoom, ui, cone: f64::rem_euclid(turn, 360.0), icons: vec![], behind: (120.0, k as i64 / 5), cover: None });
            looks.push((mm, (w[0].0 * by, w[0].1 * by), (w[1].0 * by, w[1].1 * by)));
        }
        looks
    };
    let time = |name: &str, sheet: &exact::Sheet, zoom: f64, on: bool, looks: &[(Mat, P2, P2)]| {
        let (mut read, mut fit, mut right) = (vec![], vec![], 0);
        for pass in 0..5 {
            for (mm, was, is) in looks {
                let t0 = Instant::now();
                let look = exact::Look::new(mm, ui, zoom, exact::camera(mm, None));
                let t1 = Instant::now();
                let f = if on { look.expected_on(sheet, *was, 23) } else { look.expected(sheet, *was, 23) };
                let t2 = Instant::now();
                read.push((t1 - t0).as_secs_f64() * 1e6);
                fit.push((t2 - t1).as_secs_f64() * 1e6);
                if pass == 0 && (f.at.0 - is.0).hypot(f.at.1 - is.1) <= 1.0 {
                    right += 1;
                }
            }
        }
        read.sort_by(f64::total_cmp);
        fit.sort_by(f64::total_cmp);
        let at = |v: &[f64], p: f64| v[((v.len() - 1) as f64 * p) as usize];
        println!(
            "  {name}: {} looks; the minimap read {:.0} us usually; the place fitted {:.0} us usually, {:.0} us on average, {:.0} us for 1 of 20; within a pixel of the truth {right} of {}",
            looks.len(), at(&read, 0.5), at(&fit, 0.5), fit.iter().sum::<f64>() / fit.len() as f64, at(&fit, 0.95), looks.len()
        );
    };
    println!("what following costs in the matcher, one thread, a 4K minimap:");
    // a Sanctum's ground level: 20 s at a ride, with a stop of 2 s
    let l = db.candidates(None).into_iter().next().unwrap().clone();
    let art = world(arts.get(&l, 0).unwrap());
    let from = start(&l, &art, 0, &mut r);
    let mut path = walk(&art.floor_binary(), from, 300, 15.0 * 6.12 / 15.0, &mut r);
    path.truncate(300);
    let stop = path[path.len() / 3];
    path.splice(path.len() / 3..path.len() / 3, std::iter::repeat_n(stop, 30));
    let sheet = arts.sheet(&l, 0).unwrap();
    time("in a Sanctum", &sheet, 1.0, false, &ride(&art, &path, exact::SANCTUM, sheet.size, &mut r));
    // the island: from a landing to the nearest entrance at a ride, with a stop of 2 s
    let isl = db.island().unwrap().clone();
    let art = world(arts.get(&isl, 0).unwrap());
    let boat = isl.markers.iter().find(|m| m.kind == "boat").unwrap();
    let from = (boat.img[0], boat.img[1]);
    let to = isl.markers.iter().filter(|m| m.kind.starts_with("entrance")).map(|m| (m.img[0], m.img[1])).min_by(|a, b| (a.0 - from.0).hypot(a.1 - from.1).total_cmp(&(b.0 - from.0).hypot(b.1 - from.1))).unwrap();
    let far = (to.0 - from.0).hypot(to.1 - from.1);
    let mut path: Vec<P2> = (0..300).map(|k| { let d = (k as f64 * 4.0).min(far); (from.0 + (to.0 - from.0) * d / far, from.1 + (to.1 - from.1) * d / far) }).collect();
    let stop = path[60];
    path.splice(60..60, std::iter::repeat_n(stop, 30));
    let sheet = exact::Sheet::whole(arts.get(&isl, 0).unwrap().bgr());
    let looks = ride(&art, &path, exact::ISLAND, 1.0, &mut r);
    time("on the island", &sheet, exact::ISLAND, true, &looks);
    // what a search adds on the island for each place it could tell: the look for a look-alike every third pixel
    // (as a Sanctum's search has it) and the one at every pixel
    let (mut third, mut every, mut search) = (vec![], vec![], vec![]);
    for (mm, _, is) in looks.iter().step_by(7) {
        let look = exact::Look::new(mm, ui, exact::ISLAND, exact::camera(mm, None));
        let t0 = Instant::now();
        std::hint::black_box(look.rival(&sheet, *is));
        let t1 = Instant::now();
        std::hint::black_box(look.rival_closely(&sheet, *is, 30));
        let t2 = Instant::now();
        // (the search it comes after: around where the player may have got to in half a second unseen)
        std::hint::black_box(look.search_around(&sheet, (is.0 + 20.0, is.1 - 15.0), 150));
        third.push((t1 - t0).as_secs_f64() * 1e6);
        every.push((t2 - t1).as_secs_f64() * 1e6);
        search.push(t2.elapsed().as_secs_f64() * 1e6);
    }
    third.sort_by(f64::total_cmp);
    every.sort_by(f64::total_cmp);
    search.sort_by(f64::total_cmp);
    println!(
        "  on the island, a searched place held against the places around it: every third pixel {:.0} us usually, every pixel {:.0} us usually; the search before it (150 px around) {:.0} us usually ({} places)",
        third[third.len() / 2], every[every.len() / 2], search[search.len() / 2], third.len()
    );
}
