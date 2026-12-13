// The X-Trans CA correction's edges, measured for the lens's fit: the
// data-parallel stages of greycard-core's `develop::ca_xtrans::edges`,
// the reference here, one workgroup a cell of 24x24 sites. Green
// smoothed over its sites in the 3x3, the structure tensor of its
// gradient over the 15x15 round every fourth site, summed outright
// where the reference keeps running sums, the cell's strongest
// candidate, and each color's profile across its edge, finished as
// the reference's `finish` finishes it. Which edges read cleanly and
// the fit are the reference's own code on the CPU, on what this reads
// back. Every expression takes the reference's operations in the
// reference's order.

struct Params {
    // The mosaic's size.
    size: vec2<u32>,
    // Cells across and down.
    cells: vec2<u32>,
    // The color (0 red, 1 green, 2 blue) at each site of the 6x6
    // period, row-major, four to a vector.
    colors: array<vec4<u32>, 9>,
}

// A cell's edge: its normal (column, row), +1 or -1 for the normal
// pointing out, and its radius in half diagonals; its site, row then
// column, and whether the cell has one; each color's profile, its
// position, contrast and noise, and whether it read.
struct Cell {
    at: vec4<f32>,
    site: vec4<u32>,
    profiles: array<vec4<f32>, 3>,
}

@group(0) @binding(0) var<uniform> p: Params;
// The mosaic the pass reads.
@group(0) @binding(1) var cur: texture_2d<f32>;
@group(0) @binding(2) var<storage, read_write> cells: array<Cell>;

// The reference's constants.
const MARGIN: i32 = 16;
const GRID: i32 = 4;
const CELL: i32 = 24;
const WINDOW: i32 = 7;
const COHERENCE: f32 = 0.85;
const FACING: f32 = 0.85;
const INNER: f32 = 0.3;
const REACH: f32 = 7.25;
const ALONG: f32 = 10.25;
const HALF: f32 = 4.5;
const BIN: f32 = 0.5;
const BINS: u32 = 29u;
const AREA_HALF: f32 = 4.25;

// The smoothed green the cell's candidates read: the cell and the
// reach of their windows and gradients round it.
const SIDE: i32 = 40;
const BACK: i32 = 8;
var<workgroup> greens: array<f32, 1600>;
// Each candidate's strength (negative where it is none) and its normal,
// direction and radius, in the cell's row-major order.
var<workgroup> strength: array<f32, 36>;
var<workgroup> found: array<vec4<f32>, 36>;
var<workgroup> pick: i32;

fn color_at(y: i32, x: i32) -> u32 {
    let k = u32(y % 6) * 6u + u32(x % 6);
    return p.colors[k / 4u][k % 4u];
}

fn cfa(y: i32, x: i32) -> f32 {
    return textureLoad(cur, vec2<i32>(x, y), 0).r;
}

// The reference's `smooth_at`: a row's sum at a time, the rows then
// added, top first, which the reference's band takes to the bit.
fn smoothed(y: i32, x: i32) -> f32 {
    let w = i32(p.size.x);
    let h = i32(p.size.y);
    var sum = 0.0;
    var count = 0.0;
    for (var yy = max(y - 1, 0); yy <= min(y + 1, h - 1); yy++) {
        var row = 0.0;
        for (var xx = max(x - 1, 0); xx <= min(x + 1, w - 1); xx++) {
            if color_at(yy, xx) == 1u {
                row += cfa(yy, xx);
                count += 1.0;
            }
        }
        sum += row;
    }
    return sum / count;
}

fn sg(y: i32, x: i32, origin: vec2<i32>) -> f32 {
    return greens[(y - origin.y) * SIDE + (x - origin.x)];
}

// The reference's `candidate`: the strength, or -1, and the normal,
// direction and radius in `found`.
fn candidate(y: i32, x: i32, jxx: f32, jyy: f32, jxy: f32, k: u32) -> f32 {
    found[k] = vec4<f32>(0.0);
    let tr = jxx + jyy;
    if tr <= 0.0 {
        return -1.0;
    }
    let dd = (jxx - jyy) * (jxx - jyy) + 4.0 * jxy * jxy;
    if dd < COHERENCE * tr * tr {
        return -1.0;
    }
    let d = sqrt(dd);
    let l1 = 0.5 * (tr + d);
    var vx: f32;
    var vy: f32;
    if jxx >= jyy {
        vx = l1 - jyy;
        vy = jxy;
    } else {
        vx = jxy;
        vy = l1 - jxx;
    }
    let len = sqrt(vx * vx + vy * vy);
    if len <= 0.0 {
        return -1.0;
    }
    let nx = vx / len;
    let ny = vy / len;
    let cx = f32(p.size.x - 1u) / 2.0;
    let cy = f32(p.size.y - 1u) / 2.0;
    let unit = sqrt(cx * cx + cy * cy);
    let dx = f32(x) - cx;
    let dy = f32(y) - cy;
    let dist = sqrt(dx * dx + dy * dy);
    let radius = dist / unit;
    if radius < INNER {
        return -1.0;
    }
    let facing = (nx * dx + ny * dy) / dist;
    if abs(facing) < FACING {
        return -1.0;
    }
    var out = 1.0;
    if facing < 0.0 {
        out = -1.0;
    }
    found[k] = vec4<f32>(nx, ny, out, radius);
    return l1;
}

