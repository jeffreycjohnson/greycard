//! AMaZE on the GPU: `greycard_core::develop::amaze::demosaic_amaze`
//! with the same tiles, the same passes, and the same order of
//! operations, in `amaze.wgsl`. The reference is our port of
//! RawTherapee's `rtengine/amaze_demosaic_RT.cc` (GPL-3.0-or-later,
//! copyright (c) 2008-2010 Emil Martinec, optimized for speed by Ingo
//! Weyrich, incorporating ideas of Luis Sanz Rodríguez and Paul Lee);
//! the algorithm and its constants are theirs.
//!
//! The reference's output depends on its tiles (a pass reads as zero
//! the cells it never wrote near a tile's edge, and the Nyquist box is
//! a tile's own), so we keep them: every plane is a 160x160 block a
//! tile, a row of tiles at a time (more when the picture is narrow),
//! and the batch's interior comes back as a band of whole picture rows.
//! The planes are spread over four storage bindings so none passes the
//! default 128 MB a binding: 24 planes per tile (2.5 MB a tile in all,
//! 116 MB a row of tiles at 6000 pixels across). The ceiling, the outer ring of
//! three pixels (bilinear, as the reference's), and frames too small for a
//! tile are the reference's own functions on the CPU; the ring goes up
//! packed and `output` substitutes it directly as each band is written, so
//! the result on the device is whole and the AMaZE dual blends into it there.
//!
//! Every buffer is made for a call and reused across its batches, as
//! the other ops here do: about 400 MB on the device at 45 MP. A
//! device that cannot make them reports it in the error scope, which
//! comes back as [`Error::Gpu`] for the caller to fall back on the CPU.

use greycard_core::develop::amaze::{MARGIN, TS, border_ring, ceiling};
use greycard_core::develop::demosaic_bilinear;
use greycard_core::develop::rcd::is_bayer;
use greycard_core::raw::CfaPattern;

use crate::demosaic::Frame;
use crate::plumbing::{
    SAMPLED, STORAGE_BUFFER, STORAGE_BUFFER_READ, Uniforms, groups, layout, pipeline, uniform,
};
use crate::{Context, Error, Result};

/// The shader's uniform, laid out as WGSL lays it out.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    size: [u32; 2],
    tiles_across: u32,
    first_tile: u32,
    count: u32,
    band_y0: u32,
    ceiling: f32,
    pad: u32,
    colors: [u32; 4],
}

const _: () = assert!(std::mem::size_of::<Params>() == 48);

/// The planes the shader keeps a tile, and how many share a binding.
const PLANES: u64 = 24;
const PER_BINDING: u64 = 6;
const BINDINGS: u64 = PLANES.div_ceil(PER_BINDING);
/// Floats a tile's plane.
const CELLS: u64 = (TS * TS) as u64;
/// The tile interior's side, the step between tiles.
const STEP: usize = TS - 2 * MARGIN;

/// Number of threads per workgroup for `choose` (must match `WALKERS` in `amaze.wgsl`).
const WALKERS: u32 = 16;

/// The kernels in the order they run, and the shape of their dispatch.
const KERNELS: [(&str, Shape); 16] = [
    ("init", Shape::Cells),
    ("gradients", Shape::Cells),
    ("differences", Shape::Cells),
    ("choose", Shape::Walks),
    ("weights", Shape::Cells),
    ("nyquist_majority", Shape::Cells),
    ("nyquist_area", Shape::Cells),
    ("green_at_chroma", Shape::Tiles),
    ("curvature", Shape::Cells),
    ("refine", Shape::Cells),
    ("diagonals", Shape::Cells),
    ("chroma_diagonal", Shape::Cells),
    ("diagonal_weight", Shape::Tiles),
    ("green_again", Shape::Cells),
    ("other_chroma", Shape::Cells),
    ("output", Shape::Cells),
];

#[derive(Clone, Copy)]
enum Shape {
    /// A thread a cell, 16x16 groups, z the tile.
    Cells,
    /// Row/column walkers for `choose`, `WALKERS` threads per workgroup:
    /// `wid.x` is `2 * group` for rows and `2 * group + 1` for columns; `wid.y` is the tile.
    Walks,
    /// A workgroup a tile.
    Tiles,
}

