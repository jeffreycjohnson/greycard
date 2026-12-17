// The Mimizan demosaic's solve of a set of 36 tied bins (mimizan.rs,
// whose `solve_source` writes `solve` after this): an invocation a set. The
// rows and the blocks are written out, so the unknowns are registers
// and not an array, and the two windows of a pair are solved with one
// read of the factor. The method is Mimizan's by Dragan Bojovic, as
// mimizan.wgsl says. The factor and the carriers' coefficients are
// real: that they can be is from darktable's port of Mimizan, by
// piratenpanda (<https://github.com/darktable-org/darktable/pull/23454>,
// GPL-3.0-or-later), as mimizan.rs says. The code is our own.

struct Params {
    window: vec2<u32>,
    sets: u32,
    pad: u32,
    // The noise of red and blue beyond green's.
    own: vec4<f32>,
    // The twelve carriers' coefficients, four to a vector.
    carriers: array<vec4<f32>, 3>,
}

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var<storage, read> factors: array<f32>;
@group(0) @binding(2) var<storage, read> powers: array<f32>;
// G⁻¹m of the pair, the second's as the imaginary part.
@group(0) @binding(3) var<storage, read_write> e: array<vec2<f32>>;
// Each window's spectrum, and its Ĉ1 + i·Ĉ2.
@group(0) @binding(4) var<storage, read> spectrum0: array<vec2<f32>>;
@group(0) @binding(5) var<storage, read> spectrum1: array<vec2<f32>>;
@group(0) @binding(6) var<storage, read_write> z0: array<vec2<f32>>;
@group(0) @binding(7) var<storage, read_write> z1: array<vec2<f32>>;

// A complex value of each window.
alias Values = vec4<f32>;

const CONJUGATE = vec4<f32>(1.0, -1.0, 1.0, -1.0);

// i·v
fn turn(v: Values) -> Values {
    return vec4<f32>(-v.y, v.x, -v.w, v.z);
}

// A bin of the spectra, of which the rows to the middle are held: past
// it, the conjugate of the bin opposite.
fn spectra_at(u: u32, v: u32) -> Values {
    let w = p.window;
    if 2u * v <= w.y {
        let i = v * w.x + u;
        return vec4<f32>(spectrum0[i], spectrum1[i]);
    }
    let i = (w.y - v) * w.x + (w.x - u) % w.x;
    return vec4<f32>(spectrum0[i], spectrum1[i]) * CONJUGATE;
}

// Where the bin opposite is.
fn opposite(u: u32, v: u32) -> u32 {
    let w = p.window;
    return ((w.y - v) % w.y) * w.x + (w.x - u) % w.x;
}

// Ĉ1 + i·Ĉ2 of each window, and x of the first with i times the second's.
fn put(i: u32, c1: Values, c2: Values, x: Values) {
    let c = c1 + turn(c2);
    z0[i] = c.xy;
    z1[i] = c.zw;
    e[i] = x.xy + turn(x).zw;
}
