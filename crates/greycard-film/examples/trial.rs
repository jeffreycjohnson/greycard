//! A film on a real frame, for judging the look and the cost.
//!
//!     GREYCARD_FILM_DATA=<spektrafilm>/src/spektrafilm/data \
//!     cargo run --release -p greycard-film --example trial -- \
//!         FRAME.raw out.png --film kodak_portra_400 --print kodak_portra_endura
//!
//! The frame is a raw, developed by greycard-core to linear Rec.2020
//! with no tone curve and nothing clipped (white balance as shot, the
//! file's own color calibration, highlights reconstructed by opposed
//! inpainting, binned and box-filtered to `--long-edge`), or a 16-bit
//! linear Rec.2020 TIFF read as is.
//!
//! The frame then takes the stops greycard's finish would give it, the
//! body's baseline (`--baseline`, greycard's default 0.8) and the
//! user's Exposure (`--ev`), as greycard hands the film its frame. By
//! default nothing meters it, and the print exposure is set so that a
//! scene grey of 0.18 prints where greycard's display curve puts it
//! ([`exposure::match_grey`]; `--no-match` for upstream's own print).
//! `--meter PATTERN` renders as upstream does instead: the frame
//! metered by its auto exposure ([`exposure::auto_exposure_ev`]) and
//! scaled by that ahead of the film, no baseline, and upstream's own
//! print (no grey match).
//!
//! `--ev` is the user's Exposure, in the frame; with `--compensate` it
//! is the film's exposure compensation instead, which the print's
//! balance follows, so it moves the negative's latitude rather than
//! the print's brightness. Either acts on top of the grey match.
//!
//! It is rendered by [`Film::render_rect_timed`] at the pitch of a
//! `--format-mm` frame and written as 8-bit sRGB (PNG, or JPEG for a
//! `.jpg` name), gamut-compressed by the film's own output compression
//! into sRGB. Each stage's time goes to stderr.

use std::path::{Path as FsPath, PathBuf};
use std::time::Instant;

use greycard_film::color::RgbSpace;
use greycard_film::exposure::{self, GreyMatch, Metering};
use greycard_film::frame::{SpatialParams, pixel_um};
use greycard_film::spatial::Rect;
use greycard_film::{DATA_ENV, Film, Image, Pack, Params, Path};

const USAGE: &str = "trial FRAME OUT.png|OUT.jpg [--tiff OUT.tif] [--film ID] [--print ID] [--scan]
      [--ev STOPS] [--baseline STOPS] [--no-match]
      [--meter none|average|median|center|partial|matrix|multi-zone|highlight]
      [--compensate] [--long-edge PX]
      [--format-mm MM] [--no-halation] [--no-grain] [--no-couplers]
      [--path table|folded|exact] [--threads N] [--seed N] [--save-linear OUT.tif (float)]";

struct Args {
    input: PathBuf,
    out: PathBuf,
    tiff: Option<PathBuf>,
    save_linear: Option<PathBuf>,
    film: String,
    print: String,
    scan: bool,
    ev: f64,
    baseline: f64,
    grey_match: bool,
    meter: Option<Metering>,
    compensate: bool,
    long_edge: usize,
    format_mm: f64,
    halation: bool,
    grain: bool,
    couplers: bool,
    path: Path,
    threads: usize,
    seed: u64,
}

