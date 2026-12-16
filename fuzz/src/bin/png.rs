//! The PNG decoder (image/src/png.rs, K122): a file anyone may have
//! written - chunks, zlib, filters, interlacing - to pixels.
#![no_main]
fuzz::fuzz_target!(|data: &[u8]| {
    // Small limits: a fuzzer's input that says "65535 x 65535" must be
    // refused, not allocated.
    let _ = image::png::decode(data, image::Limits { side: 1024, pixels: 1 << 20 });
    let _ = image::inflate::zlib(data, 1 << 20);
    let _ = image::inflate::inflate(data, 1 << 20);
    // An HTTP body (browse-gzip-1): Content-Encoding gzip and deflate.
    let _ = image::inflate::gzip(data, 1 << 20);
    let _ = image::inflate::http_deflate(data, 1 << 20);
});
