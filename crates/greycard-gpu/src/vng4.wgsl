// VNG4 demosaic on the GPU: port of `greycard_core::develop::vng4`
// (RawTherapee's VNG4 by Ingo Weyrich, after dcraw's VNG by Dave Coffin and
// Chang, Cheung, and Pau; GPL-3.0-or-later).
//
// Planes: `plane_c` holds the interpolated VNG green; `rgb` holds the final
// RGB output (or the detail demosaic to blend into in dual mode).

const VNG_BORDER: i32 = 3;

fn fc4(x: i32, y: i32) -> u32 {
    return params.fc4[phase(x, y)];
}

fn vng_pair(a: f32, b: f32) -> f32 {
    return pinned(pinned(2.0 * a + 2.0 * b) / 4.0);
}

fn vng_quad(a: f32, b: f32, c: f32, d: f32) -> f32 {
    return pinned(pinned(pinned(pinned(a + b) + c) + d) / 4.0);
}

// Computes VNG4 green at an interior pixel directly from its 5x5 neighborhood.
//
// Because Bayer gradient terms are identical across all 4 phases, `demosaic.rs`
// injects the unrolled, order-pinned gradient sums (`g0`..`g7`) at the
// `vng_gradients` marker below. Neighbor green averages are computed inline
// from the same 25 local samples, eliminating the separate interpolated-green
// planes pass (`vng_planes`).
fn vng_green_at(x: i32, y: i32) -> f32 {
    // `s{i}{j}` is the mosaic sample at `(x + i - 2, y + j - 2)`.
    let s00 = s(x - 2, y - 2);
    let s10 = s(x - 1, y - 2);
    let s20 = s(x, y - 2);
    let s30 = s(x + 1, y - 2);
    let s40 = s(x + 2, y - 2);
    let s01 = s(x - 2, y - 1);
    let s11 = s(x - 1, y - 1);
    let s21 = s(x, y - 1);
    let s31 = s(x + 1, y - 1);
    let s41 = s(x + 2, y - 1);
    let s02 = s(x - 2, y);
    let s12 = s(x - 1, y);
    let s22 = s(x, y);
    let s32 = s(x + 1, y);
    let s42 = s(x + 2, y);
    let s03 = s(x - 2, y + 1);
    let s13 = s(x - 1, y + 1);
    let s23 = s(x, y + 1);
    let s33 = s(x + 1, y + 1);
    let s43 = s(x + 2, y + 1);
    let s04 = s(x - 2, y + 2);
    let s14 = s(x - 1, y + 2);
    let s24 = s(x, y + 2);
    let s34 = s(x + 1, y + 2);
    let s44 = s(x + 2, y + 2);
//#vng_gradients
    let lo = min(min(min(g0, g1), min(g2, g3)), min(min(g4, g5), min(g6, g7)));
    let hi = max(max(max(g0, g1), max(g2, g3)), max(max(g4, g5), max(g6, g7)));
    let thold = lo + hi * 0.5;
    let own = s22;
    let green = (fc4(x, y) & 1u) == 1u;
    // Accumulate directions with gradient <= `thold` in `CHOOD` order:
    // `acc.x` = own-color sum, `acc.y` = neighbor green sum, `acc.z` = count.
    var acc = vec3<f32>(0.0);
    if green {
        acc = vng_add(acc, g0 <= thold, own, s00, s11);
        acc = vng_add(acc, g1 <= thold, own, s20, vng_pair(s11, s31));
        acc = vng_add(acc, g2 <= thold, own, s40, s31);
        acc = vng_add(acc, g3 <= thold, own, s42, vng_pair(s31, s33));
        acc = vng_add(acc, g4 <= thold, own, s44, s33);
        acc = vng_add(acc, g5 <= thold, own, s24, vng_pair(s13, s33));
        acc = vng_add(acc, g6 <= thold, own, s04, s13);
        acc = vng_add(acc, g7 <= thold, own, s02, vng_pair(s11, s13));
        acc.x *= 0.5;
    } else {
        acc = vng_add(acc, g0 <= thold, own, s00, pinned(vng_pair(s10, s12) + vng_pair(s01, s21)));
        acc = vng_add(acc, g1 <= thold, own, s20, pinned(s21 + vng_quad(s10, s30, s12, s32)));
        acc = vng_add(acc, g2 <= thold, own, s40, pinned(vng_pair(s30, s32) + vng_pair(s21, s41)));
        acc = vng_add(acc, g3 <= thold, own, s42, pinned(s32 + vng_quad(s21, s41, s23, s43)));
        acc = vng_add(acc, g4 <= thold, own, s44, pinned(vng_pair(s32, s34) + vng_pair(s23, s43)));
        acc = vng_add(acc, g5 <= thold, own, s24, pinned(s23 + vng_quad(s12, s32, s14, s34)));
        acc = vng_add(acc, g6 <= thold, own, s04, pinned(vng_pair(s12, s14) + vng_pair(s03, s23)));
        acc = vng_add(acc, g7 <= thold, own, s02, pinned(s12 + vng_quad(s01, s21, s03, s23)));
    }
    return max(own + (acc.y - acc.x) / (2.0 * acc.z), 0.0);
}