fn args() -> Result<Args, String> {
    let mut it = std::env::args().skip(1);
    let mut pos = Vec::new();
    let mut a = Args {
        input: PathBuf::new(),
        out: PathBuf::new(),
        tiff: None,
        save_linear: None,
        film: "kodak_portra_400".into(),
        print: "kodak_portra_endura".into(),
        scan: false,
        ev: 0.0,
        baseline: 0.8,
        grey_match: true,
        meter: None,
        compensate: false,
        long_edge: 3000,
        format_mm: 35.0,
        halation: true,
        grain: true,
        couplers: true,
        path: Path::Folded,
        threads: 4,
        seed: 2026,
    };
    while let Some(s) = it.next() {
        let mut val = || it.next().ok_or(format!("{s} wants a value"));
        let num = |v: String| v.parse::<f64>().map_err(|e| format!("{v}: {e}"));
        match s.as_str() {
            "--tiff" => a.tiff = Some(val()?.into()),
            "--save-linear" => a.save_linear = Some(val()?.into()),
            "--film" => a.film = val()?,
            "--print" => a.print = val()?,
            "--scan" => a.scan = true,
            "--ev" => a.ev = num(val()?)?,
            "--baseline" => a.baseline = num(val()?)?,
            "--no-match" => a.grey_match = false,
            "--meter" => {
                a.meter = match val()?.as_str() {
                    "none" => None,
                    "average" => Some(Metering::Average),
                    "median" => Some(Metering::Median),
                    "center" => Some(Metering::CenterWeighted),
                    "partial" => Some(Metering::Partial),
                    "matrix" => Some(Metering::Matrix),
                    "multi-zone" => Some(Metering::MultiZone),
                    "highlight" => Some(Metering::HighlightWeighted),
                    m => return Err(format!("no meter {m}")),
                }
            }
            "--compensate" => a.compensate = true,
            "--long-edge" => {
                a.long_edge = num(val()?)? as usize;
                if a.long_edge == 0 {
                    return Err("--long-edge wants at least one pixel".into());
                }
            }
            "--format-mm" => a.format_mm = num(val()?)?,
            "--no-halation" => a.halation = false,
            "--no-grain" => a.grain = false,
            "--no-couplers" => a.couplers = false,
            "--path" => {
                a.path = match val()?.as_str() {
                    "table" => Path::Table,
                    "folded" => Path::Folded,
                    "exact" => Path::Exact,
                    p => return Err(format!("no path {p}")),
                }
            }
            "--threads" => a.threads = num(val()?)? as usize,
            "--seed" => a.seed = num(val()?)? as u64,
            "-h" | "--help" => return Err(USAGE.into()),
            _ if s.starts_with("--") => return Err(format!("no option {s}\n{USAGE}")),
            _ => pos.push(PathBuf::from(s)),
        }
    }
    let [input, out] = <[PathBuf; 2]>::try_from(pos).map_err(|_| USAGE.to_string())?;
    if a.meter.is_some() {
        a.grey_match = false;
    }
    a.input = input;
    a.out = out;
    Ok(a)
}

/// A frame box-filtered to `long` on its long edge: each output pixel
/// the mean of the input pixels its footprint covers, by area.
fn resize(img: Image, long: usize) -> Image {
    let scale = long as f64 / img.w.max(img.h) as f64;
    if scale >= 1.0 {
        return img;
    }
    let (w, h) = (
        ((img.w as f64 * scale).round() as usize).max(1),
        ((img.h as f64 * scale).round() as usize).max(1),
    );
    // Separable: across, then down.
    let axis = |n_in: usize, n_out: usize| -> Vec<Vec<(usize, f32)>> {
        let step = n_in as f64 / n_out as f64;
        (0..n_out)
            .map(|o| {
                let (a, b) = (o as f64 * step, (o + 1) as f64 * step);
                let mut taps = Vec::new();
                let mut i = a.floor() as usize;
                while (i as f64) < b && i < n_in {
                    let cover = (b.min(i as f64 + 1.0) - a.max(i as f64)) / step;
                    taps.push((i, cover as f32));
                    i += 1;
                }
                taps
            })
            .collect()
    };
    let (ax, ay) = (axis(img.w, w), axis(img.h, h));
    let mut mid = vec![0f32; w * img.h * 3];
    for y in 0..img.h {
        for (x, taps) in ax.iter().enumerate() {
            for &(i, k) in taps {
                for c in 0..3 {
                    mid[(y * w + x) * 3 + c] += k * img.data[(y * img.w + i) * 3 + c];
                }
            }
        }
    }
    let mut out = Image::new(w, h);
    for (y, taps) in ay.iter().enumerate() {
        for &(j, k) in taps {
            for x in 0..w * 3 {
                out.data[y * w * 3 + x] += k * mid[j * w * 3 + x];
            }
        }
    }
    out
}

