//! Mimizan's X-Trans demosaic on the GPU:
//! `greycard_core::develop::mimizan::demosaic_mimizan` with its bank,
//! its slow means, its second step, and its lift in light run on the
//! device, in `mimizan.wgsl`, `mimizan_solve.wgsl`, and
//! `mimizan_fft.wgsl`. The reference is our port of Mimizan by Dragan Bojovic, Copyright (C) 2026 Dragan
//! Bojovic, GPL-3.0-or-later (<https://github.com/Draganito/mimizan>);
//! the method and its constants are his.
//!
//! The search for the prior and the factors of each prior's sets stay
//! the reference's own functions on the CPU, in double: the covariances
//! are too badly conditioned to factor in single, and the reference
//! itself rounds its factors to single before it solves with them. The
//! next prior's are made while the device works on this one's. The
//! search runs while the device takes the slow means and the windows'
//! spectra, which do not depend on it.
//!
//! A set's factor and the carriers' coefficients are real, so the
//! factors take half the room. That they can be is from darktable's
//! port of Mimizan, by piratenpanda
//! (<https://github.com/darktable-org/darktable/pull/23454>,
//! GPL-3.0-or-later), which turns each bin by a phase for it; here the
//! windows start on the tile's symmetry lines and no turn is needed.
//! The code is our own.
//!
//! What differs from the reference is rounding. Its bank is in single
//! as this one is, its weights and second step in double; here they are
//! in single too, and where a difference of near numbers would lose it,
//! the sums are taken about a value nearby (the second step's moments,
//! the blocks of the lift). So the result is held to the reference's
//! within a tolerance, which the tests state. A photosite's own color
//! is its sample, as it is in the reference to the rounding of the
//! curve there and back. The edges outside the separated frame, the
//! decision on the lift, and the clamp are the reference's functions.
//!
//! A window's transform is made for its length: 1056 for every frame of
//! 960 pixels a side and more. A smaller frame's length can have a
//! prime factor past [`LARGEST_PRIME`], and is left to the CPU.
//!
//! The submissions are small (a pair of windows, or a band of a pass
//! over the frame), and fewer than [`IN_FLIGHT`] wait at once, so the
//! window's own frames get their turn and no submission nears a driver's
//! reset. A band is sized from the rate its pass was measured at
//! ([`Speed`]), so that as many as wait at once stay together within
//! [`crate::SUBMIT_BUDGET`].

use std::collections::{HashMap, VecDeque};
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use greycard_core::develop::mimizan::{
    BLOCK, Bank, Lift, MARGIN, SLOW, Taken, gaussian_kernel, srgb_to, windows,
};
use greycard_core::raw::CfaPattern;
use rayon::prelude::*;

use crate::pace::{cap_for, cap_of, rate_of};
use crate::plumbing::{
    PICTURE, PICTURE_OUT, SAMPLED, STORAGE_BUFFER, STORAGE_BUFFER_READ, Uniforms, groups, layout,
    layout_at, picture_texture, picture_view, pipeline, storage_texture, uniform,
};
use crate::transfer::Region;
use crate::{Context, Error, Result};

/// A submission waits while this many are on the device.
const IN_FLIGHT: usize = 4;

/// What a band of a pass over the frame may take: a share of the budget
/// for each that waits with it.
const BAND_BUDGET: Duration =
    Duration::from_millis(crate::SUBMIT_BUDGET.as_millis() as u64 / (IN_FLIGHT as u64 - 1));

/// The most texels a band of a pass over the frame reads, however fast
/// the device.
const BAND_READS: u64 = 1 << 30;

/// The rows of the least band: a workgroup's.
const LEAST_ROWS: u32 = 8;

/// The largest prime factor of a transform's length.
const LARGEST_PRIME: usize = 31;

/// The Gaussians of the weights, of the second step's blur, of its
/// window, and of the luminance's roughness: the reference's
/// `Selection` and `Refine`.
const SIGMA_WEIGHTS: f64 = 6.0;
const SIGMA_BLUR: f64 = 1.0;
const SIGMA_WINDOW: f64 = 2.0;
const SIGMA_ROUGH: f64 = 1.0;

/// The reference's bank.
const PRIORS: usize = 21;

/// The shader's uniform, laid out as WGSL lays it out.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    size: [u32; 2],
    window: [u32; 2],
    corner: [u32; 2],
    core: [u32; 2],
    from_row: u32,
    radius: u32,
    flag: u32,
    logdet: f32,
    g: f32,
    pad: [u32; 3],
    lift: [f32; 4],
}

/// The solve's uniform.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct SolveParams {
    window: [u32; 2],
    sets: u32,
    pad: u32,
    own: [f32; 4],
    carriers: [f32; 12],
}

/// The transform's uniform.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct LineParams {
    step: u32,
    line: u32,
    first: u32,
    count: u32,
    back: u32,
    scale: f32,
    pad: [u32; 2],
}

// ------------------------------------------------------------ the transform

/// The radices of a transform of `n`, or none where a prime factor is
/// past [`LARGEST_PRIME`].
fn radices(n: usize) -> Option<Vec<usize>> {
    let mut out = Vec::new();
    let mut left = n;
    for r in [8, 4, 2].into_iter().chain((3..=LARGEST_PRIME).step_by(2)) {
        while left > 1 && left.is_multiple_of(r) {
            out.push(r);
            left /= r;
        }
    }
    (left == 1).then_some(out)
}

/// The frequency each place of a line holds after the stages.
fn places(radices: &[usize]) -> Vec<u32> {
    let n: usize = radices.iter().product();
    (0..n)
        .map(|place| {
            let (mut left, mut size, mut scale, mut frequency) = (place, n, 1, 0);
            for r in radices {
                size /= r;
                frequency += left / size * scale;
                left %= size;
                scale *= r;
            }
            frequency as u32
        })
        .collect()
}

/// A line of WGSL inside a stage's loop.
fn say(out: &mut String, line: &str) {
    writeln!(out, "        {line}").expect("a string");
}

/// `{y}0` to `{y}3` from the four of `x`, their transform.
fn four([a, b, c, d]: [&str; 4], y: &str, out: &mut String) {
    say(out, &format!("let {y}s = {a} + {c};"));
    say(out, &format!("let {y}d = {a} - {c};"));
    say(out, &format!("let {y}t = {b} + {d};"));
    say(out, &format!("let {y}u = quarter({b} - {d});"));
    say(out, &format!("let {y}0 = {y}s + {y}t;"));
    say(out, &format!("let {y}1 = {y}d + {y}u;"));
    say(out, &format!("let {y}2 = {y}s - {y}t;"));
    say(out, &format!("let {y}3 = {y}d - {y}u;"));
}

/// `y0..` from `x0..`, the transform of `r`, as WGSL.
fn butterfly(r: usize, out: &mut String) {
    match r {
        2 => {
            say(out, "let y0 = x0 + x1;");
            say(out, "let y1 = x0 - x1;");
        }
        4 => four(["x0", "x1", "x2", "x3"], "y", out),
        8 => {
            four(["x0", "x2", "x4", "x6"], "e", out);
            four(["x1", "x3", "x5", "x7"], "o", out);
            let half = format!("{:.9}", std::f64::consts::FRAC_1_SQRT_2);
            say(out, "let r0 = o0;");
            say(
                out,
                &format!("let r1 = {half} * vec2<f32>(o1.x + o1.y, o1.y - o1.x);"),
            );
            say(out, "let r2 = quarter(o2);");
            say(
                out,
                &format!("let r3 = {half} * vec2<f32>(o3.y - o3.x, -o3.x - o3.y);"),
            );
            for q in 0..4 {
                say(out, &format!("let y{q} = e{q} + r{q};"));
                say(out, &format!("let y{} = e{q} - r{q};", q + 4));
            }
        }
        // An odd one by its pairs: the sums take the cosines and the
        // differences the sines.
        _ => {
            let half = r / 2;
            for k in 1..=half {
                say(out, &format!("let s{k} = x{k} + x{};", r - k));
                say(out, &format!("let d{k} = x{k} - x{};", r - k));
            }
            let sum: String = (1..=half).map(|k| format!(" + s{k}")).collect();
            say(out, &format!("let y0 = x0{sum};"));
            for q in 1..=half {
                let turn = |k: usize| std::f64::consts::TAU * ((k * q) % r) as f64 / r as f64;
                let cosines: String = (1..=half)
                    .map(|k| format!(" + ({:.9}) * s{k}", turn(k).cos()))
                    .collect();
                let sines: Vec<String> = (1..=half)
                    .map(|k| format!("({:.9}) * d{k}", turn(k).sin()))
                    .collect();
                say(out, &format!("let c{q} = x0{cosines};"));
                say(out, &format!("let n{q} = quarter({});", sines.join(" + ")));
                say(out, &format!("let y{q} = c{q} + n{q};"));
                say(out, &format!("let y{} = c{q} - n{q};", r - q));
            }
        }
    }
}

