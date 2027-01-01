# webkit-1 (K235 step 2): WebKit WPE's design, and phase 2's library and kernel gaps - unnamed shared memory, memory_info, descriptors that travel through posix_spawn and over SOCK_SEQPACKET pairs

*Journal entry · TheJat-WSL, 2026-12-31 (K235). Branch webkit-1. TheTaaJ: `docs/design/webkit.md`, `docs/browser.md`, `libc/src/{passing,shm,spawn,descriptors,pipes,sockets,interrupt}.rs`, `libc/c/unix.c`, `libc/c/unix_test.c`, `libc/include/sys/{socket,mman}.h`, `libc/programs/{clib,cnet}.c`, `user/src/lib.rs` (memory_info), `user/src/bin/pagecheck.rs`, `tools/clib-part-test.sh`, `Makefile`. TheKernel (webkit-1): `abi` (MEMORY_INFO, descriptors PAIR, SHM, BATCH, Plan, stream RIGHTS), `kernel64` (memory_info).*

## Why

On 2026-12-29 the user made K235's step 2 WebKit's WPE port, after the speed work. Phase 0 is the design and the audit of what WebKit needs. Phase 2 is the C library and kernel gaps WebKit meets before any of its code builds:

- **Shared memory with no name.** WebKit's `SharedMemoryUnix` makes objects with `memfd_create` or `shm_open(SHM_ANON)`, and the Web process must work without files.
- **Descriptors that travel.** WebKit's processes talk over `SOCK_SEQPACKET` pairs and send shared memory objects and pair ends with `sendmsg`'s `SCM_RIGHTS`. The launcher hands the IPC end to a child through `posix_spawn` at descriptor 3 and up. TheTaaJ handed neither sockets nor objects on, and `sendmsg` refused any control data.
- **The receiver must not trust the sender.** The Web process is the side that cannot be trusted. A memory object filled by its own pager would make every touch in the UI process wait on it, perhaps for ever. The kernel could not tell plain memory from paged memory, so TheKernel gained `memory_info`.

## What changed

1. **The design** (`docs/design/webkit.md`). It covers WPE 2.54.6, built static with CMake and Ninja; 21 library ports; the three programs and their manifests; JSC on LLInt, since the JIT cannot run under the one-way code rule; the CPU graphics path; sizes, phases and risks. §9 records the user's decisions of 2026-12-31: LLInt only, our own GIO TLS backend with no certificate exceptions, and `-j4` builds under a cap. §10 is the written spec for descriptors that travel. It includes a count, from WebKit's source, of how many descriptors one message sends, and the decision that WebKit's own patch splits more than 8 across records, so the kernel's limit stays at 8.
2. **`shm_open(SHM_ANON)` and `memfd_create`** (de3824cb4). The program's own object, made by the kernel when `ftruncate` sizes it. No file service is asked.
3. **MEMORY_INFO (118)** (TheKernel d627e824, TheTaaJ 16889e10d). It reports an object's kind (PLAIN, PAGED, MIXED, DEVICE, DMA) and its size. It is read-only, needs no right, and is additive: MEMORY_SIZE is unchanged.
4. **The ABI** (TheKernel 9d90ba4f, e6f36e83). New descriptor kinds:
   - PAIR (6) and SHM (7), strictly decoded;
   - BATCH (8): up to 8 entries in one message on the descriptor channel;
   - `stream::RIGHTS` (0x52): a record of entries, then data.

   `descriptors::Plan` fits up to 256 of a parent's descriptors into the channel's 32 messages.
5. **`libc/src/passing.rs`** (76f0883eb). One description of a descriptor, used both ways:
   - `describe` turns a file, a pipe end, a socket pair's end or a sized object into an entry and a copy of its handle. What cannot travel is EOPNOTSUPP; an object not yet sized is EINVAL.
   - `adopt` turns an entry back into a descriptor and says who sent it. From a peer it refuses:
     - a FILE: its channel and path are the sender's word;
     - MOUNT and MASK;
     - memory that is not plain;
     - a handle without the rights its kind needs.

     It keeps pair ends, a peer's pipe ends and objects as copies with exactly the rights they need.
   - `posix_spawn` and exec hand pair ends and objects on at descriptor 3 and up.
6. **BATCH** (a38df49d8). Up to 256 descriptors reach a spawned, exec'd or stopped child, all sent before it starts. More than that is EMFILE.
7. **`sendmsg` and `recvmsg` with `SCM_RIGHTS`, and `taaj_shm_readonly`** (12bdca2fd).
   - Up to 8 descriptors go in one record, all or nothing, on a SOCK_SEQPACKET pair's end or a named SOCK_SEQPACKET connection's.
   - Sender errors:
     - more than 8: ETOOMANYREFS;
     - past one message: EMSGSIZE;
     - a descriptor not open: EBADF;
     - control data not well formed: EINVAL;
     - control data on any other socket: EOPNOTSUPP;
     - a handle the kernel refuses (an end over its own channel, a cycle): EINVAL;
     - no memory: ENOBUFS.

     Every failure closes the copies already made.
   - recvmsg takes MSG_DONTWAIT, MSG_NOSIGNAL and MSG_CMSG_CLOEXEC (`0x40000000`, now in `sys/socket.h`). Descriptors are numbered and marked close-on-exec under one hold of the table.
   - What the control buffer or the table has no room for, or what was refused, is closed and MSG_CTRUNC is set. Data cut short sets MSG_TRUNC. A record whose head is not sound is dropped: EBADMSG.
   - Every receive on a pipe or a pair has room for 8 handles and closes those it does not install. A crafted record can neither leave a handle behind nor read as the end of the stream.
   - A full handle table gives EMFILE, from recvmsg and from read, with the record kept queued.
   - `taaj_shm_readonly(fd)` gives a close-on-exec descriptor whose handle has READ alone.

## Not done

1. **WebKit's patch that splits more than 8 descriptors across records** (§10, decision (a)). It comes with the WebKit port (phase 3). Until then, a WebKit message with more than 8 descriptors fails with ETOOMANYREFS. That happens with 9 or more content-filter lists.
2. **Files from a peer** are refused (MSG_CTRUNC). They can come later, once every memory object a file reply brings passes the plain-memory check and the file client has been reviewed against a hostile server (§10).
3. **No kernel handle count.** No test can ask how many handles a program holds. The leak checks use "pair ended" probes instead: a probe pair's end goes into every failing send and every crafted record, and its peer must then see the end. Memory objects have no such probe; their copies are closed by the same code paths the probes cover.
4. **A child with an old library given kinds 6 and 7** is not boot-checked. By reading, it drops each entry and closes its handle (`inherit` before 76f0883eb), and it stops at the first BATCH with BufferTooSmall, losing only the overflow.
5. **Unnamed objects in a program with no file service** are not checked in a boot. The code never asks the service for them (`shm.rs`: an empty name never calls `files()`).
6. `adopt` needs one free handle beyond the record's for the copy it keeps. In a table one handle short of full, a received descriptor is dropped with MSG_CTRUNC rather than refused with EMFILE.
7. `recvmsg` gives the record's descriptors packed in order. With an entry refused and a control buffer too short, the receiver gets the first k taken, not the first k entries. MSG_CTRUNC says so either way.
8. The ports (phase 1, step 5 of the lane) are under way: see "The library ports" below for those done. Still to come: HarfBuzz, libxml2, Fontconfig, then GLib and the rest.

## The library ports

