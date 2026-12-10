//! More of OpenCV in plain Rust: morphology, connected components, box blur, the Hanning window, template matching
//! (CCoeffNormed, with or without a mask), CLAHE, phase correlation and warpAffine. 8-bit results follow OpenCV 4.10's
//! arithmetic; correlations are computed in double, within 1e-4 of OpenCV's floats.

use crate::cv::{Mat, MatF, round_i};
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};
use std::sync::{Arc, LazyLock, Mutex};

// ---------------------------------------------------------------------------------------------- morphology

/// A structuring element: (width, height, 0/1 cells).
#[derive(Clone, Debug)]
pub struct Kernel {
    pub w: usize,
    pub h: usize,
    pub cells: Vec<bool>,
}

impl Kernel {
    pub fn rect(w: usize, h: usize) -> Kernel {
        Kernel { w, h, cells: vec![true; w * h] }
    }

    /// getStructuringElement(MORPH_ELLIPSE).
    pub fn ellipse(w: usize, h: usize) -> Kernel {
        let (r, c) = ((h / 2) as i64, (w / 2) as i64);
        let inv_r2 = if r != 0 { 1.0 / (r * r) as f64 } else { 0.0 };
        let mut cells = vec![false; w * h];
        for i in 0..h as i64 {
            let dy = i - r;
            let (j1, j2) = if dy.abs() <= r {
                let dx = round_i(c as f64 * (((r * r - dy * dy) as f64) * inv_r2).sqrt());
                ((c - dx).max(0), (c + dx + 1).min(w as i64))
            } else {
                (0, 0)
            };
            for j in j1..j2 {
                cells[(i as usize) * w + j as usize] = true;
            }
        }
        Kernel { w, h, cells }
    }
}

fn morph(src: &Mat, k: &Kernel, dilate: bool) -> Mat {
    let (ax, ay) = ((k.w / 2) as i64, (k.h / 2) as i64);
    let offs: Vec<(i64, i64)> = (0..k.h).flat_map(|y| (0..k.w).map(move |x| (x, y))).filter(|&(x, y)| k.cells[y * k.w + x]).map(|(x, y)| (x as i64 - ax, y as i64 - ay)).collect();
    let rect = offs.len() == k.w * k.h;
    let c = src.c;
    let pick = |a: u8, b: u8| if dilate { a.max(b) } else { a.min(b) };
    let init = if dilate { 0u8 } else { 255u8 };
    if rect {
        // separable: rows, then columns (outside the image doesn't count)
        let mut tmp = Mat::new(src.w, src.h, c);
        for y in 0..src.h {
            for x in 0..src.w as i64 {
                for ch in 0..c {
                    let mut v = init;
                    for dx in -ax..(k.w as i64 - ax) {
                        let xx = x + dx;
                        if xx >= 0 && xx < src.w as i64 {
                            v = pick(v, src.data[(y * src.w + xx as usize) * c + ch]);
                        }
                    }
                    tmp.data[(y * src.w + x as usize) * c + ch] = v;
                }
            }
        }
        let mut o = Mat::new(src.w, src.h, c);
        for y in 0..src.h as i64 {
            for x in 0..src.w {
                for ch in 0..c {
                    let mut v = init;
                    for dy in -ay..(k.h as i64 - ay) {
                        let yy = y + dy;
                        if yy >= 0 && yy < src.h as i64 {
                            v = pick(v, tmp.data[(yy as usize * src.w + x) * c + ch]);
                        }
                    }
                    o.data[(y as usize * src.w + x) * c + ch] = v;
                }
            }
        }
        return o;
    }
    let mut o = Mat::new(src.w, src.h, c);
    for y in 0..src.h as i64 {
        for x in 0..src.w as i64 {
            for ch in 0..c {
                let mut v = init;
                for &(dx, dy) in &offs {
                    let (xx, yy) = (x + dx, y + dy);
                    if xx >= 0 && yy >= 0 && xx < src.w as i64 && yy < src.h as i64 {
                        v = pick(v, src.data[(yy as usize * src.w + xx as usize) * c + ch]);
                    }
                }
                o.data[(y as usize * src.w + x as usize) * c + ch] = v;
            }
        }
    }
    o
}

pub fn dilate(src: &Mat, k: &Kernel) -> Mat {
    morph(src, k, true)
}

pub fn erode(src: &Mat, k: &Kernel) -> Mat {
    morph(src, k, false)
}

pub fn open(src: &Mat, k: &Kernel) -> Mat {
    dilate(&erode(src, k), k)
}

pub fn gradient(src: &Mat, k: &Kernel) -> Mat {
    let (d, e) = (dilate(src, k), erode(src, k));
    Mat { data: d.data.iter().zip(&e.data).map(|(a, b)| a.saturating_sub(*b)).collect(), ..d }
}

// ---------------------------------------------------------------------------------------------- components

/// One connected region: (left, top, width, height, area) and its centroid.
#[derive(Clone, Debug, PartialEq)]
pub struct Component {
    pub left: usize,
    pub top: usize,
    pub width: usize,
    pub height: usize,
    pub area: usize,
    pub cx: f64,
    pub cy: f64,
}

/// connectedComponentsWithStats (8-connected): label 0 the background, the rest numbered in raster order.
pub fn components(src: &Mat) -> (Vec<u32>, Vec<Component>) {
    let (w, h) = (src.w, src.h);
    let mut parent: Vec<u32> = vec![0];
    fn find(p: &mut [u32], mut x: u32) -> u32 {
        while p[x as usize] != x {
            p[x as usize] = p[p[x as usize] as usize];
            x = p[x as usize];
        }
        x
    }
    let mut lab = vec![0u32; w * h];
    for y in 0..h {
        for x in 0..w {
            if src.data[y * w + x] == 0 {
                continue;
            }
            let mut ns = [0u32; 4];
            let mut n = 0;
            for (dx, dy) in [(-1i64, 0i64), (-1, -1), (0, -1), (1, -1)] {
                let (xx, yy) = (x as i64 + dx, y as i64 + dy);
                if xx >= 0 && yy >= 0 && xx < w as i64 {
                    let l = lab[yy as usize * w + xx as usize];
                    if l != 0 {
                        ns[n] = l;
                        n += 1;
                    }
                }
            }
            if n == 0 {
                let l = parent.len() as u32;
                parent.push(l);
                lab[y * w + x] = l;
            } else {
                let mut m = find(&mut parent, ns[0]);
                for &l in &ns[1..n] {
                    let r = find(&mut parent, l);
                    if r != m {
                        let (a, b) = (m.min(r), m.max(r));
                        parent[b as usize] = a;
                        m = a;
                    }
                }
                lab[y * w + x] = m;
            }
        }
    }
    // final labels in the order OpenCV's block scan meets each region: by its first 2 x 2 block (rows in pairs)
    let mut first: Vec<(usize, usize)> = vec![(usize::MAX, usize::MAX); parent.len()];
    for y in 0..h {
        for x in 0..w {
            let v = lab[y * w + x];
            if v != 0 {
                let r = find(&mut parent, v) as usize;
                first[r] = first[r].min((y / 2, x / 2));
            }
        }
    }
    let mut roots: Vec<usize> = (1..parent.len()).filter(|&i| find(&mut parent, i as u32) as usize == i && first[i].0 != usize::MAX).collect();
    roots.sort_by_key(|&r| first[r]);
    let mut map = vec![0u32; parent.len()];
    for (i, &r) in roots.iter().enumerate() {
        map[r] = i as u32 + 1;
    }
    let next = roots.len() as u32 + 1;
    for v in lab.iter_mut() {
        if *v != 0 {
            *v = map[find(&mut parent, *v) as usize];
        }
    }
    let n = next as usize;
    let mut st = vec![(usize::MAX, usize::MAX, 0usize, 0usize, 0usize, 0f64, 0f64); n];
    for y in 0..h {
        for x in 0..w {
            let s = &mut st[lab[y * w + x] as usize];
            s.0 = s.0.min(x);
            s.1 = s.1.min(y);
            s.2 = s.2.max(x);
            s.3 = s.3.max(y);
            s.4 += 1;
            s.5 += x as f64;
            s.6 += y as f64;
        }
    }
    let comps = st.into_iter().map(|s| if s.4 == 0 {
        Component { left: 0, top: 0, width: 0, height: 0, area: 0, cx: f64::NAN, cy: f64::NAN }
    } else {
        Component { left: s.0, top: s.1, width: s.2 - s.0 + 1, height: s.3 - s.1 + 1, area: s.4, cx: s.5 / s.4 as f64, cy: s.6 / s.4 as f64 }
    }).collect();
    (lab, comps)
}