/// What stands before the transform's stages.
const TURNS: &str = "\
var<workgroup> a: array<vec2<f32>, N>;

fn turned(v: vec2<f32>, k: u32) -> vec2<f32> {
    let t = turns[k];
    return vec2<f32>(v.x * t.x - v.y * t.y, v.x * t.y + v.y * t.x);
}

// -i·v
fn quarter(v: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(v.y, -v.x);
}

fn transform(me: u32) {
";

/// The transform's shader for lines of the product of `radices`.
fn fft_source(radices: &[usize]) -> String {
    let n: usize = radices.iter().product();
    let mut s = format!("const N: u32 = {n}u;\n{TURNS}");
    let mut size = n;
    for &r in radices {
        let apart = size / r;
        writeln!(s, "    for (var b = me; b < {}u; b += 64u) {{", n / r).expect("a string");
        say(&mut s, &format!("let j = b % {apart}u;"));
        say(&mut s, &format!("let at = b / {apart}u * {size}u + j;"));
        for k in 0..r {
            say(&mut s, &format!("let x{k} = a[at + {}u];", k * apart));
        }
        butterfly(r, &mut s);
        for q in 0..r {
            let to = q * apart;
            let value = if q == 0 || apart == 1 {
                format!("y{q}")
            } else {
                format!("turned(y{q}, {}u * j)", n / size * q)
            };
            say(&mut s, &format!("a[at + {to}u] = {value};"));
        }
        s.push_str("    }\n    workgroupBarrier();\n");
        size = apart;
    }
    s.push_str("}\n\n");
    s + include_str!("mimizan_fft.wgsl")
}

/// The transform of one length.
struct Lines {
    pipeline: wgpu::ComputePipeline,
    turns: wgpu::Buffer,
    places: wgpu::Buffer,
}

impl Lines {
    fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        n: usize,
    ) -> Option<Self> {
        let radices = radices(n)?;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("mimizan transform"),
            source: wgpu::ShaderSource::Wgsl(fft_source(&radices).into()),
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("mimizan transform"),
            bind_group_layouts: &[Some(layout)],
            ..Default::default()
        });
        let turns: Vec<[f32; 2]> = (0..n)
            .map(|k| {
                let (sin, cos) = (-std::f64::consts::TAU * k as f64 / n as f64).sin_cos();
                [cos as f32, sin as f32]
            })
            .collect();
        let places = places(&radices);
        Some(Self {
            pipeline: pipeline(device, &module, &pl, "lines"),
            turns: filled(device, queue, "mimizan turns", &turns),
            places: filled(device, queue, "mimizan places", &places),
        })
    }
}

// ---------------------------------------------------------------- the solve

/// How a bank's sets fall into blocks, which its solve is written for.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Tables {
    /// The bins in the order of the factor's rows.
    order: [usize; 36],
    /// Per row, the first of its block.
    start: [usize; 36],
    /// Entries of a packed factor.
    packed: usize,
    /// Per row, the rows its bin's `C1` (eight) and `C2` (four) are
    /// summed from.
    from: [[usize; 12]; 36],
}

impl Tables {
    /// The tables, and the carriers' coefficients.
    fn new(bank: &Bank) -> Result<(Self, [f32; 12])> {
        let sets = bank.layout(0);
        let carriers = bank.carriers();
        if carriers[0].len() != 8 || carriers[1].len() != 4 {
            return Err(Error::Unsupported(
                "an X-Trans tile with other carriers than Mimizan's".into(),
            ));
        }
        let all: Vec<_> = carriers.iter().flatten().collect();
        let mut row_of = [0; 36];
        for (row, &bin) in sets.order.iter().enumerate() {
            row_of[bin] = row;
        }
        let from = sets.order.map(|bin| {
            let (b, a) = (bin / 6, bin % 6);
            std::array::from_fn(|i| row_of[(b + all[i].1) % 6 * 6 + (a + all[i].0) % 6])
        });
        let tables = Self {
            order: sets.order,
            start: sets.start,
            packed: sets.packed,
            from,
        };
        Ok((tables, std::array::from_fn(|i| all[i].2)))
    }

    /// The rows in parts none of which needs another's unknowns: whole
    /// blocks, those together that a bin's color is summed across.
    fn parts(&self) -> Vec<Vec<usize>> {
        let mut part = self.start;
        loop {
            let before = part;
            for row in 0..36 {
                for other in self.from[row].into_iter().chain([self.start[row]]) {
                    let least = part[row].min(part[other]);
                    (part[row], part[other]) = (least, least);
                }
            }
            if part == before {
                break;
            }
        }
        let mut firsts = part.to_vec();
        firsts.sort();
        firsts.dedup();
        firsts
            .into_iter()
            .map(|first| (0..36).filter(|&row| part[row] == first).collect())
            .collect()
    }
}

/// The solve's shader: the rows and the blocks of `tables` written out.
fn solve_source(tables: &Tables) -> String {
    let mut s = include_str!("mimizan_solve.wgsl").to_string();
    s.push_str(
        "
@compute @workgroup_size(64)
fn solve(@builtin(global_invocation_id) id: vec3<u32>) {
    let me = id.x;
    if me >= p.sets {
        return;
    }
    let q = p.window / 6u;
    let u0 = me % q.x;
    let v0 = me / q.x;
    // A row of sets stands for its mirror as well, unless it is its own.
    let both = v0 != 0u && 2u * v0 != q.y;
",
    );
    let mut line = |text: String| {
        s.push_str("    ");
        s.push_str(&text);
        s.push('\n');
    };
    line(format!("let at = me * {}u;", tables.packed));
    for k in 0..12 {
        line(format!("let a{k} = p.carriers[{}][{}];", k / 4, k % 4));
    }
    // Where each row's entries begin.
    let mut first = [0; 36];
    for t in 1..36 {
        first[t] = first[t - 1] + t - tables.start[t - 1];
    }
    for part in tables.parts() {
        line("{".into());
        // L·z = y, each block by itself.
        for &t in &part {
            let (a, b) = (tables.order[t] % 6, tables.order[t] / 6);
            line(format!(
                "var y{t} = spectra_at(u0 + {a}u * q.x, v0 + {b}u * q.y);"
            ));
            let start = tables.start[t];
            for c in start..t {
                let entry = first[t] + c - start;
                line(format!("y{t} -= factors[at + {entry}u] * y{c};"));
            }
            let pivot = first[t] + t - start;
            line(format!("y{t} /= factors[at + {pivot}u];"));
        }
        // Lᵀ·x = z, from the last unknown up.
        for &t in part.iter().rev() {
            let start = tables.start[t];
            let pivot = first[t] + t - start;
            line(format!("y{t} /= factors[at + {pivot}u];"));
            for c in start..t {
                let entry = first[t] + c - start;
                line(format!("y{c} -= factors[at + {entry}u] * y{t};"));
            }
        }
        for &t in &part {
            let bin = tables.order[t];
            let sum = |of: std::ops::Range<usize>| {
                let terms: Vec<String> = of
                    .map(|k| format!("a{k} * y{}", tables.from[t][k]))
                    .collect();
                terms.join(" + ")
            };
            line("{".into());
            line(format!("let s1 = {};", sum(0..8)));
            line(format!("let s2 = {};", sum(8..12)));
            line(format!("let c1 = s1 * powers[me * 72u + {bin}u];"));
            line(format!(
                "let c2 = s2 * (powers[me * 72u + {}u] + p.own.x) - s1 * p.own.y + y{t} * p.own.z;",
                36 + bin
            ));
            line(format!("let u = u0 + {}u * q.x;", bin % 6));
            line(format!("let v = v0 + {}u * q.y;", bin / 6));
            line(format!("put(v * p.window.x + u, c1, c2, y{t});"));
            line("if both {".into());
            line(format!(
                "put(opposite(u, v), c1 * CONJUGATE, c2 * CONJUGATE, y{t} * CONJUGATE);"
            ));
            line("}".into());
            line("}".into());
        }
        line("}".into());
    }
    s.push_str("}\n");
    s
}

// -------------------------------------------------------------- the kernels

/// A kernel and the bindings it takes.
struct Kernel {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
    /// For a pass over the frame.
    speed: Mutex<Speed>,
}

/// How fast a pass has been seen to run on the device, and from it the
/// size of its bands. The first two bands are timed, the first being
/// slow where the driver still builds the shader, and after them every
/// one until a band is as large as it may get, each at most twice the
/// one before.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Speed {
    /// Seconds a texel read, as last timed.
    rate: Option<f64>,
    /// The most texels a timed band read.
    last: Option<f64>,
    timed: u32,
}

