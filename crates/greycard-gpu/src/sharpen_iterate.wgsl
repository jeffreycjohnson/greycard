// Single-pass Richardson-Lucy iteration specialized per kernel half-width.
//
// This file is a template expanded by `sharpen::iterate_source`, which:
// 1. Prepends `const HALF: u32` (kernel taps per side) and `const PATCH: u32`
//    (workgroup output tile side in pixels).
// 2. Expands `@taps` into uniform kernel loads and `@each(N) <stmt>` into
//    unrolled per-thread rounds (avoiding Naga loop-bound guards).
// 3. Appends unrolled, addition-order-pinned `taps_along` and `taps_down`
//    1D convolution helpers.
//
// Each workgroup loads the padded estimate region (`2 * HALF` halo) into
// workgroup shared memory, computes the horizontal blur and ratio (`HALF`
// halo) in shared memory, and writes the updated estimate directly into the
// ping-pong output plane (`next`). This removes the separate `blur_ratio`
// dispatch and global ratio texture traffic while matching `sharpen_tiles.wgsl`
// bit-for-bit (including edge clamping of both the estimate and the ratio).

struct Params {
    size: vec2<u32>,
    tile: u32,
    border: u32,
    full: u32,
    cols: u32,
    rows: u32,
    c0: u32,
    b0: u32,
    iterations: u32,
    stop_early: u32,
    half: u32,
    taps: u32,
    threshold: f32,
    clip_level: f32,
    pedestal: f32,
    origin: vec2<u32>,
    skip: u32,
    tsize: u32,
    count: vec2<u32>,
    offset: u32,
    floor_pedestal: f32,
    level_scale: f32,
    kernel: array<vec4<f32>, 7>,
}

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var lum: texture_2d<f32>;
// Ping-pong estimate planes: `estimate` is read and `next` is written, then
// their bindings swap on the next iteration.
@group(0) @binding(2) var estimate: texture_2d<f32>;
@group(0) @binding(3) var next: texture_storage_2d<r32float, write>;
// First half: per-block settled flags (non-zero once a block has stopped).
// Second half: per-block candidate marks written here when any pixel in the
// read estimate may be below its early-stop floor, consumed by `check_marked`.
@group(0) @binding(4) var<storage, read_write> blocks: array<atomic<u32>>;
@group(0) @binding(5) var<storage, read_write> left: array<atomic<u32>>;

// Shared-memory layout for one workgroup:
// - `[0 .. SA*SA)`: input estimate with `2 * HALF` halo (`SA = PATCH + 4*HALF`)
// - `[ROWS_AT .. RATIO_AT)`: horizontal blur scratch (`SA * SB`, reused for ratio)
// - `[RATIO_AT ..)`: ratio with `HALF` halo (`SB = PATCH + 2*HALF`)
const TAPS: u32 = 2u * HALF + 1u;
const SA: u32 = PATCH + 4u * HALF;
const SB: u32 = PATCH + 2u * HALF;
const ROWS_AT: u32 = SA * SA;
const RATIO_AT: u32 = ROWS_AT + SA * SB;

var<workgroup> mem: array<f32, 4000>;
// Non-zero while this tile still has unsettled blocks.
var<workgroup> wg_flag: u32;
// Set to 1 if any pixel in this patch's input estimate may be below its floor.
var<workgroup> wg_under: atomic<u32>;

// Conservative safety factor above the maximum possible early-stop floor
// (blend <= 1.0, plus small float rounding margin) so `check_marked` never
// misses a block that `check` would have settled.
const FLOOR_ROOM: f32 = 1.001;

// Optimization barrier preserving float addition order against fast-math
// reassociation (`zero` is `p.size.x >> 31`, which is always 0 at runtime).
fn pinned(v: f32, zero: u32) -> f32 {
    return bitcast<f32>(bitcast<u32>(v) ^ zero);
}

// Per-workgroup tile coordinates and cached uniform values.
struct Place {
    tile: u32,
    source: vec2<i32>,
    atlas: vec2<i32>,
    corner: vec2<i32>,
    full: i32,
    most: vec2<i32>,
    border: u32,
    side: u32,
    pedestal: f32,
    floor_pedestal: f32,
    zero: u32,
    k: array<f32, TAPS>,
}

fn on_tile(at: vec2<i32>, w: Place) -> vec2<i32> {
    return clamp(at, vec2<i32>(0), vec2<i32>(w.full - 1));
}

// Load the input estimate (patch + 2*HALF halo) into shared memory.
fn load_estimate(i: u32, w: Place) {
    let at = on_tile(w.corner - i32(2u * HALF) + vec2<i32>(i32(i % SA), i32(i / SA)), w);
    mem[i] = textureLoad(estimate, w.atlas + at, 0).r;
}

// Horizontally blur the cached estimate into `mem[ROWS_AT..]`.
fn blur_estimate(i: u32, w: Place) {
    mem[ROWS_AT + i] = taps_along((i / SB) * SA + i % SB, w);
}

