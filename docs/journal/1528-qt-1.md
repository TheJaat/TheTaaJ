# qt-1 (K275): Qt 6.8 on TheTaaJ - static qtbase, a native platform plugin, Qt Widgets in a window

*Journal entry · TheJat-WSL, 2026-12-26. On stack-night-1. TheTaaJ only (TheKernel unchanged): `tools/build-qt.sh`, `ports/qt/` (new: the pin, `qtbase-taaj.patch`, `cmake/Platform/TheTaaJ.cmake`, the platform plugin `qpa/`, `demo/qtdemo.cpp`, `qt-test.sh`, `qt-check.py`), the `Makefile` (`qt64`, `qt-qpa-host-test`, `qt64-test`), libc (`limits.h`, `unistd.h`, `system.rs`: SYMLOOP_MAX, `_POSIX_PIPE_BUF`; `taaj/window.h`, `window.rs`, `descriptors.rs`, `poll.rs`, `status.rs`, `spawn.rs`: `taaj_window_fd`; `programs/cwindow.c`), `user/manifests/qtdemo.manifest`.*

## Step 0: what was there (no rework)

- **The item.** K275's row (docs/items/era-19.md) ends "later, GTK or Qt ported onto the display (after K216, K230)"; `docs/app-guide.md`, journals 414 and NNN-k275-capi-1 say the same and nothing more. No branch named gtk or qt; no port of either.
- **The choice was the user's**, asked after this survey (2026-12-26): **Qt 6 first, GTK later; Qt 6.8 LTS; static linking first; a native platform plugin** (not a Wayland shim). Popups and child windows stay out of the window protocol for now (K233, to be agreed with MaK-WSL).
- **What Qt could stand on:** libc's `taaj/window.h` (pixels, damage, frame pacing, Linux key codes with up and down, pointer, wheel, the clipboard's text; no descriptor for poll, no popups, no pointer shapes); libc++ (tools/build-cxx.sh); the host's CMake and ports/ninja; TheTaaJ's fonts in `/fonts`, `/fonts/sans` (DejaVu Sans whole), `/fonts/serif`. No FreeType, HarfBuzz, fontconfig, cairo, pixman, GLib, PCRE2 port - Qt bundles its own of each it needs, which is why Qt is the cheaper first toolkit (GTK needs ~12-15 library ports).
- Mesa (mesa-1..3) and named Unix sockets (unix-named-2) are unmerged: not used here.

## Step 1: qtbase built static for TheTaaJ

`make qt64` (tools/build-qt.sh):

