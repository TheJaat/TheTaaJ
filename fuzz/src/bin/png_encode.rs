//! The PNG encoder (image/src/png.rs's `encode`, and `deflate`; paint-1,
//! K236): a picture made from the input - its size from the first two
//! bytes, its pixels from the rest, opaque or not - written, read back
//! with the decoder, and compared. Any difference is a panic: the
//! encoder wrote something that is not that picture. The compressor
//! alone too, on the raw input.
#![no_main]

fn picture(data: &[u8]) {
    let [w, h, flags, rest @ ..] = data else { return };
    // Up to 256x64: the rows' filters, the window and long runs are all
    // reached, and an input is quick.
    let (width, height) = (u32::from(*w) + 1, u32::from(*h & 63) + 1);
    let opaque = flags & 1 != 0;
    let count = (width * height) as usize;
    let pixels: Vec<[u8; 4]> = (0..count)
        .map(|i| {
            // Short inputs repeat: long runs, as a painted picture has.
            let at = if rest.is_empty() { 0 } else { (i * 4) % rest.len() };
            let b = |k: usize| rest.get(at + k).copied().unwrap_or(0);
            [b(0), b(1), b(2), if opaque { 255 } else { b(3) }]
        })
        .collect();
    let p = image::Picture { width, height, pixels };
    let file = image::png::encode(&p);
    let back = image::png::decode(&file, image::Limits { side: 1024, pixels: 1 << 20 }).expect("the encoder's file does not decode");
    assert!(back == p, "the encoder's file decodes to another picture");
}

fuzz::fuzz_target!(|data: &[u8]| {
    picture(data);
    let packed = image::deflate::zlib(data);
    assert!(image::inflate::zlib(&packed, data.len()).as_deref() == Ok(data), "deflate's stream does not inflate to its input");
});
