// The effects' two halves that scale with the picture, on the GPU: an
// effect's source summed in blocks to its grid, and the apply that
// reads every grid back at each pixel and puts the spread light on it.
// The blur on the grids between is the reference's own on the CPU
// (`greycard_core::develop::effects::spread`), from the sums read
// back; the grids come back here with the bilinear taps of every
// column and row, the reference's `dehaze::taps`, to the bit.
//
// The sums are added as the reference adds them, from zero, along
// each row of a block and the rows in order, one invocation a block.

struct Params {
    // The picture's size.
    size: vec2<u32>,
    // The sums: the part's grid, its block, and its kind (0 the bloom,
    // 1 the halation, 2 the diffusion).
    grid: vec2<u32>,
    factor: u32,
    kind: u32,
    // The apply: how many parts. The sums: where the part's grid
    // starts in `sums`, every part's sums in one buffer.
    count: u32,
    base: u32,
    // The exposure's gain, the bloom's threshold, the halation's
    // shoulder, and the diffusion's share.
    gain: f32,
    threshold: f32,
    shoulder: f32,
    diffusion: f32,
    // The halation's tint in xyz, its strength in w.
    halation: vec4<f32>,
    // The luminance weights in xyz.
    luma: vec4<f32>,
    // The halation's weights in xyz, its threshold in w.
    weights: vec4<f32>,
    // The light the bloom's skirt lays back in x, the bloom's roll-off
    // in y, the halation's in z.
    glow: vec4<f32>,
    // Each part: its kind, its grid's width, and its channels; then
    // where its grid starts in `grids`, and its columns' and rows'
    // taps in `taps`.
    parts: array<vec4<u32>, 3>,
    offsets: array<vec4<u32>, 3>,
    // A band of the dispatch's rows (pace.rs): its first invocation
    // row.
    band: vec4<u32>,
}

// A full-size coordinate's two grid indices and the weight of the
// second, as the reference's `taps` gives them.
struct Tap {
    i0: u32,
    i1: u32,
    t: f32,
    pad: u32,
}

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var pic: texture_2d_array<f32>;
// The block sums of one part, its channels interleaved on its grid.
@group(0) @binding(2) var<storage, read_write> sums: array<f32>;
// Every part's spread grid, one after another, and their taps.
@group(0) @binding(3) var<storage, read> grids: array<f32>;
@group(0) @binding(4) var<storage, read> taps: array<Tap>;
// The apply's outputs: the viewport's half floats, or full floats.
@group(0) @binding(5) var out_half: texture_storage_2d<rgba16float, write>;
@group(0) @binding(6) var out_full: texture_storage_2d_array<r32float, write>;

// An invocation of a band where it sits in the whole dispatch.
fn banded(gid: vec3<u32>) -> vec3<u32> {
    return vec3<u32>(gid.x, gid.y + p.band.x, gid.z);
}

fn pixel(at: vec2<i32>) -> vec3<f32> {
    return vec3<f32>(
        textureLoad(pic, at, 0, 0).x,
        textureLoad(pic, at, 1, 0).x,
        textureLoad(pic, at, 2, 0).x,
    );
}

fn store_full(at: vec2<i32>, px: vec3<f32>) {
    textureStore(out_full, at, 0, vec4<f32>(px.x, 0.0, 0.0, 0.0));
    textureStore(out_full, at, 1, vec4<f32>(px.y, 0.0, 0.0, 0.0));
    textureStore(out_full, at, 2, vec4<f32>(px.z, 0.0, 0.0, 0.0));
}

// The reference's `KNEE`.
const KNEE: f32 = 0.5;

// The reference's `excess` and `share`.
fn excess(v: f32, t: f32) -> f32 {
    let w = KNEE * t;
    if v <= t - w {
        return 0.0;
    }
    if v >= t + w {
        return v - t;
    }
    let d = v - t + w;
    return d * d / (4.0 * w);
}

fn share(v: f32, t: f32) -> f32 {
    if v > 0.0 {
        return excess(v, t) / v;
    }
    return 0.0;
}

// The reference's `CEILING`, and its bits.
const CEILING: f32 = 1.0e4;
const CEILING_BITS: u32 = 0x461c4000u;

// The reference's `held`, on the bits: WGSL leaves min and max with a
// NaN to the implementation, and lets it assume none, so a NaN, a
// negative, and anything over the ceiling are told apart as integers.
fn held1(v: f32) -> f32 {
    let b = bitcast<u32>(v);
    if b >= 0x80000000u || (b & 0x7fffffffu) > 0x7f800000u {
        return 0.0;
    }
    if b >= CEILING_BITS {
        return CEILING;
    }
    return v;
}

fn held(px: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(held1(px.x), held1(px.y), held1(px.z));
}

// The reference's `Plan::source`.
fn source(kind: u32, px: vec3<f32>) -> vec3<f32> {
    let x = held(px);
    if kind == 0u {
        let y = p.luma.x * x.x + p.luma.y * x.y + p.luma.z * x.z;
        return x * share(y * p.gain, p.threshold);
    }
    if kind == 1u {
        let r = p.weights.x * x.x + p.weights.y * x.y + p.weights.z * x.z;
        return vec3<f32>(r, 0.0, 0.0);
    }
    return x;
}

