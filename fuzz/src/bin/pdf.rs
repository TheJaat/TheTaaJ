//! A PDF, as pdfrender reads it (pdf/, pdf-1): the file opened (header,
//! cross-reference tables and streams, a table rebuilt, the page tree),
//! each page drawn small and its text read - every parser it reaches:
//! objects, filters, fonts (TrueType, CFF, CMaps, Type 3), pictures and
//! the content streams. Limits smaller than pdfrender's, so a run is
//! fast; none of the bounds is turned off.
#![no_main]
fuzz::fuzz_target!(|data: &[u8]| { one(data) });

fn one(data: &[u8]) {
    let limits = pdf::Limits { decoded: 8 << 20, stream: 4 << 20, work: 200_000, picture_pixels: 1 << 20, ..pdf::Limits::default() };
    let Ok(doc) = pdf::Document::open(data, limits) else { return };
    let mut renderer = pdf::content::Renderer::new(&doc, pdf::font::StandIns::built_in());
    let mut pixels = vec![0u8; 48 * 64 * 4];
    for page in 0..doc.page_count().min(4) {
        if let Some(mut canvas) = pdf::raster::Canvas::new(48, 64, &mut pixels) {
            let _ = renderer.render(page, &mut canvas);
        }
        let _ = renderer.text(page);
    }
}
