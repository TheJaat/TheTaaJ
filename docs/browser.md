# A web browser for TheTaaJ (K235): the design

Written 2026-12-09 (desktop-5), before any code: which browser, in what
order, and how it fits a microkernel. K235 is the user's item "a web
browser, second after K229: a port of an open-source one, a small one
first (NetSurf-like: HTML, CSS, no JavaScript), then a modern engine
(after K216's shared libraries and K230)". This note chooses, by the
system's goals: fast, efficient, portable, extensible, modular, safe,
reliable.

## What TheTaaJ has for it today

| Need | There | Where |
|---|---|---|
| A window, keys, the pointer, a clipboard | yes | `taaj::window`, `gui::protocol` |
| Text beyond ASCII (CJK, Indic) | yes, TrueType | `ttf`, `fonts` (K117) |
| PNG and JPEG | yes, host-tested decoders | `image` (`png.rs`, `jpeg.rs`, `inflate.rs`) |
| zlib (gzip'd pages) | yes, a port | `ports/zlib` |
| TCP, DNS, TLS 1.2/1.3 | yes | `net`, `tls`, `ports/bearssl`; `tlsget` fetches a page |
| A C library and compilers | yes, on TheTaaJ itself | `libc`, `ports/tcc`, `ports/llvm` |
| Rust's std | yes (J15) | `tools/build-std.sh` |
| Shared libraries | yes, since this note was written (K216: libc.so, libc++.so, imaged links ahead of time) | `docs/shared-libraries.md` |
| OpenGL / a GPU for programs | in software since this note was written (K230: Mesa softpipe and llvmpipe, no EGL yet) | `docs/gl.md` |
| Threads, a monotonic clock, files | yes | `libc`, `taaj` |

## The choice, in two steps

### Step 1: NetSurf's framebuffer front end, ported

**Why NetSurf:** it is the one open-source browser that renders real
HTML 4/5 and CSS 2.1 (much of CSS 3) and is small: its engine and
libraries are about 300k lines of C, written for small machines (RISC
OS, AmigaOS, Atari). It already has a **framebuffer front end**
(`frontends/framebuffer`) that draws everything itself into a pixel
buffer - TheTaaJ's windows are exactly that. Its libraries (`libcss`,
`libdom`, `hubbub`, `libnsutils`, `libparserutils`, `libwapcaplet`,
`libnsfb`) are plain C99 with no system dependencies beyond a C library.

**What the port needs:**
- `libnsfb` gets a TheTaaJ surface: the window's pixels
  (`taaj::window`, through a small C shim like the C programs' windows),
  its keys and pointer as `nsfb` events.
- Fetching: NetSurf's own `fetchers/` take a `file:` and `data:` fetcher
  as they are; `http:` and `https:` through libcurl are replaced by a
  fetcher that asks TheTaaJ's TLS and TCP (what `tlsget` does), so no
  libcurl port.
- Images through TheTaaJ's own `image` crate (PNG, JPEG) behind
  NetSurf's content handlers, not libpng/libjpeg ports: one decoder in
  the system, already fuzzed and host-tested.
- Fonts through `ttf` (NetSurf's framebuffer front end has a FreeType
  path and an internal bitmap one: the bitmap one first, `ttf` next -
  done by k235-fonts-1, `taaj/font.h`).
- Statically linked: needs no K216.

**Why not write one:** a CSS layout engine that renders the real web is
years of work; NetSurf is that work done, under the GPL 2 (a separate
program on TheTaaJ, its source in `ports/` with its licence, as `tcc`
is).

**Why not a modern engine first:** WebKit, Blink and Gecko are millions
of lines of C++, need shared libraries (K216), a JIT for JavaScript
(memory written and then run: TheTaaJ's loader refuses a segment both
writable and executable - W^X - and a JIT would need a way round it
that keeps that guarantee, a decision of its own: jit-1's handle since),
and a GPU (K230). Step 2.

### Step 2: WebKit's WPE port (the user's choice, 2026-12-29)

This note first named **Servo** here. The user chose **WebKit, its WPE
port**, on 2026-12-29: pages drawn without the JIT first, then the JIT,
then video (docs/items/era-19.md, K235). The design is
**docs/design/webkit.md** (webkit-1, 2026-12-31: phase 0, no code). In
short (the note's recommendations, each waiting on the user's
decisions it lists):
- **WPE WebKit 2.54.6**, the current stable series, built with CMake
  and Ninja from the host (static first is recommended). Skia paints on
  the CPU, and a TheTaaJ platform for WPEPlatform replaces Wayland,
  libwpe and wpebackend-fdo.
- **Three programs, each with its own manifest.** The UI process has
  the window. The Network process has `net` and the profile's files.
  The Web processes have no net, no windows and no writable files. They
  talk over socket pairs: libc must learn to pass descriptors
  (SCM_RIGHTS), to hand sockets to a child, and to make anonymous
  shared memory.
- **JavaScriptCore on its LLInt interpreter first**, with no executable
  memory ever made, so W^X holds unchanged. JSC's JIT patches code
  after it has run, so it cannot run under jit-1's one-way rule. How it
  may run is the user's decision.
- **About twenty library ports** (GLib, libsoup, ICU, HarfBuzz,
  FreeType, Fontconfig, SQLite, libgcrypt and others), and HTTPS
  through TheTaaJ's own `tls` behind a GIO TLS backend of our own
  (recommended; `tls` needs TLS 1.2 and ALPN first).

Servo stays a possible later engine. It is not planned.

## How it fits the microkernel

A browser is the program that reads the most hostile input there is.
TheTaaJ's capabilities make its sandbox the ordinary case, not an add-on:

- **The browser process gets only what it is given:** its window's
  channel, a channel to the network service for fetching, and a
  read-only directory for its own files (bookmarks, the cache) - no
  file system beyond that, no other program's windows, no devices.
  A page that takes over the renderer has nothing else to reach.
- **One process per site (later):** a page's renderer as its own
  process, started with `taaj::spawn` and the same few handles, as
  Chromium does by site isolation - here it is how every program is
  already started.
- **Image and font decoding** in the browser's own process for step 1
  (the decoders are Rust and fuzzed); a separate decoder process only if
  measurements say a decoder bug is worth the copy.
- **Step 2 (WebKit) differs:** each top-level site's Web process is a
  program of its own with no net, windows or writable files, and it
  decodes images and fonts there with C libraries. Cross-origin iframes
  share their page's process until WebKit's site isolation is stable
  (docs/design/webkit.md, section 3).
- **Downloads** are written only to a directory the user's file
  manager hands it (a capability), never to a path the page names.

## Measures, when step 1 runs

- A page's load and first paint, against `tlsget`'s fetch of the same
  page (the fetch's share and the layout's).
- Memory: the process's pages after a text page, an image-heavy page.
- Scrolling: frames per second on the CPU (K229's composition today).

## Before the port: TheTaaJ's own reader (browse-1)

`html` and `browse` (2026-12-09) read HTML and lay it out: the system's own pages (the site, help) need no 300k-line engine, and the port's layout can be compared with a known one. browse-2 added a CSS subset - type, class, id and descendant selectors; colour, background, font size and weight, margins and padding, display and width - and PNG and JPEG pictures through the `image` crate, with back and forward (docs/journal, browse-2). They do not replace step 1: floats, positioning, flex, custom properties and the rest of CSS are NetSurf's. browse-3 fetches pages over HTTP and HTTPS through the network service - its TCP as `tlsget` uses it, the `tls` crate for HTTPS (Ed25519 chains only, trusting /etc/tls) - within a size limit and a timeout, following up to five redirects, a fetched page's links, sheets and pictures joined with its address (`html::url`, RFC 3986); and sends simple forms by GET (text, password, hidden fields, a submit button). The browser's process gains TCP connections out (`uses net`), nothing else (docs/journal, browse-3). k235-1 moved the protocol into two crates that any program can use (the mail program is next):
- **`http`:** requests of any method, with a line end in a target, host or header refused (no request splitting); forms as urlencoded and multipart bodies; the answer reader moved from `net`; redirects as RFC 9110 says (a POST answered by 301, 302 or 303 is fetched again by GET, while 307 and 308 send it again); and a client that keeps a connection to each server. A GET on a kept connection the server had closed is sent once more on a new one. A POST never goes on a kept connection, so it is never sent twice.
- **`cookies`:** an RFC 6265 jar: its date algorithm, domain and path matching, `Secure`, `HttpOnly`, and from RFC 6265bis `SameSite`, the `__Secure-` and `__Host-` prefixes, the 400-day cap, and plain HTTP never replacing a secure cookie. It has no list of public suffixes: a one-label `Domain` is refused.

`browse` now sends forms by POST too. It keeps the session's cookies in memory, because its files are read-only. A page's sheets and pictures come over the page's connection. A cache and the public web's RSA/ECDSA chains are still to come.

## Next for browse: names, and the public web's roots (the plan, 2026-12-10)

Two follow-ups, each waiting on a TheJat-WSL branch (mailbox 17). Neither is built yet.

1. **Names through the system's resolver, after `hosts-1` is merged.**
   - `hosts-1` makes `net.resolve` read `/etc/hosts` itself.
   - browse's own reading of it (`HOSTS` in `user/src/bin/common/fetch.rs`, used by `Fetcher::new`) then goes, and browse asks the resolver alone, as every other program does.
   - A branch of its own, stacked on `hosts-1`.
   - **Proof:** browse-3's boot step still fetches `https://taaj.test/`, whose name the test script writes in `/etc/hosts`, now through the resolver.
2. **The public web's root store, after `tls-2` is merged.**
   - `tls-2` verifies RSA (PKCS#1 v1.5 and PSS) and ECDSA (P-256, P-384) chains. A public site's chain then needs roots to end in. Today `/etc/tls` holds only the tests' own root.
   - **Which roots:** Mozilla's CA set, the standard choice. Firefox uses it, Rust's `webpki-roots` is made from it, and so are curl's `cacert.pem` and most Linux distributions' bundles. Only the roots Mozilla trusts for TLS servers (the "websites" trust bit) are taken, not those trusted only for e-mail.
   - **Source:** Mozilla's `certdata.txt` (NSS), or the CCADB's export of Mozilla's included roots. It is turned into the file by a host tool (`tools/make-roots.py`, to be written) that keeps the TLS server trust bit and drops distrusted roots.
   - **On the disk:** one file, `/etc/tls/mozilla-roots.pem`, beside the directory's DER certificates. Its first lines say the source (URL and NSS version or CCADB date), the date it was made, and how many roots it holds. `fetch.rs` learns to read a PEM bundle as well as single DER files.
   - **Updatable without a rebuild:** replacing the file is enough, by `pkg` or by copying, since nothing is compiled in. A newer set is a new file with a new date.
   - **Which disks:** the full disk gets it, since it is about 150 roots and about 220 KB. Test disks keep only the tests' root: their fetches go to `taaj.test`, and their free space is tight.
   - **Limits to keep in mind:**
     - Mozilla's "distrust after" dates for some roots: certificates issued after them must fail, which needs the tool to keep the date and `tls` to check it.
     - Name constraints on a few roots.
     - No revocation (CRLite, OCSP) yet.
   - **Proof:**
     - a host test that the tool's output parses and its count matches the source;
     - a boot step on the full disk, offline, that checks a recorded real chain (for example a public site's, saved with its date) against the store.

## Order of work (each its own branch, documented as ever)

1. `libnsfb` on a TheTaaJ window (pixels, keys, pointer); NetSurf's
   libraries built with TheTaaJ's libc - host first, then on TheTaaJ.
2. `file:` pages: the engine laid out and drawn, scrolling, links.
3. `https:` through TheTaaJ's TLS; images through `image`. Done by
   k235-web-1: three C shims in libc over the crates, each host-tested -
   `taaj/tls.h` (the `tls` crate's client; the chain always checked up
   to `/etc/tls`'s certificates, for the host's name, with no call that
   skips it), `taaj/http.h` (the `http` crate's answer reader: chunks,
   lengths, gzip and deflate) and `taaj/image.h` (the `image` crate's
   PNG and JPEG, at most 8192 pixels a side and 16 megapixels) - and
   NetSurf's http/https fetcher and image/png, image/jpeg handler over
   them (`ports/netsurf/taaj-fetch.c`, `taaj-image.c`). A certificate
   refused is NetSurf's error page, never its "proceed anyway".
4. Fonts through `ttf`; text beyond ASCII. Done by k235-fonts-1: a C
   shim in libc over the `ttf` crate, host-tested - `taaj/font.h`: the
   built-in DejaVu Sans Mono and DejaVu Sans, then `/fonts`' faces and
   scripts (DejaVu Sans Mono's bold and oblique, Noto's CJK, Indian
   scripts and Thai), each read the first time it is wanted; bold and
   italic made from the regular face where there is none; a box for a
   character no font has; glyphs kept in a bounded cache, and measured
   as they are drawn - and NetSurf's framebuffer font back end over it
   (`ports/netsurf/taaj-font.c`, NETSURF_FB_FONTLIB `taaj`), the
   coverage blended onto the page by libnsfb's `nsfb_plot_glyph8`.
   k235-fonts-2 added the proportional families: DejaVu Sans's four
   faces in `/fonts/sans` and DejaVu Serif and Serif Bold in
   `/fonts/serif` (whole, from Ubuntu's fonts-dejavu 2.37;
   fonts/README.txt), offered by `taaj_fonts_load_family`. CSS's
   sans-serif (and the default, cursive and fantasy) is DejaVu Sans,
   serif DejaVu Serif, monospace DejaVu Sans Mono. Every NetSurf boot
   test's disk has `/fonts`, and each checks its text anti-aliased.
5. A boot test: a local page loaded, a link followed, the screen's
   pixels checked (as the GUI tests do).
