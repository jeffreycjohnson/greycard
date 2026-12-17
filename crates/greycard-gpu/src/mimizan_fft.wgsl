// One line's transform, for the Mimizan demosaic (mimizan.rs, whose
// `fft_source` writes `N`, the stages, and `transform` before this): a
// workgroup a row or a column of a window, in place. The stages are
// decimation in frequency, so the line comes out in the order `places`
// gives. The way back is the way there with the parts swapped on the
// way in and out.

struct Params {
    // Between a line's elements, and between lines.
    step: u32,
    line: u32,
    // The first line, and how many.
    first: u32,
    count: u32,
    back: u32,
    scale: f32,
    pad: vec2<u32>,
}

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var<storage, read_write> z: array<vec2<f32>>;
// exp(-2πi·k/N), k below N.
@group(0) @binding(2) var<storage, read> turns: array<vec2<f32>>;
// The frequency each place of the line holds after the stages.
@group(0) @binding(3) var<storage, read> places: array<u32>;

@compute @workgroup_size(64)
fn lines(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_index) me: u32,
) {
    if group.x >= p.count {
        return;
    }
    let base = (p.first + group.x) * p.line;
    for (var i = me; i < N; i += 64u) {
        let v = z[base + i * p.step];
        a[i] = select(v, v.yx, p.back != 0u);
    }
    workgroupBarrier();
    transform(me);
    for (var i = me; i < N; i += 64u) {
        let v = a[i] * p.scale;
        z[base + places[i] * p.step] = select(v, v.yx, p.back != 0u);
    }
}
