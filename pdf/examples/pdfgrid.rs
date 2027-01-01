//! pdfgrid FILE [WIDTH] - on the host, a PDF as pdfview's `--grid` logs
//! it: each page's size, the 16 x 16 map of its colours at WIDTH pixels
//! across (default 400), and its text - to check the renderer by hand
//! and the boot test's expectations (pdf-1).

use pdf::content::Renderer;
use pdf::font::StandIns;
use pdf::raster::Canvas;
use pdf::view;
use pdf::{Document, Limits};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let Some(path) = args.get(1) else {
        eprintln!("usage: pdfgrid FILE [WIDTH]");
        std::process::exit(2);
    };
    let width: u32 = args.get(2).and_then(|w| w.parse().ok()).unwrap_or(400);
    let data = std::fs::read(path).expect("the file");
    let doc = match Document::open(&data, Limits::default()) {
        Ok(doc) => doc,
        Err(e) => {
            println!("{path}: {}", e.describe());
            return;
        }
    };
    println!("{path}: {} pages", doc.page_count());
    let mut renderer = Renderer::new(&doc, StandIns::built_in());
    for n in 0..doc.page_count() {
        let (w, h) = doc.page(n).unwrap().size();
        let (cw, ch) = view::canvas_size((w, h), view::Zoom::FitWidth, (width, 100), 1);
        let mut pixels = vec![0u8; (cw * ch * 4) as usize];
        let mut canvas = Canvas::new(cw, ch, &mut pixels).unwrap();
        let drawn = renderer.render(n, &mut canvas);
        println!("page {}: {w}x{h} pt, at {cw}x{ch}: {drawn:?}", n + 1);
        for row in view::colour_map(&pixels, cw, ch, 16) {
            println!("  {row}");
        }
        let text: String = renderer.text(n).map(|t| t.iter().map(|c| c.c).collect()).unwrap_or_default();
        println!("  text: {text:?}");
    }
}
