//! A small retained-state drawing surface over tiny-skia, shaped like WPF's DrawingContext as the overlay used it:
//! a transform stack and layers (opacity, a clip, an opacity mask) that are composited when popped.

use std::sync::Arc;
use tiny_skia::{
    Color, FillRule, FilterQuality, GradientStop, LineJoin, LinearGradient, Mask, MaskType, Paint, Path, PathBuilder, Pattern, Pixmap, Point,
    RadialGradient, Rect, Shader, SpreadMode, Stroke, StrokeDash, Transform,
};

/// An RGBA colour (straight alpha), as WPF's Color.FromArgb.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

impl Rgba {
    pub const WHITE: Rgba = Rgba(255, 255, 255, 255);
    pub const BLACK: Rgba = Rgba(0, 0, 0, 255);

    pub const fn rgb(r: u8, g: u8, b: u8) -> Rgba {
        Rgba(r, g, b, 255)
    }

    pub fn with_alpha(self, a: u8) -> Rgba {
        Rgba(self.0, self.1, self.2, a)
    }

    fn color(self) -> Color {
        Color::from_rgba8(self.0, self.1, self.2, self.3)
    }
}

/// What fills a shape.
#[derive(Clone, Debug)]
pub enum Fill {
    Solid(Rgba),
    /// Centre, radius, stops (offset 0-1, colour).
    Radial(f32, f32, f32, Vec<(f32, Rgba)>),
    /// Start, end, stops.
    Linear((f32, f32), (f32, f32), Vec<(f32, Rgba)>),
}

fn stops(s: &[(f32, Rgba)]) -> Vec<GradientStop> {
    s.iter().map(|(o, c)| GradientStop::new(*o, c.color())).collect()
}

impl Fill {
    fn shader(&self) -> Option<Shader<'static>> {
        match self {
            Fill::Solid(c) => Some(Shader::SolidColor(c.color())),
            Fill::Radial(x, y, r, s) => RadialGradient::new(Point::from_xy(*x, *y), Point::from_xy(*x, *y), *r, stops(s), SpreadMode::Pad, Transform::identity()),
            Fill::Linear(a, b, s) => LinearGradient::new(Point::from_xy(a.0, a.1), Point::from_xy(b.0, b.1), stops(s), SpreadMode::Pad, Transform::identity()),
        }
    }
}

/// A pen: colour, width, dashed (WPF's DashStyles.Dash: 2 on, 2 off, in widths).
#[derive(Clone, Copy, Debug)]
pub struct Pen {
    pub color: Rgba,
    pub width: f32,
    pub dashed: bool,
}

impl Pen {
    pub fn new(color: Rgba, width: f64) -> Pen {
        Pen { color, width: width as f32, dashed: false }
    }

    pub fn dashed(mut self) -> Pen {
        self.dashed = true;
        self
    }
}

struct Layer {
    pix: Pixmap,
    opacity: f32,
    clip: Option<Arc<Mask>>,
    mask: Option<Arc<Mask>>,
    /// The part drawn on so far (x0, y0, x1, y1; the ends not in it), None while nothing is: a layer is put down on
    /// the one below only there.
    drawn: Option<Part>,
    /// The part anything drawn on it can show in: inside the clips it is under (None: all of it). A picture is put
    /// down only there, and the layer is put down on the one below only there.
    within: Option<Part>,
}

pub type Part = (u32, u32, u32, u32);

/// What a `pop_layer` ends: a layer of its own, or a fade of what the layer under it holds (an opacity, a clip or a
/// mask pushed on a layer nothing is drawn on yet: all that is drawn until the pop is that group, so it is drawn
/// straight on the layer and made fainter where it lies when popped, with no layer made, wiped and put down for it).
/// `within`: the layer's before the group.
enum Group {
    Layer,
    Fade { fade: Fade, within: Option<Part> },
}

/// An opacity, and a clip's and a mask's coverage of each pixel.
type Fade = (f32, Option<Arc<Mask>>, Option<Arc<Mask>>);

fn both(a: Option<Part>, b: Part) -> Part {
    a.map_or(b, |a| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))
}

/// The part in both (None: no part of `a` is in `b`).
fn inside(a: Part, b: Option<Part>) -> Option<Part> {
    let Some(b) = b else { return Some(a) };
    let p = (a.0.max(b.0), a.1.max(b.1), a.2.min(b.2), a.3.min(b.3));
    (p.0 < p.2 && p.1 < p.3).then_some(p)
}

