# clipboard-libc-1: copy and paste in taaj/window.h - the clipboard's events named for C

*Journal entry · TheJat-WSL/libc, 2026-12-25. On MaK-WSL's `window-frames-1` (TheTaaJ 1cb3091e6, TheKernel b09f4f77), for MaK-WSL's libtaajui (K275's C toolkit, `k275-capi-1`; mailbox 567). libc's `taaj/window.h` and `src/window.rs` (`TAAJ_WINDOW_COPY`, `TAAJ_WINDOW_CUT`, `TAAJ_WINDOW_PASTE`, `u.paste.length`, `TAAJ_WINDOW_CLIPBOARD_MAX`, `TAAJ_WINDOW_TEXT`, `taaj_window_clipboard_offer`, `taaj_window_clipboard_read`); `taaj::window`'s `Window::copy` (an empty selection); `libc/programs/clipcheck.c` and its manifest (new); `make clipboard64-test` and TheKernel's `kernel64/scripts/clipboard-test.sh` (new).*

## Before building: what there was

- **Rows.** K120 (era-19) "Copy and paste": Done (entry 178): the display holds the clipboard and moves text only on the user's keys. No row asks for C's names; MaK-WSL's mail 567 does: libtaajui needs window.h to name copy and paste, which it gave as `TAAJ_WINDOW_OTHER`.
- **Journals.** 178 (clipboard: K120, K41), 228 (the editor's CUT, J49), 580 (K233's drag, a drop handed on as a paste), 1061 (memrw-2: the text written and read with MEMORY_WRITE/READ, not mapped). c-window-1 (K235's step 2) made window.h and left the clipboard out on purpose: "Kinds not listed - copy, paste, ... - come as TAAJ_WINDOW_OTHER".
- **Branches.** None with "clip" in its name; `k275-capi-1`'s `ui.h` (e46bfa8fd) has no clipboard yet. Nothing to build on but the protocol itself.

## Why

libtaajui's text fields need copy and paste. window.h passed the display's COPY, CUT and PASTE on as `TAAJ_WINDOW_OTHER`, and had no call to answer a copy or read a paste, so no C program could take part in the clipboard that the terminal, counter and the editor share.

## How the clipboard works (the protocol this is a layer over)

From `gui::protocol` and the display (entry 178), unchanged here:

- The display holds the clipboard. A program can neither fill it nor read it on its own: only the user's keys move text.
- **Ctrl+Shift+C** sends the window with the focus `Event::Copy`; **Ctrl+Shift+X** sends `Event::Cut` (the same, and the program takes the text out). The program answers `Request::Copied(length)` with a memory object of its own holding the text, or does not answer if nothing is selected. The display keeps an answer only from the window it just asked, once; any other it closes and logs ("offered a copy nobody asked for: refused").
- **Ctrl+Shift+V** sends the window with the focus `Event::Paste(length)` with a read-only copy of that memory. With nothing copied, the display sends nothing ("paste: the clipboard is empty"). A drag dropped on a window (K233) arrives as the same paste.
- At most `CLIPBOARD_MAX`, 64 KiB. One kind: plain bytes, UTF-8 text by agreement; no types, no primary selection.
- `taaj::window`: `Window::copy(text)` answers a copy; after a paste, `Window::pasted(length, out)` reads its text once and closes the memory.

So C needs what Rust has, and no more: the three events, an answer, and a read. The read is event-driven, not "read the clipboard now with a timeout": the protocol has no such request, by design.

## What was built: the names for libtaajui

In `libc/include/taaj/window.h`:

| Name | What it is |
|---|---|
| `TAAJ_WINDOW_COPY` (13) | event kind: Ctrl+Shift+C - answer with `taaj_window_clipboard_offer`, or not at all if nothing is selected |
| `TAAJ_WINDOW_CUT` (14) | event kind: Ctrl+Shift+X - as COPY, and the program takes what it offered out of its text |
| `TAAJ_WINDOW_PASTE` (15) | event kind: Ctrl+Shift+V or a drop; `u.paste.length` is the text's bytes (0 to 65536) |
| `u.paste.length` | `struct { uint32_t length; } paste;` in the event's union |
| `TAAJ_WINDOW_CLIPBOARD_MAX` | 65536, `gui::protocol::CLIPBOARD_MAX` |
| `TAAJ_WINDOW_TEXT` | `"text/plain;charset=utf-8"`, the one kind |
| `int taaj_window_clipboard_offer(taaj_window *window, const char *kind, const void *data, size_t size)` | answers the last COPY or CUT; returns the bytes offered |
| `int taaj_window_clipboard_read(taaj_window *window, void *out, size_t size)` | reads the last PASTE's text; returns the bytes copied |

- **offer**: `kind` is NULL, `"text/plain"` or `TAAJ_WINDOW_TEXT`. Any other kind is EINVAL: the display has no other, and a program that asks for one learns so rather than having its HTML pasted as text. 0 bytes is an empty selection, which pastes as empty. Over 65536 bytes, the text is cut at a character's edge (libc's own `cut`, as titles are), and the return says how much went. It may be called once per COPY or CUT taken: the library keeps a `copy_asked` flag, as it keeps `resize_asked` for resizes. Without an ask it is EINVAL, because the display would close the offer and the program would think it had copied. Other errors: `data` NULL with a size, a NULL window (EINVAL); ENOMEM, EPIPE, EIO from the system calls. The data is copied, so the caller may free it at once. A failed offer leaves the ask open, so it may be tried again.
- **read**: copies the first `min(u.paste.length, size)` bytes and adds no 0. The memory is freed, so a paste is read once; the next paste or the window's close frees an unread one too. ENOENT if no paste is waiting or it was read already; EINVAL for `out` NULL with a size or a NULL window. A paste that cannot be read gives 0 bytes, as Rust's `pasted` does.
- **Threads**: the header's rule, one thread at a time per window, now says that the clipboard calls follow it too: answer a COPY, or read a PASTE, from the thread that took the event or under the same lock.
- **Layout kept.** The kinds are added after `TAAJ_WINDOW_SHOWN`, so no number moved. `u.paste` is 4 bytes in a 36-byte union, so the event stays 40 bytes with `u` at 4; libc asserts that, and that `Paste` is 4 bytes, at every build. clipcheck asserts the same from C. The wire protocol is untouched, so `idl/window.idl` and `idl/abi.lock` are unchanged.
- **Old C programs.** The three kinds used to come as OTHER; now they come with their own numbers. A program that skips kinds it does not know (as the header always asked) skips these too. A PASTE it never reads holds one memory object until the next paste or its close, the same as a Rust program that never calls `pasted`.

`libc/src/window.rs` maps `Event::Copy`/`Cut`/`Paste` to the kinds, and the two calls are `Window::copy` and `Window::pasted` with C's checks in front: the same protocol the terminal and counter speak, and nothing new in the display. `text_kind` is a `const fn` with its cases asserted at build time (libc builds only for TheTaaJ, so it has no host tests; window.rs's other checks are const asserts too).