impl Speed {
    /// The rows of the next band of a pass whose rows read `per_row`
    /// texels, `left` of them to go, and whether to time it.
    fn band(&self, per_row: f64, left: u32) -> (u32, bool) {
        let least = per_row * f64::from(LEAST_ROWS);
        let most = (BAND_READS as f64).min(per_row * f64::from(left));
        let cap = cap_of(self.rate, self.last, least, BAND_BUDGET).min(most);
        let rows = (cap / least).floor().max(1.0) as u32 * LEAST_ROWS;
        let may = self
            .rate
            .map_or(most, |r| cap_for(r, BAND_BUDGET).min(most));
        let grown = self.last.is_some_and(|last| 2.0 * last >= may);
        (rows, self.timed < 2 || !grown)
    }

    /// A timed band that read `texels`.
    fn saw(&mut self, took: Duration, texels: f64) {
        self.rate = Some(rate_of(took, texels));
        self.last = Some(self.last.map_or(texels, |l| l.max(texels)));
        self.timed += 1;
    }
}

/// What `mimizan.wgsl` has at a binding.
fn binding_type(binding: u32) -> wgpu::BindingType {
    use wgpu::StorageTextureAccess::{ReadWrite, WriteOnly};
    use wgpu::TextureFormat::{R32Float, Rg32Float};
    match binding {
        0 => uniform(true),
        1..=3 | 8 => SAMPLED,
        4 => PICTURE,
        5..=7 => STORAGE_BUFFER_READ,
        10 => storage_texture(R32Float, WriteOnly),
        11 => storage_texture(Rg32Float, WriteOnly),
        12 => PICTURE_OUT,
        13..=16 => storage_texture(R32Float, ReadWrite),
        23 | 25 => STORAGE_BUFFER,
        _ => unreachable!("no binding {binding}"),
    }
}

/// The op's pipelines, built once per device, and the transforms of the
/// lengths and the solves of the tables met so far.
pub(crate) struct Pipelines {
    slow_rows: Kernel,
    slow_columns: Kernel,
    take_window: Kernel,
    put_chroma: Kernel,
    put_energy: Kernel,
    level_rows: Kernel,
    weigh: Kernel,
    weighed: Kernel,
    blur: Kernel,
    line: Kernel,
    rough: Kernel,
    keep: Kernel,
    judge: Kernel,
    lift: Kernel,
    lines_layout: wgpu::BindGroupLayout,
    lines: Mutex<HashMap<usize, Option<Arc<Lines>>>>,
    solves: Mutex<HashMap<Tables, Arc<Kernel>>>,
}

impl Pipelines {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("mimizan"),
            source: wgpu::ShaderSource::Wgsl(include_str!("mimizan.wgsl").into()),
        });
        let make = |entry: &str, bindings: &[u32]| {
            let types: Vec<_> = bindings.iter().map(|&b| (b, binding_type(b))).collect();
            let layout = layout_at(device, entry, &types);
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(entry),
                bind_group_layouts: &[Some(&layout)],
                ..Default::default()
            });
            Kernel {
                pipeline: pipeline(device, &module, &pl, entry),
                layout,
                speed: Mutex::default(),
            }
        };
        Self {
            slow_rows: make("slow_rows", &[0, 1, 5, 6, 12]),
            slow_columns: make("slow_columns", &[0, 1, 4, 5, 6, 7, 10, 11]),
            take_window: make("take_window", &[0, 1, 23]),
            put_chroma: make("put_chroma", &[0, 11, 23]),
            put_energy: make("put_energy", &[0, 1, 10, 23]),
            level_rows: make("level_rows", &[0, 1, 6, 10]),
            weigh: make("weigh", &[0, 1, 2, 6, 13, 14, 15, 16]),
            weighed: make("weighed", &[0, 2, 11, 14, 15, 16]),
            blur: make("blur", &[0, 1, 2, 5, 6, 12]),
            line: make("line", &[0, 1, 2, 4, 5, 6, 11]),
            rough: make("rough", &[0, 1, 2, 3, 5, 11]),
            keep: make("keep", &[0, 1, 2, 3, 5, 6, 8, 12]),
            judge: make("judge", &[0, 4, 5, 25]),
            lift: make("lift", &[0, 4, 5, 12]),
            lines_layout: layout(
                device,
                "mimizan transform",
                &[
                    uniform(true),
                    STORAGE_BUFFER,
                    STORAGE_BUFFER_READ,
                    STORAGE_BUFFER_READ,
                ],
            ),
            lines: Mutex::default(),
            solves: Mutex::default(),
        }
    }

    /// The solve of `tables`, made the first time it is asked for.
    fn solve(&self, ctx: &Context, tables: &Tables) -> Arc<Kernel> {
        self.solves
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entry(tables.clone())
            .or_insert_with(|| Arc::new(solve_kernel(&ctx.device, tables)))
            .clone()
    }

    /// The transform of `n`, made the first time it is asked for.
    fn lines(&self, ctx: &Context, n: usize) -> Result<Arc<Lines>> {
        self.lines
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entry(n)
            .or_insert_with(|| {
                Lines::new(&ctx.device, &ctx.queue, &self.lines_layout, n).map(Arc::new)
            })
            .clone()
            .ok_or_else(|| {
                Error::Unsupported(format!(
                    "a Mimizan window of {n} pixels, which has a prime factor past {LARGEST_PRIME}"
                ))
            })
    }
}

/// The solve of `tables`.
fn solve_kernel(device: &wgpu::Device, tables: &Tables) -> Kernel {
    let types = [
        (0, uniform(true)),
        (1, STORAGE_BUFFER_READ),
        (2, STORAGE_BUFFER_READ),
        (3, STORAGE_BUFFER),
        (4, STORAGE_BUFFER_READ),
        (5, STORAGE_BUFFER_READ),
        (6, STORAGE_BUFFER),
        (7, STORAGE_BUFFER),
    ];
    let layout = layout_at(device, "mimizan solve", &types);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("mimizan solve"),
        source: wgpu::ShaderSource::Wgsl(solve_source(tables).into()),
    });
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("mimizan solve"),
        bind_group_layouts: &[Some(&layout)],
        ..Default::default()
    });
    Kernel {
        pipeline: pipeline(device, &module, &pl, "solve"),
        layout,
        speed: Mutex::default(),
    }
}