Each port is a release downloaded once into `host-tools/` and checked against its SHA-256 every time, built static by `tools/build-NAME.sh` into `build/NAME/ARCH`, with `ports/NAME/UPSTREAM` saying which release, its licence and what was patched. The shared parts:
- `tools/port-common.sh`: arguments, the checked download, compiling, archiving, linking, and a CMake toolchain file whose checks link real programs with TheTaaJ's C library;
- `tools/port-boot-test.sh`: the port's test program in a boot, `with files` (or `with programs`), counting its checks;
- `tools/port-test.h` (`check`) and `tools/port-md5.h` (MD5, for upstream's known answers);
- the Makefile's `webkit-port` template: NAME64, NAME-aarch64, NAME64-test and NAME-aarch64-test; with `c++`, C++'s library is built first and the script gets TheTaaJ's C++ flags (`port_cxx_args`, `port_cxx_link`).

### SQLite 3.55.0

- **Built:** the amalgamation, no configure script. Options: thread-safe; no extension loading; temporary storage in memory; secure delete; the C library's pread, pwrite, localtime_r, gmtime_r, strerror_r and fdatasync.
- **One patch** (`ports/sqlite/sqlite-taaj.patch`): the random seed from `getentropy`. Upstream reads `/dev/urandom`, which only a program given `/dev` can open. Without it SQLite seeds from the time and the process id: WAL salts and `randomblob()` become guessable.
- **Locks.** fcntl.h still said record locks belonged to the open file, as before locks-1. SQLite's unix VFS assumes the POSIX rule, so a first patch gave each connection its own lock state. The boot test then failed: two writers at once, a disk I/O error, lost rows. libc's code (`record_lock`) follows POSIX: the process's key goes with each lock. The patch was dropped, and fcntl.h corrected in its own commit (f91522b36).
- **The test** (167 checks, x86_64 and aarch64):
  - a database filled, checksummed, rolled back, reopened, integrity-checked;
  - two connections in one program, and two programs (the test starts itself again), in rollback-journal mode and WAL;
  - an unfinished write's journal not taken for a hot one;
  - a reader's snapshot kept while a writer commits;
  - commits seen through the shared `-shm` mapping across processes;
  - busy timeouts, a checkpoint, two writing threads;
  - dates, local time, printf, a full 64-byte seed;
  - a large sort with no temporary directory;
  - a file that is not a database refused.
- **Sizes:** libsqlite3.a 1.6 MB (x86_64), 1.5 MB (aarch64).
- **Reviews:** three rounds, the third clean. The second and third were on the seed, the two-program test and checks that could not fail.

### libjpeg-turbo 3.2.2

- **Built:** by its own CMake files (the host's CMake and Ninja, `port_cmake_toolchain`), at TheTaaJ's -O2. Static; no SIMD (plain C first); no TurboJPEG API; no arithmetic encoding (decoding stays on); no tools, tests or fuzz targets. The release's signature checked against the project's key. No patches.
- **The test** (34 checks, x86_64 and aarch64):
  - upstream's `example.c`, linked in, compresses at quality 95 and decompresses `testorig.jpg`; both outputs match upstream's known MD5 sums;
  - RGB, RGBA and BGRA decodes from memory agree; scaled decodes have the promised sizes;
  - baseline and progressive encodings decode to the same pixels;
  - the progressive one also through a source that suspends, 512 bytes arriving at a time, in buffered-image mode (WebKit's progressive display): more than one picture, the last the whole image;
  - an ICC profile round trip;
  - an arithmetic-coded image decodes as its Huffman twin, and arithmetic encoding is refused;
  - a non-JPEG, a header cut short and a file cut in half handled through the error handler.
- **Sizes:** libjpeg.a 0.87 MB (x86_64), 0.70 MB (aarch64).
- **Reviews:** two rounds, the second clean. The first found a crash on a failure path of the test, CMake checks that compiled but never linked (now they link with libc.a), and the host's CFLAGS able to reach CMake.

### libpng 1.6.59

- **Built:** the fifteen library files, no configure script or CMake, on ports/zlib. `pnglibconf.h` made libpng's own way (`scripts/pnglibconf.dfa` plus `ports/libpng/taaj.dfa`, through awk and the preprocessor). No CPU-specific code.
- **Readers left out** (`taaj.dfa`): text (tEXt, zTXt, iTXt, two of them inflated), sPLT, hIST, pCAL, sCAL, tIME, oFFs. No browser uses them. A PNG with them still reads: they are skipped, or handed to a user-chunk callback where one is set (WebKit's ignores them). The writers stay, since Skia's encoder calls `png_set_text`. The build compares the result with upstream's `pnglibconf.h.prebuilt`. It stops unless the only differences are those readers and zlib's version.
- **Patch:** none to the library. One line of upstream's test program `pngvalid.c` (`ports/libpng/pngvalid-taaj.patch`): its check of the text it wrote is built where libpng reads text, not wherever it has text. Upstream's `pngtest.c` is not used: it needs the readers left out, and compiles to an empty test returning 0 without them.
- **The test** (35 checks, x86_64 and aarch64, `with programs`):
  - upstream's fourteen pngvalid tests and seven pngunknown tests (`tests/pngvalid-*`, `tests/pngunknown-*`, `--strict`), each in a copy of the program started for it. Together they cover every colour type and depth written and read (sequentially, progressively, interlaced), every transform and gamma path, and each chunk kept, dropped or handed on;
  - nine PngSuite images read sequentially, and their interlaced twins fed to the progressive reader 61 bytes at a time: the same pixels. The 8-bit twins also through the simplified API;
  - the simplified writer, and an interlaced low-level write read back progressively: exact;
  - pngtest.png's left-out chunks not read, its sBIT and gAMA read. With WebKit's user-chunk setup, the left-out chunks reach the callback and the image still reads;
  - a changed CRC (the data whole), a file cut in half and a width past the limit refused through the error handler.
- **Sizes:** libpng.a 0.32 MB (x86_64), 0.30 MB (aarch64).
- **Shared parts changed:** `port_done` prints `port-test-end NAME`, and `port-boot-test.sh` waits for that line. The `webkit-port` template's sixth argument, MINUTES (default 10), sets how long it waits. pngvalid takes about nine minutes on emulated AArch64, so libpng's is 20.
- **Reviews:** three rounds, the third clean. The first found that the CRC check would have passed without CRC checking (the changed byte also broke zlib's Adler-32). It also found the left-out chunks' path through a user-chunk callback untested, and the configuration checked against two lists instead of upstream's default.

### libwebp 1.6.0

- **Built:** by its own CMake files, at TheTaaJ's -O2. The release's signature was checked against the WebP signing key. Static; upstream's SIMD on (C with intrinsics: SSE2, SSE4.1 and AVX2 by cpuid on x86-64, Neon on AArch64); threads on. The muxer is on, because Skia's WebP encoder (on in WPE, behind a canvas's image/webp) links it. No tools or extras. The script stops if CMake did not find threads or the machine's SIMD. No patches.
- **libsharpyuv in libwebp.a:** the encoder calls libsharpyuv. Upstream says so only in its pkg-config file, and WebKit's FindWebP links the libraries by name, so libsharpyuv's objects also go into libwebp.a. The test links without libsharpyuv.a.
- **The test** (79 checks, x86_64 with QEMU's default CPU and with TAAJ_CPU=max, and aarch64):
  - upstream's test.webp decodes to the MD5 sums of upstream's portable C code (its Y, U and V planes and its RGB pixels), worked out on the host with the SIMD code switched off, so every SIMD path is checked against plain C. The pixels are within 1 of upstream's test_ref.ppm, whose rounding is older than the current code;
  - the same pixels with filtering on a second thread, incrementally as WebKit feeds data, and through WebPIAppend;
  - lossless and lossy round trips;
  - an animated file built chunk by chunk and read back by the demuxer: canvas, loop count, background, ICC profile, each frame's place, time, disposal, blending and pixels; also read part-way, as a file still arriving;
  - WebP written as Skia writes it (lossy with an ICC profile through WebPMux; an animation through WebPAnimEncoder), read back;
  - broken, cut and oversized files refused, including the canvas area limit exactly.
- **Sizes:** libwebp.a 0.93 MB, libwebpmux.a 0.05 MB, libwebpdemux.a 0.01 MB (x86_64); 0.69, 0.05 and 0.01 MB (aarch64).
- **Reviews:** three rounds, the third clean. The first found that WPE's Skia encoder needs the muxer, which the first build left out; WebKit's configure would have failed. The second found libsharpyuv unreachable through FindWebP (a link failure later) and a canvas check that would pass without the area limit.

### Brotli 1.2.1

- **Built:** by its own CMake files, at TheTaaJ's -O2, from GitHub's archive of the v1.2.1 tag. Brotli signs nothing, so the SHA-256 pins the download. This release fixes an out-of-bounds write (its CVE is in the changelog). Static; no command-line tool. The encoder is built for the test; WOFF2 (through FreeType) and libsoup link only the decoder. No patches. One later upstream fix is not in 1.2.1: an overflow check on attached dictionaries totalling over 2 GiB. Neither user attaches dictionaries, so it waits for the next release.
- **The test** (28 checks, x86_64 and aarch64), with upstream's test files from the release's testdata.txz on the disk:
  - all 45 compressed files decode to their originals: in one call into exactly the size (refused with one byte less), as a stream through small buffers, and the small files a byte at a time;
  - round trips at every quality and at both window extremes, and the streaming encoder with flushes. What a flush has written decodes on its own to all the text given so far (a page still loading). A stream declaring a 2^30 window is refused unless the decoder allows large windows;
  - a cut stream asks for more input. Each of 201 changed bytes is refused or decodes to other bytes, in one call and as a stream, never past the buffer. The counts are pinned and held on both machines.
- **Sizes:** libbrotlidec.a 0.06 MB and libbrotlicommon.a 0.14 MB (x86_64); 0.05 and 0.14 MB (aarch64). libbrotlicommon is mostly the built-in dictionary.
- **Reviews:** three rounds. The first found checks weaker than claimed: buffers one byte larger than "exactly", flushed parts never decoded alone, and changed bytes tried only in one call. It also found the pkg-config files that FreeType's and libsoup's builds would look for; those ports must be pointed at build/brotli/ARCH instead.

### FreeType 2.15.0

- **Built:** by its own CMake files from the signed release (Werner Lemberg's key), with zlib, libpng and Brotli each required and given by path; the host's pkg-config is kept out. WebKit then uses FreeType's own WOFF2 reader (`WOFF2Checks.cmake`) and needs no libwoff2. No bzip2, HarfBuzz or HVF. Three choices cut parsers a hostile web font could reach, with no patch to FreeType's code:
  - `ports/freetype/ftmodule.h` registers only the TrueType and OpenType drivers and what they use. Left out: Type 1, CID, Type 42, PFR, FNT, PCF, BDF, HVF and the SDF renderers;
  - Mac resource-fork fonts are off;
  - VARC, 2.15.0's newest code (about 3,800 lines, derived with LLMs, its CHANGES says), is off.
- `freetype2.pc` is kept for the Meson ports, with zlib, libpng and Brotli named by path.
- **The test** (130 checks, x86_64 and aarch64):
  - the version, options and module list. Type 1, Type 42 and BDF files are refused. Skia's OT-SVG hooks are accepted.
  - fonts written by the test, checked against their geometry:
    - a TrueType square, and the same square in CFF, bare, in an OpenType wrapper and in a collection;
    - a weight axis (gvar) that widens the square by the axis's delta;
    - a COLR/CPAL layer in its palette colour;
    - an sbix PNG glyph that comes back premultiplied.
  - DejaVu Sans, the CFF font hidden in pdf.js's FoxitSerif.pfb, and Red Hat Text: names, metrics, the character map, kerning, and twelve render styles each, pinned by MD5 sums computed on the host from the same release (ASan and UBSan).
  - DejaVu Sans written by the test as WOFF and WOFF2 gives the same tables and pixels as the TTF. Red Hat Text's transformed WOFF2 gives the same as its WOFF.
  - hostile input: cut fonts; changed bytes in every file; changed bytes inside the WOFF2's decompressed tables, compressed again. The counts are pinned and hold on both machines.
  - a counting allocator: nothing is left at the end, nothing is refused, and the peak is about 2 MB.
- **Sizes:** libfreetype.a 1.06 MB (x86_64), 0.98 MB (aarch64), which holds the unused drivers' objects too; programs do not link those. The test program is 2.2 MB.
- **Reviews:** three rounds, the third clean. The first found VARC reachable and unmentioned, the pkg-config file that the Meson ports need, two refusal probes that could not fail, a WOFF2 writer that broke the specification's known-tag rule, made fonts that were not clean, and gaps in the coverage (the tables HarfBuzz reads, COLR, collections, the SVG hooks). The second found a face closed after a failed open in the collection check. All were fixed or written down.

### ICU 79.1

- **Built:** in two parts, from the signed release (the ICU Release Robot's key) and its separate data archive.
  - On the host, ICU's own configure and makefiles build the tools and the data, through ICU's data filter (`ports/icu/data-filter.json`). The script then checks the package: icupkg must report nothing missing, nothing left out may be in it, the items WebKit needs must be there, and the converters must be exactly the filter's list.
  - For TheTaaJ, the script writes a build.ninja for libicuuc, libicui18n and an empty libicudata. ICU treats TheTaaJ as U_PF_UNKNOWN, a POSIX system, and there is no patch. The one change is a line of the release's platform.h: U_CHARSET_IS_UTF8 is 1, as on Linux, so ICU and its users see the same value. Plugins (U_ENABLE_DYLOAD) are off.
  - `icu-uc.pc` and `icu-i18n.pc` are kept for HarfBuzz's Meson build.
- **The data** (decision 11 of §9): every locale is kept, in one 27.9 MB file (33.6 MB in full). It leaves out what WebKit never uses: transliteration, character names, StringPrep, spoof checking, and the optional LSTM and phrase models. The converters are limited to the ones WebKit opens (TextCodecICU's encodings and EncodingTables' four), plus the base tables two of them extend.
- **Loading:** the file is mapped read-only and given to `udata_setCommonData`. Before that, ICU's data and time zone directories are set empty, because ICU would otherwise map more data from ICU_DATA's directory and ICU_TIMEZONE_FILES_DIR's. File access is then turned off (`UDATA_NO_FILES`). WebKit's processes are to do the same (UPSTREAM; design §6).
- **Time zones:** ICU takes the zone only from TZ, and only as a zone name. WebKit's processes are to get TZ in that form.
- **The test** (261 checks, x86_64 and aarch64):
  - the version, Unicode 18, the default converter UTF-8, and the defaults on TheTaaJ (en_US_POSIX, UTC);
  - the data file: what is not ICU data is refused, a planted file is read before UDATA_NO_FILES and refused after it, and the items left out really are absent;
  - locales;
  - collation in ten languages, sort keys, and string search;
  - breaking, with pinned boundaries for Thai, Lao, Khmer, Burmese and Japanese (dictionaries), CSS's strict and loose line breaking, and sentences;
  - normalization and IDNA (UTS 46, as WebKit's URL parser opens it), including the error cases;
  - dates in four calendars, numbers, spellout, plurals, lists, relative times and display names, in several locales;
  - every converter WebKit opens, both ways, against bytes also checked with Python's codecs. EncodingTables.cpp's loops over EUC-JP, Big-5, windows-949 and gb18030 produce the counts WebKit stops on (7724, 6067, 17048, no U+FFFD), with each table's hash pinned. Random input stays well formed, with its hash pinned;
  - four threads at once;
  - a counting allocator: after u_cleanup, nothing is left except the 5 blocks ICU 79.1's own cleanup makes and loses.
- **Sizes (x86_64):** libicuuc.a 4.5 MB, libicui18n.a 9.2 MB, the test program 3.8 MB.
- **Reviews:** two rounds, the second clean.
  - The first found that UDATA_NO_FILES alone still let ICU_DATA and ICU_TIMEZONE_FILES_DIR add data (shown with a full .dat), and that the test missed EncodingTables' table counts, which are WebKit's real crash condition.
  - It also found the time zone limitation, the disk sizing of directories in port-boot-test.sh, the host lock released before the data was copied, and small test and comment errors.
  - All were fixed. The second round corrected two comments.

### HarfBuzz 15.2.0

- **Built:** by its own Meson files, through `port_meson_cross` (new in tools/port-common.sh: a cross file whose compiler wrapper links real programs with TheTaaJ's C library, every path and flag checked before it is written, the host's pkg-config kept out). It is static, with ICU as its own library and nothing fetched: the release's subproject wraps are removed before configuring, and the configure log must show no subproject run. Off: FreeType (hb-ft), subsetting, raster, vector, GPU, GLib, Cairo, Graphite, the Rust and kbts shapers, WebAssembly, the platform backends and the utilities (§9, decision 13).
  - WPE 2.54.6 draws text only through Skia, which hands HarfBuzz its metrics through WebKit's own font functions. Nothing calls hb-ft.
  - VARC is compiled out (`HB_NO_VAR_COMPOSITES`), as FreeType's is. AAT shaping stays (§9, decision 13).
  - No floating-point contraction (`-ffp-contract=off`, as the C library): AArch64 has fused multiply-adds and x86_64's baseline does not, and positions must come out the same on both. The test is built with `-fsigned-char` for the same reason (upstream's test_font sums plain chars).
  - The script compares config.h with an exact list of definitions, and checks that every compile carries `HB_NO_VAR_COMPOSITES` and `-ffp-contract=off`.
- **The test** (606 checks, x86_64 and aarch64):
  - first, from a cold start: four threads shaping at once, WebKit's way on their own faces and HarfBuzz's own on two faces all four share, every answer the known one (the shared faces' too);
  - the version, hb-features.h's fifteen macros (only ICU set), the shapers, face loaders and font functions;
  - hb-icu: script codes both ways, and ICU's Unicode functions against HarfBuzz's own on every code point;
  - upstream's shaping test files that its meson.build runs, read and run as run-tests.py runs them with hb-shape (its directives, backends, options and the verify flags): in-house, all 97 files, 5661 runs pass and 153 are skipped; aots (every GSUB and GPOS lookup type and format), all 128 files, 276 pass; text-rendering-tests (AAT morx and kern, variations, CFF), the 78 files upstream runs, 437 pass. Exactly the numbers upstream's own run-tests.py gives with hb-shape of this release built as this one is. The second look without glyph names is never needed, so it is checked on its own;
  - WebKit's way: SkiaHarfBuzzFont's sub-font with WebKit's font functions, on the font's bytes and table by table, shaped as ComplexTextControllerSkia shapes:
    - UTF-16 with context, at cluster level CHARACTERS;
    - ligatures, kerning on and off, Hebrew, Arabic and Devanagari;
    - a variation selector, with and without Skia's colour flag, and WebKit's variation function asked directly under the flag; a tab and a soft hyphen;
    - marks placed from WebKit's extents;
    - the natural writing direction, CSS features (a font's kern=1 wins over kerning turned off, by WebKit's order), and a variable font at a design position set on the parent;
    - a script with no direction of its own (Old Hungarian; Old Italic, Runic and Tifinagh are the others) in its natural direction: HarfBuzz refuses the run and leaves the buffer whole;
    - font sizes 0, 0.01, 32767 and a million;
    - each of WebKit's functions called, the calls pinned;
  - OpenType MATH as OpenTypeMathData asks: upstream's test-ot-math.c answers, getMathVariants' paging (ten at a time, and smaller pages, up to a 13-part assembly), glyphs past the font's, a font without MATH, and getMirroredGlyph's shaping;
  - hostile input:
    - eleven fonts (variable TrueType and CFF2, AAT, kern, colour and MATH fonts among them) with bytes changed in the table directory or one of 19 tables (head and maxp among them), or cut short, 126 times each. Each is shaped WebKit's way (on the bytes and table by table, one font scaled again to a new size from 0 to a million for each text as WebKit's cached font is, under varied scripts, kerning and CSS features) and HarfBuzz's own, variable fonts at random coordinates, and every MATH query is asked of WebKit's face, variants paged as WebKit pages them;
    - 1200 random UTF-16 strings under random scripts (four with no direction of their own), languages, directions (the script's own among them, refused when it has none), cluster levels and features;
    - storms of marks, conjuncts and emoji;
    - upstream's fuzzing corpus (542 files), run as hb-shape-fuzzer runs it, with upstream's own test_font, and WebKit's way;
    - language tags as a page gives them: 64 KB long, non-ASCII, empty, lone separators, broken private-use forms, and thousands of distinct ones, through hb_language_from_string, the OpenType tag functions and shaping;
    - every shape succeeds and every buffer is whole. The counts and a sum of the MATH answers are pinned, the same on both machines.
- tools/port-boot-test.sh now puts a directory argument's whole tree on the test disk. It refuses links, devices, and names with a newline or a backslash, and sizes the disk for the directories' entries too. tools/port-common.sh's Meson functions refuse paths with white space (the compiler wrappers run them unquoted) and clear the compiler's include and library path variables.
- Not tested: allocation failure. Upstream's fuzzers need a library built for it; the port tests the library as built.
- **The test's scope** (§9, decision 15): the port's test proves the library is built right and is robust. WebKit's own calling code (AAT and collections through its font functions, its subpixel path and so on) is on §9's WebKit integration test list, to be tested when WebKit runs.
- **Found for the WebKit port** (§9's WebKit patch list):
  - For a run in its natural direction whose script has none (Old Hungarian, Old Italic, Runic, Tifinagh: `HB_DIRECTION_INVALID`), HarfBuzz refuses to shape and the buffer still holds characters. hb_shape returns nothing, and ComplexTextControllerSkia checks neither the direction nor the content type after it, so it reads the characters as glyph numbers. The WebKit port must give such runs the run's own direction.
  - harfBuzzFontFunctions() makes WebKit's font functions on first use in a plain static pointer, with no lock: threads shaping first at once race. A function-local static or std::call_once mends it.
- **Sizes:** libharfbuzz.a 3.8 MB (x86_64), 3.7 MB (aarch64); libharfbuzz-icu.a 7 KB. The test program is 2.5 MB.
- **Reviews:** five rounds.
  - Round 1 found gaps in the first test; all were fixed.
  - Round 2 found 13: port-boot-test.sh walking ".", checks on colour and kerning that could not fail, the INVALID direction, the font sizes, the hostile path WebKit's way, head and maxp untouched, MATH paging, floating-point contraction and plain char signedness, and nits.
  - Round 3 found 5 gaps (MATH asked of the blob face, not WebKit's; aots and text-rendering-tests unrun; the shared font never scaled again; no threads; allocation failure, now declared out of scope) and 10 nits. All were fixed.
  - Round 4 found a false "behind a lock" comment, Runic and Tifinagh missing, wrong wording about hb_shape's answer, context options read unlike hb-shape, the shared faces without known answers, and asked for more of WebKit's own paths. The bugs in the port's code were fixed, and language tags added. The WebKit paths went to §9's lists under decision 15.
  - Round 5, under decision 15's bounded question, had nothing blocking.

### libxml2 2.15.4

- **Built:** by its own Meson files, with Meson's `minimum` set and only push, output and threads on (§9, decision 14), plus the tree that SAX2 always brings. This is what WebKit's XML parser uses with XSLT off.
  - Off: HTML, XPath, XPointer, XInclude, the ISO-8859-2 to -16 decoders, HTTP, FTP, catalogs, the legacy API, iconv, ICU and zlib. WebKit decodes text to UTF-16 itself and loads every resource itself.
  - The script reads xmlversion.h back as a compiler sees it, and requires exactly OUTPUT, PUSH, THREAD and TREE.
  - `GIT_CEILING_DIRECTORIES` stops Meson's `git describe` from adding this repository's commit to the library's version string. The script checks that the version string has nothing extra.
- **The test** (163 checks, x86_64 and aarch64):
  - the version, and xmlHasFeature for 4 parts on and 30 off;
  - upstream's runtest.c, unchanged, on the release's test/ and result/ for the parts built: 995 tests, 0 errors, 0 leaks. The two XHTML files' serializer tests are left out, because their expected output needs HTML;
  - by runtest.c's own functions: its error cases (with no options, entity substitution and old XML 1.0), which it keeps behind validation but which need none, and the two XHTML files' SAX2 callbacks: 94 tests, 0 errors, 0 leaks. One error case declares ISO-8859-5, which is not built in, and is left off;
  - upstream's testrecurse (49 tests: entity loops caught, a huge document not taken for one), testparser, testchar and testdict, unchanged, each passing;
  - documents parsed as WebKit parses them (push in UTF-16 in pieces from 1 to 100000 bytes), compared with known answers, and again with SAX callbacks like WebKit's, the callbacks compared. Entity declarations are libxml2's own: WebKit's entityDecl hold-back is not imitated;
  - fragments as WebKit's appendFragmentSource parses them (xmlParseContent with its callbacks), WebKit's answer and callbacks compared: well formed and not, entities, entities a getEntity callback makes up (as WebKit's XHTML entities, each ended with a NUL), 2000 deep accepted and 3000 refused;
  - the billion laughs, quadratic blowup, general and parameter entity loops and nesting past the limit, each stopped under WebKit's NOENT and HUGE, pushed and from memory;
  - external loads, pushed as WebKit pushes: libxml2's own loader reads a local file, which is why WebKit's loader stands in front. A refusing loader stops a general and a parameter entity, input callbacks serve their names, and an entity in ISO-8859-2 is refused. There is no HTTP or FTP in the build at all;
  - output callbacks, and a write that fails failing the save;
  - encodings: the built-in ones decoded, and the others (ISO-8859-2, Shift_JIS, EUC-KR) refused;
  - malformed UTF-16 (lone surrogates, a swapped pair, one in an attribute, an odd byte) refused whatever the pieces; as fragments, after WebKit's own conversion to UTF-8;
  - 1200 changed documents pushed in random pieces, and each parsed as fragments (counts pinned);
  - four threads, each finding its own last error after a broken document of its own;
  - libxml2's counting allocator: no section leaves a block.
- **The test's scope** (§9, decision 15): libxml2's own behaviour only. WebKit's entityDecl, error handlers, XHTML entity path in documents, parseAttributes, stopParsing and loader sentinel are on §9's WebKit integration test list.
- **Found for the WebKit port** (§9's WebKit patch list): WebKit's getXHTMLEntity writes the '&' and '<' forms of its shared entity without a terminating NUL, and libxml2 2.15 reads an entity's content to its NUL, not its length: "&LT;&AMP;" in an XHTML document reads "<&;". The WebKit port must end those forms with a NUL. The port test no longer imitates this (moved to the list after round 2).
- **Sizes:** libxml2.a 0.59 MB (x86_64), 0.58 MB (aarch64); the test program 0.83 MB (x86_64).
- **Reviews:** three rounds.
  - Round 1 found 6 gaps and 7 nits: a failing-write check that could not fail, no fragment path, the error cases off, upstream's programs unrun, no malformed UTF-16, and the XHTML SAX2 tests dropped. All were fixed.
  - Round 2 found the XHTML entity checks on a path WebKit's fragments never take, the entityDecl imitation incomplete, and asked for more of WebKit's own paths. The pinned "<&;" finding went to §9's WebKit patch list, and the test now checks only libxml2's handling. The test and UPSTREAM state that the entityDecl hold-back is not imitated. Per-thread error state was added to the thread test, and the nits about the port's code were fixed. The WebKit paths went to §9's integration test list under decision 15.
  - Round 3, under decision 15's bounded question, had nothing blocking.

### Follow-ups to the ports so far

From the last review rounds:
- harfbuzz-test.c's thread test now zeroes its main-thread answers before shaping. A failed shape used to leave them unread garbage that the checks then read.
- build-harfbuzz.sh's check that the test tree is as built now records each file's SHA-256 and each other entry's type and name. It used to record directory sizes, which change on tmpfs and btrfs when the two fonts are copied in after it, so every run rebuilt there.
- build-libxml2.sh copies its test data through a tar file instead of a pipe. sh has no pipefail, so the pipe hid a failure of the sending tar.
- Both boots passed again on x86_64 and aarch64 with identical counts (HarfBuzz 606, libxml2 163). One independent review found nothing blocking.

### libc: the BSD timeval macros

Fontconfig 2.19's fccache.c uses `timercmp`, which `sys/time.h` lacked. The header now has timerisset, timerclear, timercmp, timeradd and timersub, as glibc and musl define them. clib checks each: the comparison in the same second and across seconds with every operator, a carry, a borrow, and a result below zero. boot64-test (clib 1118 checks) and conformance64-test passed. One independent review found nothing blocking.

### DejaVu Sans Mono's four faces, whole, in /fonts/mono

WebKit's monospace comes through Fontconfig, and /fonts had only the
terminal's faces of DejaVu Sans Mono: the regular one is built into the
kernel's image, and the bold and oblique ones on the disk are cut to
the terminal's characters. So Fontconfig gave monospace the cut Bold.
fonts/mono now holds the four faces whole, as Ubuntu's fonts-dejavu-mono
2.37-8build1 ships them (each file's MD5 the package's own; SHA-256 in
fonts/README.txt), with DejaVu's licence. tools/put-fonts.sh puts them
in /fonts/mono, a directory of its own like /fonts/sans and
/fonts/serif, so the terminal and the toolkit, which read only /fonts'
own files, are unchanged. 1.2 MB: on the 24 MiB NetSurf disk the fonts
now take 2408 of its 6144 blocks (tfstool fsck), and the languages disk
keeps about 1600 of its 12288 free.

### Fontconfig 2.19.0

- **Built:** by its own Meson files, static, with expat 2.11.0 (ports/expat's release, built by the same script) as its XML parser and FreeType as the indexer. Off: Fontations, translations, iconv, documentation, tests, tools, the cache made at install. The script requires exactly the expected list of definitions in meson-config.h, and TheTaaJ's paths. Meson 1.10 is enough (the patch lowers the release's minimum).
- **Why expat, not libxml2:** Fontconfig's libxml2 backend uses SAX1 callbacks, which the libxml2 port has off (§9, decision 14), and it never ends the parse. Expat is upstream's default; Fontconfig sets no external entity handler, so none is read.
- **Paths:** the configuration is /fonts/fontconfig/fonts.conf (ports/fontconfig/fonts.conf), inside /fonts because a Web process may read only /fonts (§3). The fonts are /fonts and the user's ~/.local/share/fonts. The user's configuration files are not read.
- **The cache:** the only cache directory is the system's /fonts/fontconfig/cache, which no program may write; so none is written at run time, and every program reads the fonts themselves (16 ms on x86_64 for 21 fonts, 1 ms from a cache). Reasons: a Web process has no writable file, so a per-user cache could not serve it; and Fontconfig checks a cache's structure, not its contents, so a cache every program writes would let one program steer what the others draw. If start-up is too slow, the image gets a cache made when it is built.
- **The patch:**
  - no cache directory in the user's home, when a configuration names none or from the fallback configuration; the fallback reads nothing of XDG's;
  - no error printed for having no writable cache directory, except when the cache is debugged;
  - a changed cache refused when a structure is misaligned or a pattern's objects are not numbers from 1 in rising order (the test's changed caches crashed upstream's FcObjectToMatcher on the host), and the cache's time put together unsigned;
  - no memcmp with null pointers for an empty character set.
- **Fonts:** monospace now gets DejaVu Sans Mono's regular face from /fonts/mono (the commit before this one); fonts.conf passes over the terminal's cut faces and the input methods' dictionaries in /fonts/ime.
- **The test** (800 checks, x86_64 and aarch64): the shipped configuration (21 fonts, nothing else, nothing written); the patch's own paths (no cachedir, the fallback, with a HOME and XDG directories offering their own); Skia's queries copied from SkFontMgr_fontconfig.cpp and WebKit's SkiaSystemFallbackFontCache.cpp, with known answers for the generic families, families by name and every style, and fallback for CJK, Arabic, Hebrew, the Indian scripts, Thai and emoji, with WebKit's locale strings; the cache written and read where it may be, 120 changed caches, and in each cache file the changes the patch refuses (checked to fail with those hunks reverted); 13 refused hostile configurations and 600 changed ones (87 taken); 1000 changed fonts (637 queried, 632 with characters) and 42 hostile files scanned (37 fonts); four threads; 20 of upstream's own tests. A host build with AddressSanitizer and UBSan ran it, and 4000 changed caches, clean but for the leak below.
- **The test's scope** (§9, decision 15): Fontconfig's own behaviour. WebKit's link, Skia's FontAccessible and fallback on real pages are on §9's integration test list.
- **Found for the WebKit port** (§9's patch list, item 4): SkiaSystemFallbackFontCache leaks the cluster's character set when no font set was made, every time for that locale.
- **For upstream** (listed in ports/fontconfig/UPSTREAM): no alignment check and negative objects taken in FcCacheOffsetsValid (a crash); FcCacheGetChecksum's signed shift; memcmp with null pointers; FcMakeDirectory cannot make a directory directly below /; and a leak of FcParseFamily's string when a broken configuration is refused part way. The leak is not fixed: WebKit parses one configuration once, so it is on the follow-ups list.
- **Sizes:** libfontconfig.a 0.72 MB, libexpat.a 0.35 MB (x86_64); the test program 2.1 MB.
- **Reviews:** four rounds.
  - Round 1 found nothing blocking. It noted: the fallback configuration still read XDG's directories and the user's configuration; nothing tested the patched fcinit.c paths; "no cache written" rests on the file system's rights; three checks could not fail; the test's locale strings were not WebKit's; the test fonts were not in the build stamp; and an UPSTREAM note was missing. All were fixed: the fallback is patched, the patch's paths are tested, UPSTREAM says what holds the cache read-only, and the checks, locales, stamp and note are mended.
  - Round 2 found nothing blocking: the new cache checks refuse nothing Fontconfig writes (every structure is at an FcAlignSize offset, 8 on every machine; patterns are kept in rising order), and patched_init fails at five checks with fcinit.c reverted. It noted that nothing deterministic tested the new refusals, that the load check went through a mapping a live configuration held, and that /fonts/ime's dictionaries would be opened as fonts. All were fixed: targeted changes in each cache file, the load check straight from the files, and a rejectfont glob for /fonts/ime.
  - Round 3, on those additions, found that the targeted changes moving a structure off its alignment were refused by upstream's own checks (the shifted offsets fell out of bounds or lost their encoding bit), so the alignment hunk was untested. Now the font array is copied whole to a misaligned place, right in every other way; on the host, reverting the alignment hunk alone, or the object hunk alone, fails the check (the first with UBSan reporting the misaligned read).
  - Round 4, on that fix, had nothing blocking (a bound on the copied array was added as it suggested).

### PCRE2 10.50

- **Why:** GLib cannot be built without PCRE2 (GRegex, its only user). WebKit's own regular expressions are Yarr's, not these.
- **Checked:** the release's signature, by Nicholas Wilson's key, the key the release's SECURITY.md names (gpg in a scratch home), and its SHA-256, which the script checks every time.
- **Built:** by its own Meson files, static, 8-bit only, with Unicode and UTF-8, LF newlines and upstream's limits (GRegex sets none). The script requires exactly the expected list of definitions in config.h, and no compile defining SUPPORT_JIT.
- **The JIT is never built:** it writes machine code at run time, which TheTaaJ allows only through the jit handle, one way, to programs that ask for it. GRegex calls pcre2_jit_compile only for G_REGEX_OPTIMIZE, and on PCRE2_ERROR_JIT_BADOPTION goes on with the interpreter. The test checks that answer.
- **The test** (199 checks, x86_64 and aarch64):
  - upstream's suite as RunTest gives it to this build: pcre2test, built for TheTaaJ, on 21 test inputs (test 21 also with -dfa), each output equal to upstream's byte for byte; pcre2test -unittest and its heap test; pcre2posix_test;
  - known answers through GRegex's calls;
  - each limit stopping catastrophic backtracking and deep recursion;
  - every UTF-8 error class in subjects and patterns, at its place;
  - 6000 patterns changed at random, matched normally and by DFA under limits (the counts pinned, the same on both machines);
  - four threads on one pattern;
  - every allocation counted, none left.
  The same program passed on the host with AddressSanitizer and UBSan.
- **Not run:** test 3 (it needs a French locale, which TheTaaJ lacks), and the tests for the 16- and 32-bit libraries, the JIT, \C disabled and EBCDIC.
- **Sizes:** libpcre2-8.a 0.59 MB (x86_64); the test program 0.84 MB.
- **Reviews:** two rounds.
  - Round 1 found nothing blocking. It noted: the DFA check's failure came from PCRE2's own workspace, not the caller's; the leak check could not fail if nothing was counted; config.h still carried pcre2grep's JIT setting; and a comment, the licence note and the release date were inaccurate. All were fixed.
  - Round 2, on those fixes, found nothing blocking. It measured that PCRE2's DFA recurses on the C stack, one level per character for a recursive pattern, bounded only by the depth limit (about 2 MB of stack for 4000 levels; GRegex sets no limit, so upstream's 10 000 000 applies). The test now sets a depth limit for that case and expects DEPTHLIMIT, so it no longer depends on the stack's size.

### libffi 3.8.3

- **Why:** GObject's generic marshaller calls signal handlers through ffi_call; GLib cannot be built without libffi.
- **Checked:** libffi's releases are not signed. Every source file in the tarball is identical to the tagged commit, which GitHub verifies. The script checks the tarball's SHA-256 every time.
- **Built:** without its configure, which knows no TheTaaJ: a hand-written fficonfig.h, ffi.h made from ffi.h.in, and the sources configure.host names for each machine. The script fails unless the library has the trampoline code table and GObject's calls, and lacks Linux's temporary-file, memfd and dlmalloc code.
- **No W+X, ever (the patch):** ffi_call makes no code, but closures need a trampoline made at run time. Upstream's Linux ways each need writable and executable memory, or a file mapped as code. On TheTaaJ:
  - closures use static trampolines, whose code page is copied in while writable and then made readable and executable by one mprotect: the jit handle, one way;
  - in a program not given jit, the first closure is refused (NULL) and nothing falls back;
  - the closures made are listed, so libffi never takes memory of the caller's own for one of its trampolines.
  GObject makes no closures, and WebKit calls nothing of libffi's, so no WebKit process needs jit for it (design §9, decision 16; on the integration list).
- **Found while porting:** in a static link, tramp.c's weak reference to ffi_tramp_arch left the architecture's object out of a program whose first call allocated a closure. Static trampolines then quietly did not exist. The patch makes the reference strong on TheTaaJ.
- **The test** (151 checks, x86_64 and aarch64):
  - known answers for every scalar type, 24 arguments past the registers, structures in registers and in memory, variadic calls;
  - the refusals;
  - four threads;
  - closures refused without jit, and PROT_EXEC refused;
  - upstream's 100 ffi_call tests (all but the 7 that make closures), in one program, each required to exit with 0.
- **On the host** (the TheTaaJ arms with AddressSanitizer and UBSan): 265 of upstream's call, closure, complex, thread and bhaible tests passed. The three left are one that refuses executable mmap, which the arm never uses (the arm's own refusal was checked instead), and two that need upstream's harness to build.
- **Not yet tested:** closures in a boot with jit. That needs a test program with a manifest, as jitcheck has; it is on the follow-ups list.
- **Sizes:** libffi.a 57 KB (x86_64); the test program 0.49 MB.
- **Reviews:**
  - Round 1 found one blocking bug, in the patch's closure path: a trampoline table was unmapped in two halves, as on Linux. TheTaaJ frees a mapping only when munmap is given all of it, so each freed table leaked its address space (8 KiB on x86_64, 32 KiB on aarch64), with its code half left executable. It is fixed: one munmap of the whole table. Round 1 confirmed the rest: no path makes a page writable and executable or maps a file as code; ffi_call never asks for jit; the hand-written headers match configure's (ffi.h byte for byte on x86_64). It noted that the jit path has never run in a boot, which is why that test must exist before anything uses closures.
  - Round 2, on the fix, found nothing blocking: the one munmap takes libc's whole-mapping branch. It noted that one upstream test (longjmp.c) has no CHECK, and that what some tests only print is not compared; the test's comment now says so.

### libc: libintl.h and sys/poll.h

GLib's configure requires both. It looks for ngettext as a function, and it includes poll.h by its older name.
- **libintl.h** (libc/c/intl.c): TheTaaJ has no message catalogs, so every message is its own translation, as GNU gettext and musl give a message no catalog holds. textdomain and bindtextdomain keep copies of what they are told (at most 64 domains) and give them back. bind_textdomain_codeset accepts only UTF-8. The three places it differs from GNU are written in the header. The functions carry format_arg, as glibc's do.
- **sys/poll.h** includes poll.h.
- **Tests:** clib's message_catalogs (18 checks; the library's count is now 1136, all passed) and conformance64-test both passed.
- **Review:** one round, nothing blocking. Its notes are taken: the domain-limit check is exact (63 more after one bound), format_arg was added, and checks for textdomain("messages") and an empty domain to bind_textdomain_codeset were added.

### libc: what GLib's build and tests needed

- **netinet/in.h:** the IPv6 multicast scope tests (IN6_IS_ADDR_MC_NODELOCAL to _GLOBAL), IN6_IS_ADDR_V4COMPAT, IN_MULTICAST, the RFC 3493 names IPV6_JOIN_GROUP and IPV6_LEAVE_GROUP, IPV6_TCLASS (Linux's 67), and the byte-order functions' prototypes. **sys/socket.h:** PF_UNIX and PF_LOCAL.
- **creat** (fcntl.h), as open with O_WRONLY, O_CREAT and O_TRUNC.
- **getservbyname** (netdb.h): a fixed table of the services TheTaaJ's getaddrinfo knows (ftp, ssh, telnet, smtp, domain, http, ntp, https; TCP and UDP), ports in network order. GResolver's and GNetworkAddress's service names go through it.
- **remove of a directory:** it removed only files; now rmdir when unlink says EISDIR, as C and POSIX say.
- **strftime's %z and %Z with tm_isdst negative:** no characters, as POSIX says and glibc and musl do. GLib's g_date_strftime passes -1.
- **printf's ' flag** (grouping by the locale's thousands separator): accepted and ignored, since the only locale's separator is "". GLib's g_format_size writes `%'lu`, which printed the format itself before.
- **Tests:** clib's new ports part (message_catalogs and glib_gaps, 34 checks, `make libcports64-test`), the format test's new cases against the host's printf (4157 checks), libc-test and conformance64-test.
- **Review:** one round, nothing blocking. Its notes are taken: getservbyname's entries are documented as not to be written, clib removes a directory a stopped run left, and the Makefile's new targets no longer split the shared memory targets from their comment.

### GLib 2.90.3

- **Why:** WebKit is written on GLib: WTF's run loop and threads, GObject for the public API, GIO for the network process's sockets, resolver, proxies and files, GModule for the injected bundle. libsoup 3 is written on GIO too.
- **Checked:** GNOME's tarballs are not signed. The SHA-256 is the one download.gnome.org publishes beside the release, fetched over HTTPS, and the script checks it every time.
- **Built:** by its own Meson files, static, with -D__TAAJ__ for every compile (checked). No download at configure time: the only subproject is gvdb, whose source the release carries. Off: introspection, documentation, NLS, SELinux, xattr, libmount, tracing, the fuzzers, tests. libgirepository, GLib's only libffi closure maker, is built whatever introspection says; it is removed after the install and checked gone. The script also checks config.h both ways (posix_spawn, pipe2, POSIX threads, statvfs present; resolver, libmount, file-monitor backend, netlink absent) and that gnetworking.h includes no resolver header.
- **The coordinator's decisions (design §9, item 18), as the patch carries them:**
  - DNS records refused (G_IO_ERROR_NOT_SUPPORTED), after checking that neither WebKit nor libsoup starts a record lookup;
  - no mount table: empty lists, no monitor events; a file system's size from statvfs alone, and an error where the C library cannot say (/tmp);
  - no file-monitor backend: files polled, a directory monitor refused;
  - GDBus compiled, because WebKit cannot avoid it (WTF's TimeZoneGLib always asks for a system-bus proxy), and every bus address refused, so nothing connects to a bus;
  - no GIO module loaded at run time; GIO's built-in defaults.
- **Found while porting, and patched:**
  - **Spawning.** TheTaaJ has no fork, and GLib's fork path forks for anything its posix_spawn path cannot do: a working directory, closing descriptors, a search path from envp, reaping a child the caller does not keep. On TheTaaJ these are done by posix_spawn's file actions (addchdir, addclosefrom_np), the program searched for first as the fork path's child searches PATH, and a child watch on GLib's worker context. Standard input, unless inherited, is closed in the child, which then has its own console input as any TheTaaJ program not handed one: the C library would hand the parent's descriptor 0 on. A child_setup function is refused.
  - **Programs in PATH.** GLib thinks a file runnable, for root, only with an execute bit. getuid is 0 on TheTaaJ, and permission bits are kept but not enforced (files put on a disk are 0644), so g_find_program_in_path found nothing. On TheTaaJ, access(X_OK) answers.
  - **Zone files** are read from /share/zoneinfo, where TheTaaJ keeps them.
  - **An upstream bug:** do_posix_spawn returned success, with its pid never set, when a source descriptor could not be duplicated. It now returns the error. The test checks a closed source descriptor. To report upstream.
- **The test** (ports/glib/glib-test.c; 273 checks, the same on x86_64 and aarch64):
  - TheTaaJ's choices: records and services refused, every bus refused, no mounts, no modules (nothing opened, so nothing printed), the built-in defaults, spawning (child_setup refused, the working directory, PATH from envp and not the working directory, a missing program, a closed source descriptor, twenty children reaped), and the descriptors a child gets through GSubprocessLauncher, listed by the test program started again in a child mode: only the mapped one, the kept one too with INHERIT_FDS, and the parent's standard input only when inherited;
  - the functional list: the main loop's order, a wake across threads, threads, a thread pool, locks, GVariant with pinned bytes, GKeyFile, containers, GRegex, a GObject type with a property and a signal through the generic marshaller, GTask, GCancellable, GFile, sockets, GResolver through getaddrinfo;
  - hostile input with pinned counts: 6000 changed GVariants in normal and fuzzed form and as text, 4000 key files and markup documents, GRegex's catastrophic backtracking stopped at PCRE2's match limit, 6000 date strings, 20 000 UTF-8 and UTF-16 strings, base64;
  - upstream's glib/tests and gobject/tests: 162 programs (113 and 49), each run by its absolute path with G_TEST_SRCDIR, G_TEST_BUILDDIR and a TMPDIR on the disk (TaajFS keeps modes and links; /tmp keeps neither), each required to exit 0 with its pinned counts: 5067 tests passed and 83 skipped in all. On a failure, each of the program's paths is run alone, and every failing one is printed.
- **Skipped by name, each with its reason in glib-test.c:** more than 63 threads at once (11 paths; the C library's 64 signal slots), fork or g_test_trap_fork (4), a shell or system() (9), a child signalling its parent (1), no user database (4), g_unix_fd_query_path (1), /dev/null's kind (1), the fork path's internal pipe (1), musl's iconv writing '*' for a character the charset lacks (1), glibc's strftime for the year 1 (1). Not run: thread-pool-slow (upstream's slow suite).
- **On the host** (the same release with the same patch and __TAAJ__, AddressSanitizer and UBSan): glib-test's own sections passed. The pins were computed there. One differs on purpose: the host refuses GVariant texts holding a subnormal double (glibc's strtod gives ERANGE) and TheTaaJ accepts them (its decimal strtod gives ERANGE only for 0 and infinity, which C allows).
- **Sizes** (x86_64): libglib-2.0.a 2.4 MB, libgio-2.0.a 4.7 MB, libgobject-2.0.a 0.72 MB; the test program 3.9 MB, upstream's programs 280 MB on the test disk.
- **Follow-ups:**
  - a GFileMonitor backend on TheTaaJ's watch service (WebKit polls /etc/localtime in every process with a date cache);
  - the 63-thread limit, for WebKit's thread pools (the integration list);
  - /dev/null stats as a regular file;
  - TLS for libsoup: glib-networking (or another GTlsBackend) linked in and registered by the program, since no module is loaded;
  - a user database, or a HOME always set: GLib warns when getpwuid_r(0) finds no one;
  - WebKit's four g_get_system_data_dirs uses, against TheTaaJ's directories;
  - the do_posix_spawn bug, upstream.
- **Reviews:** three rounds by a fresh independent reviewer, each with the bounded question. Round 1 found four blocking bugs: the PATH search also looked in the working directory first; standard input was handed on when not asked for; no check covered which descriptors a child gets; the no-modules check passed without the patch. Round 2 found one: an empty-PATH-element test compared with a space instead of '\0', so " " meant the working directory. All were fixed, and each fix has a check that fails without it (shown on the host by undoing each fix). Round 2's notes were taken too (the autolaunch check requires the patch's stub; descriptor lists matched exactly; /dev/null and the chdir error written down in UPSTREAM). Round 3: no blocking bugs.

### libgcrypt 1.12.5 and libgpg-error 1.62

- **Why:** WebKit's Web Crypto API (USE_GCRYPT, always on for WPE) and PAL's digests. TLS is not libgcrypt's.
- **Checked:** both signatures are good, by the two keys GnuPG's integrity page names, checked with a scratch GnuPG home. The script checks the SHA-256s every time. Project Wycheproof's vectors are pinned to one commit, with a SHA-256 for each file.
- **Built:** by the releases' own configure scripts and Makefiles, static, through a generated compiler wrapper. Only what WebKit calls: AES; SHA-1 and SHA-2 (plus SHA-3 and BLAKE2, without which 1.12 does not link); HMAC; PBKDF2; RSA and ECC. The script checks configure's summary, the symbols, and that no random device is named anywhere in the library. libgpg-error is built without weak pthread symbols: with them, its locks do nothing unless pthread_cancel is linked.
- **Randomness:** getentropy is the only source. There is no jitter entropy, no RDRAND, no device and no seed file, and the build fails if any other gatherer is linked.
- **Found while porting, and patched:**
  - An ECC key with neither a curve nor its parameters made every caller read through a NULL pointer. It is refused now. The boot test's hostile S-expressions found it, and AddressSanitizer on the host named the line. For upstream.
  - Secure memory past the 16 KiB pool came from malloc, and since swap-default-1 the heap may be swapped. Overflow pools are now mapped, as the pool is: reserved memory, which is never swapped. A pool that cannot be mapped is an error, never the heap.
  - Multiplication by a secret scalar leaked through branches where the scalar was not in secure memory. That covers WebKit's ECDH (gcry_pk_encrypt of its private key), its Ed25519 key-pair check (gcry_mpi_ec_mul), and q computed from an imported NIST key's d. All three now take libgcrypt's least-leaking path.
  - The upstream random test's fork checks are skipped: TheTaaJ has no fork.
- **By design, pinned:**
  - RSA inputs are read as numbers, so a short ciphertext or signature, or one not below n, is taken (Wycheproof OAEP 27, 28, 30 and PSS 104; WebKit patch list, item 5).
  - X25519 with a small-order point gives zeros without an error; WebKit refuses these.
  - A refused encryption writes 0x42s.
- **Found in WebKit** (WebKit patch list, item 6): AES-KW unwrap of fewer than 8 bytes makes a size that wraps around.
- **The test** (10846 checks, the same on x86_64 and aarch64):
  - the start-up WebKit does;
  - secure memory: its pages must be reserved memory and mmap's, and the heap must not pass as mmap's;
  - published known answers;
  - 5203 Wycheproof vectors through WebKit's calls, with X25519 done as WebKit does it. An invalid vector must be refused by libgcrypt, or by the size checks WebKit makes first (99, counted apart);
  - keys made in the test, with nonces that differ;
  - the generator;
  - hostile input, including 3000 S-expressions changed at random;
  - four threads;
  - upstream's 33 programs, each of which must exit 0. The exceptions are the two that assume scrypt: each must fail with exactly its known lines.
- **Sizes** (x86_64): libgcrypt.a 1.5 MB, libgpg-error.a 0.27 MB; the test program 1.6 MB.
- **QEMU's x86_64 CPU has no AES-NI,** so the boots test libgcrypt's table-based AES. aarch64 used the ARMv8 crypto instructions.
- **On the host** (AddressSanitizer, UBSan, -D__TAAJ__):
  - the test's own sections passed;
  - 400 000 rounds of changed S-expressions gave no report;
  - upstream's `make check` passed, except the two scrypt programs.
- **Found for the C library, not changed:** the mlock comment in libc/src/sched.rs says nothing is ever written out, which has not been true since swap-default-1.
- **The 63-thread limit:** counted for each of WebKit's processes (design §9, integration list). It is not enough. The recommendation is there; the user decides.
- **Reviews:** round 1 found three blocking problems:
  - the Wycheproof harness counted an invalid vector as refused when libgcrypt took it but gave other output, so 72 invalid ECDH points proved nothing;
  - the overflow-pool check passed without the patch;
  - UPSTREAM's constant-time claims were wrong for WebKit's ECDH and Ed25519 key-pair check.
  All three are fixed as above, along with its notes (the mutex initializer now really checked, patch --fuzz=0, the FIPS getrandom path written down).
  Round 2 found one: q computed from an imported NIST key's d still branched on d. It is fixed as above, and its notes are written down in UPSTREAM (the least-leaking path ignores a scalar's sign, and assumes one below the order).
  Round 3, which checked every one of WebKit's gcrypt paths: nothing blocking. Its notes are in UPSTREAM: the claim is narrowed to elliptic-curve multiplication and blinded RSA exponentiation, and the CRT's reductions are named as upstream's variable-time code.

### libtasn1 4.21.0

- **Why:** WebKit's Web Crypto key formats. PAL's tasn1 code decodes and makes SubjectPublicKeyInfo and PKCS #8 keys (RSA, EC, Ed25519, X25519) against WebKit's own definitions; everything it decodes comes from a page's importKey.
- **Checked:** the signature is good, by Simon Josefsson's signing subkey, made 2026-01-08. GnuPG calls the key expired with the GNU keyring's copy, so its validity on that date was read from the key's own self-signatures (keys.openpgp.org and keyserver.ubuntu.com have the full set): the primary key and the signing subkey were both valid until 2026-05-03, and later self-signatures extend both to 2027-05-24. No revocation. The script checks the SHA-256 every time.
- **Built:** the library alone, static, by the release's configure and Makefiles; the release's own grammar parser (bison never runs); upstream's thread-safety check on the host at each build. The tools (asn1Parser, asn1Coding, asn1Decoding) are not built: their gnulib needs stdio internals TheTaaJ does not have, and WebKit needs none of them.
- **Found while porting, and patched** (all for upstream; the first three are still in upstream's master):
  - A length whose own bytes are cut off (`30 81` as the whole input) was read as the bytes that were there, so strict decoding took it as an empty SEQUENCE. The boot test's cut keys found it (121 taken).
  - An object identifier whose last arc is cut short (`2b 65 70 ff`) was read without that arc: it came out as 1.3.101.112, Ed25519's identifier.
  - An empty SEQUENCE was taken whatever it must hold: `30 00` decoded as a SubjectPublicKeyInfo. It is refused now unless every member is optional.
  - Upstream's own later fix to a name buffer one byte short.
- **By design, pinned:** strict decoding refuses BER forms but is not full DER. Lengths written longer than needed are taken and encoded again short. An INTEGER with an extra leading byte, and a BIT STRING with unused bits set, are kept as they came.
- **The test** (163 checks, the same on x86_64 and aarch64):
  - WebKit's definitions array is checked to be exactly what the parser makes of WebCrypto.asn;
  - 410 Wycheproof keys, and the RFC 8410 and RFC 9500 keys with their PKCS #8 forms, are decoded as WebKit decodes them, each field compared, then made again byte for byte;
  - upstream's 24 C tests, and its shell tests' library calls;
  - hostile DER: the patch's refusals (each fails without the patch), every key cut at every length, every byte of some keys changed, lying lengths, 100 000-deep nesting, 100 000 attributes, 3000 random changes;
  - four threads on one tree.
- **On the host** (AddressSanitizer, UBSan): upstream's `make check` passed with the patch, and 1 000 000 random changes gave no report.
- **Reviews:** round 1 found nothing blocking. It checked every caller of the length reader, valid identifiers, and the empty-SEQUENCE rule against the grammar, and that each hunk's revert fails a check. Its notes are taken: a pointer left uninitialised on a failure path, the BER nesting result now checked, the identifier reader's results checked on random bytes, comments made exact, and, for upstream, a SET that is not empty but lacks a member is still taken.
- **The C library's mlock comment** (from the libgcrypt section) is corrected in its own commit: reserved memory is never paged; the heap's pieces and file pages can be.

### libepoxy 1.5.10

- **Why:** WPE 2.54.6 cannot be built without it (`find_package(Epoxy 1.5.4 REQUIRED)`, USE_LIBEPOXY): 42 of its sources include epoxy's GL and EGL headers. epoxy opens the GL libraries with dlopen at the first call that needs one.
- **Checked:** GNOME publishes no signature for it; the SHA-256 is the one download.gnome.org publishes beside the tarball, fetched over HTTPS. The two Khronos headers epoxy's egl.h includes (eglplatform.h, khrplatform.h) come from the EGL registry at one commit, each with its SHA-256. The script checks all three every time.
- **Built:** static, by its own Meson files; EGL on, GLX and X11 off, no documentation. The Khronos headers are installed with it.
- **Patched** (design §9 item 21):
  - the library names are only libEGL.so.1, libGLESv1_CM.so.1 and libGLESv2.so.2. No desktop OpenGL or GLX library can ever be loaded, even once WebKit is shared;
  - a desktop (EGL_OPENGL_API) context aborts with "TheTaaJ has none" at its first GL call, since glGetString would come from libGL;
  - the functions epoxy uses to learn the context (glGetString, glGetIntegerv) name libEGL.so.1 when there is no EGL, and go to OpenGL ES, never libGL, when EGL has no current context (that branch cannot be reached in a static program: untested until K230);
  - eglplatform.h gets a TheTaaJ arm, since TheTaaJ's compiler defines no `__unix__`;
  - an unused `#include <err.h>` is left out.
- **In a static program** (decision 4) the C library refuses every named dlopen. So epoxy_has_egl() is false, and any GL or EGL call aborts naming the library it could not open: §5's "a missed path shows".
- **Review:** round 1 found nothing blocking in the code. Its notes are taken: the wording on desktop contexts (they abort at the first call), one positive check that the test's own string could meet, a split `-I`, and, for K230, a resolver whose loader gives NULL jumps to NULL.
- **The test** (130 checks, the same on x86_64 and aarch64):
  - epoxy_has_egl() is false, with no abort;
  - the test program's own file holds the three allowed names and none of the three forbidden ones (written encoded in the test);
  - known answers for the version, extension and EGL queries, on stand-ins put in epoxy's own pointers;
  - the dispatch tables (epoxy's table logic, on stand-ins): a GLES 3 function, an extension's name chosen for a core name, a GL 4.3 desktop function, each asked for once, and four threads resolving one function at once;
  - seven cases that must abort, each in a child program, with the signal and the exact message checked;
  - upstream's four tests that need no display.
  - Without the patch, the build's name check fails. With that check skipped, the boot test fails 4 checks.

### libxkbcommon 1.13.3, and the layouts as keymaps

- **Why:** WPE's WPEKeymapXKB reads every key through libxkbcommon: a keymap compiled from a string, a state, keysyms, levels, consumed modifiers and the Caps Lock indicator. WebKit calls no xkb_compose function.
- **Checked:** xkbcommon.org publishes no tarballs now and the tag is not signed. GitHub's archive of the tag is the same as a clone of commit 0d62b9dd (diff -r); its SHA-256 is pinned.
- **Keymaps** (design §9 item 22): made from input/src/lib.rs, with no xkeyboard-config on the disk. input/src/xkb.rs (the `xkb` feature, built on the host only) writes each of the 17 layouts as one self-contained keymap. It also writes an answer file, made by asking a real Decoder what every key gives with every Shift, Caps Lock and AltGr combination. How the keymap matches the Decoder:
  - Lock is in every character key's type, so xkb's own capitals rule never applies and Caps Lock flips only capital pairs;
  - an empty level has no symbol;
  - the five dead keys are xkb's dead keysyms;
  - the right Alt is ISO_Level3_Shift or Alt_R;
  - Colemak's Caps Lock is a BackSpace;
  - Meta and Alt are both Mod1.
- **The check between the two:** a cargo test in input/ reads every answer against the keymap's text by xkb's level rules. A changed capitals rule fails it, tried by hand. The boot test checks the same with libxkbcommon. The build script puts the whole input crate in its stamp, so a layout changed makes new keymaps.
- **Patched:**
  - no environment;
  - no default include paths;
  - includes by absolute path, with %H, %S or %E, or with a ".." component refused, in keymaps and in rules;
  - no include in a Compose file, no locale files read, no Compose file by locale;
  - two upstream assertions fixed: an absolute rules name, and an unknown global indicator field (found by libFuzzer).
  - A small test patch turns what three upstream tests asked of the environment into refusals, and runs keysym-unicode without fork.
- **The test** (914 checks, the same on x86_64 and aarch64):
  - all 17 keymaps compile, and every answer matches: by mask, by the modifier keys' actions, and after the keymap is written out and compiled back;
  - WPE's modifier code, copied from WPEKeymapXKB.cpp;
  - the environment pointed at real data and ignored;
  - hostile includes, huge and deeply nested texts, fuzzed keymaps and Compose tables, four threads;
  - 18 of upstream's tests.
  - On the host: ASan and UBSan with 100000 fuzzed keymaps, and libFuzzer for 15 minutes. Against the unpatched library the environment, path and include checks fail, and the absolute rules name stops it on upstream's assertion.
- **A bug in the test, found in the boot:** the thread part failed one check on aarch64 only. The test's path helper kept its result in shared static buffers, and the threads' answer files were read through it. Each caller now has its own buffer.
- **Review:** one round, nothing blocking. Its notes are taken: a ".." component reached a file outside an appended include path (upstream behaviour; now refused, and checked against the same file inside), an absolute-path check that could not fail was removed, the threads part is guarded against no layouts, and buffercomp's refusal is noted as holding unpatched on the disk.
- **Findings:**
  - WebKit patch list items 7 (an unchecked modifier index is shifted) and 8 (the fallback keymap from names always fails on TheTaaJ, and its state is made from NULL).
  - The integration list's keymap item: the platform gives its own keymap. WPE's get_modifiers never reports Meta or a consumed Caps Lock, on any keymap.
  - libc: imaxabs (the section below).

### nghttp2 1.72.0

- **Why:** libsoup's HTTP/2.
- **Checked:** the tarball's signature is good, by Tatsuhiro Tsujikawa's key, and its SHA-256 matches the release's checksums.txt.
- **Built:** the library only, static, unchanged: it reads no environment, opens no file and loads no code (the build script checks its symbols). Upstream's unit tests are built for the test disk.
- **The test** (152 checks, the same on x86_64 and aarch64):
  - HPACK known answers, RFC 7541 C.3-C.6, with the dynamic table after every block; C.4 encoded to the same bytes;
  - malformed HPACK refused, and random input;
  - a client set up as libsoup sets up its own, against a server in memory: its first bytes checked byte for byte, an 8 MB response, flow control;
  - hostile servers: an HPACK bomb, the 2024 CONTINUATION flood (CVE-2024-28182), SETTINGS and PING floods, protocol violations, random frames, with every allocation counted;
  - upstream's 205 unit tests and 5 failmalloc tests, with munit's --no-fork.
- **Review:** one round, nothing blocking. It rebuilt the library with each limit raised in turn: the test failed each time, except that the 64 KB field check (given a length, not the bytes) and the DATA-past-the-window check (the window not yet in force without the server's ACK) could pass without their limits. Both now pass only with them. Its corrections to UPSTREAM are taken: libsoup calls the older mem_recv and mem_send, the HPACK table of 64 KB is about 340 KB of memory, assertions stay in.
- **Finding:** libsoup sets no header list limit, so one hostile response gives it 547 MB of header values. It should send SETTINGS_MAX_HEADER_LIST_SIZE 262144 (integration list); the test shows nghttp2 then resets the stream at the limit.

### libpsl 0.23.3, the Public Suffix List built in

- **Why:** libsoup's cookie and site decisions: no cookie for a public suffix, and first or third party by registrable domain.
- **Checked:** the tarball's signature is good, by Tim Rühsen's key. The list is publicsuffix/list's at commit fb7b2f6c (2026-12-23, verified by GitHub); the git blob ids of the list and its tests match that commit, and all three SHA-256 are pinned.
- **Built:** static, no IDNA library at run time (libsoup needs none: the built-in list holds every IDN rule in UTF-8 and punycode), no distribution file. The release ships a prebuilt list (older, 10231 suffixes) that psl.c's include finds before the one made from the pinned list; the script deletes it and checks the built-in SHA-1.
- **Patched:** the library opens no file. psl_latest always gives the built-in list: upstream loads a newer `public_suffix_list.dat` from the working directory, which libsoup's psl_latest(NULL) would take. psl_load_file loads nothing, and psl_builtin_outdated looks at nothing. psl_load_fp stays, for streams a caller opened.
- **The test** (105 checks, the same on x86_64 and aarch64):
  - the pinned list: its SHA-1, time and counts;
  - nothing loads, even with a newer fake list in the working directory;
  - the list's 78 vectors, and every rule in its section;
  - IDN in both forms;
  - libsoup's cookie and base-domain decisions, copied from its code;
  - hostile hosts and hostile streams into psl_load_fp;
  - upstream's five tests.
  - Against the unpatched library the loading checks fail.
- **Review:** one round. It found that the test's copy of libsoup's soup_host_matches_host was not libsoup's: libsoup's is case-blind and matches a leading-dot cookie domain against the end of the host. It is now copied as it is, with the cases that tell the two apart (`.intranet` against `www.intranet`, `a.b.notatld` against `b.notatld`). Its notes are taken: the build checks the pinned SHA-1 in the library itself, the comments say what the rule checks cover, and UPSTREAM says to compare IDNA 2003 with UTS 46 when the list is pinned again.

### libc: imaxabs and imaxdiv

libxkbcommon's expr.c calls `imaxabs`, which `inttypes.h` lacked. It now has C99's pair, `imaxabs` and `imaxdiv` with `imaxdiv_t`: llabs and lldiv for intmax_t, which is int64_t on every machine.
- **Tests:** clib's intmax_arithmetic (7 checks: signs, rounding towards zero either way, both ends of intmax_t, the struct's size), in the full run and the ports part: `make libcports64-test` (41 checks) and `make aarch64-libcports-test` passed, and so did conformance64-test.
- **Review:** one round, nothing blocking.

### libc: SO_ACCEPTCONN

libsoup's server takes a socket it is handed (soup_server_listen_socket) only if `getsockopt(SO_ACCEPTCONN)` says it is listening, and the C library refused the option (ENOPROTOOPT). `getsockopt` now gives SO_ACCEPTCONN (30, Linux's number): 1 once listen() was called on a TCP socket or a named AF_UNIX socket, else 0. `setsockopt` still refuses it (ENOPROTOOPT), as Linux does.
- **Tests:**
  - clib's named_sockets: 0 before listen, 1 after, 0 on the accepted and the connecting ends. It now also runs in the ports part: `make libcports64-test` (107 checks) and `make aarch64-libcports-test` passed.
  - clib's for_rust_std: 0 on a datagram socket, and setsockopt refused.
  - A TCP listener needs a program with `net`, which `with programs` does not give. So the TCP checks are in cnet's names() (0 bound before listen, 1 on the listener, 0 on both ends of a connection). `make tcp64-test` passed ("cnet: self: 90 checks"), and so did `make aarch64-tcp-test`.
  - conformance64-test passed.
- **Review:** one round, nothing blocking. Its one note was the missing TCP-listener check, now added.

### libsoup 3.8.2

- **Why:** WebKit's Network process: HTTP/1.1 and HTTP/2, cookies, HSTS, the cache, WebSockets.
- **Checked:** the SHA-256 matches GNOME's sha256sum file beside the tarball. GNOME publishes no signature for it.
- **Built:** static, on the GLib, nghttp2, libpsl, Brotli and SQLite ports. Off: GSSAPI, NTLM's helper program (g_spawn), zstd, sysprof. The build script checks that the library starts no program and calls no getenv. Upstream's tests are built for the test disk.
- **HTTPS is untested.** There is no TLS backend for GIO yet (design §9, decision 2), so every https:// request fails. The TLS backend comes after `tls` has TLS 1.2 and ALPN.
- **Patched** (libsoup.patch, all under `__TAAJ__`):
  - The client's HTTP/2 SETTINGS carry MAX_HEADER_LIST_SIZE 262144, the nghttp2 finding above.
  - A fatal HTTP/2 error now fails the connection's requests. Upstream returns "no progress" with no error. One response of 9 header frames (more CONTINUATIONs than nghttp2 takes) left its request waiting for ever.
  - A Content-Encoding of more than 8 codings is not decoded. Each coding is one decoder in a chain, and HTTP/1's 100 KiB header block holds about 16000. Measured on the host with ASan:

    | Content-Encoding | Before | With the patch |
    |---|---|---|
    | 16000 times "gzip" | 445 MB, 0.32 s | 28 MB, under 0.01 s |
    | 24000 times "br" | 629 MB, 0.50 s | 29 MB, under 0.01 s |
    | a body gzipped 16000 times (1.27 MB) | 1.5 GB, 4.2 s | passed on undecoded |

  - An HTTP/2 request cancelled before its response headers now ends at once. Upstream looks at the cancellable only when data arrives, so with a quiet server the request waited for the read timeout (120 s), and the timeout then failed the connection and every other stream on it. WebKit cancels loads on every navigation. The patch watches the cancellable with a GCancellableSource: the request ends as cancelled, its stream is reset (RST_STREAM CANCEL), and the connection goes on. A request still waiting for a stream slot (past the server's concurrent stream limit) had no stream yet, so upstream reset nothing and sent its HEADERS after the cancel; now nghttp2 is told to drop them. Upstream has no fix, in 3.8.2, on main or in a merge request. In the body a cancel already worked: GIO's read watches the cancellable, and closing the body stream resets it.

- **The tests patch** (libsoup-tests.patch): a test program has no `net`, not even loopback TCP. Upstream's test servers listen on named AF_UNIX sockets, and test sessions reach them through libsoup's remote-connectable property: always the live server that listened last. So a program with two servers live at once, and proxy tests, are not run.
- **The test** (libsoup-test.c, 266 checks, the same on x86_64 and aarch64):
  - upstream's tests: 32 programs, 372 paths passed and 80 skipped, each path skipped by name with its reason (curl, TLS, their own TCP sockets, more memory than the 512 MB machine has);
  - HTTP/1.1 against servers written in the test: requests, keep-alive, chunked bodies, redirects, cookies with the Public Suffix List, gzip, deflate and Brotli, cancellation and timeouts;
  - HTTP/2 through a pass-through stream that answers ALPN "h2". It is a GTlsBackend registered by the test program only, never by the library. The server is made with nghttp2. Requests cancelled while the server is quiet, before the headers and in the body, must end within a second. The server must see each RST_STREAM(CANCEL), and a second request on the connection, which the server answers only after that reset, must complete. Against a server that takes one stream at a time, a cancelled request waiting for the slot must never reach the server;
  - WebSockets: the handshake, messages, the close, a bad handshake;
  - hostile servers: header bombs (HTTP/1 100 KiB, HTTP/2 262144), huge and malformed chunk lengths, gzip and Brotli bombs of 64 MiB read as streams, a redirect loop, 9 bad WebSocket frames;
  - On the host, with ASan, UBSan and LeakSanitizer, the test's parts 2 to 5 passed against a host build with the same patches. Against the unpatched library, the checks of all four patches fail: 6 checks, one of them a 120 s hang, and then 5 more for the cancel (the request not ended 5 s after its cancel, the other stream never answered, no reset seen). With the cancel watched but queued streams not reset, the queued request reached the server after its cancel.
- **Findings** (UPSTREAM's list and the integration list):
  - "0x5" is taken as a chunk length. Content-Encoding names are matched by case, so "GZIP" is not decoded. The test pins both, so a fix shows.
  - libsoup's HTTP/2 connection cannot mix synchronous and asynchronous requests. WebKit makes only asynchronous ones.
  - A POST answered by 307 or 308 is not followed, and 301 to 303 turn it into a GET.
  - Two of upstream's tests want more than 1.5 GiB, and server-mem-limit-test raises RLIMIT_DATA, which TheTaaJ's setrlimit only lowers.
- **Review:** round 1 found one blocking bug, in the tests patch. Sessions went to the server that listened last even after it was freed, so three misc paths failed and were skipped for a wrong reason, and two paths passed without reaching their handler. Also, the patch's connectable bypasses proxies, so proxy-auth-cache-test's credential-leak checks passed with nothing checked. Now a freed server gives the one before it back: misc runs 19 of its 20 paths, and proxy-auth-cache-test is not run. Its note is taken too: the Connection: close check could not fail, because two connections were kept already. It now runs in a fresh session against a server that leaves the connection open, and it fails when the header is left out. Round 2 found two more. Every connection got the same address object, so misc's remote-address path failed; it was skipped for the wrong reason. Now each connection gets a new one, as from a resolver, and misc runs all 20 paths. Some skip reasons were also wrong: server's multi and import paths make their own TCP listeners. Round 3: nothing blocking. Its notes are taken: the build fails if Meson finds the host's Apache, and the 126-byte ping is now sent whole (it was 2 bytes short). The cancel patch had two rounds of its own. The first found requests waiting for a stream slot still sent after their cancel (now reset, with a check against a server taking one stream at a time); the second found nothing blocking.

### GIO's TLS backend (ports/gio-taaj-tls)

- **Why:** WebKit's Network process reaches HTTPS through libsoup, and libsoup through GIO's TLS backend. TheTaaJ has no GnuTLS or OpenSSL, so the backend is our own, over taaj/tls.h (TLS 1.3 and 1.2, ALPN). It follows docs/design/gio-tls.md, whose design was reviewed clean in 4 rounds.
- **Built:** `libgio-taaj-tls.a`, static, with no GIO module. Each program registers it with `taaj_gio_tls_register ()` as the "taaj" backend at priority 100; the call returns TRUE only if the backend is GIO's default. Client connections only: a server connection, DTLS, a file database, client certificates, PKCS #11 and PKCS #12 are refused with an error.
- **A refused certificate has no way past.** The check is inside taaj/tls.h's handshake, and the backend never emits `accept-certificate`. The build checks that the library references no `g_signal_emit*` and no `g_tls_connection_emit_accept_certificate`, and holds no string naming the signal; a mutant that emits it fails the build's check. The test connects handlers that return TRUE, through GIO and through libsoup, and checks that they never run.
- **verify_chain fails closed; no libc call was added.** Before building, WebKit 2.54.6, libsoup 3.8.2 and GLib 2.90.3 were searched:
  - nothing calls `g_tls_database_verify_chain*` or the database lookups;
  - `g_tls_certificate_verify` is called only by GLib, when a PEM file of several certificates is loaded;
  - WebKit loads one only under REMOTE_INSPECTOR, which is off in TheTaaJ's build.
  
  So `verify_chain` and certificate `verify` return G_TLS_CERTIFICATE_GENERIC_ERROR, and the designed `taaj_tls_check_chain` was not built (design §5 says why, and how to add it).
- **Tests** (`make gio-taaj-tls64-test`, `gio-taaj-tls-aarch64-test`; 263 checks each, the same on both):
  - GIO fetches from `openssl s_server`, speaking only TLS 1.3 and only 1.2. The test checks the version, the suite the server's page names, ALPN h2, the chain's DER, and notify:: handlers that call every getter.
  - libsoup fetches over HTTP/2 through TLS 1.3 and 1.2 (ALPN h2), from a hand-written HTTP/2 responder in Python (the host has no h2 module), and over HTTP/1.1 from a server with no ALPN.
  - Refused: another name, an expired leaf, an untrusted root. Each is refused again with a handler returning TRUE and validation-flags 0, through libsoup, with `database` NULL, with `use-system-certdb` FALSE, and by implicit handshakes (read, read_nonblocking, write). A refused connection stays refused. The servers' logs show that every such connection ended in the client's alert, with no request.
  - server-identity forms: an IPv4 address is refused, a trailing dot is accepted, and empty or malformed names are refused before any byte is sent.
  - A stream cut without close_notify, after a Content-Length and in a body delimited by the close, gives G_TLS_ERROR_EOF, or G_IO_ERROR_PARTIAL_INPUT with require-close-notify FALSE, and never a clean end. close_notify gives a clean end.
  - Cancellation mid-read, and mid-handshake both blocking and async; a cancelled handshake leaves the connection unusable.
  - TLS 1.2's Finished and the server's data in one segment. Implicit handshakes through write_nonblocking alone and read_nonblocking alone. A Finished followed by a bad record in one segment: the handshake fails, and the greeting that came with it is never read.
  - Certificates: strict PEM and DER, including hostile ones, the PEM round trip WebKit asserts, and WebKit's IPC decode. The refused kinds.
- **Host test** (`make gio-taaj-tls-host-test`, 281 checks): the same program against host builds of GLib 2.90.3, nghttp2, libpsl and libsoup 3.8.2, with the ports' patches, ASan, UBSan, LeakSanitizer and `G_DEBUG=fatal-warnings,fatal-criticals`. It adds:
  - a reader thread and a writer thread moving 8 MiB each way;
  - wake-up counts on a quiet connection and during a waiting handshake;
  - close with a record pending to a peer that does not read, which returns at once;
  - a KeyUpdate answered while the program only reads;
  - an HTTP/2 POST of 8 MiB with a 4 KiB SO_SNDBUF;
  - registration after GIO chose its default, and with GIO_USE_TLS=dummy.
  
  Three mutants were each caught: a cut stream read as a clean end (4 checks), no trust read as the system's (9), a failed handshake's plaintext kept (1).
- **Deviations from the design, recorded there:**
  - The server makes the B1 case, with Finished and data in one send, instead of a delaying base stream.
  - Sources of a connection not yet begun report ready (a spurious first wake).
  - flush returns at once while the stream is closing.
  - A connection whose init failed leaves its base stream open.
- **Test server note:** the HTTP/2 POST took 16 s with a 4 KiB send buffer. The library waited correctly for the socket; the server's delayed ACKs held it. The server now sets TCP_QUICKACK after each read and TCP_NODELAY, and the POST takes 65 ms, with 500 pushes that would block.
- **Review:** round 1 found no trust bypass and one bug (Bugs, item 6). Its notes were taken:
  - a connection's old property values are released outside its lock;
  - the certificate getter returns a copy;
  - taken plaintext is wiped;
  - an earlier latched error is no longer dropped;
  - new tests: refusals stay refused, implicit refusals, identity forms;
  - pinned counts;
  - the build's strings check can no longer pass on a tool failure.
  
  Round 2 was clean. Its two notes were taken: a comment corrected, and the IPv4 identity's refusal pinned to the certificate check.

### JavaScriptCore alone (phase 3: ports/jsc, ports/webkit)

- **Why:** WebKit's engine first, before any page: JavaScriptCore's shell, jsc, from WPE WebKit 2.54.6, LLInt only (decision 1), static, libpas with Gigacage (decision 8). The design, docs/design/jsc.md, was reviewed clean in 3 rounds; its section 9 holds what was built and measured.
- **Built:** `make jsc64`, `jsc-aarch64` (tools/build-jsc.sh): CMake's JSCOnly port with ports/webkit/webkit.patch, 35 files, every change under OS(TAAJ), BOS(TAAJ) or PAS_OS_TAAJ (`-D__TAAJ__`), nothing changed on Linux. `make jsc-host` builds the same shell for Linux: the slices' expected results and the speed reference.
- **Kernel and libc** (commits ee1366d6 in TheKernel, e6ae583bd and 4b141eb75 here): MEMORY_RESERVE takes an alignment (bits 8-15, log2, 12 to 36) for the Gigacage's 64 GiB; MEMORY_PROTECT's `access::FROZEN` freezes pages for good (WTF's configuration); taaj_mmap_aligned, taaj_freeze, taaj/futex.h (libpas's lock), taaj_threads_peak. Both ABI bits were reserved with MaK-WSL (mail 713). Their security list, tests and review are in the kernel commit.
- **GC suspension:** libc may run a handler with no saved context, so WTF's suspend handler copies the callee-saved registers into TheTaaJ's PlatformRegisters first, and the collector scans the copy with the stack. suspend-test checks the copy deterministically (a trampoline loads a magic value into each register and calls WTF's handler with no libc frame between) and 10 000 real suspensions on each of libc's synchronous, deferred and kernel-delivered paths.
- **Tests** (`make jsc64-test`, 998 checks; `jsc-aarch64-test`, 975, without LongSpider): our scripts (the language, Date and Intl on ICU 79, RegExp, typed arrays, promises, gc-stress with six agents under continuous collection, three times), suspend-test, a slice of 300 JSC stress tests and of 630 test262 tests chosen and judged on the host by ports/jsc/select-tests.py, a thread peak of at most 32 (23 on x86-64, 22 on AArch64), and the benchmarks.
- **Speed** (x86-64, KVM, against the host's jsc with the same options): SunSpider 1.0.2 1.08, V8 v6 1.09, LongSpider 1.06 times the host's time. Thread suspension 27 to 101 µs, against 38 µs on Linux.
- **Mapping records** (MaK-WSL's mail 671): at most 39 per jsc (typically 18), 40 counting runs of changed access; measured with a kernel print that was not committed.
- **Review:** the patch, with its libc and build parts, in one round: nothing blocking. Taken: GC markers held to 4 from options too, ICU's data file checked as a regular file of at least a page. One finding needed nothing: a decommit spanning two reservations cannot happen, as the kernel keeps a guard page after every region. Left as notes for the Web process (design section 9 and build/webkit-notes.md): a shell trusts its environment (JSC_ options, `--disableOptionsFreezingForTesting`, TAAJ_ICU_DATA), which a Web process must not; no memory pressure signal yet (the footprint call is a follow-up); libc's arc4random ignores a failed kernel call.

## Bugs

1. **A record carrying handles read as the end of a pipe or a pair** (fixed in 12bdca2fd). Every receive had room for no handles, so a message with any came back BufferTooSmall and the reader marked the stream ended. A peer could end anyone's stream with one raw send. Each receive now has room for 8, and closes them.
2. **A full handle table read as the end of the connection** (fixed in 12bdca2fd). It now gives EMFILE, with the record kept for a later read.
3. **In this branch's review rounds:**
   - Control data that is not well formed, on a socket that is not a SEQPACKET pair, said EINVAL where it said EOPNOTSUPP before. It says EOPNOTSUPP again.
   - A peer's pipe end was kept with whatever rights it came with, and could not then be handed on (EIO). It is now copied with exactly an end's rights, and one without DUPLICATE is refused.
   - Two clib checks could hang on a setup failure. They now end the readers or the child.
4. **An older clib check** expected EOPNOTSUPP from sendmsg with control data on descriptor -1. It is EBADF now, as on Linux, since sendmsg looks at the socket first.
5. **GIO's TLS backend closed a base stream it was never given** (found by its host test before the first commit). GIOStream's dispose closes a connection whose init failed, and close_fn called g_io_stream_close on a NULL base: a GLib critical. With a non-pollable base, it would have closed the caller's stream. A connection whose init failed now closes nothing.
6. **A failed handshake's plaintext could be read** (found in review round 1). One receive can bring the Finished, data and a bad record. The data went into the buffer, the handshake reported G_TLS_ERROR_HANDSHAKE, and a later read still returned the data. The peer had been verified, so this was no trust bypass, but a failed connection must never be read from. A connection that never became connected now holds no plaintext. The bad12 test fails without the fix.
7. **The first jsc linked the host's libatomic** (found while building). libpas's 16-byte atomics became calls, and CMake found the host GCC's libatomic.a through clang's default library paths. x86-64 now builds with `-mcx16`, links with an empty sysroot, and the build fails if CMake asks for a libatomic.

## Tests

- libc-test: unix's 359 checks, among them the control data unix.c reads and writes, with sockets.rs's halves played on the host.
- TheKernel abi host tests (9d90ba4f, e6f36e83): kinds, batches, records, crafted heads and entries, plans for every count to 256, and 200 000 random messages. 28 hand mutants, all caught.
- clib's pass part (pass64-test, aarch64-pass-test), 142 checks:
  - passing_spawn and passing_round: by spawn and by exec;
  - many_handed: 200 descriptors, including to a stopped child and through exec;
  - passing_rights:
    - every kind sent and used;
    - each refusal, with probes;
    - crafted records through the test-only `__taaj_test_send_raw`: bad counts, overruns, MOUNT, MASK, a channel claimed as SHM, unknown flags, a pager's object, SHM, PAIR and READ without DUPLICATE, DATA, shut and unknown records carrying handles;
    - truncation;
    - a full table, through `__taaj_test_fill_handles`;
    - recvmsg's flags;
    - two threads on one end;
    - taaj_shm_readonly's refusals, and its copy read-only after a send;
  - passing_rights_spawn: a child given its end by `adddup2(fd, fd)` receives an object, a pipe end, a refused file and a read-only copy; two programs receive on one end.
- Hand mutants in boots, this branch's libc: 3 (de3824cb4), 8 (76f0883eb), 3 (a38df49d8) and 24 (12bdca2fd), all caught but one. The survivor removes the EMSGSIZE check made before any copy; the exact check after describing still catches the same messages.
- shm64-test, swap64-test (pagecheck), conformance64-test and boot64-test after each commit.
- Independent reviews: the design in three rounds; every commit until a round was clean (two for 12bdca2fd).

## The goals

| Goal | Kept? How |
|---|---|
| Secure | A peer's descriptors are checked before any is installed: no files, no mounts, no paged memory, exact rights; rights only shrink, so a read-only copy stays read-only everywhere; crafted records leave no handle behind |
| Fast | One record, one message, one system call per send or receive; no thread or wait in spawn |
| Reliable | A full table is EMFILE, not the end; every error path closes its copies, checked with probes |
| Small kernel | One read-only query (MEMORY_INFO); the rest is the ABI's encoding and libc |

## Testing note

This branch's final build, on TheJat-WSL, 2026-12-31, all passed:
- pass64-test (142 checks), aarch64-pass-test;
- conformance64-test, boot64-test, shm64-test;
- libc-test.

libsoup (2027-01-01, TheJat-WSL): libsoup64-test and libsoup-aarch64-test passed, 266 checks each (247 before the cancel patch), upstream 372 passed and 80 skipped on both.

GIO's TLS backend (2027-01-01, TheJat-WSL): gio-taaj-tls64-test and gio-taaj-tls-aarch64-test passed, 263 checks each; gio-taaj-tls-host-test passed, 281 checks.

JavaScriptCore (2027-01-01, TheJat-WSL): jsc64-test passed (998 checks, KVM with TAAJ_CPU=host) and jsc-aarch64-test passed (975 checks); the kernel's pages64-test, aarch64-pages-test, jit64-test and aarch64-jit-test, and clib's ports part on both, passed with the memory commits.

For the full test: pass64-test and aarch64-pass-test. For libsoup: libsoup64-test and libsoup-aarch64-test. For JavaScriptCore: jsc64-test and jsc-aarch64-test (the first build fetches WebKit's tests into host-tools/ and builds jsc-host, whose runs choose the slices: about half an hour; the test itself about 15 minutes under KVM, 45 emulated). A suspend-test failure names the path; a test262 or stress failure prints the test's output, and ports/jsc/differences.txt lists the expected differences. For GIO's TLS: gio-taaj-tls64-test and gio-taaj-tls-aarch64-test (they need openssl and python3 on the host; the servers' log is LOG.host, and a refusal's line there must be the client's alert). A part-1 failure names the upstream program and its counts, and out/NAME.tap on the test disk holds its output. A hang in "http2" or "http2 hostile" is a request left waiting on a dead HTTP/2 connection (libsoup.patch's second hunk). A pass-part failure naming "pair ended" or "the copy closed" means a handle left behind on an error path. A hang in the pass part is a receive or a send waiting for a record that never came. Look at the "two threads" and "two programs" checks first.
