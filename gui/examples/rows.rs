//! rows - lines of text drawn on the host exactly as the terminal or
//! the editor draws a row of them (K117): for the languages boot test,
//! which looks for each one, pixel for pixel, in a picture of the
//! screen (kernel/kernel64/scripts/check-rows.py).
//!
//!     cargo run --example rows -- term SCALE CELL_WIDTH CELL_HEIGHT FONTS TEXT OUT
//!     cargo run --example rows -- edit FONTS TEXT OUT
//!
//! FONTS is fonts/disk (what the boot test puts in /fonts), TEXT a file
//! of lines; OUT.N.ppm is written for line N (from 1). The terminal's
//! geometry is what it says in its log ("[term] console ..., cells
//! WxH, scale S"). The lines must hold no ASCII but spaces: the
//! terminal draws ASCII with the console's bitmap font, which is not
//! here.

use gfx::{Format, Rect, Surface};
use gui::glyphs::{line, FontFiles, Glyphs, Item};
use std::io::{Read, Seek, SeekFrom};

/// The fonts in a directory of the host, as `taaj::fonts` gives a
/// program the disk's.
struct Directory(String);

impl FontFiles for Directory {
    fn names(&mut self) -> Option<Vec<String>> {
        Some(std::fs::read_dir(&self.0).ok()?.filter_map(|e| Some(e.ok()?.file_name().to_str()?.to_string())).collect())
    }
    fn read(&mut self, name: &str, offset: u64, out: &mut [u8]) -> Option<usize> {
        let mut file = std::fs::File::open(format!("{}/{name}", self.0)).ok()?;
        file.seek(SeekFrom::Start(offset)).ok()?;
        let mut got = 0;
        while got < out.len() {
            match file.read(&mut out[got..]).ok()? {
                0 => break,
                n => got += n,
            }
        }
        Some(got)
    }
    fn size(&mut self, name: &str) -> Option<u64> {
        std::fs::metadata(format!("{}/{name}", self.0)).ok().map(|m| m.len())
    }
}

fn write_ppm(path: &str, pixels: &[u32], width: usize, height: usize) {
    let mut out = format!("P6\n{width} {height}\n255\n").into_bytes();
    for p in pixels {
        out.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
    }
    std::fs::write(path, out).expect("the picture is written");
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (edit, rest) = match args.first().map(String::as_str) {
        Some("term") if args.len() == 7 => (false, &args[4..]),
        Some("edit") if args.len() == 4 => (true, &args[1..]),
        _ => {
            eprintln!("usage: rows term SCALE CELL_WIDTH CELL_HEIGHT FONTS TEXT OUT | rows edit FONTS TEXT OUT");
            std::process::exit(2);
        }
    };
    let number = |n: usize| args[n].parse::<usize>().expect("a number");
    let format = Format::XRGB8888;
    // What each program draws a row with: its scale, its cells, the
    // height its glyphs are fitted to and where in the row, its colours.
    let (scale, cell_width, cell_height, glyph_height, top, ink, paper) = if edit {
        let theme = gui::toolkit::Theme::new(format);
        let (w, h) = (gui::widgets::CELL_WIDTH as usize, 20);
        (gui::toolkit::TEXT_SCALE as usize, w, h, gui::toolkit::text_height(), 2, theme.text, theme.panel)
    } else {
        // user/src/bin/term.rs: Colours.
        (number(1), number(2), number(3), number(3) as u32, 0, 0xE0E8F0, 0x101830)
    };
    let (fonts, text, out) = (&rest[0], &rest[1], &rest[2]);
    let mut glyphs = Glyphs::new(scale).expect("the built-in fonts");
    glyphs.set_files(Box::new(Directory(fonts.clone())));
    let text = std::fs::read_to_string(text).expect("the text is read");
    for (n, row) in text.lines().enumerate() {
        let chars: Vec<char> = row.chars().collect();
        assert!(!chars.iter().any(|c| c.is_ascii_graphic()), "line {}: ASCII is drawn by the bitmap font, not here", n + 1);
        let laid = line(&chars);
        let (width, height) = (laid.cells * cell_width, cell_height);
        let mut pixels = vec![paper; width * height];
        let mut surface = Surface::new(&mut pixels, width as u32, height as u32, width).expect("a surface");
        surface.fill(Rect::new(0, 0, width as u32, height as u32), paper);
        glyphs.draw_line(
            &mut surface,
            &format,
            &laid,
            (0, top),
            (cell_width as u32, glyph_height),
            laid.cells,
            &|_: &Item| ink,
            &mut |_: &mut Surface, _, _, _| {}, // spaces only
        );
        write_ppm(&format!("{out}.{}.ppm", n + 1), &pixels, width, height);
    }
}
