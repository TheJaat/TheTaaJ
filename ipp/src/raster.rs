//! PWG Raster (PWG 5102.4): the page format every IPP Everywhere printer
//! takes ("image/pwg-raster"). A stream is the sync word "RaS2", then
//! for each page a 1796-byte header and its lines, compressed.
//!
//! The header is CUPS's `cups_page_header2_t` with the fields PWG 5102.4
//! §4.3 names; all integers big-endian. Only what a page of 8-bit sRGB
//! or sGray needs is written; the rest stays zero, as the spec allows.
//!
//! A line is coded as: a byte N, the line is repeated N+1 times; then
//! runs - a byte 0..=127 says the next pixel is repeated that plus one
//! times, a byte 129..=255 says 257 minus it pixels follow as they are.
//! 128, which PWG 5102.4 leaves reserved and no writer makes, is read as
//! CUPS reads it: 257 - 128 = 129 pixels as they are (`write` never
//! writes it).

use alloc::string::String;
use alloc::vec::Vec;

pub const SYNC: &[u8; 4] = b"RaS2";
pub const HEADER: usize = 1796;

/// Color spaces (PWG 5102.4 §4.3.1.23).
pub const SGRAY: u32 = 18;
pub const SRGB: u32 = 19;

// Field offsets in the header.
/// MediaClass, a string of 64: "PwgRaster" (PWG 5102.4 §4.3.1.1).
const MEDIA_CLASS: usize = 0;
const HW_RESOLUTION: usize = 276;
const PAGE_SIZE: usize = 352;
const WIDTH: usize = 372;
const HEIGHT: usize = 376;
const BITS_PER_COLOR: usize = 384;
const BITS_PER_PIXEL: usize = 388;
const BYTES_PER_LINE: usize = 392;
const COLOR_ORDER: usize = 396;
const COLOR_SPACE: usize = 400;
const NUM_COLORS: usize = 420;
const TOTAL_PAGE_COUNT: usize = 452;
const PAGE_SIZE_NAME: usize = 1732;

/// The largest page `read` takes: 20000 pixels a side, 1 GiB in all,
/// so a hostile stream cannot ask for more memory than that.
pub const SIDE_MAX: u32 = 20000;
pub const PAGE_BYTES_MAX: usize = 1 << 30;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub width: u32,
    pub height: u32,
    /// Dots per inch, across and down.
    pub dpi: (u32, u32),
    /// SRGB (3 bytes a pixel) or SGRAY (1).
    pub color_space: u32,
    /// The media size in points (1/72 inch), and its PWG name
    /// (`iso_a4_210x297mm`).
    pub size_points: (u32, u32),
    pub size_name: String,
    /// The pixels, line after line.
    pub pixels: Vec<u8>,
}

impl Page {
    pub fn channels(&self) -> usize {
        if self.color_space == SRGB { 3 } else { 1 }
    }

    fn line_bytes(&self) -> usize {
        self.width as usize * self.channels()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Not "RaS2".
    Sync,
    /// Shorter than its header or lines.
    Short,
    /// A header this reader does not take: not 8 bits a color, not
    /// chunky, a color space other than sRGB or sGray, sizes past the
    /// limits or not matching.
    Header,
    /// Runs past the end of a line.
    Runs,
}

fn put(header: &mut [u8], at: usize, value: u32) {
    header[at..at + 4].copy_from_slice(&value.to_be_bytes());
}

fn get(header: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]])
}

/// The start of a stream.
pub fn start() -> Vec<u8> {
    SYNC.to_vec()
}

/// `page`, one of a stream of `pages` pages, appended to `out`.
pub fn write(page: &Page, pages: u32, out: &mut Vec<u8>) {
    let mut writer = PageWriter::start(page, pages, out);
    let line_bytes = page.line_bytes();
    if line_bytes > 0 {
        for line in page.pixels.chunks(line_bytes) {
            writer.line(line, out);
        }
    }
    writer.finish(out);
}

/// A page written a line at a time (`print`: a picture scaled to 300 dpi
/// is 26 MB a page, never held whole). Alike lines in a row are one
/// line and a repeat count, as PWG 5102.4 writes them.
pub struct PageWriter {
    line_bytes: usize,
    channels: usize,
    /// The line last given, not yet written, and how many times in a row.
    held: Vec<u8>,
    repeat: usize,
}

impl PageWriter {
    /// The page's header appended to `out` (its `pixels` are not read).
    pub fn start(page: &Page, pages: u32, out: &mut Vec<u8>) -> PageWriter {
        let mut header = [0u8; HEADER];
        header[MEDIA_CLASS..MEDIA_CLASS + 9].copy_from_slice(b"PwgRaster");
        put(&mut header, HW_RESOLUTION, page.dpi.0);
        put(&mut header, HW_RESOLUTION + 4, page.dpi.1);
        put(&mut header, PAGE_SIZE, page.size_points.0);
        put(&mut header, PAGE_SIZE + 4, page.size_points.1);
        put(&mut header, WIDTH, page.width);
        put(&mut header, HEIGHT, page.height);
        put(&mut header, BITS_PER_COLOR, 8);
        put(&mut header, BITS_PER_PIXEL, 8 * page.channels() as u32);
        put(&mut header, BYTES_PER_LINE, page.line_bytes() as u32);
        put(&mut header, COLOR_ORDER, 0);
        put(&mut header, COLOR_SPACE, page.color_space);
        put(&mut header, NUM_COLORS, page.channels() as u32);
        put(&mut header, TOTAL_PAGE_COUNT, pages);
        let name = page.size_name.as_bytes();
        let length = name.len().min(63);
        header[PAGE_SIZE_NAME..PAGE_SIZE_NAME + length].copy_from_slice(&name[..length]);
        out.extend_from_slice(&header);
        PageWriter { line_bytes: page.line_bytes(), channels: page.channels(), held: Vec::new(), repeat: 0 }
    }

