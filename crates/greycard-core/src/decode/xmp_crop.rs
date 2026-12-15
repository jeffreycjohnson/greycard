// SPDX-License-Identifier: GPL-3.0-or-later
//! Lightroom's crop as its `crs:` settings write it, read from an XMP
//! packet: what the Lightroom import lays onto an edit
//! (`greycard_edit_io::lightroom::crop`), and what a DNG Lightroom
//! wrote keeps in its own packet for a crop not applied to its pixels
//! (a merged panorama's), which the decode takes as the frame's
//! default (`decode::transparency`). The packet is the file's word:
//! only the camera raw settings' keys of its top-level descriptions are
//! read, and a value that is no finite number is no crop.

use std::collections::BTreeMap;

/// The Camera Raw settings namespace.
const CRS: &str = "http://ns.adobe.com/camera-raw-settings/1.0/";

/// The RDF namespace, whose `Description` elements hold the settings.
const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";

/// The longest packet parsed: [`super::rating::MOST`], the most a
/// packet is read to.
const MOST: usize = super::rating::MOST as usize;

/// Lightroom's crop: two opposite corners of the cropped rectangle, as
/// shares of the file's width and height before any turn, and the angle
/// it is turned by, in degrees. The corner at `left`, `top` is the
/// rectangle's own top left, and its sides run along the angle: the
/// width along (cos, sin), the height along (-sin, cos), down being
/// positive. Checked against the cropped sizes the catalog keeps beside
/// the settings, to the pixel, at -0.24 and 1.1 degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Crop {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub angle: f64,
}

/// The keys of Lightroom's crop that hold numbers.
pub const KEYS: [&str; 5] = [
    "CropLeft",
    "CropTop",
    "CropRight",
    "CropBottom",
    "CropAngle",
];

