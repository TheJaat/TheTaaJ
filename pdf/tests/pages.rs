//! Whole documents, made here (none copied in), read and drawn: the
//! cross-reference kinds, a table rebuilt, the filters, fonts, pictures,
//! forms, and the limits that hold against hostile files.

use pdf::content::Renderer;
use pdf::font::StandIns;
use pdf::raster::Canvas;
use pdf::{Document, Error, Limits};

/// A PDF made of `objects` (each "N 0 obj" body, numbered from 1), the
/// catalog object 1, with a classic cross-reference table.
fn pdf(objects: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for o in offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes());
    out
}

fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut v = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
    v.extend_from_slice(data);
    v.extend_from_slice(b"\nendstream");
    v
}

/// zlib with stored (not compressed) blocks: FlateDecode's input.
fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let chunks: Vec<&[u8]> = if data.is_empty() { vec![&[][..]] } else { data.chunks(65535).collect() };
    for (i, c) in chunks.iter().enumerate() {
        out.push(u8::from(i + 1 == chunks.len()));
        let n = c.len() as u16;
        out.extend_from_slice(&n.to_le_bytes());
        out.extend_from_slice(&(!n).to_le_bytes());
        out.extend_from_slice(c);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &x in data {
        a = (a + u32::from(x)) % 65521;
        b = (b + a) % 65521;
    }
    out.extend_from_slice(&((b << 16) | a).to_be_bytes());
    out
}

fn one_page(content: &[u8], resources: &str) -> Vec<u8> {
    pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources << {resources} >> >>").into_bytes(),
        stream("", content),
    ])
}

fn draw(data: &[u8], w: u32, h: u32) -> Result<Vec<u8>, Error> {
    let doc = Document::open(data, Limits::default())?;
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas = Canvas::new(w, h, &mut pixels).unwrap();
    Renderer::new(&doc, StandIns::built_in()).render(0, &mut canvas)?;
    Ok(pixels)
}

fn at(pixels: &[u8], w: u32, x: u32, y: u32) -> [u8; 3] {
    let i = ((y * w + x) * 4) as usize;
    [pixels[i], pixels[i + 1], pixels[i + 2]]
}

fn text(data: &[u8]) -> String {
    let doc = Document::open(data, Limits::default()).unwrap();
    Renderer::new(&doc, StandIns::built_in()).text(0).unwrap().iter().map(|t| t.c).collect()
}

#[test]
fn rectangles_in_their_colours_where_they_belong() {
    // Red at the bottom left (y up in the page, down on the canvas),
    // blue at the top right, a CMYK green box, an outlined square.
    let data = one_page(b"1 0 0 rg 0 0 50 50 re f 0 0 1 rg 50 50 50 50 re f 1 0 1 0 k 60 10 20 20 re f 0 G 4 w 10 60 30 30 re S", "");
    let p = draw(&data, 100, 100).unwrap();
    assert_eq!(at(&p, 100, 25, 75), [255, 0, 0], "red, bottom left");
    assert_eq!(at(&p, 100, 75, 25), [0, 0, 255], "blue, top right");
    assert_eq!(at(&p, 100, 70, 80), [0, 255, 0], "CMYK green");
    assert_eq!(at(&p, 100, 10, 25), [0, 0, 0], "the square's left edge");
    assert_eq!(at(&p, 100, 25, 25), [255, 255, 255], "its inside");
}

#[test]
fn a_rotated_page_is_turned() {
    let data = pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 /Rotate 90 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R >>".to_vec(),
        stream("", b"1 0 0 rg 0 0 100 100 re f"),
    ]);
    let doc = Document::open(&data, Limits::default()).unwrap();
    assert_eq!(doc.page(0).unwrap().size(), (100.0, 200.0));
    let mut pixels = vec![0u8; 100 * 200 * 4];
    let mut canvas = Canvas::new(100, 200, &mut pixels).unwrap();
    Renderer::new(&doc, StandIns::built_in()).render(0, &mut canvas).unwrap();
    // The left half of the page, turned clockwise, is the top half.
    assert_eq!(at(&pixels, 100, 50, 50), [255, 0, 0]);
    assert_eq!(at(&pixels, 100, 50, 150), [255, 255, 255]);
}

