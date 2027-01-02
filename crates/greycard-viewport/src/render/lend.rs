//! The picture lent to the card for a model's run (issue 310): the
//! developed picture read back to memory, exactly, and a small stand-in
//! of it drawn meanwhile, with the masks' planes, the sharpen's delta,
//! and the range masks' picture put up reduced alike, so every control
//! stays live at a lower resolution; and the picture put up again as it
//! was after. While lent, nothing the size of the picture goes up: a
//! new picture landing is read into memory in its turn and drawn
//! through its stand-in.

use super::*;

/// The developed picture in memory while lent ([`Renderer::lend`]).
pub(super) struct Lent {
    /// Its texels, row after row at `size`: the texture to put up
    /// again, as it was.
    texels: Texels,
    size: (u32, u32),
    /// The whole factor the stand-in, and everything drawn beside it,
    /// is reduced by from the picture's own size.
    factor: u32,
}

/// A lent picture's texels, four halves a texel: its own (read back
/// from the card, or a picture reduced to fit the device), or a
/// developed picture's, shared rather than copied.
pub(super) enum Texels {
    Made(Vec<half::f16>),
    Shared(Arc<Halves>),
}

impl Texels {
    fn bytes(&self) -> &[u8] {
        match self {
            Texels::Made(h) => bytemuck::cast_slice(h),
            Texels::Shared(h) => bytemuck::cast_slice(&h.pixels),
        }
    }
}

/// The developed picture's format, the one a lend handles, and its
/// bytes a texel.
const LENT_FORMAT: gpu::TextureFormat = gpu::TextureFormat::Rgba16Float;
const LENT_TEXEL: u32 = 8;

/// The longest side of the stand-in: 2560 takes a 45 MP frame down four
/// times each way, to 2.8 MP, 23 MB.
pub const STAND_IN_SIDE: u32 = 2560;

/// The most bytes read back or sent up at a time: a band of rows, so
/// neither way holds a second copy of the whole picture in staging.
pub(super) const BAND_BYTES: u32 = 32 << 20;

/// Bytes of a picture-sized texture of `size`, `texel` bytes a texel.
fn bytes_of(size: (u32, u32), texel: u64) -> u64 {
    u64::from(size.0) * u64::from(size.1) * texel
}

impl Renderer {
    /// Lend the card the textures the size of the picture, for a model
    /// that needs it more: the developed picture, read back to memory
    /// first so it goes up again as it was, drawn meanwhile through a
    /// stand-in [`STAND_IN_SIDE`] a side; the masks' detail planes and
    /// the sharpen's delta, which the window hands again
    /// ([`Self::set_detail`]) and go up reduced alike; and the range
    /// masks' picture, put up again reduced when a mask reads it. What
    /// the card got back, by name and bytes, each net of its stand-in;
    /// nothing, and nothing lent, while lent already, with no developed
    /// picture, one no larger than its stand-in, or where the read back
    /// failed.
    pub fn lend(&mut self) -> Vec<(&'static str, u64)> {
        if self.lent.is_some() {
            return Vec::new();
        }
        let Some(source) = self.source.clone() else {
            return Vec::new();
        };
        if source.format() != LENT_FORMAT {
            return Vec::new();
        }
        let size = (source.width(), source.height());
        let already = self.factor_between(size, self.full);
        let more = reduce::factor(size.0, size.1, STAND_IN_SIDE);
        if more == 1 {
            return Vec::new();
        }
        let texels = match self.read_texels(&source) {
            Ok(t) => t,
            Err(e) => {
                tracing::warn!("viewport: the picture not lent, its read back failed: {e:#}");
                return Vec::new();
            }
        };
        drop(source);
        let factor = already * more;
        let small = reduce::reduced_size(self.full.0, self.full.1, factor);
        let net = |size: (u32, u32), texel: u64| {
            bytes_of(size, texel).saturating_sub(bytes_of(small, texel))
        };
        let mut freed = vec![("the developed picture", net(size, 8))];
        let stand_in = self.stand_in(bytemuck::cast_slice(&texels), size, more);
        self.lent = Some(Lent {
            texels: Texels::Made(texels),
            size,
            factor,
        });
        self.show_source(stand_in);
        if self.detail.width() * self.detail.height() > 1 {
            freed.push((
                "the masks' detail planes",
                net((self.detail.width(), self.detail.height()), 8),
            ));
            self.detail = Self::detail_texture(&self.device, 1, 1);
        }
        if self.sharpen.width() * self.sharpen.height() > 1 {
            freed.push((
                "the sharpen's delta",
                net((self.sharpen.width(), self.sharpen.height()), 2),
            ));
            self.sharpen = Self::sharpen_texture(&self.device, 1, 1);
        }
        // Up again reduced from the planes the window hands again.
        self.detail_of = None;
        if self.sample_of.is_some() {
            freed.push((
                "the range masks' picture",
                net((self.sample.width(), self.sample.height()), 8),
            ));
            self.drop_sample();
        }
        // Drawn again for the stand-in at the next frame that reads it.
        let wide = self.wide_mean.bytes();
        if self.wide_mean.release() {
            freed.push(("the black and white's mean", wide));
        }
        let grain = self.grain_field.bytes();
        if self.grain_field.release() {
            freed.push(("the grain past 1:1", grain));
        }
        // Dropped textures are freed once the device is done with them.
        if let Err(e) = crate::lost::poll(&self.device, gpu::PollType::wait_indefinitely()) {
            tracing::warn!("viewport: after lending the pictures: {e}");
        }
        freed
    }

