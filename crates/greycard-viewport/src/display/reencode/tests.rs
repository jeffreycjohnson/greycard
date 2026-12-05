use super::*;

/// Plain colorimetry, apart from Little CMS: a D65 space's matrix
/// from linear RGB to XYZ, from its primaries.
fn to_xyz(primaries: [(f64, f64); 3]) -> [[f64; 3]; 3] {
    let xyz = |(x, y): (f64, f64)| [x / y, 1.0, (1.0 - x - y) / y];
    let p = primaries.map(xyz);
    let m = [0, 1, 2].map(|r| [p[0][r], p[1][r], p[2][r]]);
    let s = apply(invert(m), xyz((0.3127, 0.3290)));
    m.map(|row| [row[0] * s[0], row[1] * s[1], row[2] * s[2]])
}

fn apply(m: [[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    m.map(|row| row[0] * v[0] + row[1] * v[1] + row[2] * v[2])
}

fn srgb_decode(v: f64) -> f64 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn srgb_encode(l: f64) -> f64 {
    if l <= 0.0031308 {
        l * 12.92
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    }
}

const SRGB: [(f64, f64); 3] = [(0.64, 0.33), (0.30, 0.60), (0.15, 0.06)];

/// The light, as XYZ, of 8-bit sRGB values.
fn srgb_light(c: [u8; 4]) -> [f64; 3] {
    apply(
        to_xyz(SRGB),
        [0, 1, 2].map(|k| srgb_decode(f64::from(c[k]) / 255.0)),
    )
}

/// CIELAB's distance between two lights (1976's), D65 white: under 1
/// cannot be told apart.
fn delta_e(a: [f64; 3], b: [f64; 3]) -> f64 {
    let white = apply(to_xyz(SRGB), [1.0; 3]);
    let lab = |x: [f64; 3]| {
        let f = |t: f64| {
            let d: f64 = 6.0 / 29.0;
            if t > d.powi(3) {
                t.cbrt()
            } else {
                t / (3.0 * d * d) + 4.0 / 29.0
            }
        };
        let [fx, fy, fz] = [0, 1, 2].map(|k| f(x[k] / white[k]));
        [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
    };
    let (a, b) = (lab(a), lab(b));
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt()
}

/// The light a window tagged `monitor` shows for `encoded`, as XYZ:
/// decoded through the monitor's curve and primaries.
fn seen_light(monitor: &MonitorProfile, encoded: [u8; 4]) -> [f64; 3] {
    type Primaries = [(f64, f64); 3];
    let (primaries, decode): (Primaries, fn(f64) -> f64) = match monitor {
        MonitorProfile::AdobeRgb => ([(0.64, 0.33), (0.21, 0.71), (0.15, 0.06)], |v| {
            v.powf(greycard_render::export::ADOBE_RGB_GAMMA)
        }),
        MonitorProfile::DisplayP3 => (
            [(0.680, 0.320), (0.265, 0.690), (0.150, 0.060)],
            srgb_decode,
        ),
        other => panic!("no plain decoding for {other:?}"),
    };
    let linear = [0, 1, 2].map(|c| decode(f64::from(encoded[c]) / 255.0));
    apply(to_xyz(primaries), linear)
}

/// What a window tagged `monitor` shows for `encoded`, as sRGB levels
/// (0 to 255, unrounded).
fn seen_as_srgb(monitor: &MonitorProfile, encoded: [u8; 4]) -> [f64; 3] {
    apply(invert(to_xyz(SRGB)), seen_light(monitor, encoded)).map(|l| srgb_encode(l) * 255.0)
}

fn reencoded(monitor: &MonitorProfile, c: [u8; 4]) -> [u8; 4] {
    let to = Reencode::srgb_to(monitor).unwrap().expect("a wide monitor");
    let mut px = c;
    to.straight(&mut px, 4);
    assert_eq!(px[3], c[3], "alpha kept");
    px
}

/// The worst channel's distance, in sRGB levels, between what `c` is
/// as sRGB and what it is seen as, re-encoded for `monitor`.
fn reencoded_off(monitor: &MonitorProfile, c: [u8; 4]) -> f64 {
    let seen = seen_as_srgb(monitor, reencoded(monitor, c));
    (0..3)
        .map(|k| (seen[k] - f64::from(c[k])).abs())
        .fold(0.0, f64::max)
}

fn hex(v: u32) -> [u8; 4] {
    [(v >> 16) as u8, (v >> 8) as u8, v as u8, 0xff]
}

const WIDE: [MonitorProfile; 2] = [MonitorProfile::AdobeRgb, MonitorProfile::DisplayP3];

/// Every theme's accents, its words' red, yellow, and green, the
/// labels, the viewport's marks, peaking's lime, and sRGB's own
/// primaries.
const COLORS: [u32; 23] = [
    0x6ea8ff, 0x8dbbff, 0x5b95ec, 0x174a96, 0x1f5fbf, 0xfb7e14, 0xfc9a48, 0xe86b01, 0x853800,
    0xe0645c, 0xdcb63c, 0x55b46e, 0xa12a22, 0x6e5600, 0x1f6531, 0xeac94a, 0x5b9ce6, 0xa179dd,
    0x3cff28, 0x7fd0ff, 0xff0000, 0x00ff00, 0x0000ff,
];

#[test]
fn srgb_is_left_as_it_is() {
    assert!(Reencode::srgb_to(&MonitorProfile::Srgb).unwrap().is_none());
    assert!(Reencode::to_srgb(&MonitorProfile::Srgb).unwrap().is_none());
}

#[test]
fn a_file_that_is_srgb_is_left_as_it_is() {
    // Little CMS's own sRGB, written out and read back as a file, as
    // System is on a display whose profile is sRGB.
    let dir =
        std::env::temp_dir().join(format!("greycard-viewport-reencode-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("srgb.icc");
    std::fs::write(&path, lcms2::Profile::new_srgb().icc().unwrap()).unwrap();
    let file = MonitorProfile::File(path);
    let none = Reencode::srgb_to(&file).unwrap().is_none();
    greycard_render::testing::remove_dir_retry(&dir);
    assert!(none, "an sRGB file changes nothing");
}

#[test]
fn both_standards_go_by_the_tables() {
    for monitor in WIDE {
        assert!(Reencode::srgb_to(&monitor).unwrap().unwrap().by_tables());
        assert!(Reencode::to_srgb(&monitor).unwrap().unwrap().by_tables());
    }
}

#[test]
fn the_interface_s_greys_are_seen_as_on_srgb_through_either_wide_profile() {
    // The surfaces and words of every theme, among them Charcoal's
    // #1a1a1a-ish darks, which Adobe RGB's 2.2 curve read as sRGB put
    // 0.65 stop down.
    let theme = [
        0x0f0f0f, 0x171717, 0x1a1a1a, 0x1e1e1e, 0x262626, 0x2e2e2e, 0x353535, 0x3d3d3d, 0x737373,
        0xa9a9a9, 0xc4c4c4, 0xececec, 0xffffff,
    ];
    for monitor in WIDE {
        // Read as they are, Adobe RGB's darks are what was wrong.
        if monitor == MonitorProfile::AdobeRgb {
            let unmoved = seen_as_srgb(&monitor, hex(0x1a1a1a))[0];
            assert!(unmoved < 26.0 - 4.0, "{unmoved}");
        }
        // Within the rounding to the monitor's own 8-bit levels, as
        // near as any re-encoding comes: half of one of Adobe RGB's is
        // up to 0.57 of sRGB's (at #1d1d1d; #0f0f0f's 0.535), where its
        // curve is the flatter. P3's curve is sRGB's, and a grey keeps
        // its level.
        let most = if monitor == MonitorProfile::AdobeRgb {
            0.57
        } else {
            1e-9
        };
        for v in theme {
            let off = reencoded_off(&monitor, hex(v));
            assert!(off <= most, "{monitor:?} #{v:06x}: {off:.3} of a level");
        }
        let worst = (0..=255u32)
            .map(|v| reencoded_off(&monitor, hex(v * 0x010101)))
            .fold(0.0, f64::max);
        eprintln!("{monitor:?}: greys within {worst:.3} of a level");
        assert!(worst <= most, "{monitor:?}: {worst:.3}");
        assert!(reencoded_off(&monitor, hex(0x1a1a1a)) <= 0.5);
    }
}

#[test]
fn the_interface_s_colors_are_seen_as_on_srgb_through_either_wide_profile() {
    // The rounding to the monitor's 8-bit levels leaves them under 0.75
    // apart at best (Adobe RGB's #55b46e, P3's #5b95ec); counted in a
    // channel's sRGB levels a saturated color's darkest channel is
    // moved by 2 or 3, which the eye does not see.
    for monitor in WIDE {
        let mut worst = (0.0, 0);
        for v in COLORS {
            let de = delta_e(
                srgb_light(hex(v)),
                seen_light(&monitor, reencoded(&monitor, hex(v))),
            );
            if de > worst.0 {
                worst = (de, v);
            }
        }
        eprintln!(
            "{monitor:?}: colors within {:.3} (#{:06x})",
            worst.0, worst.1
        );
        assert!(
            worst.0 < 1.0,
            "{monitor:?} #{:06x}: {:.3}",
            worst.1,
            worst.0
        );
    }
    // Read as they are, P3's primaries made the accent stronger.
    let accent = hex(0x6ea8ff);
    let unmoved = delta_e(
        srgb_light(accent),
        seen_light(&MonitorProfile::DisplayP3, accent),
    );
    eprintln!("the accent read as P3: {unmoved:.3}");
    assert!(unmoved > 3.0, "{unmoved}");
}

/// The most levels `r` is from Little CMS's own double-precision
/// transform from `from` to `to`, over every eighth level of each
/// channel, rounded.
fn worst_against_exact(from: &MonitorProfile, to: &MonitorProfile, r: &Reencode) -> i32 {
    let ctx = ThreadContext::new();
    let exact: Transform<[f64; 3], [f64; 3], ThreadContext> = Transform::new_flags_context(
        &ctx,
        &from.profile(&ctx).unwrap(),
        PixelFormat::RGB_DBL,
        &to.profile(&ctx).unwrap(),
        PixelFormat::RGB_DBL,
        Lcms::RelativeColorimetric,
        Flags::NO_OPTIMIZE,
    )
    .unwrap();
    let values: Vec<[u8; 3]> = (0..32u32 * 32 * 32)
        .map(|i| [i % 32, i / 32 % 32, i / 1024].map(|v| v as u8 * 8 + 4))
        .collect();
    let input: Vec<[f64; 3]> = values
        .iter()
        .map(|c| c.map(|v| f64::from(v) / 255.0))
        .collect();
    let mut want = vec![[0.0; 3]; input.len()];
    exact.transform_pixels(&input, &mut want);
    let mut got: Vec<u8> = values.concat();
    r.straight(&mut got, 3);
    got.chunks(3)
        .zip(&want)
        .flat_map(|(g, w)| {
            (0..3).map(move |k| {
                (i32::from(g[k]) - (w[k].clamp(0.0, 1.0) * 255.0).round() as i32).abs()
            })
        })
        .max()
        .unwrap()
}

#[test]
fn the_tables_land_where_little_cms_does() {
    // Both standards, both ways, within a level of the exact result;
    // Little CMS's own 8-bit transform, the fallback, as near.
    for monitor in WIDE {
        for (from, to) in [
            (MonitorProfile::Srgb, monitor.clone()),
            (monitor.clone(), MonitorProfile::Srgb),
        ] {
            let tables = Reencode::build(&from, &to, false).unwrap().unwrap();
            let lcms = Reencode::build(&from, &to, true).unwrap().unwrap();
            assert!(tables.by_tables() && !lcms.by_tables());
            let (t, l) = (
                worst_against_exact(&from, &to, &tables),
                worst_against_exact(&from, &to, &lcms),
            );
            eprintln!("{from:?} to {to:?}: tables {t}, Little CMS {l} levels off");
            assert!(t <= 1, "{from:?} to {to:?}: tables {t} levels off");
            assert!(l <= 1, "{from:?} to {to:?}: Little CMS {l} levels off");
        }
    }
}

#[test]
fn a_loaded_matrix_profile_goes_by_the_tables_too() {
    // Wide Gamut RGB's primaries under D50 and a gamma a channel, and
    // a narrow one under D65, as files a user might choose.
    let dir = std::env::temp_dir().join(format!(
        "greycard-viewport-reencode-file-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let mut worst = Vec::new();
    for wide in [true, false] {
        let path = dir.join(format!("{wide}.icc"));
        std::fs::write(
            &path,
            greycard_render::testing::matrix_profile(wide, "Loaded"),
        )
        .unwrap();
        let file = MonitorProfile::File(path);
        let tables = Reencode::srgb_to(&file).unwrap().unwrap();
        assert!(tables.by_tables(), "wide {wide}");
        worst.push(worst_against_exact(&MonitorProfile::Srgb, &file, &tables));
    }
    greycard_render::testing::remove_dir_retry(&dir);
    assert!(worst.iter().all(|&w| w <= 1), "{worst:?} levels off");
}

/// sRGB's primaries adapted to D50 (Bradford), from linear RGB to XYZ.
const SRGB_D50: [[f64; 3]; 3] = [
    [0.4360747, 0.3850649, 0.1430804],
    [0.2225045, 0.7168786, 0.0606169],
    [0.0139322, 0.0971045, 0.7141733],
];

/// A monitor profile with no matrix: v2, XYZ connection, both ways by
/// 17-point lookup tables (`lut16Type`) sampled from a curve per
/// channel whose green bends further the more red there is, which no
/// matrix and three curves can carry.
fn lookup_table_profile() -> Vec<u8> {
    const GRID: usize = 17;
    let green_gamma = |r: f64| 2.2 + 1.2 * r;
    // Linear RGB to device values, the bent green's inverse.
    let encode = |lin: [f64; 3]| {
        let [r, g, b] = lin.map(|v| v.clamp(0.0, 1.0));
        let r = r.powf(1.0 / 2.2);
        [r, g.powf(1.0 / green_gamma(r)), b.powf(1.0 / 2.2)]
    };
    let decode = |dev: [f64; 3]| {
        [
            dev[0].powf(2.2),
            dev[1].powf(green_gamma(dev[0])),
            dev[2].powf(2.2),
        ]
    };
    let u16_of = |v: f64| (v.clamp(0.0, 1.0) * 65535.0).round() as u16;
    // lut16Type's XYZ: 0x8000 is 1.0.
    let xyz_u16 = |v: f64| (v.clamp(0.0, 65535.0 / 32768.0) * 32768.0).round() as u16;
    let lut = |clut: &mut dyn FnMut([f64; 3]) -> [u16; 3]| {
        let mut t = b"mft2\0\0\0\0".to_vec();
        t.extend([3, 3, GRID as u8, 0]);
        for i in 0..9 {
            let one: i32 = if i % 4 == 0 { 0x10000 } else { 0 };
            t.extend(one.to_be_bytes());
        }
        t.extend(2u16.to_be_bytes());
        t.extend(2u16.to_be_bytes());
        for _ in 0..3 {
            t.extend([0u16, 65535].iter().flat_map(|v| v.to_be_bytes()));
        }
        let at = |i: usize| i as f64 / (GRID - 1) as f64;
        for i in 0..GRID * GRID * GRID {
            // The first input varies slowest.
            let v = [at(i / (GRID * GRID)), at(i / GRID % GRID), at(i % GRID)];
            t.extend(clut(v).iter().flat_map(|v| v.to_be_bytes()));
        }
        for _ in 0..3 {
            t.extend([0u16, 65535].iter().flat_map(|v| v.to_be_bytes()));
        }
        t
    };
    let a2b = lut(&mut |dev| apply(SRGB_D50, decode(dev)).map(xyz_u16));
    // The input's grid spans XYZ 0 to 2.
    let b2a = lut(&mut |xyz| {
        let xyz = xyz.map(|v| v * 65535.0 / 32768.0);
        encode(apply(invert(SRGB_D50), xyz)).map(u16_of)
    });
    let s15 = |v: f64| ((v * 65536.0).round() as i32).to_be_bytes();
    let mut wtpt = b"XYZ \0\0\0\0".to_vec();
    for v in [0.9642, 1.0, 0.8249] {
        wtpt.extend(s15(v));
    }
    let tags: [(&[u8; 4], Vec<u8>); 3] = [(b"A2B0", a2b), (b"B2A0", b2a), (b"wtpt", wtpt)];
    let mut body = Vec::new();
    let mut table = (tags.len() as u32).to_be_bytes().to_vec();
    let start = 128 + 4 + 12 * tags.len();
    for (sig, data) in &tags {
        table.extend(*sig);
        table.extend(((start + body.len()) as u32).to_be_bytes());
        table.extend((data.len() as u32).to_be_bytes());
        body.extend(data);
        while body.len() % 4 != 0 {
            body.push(0);
        }
    }
    let mut icc = vec![0u8; 128];
    let size = (128 + table.len() + body.len()) as u32;
    icc[0..4].copy_from_slice(&size.to_be_bytes());
    icc[8..12].copy_from_slice(&0x0210_0000u32.to_be_bytes());
    icc[12..16].copy_from_slice(b"mntr");
    icc[16..20].copy_from_slice(b"RGB ");
    icc[20..24].copy_from_slice(b"XYZ ");
    icc[36..40].copy_from_slice(b"acsp");
    for (k, v) in [0.9642, 1.0, 0.8249].into_iter().enumerate() {
        icc[68 + 4 * k..72 + 4 * k].copy_from_slice(&s15(v));
    }
    icc.extend(table);
    icc.extend(body);
    icc
}

/// A matrix profile whose curves never reach black: each channel's
/// light 2% at 0, sRGB's primaries under D65.
fn black_offset_profile() -> Vec<u8> {
    let point = |x: f64, y: f64| lcms2::CIExyY { x, y, Y: 1.0 };
    // Y = (aX + b)^g + e above d, cX + f below.
    let curve =
        lcms2::ToneCurve::new_parametric(5, &[2.2, 0.98, 0.0, 0.0, 0.0, 0.02, 0.02]).unwrap();
    Profile::new_rgb(
        &point(0.3127, 0.3290),
        &lcms2::CIExyYTRIPLE {
            Red: point(0.64, 0.33),
            Green: point(0.30, 0.60),
            Blue: point(0.15, 0.06),
        },
        &[&curve, &curve, &curve],
    )
    .unwrap()
    .icc()
    .unwrap()
}

#[test]
fn a_profile_the_model_cannot_hold_is_left_to_little_cms() {
    let dir = std::env::temp_dir().join(format!(
        "greycard-viewport-reencode-lut-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let mut found = Vec::new();
    for (name, icc) in [
        ("lookup tables", lookup_table_profile()),
        ("black offset", black_offset_profile()),
    ] {
        let path = dir.join(format!("{}.icc", name.replace(' ', "-")));
        std::fs::write(&path, icc).unwrap();
        let file = MonitorProfile::File(path);
        for (from, to) in [
            (MonitorProfile::Srgb, file.clone()),
            (file.clone(), MonitorProfile::Srgb),
        ] {
            let fell_back = Reencode::build(&from, &to, false).unwrap().unwrap();
            // Little CMS's 8-bit transform, made here on its own.
            let ctx = ThreadContext::new();
            let own: Transform<u8, u8, ThreadContext> = Transform::new_flags_context(
                &ctx,
                &from.profile(&ctx).unwrap(),
                PixelFormat::RGB_8,
                &to.profile(&ctx).unwrap(),
                PixelFormat::RGB_8,
                Lcms::RelativeColorimetric,
                Flags::COPY_ALPHA,
            )
            .unwrap();
            let values: Vec<u8> = (0..32u32 * 32 * 32)
                .flat_map(|i| [i % 32, i / 32 % 32, i / 1024].map(|v| v as u8 * 8 + 4))
                .collect();
            let (mut a, mut b) = (values.clone(), values);
            fell_back.straight(&mut a, 3);
            own.transform_in_place(&mut b);
            let off = worst_against_exact(&from, &to, &fell_back);
            eprintln!(
                "{name}, {from:?} to {to:?}: by tables {}, {off} levels from the exact",
                fell_back.by_tables()
            );
            let into_table = name == "lookup tables" && from == MonitorProfile::Srgb;
            found.push((name, into_table, fell_back.by_tables(), a == b, off));
        }
    }
    greycard_render::testing::remove_dir_retry(&dir);
    for (name, into_table, by_tables, same, off) in found {
        assert!(!by_tables, "{name}: the model held a profile it cannot");
        assert!(same, "{name}: not Little CMS's own transform");
        // Into the lookup table's profile, Little CMS's 8-bit transform
        // resamples the profile's coarse, steep table into its own and
        // lands up to 9 levels from the exact (dark greens); unoptimized
        // it is exact, at 14 ms a thumbnail where the optimized one
        // takes 1. Kept the quick one: a real display's table is finer.
        let most = if into_table { 9 } else { 1 };
        assert!(off <= most, "{name}: {off} levels from the exact");
    }
}

#[test]
fn rgb_and_rgba_agree_and_alpha_is_kept() {
    for monitor in WIDE {
        for how in [false, true] {
            let to = Reencode::build(&MonitorProfile::Srgb, &monitor, how)
                .unwrap()
                .unwrap();
            let mut rgb: Vec<u8> = COLORS.iter().flat_map(|&v| hex(v)[..3].to_vec()).collect();
            let mut rgba: Vec<u8> = COLORS
                .iter()
                .enumerate()
                .flat_map(|(i, &v)| {
                    let mut c = hex(v);
                    c[3] = (i * 11) as u8;
                    c
                })
                .collect();
            to.straight(&mut rgb, 3);
            to.straight(&mut rgba, 4);
            for (i, (a, b)) in rgb.chunks(3).zip(rgba.chunks(4)).enumerate() {
                assert_eq!(a, &b[..3], "{monitor:?} #{:06x}", COLORS[i]);
                assert_eq!(b[3], (i * 11) as u8, "alpha kept");
            }
        }
    }
}

#[test]
fn a_premultiplied_pixel_is_re_encoded_as_its_straight_color() {
    let to = Reencode::srgb_to(&MonitorProfile::AdobeRgb)
        .unwrap()
        .unwrap();
    for a in [0u8, 1, 64, 128, 200, 255] {
        let straight = hex(0x6ea8ff);
        let times = |c: u8| ((u32::from(c) * u32::from(a) + 127) / 255) as u8;
        let mut px = [
            times(straight[0]),
            times(straight[1]),
            times(straight[2]),
            a,
        ];
        to.premultiplied(&mut px);
        let want = reencoded(&MonitorProfile::AdobeRgb, straight);
        assert_eq!(px[3], a);
        for k in 0..3 {
            // Within the rounding of taking it back from a low alpha.
            let off = (i32::from(px[k]) - i32::from(times(want[k]))).abs();
            assert!(off <= 1, "alpha {a}: {px:?} for {want:?}");
        }
    }
}

#[test]
fn there_and_back_through_a_wide_profile_is_two_roundings() {
    for monitor in WIDE {
        let (there, back) = (
            Reencode::srgb_to(&monitor).unwrap().unwrap(),
            Reencode::to_srgb(&monitor).unwrap().unwrap(),
        );
        for v in COLORS {
            let mut px = hex(v);
            there.straight(&mut px, 4);
            back.straight(&mut px, 4);
            // Two roundings, each under 0.75.
            let de = delta_e(srgb_light(hex(v)), srgb_light(px));
            assert!(de < 1.5, "{monitor:?} #{v:06x}: {px:?}, {de:.3}");
        }
    }
}

/// The cost of a thumbnail's worth (512 x 340) on the window's thread,
/// by the tables and by Little CMS: 0.29 ms by the tables, RGB or
/// RGBA, and 0.96 and 1.36 ms by Little CMS, on a Ryzen 9 9950X3D.
/// Timed in a release build:
/// `cargo test --release -p greycard-viewport -- --ignored --nocapture
/// reencode_timing`.
#[test]
#[ignore]
fn reencode_timing() {
    let n = 512 * 340;
    let mut rgb: Vec<u8> = (0..n * 3).map(|i| (i * 37 % 251) as u8).collect();
    let mut rgba: Vec<u8> = (0..n * 4).map(|i| (i * 37 % 251) as u8).collect();
    for how in [false, true] {
        let to = Reencode::build(&MonitorProfile::Srgb, &MonitorProfile::AdobeRgb, how)
            .unwrap()
            .unwrap();
        let runs = 50;
        let time = |px: &mut Vec<u8>, bpp| {
            let started = std::time::Instant::now();
            for _ in 0..runs {
                to.straight(px, bpp);
            }
            started.elapsed() / runs
        };
        let (t3, t4) = (time(&mut rgb, 3), time(&mut rgba, 4));
        let mut premultiplied = rgba.clone();
        let started = std::time::Instant::now();
        to.premultiplied(&mut premultiplied);
        let tp = started.elapsed();
        eprintln!(
            "{}: {n} px, RGB {t3:?}, RGBA {t4:?}, premultiplied {tp:?}",
            if how { "Little CMS" } else { "tables" }
        );
    }
}