/// A storage buffer holding `data`.
fn filled<T: bytemuck::Pod>(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    data: &[T],
) -> wgpu::Buffer {
    let buffer = storage(device, label, size_of_val(data) as u64);
    queue.write_buffer(&buffer, 0, bytemuck::cast_slice(data));
    buffer
}

fn storage(device: &wgpu::Device, label: &str, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_DST
            | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    })
}

/// The tile's 36 colors.
fn tile_words(taken: &Taken) -> Vec<u32> {
    (0..36).map(|i| taken.color(i % 6, i / 6) as u32).collect()
}

/// One prior's factors as the CPU made them.
struct Factors {
    factors: Vec<f32>,
    powers: Vec<[[f32; 36]; 2]>,
    logdet: f64,
}

/// A window: its core's corner in the frame, and its size.
#[derive(Clone, Copy)]
struct Window {
    corner: [u32; 2],
    core: [u32; 2],
}

/// The frame's windows, in the reference's order.
fn window_list((w, h): (usize, usize)) -> Vec<Window> {
    let (sx, sy, ..) = windows(w, h);
    (0..h)
        .step_by(sy)
        .flat_map(|y| (0..w).step_by(sx).map(move |x| (x, y)))
        .map(|(x, y)| Window {
            corner: [x as u32, y as u32],
            core: [sx.min(w - x) as u32, sy.min(h - y) as u32],
        })
        .collect()
}

/// The most uniform slots a run takes: a window's own, one a prior for
/// the solves, and the bands of every pass over the frame, were each the
/// least.
fn slots(windows: usize, h: u32) -> u64 {
    let bands = u64::from(h.div_ceil(LEAST_ROWS));
    // Two passes a prior; the slow means' two, the weights' end, the
    // second step's four, the lift.
    let passes = 2 * PRIORS as u64 + 8;
    let blocks = u64::from(h.div_ceil(8 * BLOCK as u32));
    (windows + PRIORS) as u64 + passes * bands + blocks
}

/// A run's way to the device: its uniforms, and what it has submitted
/// and not waited for.
struct Run<'a> {
    ctx: &'a Context,
    /// What every pass's uniform has.
    base: Params,
    uniforms: Uniforms,
    flying: VecDeque<wgpu::SubmissionIndex>,
    /// Asked between the run's parts whether to stop for newer work.
    give_way: &'a dyn Fn() -> bool,
}

impl Run<'_> {
    fn bind(&self, kernel: &Kernel, entries: &[(u32, wgpu::BindingResource)]) -> wgpu::BindGroup {
        let mut all = vec![wgpu::BindGroupEntry {
            binding: 0,
            resource: self.uniforms.binding(),
        }];
        all.extend(
            entries
                .iter()
                .map(|(binding, resource)| wgpu::BindGroupEntry {
                    binding: *binding,
                    resource: resource.clone(),
                }),
        );
        self.ctx
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("mimizan"),
                layout: &kernel.layout,
                entries: &all,
            })
    }

    fn push(&self, params: &Params) -> u32 {
        self.uniforms.push(&self.ctx.queue, params)
    }

    /// Submits, then waits until fewer than [`IN_FLIGHT`] are waiting.
    fn submit(&mut self, encoder: wgpu::CommandEncoder) -> Result<()> {
        self.flying
            .push_back(self.ctx.queue.submit(Some(encoder.finish())));
        while self.flying.len() >= IN_FLIGHT {
            if let Some(first) = self.flying.pop_front() {
                self.ctx.wait_for(first)?;
            }
        }
        Ok(())
    }

    /// Waits for everything submitted.
    fn drain(&mut self) -> Result<()> {
        self.flying.clear();
        self.ctx.wait()
    }

    /// [`Error::GaveWay`] where `give_way` says so: what was submitted
    /// is waited for first, so what the run made is the driver's again
    /// once the caller drops it, and the next run finds the room.
    fn ask(&mut self) -> Result<()> {
        if (self.give_way)() {
            self.drain()?;
            return Err(Error::GaveWay);
        }
        Ok(())
    }

    /// A pass over the frame, a band of rows a submission, sized by the
    /// kernel's [`Speed`]. `reads` is what a pixel reads.
    fn frame(
        &mut self,
        kernel: &Kernel,
        bind: &wgpu::BindGroup,
        params: Params,
        reads: u64,
    ) -> Result<()> {
        let [w, h] = self.base.size;
        let per_row = f64::from(w) * reads as f64;
        let speed = || {
            kernel
                .speed
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
        };
        let mut from = 0;
        while from < h {
            let (band, timed) = speed().band(per_row, h - from);
            let band = band.min(h - from);
            let slot = self.push(&Params {
                from_row: from,
                ..params
            });
            let mut encoder = self.ctx.encoder("mimizan");
            let mut pass = encoder.begin_compute_pass(&Default::default());
            let size = (groups(w, 8), groups(band, 8));
            dispatch(&mut pass, kernel, bind, slot, size);
            drop(pass);
            if timed {
                // Alone on the device, so the time is its own.
                self.drain()?;
                let started = Instant::now();
                self.submit(encoder)?;
                self.drain()?;
                speed().saw(started.elapsed(), per_row * f64::from(band));
            } else {
                self.submit(encoder)?;
            }
            from += band;
        }
        Ok(())
    }
}

fn dispatch(
    pass: &mut wgpu::ComputePass,
    kernel: &Kernel,
    bind: &wgpu::BindGroup,
    slot: u32,
    (x, y): (u32, u32),
) {
    pass.set_pipeline(&kernel.pipeline);
    pass.set_bind_group(0, bind, &[slot]);
    pass.dispatch_workgroups(x, y, 1);
}

/// A way of the windows' transform: its two uniform slots, along the
/// rows and along the columns, and the lines each takes.
type Way = [(u32, u32); 2];

/// The windows' transforms over a window's buffer.
struct Transform {
    along: [Arc<Lines>; 2],
    uniforms: Uniforms,
    there: Way,
    back: Way,
}

impl Transform {
    /// For windows of `tw × th`, of which the way back keeps `kept`
    /// columns past the margin.
    fn new(ctx: &Context, p: &Pipelines, (tw, th): (usize, usize), kept: u32) -> Result<Self> {
        let along = [p.lines(ctx, tw)?, p.lines(ctx, th)?];
        let uniforms = Uniforms::new(&ctx.device, "mimizan transform params", 4);
        let (w, h) = (tw as u32, th as u32);
        let push = |params: LineParams| (uniforms.push(&ctx.queue, &params), params.count);
        let rows = LineParams {
            step: 1,
            line: w,
            count: h,
            scale: 1.0,
            ..Default::default()
        };
        let columns = LineParams {
            step: w,
            line: 1,
            count: w,
            scale: 1.0,
            ..Default::default()
        };
        let there = [push(rows), push(columns)];
        let back = [
            push(LineParams {
                back: 1,
                scale: 1.0 / tw as f32,
                ..rows
            }),
            push(LineParams {
                back: 1,
                scale: 1.0 / th as f32,
                first: MARGIN as u32,
                count: kept,
                ..columns
            }),
        ];
        Ok(Self {
            along,
            uniforms,
            there,
            back,
        })
    }

