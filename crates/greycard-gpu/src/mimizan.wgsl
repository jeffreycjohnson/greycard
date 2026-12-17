// Mimizan's carrier separation on the device: what
// greycard_core::develop::mimizan does after its search, in single
// precision. Ported from that file, itself a port of Mimizan by Dragan
// Bojovic, Copyright (C) 2026 Dragan Bojovic, GPL-3.0-or-later
// (<https://github.com/Draganito/mimizan>); the method and every
// constant are his. mimizan.rs says what runs when and what differs
// from the reference. The windows' transforms are mimizan_fft.wgsl, and
// their sets' solve is mimizan_solve.wgsl.

struct Params {
    // The frame, and a window's transform.
    size: vec2<u32>,
    window: vec2<u32>,
    // The window's core: its corner in the frame and its size.
    corner: vec2<u32>,
    core: vec2<u32>,
    // The first row of this dispatch.
    from_row: u32,
    // The Gaussian's radius.
    radius: u32,
    // Evidence: the second window of a pair. Weighing: the first prior.
    flag: u32,
    // log det G per pixel.
    logdet: f32,
    // The share of green photosites.
    g: f32,
    pad0: u32,
    pad1: vec2<u32>,
    // What red, green, and blue are lifted by.
    lift: vec4<f32>,
}

const MARGIN: u32 = 48u;
const BLOCK: u32 = 48u;
// Half of how many pixels' worth of evidence a prior's weight is given.
const HALF_SHARP: f32 = 10.0;
const WEIGHT_GONE: f32 = 42.0;
// The second step: `Refine`'s defaults.
const HOLD: f32 = 0.15;
const FLOOR: f32 = 0.001;

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var plane: texture_2d<f32>;
@group(0) @binding(2) var chroma: texture_2d<f32>;
@group(0) @binding(3) var other: texture_2d<f32>;
@group(0) @binding(4) var picture: texture_2d_array<f32>;
// The tile's 36 colors.
@group(0) @binding(5) var<storage, read> words: array<u32>;
@group(0) @binding(6) var<storage, read> taps: array<f32>;
@group(0) @binding(7) var<storage, read> counts: array<vec4<f32>>;
@group(0) @binding(10) var plane_out: texture_storage_2d<r32float, write>;
@group(0) @binding(11) var chroma_out: texture_storage_2d<rg32float, write>;
@group(0) @binding(12) var picture_out: texture_storage_2d_array<r32float, write>;
@group(0) @binding(13) var best: texture_storage_2d<r32float, read_write>;
@group(0) @binding(14) var sum1: texture_storage_2d<r32float, read_write>;
@group(0) @binding(15) var sum2: texture_storage_2d<r32float, read_write>;
@group(0) @binding(16) var sum_weight: texture_storage_2d<r32float, read_write>;
@group(0) @binding(23) var<storage, read_write> z: array<vec2<f32>>;
@group(0) @binding(25) var<storage, read_write> blocks: array<f32>;

fn color_at(x: u32, y: u32) -> u32 {
    return words[(y % 6u) * 6u + x % 6u];
}

fn one_hot(c: u32) -> vec3<f32> {
    return vec3<f32>(f32(c == 0u), f32(c == 1u), f32(c == 2u));
}

// Reflect-101.
fn reflected(i: i32, n: u32) -> i32 {
    let last = i32(n) - 1;
    if last <= 0 {
        return 0;
    }
    let period = 2 * last;
    var j = i % period;
    if j < 0 {
        j += period;
    }
    return select(j, period - j, j > last);
}

fn mirrored_at(x: i32, y: i32) -> vec2<i32> {
    return vec2<i32>(reflected(x, p.size.x), reflected(y, p.size.y));
}

// ------------------------------------------------------- the slow means

// Each color's photosites alone, summed along the rows.
@compute @workgroup_size(8, 8)
fn slow_rows(@builtin(global_invocation_id) id: vec3<u32>) {
    let at = vec2<u32>(id.x, id.y + p.from_row);
    if any(at >= p.size) {
        return;
    }
    var sum = vec3<f32>(0.0);
    for (var t = 0u; t <= 2u * p.radius; t++) {
        let x = reflected(i32(at.x + t) - i32(p.radius), p.size.x);
        let v = textureLoad(plane, vec2<i32>(x, i32(at.y)), 0).x;
        sum += one_hot(color_at(u32(x), at.y)) * (taps[t] * v);
    }
    textureStore(picture_out, at, 0, vec4<f32>(sum.x));
    textureStore(picture_out, at, 1, vec4<f32>(sum.y));
    textureStore(picture_out, at, 2, vec4<f32>(sum.z));
}

