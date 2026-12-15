// Reduction-factor-specialized dehaze block-sum kernel (`1..=MAX_UNROLLED_FACTOR`).
//
// Template expanded by `dehaze::sums_source(factor)` to unroll the `factor x
// factor` pixel summation loop (e.g., 64 taps at 102 MP where factor = 8)
// without Naga loop-bound guards. Out-of-bounds pixels at image edges return
// 0.0, which is an exact additive identity on a sum initialized to +0.0.
// Larger reduction factors fall back to `dehaze.wgsl`'s dynamic `block_sums`.

// Mirrors the leading fields of `dehaze.rs::Params` (checked by unit test).
struct Params {
    size: vec2<u32>,
    grid: vec2<u32>,
    factor: u32,
    strength: f32,
    min_transmission: f32,
    // A band of the dispatch's rows (pace.rs): its first row of
    // workgroups.
    band: u32,
}

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var pic: texture_2d_array<f32>;
@group(0) @binding(2) var<storage, read_write> sums: array<f32>;

/*@factor@*/

// Metal compiles with fast math, which may regroup a chain of additions
// once it is written out. Each addition goes through `pinned`, which
// XORs the bits with a zero the compiler cannot prove is zero (a
// picture is never 2^31 pixels wide), so the sums keep the dynamic
// loop's row-major order and stay bit-identical to it on every backend.
fn pinned(v: vec3<f32>) -> vec3<f32> {
    return bitcast<vec3<f32>>(bitcast<vec3<u32>>(v) ^ vec3<u32>(p.size.x >> 31u));
}

// Loads RGB at `(x, y)`, returning zero outside image bounds.
fn taken(x: u32, y: u32) -> vec3<f32> {
    if x >= p.size.x || y >= p.size.y {
        return vec3<f32>(0.0);
    }
    let at = vec2<i32>(i32(x), i32(y));
    return vec3<f32>(
        textureLoad(pic, at, 0, 0).x,
        textureLoad(pic, at, 1, 0).x,
        textureLoad(pic, at, 2, 0).x,
    );
}

@compute @workgroup_size(16, 16, 1)
fn block_sums(@builtin(global_invocation_id) at: vec3<u32>) {
    let gid = vec3<u32>(at.x, at.y + 16u * p.band, at.z);
    if gid.x >= p.grid.x || gid.y >= p.grid.y {
        return;
    }
    let x0 = gid.x * FACTOR;
    let y0 = gid.y * FACTOR;
    var s = pinned(vec3<f32>(0.0));
/*@sums@*/
    let i = (gid.y * p.grid.x + gid.x) * 3u;
    sums[i] = s.x;
    sums[i + 1u] = s.y;
    sums[i + 2u] = s.z;
}
