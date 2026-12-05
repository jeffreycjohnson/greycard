//! 8-bit values re-encoded from one monitor profile to another,
//! relative colorimetric: above all the interface's sRGB values for a
//! window tagged with the monitor's profile (a Mac's, the editor's
//! `layer_space`), which the window server reads through that profile
//! and shows as the light they had as sRGB. sRGB lies inside both
//! standards' gamuts, so only the rounding to the monitor's 8-bit
//! levels is lost there; a file's smaller gamut clips.
//!
//! Every pixel buffer the interface draws goes through this on the
//! window's thread, so it is made cheap: where both profiles are a
//! matrix and three curves, as the standards and nearly every display
//! profile are, a value is decoded by a table, taken through one 3x3
//! matrix, and encoded by a table over the light's bits as
//! a float, as fine near black as anywhere, in place and in one pass. Little
//! CMS reads the two profiles into that model and checks it; a profile
//! the model does not hold is left to Little CMS itself.

use anyhow::{Context, Result};
use lcms2::{Flags, Intent as Lcms, PixelFormat, Profile, ThreadContext, Transform};

use super::MonitorProfile;

/// An encoding table's entries go by the light's bits as an `f32`, its
/// exponent and its mantissa's first bits: a step a fixed fraction of
/// the light, as fine near black as anywhere, with no root to take.
/// Light under `FLOOR` is black in any monitor's curve.
const FLOOR: f32 = 1.0 / (1 << 24) as f32;
const SHIFT: u32 = 13;
const ENCODE_POINTS: usize = (((1.0f32).to_bits() - FLOOR.to_bits()) >> SHIFT) as usize + 1;

/// The model is kept where it lands every checked value on the level
/// Little CMS rounds to, or the next.
const MODEL_LEVELS: i32 = 1;

pub struct Reencode {
    how: How,
}

enum How {
    Tables(Box<Tables>),
    Lcms(Box<Cms>),
}

struct Cms {
    // Before the context, held for the transforms' life: a transform
    // is deleted through its context.
    rgb: Transform<u8, u8, ThreadContext>,
    rgba: Transform<u8, u8, ThreadContext>,
    _ctx: ThreadContext,
}

struct Tables {
    /// Each level's light, per channel, in the first profile.
    decode: [[f32; 256]; 3],
    /// From the first profile's light to the second's.
    matrix: [[f32; 3]; 3],
    /// The second profile's level for a light whose square root is at
    /// an entry, per channel, rounded as the encoded value rounds.
    encode: [[u8; ENCODE_POINTS]; 3],
}

impl Reencode {
    /// sRGB re-encoded for `monitor`; `None` where that changes no
    /// value, sRGB itself or a profile that is sRGB in all but name.
    pub fn srgb_to(monitor: &MonitorProfile) -> Result<Option<Self>> {
        Self::between(&MonitorProfile::Srgb, monitor)
    }

    /// `monitor`'s values re-encoded as sRGB, clipped to it.
    pub fn to_srgb(monitor: &MonitorProfile) -> Result<Option<Self>> {
        Self::between(monitor, &MonitorProfile::Srgb)
    }

    fn between(from: &MonitorProfile, to: &MonitorProfile) -> Result<Option<Self>> {
        Self::build(from, to, false)
    }

