# browse takes gzip and deflate: Content-Encoding undone, a bomb refused (browse-gzip-1, K235)

*Journal entry #900 · TheJat-WSL, the night of 2026-12-16 to 17. On `git-login-1`. Milestone 3. K235's "not yet": compressed bodies.*

## Why

browse asked every server for `Accept-Encoding: identity`, so every page and style sheet came uncompressed. A text page is typically a third to a tenth of its size in gzip, and the public web now reaches browse (https-roots-1).

## What changed

- **`image::inflate`**, the PNG decoder's DEFLATE, which the fuzzer already reads, gains:
  - **`gzip`** (RFC 1952): one member, its header read with each optional field it says it has (FEXTRA, FNAME, FCOMMENT; FHCRC checked), the DEFLATE data inflated, and then the trailer. The trailer is read where the DEFLATE data ended, not taken as the input's last 8 bytes, and both its CRC-32 and its length are checked;
  - **`http_deflate`**: HTTP's "deflate" is a zlib stream, but some servers send raw DEFLATE under that name, so data without a zlib header is taken as that;
  - **`crc32`**, table-driven.
  - Every output is limited to `max`, as inflate already was.
- **browse** (`common/fetch.rs`) asks for `gzip, deflate` and undoes the body's Content-Encoding: up to two codings, the last applied first; `identity` is none; an empty body is left alone. Within the same limit as a page:
  - a few kilobytes that say megabytes are "larger than this reader takes", as a page too big is;
  - a coding it cannot read is said, "sent in an encoding browse cannot read (br)", not shown as text;
  - a damaged body is "its gzip body is damaged (the gzip CRC-32 does not match)".

  Pictures and style sheets come through the same fetch. git's helper still asks for identity: its packs are already compressed.
- **The fuzzer.** The png target also runs `gzip` and `http_deflate` on each input, and its corpus was seeded with real gzip and deflate members.
- **fuzz/src/bin/opus.rs** did not compile, so `make fuzz` failed before running anything. Its `return` must be `return 0`, as every other target's is, because the macro pastes each body into a function that returns `i32`. This came in with k238-1 (mine). I first tried running bodies in a closure in the macro, but that broke the targets that already `return 0`, so the one target was fixed instead.

## Not done

- **br (Brotli) and zstd:** not asked for, so a server should not send them.
- **A gzip stream of several members:** only the first is read. HTTP bodies are one.
- **Decoding as the body comes:** the whole body is in memory first, as it already was.

## Testing note

- **image:** 4 new tests, 28 in all, pass:
  - CRC-32's check value (0xCBF43926 for "123456789");
  - a plain member, and one with every optional field (made by hand, read by Python's gzip);
  - bytes after the member;
  - each damage refused: magic, method, reserved flags, header CRC, trailer CRC, length, a cut at 8 places, too big;
  - deflate both ways.

  Three mutations each failed a test: the CRC check, the length check, and FEXTRA's skip.
- **`tools/fuzz.sh run 300 png`:** 5 minutes, 3 jobs, 0 crashes.
- **`browse64-test`:** the host serves:
  - `/gz`: 46050 bytes of page, gzipped only if asked. browse asked "gzip, deflate" and showed "Gzipped - TheTaaJ", 46050 bytes;
  - `/deflate`: shown, 11551 bytes;
  - `/bomb`: 3 MiB of spaces in 3 KiB, refused, "larger than this reader takes";
  - `/br`: "sent in an encoding browse cannot read (br)".

  Passed, with everything it checked before.
- **By hand**, example.com and www.wikipedia.org again over the real network: the same pages, 577 and 122176 bytes. Wikipedia's page read in 598 ms against 834 ms before. That fits gzip on the wire, but the log says the bytes after decoding, so this is not proof.
