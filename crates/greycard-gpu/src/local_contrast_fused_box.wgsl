// Fused single-pass separable box-mean kernel (`box_mean`) for small radii
// (`radius <= FUSED_TO_RADIUS`).
//
// Template expanded by `local_contrast::fused_box_source(radius)` to unroll
// workgroup loads, horizontal/vertical window sums, and output stores within
// the 16 KiB WebGPU workgroup storage budget, eliminating the intermediate
// scratch plane (cutting Clarity's low-pass from 4 dispatches to 2 and each
// coefficient average in Texture's guided filter from 2 dispatches to 1).

// Mirrors the leading fields of `local_contrast.rs::Params` (checked by unit test).
struct Params {
    size: vec2<u32>,
    radius: u32,
    square: u32,
    // Up to `band` (pace.rs), at its place in the host's struct.
    skip: array<vec4<u32>, 5>,
    skip2: vec2<u32>,
    band: u32,
}

@group(0) @binding(0) var<uniform> p: Params;

// Metal compiles with fast math, which may regroup a chain of
// additions written out in full. Each window sum's additions go
// through `pinned`, which XORs the bits with a zero the compiler
// cannot prove is zero (a picture is never 2^31 pixels wide), so they
// stay in the order of the loop they replace and the result is
// bit-identical to it.
fn pinned(v: f32) -> f32 {
    return bitcast<f32>(bitcast<u32>(v) ^ (p.size.x >> 31u));
}
// `dst` is bound `read_write` even though this pass only writes it: wgpu's
// DX12 backend only emits a UAV barrier after `STORAGE_READ_WRITE`
// (gfx-rs/wgpu#10632); see `local_contrast.wgsl`.
@group(0) @binding(1) var src: texture_2d<f32>;
@group(0) @binding(2) var dst: texture_storage_2d<r32float, read_write>;

// Patch dimensions (`PW`, `PH`), halo-expanded source width (`SW`), source
// cell count (`SRC`), and intermediate row-mean count (`ROWS`).
/*@constants@*/

var<workgroup> w_src: array<f32, SRC>;
var<workgroup> w_rows: array<f32, ROWS>;

fn taken(x: i32, y: i32) -> f32 {
    if x < 0 || y < 0 || x >= i32(p.size.x) || y >= i32(p.size.y) {
        return 0.0;
    }
    return textureLoad(src, vec2<i32>(x, y), 0).r;
}

// Number of in-bounds samples in `[c - RADIUS, c + RADIUS]` within `[0, n)`,
// clamped to at least 1 for unused out-of-bounds columns.
fn inside(c: i32, n: i32) -> f32 {
    return f32(max(min(c + RADIUS, n - 1) - max(c - RADIUS, 0) + 1, 1));
}

fn box_load(c: u32, x0: i32, y0: i32) {
    w_src[c] = taken(x0 - RADIUS + i32(c % SW), y0 - RADIUS + i32(c / SW));
}

fn box_row(q: u32, x0: i32) {
    let x = q % PW;
    let at = (q / PW) * SW + x;
    var sum = pinned(0.0);
/*@row sum@*/
    w_rows[q] = sum / inside(x0 + i32(x), i32(p.size.x));
}

fn box_out(o: u32, x0: i32, y0: i32) {
    let x = x0 + i32(o % PW);
    let y = y0 + i32(o / PW);
    if x >= i32(p.size.x) || y >= i32(p.size.y) {
        return;
    }
    var sum = pinned(0.0);
/*@column sum@*/
    let scale = 1.0 / inside(y, i32(p.size.y));
    textureStore(dst, vec2<i32>(x, y), vec4<f32>(sum * scale, 0.0, 0.0, 0.0));
}

@compute @workgroup_size(256, 1, 1)
fn box_mean(@builtin(workgroup_id) raw: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>) {
    let wid = vec3<u32>(raw.x, raw.y + p.band, raw.z);
    let x0 = i32(wid.x * PW);
    let y0 = i32(wid.y * PH);
    let t = lid.x;
/*@loads@*/
    workgroupBarrier();
/*@rows@*/
    workgroupBarrier();
/*@outs@*/
}
