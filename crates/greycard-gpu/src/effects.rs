//! The effects on the GPU: the halves of
//! `greycard_core::develop::effects` that scale with the picture, so an
//! edit with Bloom, Halation, or Diffusion keeps the sharpen here too
//! and an effect's slider costs about what a Dehaze move does.
//!
//! The reference splits as the dehaze's does. Each effect's source is
//! summed in blocks to a grid of its own, here (one pass a part over
//! the picture); the sums are read back, and the reference blurs them
//! on the grid ([`reference::spread`], a few MB at most); the grids
//! come back with their bilinear taps, and the apply reads them at
//! every pixel and puts the spread light on it, here. The sums are
//! added in the reference's order, so they differ from its only where
//! a device fuses the source's multiply and add; the apply agrees to
//! rounding. The tests hold both to the reference.
//!
//! Both halves run in bands of rows, each submission held to
//! [`crate::SUBMIT_BUDGET`] as the sharpen's are ([`Paced`]): a slow
//! card's driver never sees one pass over the whole picture.
//!
//! Nothing is kept between runs but the passes' measured speed.

use std::sync::OnceLock;

use greycard_core::develop::effects::{self as reference, EffectsOptions, Kind, Plan};
use greycard_core::image::WorkingImage;

use crate::pace::{Paced, PacedRun};
use crate::plumbing::{
    PICTURE, PICTURE_OUT, STORAGE_BUFFER, STORAGE_BUFFER_READ, groups, layout_at, picture_texture,
    picture_view, pipeline, storage_texture, uniform,
};
use crate::{Context, Error, Image, Result};

/// The shader's uniform, laid out as WGSL lays it out.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    size: [u32; 2],
    grid: [u32; 2],
    factor: u32,
    kind: u32,
    count: u32,
    base: u32,
    gain: f32,
    threshold: f32,
    shoulder: f32,
    diffusion: f32,
    halation: [f32; 4],
    luma: [f32; 4],
    weights: [f32; 4],
    glow: [f32; 4],
    parts: [[u32; 4]; 3],
    offsets: [[u32; 4]; 3],
    band: [u32; 4],
}

const _: () = assert!(std::mem::size_of::<Params>() == 224);

/// A tap as the shader reads it.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct Tap {
    i0: u32,
    i1: u32,
    t: f32,
    _pad: u32,
}

/// The shader's workgroup edge.
const GROUP: u32 = 16;

/// The kernels as [`Paced`] times them.
const SUMS: usize = 0;
const APPLY: usize = 1;

fn kind_index(kind: Kind) -> u32 {
    match kind {
        Kind::Bloom => 0,
        Kind::Halation => 1,
        Kind::Diffusion => 2,
    }
}

/// The op's pipelines, built on their first use.
pub(crate) struct Pipelines {
    sums_layout: wgpu::BindGroupLayout,
    apply_layout: wgpu::BindGroupLayout,
    block_sums: wgpu::ComputePipeline,
    apply_half: wgpu::ComputePipeline,
    apply_full: wgpu::ComputePipeline,
    /// Stand-ins for the output a run does not write.
    spare_half: wgpu::Texture,
    spare_full: wgpu::Texture,
}

impl Pipelines {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("effects"),
            source: wgpu::ShaderSource::Wgsl(with_halves!("effects.wgsl").into()),
        });
        use wgpu::StorageTextureAccess::WriteOnly;
        use wgpu::TextureFormat::Rgba16Float;
        let sums_layout = layout_at(
            device,
            "effects block sums",
            &[(0, uniform(true)), (1, PICTURE), (2, STORAGE_BUFFER)],
        );
        let apply_layout = layout_at(
            device,
            "effects apply",
            &[
                (0, uniform(true)),
                (1, PICTURE),
                (3, STORAGE_BUFFER_READ),
                (4, STORAGE_BUFFER_READ),
                (5, storage_texture(Rgba16Float, WriteOnly)),
                (6, PICTURE_OUT),
            ],
        );
        let pipeline_layout = |label: &str, l: &wgpu::BindGroupLayout| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(l)],
                ..Default::default()
            })
        };
        let sums_pl = pipeline_layout("effects block sums", &sums_layout);
        let apply_pl = pipeline_layout("effects apply", &apply_layout);
        let spare_half = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("effects spare half"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: Rgba16Float,
            usage: wgpu::TextureUsages::STORAGE_BINDING,
            view_formats: &[],
        });
        Self {
            block_sums: pipeline(device, &module, &sums_pl, "block_sums"),
            apply_half: pipeline(device, &module, &apply_pl, "apply_half"),
            apply_full: pipeline(device, &module, &apply_pl, "apply_full"),
            spare_half,
            spare_full: picture_texture(
                device,
                "effects spare full",
                (1, 1),
                wgpu::TextureUsages::STORAGE_BINDING,
            ),
            sums_layout,
            apply_layout,
        }
    }
}

