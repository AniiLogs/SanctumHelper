//! Text as WPF's FormattedText set it for the overlay: Segoe UI SemiBold (read from Windows' own fonts at run time,
//! never shipped), measured, and turned into a path so labels can carry a dark outline.

use ab_glyph::{Font, FontArc, OutlineCurve, ScaleFont};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use tiny_skia::{Path, PathBuilder};

fn font() -> Option<&'static FontArc> {
    static F: OnceLock<Option<FontArc>> = OnceLock::new();
    F.get_or_init(|| {
        let dir = std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into())).join("Fonts");
        ["seguisb.ttf", "segoeui.ttf", "arial.ttf"].iter().find_map(|n| FontArc::try_from_vec(std::fs::read(dir.join(n)).ok()?).ok())
    })
    .as_ref()
}

/// Windows' font for the letters Segoe UI lacks in Sanctum Helper's language (aLogs sets it, docs/languages.md):
/// Chinese, Japanese, Korean, Thai. WPF found one by itself; here it is picked by the language, loaded once.
fn fallback() -> Option<&'static FontArc> {
    static LOADED: Mutex<Option<HashMap<String, Option<&'static FontArc>>>> = Mutex::new(None);
    let code = crate::lang::code();
    let files: &[&str] = match code.as_str() {
        "zh_CN" => &["msyh.ttc", "simsun.ttc"],
        "zh_TW" => &["msjh.ttc", "mingliu.ttc"],
        "ja_JP" => &["YuGothM.ttc", "meiryo.ttc", "msgothic.ttc"],
        "ko_KR" => &["malgun.ttf", "gulim.ttc"],
        "th_TH" => &["LeelawUI.ttf", "leelawad.ttf", "tahoma.ttf"],
        _ => return None,
    };
    let mut loaded = LOADED.lock().unwrap();
    *loaded.get_or_insert_with(HashMap::new).entry(code).or_insert_with(|| {
        let dir = std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into())).join("Fonts");
        files.iter().find_map(|n| {
            let f = FontArc::new(ab_glyph::FontVec::try_from_vec_and_index(std::fs::read(dir.join(n)).ok()?, 0).ok()?);
            Some(&*Box::leak(Box::new(f)))
        })
    })
}

/// The font that draws a letter, and its glyph: Segoe UI, or the language's font for a letter Segoe UI lacks.
fn pick(main: &'static FontArc, c: char) -> (&'static FontArc, ab_glyph::GlyphId) {
    let id = main.glyph_id(c);
    if id.0 == 0
        && !c.is_whitespace()
        && let Some(f) = fallback()
    {
        let other = f.glyph_id(c);
        if other.0 != 0 {
            return (f, other);
        }
    }
    (main, id)
}

fn scale(f: &FontArc, size: f64) -> ab_glyph::PxScale {
    f.pt_to_px_scale(size as f32 * 0.75).unwrap_or(ab_glyph::PxScale::from(size as f32))
}

/// The letters of a text that are drawn: all but the marks no one sees (`lang::UNSEEN`). A font that lacks one would
/// draw its empty box for it; the game's texts are taken in without them, and neither does any other text draw one.
fn drawn(text: &str) -> impl Iterator<Item = char> + '_ {
    text.chars().filter(|c| !crate::lang::UNSEEN.contains(c))
}

/// Width and height (line height) of a text at an em size in px.
pub fn measure(text: &str, size: f64) -> (f64, f64) {
    let Some(f) = font() else { return (text.chars().count() as f64 * size * 0.55, size * 1.33) };
    let s = f.as_scaled(scale(f, size));
    let mut w = 0.0f32;
    let mut prev: Option<(*const FontArc, ab_glyph::GlyphId)> = None;
    for c in drawn(text) {
        let (font, id) = pick(f, c);
        let fs = font.as_scaled(scale(font, size));
        if let Some((pf, p)) = prev
            && std::ptr::eq(pf, font)
        {
            w += fs.kern(p, id);
        }
        w += fs.h_advance(id);
        prev = Some((font, id));
    }
    (f64::from(w), f64::from(s.ascent() - s.descent() + s.line_gap()))
}

type Key = (String, u64, bool);

