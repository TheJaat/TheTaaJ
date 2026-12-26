# usb-hotplug-fix-1: usb64-test on stack-night-2 - the registry's table full (a hot-plugged stick lost its `usb.disk.look`), and vconsole stopped before logd at power off (the last log lines lost)

*Journal entry · TheJat-WSL, 2026-12-26. On stack-night-2 (TheTaaJ 9171fd579, TheKernel 08de3a2d). TheTaaJ: the registry crate (`SERVICES_MAX` 64 to 128), the registry program's LIST comment, vconsole.service (`swap no`), servicefile's tests/user_files.rs (the new `every_name_fits_the_registry`, and vconsole in `what_must_not_swap_says_so`) and its dev-dependencies (registry, usb). TheKernel: kernel64/scripts/usb-test.sh (no "no room" line in the pc and hotstick logs; logd and vconsole in the power-off order). No kernel code change.*

## Step 0: what was there (no rework)

- `make usb64-test` on stack-night-2 failed at the hot-plugged stick: `the registry was not told usb.disk.look went`; the log said `[registry] usb.disk.look withdrawn, and was not registered`. Every check before it passed.
- No other branch touches `SERVICES_MAX`. `git log --all -G "SERVICES_MAX: usize = " -- registry/` shows 2206f6b07, which made it, and crypto-2b 5bb3e60c8, which raised it from 32 to 64 for K182's keyring names. No test compared the names init registers with it.
- Once the first bug was fixed, the same test failed at a later check, the sole-stick boot's power-off order (bug 2). The first failure had hidden it: the hotstick checks come before it.

## Why

Every name a service file or init.conf serves is registered at each registry start, whether its service runs or not, and each stick usbstorage names adds two more (K78). The registry's table holds `SERVICES_MAX`. When it is full, a registration is dropped with one log line, `[registry] no room, or a bad name: a registration was dropped`, and init is not told. A stick then has one name and not the other, and only its withdrawal shows it.

At a power off init stops each service before what it uses (stop-order-1). logd writes the log to vconsole and tells the kernel how far it got (CARRIED, K280). It also says CARRIED when it ends on SIGTERM (m4-all-1 bug 36), and the kernel writes the rest on COM1. That only works if vconsole is still running when logd stops.

## Bug 1: the registry's table full

stack-night-1's service files and init.conf serve 61 names. With one stick's two names that is 63 of 64, so the hotstick boot passed. stack-night-2 added two names that are always registered:

- `build-code.carry` (init.conf), from k261-cargo-2, merged as ae80873da;
- `gpio.pins` (gpio.service), from platform-dev-1, merged next as c2755f624.

That made 63 names at boot. A hot-plugged stick's `usb.disk` took the 64th place and `usb.disk.look` was dropped. Withdrawing the stick then found `usb.disk` but not `usb.disk.look`. Neither merge alone would have failed the test (62 + 2 = 64 fits): platform-dev-1, merged second, tipped it over.

The usb64 pc boot, with two sticks, already lost names on stack-night-1 (61 + 4 = 65). On stack-night-2 its log has three "no room" lines. Its checks read only init's "usbstorage's" lines, which init prints whatever the registry kept, so nothing failed.

The most names init may register at once is 77: 63 from the service files and init.conf, plus 7 sticks' two names each (`usb::disks::NAMES`). The 63 count each place of a file of places (K76 step 2), and count each name once, whatever facts hold.

Fix:

- `registry::SERVICES_MAX` is now 128, and `NAMES_MAX` follows it.
  - The registry's handles stay within a process's 1024: 256 namespaces + 516 given + 128 services + its own few.
  - The table is a `Vec`, so there is no memory cost until names are used.
  - The widest LIST reply, 128 names of 32 bytes, is 4224 bytes of 16 KiB. The comment in user/src/bin/registry.rs now says so.
- `every_name_fits_the_registry` (servicefile/tests/user_files.rs) collects every name served by every place of every service file and by init.conf, plus each stick's two names. It asserts that they fit `registry::SERVICES_MAX`. `make user-files-check` runs it before every user build, so a branch that serves one name too many now stops the build, not the hotstick boot.
- usb-test.sh fails if the pc or hotstick log has `[registry] no room, or a bad name`.

## Bug 2: vconsole stopped before logd, and the last log lines lost

