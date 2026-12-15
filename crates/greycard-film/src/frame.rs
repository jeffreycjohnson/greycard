//! A whole frame through the film: the per-pixel model's stages with
//! upstream's spatial and random passes between them, in upstream's
//! order.
//!
//! 1. Filming: the scene's linear exposure on the film, then the
//!    in-emulsion scatter and the halation on that linear light,
//!    then its log (`FilmingStage.expose`).
//! 2. Developing: the couplers' inhibition, spread by their diffusion,
//!    taken from the log exposure, and the density developed there
//!    (`develop`, `apply_density_correction_dir_couplers`); then the
//!    grain, layer by layer (`apply_grain`).
//! 3. Printing: the enlarger and the paper, per pixel.
//! 4. Scanning: the print's XYZ, the viewing glare added, to the output
//!    space, compressed, the scanner's unsharp mask, and the encoding
//!    (`ScanningStage.scan`).
//!
//! Sizes are microns on the film, from the frame's pixel pitch, except
//! where upstream gives them in pixels (the grain's last blur, the
//! glare's blur, the unsharp mask), which act at the scan's own
//! resolution.
//!
//! A frame can be rendered whole or a rectangle at a time: each stage
//! is computed over its rectangle grown by the reach of every pass
//! after it, every random number is a hash of the seed and the pixel's
//! place in the frame, and every pass's value at a pixel depends on
//! nothing but its sources, so a rectangle is bit for bit that part of
//! the whole frame, for any thread count.
//!
//! Ported from spektrafilm (https://github.com/andreavolpato/spektrafilm),
//! `src/spektrafilm/model/diffusion.py` (`apply_halation_um`,
//! `apply_unsharp_mask`), `model/couplers.py`
//! (`compute_exposure_correction_dir_couplers`, its diffusion),
//! `model/glare.py` (`add_glare`), `runtime/stages/filming.py`,
//! `runtime/stages/scanning.py` (`scan`, `_apply_blur_and_unsharp`),
//! `runtime/services/resize.py` (the pixel pitch), and
//! `runtime/params_schema.py` and `runtime/params_builder.py`
//! (`HalationParams`, `DirCouplersParams`, `ScannerParams`,
//! `_HALATION_PRESETS`), copyright 2026 Andrea Volpato,
//! GPL-3.0-or-later as the project's CITATION.cff states it.

use crate::Error;
use crate::curves;
use crate::grain::{self, GlareParams, GrainParams, Layer, Rng};
use crate::pack::{Antihalation, Pack, Polarity, Profile, Use};
use crate::pixel::{Model, Params, Path, log_exposure};
use crate::spatial::{Blur, Mixture, Plane, Rect, for_rows};

/// The largest linear exposure, either way, a spatial pass holds: far
/// past every curve's end, and summed by a blur still finite in f32.
pub const RAW_LIMIT: f64 = 1e30;

/// The pixel pitch range, µm, the passes take: a 35 mm frame from 360
/// kilopixels down to a few pixels.
pub const PIXEL_UM_RANGE: (f64, f64) = (0.05, 10_000.0);

/// The pixel pitch on the film of a frame `w` by `h` on a format whose
/// long edge is `format_mm`: upstream's `film_format_mm * 1000 /
/// max(h, w)`.
pub fn pixel_um(format_mm: f64, w: usize, h: usize) -> f64 {
    format_mm * 1000.0 / w.max(h).max(1) as f64
}

/// `HalationParams`, each per channel red, green, blue.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Halation {
    pub scatter_amount: f64,
    pub scatter_spatial_scale: f64,
    /// The scatter's Gaussian core, µm.
    pub scatter_core_um: [f64; 3],
    /// The scatter's exponential tail's decay constant, µm.
    pub scatter_tail_um: [f64; 3],
    pub scatter_tail_weight: [f64; 3],
    pub halation_amount: f64,
    pub halation_spatial_scale: f64,
    /// The back-reflection's total share.
    pub strength: [f64; 3],
    /// The first bounce's sigma, µm; the k-th's is √k times it.
    pub first_sigma_um: [f64; 3],
    pub bounces: u32,
    pub bounce_decay: f64,
    /// Divide by one plus the strength, so a flat field keeps its level.
    pub renormalize: bool,
}

impl Halation {
    /// Upstream's defaults with its preset for a stock's base and
    /// antihalation layer (`_HALATION_PRESETS`).
    pub fn for_film(p: &Profile) -> Self {
        let sigma = match p.use_ {
            Use::Still => 65.0,
            Use::Cine => 50.0,
        };
        let strength = match p.antihalation {
            Antihalation::Strong => [0.015, 0.005, 0.0],
            Antihalation::Weak => [0.08, 0.02, 0.0],
            Antihalation::No => [0.30, 0.10, 0.015],
        };
        Self {
            scatter_amount: 1.0,
            scatter_spatial_scale: 1.0,
            scatter_core_um: [2.2, 2.0, 1.6],
            scatter_tail_um: [9.3, 9.7, 9.1],
            scatter_tail_weight: [0.78, 0.65, 0.67],
            halation_amount: 1.0,
            halation_spatial_scale: 1.0,
            strength,
            first_sigma_um: [sigma; 3],
            bounces: 3,
            bounce_decay: 0.5,
            renormalize: true,
        }
    }
}

/// `DirCouplersParams`' diffusion: how far the inhibitors spread.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CouplerDiffusion {
    /// The Gaussian's sigma, µm.
    pub size_um: f64,
    /// The exponential tail's decay constant, µm.
    pub tail_um: f64,
    pub tail_weight: f64,
}

impl Default for CouplerDiffusion {
    fn default() -> Self {
        Self {
            size_um: 20.0,
            tail_um: 200.0,
            tail_weight: 0.06,
        }
    }
}

/// The spatial and random passes' settings. None is a pass off.
#[derive(Debug, Clone, PartialEq)]
pub struct SpatialParams {
    /// The frame's pixel pitch on the film, µm ([`pixel_um`]).
    pub pixel_um: f64,
    /// The edit's seed: the grain and the glare are its.
    pub seed: u64,
    pub halation: Option<Halation>,
    /// The couplers' diffusion (only with the couplers on in [`Params`]).
    pub coupler_diffusion: Option<CouplerDiffusion>,
    pub grain: Option<GrainParams>,
    /// The viewing glare; never on a film scanned without a print, as
    /// upstream.
    pub glare: Option<GlareParams>,
    /// `scanner.unsharp_mask`: its sigma, pixels, and amount.
    pub unsharp: Option<(f64, f64)>,
}

impl SpatialParams {
    /// Upstream's defaults for a stock at a pixel pitch.
    pub fn for_film(p: &Profile, pixel_um: f64, seed: u64) -> Self {
        Self {
            pixel_um,
            seed,
            halation: Some(Halation::for_film(p)),
            coupler_diffusion: Some(CouplerDiffusion::default()),
            grain: Some(GrainParams::default()),
            glare: Some(GlareParams::default()),
            unsharp: Some((0.7, 0.7)),
        }
    }

    /// Every pass off: the frame is the per-pixel model's.
    pub fn off(pixel_um: f64) -> Self {
        Self {
            pixel_um,
            seed: 0,
            halation: None,
            coupler_diffusion: None,
            grain: None,
            glare: None,
            unsharp: None,
        }
    }
}