#[test]
fn text_is_drawn_and_read() {
    let data = one_page(b"BT /F1 24 Tf 10 40 Td (Hello) Tj ( world) Tj 0 -30 Td [(Sec)-250(ond)] TJ ET", "/Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Courier >> >>");
    assert_eq!(text(&data), "Hello world\nSec ond");
    let p = draw(&data, 100, 100).unwrap();
    let dark = (0..100 * 100).filter(|i| p[i * 4] < 128).count();
    assert!(dark > 100, "ink on the page: {dark}");
}

#[test]
fn flate_and_a_picture() {
    let content = zlib_stored(b"q 100 0 0 100 0 0 cm /Im1 Do Q");
    let picture = [255u8, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 0];
    let data = pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources << /XObject << /Im1 5 0 R >> >> >>".to_vec(),
        stream("/Filter /FlateDecode", &content),
        stream("/Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /ASCIIHexDecode", hex(&picture).as_bytes()),
    ]);
    let p = draw(&data, 100, 100).unwrap();
    // Row 0 of the picture at the top.
    assert_eq!(at(&p, 100, 25, 25), [255, 0, 0]);
    assert_eq!(at(&p, 100, 75, 25), [0, 255, 0]);
    assert_eq!(at(&p, 100, 25, 75), [0, 0, 255]);
    assert_eq!(at(&p, 100, 75, 75), [255, 255, 0]);
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect::<String>() + ">"
}

#[test]
fn an_inline_picture_and_a_form() {
    let data = pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources << /XObject << /Fm 5 0 R >> >> >>".to_vec(),
        stream("", b"q 50 0 0 50 0 0 cm BI /W 1 /H 1 /CS /RGB /BPC 8 ID \x00\x00\xff EI Q /Fm Do"),
        // The form draws itself too: not followed.
        stream("/Type /XObject /Subtype /Form /BBox [0 0 100 100] /Matrix [1 0 0 1 50 50] /Resources << /XObject << /Fm 5 0 R >> >>", b"0 1 0 rg 0 0 100 100 re f /Fm Do"),
    ]);
    let p = draw(&data, 100, 100).unwrap();
    assert_eq!(at(&p, 100, 25, 75), [0, 0, 255], "inline, bottom left");
    assert_eq!(at(&p, 100, 75, 25), [0, 255, 0], "the form, moved, clipped to its box");
    assert_eq!(at(&p, 100, 75, 75), [255, 255, 255]);
}

#[test]
fn a_broken_table_is_rebuilt() {
    let mut data = one_page(b"1 0 0 rg 0 0 100 100 re f", "");
    // Every offset wrong, startxref too.
    let at = data.windows(4).position(|w| w == b"xref").unwrap();
    for b in &mut data[at + 20..at + 60] {
        if b.is_ascii_digit() {
            *b = b'9';
        }
    }
    let p = draw(&data, 10, 10).unwrap();
    assert_eq!(at_pixel(&p), [255, 0, 0]);
    // No table at all, nor trailer.
    let cut = data.windows(4).position(|w| w == b"xref").unwrap();
    let p = draw(&data[..cut], 10, 10).unwrap();
    assert_eq!(at_pixel(&p), [255, 0, 0]);
}

fn at_pixel(p: &[u8]) -> [u8; 3] {
    [p[0], p[1], p[2]]
}

#[test]
fn a_cross_reference_stream_and_an_object_stream() {
    // Objects 2 and 3 in object stream 4; 1 and 5 plain; 6 the xref stream.
    let mut out = b"%PDF-1.5\n".to_vec();
    let o1 = out.len();
    out.extend_from_slice(b"1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n");
    let (a, b) = ("<< /Type /Pages /Kids [3 0 R] /Count 1 >> ", "<< /Type /Page /Parent 2 0 R /Contents 5 0 R >>");
    let head = format!("2 0 3 {} ", a.len());
    let first = head.len();
    let inside = format!("{head}{a}{b}").into_bytes();
    let o4 = out.len();
    out.extend_from_slice(&stream(&format!("/Type /ObjStm /N 2 /First {first}"), &inside));
    out.splice(o4..o4, b"4 0 obj ".iter().copied());
    out.extend_from_slice(b" endobj\n");
    let o5 = out.len();
    out.extend_from_slice(b"5 0 obj ");
    out.extend_from_slice(&stream("", b"0 0 1 rg 0 0 612 792 re f"));
    out.extend_from_slice(b" endobj\n");
    let o6 = out.len();
    let mut rows = Vec::new();
    let row = |t: u8, a: usize, b: u8| [t, (a >> 8) as u8, a as u8, b];
    rows.extend(row(0, 0, 0));
    rows.extend(row(1, o1, 0));
    rows.extend(row(2, 4, 0));
    rows.extend(row(2, 4, 1));
    rows.extend(row(1, o4, 0));
    rows.extend(row(1, o5, 0));
    rows.extend(row(1, o6, 0));
    out.extend_from_slice(b"6 0 obj ");
    out.extend_from_slice(&stream("/Type /XRef /Size 7 /W [1 2 1] /Root 1 0 R", &rows));
    out.extend_from_slice(format!(" endobj\nstartxref\n{o6}\n%%EOF\n").as_bytes());
    let doc = Document::open(&out, Limits::default()).unwrap();
    assert_eq!(doc.page_count(), 1);
    assert_eq!(doc.page(0).unwrap().size(), (612.0, 792.0), "the default, Letter");
    let p = draw(&out, 10, 10).unwrap();
    assert_eq!(at_pixel(&p), [0, 0, 255]);
}