// The rows of a profile's window a thread sums, and the blocks of
// them that span it: the reference's `PROFILE_ROWS` and
// `PROFILE_BLOCKS`.
const PROFILE_ROWS: i32 = 4;
const PROFILE_BLOCKS: u32 = 10u;
// Each color's blocks' sums, slot `c * PROFILE_BLOCKS + block`: the
// bins' sums are in `greens`, done with by then, their counts here,
// and each plateau's anchor, sums and count (its bits) here.
var<workgroup> part_count: array<u32, 870>;
var<workgroup> part_plateau: array<vec4<f32>, 60>;

// Block `block` of color `c`'s profile across the edge at (`ey`, `ex`)
// with normal `n`, summed into its slot: the reference's `profile`'s
// loop over the block's rows.
fn partial(ey: i32, ex: i32, n: vec2<f32>, c: u32, block: u32) {
    let w = i32(p.size.x);
    let h = i32(p.size.y);
    let slot = c * PROFILE_BLOCKS + block;
    let base = slot * BINS;
    for (var b = 0u; b < BINS; b++) {
        greens[base + b] = 0.0;
        part_count[base + b] = 0u;
    }
    // Anchor, count, sum and sum of squares of the differences, low
    // plateau then high.
    var anchor = vec2<f32>(0.0);
    var n_side = vec2<u32>(0u);
    var s_side = vec2<f32>(0.0);
    var ss_side = vec2<f32>(0.0);
    let r = i32(REACH + ALONG) + 1;
    let y0 = ey - r + i32(block) * PROFILE_ROWS;
    let y1 = min(min(y0 + PROFILE_ROWS - 1, ey + r), h - 1);
    for (var yy = max(y0, 0); yy <= y1; yy++) {
        for (var xx = max(ex - r, 0); xx <= min(ex + r, w - 1); xx++) {
            if color_at(yy, xx) != c {
                continue;
            }
            let dx = f32(xx - ex);
            let dy = f32(yy - ey);
            let t = dx * n.x + dy * n.y;
            let a = -dx * n.y + dy * n.x;
            if abs(a) > ALONG || abs(t) >= REACH {
                continue;
            }
            let v = cfa(yy, xx);
            let b = min(u32((t + REACH) / BIN), BINS - 1u);
            greens[base + b] += v;
            part_count[base + b] += 1u;
            var side = 0;
            if t < -HALF {
                side = 0;
            } else if t > HALF {
                side = 1;
            } else {
                continue;
            }
            if n_side[side] == 0u {
                anchor[side] = v;
            }
            let d = v - anchor[side];
            n_side[side] += 1u;
            s_side[side] += d;
            ss_side[side] += d * d;
        }
    }
    for (var side = 0u; side < 2u; side++) {
        part_plateau[slot * 2u + side] =
            vec4<f32>(anchor[side], s_side[side], ss_side[side], bitcast<f32>(n_side[side]));
    }
}

