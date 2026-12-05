// The lateral chromatic aberration correction's data-parallel stages,
// after RawTherapee's `rtengine/CA_correct_RT.cc` (copyright 2008-2010
// Emil Martinec; 2018 Ingo Weyrich for the iterated correction and the
// color-shift avoidance; GPL-3.0-or-later), as greycard-core's port of
// it has them (`greycard_core::develop::ca`, the reference here).
//
// On the mosaic: green interpolated at every red and blue site, the
// tiles' quadratic-fit sums, the resample by the fitted shifts, and
// the color-shift guard's factors, box blurs and multiply. The
// constants are `greycard_core::develop::ca`'s, and every expression
// takes the reference's operations in the reference's order (which for
// the interpolated green is not RawTherapee's: see the reference's
// module doc). What the reference decides between these stages (the
// median, the gate, the polynomial fit, the solve) is read back and
// decided on the CPU with the reference's own functions.
//
// The reference works in tiles of 128 with a border of 8 it computes
// and throws away, reflecting reads past the picture's edge. Every
// value a tile's interior reads is one the picture alone determines
// (the interpolated green within four pixels of the interior, which
// the border always covers), so the green lives in one plane padded
// by the border, the interior of every tile is a disjoint 112-pixel
// block of the picture, and no atlas is needed: the vote is a
// workgroup a tile over its block, and the resample a thread a pixel
// with its tile's parameters.

struct Params {
    // The mosaic's size.
    size: vec2<u32>,
    // The factor planes' size: the mosaic's halved, rounded up.
    half: vec2<u32>,
    // Tiles across and down.
    tiles: vec2<u32>,
    // The box blur's radius, and 1 / (2 radius + 1).
    radius: u32,
    norm: f32,
    // The color at each parity (row & 1, col & 1), in the order
    // (0,0) (0,1) (1,0) (1,1): 0 red, 1 green, 2 blue.
    colors: vec4<u32>,
    // Blur pass axis: 0 along rows, 1 down columns.
    axis: u32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
}

// One tile's resample parameters, per color (red, blue): the
// reference's `Resample`.
struct TileResample {
    vfloor: vec2<i32>,
    vceil: vec2<i32>,
    hfloor: vec2<i32>,
    hceil: vec2<i32>,
    vfrac: vec2<f32>,
    hfrac: vec2<f32>,
    dir_v: vec2<i32>,
    dir_h: vec2<i32>,
}

@group(0) @binding(0) var<uniform> p: Params;
// The mosaic as uploaded, for the color-shift guard.
@group(0) @binding(1) var original: texture_2d<f32>;
// The mosaic a pass reads: the upload, or the last pass's result.
@group(0) @binding(2) var cur: texture_2d<f32>;
// The pass's result; in the guard, the mosaic it multiplies.
@group(0) @binding(3) var next: texture_storage_2d<r32float, read_write>;
// Green at every site, padded by the border on every side.
@group(0) @binding(4) var green: texture_storage_2d<r32float, read_write>;
// The color-shift factors, red and blue.
@group(0) @binding(5) var factor_r: texture_storage_2d<r32float, read_write>;
@group(0) @binding(6) var factor_b: texture_storage_2d<r32float, read_write>;
// Per tile, the twelve sums: [direction][term][color].
@group(0) @binding(8) var<storage, read_write> sums: array<f32>;
// Per tile, its resample parameters.
@group(0) @binding(9) var<storage, read> resample: array<TileResample>;

const TS: i32 = 128;
const BORDER: i32 = 8;
const STEP: i32 = 112;
const EPS: f32 = 1.0e-5;

fn width() -> i32 {
    return i32(p.size.x);
}

fn height() -> i32 {
    return i32(p.size.y);
}

// The reference's `reflect`: a read past an edge mirrors about the
// edge pixel.
fn reflect(i: i32, n: i32) -> i32 {
    var r = i;
    if i < 0 {
        r = -i;
    } else if i >= n {
        r = 2 * n - 2 - i;
    }
    return clamp(r, 0, n - 1);
}

// The current mosaic at a position, reflected.
fn cfa(y: i32, x: i32) -> f32 {
    return textureLoad(cur, vec2<i32>(reflect(x, width()), reflect(y, height())), 0).r;
}

// The padded green plane at a picture position.
fn g(y: i32, x: i32) -> f32 {
    return textureLoad(green, vec2<i32>(x + BORDER, y + BORDER)).r;
}

