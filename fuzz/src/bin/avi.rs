//! The AVI reader (image/src/avi.rs, K236's video player): a film's
//! headers, its chunks one by one, its index - each frame's bytes read,
//! and decoded as a JPEG as the player would.
#![no_main]

fn film(data: &[u8]) {
    let mut source = data;
    let Ok(avi) = image::avi::open(&mut source) else { return };
    let mut chunks = image::avi::Chunks::new(&avi);
    let mut bytes = Vec::new();
    while let Ok(Some(chunk)) = chunks.next(&avi, &mut source) {
        if image::avi::read_chunk(&mut source, &chunk, &mut bytes).is_ok() && chunk.what == image::avi::What::Frame {
            let _ = image::jpeg::decode(&bytes, image::Limits { side: 1024, pixels: 1 << 20 });
        }
    }
    if let Some(mut index) = image::avi::Index::new(&avi) {
        while let Ok(Some(entry)) = index.next(&avi, &mut source) {
            let _ = image::avi::Chunks::from(&avi, entry.at).next(&avi, &mut source);
        }
    }
}

fuzz::fuzz_target!(|data: &[u8]| {
    film(data);
});