/// The op's pipelines, built once per device.
pub(crate) struct Pipelines {
    layout: wgpu::BindGroupLayout,
    kernels: Vec<(wgpu::ComputePipeline, Shape)>,
}

impl Pipelines {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let source = source();
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("amaze"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let layout = layout(
            device,
            "amaze",
            &[
                uniform(true),
                SAMPLED,
                STORAGE_BUFFER,
                STORAGE_BUFFER,
                STORAGE_BUFFER,
                STORAGE_BUFFER,
                STORAGE_BUFFER,
                STORAGE_BUFFER,
                STORAGE_BUFFER_READ,
            ],
        );
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("amaze"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        let kernels = KERNELS
            .iter()
            .map(|&(entry, shape)| (pipeline(device, &module, &pl, entry), shape))
            .collect();
        Self { layout, kernels }
    }
}

/// Cells processed per block in `choose`'s `walk` loop: preloaded together,
/// evaluated sequentially in registers, and stored together to hide memory latency.
const WALK_BLOCK: usize = 8;

/// Returns the AMaZE WGSL source with the unrolled `walk` block injected.
pub(crate) fn source() -> String {
    let (head, tail) = include_str!("amaze.wgsl")
        .split_once("//#walk_blocks")
        .expect("amaze.wgsl missing //#walk_blocks placeholder");
    format!("{head}{}{tail}", walk_blocks(WALK_BLOCK))
}

/// Generates an unrolled block loop body for `walk` processing `cells` steps
/// at a time. Each step depends only on the rewritten value two steps back
/// (kept in registers), so all lookahead loads can be issued before the compute
/// chain and all writes after, cutting per-cell memory stalls to one per block.
fn walk_blocks(cells: usize) -> String {
    use std::fmt::Write;
    assert!(
        cells >= 2 && cells.is_multiple_of(2),
        "walk block size must be even so CFA green parity alternates cleanly"
    );
    let mut out = String::new();
    let mut line = |text: String| writeln!(out, "        {text}").expect("writing to a string");
    let was = |t: usize| match t {
        0 => "d_0".to_string(),
        1 => "d_1".to_string(),
        t => format!("d{t}"),
    };
    let alt = |t: isize| match t {
        -2 => "a_m2".to_string(),
        -1 => "a_m1".to_string(),
        0 => "a_0".to_string(),
        1 => "a_1".to_string(),
        t => format!("a{t}"),
    };
    let cfa = |t: isize| match t {
        -1 => "s_m1".to_string(),
        0 => "s_0".to_string(),
        t => format!("s{t}"),
    };
    let now = |t: isize| match t {
        -2 => "d_m2".to_string(),
        -1 => "d_m1".to_string(),
        t => format!("out{t}"),
    };
    for t in 2..cells + 2 {
        line(format!("let d{t} = s0[cd + o + {t}u * step];"));
        line(format!("let a{t} = s1[alt + o + {t}u * step];"));
    }
    for t in 1..=cells {
        line(format!("let s{t} = s0[cfa + o + {t}u * step];"));
    }
    for k in 0..cells as isize {
        let green = if k % 2 == 0 { "green" } else { "!green" };
        line(format!(
            "let out{k} = chosen({}, {}, {}, {}, {}, {}, {green}, {}, {}, {});",
            now(k - 2),
            was(k as usize),
            was(k as usize + 2),
            alt(k - 2),
            alt(k),
            alt(k + 2),
            cfa(k),
            cfa(k - 1),
            cfa(k + 1),
        ));
    }
    for k in 0..cells {
        line(format!("s0[cd + o + {k}u * step] = out{k};"));
    }
    let n = cells as isize;
    for (name, value) in [
        ("d_m2", now(n - 2)),
        ("d_m1", now(n - 1)),
        ("d_0", was(cells)),
        ("d_1", was(cells + 1)),
        ("a_m2", alt(n - 2)),
        ("a_m1", alt(n - 1)),
        ("a_0", alt(n)),
        ("a_1", alt(n + 1)),
        ("s_m1", cfa(n - 1)),
        ("s_0", cfa(n)),
    ] {
        line(format!("{name} = {value};"));
    }
    line(format!("o += {cells}u * step;"));
    format!("    for (; j + {cells} <= n; j += {cells}) {{\n{out}    }}")
}

/// The bytes of planes a binding may hold in a batch, about: one row
/// of tiles always, more while they fit.
const BATCH_BINDING_BYTES: u64 = 48 << 20;

impl Context {
    /// [`greycard_core::develop::amaze::demosaic_amaze`] on the GPU:
    /// the same signature and contract, the mosaic uploaded, demosaiced
    /// and read back, RGB interleaved. A pattern that is not 2x2 Bayer
    /// or a picture larger than the device takes is
    /// [`Error::Unsupported`]; a device error is [`Error::Gpu`].
    pub fn demosaic_amaze(
        &self,
        samples: &[f32],
        width: usize,
        height: usize,
        pattern: &CfaPattern,
    ) -> Result<Vec<f32>> {
        self.demosaic_amaze_in_batches(samples, width, height, pattern, None)
    }