fn load(path: &FsPath, long: usize) -> Result<Image, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "tif" || ext == "tiff" {
        // A 16-bit TIFF reads as 0 to 1; a float one as it is.
        let img = image::open(path).map_err(|e| e.to_string())?.into_rgb32f();
        let (w, h) = (img.width() as usize, img.height() as usize);
        return Ok(resize(
            Image {
                w,
                h,
                data: img.into_raw(),
            },
            long,
        ));
    }
    use greycard_core::develop::{DevelopSettings, reduced};
    let frame = greycard_core::decode::decode_path(path).map_err(|e| e.to_string())?;
    let settings = DevelopSettings::default();
    // The largest bin that leaves the long edge at or above the size
    // asked; the box filter takes it the rest of the way.
    let long_in = frame.width.max(frame.height);
    let bin = (long_in / long).max(1);
    let r = reduced::develop_reduced_by(&frame, &settings, None, bin).map_err(|e| e.to_string())?;
    let im = r.developed.image;
    eprintln!(
        "developed {}x{} (bin {}), clip level {:.3}",
        im.width, im.height, r.bin, r.developed.clip_level
    );
    Ok(resize(
        Image {
            w: im.width,
            h: im.height,
            data: im.data,
        },
        long,
    ))
}

fn write_tiff16(path: &FsPath, w: usize, h: usize, data: &[f32]) -> Result<(), String> {
    let px: Vec<u16> = data
        .iter()
        .map(|v| (v.clamp(0.0, 1.0) * 65535.0).round() as u16)
        .collect();
    image::ImageBuffer::<image::Rgb<u16>, _>::from_raw(w as u32, h as u32, px)
        .ok_or("buffer size")?
        .save(path)
        .map_err(|e| e.to_string())
}

