# k235-window-1 (K235, step 2): NetSurf draws in a TheTaaJ window, and takes its keys, pointer, wheel, resizes and close box

*Journal entry · TheJat-WSL, 2026-12-23. On main (80f402666). TheTaaJ: ports/netsurf (netsurf-taaj.patch, taaj-input.h, taaj-input-test.c, UPSTREAM), tools/build-netsurf.sh, tools/put-netsurf.sh, user/manifests/netsurf.manifest and list.rs, the Makefile (netsurf-input-test, netsurf-window64-test, run-disk), docs/tier1-tests.md. TheKernel `k235-window-1`: kernel64/scripts/netsurf-window-test.sh and netsurf-window-check.py (new), netsurf-test.sh (a comment). K235's second step, after netsurf-1 (headless) and c-window-1 (taaj/window.h).*

## Why

NetSurf has been built for TheTaaJ since netsurf-1. It could only draw into memory and write the screen to a file at its end. c-window-1 gave C programs windows (libc's `taaj/window.h`) so that NetSurf's surface could use one. This branch is that use. It is what the milestone's browser test needs before pages can come over the network (step 3).

## What changed

- **libnsfb's `taaj` surface** (netsurf-taaj.patch, `libnsfb/src/surface/taaj.c`) runs in one of two modes, decided once when the surface starts:
  - **In a window** (the default): it opens a window of the size asked for (`-w`, `-h`; 800x600 if not given), titled "NetSurf".
    - The plotters draw straight into the window's pixels, with the window's stride and in its own format (XRGB8888, or XBGR8888 if the display had that). A format libnsfb has no plotters for is refused with its sizes and shifts.
    - `update` gathers the boxes the front end changed into one rectangle. The next `input` damages it once. The front end updates widget by widget, so a damage for each would fill the display's queue, and it drops damage when the queue is full.
    - `input` waits with `taaj_window_wait` for the front end's timeout, or until a deadline if `NSFB_TAAJ_SECONDS` is set. In a window there is no deadline unless it is set.
    - The window's events are turned into libnsfb's (`taaj_input.h`, below). REDRAW damages the whole window again.
    - A window resize is answered in `geometry`, which the front end calls with its new size (`gui_resize`, at least 300x200). The answer is `taaj_window_resize` and the new pixels. A geometry change the display did not ask for is refused (-1), because the display takes new pixels only when it asked (c-window-1, bug 1).
    - CLOSE and a display that has gone (EPIPE) are both NSFB_CONTROL_QUIT. NetSurf then ends as on its own quit, and `finalise` closes the window.
    - No cursor is drawn. The desktop draws its own pointer, and the window is told where the pointer is only while a button is held.
    - It logs `[netsurf] a window of WxH`, `[netsurf] resized to WxH` and `[netsurf] the window closed`.
  - **Headless**, when `NSFB_TAAJ_DUMP` or `NSFB_TAAJ_HEADLESS` is set to anything but nothing: exactly netsurf-1's surface (memory, an input that sleeps, quit after `NSFB_TAAJ_SECONDS`, 30 if unset, and the PPM written at the end). netsurf64-test sets `NSFB_TAAJ_DUMP`, so it runs as before.
  - If the window cannot open, the surface says why and NetSurf stops: `nsfb taaj: no window: ...`. For ENOENT it adds that the program was not given "windows" and that `NSFB_TAAJ_HEADLESS=1` runs it without one.
- **`ports/netsurf/taaj-input.h`** turns a window's event into libnsfb's. build-netsurf.sh copies it into the tree as `libnsfb/src/surface/taaj_input.h`. It is a file of its own so that the host can test it.
  - **Keys:** the window gives Linux key codes, down and up. libnsfb's codes are SDL 1.2's: the key's unshifted character on a US keyboard, or a name. The front end works out the character itself from the code and the Shift and Ctrl it has seen go down, so the modifier keys are passed on as keys too. That makes it a **US layout**. The window's KEY bytes (what the keyboard's layout typed) are not used, because libnsfb has no event that carries a character. Keys with no libnsfb code are dropped. The table has 108 keys: a PC keyboard's, with Super, Menu and the keypad's =.
  - **The pointer:** a move to the place, then a key down or up for each button that changed: left NSFB_KEY_MOUSE_1, middle _2, right _3, as SDL's surface numbers them and the front end reads them (gui.c: MOUSE_3 is its second button).
  - **The wheel:** a move to where the pointer is, then a down and an up of MOUSE_4 for each click away from the user (scroll up), or MOUSE_5 for each click towards. At most 8 clicks come from one event.
  - **A resize** becomes NSFB_EVENT_RESIZE; **the close box** becomes NSFB_CONTROL_QUIT.
  - **The focus lost:** an up for every modifier still held, so Shift or Ctrl is not left down in the front end (the key's own up goes to the window that has the focus).
- **The front end** (gui.c, in the patch):
  - It takes `taaj` when `-f` names no surface. The release takes the last surface registered, which depends on the order of the link (its `framebuffer_pick_default_fename` never updates the type it compares with).
  - It prints `[netsurf] a page loaded` when a page's load ends (`gui_window_stop_throbber`), with no address and nothing of the page, for the boot test to wait on.
- **`user/manifests/netsurf.manifest`:** `uses windows` and `uses files from files.look`. The files are read-only, as browse's are: its resources and the `file:` pages it shows. NetSurf's cookie file is then not written, which NetSurf takes quietly. There is no `net` yet; step 3 adds it.
  - Under `sh -c`, NetSurf has sh's names and no window. That is how netsurf64-test runs it, headless.
  - `cd servicefile && cargo test --release` passes (52, 4 and 0 tests), and so does `make user-files-check`.
- **The run disk** (`make run-disk`, so `make run64`) gets `/bin/netsurf`, signed with the disk's other programs, and its resources in `/share/netsurf` (tools/put-netsurf.sh, which replaces files already there). That adds about 4 MB.
  - It does so **only if NetSurf is already built** (`build/netsurf/x86_64/netsurf` and its `res/Messages`), or with `NETSURF=1 make run64`, which builds it first (`NETSURF=yes` works too).
  - Otherwise run-disk says `run-disk: NetSurf not built (make netsurf64): left out` and goes on (bug 3).
  - netsurf-window64-test depends on netsurf64 itself and makes its own disk, so it is not affected.
- **`make netsurf-input-test`** (host): taaj-input-test.c compiled with the host's cc against libnsfb_event.h from the tree netsurf64 unpacks, and libc's taaj/window.h through `-idirafter`, so that the host's own headers come first.
- **`make netsurf-window64-test`** (TheKernel's netsurf-window-test.sh and netsurf-window-check.py) is in test64, after netsurf64-test. It is described below, under Testing note.

## Bugs

1. **The release's default surface depends on the link's order** (upstream, NetSurf 3.11's frontends/framebuffer/gui.c).
   - Found by reading, while choosing how `netsurf URL` alone should open a window.
   - Evidence: `framebuffer_pick_default_fename` does `if (type < fetype) fename = name;`, but `fetype` stays NSFB_SURFACE_COUNT, so every surface passes the test and the last one enumerated wins. Surfaces register themselves from constructors in link order (surface.c's `_nsfb_register_surface`), and this build has two, `ram` and `taaj`.
   - Fix: the front end takes `taaj` whenever it is registered and `-f` says nothing else.
   - Proof: not booted here (no boots in this session). netsurf-window-test.sh starts NetSurf with no `-f`, and its first check fails if the window does not open (`NetSurf did not open its window`).
2. **A damage for each widget update could be dropped.**
   - Found by reading window.h while writing `update`. The front end calls `nsfb_update` once per widget it redraws, several per frame, and `taaj_window_damage` drops a damage when the display's queue is full, so whole regions could stay old until the next change.
   - Fix: the boxes are gathered into one, which is damaged when the front end next waits for input, once per turn of its loop.
   - Proof: in the boot test; on the host there is no display to fill.
3. **run-disk required NetSurf** (found in review).
   - Evidence: the first push made run-disk depend on netsurf64. Every `make run64` would then download netsurf-all-3.11.tar.gz into host-tools/, need gperf, and build NetSurf, and it would fail on a machine without them.
   - Fix: netsurf64 is a prerequisite only with `NETSURF=1` (or `yes`). The recipe puts NetSurf on the disk only if it is built, and otherwise says one line and leaves it out.
   - Proof, with host-tools/netsurf-all-3.11.tar.gz moved aside, then put back:
     - `make -pq run-disk` lists no netsurf64 among run-disk's prerequisites, and `NETSURF=1` adds it.
     - `make -n run-disk`, with the other prerequisites taken as done (`-o`), runs no build-netsurf.sh.
     - The recipe's own NetSurf lines, as make expanded them, run against a new scratch disk: with NetSurf built they put `/bin/netsurf` (3,030,720 bytes) and add it to the disk's list to sign. With the build directory pointed at one that does not exist they print `run-disk: NetSurf not built (make netsurf64): left out` and exit 0.
     - A whole `make run-disk` was not run here: it also builds tcc, git and the C++ library, whose host LLVM takes one to two hours, too much for this shared machine.
4. **No libc gaps.** Everything the surface uses was already there: taaj/window.h, clock_gettime, nanosleep, the stdio calls.

## Tests

On the host, 2026-12-23 (no boot in this session; the boot test is for the tester):

| What | Result |
|---|---|
| `make netsurf64` | built; NetSurf 3,030,720 bytes; the 210 warning lines of the build log the same, line for line, as main's (80f402666) build. They are the libraries' and NetSurf's own, none from taaj.c or the gui.c lines |
| taaj.c alone with libnsfb's own development flags (`-Wall -W -Wundef -Wpointer-arith -Wcast-align -Wwrite-strings -Wstrict-prototypes -Wmissing-prototypes -Wmissing-declarations -Wnested-externs -pedantic -Werror`, plus `-Wextra`) | no warning |
| a second netsurf64 into another directory | the same bytes (sha256 b525e788…); no home directory in the program's strings |
| `make netsurf-input-test` | `11167 checks, 0 failed` |
| mutants of taaj-input.h: A as b; the wheel's buttons swapped; middle and right swapped; a modifier's up not clearing it; F12 left out of the table | each fails: 4, 7, 1, 2 and 1 checks |
| netsurf-window-check.py on drawn screens | a solid 200x100 block passes `first` and prints its place, and the same block 100 higher passes `scrolled`; a hole in the block, no heading, a 199-wide block, a stray orange pixel, a scroll of 99 and no scroll each fail with their own reason |
| netsurf-window-test.sh with a stub qemu-boot.sh writing a passing boot's log and screens | passes. With the scrolled screen replaced by the first one, it fails on the first screen's reason (`the page did not scroll by 100 pixels`). With no `a window of` line, it fails with `NetSurf did not open its window` |
| `cd servicefile && cargo test --release`, `make user-files-check` | pass |
| tools/put-netsurf.sh, twice, on a new 16 MiB disk | nine files in share/netsurf, default.css byte for byte the build's |

Not tested here: anything in a boot. The keys and pointer are checked only as a table and as translations; the boot test drives Down, Alt+F8 and Alt+F4. The wheel and mouse buttons are not in any boot (below, by hand).

## Testing note

- **Automated:**
  - `make netsurf-input-test` (host, seconds): must say `netsurf-input-test: 11167 checks, 0 failed`.
  - `make netsurf-window64-test` (one boot, x86_64, about a minute). It types `netsurf -w 640 -h 480 file:///www/w.html` in the terminal and:
    1. once NetSurf says `[netsurf] a page loaded`, finds the orange block, solid at 200x100, with white beside it and the heading above it;
    2. after Down, checks the block exactly 100 pixels higher;
    3. after Alt+F8, Left, Enter, checks that NetSurf answered `resized to WxH`, the display took that size, and the block is drawn again;
    4. after Alt+F4, checks `[netsurf] the window closed`, no failing exit, and the shell's next line.
    It prints `netsurf-window-test: a page in a 640x480 window, scrolled by Down, redrawn at WxH, closed by Alt+F4`.
  - `make netsurf64-test` must still pass, headless as before.
  - Both are in `make test64`.
- **By hand** (`NETSURF=1 make run64`, or `make run64` once `make netsurf64` has run; then in a terminal):
  1. `netsurf file:///share/netsurf/welcome.html`: the welcome page in an 800x600 window titled NetSurf.
  2. Turn the wheel over the page: it scrolls. Down and Page Down scroll too.
  3. Click the address bar, type a `file:///` path (for example `file:///share/netsurf/licence.html`) and press Enter: that page loads. Shift types capitals and `:` (US layout).
  4. Click a link: it is followed. Right-click: nothing breaks.
  5. Drag the window's corner: the page is laid out again at the new width.
  6. The close box or Alt+F4: the window closes and the shell prompts again.
- **Known limits:**
  - US layout only; no text beyond ASCII typed (step 4).
  - No hover: the window reports the pointer only while a button is held, so links do not light up and the status bar does not show where they go.
  - No network: `http:` and `https:` come with step 3.