    /// [`Context::demosaic_amaze`] a given number of tile rows a batch:
    /// for the tests, which check that the batches meet without a seam.
    #[doc(hidden)]
    pub fn demosaic_amaze_in_batches(
        &self,
        samples: &[f32],
        width: usize,
        height: usize,
        pattern: &CfaPattern,
        tile_rows: Option<usize>,
    ) -> Result<Vec<f32>> {
        let out = self.amaze_to(samples, width, height, pattern, tile_rows, None, true)?;
        Ok(out.expect("read back as asked"))
    }

    /// AMaZE's batches for the dual at most `rows` rows of tiles (none:
    /// as many as fit), for a test of the copies into the device's
    /// frame from every batch on a small frame.
    #[doc(hidden)]
    pub fn limit_amaze_dual_batches(&self, rows: Option<usize>) {
        self.amaze_dual_tile_rows
            .store(rows.unwrap_or(0), std::sync::atomic::Ordering::Relaxed);
    }

    /// AMaZE's result into `frame` on the device, for the dual's blend
    /// to start from without a trip through the host, and read back
    /// as well where `read_back` asks (the automatic threshold's
    /// search reads it there). Run within the caller's error scope,
    /// where `frame` was made, with a scope of its own nested inside
    /// for AMaZE's buffers.
    pub(crate) fn amaze_into_frame(
        &self,
        samples: &[f32],
        width: usize,
        height: usize,
        pattern: &CfaPattern,
        frame: &Frame,
        read_back: bool,
    ) -> Result<Option<Vec<f32>>> {
        let tile_rows = match self
            .amaze_dual_tile_rows
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            0 => None,
            r => Some(r),
        };
        self.amaze_to(
            samples,
            width,
            height,
            pattern,
            tile_rows,
            Some(frame),
            read_back,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn amaze_to(
        &self,
        samples: &[f32],
        width: usize,
        height: usize,
        pattern: &CfaPattern,
        tile_rows: Option<usize>,
        frame: Option<&Frame>,
        read_back: bool,
    ) -> Result<Option<Vec<f32>>> {
        if !is_bayer(pattern) {
            return Err(Error::Unsupported(format!(
                "AMaZE needs a 2x2 Bayer pattern, got {pattern}"
            )));
        }
        assert_eq!(samples.len(), width * height, "one sample a pixel");
        if width < 2 * MARGIN + 2 || height < 2 * MARGIN + 2 {
            // Too small for a tile: the reference's own bilinear, put
            // on the device as it is where a frame asks for it.
            let out = demosaic_bilinear(samples, width, height, pattern);
            if let Some(frame) = frame {
                frame.upload(&self.queue, &out);
                self.count_demosaic_traffic(false, frame.bytes());
            }
            return Ok(read_back.then_some(out));
        }
        let (w, h) = self.fits(width, height)?;
        let ceiling = ceiling(samples);
        let ring = border_ring(samples, width, height, pattern);
        let color = |r, c| {
            pattern
                .color_at(r, c)
                .rgb_index()
                .expect("a Bayer pattern is RGB") as u32
        };
        let params = Params {
            size: [w, h],
            tiles_across: width.div_ceil(STEP) as u32,
            ceiling,
            colors: [color(0, 0), color(0, 1), color(1, 0), color(1, 1)],
            ..Default::default()
        };
        self.scoped("demosaicing with AMaZE", || {
            self.amaze_unscoped(samples, &ring, params, tile_rows, frame, read_back)
        })
    }

    fn amaze_unscoped(
        &self,
        samples: &[f32],
        ring: &[f32],
        params: Params,
        tile_rows: Option<usize>,
        frame: Option<&Frame>,
        read_back: bool,
    ) -> Result<Option<Vec<f32>>> {
        let pipelines = self.amaze_pipelines()?;
        let [w, h] = params.size;
        let (width, height) = (w as usize, h as usize);
        let across = params.tiles_across as u64;
        let down = height.div_ceil(STEP);
        let tile_bytes = PER_BINDING * CELLS * 4;
        let limits = self.device.limits();
        let binding_max = limits
            .max_storage_buffer_binding_size
            .min(limits.max_buffer_size);
        if across * tile_bytes > binding_max {
            return Err(Error::Unsupported(format!(
                "a {width}-pixel-wide mosaic; a row of AMaZE tiles takes {} MB a binding and \
                 this device binds up to {} MB",
                (across * tile_bytes) >> 20,
                binding_max >> 20
            )));
        }
        if let Some(rows) = tile_rows
            && rows as u64 * across * tile_bytes > binding_max
        {
            return Err(Error::Unsupported(format!(
                "{rows} rows of AMaZE tiles a batch, past this device's {} MB a binding",
                binding_max >> 20
            )));
        }
        let per_batch = tile_rows
            .unwrap_or((BATCH_BINDING_BYTES.min(binding_max) / (across * tile_bytes)) as usize)
            .clamp(1, down);
        let batches = down.div_ceil(per_batch);
        let max_tiles = across * per_batch as u64;

        let mosaic = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("amaze mosaic"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        // Upload mosaic rows incrementally ahead of the first batch that reads
        // them so the GPU starts executing batch 0 while later rows upload.
        let uploaded = std::cell::Cell::new(0usize);
        self.count_demosaic_traffic(false, (samples.len() * 4 + ring.len() * 4) as u64);
        let buffer = |label: &str, size: u64, usage: wgpu::BufferUsages| {
            self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        let planes: Vec<wgpu::Buffer> = (0..BINDINGS)
            .map(|k| {
                let held = PER_BINDING.min(PLANES - k * PER_BINDING);
                buffer(
                    "amaze planes",
                    max_tiles * held * CELLS * 4,
                    wgpu::BufferUsages::STORAGE,
                )
            })
            .collect();
        let boxes = buffer(
            "amaze nyquist boxes",
            max_tiles * 16,
            wgpu::BufferUsages::STORAGE,
        );
        let band_rows = (per_batch * STEP).min(height) as u64;
        let band_bytes = band_rows * u64::from(w) * 12;
        let band = buffer(
            "amaze band",
            band_bytes,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        );
        let ring_buf = buffer(
            "amaze border ring",
            (ring.len() * 4) as u64,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        );
        self.queue
            .write_buffer(&ring_buf, 0, bytemuck::cast_slice(ring));
        // Two staging buffers, so a batch runs while the one before it
        // is unpacked; none when nothing comes back.
        let staging: Vec<wgpu::Buffer> = (0..if read_back { 2 } else { 0 })
            .map(|_| {
                buffer(
                    "amaze read back",
                    band_bytes,
                    wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                )
            })
            .collect();
        let uniforms = Uniforms::new(&self.device, "amaze params", batches as u64);
        let view = mosaic.create_view(&Default::default());
        let mut entries = vec![
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&view),
            },
        ];
        for (k, plane) in planes.iter().enumerate() {
            entries.push(wgpu::BindGroupEntry {
                binding: 2 + k as u32,
                resource: plane.as_entire_binding(),
            });
        }
        entries.push(wgpu::BindGroupEntry {
            binding: 6,
            resource: boxes.as_entire_binding(),
        });
        entries.push(wgpu::BindGroupEntry {
            binding: 7,
            resource: band.as_entire_binding(),
        });
        entries.push(wgpu::BindGroupEntry {
            binding: 8,
            resource: ring_buf.as_entire_binding(),
        });
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("amaze"),
            layout: &pipelines.layout,
            entries: &entries,
        });

