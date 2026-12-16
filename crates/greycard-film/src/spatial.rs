//! The spatial passes' core: single-channel planes over a rectangle of
//! the frame, and Gaussian blurs on them with the frame's edges
//! mirrored, computed for any rectangle of the output from a source
//! rectangle that covers it with the blur's reach.
//!
//! A pass's value at a pixel depends only on the frame, the source, and
//! the pixel, never on the rectangle asked for or the thread that
//! computes it, so a frame rendered in tiles is bit for bit the frame
//! rendered whole. Every kernel is fixed and separable, the form a GPU
//! twin takes.
//!
//! Upstream's blur (`fast_gaussian_filter`) is a truncated Gaussian
//! below 3 pixels and a recursive (Young and van Vliet) one above,
//! which has unbounded reach and edges held rather than mirrored. We
//! keep the truncated Gaussian, upstream's kernel to the tap, below
//! 3 pixels; from there to [`FIR_MAX_SIGMA`], the recursive blur's own
//! impulse response as a fixed kernel ([`kernel_recursive`]), its heavy
//! tail kept (stretched past [`RECURSION_MAX_SIGMA`], where upstream's
//! response degenerates); past it a blur runs on a coarse grid anchored to
//! the frame's corner, `d` pixels a cell, `d` a power of two chosen so
//! the blur there is 3 to 6 cells: the pixels gathered into the cells
//! and laid back by the same bilinear tent (so an impulse keeps its
//! centroid), the coarse sigma set so the three together have the
//! requested second moment, its kernel the recursive blur's own
//! response sampled at the cells' spacing. Its reach is bounded, so
//! tiles stay exact.
//!
//! Ported from spektrafilm (https://github.com/andreavolpato/spektrafilm),
//! `src/spektrafilm/utils/fast_gaussian_filter.py` (`_gaussian_kernel_1d`,
//! `_reflect`, the truncated path of `fast_gaussian_filter`, and
//! `fast_exponential_filter` with its three-Gaussian fit), copyright
//! 2026 Andrea Volpato, GPL-3.0-or-later as the project's CITATION.cff
//! states it.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The truncation upstream's truncated blurs use, below
/// [`SMALL_SIGMA_MAX`]: three sigmas.
pub const TRUNCATE: f64 = 3.0;

/// Upstream's recursive blur from this sigma, in pixels, up: its
/// response has no end.
pub const SMALL_SIGMA_MAX: f64 = 3.0;

/// Where upstream's blur is recursive we take the recursion's own
/// impulse response as the kernel, cut where it falls under this share
/// of its peak.
pub const TAIL_CUT: f64 = 1e-5;

/// The largest sigma, in pixels, blurred by the truncated kernel at
/// full resolution; past it, on the coarse grid.
pub const FIR_MAX_SIGMA: f64 = 6.0;

/// The largest sigma, in pixels, a blur takes: a larger one is held
/// here, the one limit. At the widest blur's 554 µm (the couplers'
/// tail) that is a pitch of 0.14 µm; under it the tail saturates,
/// already wider than any frame of that pitch's few thousand pixels.
pub const MAX_SIGMA: f64 = 4096.0;

/// The widest sigma, in pixels, at which we take upstream's recursion
/// as it is. Past it the recursion's response stops behaving as a blur
/// of its size: its second moment falls behind sigma² (1.17 sigma² at
/// 24 pixels, 1.12 at 50, 1.00 at 100, 0.68 at 200, 0.24 at 500), so
/// the same spread on the film would take a different shape at every
/// pitch. It also grows negative lobes, first at 32 pixels but small
/// (about 3e-5 of the peak at 50) until past some 150 pixels, where
/// they would ring faintly around a bright source. That is a numerical
/// artifact of upstream's filter and we do not reproduce it: past this
/// sigma the kernel is the response at this sigma stretched to the one
/// asked for, non-negative, its second moment 1.17 sigma² rising with
/// sigma, one shape at every pitch. The cost is up to 17% more second
/// moment than upstream's between 24 and 100 pixels. Below it we are
/// upstream's recursion; at 24 pixels the moment has fallen only 5%
/// from its 1.23 sigma² at 6.
pub const RECURSION_MAX_SIGMA: f64 = 24.0;

/// Upstream's three-Gaussian stand-in for a 2D exponential of decay
/// constant λ: (weight, sigma over λ).
pub const EXPONENTIAL_FIT: [(f64, f64); 3] = [(0.1633, 0.5360), (0.6496, 1.5236), (0.1870, 2.7684)];

/// A rectangle of the frame, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

impl Rect {
    pub fn new(x: usize, y: usize, w: usize, h: usize) -> Self {
        Self { x, y, w, h }
    }

    pub fn x1(&self) -> usize {
        self.x + self.w
    }

    pub fn y1(&self) -> usize {
        self.y + self.h
    }

    pub fn len(&self) -> usize {
        self.w * self.h
    }

    pub fn is_empty(&self) -> bool {
        self.w == 0 || self.h == 0
    }

    /// Grown by `m` every way, held within a frame of `fw` by `fh`.
    pub fn grow(&self, m: usize, fw: usize, fh: usize) -> Self {
        let x0 = self.x.saturating_sub(m).min(fw);
        let y0 = self.y.saturating_sub(m).min(fh);
        let x1 = self.x1().saturating_add(m).min(fw).max(x0);
        let y1 = self.y1().saturating_add(m).min(fh).max(y0);
        Self::new(x0, y0, x1 - x0, y1 - y0)
    }
}

