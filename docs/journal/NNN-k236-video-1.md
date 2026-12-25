# k236-video-1 (M8, K236): H.264 and VP9 films - FFmpeg 9.1's own decoders, LGPL only, and `vplay`, frame for frame as the host decodes them

*Journal entry · TheJat-WSL, 2026-12-25. From main 831046758, agreed with MaK-WSL (mail 552). TheTaaJ: ports/ffmpeg (new: UPSTREAM, vplay.c, vplay.h, vplay-test.c), tools/build-ffmpeg.sh and tools/host-ffmpeg.sh (new), the Makefile, user/manifests (vplay.manifest, list.rs), libc's assert.h (static_assert), image::avi (film_kind) and `video`. TheKernel: kernel64/scripts/video-codecs-test.sh (new).*

## What was there first

- **The row** (docs/items/era-19.md, K236): "Partly (412, 415, 592, 877): MJPEG video, email, clock and calendar. Left: H.264/VP9, an office suite, an installer window."
- **The player** (entry 592, video-1): `video` plays Motion JPEG AVI files with PCM sound, read a chunk at a time (`image::avi`, `image::jpeg`), in a window through `taaj::app`. Its Limits say: "H.264, VP9 and AV1 are far bigger (and H.264 has patents)".
- **The other decoders** are this repository's own Rust: opus (878), Vorbis and MP3 (880), AAC and MP4 for sound (1088, 1096, 1100, 1284). `aac::mp4` reads MP4 sample tables, for sound only.
- **FFmpeg:** no port. `ports/` has none; journals 878-880 and 1284 say ffmpeg was not installed on this host, and used the system's codec libraries as references instead. Not installed today either. The system has libvpx.so.12 (no headers), no x264.
- **Branches:** `origin/video-1` and `origin/k236-1` are both merged; no H.264 or VP9 branch exists.
- **How pictures reach the screen:** a program's window (taaj::window, and for C libc's `taaj/window.h`, which NetSurf's port uses): pixels it draws, shown when it says which part changed. MaK-WSL's K229 (virgl) and K217 (display drivers) are not touched.

## What I chose, and why

H.264 High and VP9 are each tens of thousands of lines of decoder. Writing them in Rust as Opus was would take weeks, and still need a reference to match. FFmpeg's own `h264` and `vp9` decoders need no outside library and are LGPL. Its `mov` and `matroska` demuxers cover MP4, MKV and WebM. TheTaaJ's libc and clang build CPython and NetSurf already. So FFmpeg is ported as NetSurf was: downloaded at build time, built unchanged (no patch at all), and linked into one static program.

- **Only what is needed:** `--disable-everything`, then the two decoders, their parsers, vp9's superframe filter, the two demuxers and the file protocol. Only libavutil, libavcodec and libavformat; no swscale (vplay draws itself), no network, no devices, no filters, no encoder.
- **LGPL only:** no `--enable-gpl`, `--enable-version3` or `--enable-nonfree`. build-ffmpeg.sh stops unless configure says "License: LGPL version 2.1 or later". The LGPL's terms for a static program (relinking) are met by the public source and build script (ports/ffmpeg/UPSTREAM).
- **Patents:** only decoding is built. UPSTREAM notes H.264's pool, for whoever ships it.
- **Source:** the n9.1 tag from FFmpeg's GitHub mirror, pinned by SHA-256. ffmpeg.org's own tarball came at a few kB a second today.

## What changed

