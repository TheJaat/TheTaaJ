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
| Shared libraries | no (K216) | - |
| OpenGL / a GPU for programs | no (K230) | - |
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
  path and an internal bitmap one: the bitmap one first, `ttf` next).
- Statically linked: needs no K216.

**Why not write one:** a CSS layout engine that renders the real web is
years of work; NetSurf is that work done, under the GPL 2 (a separate
program on TheTaaJ, its source in `ports/` with its licence, as `tcc`
is).

**Why not a modern engine first:** WebKit, Blink and Gecko are millions
of lines of C++, need shared libraries (K216), a JIT for JavaScript
(memory written and then run: TheTaaJ's loader refuses a segment both
writable and executable - W^X - and a JIT would need a way round it
that keeps that guarantee, a decision of its own),
and a GPU (K230). Step 2.

### Step 2, later: Servo's engine, after K216 and K230

When JavaScript is wanted: **Servo** (Rust; html5ever, Stylo, WebRender;
SpiderMonkey for scripts) over a WebKit or Chromium port:
- **safe:** the parsers and the style system are Rust - the parts of a
  browser where most of its memory bugs have been;
- **portable:** it builds wherever Rust's std does, which TheTaaJ has on
  both of its CPUs (J15);
- **modular:** it is a library (`libservo`) embedded by a small shell,
  as a TheTaaJ program would;
- it needs: K216 (shared libraries: SpiderMonkey alone is large), K230
  (WebRender draws with OpenGL; Mesa's software renderer first), and a
  decision on JIT memory (SpiderMonkey has an interpreter-only mode:
  that first, so W^X stays).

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
- **Downloads** are written only to a directory the user's file
  manager hands it (a capability), never to a path the page names.

## Measures, when step 1 runs

- A page's load and first paint, against `tlsget`'s fetch of the same
  page (the fetch's share and the layout's).
- Memory: the process's pages after a text page, an image-heavy page.
- Scrolling: frames per second on the CPU (K229's composition today).

## Before the port: TheTaaJ's own reader (browse-1)

`html` and `browse` (2026-12-09) read HTML and lay it out: the system's own pages (the site, help) need no 300k-line engine, and the port's layout can be compared with a known one. browse-2 added a CSS subset - type, class, id and descendant selectors; colour, background, font size and weight, margins and padding, display and width - and PNG and JPEG pictures through the `image` crate, with back and forward (docs/journal, browse-2). They do not replace step 1: floats, positioning, flex, custom properties and the rest of CSS are NetSurf's. browse-3 fetches pages over HTTP and HTTPS through the network service - its TCP as `tlsget` uses it, the `tls` crate for HTTPS (Ed25519 chains only, trusting /etc/tls) - within a size limit and a timeout, following up to five redirects, a fetched page's links, sheets and pictures joined with its address (`html::url`, RFC 3986); and sends simple forms by GET (text, password, hidden fields, a submit button). The browser's process gains TCP connections out (`uses net`), nothing else; POST, cookies, a cache and the public web's RSA/ECDSA chains are still to come (docs/journal, browse-3).

## Order of work (each its own branch, documented as ever)

1. `libnsfb` on a TheTaaJ window (pixels, keys, pointer); NetSurf's
   libraries built with TheTaaJ's libc - host first, then on TheTaaJ.
2. `file:` pages: the engine laid out and drawn, scrolling, links.
3. `https:` through TheTaaJ's TLS; images through `image`.
4. Fonts through `ttf`; text beyond ASCII.
5. A boot test: a local page loaded, a link followed, the screen's
   pixels checked (as the GUI tests do).