        let rows_of = |b: usize| {
            let y0 = b * per_batch * STEP;
            (y0, (per_batch * STEP).min(height - y0))
        };
        let submit = |b: usize| {
            let tiles = (per_batch.min(down - b * per_batch) as u64 * across) as u32;
            let (y0, rows) = rows_of(b);
            // Each batch reads up to `MARGIN` rows past its interior (top/bottom
            // reflections stay within rows already uploaded).
            let reach = (y0 + rows + MARGIN).min(height);
            if uploaded.get() < reach {
                self.upload_mosaic_rows(&mosaic, samples, w, uploaded.get(), reach)?;
                uploaded.set(reach);
            }
            let slot = uniforms.push(
                &self.queue,
                &Params {
                    first_tile: (b * per_batch) as u32 * params.tiles_across,
                    count: tiles,
                    band_y0: y0 as u32,
                    ..params
                },
            );
            let mut encoder = self.encoder("amaze");
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_bind_group(0, &bind, &[slot]);
                let cells = groups(TS as u32, 16);
                for (kernel, shape) in &pipelines.kernels {
                    pass.set_pipeline(kernel);
                    match shape {
                        Shape::Cells => pass.dispatch_workgroups(cells, cells, tiles),
                        Shape::Walks => {
                            pass.dispatch_workgroups(2 * groups(TS as u32, WALKERS), tiles, 1)
                        }
                        Shape::Tiles => pass.dispatch_workgroups(tiles, 1, 1),
                    }
                }
            }
            if let Some(frame) = frame {
                frame.copy_in(&mut encoder, &band, 0, y0, y0 + rows);
            }
            let bytes = rows as u64 * u64::from(w) * 12;
            if !read_back {
                self.queue.submit(Some(encoder.finish()));
                return Ok(None);
            }
            encoder.copy_buffer_to_buffer(&band, 0, &staging[b % 2], 0, bytes);
            let submitted = self.queue.submit(Some(encoder.finish()));
            let (tx, rx) = std::sync::mpsc::channel();
            staging[b % 2]
                .slice(..bytes)
                .map_async(wgpu::MapMode::Read, move |r| {
                    let _ = tx.send(r);
                });
            Ok(Some((submitted, rx)))
        };
        if !read_back {
            // The result stays on the device; what comes after is
            // ordered behind these on the queue.
            for b in 0..batches {
                submit(b)?;
            }
            // Waited for, so that AMaZE's buffers, dropped on return,
            // are let go before the blend makes its own: else they
            // live on behind the queue and the two sets meet.
            self.wait()?;
            return Ok(None);
        }
        let mut out = vec![0f32; width * height * 3];
        // Keep two batches in flight so the next batch's mosaic upload and
        // command encoding overlap with GPU execution of the current batch.
        let mut pending = std::collections::VecDeque::with_capacity(2);
        for b in 0..2.min(batches) {
            pending.push_back(submit(b)?.expect("read back"));
        }
        for b in 0..batches {
            let (submitted, landed) = pending.pop_front().expect("batch in flight");
            self.wait_for(submitted)?;
            let mapped = match landed.try_recv() {
                Ok(mapped) => mapped,
                // The submission finished, but its map callback has not been
                // dispatched yet; one full drain poll delivers it.
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.wait()?;
                    landed
                        .try_recv()
                        .map_err(|_| Error::ReadBack("the map callback never came".into()))?
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    return Err(Error::ReadBack("the map callback never came".into()));
                }
            };
            mapped.map_err(|e| Error::ReadBack(e.to_string()))?;
            let (y0, rows) = rows_of(b);
            let bytes = rows as u64 * u64::from(w) * 12;
            let buffer = &staging[b % 2];
            let data = buffer
                .slice(..bytes)
                .get_mapped_range()
                .map_err(|e| Error::ReadBack(e.to_string()))?;
            crate::demosaic::copy_back(
                &mut out[y0 * width * 3..(y0 + rows) * width * 3],
                bytemuck::cast_slice(&data),
            );
            drop(data);
            buffer.unmap();
            if b + 2 < batches {
                pending.push_back(submit(b + 2)?.expect("read back"));
            }
        }
        self.count_demosaic_traffic(true, (out.len() * 4) as u64);
        Ok(Some(out))
    }
}

