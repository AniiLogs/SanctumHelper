//! A small retained-state drawing surface over tiny-skia, shaped like WPF's DrawingContext as the overlay used it:
//! a transform stack and layers (opacity, a clip, an opacity mask) that are composited when popped.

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
    clip: Option<Mask>,
    mask: Option<Mask>,
    /// The part drawn on so far (x0, y0, x1, y1; the ends not in it), None while nothing is: a layer is put down on
    /// the one below only there.
    drawn: Option<Part>,
}

pub type Part = (u32, u32, u32, u32);

/// What a `pop_layer` ends: a layer of its own, or a fade of what the layer under it holds (`push_opacity` on a layer
/// nothing is drawn on yet: all that is drawn until the pop is that group, so it is drawn straight on the layer and
/// made fainter where it lies when popped, with no layer made, wiped and put down for it).
enum Group {
    Layer,
    Fade(f32),
}

fn both(a: Option<Part>, b: Part) -> Part {
    a.map_or(b, |a| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))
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

pub struct Canvas {
    groups: Vec<Group>,
    layers: Vec<Layer>,
    transforms: Vec<Transform>,
    w: u32,
    h: u32,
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
        Some(Canvas { groups: vec![], layers: vec![Layer { pix, opacity: 1.0, clip: None, mask: None, drawn: None }], transforms: vec![Transform::identity()], w: w.max(1), h: h.max(1) })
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

    /// Something is drawn on the top layer inside `r` (in the current transform), and `grow` pixels around it.
    fn mark(&mut self, r: Rect, grow: f32) {
        let mut p = [Point::from_xy(r.left(), r.top()), Point::from_xy(r.right(), r.top()), Point::from_xy(r.left(), r.bottom()), Point::from_xy(r.right(), r.bottom())];
        self.t().map_points(&mut p);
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
        if part.0 < part.2 && part.1 < part.3 {
            let top = self.layers.last_mut().unwrap();
            top.drawn = Some(both(top.drawn, part));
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

    fn new_layer(&mut self, opacity: f64, clip: Option<Mask>, mask: Option<Mask>) {
        let pix = blank(self.w, self.h).unwrap();
        self.layers.push(Layer { pix, opacity: opacity.clamp(0.0, 1.0) as f32, clip, mask, drawn: None });
        self.groups.push(Group::Layer);
    }

    /// Everything until `pop_layer` is drawn at this opacity.
    pub fn push_opacity(&mut self, opacity: f64) {
        if self.layers.last().unwrap().drawn.is_none() {
            self.groups.push(Group::Fade(opacity.clamp(0.0, 1.0) as f32));
        } else {
            self.new_layer(opacity, None, None);
        }
    }

    /// Everything until `pop_layer` is clipped to this shape (in the current transform).
    pub fn push_clip(&mut self, shape: &Path) {
        let mut m = Mask::new(self.w, self.h).unwrap();
        m.fill_path(shape, FillRule::Winding, true, self.t());
        self.new_layer(1.0, Some(m), None);
    }

    /// Everything until `pop_layer` takes its alpha from this fill's alpha (WPF's PushOpacityMask).
    pub fn push_opacity_mask(&mut self, fill: &Fill) {
        let mut p = Pixmap::new(self.w, self.h).unwrap();
        if let Some(shader) = fill.shader() {
            let paint = Paint { shader, anti_alias: true, ..Default::default() };
            p.fill_rect(Rect::from_xywh(0.0, 0.0, self.w as f32, self.h as f32).unwrap(), &paint, self.t(), None);
        }
        let m = Mask::from_pixmap(p.as_ref(), MaskType::Alpha);
        self.new_layer(1.0, None, Some(m));
    }

    pub fn pop_layer(&mut self) {
        match self.groups.pop() {
            None => return,
            Some(Group::Layer) => {}
            Some(Group::Fade(opacity)) => {
                let (w, k) = (self.w as usize, (opacity * 255.0).round() as u32);
                let top = self.layers.last_mut().unwrap();
                if let (Some(p), true) = (top.drawn, k < 255) {
                    for y in p.1 as usize..p.3 as usize {
                        for px in top.pix.data_mut()[(y * w + p.0 as usize) * 4..(y * w + p.2 as usize) * 4].chunks_exact_mut(4) {
                            let v = u32::from_le_bytes([px[0], px[1], px[2], px[3]]);
                            if v != 0 {
                                px.copy_from_slice(&(pair_times(v & 0x00FF_00FF, k) | (pair_times((v >> 8) & 0x00FF_00FF, k) << 8)).to_le_bytes());
                            }
                        }
                    }
                }
                return;
            }
        }
        let l = self.layers.pop().unwrap();
        // (a layer nothing was drawn on puts nothing down)
        if let Some(part) = l.drawn {
            let w = self.w as usize;
            let below = self.layers.last_mut().unwrap();
            put_down(below.pix.data_mut(), l.pix.data(), w, part, l.opacity, l.clip.as_ref().map(Mask::data), l.mask.as_ref().map(Mask::data));
            below.drawn = Some(both(below.drawn, part));
        }
        kept(l.pix, Some(l.drawn));
    }

    /// A finished picture that has been shown (`finish`): kept for the next drawing of its size.
    pub fn done_with(pix: Pixmap) {
        kept(pix, None);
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
        if w <= 0.0 || h <= 0.0 || img.width() == 0 {
            return;
        }
        let sx = (w / f64::from(img.width())) as f32;
        let sy = (h / f64::from(img.height())) as f32;
        let it = Transform::from_row(sx, 0.0, 0.0, sy, x as f32, y as f32);
        // WPF scales pictures linearly by default
        let quality = FilterQuality::Bilinear;
        let pattern = Pattern::new(img.as_ref(), SpreadMode::Pad, quality, opacity as f32, it);
        let paint = Paint { shader: pattern, anti_alias: false, ..Default::default() };
        let t = self.t();
        if let Some(r) = Rect::from_xywh(x as f32, y as f32, w as f32, h as f32) {
            self.mark(r, 0.0);
            self.top().fill_rect(r, &paint, t, None);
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
}