/// One channel's values over a rectangle of the frame, rows first.
#[derive(Debug, Clone, PartialEq)]
pub struct Plane {
    pub rect: Rect,
    pub data: Vec<f32>,
}

impl Plane {
    pub fn zeros(rect: Rect) -> Self {
        Self {
            rect,
            data: vec![0.0; rect.len()],
        }
    }

    /// The value at a frame pixel, the nearest within the rectangle if
    /// it lies outside, zero for an empty plane. A pass asks only
    /// within; the nearest is so a mistake cannot index out of bounds.
    pub fn at(&self, x: usize, y: usize) -> f32 {
        if self.rect.is_empty() {
            return 0.0;
        }
        let x = x.clamp(self.rect.x, self.rect.x1() - 1) - self.rect.x;
        let y = y.clamp(self.rect.y, self.rect.y1() - 1) - self.rect.y;
        self.data[y * self.rect.w + x]
    }

    /// A frame column's index in a row, the nearest within the plane;
    /// the plane is not empty.
    fn col(&self, x: usize) -> usize {
        x.clamp(self.rect.x, self.rect.x1() - 1) - self.rect.x
    }

    /// A frame row, the nearest within the plane; the plane is not
    /// empty.
    fn row(&self, y: usize) -> &[f32] {
        let y = y.clamp(self.rect.y, self.rect.y1() - 1) - self.rect.y;
        &self.data[y * self.rect.w..(y + 1) * self.rect.w]
    }

    /// The part of this plane over `rect`, which it covers.
    pub fn crop(&self, rect: Rect) -> Plane {
        let mut out = Plane::zeros(rect);
        for_rows(&mut out, 1, |y, row| {
            for (i, v) in row.iter_mut().enumerate() {
                *v = self.at(rect.x + i, y);
            }
        });
        out
    }
}

/// Fill each row of `out`, `f(frame row, row)`, the rows split across
/// up to `threads` threads. Each row is its own, so the result does not
/// depend on the split.
///
/// Under [`until`], a row is begun only while its flag is down: once it
/// is raised the rows left are skipped, in this pass and every one
/// after it, so a render stops within a row of each thread's.
pub fn for_rows(out: &mut Plane, threads: usize, f: impl Fn(usize, &mut [f32]) + Sync) {
    let w = out.rect.w;
    let y0 = out.rect.y;
    if w == 0 || out.rect.h == 0 {
        return;
    }
    let stop = STOP.with(|s| s.borrow().clone());
    let stopped = || stop.as_ref().is_some_and(|s| s.load(Ordering::Relaxed));
    if stopped() {
        return;
    }
    let threads = threads.clamp(1, out.rect.h);
    if threads == 1 {
        for (i, row) in out.data.chunks_mut(w).enumerate() {
            if stopped() {
                return;
            }
            f(y0 + i, row);
        }
        return;
    }
    let rows_each = out.rect.h.div_ceil(threads);
    std::thread::scope(|s| {
        for (t, band) in out.data.chunks_mut(rows_each * w).enumerate() {
            let (f, stopped) = (&f, &stopped);
            s.spawn(move || {
                for (i, row) in band.chunks_mut(w).enumerate() {
                    if stopped() {
                        return;
                    }
                    f(y0 + t * rows_each + i, row);
                }
            });
        }
    });
}

thread_local! {
    /// The flag the passes run on this thread stop at ([`until`]).
    static STOP: std::cell::RefCell<Option<Arc<AtomicBool>>> =
        const { std::cell::RefCell::new(None) };
}

/// Whether the passes on this thread are to stop: [`until`]'s flag is
/// up. What a pass would do over the whole frame outside its rows (a
/// copy, a rearrangement) is skipped too once it is.
pub fn stopped() -> bool {
    STOP.with(|s| {
        s.borrow()
            .as_ref()
            .is_some_and(|s| s.load(Ordering::Relaxed))
    })
}

/// `data` while the passes on this thread go on, nothing once they are
/// to stop ([`stopped`]): for a loop over a whole frame outside the
/// row passes, so a stopped render skips it too.
pub fn live<T>(data: &mut [T]) -> &mut [T] {
    if stopped() { &mut [] } else { data }
}

/// `work` with every pass it runs on this thread (each [`for_rows`])
/// stopping once `stop` is raised: what is left of it is skipped, and
/// what it returns is not to be used. The flag is this thread's for
/// as long as `work` runs, and the one before it is put back after.
pub fn until<R>(stop: &Arc<AtomicBool>, work: impl FnOnce() -> R) -> R {
    struct Restore(Option<Arc<AtomicBool>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let was = self.0.take();
            STOP.with(|s| *s.borrow_mut() = was);
        }
    }
    let was = STOP.with(|s| s.borrow_mut().replace(Arc::clone(stop)));
    let _restore = Restore(was);
    work()
}

/// scipy.ndimage's `reflect` edge: (d c b a | a b c d | d c b a), at
/// any distance.
pub fn reflect(i: i64, n: usize) -> usize {
    let n = n as i64;
    if n <= 0 {
        return 0;
    }
    if (0..n).contains(&i) {
        return i as usize;
    }
    let period = 2 * n;
    let mut m = i.rem_euclid(period);
    if m >= n {
        m = period - 1 - m;
    }
    m as usize
}