// Vertically blur the estimate, compute `original / max(blurred, 1e-6)` into
// `mem[RATIO_AT..]`, and return 1 if the read estimate at this pixel is inside
// the tile interior and conservatively close to its early-stop floor.
fn make_ratio(i: u32, w: Place) -> u32 {
    let at = on_tile(w.corner - i32(HALF) + vec2<i32>(i32(i % SB), i32(i / SB)), w);
    let rc = vec2<u32>(at - (w.corner - i32(HALF)));
    // Load before the vertical blur and test branchlessly; branching here
    // adds ~33% runtime on Metal.
    let e = mem[(rc.y + HALF) * SA + rc.x + HALF];
    let bl = taps_down(ROWS_AT + rc.y * SB + rc.x, SB, w);
    let original = textureLoad(lum, clamp(w.source + at, vec2<i32>(0), w.most), 0).r;
    mem[RATIO_AT + i] = original / max(bl, 1.0e-6);
    // Early-stop pre-filter for the previous iteration's estimate (`e`), which
    // this pass leaves unmodified in `estimate`. Any block whose pixels all
    // stay above the worst-case floor (blend = 1) can be skipped by
    // `check_marked`; marked blocks are verified with the exact formula.
    let inner = vec2<u32>(at) - w.border;
    let over = e >= ((original - w.pedestal) * 0.5 + w.floor_pedestal) * FLOOR_ROOM;
    return u32(inner.x < w.side) & u32(inner.y < w.side) & u32(!over);
}

// Mark one of the up to four 32x32 blocks overlapped by this patch (since
// `PATCH <= 32`, the clamped min/max corners cover every overlapped block).
fn mark_block(corner: vec2<u32>, w: Place) {
    let lo = vec2<u32>(max(w.corner, vec2<i32>(i32(w.border)))) - w.border;
    let hi = vec2<u32>(min(w.corner + i32(PATCH), vec2<i32>(i32(w.border + w.side)))) - w.border - 1u;
    let at = select(lo, hi, corner == vec2<u32>(1u)) / 32u;
    let side = w.side / 32u;
    atomicStore(&blocks[arrayLength(&blocks) / 2u + w.tile * side * side + at.y * side + at.x], 1u);
}

// Horizontally blur the ratio, reusing `mem[ROWS_AT..]`.
fn blur_ratio(i: u32, w: Place) {
    mem[ROWS_AT + i] = taps_along(RATIO_AT + (i / PATCH) * SB + i % PATCH, w);
}

// Vertically blur the ratio and multiply by the cached estimate to write `next`.
fn multiply(i: u32, w: Place) {
    let rc = vec2<u32>(i % PATCH, i / PATCH);
    let at = w.corner + vec2<i32>(rc);
    if at.x < w.full && at.y < w.full {
        let bl = taps_down(ROWS_AT + i, PATCH, w);
        let e = mem[(rc.y + 2u * HALF) * SA + rc.x + 2u * HALF] * bl;
        textureStore(next, w.atlas + at, vec4<f32>(e, 0.0, 0.0, 0.0));
    }
}

// Each thread strides by 256 across each stage. `@each` lines are unrolled by
// `iterate_source` to avoid Naga's per-iteration loop guards.
@compute @workgroup_size(16, 16, 1)
fn iterate(@builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let t = wid.z;
    if li == 0u {
        wg_flag = atomicLoad(&left[t]);
        atomicStore(&wg_under, 0u);
    }
    if workgroupUniformLoad(&wg_flag) == 0u {
        return;
    }
    let tc = t % p.cols;
    let tr = t / p.cols;
    var w: Place;
    w.tile = t;
    w.source = vec2<i32>(i32((p.c0 + tc) * p.tile), i32((p.b0 + tr) * p.tile)) - vec2<i32>(i32(p.border));
    w.atlas = vec2<i32>(i32(tc * p.full), i32(tr * p.full));
    w.corner = vec2<i32>(wid.xy * PATCH);
    w.full = i32(p.full);
    w.most = vec2<i32>(p.size) - 1;
    w.border = p.border;
    w.side = p.tile;
    w.pedestal = p.pedestal;
    w.floor_pedestal = p.floor_pedestal;
    w.zero = p.size.x >> 31u;
    @taps
    @each(SA * SA) load_estimate(i, w);
    workgroupBarrier();
    @each(SA * SB) blur_estimate(i, w);
    workgroupBarrier();
    var under = 0u;
    @each(SB * SB) under |= make_ratio(i, w);
    if under != 0u {
        atomicStore(&wg_under, 1u);
    }
    workgroupBarrier();
    // Skip marking patches that lie entirely in the tile border.
    let inside = all(w.corner < vec2<i32>(i32(w.border + w.side))) && all(w.corner + i32(PATCH) > vec2<i32>(i32(w.border)));
    if li < 4u && inside && atomicLoad(&wg_under) != 0u {
        mark_block(vec2<u32>(li % 2u, li / 2u), w);
    }
    @each(SB * PATCH) blur_ratio(i, w);
    workgroupBarrier();
    @each(PATCH * PATCH) multiply(i, w);
}