// Along the columns, over the counts: the three means, kept as color,
// and the mosaic less its own color's.
@compute @workgroup_size(8, 8)
fn slow_columns(@builtin(global_invocation_id) id: vec3<u32>) {
    let at = vec2<u32>(id.x, id.y + p.from_row);
    if any(at >= p.size) {
        return;
    }
    var sum = vec3<f32>(0.0);
    for (var t = 0u; t <= 2u * p.radius; t++) {
        let y = reflected(i32(at.y + t) - i32(p.radius), p.size.y);
        let source = vec2<i32>(i32(at.x), y);
        sum += taps[t] * vec3<f32>(
            textureLoad(picture, source, 0, 0).x,
            textureLoad(picture, source, 1, 0).x,
            textureLoad(picture, source, 2, 0).x,
        );
    }
    let mean = sum / counts[(at.y % 6u) * 6u + at.x % 6u].xyz;
    let own = dot(mean, one_hot(color_at(at.x, at.y)));
    textureStore(plane_out, at, vec4<f32>(textureLoad(plane, at, 0).x - own));
    let c1 = mean.y - (mean.x + mean.z) / 2.0;
    let c2 = (mean.x - mean.z) / 2.0;
    textureStore(chroma_out, at, vec4<f32>(c1, c2, 0.0, 0.0));
}

// ---------------------------------------------------------- the windows

// A window of the mosaic, mirrored outside the frame.
@compute @workgroup_size(8, 8)
fn take_window(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= p.window) {
        return;
    }
    let at = vec2<i32>(p.corner + id.xy) - i32(MARGIN);
    let v = textureLoad(plane, mirrored_at(at.x, at.y), 0).x;
    z[id.y * p.window.x + id.x] = vec2<f32>(v, 0.0);
}

// A window's core of color into the frame.
@compute @workgroup_size(8, 8)
fn put_chroma(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= p.core) {
        return;
    }
    let v = z[(id.y + MARGIN) * p.window.x + id.x + MARGIN];
    textureStore(chroma_out, p.corner + id.xy, vec4<f32>(v, 0.0, 0.0));
}

// A window's core of m·G⁻¹m into the frame.
@compute @workgroup_size(8, 8)
fn put_energy(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= p.core) {
        return;
    }
    let at = p.corner + id.xy;
    let v = z[(id.y + MARGIN) * p.window.x + id.x + MARGIN];
    let part = select(v.x, v.y, p.flag != 0u);
    textureStore(plane_out, at, vec4<f32>(part * textureLoad(plane, at, 0).x));
}

// ---------------------------------------------------------- the weights

// The evidence, along the rows.
@compute @workgroup_size(8, 8)
fn level_rows(@builtin(global_invocation_id) id: vec3<u32>) {
    let at = vec2<u32>(id.x, id.y + p.from_row);
    if any(at >= p.size) {
        return;
    }
    var sum = 0.0;
    for (var t = 0u; t <= 2u * p.radius; t++) {
        let x = reflected(i32(at.x + t) - i32(p.radius), p.size.x);
        sum += taps[t] * textureLoad(plane, vec2<i32>(x, i32(at.y)), 0).x;
    }
    textureStore(plane_out, at, vec4<f32>(sum));
}

// Along the columns, and the prior weighed against the best so far.
@compute @workgroup_size(8, 8)
fn weigh(@builtin(global_invocation_id) id: vec3<u32>) {
    let at = vec2<u32>(id.x, id.y + p.from_row);
    if any(at >= p.size) {
        return;
    }
    var level = 0.0;
    for (var t = 0u; t <= 2u * p.radius; t++) {
        let y = reflected(i32(at.y + t) - i32(p.radius), p.size.y);
        level += taps[t] * textureLoad(plane, vec2<i32>(i32(at.x), y), 0).x;
    }
    let score = log(max(level, 1e-30)) + p.logdet;
    let here = textureLoad(chroma, at, 0).xy;
    var sums = vec3<f32>(here, 1.0);
    if p.flag == 0u {
        let held = textureLoad(best, at).x;
        let before = vec3<f32>(
            textureLoad(sum1, at).x,
            textureLoad(sum2, at).x,
            textureLoad(sum_weight, at).x,
        );
        let apart = HALF_SHARP * abs(score - held);
        var small = 0.0;
        if apart <= WEIGHT_GONE {
            small = exp(-apart);
        }
        if score < held {
            sums += before * small;
            textureStore(best, at, vec4<f32>(score));
        } else {
            sums = before + sums * small;
        }
    } else {
        textureStore(best, at, vec4<f32>(score));
    }
    textureStore(sum1, at, vec4<f32>(sums.x));
    textureStore(sum2, at, vec4<f32>(sums.y));
    textureStore(sum_weight, at, vec4<f32>(sums.z));
}

