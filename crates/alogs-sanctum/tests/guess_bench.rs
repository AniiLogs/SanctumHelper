//! By hand: how fast and how surely the minimap guess picks the layout, the score margin alone (as before 0.1.40 B2)
//! against the margin or where-they-differ evidence (guess.rs), on minimaps made from the real map art along walks
//! from the entrance. Needs Sanctum Helper's Assets (layouts.json and maps/, git-ignored):
//!
//! `ALOGS_SANCTUM_ASSETS=<...>/SanctumHelper/app/SanctumHelper/Assets cargo test --release -p alogs-sanctum --test guess_bench -- --ignored --nocapture`
//!
//! Optional: `GUESS_TRUE=39` (one layout as the truth), `GUESS_DIFFICULTY=Chaos`, `GUESS_WALKS=4`,
//! `GUESS_REVEAL=60` (art px the fog clears around the player), `GUESS_STEP=20` (art px walked per 0.6 s round).

use alogs_sanctum::cv::Mat;
use alogs_sanctum::engine::guess::{self, Evidence, Guess, WIN_MARGIN, WIN_SCORE};
use alogs_sanctum::layout_db::{Layout, LayoutDb};
use alogs_sanctum::vision::{MapArtCache, MinimapTracker};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const CELL: usize = 4;
const N: usize = 210;
const SCALE: f64 = 0.6;
const ROUNDS: usize = 150;

fn env_or<T: std::str::FromStr>(k: &str, d: T) -> T {
    std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d)
}

struct Rng(u64);
impl Rng {
    fn next(&mut self, n: usize) -> usize {
        // splitmix64
        self.0 = self.0.wrapping_add(0x9E3779B97F4A7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
        ((z ^ (z >> 31)) as usize) % n.max(1)
    }
}

/// A walk on the layout's ground floor from its orange room: to random places 60-200 cells away, along shortest paths.
fn walk(floor: &Mat, start: (f64, f64), steps: usize, step: f64, rng: &mut Rng) -> Vec<(f64, f64)> {
    let (gw, gh) = (floor.w / CELL, floor.h / CELL);
    let ok = |x: usize, y: usize| floor.data[(y * CELL + CELL / 2) * floor.w + x * CELL + CELL / 2] != 0;
    let mut cur = ((start.0 as usize / CELL).min(gw - 1), (start.1 as usize / CELL).min(gh - 1));
    if !ok(cur.0, cur.1) {
        // the nearest floor cell
        let mut best = (usize::MAX, cur);
        for y in 0..gh {
            for x in 0..gw {
                if ok(x, y) {
                    let d = x.abs_diff(cur.0).pow(2) + y.abs_diff(cur.1).pow(2);
                    if d < best.0 {
                        best = (d, (x, y));
                    }
                }
            }
        }
        cur = best.1;
    }
    let mut pts = vec![((cur.0 * CELL + CELL / 2) as f64, (cur.1 * CELL + CELL / 2) as f64)];
    let per_cell = step / CELL as f64;
    let mut acc = 0.0;
    while pts.len() < steps {
        // shortest paths from here
        let mut dist = vec![u32::MAX; gw * gh];
        let mut from = vec![usize::MAX; gw * gh];
        let mut q = VecDeque::new();
        dist[cur.1 * gw + cur.0] = 0;
        q.push_back(cur);
        while let Some((x, y)) = q.pop_front() {
            let d = dist[y * gw + x];
            for (dx, dy) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)] {
                let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                if nx < 0 || ny < 0 || nx >= gw as i64 || ny >= gh as i64 {
                    continue;
                }
                let (nx, ny) = (nx as usize, ny as usize);
                if ok(nx, ny) && dist[ny * gw + nx] == u32::MAX {
                    dist[ny * gw + nx] = d + 1;
                    from[ny * gw + nx] = y * gw + x;
                    q.push_back((nx, ny));
                }
            }
        }
        let far: Vec<usize> = (0..gw * gh).filter(|&i| (60..200).contains(&dist[i])).collect();
        // GUESS_FIRST=x,y (map-art px): the first leg goes to the reachable spot nearest there
        let first: Option<(usize, usize)> = std::env::var("GUESS_FIRST").ok().and_then(|v| {
            let (x, y) = v.split_once(',')?;
            Some((x.trim().parse::<usize>().ok()? / CELL, y.trim().parse::<usize>().ok()? / CELL))
        });
        let chosen = match first.filter(|_| pts.len() == 1) {
            Some((fx, fy)) => (0..gw * gh).filter(|&i| dist[i] != u32::MAX).min_by_key(|&i| (i % gw).abs_diff(fx).pow(2) + (i / gw).abs_diff(fy).pow(2)),
            None => far.get(rng.next(far.len())).copied(),
        };
        let Some(target) = chosen else { break };
        let mut path = vec![target];
        while let Some(&i) = path.last() {
            let f = from[i];
            if f == usize::MAX {
                break;
            }
            path.push(f);
        }
        path.reverse();
        for &i in &path[1..] {
            acc += 1.0;
            if acc >= per_cell {
                acc -= per_cell;
                pts.push((((i % gw) * CELL + CELL / 2) as f64, ((i / gw) * CELL + CELL / 2) as f64));
                if pts.len() >= steps {
                    break;
                }
            }
        }
        cur = (target % gw, target / gw);
    }
    pts
}