// Color `c`'s profile from its blocks' sums, added top first as the
// reference's `Sums::add` adds them, and finished as its `finish`.
// Its fourth component is 1 where it read, else 0.
fn profile(c: u32) -> vec4<f32> {
    var sum: array<f32, 29>;
    var count: array<u32, 29>;
    for (var b = 0u; b < BINS; b++) {
        sum[b] = 0.0;
        count[b] = 0u;
    }
    var anchor = vec2<f32>(0.0);
    var n_side = vec2<u32>(0u);
    var s_side = vec2<f32>(0.0);
    var ss_side = vec2<f32>(0.0);
    for (var block = 0u; block < PROFILE_BLOCKS; block++) {
        let slot = c * PROFILE_BLOCKS + block;
        let base = slot * BINS;
        for (var b = 0u; b < BINS; b++) {
            sum[b] += greens[base + b];
            count[b] += part_count[base + b];
        }
        for (var side = 0u; side < 2u; side++) {
            let q = part_plateau[slot * 2u + side];
            let on = bitcast<u32>(q.w);
            if on == 0u {
                continue;
            }
            if n_side[side] == 0u {
                anchor[side] = q.x;
                n_side[side] = on;
                s_side[side] = q.y;
                ss_side[side] = q.z;
                continue;
            }
            // The block's differences taken from this anchor.
            let d = q.x - anchor[side];
            let k = f32(on);
            s_side[side] += q.y + k * d;
            ss_side[side] += (q.z + 2.0 * d * q.y) + k * d * d;
            n_side[side] += on;
        }
    }
    // The reference's `finish`.
    if n_side.x < 6u || n_side.y < 6u {
        return vec4<f32>(0.0);
    }
    var mean = vec2<f32>(0.0);
    var sd = vec2<f32>(0.0);
    for (var side = 0; side < 2; side++) {
        let k = f32(n_side[side]);
        let m = s_side[side] / k;
        mean[side] = anchor[side] + m;
        sd[side] = sqrt(max(ss_side[side] / k - m * m, 0.0));
    }
    let contrast = mean.y - mean.x;
    let noise = max(sd.x, sd.y);
    var known = 0u;
    for (var b = 0u; b < BINS; b++) {
        if count[b] > 0u {
            known += 1u;
        }
    }
    if known < BINS / 3u || contrast == 0.0 {
        return vec4<f32>(0.0);
    }
    var area = 0.0;
    for (var b = 0u; b < BINS; b++) {
        let t = -REACH + (f32(b) + 0.5) * BIN;
        if abs(t) >= HALF {
            continue;
        }
        var v: f32;
        if count[b] > 0u {
            v = sum[b] / f32(count[b]);
        } else {
            // The nearest known bins either side, the profile between
            // them linear.
            var before = -1;
            for (var k = i32(b) - 1; k >= 0; k--) {
                if count[k] > 0u {
                    before = k;
                    break;
                }
            }
            var after = -1;
            for (var k = b + 1u; k < BINS; k++) {
                if count[k] > 0u {
                    after = i32(k);
                    break;
                }
            }
            if before >= 0 && after >= 0 {
                let va = sum[u32(before)] / f32(count[u32(before)]);
                let vz = sum[u32(after)] / f32(count[u32(after)]);
                v = va + (vz - va) * f32(i32(b) - before) / f32(after - before);
            } else if before >= 0 {
                v = sum[u32(before)] / f32(count[u32(before)]);
            } else {
                v = sum[u32(after)] / f32(count[u32(after)]);
            }
        }
        area += (v - mean.x) / contrast * BIN;
    }
    return vec4<f32>(AREA_HALF - area, contrast, noise, 1.0);
}

@compute @workgroup_size(64)
fn edges(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let w = i32(p.size.x);
    let h = i32(p.size.y);
    let cell = vec2<i32>(wg.xy);
    let corner = cell * CELL;
    let origin = corner - vec2<i32>(BACK);
    // Smoothed green over the cell and its reach; outside the frame,
    // what no candidate reads.
    for (var i = i32(li); i < SIDE * SIDE; i += 64) {
        let y = origin.y + i / SIDE;
        let x = origin.x + i % SIDE;
        var v = 0.0;
        if y >= 0 && y < h && x >= 0 && x < w {
            v = smoothed(y, x);
        }
        greens[i] = v;
    }
    workgroupBarrier();
    if li < 36u {
        let y = corner.y + GRID * i32(li / 6u);
        let x = corner.x + GRID * i32(li % 6u);
        var s = -1.0;
        found[li] = vec4<f32>(0.0);
        if y >= MARGIN && y < h - MARGIN && x >= MARGIN && x < w - MARGIN {
            var jxx = 0.0;
            var jyy = 0.0;
            var jxy = 0.0;
            for (var yy = y - WINDOW; yy <= y + WINDOW; yy++) {
                for (var xx = x - WINDOW; xx <= x + WINDOW; xx++) {
                    let gx = (sg(yy, xx + 1, origin) - sg(yy, xx - 1, origin)) * 0.5;
                    let gy = (sg(yy + 1, xx, origin) - sg(yy - 1, xx, origin)) * 0.5;
                    jxx += gx * gx;
                    jyy += gy * gy;
                    jxy += gx * gy;
                }
            }
            s = candidate(y, x, jxx, jyy, jxy, li);
        }
        strength[li] = s;
    }
    workgroupBarrier();
    if li == 0u {
        var best = -1;
        var top = -1.0;
        for (var k = 0; k < 36; k++) {
            if strength[k] >= 0.0 && (best < 0 || strength[k] > top) {
                best = k;
                top = strength[k];
            }
        }
        pick = best;
    }
    let chosen = workgroupUniformLoad(&pick);
    let index = wg.y * p.cells.x + wg.x;
    if chosen < 0 {
        if li == 0u {
            cells[index].site = vec4<u32>(0u);
        }
        return;
    }
    let y = corner.y + GRID * (chosen / 6);
    let x = corner.x + GRID * (chosen % 6);
    let at = found[chosen];
    // A thread a block of a color's profile, then one a color adding
    // them up.
    if li < 3u * PROFILE_BLOCKS {
        partial(y, x, at.xy, li / PROFILE_BLOCKS, li % PROFILE_BLOCKS);
    }
    workgroupBarrier();
    if li < 3u {
        cells[index].profiles[li] = profile(li);
    } else if li == 3u {
        cells[index].at = at;
        cells[index].site = vec4<u32>(u32(y), u32(x), 1u, 0u);
    }
}