    /// Whether the picture is lent ([`Self::lend`]).
    pub fn lent(&self) -> bool {
        self.lent.is_some()
    }

    /// Whether [`Self::lend`] would lend: a developed picture up, larger
    /// than its stand-in would be.
    pub fn can_lend(&self) -> bool {
        self.lent.is_none()
            && self.developed().is_some_and(|s| {
                s.format() == LENT_FORMAT
                    && reduce::factor(s.width(), s.height(), STAND_IN_SIDE) > 1
            })
    }

    /// What the lend gives the card for the developed picture while
    /// lent, net of its stand-in; 0 while not.
    pub fn lent_bytes(&self) -> u64 {
        self.lent.as_ref().map_or(0, |lent| {
            let small = reduce::reduced_size(self.full.0, self.full.1, lent.factor);
            bytes_of(lent.size, 8).saturating_sub(bytes_of(small, 8))
        })
    }

    /// `texture`, a developed picture, read back to memory as the
    /// halves it went up from; none where it is not one, or the read
    /// back failed.
    pub fn read_halves(&self, texture: &gpu::Texture) -> Option<Halves> {
        if texture.format() != LENT_FORMAT {
            return None;
        }
        let texels = self
            .read_texels(texture)
            .inspect_err(|e| tracing::warn!("viewport: a picture's read back failed: {e:#}"))
            .ok()?;
        Some(Halves {
            width: texture.width(),
            height: texture.height(),
            pixels: texels,
        })
    }

    /// The whole factor what is drawn from the source's size goes up
    /// reduced by, `width` by `height` the picture's own: the lend's
    /// while lent, else the device's ([`reduce::factor`]).
    pub(super) fn source_factor(&self, width: u32, height: u32) -> u32 {
        match (&self.lent, self.stepped) {
            (Some(lent), _) => lent.factor,
            (None, Some((full, k))) if full == (width, height) => k,
            (None, _) => reduce::factor(width, height, self.most_side),
        }
    }

    /// A picture landing while lent, its texels at `size` as they would
    /// have gone up: kept in memory in the lent one's place, the next to
    /// go up, and drawn through its own stand-in.
    pub(super) fn lend_landed(&mut self, texels: Texels, size: (u32, u32)) {
        let more = reduce::factor(size.0, size.1, STAND_IN_SIDE);
        let already = self.factor_between(size, self.full);
        let stand_in = self.stand_in(texels.bytes(), size, more);
        self.lent = Some(Lent {
            texels,
            size,
            factor: already * more,
        });
        self.show_source(stand_in);
        self.detail_of = None;
    }

    /// A texture landing while lent, read into memory and let go
    /// ([`Self::lend_landed`]); false where its read back failed, and
    /// then the lend is over and the caller shows it as it is.
    pub(super) fn lend_texture(&mut self, texture: &gpu::Texture) -> bool {
        if texture.format() != LENT_FORMAT {
            return false;
        }
        match self.read_texels(texture) {
            Ok(texels) => {
                self.lend_landed(Texels::Made(texels), (texture.width(), texture.height()));
                true
            }
            Err(e) => {
                tracing::warn!("viewport: a picture landing while lent shown as it is: {e:#}");
                false
            }
        }
    }