// ---------------------------------------------------------------------------------------------- filters

/// reflect-101 index.
fn reflect(i: i64, n: i64) -> usize {
    if n == 1 {
        return 0;
    }
    let mut i = i;
    while i < 0 || i >= n {
        i = if i < 0 { -i } else { 2 * n - 2 - i };
    }
    i as usize
}

/// blur (normalized box filter, reflect-101 border) on a one-channel float image.
pub fn blur(src: &MatF, k: usize) -> MatF {
    let a = (k / 2) as i64;
    let (w, h) = (src.w as i64, src.h as i64);
    let mut tmp = vec![0f64; src.data.len()];
    for y in 0..h {
        for x in 0..w {
            let mut s = 0f64;
            for d in -a..(k as i64 - a) {
                s += f64::from(src.data[(y * w) as usize + reflect(x + d, w)]);
            }
            tmp[(y * w + x) as usize] = s;
        }
    }
    let mut o = MatF::new(src.w, src.h, 1);
    let scale = 1.0 / (k * k) as f64;
    for y in 0..h {
        for x in 0..w {
            let mut s = 0f64;
            for d in -a..(k as i64 - a) {
                s += tmp[reflect(y + d, h) * w as usize + x as usize];
            }
            o.data[(y * w + x) as usize] = (s * scale) as f32;
        }
    }
    o
}

/// createHanningWindow (CV_32F).
pub fn hanning(w: usize, h: usize) -> MatF {
    let c0 = 2.0 * std::f64::consts::PI / (w as f64 - 1.0);
    let c1 = 2.0 * std::f64::consts::PI / (h as f64 - 1.0);
    let wc: Vec<f64> = (0..w).map(|j| 0.5 * (1.0 - (c0 * j as f64).cos())).collect();
    let mut o = MatF::new(w, h, 1);
    for i in 0..h {
        let wr = 0.5 * (1.0 - (c1 * i as f64).cos());
        for j in 0..w {
            o.data[i * w + j] = (wr * wc[j]).sqrt() as f32;
        }
    }
    o
}

// ---------------------------------------------------------------------------------------------- FFT helpers

type C = Complex<f64>;

/// The transforms set up so far, by length: one is set up once and kept (the planners keep what they made).
static PLANS: LazyLock<Mutex<(FftPlanner<f64>, RealFftPlanner<f64>)>> = LazyLock::new(|| Mutex::new((FftPlanner::new(), RealFftPlanner::new())));

fn fft2(data: &mut [C], w: usize, h: usize, inverse: bool) {
    let (fr, fc) = {
        let mut p = PLANS.lock().unwrap_or_else(|e| e.into_inner());
        if inverse { (p.0.plan_fft_inverse(w), p.0.plan_fft_inverse(h)) } else { (p.0.plan_fft_forward(w), p.0.plan_fft_forward(h)) }
    };
    for r in data.chunks_exact_mut(w) {
        fr.process(r);
    }
    let mut col = vec![Complex::new(0.0, 0.0); h];
    for x in 0..w {
        for y in 0..h {
            col[y] = data[y * w + x];
        }
        fc.process(&mut col);
        for y in 0..h {
            data[y * w + x] = col[y];
        }
    }
}

/// The next even length made of 2s, 3s and 5s only, at least n: where a transform is fast. A length with a big prime
/// in it takes several times as long (358 = 2 x 179 against 360).
fn fast_len(n: usize) -> usize {
    let mut k = (n + (n & 1)).max(2);
    loop {
        let mut m = k;
        for f in [2, 3, 5] {
            while m % f == 0 {
                m /= f;
            }
        }
        if m == 1 {
            return k;
        }
        k += 2;
    }
}

/// Two-dimensional transforms of real pictures on one w x h grid (w even). A smaller picture sits at the top left,
/// the rest is zeros. Half the spectrum is kept, as the other half of a real picture's mirrors it: w / 2 + 1
/// columns, stored column after column, so the column transforms run through memory in order.
struct Grid {
    w: usize,
    h: usize,
    hw: usize,
    rows: Arc<dyn RealToComplex<f64>>,
    rows_back: Arc<dyn ComplexToReal<f64>>,
    cols: Arc<dyn Fft<f64>>,
    cols_back: Arc<dyn Fft<f64>>,
}

impl Grid {
    /// The grid for correlations over an iw x ih picture: the next fast length each way. A valid correlation reads
    /// nothing past the picture's edge, so the zeros added leave every value of it as it was.
    fn over(iw: usize, ih: usize) -> Grid {
        let (w, h) = (fast_len(iw), fast_len(ih));
        let mut p = PLANS.lock().unwrap_or_else(|e| e.into_inner());
        let p = &mut *p;
        Grid { w, h, hw: w / 2 + 1, rows: p.1.plan_fft_forward(w), rows_back: p.1.plan_fft_inverse(w), cols: p.0.plan_fft_forward(h), cols_back: p.0.plan_fft_inverse(h) }
    }

    /// The spectrum of a vw x vh picture.
    fn spectrum(&self, v: &[f64], vw: usize, vh: usize) -> Vec<C> {
        let (hw, h) = (self.hw, self.h);
        let mut s = vec![Complex::new(0.0, 0.0); hw * h];
        let mut row = vec![0f64; self.w];
        let mut line = vec![Complex::new(0.0, 0.0); hw];
        let mut scratch = self.rows.make_scratch_vec();
        // a row of zeros transforms to zeros: only the picture's own rows are worked out
        for y in 0..vh {
            row[..vw].copy_from_slice(&v[y * vw..(y + 1) * vw]);
            row[vw..].fill(0.0);
            let done = self.rows.process_with_scratch(&mut row, &mut line, &mut scratch);
            debug_assert!(done.is_ok());
            for (x, c) in line.iter().enumerate() {
                s[x * h + y] = *c;
            }
        }
        let mut scratch = vec![Complex::new(0.0, 0.0); self.cols.get_inplace_scratch_len()];
        self.cols.process_with_scratch(&mut s, &mut scratch);
        s
    }

    /// The valid cross-correlation of two pictures from their spectra: out[(y, x)] = sum a[y + i][x + j] * b[i][j],
    /// rw x rh values.
    fn xcorr(&self, fa: &[C], fb: &[C], rw: usize, rh: usize) -> Vec<f64> {
        self.back(fa.iter().zip(fb).map(|(a, b)| a * b.conj()).collect(), rw, rh)
    }

    /// The top left rw x rh values of the picture a spectrum stands for (only those rows are transformed back).
    fn back(&self, mut s: Vec<C>, rw: usize, rh: usize) -> Vec<f64> {
        let (hw, h) = (self.hw, self.h);
        let mut scratch = vec![Complex::new(0.0, 0.0); self.cols_back.get_inplace_scratch_len()];
        self.cols_back.process_with_scratch(&mut s, &mut scratch);
        let n = (self.w * h) as f64;
        let mut o = vec![0f64; rw * rh];
        let mut row = vec![0f64; self.w];
        let mut line = vec![Complex::new(0.0, 0.0); hw];
        let mut scratch = self.rows_back.make_scratch_vec();
        for y in 0..rh {
            for (x, c) in line.iter_mut().enumerate() {
                *c = s[x * h + y];
            }
            // the first and the last value of a real row's half spectrum are real: what rounding left there goes
            line[0].im = 0.0;
            line[hw - 1].im = 0.0;
            let done = self.rows_back.process_with_scratch(&mut line, &mut row, &mut scratch);
            debug_assert!(done.is_ok());
            for (v, r) in o[y * rw..(y + 1) * rw].iter_mut().zip(&row) {
                *v = r / n;
            }
        }
        o
    }
}