// Accumulates one accepted VNG4 direction into `(own_sum, green_sum, count)`.
fn vng_add(acc: vec3<f32>, keep: bool, own: f32, two: f32, near: f32) -> vec3<f32> {
    if !keep {
        return acc;
    }
    return vec3<f32>(pinned(acc.x + pinned(own + two)), pinned(acc.y + near), acc.z + 1.0);
}

// Writes VNG4 green for every site into `plane_c` (bilinear in the border).
@compute @workgroup_size(16, 16)
fn vng_green(@builtin(global_invocation_id) id: vec3<u32>) {
    if !inside(id) {
        return;
    }
    let x = i32(id.x);
    let y = i32(id.y);
    var g: f32;
    if interior(x, y, 2) {
        g = vng_green_at(x, y);
    } else {
        g = bilinear(x, y, 1u);
    }
    plane_c[at(x, y)] = g;
}

// Raw sample minus interpolated green at a diagonal neighbor.
fn vng_raw_less_green(x: i32, y: i32) -> f32 {
    return s(x, y) - plane_c[at(x, y)];
}

fn vng_rgb_at(x: i32, y: i32) -> vec3<f32> {
    if !interior(x, y, VNG_BORDER) {
        return bilinear_rgb(x, y);
    }
    var row_color = 0u;
    if fc4(0, y) == 2u || fc4(1, y) == 2u {
        row_color = 2u;
    }
    let g = plane_c[at(x, y)];
    var own: f32;
    var other: f32;
    if (fc4(x, y) & 1u) == 0u {
        var rb = 0.0;
        rb += vng_raw_less_green(x - 1, y - 1);
        rb += vng_raw_less_green(x + 1, y - 1);
        rb += vng_raw_less_green(x - 1, y + 1);
        rb += vng_raw_less_green(x + 1, y + 1);
        own = s(x, y);
        other = max(g + rb * 0.25, 0.0);
    } else {
        let h = g
            + (s(x - 1, y) - plane_c[at(x - 1, y)] + s(x + 1, y) - plane_c[at(x + 1, y)])
            * 0.5;
        let v = g
            + (s(x, y - 1) - plane_c[at(x, y - 1)] + s(x, y + 1) - plane_c[at(x, y + 1)])
            * 0.5;
        own = max(h, 0.0);
        other = max(v, 0.0);
    }
    // By a select, not `px[row_color]`: FXC cannot index a vector to
    // write it outside a counted loop (issue 600).
    let mine = min(own, params.ceiling);
    let theirs = min(other, params.ceiling);
    let red = row_color == 0u;
    return vec3<f32>(select(theirs, mine, red), min(g, params.ceiling), select(mine, theirs, red));
}

// Writes VNG4 RGB into `rgb`, or blends it into the detail demosaic in `rgb`
// using the blurred contrast mask in `plane_b` (`b * (detail - vng) + vng`).
@compute @workgroup_size(16, 16)
fn vng_rgb(@builtin(global_invocation_id) id: vec3<u32>) {
    if !inside(id) {
        return;
    }
    let x = i32(id.x);
    let y = i32(id.y);
    let i = at(x, y);
    let vng = vng_rgb_at(x, y);
    if params.mode == 2u {
        let b = plane_b[i];
        put_rgb(i, b * (get_rgb(i) - vng) + vng);
    } else {
        put_rgb(i, vng);
    }
}