// 0 red, 1 green, 2 blue at a picture position; the tiles start on
// even rows and columns, so a tile's parity is the picture's, and a
// negative position's parity is its two's complement bit.
fn color_at(y: i32, x: i32) -> u32 {
    return p.colors[u32(y & 1) * 2u + u32(x & 1)];
}

fn is_green(y: i32, x: i32) -> bool {
    return color_at(y, x) == 1u;
}

// The reference's color index: 0 red, 1 blue.
fn color_index(y: i32, x: i32) -> u32 {
    return select(1u, 0u, color_at(y, x) == 0u);
}

fn sq(v: f32) -> f32 {
    return v * v;
}

// `a * b + (1 - a) * c`, the reference's `intp`.
fn intp(a: f32, b: f32, c: f32) -> f32 {
    return a * (b - c) + c;
}

// Green at every position of the padded plane: the mosaic where it is
// green, else the reference's directionally weighted interpolation of
// the four green neighbors.
@compute @workgroup_size(16, 16, 1)
fn interpolate_green(@builtin(global_invocation_id) gid: vec3<u32>) {
    let w = width();
    let h = height();
    if i32(gid.x) >= w + 2 * BORDER || i32(gid.y) >= h + 2 * BORDER {
        return;
    }
    let x = i32(gid.x) - BORDER;
    let y = i32(gid.y) - BORDER;
    var v: f32;
    if is_green(y, x) {
        v = cfa(y, x);
    } else {
        // Green neighbors are one step away, same-color two.
        let wtu = 1.0
            / sq(EPS
                + abs(cfa(y + 1, x) - cfa(y - 1, x))
                + abs(cfa(y, x) - cfa(y - 2, x))
                + abs(cfa(y - 1, x) - cfa(y - 3, x)));
        let wtd = 1.0
            / sq(EPS
                + abs(cfa(y - 1, x) - cfa(y + 1, x))
                + abs(cfa(y, x) - cfa(y + 2, x))
                + abs(cfa(y + 1, x) - cfa(y + 3, x)));
        let wtl = 1.0
            / sq(EPS
                + abs(cfa(y, x + 1) - cfa(y, x - 1))
                + abs(cfa(y, x) - cfa(y, x - 2))
                + abs(cfa(y, x - 1) - cfa(y, x - 3)));
        let wtr = 1.0
            / sq(EPS
                + abs(cfa(y, x - 1) - cfa(y, x + 1))
                + abs(cfa(y, x) - cfa(y, x + 2))
                + abs(cfa(y, x + 1) - cfa(y, x + 3)));
        // The weighted mean as the upper green and the weighted
        // differences from it, as the reference takes it.
        let up = cfa(y - 1, x);
        v = up
            + (wtd * (cfa(y + 1, x) - up) + wtl * (cfa(y, x - 1) - up) + wtr * (cfa(y, x + 1) - up))
                / (wtu + wtd + wtl + wtr);
    }
    textureStore(green, vec2<i32>(gid.xy), vec4<f32>(v, 0.0, 0.0, 0.0));
}

// The color difference, green less the mosaic, at a red or blue site.
fn d(y: i32, x: i32) -> f32 {
    return g(y, x) - cfa(y, x);
}

// The reference's high-pass filters of the color difference along
// each axis at a red or blue site.
fn rbhpfv(y: i32, x: i32) -> f32 {
    return abs(abs(d(y, x) - d(y + 4, x)) + abs(d(y - 4, x) - d(y, x)) - abs(d(y - 4, x) - d(y + 4, x)));
}

fn rbhpfh(y: i32, x: i32) -> f32 {
    return abs(abs(d(y, x) - d(y, x + 4)) + abs(d(y, x - 4) - d(y, x)) - abs(d(y, x - 4) - d(y, x + 4)));
}

// The reference's low-pass filters: the difference and the sum of the
// green and the mosaic low-passed along each axis.
fn glpfv(y: i32, x: i32) -> f32 {
    return 2.0 * g(y, x) + g(y + 2, x) + g(y - 2, x);
}

fn glpfh(y: i32, x: i32) -> f32 {
    return 2.0 * g(y, x) + g(y, x + 2) + g(y, x - 2);
}

fn clpfv(y: i32, x: i32) -> f32 {
    return 2.0 * cfa(y, x) + cfa(y + 2, x) + cfa(y - 2, x);
}

fn clpfh(y: i32, x: i32) -> f32 {
    return 2.0 * cfa(y, x) + cfa(y, x + 2) + cfa(y, x - 2);
}

fn rblpfv(y: i32, x: i32) -> f32 {
    return 0.25 * abs(glpfv(y, x) - clpfv(y, x));
}