// The bank's color, the slow means put back (`chroma`).
@compute @workgroup_size(8, 8)
fn weighed(@builtin(global_invocation_id) id: vec3<u32>) {
    let at = vec2<u32>(id.x, id.y + p.from_row);
    if any(at >= p.size) {
        return;
    }
    let sums = vec2<f32>(textureLoad(sum1, at).x, textureLoad(sum2, at).x);
    let color = sums / textureLoad(sum_weight, at).x + textureLoad(chroma, at, 0).xy;
    textureStore(chroma_out, at, vec4<f32>(color, 0.0, 0.0));
}

// ------------------------------------------------------ the second step

// L̂ = m − Ĉ1·pg − Ĉ2·pd at a place in the frame.
fn luminance(m: f32, color: vec2<f32>, at: vec2<i32>) -> f32 {
    let c = color_at(u32(at.x), u32(at.y));
    let pg = select(-p.g, 1.0 - p.g, c == 1u);
    let pd = f32(c == 0u) - f32(c == 2u);
    return m - color.x * pg - color.y * pd;
}

fn channels(m: f32, color: vec2<f32>, at: vec2<i32>) -> vec3<f32> {
    let lum = luminance(m, color, at);
    return vec3<f32>(
        lum - p.g * color.x + color.y,
        lum + (1.0 - p.g) * color.x,
        lum - p.g * color.x - color.y,
    );
}

fn first_at(at: vec2<i32>) -> vec3<f32> {
    return channels(textureLoad(plane, at, 0).x, textureLoad(chroma, at, 0).xy, at);
}

// The first step's channels, the pattern blurred out of them.
@compute @workgroup_size(8, 8)
fn blur(@builtin(global_invocation_id) id: vec3<u32>) {
    let at = vec2<u32>(id.x, id.y + p.from_row);
    if any(at >= p.size) {
        return;
    }
    let r = i32(p.radius);
    var sum = vec3<f32>(0.0);
    for (var j = 0; j <= 2 * r; j++) {
        var row = vec3<f32>(0.0);
        for (var i = 0; i <= 2 * r; i++) {
            row += taps[i] * first_at(mirrored_at(i32(at.x) + i - r, i32(at.y) + j - r));
        }
        sum += taps[j] * row;
    }
    textureStore(picture_out, at, 0, vec4<f32>(sum.x));
    textureStore(picture_out, at, 1, vec4<f32>(sum.y));
    textureStore(picture_out, at, 2, vec4<f32>(sum.z));
}

fn blurred_at(at: vec2<i32>) -> vec3<f32> {
    return vec3<f32>(
        textureLoad(picture, at, 0, 0).x,
        textureLoad(picture, at, 1, 0).x,
        textureLoad(picture, at, 2, 0).x,
    );
}