/// Upstream's truncated Gaussian kernel: radius `int(3 sigma + 0.5)`,
/// weights summing to one. A sigma of zero or less (or NaN) is the
/// identity, radius zero.
pub fn kernel(sigma: f64) -> Vec<f32> {
    if sigma.is_nan() || sigma <= 0.0 {
        return vec![1.0];
    }
    let sigma = sigma.min(MAX_SIGMA);
    let radius = (TRUNCATE * sigma + 0.5) as usize;
    let w: Vec<f64> = (0..=2 * radius)
        .map(|i| {
            let x = i as f64 - radius as f64;
            let t = x / sigma;
            libm::exp(-0.5 * t * t)
        })
        .collect();
    let total: f64 = w.iter().sum();
    w.iter().map(|v| (v / total) as f32).collect()
}

/// Young and van Vliet's recursive Gaussian coefficients, as upstream
/// computes them (`_yvv_coeffs`): B, b1, b2, b3 over b0.
fn yvv_coeffs(sigma: f64) -> [f64; 4] {
    let q = if sigma >= 2.5 {
        0.98711 * sigma - 0.96330
    } else {
        3.97156 - 4.14554 * (1.0 - 0.26891 * sigma).sqrt()
    };
    let (q2, q3) = (q * q, q * q * q);
    let b0 = 1.57825 + 2.44413 * q + 1.4281 * q2 + 0.422205 * q3;
    let b1 = 2.44413 * q + 2.85619 * q2 + 1.26661 * q3;
    let b2 = -(1.4281 * q2 + 1.26661 * q3);
    let b3 = 0.422205 * q3;
    [1.0 - (b1 + b2 + b3) / b0, b1 / b0, b2 / b0, b3 / b0]
}

/// The impulse response of upstream's recursive blur along one axis
/// (`_iir_horizontal`: a causal pass, then an anti-causal one), away
/// from any edge, cut where it falls under [`TAIL_CUT`] of its peak and
/// made to sum to one; `sigma` within 0.5 and [`RECURSION_MAX_SIGMA`].
fn recursion_response(sigma: f64) -> Vec<f64> {
    let sigma = sigma.clamp(0.5, RECURSION_MAX_SIGMA);
    let [b, b1, b2, b3] = yvv_coeffs(sigma);
    let half = (40.0 * sigma) as usize + 16;
    let n = 2 * half + 1;
    let mut v = vec![0.0f64; n];
    v[half] = 1.0;
    let (mut w1, mut w2, mut w3) = (0.0, 0.0, 0.0);
    for x in v.iter_mut() {
        let w = b * *x + b1 * w1 + b2 * w2 + b3 * w3;
        *x = w;
        (w3, w2, w1) = (w2, w1, w);
    }
    let (mut y1, mut y2, mut y3) = (0.0, 0.0, 0.0);
    for x in v.iter_mut().rev() {
        let y = b * *x + b1 * y1 + b2 * y2 + b3 * y3;
        *x = y;
        (y3, y2, y1) = (y2, y1, y);
    }
    let peak = v.iter().cloned().fold(0.0, f64::max);
    let mut r = 0;
    for d in 0..half {
        if v[half - d].abs().max(v[half + d].abs()) >= TAIL_CUT * peak {
            r = d;
        }
    }
    let k = &v[half - r..=half + r];
    let total: f64 = k.iter().sum();
    k.iter().map(|x| x / total).collect()
}

/// Upstream's recursive blur as a kernel: its own response up to
/// [`RECURSION_MAX_SIGMA`], whose tail is far heavier than a Gaussian's
/// (four sigmas out about ten times one, which is how far upstream's
/// scatter and halation reach around a bright lamp); past it, that
/// response stretched to `sigma` (linear between its taps) and made to
/// sum to one: a deliberate difference from upstream, see
/// [`RECURSION_MAX_SIGMA`].
pub fn kernel_recursive(sigma: f64) -> Vec<f32> {
    if sigma.is_nan() || sigma <= 0.0 {
        return vec![1.0];
    }
    let sigma = sigma.min(MAX_SIGMA);
    if sigma <= RECURSION_MAX_SIGMA {
        return recursion_response(sigma)
            .iter()
            .map(|v| *v as f32)
            .collect();
    }
    let base = recursion_response(RECURSION_MAX_SIGMA);
    let c0 = (base.len() / 2) as f64;
    let scale = sigma / RECURSION_MAX_SIGMA;
    let r = (c0 * scale).ceil() as usize;
    let at = |x: f64| -> f64 {
        if x < 0.0 || x > (base.len() - 1) as f64 {
            return 0.0;
        }
        let i = (x.floor() as usize).min(base.len() - 2);
        let t = x - i as f64;
        base[i] * (1.0 - t) + base[i + 1] * t
    };
    let w: Vec<f64> = (0..=2 * r)
        .map(|i| at((i as f64 - r as f64) / scale + c0))
        .collect();
    let total: f64 = w.iter().sum();
    w.iter().map(|v| (v / total) as f32).collect()
}

/// A 1D kernel's second moment about its center.
fn variance(k: &[f32]) -> f64 {
    let r = (k.len() / 2) as f64;
    k.iter()
        .enumerate()
        .map(|(i, v)| *v as f64 * (i as f64 - r).powi(2))
        .sum()
}