/// A crop key's number, none when it is not a finite one.
fn finite(text: &str) -> Option<f64> {
    text.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Whether the settings say there is no crop (`HasCrop` false).
fn says_none(words: &BTreeMap<String, String>) -> bool {
    words
        .get("HasCrop")
        .is_some_and(|v| v.eq_ignore_ascii_case("false"))
}

impl Crop {
    /// Whether the settings hold a crop that does not read: one of its
    /// keys there and no finite number (`NaN`, `inf`, or no number at
    /// all), with `HasCrop` not saying there is none. That is a file
    /// written wrong, not an edge left at the file's own, and no
    /// rectangle can be told from it.
    pub fn unreadable(words: &BTreeMap<String, String>) -> bool {
        !says_none(words)
            && KEYS
                .iter()
                .any(|k| words.get(*k).is_some_and(|v| finite(v).is_none()))
    }

    /// The crop the settings hold, none when they hold none: the
    /// catalog writes the edges only when the frame is cropped, an
    /// absent edge at the file's own. None too for a crop that does
    /// not read ([`Self::unreadable`]), which a caller with a report
    /// says.
    pub fn of(words: &BTreeMap<String, String>) -> Option<Crop> {
        if Self::unreadable(words) {
            return None;
        }
        let num = |k: &str| words.get(k).and_then(|v| finite(v));
        let crop = Crop {
            left: num("CropLeft").unwrap_or(0.0),
            top: num("CropTop").unwrap_or(0.0),
            right: num("CropRight").unwrap_or(1.0),
            bottom: num("CropBottom").unwrap_or(1.0),
            angle: num("CropAngle").unwrap_or(0.0),
        };
        let none = Crop {
            left: 0.0,
            top: 0.0,
            right: 1.0,
            bottom: 1.0,
            angle: 0.0,
        };
        (!says_none(words) && crop != none && crop.right > crop.left && crop.bottom > crop.top)
            .then_some(crop)
    }

    /// The angle in radians.
    pub fn radians(&self) -> f64 {
        self.angle.to_radians()
    }

    /// The cropped rectangle's width and height in pixels, for a file of
    /// `w` by `h` before any turn: the diagonal between the corners taken
    /// along the turned sides.
    pub fn size(&self, w: f64, h: f64) -> (f64, f64) {
        let (dx, dy) = ((self.right - self.left) * w, (self.bottom - self.top) * h);
        let (s, c) = self.radians().sin_cos();
        ((dx * c + dy * s).abs(), (-dx * s + dy * c).abs())
    }

    /// The rectangle's four corners in pixels of a file `w` by `h` in its
    /// own way up, clockwise from its own top left.
    pub fn corners(&self, w: f64, h: f64) -> [(f64, f64); 4] {
        let (cw, ch) = self.size(w, h);
        let (s, c) = self.radians().sin_cos();
        let p0 = (self.left * w, self.top * h);
        let p1 = (p0.0 + cw * c, p0.1 + cw * s);
        let p3 = (p0.0 - ch * s, p0.1 + ch * c);
        let p2 = (p1.0 - ch * s, p1.1 + ch * c);
        [p0, p1, p2, p3]
    }
}

/// The `crs:` settings of the packet's top-level descriptions, as
/// attributes or as elements of plain text, by their local names: the
/// keys [`Crop::of`] reads. Empty for a packet that does not parse or
/// is past [`MOST`].
pub fn words(xml: &str) -> BTreeMap<String, String> {
    let mut words = BTreeMap::new();
    if xml.len() > MOST {
        return words;
    }
    let Ok(doc) = roxmltree::Document::parse(xml) else {
        return words;
    };
    for desc in tops(&doc) {
        for a in desc.attributes().filter(|a| a.namespace() == Some(CRS)) {
            words.insert(a.name().to_string(), a.value().to_string());
        }
        for child in desc
            .children()
            .filter(|n| n.is_element() && n.tag_name().namespace() == Some(CRS))
        {
            if child.children().any(|n| n.is_element()) {
                continue;
            }
            if let Some(text) = child.text().map(str::trim).filter(|t| !t.is_empty()) {
                words.insert(child.tag_name().name().to_string(), text.to_string());
            }
        }
    }
    words
}

/// The aux namespace, Adobe's for the EXIF it adds.
const AUX: &str = "http://ns.adobe.com/exif/1.0/aux/";

/// Whether the packet's top-level descriptions say the picture is a
/// panorama Lightroom merged (`aux:IsMergedPanorama` true, as an
/// attribute or an element). False for a packet that does not parse.
pub fn says_merged_panorama(packet: &[u8]) -> bool {
    let Ok(xml) = std::str::from_utf8(packet) else {
        return false;
    };
    let xml = xml.trim_end_matches('\0');
    if xml.len() > MOST {
        return false;
    }
    let Ok(doc) = roxmltree::Document::parse(xml) else {
        return false;
    };
    let yes = |v: &str| v.trim().eq_ignore_ascii_case("true");
    tops(&doc).any(|desc| {
        desc.attributes()
            .any(|a| a.namespace() == Some(AUX) && a.name() == "IsMergedPanorama" && yes(a.value()))
            || desc.children().any(|n| {
                n.is_element()
                    && n.tag_name().namespace() == Some(AUX)
                    && n.tag_name().name() == "IsMergedPanorama"
                    && n.text().is_some_and(yes)
            })
    })
}

/// The descriptions right under `rdf:RDF`: one a profile's look
/// carries inside the settings is the profile's, not the picture's.
fn tops<'a, 'i>(doc: &'a roxmltree::Document<'i>) -> impl Iterator<Item = roxmltree::Node<'a, 'i>> {
    doc.descendants().filter(|n| {
        n.tag_name().namespace() == Some(RDF)
            && n.tag_name().name() == "Description"
            && n.parent_element().is_some_and(|p| {
                p.tag_name().namespace() == Some(RDF) && p.tag_name().name() == "RDF"
            })
    })
}

/// The crop a DNG's own packet holds for a picture it has not applied
/// to its pixels: `HasCrop` true, `AlreadyApplied` not true, and a crop
/// [`Crop::of`] reads. None for a packet without, one that does not
/// parse, and one that is not text.
pub fn not_applied(packet: &[u8]) -> Option<Crop> {
    let words = words(std::str::from_utf8(packet).ok()?.trim_end_matches('\0'));
    let says = |k: &str| words.get(k).map(|v| v.trim().eq_ignore_ascii_case("true"));
    if says("HasCrop") != Some(true) || says("AlreadyApplied") == Some(true) {
        return None;
    }
    Crop::of(&words)
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::testing::panorama::packet;

    const CROP: &str = r#"crs:CropTop="0.0629" crs:CropLeft="0.037224" crs:CropBottom="0.959231" crs:CropRight="0.881388" crs:CropAngle="0""#;

    /// A crop not applied is read, as attributes or as elements; one
    /// applied, one `HasCrop` false or silent on, none.
    #[test]
    fn a_crop_not_applied_is_read() {
        let want = Crop {
            left: 0.037224,
            top: 0.0629,
            right: 0.881388,
            bottom: 0.959231,
            angle: 0.0,
        };
        let open = format!(r#"crs:HasCrop="True" crs:AlreadyApplied="False" {CROP}"#);
        assert_eq!(not_applied(packet(&open).as_bytes()), Some(want));
        // Elements, and no AlreadyApplied at all.
        let elements = packet("").replace(
            "/>\n</rdf:RDF>",
            "><crs:HasCrop>True</crs:HasCrop><crs:CropTop>0.0629</crs:CropTop>\
             <crs:CropLeft>0.037224</crs:CropLeft><crs:CropBottom>0.959231</crs:CropBottom>\
             <crs:CropRight>0.881388</crs:CropRight></rdf:Description>\n</rdf:RDF>",
        );
        assert_eq!(not_applied(elements.as_bytes()), Some(want));
        for other in [
            format!(r#"crs:HasCrop="True" crs:AlreadyApplied="True" {CROP}"#),
            format!(r#"crs:HasCrop="False" crs:AlreadyApplied="False" {CROP}"#),
            format!(r#"crs:AlreadyApplied="False" {CROP}"#),
            r#"crs:HasCrop="True" crs:AlreadyApplied="False" crs:CropTop="nan""#.to_string(),
        ] {
            assert_eq!(not_applied(packet(&other).as_bytes()), None, "{other}");
        }
    }

    /// A packet that is not XML, not text, or past the most read, is
    /// no crop and no panic; a padded packet reads.
    #[test]
    fn a_damaged_packet_is_no_crop() {
        let open = format!(r#"crs:HasCrop="True" crs:AlreadyApplied="False" {CROP}"#);
        let good = packet(&open);
        assert!(not_applied(format!("{good}\0\0\0").as_bytes()).is_some());
        for cut in [10, good.len() / 2, good.len() - 30] {
            assert_eq!(not_applied(&good.as_bytes()[..cut]), None);
        }
        assert_eq!(not_applied(&[0xff, 0xfe, 0x00, 0x80]), None);
        let long = good.replace(
            "<?xpacket end",
            &format!("{}<?xpacket end", " ".repeat(MOST)),
        );
        assert_eq!(not_applied(long.as_bytes()), None);
    }
}
