//! Which pages of an image are pages imaged already has (spawn-5): a
//! library's, from the one sealed copy of it imaged keeps, or nothing but
//! zeroes. Those are not copied into the image's own memory: the image is
//! composed of the library's pages and its own (MEMORY_COMPOSE), so every
//! program linked with libc.so maps the same frames for libc's code.
//!
//! A page is taken from a library only if its bytes are the library's,
//! all of them - compared here, not assumed. The linker placed each
//! library segment so that its offset in the image and in the library's
//! file differ by a multiple of its alignment (link.rs, `from_libraries`):
//! for code and read-only data, which no relocation touched, the pages
//! are then the same. A page a relocation changed - the GOT, data with
//! pointers in it - differs, and is the image's own. A page at a
//! segment's edge is shared only if the bytes beyond the segment are the
//! same in both (zeroes in the image; usually not in the library's file).
//!
//! No system calls here: tested on the host (`make libc-test`).

// Its own crate when tested on the host (rustc --test share.rs); a
// module of imaged's, which has alloc, on TheTaaJ.
extern crate alloc;

use alloc::vec::Vec;

/// Where one page of an image comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    /// The image's own: copied into its own memory.
    Own,
    /// Nothing but zeroes: the one zero page imaged keeps.
    Zero,
    /// Page `page` of library `library` (its place in `libraries`).
    Library { library: usize, page: u64 },
    /// Page `page` of object `object`'s paged file (j29-paged-2): 0 the
    /// program, n library n - 1 - a page the linker left out of the
    /// image's bytes (link.rs's `from_files`), never compared.
    File { object: usize, page: u64 },
}

/// The pages the linker left out of the image's bytes (j29-paged-2:
/// `from_files`, runs of (object, offset in the image, offset in its
/// file, bytes), whole pages of `page` bytes) marked as their files'
/// pages in `pages` - whatever else they were found to be: their bytes
/// in the image are zeroes, not the file's.
pub fn mark_files(pages: &mut [Page], from_files: &[(usize, u64, u64, u64)], page: u64) {
    for &(object, at, from, bytes) in from_files {
        if at % page != 0 || from % page != 0 {
            continue;
        }
        for n in 0..bytes / page {
            if let Some(slot) = pages.get_mut((at / page + n) as usize) {
                *slot = Page::File { object, page: from / page + n };
            }
        }
    }
}

/// Where each page of `image` comes from, pages of `page` bytes (the
/// last one's bytes past the image are zeroes). `from_libraries` is the
/// linker's (link.rs): (library, offset in the image, offset in its file,
/// bytes). `libraries[n]` is library n's file - None for one with no
/// sealed copy, whose pages are never shared.
pub fn pages(image: &[u8], from_libraries: &[(usize, u64, u64, u64)], libraries: &[Option<&[u8]>], page: u64) -> Vec<Page> {
    let count = (image.len() as u64).div_ceil(page);
    let mut out = Vec::with_capacity(count as usize);
    let mut padded = Vec::new();
    for n in 0..count {
        let start = n * page;
        let end = (start + page).min(image.len() as u64);
        let bytes: &[u8] = if end - start == page {
            &image[start as usize..end as usize]
        } else {
            padded.clear();
            padded.extend_from_slice(&image[start as usize..end as usize]);
            padded.resize(page as usize, 0);
            &padded
        };
        let mut found = Page::Own;
        for &(library, at, from, size) in from_libraries {
            // Only segments this page overlaps, at the same place within
            // a page of the library's file.
            if at >= start + page || at + size <= start || at.abs_diff(from) % page != 0 {
                continue;
            }
            let Some(Some(file)) = libraries.get(library) else { continue };
            let Some(in_file) = (start + from).checked_sub(at) else { continue };
            let Some(theirs) = file.get(in_file as usize..(in_file + page) as usize) else { continue };
            if theirs == bytes {
                found = Page::Library { library, page: in_file / page };
                break;
            }
        }
        if found == Page::Own && bytes.iter().all(|&b| b == 0) {
            found = Page::Zero;
        }
        out.push(found);
    }
    out
}

/// What the image is composed of, in order: runs of pages, each
/// (source, first page in it, pages). The image's own pages are numbered
/// in the order they come - its own memory holds just them - and how
/// many there are is returned too. Zero pages come from an object of
/// `zero_pages` zeroed pages: a run of them is at most that long.
pub fn runs(pages: &[Page], zero_pages: u64) -> (Vec<(Source, u64, u64)>, u64) {
    let mut out: Vec<(Source, u64, u64)> = Vec::new();
    let mut own = 0;
    for &page in pages {
        let (source, first) = match page {
            Page::Own => {
                own += 1;
                (Source::Own, own - 1)
            }
            Page::Zero => (Source::Zero, 0),
            Page::Library { library, page } => (Source::Library(library), page),
            Page::File { object, page } => (Source::File(object), page),
        };
        if let Some(last) = out.last_mut() {
            // The next page of the same source: the run goes on.
            let next = match source {
                Source::Zero => last.0 == Source::Zero && last.2 < zero_pages,
                _ => last.0 == source && last.1 + last.2 == first,
            };
            if next {
                last.2 += 1;
                continue;
            }
        }
        out.push((source, first, 1));
    }
    (out, own)
}