- **`tools/build-ffmpeg.sh ARCH OUT CFLAGS LDFLAGS LIBC_A`** (`make vplay64`, `make vplay-aarch64`):
  - It downloads into host-tools/ once and checks the SHA-256. It configures for `--target-os=none`, cross, PIC, with pthreads. On x86_64 it uses FFmpeg's SIMD assembly (nasm); AArch64 is plain C for now.
  - The compiler is a `taaj-cc` wrapper, as build-netsurf.sh's: clang, and ld.lld with TheTaaJ's link flags and libc.a to link, so configure's link tests link against TheTaaJ's libc.
  - The flags are TAAJ_CFLAGS without `-ffreestanding` (libc.a is hosted, and FFmpeg's speed needs memcpy and the maths as builtins), without `-Werror` and `-Wextra`, and with a prefix map.
  - `revision=n9.1` keeps `git describe` of TheTaaJ's own repository out of the libraries' version string. FFmpeg's tree is built inside the worktree.
  - It configures again only when UPSTREAM, the script or a libc header changes. vplay is compiled and linked on every build.
  - Configure found what it needs in TheTaaJ's libc: pthreads, clock_gettime, sysconf, sched_getaffinity, posix_memalign, mmap, getauxval.
- **`ports/ffmpeg/vplay.c`**, the program (`vplay`, its manifest: windows, and the files read-only):
  - `vplay FILE` plays the film in a window, the film's size made smaller to fit 800x560 as `video` does. It is timed by each frame's pts from the first frame shown; a frame a whole frame-time late is passed over. Escape or the close box stops, space pauses.
  - `vplay -c [-q] FILE` decodes every frame as fast as it can. It prints each frame's MD5 (its planes packed, as `ffmpeg -f framemd5` hashes a frame), then the whole film's MD5, the time and frames a second. `-t N` sets the decoder's threads (default: the CPUs online, at most 16).
  - The log: the stream (`640x360, h264 (High), 25.00 frames a second, mov,..., 2 thread(s)`), `a window of WxH`, `the first frame shown`, `played to the end: N frames shown, M passed over`, and broken packets counted.
  - A frame that is not 4:2:0, or over the window's 2048 a side, is hashed but not drawn.
- **`ports/ffmpeg/vplay.h`**: what vplay decides itself, apart from FFmpeg, so the host checks it:
  - the window's size for a film;
  - BT.601 limited-range YUV to RGB, in fixed point;
  - a pixel in the window's format;
  - a 4:2:0 picture drawn at another size, nearest pixel;
  - wait, show or pass over a frame.
- **`ports/ffmpeg/vplay-test.c`** (`make vplay-test`, the host's cc): 37 checks of those.
- **`tools/host-ffmpeg.sh`**: the host's FFmpeg 9.1 (the same source), with x264 and libvpx 1.17.0 built from pinned tarballs into host-tools/ffmpeg-host-9.1. It is built once (about 3 minutes) or taken from `$FFMPEG`. It makes the test films and gives the reference frames. x264 is GPL, but it runs only on the host to make films; nothing of it reaches TheTaaJ.
- **`video-codecs64-test`, `aarch64-video-codecs-test`** (kernel64/scripts/video-codecs-test.sh). The films are made at test time from FFmpeg's testsrc2 pattern, never committed:
  - h264-high.mp4: 640x360, 2 s, H.264 High (CABAC, 8x8 transforms, 3 B-frames, 3 references);
  - vp9.webm: VP9 profile 0;
  - h264-main.mkv: 320x180, H.264 Main with CAVLC, in Matroska;
  - speed.mp4 and speed.webm: 10 s each;
  - screen.webm: 4 s of one colour.
  - The host's FFmpeg gives each film's frame MD5s. For VP9, libvpx's decoder must agree with FFmpeg's on the host first.
  - On TheTaaJ `vplay -c` must give every frame's MD5, in order and as many. The speed films' whole-film MD5s must equal the host's raw frames' MD5, and their frames a second are printed beside the host's (2 threads on both).
  - On x86_64 h264-high.mp4 then plays in a window, all 50 frames shown or passed over. screen.webm plays while QEMU's screen is taken: its colour must be there as a 640x360 rectangle.
- **`video`**: given an MP4 or Matroska/WebM file, it says `not an AVI but MP4 (H.264 and VP9 films): \`vplay NAME\` plays it` instead of "not an AVI". `image::avi::film_kind` tells them by their first bytes (host-tested).
- **libc's assert.h**: C11's `static_assert`. FFmpeg's configure refused the compiler without it ("Compiler lacks support for C11 static assertions").

## Results

| Check | Result |
|---|---|
| `make video-codecs64-test` | passed, twice (the second with the screen step and 10 s speed films) |
| h264-high.mp4 (High, 640x360) | all 50 frames' MD5s the host FFmpeg's |
| vp9.webm (profile 0, 640x360) | all 50 frames the host FFmpeg's, and libvpx's |
| h264-main.mkv (Main, CAVLC, Matroska) | all 25 frames the host's |
| speed.mp4, 250 frames | TheTaaJ x86_64 (KVM, 2 CPUs) 930 frames a second; the host 2688 (2 threads) |
| speed.webm, 250 frames | TheTaaJ 984 frames a second; the host 2907 |
| the window | h264-high.mp4: 50 frames shown, 0 passed over; screen.webm: 230361 of 230400 pixels of its colour, 640x360 at (233, 205) |
| `make aarch64-video-codecs-test` (QEMU TCG, plain C) | passed: all 50, 50 and 25 frames the host's; speed.mp4 196 and speed.webm 190 frames a second (emulated) |
| `make quickboot64-test` | passed (the shell in 2.174 s, KVM) |
| `make vplay-test` | 37 checks pass |
| `cd image && cargo test --release` | 29 pass (one new) |
| `cd servicefile && cargo test --release` | all pass (vplay.manifest listed in byte order) |

The speed was measured while a dozen other lanes built and booted on this host, so take it as an order. TheTaaJ decodes at about a third of the host's speed with the same two threads. That is still 37 times what a 25 frames a second film needs at 640x360. Untested here: whether the gap is TheTaaJ's thread wake-ups, the guest's memory, or gcc against clang.

## Mutants (by hand, each alone, then restored)

- **vplay.h, 13**, against `make vplay-test`. 12 were caught:
  - the fit's ratio, its never-0 side, its 64-bit products;
  - the red coefficient, the rounding, the clamp;
  - chroma rows not halved, the column from the height, the stride ignored;
  - "a frame late" by > for >=, the first frame not always shown, the green shift.
  - Two of those were caught only after checks were added, 1x8000 and 10000000x6000000; they survived the first round.
  - The one left, "fits" by < for <=, is equivalent: a film exactly 800x560 goes through the scaling path and comes out the same.
- **image::avi::film_kind, 2:** `ftyp` looked for at offset 0, and Matroska's magic shortened to 3 bytes. Both were caught.
- **vplay.c, 1, by a boot:** each frame's MD5 taken of one byte fewer. video-codecs64-test failed with "frame 0 of h264-high.mp4 is not the host's".

## Bugs

- **libc had no `static_assert`** (C11 7.2 says assert.h defines it). FFmpeg's configure stopped there. It is defined now for C11 and C17; C23 and C++ have it as a keyword.
- **A worry, not a bug found:** build-ffmpeg.sh's first stamp hashed libc.a, and every `make libc64` writes libc.a again, so FFmpeg was configured and built again each time. It hashes libc's headers now, and vplay is linked with libc.a afresh every build.

## Limits, and what is left of K236's films

- **Not inside `video`:** `video` points at vplay for these films, but does not start it. Starting a program from `video` needs the right to start programs, which its manifest does not have. Making one player of the two is a step of its own.
- **No sound:** the film's sound (AAC in MP4, Opus or Vorbis in WebM) is not played. TheTaaJ has the decoders (`aac`, `opus`, `vorbis`); joining them to vplay's clock is next.
- **Other profiles:** H.264 High 10 and 4:2:2/4:4:4, and VP9 profiles 1-3 (4:4:4, 10/12-bit), are in FFmpeg's decoders and decode, but vplay draws only 8-bit 4:2:0 (others are hashed, not drawn). AV1 is not built (FFmpeg's native AV1 decoder needs hardware; dav1d would be another port).
- **Hardware decoding** waits for K217's drivers, and is not attempted.
- **AArch64** is FFmpeg's plain C: its NEON assembly is not tried yet.
- **Seeking** is not offered, and the window does not grow with a resize: the film keeps its size.
- **Fuzzing:** FFmpeg's demuxers and decoders are fuzzed upstream (OSS-Fuzz); no TheTaaJ fuzz target for vplay yet.

## Testing note

| Type / do | You should see |
|---|---|
| `make video-codecs64-test` (first run builds the host's FFmpeg into host-tools/, about 3 minutes, and FFmpeg for TheTaaJ, about 3 more) | `video-codecs: h264-high.mp4: all 50 frames as the host's FFmpeg decodes them`, the same for vp9.webm (and libvpx) and h264-main.mkv, two speed lines, the window lines, `video-codecs64-test passed` |
| `make aarch64-video-codecs-test` | the same check lines with no window step, and `aarch64-video-codecs-test passed` |
| In `make run64`, with an MP4 or WebM film copied onto the disk: `vplay FILM` | a window with the film playing; Escape stops it, space pauses it |
| `video FILM.mp4` | `video: FILM.mp4: not an AVI but MP4 (H.264 and VP9 films): \`vplay FILM.mp4\` plays it` |

Automated: `make vplay-test`, `cd image && cargo test --release`, `make video-codecs64-test`, `make aarch64-video-codecs-test`.
