//! The JPEG decoder (image/src/jpeg.rs, K122): markers, Huffman tables,
//! baseline and progressive scans, to pixels.
#![no_main]
fuzz::fuzz_target!(|data: &[u8]| {
    let _ = image::jpeg::decode(data, image::Limits { side: 1024, pixels: 1 << 20 });
});