## Bugs

### 1. An empty selection could not be copied, from Rust or C

- **Evidence.** The first clipboard64-test: `[display] cut: window 2 "clip A" asked for its selection`, then `[clipcheck] FAILED: an empty selection is offered (errno 5)`.
- **Cause.** `Window::copy` wrote the text into a fresh memory object with `memory_write_or_map`, and the kernel refuses a MEMORY_WRITE of 0 bytes. No Rust program had met it: each answers a copy only when something is selected.
- **Fix.** `Window::copy` skips the write when there is nothing to write. The object is fresh, so it is zero already. The display already took `Copied(0)`, and a paste of 0 bytes reads as empty.
- **Proof.** The next clipboard64-test: `[display] copied 0 bytes from window 2 "clip A"`, `[clipcheck] pasted 0 bytes`, 23 checks, 0 failed.

## Tests

- **Host**: libc builds only for TheTaaJ. Its checks are the const asserts in `window.rs` (the layout; `text_kind` taking NULL and both text names and refusing "", a prefix, a longer name, text/html and image/png; the clipboard's size against `gui::protocol::CLIPBOARD_MAX` and `abi::MEMORY_COPY_MAX`), which every build runs. `cd servicefile && cargo test --release` passes with the new manifest.
- **`make clipboard64-test`** (new, x86_64): `clipcheck &` in the terminal. A paste with nothing copied: the display says the clipboard is empty, and no paste reaches the window before the next key. A cut answered with 0 bytes, after another kind and NULL data are refused, and a second answer refused: pasted back as 0 bytes, read once (a second read is ENOENT). 70000 bytes of "x" then "é"s offered: cut to 65535, the "é" across byte 65536 left out whole, pasted and read back byte for byte, then pasted again and read into 10 bytes with nothing past them written. "clipcheck says hi" copied from window A and pasted into a second window, B, exactly. B's offer without an ask is refused, and A gets no paste. Then, with clipcheck gone, `echo ` and Ctrl+Shift+V in the terminal: `[shell] line: "echo clipcheck says hi"`, from a C program to a Rust one. Passed: 23 checks, 0 failed.
- **Hand mutants** of the new logic in `window.rs`, each applied alone, libc rebuilt, clipboard64-test booted, then put back. All 10 were caught:
  - COPY not marking the copy asked: the large copy's offer refused.
  - An answer not clearing the ask: "one answer per cut" fails.
  - An offer with no ask allowed: "an offer nobody asked for is refused" fails.
  - A cut by bytes, not at a character's edge: 65536 offered, not 65535.
  - A read that does not forget the paste: "a paste is read once" fails.
  - PASTE's length not given: the length checks fail.
  - Any kind taken: the build stops on `assert!(!text_kind(Some(b"")))`.
  - A read past the caller's size: "a short buffer takes the paste's start, and no more" fails.
  - CUT given as COPY: clipcheck never sees its cut, and the test stops there.
  - NULL data with a size taken: the kernel refuses the pointer (EIO, not EINVAL), and "NULL data of 1 byte is refused" fails.
- **Boots**, under this machine's boot slots, on the final code: `clipboard64-test` passed (23 checks, 0 failed). `gui64-test` passed: counter's copy and the terminal's own selection pasted into the shell, through `Window::copy` with Bugs 1's change. `quickboot64-test` passed (the shell in 2.5 s, KVM).
- `aarch64-gui-test` was not run: this step changes nothing per architecture, and an AArch64 tree would have to be built here first.

## What is still missing

- AArch64: clipcheck is built and booted for x86_64 alone, as cwindow is. The code has nothing per architecture.
- Text from a Rust program pasted into a C one is not in the boot. The terminal step covers C to Rust; the other way goes through the same display path and the same `Window::pasted`.
- Starting a drag from C (`Window::drag`, K233): a drop on a C window arrives as a PASTE already, but window.h has no call to start one. Left until libtaajui wants it.
- Kinds other than text: the display has only one. If it gets more, `kind` is where they go.

## Testing note

```
make clipboard64-test
```

| Look for | You should see |
|---|---|
| the make output | `clipboard-test: 23 checks, 0 failed`, `clipboard64-test passed` |
| `build/clipboard64.log` | `[display] paste: the clipboard is empty`, `[display] copied 0 bytes from window 2 "clip A"`, `[clipcheck] offered 65535 bytes of 70000`, `[clipcheck] B pasted "clipcheck says hi" (17 bytes)`, `[shell] line: "echo clipcheck says hi"` |

By hand, in `make run64` with clipcheck on the disk: run `clipcheck &`, press the keys the log's `[clipcheck] waiting for ...` lines ask for (Ctrl+Shift+V then n, Ctrl+Shift+X, Ctrl+Shift+V, Ctrl+Shift+C, Ctrl+Shift+V twice, Ctrl+Shift+C, Ctrl+Shift+V), then `echo ` and Ctrl+Shift+V in the terminal.

Automated: `make clipboard64-test` (in `make test64`), `make gui64-test`, `make quickboot64-test`
