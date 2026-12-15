//! The camera's frame read from a raw's head: an Olympus note's aspect
//! frame, and a DNG's transparency mask with the crop its XMP packet
//! keeps (its IFDs, SubIFDs, and chain; its mask's strips or tiles,
//! uncompressed, Deflate, or JPEG XL; the packet's `crs:` crop). Never a
//! panic, and a frame found lies inside its area and is not empty.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Some(c) = greycard_core::decode::camera_frame_bytes(data) {
        let (a, f) = (c.area, c.frame);
        assert!(f.width > 0 && f.height > 0);
        assert!(f.x >= a.x && f.y >= a.y);
        assert!(f.x + f.width <= a.x + a.width && f.y + f.height <= a.y + a.height);
    }
});
