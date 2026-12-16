// Radius-specialized separable box-mean shaders (`box_rows` and `box_cols`).
//
// Template expanded by `local_contrast::box_source(radius)` to unroll both
// workgroup memory loads and the 1D sliding-window summation, avoiding Naga's
// per-iteration loop guards. Out-of-bounds pixels are loaded as 0.0 into
// workgroup memory so the window sum runs without branch/clamp checks; the
// divisor still counts only in-bounds pixels.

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

/*@constants@*/

var<workgroup> line: array<f32, ROW_REACH>;
var<workgroup> column: array<f32, COL_CELLS>;

fn source(x: i32, y: i32) -> f32 {
    var v = textureLoad(src, vec2<i32>(x, y), 0).r;
    if p.square != 0u {
        v = v * v;
    }
    return v;
}

// Loads one sample of the horizontal tile + halo into `line`.
fn load_line(i: u32, x0: i32, y: i32, w: i32) {
    let x = x0 - RADIUS + i32(i);
    var v = 0.0;
    if x >= 0 && x < w {
        v = source(x, y);
    }
    line[i] = v;
}

@compute @workgroup_size(256, 1, 1)
fn box_rows(@builtin(workgroup_id) raw: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>) {
    let wid = vec3<u32>(raw.x, raw.y + p.band, raw.z);
    let w = i32(p.size.x);
    let y = i32(wid.y);
    let x0 = i32(wid.x * ROW_TILE);
    let t = lid.x;
/*@row loads@*/
    workgroupBarrier();
    let x = x0 + i32(t);
    if x >= w {
        return;
    }
    var sum = pinned(0.0);
/*@row sum@*/
    let count = min(x + RADIUS, w - 1) - max(x - RADIUS, 0) + 1;
    textureStore(dst, vec2<i32>(x, y), vec4<f32>(sum / f32(count), 0.0, 0.0, 0.0));
}

// Loads one sample of the vertical tile + halo into `column`.
fn load_column(i: u32, x0: i32, y0: i32, w: i32, h: i32) {
    let x = x0 + i32(i % COL_W);
    let y = y0 - RADIUS + i32(i / COL_W);
    var v = 0.0;
    if x < w && y >= 0 && y < h {
        v = source(x, y);
    }
    column[i] = v;
}

@compute @workgroup_size(COL_W, COL_H, 1)
fn box_cols(@builtin(workgroup_id) raw: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>) {
    let wid = vec3<u32>(raw.x, raw.y + p.band, raw.z);
    let w = i32(p.size.x);
    let h = i32(p.size.y);
    let x0 = i32(wid.x * COL_W);
    let y0 = i32(wid.y * COL_H);
    let t = lid.y * COL_W + lid.x;
/*@column loads@*/
    workgroupBarrier();
    let x = x0 + i32(lid.x);
    let y = y0 + i32(lid.y);
    if x >= w || y >= h {
        return;
    }
    var sum = pinned(0.0);
/*@column sum@*/
    // Multiply by the reciprocal to match the CPU reference's vertical pass.
    let count = min(y + RADIUS, h - 1) - max(y - RADIUS, 0) + 1;
    let scale = 1.0 / f32(count);
    textureStore(dst, vec2<i32>(x, y), vec4<f32>(sum * scale, 0.0, 0.0, 0.0));
}