/// Sliding window sums of a one-channel plane (summed-area table).
fn window_sums(v: &[f64], w: usize, h: usize, tw: usize, th: usize) -> Vec<f64> {
    let mut sat = vec![0f64; (w + 1) * (h + 1)];
    for y in 0..h {
        let mut row = 0f64;
        for x in 0..w {
            row += v[y * w + x];
            sat[(y + 1) * (w + 1) + x + 1] = sat[y * (w + 1) + x + 1] + row;
        }
    }
    let (rw, rh) = (w - tw + 1, h - th + 1);
    let mut o = vec![0f64; rw * rh];
    for y in 0..rh {
        for x in 0..rw {
            let s = |yy: usize, xx: usize| sat[yy * (w + 1) + xx];
            o[y * rw + x] = s(y + th, x + tw) - s(y, x + tw) - s(y + th, x) + s(y, x);
        }
    }
    o
}

fn planes(m: &Mat, scale: f64) -> Vec<Vec<f64>> {
    (0..m.c).map(|ch| m.data.iter().skip(ch).step_by(m.c).map(|&v| f64::from(v) * scale).collect()).collect()
}

/// matchTemplate(TM_CCOEFF_NORMED), without a mask: OpenCV's normalization (channels summed).
pub fn match_template(img: &Mat, tpl: &Mat) -> MatF {
    let (rw, rh) = (img.w + 1 - tpl.w, img.h + 1 - tpl.h);
    let area = (tpl.w * tpl.h) as f64;
    let ip = planes(img, 1.0);
    let tp = planes(tpl, 1.0);
    let means: Vec<f64> = tp.iter().map(|t| t.iter().sum::<f64>() / area).collect();
    let var: f64 = tp.iter().zip(&means).map(|(t, m)| t.iter().map(|v| (v - m) * (v - m)).sum::<f64>() / area).sum();
    if var < f64::EPSILON {
        return MatF { w: rw, h: rh, c: 1, data: vec![1.0; rw * rh] };
    }
    let tnorm = var.sqrt() / (1.0 / area).sqrt();
    let mut num = vec![0f64; rw * rh];
    let mut wsum2 = vec![0f64; rw * rh];
    let mut wmean2 = vec![0f64; rw * rh];
    let g = Grid::over(img.w, img.h);
    for ch in 0..img.c {
        let corr = g.xcorr(&g.spectrum(&ip[ch], img.w, img.h), &g.spectrum(&tp[ch], tpl.w, tpl.h), rw, rh);
        let s = window_sums(&ip[ch], img.w, img.h, tpl.w, tpl.h);
        let sq: Vec<f64> = ip[ch].iter().map(|v| v * v).collect();
        let s2 = window_sums(&sq, img.w, img.h, tpl.w, tpl.h);
        for i in 0..rw * rh {
            num[i] += corr[i] - s[i] * means[ch];
            wsum2[i] += s2[i];
            wmean2[i] += s[i] * s[i] / area;
        }
    }
    let data = (0..rw * rh).map(|i| {
        let t = (wsum2[i] - wmean2[i]).max(0.0).sqrt() * tnorm;
        let n = num[i];
        (if n.abs() < t { n / t } else if n.abs() < t * 1.125 { n.signum() } else { 0.0 }) as f32
    }).collect();
    MatF { w: rw, h: rh, c: 1, data }
}

/// matchTemplate(TM_CCOEFF_NORMED, mask) with a binary mask (Sanctum Helper's MaskedTemplate arithmetic: 8-bit as
/// 0-1, channels summed). Flat windows give NaN.
pub fn match_template_masked(img: &Mat, tpl: &Mat, mask: &Mat) -> MatF {
    Masked::from_u8(tpl, mask).run_u8(img)
}

// ---------------------------------------------------------------------------------------------- CLAHE

/// CLAHE (clip limit 2, 8 x 8 tiles) on an 8-bit gray image, OpenCV's arithmetic.
pub fn clahe(src: &Mat) -> Mat {
    const TILES: usize = 8;
    const HIST: usize = 256;
    let ext = if src.w % TILES == 0 && src.h % TILES == 0 {
        src.clone()
    } else {
        let (ew, eh) = (src.w + TILES - src.w % TILES, src.h + TILES - src.h % TILES);
        let mut e = Mat::new(ew, eh, 1);
        for y in 0..eh {
            for x in 0..ew {
                e.data[y * ew + x] = src.data[reflect(y as i64, src.h as i64) * src.w + reflect(x as i64, src.w as i64)];
            }
        }
        e
    };
    let (tw, th) = (ext.w / TILES, ext.h / TILES);
    let total = tw * th;
    let clip = ((2.0 * total as f64 / HIST as f64) as i64).max(1);
    let lut_scale = (HIST - 1) as f32 / total as f32;
    let mut luts = vec![[0u8; HIST]; TILES * TILES];
    for ty in 0..TILES {
        for tx in 0..TILES {
            let mut hist = [0i64; HIST];
            for y in ty * th..(ty + 1) * th {
                for x in tx * tw..(tx + 1) * tw {
                    hist[ext.data[y * ext.w + x] as usize] += 1;
                }
            }
            let mut clipped = 0i64;
            for v in hist.iter_mut() {
                if *v > clip {
                    clipped += *v - clip;
                    *v = clip;
                }
            }
            let batch = clipped / HIST as i64;
            let mut residual = clipped - batch * HIST as i64;
            for v in hist.iter_mut() {
                *v += batch;
            }
            if residual != 0 {
                let step = ((HIST as i64) / residual).max(1) as usize;
                let mut i = 0usize;
                while i < HIST && residual > 0 {
                    hist[i] += 1;
                    i += step;
                    residual -= 1;
                }
            }
            let mut sum = 0i64;
            for (i, v) in hist.iter().enumerate() {
                sum += v;
                luts[ty * TILES + tx][i] = (sum as f32 * lut_scale).round_ties_even().clamp(0.0, 255.0) as u8;
            }
        }
    }
    let (inv_tw, inv_th) = (1.0f32 / tw as f32, 1.0f32 / th as f32);
    let xs: Vec<(usize, usize, f32, f32)> = (0..src.w).map(|x| {
        let txf = x as f32 * inv_tw - 0.5;
        let tx1 = txf.floor() as i64;
        let xa = txf - tx1 as f32;
        ((tx1.max(0)) as usize, ((tx1 + 1).min(TILES as i64 - 1)) as usize, xa, 1.0 - xa)
    }).collect();
    let mut o = Mat::new(src.w, src.h, 1);
    for y in 0..src.h {
        let tyf = y as f32 * inv_th - 0.5;
        let ty1 = tyf.floor() as i64;
        let ya = tyf - ty1 as f32;
        let ya1 = 1.0 - ya;
        let (t1, t2) = (ty1.max(0) as usize, (ty1 + 1).min(TILES as i64 - 1) as usize);
        for x in 0..src.w {
            let (x1, x2, xa, xa1) = xs[x];
            let v = src.data[y * src.w + x] as usize;
            let l = |ty: usize, tx: usize| f32::from(luts[ty * TILES + tx][v]);
            let r = (l(t1, x1) * xa1 + l(t1, x2) * xa) * ya1 + (l(t2, x1) * xa1 + l(t2, x2) * xa) * ya;
            o.data[y * src.w + x] = r.round_ties_even().clamp(0.0, 255.0) as u8;
        }
    }
    o
}

