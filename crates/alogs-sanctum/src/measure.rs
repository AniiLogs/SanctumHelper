//! How often the player's place and the layout are right, measured by hand: minimaps drawn as the game draws them
//! (exact.rs; checked against real ones, 20 Dec 2026) along made-up walks through every layout and over the island, read
//! by the colours and by the shapes alone as before 1.0.18. Needs Sanctum Helper's Assets:
//!
//! `ALOGS_SANCTUM_ASSETS=<...>/app/SanctumHelper/Assets cargo test --release -p alogs-sanctum --lib measure -- --ignored --nocapture`
//!
//! `MEASURE=sanctum|island|guess` for one of them, `MEASURE_WALKS`, `MEASURE_SECONDS`, `MEASURE_THREADS`.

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

/// The same every time for the same number.
struct Rnd(u64);

impl Rnd {
    fn new(n: usize) -> Rnd {
        let mut r = Rnd((n as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x5555);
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
        for (k, o) in out.iter_mut().enumerate() {
            let scene = h.behind.0 * (1.0 + 0.5 * noise(dx / 40.0 / h.ui, dy / 40.0 / h.ui, h.behind.1 + k as i64)) + 20.0 * noise(dx / 7.0 / h.ui, dy / 7.0 / h.ui, h.behind.1 + 9);
            let map = if a > 0.001 { 0.70 * (c[k] / a + grain * noise(gx * h.zoom / 1.5, gy * h.zoom / 1.5, k as i64)) + [54.5, 50.5, 50.5][k] } else { 0.0 };
            let v = map * a * edge + scene * (1.0 - a * edge);
            let v = icon.map_or(v, |i| i.1[k]);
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
        let far: Vec<usize> = (0..gw * gh).filter(|&i| dist[i] != u32::MAX && (40..260).contains(&dist[i])).collect();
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
    (0..10).map(|_| {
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
    if wants("island") {
        island(&db, &arts);
    }
    if wants("guess") {
        guesses(&db, &arts);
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
        let art = arts.get(l, 0).unwrap();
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
            let mm = drawn(&art, p, &How { zoom, ui, cone: 0.0, icons: icons.clone(), behind: (bright, n as i64) });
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
    let mm = drawn(&arts.get(&layouts[0], 0).unwrap(), door, &How { zoom: exact::SANCTUM, ui: 2.0, cone: 50.0, icons: vec![], behind: (80.0, 1) });
    time("the camera", 100, &mut |_| { std::hint::black_box(exact::camera(&mm, Some(49.0))); });
    time("the colours", 100, &mut |_| { std::hint::black_box(exact::Look::new(&mm, 2.0, 1.0, Some(50.0))); });
    let look = exact::Look::new(&mm, 2.0, 1.0, Some(50.0));
    let at = (door.0 * 0.6, door.1 * 0.6);
    time("a place near by", 100, &mut |_| { std::hint::black_box(look.expected(&sheets[0], at, 10)); });
    time("places 78 px around", 100, &mut |_| { std::hint::black_box(look.places_around(&sheets[0], at, 78)); });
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

/// Through every layout, 15 looks a second, at a run and at a fast ride.
fn sanctums(db: &Arc<LayoutDb>, arts: &Arc<MapArtCache>) {
    let only = number("MEASURE_TELL", 0) as i64;
    let layouts: Vec<Layout> = db.candidates(None).into_iter().filter(|l| only == 0 || l.number == only).cloned().collect();
    let (walks, seconds) = (number("MEASURE_WALKS", 1), number("MEASURE_SECONDS", 30));
    println!("in the Sanctums: {} layouts, {walks} walks each, {seconds} s", layouts.len());
    let all = each(layouts.len() * walks * 2, |n| {
        let l = &layouts[n / 2 % layouts.len()];
        let mut r = Rnd::new(n);
        let art = arts.get(l, 0).unwrap();
        let start = l.orange().map_or((1024.0, 1024.0), |d| (d.img[0], d.img[1]));
        // 6 and 12 m a second (6.12 px a metre)
        let path = walk(&art.floor_binary(), start, seconds * 15, [36.7, 73.4][n % 2] / 15.0, &mut r);
        let icons = marks(&path, &mut r);
        let ui = [1.0, 4.0 / 3.0, 2.0][n / 2 % 3];
        let mut turn = r.f() * 360.0;
        let bright = 30.0 + 120.0 * r.f();
        let mut trackers = [true, false].map(|colours| { let mut t = MinimapTracker::new(arts.clone()); t.colours = colours; t });
        let mut tallies = [Tally::default(), Tally::default()];
        for (k, &p) in path.iter().enumerate() {
            turn += (r.f() - 0.5) * 24.0;
            CLOCK.set(Some(1000.0 + k as f64 / 15.0));
            let mm = drawn(&art, p, &How { zoom: exact::SANCTUM, ui, cone: turn.rem_euclid(360.0), icons: icons.clone(), behind: (bright, n as i64 * 100 + k as i64 / 5) });
            for (t, tally) in trackers.iter_mut().zip(&mut tallies) {
                if k == 0 {
                    t.seed(p);
                }
                let begun = Instant::now();
                let said = t.locate(&mm, l, ui);
                // MEASURE_TELL: one layout told look by look
                if t.colours && number("MEASURE_TELL", 0) == l.number as usize && k % 5 == 0 {
                    println!("{} {k} at ({:.0},{:.0}) said {:.0?}: {}", l.number, p.0, p.1, said.unwrap_or((0.0, 0.0)), t.last_info);
                }
                tally.add(said, p, 6.12, begun.elapsed().as_secs_f64() * 1000.0);
            }
        }
        (n % 2, l.number, tallies)
    });
    for (fast, name) in ["running", "riding"].iter().enumerate() {
        let (mut new, mut old) = (Tally::default(), Tally::default());
        let mut bad = vec![];
        for (_, l, t) in all.iter().filter(|a| a.0 == fast) {
            let far = |t: &Tally| t.offs.iter().filter(|o| **o > 3.0).count() + t.unread;
            if far(&t[0]) > t[0].looks / 50 {
                bad.push(format!("{l} {:.0}% (before {:.0}%)", 100.0 * far(&t[0]) as f64 / t[0].looks as f64, 100.0 * far(&t[1]) as f64 / t[1].looks as f64));
            }
        }
        for (_, _, t) in all.iter().filter(|a| a.0 == fast) {
            for (into, from) in [&mut new, &mut old].into_iter().zip(t) {
                into.join(Tally { offs: from.offs.clone(), shakes: from.shakes.clone(), ..*from });
            }
        }
        old.tell(&format!("{name}, shapes"));
        new.tell(&format!("{name}, colours"));
        println!("    off or unread for more than 2% of a walk: {}", bad.join(", "));
    }
}

/// Over the island: followed, and found anew.
fn island(db: &Arc<LayoutDb>, arts: &Arc<MapArtCache>) {
    let Some(isl) = db.island().cloned() else { return };
    let art = arts.get(&isl, 0).unwrap();
    let (walks, seconds) = (number("MEASURE_WALKS", 1) * 24, number("MEASURE_SECONDS", 30));
    println!("on the island: {walks} walks, {seconds} s");
    let spots: Vec<P2> = isl.markers.iter().map(|m| (m.img[0], m.img[1])).collect();
    let all = each(walks * 2, |n| {
        let mut r = Rnd::new(n + 5000);
        let mut p = spots[(r.f() * spots.len() as f64) as usize];
        // 6 and 15 m a second (4 px a metre)
        let speed = [24.0, 60.0][n % 2] / 15.0;
        let ui = [1.0, 4.0 / 3.0, 2.0][n / 2 % 3];
        let icons: Vec<_> = spots.iter().map(|s| (*s, [230.0, 180.0, 60.0])).collect();
        let (mut way, mut turn) = (r.f() * 360.0, r.f() * 360.0);
        let mut trackers = [true, false].map(|colours| { let mut t = IslandTracker::new(arts.clone()); t.colours = colours; t });
        let mut tallies = [Tally::default(), Tally::default()];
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
            let mm = drawn(&art, p, &How { zoom: exact::ISLAND, ui, cone: turn.rem_euclid(360.0), icons: icons.clone(), behind: (150.0, n as i64 * 100 + k as i64 / 5) });
            for (t, tally) in trackers.iter_mut().zip(&mut tallies) {
                if k == 0 {
                    t.seed(p);
                }
                let begun = Instant::now();
                let said = t.locate(&mm, &isl, ui, false);
                tally.add(said, p, 3.98, begun.elapsed().as_secs_f64() * 1000.0);
            }
        }
        (n % 2, tallies)
    });
    for (fast, name) in ["running", "riding"].iter().enumerate() {
        let (mut new, mut old) = (Tally::default(), Tally::default());
        for (_, t) in all.iter().filter(|a| a.0 == fast) {
            for (into, from) in [&mut new, &mut old].into_iter().zip(t) {
                into.join(Tally { offs: from.offs.clone(), shakes: from.shakes.clone(), ..*from });
            }
        }
        old.tell(&format!("{name}, likeness"));
        new.tell(&format!("{name}, colours"));
    }
    // found anew, from one picture
    let found = each(walks * 4, |n| {
        let mut r = Rnd::new(n + 9000);
        let s = spots[(r.f() * spots.len() as f64) as usize];
        let p = ((s.0 + (r.f() - 0.5) * 900.0).clamp(150.0, 5990.0), (s.1 + (r.f() - 0.5) * 900.0).clamp(150.0, 3940.0));
        let ui = [1.0, 4.0 / 3.0, 2.0][n % 3];
        let icons: Vec<_> = spots.iter().map(|s| (*s, [230.0, 180.0, 60.0])).collect();
        let mm = drawn(&art, p, &How { zoom: exact::ISLAND, ui, cone: r.f() * 360.0, icons, behind: (150.0, n as i64) });
        [true, false].map(|colours| {
            let mut t = IslandTracker::new(arts.clone());
            t.colours = colours;
            CLOCK.set(Some(1000.0));
            let begun = Instant::now();
            let said = t.locate(&mm, &isl, ui, true);
            (said.map(|q| (q.0 - p.0).hypot(q.1 - p.1) / 3.98), begun.elapsed().as_secs_f64() * 1000.0)
        })
    });
    for (i, name) in ["colours", "likeness"].iter().enumerate().rev() {
        let n = found.len() as f64;
        let (right, wrong) = (found.iter().filter(|f| f[i].0.is_some_and(|o| o < 5.0)).count(), found.iter().filter(|f| f[i].0.is_some_and(|o| o >= 5.0)).count());
        println!("  found anew, {name}: right {:.1}%, WRONG {wrong}, not sure {:.1}% of {n}; {:.0} ms", right as f64 * 100.0 / n, (n - (right + wrong) as f64) * 100.0 / n, found.iter().map(|f| f[i].1).sum::<f64>() / n);
    }
}

/// The layout worked out from the door on, a round every 0.6 s.
fn guesses(db: &Arc<LayoutDb>, arts: &Arc<MapArtCache>) {
    const ROUNDS: usize = 100;
    let walks = number("MEASURE_WALKS", 1);
    if number("MEASURE_OTHER", 0) > 0 {
        // the difficulty read wrong: none of the candidates is right, but the right one is among the others
        let all = each(60, |n| {
            let named = ["Normal", "Hard", "Nightmare"][n % 3];
            let candidates: Vec<Layout> = db.candidates(Some(named)).into_iter().cloned().collect();
            let rest: Vec<Layout> = db.candidates(None).into_iter().filter(|l| !candidates.iter().any(|c| c.number == l.number)).cloned().collect();
            let l = &rest[n * 7 % rest.len()];
            let mut r = Rnd::new(n + 30_000);
            let art = arts.get(l, 0).unwrap();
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
                let mm = drawn(&art, *p, &How { zoom: exact::SANCTUM, ui: 1.0, cone: r.f() * 360.0, icons: vec![], behind: (80.0, (n * 100 + k) as i64) });
                guess::colours_round(&live, &others, &ev, arts, &mm, 1.0).filter(|w| *w != 0).map(|w| (named, l.number, w, k + 1))
            })
        });
        println!("the difficulty read wrong, 10 s: {} of {} took a wrong layout by the colours {:?}", all.iter().flatten().count(), all.len(), all.iter().flatten().collect::<Vec<_>>());
        return;
    }
    for difficulty in ["Normal", "Hard", "Nightmare", "Chaos"] {
        let candidates: Vec<Layout> = db.candidates(Some(difficulty)).into_iter().cloned().collect();
        if candidates.len() < 2 {
            continue;
        }
        let all = each(candidates.len() * walks, |n| {
            let l = &candidates[n % candidates.len()];
            let mut r = Rnd::new(n + 20_000);
            let art = arts.get(l, 0).unwrap();
            let Some(start) = l.orange().map(|d| (d.img[0], d.img[1])) else { return (l.number, [(0, 0), (0, 0)], [0.0; 2]) };
            // 5 m a second, with stops to open chests
            let path = walk(&art.floor_binary(), start, ROUNDS, 5.0 * 6.12 * 0.6, &mut r);
            let icons = marks(&path, &mut r);
            let bright = 30.0 + 120.0 * r.f();
            let pictures: Vec<Mat> = path.iter().enumerate().map(|(k, p)| drawn(&art, *p, &How { zoom: exact::SANCTUM, ui: 1.0, cone: r.f() * 360.0, icons: icons.clone(), behind: (bright, (n * 100 + k) as i64) })).collect();
            let mut out = [(0usize, 0i64); 2];
            let mut ms = [0.0; 2];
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
                let ev = Mutex::new(Evidence { shapes_only, ..Evidence::default() });
                let begun = Instant::now();
                let mut rounds = 0;
                for (k, mm) in pictures.iter().enumerate() {
                    CLOCK.set(Some(1000.0 + 0.6 * k as f64));
                    let round = guess::play_round(&live, &others, &ev, arts, mm, 1.0);
                    rounds += 1;
                    live.retain(|x| !round.prune.contains(&x.0));
                    if round.won != 0 {
                        if without {
                            println!("  {} without itself: {} after {} rounds, {:?}", l.number, round.won, k + 1, ev.lock().unwrap().said);
                        }
                        out[i] = (k + 1, round.won);
                        break;
                    }
                }
                ms[i] = begun.elapsed().as_secs_f64() * 1000.0 / f64::from(rounds.max(1));
            }
            (l.number, out, ms)
        });
        println!("the layout, {difficulty}: {} candidates, {} walks", candidates.len(), all.len());
        for (i, name) in ["colours", "shapes"].iter().enumerate().rev() {
            let mut took: Vec<f64> = all.iter().filter(|a| a.1[i].1 == a.0).map(|a| a.1[i].0 as f64 * 0.6).collect();
            took.sort_by(f64::total_cmp);
            let wrong: Vec<String> = all.iter().filter(|a| a.1[i].1 != 0 && a.1[i].1 != a.0).map(|a| format!("{} said {} after {:.1} s", a.0, a.1[i].1, a.1[i].0 as f64 * 0.6)).collect();
            let at = |p: f64| if took.is_empty() { f64::NAN } else { took[((took.len() - 1) as f64 * p) as usize] };
            println!("  {name}: right {} after {:.1} s usually, {:.1} s for 9 of 10, {:.1} s at most; WRONG {} {}; none {}; {:.0} ms a round", took.len(), at(0.5), at(0.9), at(1.0), wrong.len(), wrong.join(", "), all.iter().filter(|a| a.1[i].1 == 0).count(), all.iter().map(|a| a.2[i]).sum::<f64>() / all.len() as f64);
        }
    }
}
