//! By hand (`cargo test --release --test load_costs -- --ignored --nocapture`, with ALOGS_SANCTUM_ASSETS set): what
//! reading the maps costs before anything can be shown or compared, in wall time on one thread.

use alogs_sanctum::cv::{self, Interp};
use alogs_sanctum::exact::Sheet;
use alogs_sanctum::layout_db::LayoutDb;
use alogs_sanctum::vision::{self, MapArt, MapArtCache};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn middle(mut v: Vec<f64>) -> (f64, f64, f64) {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    (v[0], v[v.len() / 2], v[v.len() - 1])
}

#[test]
#[ignore]
fn what_reading_the_maps_costs() {
    let Ok(dir) = std::env::var("ALOGS_SANCTUM_ASSETS") else { return };
    let dir = PathBuf::from(dir);
    // the layouts' data
    let times: Vec<f64> = (0..7).map(|_| { let t = Instant::now(); let _ = LayoutDb::load(&dir).unwrap(); ms(t) }).collect();
    let (least, mid, most) = middle(times);
    println!("layouts.json read: {least:.1} / {mid:.1} / {most:.1} ms (least, middle, most of 7)");
    let db = Arc::new(LayoutDb::load(&dir).unwrap());
    let sanctums: Vec<_> = db.layouts.iter().filter(|l| !l.is_island()).cloned().collect();
    let (mut read, mut art, mut colour, mut sheet, mut floors, mut bytes) = (vec![], vec![], vec![], vec![], 0usize, 0u64);
    for l in &sanctums {
        for floor in 0..LayoutDb::floor_count(l) {
            let path = db.floor_path(l, floor);
            bytes += std::fs::metadata(&path).map_or(0, |m| m.len());
            floors += 1;
            let t = Instant::now();
            let m = vision::imread(&path).unwrap();
            read.push(ms(t));
            let pad = (l.image_size[0] as usize, l.image_size[1] as usize);
            let t = Instant::now();
            let a = MapArt::load(&path, pad).unwrap();
            art.push(ms(t));
            let t = Instant::now();
            let _ = a.bgr();
            colour.push(ms(t));
            let t = Instant::now();
            let _ = Sheet::sanctum(&m);
            sheet.push(ms(t));
        }
    }
    println!("{} Sanctums, {floors} floors, {:.1} MB of pictures", sanctums.len(), bytes as f64 / 1e6);
    for (what, v) in [("a floor's picture read", read), ("its art for the shapes (read + grey)", art), ("its colours on the dark panel (read again)", colour), ("its sheet for the colours (after the read)", sheet)] {
        let all: f64 = v.iter().sum();
        let (least, mid, most) = middle(v);
        println!("  {what}: {least:.1} / {mid:.1} / {most:.1} ms; all of them {all:.0} ms");
    }
    // as the helper asks for them: the sheets of one difficulty's candidates
    for d in ["Normal", "Hard", "Nightmare", "Chaos"] {
        let arts = MapArtCache::new(db.clone());
        let c = db.candidates(Some(d));
        let t = Instant::now();
        c.iter().for_each(|l| { let _ = arts.sheet(l, 0); });
        println!("  the ground sheets of {d}'s {} Sanctums, one after another: {:.0} ms", c.len(), ms(t));
    }
    // the island
    let island = db.island().unwrap().clone();
    let path = db.floor_path(&island, 0);
    let t = Instant::now();
    let m = vision::imread(&path).unwrap();
    println!("the island's picture ({} x {}, {:.1} MB) read: {:.0} ms", m.w, m.h, std::fs::metadata(&path).map_or(0, |m| m.len()) as f64 / 1e6, ms(t));
    // as the helper asks for it: its art, then its colours on the dark panel (what the island's tracker compares with)
    let arts = MapArtCache::new(db.clone());
    let t = Instant::now();
    let a = arts.get(&island, 0).unwrap();
    let got = ms(t);
    let t = Instant::now();
    let full = a.bgr();
    println!("  its art as the helper asks for it: {got:.0} ms; then its colours on the dark panel: {:.0} ms", ms(t));
    let t = Instant::now();
    let _ = alogs_sanctum::exact::Small::new(&full);
    println!("  what a search of all of it needs (a quarter of its size, transformed): {:.0} ms", ms(t));
    let t = Instant::now();
    let _ = Sheet::whole(full.clone());
    println!("  its sheet for the colours: {:.1} ms", ms(t));
    let t = Instant::now();
    let _ = cv::resize(&m, m.w / 2, m.h / 2, 0.0, 0.0, Interp::Area);
    println!("  at half size for the on-screen map (after the read): {:.0} ms", ms(t));
    // (a build from the game keeps it ready at half size: build.rs `half_size`)
    let half = alogs_sanctum::build::half_path(&path);
    if half.exists() {
        let t = Instant::now();
        let h = vision::imread(&half).unwrap();
        println!("  at half size as a build keeps it ({} x {}): read in {:.0} ms", h.w, h.h, ms(t));
    }
    // the icons
    let t = Instant::now();
    let mut n = 0;
    for e in std::fs::read_dir(dir.join("icons")).into_iter().flatten().flatten() {
        n += usize::from(vision::imread(&e.path()).is_some());
    }
    println!("{n} icons read: {:.1} ms", ms(t));
}