    fn bind(&self, ctx: &Context, p: &Pipelines, buffer: &wgpu::Buffer) -> [wgpu::BindGroup; 2] {
        [0, 1].map(|axis| {
            let resources = [
                self.uniforms.binding(),
                buffer.as_entire_binding(),
                self.along[axis].turns.as_entire_binding(),
                self.along[axis].places.as_entire_binding(),
            ];
            let entries: Vec<_> = resources
                .into_iter()
                .enumerate()
                .map(|(i, resource)| wgpu::BindGroupEntry {
                    binding: i as u32,
                    resource,
                })
                .collect();
            ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("mimizan transform"),
                layout: &p.lines_layout,
                entries: &entries,
            })
        })
    }

    fn run(&self, pass: &mut wgpu::ComputePass, binds: &[wgpu::BindGroup; 2], way: Way) {
        for ((lines, bind), (slot, count)) in self.along.iter().zip(binds).zip(way) {
            pass.set_pipeline(&lines.pipeline);
            pass.set_bind_group(0, bind, &[slot]);
            pass.dispatch_workgroups(count, 1, 1);
        }
    }
}

/// A Gaussian as the passes take it: its taps and its radius.
struct Gaussian {
    taps: wgpu::Buffer,
    radius: u32,
}

impl Gaussian {
    fn new(ctx: &Context, sigma: f64) -> Self {
        let taps: Vec<f32> = gaussian_kernel(sigma).iter().map(|&v| v as f32).collect();
        Self {
            radius: (taps.len() / 2) as u32,
            taps: filled(&ctx.device, &ctx.queue, "mimizan taps", &taps),
        }
    }

    fn taps(&self) -> u64 {
        u64::from(2 * self.radius + 1)
    }
}

/// One of the frame's planes, of one value a pixel or of two.
fn plane(
    ctx: &Context,
    label: &str,
    [width, height]: [u32; 2],
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    ctx.device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | usage,
        view_formats: &[],
    })
}

/// A plane a kernel writes, as the next one reads it.
fn written(ctx: &Context, label: &str, size: [u32; 2], values: u32) -> wgpu::TextureView {
    let format = match values {
        1 => wgpu::TextureFormat::R32Float,
        _ => wgpu::TextureFormat::Rg32Float,
    };
    plane(
        ctx,
        label,
        size,
        format,
        wgpu::TextureUsages::STORAGE_BINDING,
    )
    .create_view(&Default::default())
}

/// What the stages share: the mosaic under the curve, and the tile.
struct Mosaic {
    curved: wgpu::TextureView,
    tile: wgpu::Buffer,
}

impl Context {
    /// [`greycard_core::develop::mimizan::demosaic_mimizan`] on the
    /// GPU: the same contract and, within a tolerance, the same result.
    /// A pattern that is not X-Trans, a small frame whose windows' length
    /// the transform does not take, or a picture larger than the device
    /// takes, is [`Error::Unsupported`], as is one at least as large as
    /// one it lately had no room for
    /// ([`Context::mimizan_short_of_memory`]); a device error is
    /// [`Error::Gpu`].
    pub fn demosaic_mimizan(
        &self,
        samples: &[f32],
        width: usize,
        height: usize,
        pattern: &CfaPattern,
        gains: Option<[f32; 3]>,
    ) -> Result<Vec<f32>> {
        self.demosaic_mimizan_until(samples, width, height, pattern, gains, &|| false)
    }

    /// [`Context::demosaic_mimizan`] asking `give_way` where the
    /// reference's `demosaic_mimizan_until` asks: after the search,
    /// before each prior of the bank, and before and after the second
    /// step. A yes waits for what was submitted, lets go of what was
    /// made, and is [`Error::GaveWay`].
    pub fn demosaic_mimizan_until(
        &self,
        samples: &[f32],
        width: usize,
        height: usize,
        pattern: &CfaPattern,
        gains: Option<[f32; 3]>,
        give_way: &dyn Fn() -> bool,
    ) -> Result<Vec<f32>> {
        let taken = Taken::new(samples, width, height, pattern, gains)
            .map_err(|e| Error::Unsupported(e.to_string()))?;
        let mut out = match taken.frame() {
            // All edges: the reference's.
            None => taken.edges(),
            Some(frame) => {
                self.fits(width, height)?;
                self.memory.mimizan_room(width, height)?;
                self.scoped("demosaicing with Mimizan", || {
                    self.mimizan_unscoped(&taken, frame, width, give_way)
                })?
            }
        };
        taken.clamp(&mut out);
        Ok(out)
    }

    fn mimizan_unscoped(
        &self,
        taken: &Taken,
        (fx, fy, fw, fh): (usize, usize, usize, usize),
        width: usize,
        give_way: &dyn Fn() -> bool,
    ) -> Result<Vec<f32>> {
        let p = self.mimizan_pipelines()?;
        let size = [fw as u32, fh as u32];
        let (_, _, tw, th) = windows(fw, fh);
        let each = window_list((fw, fh));
        let greens = (0..36).filter(|i| taken.color(i % 6, i / 6) == 1).count();
        let mut run = Run {
            ctx: self,
            base: Params {
                size,
                window: [tw as u32, th as u32],
                g: greens as f32 / 36.0,
                ..Default::default()
            },
            uniforms: Uniforms::new(&self.device, "mimizan params", slots(each.len(), size[1])),
            flying: VecDeque::new(),
            give_way,
        };

        let curved = plane(
            self,
            "mimizan mosaic",
            size,
            wgpu::TextureFormat::R32Float,
            wgpu::TextureUsages::COPY_DST,
        );
        self.write_region(
            &curved,
            Region::rows(size[0], 0, size[1], 1, 4),
            &taken.samples()[fy * width..(fy + fh) * width],
            width,
            |row, out| {
                let out: &mut [f32] = bytemuck::cast_slice_mut(out);
                for (o, v) in out.iter_mut().zip(&row[fx..]) {
                    *o = srgb_to(f64::from(*v)) as f32;
                }
            },
        )?;
        self.count_demosaic_traffic(false, (fw * fh * 4) as u64);
        let mosaic = Mosaic {
            curved: curved.create_view(&Default::default()),
            tile: filled(
                &self.device,
                &self.queue,
                "mimizan tile",
                &tile_words(taken),
            ),
        };

        let (chroma, lifts) = self.mimizan_bank(p, &mut run, taken, &mosaic, &each)?;
        // The bank's planes are let go of: waited for, so the device has
        // their room before the second step makes its own.
        run.drain()?;
        run.ask()?;

        let picture = |label: &str| {
            picture_texture(
                &self.device,
                label,
                size.into(),
                wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::STORAGE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
            )
        };
        let (blurred, light) = (picture("mimizan blurred"), picture("mimizan light"));
        let views = [&blurred, &light].map(picture_view);
        self.mimizan_second_step(p, &mut run, &mosaic, &chroma, &views)?;
        run.ask()?;
        // The edges, while the device works.
        let mut out = taken.edges();
        let lifted = lifts && self.mimizan_lift(p, &mut run, taken, &mosaic, &views)?;
        self.read_region(
            if lifted { &blurred } else { &light },
            Region::rows(size[0], 0, size[1], 3, 4),
            &mut out[fy * width * 3..(fy + fh) * width * 3],
            width * 3,
            |row, planes| {
                let [r, g, b] = [0, 1, 2].map(|l| -> &[f32] { bytemuck::cast_slice(planes[l]) });
                let (row, _) = row[fx * 3..].as_chunks_mut::<3>();
                for (((o, r), g), b) in row.iter_mut().zip(r).zip(g).zip(b) {
                    *o = [*r, *g, *b];
                }
            },
        )?;
        self.count_demosaic_traffic(true, (fw * fh * 12) as u64);
        // A photosite's own color is its sample.
        out.par_chunks_mut(width * 3)
            .zip(taken.samples().par_chunks(width))
            .skip(fy)
            .take(fh)
            .enumerate()
            .for_each(|(y, (row, samples))| {
                for x in 0..fw {
                    row[(fx + x) * 3 + taken.color(x, y)] = samples[fx + x];
                }
            });
        Ok(out)
    }