/// A scene-linear RGB frame, or a scan: three f32 a pixel, rows first.
#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub w: usize,
    pub h: usize,
    pub data: Vec<f32>,
}

impl Image {
    pub fn new(w: usize, h: usize) -> Self {
        Self {
            w,
            h,
            data: vec![0.0; w * h * 3],
        }
    }

    pub fn at(&self, x: usize, y: usize) -> [f32; 3] {
        let i = (y * self.w + x) * 3;
        [self.data[i], self.data[i + 1], self.data[i + 2]]
    }
}

/// The halation resolved for a pitch: per channel, the scatter's
/// mixture and the bounces' mixture.
#[derive(Debug, Clone)]
struct HalationPlan {
    scatter: Option<(f64, [Mixture; 3])>,
    halo: Option<([f64; 3], [Mixture; 3], bool)>,
}

/// The grain resolved for a pitch and a film.
#[derive(Debug, Clone)]
struct GrainPlan {
    layers: [[Layer; 3]; 3],
    clouds: [[Blur; 3]; 3],
    /// Per channel, the axis the density is read on (the normalized
    /// curve, negated for a positive) and each sublayer's density.
    axis: [Vec<f64>; 3],
    sub: [[Vec<f64>; 3]; 3],
    positive: bool,
    micro: Option<(f64, Blur)>,
    density_min: [f64; 3],
    last: Blur,
}

/// A film, printed or scanned, with its spatial passes, for frames of
/// one pixel pitch.
#[derive(Debug, Clone)]
pub struct Film {
    model: Model,
    seed: u64,
    halation: Option<HalationPlan>,
    couplers: Option<Mixture>,
    grain: Option<GrainPlan>,
    glare: Option<(GlareParams, Blur)>,
    unsharp: Option<(Blur, f32)>,
}

fn check(sp: &SpatialParams) -> Result<(), Error> {
    let bad = |w: &str| Err(Error::Params(w.to_string()));
    let (lo, hi) = PIXEL_UM_RANGE;
    if !(sp.pixel_um >= lo && sp.pixel_um <= hi) {
        return Err(Error::Params(format!(
            "pixel_um is not a number from {lo} to {hi}"
        )));
    }
    let fin = |v: &[f64]| v.iter().all(|x| x.is_finite() && *x >= 0.0);
    if let Some(h) = &sp.halation {
        let ok = fin(&[
            h.scatter_amount,
            h.scatter_spatial_scale,
            h.halation_amount,
            h.halation_spatial_scale,
            h.bounce_decay,
        ]) && fin(&h.scatter_core_um)
            && fin(&h.scatter_tail_um)
            && fin(&h.scatter_tail_weight)
            && fin(&h.strength)
            && fin(&h.first_sigma_um)
            && h.bounces <= 16
            // Upstream describes the scatter as the share of the light
            // that scatters, blended with the identity, and its tail
            // weight as a share of an energy-keeping mixture: both are
            // shares, and past one they take light away from somewhere.
            // The halation amount, upstream's knob to push the effect
            // past its physical default, may go past one.
            && h.scatter_amount <= 1.0
            && h.scatter_tail_weight.iter().all(|w| *w <= 1.0);
        if !ok {
            return bad(
                "halation's settings are not numbers of zero or more (bounces up to 16, the scatter and its tail weights up to 1)",
            );
        }
    }
    // The couplers' tail weight is a share of a mixture too.
    if let Some(c) = &sp.coupler_diffusion
        && !(fin(&[c.size_um, c.tail_um, c.tail_weight]) && c.tail_weight <= 1.0)
    {
        return bad(
            "coupler_diffusion's settings are not numbers of zero or more (the tail weight up to 1)",
        );
    }
    if let Some(g) = &sp.grain {
        let ok = g.particle_area_um2 > 0.0
            && fin(&[
                g.particle_area_um2,
                g.blur,
                g.blur_dye_clouds,
                g.micro_structure.0,
                g.micro_structure.1,
            ])
            && g.particle_scale
                .iter()
                .chain(&g.particle_scale_layers)
                .all(|v| v.is_finite() && *v > 0.0)
            && fin(&g.density_min)
            && g.uniformity.iter().all(|u| (0.0..=1.0).contains(u));
        if !ok {
            return bad("grain's settings are not numbers it takes");
        }
    }
    if let Some(g) = &sp.glare
        && !fin(&[g.percent, g.roughness, g.blur])
    {
        return bad("glare's settings are not numbers of zero or more");
    }
    if let Some((s, a)) = sp.unsharp
        && !(fin(&[s]) && a.is_finite())
    {
        return bad("unsharp is not a sigma and an amount");
    }
    Ok(())
}

impl Film {
    /// `film` printed on `print` (or scanned, `params.scan_film`) from
    /// `pack`, with the spatial passes `spatial` asks for.
    pub fn new(
        pack: &Pack,
        film: &str,
        print: &str,
        params: &Params,
        spatial: &SpatialParams,
    ) -> Result<Self, Error> {
        let model = Model::new(pack, film, print, params)?;
        let profile = pack.profile(film).ok_or_else(|| Error::Stock {
            id: film.to_string(),
            why: "not in the pack".into(),
        })?;
        Self::with_model(model, profile, params, spatial)
    }

    /// The passes around a model already built (from a
    /// [`crate::parts::ModelCache`]), for its film's profile and the
    /// settings it was built with.
    pub fn with_model(
        model: Model,
        film: &Profile,
        params: &Params,
        sp: &SpatialParams,
    ) -> Result<Self, Error> {
        check(sp)?;
        let px = sp.pixel_um;
        let halation = sp.halation.as_ref().map(|h| {
            let s_scale = h.scatter_spatial_scale / px;
            let scatter = (h.scatter_amount > 0.0).then(|| {
                let mix: [Mixture; 3] = std::array::from_fn(|c| {
                    let w = h.scatter_tail_weight[c] as f32;
                    Mixture::blend(
                        1.0 - w,
                        &Mixture::gaussian(h.scatter_core_um[c] * s_scale),
                        w,
                        &Mixture::exponential(h.scatter_tail_um[c] * s_scale),
                    )
                });
                (h.scatter_amount, mix)
            });
            let a: [f64; 3] = h.strength.map(|v| v * h.halation_amount);
            let halo = (h.bounces >= 1 && a.iter().any(|v| *v > 0.0)).then(|| {
                let n = h.bounces;
                let decay: Vec<f64> = (0..n).map(|k| h.bounce_decay.powi(k as i32)).collect();
                let total: f64 = decay.iter().sum();
                let mix: [Mixture; 3] = std::array::from_fn(|c| {
                    let sigma = h.first_sigma_um[c] * h.halation_spatial_scale / px;
                    Mixture {
                        parts: (0..n as usize)
                            .map(|k| {
                                (
                                    (decay[k] / total) as f32,
                                    Blur::new(sigma * ((k + 1) as f64).sqrt()),
                                )
                            })
                            .collect(),
                    }
                });
                (a, mix, h.renormalize)
            });
            HalationPlan { scatter, halo }
        });
        let couplers = match (params.couplers, &sp.coupler_diffusion) {
            (true, Some(c)) if c.size_um > 0.0 => {
                let w = c.tail_weight as f32;
                Some(Mixture::blend(
                    1.0 - w,
                    &Mixture::gaussian(c.size_um / px),
                    w,
                    &Mixture::exponential(c.tail_um / px),
                ))
            }
            _ => None,
        };
        let grain = match &sp.grain {
            None => None,
            Some(g) => Some(grain_plan(film, g, px)?),
        };
        let glare = sp
            .glare
            .filter(|g| g.percent > 0.0 && !params.scan_film)
            .map(|g| (g, Blur::new(g.blur)));
        let unsharp = sp
            .unsharp
            .filter(|(s, a)| *s > 0.0 && *a > 0.0)
            .map(|(s, a)| (Blur::new(s), a as f32));
        Ok(Self {
            model,
            seed: sp.seed,
            halation,
            couplers,
            grain,
            glare,
            unsharp,
        })
    }