/// Clears the fog in a disc around p (art px).
fn reveal(seen: &mut [bool], w: usize, h: usize, p: (f64, f64), r: f64) {
    let ri = r as i64;
    for dy in -ri..=ri {
        for dx in -ri..=ri {
            if dx * dx + dy * dy > ri * ri {
                continue;
            }
            let (x, y) = (p.0 as i64 + dx, p.1 as i64 + dy);
            if x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h {
                seen[y as usize * w + x as usize] = true;
            }
        }
    }
}

/// The minimap the game would draw at art spot p: the art where explored, the dark panel elsewhere.
fn minimap(bgr: &Mat, seen: &[bool], p: (f64, f64)) -> Mat {
    // `bgr` is the art already shrunk to the minimap's scale (area-averaged, as a game shrinks its map); `seen` is
    // at the art's own size
    let full_w = (bgr.w as f64 / SCALE).round() as usize;
    let full_h = (bgr.h as f64 / SCALE).round() as usize;
    let mut m = Mat::new(N, N, 3);
    m.data.fill(20);
    let (cx, cy) = ((p.0 * SCALE).round() as i64 - (N / 2) as i64, (p.1 * SCALE).round() as i64 - (N / 2) as i64);
    for y in 0..N {
        for x in 0..N {
            let (sx, sy) = (cx + x as i64, cy + y as i64);
            if sx < 0 || sy < 0 || sx as usize >= bgr.w || sy as usize >= bgr.h {
                continue;
            }
            let (ax, ay) = (((sx as f64 + 0.5) / SCALE) as usize, ((sy as f64 + 0.5) / SCALE) as usize);
            if ax < full_w && ay < full_h && seen[ay * full_w + ax] {
                let i = sy as usize * bgr.w + sx as usize;
                m.data[(y * N + x) * 3..(y * N + x) * 3 + 3].copy_from_slice(&bgr.data[i * 3..i * 3 + 3]);
            }
        }
    }
    m
}

/// The old rule: the best average 0.55+ and 0.1 over the next.
fn old_rule(ranked: &[(i64, f64)]) -> i64 {
    match ranked {
        [] => 0,
        [a] => if a.1 >= WIN_SCORE { a.0 } else { 0 },
        [a, b, ..] => if a.1 >= WIN_SCORE && a.1 - b.1 >= WIN_MARGIN { a.0 } else { 0 },
    }
}