    /// What is slow in the picture, held out: the slow means as color,
    /// and the mosaic less its own color's.
    fn mimizan_slow(
        &self,
        p: &Pipelines,
        run: &mut Run,
        taken: &Taken,
        mosaic: &Mosaic,
    ) -> Result<[wgpu::TextureView; 2]> {
        use wgpu::BindingResource::TextureView as Tex;
        let size = run.base.size;
        let gaussian = Gaussian::new(self, SLOW);
        let [r, g, b] = taken.slow_counts();
        let counts: Vec<[f32; 4]> = (0..36)
            .map(|i| {
                let at = |c: &[[f64; 6]; 6]| c[i / 6][i % 6] as f32;
                [at(&r), at(&g), at(&b), 1.0]
            })
            .collect();
        let counts = filled(&self.device, &self.queue, "mimizan counts", &counts);
        let between = picture_view(&picture_texture(
            &self.device,
            "mimizan slow rows",
            size.into(),
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
        ));
        let params = Params {
            radius: gaussian.radius,
            ..run.base
        };
        let bind = run.bind(
            &p.slow_rows,
            &[
                (1, Tex(&mosaic.curved)),
                (5, mosaic.tile.as_entire_binding()),
                (6, gaussian.taps.as_entire_binding()),
                (12, Tex(&between)),
            ],
        );
        run.frame(&p.slow_rows, &bind, params, gaussian.taps())?;
        let held = written(self, "mimizan slow color", size, 2);
        let rest = written(self, "mimizan rest", size, 1);
        let bind = run.bind(
            &p.slow_columns,
            &[
                (1, Tex(&mosaic.curved)),
                (4, Tex(&between)),
                (5, mosaic.tile.as_entire_binding()),
                (6, gaussian.taps.as_entire_binding()),
                (7, counts.as_entire_binding()),
                (10, Tex(&rest)),
                (11, Tex(&held)),
            ],
        );
        run.frame(&p.slow_columns, &bind, params, 3 * gaussian.taps())?;
        Ok([held, rest])
    }

    /// The bank: every prior's estimate, weighed per pixel against the
    /// others, with the slow means put back; and whether the colors'
    /// noise was found different, so the means are lifted in light.
    fn mimizan_bank(
        &self,
        p: &Pipelines,
        run: &mut Run,
        taken: &Taken,
        mosaic: &Mosaic,
        each: &[Window],
    ) -> Result<(wgpu::TextureView, bool)> {
        use wgpu::BindingResource::TextureView as Tex;
        let device = &self.device;
        let base = run.base;
        let [held, rest] = self.mimizan_slow(p, run, taken, mosaic)?;

        // Every window's spectrum, its rows to the middle.
        let [tw, th] = base.window.map(|n| n as usize);
        let kept = each.iter().map(|o| o.core[0]).max().unwrap_or(0);
        let transform = Transform::new(self, p, (tw, th), kept)?;
        let full = (tw * th * 8) as u64;
        let half = (tw * (th / 2 + 1) * 8) as u64;
        // A pair's windows, and the evidence of both.
        let [z, second] = [0; 2].map(|_| storage(device, "mimizan window", full));
        let e = storage(device, "mimizan evidence window", full);
        let z_lines = [&z, &second].map(|b| transform.bind(self, p, b));
        let e_lines = transform.bind(self, p, &e);
        // A window's uniform; the flag says which of its pair it is.
        let window_slots: Vec<u32> = each
            .iter()
            .enumerate()
            .map(|(i, o)| {
                run.push(&Params {
                    corner: o.corner,
                    core: o.core,
                    flag: (i % 2) as u32,
                    ..base
                })
            })
            .collect();
        let take = run.bind(
            &p.take_window,
            &[(1, Tex(&rest)), (23, z.as_entire_binding())],
        );
        let mut spectra = Vec::with_capacity(each.len());
        for &slot in &window_slots {
            let spectrum = storage(device, "mimizan spectrum", half);
            let mut encoder = self.encoder("mimizan spectrum");
            let mut pass = encoder.begin_compute_pass(&Default::default());
            let size = (groups(tw as u32, 8), groups(th as u32, 8));
            dispatch(&mut pass, &p.take_window, &take, slot, size);
            transform.run(&mut pass, &z_lines[0], transform.there);
            drop(pass);
            encoder.copy_buffer_to_buffer(&z, 0, &spectrum, 0, half);
            run.submit(encoder)?;
            spectra.push(spectrum);
        }

        // The search, on the CPU while the device does the above.
        let bank = taken
            .search()
            .filter(|bank| bank.len() == PRIORS)
            .ok_or_else(|| Error::Unsupported("another bank than Mimizan's".into()))?;
        run.ask()?;
        let sets = bank.sets();
        // The colors' noise is one for the bank, and so is the way its
        // sets fall into blocks.
        let (tables, carriers) = Tables::new(&bank)?;
        let packed = tables.packed;
        let factor_bytes = (sets * packed * size_of::<f32>()) as u64;
        let limits = device.limits();
        let most = limits
            .max_storage_buffer_binding_size
            .min(limits.max_buffer_size);
        if factor_bytes > most {
            return Err(Error::Unsupported(format!(
                "Mimizan's factors take {} MB and this device binds up to {} MB",
                factor_bytes >> 20,
                most >> 20
            )));
        }
        let factors = storage(device, "mimizan factors", factor_bytes);
        let powers = storage(device, "mimizan powers", (sets * 72 * 4) as u64);
        // The windows are solved in pairs. A last one alone is its own
        // pair: each half of the solve is the window's, and a shader for
        // one would take DX12 half a second more to build.
        let solve = p.solve(self, &tables);
        let solve_binds: Vec<wgpu::BindGroup> = spectra
            .chunks(2)
            .map(|pair| {
                run.bind(
                    &solve,
                    &[
                        (1, factors.as_entire_binding()),
                        (2, powers.as_entire_binding()),
                        (3, e.as_entire_binding()),
                        (4, pair[0].as_entire_binding()),
                        (5, pair[pair.len() - 1].as_entire_binding()),
                        (6, z.as_entire_binding()),
                        (7, second.as_entire_binding()),
                    ],
                )
            })
            .collect();
        // One prior's color, its m·G⁻¹m, and that along the rows.
        let color = written(self, "mimizan prior's color", base.size, 2);
        let evidence = written(self, "mimizan evidence", base.size, 1);
        let level = written(self, "mimizan evidence's rows", base.size, 1);
        // The best score so far, and the sums of C1, C2, and the weights
        // against it.
        let [best, sum1, sum2, weight] =
            [0; 4].map(|_| written(self, "mimizan weights", base.size, 1));
        let gaussian = Gaussian::new(self, SIGMA_WEIGHTS);
        let put_chroma = [&z, &second].map(|z| {
            run.bind(
                &p.put_chroma,
                &[(11, Tex(&color)), (23, z.as_entire_binding())],
            )
        });
        let put_energy = run.bind(
            &p.put_energy,
            &[
                (1, Tex(&rest)),
                (10, Tex(&evidence)),
                (23, e.as_entire_binding()),
            ],
        );
        let level_rows = run.bind(
            &p.level_rows,
            &[
                (1, Tex(&evidence)),
                (6, gaussian.taps.as_entire_binding()),
                (10, Tex(&level)),
            ],
        );
        let weigh = run.bind(
            &p.weigh,
            &[
                (1, Tex(&level)),
                (2, Tex(&color)),
                (6, gaussian.taps.as_entire_binding()),
                (13, Tex(&best)),
                (14, Tex(&sum1)),
                (15, Tex(&sum2)),
                (16, Tex(&weight)),
            ],
        );
        // A prior's factors are made while the device works on the last
        // one's, in the pool and not a thread of our own: a scope's wait
        // runs its own work where the caller is one of the pool's, so
        // none waits on a pool it fills.
        let make = |k: usize, f: &mut Factors| {
            f.logdet = bank.factor(k, &mut f.factors, &mut f.powers);
        };
        let [mut now, mut next] = [0; 2].map(|_| Factors {
            factors: vec![0.0; sets * packed],
            powers: vec![[[0.0; 36]; 2]; sets],
            logdet: 0.0,
        });
        make(0, &mut now);
        for k in 0..bank.len() {
            // Outside the scope, so no factors are being made.
            run.ask()?;
            rayon::in_place_scope(|scope| -> Result<()> {
                if k + 1 < bank.len() {
                    scope.spawn(|_| make(k + 1, &mut next));
                }
                self.queue
                    .write_buffer(&factors, 0, bytemuck::cast_slice(&now.factors));
                self.queue
                    .write_buffer(&powers, 0, bytemuck::cast_slice(&now.powers));
                let logdet = now.logdet as f32;
                let [a, b, c] = bank.layout(k).own;
                let slot = run.uniforms.push(
                    &self.queue,
                    &SolveParams {
                        window: base.window,
                        sets: sets as u32,
                        own: [a, b, c, 0.0],
                        carriers,
                        ..Default::default()
                    },
                );
                for (pair, (bind, slots)) in each
                    .chunks(2)
                    .zip(solve_binds.iter().zip(window_slots.chunks(2)))
                {
                    let over = |o: &Window| (groups(o.core[0], 8), groups(o.core[1], 8));
                    let mut encoder = self.encoder("mimizan windows");
                    let mut pass = encoder.begin_compute_pass(&Default::default());
                    let size = (groups(sets as u32, 64), 1);
                    dispatch(&mut pass, &solve, bind, slot, size);
                    for (j, o) in pair.iter().enumerate() {
                        transform.run(&mut pass, &z_lines[j], transform.back);
                        dispatch(&mut pass, &p.put_chroma, &put_chroma[j], slots[j], over(o));
                    }
                    transform.run(&mut pass, &e_lines, transform.back);
                    for (o, &slot) in pair.iter().zip(slots) {
                        dispatch(&mut pass, &p.put_energy, &put_energy, slot, over(o));
                    }
                    drop(pass);
                    run.submit(encoder)?;
                }
                let params = Params {
                    radius: gaussian.radius,
                    logdet,
                    flag: u32::from(k == 0),
                    ..base
                };
                run.frame(&p.level_rows, &level_rows, params, gaussian.taps())?;
                run.frame(&p.weigh, &weigh, params, gaussian.taps())
            })?;
            std::mem::swap(&mut now, &mut next);
        }
        let chroma = written(self, "mimizan color", base.size, 2);
        let bind = run.bind(
            &p.weighed,
            &[
                (2, Tex(&held)),
                (11, Tex(&chroma)),
                (14, Tex(&sum1)),
                (15, Tex(&sum2)),
                (16, Tex(&weight)),
            ],
        );
        run.frame(&p.weighed, &bind, base, 4)?;
        Ok((chroma, bank.lifts()))
    }