// ---------------------------------------------------------------------------------------------- phase correlation

/// phaseCorrelate(a, b, window) as Sanctum Helper gets it: the shift of b against a, and the peak's response. The
/// window is ignored, as OpenCvSharp 4.10's PhaseCorrelate does (measured: its results are the unwindowed ones).
pub fn phase_correlate(a: &MatF, b: &MatF, _win: Option<&MatF>) -> (f64, f64, f64) {
    let (w, h) = (a.w, a.h);
    let wv = |_: usize| 1.0;
    let mut fa: Vec<Complex<f64>> = (0..w * h).map(|i| Complex::new(f64::from(a.data[i]) * wv(i), 0.0)).collect();
    let mut fb: Vec<Complex<f64>> = (0..w * h).map(|i| Complex::new(f64::from(b.data[i]) * wv(i), 0.0)).collect();
    fft2(&mut fa, w, h, false);
    fft2(&mut fb, w, h, false);
    let mut c: Vec<Complex<f64>> = fa.iter().zip(&fb).map(|(x, y)| {
        let p = x * y.conj();
        let m = p.norm();
        if m > 0.0 { p / m } else { Complex::new(0.0, 0.0) }
    }).collect();
    fft2(&mut c, w, h, true);
    // fftshift, then the peak and its 5 x 5 weighted centroid
    let mut s = vec![0f64; w * h];
    for y in 0..h {
        for x in 0..w {
            s[((y + h / 2) % h) * w + (x + w / 2) % w] = c[y * w + x].re / (w * h) as f64;
        }
    }
    let (mut best, mut bx, mut by) = (f64::MIN, 0usize, 0usize);
    for (i, &v) in s.iter().enumerate() {
        if v > best {
            best = v;
            bx = i % w;
            by = i / w;
        }
    }
    let (mut sum, mut sx, mut sy) = (0f64, 0f64, 0f64);
    for y in by.saturating_sub(2)..(by + 3).min(h) {
        for x in bx.saturating_sub(2)..(bx + 3).min(w) {
            let v = s[y * w + x];
            sum += v;
            sx += v * x as f64;
            sy += v * y as f64;
        }
    }
    let (cx, cy) = (sx / sum, sy / sum);
    ((w / 2) as f64 - cx, (h / 2) as f64 - cy, sum)
}

// ---------------------------------------------------------------------------------------------- warpAffine

/// warpAffine with a forward 2 x 3 matrix, constant 0 border, nearest or bilinear (OpenCV's fixed point).
pub fn warp_affine(src: &Mat, m: [f64; 6], dw: usize, dh: usize, linear: bool) -> Mat {
    let d = m[0] * m[4] - m[1] * m[3];
    let d = if d != 0.0 { 1.0 / d } else { 0.0 };
    let (a11, a22) = (m[4] * d, m[0] * d);
    let (a12, a21) = (m[1] * -d, m[3] * -d);
    let b1 = -a11 * m[2] - a12 * m[5];
    let b2 = -a21 * m[2] - a22 * m[5];
    let inv = [a11, a12, b1, a21, a22, b2];
    const AB_BITS: i32 = 10;
    const AB_SCALE: f64 = 1024.0;
    const INTER_BITS: i32 = 5;
    const TAB: i32 = 32;
    let round_delta: i64 = if linear { (AB_SCALE as i64) / TAB as i64 / 2 } else { (AB_SCALE as i64) / 2 };
    let c = src.c;
    // bilinear weights: 2 x 2 per 1/32 position, in 1/32768, summing to 32768
    let wtab: Vec<[i32; 4]> = (0..TAB * TAB).map(|k| {
        let (ay, ax) = ((k / TAB) as f32 / TAB as f32, (k % TAB) as f32 / TAB as f32);
        let vy = [1.0 - ay, ay];
        let vx = [1.0 - ax, ax];
        let mut t = [0i32; 4];
        for i in 0..2 {
            for j in 0..2 {
                t[i * 2 + j] = (vy[i] * vx[j] * 32768.0).round_ties_even() as i32;
            }
        }
        let sum: i32 = t.iter().sum();
        if sum != 32768 {
            let diff = sum - 32768;
            let (mut mi, mut ma) = (0usize, 0usize);
            for i in 0..4 {
                if t[i] < t[mi] {
                    mi = i;
                } else if t[i] > t[ma] {
                    ma = i;
                }
            }
            if diff < 0 { t[ma] -= diff } else { t[mi] -= diff }
        }
        t
    }).collect();
    let mut o = Mat::new(dw, dh, c);
    let px = |x: i64, y: i64, ch: usize| -> i32 {
        if x < 0 || y < 0 || x >= src.w as i64 || y >= src.h as i64 { 0 } else { i32::from(src.data[(y as usize * src.w + x as usize) * c + ch]) }
    };
    for y in 0..dh {
        let x0 = round_i((inv[1] * y as f64 + inv[2]) * AB_SCALE) + round_delta;
        let y0 = round_i((inv[4] * y as f64 + inv[5]) * AB_SCALE) + round_delta;
        for x in 0..dw {
            let adx = round_i(inv[0] * x as f64 * AB_SCALE);
            let bdx = round_i(inv[3] * x as f64 * AB_SCALE);
            for ch in 0..c {
                let v = if linear {
                    let xx = (x0 + adx) >> (AB_BITS - INTER_BITS);
                    let yy = (y0 + bdx) >> (AB_BITS - INTER_BITS);
                    let (sx, sy) = (xx >> INTER_BITS, yy >> INTER_BITS);
                    let w = wtab[(((yy & (TAB as i64 - 1)) * TAB as i64) + (xx & (TAB as i64 - 1))) as usize];
                    if sx >= src.w as i64 || sx + 1 < 0 || sy >= src.h as i64 || sy + 1 < 0 {
                        0
                    } else {
                        let s = px(sx, sy, ch) * w[0] + px(sx + 1, sy, ch) * w[1] + px(sx, sy + 1, ch) * w[2] + px(sx + 1, sy + 1, ch) * w[3];
                        ((s + (1 << 14)) >> 15).clamp(0, 255) as u8
                    }
                } else {
                    let sx = (x0 + adx) >> AB_BITS;
                    let sy = (y0 + bdx) >> AB_BITS;
                    px(sx, sy, ch) as u8
                };
                o.data[(y * dw + x) * c + ch] = v;
            }
        }
    }
    o
}

// ---------------------------------------------------------------------------------------------- more for the trackers

/// cv::circle filled (LINE_8, no shift): OpenCV's midpoint algorithm, painting `set(x0, x1, y)` spans.
pub fn circle_spans(w: usize, h: usize, cx: i64, cy: i64, radius: i64, mut set: impl FnMut(usize, usize, usize)) {
    if radius < 0 {
        return;
    }
    let (w, h) = (w as i64, h as i64);
    let (mut err, mut dx, mut dy, mut plus, mut minus) = (0i64, radius, 0i64, 1i64, (radius << 1) - 1);
    let mut hline = |y: i64, x0: i64, x1: i64| {
        if y >= 0 && y < h {
            let (a, b) = (x0.max(0), x1.min(w - 1));
            if a <= b {
                set(a as usize, b as usize, y as usize);
            }
        }
    };
    while dx >= dy {
        let (y11, y12, y21, y22) = (cy - dy, cy + dy, cy - dx, cy + dx);
        let (x11, x12, x21, x22) = (cx - dx, cx + dx, cx - dy, cx + dy);
        if x11 < w && x12 >= 0 && y21 < h && y22 >= 0 {
            hline(y11, x11, x12);
            hline(y12, x11, x12);
            if x21 < w && x22 >= 0 {
                hline(y21, x21, x22);
                hline(y22, x21, x22);
            }
        }
        dy += 1;
        err += plus;
        plus += 2;
        let mask = if err <= 0 { 0 } else { -1 };
        err -= minus & mask;
        dx += mask;
        minus -= mask & 2;
    }
}

