# k127-settings-1 (M8, K127): sticky, slow, bounce and mouse keys kept across boots, and in the settings window

*Journal entry · MaK-WSL, 2026-12-24. On `desktop-m8-2`, after k279-restart-1. TheTaaJ: `input::access_kept` (new), the display, `settings`, chapter 15, K127's row. No kernel change, no new message: the window uses the display's existing STICKY_KEYS, SLOW_KEYS, BOUNCE_KEYS and MOUSE_KEYS (28-31). K127's row (audit of 2026-12-23) left: "those settings kept and in the settings window, voice settings, indicators". This is the first.*

## Why

access-keys-1 (entry 1077) and bounce-mouse-keys-1 (entry 1079) gave TheTaaJ X11's four keyboard aids, each off until turned on. Turned on, they lasted only until the display ended: every boot started with all four off. For the people they are for, that is the worst moment to lose them - someone who cannot press two keys at once had to type `display sticky on`, after getting a terminal open, before they could type anything else. Nor could they be turned on from the settings window: only the shell and the shortcuts reached them.

Reduce motion (K231), the theme (theme-2) and the screen-off time (K244) were already kept the same way: the display writes the setting in settingsd when the user changes it, and reads and watches it when it starts. This does the same for the four aids.

## What changed

- **`input::access_kept`** (new, pure, host-tested): the kept value and its reading.
  - One setting for the four, `desktop.access`. One name costs the display two waits (a watch and a read) instead of eight, and the four are always written together, so they are never read half-changed.
  - The value: `off`, or the aids on, in a fixed order, joined by commas: `sticky`, `slow-MS`, `bounce-MS`, `mousekeys` (e.g. `sticky,slow-300,mousekeys`). Delays in milliseconds, 10 to 2550: what `display slowkeys MS` takes and one byte of ticks can carry. Milliseconds, not ticks, so the file means the same to a person and to a machine with another tick.
  - **Read untrusted** (`read`, `changed`): the file is anyone's who may change settings, or a disk's after a crash. Anything but an exact value is refused whole: an unknown word, an empty item, an item twice or out of order, a delay out of range or not plain digits (no sign, no leading zero, no non-ASCII digit). The display then keeps what it has, as for the theme: neither on nor off is the safe choice for everyone.
  - `Kept::from_state` and `Kept::ticks` go between the display's ticks and the kept milliseconds; `describe` says it in words for the log and the window.
  - `Echoes`: see Bug 1.
- **The display:**
  - `ask_access` at start: `desktop.access` read and watched on `settings.change`, as the theme is (`taaj::settings::Watched`). Until settingsd answers, all four are off, as before.
  - `access_setting_event`: a kept or changed value applied through the same setters the shell's commands use (`set_sticky`, `set_slow`, `set_bounce`, `set_mouse_keys`) - so a held modifier or mouse button is let go exactly as when the user turns one off. Not written back.
  - `keep_access`: whenever the user changes one - the shell's `display sticky|slowkeys|bouncekeys|mousekeys`, a window's Setting (the settings window), or the keyboard's own shortcuts (Shift five times, the right Shift held 8 s, Shift+Alt+NumLock) - all four are written as they now are. The user's change wins over a read still on its way (`forget_read`), as for the theme.
  - Retried when settingsd goes, and counted in the wait list (`FIXED` 16 to 18; the list is 162 of 256).
- **The settings window:** a "Keyboard access" row on the first page (the window 553 high, one row and its gap more than 508), opening a page with sticky, slow, bounce and mouse keys, each "off" and "on" ("on" for slow and bounce is the display's 300 ms, as the shell's `on`). The page reads what is kept from settingsd as it opens (1 s at most) and shows it beside each name ("Slow keys: 300 ms"), updated as buttons are pressed; settingsd not answering is said in the first line, and the buttons still work. A type alias for the rows' type took away clippy's type-complexity warning on `ROWS` too.
- Chapter 15 ("Keys for hands that cannot chord...") says they are kept, the value's form, and the window as a way to turn each on.

## Bugs

