//! The black and white's wide mean (`finish::wide_lab_at`) drawn once
//! into a texture of the source's size, so a slider dragged reads it
//! with one load a pixel rather than the mean's 426: drawn once the
//! source and the preview's white have rested, while the black and
//! white is on, and let go of when it is off.
//!
//! It is drawn with its taps held to the texture's edges alone, not the
//! frame's, so a crop moved never draws it again: the shader reads it
//! only where the taps reach no edge of the frame, and works the mean
//! out as before in the band they do reach (`wide_held` in the shader).
//! A mask's white is the pixel's own, taken over the mean as read
//! (`rebalanced` in `finish.rs`), so it is no input of the texture.
//! Until it is drawn, and wherever it cannot be, every pixel works the
//! mean out where it is drawn: the two are one number (`half_of` in
//! the shader), so the change from one to the other is never seen.

use std::time::{Duration, Instant};

use super::*;

/// Oklab L, a, and b in half floats, the mean rounded to them wherever
/// it is worked out (`half_of`), so a texel holds what the mean worked
/// out where it is drawn would, to the bit: 8 bytes a texel, 360 MB at
/// 45 MP. Every WebGPU device renders it and loads it.
pub(super) const FORMAT: gpu::TextureFormat = gpu::TextureFormat::Rgba16Float;

/// How long the source and the white rest before the mean is drawn: a
/// white balance dragged, a reduced texture and then the full one
/// landing, a develop's first round and then its settle, each draw it
/// once at the end rather than at every step, which would cost a frame
/// of the whole source each.
const QUIET: Duration = Duration::from_millis(250);

/// The most texels one submission draws the mean of. A driver resets a
/// GPU whose one submission runs too long, two seconds on Windows (§412),
/// and a texel is 426 loads: the whole of a 45 MP source in one would be
/// seconds on a slow integrated GPU, and this many a fortieth of that.
const BAND: u32 = 1 << 20;

/// What the texture was drawn for: the full size of the source it was
/// drawn of, and the preview's white. Which source is not kept, so the
/// texture of one replaced is not held up by it: what the mean holds
/// is forgotten when the source is replaced ([`WideMean::forget`]).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Key {
    full: (u32, u32),
    white: [[f32; 3]; 3],
}

pub(super) struct WideMean {
    pipeline: gpu::RenderPipeline,
    /// The texture while up, kept for the next source of its size.
    texture: Option<gpu::Texture>,
    /// The texture is another renderer's ([`Renderer::follow`]): read
    /// here, never drawn into.
    borrowed: bool,
    /// What it holds of the source up, if it holds its mean.
    holds: Option<Key>,
    /// What the source up and the white were when they last changed,
    /// and since when, while the mean waits for them to rest.
    waiting: Option<(Key, Instant)>,
    /// The card refused the mean of the source up: it is worked out
    /// where it is drawn until another source is up.
    refused: bool,
    /// How long the source and the white rest before it is drawn.
    pub quiet: Duration,
    /// The most texels a submission draws, in whole rows, one at least.
    pub band: u32,
    /// A texel of nothing, bound while there is no mean to read.
    pub none: gpu::Texture,
    /// How many times it was drawn, for the tests.
    #[cfg(test)]
    pub draws: usize,
    /// Ask the card for a texture past its limits, for the tests of a
    /// mean refused.
    #[cfg(test)]
    pub refuse: bool,
}