#[cfg(test)]
mod tests {
    /// The shader parses and validates without a device.
    #[test]
    fn the_shader_parses_and_validates() {
        let source = super::source();
        let module = naga::front::wgsl::parse_str(&source)
            .unwrap_or_else(|e| panic!("amaze.wgsl:\n{}", e.emit_to_string(&source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("amaze.wgsl: {e:?}"));
    }

    /// A named constant of the shader, as const evaluation left it.
    fn constant(module: &naga::Module, name: &str) -> i64 {
        let (_, c) = module
            .constants
            .iter()
            .find(|(_, c)| c.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("amaze.wgsl has no constant {name}"));
        match module.global_expressions[c.init] {
            naga::Expression::Literal(naga::Literal::I32(v)) => i64::from(v),
            naga::Expression::Literal(naga::Literal::U32(v)) => i64::from(v),
            ref e => panic!("amaze.wgsl's {name} is {e:?}, not an integer"),
        }
    }

    /// The shader's geometry and plane layout are the host's: the tile,
    /// its margin and step, the cells a plane, the planes a binding, and
    /// every plane index below the count the buffers are made for (a
    /// plane past it would read the last binding's end, clamped, in
    /// silence).
    #[test]
    fn the_shader_lays_out_the_planes_as_the_host_sizes_them() {
        use super::{CELLS, MARGIN, PER_BINDING, PLANES, STEP, TS};
        let source = super::source();
        let module = naga::front::wgsl::parse_str(&source).expect("amaze.wgsl parses");
        let at = |name| constant(&module, name);
        assert_eq!(at("TS"), TS as i64);
        assert_eq!(at("MARGIN"), MARGIN as i64);
        assert_eq!(at("STEP"), STEP as i64);
        assert_eq!(at("CELLS"), CELLS as i64);
        assert_eq!(at("PLANES"), PLANES as i64);
        assert_eq!(at("PER_BINDING"), PER_BINDING as i64);
        assert_eq!(at("WALKERS"), i64::from(super::WALKERS));
        let names = [
            "CFA",
            "GREEN",
            "DELHVSQSUM",
            "DIRWTS0",
            "DIRWTS1",
            "VCD",
            "HCD",
            "VCDALT",
            "HCDALT",
            "HVWT",
            "DGRB0",
            "DGRB1",
            "DGINTV",
            "DGINTH",
            "DGRB2H",
            "DGRB2V",
            "DGRBSQ1P",
            "DGRBSQ1M",
            "RBM",
            "RBP",
            "PMWT",
            "RBINT",
            "NYQUIST",
            "NYQUIST2",
        ];
        let mut planes: Vec<i64> = names.iter().map(|n| at(n)).collect();
        planes.sort_unstable();
        planes.dedup();
        assert_eq!(planes.len(), names.len(), "two planes share an index");
        assert_eq!(planes.len() as u64, PLANES);
        assert!(
            planes.iter().all(|&p| (0..PLANES as i64).contains(&p)),
            "a plane index past the {PLANES} the host makes room for: {planes:?}"
        );
        // Four bindings in the layout: the planes must fit them.
        assert!(PLANES.div_ceil(PER_BINDING) <= 4);
        // `choose` and `output` bind `s0` directly for CFA/GREEN/VCD/HCD and
        // `s1` for VCDALT/HCDALT.
        for name in ["CFA", "GREEN", "VCD", "HCD"] {
            assert_eq!(at(name) / PER_BINDING as i64, 0, "{name}");
        }
        for name in ["VCDALT", "HCDALT"] {
            assert_eq!(at(name) / PER_BINDING as i64, 1, "{name}");
        }
    }

    /// The uniform sits where the WGSL puts it.
    #[test]
    fn the_params_are_laid_out_as_the_shader_reads_them() {
        use super::Params;
        use std::mem::offset_of;
        assert_eq!(offset_of!(Params, size), 0);
        assert_eq!(offset_of!(Params, tiles_across), 8);
        assert_eq!(offset_of!(Params, first_tile), 12);
        assert_eq!(offset_of!(Params, count), 16);
        assert_eq!(offset_of!(Params, band_y0), 20);
        assert_eq!(offset_of!(Params, ceiling), 24);
        assert_eq!(offset_of!(Params, colors), 32);
    }
}
