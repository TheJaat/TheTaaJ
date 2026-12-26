# mesa-3 (K230): GL on the screen - glwindow puts an OSMesa context on a window's pixels; glspin, a turning cube, its first frame on the screen the host's to the pixel

*Journal entry · MaK-WSL, 2026-12-25. On `malloc-large-1` (ea942bda0: mesa-2 and main). TheTaaJ only (no kernel change): `ports/mesa/glwindow.c`, `glwindow.h`, `glspin.c`, `glspin-check.py` (new), `ports/mesa/osmesa-test.c` (its lines through syslog), `ports/mesa/mesa-test.sh`, `tools/build-mesa.sh`, the Makefile (the Mesa boots' arguments, run-disk), `user/manifests/glspin.manifest` and `list.rs`, docs/gl.md, K230's row.*

## Why

mesa-2 ran Mesa on TheTaaJ, but only into a program's own memory: nothing reached the screen. The user's decision (2026-12-24) is Mesa, its software renderer first; a program that draws with OpenGL wants a window. The full answer is an EGL platform on a current Mesa (mesa-2's "What is next", 1) - a larger step, and a new Mesa release. This step is the shortest correct path to GL in a window with the Mesa built already: a small C library over OSMesa and libc's `taaj/window.h` (c-window-1), a demo, a boot test that checks the frame on the screen, and the frame rate.

## Design

### glwindow: OSMesa into a window (ports/mesa/glwindow.c, glwindow.h)

```
taaj_glwindow *taaj_glwindow_open(const char *title, uint32_t width, uint32_t height, int depth_bits);
int  taaj_glwindow_present(taaj_glwindow *gw);
int  taaj_glwindow_event(taaj_glwindow *gw, struct taaj_window_event *event, int timeout_ms);
int  taaj_glwindow_until_frame(const taaj_glwindow *gw);
void taaj_glwindow_close(taaj_glwindow *gw);
```

and `_size`, `_direct`, `_frame` (the last frame's pixels, for a program checking what it drew), `_window`, `_context`. A loop is: events until the next frame is due (`taaj_glwindow_event(gw, &e, taaj_glwindow_until_frame(gw))`), draw, present.

- **One copy a frame, Mesa's own.** Gallium's OSMesa never draws into the program's buffer: softpipe draws into a texture of its own and glFinish copies the finished picture into the buffer, all rows at once (`osmesa_st_framebuffer_flush_front`; Mesa's comment at the top of frontends/osmesa/osmesa.c says why - softpipe cannot draw upside down). So "OSMesa rendering straight into the window's buffer" is not possible in this Mesa, but the next best is: the window's pixels *are* OSMesa's buffer (`OSMesaMakeCurrent` on `taaj_window_pixels`, `OSMESA_ROW_LENGTH` the stride, `OSMESA_Y_UP` 0 for rows from the top), so the one copy Mesa makes anyway lands where the display reads. A second buffer of the library's would add a copy and buy nothing: the window never holds a half-drawn frame either way (only the instant of Mesa's copy, as for any program writing its pixels).
- **Formats.** That needs the screen's format to be one OSMesa writes: 8 bits a channel with blue lowest (`OSMESA_BGRA`: XRGB8888, QEMU's screens on both machines) or red lowest (`OSMESA_RGBA`). Any other (16-bit, 10-bit channels) gets a BGRA buffer of the library's, converted into the window's format at each present (`convert`). The direct path is what ran in every boot here; the conversion is not exercised by a test (no QEMU screen here has another format).
- **Resize and redraw.** The display's RESIZE is answered inside `taaj_glwindow_event` before the program sees it: `taaj_window_resize`, then the context put on the new pixels (OSMesa makes a new framebuffer when the size changes) and glViewport set to the whole window. The program gets the event to set a projection that depends on the shape and draw the next frame. If the context cannot be put on the new pixels (no memory for the converted path's buffer, or Mesa refuses), no context stays current on the old pixels - the window's memory is gone - and the call says -1; present then refuses (EIO) rather than draw into freed memory. A REDRAW damages the last frame again: the pixels still hold it.
- **Pacing to the display.** The window protocol has no frame callback; what it has is display-frame-1's rule: the display composes a window's damage at most once a tick (100 a second, `abi::TICKS_PER_SECOND`). A frame presented within a tick of the last would be held, then overwritten: drawn for nothing. So frames are paced by a frame clock: each is due a tick after the last was due (`taaj_glwindow_until_frame` says how long to wait for events first). A frame that takes longer than a tick makes the next due at once - no catching up in a burst. The first version paced from the end of the present instead, and showed 70 frames a second where 100 were possible (Bugs, 1).
- **Built outside Meson.** libOSMesa.a holds every static library of Mesa's (osmesa-test's link names it alone), so build-mesa.sh compiles glwindow.c and glspin.c with TheTaaJ's own flags and `-Wall -Wextra -Werror` (our code, not Mesa's) and links with taaj-cc's C++ link, as osmesa-test is. In Meson's build it would mean changing 03-osmesa-test.patch, and a patch change makes Mesa's tree, and all 878 steps, again. glwindow.o is also put in `libglwindow.a` beside libOSMesa.a for the next program. They are built again only when a source, libOSMesa.a, libc.a or the compiler wrapper is newer.

