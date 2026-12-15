// SPDX-License-Identifier: GPL-3.0-or-later
//! A small merged panorama's DNG, laid out as Lightroom writes one: a
//! linear raw image whose stitched area does not fill its rectangle,
//! its transparency mask (`NewSubFileType` 4, opaque over the stitched
//! area, Deflate as rawler's writer stores a mask), a reduced copy of
//! the mask (`NewSubFileType` 5) where asked, and the XMP packet IFD 0
//! keeps. What `decode::transparency` reads.

use ::rawler::decoders::Camera;
use ::rawler::dng::writer::DngWriter;
use ::rawler::dng::{
    CompressionParams, CropMode, DNG_VERSION_V1_4, DngCompression, DngPhotometricConversion,
};
use ::rawler::formats::tiff::PhotometricInterpretation;
use ::rawler::mask::MaskImage;
use ::rawler::pixarray::PixU16;
use ::rawler::rawimage::{
    BlackLevel, RawImage, RawImageData, RawPhotometricInterpretation, WhiteLevel,
};
use ::rawler::tags::TiffCommonTag;

/// What a [`panorama_dng`] holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Panorama {
    /// The raw image's size.
    pub width: usize,
    pub height: usize,
    /// The mask's opaque rectangle, `[x0, y0, x1, y1]` (the ends past
    /// it), every other pixel 0; none for no mask at all.
    pub opaque: Option<[usize; 4]>,
    /// A reduced copy of the mask, each of its pixels the mean of `n`
    /// by `n` of the mask's, as a resampling blends them.
    pub reduced: Option<usize>,
    /// The XMP packet in IFD 0.
    pub packet: Option<String>,
    /// The raw image in a SubIFD, as Lightroom writes it, rather than
    /// in IFD 0.
    pub in_sub_ifd: bool,
    /// IFD 0's `Orientation`.
    pub orientation: Option<u16>,
}

impl Default for Panorama {
    /// A 64 by 40 frame stitched over all but its lower corners and
    /// bottom: opaque over 4..60 across and 0..34 down, a 16 by 10
    /// copy beside it, no packet.
    fn default() -> Self {
        Panorama {
            width: 64,
            height: 40,
            opaque: Some([4, 0, 60, 34]),
            reduced: Some(4),
            packet: None,
            in_sub_ifd: true,
            orientation: None,
        }
    }
}

/// The mask's samples of `p`, 255 opaque and 0 not.
fn mask_samples(p: &Panorama, [x0, y0, x1, y1]: [usize; 4]) -> Vec<u16> {
    (0..p.height)
        .flat_map(|y| (0..p.width).map(move |x| (x, y)))
        .map(|(x, y)| {
            if (x0..x1).contains(&x) && (y0..y1).contains(&y) {
                255
            } else {
                0
            }
        })
        .collect()
}

/// `p`'s DNG.
pub fn panorama_dng(p: &Panorama) -> Vec<u8> {
    let (w, h) = (p.width, p.height);
    let mut camera = Camera::new();
    camera.make = "Test".into();
    camera.model = "Stitched".into();
    camera.clean_make = camera.make.clone();
    camera.clean_model = camera.model.clone();
    let m = crate::color::WORKING_SPACE
        .from_xyz_matrix()
        .expect("the working space has a matrix");
    camera.color_matrix.insert(
        ::rawler::imgop::xyz::Illuminant::D65,
        m.rows.iter().flatten().map(|v| *v as f32).collect(),
    );
    let mut raw = RawImage::new(
        camera,
        PixU16::new_with(vec![9000; w * h * 3], w * 3, h),
        3,
        [1.0, 1.0, 1.0, f32::NAN],
        RawPhotometricInterpretation::LinearRaw,
        Some(BlackLevel::new(&[0u16, 0, 0], 1, 1, 3)),
        Some(WhiteLevel::new(vec![65535; 3])),
        false,
    );
    let samples = p.opaque.map(|o| mask_samples(p, o));
    raw.transparency_mask = samples
        .clone()
        .map(|s| MaskImage::new(w, h, 8, RawImageData::Integer(s)));
    let mut file = std::io::Cursor::new(Vec::new());
    let mut dng = DngWriter::new(&mut file, DNG_VERSION_V1_4).expect("a writer");
    let mut main = if p.in_sub_ifd {
        dng.subframe(0)
    } else {
        dng.subframe_on_root(0)
    };
    main.raw_image(
        &raw,
        CropMode::ActiveArea,
        DngCompression::Uncompressed,
        DngPhotometricConversion::Original,
        &CompressionParams::default(),
    )
    .expect("the raw image written");
    main.finalize().expect("the raw image's IFD");
    if let (Some(n), Some(s)) = (p.reduced, &samples) {
        let (rw, rh) = (w / n, h / n);
        let small: Vec<u16> = (0..rh)
            .flat_map(|y| (0..rw).map(move |x| (x, y)))
            .map(|(x, y)| {
                let sum: u32 = (0..n)
                    .flat_map(|dy| (0..n).map(move |dx| (dx, dy)))
                    .map(|(dx, dy)| u32::from(s[(y * n + dy) * w + x * n + dx]))
                    .sum();
                (sum as f64 / (n * n) as f64).round() as u16
            })
            .collect();
        let mut copy = dng.subframe(5);
        copy.mask_image(
            &MaskImage::new(rw, rh, 8, RawImageData::Integer(small)),
            PhotometricInterpretation::TransparencyMask,
        )
        .expect("the reduced mask written");
        copy.finalize().expect("the reduced mask's IFD");
    }
    dng.load_base_tags(&raw).expect("the base tags");
    if let Some(o) = p.orientation {
        dng.root_ifd_mut().add_tag(TiffCommonTag::Orientation, o);
    }
    if let Some(packet) = &p.packet {
        dng.xpacket(packet.as_bytes()).expect("the packet");
    }
    dng.close().expect("the DNG closed");
    file.into_inner()
}

/// A packet as Lightroom writes one into a merged panorama's DNG, its
/// description's attributes `crs`.
pub fn packet(crs: &str) -> String {
    format!(
        r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:aux="http://ns.adobe.com/exif/1.0/aux/"
 xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
 aux:IsMergedPanorama="True" crs:ProcessVersion="15.4" crs:LensProfileEnable="0" {crs}/>
</rdf:RDF></x:xmpmeta>
<?xpacket end="w"?>"#
    )
}