    /// As `between`, by Little CMS whatever the profiles where `lcms`.
    fn build(from: &MonitorProfile, to: &MonitorProfile, lcms: bool) -> Result<Option<Self>> {
        if from == to {
            return Ok(None);
        }
        let ctx = ThreadContext::new();
        let (a, b) = (from.profile(&ctx)?, to.profile(&ctx)?);
        let exact: Transform<[f64; 3], [f64; 3], ThreadContext> = Transform::new_flags_context(
            &ctx,
            &a,
            PixelFormat::RGB_DBL,
            &b,
            PixelFormat::RGB_DBL,
            Lcms::RelativeColorimetric,
            Flags::NO_OPTIMIZE,
        )
        .context("building the reference transform")?;
        let checks = checks();
        let input: Vec<[f64; 3]> = checks
            .iter()
            .map(|c| c.map(|v| f64::from(v) / 255.0))
            .collect();
        let mut wanted = vec![[0.0f64; 3]; input.len()];
        exact.transform_pixels(&input, &mut wanted);
        let wanted: Vec<[u8; 3]> = wanted
            .iter()
            .map(|c| c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8))
            .collect();
        let tables = Tables::new(&Model::of(&ctx, &a)?, &Model::of(&ctx, &b)?);
        let held = checks.iter().zip(&wanted).all(|(c, w)| {
            let mut px = *c;
            tables.straight(&mut px, 3);
            (0..3).all(|k| (i32::from(px[k]) - i32::from(w[k])).abs() <= MODEL_LEVELS)
        });
        let how = if held && !lcms {
            How::Tables(tables)
        } else {
            let make = |format| {
                Transform::new_flags_context(
                    &ctx,
                    &a,
                    format,
                    &b,
                    format,
                    Lcms::RelativeColorimetric,
                    Flags::COPY_ALPHA,
                )
                .context("building the interface's transform")
            };
            How::Lcms(Box::new(Cms {
                rgb: make(PixelFormat::RGB_8)?,
                rgba: make(PixelFormat::RGBA_8)?,
                _ctx: ctx,
            }))
        };
        let reencode = Self { how };
        // Nothing to do where no checked value moves.
        let still = checks.iter().all(|c| {
            let mut px = *c;
            reencode.straight(&mut px, 3);
            px == *c
        });
        Ok((!still).then_some(reencode))
    }

    /// Whether the matrix and the tables do it, not Little CMS.
    pub fn by_tables(&self) -> bool {
        matches!(self.how, How::Tables(_))
    }

    /// Straight (not premultiplied) RGB or RGBA, `bytes_per_pixel` 3
    /// or 4, in place; alpha is kept as it is.
    pub fn straight(&self, px: &mut [u8], bytes_per_pixel: usize) {
        match &self.how {
            How::Tables(t) => t.straight(px, bytes_per_pixel),
            How::Lcms(c) => match bytes_per_pixel {
                3 => c.rgb.transform_in_place(px),
                4 => c.rgba.transform_in_place(px),
                n => panic!("{n} bytes a pixel"),
            },
        }
    }

    /// Premultiplied RGBA in place: each pixel taken back to straight,
    /// re-encoded, and premultiplied again.
    pub fn premultiplied(&self, px: &mut [u8]) {
        if let How::Tables(t) = &self.how {
            return t.premultiplied(px);
        }
        for p in px.as_chunks_mut::<4>().0 {
            let a = u32::from(p[3]);
            match a {
                0 => {}
                255 => self.straight(p, 4),
                _ => {
                    for c in &mut p[..3] {
                        *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
                    }
                    self.straight(p, 4);
                    for c in &mut p[..3] {
                        *c = ((u32::from(*c) * a + 127) / 255) as u8;
                    }
                }
            }
        }
    }
}

impl Tables {
    fn new(from: &Model, to: &Model) -> Box<Self> {
        let mut t = Box::new(Tables {
            decode: [[0.0; 256]; 3],
            matrix: [[0.0; 3]; 3],
            encode: [[0; ENCODE_POINTS]; 3],
        });
        for c in 0..3 {
            for k in 0..256 {
                t.decode[c][k] = from.curve[c][2 * k] as f32;
            }
            // Level k's upper edge: the light half a level above it.
            let edges: Vec<f64> = (0..255).map(|k| to.curve[c][2 * k + 1]).collect();
            for (i, e) in t.encode[c].iter_mut().enumerate() {
                // The light at the middle of the entry's span.
                let bits = FLOOR.to_bits() + ((i as u32) << SHIFT) + (1 << (SHIFT - 1));
                let light = f64::from(f32::from_bits(bits));
                *e = edges.partition_point(|&edge| edge <= light) as u8;
            }
        }
        let m = mul(invert(to.colorants()), from.colorants());
        t.matrix = m.map(|row| row.map(|v| v as f32));
        t
    }

    fn straight(&self, px: &mut [u8], bytes_per_pixel: usize) {
        match bytes_per_pixel {
            3 => self.each::<3>(px, |_| None),
            4 => self.each::<4>(px, |_| None),
            n => panic!("{n} bytes a pixel"),
        }
    }

    /// Premultiplied RGBA: a partly covered pixel is taken back to
    /// straight first and premultiplied again after.
    fn premultiplied(&self, px: &mut [u8]) {
        self.each::<4>(px, |p| {
            let a = u32::from(p[3]);
            match a {
                0 => Some(()),
                255 => None,
                _ => {
                    let back = |c: u8| ((u32::from(c) * 255 + a / 2) / a).min(255) as u8;
                    let times = |c: u8| ((u32::from(c) * a + 127) / 255) as u8;
                    let mut s = [back(p[0]), back(p[1]), back(p[2])];
                    self.one(&mut s);
                    p[..3].copy_from_slice(&s.map(times));
                    Some(())
                }
            }
        });
    }