    /// The second step on the bank's color, kept where it leaves the
    /// luminance smoother, and the channels back in light into the
    /// second of `pictures`.
    fn mimizan_second_step(
        &self,
        p: &Pipelines,
        run: &mut Run,
        mosaic: &Mosaic,
        chroma: &wgpu::TextureView,
        [blurred, light]: &[wgpu::TextureView; 2],
    ) -> Result<()> {
        use wgpu::BindingResource::TextureView as Tex;
        let base = run.base;
        let tile = &mosaic.tile;
        let sigma = |s: f64| {
            let gaussian = Gaussian::new(self, s);
            let params = Params {
                radius: gaussian.radius,
                ..base
            };
            let reads = gaussian.taps().pow(2);
            (gaussian.taps, params, reads)
        };
        let (taps, params, reads) = sigma(SIGMA_BLUR);
        let bind = run.bind(
            &p.blur,
            &[
                (1, Tex(&mosaic.curved)),
                (2, Tex(chroma)),
                (5, tile.as_entire_binding()),
                (6, taps.as_entire_binding()),
                (12, Tex(blurred)),
            ],
        );
        run.frame(&p.blur, &bind, params, 2 * reads)?;
        let next = written(self, "mimizan second color", base.size, 2);
        let (taps, params, reads) = sigma(SIGMA_WINDOW);
        let bind = run.bind(
            &p.line,
            &[
                (1, Tex(&mosaic.curved)),
                (2, Tex(chroma)),
                (4, Tex(blurred)),
                (5, tile.as_entire_binding()),
                (6, taps.as_entire_binding()),
                (11, Tex(&next)),
            ],
        );
        run.frame(&p.line, &bind, params, 3 * reads)?;
        let rough = written(self, "mimizan roughness", base.size, 2);
        let bind = run.bind(
            &p.rough,
            &[
                (1, Tex(&mosaic.curved)),
                (2, Tex(chroma)),
                (3, Tex(&next)),
                (5, tile.as_entire_binding()),
                (11, Tex(&rough)),
            ],
        );
        run.frame(&p.rough, &bind, base, 15)?;
        let (taps, params, reads) = sigma(SIGMA_ROUGH);
        let bind = run.bind(
            &p.keep,
            &[
                (1, Tex(&mosaic.curved)),
                (2, Tex(chroma)),
                (3, Tex(&next)),
                (5, tile.as_entire_binding()),
                (6, taps.as_entire_binding()),
                (8, Tex(&rough)),
                (12, Tex(light)),
            ],
        );
        run.frame(&p.keep, &bind, params, reads)
    }