#[test]
fn hostile_files_are_refused_or_bounded() {
    // Not a PDF; empty; encrypted.
    assert!(matches!(Document::open(b"hello", Limits::default()), Err(Error::Broken(_))));
    assert!(Document::open(b"", Limits::default()).is_err());
    let mut enc = one_page(b"", "");
    let t = enc.windows(7).position(|w| w == b"/Root 1").unwrap();
    enc.splice(t..t, b"/Encrypt << /Filter /Standard >> ".iter().copied());
    assert_eq!(Document::open(&enc, Limits::default()).err(), Some(Error::Encrypted));
    // A page tree that loops: no pages, not a hang.
    let looped = pdf(&[b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(), b"<< /Type /Pages /Kids [2 0 R 3 0 R] /Count 2 >>".to_vec(), b"<< /Type /Pages /Kids [2 0 R] /Count 1 >>".to_vec()]);
    assert!(Document::open(&looped, Limits::default()).map(|d| d.page_count()).unwrap_or(0) == 0);
    // Arrays nested a million deep: refused, no stack overflow.
    let deep = one_page(&[b'['; 1_000_000], "");
    let _ = draw(&deep, 10, 10);
    let deep_object = pdf(&[b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(), [b'['; 100_000].to_vec()]);
    let _ = Document::open(&deep_object, Limits::default());
    // A page of endless work: stopped by the budget.
    let busy: Vec<u8> = b"0 0 100 100 re f ".repeat(200_000);
    let limits = Limits { work: 100_000, ..Limits::default() };
    let data = one_page(&busy, "");
    let doc = Document::open(&data, limits).unwrap();
    let mut pixels = vec![0u8; 400 * 400 * 4];
    let mut canvas = Canvas::new(400, 400, &mut pixels).unwrap();
    assert_eq!(Renderer::new(&doc, StandIns::built_in()).render(0, &mut canvas), Err(Error::TooMuchWork));
    // A picture claiming to be enormous: not drawn, no allocation.
    let big = pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources << /XObject << /I 5 0 R >> >> >>".to_vec(),
        stream("", b"100 0 0 100 0 0 cm /I Do"),
        stream("/Subtype /Image /Width 100000 /Height 100000 /BitsPerComponent 8 /ColorSpace /DeviceRGB", b"abc"),
    ]);
    assert!(draw(&big, 10, 10).is_ok());
    // A stream whose Length lies, one whose Flate data is junk.
    let lying = pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents [4 0 R 5 0 R] >>".to_vec(),
        b"<< /Length 99999999 >>\nstream\n1 0 0 rg 0 0 100 100 re f\nendstream".to_vec(),
        stream("/Filter /FlateDecode", b"\x78\x9c junk junk"),
    ]);
    let p = draw(&lying, 10, 10).unwrap();
    assert_eq!(at_pixel(&p), [255, 0, 0], "the Length found from endstream");
}

#[test]
fn every_cut_of_a_document_is_no_panic() {
    let data = one_page(b"BT /F1 24 Tf 10 40 Td (Hi) Tj ET 1 0 0 rg 0 0 50 50 re f", "/Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Times-Roman >> >>");
    for n in (0..data.len()).step_by(7) {
        let _ = draw(&data[..n], 20, 20);
    }
    let mut changed = data.clone();
    for i in (0..changed.len()).step_by(3) {
        let was = changed[i];
        changed[i] = was.wrapping_add(0x41);
        let _ = draw(&changed, 20, 20);
        changed[i] = was;
    }
}