/// Whether imaged may mark a composed image as its own (k261-rest-1:
/// MEMORY_MARK_LINKED, which lets MEMORY_READ read a mixed object): only
/// if every file page in it is a paged library's, which imaged got from
/// packages - never the program's own file (`Source::File(0)`), which the
/// asker handed in and whose pager it could run. Then reading a marked
/// image never waits on a pager the asker runs, even with big programs
/// paged again (imaged.rs `PAGE_BIG_PROGRAMS`).
pub fn markable(runs: &[(Source, u64, u64)]) -> bool {
    !runs.iter().any(|run| run.0 == Source::File(0))
}

/// A run's source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Own,
    Zero,
    Library(usize),
    /// An object's paged file (j29-paged-2): 0 the program, n library n - 1.
    File(usize),
}

// The measurement below links real programs: the linker, as a module
// of this test crate.
#[cfg(test)]
#[path = "link.rs"]
#[allow(dead_code)]
mod link;

#[cfg(test)]
mod tests {
    use super::*;

    /// The measurement (the journal's numbers): how many pages of each
    /// program's image, linked with its libraries, are the libraries' own
    /// - shared by every program linked with them - and how many its own.
    /// `TAAJ_SHARE_PROGRAMS` (paths, space between), `TAAJ_SHARE_LIBRARIES`
    /// (their directory), `TAAJ_SHARE_PAGE` (bytes; 4096 if not set).
    #[test]
    fn marked_only_without_the_programs_own_file_pages() {
        // k261-rest-1: a library's file pages, its own, zeroes, shared
        // library pages - markable; any page of the program's file - not.
        assert!(markable(&[(Source::Own, 0, 1), (Source::File(1), 0, 9), (Source::Zero, 0, 1), (Source::Library(0), 3, 2)]));
        assert!(markable(&[]));
        assert!(!markable(&[(Source::Own, 0, 1), (Source::File(0), 1, 2), (Source::File(1), 0, 9)]));
        assert!(!markable(&[(Source::File(0), 0, 1)]));
    }

    #[test]
    #[ignore]
    fn sharing_of_these() {
        let Ok(programs) = std::env::var("TAAJ_SHARE_PROGRAMS") else {
            eprintln!("TAAJ_SHARE_PROGRAMS not set: nothing measured");
            return;
        };
        let directory = std::path::PathBuf::from(std::env::var("TAAJ_SHARE_LIBRARIES").unwrap_or_else(|_| ".".into()));
        let page: u64 = std::env::var("TAAJ_SHARE_PAGE").ok().and_then(|p| p.parse().ok()).unwrap_or(4096);
        for path in programs.split_whitespace() {
            let program = std::fs::read(path).unwrap();
            let mut found: Vec<(String, Vec<u8>)> = Vec::new();
            let mut wanted = link::needed(path, &program, true).unwrap();
            while !wanted.is_empty() {
                let name = wanted.remove(0);
                if found.iter().any(|(have, _)| *have == name) {
                    continue;
                }
                let library = std::fs::read(directory.join(&name)).unwrap();
                wanted.extend(link::needed(&name, &library, false).unwrap());
                found.push((name, library));
            }
            let image = link::link(path, &program, |name| found.iter().find(|(have, _)| have == name).map(|(_, l)| &l[..]), |_| None).unwrap();
            let files: Vec<Option<&[u8]>> =
                image.libraries.iter().map(|(name, _)| found.iter().find(|(have, _)| have == name).map(|(_, l)| &l[..])).collect();
            let started = std::time::Instant::now();
            let pages = pages(&image.bytes, &image.from_libraries, &files, page);
            let took = started.elapsed().as_micros();
            let (runs, own) = runs(&pages, (64 << 10) / page);
            let shared = pages.iter().filter(|p| matches!(p, Page::Library { .. })).count();
            let zero = pages.iter().filter(|p| **p == Page::Zero).count();
            eprintln!(
                "{path}: {} pages of {page} bytes: {shared} the libraries', {zero} zero, {own} its own ({} KiB); {} pieces; compared in {took} us",
                pages.len(),
                own * page >> 10,
                runs.len()
            );
        }
    }

    const P: u64 = 16;

    fn library() -> Vec<u8> {
        (0..64u8).map(|b| b + 1).collect()
    }