    pub fn model(&self) -> &Model {
        &self.model
    }

    /// The reach of each pass, pixels: the halation (scatter and
    /// bounces), the couplers' diffusion, the grain (clouds and last
    /// blur), the glare's blur, and the unsharp mask.
    pub fn reaches(&self) -> [usize; 5] {
        let h = self.halation.as_ref().map_or(0, |h| {
            let s = h
                .scatter
                .as_ref()
                .map_or(0, |(_, m)| m.iter().map(Mixture::reach).max().unwrap_or(0));
            let b = h.halo.as_ref().map_or(0, |(_, m, _)| {
                m.iter().map(Mixture::reach).max().unwrap_or(0)
            });
            s + b
        });
        let c = self.couplers.as_ref().map_or(0, Mixture::reach);
        let g = self.grain.as_ref().map_or(0, |g| {
            let clouds = g
                .clouds
                .iter()
                .flatten()
                .map(Blur::reach)
                .max()
                .unwrap_or(0);
            clouds + g.last.reach()
        });
        let gl = self.glare.as_ref().map_or(0, |(_, b)| b.reach());
        let u = self.unsharp.as_ref().map_or(0, |(b, _)| b.reach());
        [h, c, g, gl, u]
    }

    /// The scatter and halation alone, on the film's linear exposure
    /// (three planes covering `out` grown by the halation's reach), over
    /// `out` of a frame `fw` by `fh`: upstream's `apply_halation_um`.
    pub fn halation(
        &self,
        raw: &[Plane; 3],
        fw: usize,
        fh: usize,
        out: Rect,
        threads: usize,
    ) -> [Plane; 3] {
        match &self.halation {
            Some(h) => halate(h, raw, fw, fh, out, threads),
            None => crop3(raw, out),
        }
    }

    /// Developing the film's log exposure (three planes covering `out`
    /// grown by the couplers' and the grain's reach) into its density,
    /// the couplers' diffusion and the grain included, over `out`:
    /// upstream's `FilmingStage.develop`.
    pub fn develop(
        &self,
        log_e: &[Plane; 3],
        fw: usize,
        fh: usize,
        out: Rect,
        threads: usize,
    ) -> [Plane; 3] {
        self.develop_inner(log_e, fw, fh, out, threads, &mut |_| {})
    }

