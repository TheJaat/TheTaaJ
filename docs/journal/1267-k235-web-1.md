# k235-web-1 (K235, step 3): NetSurf fetches http and https over TheTaaJ's own TCP and TLS, and shows PNG and JPEG by the image crate

*Journal entry · TheJat-WSL, 2026-12-23. On k235-window-1 (db1f1198a). TheTaaJ: tls, image and http (a `c` feature each: src/c.rs, tls/tests/c.rs; http's Reader::headers), libc (Cargo.toml, lib.rs, tls_trust.rs, include/taaj/tls.h, image.h, http.h), ports/netsurf (taaj-fetch.c, taaj-image.c, netsurf-taaj.patch, Makefile.config, UPSTREAM), tools/build-netsurf.sh, tools/unsafe-check.sh, user/manifests/netsurf.manifest, the Makefile (netsurf-web64-test, kernel64-test's lines for the three crates), docs/browser.md, docs/tier1-tests.md. TheKernel `k235-web-1`: kernel64/scripts/netsurf-web-test.sh, netsurf-web-host.py and netsurf-web-check.py (new). K235's third step, after k235-window-1 (NetSurf in a window).*

## Why

M8's manual test is "open a web page with images in the browser". NetSurf has drawn `file:` pages in a window since k235-window-1. It had no `http:` or `https:` (no curl) and showed only BMP and GIF. docs/browser.md decided how both come: a fetcher over TheTaaJ's own TCP and TLS, not libcurl, and PNG and JPEG through the `image` crate behind NetSurf's content handlers, not libpng or libjpeg. This branch does both. A C program could not reach TheTaaJ's TLS or the image decoders before, so it adds C names for them in libc, as c-window-1 added taaj/window.h.

## What changed