// The reference's `HALATION_GROUND` and `shoulder`.
const HALATION_GROUND: f32 = 0.03;

// The share kept in x, the ground's in y.
fn shoulder(px: vec3<f32>) -> vec2<f32> {
    let x = held(px);
    let r = (p.weights.x * x.x + p.weights.y * x.y + p.weights.z * x.z) * p.gain / p.shoulder;
    let ground = min((r + HALATION_GROUND) / (0.18 + HALATION_GROUND), 1.0);
    return vec2<f32>(1.0 / (1.0 + r * r), ground);
}

// The reference's `Plan::halation_light`.
fn halation_light(spread: f32, px: vec3<f32>) -> f32 {
    let s = shoulder(px);
    let v = p.halation.w * spread * s.x;
    return s.y * v / (1.0 + v * p.gain / p.glow.z);
}

// The reference's `Plan::bloom_light`.
fn bloom_light(spread: vec3<f32>) -> vec3<f32> {
    let v = spread * p.glow.x;
    let y = max(p.luma.x * v.x + p.luma.y * v.y + p.luma.z * v.z, 0.0);
    return v * (1.0 / (1.0 + y * p.gain / p.glow.y));
}

// ---- The block sums of one part: one invocation a block.

@compute @workgroup_size(16, 16, 1)
fn block_sums(@builtin(global_invocation_id) at: vec3<u32>) {
    let gid = banded(at);
    if gid.x >= p.grid.x || gid.y >= p.grid.y {
        return;
    }
    let x0 = gid.x * p.factor;
    let y0 = gid.y * p.factor;
    let x1 = min(x0 + p.factor, p.size.x);
    let y1 = min(y0 + p.factor, p.size.y);
    var s = vec3<f32>(0.0);
    for (var y = y0; y < y1; y++) {
        for (var x = x0; x < x1; x++) {
            s = s + source(p.kind, pixel(vec2<i32>(i32(x), i32(y))));
        }
    }
    let cell = gid.y * p.grid.x + gid.x;
    if p.kind == 1u {
        sums[p.base + cell] = s.x;
    } else {
        sums[p.base + cell * 3u] = s.x;
        sums[p.base + cell * 3u + 1u] = s.y;
        sums[p.base + cell * 3u + 2u] = s.z;
    }
}

// ---- The apply: a pixel an invocation.

// A grid's channel at a pixel's taps: along the row on the two rows,
// then down between them, in the reference's order.
fn grid_at(base: u32, gw: u32, c: u32, ch: u32, tx: Tap, ty: Tap) -> f32 {
    let a = grids[base + (ty.i0 * gw + tx.i0) * c + ch];
    let b = grids[base + (ty.i0 * gw + tx.i1) * c + ch];
    let cc = grids[base + (ty.i1 * gw + tx.i0) * c + ch];
    let d = grids[base + (ty.i1 * gw + tx.i1) * c + ch];
    let top = a + (b - a) * tx.t;
    let bottom = cc + (d - cc) * tx.t;
    return top + (bottom - top) * ty.t;
}

fn spread_at(at: vec2<u32>) -> vec3<f32> {
    let px = pixel(vec2<i32>(at));
    var add = vec3<f32>(0.0);
    for (var i = 0u; i < p.count; i++) {
        let part = p.parts[i];
        let off = p.offsets[i];
        let tx = taps[off.y + at.x];
        let ty = taps[off.z + at.y];
        let kind = part.x;
        let gw = part.y;
        let c = part.z;
        if kind == 0u {
            let g = vec3<f32>(
                grid_at(off.x, gw, c, 0u, tx, ty),
                grid_at(off.x, gw, c, 1u, tx, ty),
                grid_at(off.x, gw, c, 2u, tx, ty),
            );
            add = add + bloom_light(g);
        } else if kind == 1u {
            let v = halation_light(grid_at(off.x, gw, c, 0u, tx, ty), px);
            add = add + p.halation.xyz * v;
        } else {
            let g = vec3<f32>(
                grid_at(off.x, gw, c, 0u, tx, ty),
                grid_at(off.x, gw, c, 1u, tx, ty),
                grid_at(off.x, gw, c, 2u, tx, ty),
            );
            add = add + p.diffusion * (g - held(px));
        }
    }
    return px + add;
}

// Into the viewport's texture, the alpha zero: no mask to paint.
@compute @workgroup_size(16, 16, 1)
fn apply_half(@builtin(global_invocation_id) at: vec3<u32>) {
    let gid = banded(at);
    if gid.x >= p.size.x || gid.y >= p.size.y {
        return;
    }
    textureStore(out_half, gid.xy, halves_nearest(vec4<f32>(spread_at(gid.xy), 0.0)));
}

// Into full floats for the sharpen or a read back.
@compute @workgroup_size(16, 16, 1)
fn apply_full(@builtin(global_invocation_id) at: vec3<u32>) {
    let gid = banded(at);
    if gid.x >= p.size.x || gid.y >= p.size.y {
        return;
    }
    store_full(vec2<i32>(gid.xy), spread_at(gid.xy));
}