    /// The means lifted in light, the second of `pictures` into the
    /// first: the blocks are summed on the device and judged by the
    /// reference. False where nothing is lifted, and the second stands.
    fn mimizan_lift(
        &self,
        p: &Pipelines,
        run: &mut Run,
        taken: &Taken,
        mosaic: &Mosaic,
        [blurred, light]: &[wgpu::TextureView; 2],
    ) -> Result<bool> {
        use wgpu::BindingResource::TextureView as Tex;
        let [across, down] = run.base.size.map(|n| n / BLOCK as u32);
        if across == 0 || down == 0 {
            return Ok(false);
        }
        let bytes = u64::from(across * down) * 3 * 5 * 4;
        let blocks = storage(&self.device, "mimizan blocks", bytes);
        let bind = run.bind(
            &p.judge,
            &[
                (4, Tex(light)),
                (5, mosaic.tile.as_entire_binding()),
                (25, blocks.as_entire_binding()),
            ],
        );
        // A row of workgroups, eight rows of blocks, a submission.
        for from in (0..down).step_by(8) {
            let slot = run.push(&Params {
                from_row: from,
                ..run.base
            });
            let mut encoder = self.encoder("mimizan blocks");
            let mut pass = encoder.begin_compute_pass(&Default::default());
            dispatch(&mut pass, &p.judge, &bind, slot, (groups(across * 3, 8), 1));
            drop(pass);
            run.submit(encoder)?;
        }
        let read: Vec<f32> = bytemuck::pod_collect_to_vec(&self.read_buffer(&blocks, 0, bytes)?);
        let (read, _) = read.as_chunks::<5>();
        let mut lift = [0.0f32; 4];
        for (c, lift) in lift[..3].iter_mut().enumerate() {
            let of: Vec<Lift> = read
                .iter()
                .skip(c)
                .step_by(3)
                .map(|b| {
                    let [mean, above, gain, variance, peak] = b.map(f64::from);
                    Lift {
                        mean,
                        above,
                        gain,
                        variance,
                        peak,
                    }
                })
                .collect();
            *lift = taken.lift(c, &of) as f32;
        }
        log::debug!("mimizan on the GPU: means lifted by {:?}", &lift[..3]);
        if lift == [0.0; 4] {
            return Ok(false);
        }
        let bind = run.bind(
            &p.lift,
            &[
                (4, Tex(light)),
                (5, mosaic.tile.as_entire_binding()),
                (12, Tex(blurred)),
            ],
        );
        let params = Params { lift, ..run.base };
        run.frame(&p.lift, &bind, params, 16)?;
        Ok(true)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The tables of X-Trans: the colors' noise as one, where the blocks
    /// are four of 9, and different, where they are two of 18.
    fn tables() -> Vec<Tables> {
        let pattern = CfaPattern::xtrans();
        [None, Some([1.9, 1.0, 1.5])]
            .into_iter()
            .map(|gains| {
                let mut seed = 1u32;
                let samples: Vec<f32> = (0..48 * 48)
                    .map(|i| {
                        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                        let noise = (seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5;
                        let c = pattern
                            .color_at(i / 48, i % 48)
                            .rgb_index()
                            .expect("a color");
                        0.3 + 0.05 * noise * gains.map_or(1.0, |g| g[c])
                    })
                    .collect();
                let taken = Taken::new(&samples, 48, 48, &pattern, gains).expect("a mosaic");
                let bank = taken.search().expect("a bank");
                Tables::new(&bank).expect("Mimizan's carriers").0
            })
            .collect()
    }

    /// No part of the solve reads an unknown of another, and every row is
    /// in one.
    #[test]
    fn the_solve_s_parts_are_whole() {
        for (tables, sizes) in tables().iter().zip([vec![18, 18], vec![18, 18]]) {
            let parts = tables.parts();
            assert_eq!(parts.iter().map(Vec::len).collect::<Vec<_>>(), sizes);
            for part in &parts {
                for &row in part {
                    assert!(tables.from[row].iter().all(|r| part.contains(r)));
                    assert!(part.contains(&tables.start[row]));
                }
            }
        }
        let packed: Vec<usize> = tables().iter().map(|t| t.packed).collect();
        assert_eq!(packed, [180, 342]);
    }

    /// The sources as they are built: the kernels, the solve of each way
    /// the sets fall into blocks, and the transform of lengths that
    /// between them have every kind of stage.
    pub(crate) fn sources() -> Vec<(String, String)> {
        let mut out = vec![(
            "mimizan.wgsl".to_string(),
            include_str!("mimizan.wgsl").to_string(),
        )];
        for tables in tables() {
            let name = format!("mimizan_solve.wgsl at {}", tables.packed);
            out.push((name, solve_source(&tables)));
        }
        for n in [1056, 144, 150, 1014, 102, 186] {
            let radices = radices(n).expect("a length the transform takes");
            out.push((format!("mimizan_fft.wgsl at {n}"), fft_source(&radices)));
        }
        out
    }

    /// The shaders parse and validate without a device.
    #[test]
    fn the_shaders_parse_and_validate() {
        for (name, source) in sources() {
            let module = naga::front::wgsl::parse_str(&source)
                .unwrap_or_else(|e| panic!("{name}:\n{}", e.emit_to_string(&source)));
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::all(),
            )
            .validate(&module)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        }
    }

    #[test]
    fn a_full_window_s_length_is_taken_apart() {
        assert_eq!(radices(1056), Some(vec![8, 4, 3, 11]));
        assert_eq!(radices(6 * 37), None);
        // Every place holds a frequency of its own.
        let mut all = places(&[8, 4, 3, 11]);
        all.sort();
        assert!(all.iter().enumerate().all(|(i, &p)| i as u32 == p));
        assert_eq!(places(&[2, 3]), vec![0, 2, 4, 1, 3, 5]);
    }

    /// Bands grow to the most a fast device takes, and on a slow one stop
    /// where as many as wait at once fill the budget; a first time that
    /// held the shader's build does not keep them small.
    #[test]
    fn a_pass_s_bands_are_held_to_the_budget() {
        let (per_row, h) = (6240.0 * 507.0, 4160);
        let settled = |rate: f64, build: f64| {
            let mut speed = Speed::default();
            assert_eq!(speed.band(per_row, h), (LEAST_ROWS, true), "a probe");
            let (mut from, mut last) = (0, 0.0);
            while from < h {
                let (rows, timed) = speed.band(per_row, h - from);
                let texels = per_row * f64::from(rows);
                if !timed {
                    return rows;
                }
                assert!(
                    last == 0.0 || texels <= 2.0 * last,
                    "twice the last at most"
                );
                let extra = if from == 0 { build } else { 0.0 };
                speed.saw(Duration::from_secs_f64(rate * texels + extra), texels);
                (from, last) = (from + rows, texels);
            }
            panic!("still timing at the end");
        };
        let fastest = (BAND_READS as f64 / per_row) as u32 / LEAST_ROWS * LEAST_ROWS;
        for build in [0.0, 0.05, 0.5] {
            assert_eq!(settled(1e-11, build), fastest);
            // A hundredth of the speed.
            let slow = settled(1e-9, build);
            let took = f64::from(slow) * per_row * 1e-9 * (IN_FLIGHT - 1) as f64;
            assert!(took <= crate::SUBMIT_BUDGET.as_secs_f64(), "{took} s");
            assert!(slow > LEAST_ROWS && slow < fastest, "{slow} rows");
        }
        // A device too slow for the least band takes it all the same.
        assert_eq!(settled(1e-6, 0.0), LEAST_ROWS);
    }

    #[test]
    fn the_windows_cover_the_frame() {
        let (w, h) = (6001, 4000);
        let each = window_list((w, h));
        let area: u64 = each
            .iter()
            .map(|o| u64::from(o.core[0]) * u64::from(o.core[1]))
            .sum();
        assert_eq!(area, (w * h) as u64);
        assert_eq!(each.len(), 35);
        assert_eq!(each[1].corner, [960, 0]);
    }

    /// The uniforms sit where the WGSL puts them.
    #[test]
    fn the_params_are_laid_out_as_the_shaders_read_them() {
        let spans = |source: &str| -> (usize, Vec<usize>) {
            let module = naga::front::wgsl::parse_str(source).expect("it parses");
            let (_, ty) = module
                .types
                .iter()
                .find(|(_, t)| t.name.as_deref() == Some("Params"))
                .expect("the uniform");
            let naga::TypeInner::Struct { members, span } = &ty.inner else {
                panic!("not a struct");
            };
            let offsets = members.iter().map(|m| m.offset as usize).collect();
            (*span as usize, offsets)
        };
        use std::mem::offset_of;
        let (span, offsets) = spans(include_str!("mimizan.wgsl"));
        assert_eq!(span, size_of::<Params>());
        assert_eq!(
            offsets,
            [
                offset_of!(Params, size),
                offset_of!(Params, window),
                offset_of!(Params, corner),
                offset_of!(Params, core),
                offset_of!(Params, from_row),
                offset_of!(Params, radius),
                offset_of!(Params, flag),
                offset_of!(Params, logdet),
                offset_of!(Params, g),
                offset_of!(Params, pad),
                offset_of!(Params, pad) + 4,
                offset_of!(Params, lift),
            ]
        );
        let (span, offsets) = spans(include_str!("mimizan_solve.wgsl"));
        assert_eq!(span, size_of::<SolveParams>());
        assert_eq!(
            offsets,
            [
                offset_of!(SolveParams, window),
                offset_of!(SolveParams, sets),
                offset_of!(SolveParams, pad),
                offset_of!(SolveParams, own),
                offset_of!(SolveParams, carriers),
            ]
        );
        let (span, offsets) = spans(&fft_source(&[2]));
        assert_eq!(span, size_of::<LineParams>());
        assert_eq!(
            offsets,
            [
                offset_of!(LineParams, step),
                offset_of!(LineParams, line),
                offset_of!(LineParams, first),
                offset_of!(LineParams, count),
                offset_of!(LineParams, back),
                offset_of!(LineParams, scale),
                offset_of!(LineParams, pad),
            ]
        );
    }

    /// The shader's margin and block are the reference's.
    #[test]
    fn the_shader_s_constants_are_the_reference_s() {
        let source = include_str!("mimizan.wgsl");
        assert!(source.contains(&format!("const MARGIN: u32 = {MARGIN}u;")));
        assert!(source.contains(&format!("const BLOCK: u32 = {BLOCK}u;")));
    }
}