    fn develop_inner(
        &self,
        log_e: &[Plane; 3],
        fw: usize,
        fh: usize,
        out: Rect,
        threads: usize,
        lap: &mut dyn FnMut(&'static str),
    ) -> [Plane; 3] {
        let m = &self.model;
        let [_, _, rg, _, _] = self.reaches();
        let r2 = out.grow(rg, fw, fh);
        let density = match &self.couplers {
            Some(mix) => {
                let corr = map3(log_e, log_e[0].rect, threads, |l| m.coupler_correction(l));
                let spread: [Plane; 3] =
                    std::array::from_fn(|c| mix.apply(&corr[c], fw, fh, r2, threads));
                lap("couplers");
                map2(log_e, &spread, r2, threads, |l, c| {
                    m.develop_corrected(l, c)
                })
            }
            None => map3(log_e, r2, threads, |l| m.develop(l)),
        };
        lap("develop");
        let density = self.grain(&density, fw, fh, out, threads);
        lap("grain");
        density
    }

    /// The film's grain alone on its density (three planes covering
    /// `out` grown by the grain's reach), over `out`: upstream's
    /// `apply_grain`.
    pub fn grain(
        &self,
        density: &[Plane; 3],
        fw: usize,
        fh: usize,
        out: Rect,
        threads: usize,
    ) -> [Plane; 3] {
        match &self.grain {
            Some(g) => grainy(g, self.seed, density, fw, fh, out, threads),
            None => crop3(density, out),
        }
    }

    /// Printing and scanning the film's density (three planes covering
    /// `out` grown by the unsharp mask's reach) into the output, over
    /// `out`: the enlarger and the paper, the scan's XYZ, the glare, the
    /// output conversion and compression, the unsharp mask, and the
    /// encoding (`PrintingStage` and `ScanningStage`).
    pub fn scan(
        &self,
        density: &[Plane; 3],
        fw: usize,
        fh: usize,
        out: Rect,
        path: Path,
        threads: usize,
    ) -> [Plane; 3] {
        self.scan_inner(density, fw, fh, out, path, threads, &mut |_| {})
    }

    #[allow(clippy::too_many_arguments)]
    fn scan_inner(
        &self,
        density: &[Plane; 3],
        fw: usize,
        fh: usize,
        out: Rect,
        path: Path,
        threads: usize,
        lap: &mut dyn FnMut(&'static str),
    ) -> [Plane; 3] {
        let m = &self.model;
        let [_, _, _, _, ru] = self.reaches();
        let grown = out.grow(ru, fw, fh);
        // The folded scanner ends in the output, compressed and encoded:
        // the glare, which upstream adds to the scan's XYZ, is added
        // there as the viewing white's linear output RGB times its share
        // (after the compression, not before), which keeps it within the
        // fold's own error (see the test); so only an encoded output, or
        // an unsharp mask before an encoding, needs the table path.
        let folded = path == Path::Folded && m.is_folded() && !m.encodes();
        let scan_path = if path == Path::Folded && !folded {
            Path::Table
        } else {
            path
        };
        let printed = m.is_printed();
        let print_density = |d: [f64; 3]| {
            if printed {
                m.develop_print(m.enlarge(d, scan_path))
            } else {
                d
            }
        };
        let glare_field = |at: Rect| {
            self.glare.as_ref().map(|(g, blur)| {
                let wider = at.grow(blur.reach(), fw, fh);
                let key = Rng::key(self.seed, grain::stream::GLARE);
                let field = map1(wider, threads, |x, y| g.sample(&mut Rng::keyed(key, x, y)));
                blur.apply(&field, fw, fh, at, threads)
            })
        };
        let add = |planes: &mut [Plane; 3], field: &Plane, white: [f64; 3]| {
            for (c, plane) in planes.iter_mut().enumerate() {
                for (v, f) in crate::spatial::live(&mut plane.data)
                    .iter_mut()
                    .zip(&field.data)
                {
                    *v += f * white[c] as f32;
                }
            }
        };
        let rgb = if folded {
            let mut rgb = map3(density, grown, threads, |d| {
                m.scan(print_density(d), Path::Folded)
            });
            lap("print and scan");
            if let Some(field) = glare_field(grown) {
                add(&mut rgb, &field, m.xyz_to_output(m.view_xyz()));
            }
            lap("glare");
            rgb
        } else {
            let mut xyz = map3(density, grown, threads, |d| {
                m.scan_xyz(print_density(d), scan_path)
            });
            lap("print and scan");
            if let Some(field) = glare_field(grown) {
                add(&mut xyz, &field, m.view_xyz());
            }
            lap("glare");
            let rgb = map3(&xyz, grown, threads, |v| m.compress(m.xyz_to_output(v)));
            lap("output");
            rgb
        };
        let rgb = match &self.unsharp {
            Some((blur, amount)) => std::array::from_fn(|c| {
                let b = blur.apply(&rgb[c], fw, fh, out, threads);
                let mut o = rgb[c].crop(out);
                for (v, bv) in crate::spatial::live(&mut o.data).iter_mut().zip(&b.data) {
                    *v += amount * (*v - bv);
                }
                o
            }),
            None => crop3(&rgb, out),
        };
        let rgb = if folded {
            rgb
        } else {
            map3(&rgb, out, threads, |v| m.encode(v))
        };
        lap("unsharp and encode");
        rgb
    }

    /// The whole frame's scan.
    pub fn render(&self, img: &Image, path: Path, threads: usize) -> Image {
        self.render_rect(img, Rect::new(0, 0, img.w, img.h), path, threads)
    }

    /// The scan of a rectangle of the frame, the rectangle held to the
    /// frame first (so the result may be smaller than `rect`): bit for
    /// bit that part of [`Film::render`]. A short `img.data` reads as
    /// black.
    pub fn render_rect(&self, img: &Image, rect: Rect, path: Path, threads: usize) -> Image {
        let (out, times) = self.render_rect_timed(img, rect, path, threads);
        log::debug!("film frame {}x{} at {rect:?}: {times:?}", img.w, img.h);
        out
    }

    /// [`Film::render_rect`] that stops once `stop` is raised: each
    /// pass checks it before every row, so the render ends within a
    /// row of each thread's after it goes up; none then, and the
    /// picture it was making is dropped. Bit for bit
    /// [`Film::render_rect`] when it is never raised.
    pub fn render_rect_until(
        &self,
        img: &Image,
        rect: Rect,
        path: Path,
        threads: usize,
        stop: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Option<Image> {
        let out = crate::spatial::until(stop, || self.render_rect(img, rect, path, threads));
        (!stop.load(std::sync::atomic::Ordering::SeqCst)).then_some(out)
    }

    /// [`Film::render_rect`] and how long each stage took: exposing,
    /// halation, the couplers, developing, the grain, printing and the
    /// scan's XYZ, the glare, the output conversion, the unsharp mask,
    /// and the encoding.
    pub fn render_rect_timed(
        &self,
        img: &Image,
        rect: Rect,
        path: Path,
        threads: usize,
    ) -> (Image, Vec<(&'static str, std::time::Duration)>) {
        let mut times = Vec::new();
        let mut clock = std::time::Instant::now();
        let mut lap = |name: &'static str| {
            let now = std::time::Instant::now();
            times.push((name, now - clock));
            clock = now;
        };
        let (fw, fh) = (img.w, img.h);
        let r5 = rect.grow(0, fw, fh);
        let [rh, rc, rg, _, ru] = self.reaches();
        let r4 = r5.grow(ru, fw, fh);
        let r1 = r4.grow(rg + rc, fw, fh);
        let r0 = r1.grow(rh, fw, fh);
        let m = &self.model;

        // Filming.
        let raw = map_pixels(r0, threads, |x, y| {
            let i = (y * fw + x) * 3;
            let px = match img.data.get(i..i + 3) {
                Some(p) => [p[0] as f64, p[1] as f64, p[2] as f64],
                None => [0.0; 3],
            };
            m.expose_raw(px).map(|v| hold(v, RAW_LIMIT))
        });
        lap("expose");
        let raw = match &self.halation {
            Some(h) => halate(h, &raw, fw, fh, r1, threads),
            None => crop3(&raw, r1),
        };
        lap("halation");

        // Developing.
        let log_e = map3(&raw, r1, threads, log_exposure);
        let density = self.develop_inner(&log_e, fw, fh, r4, threads, &mut lap);

        // Printing and scanning.
        let rgb = self.scan_inner(&density, fw, fh, r5, path, threads, &mut lap);
        let mut out = Image::new(r5.w, r5.h);
        if crate::spatial::stopped() {
            return (out, times);
        }
        for (i, px) in out.data.chunks_mut(3).enumerate() {
            for c in 0..3 {
                px[c] = rgb[c].data[i];
            }
        }
        (out, times)
    }
}

fn hold(v: f64, limit: f64) -> f64 {
    if v.is_nan() {
        0.0
    } else {
        v.clamp(-limit, limit)
    }
}

fn grain_plan(film: &Profile, g: &GrainParams, px: f64) -> Result<GrainPlan, Error> {
    let Some(sub_curves) = &film.density_curves_layers else {
        return Err(Error::Stock {
            id: film.id.clone(),
            why: "no sublayer curves for the grain".into(),
        });
    };
    let norm = curves::normalized(&film.density_curves);
    let positive = film.polarity == Polarity::Positive;
    let sign = if positive { -1.0 } else { 1.0 };
    let axis: [Vec<f64>; 3] = std::array::from_fn(|c| norm.iter().map(|r| sign * r[c]).collect());
    let sub: [[Vec<f64>; 3]; 3] = std::array::from_fn(|sl| {
        std::array::from_fn(|c| sub_curves.iter().map(|r| r[sl][c]).collect())
    });
    let dmax: [[f64; 3]; 3] = std::array::from_fn(|sl| {
        std::array::from_fn(|c| {
            sub[sl][c]
                .iter()
                .copied()
                .filter(|v| !v.is_nan())
                .fold(f64::NEG_INFINITY, f64::max)
        })
    });
    let fine = dmax.iter().flatten().all(|v| v.is_finite() && *v > 0.0);
    if !fine {
        return Err(Error::Stock {
            id: film.id.clone(),
            why: "a sublayer curve has no positive maximum".into(),
        });
    }
    let layers = grain::layers(dmax, g, px);
    let clouds =
        std::array::from_fn(|sl| std::array::from_fn(|c| Blur::new(layers[sl][c].cloud_sigma)));
    let (ms, mb) = grain::micro_structure(g, px);
    Ok(GrainPlan {
        layers,
        clouds,
        axis,
        sub,
        positive,
        micro: (ms > 0.0).then(|| (ms, Blur::new(mb))),
        density_min: g.density_min,
        last: Blur::new(g.blur),
    })
}

/// Scatter and halation on the linear exposure, over `out`.
fn halate(
    h: &HalationPlan,
    raw: &[Plane; 3],
    fw: usize,
    fh: usize,
    out: Rect,
    threads: usize,
) -> [Plane; 3] {
    std::array::from_fn(|c| {
        let halo_reach = h.halo.as_ref().map_or(0, |(_, m, _)| m[c].reach());
        let mid = out.grow(halo_reach, fw, fh);
        let e0 = raw[c].crop(mid);
        let e1 = match &h.scatter {
            Some((s, mix)) => {
                let scattered = mix[c].apply(&raw[c], fw, fh, mid, threads);
                let s = *s as f32;
                let mut e = e0;
                for (v, sc) in crate::spatial::live(&mut e.data)
                    .iter_mut()
                    .zip(&scattered.data)
                {
                    *v = (1.0 - s) * *v + s * sc;
                }
                e
            }
            None => e0,
        };
        match &h.halo {
            Some((a, mix, renorm)) if a[c] > 0.0 => {
                let blur = mix[c].apply(&e1, fw, fh, out, threads);
                let a = a[c] as f32;
                let mut e = e1.crop(out);
                for (v, b) in crate::spatial::live(&mut e.data).iter_mut().zip(&blur.data) {
                    *v += a * b;
                    if *renorm {
                        *v /= 1.0 + a;
                    }
                }
                e
            }
            _ => e1.crop(out),
        }
    })
}

/// The grain on the film's density, over `out`.
fn grainy(
    g: &GrainPlan,
    seed: u64,
    density: &[Plane; 3],
    fw: usize,
    fh: usize,
    out: Rect,
    threads: usize,
) -> [Plane; 3] {
    let mid = out.grow(g.last.reach(), fw, fh);
    std::array::from_fn(|c| {
        // The three sublayers' grains at once: the density's place on
        // its curve found once for all three.
        let reach = (0..3).map(|sl| g.clouds[sl][c].reach()).max().unwrap_or(0);
        let at = mid.grow(reach, fw, fh);
        let sign = if g.positive { -1.0 } else { 1.0 };
        let keys: [u32; 3] = std::array::from_fn(|sl| {
            Rng::key(seed, grain::stream::GRAIN + 3 * c as u32 + sl as u32)
        });
        let particles = map_pixels(at, threads, |x, y| {
            let place = Place::on(sign * density[c].at(x, y) as f64, &g.axis[c]);
            std::array::from_fn(|sl| {
                let share = place.read(&g.sub[sl][c]);
                g.layers[sl][c].sample(share, &mut Rng::keyed(keys[sl], x, y))
            })
        });
        let mut sum = Plane::zeros(mid);
        for (sl, p) in particles.iter().enumerate() {
            let blurred = g.clouds[sl][c].apply(p, fw, fh, mid, threads);
            for (s, v) in crate::spatial::live(&mut sum.data)
                .iter_mut()
                .zip(&blurred.data)
            {
                *s += v;
            }
        }
        if let Some((sigma, blur)) = &g.micro {
            let at = mid.grow(blur.reach(), fw, fh);
            let key = Rng::key(seed, grain::stream::MICRO + c as u32);
            let field = map1(at, threads, |x, y| {
                Rng::keyed(key, x, y).lognormal(1.0, *sigma)
            });
            let field = blur.apply(&field, fw, fh, mid, threads);
            for (s, f) in crate::spatial::live(&mut sum.data)
                .iter_mut()
                .zip(&field.data)
            {
                *s *= f;
            }
        }
        let dmin = g.density_min[c] as f32;
        for s in crate::spatial::live(&mut sum.data).iter_mut() {
            *s -= dmin;
        }
        g.last.apply(&sum, fw, fh, out, threads)
    })
}

/// Where a value lies on an increasing axis, to read several curves
/// over it: [`curves::interp`]'s answer, its search made once.
enum Place {
    Nan,
    At(usize),
    Between(usize, f64),
}

impl Place {
    fn on(x: f64, xs: &[f64]) -> Self {
        let k = xs.len();
        if x.is_nan() || k == 0 {
            return Self::Nan;
        }
        if x <= xs[0] {
            return Self::At(0);
        }
        if x >= xs[k - 1] {
            return Self::At(k - 1);
        }
        let idx = xs.partition_point(|v| *v <= x);
        if idx == 0 || idx >= k {
            return Self::Nan;
        }
        let lo = idx - 1;
        let dx = xs[lo + 1] - xs[lo];
        let inv = if dx != 0.0 { 1.0 / dx } else { 0.0 };
        Self::Between(lo, (x - xs[lo]) * inv)
    }

    fn read(&self, ys: &[f64]) -> f64 {
        match *self {
            Self::Nan => f64::NAN,
            Self::At(i) => ys.get(i).copied().unwrap_or(f64::NAN),
            Self::Between(lo, t) => match (ys.get(lo), ys.get(lo + 1)) {
                (Some(a), Some(b)) => a + t * (b - a),
                _ => f64::NAN,
            },
        }
    }
}

fn crop3(p: &[Plane; 3], r: Rect) -> [Plane; 3] {
    std::array::from_fn(|c| p[c].crop(r))
}

/// One plane over `rect`, `f(x, y)` a pixel.
fn map1(rect: Rect, threads: usize, f: impl Fn(usize, usize) -> f64 + Sync) -> Plane {
    let mut p = Plane::zeros(rect);
    for_rows(&mut p, threads, |y, row| {
        for (i, v) in row.iter_mut().enumerate() {
            *v = f(rect.x + i, y) as f32;
        }
    });
    p
}

/// Three planes over `rect`, `f(x, y)` a pixel, rows across threads.
fn map_pixels(
    rect: Rect,
    threads: usize,
    f: impl Fn(usize, usize) -> [f64; 3] + Sync,
) -> [Plane; 3] {
    let mut inter = Plane::zeros(Rect::new(0, rect.y, rect.w * 3, rect.h));
    for_rows(&mut inter, threads, |y, row| {
        for (i, px) in row.chunks_mut(3).enumerate() {
            let v = f(rect.x + i, y);
            for c in 0..3 {
                px[c] = v[c] as f32;
            }
        }
    });
    // Stopped: the planes are not to be used, and not worth the copy.
    if crate::spatial::stopped() {
        return std::array::from_fn(|_| Plane::zeros(rect));
    }
    std::array::from_fn(|c| Plane {
        rect,
        data: inter.data.iter().skip(c).step_by(3).copied().collect(),
    })
}

fn get3(p: &[Plane; 3], x: usize, y: usize) -> [f64; 3] {
    std::array::from_fn(|c| p[c].at(x, y) as f64)
}

fn map3(
    p: &[Plane; 3],
    rect: Rect,
    threads: usize,
    f: impl Fn([f64; 3]) -> [f64; 3] + Sync,
) -> [Plane; 3] {
    map_pixels(rect, threads, |x, y| f(get3(p, x, y)))
}

fn map2(
    a: &[Plane; 3],
    b: &[Plane; 3],
    rect: Rect,
    threads: usize,
    f: impl Fn([f64; 3], [f64; 3]) -> [f64; 3] + Sync,
) -> [Plane; 3] {
    map_pixels(rect, threads, |x, y| f(get3(a, x, y), get3(b, x, y)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pixel::tests::synthetic_pack;

    /// The synthetic pack with sublayer curves: each dye's normalized
    /// curve split 0.5, 0.3, and 0.2 among its sublayers.
    fn pack() -> Pack {
        let mut pack = synthetic_pack();
        let film = pack.profiles.get_mut("test_film").unwrap();
        let norm = curves::normalized(&film.density_curves);
        film.density_curves_layers = Some(
            norm.iter()
                .map(|r| [0.5, 0.3, 0.2].map(|f| r.map(|v| v * f)))
                .collect(),
        );
        pack
    }

    fn film(sp: &SpatialParams) -> Film {
        Film::new(&pack(), "test_film", "test_paper", &Params::new(), sp).unwrap()
    }

    fn defaults(pixel_um: f64) -> SpatialParams {
        let pack = pack();
        SpatialParams::for_film(&pack.profiles["test_film"], pixel_um, 42)
    }

    /// A frame with a gradient, a dark corner, and a bright lamp.
    fn scene(w: usize, h: usize) -> Image {
        let mut img = Image::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 3;
                let g = 0.01 + 0.4 * x as f32 / w as f32;
                img.data[i] = g;
                img.data[i + 1] = g * (0.5 + y as f32 / h as f32);
                img.data[i + 2] = 0.2;
                if (x as i64 - w as i64 / 2).abs() < 3 && (y as i64 - h as i64 / 3).abs() < 3 {
                    img.data[i..i + 3].copy_from_slice(&[40.0, 30.0, 20.0]);
                }
            }
        }
        img
    }

    #[test]
    fn with_every_pass_off_the_frame_is_the_pixel_model() {
        let f = film(&SpatialParams::off(6.0));
        let img = scene(23, 17);
        let out = f.render(&img, Path::Table, 3);
        for y in 0..17 {
            for x in 0..23 {
                let p = img.at(x, y).map(f64::from);
                let want = f.model().render(p, Path::Table);
                let got = out.at(x, y);
                for c in 0..3 {
                    // f32 between the stages.
                    assert!(
                        (got[c] as f64 - want[c]).abs() < 2e-5,
                        "{x} {y}: {got:?} {want:?}"
                    );
                }
            }
        }
    }

    /// A render never stopped is the render to the bit; one whose flag
    /// goes up part way ends there, with nothing, every pass after the
    /// raise skipping its rows; and the flag is the render's alone.
    #[test]
    fn a_render_stops_when_its_flag_goes_up() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        let f = film(&defaults(30.0));
        let img = scene(61, 45);
        let rect = Rect::new(0, 0, 61, 45);
        let whole = f.render_rect(&img, rect, Path::Table, 3);
        let down = Arc::new(AtomicBool::new(false));
        let out = f.render_rect_until(&img, rect, Path::Table, 3, &down);
        assert_eq!(out.as_ref(), Some(&whole));
        // Raised before it starts: nothing, and no row is run.
        let up = Arc::new(AtomicBool::new(true));
        assert!(
            f.render_rect_until(&img, rect, Path::Table, 3, &up)
                .is_none()
        );
        let rows = AtomicUsize::new(0);
        let mut p = Plane::zeros(Rect::new(0, 0, 4, 64));
        crate::spatial::until(&up, || {
            crate::spatial::for_rows(&mut p, 4, |_, _| {
                rows.fetch_add(1, Ordering::Relaxed);
            })
        });
        assert_eq!(rows.load(Ordering::Relaxed), 0);
        // Raised by a row part way: the rest of the pass is skipped,
        // and so is every pass after it on the thread.
        let flag = Arc::new(AtomicBool::new(false));
        let mut p = Plane::zeros(Rect::new(0, 0, 4, 64));
        crate::spatial::until(&flag, || {
            crate::spatial::for_rows(&mut p, 1, |y, _| {
                rows.fetch_add(1, Ordering::Relaxed);
                if y == 9 {
                    flag.store(true, Ordering::Relaxed);
                }
            });
            crate::spatial::for_rows(&mut p, 2, |_, _| {
                rows.fetch_add(1, Ordering::Relaxed);
            });
        });
        assert_eq!(rows.load(Ordering::Relaxed), 10);
        // Outside it, the thread's passes run whole again.
        assert_eq!(f.render_rect(&img, rect, Path::Table, 3), whole);
    }

    #[test]
    fn tiles_and_threads_give_the_whole_frame_bit_for_bit() {
        let f = film(&defaults(30.0));
        let (w, h) = (61, 45);
        let img = scene(w, h);
        let whole = f.render(&img, Path::Table, 4);
        assert!(whole.data.iter().all(|v| v.is_finite()));
        assert_eq!(f.render(&img, Path::Table, 1), whole);
        for (tw, th, threads) in [(16, 16, 1), (25, 9, 3), (61, 1, 2), (7, 45, 5)] {
            let mut y = 0;
            while y < h {
                let mut x = 0;
                while x < w {
                    let r = Rect::new(x, y, tw.min(w - x), th.min(h - y));
                    let tile = f.render_rect(&img, r, Path::Table, threads);
                    for ty in 0..r.h {
                        for tx in 0..r.w {
                            assert_eq!(
                                tile.at(tx, ty),
                                whole.at(r.x + tx, r.y + ty),
                                "{r:?} at {tx} {ty}"
                            );
                        }
                    }
                    x += tw;
                }
                y += th;
            }
        }
    }

    #[test]
    fn the_seed_moves_the_grain_and_only_the_grain() {
        let img = scene(20, 20);
        let a = film(&defaults(6.0)).render(&img, Path::Table, 2);
        let b = film(&SpatialParams {
            seed: 43,
            ..defaults(6.0)
        })
        .render(&img, Path::Table, 2);
        assert_ne!(a, b);
        let mut quiet = defaults(6.0);
        quiet.grain = None;
        quiet.glare = None;
        let c = film(&quiet).render(&img, Path::Table, 2);
        let d = film(&SpatialParams { seed: 43, ..quiet }).render(&img, Path::Table, 2);
        assert_eq!(c, d);
    }

    #[test]
    fn an_impulse_keeps_its_energy_and_glows_as_the_bounces_say() {
        let px = 5.0;
        let mut sp = SpatialParams::off(px);
        let mut h = Halation::for_film(&pack().profiles["test_film"]);
        h.strength = [0.3, 0.1, 0.0];
        sp.halation = Some(h);
        let f = film(&sp);
        let plan = f.halation.as_ref().unwrap();
        let n = 201;
        let frame = Rect::new(0, 0, n, n);
        let mut raw: [Plane; 3] = std::array::from_fn(|_| Plane::zeros(frame));
        for p in raw.iter_mut() {
            p.data[100 * n + 100] = 1.0;
        }
        let out = halate(plan, &raw, n, n, frame, 3);
        for (c, plane) in out.iter().enumerate() {
            let total: f64 = plane.data.iter().map(|v| *v as f64).sum();
            assert!((total - 1.0).abs() < 2e-3, "channel {c}: {total}");
        }
        // Far from the scatter's reach, the red glow is the bounces':
        // a / (1 + a) times sum w_k K_k(r) K_k(0), K_k upstream's
        // recursive blur along one axis at sigma sqrt k (separable).
        let a = 0.3;
        let sigma = h.first_sigma_um[0] / px;
        let w = [4.0 / 7.0, 2.0 / 7.0, 1.0 / 7.0];
        for r in [20usize, 30, 40] {
            let want: f64 = (0..3)
                .map(|k| {
                    let kern = crate::spatial::kernel_recursive(sigma * ((k + 1) as f64).sqrt());
                    let c = kern.len() / 2;
                    let at = |d: usize| kern.get(c + d).map_or(0.0, |v| *v as f64);
                    w[k] * at(r) * at(0)
                })
                .sum::<f64>()
                * a
                / (1.0 + a);
            let got = out[0].data[100 * n + 100 + r] as f64;
            assert!((got / want - 1.0).abs() < 0.08, "r {r}: {got} vs {want}");
        }
        // Blue has no halation, only the scatter: nothing out there.
        assert!(out[2].data[100 * n + 140] < 1e-7);
    }

    #[test]
    fn halation_is_the_same_on_the_film_at_half_resolution() {
        let mut sp = SpatialParams::off(4.0);
        let mut h = Halation::for_film(&pack().profiles["test_film"]);
        h.strength = [0.3, 0.1, 0.02];
        sp.halation = Some(h);
        let full = film(&sp);
        let half = film(&SpatialParams {
            pixel_um: 8.0,
            ..sp
        });
        let n = 160;
        let frame = Rect::new(0, 0, n, n);
        let mut raw: [Plane; 3] = std::array::from_fn(|_| Plane::zeros(frame));
        for p in raw.iter_mut() {
            for y in 60..68 {
                for x in 70..78 {
                    p.data[y * n + x] = 100.0;
                }
            }
            for y in 0..n {
                for x in 120..n {
                    p.data[y * n + x] = 1.0;
                }
            }
        }
        let m = n / 2;
        let down = |p: &Plane| {
            let mut d = Plane::zeros(Rect::new(0, 0, m, m));
            for y in 0..m {
                for x in 0..m {
                    let s: f32 = [(0, 0), (1, 0), (0, 1), (1, 1)]
                        .iter()
                        .map(|(i, j)| p.data[(2 * y + j) * n + 2 * x + i])
                        .sum();
                    d.data[y * m + x] = s / 4.0;
                }
            }
            d
        };
        let a = halate(full.halation.as_ref().unwrap(), &raw, n, n, frame, 4);
        let small: [Plane; 3] = std::array::from_fn(|c| down(&raw[c]));
        let b = halate(
            half.halation.as_ref().unwrap(),
            &small,
            m,
            m,
            Rect::new(0, 0, m, m),
            4,
        );
        for c in 0..3 {
            let a = down(&a[c]);
            // Past the scatter's reach (ten half-resolution pixels from
            // the lamp and the edge) the glow is the bounces', and agrees
            // to half a percent of the glow beside the lamp (5.4e-3
            // measured). Within it, relative to the glow there or a
            // hundredth of the peak, past the ring of pixels touching the
            // sources, up to 45% (measured, blue): upstream's blur changes
            // shape at 3 pixels (a truncated Gaussian under, its
            // recursion's heavy tail over), and the scatter's tail has
            // Gaussians of 3 to 4 pixels at the fine pitch that are under
            // 2 at the coarse one, so near a source upstream's own
            // halation is not scale-free; ours follows it.
            let peak = b[c].data[32 * m + 41];
            let (mut far, mut near) = (0.0f32, 0.0f32);
            for y in 0..m {
                for x in 0..m {
                    let (ga, gb) = (a.data[y * m + x], b[c].data[y * m + x]);
                    // The lamp is 30..34 by 35..39, the edge at 60; their
                    // pixels and the ring beside them are left out.
                    let (x, y) = (x as i64, y as i64);
                    let dl = (30 - y).max(y - 33).max(35 - x).max(x - 38);
                    let de = (60 - x).max(x - 59);
                    if dl <= 1 || de <= 1 {
                        continue;
                    }
                    if dl > 10 && de > 10 {
                        far = far.max((ga - gb).abs());
                    } else {
                        near = near.max((ga - gb).abs() / gb.abs().max(0.01 * peak));
                    }
                }
            }
            eprintln!("channel {c}: far {far:.2e} of a peak {peak:.3}, near {near:.3}");
            assert!(far < 7e-3 * peak, "channel {c}: {far} against {peak}");
            assert!(near < 0.5, "channel {c}: near the sources {near}");
        }
    }

    fn flat(rect: Rect, d: [f32; 3]) -> [Plane; 3] {
        std::array::from_fn(|c| Plane {
            rect,
            data: vec![d[c]; rect.len()],
        })
    }

    fn stats(v: &[f32]) -> (f64, f64) {
        let n = v.len() as f64;
        let m = v.iter().map(|x| *x as f64).sum::<f64>() / n;
        (
            m,
            v.iter().map(|x| (*x as f64 - m).powi(2)).sum::<f64>() / (n - 1.0),
        )
    }

    #[test]
    fn the_grain_keeps_the_density_and_meets_its_variance_law() {
        let pack = pack();
        let p = &pack.profiles["test_film"];
        let g = GrainParams {
            blur: 0.0,
            blur_dye_clouds: 0.0,
            ..GrainParams::default()
        };
        let plan = grain_plan(p, &g, 6.0).unwrap();
        let (w, h) = (300, 200);
        let rect = Rect::new(0, 0, w, h);
        for d in [0.2f32, 0.8, 1.6] {
            let out = grainy(&plan, 7, &flat(rect, [d; 3]), w, h, rect, 4);
            for c in 0..3 {
                let (m, var) = stats(&out[c].data);
                let share = |sl: usize| curves::interp(d as f64, &plan.axis[c], &plan.sub[sl][c]);
                let want_m: f64 = (0..3)
                    .map(|sl| plan.layers[sl][c].mean(share(sl)))
                    .sum::<f64>()
                    - g.density_min[c];
                let want_v: f64 = (0..3)
                    .map(|sl| plan.layers[sl][c].variance(share(sl)))
                    .sum();
                assert!(
                    (m - want_m).abs() < 0.01 * want_m,
                    "{d} {c}: mean {m} vs {want_m}"
                );
                assert!((m - d as f64).abs() < 0.02 * d as f64, "{d} {c}: mean {m}");
                assert!(
                    (var / want_v - 1.0).abs() < 0.04,
                    "{d} {c}: var {var} vs {want_v}"
                );
            }
        }
    }

    /// The variances of `b`-pixel block means of a plane `size` wide.
    fn block_variance(p: &Plane, size: usize, b: usize) -> f64 {
        let k = size / b;
        let means: Vec<f32> = (0..k * k)
            .map(|i| {
                let (bx, by) = (i % k, i / k);
                let mut s = 0.0f32;
                for y in 0..b {
                    for x in 0..b {
                        s += p.data[(by * b + y) * size + bx * b + x];
                    }
                }
                s / (b * b) as f32
            })
            .collect();
        stats(&means).1
    }

    /// The grain of flat densities at a pitch, `n` pixels square.
    fn flat_grain(g: &GrainParams, pixel_um: f64, n: usize) -> [Plane; 3] {
        let pack = pack();
        let plan = grain_plan(&pack.profiles["test_film"], g, pixel_um).unwrap();
        let r = Rect::new(0, 0, n, n);
        grainy(&plan, 3, &flat(r, [0.5, 0.9, 1.2]), n, n, r, 4)
    }

    #[test]
    fn the_grain_is_the_same_on_the_film_at_half_resolution() {
        // A pixel at half resolution covers four at full: its grain
        // must be their mean's, and blocks of one film area alike at
        // every scale both resolve. Without the blurs, the counts alone:
        // to the estimate's own spread.
        let bare = GrainParams {
            blur: 0.0,
            blur_dye_clouds: 0.0,
            ..GrainParams::default()
        };
        let (n, m) = (512, 256);
        let full = flat_grain(&bare, 3.0, n);
        let half = flat_grain(&bare, 6.0, m);
        for c in 0..3 {
            let (mf, _) = stats(&full[c].data);
            let (mh, _) = stats(&half[c].data);
            assert!((mf / mh - 1.0).abs() < 0.005, "{c}: means {mf} {mh}");
            for b in [1usize, 2, 4, 8] {
                let (vf, vh) = (
                    block_variance(&full[c], n, 2 * b),
                    block_variance(&half[c], m, b),
                );
                let tol = 4.0 * (2.0 / ((m / b) * (m / b)) as f64).sqrt();
                assert!((vf / vh - 1.0).abs() < tol, "{c} at {b}: {vf} vs {vh}");
            }
        }
    }

    #[test]
    fn the_grain_clouds_are_the_same_on_the_film_at_half_resolution() {
        // With the clouds, sized on the film: blocks much larger than a
        // cloud agree. (The last blur is in pixels, upstream's unit, a
        // scan's soften, and is off. Small blocks differ: a cloud of
        // half a pixel at the fine pitch spreads a block's grain past
        // its edge, and a quarter pixel at the coarse one, under the
        // truncated kernel's reach, does not: 15% at 2-by-2.)
        let clouds = GrainParams {
            blur: 0.0,
            ..GrainParams::default()
        };
        let (n, m) = (1024, 512);
        let full = flat_grain(&clouds, 3.0, n);
        let half = flat_grain(&clouds, 6.0, m);
        for c in 0..3 {
            let b = 8;
            let (vf, vh) = (
                block_variance(&full[c], n, 2 * b),
                block_variance(&half[c], m, b),
            );
            // The estimate's spread at 64² blocks, and up to 6% the
            // fine pitch's clouds leak over the block's edge.
            let tol = 0.06 + 3.0 * (2.0 / ((m / b) * (m / b)) as f64).sqrt();
            assert!((vf / vh - 1.0).abs() < tol, "{c} at {b}: {vf} vs {vh}");
        }
    }

    #[test]
    fn any_input_renders_finite_and_never_panics() {
        let f = film(&defaults(20.0));
        for (w, h) in [(0, 0), (1, 1), (1, 7), (7, 1), (3, 3)] {
            let mut img = Image::new(w, h);
            let odd = [
                f32::NAN,
                f32::INFINITY,
                f32::NEG_INFINITY,
                1e38,
                -1e38,
                0.0,
                1e-30,
                -0.5,
            ];
            for (i, v) in img.data.iter_mut().enumerate() {
                *v = odd[i % odd.len()];
            }
            for path in [Path::Exact, Path::Table, Path::Folded] {
                let out = f.render(&img, path, 2);
                assert_eq!(out.data.len(), w * h * 3);
                assert!(
                    out.data.iter().all(|v| v.is_finite()),
                    "{w}x{h} {path:?}: {:?}",
                    out.data
                );
            }
        }
        // A short buffer reads as black; a rectangle past the frame is
        // held to it.
        let img = Image {
            w: 4,
            h: 4,
            data: vec![0.2; 10],
        };
        assert_eq!(f.render(&img, Path::Table, 1).data.len(), 48);
        let out = f.render_rect(&scene(8, 8), Rect::new(6, 6, 10, 10), Path::Table, 1);
        assert_eq!((out.w, out.h), (2, 2));
    }

    #[test]
    fn settings_out_of_range_are_errors() {
        let pack = pack();
        for px in [0.0, -1.0, f64::NAN, f64::INFINITY, 1e9] {
            let r = Film::new(
                &pack,
                "test_film",
                "test_paper",
                &Params::new(),
                &SpatialParams::off(px),
            );
            assert!(matches!(r, Err(Error::Params(_))), "{px}");
        }
        let mut sp = defaults(6.0);
        sp.grain.as_mut().unwrap().uniformity[0] = 2.0;
        assert!(matches!(
            Film::new(&pack, "test_film", "test_paper", &Params::new(), &sp),
            Err(Error::Params(_))
        ));
        let mut sp = defaults(6.0);
        sp.halation.as_mut().unwrap().first_sigma_um[1] = f64::NAN;
        assert!(matches!(
            Film::new(&pack, "test_film", "test_paper", &Params::new(), &sp),
            Err(Error::Params(_))
        ));
        // No sublayer curves, no grain.
        let bare = synthetic_pack();
        let r = Film::new(
            &bare,
            "test_film",
            "test_paper",
            &Params::new(),
            &defaults(6.0),
        );
        assert!(matches!(r, Err(Error::Stock { .. })));
    }

    #[test]
    fn the_glare_folds_within_the_folds_own_error() {
        // The glare added after the folded scanner (the viewing white's
        // linear output times its share) against the table path, where
        // it is added to the scan's XYZ as upstream adds it: no further
        // from it than the fold itself is without the glare.
        use crate::color::{self, RgbSpace};
        let lab = |rgb: [f32; 3]| {
            let xyz = color::mulv(&RgbSpace::Rec2020.to_xyz(), rgb.map(f64::from));
            color::xyz_to_lab(xyz, color::xy_to_xyz(color::D65_XY))
        };
        let mut img = Image::new(64, 64);
        for (i, v) in img.data.iter_mut().enumerate() {
            let (px, c) = (i / 3, i % 3);
            let (x, y) = (px % 64, px / 64);
            *v = 0.001
                * 2f32.powf(x as f32 / 5.0)
                * [1.0, 0.6 + y as f32 / 80.0, 1.4 - y as f32 / 60.0][c];
        }
        let errors = |glare: bool| {
            let sp = SpatialParams {
                glare: glare.then(GlareParams::default),
                seed: 5,
                ..SpatialParams::off(6.0)
            };
            let f = film(&sp);
            let a = f.render(&img, Path::Table, 2);
            let b = f.render(&img, Path::Folded, 2);
            let de: Vec<f64> = (0..64 * 64)
                .map(|i| color::delta_e_2000(lab(a.at(i % 64, i / 64)), lab(b.at(i % 64, i / 64))))
                .collect();
            let max = de.iter().cloned().fold(0.0, f64::max);
            (max, de.iter().sum::<f64>() / de.len() as f64)
        };
        let (fold_max, fold_mean) = errors(false);
        let (glare_max, glare_mean) = errors(true);
        eprintln!(
            "fold alone: max {fold_max:.3} mean {fold_mean:.4}; with the glare folded: max {glare_max:.3} mean {glare_mean:.4}"
        );
        assert!(
            glare_max <= fold_max + 0.02,
            "{glare_max} against {fold_max}"
        );
        assert!(
            glare_mean <= fold_mean * 1.1 + 1e-3,
            "{glare_mean} against {fold_mean}"
        );
    }

    #[test]
    fn shares_over_one_are_refused_and_the_halation_amount_is_not() {
        let pack = pack();
        let make = |h: Halation, c: CouplerDiffusion| {
            let sp = SpatialParams {
                halation: Some(h),
                coupler_diffusion: Some(c),
                ..SpatialParams::off(6.0)
            };
            Film::new(&pack, "test_film", "test_paper", &Params::new(), &sp)
        };
        let base = Halation::for_film(&pack.profiles["test_film"]);
        let cd = CouplerDiffusion::default();
        assert!(make(base, cd).is_ok());
        let over = |h: Halation| matches!(make(h, cd), Err(Error::Params(_)));
        assert!(over(Halation {
            scatter_amount: 1.01,
            ..base
        }));
        for c in 0..3 {
            let mut h = base;
            h.scatter_tail_weight[c] = 1.01;
            assert!(over(h), "tail weight {c}");
        }
        assert!(matches!(
            make(
                base,
                CouplerDiffusion {
                    tail_weight: 1.01,
                    ..cd
                }
            ),
            Err(Error::Params(_))
        ));
        assert!(
            make(
                Halation {
                    halation_amount: 3.0,
                    ..base
                },
                cd
            )
            .is_ok()
        );
    }

    #[test]
    fn the_pitch_is_upstreams() {
        assert!((pixel_um(35.0, 6000, 4000) - 35000.0 / 6000.0).abs() < 1e-12);
        assert_eq!(pixel_um(35.0, 0, 0), 35000.0);
    }
}