#[test]
#[ignore]
fn guess_speed_and_sureness() {
    let Ok(dir) = std::env::var("ALOGS_SANCTUM_ASSETS") else {
        eprintln!("ALOGS_SANCTUM_ASSETS not set: nothing to measure");
        return;
    };
    let db = Arc::new(LayoutDb::load(std::path::Path::new(&dir)).unwrap());
    let arts = Arc::new(MapArtCache::new(db.clone()));
    let diff: String = env_or("GUESS_DIFFICULTY", "Chaos".to_string());
    let cands: Vec<Layout> = db.candidates(Some(&diff)).into_iter().cloned().collect();
    let truths: Vec<i64> = match env_or("GUESS_TRUE", 0i64) {
        0 => cands.iter().map(|l| l.number).collect(),
        n => vec![n],
    };
    let walks: usize = env_or("GUESS_WALKS", 4);
    let reveal_r: f64 = env_or("GUESS_REVEAL", 60.0);
    let step: f64 = env_or("GUESS_STEP", 20.0);
    println!("{diff}: {} candidates, {walks} walks each, fog cleared {reveal_r} px around, {step} px a round", cands.len());
    let (mut old_s, mut new_s, mut old_wrong, mut new_wrong, mut old_none, mut new_none) = (vec![], vec![], 0, 0, 0, 0);
    let (mut round_time, mut ev_time, mut rounds_timed) = (Duration::ZERO, Duration::ZERO, 0u32);
    for &truth in &truths {
        let t = db.by_number(truth).unwrap().clone();
        let art = arts.get(&t, 0).unwrap();
        let floor = art.floor_binary();
        let bgr = art.bgr();
        // GUESS_FLAT=1: the minimap drawn as flat floor on the dark panel (the explored floor only, as the trackers
        // read it), for scores like the game's own minimap gives (0.8-0.9 for the right layout in players' logs)
        let picture = if std::env::var("GUESS_FLAT").is_ok() {
            Mat { w: floor.w, h: floor.h, c: 3, data: floor.data.iter().flat_map(|&f| if f != 0 { [190u8, 196, 200] } else { [20, 20, 20] }).collect() }
        } else {
            (*bgr).clone()
        };
        let shrunk = alogs_sanctum::cv::resize(&picture, 0, 0, SCALE, SCALE, alogs_sanctum::cv::Interp::Area);
        let start = t.orange().map(|r| (r.img[0], r.img[1])).unwrap();
        for wk in 0..walks {
            let mut rng = Rng(1000 + truth as u64 * 31 + wk as u64);
            let path = walk(&floor, start, ROUNDS, step, &mut rng);
            let mut seen = vec![false; bgr.w * bgr.h];
            let live: Vec<(i64, Layout, Guess)> = cands
                .iter()
                .map(|l| {
                    let mut tr = MinimapTracker::new(arts.clone());
                    if let Some(o) = l.orange() {
                        tr.seed((o.img[0], o.img[1]));
                    }
                    (l.number, l.clone(), Arc::new(Mutex::new((tr, vec![]))))
                })
                .collect();
            let mut live = live;
            let ev = Mutex::new(Evidence { shapes_only: true, ..Evidence::default() });
            let (mut old_at, mut new_at) = (None::<(usize, i64)>, None::<(usize, i64, bool)>);
            let mut last_ranked = vec![];
            for (i, &p) in path.iter().enumerate() {
                // the fog clears along the way walked since the last round
                let prev = if i == 0 { p } else { path[i - 1] };
                for k in 0..=4 {
                    let f = k as f64 / 4.0;
                    reveal(&mut seen, bgr.w, bgr.h, (prev.0 + (p.0 - prev.0) * f, prev.1 + (p.1 - prev.1) * f), reveal_r);
                }
                let mm = minimap(&shrunk, &seen, p);
                if let Ok(d) = std::env::var("GUESS_DUMP")
                    && wk == 0
                    && (i == 5 || i == 20)
                {
                    let rgb: Vec<u8> = mm.data.chunks_exact(3).flat_map(|p| [p[2], p[1], p[0]]).collect();
                    let mut e = png::Encoder::new(std::fs::File::create(std::path::Path::new(&d).join(format!("mm-{truth}-{i}.png"))).unwrap(), N as u32, N as u32);
                    e.set_color(png::ColorType::Rgb);
                    e.write_header().unwrap().write_image_data(&rgb).unwrap();
                    let (f, disc) = alogs_sanctum::vision::minimap_floor_1080(&mm, 1.0);
                    let g: Vec<u8> = f.data.iter().zip(&disc.data).map(|(a, b)| if *a != 0 { 255 } else if *b != 0 { 60 } else { 0 }).collect();
                    let mut e = png::Encoder::new(std::fs::File::create(std::path::Path::new(&d).join(format!("floor-{truth}-{i}.png"))).unwrap(), f.w as u32, f.h as u32);
                    e.set_color(png::ColorType::Grayscale);
                    e.write_header().unwrap().write_image_data(&g).unwrap();
                }
                let t0 = Instant::now();
                let r = guess::play_round(&live, &[], &ev, &arts, &mm, 1.0);
                round_time += t0.elapsed();
                ev_time += r.evidence_time;
                rounds_timed += 1;
                live.retain(|x| !r.prune.contains(&x.0));
                if std::env::var("GUESS_TRACE").is_ok() {
                    let e = ev.lock().unwrap();
                    let top: Vec<String> = r.ranked.iter().take(4).map(|x| format!("{}:{:.2}{}", x.0, x.1, e.misfit(x.0).map_or(String::new(), |m| format!("~{:.0}%", m.0 * 100.0)))).collect();
                    let pairs: Vec<String> = r.ranked.iter().take(4).filter(|x| x.0 != truth).map(|x| {
                        let (a, b) = e.tally(truth, x.0);
                        format!("{truth}v{} {a:.0}/{b:.0}", x.0)
                    }).collect();
                    println!("  round {} at ({:.0},{:.0}): {} | {}{}", i + 1, p.0, p.1, top.join(" "), pairs.join(" "), if r.won != 0 { format!(" -> {}", r.won) } else { String::new() });
                }
                if old_at.is_none() {
                    let o = old_rule(&r.ranked);
                    if o != 0 {
                        old_at = Some((i + 1, o));
                    }
                }
                if new_at.is_none() && r.won != 0 {
                    new_at = Some((i + 1, r.won, r.by_evidence));
                }
                last_ranked = r.ranked.clone();
                if old_at.is_some() && new_at.is_some() {
                    break;
                }
            }
            let show = |x: Option<(usize, i64)>| x.map_or("none".to_string(), |(r, n)| format!("{n} after {r} rounds ({:.1} s){}", r as f64 * 0.6, if n == truth { "" } else { "  WRONG" }));
            let ev = ev.lock().unwrap();
            let second: i64 = std::env::var("GUESS_RIVAL").ok().and_then(|v| v.parse().ok()).unwrap_or_else(|| last_ranked.iter().find(|x| x.0 != truth).map(|x| x.0).unwrap_or(0));
            println!(
                "true {truth} walk {wk}: old {} | new {}{} | top {:?} | vs {second}: {:?}",
                show(old_at),
                show(new_at.map(|x| (x.0, x.1))),
                if new_at.is_some_and(|x| x.2) { " by evidence" } else { "" },
                last_ranked.iter().take(3).map(|x| format!("{}:{:.2}", x.0, x.1)).collect::<Vec<_>>(),
                ev.tally(truth, second),
            );
            match old_at {
                Some((r, n)) if n == truth => old_s.push(r as f64 * 0.6),
                Some(_) => old_wrong += 1,
                None => old_none += 1,
            }
            match new_at {
                Some((r, n, _)) if n == truth => new_s.push(r as f64 * 0.6),
                Some(_) => new_wrong += 1,
                None => new_none += 1,
            }
        }
    }
    let med = |v: &mut Vec<f64>| {
        v.sort_by(f64::total_cmp);
        if v.is_empty() { f64::NAN } else { v[v.len() / 2] }
    };
    let (om, nm) = (med(&mut old_s), med(&mut new_s));
    println!("old: right {} (median {om:.1} s, slowest {:.1} s), wrong {old_wrong}, undecided after {ROUNDS} rounds {old_none}", old_s.len(), old_s.last().copied().unwrap_or(f64::NAN));
    println!("new: right {} (median {nm:.1} s, slowest {:.1} s), wrong {new_wrong}, undecided after {ROUNDS} rounds {new_none}", new_s.len(), new_s.last().copied().unwrap_or(f64::NAN));
    println!(
        "a round: {:.1} ms on average, of which the evidence {:.2} ms",
        round_time.as_secs_f64() * 1000.0 / f64::from(rounds_timed.max(1)),
        ev_time.as_secs_f64() * 1000.0 / f64::from(rounds_timed.max(1))
    );
}

/// By hand: each candidate's door rooms (map-art px), to see which layouts share an entrance.
#[test]
#[ignore]
fn door_rooms() {
    let Ok(dir) = std::env::var("ALOGS_SANCTUM_ASSETS") else { return };
    let db = LayoutDb::load(std::path::Path::new(&dir)).unwrap();
    for l in db.candidates(None) {
        let p = |r: Option<&alogs_sanctum::layout_db::Room>| r.map_or("-".to_string(), |r| format!("{} ({:.0},{:.0})", r.prefab, r.img[0], r.img[1]));
        println!("{} {:?}: orange {} | blue {}", l.number, l.difficulties, p(l.orange()), p(l.blue()));
    }
}