// The photosite laid on the line of its window in RGB. The moments are
// taken about the window's middle, not about zero: in single precision
// a product less a product of means would be lost to rounding where the
// window is flat.
@compute @workgroup_size(8, 8)
fn line(@builtin(global_invocation_id) id: vec3<u32>) {
    let at = vec2<u32>(id.x, id.y + p.from_row);
    if any(at >= p.size) {
        return;
    }
    let r = i32(p.radius);
    let middle = blurred_at(vec2<i32>(at));
    var mean = vec3<f32>(0.0);
    var squares = vec3<f32>(0.0);
    // rg, rb, gb
    var cross_sums = vec3<f32>(0.0);
    for (var j = 0; j <= 2 * r; j++) {
        for (var i = 0; i <= 2 * r; i++) {
            let k = taps[j] * taps[i];
            let v = blurred_at(mirrored_at(i32(at.x) + i - r, i32(at.y) + j - r)) - middle;
            mean += k * v;
            squares += k * v * v;
            cross_sums += k * v.xxy * v.yzz;
        }
    }
    squares -= mean * mean;
    cross_sums -= mean.xxy * mean.yzz;
    let old = textureLoad(chroma, at, 0).xy;
    let trace = squares.x + squares.y + squares.z;
    if trace <= 1e-18 {
        textureStore(chroma_out, at, vec4<f32>(old, 0.0, 0.0));
        return;
    }
    // The covariance over its trace, so nothing below leaves single
    // precision's range.
    let s = squares / trace;
    let o = cross_sums / trace;
    let row0 = vec3<f32>(s.x, o.x, o.y);
    let row1 = vec3<f32>(o.x, s.y, o.z);
    let row2 = vec3<f32>(o.y, o.z, s.z);
    // The largest eigenvector, by twelve rounds of power iteration from
    // the row with the largest diagonal, the later one on a tie.
    var d = row0;
    if s.y >= s.x {
        d = row1;
    }
    if s.z >= max(s.x, s.y) {
        d = row2;
    }
    var lambda = 0.0;
    for (var k = 0; k < 12; k++) {
        let u = d / max(sqrt(dot(d, d)), 1e-15);
        d = vec3<f32>(dot(row0, u), dot(row1, u), dot(row2, u));
        lambda = dot(d, u);
    }
    d = d / max(sqrt(dot(d, d)), 1e-15);
    // How much of the picture lies on the line, how much of its color
    // does, and whether that color is more than noise.
    let on_line = clamp((3.0 * lambda - 1.0) / 2.0, 0.0, 1.0);
    let dc = vec2<f32>(d.y - (d.x + d.z) / 2.0, (d.x - d.z) / 2.0);
    let line_color = lambda * dot(dc, dc);
    let color = s.y + (s.x + s.z + 2.0 * o.y) / 4.0 - (o.x + o.z) + (s.x + s.z - 2.0 * o.y) / 4.0;
    let color_on_line = clamp(line_color / max(color, 1e-15), 0.0, 1.0);
    let in_light = line_color * trace;
    let trust = sqrt(on_line * color_on_line) * in_light / (in_light + FLOOR * FLOOR);
    // Where on the line: the photosite, and the first step where the
    // photosite does not see the line.
    let m = textureLoad(plane, at, 0).x;
    let mu = middle + mean;
    let here = channels(m, old, vec2<i32>(at)) - mu;
    let own = one_hot(color_at(at.x, at.y));
    let dm = dot(d, own);
    let t = (HOLD * dot(d, here) + dm * (m - dot(mu, own))) / (HOLD + dm * dm + 1e-9);
    let q = mu + d * t;
    let moved = vec2<f32>(q.y - (q.x + q.z) / 2.0, (q.x - q.z) / 2.0);
    textureStore(chroma_out, at, vec4<f32>(old + trust * (moved - old), 0.0, 0.0));
}

// The luminance before and after (`chroma`, `other`).
fn both_at(x: i32, y: i32) -> vec2<f32> {
    let at = mirrored_at(x, y);
    let m = textureLoad(plane, at, 0).x;
    return vec2<f32>(
        luminance(m, textureLoad(chroma, at, 0).xy, at),
        luminance(m, textureLoad(other, at, 0).xy, at),
    );
}

// What both have between neighbors, squared.
@compute @workgroup_size(8, 8)
fn rough(@builtin(global_invocation_id) id: vec3<u32>) {
    let at = vec2<u32>(id.x, id.y + p.from_row);
    if any(at >= p.size) {
        return;
    }
    let x = i32(at.x);
    let y = i32(at.y);
    let around = both_at(x - 1, y) + both_at(x + 1, y) + both_at(x, y - 1) + both_at(x, y + 1);
    let v = both_at(x, y) - around / 4.0;
    textureStore(chroma_out, at, vec4<f32>(v * v, 0.0, 0.0));
}

// From the sRGB curve back to light.
fn to_light(v: f32) -> f32 {
    if v <= 0.04045 {
        return v / 12.92;
    }
    return pow((v + 0.055) / 1.055, 2.4);
}

fn to_curve(v: f32) -> f32 {
    if v <= 0.0031308 {
        return 12.92 * v;
    }
    return 1.055 * pow(v, 1.0 / 2.4) - 0.055;
}

@group(0) @binding(8) var roughness: texture_2d<f32>;