1. qtbase 6.8.3 (the 6.8 LTS's last open-source release), downloaded once into host-tools/, checked by SHA-256 (the release's .sha256 and md5sums.txt agree), unpacked, `ports/qt/qtbase-taaj.patch` applied.
2. Qt's tools for the host (moc, rcc, uic, qlalr, qvkgen, syncqt, qtpaths): QtCore alone, built with the system's compiler and CMake and a ninja from ports/ninja, installed in build/qt/host (69 MB). Kept across new patches (the patch touches TheTaaJ's side only).
3. qtbase for TheTaaJ with the host's CMake and a toolchain file: `CMAKE_SYSTEM_NAME TheTaaJ` (ports/qt/cmake/Platform/TheTaaJ.cmake on the module path: static only), clang with TAAJ_CXXFLAGS, ld.lld with libc++.a and libc.a, mkspec `taaj-clang`. Core, Gui, Widgets; the bundled FreeType, HarfBuzz, libpng, PCRE2, zlib; GIF and ICO readers; OpenGL, Vulkan, D-Bus, ICU, GLib, network, SQL, XML, printing off; `QT_QPA_DEFAULT_PLATFORM=taaj`. 910 steps at -j6, ~25 minutes; installed in build/qt/x86_64/qt (85 MB: 11 static libraries, headers, CMake packages); the 1 GB build tree removed.

The patch (all `__TAAJ__`/new files): `Q_OS_TAAJ` in qsystemdetection.h (Qt refuses an unknown OS); the mkspec `taaj-clang` (Haiku's, without System V IPC); sha3's brg_endian.h without glibc's byteswap.h.

**Every libc gap the build hit**, and what was done:

| Gap | Where | Done |
|---|---|---|
| `_SC_SYMLOOP_MAX` | qtimezoneprivate_tz.cpp | **fixed**: `SYMLOOP_MAX` 40 in limits.h, `_SC_SYMLOOP_MAX` (173, Linux's) answered 40 by sysconf - what the file service follows (status.rs's SYMLINKS_MAX) |
| `_POSIX_PIPE_BUF` | qprocess_unix.cpp | **fixed**: 512 in limits.h (POSIX's least) |
| `byteswap.h` | 3rdparty/sha3 | patched in Qt: glibc's header, not POSIX |
| `Elf64_Ehdr`, `Elf64_Shdr`, `Elf32_Nhdr`, `ELFCLASS*`, `EM_*` | qelfparser_p.cpp (QLibrary's plugin reader) | not fixed: QLibrary off (static: no plugin is loaded from a file). libc's elf.h has program headers only; a shared Qt will need the rest |
| `vfork` (and fork for QProcess) | qprocess_unix.cpp | not fixed: QProcess off - TheTaaJ starts programs by posix_spawn; Qt 6.8's QProcess has no posix_spawn path |
| `statvfs64`, `stat64` | qstorageinfo_unix.cpp, posix qplatformdefs | large-file names off (off_t is 64 bits) |
| `-lm` in Qt's link interface | every program | an empty libm.a for programs (the maths are in libc.a) |

Nothing else was missing: the whole of QtCore, QtGui and QtWidgets compiled against TheTaaJ's libc, and qtdemo links with no undefined name.

## Step 2: the platform plugin "taaj" (ports/qt/qpa)

Modelled on qtbase's minimal and offscreen plugins; a static Qt plugin linked into the program (`Q_IMPORT_PLUGIN(QTaajIntegrationPlugin)`), Qt's default platform.

- **Windows.** A top-level `QWindow` shown is a `taaj_window` opened at its size (closed when hidden). Once open its size is the display's: Qt's own resizes are answered with the size it has; the display's RESIZE is answered (`taaj_window_resize`) and told to Qt as a geometry change and an expose. Title as the window's.
- **Drawing.** Qt draws widgets into a QImage (`Format_RGB32`) of the backing store; flush copies the parts drawn into the window's pixels (memcpy when the display's format is 0xRRGGBB, which it is; packed per pixel otherwise) and presents their bounds (`taaj_window_present`).
- **Frame pacing.** `requestUpdate` (every widget repaint asks) is given at once when no frame is on its way to the screen, else when the display's SHOWN answers the last frame - one frame per composition, none drawn over unseen; a lost answer releases it after 250 ms.
- **Keys.** The display says each key twice: KEYCODE (Linux code, down or up, modifiers) then KEY (a terminal's bytes, if any). The plugin holds a KEYCODE down until the next event: KEY bytes then are its text (UTF-8, not control bytes or escape sequences); anything else sends it with none. A down already down is an autorepeat. Linux codes become Qt keys (US layout; a printable text's capital as Qt does, Shift+1 is Key_Exclam); Shift, Ctrl, Alt, Super and the keypad as Qt's modifiers. KEY bytes with no key held (an input method's text) are a Key_unknown press and release with the text.
- **Pointer and wheel.** POINTER's buttons diffed against the last: one press or release per button changed (releases first), else a move; WHEEL clicks as 120 eighths of a degree.
- **Focus, close, redraw.** FOCUS as Qt's active window; CLOSE as Qt's close event (Qt decides); REDRAW as an expose of everything.
- **Clipboard.** Ctrl+C and Ctrl+V stay in the program (Qt's own clipboard). The display's copy (Ctrl+Shift+C/X, the display's keys) gives Qt Ctrl+C or Ctrl+X at once and offers what that put on Qt's clipboard - nothing if nothing changed (the protocol's "not at all if nothing is selected"); the display's paste puts its text on Qt's clipboard and gives Ctrl+V.
- **The event loop: a descriptor, added to libc.** `taaj_window_fd(window)` (taaj/window.h) gives a descriptor poll and select watch: POLLIN when the display has sent the window something (an event, or its end). It is a new descriptor kind, `Open::Watch(handle)`: never read or written (EBADF), close-on-exec, not handed to children, the same descriptor each call; `taaj_window_close` closes it if it is still the window's (not if the program closed it and the number was reused). So Qt's own Unix event loop (`createUnixEventDispatcher`, poll) is used unchanged: a QSocketNotifier on the descriptor drains the window's events with `taaj_window_wait(w, 0)` (which also counts a long KEY event's buffered pieces).
- **Fonts.** FreeType's database from `/fonts/sans`, `/fonts/serif` and `/fonts` (QT_QPA_FONTDIR still wins); DejaVu Sans 10 the default.
- **Screen.** One, 1280x800 unless QT_QPA_TAAJ_SCREEN says (the display does not tell programs its size; it places windows itself).

The logic with no window - key codes, text, the key assembler, pointer diffs, wheel, clipping, pixel packing and copying, the frame pacer - is `taajlogic.cpp`, plain C++ with Qt's enums only, tested on the host (`make qt-qpa-host-test`).

## Step 3: qtdemo and qt64-test

`ports/qt/demo/qtdemo.cpp`: a text field, a list of sixteen rows, Add and Remove; each step said on standard output. Its manifest: `uses windows`, `uses files from files.look` (the fonts). 15 MB static. `make qt64-test` boots it from a test disk with DejaVu Sans, types `hello` Enter, types `copy`, Ctrl+A, Ctrl+Shift+C, End, Ctrl+Shift+V, Enter (`copycopy`: the display's copy and paste through Qt), clicks where the pointer starts (the window's middle: a row is chosen), turns the wheel, Delete (the focus followed the click: the row goes), takes a picture (qt-check.py: Qt's Fusion window colour in one box of the window's size, text, the list's white), Alt+F4 (Qt closes the window, the program exits 0).

## Bugs

1. **qtdemo could not open its window: ENOENT.** A program started from the shell gets the names its manifest says; with none, no `windows`, and no files - so no fonts either ("no fonts in /fonts/sans ..."). Fixed by `user/manifests/qtdemo.manifest` (servicefile's tests pass).
2. **The QSocketNotifier was deleted inside its own signal** when the window closed from drain() (the display gone, or a key that closes the window): `deleteLater` after disabling it.
3. **The click hit below the last row** (eight rows ended above the window's middle): sixteen rows now.
4. **The wheel was said twice** (the demo's filter was on the list and its viewport): the viewport's only.
5. **Two of 14 hand mutants survived** the first host tests (a format with blue alone elsewhere taken as 0xRRGGBB; ÷ and ÿ given capitals): tests added, 14 of 14 caught.
6. **A configure with wrong arguments removed the installed Qt** (the script rebuilds from nothing when its toolchain changes - as the CMake port's does). A run lost, no damage; noted for whoever runs the script by hand: use `make qt64`.

The review's findings, fixed after stack-night-1 (caa700246, TheKernel cc28ac63) was merged in:

7. **A GUI freeze on a message libc cannot read.** taaj_window_event went through taaj::window's `event`, which skips such a message by waiting for the next. A newer display's unknown message alone in the queue: taaj_window_wait said 1, then taaj_window_event blocked - Qt's loop stopped until a known event came. Now `event_once`: one message, and an unreadable one is `TAAJ_WINDOW_OTHER` (window.h says so). No cwindow check: today's display sends nothing libc cannot read, and no test hook makes it.
8. **Use after free in the clipboard path.** A COPY, CUT or PASTE gives Ctrl+C/X/V to the window at once (synchronous delivery); a handler that closes the window deletes the platform window, and the code went on with `this` (the release, the offer) and drain() with its loop. A `QPointer` to the platform window is checked after each delivery and after each event in drain(); the clipboard watch is tied to the clipboard, not the window.
9. **A key press split from its text.** drain() sent a press held for its KEY bytes at the end of what was waiting; the KEY message, not yet sent by the display, came in the next read as text alone - two key events, the first with no text. The press is now held 20 ms (a timer) for the next read; another event, or the time, sends it as before.
10. **Shift+Tab was Key_Tab**: Qt's widgets move the focus back on Key_Backtab only. Press and release.
11. **taaj_window_close closed only the descriptor taaj_window_fd gave**: a dup of it stayed, naming the closed handle (whose number could come back for another object). Every descriptor that watches the handle is closed now.
12. **ports/qt/UPSTREAM said nothing of shipping**: an image carrying qtdemo must carry Qt's LICENSES and the bundled libraries' licences, and the source offer (the release's URL and hash, the patch, the build script) - now said.
13. **build-qt.sh let go of its lock after the host tools**, while steps 3 and 4 still read the tree step 1 makes: held to the end now.
14. **The key timer could still split a press from its text** (the re-review): KEY bytes that came after the notifier last fired, just before the 20 ms ran out, were read after the press went alone. The timer drains first now, and sends the press without text only if it is still alone. And a Backtab press's release is Backtab too when Shift was let go first (forgotten on focus loss).

## Tests

- `make qt64`: the whole build from a fresh tree (download, host tools, qtbase, plugin, demo).
- After the review's fixes (7-13): `make qt-qpa-host-test` all passed, with new tests (Shift+Tab press and release, Tab alone, `held()`), and **6 more hand mutants** (Backtab not given; Control for Shift; the release's and the text's key without modifiers; `held()` false; Tab's test inverted): 6 caught. Then for 14: 3 more mutants (the release's Backtab, its clearing, reset's clearing - one survived, a test added, caught), `make qt64` (plugin and qtdemo), `make qt64-test` and `make quickboot64-test` passed. `make qt64` rebuilt from the new C library, `make qt64-test`, `make cwindow64-test` (26 checks), `make quickboot64-test` and servicefile's tests: passed.
- `make qt-qpa-host-test`: taajlogic's tests, all passed; **14 hand mutants** each applied alone and restored (a key code's Qt key, the keypad set, Super's modifier, DEL as text, overlong UTF-8, letters' capitals, autorepeat, unknown bytes as text, clipping's right edge, the format test, the pacer's outstanding count, the assembler's reset, the release's state, Latin-1 capitals): 14 caught.
- `make qt64-test`: passed (hello, copycopy, a row pressed and chosen, wheel -120, the row removed, the picture, closed, exit 0).
- `make cwindow64-test`: passed, 26 checks (again after the review's fix below) (new: taaj_window_fd(NULL) EINVAL, a descriptor, the same twice, close-on-exec, read EBADF, not ready with nothing waiting, a new one after the program closed it, poll saying POLLIN for g, closed with the window).
- `make quickboot64-test`: passed.
- `cd servicefile && cargo test --release`: passed (the new manifest).

## Testing note

```
make qt64
make qt-qpa-host-test
make qt64-test
make cwindow64-test
```

By hand: `make qt64`, then put `build/qt/x86_64/qtdemo` on a disk with `fonts/sans/DejaVuSans.ttf` (as ports/qt/qt-test.sh does) and boot it; type `qtdemo` in the terminal.

| Look for | You should see |
|---|---|
| `qtdemo` typed | a window "Qt on TheTaaJ": a field, sixteen rows, Add and Remove, in DejaVu Sans; `[qtdemo] window 480x360, platform taaj, font DejaVu Sans` |
| `hello`, Enter | `[qtdemo] added: hello (17 items)`, the row at the bottom |
| Select text, Ctrl+Shift+C, Ctrl+Shift+V elsewhere | the display's `copied N bytes from window` and the text pasted |
| A click on a row | `[qtdemo] pressed at X,Y on ROW`, `[qtdemo] selected: N ROW` |
| Alt+F4 | `[qtdemo] closed`, exit 0 |
| Tab, then Shift+Tab, in the field | the focus moves to the list and back |

Reviewed: the whole diff read as a reviewer would - the libc descriptor (a stale number after the program closes it is never closed by taaj_window_close; never inherited; poll's wait on the handle, a gone handle POLLHUP), the plugin's error paths (the window not opened: warned, nothing drawn; the display gone: closed and Qt told), bounds in the pixel copy (64-bit clipping, both sizes), re-entrancy (updates queued out of drain, the notifier deleted later, synchronous key delivery only for the clipboard), no debug output left (a late frame answer at debug level only). Found and fixed: Bugs 2 and 5; and taaj_window_close now clears the closed slot's close-on-exec bit. Reviewed again after the review's fixes (7-13): `event_once` never waits after a 1 and passes errors as before (EINTR retried); `forget_watch` touches only Watch slots of this handle; nothing in clipboard() or drain() touches the platform window after a delivery that may delete it; the key timer is stopped when the window closes and nothing is given to a window in its destructor; the lock is let go only at the script's exit.

## Not done

- **Popups placed by their parent** (menus, combo boxes' lists, tool tips): they open as windows of their own where the display puts them - the window protocol has no child or popup windows. The next step, to agree with MaK-WSL (K233's window frames): a popup window with a parent and a place relative to it, and a grab.
- The pointer's shape; moves with no button held (the display sends none, so no hover); input methods beyond committed text; the display's themes, high contrast and screen reader (CONTRAST, LIGHT, READER are ignored); native child windows; OpenGL (Mesa is unmerged).
- QProcess (needs a posix_spawn path in Qt), QLibrary and a shared Qt (elf.h's headers, K216), Qt Network, AArch64, Qt on the run disk, GTK.
- The LGPL with static linking: a program shipped must come with its objects or source for relinking (ports/qt/UPSTREAM).