fn run() -> Result<(), String> {
    let a = args()?;
    let dir = std::env::var_os(DATA_ENV).ok_or(format!("{DATA_ENV} names no pack"))?;
    let t0 = Instant::now();
    let img = load(&a.input, a.long_edge)?;
    let t_load = t0.elapsed();
    if let Some(p) = &a.save_linear {
        // Float, so nothing over 1 is lost for the next run.
        image::ImageBuffer::<image::Rgb<f32>, _>::from_raw(
            img.w as u32,
            img.h as u32,
            img.data.clone(),
        )
        .ok_or("buffer size")?
        .save(p)
        .map_err(|e| e.to_string())?;
    }
    let (bad, over) = img.data.iter().fold((0usize, 0usize), |(b, o), v| {
        (b + !v.is_finite() as usize, o + (*v > 1.0) as usize)
    });
    // The stops the frame takes before the film: upstream's meter, or
    // greycard's baseline; the Exposure on either, unless the print is
    // to follow it (`--compensate`), when it is the film's exposure
    // compensation instead, which the print's balance sees.
    let frame_ev = if a.compensate { 0.0 } else { a.ev };
    let stops = match a.meter {
        Some(m) => exposure::auto_exposure_ev(&img, RgbSpace::Rec2020, m),
        None => a.baseline,
    } + frame_ev;
    eprintln!(
        "frame {}x{}, {bad} non-finite, {:.2}% of samples over 1, {} {:+.2} EV, asked {:+.2}",
        img.w,
        img.h,
        100.0 * over as f64 / img.data.len() as f64,
        if a.meter.is_some() {
            "meter"
        } else {
            "baseline"
        },
        stops - frame_ev,
        a.ev
    );
    let mut img = img;
    let gain = 2f64.powf(stops) as f32;
    img.data.iter_mut().for_each(|v| *v *= gain);

    let t1 = Instant::now();
    let pack = Pack::open(&PathBuf::from(dir)).map_err(|e| e.to_string())?;
    let profile = pack
        .profile(&a.film)
        .ok_or(format!("{} is not in the pack", a.film))?;
    let mut params = Params {
        output: RgbSpace::Srgb,
        exposure_ev: a.ev - frame_ev,
        couplers: a.couplers,
        print_exposure_compensation: a.compensate,
        scan_film: a.scan,
        ..Params::new()
    };
    if a.grey_match {
        let m = GreyMatch {
            scene: 0.18,
            display: exposure::GREYCARD_GREY_DISPLAY,
        };
        let fit = exposure::match_grey(&pack, &a.film, &a.print, &params, a.path, m)
            .map_err(|e| e.to_string())?;
        eprintln!(
            "grey match: 0.18 to {:.4}, {} {:+.3} stops{}",
            m.display,
            if a.scan {
                "film exposure"
            } else {
                "print exposure"
            },
            fit.stops,
            if fit.reached {
                ""
            } else {
                " (not reached: clamped)"
            }
        );
        params = fit.apply(&params);
    }
    let px_um = pixel_um(a.format_mm, img.w, img.h);
    let mut sp = SpatialParams::for_film(profile, px_um, a.seed);
    if !a.halation {
        sp.halation = None;
    }
    if !a.grain {
        sp.grain = None;
    }
    let film = Film::new(&pack, &a.film, &a.print, &params, &sp).map_err(|e| e.to_string())?;
    let t_build = t1.elapsed();

    let t2 = Instant::now();
    let (out, laps) =
        film.render_rect_timed(&img, Rect::new(0, 0, img.w, img.h), a.path, a.threads);
    let t_render = t2.elapsed();

    let mut nan = 0usize;
    let mut clipped = 0usize;
    let mut bytes = Vec::with_capacity(out.data.len());
    let mut enc = Vec::with_capacity(out.data.len());
    for p in out.data.chunks(3) {
        let v = [p[0] as f64, p[1] as f64, p[2] as f64];
        if v.iter().any(|c| !c.is_finite()) {
            nan += 1;
        }
        if v.iter().any(|c| *c < -1e-4 || *c > 1.0 + 1e-4) {
            clipped += 1;
        }
        let e = RgbSpace::Srgb.encode_rgb(v.map(|c| {
            if c.is_finite() {
                c.clamp(0.0, 1.0)
            } else {
                0.0
            }
        }));
        for c in e {
            enc.push(c as f32);
            bytes.push((c * 255.0).round().clamp(0.0, 255.0) as u8);
        }
    }
    let rgb = image::RgbImage::from_raw(out.w as u32, out.h as u32, bytes).ok_or("buffer size")?;
    let jpeg = a
        .out
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("jpg") || e.eq_ignore_ascii_case("jpeg"));
    if jpeg {
        let f = std::fs::File::create(&a.out).map_err(|e| e.to_string())?;
        image::codecs::jpeg::JpegEncoder::new_with_quality(std::io::BufWriter::new(f), 92)
            .encode_image(&rgb)
            .map_err(|e| e.to_string())?;
    } else {
        rgb.save(&a.out).map_err(|e| e.to_string())?;
    }
    if let Some(p) = &a.tiff {
        write_tiff16(p, out.w, out.h, &enc)?;
    }

    let mp = (img.w * img.h) as f64 / 1e6;
    eprintln!(
        "{} on {}: pitch {px_um:.2} µm, {nan} NaN pixels, {:.3}% out of [0, 1] before the clip",
        a.film,
        if a.scan { "scan" } else { &a.print },
        100.0 * clipped as f64 / (out.w * out.h) as f64
    );
    eprintln!(
        "load {:.2?}, build {:.2?}, render {:.2?} on {} threads ({:.2} MP; x{:.1} = {:.1} s at 24 MP)",
        t_load,
        t_build,
        t_render,
        a.threads,
        mp,
        24.0 / mp,
        t_render.as_secs_f64() * 24.0 / mp
    );
    // The process's peak resident memory, where the platform says it.
    if let Ok(s) = std::fs::read_to_string("/proc/self/status")
        && let Some(l) = s.lines().find(|l| l.starts_with("VmHWM"))
    {
        eprintln!("peak memory: {}", l["VmHWM:".len()..].trim());
    }
    for (name, d) in &laps {
        eprintln!(
            "  {name:20} {:>9.3} s {:5.1}%",
            d.as_secs_f64(),
            100.0 * d.as_secs_f64() / t_render.as_secs_f64()
        );
    }
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