/// The second moment, per axis, of our blur of `sigma` pixels: the
/// truncated Gaussian's under 3 pixels, the recursion's to
/// [`RECURSION_MAX_SIGMA`] (about 1.2 sigma² there, its heavy tail's),
/// and past it the stretched response's, that ratio times sigma².
/// Rising with sigma throughout.
pub fn kernel_variance(sigma: f64) -> f64 {
    let sigma = sigma.min(MAX_SIGMA);
    if sigma < SMALL_SIGMA_MAX {
        variance(&kernel(sigma))
    } else if sigma <= RECURSION_MAX_SIGMA {
        response_variance(sigma)
    } else {
        response_variance(RECURSION_MAX_SIGMA) / (RECURSION_MAX_SIGMA * RECURSION_MAX_SIGMA)
            * sigma
            * sigma
    }
}

fn response_variance(sigma: f64) -> f64 {
    let k = recursion_response(sigma);
    let r = (k.len() / 2) as f64;
    k.iter()
        .enumerate()
        .map(|(i, v)| v * (i as f64 - r).powi(2))
        .sum()
}

/// The kernel among cells of `d` pixels that, between the tent's
/// gathering and its return (variance d²/6 each), makes our blur of
/// `sigma` pixels ([`kernel_recursive`]): that kernel at full
/// resolution sampled every `d` pixels, at the sigma whose second
/// moment is the full one's less the tents'. Up to
/// [`RECURSION_MAX_SIGMA`] the recursion's shape changes with sigma (its
/// poles move), so it is sampled at the size it is wanted rather than
/// taken at the coarse grid's own few cells; past it the shape is fixed
/// and only stretched.
fn coarse_kernel(sigma: f64, d: usize) -> Vec<f32> {
    let df = d as f64;
    let target = kernel_variance(sigma) - df * df / 3.0;
    // `kernel_variance` rises with sigma from 3 pixels up, so the
    // bisection finds the one sigma there that has the target.
    let (mut lo, mut hi) = (SMALL_SIGMA_MAX, sigma);
    for _ in 0..40 {
        let mid = 0.5 * (lo + hi);
        if kernel_variance(mid) < target {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let fine = kernel_recursive(0.5 * (lo + hi));
    let c = fine.len() / 2;
    let r = c / d;
    let w: Vec<f64> = (0..=2 * r)
        .map(|m| fine[c + m * d - r * d] as f64)
        .collect();
    let total: f64 = w.iter().sum();
    w.iter().map(|v| (v / total) as f32).collect()
}

/// A Gaussian blur of `sigma` pixels over a frame of `fw` by `fh`.
#[derive(Debug, Clone, PartialEq)]
pub enum Blur {
    /// None: the identity.
    None,
    /// The truncated kernel at full resolution.
    Fir(Vec<f32>),
    /// The kernel on the coarse grid of `block`-pixel cells.
    Coarse { block: usize, kernel: Vec<f32> },
}

impl Blur {
    pub fn new(sigma: f64) -> Self {
        if sigma.is_nan() || sigma <= 0.0 {
            return Self::None;
        }
        let sigma = sigma.min(MAX_SIGMA);
        if sigma <= FIR_MAX_SIGMA {
            let k = if sigma < SMALL_SIGMA_MAX {
                kernel(sigma)
            } else {
                kernel_recursive(sigma)
            };
            return if k.len() == 1 {
                Self::None
            } else {
                Self::Fir(k)
            };
        }
        // A block of 2^k pixels puts the blur at 3 to 6 cells, where the
        // recursive blur's response has the shape it has at full
        // resolution (its coefficients change form under 2.5).
        let k = libm::floor(libm::log2(sigma / 3.0)).max(1.0) as u32;
        let block = 1usize << k;
        Self::Coarse {
            block,
            kernel: coarse_kernel(sigma, block),
        }
    }

    /// How far, in pixels, an output pixel reads its source.
    pub fn reach(&self) -> usize {
        match self {
            Self::None => 0,
            Self::Fir(k) => k.len() / 2,
            Self::Coarse { block, kernel } => (kernel.len() / 2 + 3) * block,
        }
    }

    /// `src` blurred over `out`, a frame of `fw` by `fh`; `src` covers
    /// `out` grown by the reach, within the frame.
    pub fn apply(&self, src: &Plane, fw: usize, fh: usize, out: Rect, threads: usize) -> Plane {
        match self {
            Self::None => src.crop(out),
            Self::Fir(k) => fir(src, fw, fh, k, out, threads),
            Self::Coarse { block, kernel } => coarse(src, fw, fh, *block, kernel, out, threads),
        }
    }
}

/// The separable truncated blur: down the columns, then along the row.
fn fir(src: &Plane, fw: usize, fh: usize, k: &[f32], out: Rect, threads: usize) -> Plane {
    let r = (k.len() / 2) as i64;
    let mut dst = Plane::zeros(out);
    if src.rect.is_empty() {
        return dst;
    }
    let width = out.w + 2 * r as usize;
    // Each column and row read, mirrored at the frame's edges, as an
    // index into the source (the nearest within it, as `Plane::at`).
    let cols: Vec<usize> = (0..width)
        .map(|j| src.col(reflect(out.x as i64 + j as i64 - r, fw)))
        .collect();
    for_rows(&mut dst, threads, |y, row| {
        let mut tmp = vec![0.0f32; width];
        for (t, kw) in k.iter().enumerate() {
            let line = src.row(reflect(y as i64 + t as i64 - r, fh));
            for (v, c) in tmp.iter_mut().zip(&cols) {
                *v += line[*c] * kw;
            }
        }
        for (i, o) in row.iter_mut().enumerate() {
            let mut s = 0.0f32;
            for (t, kw) in k.iter().enumerate() {
                s += tmp[i + t] * kw;
            }
            *o = s;
        }
    });
    dst
}

/// The bilinear weight a pixel at `p` and the cell `c` share, cells of
/// `d` pixels on an unbounded grid anchored at the frame's corner, cell
/// centers at `(c + 0.5) d - 0.5`: the same in both directions. Each
/// pixel's weights sum to one over the cells, each cell's to `d` over
/// the pixels.
fn tent(p: i64, c: i64, d: usize) -> f32 {
    let u = (p as f64 + 0.5) / d as f64 - 0.5;
    (1.0 - (u - c as f64).abs()).max(0.0) as f32
}

/// The cell whose center is at or before pixel `p`'s.
fn cell_of(p: i64, d: usize) -> i64 {
    libm::floor((p as f64 + 0.5) / d as f64 - 0.5) as i64
}

/// The blur on the coarse grid: the pixels gathered into the cells by
/// the bilinear tent (over `d`, so a flat field stays flat), the blur
/// among the cells, and the cells laid back on the pixels by the same
/// tent. Gathering and laying back by one tent keeps an impulse's
/// centroid where it was, at any place in its cell.
///
/// The grid runs past the frame on every side: a cell outside it, or
/// one the frame's edge cuts, is gathered from the frame mirrored at
/// its edges, pixel by pixel, as the full-resolution blur reads it. So
/// the cell blur needs no edge of its own, a frame whose size is not a
/// multiple of `d` is blurred as one that is, and a cell's value
/// depends only on the cell, which keeps tiles exact.
fn coarse(
    src: &Plane,
    fw: usize,
    fh: usize,
    d: usize,
    k: &[f32],
    out: Rect,
    threads: usize,
) -> Plane {
    if out.is_empty() || src.rect.is_empty() {
        return Plane::zeros(out);
    }
    let r = (k.len() / 2) as i64;
    let di = d as i64;
    // The cells the return reads, then those the blur reads.
    let (bx0, bx1) = (
        cell_of(out.x as i64, d),
        cell_of(out.x1() as i64 - 1, d) + 1,
    );
    let (by0, by1) = (
        cell_of(out.y as i64, d),
        cell_of(out.y1() as i64 - 1, d) + 1,
    );
    let (gx0, gx1) = (bx0 - r, bx1 + r);
    let (gy0, gy1) = (by0 - r, by1 + r);
    let (gw, gh) = ((gx1 - gx0 + 1) as usize, (gy1 - gy0 + 1) as usize);
    // A cell's pixels: those within a cell and a half of its center.
    let span = |c: i64| ((c - 1) * di, (c + 2) * di);
    // Along the rows first: each frame row the source holds, at each
    // cell column (a mirrored row is the frame row it mirrors).
    let (sy0, sh) = (src.rect.y, src.rect.h);
    let mut rows = Plane::zeros(Rect::new(0, 0, gw, sh));
    let inv = 1.0 / d as f32;
    for_rows(&mut rows, threads, |i, row| {
        let line = src.row(sy0 + i);
        for (j, v) in row.iter_mut().enumerate() {
            let c = gx0 + j as i64;
            let (lo, hi) = span(c);
            let mut acc = 0.0f32;
            for p in lo..hi {
                acc += tent(p, c, d) * line[src.col(reflect(p, fw))];
            }
            *v = acc * inv;
        }
    });
    let mut cells = Plane::zeros(Rect::new(0, 0, gw, gh));
    for_rows(&mut cells, threads, |i, row| {
        let c = gy0 + i as i64;
        let (lo, hi) = span(c);
        for (j, v) in row.iter_mut().enumerate() {
            let mut acc = 0.0f32;
            for p in lo..hi {
                let y = reflect(p, fh).clamp(sy0, sy0 + sh - 1) - sy0;
                acc += tent(p, c, d) * rows.data[y * gw + j];
            }
            *v = acc * inv;
        }
    });
    // The blur among the cells, separable, no edge: every cell it reads
    // was gathered.
    let (nw, nh) = ((bx1 - bx0 + 1) as usize, (by1 - by0 + 1) as usize);
    let mut down = Plane::zeros(Rect::new(0, 0, gw, nh));
    for_rows(&mut down, threads, |i, row| {
        for (t, kw) in k.iter().enumerate() {
            let line = &cells.data[(i + t) * gw..(i + t + 1) * gw];
            for (v, s) in row.iter_mut().zip(line) {
                *v += s * kw;
            }
        }
    });
    let mut blurred = Plane::zeros(Rect::new(0, 0, nw, nh));
    for_rows(&mut blurred, threads, |i, row| {
        let line = &down.data[i * gw..(i + 1) * gw];
        for (j, v) in row.iter_mut().enumerate() {
            let mut acc = 0.0f32;
            for (t, kw) in k.iter().enumerate() {
                acc += line[j + t] * kw;
            }
            *v = acc;
        }
    });
    // Laid back by the tent: each pixel between the two cells about it.
    let mut dst = Plane::zeros(out);
    for_rows(&mut dst, threads, |y, row| {
        let cy = cell_of(y as i64, d);
        let fy = tent(y as i64, cy + 1, d);
        let r0 = &blurred.data[(cy - by0) as usize * nw..][..nw];
        let r1 = &blurred.data[(cy + 1 - by0) as usize * nw..][..nw];
        for (i, o) in row.iter_mut().enumerate() {
            let x = (out.x + i) as i64;
            let cx = cell_of(x, d);
            let fx = tent(x, cx + 1, d);
            let j = (cx - bx0) as usize;
            let a = r0[j] * (1.0 - fx) + r0[j + 1] * fx;
            let b = r1[j] * (1.0 - fx) + r1[j + 1] * fx;
            *o = a * (1.0 - fy) + b * fy;
        }
    });
    dst
}

/// A weighted sum of Gaussian blurs of one source: weights and sigmas.
#[derive(Debug, Clone, PartialEq)]
pub struct Mixture {
    pub parts: Vec<(f32, Blur)>,
}

impl Mixture {
    pub fn gaussian(sigma: f64) -> Self {
        Self {
            parts: vec![(1.0, Blur::new(sigma))],
        }
    }

    /// Upstream's `fast_exponential_filter`: a 2D exponential of decay
    /// constant `lambda` pixels as three Gaussians.
    pub fn exponential(lambda: f64) -> Self {
        Self {
            parts: EXPONENTIAL_FIT
                .iter()
                .map(|(w, r)| (*w as f32, Blur::new(r * lambda)))
                .collect(),
        }
    }

    /// `a` of this mixture and `b` of another, together.
    pub fn blend(a: f32, x: &Mixture, b: f32, y: &Mixture) -> Self {
        let mut parts: Vec<(f32, Blur)> =
            x.parts.iter().map(|(w, bl)| (w * a, bl.clone())).collect();
        parts.extend(y.parts.iter().map(|(w, bl)| (w * b, bl.clone())));
        Self { parts }
    }

    pub fn reach(&self) -> usize {
        self.parts.iter().map(|(_, b)| b.reach()).max().unwrap_or(0)
    }

    pub fn apply(&self, src: &Plane, fw: usize, fh: usize, out: Rect, threads: usize) -> Plane {
        let mut acc = Plane::zeros(out);
        for (w, b) in &self.parts {
            if *w == 0.0 {
                continue;
            }
            let p = b.apply(src, fw, fh, out, threads);
            for (a, v) in live(&mut acc.data).iter_mut().zip(&p.data) {
                *a += w * v;
            }
        }
        acc
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn impulse(fw: usize, fh: usize, x: usize, y: usize) -> Plane {
        let mut p = Plane::zeros(Rect::new(0, 0, fw, fh));
        p.data[y * fw + x] = 1.0;
        p
    }

    fn moments(p: &Plane, cx: f64, cy: f64) -> (f64, f64, f64) {
        let (mut s, mut mx, mut vx) = (0.0, 0.0, 0.0);
        for y in 0..p.rect.h {
            for x in 0..p.rect.w {
                let v = p.data[y * p.rect.w + x] as f64;
                s += v;
                mx += v * (x as f64 - cx);
                vx += v * ((x as f64 - cx).powi(2) + (y as f64 - cy).powi(2)) / 2.0;
            }
        }
        (s, mx / s, vx / s)
    }

    #[test]
    fn the_kernel_is_upstreams() {
        assert_eq!(kernel(0.0), vec![1.0]);
        assert_eq!(kernel(f64::NAN), vec![1.0]);
        // Radius int(3 sigma + 0.5).
        assert_eq!(kernel(0.65).len(), 5);
        assert_eq!(kernel(1.0).len(), 7);
        assert_eq!(kernel(0.1).len(), 1);
        let k = kernel(1.5);
        assert!((k.iter().sum::<f32>() - 1.0).abs() < 1e-6);
        assert!((k[k.len() / 2 + 1] / k[k.len() / 2] - (-0.5f32 / 2.25).exp()).abs() < 1e-6);
    }

    #[test]
    fn the_recursive_kernel_is_upstreams_recursion() {
        // It sums to one and is symmetric; its tail is heavier than the
        // Gaussian's, and its second moment with it, about 1.2 sigma².
        for sigma in [3.0, 4.5, 6.0] {
            let k = kernel_recursive(sigma);
            let r = (k.len() / 2) as i64;
            let sum: f64 = k.iter().map(|v| *v as f64).sum();
            let var: f64 = k
                .iter()
                .enumerate()
                .map(|(i, v)| *v as f64 * ((i as i64 - r) as f64).powi(2))
                .sum();
            assert!((sum - 1.0).abs() < 1e-5);
            let ratio = var / (sigma * sigma);
            assert!((1.1..1.3).contains(&ratio), "{sigma}: {var}");
            assert!((k[0] - k[k.len() - 1]).abs() < 1e-3 * k[k.len() / 2]);
            let at4 = k[(r + (4.0 * sigma) as i64) as usize] as f64;
            let g4 = (-8.0f64).exp() / (sigma * (2.0 * std::f64::consts::PI).sqrt());
            assert!(at4 > 3.0 * g4, "{sigma}: {at4} vs {g4}");
            eprintln!("sigma {sigma}: {} taps", k.len());
        }
    }

    #[test]
    fn the_coarse_grid_stands_in_for_the_recursion_away_from_edges() {
        // Against upstream's recursion itself (its response as a full
        // resolution kernel), on an impulse and a step far from the
        // frame's edges: the coarse grid's stand-in is within 2.4% of
        // the impulse's peak and 1.5e-3 of the step (measured).
        for sigma in [7.0, 13.0, 21.4, 61.0] {
            let n = (sigma * 24.0) as usize | 1;
            let c = n / 2;
            let src = impulse(n, n, c, c);
            let exact = Blur::Fir(kernel_recursive(sigma));
            let a = Blur::new(sigma).apply(&src, n, n, src.rect, 4);
            let b = exact.apply(&src, n, n, src.rect, 4);
            let peak = b.data.iter().cloned().fold(0.0f32, f32::max);
            let worst = a
                .data
                .iter()
                .zip(&b.data)
                .map(|(x, y)| (x - y).abs())
                .fold(0.0f32, f32::max);
            let mut step = Plane::zeros(Rect::new(0, 0, n, 1));
            for v in &mut step.data[c..] {
                *v = 1.0;
            }
            let a = Blur::new(sigma).apply(&step, n, 1, step.rect, 1);
            let b = exact.apply(&step, n, 1, step.rect, 1);
            let ws = a
                .data
                .iter()
                .zip(&b.data)
                .map(|(x, y)| (x - y).abs())
                .fold(0.0f32, f32::max);
            eprintln!(
                "sigma {sigma}: impulse {:.2}% of its peak, step {ws:.2e}",
                100.0 * worst / peak
            );
            assert!(
                worst < 0.05 * peak && ws < 3e-3,
                "{sigma}: {worst} of {peak}, step {ws}"
            );
        }
    }

    #[test]
    fn the_grains_last_blur_keeps_a_fifth_of_white_noises_variance() {
        // Its kernel's squares summed, in 2D: what a pixel-white noise's
        // variance is multiplied by, 0.2 (0.45 in RMS). The note on
        // `GrainParams::blur` rests on it.
        let k = kernel(0.65);
        let s: f64 = k.iter().map(|v| (*v as f64).powi(2)).sum();
        assert!((s * s - 0.2).abs() < 0.002, "{}", s * s);
    }

    #[test]
    fn the_coarse_grid_keeps_the_frames_edges_at_any_size() {
        // Frames whose sizes are not a multiple of the cell: an impulse
        // in the last column (and row) and a step along the right edge,
        // against the full-resolution kernel with mirrored edges. The
        // grid once made a partial last cell a full one and mirrored at
        // the grid's edge, not the frame's: 2.7 times the energy at
        // sigma 30 and 129 pixels.
        for (sigma, rem) in [
            (9.0, 1usize),
            (30.0, 1),
            (30.0, 5),
            (61.0, 1),
            (61.0, 9),
            (13.0, 3),
        ] {
            let b = Blur::new(sigma);
            let Blur::Coarse { block, .. } = b else {
                panic!("{sigma}: not on the grid")
            };
            let exact = Blur::Fir(kernel_recursive(sigma));
            let fw = 16 * block + rem;
            for x in [fw - 1, fw / 2, 0] {
                let mut row = Plane::zeros(Rect::new(0, 0, fw, 1));
                row.data[x] = 1.0;
                let a = b.apply(&row, fw, 1, row.rect, 2);
                let e = exact.apply(&row, fw, 1, row.rect, 2);
                let total: f32 = a.data.iter().sum();
                let peak = e.data.iter().cloned().fold(0.0f32, f32::max);
                let worst = a
                    .data
                    .iter()
                    .zip(&e.data)
                    .map(|(p, q)| (p - q).abs())
                    .fold(0.0f32, f32::max);
                assert!(
                    (total - 1.0).abs() < 1e-3,
                    "{sigma} {fw} at {x}: total {total}"
                );
                assert!(
                    worst < 0.05 * peak,
                    "{sigma} {fw} at {x}: {worst} of {peak}"
                );
            }
            let mut step = Plane::zeros(Rect::new(0, 0, fw, 1));
            for v in &mut step.data[fw - fw / 4..] {
                *v = 1.0;
            }
            let a = b.apply(&step, fw, 1, step.rect, 2);
            let e = exact.apply(&step, fw, 1, step.rect, 2);
            let worst = a
                .data
                .iter()
                .zip(&e.data)
                .map(|(p, q)| (p - q).abs())
                .fold(0.0f32, f32::max);
            assert!(worst < 3e-3, "{sigma} {fw}: step {worst}");
            // And down a column, in the last row.
            let fh = fw;
            let mut col = Plane::zeros(Rect::new(0, 0, 3, fh));
            col.data[(fh - 1) * 3 + 1] = 1.0;
            let a = b.apply(&col, 3, fh, col.rect, 2);
            let total: f32 = a.data.iter().sum();
            assert!(
                (total - 1.0).abs() < 1e-3,
                "{sigma} {fh}: column total {total}"
            );
        }
    }

    #[test]
    fn past_the_recursions_limit_the_kernel_is_its_shape_stretched() {
        // Upstream's own response past ~32 pixels grows negative lobes
        // and its second moment falls behind sigma² (0.68 at 200). Ours:
        // never negative, the moment 1.17 sigma² at every width past
        // RECURSION_MAX_SIGMA, so the same shape at every pitch.
        let at = |s: f64| variance(&kernel_recursive(s)) / (s * s);
        let base = at(RECURSION_MAX_SIGMA);
        assert!((1.15..1.19).contains(&base), "{base}");
        let mut last = 0.0;
        for sigma in [30.0, 48.0, 100.0, 200.0, 500.0, 2000.0] {
            let k = kernel_recursive(sigma);
            assert!(k.iter().all(|v| *v >= 0.0), "{sigma}: a negative tap");
            let ratio = at(sigma);
            assert!(
                (ratio / base - 1.0).abs() < 0.01,
                "{sigma}: {ratio} vs {base}"
            );
            let v = ratio * sigma * sigma;
            assert!(v > last, "{sigma}");
            last = v;
            assert!((kernel_variance(sigma) / (ratio * sigma * sigma) - 1.0).abs() < 0.01);
        }
        // Held at MAX_SIGMA.
        assert_eq!(
            kernel_recursive(1e9).len(),
            kernel_recursive(MAX_SIGMA).len()
        );
    }

    #[test]
    fn reflect_is_scipys() {
        let got: Vec<usize> = (-5..9).map(|i| reflect(i, 4)).collect();
        assert_eq!(got, vec![3, 3, 2, 1, 0, 0, 1, 2, 3, 3, 2, 1, 0, 0]);
        assert_eq!(reflect(5, 1), 0);
        assert_eq!(reflect(3, 0), 0);
    }

    #[test]
    fn a_blur_keeps_an_impulses_energy_and_spreads_it_by_sigma() {
        for sigma in [0.7, 2.5, 4.0, 5.0, 11.0, 19.0, 40.0] {
            // A frame wide enough for the recursion's tail.
            let n = ((30.0 * sigma) as usize).max(201) | 1;
            let c = n / 2;
            let src = impulse(n, n, c, c);
            let b = Blur::new(sigma);
            let out = b.apply(&src, n, n, src.rect, 3);
            let (s, mean, var) = moments(&out, c as f64, c as f64);
            assert!((s - 1.0).abs() < 2e-4, "{sigma}: energy {s}");
            assert!(mean.abs() < 0.02 * sigma.max(1.0), "{sigma}: mean {mean}");
            // Each kernel's own second moment, the truncated Gaussian's
            // under 3 pixels and the recursion's (about 1.2 sigma²: its
            // tail) from there: the grid keeps it within 5%.
            let want = kernel_variance(sigma);
            assert!(
                (var - want).abs() < 0.05 * want + 0.02,
                "{sigma}: var {var} vs {want}"
            );
        }
    }

    #[test]
    fn mirrored_edges_keep_the_total() {
        // Reflection is doubly stochastic for a symmetric kernel: the
        // total of any picture is kept, at the edges too.
        let (fw, fh) = (37, 23);
        let mut src = Plane::zeros(Rect::new(0, 0, fw, fh));
        for (i, v) in src.data.iter_mut().enumerate() {
            *v = ((i * 7919) % 13) as f32;
        }
        let total: f64 = src.data.iter().map(|v| *v as f64).sum();
        let out = Blur::new(2.0).apply(&src, fw, fh, src.rect, 2);
        let got: f64 = out.data.iter().map(|v| *v as f64).sum();
        assert!((got - total).abs() < 1e-3 * total);
    }

    #[test]
    fn tiles_are_the_whole_bit_for_bit() {
        let (fw, fh) = (150, 97);
        let mut src = Plane::zeros(Rect::new(0, 0, fw, fh));
        for (i, v) in src.data.iter_mut().enumerate() {
            *v = (((i * 2654435761) >> 7) % 1000) as f32 / 1000.0;
        }
        for sigma in [0.6, 3.0, 9.0, 30.0] {
            let b = Blur::new(sigma);
            let whole = b.apply(&src, fw, fh, src.rect, 4);
            for tile in [
                Rect::new(0, 0, 40, 30),
                Rect::new(57, 31, 50, 44),
                Rect::new(120, 80, 30, 17),
            ] {
                let need = tile.grow(b.reach(), fw, fh);
                let part = b.apply(&src.crop(need), fw, fh, tile, 1);
                assert_eq!(part, whole.crop(tile), "{sigma} {tile:?}");
            }
        }
    }

    #[test]
    fn the_exponential_mix_weighs_to_one() {
        let m = Mixture::exponential(5.0);
        let w: f32 = m.parts.iter().map(|(w, _)| w).sum();
        assert!((w - 0.9999).abs() < 1e-4, "{w}");
        // Its variance per axis, sum w (r λ)², meets the 2D exponential's
        // own, half of <r²> = 6 λ²: 3 λ².
        let m2: f64 = EXPONENTIAL_FIT.iter().map(|(w, r)| w * r * r).sum();
        assert!((m2 - 3.0).abs() < 0.02, "{m2}");
    }

    #[test]
    fn degenerate_frames_and_values_do_not_panic() {
        for (fw, fh) in [(0, 0), (1, 1), (1, 9), (9, 1)] {
            let src = Plane::zeros(Rect::new(0, 0, fw, fh));
            for sigma in [0.0, 1.0, 10.0, 1e9, f64::INFINITY, f64::NAN, -3.0] {
                let out = Blur::new(sigma).apply(&src, fw, fh, src.rect, 3);
                assert_eq!(out.data.len(), fw * fh);
            }
        }
        let mut src = Plane::zeros(Rect::new(0, 0, 5, 5));
        src.data[12] = f32::INFINITY;
        src.data[3] = f32::NAN;
        let out = Blur::new(1.0).apply(&src, 5, 5, src.rect, 1);
        assert_eq!(out.data.len(), 25);
    }
}