impl WideMean {
    pub(super) fn new(device: &gpu::Device, shader: &gpu::ShaderModule) -> Self {
        // Its own layout, of the bindings `fs_wide` reads: the parameters,
        // the source, and the strips past its edge, which it never does.
        // No sampler: a mean that filtered its taps would differ by card
        // (`wide_pair` in the shader), and its bind group would not fit.
        let pipeline = device.create_render_pipeline(&gpu::RenderPipelineDescriptor {
            label: Some("wide mean"),
            layout: None,
            vertex: gpu::VertexState {
                module: shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(gpu::FragmentState {
                module: shader,
                entry_point: Some("fs_wide"),
                compilation_options: Default::default(),
                targets: &[Some(FORMAT.into())],
            }),
            primitive: gpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: gpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipeline,
            texture: None,
            borrowed: false,
            holds: None,
            waiting: None,
            refused: false,
            quiet: QUIET,
            band: BAND,
            none: Self::texture(device, 1, 1),
            #[cfg(test)]
            draws: 0,
            #[cfg(test)]
            refuse: false,
        }
    }

    fn texture(device: &gpu::Device, width: u32, height: u32) -> gpu::Texture {
        device.create_texture(&gpu::TextureDescriptor {
            label: Some("wide mean"),
            size: gpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: gpu::TextureDimension::D2,
            format: FORMAT,
            usage: gpu::TextureUsages::RENDER_ATTACHMENT
                | gpu::TextureUsages::TEXTURE_BINDING
                // Read back by the tests.
                | if cfg!(test) {
                    gpu::TextureUsages::COPY_SRC
                } else {
                    gpu::TextureUsages::empty()
                },
            view_formats: &[],
        })
    }

    /// The texture to bind for a draw of `source`, of its full size, at
    /// `white`, and whether it holds that draw's mean: only of `up`, the
    /// source up; the texel of nothing and false otherwise.
    pub(super) fn for_draw(
        &self,
        source: Option<(&gpu::Texture, (u32, u32))>,
        up: Option<&gpu::Texture>,
        white: &[[f32; 3]; 3],
    ) -> (&gpu::Texture, bool) {
        match (&self.texture, self.holds, source) {
            (Some(t), Some(k), Some((s, full)))
                if up == Some(s) && k.full == full && k.white == *white =>
            {
                (t, true)
            }
            _ => (&self.none, false),
        }
    }

    /// The bytes it holds on the card: 8 a texel of the source while up.
    pub(super) fn bytes(&self) -> u64 {
        self.texture
            .as_ref()
            .map_or(0, |t| u64::from(t.width()) * u64::from(t.height()) * 8)
    }

    /// Whether it waits for the source and the white to rest, and wants
    /// a frame once they have.
    pub(super) fn waits(&self) -> bool {
        self.waiting.is_some()
    }

    /// The source was replaced: what the texture holds is of the last
    /// one, and the new one may be drawn whatever the card made of it.
    pub(super) fn forget(&mut self) {
        self.holds = None;
        self.waiting = None;
        self.refused = false;
    }

    /// The mean `other` holds, read here by its handle; where it holds
    /// none, this one's own stays as it is.
    pub(super) fn borrow_from(&mut self, other: &Self) {
        if let (Some(texture), Some(_)) = (&other.texture, other.holds) {
            self.texture = Some(texture.clone());
            self.borrowed = true;
            self.holds = other.holds;
            self.waiting = None;
        } else if self.borrowed {
            self.release();
        }
    }

    /// Let it go.
    pub(super) fn release(&mut self) -> bool {
        self.holds = None;
        self.waiting = None;
        self.borrowed = false;
        self.texture.take().is_some()
    }
}

/// A box of no texels: the mean is read nowhere.
pub(super) const NOWHERE: [f32; 4] = [1.0, 1.0, 0.0, 0.0];

/// The texels (lowest x and y, highest x and y) a draw of `v` reads the
/// wide mean from its texture at: those whose taps, and their 5x5
/// mean's, all fall inside the frame's texels, where holding them to
/// the frame (`frame_texels` in the shader) changes nothing. The frame
/// is the shader's `frame_box` worked out here once a draw, on
/// `image`, the source the view is in, held in a texture of `size`
/// reduced by `k`; a texel in from it more than the taps reach, as
/// this and the shader's arithmetic may round a corner to texels a
/// texel apart.
pub(super) fn held_box(v: &View, image: [f32; 2], k: u32, size: (u32, u32)) -> [f32; 4] {
    let source_of = |q: [f32; 2]| {
        let r0 = [
            v.frame_origin.0 + q[0] - v.plane.0 * 0.5,
            v.frame_origin.1 + q[1] - v.plane.1 * 0.5,
        ];
        let d = (1.0 + v.persp[0] * r0[0] + v.persp[1] * r0[1]).max(1e-4);
        let r = [r0[0] / d, r0[1] / d];
        let m = v.matrix;
        let s = [
            image[0] * 0.5 + m[0][0] * r[0] + m[0][1] * r[1],
            image[1] * 0.5 + m[1][0] * r[0] + m[1][1] * r[1],
        ];
        let t = match v.source_turn % 4 {
            1 => [s[1], image[0] - s[0]],
            2 => [image[0] - s[0], image[1] - s[1]],
            3 => [image[1] - s[1], s[0]],
            _ => s,
        };
        t.map(|x| if k > 1 { x / k as f32 } else { x })
    };
    let f = [v.frame_size.0 - 0.5, v.frame_size.1 - 0.5];
    let corners = [[0.5, 0.5], [f[0], 0.5], [0.5, f[1]], f].map(source_of);
    let limit = [size.0 as i64 - 1, size.1 as i64 - 1];
    use greycard_edit::{bw, mixer};
    let scale = if k > 1 { 1.0 / k as f32 } else { 1.0 };
    let taps = bw::wide_offsets(scale).into_iter().max().unwrap_or(0) + 1;
    let reach = i64::from(taps.max(mixer::MEAN_RADIUS as i32)) + 1;
    let [x, y] = [0, 1].map(|axis| {
        let (low, high) = corners.iter().fold((f32::MAX, f32::MIN), |(a, b), c| {
            (a.min(c[axis]), b.max(c[axis]))
        });
        let lo = (low.floor() as i64).clamp(0, limit[axis]);
        let hi = (high.floor() as i64).clamp(lo, limit[axis].max(lo));
        (lo + reach, hi - reach)
    });
    [x.0 as f32, y.0 as f32, x.1 as f32, y.1 as f32]
}

/// Whether `v` reads the wide mean: the black and white on
/// (`finish_in_bands` takes it for the same).
pub(super) fn wanted(v: &View) -> bool {
    v.bw.enabled
}

impl Renderer {
    /// The wide mean up for `v` while it reads it, drawn again for a new
    /// source (a develop, a reduced texture landing, a lend's stand-in)
    /// or a new preview white once they have rested ([`QUIET`]), and
    /// let go of when nothing reads it. Until then, as after a source
    /// lands, the frame works the mean out where it is drawn.
    pub(super) fn sync_wide(&mut self, v: &View) {
        let source = self.source.clone().filter(|_| !self.encoded);
        let Some(source) = source.filter(|_| wanted(v)) else {
            if self.wide_mean.release() {
                self.redraw = true;
            }
            return;
        };
        let key = Key {
            full: self.full,
            white: v.white,
        };
        let mean = &mut self.wide_mean;
        if mean.holds == Some(key) || mean.refused {
            mean.waiting = None;
            return;
        }
        match mean.waiting {
            Some((k, since)) if k == key && since.elapsed() >= mean.quiet => {}
            Some((k, _)) if k == key => return,
            _ => {
                mean.waiting = Some((key, Instant::now()));
                return;
            }
        }
        mean.waiting = None;
        self.fill_wide(&source, key);
    }

    /// Draw the mean of `source` for `key`, in bands of rows, each its
    /// own submission ([`BAND`]): a texel reads the source alone, so the
    /// bands hold what one draw of the whole would, to the bit. Under scopes that take what
    /// the card refuses, a texture it has no memory for above all,
    /// rather than the device's handler, which ends the program: then
    /// it is said once, and the source's mean is worked out where it is
    /// drawn from then on.
    fn fill_wide(&mut self, source: &gpu::Texture, key: Key) {
        let (w, h) = (source.width(), source.height());
        #[cfg(test)]
        let (w, h) = if self.wide_mean.refuse {
            (self.device.limits().max_texture_dimension_2d + 1, h)
        } else {
            (w, h)
        };
        let validation = self.device.push_error_scope(gpu::ErrorFilter::Validation);
        let memory = self.device.push_error_scope(gpu::ErrorFilter::OutOfMemory);
        // One borrowed is its owner's to draw into.
        if std::mem::take(&mut self.wide_mean.borrowed) {
            self.wide_mean.texture = None;
        }
        // The last texture let go first when it is of another size, so
        // the two are never up at once.
        let kept = self
            .wide_mean
            .texture
            .take()
            .filter(|t| t.width() == w && t.height() == h);
        let target = kept.unwrap_or_else(|| WideMean::texture(&self.device, w, h));
        let k = self.factor_of(source, key.full);
        let params = self.wide_params(&key.white, k);
        let params_buffer = self.device.create_buffer(&gpu::BufferDescriptor {
            label: Some("wide mean params"),
            size: std::mem::size_of_val(&params) as u64,
            usage: gpu::BufferUsages::UNIFORM | gpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue
            .write_buffer(&params_buffer, 0, bytemuck::bytes_of(&params));
        let source_view = source.create_view(&Default::default());
        let edge_view = self.edges.none.create_view(&Default::default());
        let bind_group = self.device.create_bind_group(&gpu::BindGroupDescriptor {
            label: Some("wide mean"),
            layout: &self.wide_mean.pipeline.get_bind_group_layout(0),
            entries: &[
                gpu::BindGroupEntry {
                    binding: 0,
                    resource: params_buffer.as_entire_binding(),
                },
                gpu::BindGroupEntry {
                    binding: 1,
                    resource: gpu::BindingResource::TextureView(&source_view),
                },
                gpu::BindGroupEntry {
                    binding: 20,
                    resource: gpu::BindingResource::TextureView(&edge_view),
                },
            ],
        });
        let view = target.create_view(&Default::default());
        let rows = (self.wide_mean.band / w.max(1)).max(1);
        for y in (0..h).step_by(rows as usize) {
            let mut encoder = self
                .device
                .create_command_encoder(&gpu::CommandEncoderDescriptor {
                    label: Some("wide mean"),
                });
            let mut pass = encoder.begin_render_pass(&gpu::RenderPassDescriptor {
                label: Some("wide mean"),
                color_attachments: &[Some(gpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: gpu::Operations {
                        load: if y == 0 {
                            gpu::LoadOp::Clear(gpu::Color::TRANSPARENT)
                        } else {
                            gpu::LoadOp::Load
                        },
                        store: gpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.wide_mean.pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.set_scissor_rect(0, y, w, rows.min(h - y));
            pass.draw(0..3, 0..1);
            drop(pass);
            self.queue.submit(Some(encoder.finish()));
        }
        // Scopes pop in the reverse of their pushes.
        let refused = [
            pollster::block_on(memory.pop()),
            pollster::block_on(validation.pop()),
        ]
        .into_iter()
        .flatten()
        .next();
        if let Some(error) = refused {
            tracing::warn!(
                "viewport: the black and white's mean of the {w}x{h} picture could not be drawn \
                 ({error}); worked out where it is drawn instead"
            );
            self.wide_mean.refused = true;
            return;
        }
        self.wide_mean.texture = Some(target);
        self.wide_mean.holds = Some(key);
        #[cfg(test)]
        {
            self.wide_mean.draws += 1;
        }
        self.redraw = true;
    }

    /// Whether the black and white's mean waits for the source and the
    /// white to rest: the window has another frame once they have, in
    /// which it is drawn.
    pub fn wide_mean_waits(&self) -> bool {
        self.wide_mean.waits()
    }
}