/// The text's glyphs as one path, its top-left at (x, y) when `above` is false; centred on x either way, its bottom
/// at y when `above` (as the overlay's labels were placed). Cached: labels rarely change.
pub fn label_path(text: &str, size: f64, above: bool) -> Option<(Path, f64, f64)> {
    static CACHE: OnceLock<Mutex<HashMap<Key, Option<(Path, f64, f64)>>>> = OnceLock::new();
    let key = (text.to_string(), size.to_bits(), above);
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(p) = cache.lock().unwrap().get(&key) {
        return p.clone();
    }
    let (w, h) = measure(text, size);
    let made = path_at(text, size, -w / 2.0, if above { -h } else { 0.0 }).map(|p| (p, w, h));
    let mut c = cache.lock().unwrap();
    if c.len() >= 256 {
        c.clear(); // (radar distances keep changing)
    }
    c.insert(key, made.clone());
    made
}

/// The glyphs of a text with its line box's top-left at (x, y).
pub fn path_at(text: &str, size: f64, x: f64, y: f64) -> Option<Path> {
    let f = font()?;
    f.pt_to_px_scale(size as f32 * 0.75)?;
    let base = y as f32 + f.as_scaled(scale(f, size)).ascent();
    let mut pen = x as f32;
    let mut pb = PathBuilder::new();
    let mut prev: Option<(*const FontArc, ab_glyph::GlyphId)> = None;
    for c in drawn(text) {
        let (font, id) = pick(f, c);
        let s = font.as_scaled(scale(font, size));
        let k = s.h_scale_factor();
        let kv = s.v_scale_factor();
        if let Some((pf, p)) = prev
            && std::ptr::eq(pf, font)
        {
            pen += s.kern(p, id);
        }
        if let Some(o) = font.outline(id) {
            let mut last: Option<ab_glyph::Point> = None;
            let tr = |p: ab_glyph::Point| (pen + p.x * k, base - p.y * kv);
            for curve in &o.curves {
                let (start, end) = match curve {
                    OutlineCurve::Line(a, b) => (*a, *b),
                    OutlineCurve::Quad(a, _, b) => (*a, *b),
                    OutlineCurve::Cubic(a, _, _, b) => (*a, *b),
                };
                if last.is_none_or(|l| (l.x - start.x).abs() > 1e-3 || (l.y - start.y).abs() > 1e-3) {
                    if last.is_some() {
                        pb.close();
                    }
                    let (sx, sy) = tr(start);
                    pb.move_to(sx, sy);
                }
                match curve {
                    OutlineCurve::Line(_, b) => {
                        let (bx, by) = tr(*b);
                        pb.line_to(bx, by);
                    }
                    OutlineCurve::Quad(_, c1, b) => {
                        let ((cx, cy), (bx, by)) = (tr(*c1), tr(*b));
                        pb.quad_to(cx, cy, bx, by);
                    }
                    OutlineCurve::Cubic(_, c1, c2, b) => {
                        let ((ax, ay), (cx, cy), (bx, by)) = (tr(*c1), tr(*c2), tr(*b));
                        pb.cubic_to(ax, ay, cx, cy, bx, by);
                    }
                }
                last = Some(end);
            }
            if last.is_some() {
                pb.close();
            }
        }
        pen += s.h_advance(id);
        prev = Some((font, id));
    }
    pb.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mark no one sees draws nothing and takes no room, whichever of the six and wherever it stands (with one of
    /// Windows' fonts there: without, nothing is drawn at all).
    #[test]
    fn a_mark_no_one_sees_draws_nothing() {
        if font().is_none() {
            eprintln!("skipped: none of Windows' fonts");
            return;
        }
        let bounds = |text: &str| path_at(text, 14.0, 0.0, 0.0).map(|p| p.bounds());
        let (plain, width) = (bounds("CP: Lv 60").expect("letters draw"), measure("CP: Lv 60", 14.0).0);
        for mark in crate::lang::UNSEEN {
            let text = format!("{mark}CP{mark}: Lv{mark} 60{mark}");
            assert_eq!(measure(&text, 14.0).0, width, "U+{:04X}", mark as u32);
            assert_eq!(bounds(&text), Some(plain), "U+{:04X}", mark as u32);
        }
        assert_eq!(drawn("a\u{2060}b\u{00AD}c").collect::<String>(), "abc");
    }
}