    /// Every pixel through `one`, unless `own` takes it.
    #[inline(always)]
    fn each<const N: usize>(&self, px: &mut [u8], own: impl Fn(&mut [u8]) -> Option<()>) {
        for p in px.as_chunks_mut::<N>().0 {
            if own(p).is_none() {
                self.one(p);
            }
        }
    }

    #[inline(always)]
    fn one(&self, p: &mut [u8]) {
        let [m0, m1, m2] = self.matrix;
        let at = |l: f32| ((l.clamp(FLOOR, 1.0).to_bits() - FLOOR.to_bits()) >> SHIFT) as usize;
        let r = self.decode[0][usize::from(p[0])];
        let g = self.decode[1][usize::from(p[1])];
        let b = self.decode[2][usize::from(p[2])];
        p[0] = self.encode[0][at(m0[0] * r + m0[1] * g + m0[2] * b)];
        p[1] = self.encode[1][at(m1[0] * r + m1[1] * g + m1[2] * b)];
        p[2] = self.encode[2][at(m2[0] * r + m2[1] * g + m2[2] * b)];
    }
}

/// A profile as a matrix and three curves, read through Little CMS:
/// each channel's light at every level and every half level between
/// (511 points), and its colorant, the XYZ of its full value.
struct Model {
    curve: [[f64; 511]; 3],
    colorant: [[f64; 3]; 3],
}

impl Model {
    fn of(ctx: &ThreadContext, profile: &Profile<ThreadContext>) -> Result<Self> {
        let xyz = Profile::new_xyz_context(ctx);
        let to_xyz: Transform<[f64; 3], [f64; 3], ThreadContext> = Transform::new_flags_context(
            ctx,
            profile,
            PixelFormat::RGB_DBL,
            &xyz,
            PixelFormat::XYZ_DBL,
            Lcms::RelativeColorimetric,
            Flags::NO_OPTIMIZE,
        )
        .context("reading a profile's colorants")?;
        let mut model = Model {
            curve: [[0.0; 511]; 3],
            colorant: [[0.0; 3]; 3],
        };
        for c in 0..3 {
            let ramp: Vec<[f64; 3]> = (0..511)
                .map(|j| {
                    let mut v = [0.0; 3];
                    v[c] = j as f64 / 510.0;
                    v
                })
                .collect();
            let mut out = vec![[0.0; 3]; ramp.len()];
            to_xyz.transform_pixels(&ramp, &mut out);
            let full = out[510];
            let norm = full.iter().map(|v| v * v).sum::<f64>();
            model.colorant[c] = full;
            for (j, x) in out.iter().enumerate() {
                model.curve[c][j] = (0..3).map(|k| x[k] * full[k]).sum::<f64>() / norm;
            }
        }
        Ok(model)
    }

    /// From linear RGB to XYZ: the colorants as columns.
    fn colorants(&self) -> [[f64; 3]; 3] {
        [0, 1, 2].map(|r| [0, 1, 2].map(|c| self.colorant[c][r]))
    }
}

fn mul(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    [0, 1, 2].map(|r| [0, 1, 2].map(|c| (0..3).map(|k| a[r][k] * b[k][c]).sum()))
}

fn invert(m: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let c = |r: usize, k: usize| {
        let (r1, r2, k1, k2) = ((r + 1) % 3, (r + 2) % 3, (k + 1) % 3, (k + 2) % 3);
        m[r1][k1] * m[r2][k2] - m[r1][k2] * m[r2][k1]
    };
    let det = m[0][0] * c(0, 0) + m[0][1] * c(0, 1) + m[0][2] * c(0, 2);
    [0, 1, 2].map(|r| [0, 1, 2].map(|k| c(k, r) / det))
}

/// The values the model is checked on and a change is looked for in:
/// a 17-point grid, every grey, and every level of each channel alone.
fn checks() -> Vec<[u8; 3]> {
    let step = |i: usize| ((i * 255 + 8) / 16) as u8;
    let mut v: Vec<[u8; 3]> = (0..17 * 17 * 17)
        .map(|i| [step(i % 17), step(i / 17 % 17), step(i / 289)])
        .collect();
    for l in 0..=255u8 {
        v.extend([[l; 3], [l, 0, 0], [0, l, 0], [0, 0, l]]);
    }
    v
}

#[cfg(test)]
mod tests;