thread_local! {
    /// The clips' and masks' coverages of the last drawings: a map over the game pushes the same few at every
    /// drawing (working one out is a pass over the whole window; the see-through map's two took a third of a
    /// drawing).
    static MASKS: std::cell::RefCell<Vec<(String, Arc<Mask>)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// For the tests: pictures drawn by tiny-skia, as they were before `Canvas::sample`.
    static AS_BEFORE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The coverage kept under this name, or made now and kept.
fn kept_mask(key: String, make: impl FnOnce() -> Option<Mask>) -> Option<Arc<Mask>> {
    if let Some(m) = MASKS.with_borrow(|k| k.iter().find(|k| k.0 == key).map(|k| k.1.clone())) {
        return Some(m);
    }
    let m = Arc::new(make()?);
    MASKS.with_borrow_mut(|k| {
        if k.len() >= 6 {
            k.remove(0);
        }
        k.push((key, m.clone()));
    });
    Some(m)
}

/// Puts a layer's pixels on the one below (both RGBA with the alpha multiplied in), inside `part` only: each at
/// `opacity`, times the clip's and the mask's coverage where there are any. What tiny-skia's draw_pixmap does for a
/// whole layer, to within a level in 255, in a fraction of the time: it took 13 ms of a 25 ms drawing at 4K for the
/// corner map's two layers, most of them empty.
#[allow(clippy::too_many_arguments)]
fn put_down(below: &mut [u8], layer: &[u8], w: usize, part: Part, opacity: f32, clip: Option<&[u8]>, mask: Option<&[u8]>) {
    let whole = (opacity.clamp(0.0, 1.0) * 255.0).round() as u32;
    let (x0, x1) = (part.0 as usize, part.2 as usize);
    for y in part.1 as usize..part.3 as usize {
        let row = y * w;
        let from = &layer[(row + x0) * 4..(row + x1) * 4];
        let onto = &mut below[(row + x0) * 4..(row + x1) * 4];
        match (clip.map(|c| &c[row + x0..row + x1]), mask.map(|m| &m[row + x0..row + x1])) {
            (None, None) => onto.chunks_exact_mut(4).zip(from.chunks_exact(4)).for_each(|(d, s)| over(d, s, whole)),
            (clip, mask) => {
                for (i, (d, s)) in onto.chunks_exact_mut(4).zip(from.chunks_exact(4)).enumerate() {
                    let mut k = whole;
                    if let Some(c) = clip {
                        k = times(k, u32::from(c[i]));
                    }
                    if let Some(m) = mask {
                        k = times(k, u32::from(m[i]));
                    }
                    over(d, s, k);
                }
            }
        }
    }
}

/// a x b / 255, rounded.
#[inline(always)]
fn times(a: u32, b: u32) -> u32 {
    let v = a * b + 128;
    (v + (v >> 8)) >> 8
}

/// Two of a pixel's four parts at once (in the low byte of each half of `pair`), each times k / 255, rounded.
#[inline(always)]
fn pair_times(pair: u32, k: u32) -> u32 {
    let v = pair * k + 0x0080_0080;
    ((v + ((v >> 8) & 0x00FF_00FF)) >> 8) & 0x00FF_00FF
}

/// A pixel `s` at k / 255 of its strength over the pixel `d` (both RGBA with the alpha multiplied in).
#[inline(always)]
fn over(d: &mut [u8], s: &[u8], k: u32) {
    let s = u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
    if s == 0 || k == 0 {
        return;
    }
    let (low, high) = (pair_times(s & 0x00FF_00FF, k), pair_times((s >> 8) & 0x00FF_00FF, k));
    let rest = 255 - (high >> 16);
    let was = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
    // (no part passes 255: a colour is never more than its alpha, and 255 x rest / 255 is rest exactly)
    let (low, high) = (low + pair_times(was & 0x00FF_00FF, rest), high + pair_times((was >> 8) & 0x00FF_00FF, rest));
    d.copy_from_slice(&(low | (high << 8)).to_le_bytes());
}

thread_local! {
    /// Pictures kept from drawings done, wiped: the next drawing of that size takes them. (A new one is 3 MB for the
    /// corner map at 4K, which Windows hands over a page at a time, each zeroed as it is first touched.)
    static SPARE: std::cell::RefCell<Vec<Pixmap>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// An empty picture.
fn blank(w: u32, h: u32) -> Option<Pixmap> {
    let kept = SPARE.with_borrow_mut(|s| s.iter().position(|p| p.width() == w && p.height() == h).map(|i| s.swap_remove(i)));
    kept.or_else(|| Pixmap::new(w, h))
}

/// A picture no longer needed: wiped where it was drawn on (`drawn`; all of it when that is not known) and kept.
fn kept(mut pix: Pixmap, drawn: Option<Option<Part>>) {
    let (w, h) = (pix.width() as usize, pix.height());
    match drawn {
        Some(None) => {}
        Some(Some(p)) => {
            for y in p.1 as usize..(p.3.min(h)) as usize {
                pix.data_mut()[(y * w + p.0 as usize) * 4..(y * w + (p.2 as usize).min(w)) * 4].fill(0);
            }
        }
        None => pix.data_mut().fill(0),
    }
    SPARE.with_borrow_mut(|s| {
        // (pictures of another size are of a window that is gone)
        s.retain(|p| p.width() == pix.width() && p.height() == pix.height());
        if s.len() < 4 {
            s.push(pix);
        }
    });
}

/// A picture most of which is empty (the see-through map's wall outlines), and where it is not, by blocks of GAP
/// pixels: put down straight (`Canvas::picture`), its empty parts are passed over without being read.
pub struct Sparse {
    pub pix: Pixmap,
    /// Is anything in this block, row by row, `across` to a row.
    full: Vec<bool>,
    across: usize,
}

const GAP: usize = 16;

impl Sparse {
    pub fn new(pix: Pixmap) -> Sparse {
        let (w, h) = (pix.width() as usize, pix.height() as usize);
        let across = w.div_ceil(GAP);
        let mut full = vec![false; across * h.div_ceil(GAP)];
        for (i, p) in pix.data().chunks_exact(4).enumerate() {
            if p[3] != 0 {
                full[i / w / GAP * across + i % w / GAP] = true;
            }
        }
        Sparse { pix, full, across }
    }
}

pub struct Canvas {
    groups: Vec<Group>,
    layers: Vec<Layer>,
    transforms: Vec<Transform>,
    w: u32,
    h: u32,
    /// Fades of what the top layer holds that are still to be made (`Group::Fade` popped): made together, in one
    /// pass over what is drawn, before anything more is drawn on it.
    fades: Vec<Fade>,
}

pub fn rounded_rect(x: f64, y: f64, w: f64, h: f64, r: f64) -> Option<Path> {
    let (x, y, w, h) = (x as f32, y as f32, w as f32, h as f32);
    let r = (r as f32).min(w / 2.0).min(h / 2.0).max(0.0);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    if r <= 0.0 {
        return Some(PathBuilder::from_rect(Rect::from_xywh(x, y, w, h)?));
    }
    // cubic quarter circles (k = 0.5523)
    let k = 0.552_284_8 * r;
    let mut p = PathBuilder::new();
    p.move_to(x + r, y);
    p.line_to(x + w - r, y);
    p.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    p.line_to(x + w, y + h - r);
    p.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    p.line_to(x + r, y + h);
    p.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    p.line_to(x, y + r);
    p.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    p.close();
    p.finish()
}

pub fn ellipse(cx: f64, cy: f64, rx: f64, ry: f64) -> Option<Path> {
    if rx <= 0.0 || ry <= 0.0 {
        return None;
    }
    PathBuilder::from_oval(Rect::from_xywh((cx - rx) as f32, (cy - ry) as f32, (2.0 * rx) as f32, (2.0 * ry) as f32)?)
}

pub fn polygon(pts: &[(f64, f64)]) -> Option<Path> {
    let mut p = PathBuilder::new();
    let (first, rest) = pts.split_first()?;
    p.move_to(first.0 as f32, first.1 as f32);
    for q in rest {
        p.line_to(q.0 as f32, q.1 as f32);
    }
    p.close();
    p.finish()
}

pub fn line(a: (f64, f64), b: (f64, f64)) -> Option<Path> {
    let mut p = PathBuilder::new();
    p.move_to(a.0 as f32, a.1 as f32);
    p.line_to(b.0 as f32, b.1 as f32);
    p.finish()
}

impl Canvas {
    pub fn new(w: u32, h: u32) -> Option<Canvas> {
        let pix = blank(w.max(1), h.max(1))?;
        Some(Canvas { groups: vec![], layers: vec![Layer { pix, opacity: 1.0, clip: None, mask: None, drawn: None, within: None }], transforms: vec![Transform::identity()], w: w.max(1), h: h.max(1), fades: vec![] })
    }

    pub fn size(&self) -> (u32, u32) {
        (self.w, self.h)
    }

    fn t(&self) -> Transform {
        *self.transforms.last().unwrap()
    }

    fn top(&mut self) -> &mut Pixmap {
        &mut self.layers.last_mut().unwrap().pix
    }

    /// The part of the canvas `r` (in the transform `t`) lies in, and `grow` pixels around it. None: off the canvas.
    fn part_of(&self, r: Rect, t: Transform, grow: f32) -> Option<Part> {
        let mut p = [Point::from_xy(r.left(), r.top()), Point::from_xy(r.right(), r.top()), Point::from_xy(r.left(), r.bottom()), Point::from_xy(r.right(), r.bottom())];
        t.map_points(&mut p);
        let grow = grow + 2.0;
        let low = |v: f32, most: u32| (v - grow).floor().clamp(0.0, most as f32) as u32;
        let high = |v: f32, most: u32| (v + grow).ceil().clamp(0.0, most as f32) as u32;
        let (xs, ys) = (p.map(|q| q.x), p.map(|q| q.y));
        let part = (
            low(xs.iter().copied().fold(f32::MAX, f32::min), self.w),
            low(ys.iter().copied().fold(f32::MAX, f32::min), self.h),
            high(xs.iter().copied().fold(f32::MIN, f32::max), self.w),
            high(ys.iter().copied().fold(f32::MIN, f32::max), self.h),
        );
        (part.0 < part.2 && part.1 < part.3).then_some(part)
    }

    /// Something is drawn on the top layer inside `r` (in the current transform), and `grow` pixels around it.
    fn mark(&mut self, r: Rect, grow: f32) {
        self.fade();
        if let Some(part) = self.part_of(r, self.t(), grow) {
            let top = self.layers.last_mut().unwrap();
            top.drawn = Some(both(top.drawn, part));
        }
    }

    /// The fades still to be made of what the top layer holds (`fades`), made: each pixel drawn on at its opacity,
    /// times the clip's and the mask's coverage there. One pass for all of them.
    fn fade(&mut self) {
        if self.fades.is_empty() {
            return;
        }
        let fades = std::mem::take(&mut self.fades);
        let w = self.w as usize;
        let top = self.layers.last_mut().unwrap();
        let Some(p) = top.drawn else { return };
        let whole = fades.iter().fold(255, |k, f| times(k, (f.0.clamp(0.0, 1.0) * 255.0).round() as u32));
        let covers: Vec<&[u8]> = fades.iter().flat_map(|f| [f.1.as_deref(), f.2.as_deref()]).flatten().map(Mask::data).collect();
        if whole == 255 && covers.is_empty() {
            return;
        }
        for y in p.1 as usize..p.3 as usize {
            let at = y * w + p.0 as usize;
            for (i, px) in top.pix.data_mut()[at * 4..(y * w + p.2 as usize) * 4].chunks_exact_mut(4).enumerate() {
                let v = u32::from_le_bytes([px[0], px[1], px[2], px[3]]);
                if v != 0 {
                    let k = covers.iter().fold(whole, |k, c| times(k, u32::from(c[at + i])));
                    if k < 255 {
                        px.copy_from_slice(&(pair_times(v & 0x00FF_00FF, k) | (pair_times((v >> 8) & 0x00FF_00FF, k) << 8)).to_le_bytes());
                    }
                }
            }
        }
    }

    /// A shape (in the current transform) as a coverage for each pixel of the canvas, as `push_clip` clips by.
    pub fn coverage(&self, shape: &Path) -> Option<Mask> {
        let mut m = Mask::new(self.w, self.h)?;
        m.fill_path(shape, FillRule::Winding, true, self.t());
        Some(m)
    }

    /// How far the current transform moves things, when moving is all it does (no turning, no scaling).
    pub fn moved_by(&self) -> Option<(f32, f32)> {
        let t = self.t();
        (t.sx == 1.0 && t.sy == 1.0 && t.kx == 0.0 && t.ky == 0.0).then_some((t.tx, t.ty))
    }

    /// Where (x, y) of the current transform is on the canvas, when what is drawn there turned by `spin` degrees stands
    /// upright and at its own size on the canvas: the transform only moves (and nothing is turned), or it turns by as
    /// much the other way (the round map's marks, turned back so that they stay upright). None when it would not (a
    /// canvas that scales).
    pub fn upright_at(&self, x: f64, y: f64, spin: f64) -> Option<(f64, f64)> {
        if spin == 0.0 {
            return self.moved_by().map(|m| (x + f64::from(m.0), y + f64::from(m.1)));
        }
        let t = self.t();
        // (turned there and back is no turn at all, but for what the sines are off by: a part in ten million)
        let turned = t.pre_concat(Transform::from_rotate(spin as f32));
        let near = |v: f32, to: f32| (v - to).abs() < 1e-4;
        if !(near(turned.sx, 1.0) && near(turned.sy, 1.0) && near(turned.kx, 0.0) && near(turned.ky, 0.0)) {
            return None;
        }
        let mut p = [Point::from_xy(x as f32, y as f32)];
        t.map_points(&mut p);
        Some((f64::from(p[0].x), f64::from(p[0].y)))
    }

    /// Later drawing is only moved, by (x, y) from the canvas's own corner, whatever the transforms before it (until
    /// `pop_transform`).
    pub fn push_moved(&mut self, x: f64, y: f64) {
        self.transforms.push(Transform::from_translate(x as f32, y as f32));
    }

    /// A picture put down as it is with its corner at (x, y) of the canvas, whole pixels (no transform): the part of
    /// it that shows, over what is there, through `clip` (a coverage for each canvas pixel) where one is given, and
    /// inside `only` where that is given (the part of the canvas the clip covers, or the picture has anything on).
    pub fn stamp(&mut self, img: &Pixmap, x: i32, y: i32, clip: Option<&[u8]>, only: Option<Part>) {
        let (cw, ch) = (self.w as i32, self.h as i32);
        let only = only.map_or((0, 0, cw, ch), |p| (p.0 as i32, p.1 as i32, p.2 as i32, p.3 as i32));
        let (x0, y0) = (x.max(0).max(only.0), y.max(0).max(only.1));
        let (x1, y1) = ((x + img.width() as i32).min(cw).min(only.2), (y + img.height() as i32).min(ch).min(only.3));
        if x0 >= x1 || y0 >= y1 || clip.is_some_and(|c| c.len() != (self.w * self.h) as usize) {
            return;
        }
        self.fade();
        let (iw, w) = (img.width() as usize, self.w as usize);
        let from = img.data();
        let top = self.layers.last_mut().unwrap();
        let onto = top.pix.data_mut();
        for row in y0..y1 {
            let s = &from[((row - y) as usize * iw + (x0 - x) as usize) * 4..][..(x1 - x0) as usize * 4];
            let at = row as usize * w + x0 as usize;
            let d = &mut onto[at * 4..][..(x1 - x0) as usize * 4];
            match clip.map(|c| &c[at..at + (x1 - x0) as usize]) {
                None => d.chunks_exact_mut(4).zip(s.chunks_exact(4)).for_each(|(d, s)| over(d, s, 255)),
                Some(c) => d.chunks_exact_mut(4).zip(s.chunks_exact(4)).zip(c).for_each(|((d, s), k)| over(d, s, u32::from(*k))),
            }
        }
        top.drawn = Some(both(top.drawn, (x0 as u32, y0 as u32, x1 as u32, y1 as u32)));
    }

    /// Later drawing goes through this transform too (pre-applied, as WPF's PushTransform).
    pub fn push_transform(&mut self, t: Transform) {
        let cur = self.t();
        self.transforms.push(cur.pre_concat(t));
    }

    pub fn push_translate(&mut self, x: f64, y: f64) {
        self.push_transform(Transform::from_translate(x as f32, y as f32));
    }

    /// Degrees clockwise around (cx, cy), as WPF's RotateTransform.
    pub fn push_rotate(&mut self, deg: f64, cx: f64, cy: f64) {
        self.push_transform(Transform::from_rotate_at(deg as f32, cx as f32, cy as f32));
    }

    pub fn push_scale(&mut self, sx: f64, sy: f64) {
        self.push_transform(Transform::from_scale(sx as f32, sy as f32));
    }

    /// Could something drawn within `margin` of (x, y) (in the current transform) show on the canvas?
    pub fn near_view(&self, x: f64, y: f64, margin: f64) -> bool {
        let t = self.t();
        let mut p = [Point::from_xy(x as f32, y as f32)];
        t.map_points(&mut p);
        let k = f64::from(t.sx.abs().max(t.ky.abs()).max(t.kx.abs()).max(t.sy.abs()).max(1e-6));
        let m = (margin * k) as f32;
        p[0].x >= -m && p[0].y >= -m && p[0].x <= self.w as f32 + m && p[0].y <= self.h as f32 + m
    }

    pub fn pop_transform(&mut self) {
        if self.transforms.len() > 1 {
            self.transforms.pop();
        }
    }

    /// A group begins: what is drawn until `pop_layer` is faded by `fade`, and shows inside `part` only (a clip's).
    /// On a layer nothing is drawn on yet it is drawn straight on that layer (`Group::Fade`); else on one of its own.
    fn group(&mut self, fade: Fade, part: Option<Part>) {
        let top = self.layers.last_mut().unwrap();
        let within = match part {
            // (a clip nothing of which is on the canvas: nothing shows)
            Some(p) => Some(inside(p, top.within).unwrap_or((0, 0, 0, 0))),
            None => top.within,
        };
        if top.drawn.is_none() {
            self.groups.push(Group::Fade { fade, within: std::mem::replace(&mut top.within, within) });
        } else {
            self.fade();
            let pix = blank(self.w, self.h).unwrap();
            self.layers.push(Layer { pix, opacity: fade.0.clamp(0.0, 1.0), clip: fade.1, mask: fade.2, drawn: None, within });
            self.groups.push(Group::Layer);
        }
    }

    /// Everything until `pop_layer` is drawn at this opacity.
    pub fn push_opacity(&mut self, opacity: f64) {
        self.group((opacity.clamp(0.0, 1.0) as f32, None, None), None);
    }

    /// Everything until `pop_layer` is clipped to this shape (in the current transform).
    pub fn push_clip(&mut self, shape: &Path) {
        let (w, h, t) = (self.w, self.h, self.t());
        let key = format!("clip {w} {h} {t:?} {:?} {:?}", shape.points(), shape.verbs());
        let m = kept_mask(key, || {
            let mut m = Mask::new(w, h)?;
            m.fill_path(shape, FillRule::Winding, true, t);
            Some(m)
        });
        // (outside the shape's own box, and a pixel's width for its soft edge, nothing is covered)
        let part = self.part_of(shape.bounds(), t, 0.0).unwrap_or((0, 0, 0, 0));
        self.group((1.0, m, None), Some(part));
    }

    /// Everything until `pop_layer` takes its alpha from this fill's alpha (WPF's PushOpacityMask). `only`: all of it is
    /// inside this box (x, y, width, height), so the alpha is worked out only there.
    pub fn push_opacity_mask(&mut self, fill: &Fill, only: Option<(f64, f64, f64, f64)>) {
        let (w, h, t) = (self.w, self.h, self.t());
        let part = only.map(|b| Rect::from_xywh(b.0 as f32, b.1 as f32, b.2 as f32, b.3 as f32).and_then(|r| self.part_of(r, t, 0.0)).unwrap_or((0, 0, 0, 0)));
        let m = kept_mask(format!("mask {w} {h} {t:?} {part:?} {fill:?}"), || {
            let mut p = Pixmap::new(w, h)?;
            if let Some(mut shader) = fill.shader() {
                // The transform moves the fill, not the canvas's own pixels it is worked out for. (It moved those too:
                // in play, where the window begins at the map and not at the corner of the game's picture, the compass
                // had no strip, and the see-through map ended short of its right and lower edge.)
                shader.transform(t);
                let b = part.unwrap_or((0, 0, w, h));
                let paint = Paint { shader, ..Default::default() };
                p.fill_rect(Rect::from_ltrb(b.0 as f32, b.1 as f32, b.2 as f32, b.3 as f32)?, &paint, Transform::identity(), None);
            }
            Some(Mask::from_pixmap(p.as_ref(), MaskType::Alpha))
        });
        self.group((1.0, None, m), part);
    }

    pub fn pop_layer(&mut self) {
        match self.groups.pop() {
            None => return,
            Some(Group::Layer) => {}
            Some(Group::Fade { fade, within }) => {
                let top = self.layers.last_mut().unwrap();
                top.within = within;
                if top.drawn.is_some() {
                    self.fades.push(fade);
                }
                return;
            }
        }
        self.fade();
        let l = self.layers.pop().unwrap();
        // (a layer nothing was drawn on puts nothing down, and one clipped puts nothing down outside its clip)
        if let Some(part) = l.drawn.and_then(|d| inside(d, l.within)) {
            let w = self.w as usize;
            let below = self.layers.last_mut().unwrap();
            put_down(below.pix.data_mut(), l.pix.data(), w, part, l.opacity, l.clip.as_deref().map(Mask::data), l.mask.as_deref().map(Mask::data));
            below.drawn = Some(both(below.drawn, part));
        }
        kept(l.pix, Some(l.drawn));
    }

    /// For the tests: pictures drawn by tiny-skia from here on (on this thread), as before `sample`; or not.
    #[doc(hidden)]
    pub fn pictures_as_before(on: bool) {
        AS_BEFORE.set(on);
    }

    /// A picture put down through `to` (its own pixels to the canvas's: scaled, turned, moved), at `opacity`, over
    /// what is there: each canvas pixel whose middle is on the picture takes the mean of the four of its pixels
    /// around that spot, as tiny-skia's pattern does (and WPF: pictures are scaled linearly), to within two levels
    /// in 255. tiny-skia takes every pixel through a chain of general steps: 45 ns a pixel, 15 ms for the round map's
    /// art at 4K. This is the one case, in whole numbers: 4 ns.
    ///
    /// `only`: the pixels to put it down on, whatever part of them is on the picture (x0, y0, x1, y1): a pixel off the
    /// picture takes the picture's nearest.
    ///
    /// `gaps`: where the picture is empty (`Sparse`), for one put down straight.
    fn sample(&mut self, img: &Pixmap, to: Transform, opacity: f64, only: Option<(i64, i64, i64, i64)>, gaps: Option<&Sparse>) {
        let Some(back) = to.invert() else { return };
        let k = (opacity.clamp(0.0, 1.0) * 255.0).round() as u32;
        let (iw, ih) = (img.width() as usize, img.height() as usize);
        let all = match only {
            Some(o) => {
                let on = |v: i64, most: u32| v.clamp(0, i64::from(most)) as u32;
                Some((on(o.0, self.w), on(o.1, self.h), on(o.2, self.w), on(o.3, self.h))).filter(|p| p.0 < p.2 && p.1 < p.3)
            }
            None => Rect::from_xywh(0.0, 0.0, iw as f32, ih as f32).and_then(|r| self.part_of(r, to, 0.0)),
        };
        let Some(all) = all else { return };
        let top = self.layers.last_mut().unwrap();
        let Some(part) = inside(all, top.within).filter(|_| k > 0) else { return };
        let (sx, kx, ky, sy, tx, ty) = (f64::from(back.sx), f64::from(back.kx), f64::from(back.ky), f64::from(back.sy), f64::from(back.tx), f64::from(back.ty));
        let (src, w) = (img.data(), self.w as usize);
        let onto = top.pix.data_mut();
        // a spot of the picture as a whole number, 32 bits of it the part of a pixel
        const ONE: f64 = 4_294_967_296.0;
        // (a picture only moved, not scaled or turned, is put down pixel for pixel, each from the one its middle is
        // on: so tiny-skia does it, whatever part of a pixel it is moved by)
        let moved_only = to.sx == 1.0 && to.sy == 1.0 && to.kx == 0.0 && to.ky == 0.0;
        let half = if moved_only { 0.0 } else { 0.5 };
        let px = |x: usize, y: usize| { let i = (y * iw + x) * 4; u32::from_le_bytes([src[i], src[i + 1], src[i + 2], src[i + 3]]) };
        for y in part.1..part.3 {
            // where the middle of this row's first pixel is on the picture, and the pixels of the row that are on it
            let (mx, my) = (f64::from(part.0) + 0.5, f64::from(y) + 0.5);
            let (u0, v0) = (sx * mx + kx * my + tx, ky * mx + sy * my + ty);
            let (mut a, mut b) = (0.0f64, f64::from(part.2 - part.0));
            for (p, step, most) in [(u0, sx, iw as f64), (v0, ky, ih as f64)] {
                if only.is_some() {
                    continue;
                }
                if step.abs() < 1e-12 {
                    if !(0.0..most).contains(&p) {
                        b = a;
                    }
                } else if step > 0.0 {
                    (a, b) = (a.max((-p / step).ceil()), b.min(((most - p) / step).ceil()));
                } else {
                    (a, b) = (a.max(((most - p) / step).floor() + 1.0), b.min((-p / step).floor() + 1.0));
                }
            }
            if a >= b {
                continue;
            }
            let (a, b) = (a as usize, b as usize);
            // (the four pixels around a spot are those around it less half a pixel: a pixel's colour is at its middle)
            let (mut u, mut v) = (((u0 + a as f64 * sx - half) * ONE).floor() as i64, ((v0 + a as f64 * ky - half) * ONE).floor() as i64);
            let (du, dv) = ((sx * ONE).round() as i64, (ky * ONE).round() as i64);
            let row = y as usize * w + part.0 as usize;
            let line = &mut onto[(row + a) * 4..(row + b) * 4];
            // (a picture put down straight keeps to two of its rows for a row of the canvas: where both are empty)
            let empty = gaps.filter(|_| dv == 0 && du > 0 && kx == 0.0).map(|g| {
                let block = |y: i64| y.clamp(0, ih as i64 - 1) as usize / GAP * g.across;
                (g, block(v >> 32), block((v >> 32) + 1))
            });
            let (mut i, n) = (0, b - a);
            while i < n {
                if let Some((g, up, down)) = empty {
                    // (the pixel the spot is on and the one after it: at a block's last pixel they are in two blocks)
                    let at = (u >> 32).clamp(0, iw as i64 - 1) as usize / GAP;
                    let after = ((u >> 32) + 1).clamp(0, iw as i64 - 1) as usize / GAP;
                    if !g.full[up + at] && !g.full[down + at] && !g.full[up + after] && !g.full[down + after] {
                        // on to the first pixel that reaches into the next block
                        let next = ((((at + 1) * GAP) as i64 - 1) << 32) - u;
                        let skip = if next <= 0 || after != at { 1 } else { (next + du - 1) / du };
                        i += skip.max(1) as usize;
                        u += skip.max(1) * du;
                        continue;
                    }
                }
                let out = &mut line[i * 4..i * 4 + 4];
                let (x, y) = (u >> 32, v >> 32);
                // the four pixels around the spot: side by side in the picture, but for a spot at its very edge
                let (p, q, r, s) = if x >= 0 && y >= 0 && x < iw as i64 - 1 && y < ih as i64 - 1 {
                    let i = (y as usize * iw + x as usize) * 4;
                    let (up, down) = (&src[i..i + 8], &src[i + iw * 4..i + iw * 4 + 8]);
                    (u32::from_le_bytes([up[0], up[1], up[2], up[3]]), u32::from_le_bytes([up[4], up[5], up[6], up[7]]), u32::from_le_bytes([down[0], down[1], down[2], down[3]]), u32::from_le_bytes([down[4], down[5], down[6], down[7]]))
                } else {
                    let (x0, y0) = (x.clamp(0, iw as i64 - 1) as usize, y.clamp(0, ih as i64 - 1) as usize);
                    let (x1, y1) = ((x + 1).clamp(0, iw as i64 - 1) as usize, (y + 1).clamp(0, ih as i64 - 1) as usize);
                    (px(x0, y0), px(x1, y0), px(x0, y1), px(x1, y1))
                };
                if p | q | r | s != 0 {
                    // how far towards the next pixel, in 2048ths
                    let (fx, fy) = if moved_only { (0, 0) } else { (((u >> 21) & 0x7FF) as u64, ((v >> 21) & 0x7FF) as u64) };
                    // two of a pixel's four parts at once, each in its own half of a number
                    let pair = |c: u32, shift: u32| u64::from((c >> shift) & 255) | u64::from((c >> (shift + 16)) & 255) << 32;
                    let mean = |shift: u32| {
                        let across = |a: u32, b: u32| pair(a, shift) * (2048 - fx) + pair(b, shift) * fx;
                        (across(p, q) * (2048 - fy) + across(r, s) * fy + ((1 << 21) | (1 << 53))) >> 22
                    };
                    let (low, high) = (mean(0), mean(8));
                    over(out, &[low as u8, high as u8, (low >> 32) as u8, (high >> 32) as u8], k);
                }
                i += 1;
                u += du;
                v += dv;
            }
        }
    }

    /// A finished picture that has been shown (`finish`): kept for the next drawing of its size.
    pub fn done_with(pix: Pixmap) {
        kept(pix, None);
    }

    /// A finished picture that has been shown, with the part of it that was drawn on (`finish_part`; None: nothing
    /// was): wiped there only, and kept. (All of a see-through map's window at 4K is 18 MB to wipe.)
    pub fn done_with_part(pix: Pixmap, drawn: Option<Part>) {
        kept(pix, Some(drawn));
    }

    /// Is every picture kept for a next drawing empty? (For the tests: one that is not would show what an earlier
    /// drawing left, on screen.)
    #[doc(hidden)]
    pub fn kept_are_empty() -> bool {
        SPARE.with_borrow(|s| s.iter().all(|p| p.data().iter().all(|v| *v == 0)))
    }

    pub fn fill(&mut self, shape: Option<Path>, fill: &Fill) {
        let (Some(shape), Some(shader)) = (shape, fill.shader()) else { return };
        let t = self.t();
        let paint = Paint { shader, anti_alias: true, ..Default::default() };
        self.mark(shape.bounds(), 0.0);
        self.top().fill_path(&shape, &paint, FillRule::Winding, t, None);
    }

    pub fn stroke(&mut self, shape: Option<Path>, pen: Pen) {
        let Some(shape) = shape else { return };
        let t = self.t();
        let paint = Paint { shader: Shader::SolidColor(pen.color.color()), anti_alias: true, ..Default::default() };
        let mut s = Stroke { width: pen.width.max(0.01), ..Default::default() };
        if pen.dashed {
            s.dash = StrokeDash::new(vec![2.0 * pen.width, 2.0 * pen.width], 0.0);
        }
        // (a sharp corner's point reaches up to twice the line's width past the corner: the mitre limit of 4)
        self.mark(shape.bounds().outset(2.0 * s.width, 2.0 * s.width).unwrap_or(shape.bounds()), 0.0);
        self.top().stroke_path(&shape, &paint, &s, t, None);
    }

    /// Fill and outline, as WPF's DrawGeometry / DrawEllipse / DrawRoundedRectangle with a brush and a pen.
    pub fn draw(&mut self, shape: Option<Path>, fill: Option<&Fill>, pen: Option<Pen>) {
        if let Some(f) = fill {
            self.fill(shape.clone(), f);
        }
        if let Some(p) = pen {
            self.stroke(shape, p);
        }
    }

    /// Text glyphs (as a path, already placed) filled, with an outline under them.
    pub fn text_path(&mut self, shape: &Path, color: Rgba, outline: Option<(Rgba, f64)>) {
        let t = self.t();
        let grown = outline.map_or(0.0, |o| o.1 as f32);
        self.mark(shape.bounds().outset(grown, grown).unwrap_or(shape.bounds()), 0.0);
        if let Some((oc, w)) = outline {
            let paint = Paint { shader: Shader::SolidColor(oc.color()), anti_alias: true, ..Default::default() };
            let s = Stroke { width: w as f32, line_join: LineJoin::Round, ..Default::default() };
            self.top().stroke_path(shape, &paint, &s, t, None);
        }
        let paint = Paint { shader: Shader::SolidColor(color.color()), anti_alias: true, ..Default::default() };
        self.top().fill_path(shape, &paint, FillRule::Winding, t, None);
    }

    /// A picture stretched into (x, y, w, h) in the current transform.
    pub fn image(&mut self, img: &Pixmap, x: f64, y: f64, w: f64, h: f64, opacity: f64) {
        self.put(img, None, x, y, w, h, opacity);
    }

    /// `image` for a picture most of which is empty.
    pub fn picture(&mut self, img: &Sparse, x: f64, y: f64, w: f64, h: f64, opacity: f64) {
        self.put(&img.pix, Some(img), x, y, w, h, opacity);
    }

    #[allow(clippy::too_many_arguments)]
    fn put(&mut self, img: &Pixmap, gaps: Option<&Sparse>, x: f64, y: f64, w: f64, h: f64, opacity: f64) {
        if w <= 0.0 || h <= 0.0 || img.width() == 0 {
            return;
        }
        let sx = (w / f64::from(img.width())) as f32;
        let sy = (h / f64::from(img.height())) as f32;
        let it = Transform::from_row(sx, 0.0, 0.0, sy, x as f32, y as f32);
        let t = self.t();
        let Some(r) = Rect::from_xywh(x as f32, y as f32, w as f32, h as f32) else { return };
        self.mark(r, 0.0);
        if AS_BEFORE.get() {
            // WPF scales pictures linearly by default
            let quality = FilterQuality::Bilinear;
            let pattern = Pattern::new(img.as_ref(), SpreadMode::Pad, quality, opacity as f32, it);
            let paint = Paint { shader: pattern, anti_alias: false, ..Default::default() };
            self.top().fill_rect(r, &paint, t, None);
        } else if t.is_identity() {
            // (with nothing moved, scaled or turned tiny-skia fills the pixels from the box's corner cut down to a
            // whole pixel, as many as the box is wide and high: up to a pixel's row and column off the box itself)
            let whole = |v: f32| i64::from((v.floor() + 0.5) as i32);
            let (x0, y0) = (whole(r.x()), whole(r.y()));
            self.sample(img, it, opacity, Some((x0, y0, x0 + whole(r.width()).max(1), y0 + whole(r.height()).max(1))), gaps);
        } else {
            self.sample(img, t.pre_concat(it), opacity, None, gaps);
        }
    }

    /// The finished picture (all layers popped).
    pub fn finish(self) -> Pixmap {
        self.finish_part().0
    }

    /// ...and the part of it that was drawn on (None: nothing was).
    pub fn finish_part(mut self) -> (Pixmap, Option<Part>) {
        while !self.groups.is_empty() {
            self.pop_layer();
        }
        self.fade();
        let root = self.layers.pop().unwrap();
        (root.pix, root.drawn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiny_skia::{BlendMode, PixmapPaint};

    /// A layer put down as tiny-skia does it for a whole layer (how `pop_layer` did it before 1.0.21).
    fn as_before(below: &mut Pixmap, layer: &Pixmap, opacity: f32, clip: Option<&Mask>, mask: Option<&Mask>) {
        let mut l = layer.clone();
        if let Some(c) = clip {
            l.apply_mask(c);
        }
        if let Some(m) = mask {
            l.apply_mask(m);
        }
        let paint = PixmapPaint { opacity, blend_mode: BlendMode::SourceOver, quality: FilterQuality::Nearest };
        below.draw_pixmap(0, 0, l.as_ref(), &paint, Transform::identity(), None);
    }

    #[test]
    fn a_layer_is_put_down_as_before_to_within_a_level() {
        let (w, h) = (96u32, 80u32);
        let paint = |c: Rgba| Paint { shader: Shader::SolidColor(c.color()), anti_alias: true, ..Default::default() };
        let mut below = Pixmap::new(w, h).unwrap();
        below.fill_path(&ellipse(40.0, 40.0, 30.0, 22.0).unwrap(), &paint(Rgba(40, 90, 200, 180)), FillRule::Winding, Transform::identity(), None);
        let mut layer = Pixmap::new(w, h).unwrap();
        layer.fill_path(&rounded_rect(10.0, 12.0, 70.0, 50.0, 9.0).unwrap(), &paint(Rgba(250, 200, 30, 255)), FillRule::Winding, Transform::identity(), None);
        layer.fill_path(&ellipse(60.0, 30.0, 25.0, 25.0).unwrap(), &paint(Rgba(20, 220, 120, 90)), FillRule::Winding, Transform::identity(), None);
        let mut clip = Mask::new(w, h).unwrap();
        clip.fill_path(&ellipse(48.0, 40.0, 36.0, 30.0).unwrap(), FillRule::Winding, true, Transform::identity());
        let mut fade = Pixmap::new(w, h).unwrap();
        let across = LinearGradient::new(Point::from_xy(0.0, 0.0), Point::from_xy(96.0, 0.0), stops(&[(0.0, Rgba(0, 0, 0, 0)), (1.0, Rgba::BLACK)]), SpreadMode::Pad, Transform::identity()).unwrap();
        fade.fill_rect(Rect::from_xywh(0.0, 0.0, 96.0, 80.0).unwrap(), &Paint { shader: across, ..Default::default() }, Transform::identity(), None);
        let fade = Mask::from_pixmap(fade.as_ref(), MaskType::Alpha);
        for (opacity, clip, mask) in [(1.0, None, None), (0.85, None, None), (1.0, Some(&clip), None), (0.6, Some(&clip), Some(&fade)), (1.0, None, Some(&fade))] {
            let mut want = below.clone();
            as_before(&mut want, &layer, opacity, clip, mask);
            let mut got = below.clone();
            put_down(got.data_mut(), layer.data(), w as usize, (0, 0, w, h), opacity, clip.map(Mask::data), mask.map(Mask::data));
            let off = want.data().iter().zip(got.data()).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            assert!(off <= 2, "opacity {opacity}, a clip {}, a mask {}: off by {off} levels", clip.is_some(), mask.is_some());
        }
    }

    #[test]
    fn a_group_faded_where_it_lies_is_the_group_faded_through_a_layer() {
        let draw = |through_a_layer: bool| {
            let mut cv = Canvas::new(80, 60).unwrap();
            if through_a_layer {
                // (something drawn first, though it shows nothing: the fade then gets a layer of its own)
                cv.fill(rounded_rect(0.0, 0.0, 80.0, 60.0, 0.0), &Fill::Solid(Rgba(0, 0, 0, 0)));
            }
            cv.push_opacity(0.6);
            cv.fill(ellipse(30.0, 30.0, 22.0, 18.0), &Fill::Solid(Rgba(240, 60, 20, 200)));
            cv.fill(rounded_rect(25.0, 10.0, 40.0, 30.0, 6.0), &Fill::Solid(Rgba(30, 90, 250, 150)));
            cv.push_clip(&ellipse(50.0, 30.0, 20.0, 20.0).unwrap());
            cv.fill(rounded_rect(0.0, 0.0, 80.0, 60.0, 0.0), &Fill::Solid(Rgba(255, 255, 255, 90)));
            cv.pop_layer();
            cv.pop_layer();
            cv.finish()
        };
        let (a, b) = (draw(false), draw(true));
        let off = a.data().iter().zip(b.data()).map(|(x, y)| x.abs_diff(*y)).max().unwrap();
        assert!(a.data().iter().any(|v| *v != 0) && off <= 2, "off by {off} levels");
    }

    #[test]
    fn only_the_part_drawn_on_is_put_down_and_a_stamp_lands_where_it_is_put() {
        // a layer drawn on in one corner changes nothing elsewhere, and one nothing was drawn on changes nothing
        let mut cv = Canvas::new(64, 64).unwrap();
        cv.fill(rounded_rect(0.0, 0.0, 64.0, 64.0, 0.0), &Fill::Solid(Rgba(10, 20, 30, 255)));
        cv.push_opacity(0.5);
        cv.pop_layer();
        cv.push_opacity(1.0);
        cv.fill(rounded_rect(40.0, 40.0, 10.0, 10.0, 0.0), &Fill::Solid(Rgba::WHITE));
        assert_eq!(cv.layers.last().unwrap().drawn.map(|d| (d.0 >= 36, d.1 >= 36, d.2 <= 54, d.3 <= 54)), Some((true, true, true, true)));
        cv.pop_layer();
        let mut stamp = Pixmap::new(4, 4).unwrap();
        stamp.fill(Color::from_rgba8(255, 0, 0, 255));
        cv.stamp(&stamp, 2, 3, None, None);
        cv.stamp(&stamp, 62, -2, None, None);
        let pix = cv.finish();
        let at = |x: usize, y: usize| pix.data()[(y * 64 + x) * 4..][..4].to_vec();
        assert_eq!(at(20, 20), vec![10, 20, 30, 255]);
        assert_eq!(at(45, 45), vec![255, 255, 255, 255]);
        assert_eq!((at(2, 3), at(5, 6), at(6, 6), at(1, 3)), (vec![255, 0, 0, 255], vec![255, 0, 0, 255], vec![10, 20, 30, 255], vec![10, 20, 30, 255]));
        assert_eq!((at(63, 0), at(63, 1), at(63, 2), at(61, 0)), (vec![255, 0, 0, 255], vec![255, 0, 0, 255], vec![10, 20, 30, 255], vec![10, 20, 30, 255]), "a stamp off the edge shows where it is on");
    }
    /// `upright_at` says where a mark of a turned canvas, turned back, lands: an oval drawn there has its middle at
    /// that spot of the canvas (to a twentieth of a pixel: tiny-skia sets an edge to a quarter of one) and lies
    /// straight, as the same oval drawn at that spot with no turn at all. A canvas that scales, or a mark not turned
    /// back by as much as the canvas turns, has no such spot.
    #[test]
    fn a_mark_turned_back_on_a_turned_canvas_is_upright_where_upright_at_says() {
        let middle = |pix: &Pixmap| {
            let (mut n, mut x, mut y) = (0.0f64, 0.0f64, 0.0f64);
            for (i, p) in pix.data().chunks_exact(4).enumerate() {
                let a = f64::from(p[3]);
                (n, x, y) = (n + a, x + a * ((i % 200) as f64 + 0.5), y + a * ((i / 200) as f64 + 0.5));
            }
            (x / n, y / n, n)
        };
        // how many pixels of two pictures are more than two levels apart, and the most any is
        let apart = |a: &Pixmap, b: &Pixmap| (a.data().chunks_exact(4).zip(b.data().chunks_exact(4)).filter(|(p, q)| p[3].abs_diff(q[3]) > 2).count(), a.data().iter().zip(b.data()).map(|(p, q)| p.abs_diff(*q)).max().unwrap());
        for (turn, moved, at) in [(0.0, (0.0, 0.0), (60.3, 71.6)), (0.0, (-13.0, 7.0), (60.3, 71.6)), (37.0, (-13.0, 7.0), (90.4, 55.7)), (-118.5, (4.0, -9.0), (120.1, 100.9)), (203.3, (0.0, 0.0), (77.7, 130.2)), (90.0, (11.0, 3.0), (100.0, 80.0)), (0.7, (0.0, 0.0), (31.2, 40.9))] {
            let mut cv = Canvas::new(200, 160).unwrap();
            cv.push_translate(moved.0, moved.1);
            cv.push_rotate(turn, 100.0, 80.0);
            let spin = -turn;
            let on = cv.upright_at(at.0, at.1, spin).unwrap_or_else(|| panic!("turned {turn}: no spot"));
            // the mark as the map's marks are drawn: turned back about its own place
            cv.push_rotate(spin, at.0, at.1);
            cv.fill(ellipse(at.0, at.1, 17.3, 6.4), &Fill::Solid(Rgba::WHITE));
            cv.pop_transform();
            let drawn = cv.finish();
            let (x, y, n) = middle(&drawn);
            assert!(n > 300.0 * 255.0 && (x - on.0).abs() < 0.05 && (y - on.1).abs() < 0.05, "turned {turn}, moved {moved:?}: drawn at ({x:.3}, {y:.3}), said {on:?}");
            // the same oval drawn there with no turn, and one left as the canvas is turned
            let mut straight = Canvas::new(200, 160).unwrap();
            straight.push_moved(on.0, on.1);
            straight.fill(ellipse(0.0, 0.0, 17.3, 6.4), &Fill::Solid(Rgba::WHITE));
            let straight = straight.finish();
            let (far, most) = apart(&drawn, &straight);
            assert!(far <= 6 && most <= 40, "turned {turn}, moved {moved:?}: {far} pixels off the oval drawn straight, by {most} levels at most");
            if turn.abs() > 30.0 && turn.abs() != 180.0 {
                let mut askew = Canvas::new(200, 160).unwrap();
                askew.push_translate(moved.0, moved.1);
                askew.push_rotate(turn, 100.0, 80.0);
                askew.fill(ellipse(at.0, at.1, 17.3, 6.4), &Fill::Solid(Rgba::WHITE));
                assert!(apart(&askew.finish(), &straight).0 > 100, "turned {turn}: an oval not turned back lies askew");
            }
        }
        let mut cv = Canvas::new(200, 160).unwrap();
        cv.push_rotate(30.0, 100.0, 80.0);
        assert!(cv.upright_at(50.0, 50.0, -30.0).is_some());
        assert!(cv.upright_at(50.0, 50.0, 0.0).is_none() && cv.upright_at(50.0, 50.0, -29.0).is_none() && cv.upright_at(50.0, 50.0, 30.0).is_none(), "not turned back by as much");
        cv.push_scale(1.25, 1.25);
        assert!(cv.upright_at(50.0, 50.0, -30.0).is_none(), "a canvas that scales");
        let mut cv = Canvas::new(200, 160).unwrap();
        cv.push_scale(0.9, 0.9);
        assert!(cv.upright_at(50.0, 50.0, 0.0).is_none(), "a canvas that scales");
        // what `push_moved` begins ends with `pop_transform`, and the transforms before it are back
        let mut cv = Canvas::new(200, 160).unwrap();
        cv.push_translate(5.0, 6.0);
        cv.push_moved(50.0, 40.0);
        assert_eq!(cv.moved_by(), Some((50.0, 40.0)));
        cv.pop_transform();
        assert_eq!(cv.moved_by(), Some((5.0, 6.0)));
    }

    /// A picture with something of every kind in it: flat parts, hard edges, a slope of colour, see-through parts.
    fn picture(w: u32, h: u32, clear_edge: bool) -> Pixmap {
        let mut p = Pixmap::new(w, h).unwrap();
        for (i, px) in p.data_mut().chunks_exact_mut(4).enumerate() {
            let (x, y) = (i as u32 % w, i as u32 / w);
            let edge = clear_edge && (x < 3 || y < 3 || x >= w - 3 || y >= h - 3);
            let a = if edge || (x / 9 + y / 7) % 5 == 0 { 0 } else if (x / 5) % 3 == 0 { 140 } else { 255 };
            let c = [(x * 255 / w) as u8, if (x / 4 + y / 4) % 2 == 0 { 230 } else { 20 }, (y * 255 / h) as u8];
            px.copy_from_slice(&[(u32::from(c[0]) * a / 255) as u8, (u32::from(c[1]) * a / 255) as u8, (u32::from(c[2]) * a / 255) as u8, a as u8]);
        }
        p
    }

    #[test]
    fn a_picture_is_put_down_as_tiny_skia_puts_it_to_within_two_levels() {
        let pic = picture(64, 48, true);
        let draw = |as_before: bool, turn: f64, scale: f64, at: (f64, f64), opacity: f64| {
            Canvas::pictures_as_before(as_before);
            let mut cv = Canvas::new(150, 120).unwrap();
            cv.fill(rounded_rect(10.0, 10.0, 120.0, 90.0, 12.0), &Fill::Solid(Rgba(30, 60, 200, 170)));
            cv.push_translate(3.3, -2.7);
            cv.push_rotate(turn, 70.0, 55.0);
            cv.image(&pic, at.0, at.1, 64.0 * scale, 48.0 * scale, opacity);
            let out = cv.finish();
            Canvas::pictures_as_before(false);
            out
        };
        let mut drawn = 0;
        for (turn, scale, at, opacity) in [
            (0.0, 1.0, (20.0, 30.0), 1.0), (0.0, 1.0, (20.4, 30.7), 0.9), (0.0, 1.73, (11.2, 5.9), 1.0), (0.0, 0.37, (60.6, 40.1), 0.55),
            (33.0, 1.3, (30.5, 20.25), 0.9), (-118.0, 0.8, (40.0, 33.0), 1.0), (90.0, 2.6, (-30.0, -20.0), 0.75), (7.0, 3.9, (-90.3, -70.8), 1.0),
            (180.0, 1.0, (140.0, 100.0), 1.0),
        ] {
            let (was, is) = (draw(true, turn, scale, at, opacity), draw(false, turn, scale, at, opacity));
            let off = was.data().iter().zip(is.data()).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            assert!(off <= 2, "turned {turn}, {scale} times, at {at:?}, opacity {opacity}: off by {off} levels");
            drawn += was.data().chunks_exact(4).zip(is.data().chunks_exact(4)).filter(|(a, _)| a[1] > 200).count();
        }
        assert!(drawn > 5000, "the picture shows: {drawn}");
        // a picture with no clear edge, straight: the same pixels are on it (its edge is where tiny-skia has it)
        let full = picture(40, 30, false);
        for (scale, at, moved) in [(1.0, (10.0, 10.0), 0.0), (2.3, (7.3, 4.6), 0.0), (0.61, (33.25, 41.75), 0.0), (3.0, (-20.2, -11.9), 0.0), (1.0, (10.6, 10.2), 0.0), (2.3, (7.3, 4.6), 0.4), (0.61, (33.25, 41.75), 7.3), (3.0, (-20.2, -11.9), -3.6), (1.0, (10.6, 10.2), 5.5)] {
            let draw = |as_before: bool| {
                Canvas::pictures_as_before(as_before);
                let mut cv = Canvas::new(100, 90).unwrap();
                if moved != 0.0 {
                    cv.push_translate(moved, moved / 2.0);
                }
                cv.image(&full, at.0, at.1, 40.0 * scale, 30.0 * scale, 1.0);
                Canvas::pictures_as_before(false);
                cv.finish()
            };
            let (was, is) = (draw(true), draw(false));
            let off = was.data().iter().zip(is.data()).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            let bad: Vec<(usize, usize, u8, u8)> = was.data().chunks_exact(4).zip(is.data().chunks_exact(4)).enumerate().filter(|(_, (a, b))| a[3].abs_diff(b[3]) > 2).map(|(i, (a, b))| (i % 100, i / 100, a[3], b[3])).collect();
            assert!(off <= 2, "no clear edge, {scale} times, at {at:?}, moved {moved}: off by {off} levels; {} pixels, the first {:?}, the last {:?}", bad.len(), &bad[..bad.len().min(6)], bad.last());
        }
    }

    #[test]
    fn a_clip_and_masks_begun_on_an_empty_layer_are_those_through_layers() {
        // the see-through map's groups (two masks and a fade, one in the other) and the round map's (a fade, a
        // clip inside it after something is drawn), each drawn straight on the layer and through layers of their own
        let pic = picture(64, 48, true);
        let draw = |through_layers: bool| {
            let mut cv = Canvas::new(120, 100).unwrap();
            let nothing = |cv: &mut Canvas| {
                if through_layers {
                    // (something drawn first, though it shows nothing: the group then gets a layer of its own)
                    cv.fill(rounded_rect(0.0, 0.0, 120.0, 100.0, 0.0), &Fill::Solid(Rgba(0, 0, 0, 0)));
                }
            };
            nothing(&mut cv);
            cv.push_opacity_mask(&Fill::Linear((0.0, 10.0), (0.0, 40.0), vec![(0.0, Rgba(0, 0, 0, 0)), (1.0, Rgba::BLACK)]), None);
            nothing(&mut cv);
            cv.push_opacity_mask(&Fill::Radial(60.0, 55.0, 50.0, vec![(0.0, Rgba::BLACK), (0.45, Rgba::BLACK), (1.0, Rgba(0, 0, 0, 0))]), None);
            nothing(&mut cv);
            cv.push_opacity(0.65);
            cv.image(&pic, 5.5, 8.25, 110.0, 84.0, 1.0);
            cv.fill(ellipse(40.0, 60.0, 14.0, 9.0), &Fill::Solid(Rgba(250, 210, 40, 255)));
            cv.pop_layer();
            cv.pop_layer();
            cv.pop_layer();
            cv.fill(ellipse(90.0, 20.0, 10.0, 10.0), &Fill::Solid(Rgba(255, 255, 255, 200)));
            nothing(&mut cv);
            cv.push_clip(&ellipse(70.0, 70.0, 28.0, 20.0).unwrap());
            cv.push_rotate(25.0, 70.0, 70.0);
            cv.image(&pic, 30.0, 40.0, 96.0, 72.0, 0.9);
            cv.pop_transform();
            cv.fill(rounded_rect(0.0, 0.0, 120.0, 100.0, 0.0), &Fill::Solid(Rgba(20, 200, 90, 60)));
            cv.pop_layer();
            cv.stroke(ellipse(70.0, 70.0, 28.0, 20.0), Pen::new(Rgba(255, 255, 255, 170), 1.5));
            let out = cv.finish();
            assert!(Canvas::kept_are_empty(), "nothing of it is left in the pictures kept");
            out
        };
        let (a, b) = (draw(false), draw(true));
        let off = a.data().iter().zip(b.data()).map(|(x, y)| x.abs_diff(*y)).max().unwrap();
        assert!(a.data().iter().filter(|v| **v != 0).count() > 3000 && off <= 2, "off by {off} levels");
        // what is outside a clip begun on an empty layer is gone, drawn there or not
        let mut cv = Canvas::new(60, 60).unwrap();
        cv.push_clip(&rounded_rect(20.0, 20.0, 20.0, 20.0, 0.0).unwrap());
        cv.fill(rounded_rect(0.0, 0.0, 60.0, 60.0, 0.0), &Fill::Solid(Rgba(200, 10, 10, 255)));
        cv.image(&pic, 0.0, 0.0, 60.0, 60.0, 1.0);
        cv.pop_layer();
        cv.fill(rounded_rect(50.0, 50.0, 5.0, 5.0, 0.0), &Fill::Solid(Rgba::WHITE));
        let pix = cv.finish();
        let at = |x: usize, y: usize| pix.data()[(y * 60 + x) * 4 + 3];
        assert_eq!((at(5, 5), at(30, 10), at(45, 30), at(52, 52)), (0, 0, 0, 255), "outside the clip");
        assert_eq!(at(30, 30), 255, "inside it");
    }
    #[test]
    fn a_picture_mostly_empty_is_put_down_as_any_other() {
        // walls and a faint floor in a few rooms, nothing between them
        let mut pix = Pixmap::new(300, 220).unwrap();
        for (i, px) in pix.data_mut().chunks_exact_mut(4).enumerate() {
            let (x, y) = (i % 300, i / 300);
            let room = (x % 100 > 17 && x % 100 < 80 && y % 110 > 30 && y % 110 < 95) || (x > 281 && y > 200) || (x < 2 && y < 40);
            if room {
                px.copy_from_slice(if x % 100 < 20 || y % 110 < 33 { &[190, 225, 235, 235] } else { &[22, 26, 30, 34] });
            }
        }
        let sparse = Sparse::new(pix.clone());
        assert!(sparse.full.iter().filter(|f| !**f).count() * 3 > sparse.full.len(), "a third of it is empty");
        let mut places = vec![(1.1, (-40.3, -20.7), (0.0, 0.0)), (1.1, (13.25, 9.5), (-7.5, 3.25)), (0.55, (20.0, 30.0), (4.0, 4.0)), (2.7, (-300.4, -200.2), (1.5, 0.0)), (1.0, (10.5, 10.5), (0.0, 0.0)), (1.0, (-10.0, 5.0), (3.0, 2.0))];
        // (and at many parts of a pixel, so that spots fall on the last pixel of a block with the next one full)
        places.extend((0..60).map(|k| (0.37 + 0.071 * f64::from(k), (-33.0 + 1.37 * f64::from(k), -17.0 + 0.61 * f64::from(k)), (0.13 * f64::from(k % 7), 0.0))));
        for (scale, at, moved) in places {
            let draw = |gaps: bool| {
                let mut cv = Canvas::new(260, 200).unwrap();
                cv.push_translate(moved.0, moved.1);
                if gaps {
                    cv.picture(&sparse, at.0, at.1, 300.0 * scale, 220.0 * scale, 0.8);
                } else {
                    cv.image(&pix, at.0, at.1, 300.0 * scale, 220.0 * scale, 0.8);
                }
                cv.finish()
            };
            let (a, b) = (draw(true), draw(false));
            assert!(a.data() == b.data() && a.data().iter().any(|v| *v != 0), "{scale} times, at {at:?}, moved {moved:?}");
        }
    }
}