- **Three C APIs in libc**, each a `c` feature of its crate, so that its tests run on the host:
  - **`taaj/tls.h`** (tls/src/c.rs, and libc/src/tls_trust.rs for the two calls that need the machine). A TLS 1.3 client, bytes in and bytes out: the program has its own socket.
    - A trust: `taaj_tls_trust_new`, `_add` (one DER certificate; one this crate cannot read is refused and left out, the others kept), `_load` (every `*.der` file of a directory, in byte order; `TAAJ_TLS_TRUST_DIR` is `/etc/tls`), `_count`, `_free`.
    - A client: `taaj_tls_client(host, trust)` (the clock's time, 192 random bytes from the kernel) or `taaj_tls_client_with(host, trust, now, random)` for tests. Then `taaj_tls_receive`, `_output`, `_output_pending`, `_connected`, `_read`, `_write`, `_peer_closed`, `_close`, `_error` (why, in words), `_certificate_refused`, `_free`.
    - The server's chain is always checked up to the trust, at the time given, for the host's name (a DNS name, a wildcard's one label, or an IPv4 address). There is no call that skips the check; `Trust::Anyone` stays the crate's own tests'. The suite is `crypto::Chosen`, so the feature turns on `audited`.
    - A certificate refused ends the connection with the alert to the server, and taaj_tls_error starts "the server's certificate was refused: ".
  - **`taaj/http.h`** (http/src/c.rs). An HTTP/1.1 answer read as it comes, over `response::Reader`: chunks, a length, or until closed; a 1xx passed over; the head 16 KiB at most and the body at most the caller's limit.
    - Calls: `taaj_http_new(body_max)`, `_push` (1 whole, 0 more, -1 refused), `_end` (the connection closed), `_status`, `_header_count`, `_header`, `_find`, `_body`, `_error`, `_free`.
    - A body in gzip or deflate (Content-Encoding) is held until whole, then undone by the image crate's inflate, at most the same limit once undone. Its Content-Encoding and Content-Length are then left out of the headers given, since they no longer say what the body is. Another encoding, or two, is refused.
    - `response::Reader` gained `headers()`, the head's headers before the body is whole.
  - **`taaj/image.h`** (image/src/c.rs). `taaj_image_kind`, `taaj_image_decode(bytes, length, side_max, pixels_max, &reason)`, `_width`, `_height`, `_pixels` (RGBA), `_opaque`, `_free`.
    - **The limit:** at most `TAAJ_IMAGE_SIDE_MAX` (8192) pixels a side and `TAAJ_IMAGE_PIXELS_MAX` (16 megapixels, 64 MiB of RGBA) in all, whatever the caller asks (0, or more than these, is these). It is checked before memory is taken, by the decoders' own `Limits`, and again by the shim after decoding (width, height and the pixel count against the size said).
    - A broken file is NULL with a reason ("broken: not what its format says", "cut short", "larger than the limit", ...), never a crash.
  - libc/src/tls_trust.rs checks at every build that the header's numbers (192 random bytes, 8192, 16 << 20, the kinds 0, 1, 2) are the crates'.
  - libc.a grows from 3,488,348 to 3,752,808 bytes. C programs that do not call the new names do not grow: they link with `--gc-sections`.
- **NetSurf's fetcher** (ports/netsurf/taaj-fetch.c, copied by build-netsurf.sh to netsurf/content/fetchers/taaj_http.c) for `http:` and `https:`, in curl's place. The patch registers it in fetch.c under `WITH_TAAJ`, which Makefile.config sets with `NETSURF_USE_TAAJ := YES`.
  - Each fetch: the name looked up (getaddrinfo: /etc/hosts, then the name server), a TCP connection made non-blocking, for https a TLS client for the host with /etc/tls's certificates (read at the first https fetch, and said: `[netsurf] https: N certificate(s) trusted, from /etc/tls`), then the request.
  - The request is GET, or POST of a form NetSurf encoded. It sends Host (with the port when not the default), NetSurf's User-Agent, `Accept-Encoding: gzip, deflate`, `Connection: close`, the cookies urldb gives, and NetSurf's own headers (If-None-Match and the like).
  - The answer goes to taaj/http.h. Its head goes to NetSurf's llcache as FETCH_HEADERs (Set-Cookie to `fetch_set_cookie`), a 3xx with a Location as FETCH_REDIRECT (llcache follows it), a 304 as FETCH_NOTMODIFIED, and the body as FETCH_DATA, at most 16 pieces of 16 KiB a poll. The whole answer is FETCH_FINISHED.
  - Anything that fails is FETCH_ERROR with the reason in words, which NetSurf shows on its error page (about:query/fetcherror). A refused certificate is shown that way too, not as FETCH_CERT_ERR, whose page offers "proceed anyway". There is nothing to proceed with.
  - Each end is said: `[netsurf] fetched URL: STATUS, N bytes` (or `, to LOCATION`), `[netsurf] fetch of URL failed: REASON`.
  - Limits: one connection a fetch; connect and the name's lookup wait in libc (connect has no EINPROGRESS); a body at most 32 MiB once undone; nothing coming for 30 seconds fails the fetch; a multipart form (a file upload) is refused, said so.
- **NetSurf's PNG and JPEG** (ports/netsurf/taaj-image.c, copied to netsurf/content/handlers/image/taaj_image.c, registered by image.c under `WITH_TAAJ`). It handles image/png, image/x-png, image/jpeg, image/jpg and image/pjpeg.
  - A picture is decoded once, when all of it has come, into the NetSurf bitmap it is drawn from (R8G8B8A8, not premultiplied, opaque when every alpha is 255).
  - A picture refused is an error for that content only. The page shows it as broken and goes on; `[netsurf] picture URL refused: REASON` is said.
  - Makefile.config still says no curl, OpenSSL, libpng or libjpeg.
- **`user/manifests/netsurf.manifest`** gets `uses net`, as browse's has. `cd servicefile && cargo test --release` passes (52, 4 and 0), and so does `make user-files-check`.
- **`make netsurf-web64-test`** (TheKernel's netsurf-web-test.sh, netsurf-web-host.py, netsurf-web-check.py) is in test64, after netsurf-window64-test. It is described under Testing note.
- kernel64-test runs `http` and `tls` with `--features c` (tls with `audited,c`) and `image` with `--features c`. tools/unsafe-check.sh lints the three crates with `c`.

## Bugs

1. **The status was lost at the connection's end** (found by the host tests, before any push).
   - Evidence: an answer whose body ends when the connection closes (HTTP/1.0, no length) gave status 0 after `taaj_http_end`. `end` takes the reader out to call its `finish`, and the status was read from the reader.
   - Fix: the status is kept when the head comes.
   - Proof: `a_length_chunks_and_until_closed` passes for every piece size.
2. **The pixel limit's exact edge was not tested** (found by mutants).
   - Evidence: changing `Limits::check` to let one pixel past the limit (`> self.pixels + 1`) passed every test of the image crate, the shim's included. The shim's own check after decoding refused it, but only after the memory was taken.
   - Fix: `sizes_are_bounded` checks `Limits::check` at both edges (1000 pixels of 1000 taken, 1001 refused; a side one past refused).
   - Proof: the mutant is now caught (the table below).
3. **Two new warnings in NetSurf's build** (found by comparing the build log with step 2's).
   - Evidence: `no previous prototype for function 'fetch_taaj_register'` and `... 'nstaajimage_init'` (-Wmissing-prototypes).
   - Fix: each declared before its definition.
   - Proof: the log has no warning from taaj_http.c or taaj_image.c. It has 212 warning lines against step 2's 210; the two more are the `unknown warning option '-Wimplicit-fallthrough=3'` line that every NetSurf compile prints, once for each of the two new files.
4. **No libc gaps** beyond the limit already written in sockets.rs: connect waits (no EINPROGRESS), so a server that does not answer holds NetSurf's window until the connection fails. Everything else the fetcher needs was there: getaddrinfo with /etc/hosts, fcntl's O_NONBLOCK, send with MSG_NOSIGNAL, recv's EAGAIN, clock_gettime.

## Tests

On the host, 2026-12-23 (no boot in this session; the boot test is for the tester):

| What | Result |
|---|---|
| `cd tls && cargo test --features audited,c` | 37 + 6 (tests/c.rs) + 6 (openssl.rs) pass. tests/c.rs: a trust takes only certificates it reads (garbage, empty, a P-521 root and a cut one refused); a client only for a name; a whole conversation through the C calls with output taken 1, 7, 100 and 16384 bytes at a time; eight certificates that will not do (other.test, a wildcard two labels deep, another address, an untrusted root, no intermediate, an empty trust, an expired leaf, a time before the leaf's) each refused with its words and taaj_tls_certificate_refused 1; a broken server is not a certificate fault; and over TCP to `openssl s_server` with the ECDSA chain: taaj.test connects and reads a page, wrong.test is refused "not for this name" |
| `cd http && cargo test --features c` | 32 pass (4 new): lengths, chunks, until closed and a 100 first, pushed 1 to 65536 bytes at a time; the head before the body; gzip and deflate undone (Content-Encoding and Content-Length then left out), larger than the limit once undone refused, a broken gzip, `br` and two encodings refused; cut short, not HTTP, too long a body, bad chunks and a 40 KB head refused |
| `cd image && cargo test --release --features c` | 31 pass (3 new): a PNG through the C calls exactly the test file's pixels, a JPEG exactly jpeg::decode's; every cut of three files refused and the first 200 bytes each flipped three ways without a panic; the limits held, clamped, and at their edges; PNG headers saying 8193 x 1, 4097 x 4097 and 2^32-1 square refused "larger than the limit" before decoding |
| the C calls over TCP to netsurf-web-host.py with a CA and leaf made by the test's own openssl lines (a scratch program over the three crates, not kept) | web.taaj.test: /start 302, /page.html 365 bytes from 240 in gzip, the PNG 160 x 120 #e01a7a, the chunked JPEG whole (1122 bytes) and decoded 37 x 29, huge.png refused for its size; wrong.taaj.test refused "not for this name", and the server logged `TLS-FAILED SSLV3_ALERT_BAD_CERTIFICATE`; the same page over http |
| `make libc64`, `make cprogs64` | built; the 35 new names in libc.a (nm); every C program links as before |
| the three headers with the host's cc (`-std=c11 -Wall -Wextra -Werror -pedantic`) and c++ (`-std=c++17`) | no warning |
| `make netsurf64` | built, 3,505,360 bytes, no home directory in its strings; no warning from the two new files (bug 3) |
| `make netsurf-input-test` | `11167 checks, 0 failed`, as before |
| clippy's undocumented_unsafe_blocks and missing_safety_doc on tls, image and http (`--features c`) and on libc | none |
| netsurf-web-test.sh with a stub qemu-boot.sh (a Python stand-in for the machine that fetches from the real netsurf-web-host.py, over the test's real certificates, and draws the screens) | passes. It fails with its own reason when: the PNG is missing (`no #e01a7a pixels`), the JPEG's pixels are inverted (`the JPEG is not below the PNG`), the wrong name is fetched anyway (`NetSurf did not refuse the certificate for wrong.taaj.test`), gzip is not asked for, and the broken PNG is not refused. The disk it made has only /etc/tls/netsurf-web-test-ca.der in /etc/tls |
| `cd servicefile && cargo test --release`, `make user-files-check` | pass |

Mutants, each applied alone and the crate's tests run (`tests/c.rs` for tls; the `c::` tests for image and http, and image's whole suite for its `Limits` mutants). All 17 are caught:

| Check | Mutant |
|---|---|
| the certificate | taaj_tls_receive answers 0 for a refused connection |
| the certificate | Anchors::check takes a chain that reaches no anchor (`if anchored \|\| true`) |
| the certificate | the leaf's validity not checked |
| the certificate | taaj_tls_certificate_refused misses UnknownCa |
| the certificate | a trust takes bytes that are not a certificate |
| the certificate | taaj_tls_error stays NULL after a fault |
| the host name | names_host not asked |
| the host name | the client checks a fixed name, not the host given |
| the host name | a wildcard matches any depth |
| the image bounds | a side above 8192 not cut to it |
| the image bounds | pixels above 16 megapixels not cut to it |
| the image bounds | Limits::check lets a side one past |
| the image bounds | Limits::check lets a pixel past (caught only after bug 2's fix) |
| the image bounds | the shim's own check after decoding off by one |
| the image bounds | a broken file's reason not given |
| the body bound | a coded body undone without the limit |
| the body bound | Content-Length kept after undoing |

Not tested here: anything in a boot. The fetcher and the content handler are NetSurf's C and run only on TheTaaJ, so the boot test is their test. What the shims do for them is tested above.

## Testing note

- **Automated:**
  - The host tests: `make kernel64-test` runs them, or by hand `cd tls && cargo test --features audited,c` (after `make crypto-c-host`), `cd http && cargo test --features c`, `cd image && cargo test --release --features c`.
  - `make netsurf-web64-test` (one boot, x86_64, a minute or two; needs openssl on the host). The script:
    - makes a test CA (P-256) and under it a leaf for web.taaj.test, in the log's `.work` directory, valid from yesterday to the day after tomorrow;
    - makes a new 16 MiB disk with /bin/netsurf, /share/netsurf, /etc/hosts (web.taaj.test and wrong.taaj.test are 10.0.2.2) and the CA as /etc/tls/netsurf-web-test-ca.der, on that disk only;
    - starts netsurf-web-host.py: HTTP, and HTTPS with the leaf, TLS 1.3 only.
    - It then types three runs in the terminal, each closed by Alt+F4:
      1. `netsurf -w 640 -h 480 http://10.0.2.2:PORT/start`: the 302 to /page.html followed; the page sent in gzip and undone (NetSurf's byte count must be the page's whole size); the PNG and the chunked JPEG fetched; the broken PNG refused and the 9000 x 9000 one refused "larger than the limit". On the screen, the PNG solid 160 x 120 #e01a7a and the JPEG just below it, within a mean of 8 levels of libjpeg's pixels (image/testdata/base444.rgb).
      2. `netsurf -w 640 -h 480 https://web.taaj.test:PORT/start`: `[netsurf] https: 1 certificate(s) trusted, from /etc/tls`, the same fetches over TLS 1.3 (the server's log: `https GET /pink.png web.taaj.test:PORT`), and the same pixels.
      3. `netsurf -w 640 -h 480 https://wrong.taaj.test:PORT/start`: `[netsurf] fetch of ... failed: the server's certificate was refused: a certificate that is not good, or not for this name`. The server logs a TLS failure and no request under that name, and no pixel of the PNG is on the screen (NetSurf's error page is there instead).
    - It prints `netsurf-web-test: a PNG and a JPEG fetched and shown over http and https (the test CA trusted, gzip, chunks, a redirect), two bad pictures refused, and a certificate for another name refused`.
    - On a failure it names the first check that failed. The screens are `build/netsurf-web64.log.1.ppm` to `.3c.ppm`, the server's log is `.host`, the certificates are in `.work`.
  - netsurf64-test and netsurf-window64-test must still pass: nothing they use changed, but NetSurf was built again.
- **By hand** (`NETSURF=1 make run64`, or `make run64` once `make netsurf64` has run; the run disk has Mozilla's roots in /etc/tls):
  1. `netsurf https://example.com/` in a terminal: the page, over TLS 1.3, its chain checked up to a public root.
  2. A page with pictures (for example `https://www.netsurf-browser.org/`): its PNGs and JPEGs drawn. A picture in a format not handled (WebP, SVG) is left out.
  3. `netsurf https://wrong.host.badssl.com/` (a certificate for another name) and `https://untrusted-root.badssl.com/`: NetSurf's error page with the reason, and no way past it. (If a server there speaks only TLS 1.2, the reason is that instead: this client speaks TLS 1.3 only.)
  4. A link to another site, and the back button: both fetched.
- **Known limits:**
  - connect waits in libc: a server that does not answer holds the window until the connection fails.
  - One connection a fetch, no keep-alive.
  - No multipart forms (file uploads).
  - No WebP, SVG or JPEG XL.
  - US layout only and no text beyond ASCII typed (step 4: fonts through `ttf`).
  - No HSTS store; no revocation checking, as for browse.
