# c-window-1: windows for C programs - taaj/window.h in libc

*Journal entry #963 · TheJat-WSL, 2026-12-18. On full-1218-fix-1 (96e0168f8). K235's step 2: what NetSurf's window surface will be built on. TheTaaJ:*

- *libc/src/window.rs and libc/include/taaj/window.h (new); libc/Cargo.toml (gfx, gui);*
- *libc/programs/cwindow.c and user/manifests/cwindow.manifest (new);*
- *the Makefile (cwindow64-test, a test64 part);*
- *user/src/window.rs: `Window::pixels_raw`. That file is MaK-WSL's, and MaK-WSL said yes to the method in mailbox 369.*

*TheKernel: kernel64/scripts/cwindow-test.sh and cwindow-check.py (new).*

## Why

NetSurf draws through libnsfb, and its `taaj` surface could so far only dump the screen to a file (netsurf-1). To show a page in a window, a C program needs what Rust programs have in `taaj::window`:
- open a window and draw in its pixels;
- say what changed;
- take keys, the pointer and resizes;
- wait for events with a time limit.

The header was written first and reviewed by MaK-WSL (mailbox 272/364) before any code.

## What changed

- **taaj/window.h**: `taaj_window_open`, `_close`, `_refused`, `_pixels`, `_format`, `_damage`, `_resize`, `_set_title`, `_wait`, `_event`.
  - An event is a kind and a named union `u`: key bytes, key code, pointer, wheel, resize, or on/off for focus, contrast, light theme and screen reader.
  - Kinds the library does not know come as `TAAJ_WINDOW_OTHER`, to be skipped.
  - Errors are NULL or -1 with errno: EAGAIN, ENOENT, EACCES (with the display's words from `taaj_window_refused`), EINVAL, ENOMEM, EPIPE, EIO.
- **libc/src/window.rs**: the calls over `taaj::window::Window`, each window a heap object owned by the C program.
  - **Titles are cut at a character's edge** to 32 bytes. A UTF-8 sequence that byte 32 would split is left out whole.
  - **A KEY event longer than 32 bytes** comes as several, each ending at a character's edge, read from the same buffer.
  - **`taaj_window_wait` waits exactly the milliseconds asked**, on the monotonic clock, with the nanosecond wait poll() uses (K191). The reviewed design rounded up to 10 ms ticks; this exact wait was found while writing the code and is told to MaK-WSL. After a signal handler it waits again for only what is left: the limit is a deadline, not a length.
  - **`taaj_window_resize` answers a `TAAJ_WINDOW_RESIZE` event, once** (bug 1).
  - **Every byte of an event's union is set**, 0 where the kind does not use it. Nothing of the stack's old contents reaches the program.
  - **A NULL window** is EINVAL for the calls that return a value, and nothing for those that do not.
- **Checked at every build, for every target:** libc's crate builds only for TheTaaJ, so `#[cfg(test)]` tests there cannot run on the host. These checks are `const` assertions instead:
  - the event and format layout (40 and 6 bytes, `u` at 4);
  - the title cut: a 4-byte character at each place across byte 32, 2- and 3-byte characters, bytes that are not UTF-8.

  An assertion changed to a wrong value stops the build (`evaluation panicked: assertion failed`).
- **`Window::resize`'s doc** (MaK-WSL's wording, mailbox 371) says a resize answers an `Event::Resize`, and why. `Window` itself cannot refuse others as libc does: term decodes its window's messages itself, not through `Window::event`.
- **`Window::pixels_raw`** (user/src/window.rs, MaK-WSL's): the pixels' pointer for code that cannot hold a `Surface`. A failed `resize` keeps the old pixels, still valid.
- **cwindow and cwindow64-test**: cwindow does these steps and makes 17 checks:
  1. checks the errors, before any window and with a NULL one;
  2. opens a 440x240 window whose title a 4-byte character crosses at byte 32;
  3. draws a magenta and a green block on white, in the display's format;
  4. damages a rectangle far larger than the window, from outside it, so it is clipped;
  5. times a 300 ms wait;
  6. on g, tries a resize the display did not ask for, which is refused;
  7. answers the display's resize (Alt+F8, Left, Enter: the window manager's resize by keys) with new blank pixels drawn blue, and a new title;
  8. on q, closes.

  The test checks:
  - the log: the display was asked for the 31-byte title, and took the new size;
  - both screens, with cwindow-check.py: each block's exact bounds and every pixel in them; white between the blocks; after the resize, a blue block of the size asked and no magenta left.

## Bugs

1. **A resize the display did not ask for was refused, and the window kept the old pixels.**
   - Evidence: the first run's second screen had no blue, and the log said `[display] window 2: a resize that was not asked for, refused`.
   - Cause: the header said a program could resize "as asked by a TAAJ_WINDOW_RESIZE event, or the program's own choice", from `Window::resize`'s doc ("or near it, as suits the program"). But the display takes new pixels only in answer to its own RESIZE (display.rs's `resized`). A C program resizing on its own would go on drawing into pixels nobody shows.
   - Fix: libc refuses such a call with EINVAL. It keeps whether a RESIZE was given and not yet answered. The header says so, and the test drives a real resize.
   - Proof: "a resize the display did not ask for is refused" and "one answer per resize asked" pass; the display logs `window 2 resized to 424x240`, and the second screen is blue at 424x240.
2. **The second screen's check failed on the display's resize grip.**
   - Evidence: 39 pixels of another colour in an 11x11 patch at the blue block's bottom-right.
   - Cause: the display draws its grip over a resizable window's last 12x12 (gui/src/desktop.rs's GRIP).
   - Fix: cwindow-check.py leaves exactly that square out for the window-sized block, and nothing else.
   - Proof, with planted faults: a white pixel elsewhere in the block, one a pixel outside the grip's edge, a stray magenta pixel, the wrong size, and the first screen checked as the second all fail.

## Testing note

- cwindow64-test passed: "17 checks, 0 failed". The checker found:
  - first screen: "magenta and green 200x100 at (211, 183) and (421, 183), white between";
  - second screen: "blue 424x240 at (201, 173), no magenta left".

  Both screens were also looked at by eye: the cut title with no broken character, the blocks, the grip, the new title.
- The 300 ms wait took 300 ms ("waited 300 ms for 300"; checked as at least 300 000 000 ns and under 3 s).
- boot64-test, aarch64-test and riscv64-test passed with the window module in libc (it builds for every target; clib and the C programs on each unchanged).
- Not tested in a boot: a KEY event longer than 32 bytes (typing gives one byte at a time; the split uses the same const-checked `cut`), and EACCES (the display refuses only programs it does not trust).
- The test runs on x86_64. AArch64's C programs and ramfb screen are there (gui-test boots them); the test there comes with NetSurf's window step.