// The second step kept where the luminance comes out smoother than it
// went in, and the three channels in light.
@compute @workgroup_size(8, 8)
fn keep(@builtin(global_invocation_id) id: vec3<u32>) {
    let at = vec2<u32>(id.x, id.y + p.from_row);
    if any(at >= p.size) {
        return;
    }
    let r = i32(p.radius);
    var sum = vec2<f32>(0.0);
    for (var j = 0; j <= 2 * r; j++) {
        var row = vec2<f32>(0.0);
        for (var i = 0; i <= 2 * r; i++) {
            let source = mirrored_at(i32(at.x) + i - r, i32(at.y) + j - r);
            row += taps[i] * textureLoad(roughness, source, 0).xy;
        }
        sum += taps[j] * row;
    }
    // Past 1e9 the fourth power leaves the range, and nothing is kept.
    let ratio = min(sum.y / max(sum.x, 1e-30), 1e9);
    let squared = ratio * ratio;
    let kept = 1.0 / (1.0 + squared * squared);
    let old = textureLoad(chroma, at, 0).xy;
    let moved = textureLoad(other, at, 0).xy;
    let v = channels(textureLoad(plane, at, 0).x, old + kept * (moved - old), vec2<i32>(at));
    textureStore(picture_out, at, 0, vec4<f32>(to_light(v.x)));
    textureStore(picture_out, at, 1, vec4<f32>(to_light(v.y)));
    textureStore(picture_out, at, 2, vec4<f32>(to_light(v.z)));
}

// --------------------------------------------------- the means in light

// What a value gains in light where the variance it scatters with in
// light is the light itself.
fn gain(light: f32) -> f32 {
    let y = to_curve(light);
    let below = to_light(y - 0.02);
    let above = to_light(y + 0.02);
    let bend = ((below + above) / 2.0 - light) / (0.02 * 0.02);
    let slope = 0.04 / (above - below);
    return bend * slope * slope * max(light, 0.0);
}

// What a block says of a color, a thread a block and color: its
// photosites' mean, that less the block's mean, the mean gain between
// the photosites, the photosites' variance, and the brightest. Summed
// about the block's first value, which keeps the small difference of
// two means. The photosites' own values are the mosaic's.
@compute @workgroup_size(8, 8)
fn judge(@builtin(global_invocation_id) id: vec3<u32>) {
    let across = p.size.x / BLOCK;
    if id.x >= across * 3u || id.y + p.from_row >= p.size.y / BLOCK {
        return;
    }
    let c = id.x % 3u;
    let by = id.y + p.from_row;
    let corner = vec2<u32>(id.x / 3u, by) * BLOCK;
    let base = textureLoad(picture, corner, c, 0).x;
    var own = 0.0;
    var count = 0.0;
    var all_sum = 0.0;
    var gains = 0.0;
    var squares = 0.0;
    var peak = 0.0;
    for (var y = 0u; y < BLOCK; y++) {
        // A row at a time, so no sum grows far past what it adds.
        var row = vec4<f32>(0.0);
        for (var x = 0u; x < BLOCK; x++) {
            let at = corner + vec2<u32>(x, y);
            let light = textureLoad(picture, at, c, 0).x;
            let v = light - base;
            if color_at(at.x, at.y) == c {
                row += vec4<f32>(v, v * v, 0.0, v);
                peak = max(peak, light);
                count += 1.0;
            } else {
                row += vec4<f32>(0.0, 0.0, gain(light), v);
            }
        }
        own += row.x;
        squares += row.y;
        gains += row.z;
        all_sum += row.w;
    }
    let area = f32(BLOCK * BLOCK);
    let mean = own / count;
    let i = (by * across * 3u + id.x) * 5u;
    blocks[i] = base + mean;
    blocks[i + 1u] = mean - all_sum / area;
    blocks[i + 2u] = gains / area;
    blocks[i + 3u] = squares / count - mean * mean;
    blocks[i + 4u] = peak;
}

@compute @workgroup_size(8, 8)
fn lift(@builtin(global_invocation_id) id: vec3<u32>) {
    let at = vec2<u32>(id.x, id.y + p.from_row);
    if any(at >= p.size) {
        return;
    }
    let v = blurred_at(vec2<i32>(at));
    let gains = vec3<f32>(gain(v.x), gain(v.y), gain(v.z));
    let between = vec3<f32>(1.0) - one_hot(color_at(at.x, at.y));
    let lifted = v + between * p.lift.xyz * gains;
    textureStore(picture_out, at, 0, vec4<f32>(lifted.x));
    textureStore(picture_out, at, 1, vec4<f32>(lifted.y));
    textureStore(picture_out, at, 2, vec4<f32>(lifted.z));
}