fn rblpfh(y: i32, x: i32) -> f32 {
    return 0.25 * abs(glpfh(y, x) - clpfh(y, x));
}

fn grblpfv(y: i32, x: i32) -> f32 {
    return 0.25 * (glpfv(y, x) + clpfv(y, x));
}

fn grblpfh(y: i32, x: i32) -> f32 {
    return 0.25 * (glpfh(y, x) + clpfh(y, x));
}

// Optimization barrier that preserves float addition order against fast-math
// reassociation. XORs with a runtime zero derived from `p.size.x` (always < 2^31).
fn pinned(v: f32) -> f32 {
    return bitcast<f32>(bitcast<u32>(v) ^ (p.size.x >> 31u));
}

// Per-chunk constants and workgroup shared buffer for the 12-thread vote pass,
// injected by `ca::source` for `SPLIT_ROWS`.
/*@split constants@*/

// Floats per tile-interior row in `split_terms`: 56 non-green sites * 6 terms.
const ROW_STRIDE: u32 = 56u * 6u;

// Computes the 6 quadratic-fit vote terms for one red/blue site in the current
// chunk and stores them into `split_terms`. Out-of-bounds sites write zeros so
// the unrolled reduction loop needs no bounds checks.
fn site_terms(s: u32, r0: i32, top: i32, left: i32, rows_end: i32, cols_end: i32) {
    let rr = r0 + i32(s / 56u);
    let y = top + rr;
    // Skip green sites by aligning to the first non-green column in this row.
    let q = select(0, 1, is_green(y, left + BORDER));
    let cc = BORDER + q + 2 * i32(s % 56u);
    let x = left + cc;
    var terms: array<f32, 6>;
    if rr < rows_end && cc < cols_end {
        let deltgrb = cfa(y, x) - g(y, x);
        let gdiff_v = (g(y + 1, x) - g(y - 1, x))
            + 0.3 * (g(y + 1, x + 1) - g(y - 1, x + 1) + g(y + 1, x - 1) - g(y - 1, x - 1));
        let gradwt_v = (rbhpfv(y, x) + 0.5 * (rbhpfv(y, x + 2) + rbhpfv(y, x - 2)))
            * (grblpfv(y - 2, x) + grblpfv(y + 2, x))
            / (EPS + 0.1 * (grblpfv(y - 2, x) + grblpfv(y + 2, x)) + rblpfv(y - 2, x) + rblpfv(y + 2, x));
        terms[0] = gradwt_v * deltgrb * deltgrb;
        terms[1] = gradwt_v * gdiff_v * deltgrb;
        terms[2] = gradwt_v * gdiff_v * gdiff_v;
        let gdiff_h = (g(y, x + 1) - g(y, x - 1))
            + 0.3 * (g(y + 1, x + 1) - g(y + 1, x - 1) + g(y - 1, x + 1) - g(y - 1, x - 1));
        let gradwt_h = (rbhpfh(y, x) + 0.5 * (rbhpfh(y + 2, x) + rbhpfh(y - 2, x)))
            * (grblpfh(y, x - 2) + grblpfh(y, x + 2))
            / (EPS + 0.1 * (grblpfh(y, x - 2) + grblpfh(y, x + 2)) + rblpfh(y, x - 2) + rblpfh(y, x + 2));
        terms[3] = gradwt_h * deltgrb * deltgrb;
        terms[4] = gradwt_h * gdiff_h * deltgrb;
        terms[5] = gradwt_h * gdiff_h * gdiff_h;
    } else {
        terms = array<f32, 6>(0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    }
    split_terms[s * 6u] = terms[0];
    split_terms[s * 6u + 1u] = terms[1];
    split_terms[s * 6u + 2u] = terms[2];
    split_terms[s * 6u + 3u] = terms[3];
    split_terms[s * 6u + 4u] = terms[4];
    split_terms[s * 6u + 5u] = terms[5];
}

// Accumulates the 12 per-tile quadratic-fit sums (`[direction][term][color]`)
// across 12 workgroup threads (one thread per sum). Each color occupies every
// other row of an even-height chunk, so each thread sums its own sites in
// exact row-major order without contention. Both the per-site term generation
// and the per-thread reduction are unrolled by `ca::source` and pinned to
// preserve exact float addition order.
@compute @workgroup_size(256, 1, 1)
fn vote(@builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>) {
    let tile = wid.y * p.tiles.x + wid.x;
    let top = i32(wid.y) * STEP - BORDER;
    let left = i32(wid.x) * STEP - BORDER;
    let rr1 = min(TS, height() + BORDER - top);
    let cc1 = min(TS, width() + BORDER - left);
    let rows_end = rr1 - BORDER;
    let cols_end = cc1 - BORDER;
    let t = lid.x;
    // Map thread `t` (0..12) to its `(term, color)` pair and row parity.
    let term = t / 2u;
    let y0 = top + BORDER;
    let x0 = left + BORDER + select(0, 1, is_green(y0, left + BORDER));
    let odd_rows = color_index(y0, x0) != (t % 2u);
    let at = select(0u, ROW_STRIDE, odd_rows) + term;
    var acc = 0.0;
    for (var r0 = BORDER; r0 < rows_end; r0 += SPLIT_ROWS) {
/*@split terms@*/
        workgroupBarrier();
        if t < 12u {
/*@split sums@*/
        }
        workgroupBarrier();
    }
    if t < 12u {
        sums[tile * 12u + t] = acc;
    }
}

// Green at a red or blue site's optical position, by the tile's
// bilinear parameters for its color.
fn gint(y: i32, x: i32, r: TileResample, c: u32) -> f32 {
    let vf = r.vfloor[c];
    let vc = r.vceil[c];
    let hf = r.hfloor[c];
    let hc = r.hceil[c];
    let hfrac = r.hfrac[c];
    let gint_floor = intp(hfrac, g(y + vf, x + hc), g(y + vf, x + hf));
    let gint_ceil = intp(hfrac, g(y + vc, x + hc), g(y + vc, x + hf));
    return intp(r.vfrac[c], gint_ceil, gint_floor);
}

// The reference's `correct` at every pixel: red and blue resampled
// by their tile's fitted shift with the reference's guards, green
// carried, everything kept at or above zero.
@compute @workgroup_size(16, 16, 1)
fn correct(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x >= p.size.x || gid.y >= p.size.y {
        return;
    }
    let x = i32(gid.x);
    let y = i32(gid.y);
    let at = vec2<i32>(x, y);
    var v = cfa(y, x);
    if !is_green(y, x) {
        let c = color_index(y, x);
        let tile = (gid.y / u32(STEP)) * p.tiles.x + gid.x / u32(STEP);
        let r = resample[tile];
        let dv = r.dir_v[c];
        let dh = r.dir_h[c];
        // The color difference at the shifted green, here and at the
        // three same-color neighbors toward the shift.
        let gs00 = gint(y, x, r, c);
        let gs01 = gint(y, x - dh, r, c);
        let gs10 = gint(y - dv, x, r, c);
        let gs11 = gint(y - dv, x - dh, r, c);
        let gd00 = gs00 - cfa(y, x);
        let gd01 = gs01 - cfa(y, x - dh);
        let gd10 = gs10 - cfa(y - dv, x);
        let gd11 = gs11 - cfa(y - dv, x - dh);
        let hfrac = r.hfrac[c] * 0.5;
        let vfrac = r.vfrac[c] * 0.5;
        let g0 = g(y, x);
        let old = g0 - v;
        let h_floor = intp(hfrac, gd01, gd00);
        let h_ceil = intp(hfrac, gd11, gd10);
        var intv = intp(vfrac, h_ceil, h_floor);
        let rbint = g0 - intv;
        if abs(rbint - v) < 0.25 * (rbint + v) {
            if abs(old) > abs(intv) {
                v = rbint;
            }
        } else {
            // Weight by how far green at the shifted points is from
            // green here.
            let p0 = 1.0 / (EPS + abs(g0 - gs00));
            let p1 = 1.0 / (EPS + abs(g0 - gs01));
            let p2 = 1.0 / (EPS + abs(g0 - gs10));
            let p3 = 1.0 / (EPS + abs(g0 - gs11));
            intv = (p0 * gd00 + p1 * gd01 + p2 * gd10 + p3 * gd11) / (p0 + p1 + p2 + p3);
            if abs(old) > abs(intv) {
                v = g0 - intv;
            }
        }
        // Overshot the correction: desaturate instead.
        if old * intv < 0.0 {
            v = g0 - 0.5 * (old + intv);
        }
    }
    textureStore(next, at, vec4<f32>(max(v, 0.0), 0.0, 0.0, 0.0));
}

// The reference's `shift_factor`: the old value over the new, within
// a stop either way, or one where either is too small to say.
fn shift_factor(old: f32, now: f32) -> f32 {
    let tiny = 1.0 / 65535.0;
    if now <= tiny || old <= tiny {
        return 1.0;
    }
    return clamp(old / now, 0.5, 2.0);
}

// The color-shift factors at half resolution: each 2x2 of the mosaic
// has one red and one blue site, and a site off the picture (an odd
// width or height) leaves the reference's initial one.
@compute @workgroup_size(16, 16, 1)
fn factors(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x >= p.half.x || gid.y >= p.half.y {
        return;
    }
    var fr = 1.0;
    var fb = 1.0;
    for (var dy = 0; dy < 2; dy++) {
        for (var dx = 0; dx < 2; dx++) {
            let y = i32(gid.y) * 2 + dy;
            let x = i32(gid.x) * 2 + dx;
            if y >= height() || x >= width() {
                continue;
            }
            let color = color_at(y, x);
            if color == 1u {
                continue;
            }
            let at = vec2<i32>(x, y);
            let f = shift_factor(textureLoad(original, at, 0).r, textureLoad(next, at).r);
            if color == 0u {
                fr = f;
            } else {
                fb = f;
            }
        }
    }
    let at = vec2<i32>(gid.xy);
    textureStore(factor_r, at, vec4<f32>(fr, 0.0, 0.0, 0.0));
    textureStore(factor_b, at, vec4<f32>(fb, 0.0, 0.0, 0.0));
}

// Direct source/destination plane bindings for `blur_lines` (avoids per-tap
// uniform branching between `factor_r`, `factor_b`, and `tmp`).
@group(0) @binding(10) var blur_in: texture_2d<f32>;
@group(0) @binding(11) var blur_out: texture_storage_2d<r32float, write>;

// Box-blur pass over every row or column of a color-shift factor plane.
// Unrolls the interior 8 pixels per loop iteration (no edge clamping needed in
// the interior) to avoid Naga's per-iteration loop guards, while keeping the
// leading and trailing edges exact. Each running-sum step pins `(in - out)`
// before adding to `sum`, matching the CPU reference's rounding order.
@compute @workgroup_size(64, 1, 1)
fn blur_lines(@builtin(global_invocation_id) gid: vec3<u32>) {
    var lines = i32(p.half.y);
    var n = i32(p.half.x);
    var along = vec2<i32>(1, 0);
    var start = vec2<i32>(0, i32(gid.x));
    if p.axis != 0u {
        lines = i32(p.half.x);
        n = i32(p.half.y);
        along = vec2<i32>(0, 1);
        start = vec2<i32>(i32(gid.x), 0);
    }
    if i32(gid.x) >= lines {
        return;
    }
    let radius = i32(p.radius);
    let norm = p.norm;
    var sum = 0.0;
    for (var k = -radius; k <= radius; k++) {
        sum += textureLoad(blur_in, start + along * clamp(k, 0, n - 1), 0).r;
    }
    var i = 0;
    for (; i < min(radius, n); i++) {
        textureStore(blur_out, start + along * i, vec4<f32>(sum * norm, 0.0, 0.0, 0.0));
        sum = pinned(sum + pinned(textureLoad(blur_in, start + along * min(i + radius + 1, n - 1), 0).r
            - textureLoad(blur_in, start + along * max(i - radius, 0), 0).r));
    }
    var tap_in = start + along * (i + radius + 1);
    var tap_out = start + along * (i - radius);
    var to = start + along * i;
    for (; i + radius + 8 < n; i += 8) {
/*@blur steps@*/
    }
    for (; i < n; i++) {
        textureStore(blur_out, start + along * i, vec4<f32>(sum * norm, 0.0, 0.0, 0.0));
        sum = pinned(sum + pinned(textureLoad(blur_in, start + along * min(i + radius + 1, n - 1), 0).r
            - textureLoad(blur_in, start + along * max(i - radius, 0), 0).r));
    }
}

// The corrected mosaic's red and blue sites multiplied by their
// blurred factors.
@compute @workgroup_size(16, 16, 1)
fn apply_factors(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x >= p.size.x || gid.y >= p.size.y {
        return;
    }
    let x = i32(gid.x);
    let y = i32(gid.y);
    let color = color_at(y, x);
    if color == 1u {
        return;
    }
    let at = vec2<i32>(x, y);
    let half = vec2<i32>(x / 2, y / 2);
    var f: f32;
    if color == 0u {
        f = textureLoad(factor_r, half).r;
    } else {
        f = textureLoad(factor_b, half).r;
    }
    let v = textureLoad(next, at).r * f;
    textureStore(next, at, vec4<f32>(v, 0.0, 0.0, 0.0));
}