k286-2 (merged as 61be2611d) gives every service whose heap may be swapped a namespace, even with no `uses` lines, so its heap finds "swap". init's `uses_names_of` treats such a service as using swapd, so it is stopped before swapd. vconsole has no `uses` lines and no `swap no`, so it now counts too. swapd started after vconsole and logd and comes earlier in the reverse start order, so vconsole was stopped while swapd was being stopped, before logd. bochs, wm, dev and tmp moved the same way.

At power off, logd sent its last batches to a vconsole that was stopping and said them carried. They were never written. Every line from somewhere after the shell's stop up to logd's end was lost, so kbd's and the shell's "stopped" lines were missing. The order check failed differently on each run:

- `shell usbhid fs usbstorage usb`;
- `fs usbstorage usb`.

Fix:

- vconsole.service says `swap no`: logd writes the log through it to its end. Its order is then the reverse of its start again, logd first.
- vconsole joins the `what_must_not_swap_says_so` list.
- usb-test.sh's order check now includes logd and vconsole: `shell usbhid kbd logd vconsole fs usbstorage usb`.

## Bugs

1. **A hot-plugged stick's `usb.disk.look` never registered** (stack-night-2).
   - Evidence: build/usb-64.hotstick has `[registry] no room, or a bad name: a registration was dropped` right after `served as usb.disk and usb.disk.look`, then `usb.disk.look withdrawn, and was not registered`. The pc log has three "no room" lines.
   - Cause: 63 names at boot against a table of 64. k261-cargo-2 added build-code.carry, then platform-dev-1 added gpio.pins.
   - Fix: a table of 128, and the host test.
   - Proof: the test fails at 64 (77 names) and passes at 128. usb64-test passes the hotstick checks (below).
2. **The power-off log lost its last lines** (stack-night-2).
   - Evidence: build/usb-64.stick.text. After `[init] stopped usbhid` (first run) or after the shell's `ran "poweroff"` (second run), nothing comes until `[process] 66 "logd" exited` and `the console is the serial line again, from ring place N`. kbd, e1000, mnt, ..., vconsole, dev, tmp, bochs and wm never appear stopped. stack-night-1-era logs (TheTaaJ-fix10's) show them all, logd before vconsole.
   - Cause: k286-2's namespaces for swapping services made vconsole "use" swapd, so it was stopped before logd.
   - Fix: vconsole `swap no`, its host check, and the boot check of the order.
   - Proof: removing the `swap no` line fails `what_must_not_swap_says_so`. usb64-test passes (below).

## Testing note

- Reproduced on stack-night-2 as built: usb64-test failed with `the registry was not told usb.disk.look went`. The pc log had 3 "no room" lines and the hotstick log 2. With bug 1 fixed, it failed twice at the power-off order (bug 2).
- Host tests: servicefile `cargo test --release` (61 + 8 pass, the new test among them); registry `cargo test --release` (43 pass).
- Mutants of `every_name_fits_the_registry`, each applied alone and then restored. They were run with `SERVICES_MAX` at 76, one under the 77 counted, where the real test fails, so a mutant that passes is killed. 5 of 5 killed:
  - the stick names left out;
  - init.conf's names left out;
  - the look names left out;
  - `<= MAX + 1`;
  - only each file's first place counted.
- The bound itself: 64 fails, 76 fails, 77 passes, 128 passes.
- vconsole's `swap no` line removed: `what_must_not_swap_says_so` fails.
- Boots, after both fixes: usb64-test passed (every service stopped at the power off, logd then vconsole); quickboot64-test passed; log64-test passed (logd and vconsole).
- The new usb-test.sh checks against the stack-night-2 logs: the pc log's 3 "no room" lines fail the first, and both failing runs' orders fail the second.
- Not done: stack-night-2's other stop-order moves (bochs, wm, dev, tmp before swapd) lose nothing now that vconsole outlives logd, but no test pins them.
- Reviewed: `git diff --cached` in both repos. Checked:
  - the handle budget at 128 (within 1024) and the LIST reply size;
  - that a larger `NAMES_MAX` lets no namespace message past `MESSAGE_MAX` (init's encode still refuses one that does not fit);
  - that the test expands places the way init does (`servicefile::places`, as init_reads_every_service_file does);
  - that names served twice under opposite facts (`keys`) count once;
  - that vconsole without a namespace is as it was before k286-2 (it uses no names, and its heap is no longer swapped).

  Found nothing more to fix.