pub fn circle(m: &mut Mat, cx: i64, cy: i64, r: i64, v: u8) {
    let (w, c) = (m.w, m.c);
    circle_spans(m.w, m.h, cx, cy, r, |x0, x1, y| m.data[(y * w + x0) * c..(y * w + x1 + 1) * c].iter_mut().for_each(|p| *p = v));
}

pub fn circle_f(m: &mut MatF, cx: i64, cy: i64, r: i64, v: f32) {
    let w = m.w;
    circle_spans(m.w, m.h, cx, cy, r, |x0, x1, y| m.data[y * w + x0..=y * w + x1].iter_mut().for_each(|p| *p = v));
}

/// The scores as Sanctum Helper cleans them: NaN to -1, over 1 to 0, under -1 to -1.
pub fn clean_scores(m: &mut MatF) {
    for v in m.data.iter_mut() {
        if v.is_nan() {
            *v = -1.0;
        }
        if *v > 1.0 {
            *v = 0.0;
        }
        if *v < -1.0 {
            *v = -1.0;
        }
    }
}

/// boundingRect of the nonzero pixels: (x, y, w, h); zeros when there are none.
pub fn bounding_rect(m: &Mat) -> (usize, usize, usize, usize) {
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0usize, 0usize);
    for y in 0..m.h {
        for x in 0..m.w {
            if m.data[y * m.w + x] != 0 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    if x0 == usize::MAX { (0, 0, 0, 0) } else { (x0, y0, x1 - x0 + 1, y1 - y0 + 1) }
}

/// getRotationMatrix2D.
pub fn rotation_matrix(cx: f64, cy: f64, angle_deg: f64, scale: f64) -> [f64; 6] {
    let a = angle_deg.to_radians();
    let (al, be) = (scale * a.cos(), scale * a.sin());
    [al, be, (1.0 - al) * cx - be * cy, -be, al, be * cx + (1.0 - al) * cy]
}

/// resize of a one-channel float image: area (downscale), nearest, or the area-mode linear of an upscale.
pub fn resize_f(src: &MatF, dw: usize, dh: usize, fx: f64, fy: f64, nearest: bool) -> MatF {
    let (dw, dh, inv_x, inv_y) = if dw == 0 || dh == 0 {
        let (w, h) = crate::cv::scaled_size(src.w, src.h, fx, fy);
        (w, h, fx, fy)
    } else {
        (dw, dh, dw as f64 / src.w as f64, dh as f64 / src.h as f64)
    };
    if dw == 0 || dh == 0 {
        return MatF::new(dw, dh, 1);
    }
    if dw == src.w && dh == src.h {
        return src.clone();
    }
    let mut o = MatF::new(dw, dh, 1);
    if nearest {
        let (ifx, ify) = (1.0 / inv_x, 1.0 / inv_y);
        for y in 0..dh {
            let sy = ((y as f64 * ify).floor() as usize).min(src.h - 1);
            for x in 0..dw {
                let sx = ((x as f64 * ifx).floor() as usize).min(src.w - 1);
                o.data[y * dw + x] = src.data[sy * src.w + sx];
            }
        }
        return o;
    }
    let (sx, sy) = (1.0 / inv_x, 1.0 / inv_y);
    if sx >= 1.0 && sy >= 1.0 {
        let (isx, isy) = (round_i(sx), round_i(sy));
        if (sx - isx as f64).abs() < f64::EPSILON && (sy - isy as f64).abs() < f64::EPSILON {
            let (ax, ay) = (isx as usize, isy as usize);
            let scale = 1.0f32 / (ax * ay) as f32;
            for dy in 0..dh {
                for dx in 0..dw {
                    let (mut sum, mut n) = (0f32, 0usize);
                    for yy in dy * ay..(dy * ay + ay).min(src.h) {
                        for xx in dx * ax..(dx * ax + ax).min(src.w) {
                            sum += src.data[yy * src.w + xx];
                            n += 1;
                        }
                    }
                    o.data[dy * dw + dx] = if n == ax * ay { sum * scale } else if n > 0 { sum / n as f32 } else { 0.0 };
                }
            }
            return o;
        }
        let xtab = area_tab_f(src.w, dw, sx);
        let ytab = area_tab_f(src.h, dh, sy);
        let mut buf = vec![0f32; dw];
        let mut sum = vec![0f32; dw];
        let mut prev = ytab.first().map_or(0, |t| t.0);
        for &(dy, syy, beta) in &ytab {
            buf.iter_mut().for_each(|v| *v = 0.0);
            for &(dx, sxx, alpha) in &xtab {
                buf[dx] += src.data[syy * src.w + sxx] * alpha;
            }
            if dy != prev {
                for i in 0..dw {
                    o.data[prev * dw + i] = sum[i];
                    sum[i] = beta * buf[i];
                }
                prev = dy;
            } else {
                for i in 0..dw {
                    sum[i] += beta * buf[i];
                }
            }
        }
        for i in 0..dw {
            o.data[prev * dw + i] = sum[i];
        }
        return o;
    }
    // upscale in area mode: linear with area coefficients
    let tab = |ss: usize, ds: usize, scale: f64, inv: f64, clamp: bool| -> Vec<(usize, usize, f32)> {
        (0..ds).map(|d| {
            let mut s = (d as f64 * scale).floor() as i64;
            let mut f = ((d + 1) as f64 - (s + 1) as f64 * inv) as f32;
            f = if f <= 0.0 { 0.0 } else { f - f.floor() };
            if clamp && s < 0 {
                s = 0;
                f = 0.0;
            }
            if clamp && s >= ss as i64 - 1 {
                s = ss as i64 - 1;
                f = 0.0;
            }
            let a = s.clamp(0, ss as i64 - 1) as usize;
            let b = (s + 1).clamp(0, ss as i64 - 1) as usize;
            (a, b, f)
        }).collect()
    };
    let xt = tab(src.w, dw, sx, inv_x, true);
    let yt = tab(src.h, dh, sy, inv_y, false);
    for (y, &(y0, y1, fyv)) in yt.iter().enumerate() {
        for (x, &(x0, x1, fxv)) in xt.iter().enumerate() {
            let r0 = src.data[y0 * src.w + x0] * (1.0 - fxv) + src.data[y0 * src.w + x1] * fxv;
            let r1 = src.data[y1 * src.w + x0] * (1.0 - fxv) + src.data[y1 * src.w + x1] * fxv;
            o.data[y * dw + x] = r0 * (1.0 - fyv) + r1 * fyv;
        }
    }
    o
}

fn area_tab_f(ssize: usize, dsize: usize, scale: f64) -> Vec<(usize, usize, f32)> {
    let mut tab = vec![];
    for dx in 0..dsize {
        let fsx1 = dx as f64 * scale;
        let fsx2 = fsx1 + scale;
        let cell = scale.min(ssize as f64 - fsx1);
        let mut sx1 = fsx1.ceil() as i64;
        let mut sx2 = fsx2.floor() as i64;
        sx2 = sx2.min(ssize as i64 - 1);
        sx1 = sx1.min(sx2);
        if sx1 as f64 - fsx1 > 1e-3 {
            tab.push((dx, (sx1 - 1) as usize, ((sx1 as f64 - fsx1) / cell) as f32));
        }
        for sx in sx1..sx2 {
            tab.push((dx, sx as usize, (1.0 / cell) as f32));
        }
        if fsx2 - sx2 as f64 > 1e-3 {
            tab.push((dx, sx2 as usize, ((fsx2 - sx2 as f64).min(1.0).min(cell) / cell) as f32));
        }
    }
    tab
}

/// A masked CCoeffNormed match prepared once for many images (Sanctum Helper's MaskedTemplate): planes of floats
/// (8-bit as 0-1) and a binary mask.
pub struct Masked {
    pub w: usize,
    pub h: usize,
    tz: Vec<Vec<f64>>,
    m: Vec<f64>,
    msum: f64,
    tnorm: f64,
}

impl Masked {
    pub fn new(tpl_planes: &[Vec<f64>], w: usize, h: usize, mask: &Mat) -> Masked {
        let m: Vec<f64> = mask.data.iter().map(|&v| if v > 0 { 1.0 } else { 0.0 }).collect();
        let msum = m.iter().sum::<f64>().max(1e-9);
        let mut tnorm = 0f64;
        let tz = tpl_planes.iter().map(|t| {
            let mean = t.iter().zip(&m).map(|(a, b)| a * b).sum::<f64>() / msum;
            let z: Vec<f64> = t.iter().zip(&m).map(|(a, b)| (a - mean) * b).collect();
            tnorm += z.iter().map(|v| v * v).sum::<f64>();
            z
        }).collect();
        Masked { w, h, tz, m, msum, tnorm }
    }

    pub fn from_u8(tpl: &Mat, mask: &Mat) -> Masked {
        Masked::new(&planes(tpl, 1.0 / 255.0), tpl.w, tpl.h, mask)
    }

    pub fn from_f32(tpl: &MatF, mask: &Mat) -> Masked {
        Masked::new(&[tpl.data.iter().map(|&v| f64::from(v)).collect()], tpl.w, tpl.h, mask)
    }

    /// The score map over image planes (iw x ih); empty when the template doesn't fit.
    pub fn run(&self, ip: &[Vec<f64>], iw: usize, ih: usize) -> MatF {
        if iw < self.w || ih < self.h {
            return MatF::new(0, 0, 1);
        }
        #[cfg(test)]
        if tests::AS_BEFORE.get() {
            return tests::masked_run_before(self, ip, iw, ih);
        }
        let (rw, rh) = (iw + 1 - self.w, ih + 1 - self.h);
        let g = Grid::over(iw, ih);
        // the mask's spectrum once, for every plane and for the squares
        let fm = g.spectrum(&self.m, self.w, self.h);
        let mut num = vec![0f64; rw * rh];
        let mut sum2 = vec![0f64; rw * rh];
        let mut sqi = vec![0f64; iw * ih];
        for (ch, plane) in ip.iter().enumerate() {
            let fi = g.spectrum(plane, iw, ih);
            let r = [g.xcorr(&fi, &g.spectrum(&self.tz[ch], self.w, self.h), rw, rh), g.xcorr(&fi, &fm, rw, rh)];
            for i in 0..rw * rh {
                num[i] += r[0][i];
                sum2[i] += r[1][i] * r[1][i];
            }
            for (s, v) in sqi.iter_mut().zip(plane) {
                *s += v * v;
            }
        }
        let sq = g.xcorr(&g.spectrum(&sqi, iw, ih), &fm, rw, rh);
        let data = (0..rw * rh).map(|i| {
            let d = (sq[i] * self.tnorm - sum2[i] * self.tnorm / self.msum).max(0.0).sqrt();
            if d <= 0.0 { f32::NAN } else { (num[i] / d) as f32 }
        }).collect();
        MatF { w: rw, h: rh, c: 1, data }
    }

    pub fn run_u8(&self, img: &Mat) -> MatF {
        self.run(&planes(img, 1.0 / 255.0), img.w, img.h)
    }

    pub fn run_f32(&self, img: &MatF) -> MatF {
        self.run(&[img.data.iter().map(|&v| f64::from(v)).collect()], img.w, img.h)
    }
}

/// A rectangle of a float image (clipped).
pub fn roi_f(m: &MatF, x: usize, y: usize, w: usize, h: usize) -> MatF {
    let (w, h) = (w.min(m.w.saturating_sub(x)), h.min(m.h.saturating_sub(y)));
    let mut o = MatF::new(w, h, 1);
    for r in 0..h {
        o.data[r * w..(r + 1) * w].copy_from_slice(&m.data[(y + r) * m.w + x..(y + r) * m.w + x + w]);
    }
    o
}

#[cfg(test)]
pub(crate) mod tests {
    //! The matching as it was before the transforms got faster, kept word for word as the reference: every score of
    //! the routine in use is compared with it, and the timings quote both.
    use super::*;
    use std::cell::Cell;
    use std::time::Instant;

    thread_local! {
        /// On this thread `Masked::run` works as it did before: for timing a whole position fix both ways.
        pub(crate) static AS_BEFORE: Cell<bool> = const { Cell::new(false) };
    }

    fn fft2_before(data: &mut [Complex<f64>], w: usize, h: usize, inverse: bool) {
        let mut p = FftPlanner::new();
        let fr = if inverse { p.plan_fft_inverse(w) } else { p.plan_fft_forward(w) };
        for r in data.chunks_exact_mut(w) {
            fr.process(r);
        }
        let fc = if inverse { p.plan_fft_inverse(h) } else { p.plan_fft_forward(h) };
        let mut col = vec![Complex::new(0.0, 0.0); h];
        for x in 0..w {
            for y in 0..h {
                col[y] = data[y * w + x];
            }
            fc.process(&mut col);
            for y in 0..h {
                data[y * w + x] = col[y];
            }
        }
    }

    fn xcorr_before(img: &[f64], iw: usize, ih: usize, tpls: &[&[f64]], tw: usize, th: usize) -> Vec<Vec<f64>> {
        let mut fi: Vec<Complex<f64>> = img.iter().map(|&v| Complex::new(v, 0.0)).collect();
        fft2_before(&mut fi, iw, ih, false);
        let (rw, rh) = (iw - tw + 1, ih - th + 1);
        let n = (iw * ih) as f64;
        tpls.iter().map(|t| {
            let mut ft = vec![Complex::new(0.0, 0.0); iw * ih];
            for y in 0..th {
                for x in 0..tw {
                    ft[y * iw + x] = Complex::new(t[y * tw + x], 0.0);
                }
            }
            fft2_before(&mut ft, iw, ih, false);
            let mut p: Vec<Complex<f64>> = fi.iter().zip(&ft).map(|(a, b)| a * b.conj()).collect();
            fft2_before(&mut p, iw, ih, true);
            let mut out = vec![0f64; rw * rh];
            for y in 0..rh {
                for x in 0..rw {
                    out[y * rw + x] = p[y * iw + x].re / n;
                }
            }
            out
        }).collect()
    }

    pub(crate) fn masked_run_before(m: &Masked, ip: &[Vec<f64>], iw: usize, ih: usize) -> MatF {
        let (rw, rh) = (iw + 1 - m.w, ih + 1 - m.h);
        let mut num = vec![0f64; rw * rh];
        let mut sum2 = vec![0f64; rw * rh];
        let mut sqi = vec![0f64; iw * ih];
        for (ch, plane) in ip.iter().enumerate() {
            let r = xcorr_before(plane, iw, ih, &[&m.tz[ch], &m.m], m.w, m.h);
            for i in 0..rw * rh {
                num[i] += r[0][i];
                sum2[i] += r[1][i] * r[1][i];
            }
            for (s, v) in sqi.iter_mut().zip(plane) {
                *s += v * v;
            }
        }
        let sq = &xcorr_before(&sqi, iw, ih, &[&m.m], m.w, m.h)[0];
        let data = (0..rw * rh).map(|i| {
            let d = (sq[i] * m.tnorm - sum2[i] * m.tnorm / m.msum).max(0.0).sqrt();
            if d <= 0.0 { f32::NAN } else { (num[i] / d) as f32 }
        }).collect();
        MatF { w: rw, h: rh, c: 1, data }
    }

    fn match_template_before(img: &Mat, tpl: &Mat) -> MatF {
        let (rw, rh) = (img.w + 1 - tpl.w, img.h + 1 - tpl.h);
        let area = (tpl.w * tpl.h) as f64;
        let ip = planes(img, 1.0);
        let tp = planes(tpl, 1.0);
        let means: Vec<f64> = tp.iter().map(|t| t.iter().sum::<f64>() / area).collect();
        let var: f64 = tp.iter().zip(&means).map(|(t, m)| t.iter().map(|v| (v - m) * (v - m)).sum::<f64>() / area).sum();
        if var < f64::EPSILON {
            return MatF { w: rw, h: rh, c: 1, data: vec![1.0; rw * rh] };
        }
        let tnorm = var.sqrt() / (1.0 / area).sqrt();
        let mut num = vec![0f64; rw * rh];
        let mut wsum2 = vec![0f64; rw * rh];
        let mut wmean2 = vec![0f64; rw * rh];
        for ch in 0..img.c {
            let corr = &xcorr_before(&ip[ch], img.w, img.h, &[&tp[ch]], tpl.w, tpl.h)[0];
            let s = window_sums(&ip[ch], img.w, img.h, tpl.w, tpl.h);
            let sq: Vec<f64> = ip[ch].iter().map(|v| v * v).collect();
            let s2 = window_sums(&sq, img.w, img.h, tpl.w, tpl.h);
            for i in 0..rw * rh {
                num[i] += corr[i] - s[i] * means[ch];
                wsum2[i] += s2[i];
                wmean2[i] += s[i] * s[i] / area;
            }
        }
        let data = (0..rw * rh).map(|i| {
            let t = (wsum2[i] - wmean2[i]).max(0.0).sqrt() * tnorm;
            let n = num[i];
            (if n.abs() < t { n / t } else if n.abs() < t * 1.125 { n.signum() } else { 0.0 }) as f32
        }).collect();
        MatF { w: rw, h: rh, c: 1, data }
    }

    // ------------------------------------------------------------------------------------------ made-up pictures

    fn rnd(s: &mut u64) -> f64 {
        *s ^= *s << 13;
        *s ^= *s >> 7;
        *s ^= *s << 17;
        (*s >> 11) as f64 / (1u64 << 53) as f64
    }

    /// A part of a floor's map as the tracker cuts it: rooms with soft edges, 0 to 1. `empty` leaves that many
    /// columns at the left without any floor.
    fn map_part(w: usize, h: usize, empty: usize, seed: u64) -> MatF {
        let mut s = seed;
        let mut m = MatF::new(w, h, 1);
        for _ in 0..(w * h / 3200).max(6) {
            let (cx, cy, r) = (empty as f64 + rnd(&mut s) * (w - empty) as f64, rnd(&mut s) * h as f64, 10.0 + rnd(&mut s) * 40.0);
            for y in 0..h {
                for x in empty..w {
                    let d = (x as f64 - cx).abs().max((y as f64 - cy).abs());
                    if d < r {
                        m.data[y * w + x] = (f64::from(m.data[y * w + x]) + ((r - d) / 2.0).min(1.0)).min(1.0) as f32;
                    }
                }
            }
        }
        m
    }

    /// The minimap's side of a fix: the floor seen around a spot of the map (0 or 1) and the ring it is matched in.
    fn minimap_of(map: &MatF, n: usize, at: (usize, usize)) -> (MatF, Mat) {
        let mut tpl = MatF::new(n, n, 1);
        let mut mask = Mat::new(n, n, 1);
        for y in 0..n {
            for x in 0..n {
                tpl.data[y * n + x] = if map.data[(at.1 + y) * map.w + at.0 + x] > 0.5 { 1.0 } else { 0.0 };
                let d = ((x as f64 - n as f64 / 2.0).powi(2) + (y as f64 - n as f64 / 2.0).powi(2)).sqrt();
                mask.data[y * n + x] = if d < n as f64 * 0.44 && d > n as f64 * 0.07 { 255 } else { 0 };
            }
        }
        (tpl, mask)
    }

    /// A colour picture: three planes of soft blobs, as the island's art has.
    fn colour(w: usize, h: usize, seed: u64) -> Mat {
        let mut m = Mat::new(w, h, 3);
        for ch in 0..3 {
            let p = map_part(w, h, 0, seed + ch as u64 * 77);
            for i in 0..w * h {
                m.data[i * 3 + ch] = (f64::from(p.data[i]) * 200.0 + 30.0) as u8;
            }
        }
        m
    }

    /// (values, values that are not the same bits, the biggest difference, places where one is NaN and the other a
    /// number, the biggest number at such a place).
    fn compare(now: &MatF, before: &MatF) -> (usize, usize, f32, usize, f32) {
        assert_eq!((now.w, now.h), (before.w, before.h));
        let (mut other_bits, mut biggest, mut nan_differs, mut beside_nan) = (0, 0f32, 0, 0f32);
        for (a, b) in now.data.iter().zip(&before.data) {
            match (a.is_nan(), b.is_nan()) {
                (true, true) => {}
                (false, false) => {
                    other_bits += usize::from(a.to_bits() != b.to_bits());
                    biggest = biggest.max((a - b).abs());
                }
                _ => {
                    nan_differs += 1;
                    beside_nan = beside_nan.max(if a.is_nan() { b.abs() } else { a.abs() });
                }
            }
        }
        (now.data.len(), other_bits, biggest, nan_differs, beside_nan)
    }

    /// How many of the map's pixels under the mask are not 0 and how many are 1, for every place of an n x n
    /// window: counted exactly, row span by row span.
    fn floor_under_mask(map: &MatF, mask: &Mat) -> Vec<(u32, u32)> {
        let n = mask.w;
        let (rw, rh) = (map.w + 1 - n, map.h + 1 - n);
        // per row of the map: running counts of the pixels that are not 0, and of those that are 1
        let mut run = vec![(0u32, 0u32); (map.w + 1) * map.h];
        for y in 0..map.h {
            for x in 0..map.w {
                let (v, before) = (map.data[y * map.w + x], run[y * (map.w + 1) + x]);
                run[y * (map.w + 1) + x + 1] = (before.0 + u32::from(v != 0.0), before.1 + u32::from(v == 1.0));
            }
        }
        let spans: Vec<(usize, usize, usize)> = (0..n).flat_map(|y| {
            let row = &mask.data[y * n..(y + 1) * n];
            let mut out = vec![];
            let mut x = 0;
            while x < n {
                if row[x] == 0 {
                    x += 1;
                    continue;
                }
                let x0 = x;
                while x < n && row[x] != 0 {
                    x += 1;
                }
                out.push((y, x0, x));
            }
            out
        }).collect();
        let mut o = vec![(0u32, 0u32); rw * rh];
        for y in 0..rh {
            for x in 0..rw {
                let c = &mut o[y * rw + x];
                for &(sy, x0, x1) in &spans {
                    let (a, b) = (run[(y + sy) * (map.w + 1) + x + x0], run[(y + sy) * (map.w + 1) + x + x1]);
                    c.0 += b.0 - a.0;
                    c.1 += b.1 - a.1;
                }
            }
        }
        o
    }

    /// The sizes a 4K position fix cuts from the map with a 210 px minimap: 358 on B13 (2 x 179), its neighbours,
    /// one that is not square (the cut at the map's edge) and primes.
    const PARTS: [(usize, usize); 9] = [(348, 348), (354, 354), (356, 356), (358, 358), (360, 360), (362, 362), (358, 301), (359, 359), (353, 347)];

    fn fix_at(iw: usize, ih: usize) -> (MatF, Masked) {
        let map = map_part(iw, ih, 0, 0x9E3779B97F4A7C15);
        let (tpl, mask) = minimap_of(&map, 210, ((iw - 210) / 2 + 7, (ih - 210) / 2 - 5));
        let m = Masked::from_f32(&tpl, &mask);
        (map, m)
    }

    fn plane_of(m: &MatF) -> Vec<f64> {
        m.data.iter().map(|&v| f64::from(v)).collect()
    }

    #[test]
    fn the_next_fast_length_is_even_and_made_of_2_3_and_5() {
        assert_eq!([348, 354, 356, 358, 359, 360, 362].map(fast_len), [360, 360, 360, 360, 360, 360, 384]);
        assert_eq!([1, 2, 7, 210, 301, 1024, 1025].map(fast_len), [2, 2, 8, 216, 320, 1024, 1080]);
    }

    /// The scores of the faster matching against the routine as it was, value for value, at every size a fix cuts.
    #[test]
    fn the_faster_matching_gives_the_scores_it_gave_before() {
        for (iw, ih) in PARTS {
            let (map, m) = fix_at(iw, ih);
            let before = masked_run_before(&m, &[plane_of(&map)], iw, ih);
            let now = m.run_f32(&map);
            let (values, other_bits, biggest, nan_differs, _) = compare(&now, &before);
            eprintln!("{iw} x {ih}: {values} scores, {other_bits} not the same bits, biggest difference {biggest:e}, NaN at other places {nan_differs}");
            assert!(before.data.iter().all(|v| !v.is_nan()), "{iw} x {ih}: floor everywhere, so no window is flat");
            assert_eq!(nan_differs, 0, "{iw} x {ih}");
            assert!(biggest <= 1e-6, "{iw} x {ih}: {biggest:e}");
            assert_eq!(now.min_max_loc().3, before.min_max_loc().3, "{iw} x {ih}: the best spot");
        }
    }

    /// The same in colour, as the island's tracker and the icons match: three planes with a mask, and without one.
    #[test]
    fn three_planes_give_the_scores_they_gave_before() {
        let img = colour(300, 280, 5);
        let tpl = img.roi(90, 70, 120, 120);
        let mut mask = Mat::new(120, 120, 1);
        circle(&mut mask, 60, 60, 52, 255);
        circle(&mut mask, 60, 60, 13, 0);
        let m = Masked::from_u8(&tpl, &mask);
        let before = masked_run_before(&m, &planes(&img, 1.0 / 255.0), img.w, img.h);
        for (name, now) in [("with a mask", m.run_u8(&img)), ("match_template_masked", match_template_masked(&img, &tpl, &mask))] {
            let (values, other_bits, biggest, nan_differs, _) = compare(&now, &before);
            eprintln!("three planes, {name}: {values} scores, {other_bits} not the same bits, biggest difference {biggest:e}, NaN at other places {nan_differs}");
            assert_eq!(nan_differs, 0);
            assert!(biggest <= 1e-6, "{biggest:e}");
            assert_eq!(now.min_max_loc().3, (90, 70), "found where it was cut");
        }
        let small = img.roi(100, 60, 37, 41);
        let (now, before) = (match_template(&img, &small), match_template_before(&img, &small));
        let (values, other_bits, biggest, nan_differs, _) = compare(&now, &before);
        eprintln!("three planes, no mask: {values} scores, {other_bits} not the same bits, biggest difference {biggest:e}");
        assert_eq!(nan_differs, 0);
        assert!(biggest <= 1e-6, "{biggest:e}");
        assert_eq!(now.min_max_loc().3, (100, 60), "found where it was cut");
    }

    /// Where the map has nothing under the minimap's ring (no floor at all, or floor everywhere) the score is
    /// 0 / 0: rounding decides between NaN and a number near 0, before and now, and not at the same places. Every
    /// other place has the score it had.
    #[test]
    fn a_flat_window_scores_nothing_as_before() {
        let mut flat_seen = 0;
        for (iw, ih, n, empty) in [(520, 358, 210, 300), (358, 358, 105, 200)] {
            let map = map_part(iw, ih, empty, 0x9E3779B97F4A7C15);
            let (tpl, mask) = minimap_of(&map, n, (iw - n - 9, (ih - n) / 2));
            let m = Masked::from_f32(&tpl, &mask);
            let before = masked_run_before(&m, &[plane_of(&map)], iw, ih);
            let now = m.run_f32(&map);
            let under = floor_under_mask(&map, &mask);
            let ring = mask.count_nonzero() as u32;
            let (mut flat, mut nan_before, mut nan_now, mut nan_differs, mut biggest, mut noise) = (0, 0, 0, 0, 0f32, 0f32);
            for (i, (a, b)) in now.data.iter().zip(&before.data).enumerate() {
                if under[i].0 == 0 || under[i].1 == ring {
                    flat += 1;
                    nan_before += usize::from(b.is_nan());
                    nan_now += usize::from(a.is_nan());
                    nan_differs += usize::from(a.is_nan() != b.is_nan());
                    for v in [a, b] {
                        if !v.is_nan() {
                            noise = noise.max(v.abs());
                        }
                    }
                } else {
                    assert!(!a.is_nan() && !b.is_nan(), "{iw} x {ih}: NaN at place {i}, which is not flat");
                    biggest = biggest.max((a - b).abs());
                }
            }
            eprintln!("{iw} x {ih}, minimap {n}: {} scores, {flat} of them flat windows: NaN at {nan_before} before and {nan_now} now ({nan_differs} places differ), the biggest number there {noise:e}; everywhere else the biggest difference {biggest:e}", now.data.len());
            assert!(biggest <= 1e-6, "{iw} x {ih}: {biggest:e}");
            assert!(noise < 1e-4, "{iw} x {ih}: a flat window scored {noise:e}");
            let (mut a, mut b) = (now.clone(), before.clone());
            clean_scores(&mut a);
            clean_scores(&mut b);
            assert_eq!(a.min_max_loc().3, b.min_max_loc().3, "{iw} x {ih}: the best spot");
            assert_eq!(a.min_max_loc().3, (iw - n - 9, (ih - n) / 2), "{iw} x {ih}: found where it was cut");
            flat_seen += flat;
        }
        assert!(flat_seen > 10_000, "the pictures have flat windows: {flat_seen}");
    }

    /// `cargo test --release -p alogs-sanctum --lib -- --ignored --nocapture how_long_a_floor_takes`: one floor of a
    /// position fix (a 210 px minimap on a part of the map), as it was and now.
    #[test]
    #[ignore = "a timing: run it by name, in a release build"]
    fn how_long_a_floor_takes() {
        let time = |f: &dyn Fn() -> MatF| {
            let (mut all, mut best) = (0.0, f64::MAX);
            for _ in 0..40 {
                let t = Instant::now();
                std::hint::black_box(f());
                let ms = t.elapsed().as_secs_f64() * 1000.0;
                all += ms;
                best = best.min(ms);
            }
            (all / 40.0, best)
        };
        eprintln!("one floor, a 210 x 210 minimap; average of 40 (the best of them)");
        for (iw, ih) in PARTS.into_iter().chain([(352, 352), (368, 368)]) {
            let (map, m) = fix_at(iw, ih);
            let plane = [plane_of(&map)];
            let before = time(&|| masked_run_before(&m, &plane, iw, ih));
            let now = time(&|| m.run(&plane, iw, ih));
            eprintln!("map part {iw} x {ih} (worked out on {} x {}): {:.1} ms ({:.1}) before, {:.1} ms ({:.1}) now", fast_len(iw), fast_len(ih), before.0, before.1, now.0, now.1);
        }
        let img = colour(1280, 720, 5);
        let tpl = img.roi(600, 300, 64, 64);
        let mut mask = Mat::new(64, 64, 1);
        circle(&mut mask, 32, 32, 30, 255);
        let m = Masked::from_u8(&tpl, &mask);
        let p = planes(&img, 1.0 / 255.0);
        let before = time(&|| masked_run_before(&m, &p, img.w, img.h));
        let now = time(&|| m.run(&p, img.w, img.h));
        eprintln!("three planes, a 64 px icon on 1280 x 720: {:.0} ms ({:.0}) before, {:.0} ms ({:.0}) now", before.0, before.1, now.0, now.1);
    }
}
