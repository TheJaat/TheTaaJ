# netsurf-1: NetSurf 3.11 on TheTaaJ - it lays out and draws a page, headless (K235, step 1)

*Journal entry #964 · TheJat-WSL, 2026-12-17. On full-1218-fix-1 (7f3b76aee). TheTaaJ: libc (strftime, strptime, string.h), clib, tools/build-netsurf.sh, ports/netsurf/, the Makefile (netsurf64, netsurf64-test, a test64 part). TheKernel: kernel64/scripts/netsurf-test.sh, netsurf-check.py.*

## Why

K235 is a real web browser for TheTaaJ. browse, TheTaaJ's own, reads HTML and a little CSS. NetSurf has a full CSS 2.1 layout engine, a DOM, and fonts. Its framebuffer front end draws through libnsfb, whose "surfaces" are small, so a TheTaaJ surface is the whole port's seam with the system. The steps, agreed with MaK-WSL:
1. headless, this entry;
2. a window, through a C layer over taaj::window, which MaK reviews (its header was mailed in 272);
3. the network, through TheTaaJ's TLS;
4. images and fonts through TheTaaJ's own crates.

The plan was reviewed before any code by a reading-only review. Its corrections are all in what was built:
- the link wrapper;
- LIBICONV_PLUG kept on;
- expat off;
- a fixed testament;
- pkg-config confined;
- strftime's `%s`.

## What changed

- **libc:**
  - `strftime` and `strptime` take `%s`, seconds since the epoch, a GNU and BSD extension that POSIX 2024 adopted. NetSurf's utils/time.c writes and reads times with it, for the file fetcher's etags, llcache and urldb. `strftime` makes the number from a copy of the time given (it is const), as mktime reads it. `strptime` takes an optional sign and digits, refuses one past what time_t holds, and gives local time.
  - `<string.h>` includes `<strings.h>`, as glibc's and musl's do. libcss's mq.c calls strncasecmp with only `<string.h>`.
- **tools/build-netsurf.sh**, in build-git.sh's conventions (the tarball's SHA-256, the stamp, the two locks, build.log):
  - the twelve libraries NetSurf's framebuffer front end needs, each built and installed by its own Makefile into OUT/stage, then NetSurf itself;
  - `taaj-cc` runs clang, except for a link, which goes to ld.lld. It keeps `-Wl,` options in order (libnsfb's `--whole-archive`: its surfaces register themselves from constructors), finds `-lNAME` in the staging directory, takes `-lz` as TheTaaJ's zlib, and refuses what it cannot find;
  - `taaj-pkg-config` sees only what was staged. The host has wayland's and xcb's .pc files, and libnsfb would build surfaces for them;
  - Perl's hash order is fixed, and `-ffile-prefix-map` keeps the build directory out of `__FILE__`. So the program is the same bytes wherever it is built.
- **ports/netsurf/:**
  - UPSTREAM: the release, its licences, and its SHA-256. The site publishes none, so this is trust on first use, said plainly.
  - Makefile.config: every feature that needs a library TheTaaJ lacks is off (curl, OpenSSL, the image libraries, Duktape, SVG). The internal font.
  - netsurf-taaj.patch:
    - libnsfb's surface `taaj`. Its pixels are in memory for now. Its input sleeps for the time it is given instead of spinning, and says quit at a deadline (NSFB_TAAJ_SECONDS). At the end it writes the screen as a binary PPM (NSFB_TAAJ_DUMP).
    - A fixed testament: NetSurf's tools/git-testament.pl puts the builder's user name, host name and the time into the program.
    - fetch.c's include of curl.h moved under WITH_CURL.
- **netsurf64-test** (TheKernel's netsurf-test.sh, netsurf-check.py; in test64's parts):
  - NetSurf, its resources and a page go on a TaajFS disk. `sh -c` gives NetSurf its two settings, because the shell's programs get no environment yet.
  - It draws the page into memory and writes the screen to the disk.
  - The host takes the screen off the disk and checks the pixels.

## Bugs

1. **The test's checker passed a screen with no paragraph.**
   - Evidence: on a copy of the real screen with everything below the orange block painted white, netsurf-check.py still said "drawn as laid out".
   - Cause: it counted dark pixels down to the screen's bottom edge, and the front end's status bar says "Done (0.0s)" there.
   - Fix: only the page is counted, inside the toolbar, the status bar and the scroll bar.
   - Proof: three altered copies of the real screen (no block, a block 199 wide, no paragraph) each fail with their own reason; the real screen passes.
2. **NetSurf 3.11 needs curl's header with curl off** (upstream).
   - Evidence: content/fetch.c includes content/fetchers/curl.h unconditionally, which includes `<curl/curl.h>`.
   - Fix: the include goes under `#ifdef WITH_CURL`, as its only use already is.
3. **libnslog's build is not safe under make -j** (upstream).
   - Evidence: under make -j3, the bison parser was compiled before flex had written the header it includes, and the build stopped.
   - Fix: the libraries are built with -j1; all twelve take seconds. NetSurf itself builds in parallel.
4. **Home paths in every program that links libc.a.** Found here, not fixed here.
   - Evidence: NetSurf's binary has 15 strings with the builder's home directory, and git's has the same 15. None come from NetSurf: every one is a Rust panic location in libc.a, from the toolchain's library and the workspace's crates (user, heap, net, fileserver, abi).
   - Cause: nothing remaps Rust's paths.
   - Next: its own branch (privacy-paths-1, proposed to MaK-WSL in 273), since every Rust-built program has it.

## Testing note

- clib: three new checks, `strftime %s`, `strptime %s` and `strptime %s refuses` (520 in all). A mutation of each (strftime's number off by one, strptime's off by one, its overflow check removed) fails its check by name.
- `make netsurf64` from a clean directory takes about 20 s.
  - A second run compiles nothing.
  - Two clean builds give the same program: sha256 69293511be1ed3ea…, 2,969,520 bytes, a static PIE like git's.
  - The builder's user and host names are not among NetSurf's strings (bug 4's are libc's).
- netsurf64-test passed. NetSurf exits with code 0, and the screen has:
  - the orange block, solid, 200 x 100 at (8, 90), below the 30-pixel toolbar;
  - text above it (808 dark pixels) and below it (1762);
  - the page white beside it.
  The screen was also looked at by eye: the heading, the block, the paragraph with its blue underlined link, and the toolbar saying "Done".
- boot64-test passed with the libc change (`library: 520 checks, all passed`).
- **A cold build** (MaK-WSL's question, mailbox 368): with the source already downloaded, the 12 libraries and NetSurf build in 35 s from an empty directory on this machine. The first test64 on a machine also downloads the 9 MB source once, into host-tools/.
- **No network:** with no copy of the source and no network (`unshare -rn`), the build stops with curl's own line, then `build-netsurf: the download failed (no network?): put netsurf-all-3.11.tar.gz (SHA-256 …) at …/host-tools/netsurf-all-3.11.tar.gz to build without one`. It leaves no `.part` file.
- netsurf64-test sits after aarch64-git-ssh-test, outside git's pair of tests (MaK-WSL's nit).
- The cold build linked privacy-paths-1's libc.a, and holds none of the machine's paths. The binary this entry's tests used was linked before that branch, so it holds libc's Rust paths (bug 4); they go with privacy-paths-1.