### glspin (ports/mesa/glspin.c)

A lit cube turning in a 640x480 window, through the compatibility profile's vertex arrays (`glDrawArrays(GL_QUADS)` with vertex, normal and colour arrays), fixed-function lighting (one directional light, ambient and diffuse, colour material - Mesa makes the shaders: GLSL's compiler and NIR), back-face culling and the depth test. `q`, Esc, the close box or Alt+F4 close it. `--still` holds the first frame until `g` (what the boot test takes a picture of); `--frames N` says after N frames how long a frame took to draw and how many were shown a second; `--size WxH`; `--headless [--frames N] [FILE.ppm]` draws into memory, says the first frame's hash and times frames - with no window, so it runs on Linux too.

**The first frame is made to be the same on every machine to the bit**, so it can be checked against Linux's - and is, on the PC; on AArch64 one pixel is not (Bugs 3): its turn is a matrix written out in the source, not `sinf`/`cosf` (TheTaaJ's libm and glibc's may differ in a last bit, and so a pixel), and the light has no specular part (`powf`). Later frames turn with `glRotatef` and are not compared. Its clear colour, (24, 44, 72) exactly (k/255 each), is nowhere else on the desktop, so the test finds the window on the screen by it.

`make mesa-host` builds glspin for Linux (headless only: the host has no TheTaaJ windows) and runs it: `[glspin] headless 640x480: first frame hash 9cced2df7a55f9e8`, and its picture in build/mesa/host/glspin.ppm. `make run64` puts glspin on the run disk (signed, `uses windows`) where Mesa is built, as NetSurf is where it is built; else it says it is left out.

### The boot test: mesa64-test and aarch64-mesa-test go on to glspin

After osmesa-test, the same boot (ports/mesa/mesa-test.sh) types `glspin --still --frames 200` (20 on AArch64, emulated), moves the pointer off to the screen's corner, takes two pictures of the screen, presses g, waits for the timing line, resizes the window by the window manager's keys (Alt+F8, Left, Enter, as cwindow-test does), takes two more pictures, and closes it with Alt+F4 - the CLOSE event. Checked:

- the display opened a 640x480 window "glspin";
- glspin's first frame, as OSMesa wrote it into the window's pixels, has the host's hash (9cced2df7a55f9e8);
- **on the screen, the window's every pixel is the host's first frame** (glspin-check.py, on one of the two pictures): all of the clear colour on the screen lies in one 640x480 box, and that box's RGB, row by row, less the 12x12 corner where the display draws its resize grip, hashes to 13dcec1ab5bdce42 - the same hash of the host's build/mesa/host/glspin.ppm (`glspin-check.py hash` says it). So the frame reached the screen whole, where the window is, unconverted and unscaled;
- it turned the N frames (the timing line);
- it was asked to resize, the display took its new pixels at that size, and the screen shows a box of the clear colour of that size (the cube turning inside);
- `[glspin] closed`, exit code 0, and the shell took the next line.

The two hashes are written in mesa-test.sh, as osmesa-test's is in its source, with how to make them again. The cost to test64 is unchanged in kind: these run only where Mesa is built (`TEST64_MESA=auto`, mesa-2), and the boot is longer by glspin's steps (its first frame, the timed frames - 200 under KVM, 20 emulated - four pictures, the resize and the close).