1. **A quick second change could be undone for a moment by the first one's echo** (found by reading my first version, before it was committed).
   - **Evidence:** settingsd tells every watcher of every change, the display's own included, in order. The first version applied every change told back. Turn sticky keys on, then mouse keys on, quickly: the display writes `sticky`, then `sticky,mousekeys`; the watch then tells `sticky` - applied, it turns mouse keys **off** (letting go a button it held) - and then `sticky,mousekeys` turns it on again.
   - **Cause:** the display could not tell its own writes coming back from another program's change.
   - **Fix:** `input::access_kept::Echoes`: the display remembers its writes not yet told back (at most 8). A change told back that is the oldest of them is its own echo and is not applied. Any other is someone else's (the `setting` program, say) and is applied, and the display's remembered writes are forgotten - settingsd may have refused one, which is then never told back.
   - **Proof:** host test `the_displays_own_writes_told_back_are_not_applied_again` (two quick writes, someone else's change, a refused write, out of order, the cap), and mutations 5 and 6 below. Not booted.

## Tests

All on the host; nothing booted (a full test was running on this machine). Every cargo command capped (`systemd-run --user --scope -p CPUQuota=100% ... nice -n 19`, `-j 1`).

| Command | Result |
|---|---|
| `cd input && cargo test --lib -- access_kept` | 5 passed (all new): every state written and read back the same (4 x 4 delays x 2 x 2, and each within settingsd's value rules); 28 bad values refused, each for its reason; ticks and milliseconds both ways for every byte of ticks; the echoes; the words |
| `cd input && cargo test` | 216 passed (211 before) |
| hand mutation 1: the order check taken out | **failed**, as it must: `a_kept_value_that_does_not_read_exactly_is_refused_whole` |
| mutation 2: a leading zero allowed in a delay | **failed**: the same test (`slow-0300`) |
| mutation 3: ticks to milliseconds with 100, not 1000 | **failed**: `delays_go_between_ticks_and_milliseconds` |
| mutation 4: a delay may become 0 ticks (off) | **failed**: the same test (10 ms at 10 ticks a second) |
| mutation 5: `Echoes::echo` keeps the display's writes after someone else's change | **failed**: `the_displays_own_writes_told_back_are_not_applied_again` |
| mutation 6: any remembered write taken for an echo, not only the oldest | **failed**: the same test ("not the oldest: applied") |
| mutation 7: `changed` takes any name starting `desktop.access` | **failed**: `a_kept_value_..._refused_whole` (`desktop.access-x`) |
| mutation 8: anything starting `off` read as all off | **failed**: the same test (`off,sticky`) |
| restored | 5 passed |
| `cd input && cargo clippy --lib --tests` | nothing in `access_kept.rs` |
| `cd user && RUSTC_BOOTSTRAP=1 cargo check --release --bin settings --bin display`, x86-64 and `--target aarch64-unknown-none` | pass, no warnings (`-v`: each bin's rustc ran) |
| `cd user && RUSTC_BOOTSTRAP=1 cargo clippy --release --bin settings --bin display` | nothing in `settings.rs` (its one older warning gone); display.rs's four (4441-4443, 5028) are older lines |

**Boot tests to run:** no boot test covers the four aids or the settings window's pages (`edit64-test` opens `settings` and presses its first button - unchanged, still "Pointer speed 0"; its window is now 553 high). `edit64-test` and `gui64-test` for the display's start with one more setting read (its log gains `[display] keyboard access: asked settingsd (desktop.access)` and `none kept`); `boot64-test` as for every display change. None has run.

## What is still missing

- **Not booted:** the kept value's write and read at a boot are type-checked and host-tested, not seen in a boot. The by-hand check below does that.
- **Voice settings** (the reader's speed and pitch), **indicators** (a sticky modifier latched or locked shown in the panel, and said), and **mouse keys' acceleration** as a setting: K127's row.
- High contrast, the magnifier and the screen reader are kept across a display restart (the display's hold) but not across a boot; that is not this item.

## The goals

Someone who needs sticky keys, slow keys, bounce keys or mouse keys turns them on once - from the shell, the keyboard, or a window - and has them at every boot after, without typing a command first.

## Testing note

Automated: `cd input && cargo test --lib access_kept`.

By hand (x86-64, `make run64` on a disk kept between boots):
1. Open `settings` (the menu, or `settings &`), "Keyboard access": the first line says "Kept for the next start:" and each row says off.
2. Press "on" for sticky keys and for mouse keys. The serial log says `[settings] desktop.access=sticky` and then `desktop.access=sticky,mousekeys` (settingsd), and the rows say on.
3. In a terminal: Shift, let go, then `a` types `A` (sticky); the keypad moves the pointer (mouse keys).
4. `reboot`. After the boot, the log says `[display] keyboard access: desktop.access says sticky keys on, mouse keys on`; step 3 works again without any command.
5. `display mousekeys off`: the log says `desktop.access=sticky`. Shift five times turns sticky keys off: `desktop.access=off`.
6. `setting set desktop.access sticky,,x` (a bad value): the display logs `refused (Empty): kept as it is` and nothing changes.