    #[test]
    fn a_librarys_unchanged_pages_are_its_own_and_changed_ones_the_images() {
        let lib = library();
        // The image: one page of its own, then the library's bytes 16..64
        // at 16, with a relocation in its third page (bytes 48..64).
        let mut image = vec![9u8; 16];
        image.extend_from_slice(&lib[16..64]);
        image[50] = 0xff;
        let pages = pages(&image, &[(0, 16, 16, 48)], &[Some(&lib)], P);
        assert_eq!(pages, [Page::Own, Page::Library { library: 0, page: 1 }, Page::Library { library: 0, page: 2 }, Page::Own]);
    }

    #[test]
    fn a_page_at_a_segments_edge_is_shared_only_if_all_its_bytes_are() {
        let lib = library();
        // The segment starts 4 bytes into a page: the image has zeroes
        // there, the library's file has bytes 16..20.
        let mut image = vec![0u8; 20];
        image.extend_from_slice(&lib[20..48]);
        let pages = pages(&image, &[(0, 20, 20, 28)], &[Some(&lib)], P);
        assert_eq!(pages[1], Page::Own, "the page holding the segment's start");
        assert_eq!(pages[2], Page::Library { library: 0, page: 2 });
        assert_eq!(pages[0], Page::Zero);
    }

    #[test]
    fn offsets_that_disagree_within_a_page_share_nothing() {
        let lib = library();
        let mut image = vec![7u8; 20];
        image.extend_from_slice(&lib[16..64]);
        let pages = pages(&image, &[(0, 20, 16, 48)], &[Some(&lib)], P);
        assert!(pages.iter().all(|&p| p == Page::Own), "{pages:?}");
    }

    #[test]
    fn a_library_without_a_sealed_copy_is_never_shared() {
        let lib = library();
        let pages = pages(&lib, &[(0, 0, 0, 64)], &[None], P);
        assert!(pages.iter().all(|&p| p == Page::Own));
    }

    #[test]
    fn the_last_page_is_compared_padded_with_zeroes() {
        let mut lib = library();
        lib[40..48].fill(0);
        // The image ends 8 bytes into its third page; the library's file
        // has zeroes past that point in the page: the same page.
        let image = lib[..40].to_vec();
        let pages = pages(&image, &[(0, 0, 0, 40)], &[Some(&lib)], P);
        assert_eq!(pages[2], Page::Library { library: 0, page: 2 });
    }

    #[test]
    fn a_segment_out_of_its_file_shares_nothing_and_does_not_panic() {
        let lib = library();
        let image = vec![1u8; 64];
        let pages = pages(&image, &[(0, 0, 1 << 40, 64), (3, 0, 0, 64)], &[Some(&lib)], P);
        assert!(pages.iter().all(|&p| p == Page::Own));
    }

    #[test]
    fn runs_join_neighbours_and_number_the_images_own_pages() {
        use Page::*;
        let pages = [
            Own,
            Library { library: 0, page: 4 },
            Library { library: 0, page: 5 },
            Library { library: 0, page: 7 },
            Zero,
            Zero,
            Zero,
            Own,
            Own,
            Library { library: 1, page: 8 },
        ];
        let (runs, own) = runs(&pages, 2);
        assert_eq!(own, 3);
        assert_eq!(
            runs,
            [
                (Source::Own, 0, 1),
                (Source::Library(0), 4, 2),
                (Source::Library(0), 7, 1),
                (Source::Zero, 0, 2),
                (Source::Zero, 0, 1),
                (Source::Own, 1, 2),
                (Source::Library(1), 8, 1),
            ]
        );
    }

    #[test]
    fn pages_left_out_are_their_files_and_run_on() {
        // j29-paged-2: an image of 6 pages; the linker left out pages 1-2
        // (the program's file pages 1-2) and 4 (library 0's file page 7).
        let image = vec![0u8; 6 * P as usize];
        let mut pages = pages(&image, &[], &[], P);
        assert!(pages.iter().all(|p| *p == Page::Zero), "zeroes, as the bytes say");
        mark_files(&mut pages, &[(0, P, P, 2 * P), (1, 4 * P, 7 * P, P), (2, 3, 0, P)], P);
        assert_eq!(
            pages,
            [
                Page::Zero,
                Page::File { object: 0, page: 1 },
                Page::File { object: 0, page: 2 },
                Page::Zero,
                Page::File { object: 1, page: 7 },
                Page::Zero
            ],
            "a run not on a page boundary is left alone"
        );
        let (runs, own) = runs(&pages, 4);
        assert_eq!(own, 0);
        assert_eq!(
            runs,
            [(Source::Zero, 0, 1), (Source::File(0), 1, 2), (Source::Zero, 0, 1), (Source::File(1), 7, 1), (Source::Zero, 0, 1)]
        );
    }
}