    /// The next line (`line_bytes` bytes; a shorter one is filled with
    /// white, a longer one cut).
    pub fn line(&mut self, line: &[u8], out: &mut Vec<u8>) {
        let line = &line[..line.len().min(self.line_bytes)];
        let same = self.repeat > 0 && self.held.len() == self.line_bytes && self.held[..line.len()] == *line && self.held[line.len()..].iter().all(|&b| b == 255);
        if same && self.repeat < 256 {
            self.repeat += 1;
            return;
        }
        self.flush(out);
        self.held.clear();
        self.held.extend_from_slice(line);
        self.held.resize(self.line_bytes, 255);
        self.repeat = 1;
    }

    fn flush(&mut self, out: &mut Vec<u8>) {
        if self.repeat > 0 {
            out.push((self.repeat - 1) as u8);
            encode_line(&self.held, self.channels, out);
            self.repeat = 0;
        }
    }

    /// The page's last lines written.
    pub fn finish(mut self, out: &mut Vec<u8>) {
        self.flush(out);
    }
}

fn encode_line(line: &[u8], channels: usize, out: &mut Vec<u8>) {
    let pixels: Vec<&[u8]> = line.chunks(channels).collect();
    let mut x = 0;
    while x < pixels.len() {
        let mut same = 1;
        while x + same < pixels.len() && same < 128 && pixels[x + same] == pixels[x] {
            same += 1;
        }
        if same > 1 {
            out.push((same - 1) as u8);
            out.extend_from_slice(pixels[x]);
            x += same;
            continue;
        }
        // Pixels as they are, up to the next two alike (or 128).
        let mut count = 1;
        while x + count < pixels.len() && count < 128 && !(x + count + 1 < pixels.len() && pixels[x + count] == pixels[x + count + 1]) {
            count += 1;
        }
        // One pixel alone is a run of one: code 0 (257 - 1 is no byte).
        out.push(if count == 1 { 0 } else { (257 - count) as u8 });
        for pixel in &pixels[x..x + count] {
            out.extend_from_slice(pixel);
        }
        x += count;
    }
}

/// A stream's pages (for the tests, and to check what `print` sends).
pub fn read(bytes: &[u8]) -> Result<Vec<Page>, Error> {
    if bytes.get(..4) != Some(SYNC.as_slice()) {
        return Err(Error::Sync);
    }
    let mut at = 4;
    let mut pages = Vec::new();
    while at < bytes.len() {
        let header = bytes.get(at..at + HEADER).ok_or(Error::Short)?;
        at += HEADER;
        let width = get(header, WIDTH);
        let height = get(header, HEIGHT);
        let color_space = get(header, COLOR_SPACE);
        let channels: u32 = match color_space {
            SRGB => 3,
            SGRAY => 1,
            _ => return Err(Error::Header),
        };
        if get(header, BITS_PER_COLOR) != 8 || get(header, BITS_PER_PIXEL) != 8 * channels || get(header, COLOR_ORDER) != 0 || get(header, BYTES_PER_LINE) != width.wrapping_mul(channels) || width == 0 || height == 0 || width > SIDE_MAX || height > SIDE_MAX {
            return Err(Error::Header);
        }
        let line_bytes = (width * channels) as usize;
        let total = line_bytes.checked_mul(height as usize).filter(|&t| t <= PAGE_BYTES_MAX).ok_or(Error::Header)?;
        let name_bytes = &header[PAGE_SIZE_NAME..PAGE_SIZE_NAME + 64];
        let name_end = name_bytes.iter().position(|&b| b == 0).unwrap_or(64);
        let mut page = Page {
            width,
            height,
            dpi: (get(header, HW_RESOLUTION), get(header, HW_RESOLUTION + 4)),
            color_space,
            size_points: (get(header, PAGE_SIZE), get(header, PAGE_SIZE + 4)),
            size_name: String::from_utf8_lossy(&name_bytes[..name_end]).into_owned(),
            pixels: Vec::new(),
        };
        let channels = channels as usize;
        let mut line = Vec::with_capacity(line_bytes);
        // Grown as lines come, so a header alone cannot claim 1 GiB.
        while page.pixels.len() < total {
            let repeat = usize::from(*bytes.get(at).ok_or(Error::Short)?) + 1;
            at += 1;
            line.clear();
            while line.len() < line_bytes {
                let code = *bytes.get(at).ok_or(Error::Short)?;
                at += 1;
                if code < 128 {
                    let pixel = bytes.get(at..at + channels).ok_or(Error::Short)?;
                    at += channels;
                    for _ in 0..=code {
                        line.extend_from_slice(pixel);
                    }
                } else {
                    let count = 257 - usize::from(code);
                    let run = bytes.get(at..at + count * channels).ok_or(Error::Short)?;
                    at += count * channels;
                    line.extend_from_slice(run);
                }
                if line.len() > line_bytes {
                    return Err(Error::Runs);
                }
            }
            for _ in 0..repeat {
                if page.pixels.len() >= total {
                    return Err(Error::Runs);
                }
                page.pixels.extend_from_slice(&line);
            }
        }
        pages.push(page);
    }
    Ok(pages)
}

/// A PWG media name's size in points, for the sizes `print` offers.
pub fn media_points(name: &str) -> Option<(u32, u32)> {
    Some(match name {
        "iso_a4_210x297mm" => (595, 842),
        "na_letter_8.5x11in" => (612, 792),
        "iso_a5_148x210mm" => (420, 595),
        "na_legal_8.5x14in" => (612, 1008),
        _ => return None,
    })
}