    /// Put up again what [`Self::lend`] lent: the developed picture as
    /// it was read back, or the newest that landed meanwhile, and the
    /// masks' planes from `planes`, the ones it goes up with, at its
    /// size. False where nothing was lent.
    pub fn take_back(
        &mut self,
        planes: Option<&Arc<greycard_render::detail::DetailPlanes>>,
    ) -> bool {
        let Some(lent) = self.lent.take() else {
            return false;
        };
        // Up as a picture landing goes up: reduced further where the
        // card, likeliest full just after a loan, has no room for it,
        // and nothing shown past the floor, the planes not handed then.
        let full = self.full;
        let fits = reduce::factor(full.0, full.1, self.most_side);
        let by = self.factor_between(lent.size, full);
        let base: &[half::f16] = bytemuck::cast_slice(lent.texels.bytes());
        let up = self.step_up(full, fits, (base, lent.size, by), true);
        drop(lent.texels);
        self.reduced_said = None;
        self.forget_reduced();
        match up {
            Some((texture, more)) => {
                self.set_stepped(full, fits * more, more);
                self.show_source(Some(texture));
                self.set_detail(planes);
            }
            None => {
                self.set_stepped(full, fits, 1);
                self.show_developed(None, full);
            }
        }
        true
    }

    /// The lend over with nothing put up: a newer picture is about to
    /// land over it, and what was lent goes, with the planes and range
    /// sample that went up reduced for it. False where nothing was.
    pub fn take_back_replaced(&mut self) -> bool {
        let was = self.lent.take().is_some();
        if was {
            self.forget_reduced();
        }
        was
    }

    /// The lend over: the masks' planes and the range sample went up
    /// reduced with the stand-in, so the next of each goes up afresh at
    /// the picture's own size, even the same.
    fn forget_reduced(&mut self) {
        self.detail_of = None;
        if self.sample_of.is_some() {
            self.drop_sample();
        }
    }

    /// The stand-in of `texels`, a picture at `size`, reduced `more`
    /// times each way; none where the card has no room even for that,
    /// and nothing is shown while lent.
    fn stand_in(&self, texels: &[u8], size: (u32, u32), more: u32) -> Option<gpu::Texture> {
        let halves: &[half::f16] = bytemuck::cast_slice(texels);
        let reduced = reduce::halves::<4>(halves, size.0 as usize, size.1 as usize, more as usize);
        let (w, h) = reduce::reduced_size(size.0, size.1, more);
        self.developed_texture("developed stand-in", (w, h), &reduced, true)
            .inspect_err(|e| {
                tracing::warn!("viewport: no room on the card for the {w}x{h} stand-in ({e}); nothing shown while lent")
            })
            .ok()
    }

    /// `texture` the source, a stand-in or the picture again, of the
    /// picture's own size as it was; none shows nothing.
    fn show_source(&mut self, texture: Option<gpu::Texture>) {
        self.source = texture;
        self.encoded = false;
        self.wide_mean.forget();
        self.scopes.pixels = None;
        self.scopes.new_source();
        self.changed();
    }

    /// `texture`'s texels read back, row after row without padding, a
    /// band of rows at a time.
    pub(super) fn read_texels(&self, texture: &gpu::Texture) -> Result<Vec<half::f16>> {
        let (w, h) = (texture.width(), texture.height());
        let row = w * LENT_TEXEL;
        let padded =
            row.div_ceil(gpu::COPY_BYTES_PER_ROW_ALIGNMENT) * gpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let band = (BAND_BYTES / padded).max(1).min(h);
        let buffer = self.device.create_buffer(&gpu::BufferDescriptor {
            label: Some("lent picture"),
            size: u64::from(padded) * u64::from(band),
            usage: gpu::BufferUsages::COPY_DST | gpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut out = Vec::with_capacity(row as usize * h as usize / 2);
        for y in (0..h).step_by(band as usize) {
            let rows = band.min(h - y);
            let mut encoder = self
                .device
                .create_command_encoder(&gpu::CommandEncoderDescriptor {
                    label: Some("lent picture"),
                });
            encoder.copy_texture_to_buffer(
                gpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: 0,
                    origin: gpu::Origin3d { x: 0, y, z: 0 },
                    aspect: gpu::TextureAspect::All,
                },
                gpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: gpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(padded),
                        rows_per_image: Some(rows),
                    },
                },
                gpu::Extent3d {
                    width: w,
                    height: rows,
                    depth_or_array_layers: 1,
                },
            );
            self.queue.submit(Some(encoder.finish()));
            let slice = buffer.slice(..u64::from(padded) * u64::from(rows));
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(gpu::MapMode::Read, move |r| {
                let _ = tx.send(r);
            });
            crate::lost::poll(&self.device, gpu::PollType::wait_indefinitely())
                .map_err(anyhow::Error::msg)
                .context("waiting for the read back")?;
            rx.recv()
                .context("map callback")?
                .context("mapping the read back buffer")?;
            {
                let data = slice
                    .get_mapped_range()
                    .context("reading the read back buffer")?;
                for r in 0..rows {
                    let at = (r * padded) as usize;
                    out.extend(
                        data[at..at + row as usize]
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|b| half::f16::from_le_bytes(*b)),
                    );
                }
            }
            buffer.unmap();
        }
        Ok(out)
    }
}