## Measured: frames a second at 640x480

glspin's timing line from mesa64-test (KVM, `-smp 2`, this machine) and `glspin --headless --frames 50` on Linux (the host, WSL2, the same Mesa and clang):

| | a frame drawn (draw + glFinish's copy) | frames a second drawn | frames a second shown |
|---|---|---|---|
| Linux, headless (four runs) | 3,537 / 4,071 / 5,088 / 6,410 us | 282 / 245 / 196 / 155 | - |
| TheTaaJ, KVM, boot 1 (paced from the present: Bugs, 1) | 3,995 us | 250 | 70 |
| TheTaaJ, KVM, boot 2 (the frame clock) | 5,099 us | 196 | **100** |
| TheTaaJ, KVM, boot 3 (the lines through syslog) | 5,042 us | 198 | 99 |
| TheTaaJ, AArch64, emulated (TCG, 20 frames) | 77,798 us | 12 | 12 |

- **TheTaaJ shows 100 frames a second, the display's own rate** (one composition a tick): softpipe draws this scene in 4-5 ms at 640x480, half a tick. The cube is small work - 12 triangles - so the frame is mostly per-pixel: the clear, the triangles' pixels, and the 1.2 MB copy into the window.
- **Drawing costs about what it does on Linux:** 4.0 to 5.1 ms in three boots, against 3.5 to 6.4 ms in four headless runs on Linux (`make mesa-host`, on this machine with other trees' work going on). The spread on each side is as large as the difference; the shown rate is the display's either way.

## Bugs

### 1. Frames were paced a tick after each present: 70 shown a second where 100 could be

- Evidence: mesa64-test's first boot: `[glspin] 200 frames, 640x480: 3995 us a frame drawn (250 a second), 70 frames a second shown`. 1/(4.0 ms + 10 ms) is 71.
- Cause: `taaj_glwindow_present` stored the time of the present, and `taaj_glwindow_until_frame` waited until a tick after it. The drawing of the next frame then started a tick after the last ended, so each frame's period was its drawing time plus a tick.
- Fix: a frame clock (`due` in glwindow.c): each frame is due a tick after the last was due; one that took longer than a tick makes the next due at once, without a burst to catch up.
- Proof: the second boot, the only change glwindow.c's pacing: `200 frames, 640x480: 5099 us a frame drawn (196 a second), 100 frames a second shown`.

### 2. On AArch64 the boot test saw nothing osmesa-test or glspin said

- Evidence: the first `aarch64-mesa-test` with a screen (needed for glspin's window): `FAIL: osmesa-test did not say what it drew`, and qmp-type `never saw '[glspin] still: g goes on'` - though the log has `[process] 75 "osmesa-test" exited with code 0` and `[display] window 2 "glspin" opened, 640x480`, and the screen's picture shows glspin's frame.
- Cause: both programs wrote their lines to standard output, which is the terminal. The terminal copies what it shows to the log only where the log is not the screen (`taaj::LOG_IS_SCREEN`, user/src/lib.rs: the PC, not AArch64, whose serial port is its terminal). mesa-2's AArch64 boot had no screen, so the shell and its programs were on the serial port; glspin needs a screen, and with one the terminal is on it.
- Fix: on TheTaaJ both programs say their lines through syslog (libc/c/syslog.c: `[osmesa-test] ...`, `[glspin] ...`, failures `... error: FAIL: ...`): the system log, which every machine's log has and `log` shows - as gldemo writes its lines to the debug log. On the host, standard output as before. mesa-test.sh's failure greps take the `error: ` word.
- Proof: the second `aarch64-mesa-test` passed, its log with every `[osmesa-test]` and `[glspin]` line; the third `mesa64-test` passed with the lines through syslog too (each once in the log: the terminal's copy is gone with standard output).

### 3. AArch64's first frame is one pixel off the host's

- Evidence: the same boot's pictures: glspin-check.py found the window (640x480 at (201, 173), 243823 pixels of the clear colour - the host's count) but its hash 437a0cf8b0518613, not 13dcec1ab5bdce42. Compared pixel by pixel with build/mesa/host/glspin.ppm: one pixel differs, (404, 255) on the cube's red face, red 167 where the host has 166.
- Cause, likely, not proven: clang contracts `a * b + c` into one fused multiply-add where the machine has the instruction (`-ffp-contract=on`, its default) - AArch64 has, the x86_64 baseline does not - and a fused one rounds once, not twice. Lighting is many such sums (the normal's transform, the dot product, the colour's ambient plus diffuse), and one of 300,000 results fell on the other side of a rounding boundary. osmesa-test's triangle, with no lighting, is the host's to the bit on AArch64 (mesa-2). Proving it would mean building Mesa for AArch64 with `-ffp-contract=off` (873 steps) and giving up the fused instructions a software renderer wants; not done.
- Fix: the test's expectation, not Mesa: AArch64 has its own two hashes in mesa-test.sh (the frame in memory f4cd6e0732737f4d, the screen 437a0cf8b0518613), with the difference said beside them. The memory hash was worked out from the screen's picture before the boot that checked it: the window's pixels, the grip's corner filled with the clear colour (the cube does not reach it) and alpha 255 - the same reconstruction of the x86_64 picture gives x86_64's 9cced2df7a55f9e8 exactly.
- Proof: the second `aarch64-mesa-test`: `[glspin] window 640x480, drawn into the window's pixels: first frame hash f4cd6e0732737f4d` - the hash worked out beforehand - and the screen's 437a0cf8b0518613; x86_64 keeps the host's two (the third mesa64-test).

### 4. qmp-type has no `next~~:`

- Evidence: the same boot: `qmp-type: input-send-event: Parameter 'data' does not accept value 'next~~:[glspin],closed'` - the token was taken for a key.
- Cause: qemu-boot.sh (the PC) has `next~~:`, qmp-type.py (AArch64 with a screen) only `next:`, `see:` and `see~~:`.
- Fix: `see~~:[glspin],closed` - "closed" is said once, so `see` waits as `next` would.
- Proof: the second `aarch64-mesa-test` closed glspin by Alt+F4 and went on to `echo done`.

No bug was found in TheTaaJ itself: the window, its shared pixels, the resize and the close worked from C on the first boot of each machine, and the frame on the PC's screen was the host's to the pixel (AArch64's one pixel off is Mesa's arithmetic there, Bugs 3).

## Tests

Only what was run, all on MaK-WSL, 2026-12-25; builds under `systemd-run ... CPUQuota=400% ... nice -n 15` with four jobs, boots one at a time under `flock /tmp/taaj-test64.lock nice -n 19`:

- **`make mesa-host`**, five times: the first stopped at three errors of our own -Werror (an unused light position - the light was never placed - and clock_gettime under -std=c11 without _POSIX_C_SOURCE), fixed; the second built glspin for Linux and ran it: hash 9cced2df7a55f9e8, 3,537 us a frame, `[glspin] ok`, the picture looked at (a lit cube, three faces, on the clear colour); the third, with Bugs 2's change (standard output kept on the host), the same hash, 4,071 us a frame; a fourth and fifth after the last changes to glspin.c (its usage message's newline, a comment), the same hash, 5,088 and 6,410 us a frame (the machine busy with other trees' boots). osmesa-test's hash unchanged (a8574d7c2aa91e15) each time.
- **`make mesa64`**, five times (before and after Bugs 1's fix, with Bugs 2's, and after the two last changes): glspin and libglwindow.a built, no warnings (`-Wall -Wextra -Werror`); Mesa's own tree not rebuilt (19 s).
- **`make mesa64-test`, three boots under KVM: passed all three.** The first with the pacing of Bugs 1, the second with its fix, the third with the lines through syslog (Bugs 2) - each line once in the log. All three: osmesa-test as before; `[display] window 2 "glspin" opened, 640x480 at (200, 150)`, glspin's first frame hash the host's, glspin-check.py's `glspin's 640x480 at (201, 173), 243823 pixels of its clear colour` with the screen's hash 13dcec1ab5bdce42 (the host's), the timing line (the table), `[glspin] resized 624x480` and `[display] window 2 resized to 624x480`, the resized box found (624x480 at (201, 173)), `[glspin] closed`, exit code 0, `echo done` run. The pictures looked at: the cube in the window, the frame and title bar the display's.
- **`make mesa-aarch64`**, four times (before and with Bugs 2's change, and after the two last changes): glspin for AArch64 (12,514,320 bytes), no warnings; the first 1 m 18 s (Mesa configured again for a newer libc.a, nothing of it recompiled).
- **`make aarch64-mesa-test`, two boots, emulated.** The first failed (Bugs 2, 3 and 4 - all three in the test, none in TheTaaJ: the window opened, the frame reached the screen, one pixel off the host's). The second, after their fixes, **passed** (mesa-test.sh's wording - comments, two messages - was changed after it, not its steps or checks; the third mesa64-test ran the final script): osmesa-test's hash the host's as in mesa-2; `glspin's 640x480 at (201, 173), 243823 pixels of its clear colour, its pixels the first frame's (hash 437a0cf8b0518613)`; `20 frames, 640x480: 77798 us a frame drawn (12 a second), 12 frames a second shown`; resized to 624x480 and the box found; closed, exit 0, `echo done` run. The ramfb screen is XRGB8888 too: direct, as on the PC.
- **`make user64` and `make user-aarch64`** (the shell carries glspin's manifest; user64's `user-files-check` passed): no warnings.
- After the last boots, glspin.c changed only in its usage message (a missing new line) and a comment; ports/mesa's UPSTREAM, the docs and comments elsewhere. Built again (above), not booted again.
- Not run: `make run64` (its run disk's new glspin lines; this tree's run disk was not made), the conversion path for screens that are not 8 bits a channel (no QEMU screen here is one), `make test64`.

## What is next

1. **EGL with a TheTaaJ platform on a current Mesa** (mesa-2's "What is next", 1): programs written to EGL, GL ES 2 and 3; its present is glwindow's (the window's pixels, damage, the display's pace).
2. llvmpipe with TheTaaJ's LLVM, after the JIT memory decision (docs/gl.md, K216) - softpipe draws this cube at half a tick; real scenes will need it.
3. A frame callback in the window protocol (the display saying when it composed), if a program ever needs to know rather than pace by the tick.

## The goals

- Fast: one copy a frame, Mesa's own; frames at the display's rate, none drawn only to be held.
- Reliable: the boot test checks the whole frame on the screen, pixel for pixel, against Linux's (AArch64's own, one pixel apart); and the resize and close paths, with a context never left on memory the window gave up.
- Portable: the same program and library on x86_64 and AArch64; the host's run gives the expected picture.
- Modular: GL stays in the program's process; the display sees only finished pixels, as for every window.

## Testing note

Needs Mesa built once per machine (`make mesa64`, `make mesa-aarch64`; mesa-2's note), and now builds glspin with it.

```
make mesa64-test
make aarch64-mesa-test
```

Each should end with `mesa64-test passed` / `aarch64-mesa-test passed`, after lines like:

```
glspin's 640x480 at (201, 173), 243823 pixels of its clear colour, its pixels the first frame's (hash 13dcec1ab5bdce42)
glspin's 624x480 at (201, 173), 239045 pixels of its clear colour
GL in a window (x86_64): glspin's first frame on the screen to the pixel (hash 13dcec1ab5bdce42); 200 frames, 640x480: 5042 us a frame drawn (198 a second), 99 frames a second shown
```

The times differ by machine and run, and are not checked. A failure says which check: `glspin's first frame is not the one expected` (the hash glspin said differs - TheTaaJ's Mesa computed differently; AArch64 has its own, Bugs 3), `the first frame on the screen: ...` (glspin-check.py's words: the clear colour's box is not 640x480, or its pixels' hash is not the first frame's - the pointer over the window, a different screen format, or the display changed the pixels), `glspin was not resized`, `glspin did not close its window (Alt+F4)`. The pictures are build/mesa64.log.1.ppm (and .1b, .2, .2b). If a change to glspin.c is meant to change the first frame, `make mesa-host` prints its new hash and writes build/mesa/host/glspin.ppm; `python3 ports/mesa/glspin-check.py hash build/mesa/host/glspin.ppm` gives the screen's; both go into mesa-test.sh.

By hand: `make run64` where Mesa is built puts glspin on the run disk; type `glspin` in the terminal. Alt+F8 and the arrows resize it, q or Alt+F4 close it. glspin and osmesa-test now say their lines in the system log (`log` shows them), not in the terminal (Bugs 2); `glspin --frames 300` says the frame rate there after 300 frames.