/// By hand, with the game installed: what the game's own map pictures weigh as they come out of its files, and how
/// long they take to write and to read back.
#[test]
#[ignore]
fn what_the_games_own_pictures_weigh() {
    use alogs_sanctum::game_layouts::{Game, Manifest};
    let game = Game::find(None).expect("no installed game");
    let t = Instant::now();
    let manifest = Manifest::read(&game.manifest().unwrap()).unwrap();
    println!("manifest {} read in {:.0} ms: {} pictures", manifest.version, ms(t), manifest.tiles.len());
    let out = std::env::temp_dir().join(format!("sanctum-weigh-{}", std::process::id()));
    std::fs::create_dir_all(&out).unwrap();
    for key in ["20031", "20073", "20072_1_2_0", "3005"] {
        let Some(tiles) = manifest.tiles.get(key) else { println!("{key}: not in the manifest"); continue };
        let t = Instant::now();
        let (w, h, rgba) = game.picture(tiles).unwrap();
        let made = ms(t);
        let (mut covered, mut opaque) = (0usize, 0usize);
        let mut colours = std::collections::HashSet::new();
        let mut alphas = [0usize; 256];
        for p in rgba.chunks_exact(4) {
            alphas[p[3] as usize] += 1;
            if p[3] > 0 {
                covered += 1;
                opaque += usize::from(p[3] == 255);
                colours.insert([p[0], p[1], p[2]]);
            }
        }
        let most: Vec<String> = { let mut a: Vec<(usize, usize)> = alphas.iter().copied().enumerate().filter(|a| a.1 > 0).collect(); a.sort_by_key(|a| std::cmp::Reverse(a.1)); a.iter().take(6).map(|a| format!("{}: {:.1}%", a.0, 100.0 * a.1 as f64 / (w * h) as f64)).collect() };
        println!("{key}: {w} x {h} from {} tiles in {made:.0} ms; drawn on {:.1}%, opaque {:.1}%, {} colours; alpha values most seen: {}", tiles.len(), 100.0 * covered as f64 / (w * h) as f64, 100.0 * opaque as f64 / (w * h) as f64, colours.len(), most.join(", "));
        for (name, level, filter) in [("as written now", png::Compression::Default, png::FilterType::Sub), ("fast", png::Compression::Fast, png::FilterType::Sub), ("fast, no filter", png::Compression::Fast, png::FilterType::NoFilter), ("best", png::Compression::Best, png::FilterType::Paeth)] {
            let path = out.join(format!("{key}-{}.png", name.replace([' ', ','], "")));
            let t = Instant::now();
            {
                let file = std::fs::File::create(&path).unwrap();
                let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w as u32, h as u32);
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                enc.set_compression(level);
                enc.set_filter(filter);
                enc.write_header().unwrap().write_image_data(&rgba).unwrap();
            }
            let wrote = ms(t);
            let size = std::fs::metadata(&path).unwrap().len();
            let times: Vec<f64> = (0..3).map(|_| { let t = Instant::now(); let _ = vision::imread(&path).unwrap(); ms(t) }).collect();
            println!("  PNG {name}: {:.2} MB, written in {wrote:.0} ms, read in {:.0} ms", size as f64 / 1e6, middle(times).1);
        }
        println!("  as the drawn pixels alone, four bytes each: {:.2} MB", covered as f64 * 4.0 / 1e6);
    }
    let _ = std::fs::remove_dir_all(&out);
}