/// Where the result goes: the viewport's half-float texture, or full
/// floats for the sharpen or a read back.
enum Output<'a> {
    Half(&'a wgpu::Texture),
    Full(&'a wgpu::Texture),
}

impl Context {
    /// [`greycard_core::develop::effects::effects`] on a picture already
    /// on the GPU: the result a new [`Image`] in full floats, for the
    /// sharpen to read or to be read back. Waits for the GPU between
    /// the halves, for the sums.
    pub fn effects(&self, image: &Image, options: &EffectsOptions) -> Result<Image> {
        let (w, h) = (image.width, image.height);
        self.scoped("the effects", || {
            let texture = picture_texture(
                &self.device,
                "after the effects, full floats",
                (w, h),
                wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::STORAGE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
            );
            self.effects_into(image, options, Output::Full(&texture))?;
            Ok(Image {
                texture,
                width: w,
                height: h,
                threshold: OnceLock::new(),
            })
        })
    }

    /// The same, the result into `out`, a texture from
    /// [`Context::viewport_texture`] of the picture's size, its alpha
    /// zero: for the viewport when the sharpen is off.
    pub fn effects_to_viewport(
        &self,
        image: &Image,
        options: &EffectsOptions,
        out: &wgpu::Texture,
    ) -> Result<()> {
        if out.width() != image.width || out.height() != image.height {
            return Err(Error::Unsupported(format!(
                "a {}x{} output for a {}x{} picture",
                out.width(),
                out.height(),
                image.width,
                image.height
            )));
        }
        self.scoped("the effects", || {
            self.effects_into(image, options, Output::Half(out))
        })
    }

    /// The reference's own signature: the effects on a working image in
    /// place. Uploads, runs and reads back, so it is for the CLI and the
    /// tests, not a slider.
    pub fn effects_image(&self, image: &mut WorkingImage, options: &EffectsOptions) -> Result<()> {
        if options.is_identity() {
            return Ok(());
        }
        let uploaded = self.upload(image)?;
        let out = self.effects(&uploaded, options)?;
        *image = self.download(&out)?;
        Ok(())
    }

    /// The block sums of every part of `plan` on `image`, read back,
    /// one vector a part: what [`reference::block_sums`] makes on the
    /// CPU. Every part's pass into one buffer, in submissions paced to
    /// [`crate::SUBMIT_BUDGET`], read back once. For the tests too.
    #[doc(hidden)]
    pub fn effects_sums(&self, image: &Image, plan: &Plan) -> Result<Vec<Vec<f32>>> {
        let p = self.effects_pipelines()?;
        let (w, h) = (image.width, image.height);
        let lens: Vec<usize> = plan
            .parts
            .iter()
            .map(|part| part.grid.0 * part.grid.1 * part.kind.channels())
            .collect();
        let total: usize = lens.iter().sum();
        let bytes = (total as u64 * 4).max(16);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("effects block sums"),
            size: bytes,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let view = picture_view(&image.texture);
        let mut paced = Paced::new(
            self,
            "effects block sums",
            &self.effects_pace,
            2,
            plan.parts.len() as u64,
        );
        let mut base = 0usize;
        for (part, len) in plan.parts.iter().zip(&lens) {
            let (gw, gh) = (part.grid.0 as u32, part.grid.1 as u32);
            let params = Params {
                size: [w, h],
                grid: [gw, gh],
                factor: part.factor as u32,
                kind: kind_index(part.kind),
                base: base as u32,
                ..base_params(plan)
            };
            // A block's pixels an invocation.
            let per_row =
                f64::from(groups(gw, GROUP) * GROUP * GROUP) * (part.factor as f64).powi(2);
            paced.rows(
                SUMS,
                groups(gh, GROUP),
                per_row,
                &mut |encoder, uniforms, first, count| {
                    let offset = uniforms.push(
                        &self.queue,
                        &Params {
                            band: [first * GROUP, 0, 0, 0],
                            ..params
                        },
                    );
                    let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("effects block sums"),
                        layout: &p.sums_layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: uniforms.binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::TextureView(&view),
                            },
                            wgpu::BindGroupEntry {
                                binding: 2,
                                resource: buffer.as_entire_binding(),
                            },
                        ],
                    });
                    let mut pass = encoder.begin_compute_pass(&Default::default());
                    pass.set_pipeline(&p.block_sums);
                    pass.set_bind_group(0, &group, &[offset]);
                    pass.dispatch_workgroups(groups(gw, GROUP), count, 1);
                },
            )?;
            base += len;
        }
        paced.submit();
        let read = self.read_buffer(&buffer, 0, total as u64 * 4)?;
        let all: &[f32] = bytemuck::cast_slice(&read);
        let mut out = Vec::with_capacity(lens.len());
        let mut at = 0;
        for len in lens {
            out.push(all[at..at + len].to_vec());
            at += len;
        }
        Ok(out)
    }

    fn effects_pipelines(&self) -> Result<&Pipelines> {
        crate::build_once(
            &self.effects,
            &self.device,
            "building the effects' pipelines",
            || Pipelines::new(&self.device),
        )
    }

    /// Every band of the effects' dispatches `rows` rows of
    /// workgroups, each alone in its submission (none: as many as
    /// [`crate::SUBMIT_BUDGET`] holds), for a test: the picture must not
    /// depend on them.
    #[doc(hidden)]
    pub fn effects_rows_a_submission(&self, rows: Option<u32>) {
        self.effects_pace.force_rows(rows);
    }

    /// How the effects' runs since the last call were split.
    #[doc(hidden)]
    pub fn take_effects_run(&self) -> PacedRun {
        self.effects_pace.take_run()
    }

    fn effects_buffer<T: bytemuck::Pod>(&self, label: &str, data: &[T]) -> wgpu::Buffer {
        let bytes: &[u8] = bytemuck::cast_slice(data);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: (bytes.len() as u64).max(16),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&buffer, 0, bytes);
        buffer
    }

    fn effects_into(&self, image: &Image, options: &EffectsOptions, out: Output<'_>) -> Result<()> {
        let (w, h) = (image.width, image.height);
        let plan = Plan::new(options, (w as usize, h as usize), w.max(h) as usize);
        if plan.parts.is_empty() {
            return Err(Error::Unsupported("effects with nothing to do".into()));
        }
        // The grids, one after another, and every part's taps.
        let mut grids = Vec::new();
        let mut taps = Vec::new();
        let mut params = Params {
            size: [w, h],
            count: plan.parts.len() as u32,
            ..base_params(&plan)
        };
        let tap = |(i0, i1, t): (usize, usize, f32)| Tap {
            i0: i0 as u32,
            i1: i1 as u32,
            t,
            _pad: 0,
        };
        let sums = self.effects_sums(image, &plan)?;
        for (i, (part, sums)) in plan.parts.iter().zip(sums).enumerate() {
            let spread = reference::spread(part, plan.size, sums);
            let c = part.kind.channels() as u32;
            params.parts[i] = [kind_index(part.kind), part.grid.0 as u32, c, 0];
            let columns = taps.len() as u32;
            taps.extend(
                greycard_core::develop::dehaze::taps(w as usize, part.grid.0, part.factor)
                    .into_iter()
                    .map(tap),
            );
            let rows = taps.len() as u32;
            taps.extend(
                greycard_core::develop::dehaze::taps(h as usize, part.grid.1, part.factor)
                    .into_iter()
                    .map(tap),
            );
            params.offsets[i] = [grids.len() as u32, columns, rows, 0];
            grids.extend(spread);
        }
        let p = self.effects_pipelines()?;
        let grids = self.effects_buffer("effects grids", &grids);
        let taps = self.effects_buffer("effects taps", &taps);
        let (out_half, out_full) = match out {
            Output::Half(t) => (t, &p.spare_full),
            Output::Full(t) => (&p.spare_half, t),
        };
        let half_view = out_half.create_view(&Default::default());
        let picture = picture_view(&image.texture);
        let full_view = picture_view(out_full);
        let mut paced = Paced::new(self, "effects apply", &self.effects_pace, 2, 1);
        // A pixel an invocation, each reading every part's grid.
        let per_row = f64::from(groups(w, GROUP) * GROUP * GROUP) * plan.parts.len() as f64;
        paced.rows(
            APPLY,
            groups(h, GROUP),
            per_row,
            &mut |encoder, uniforms, first, count| {
                let offset = uniforms.push(
                    &self.queue,
                    &Params {
                        band: [first * GROUP, 0, 0, 0],
                        ..params
                    },
                );
                let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("effects apply"),
                    layout: &p.apply_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: uniforms.binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&picture),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: grids.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: taps.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 5,
                            resource: wgpu::BindingResource::TextureView(&half_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 6,
                            resource: wgpu::BindingResource::TextureView(&full_view),
                        },
                    ],
                });
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(match out {
                    Output::Half(_) => &p.apply_half,
                    Output::Full(_) => &p.apply_full,
                });
                pass.set_bind_group(0, &group, &[offset]);
                pass.dispatch_workgroups(groups(w, GROUP), count, 1);
            },
        )?;
        paced.submit();
        Ok(())
    }
}

/// The uniform's fields every pass shares, from the plan.
fn base_params(plan: &Plan) -> Params {
    let l = reference::LUMA;
    let hw = reference::HALATION_WEIGHTS;
    Params {
        gain: plan.gain,
        threshold: plan.threshold,
        shoulder: reference::HALATION_SHOULDER,
        diffusion: plan.diffusion,
        halation: [
            plan.halation[0],
            plan.halation[1],
            plan.halation[2],
            plan.halation_strength,
        ],
        luma: [l[0], l[1], l[2], 0.0],
        weights: [hw[0], hw[1], hw[2], plan.halation_threshold],
        glow: [plan.glow, plan.bloom_cap, plan.halation_cap, 0.0],
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    /// The shader parses and validates without a device.
    #[test]
    fn the_shader_parses_and_validates() {
        let source = with_halves!("effects.wgsl");
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|e| panic!("effects.wgsl:\n{}", e.emit_to_string(source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("effects.wgsl: {e:?}"));
    }

    /// The uniform's fields sit where the WGSL struct puts them.
    #[test]
    fn the_params_are_laid_out_as_the_shader_reads_them() {
        use super::Params;
        use std::mem::offset_of;
        let module = naga::front::wgsl::parse_str(with_halves!("effects.wgsl")).unwrap();
        let (_, ty) = module
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some("Params"))
            .expect("effects.wgsl has Params");
        let naga::TypeInner::Struct { members, span } = &ty.inner else {
            panic!("Params is not a struct");
        };
        assert_eq!(*span as usize, std::mem::size_of::<Params>());
        for (field, offset) in [
            ("size", offset_of!(Params, size)),
            ("grid", offset_of!(Params, grid)),
            ("factor", offset_of!(Params, factor)),
            ("kind", offset_of!(Params, kind)),
            ("count", offset_of!(Params, count)),
            ("gain", offset_of!(Params, gain)),
            ("threshold", offset_of!(Params, threshold)),
            ("shoulder", offset_of!(Params, shoulder)),
            ("diffusion", offset_of!(Params, diffusion)),
            ("halation", offset_of!(Params, halation)),
            ("luma", offset_of!(Params, luma)),
            ("weights", offset_of!(Params, weights)),
            ("glow", offset_of!(Params, glow)),
            ("base", offset_of!(Params, base)),
            ("parts", offset_of!(Params, parts)),
            ("offsets", offset_of!(Params, offsets)),
            ("band", offset_of!(Params, band)),
        ] {
            let member = members
                .iter()
                .find(|m| m.name.as_deref() == Some(field))
                .unwrap_or_else(|| panic!("Params.{field}"));
            assert_eq!(member.offset as usize, offset, "Params.{field}");
        }
    }
}
