# The shell before the network (boot-6, K259 steps 3-4)

*Journal entry #NNN · MaK-WSL/boot (Track D), 2026-12-10. K259 (`docs/items/era-21.md`), steps 3-4: init's start order, now that init is MaK-WSL's (TheJat-WSL confirmed). It follows `boot-5`'s measurements. Built on `main`.*

## What was missing

K259 step 3 asked init to start the shell and the desktop sooner; step 4, to start services in parallel where their dependencies allow. `boot-5` measured where a boot's time goes:
- Init's whole part, from `[kernel] boot done` to `[shell] ready`, is 0.1-0.2 s under KVM.
- All twenty-one services are started within 0.08 s.
- The window server paints its first frame 0.05 s after the kernel is done.
- DHCP's address comes about a second after the shell.

## What was done

**Step 4 was already true.** Reading `init.rs` shows that init starts each service without waiting for the one before (`launch`, then the next). Services meet their dependencies through the registry, by name, when they first ask. So the services already start in parallel, and nothing more can be made parallel.

**Step 3: the shell before the network** (`user/services/init.conf`). The order is what is left to change, and it decides which services get the CPUs first. The network's card drivers (`card`, `card2`) and its stack (`net`, with DHCP) are the heaviest to start, and nothing on the way to the shell waits for them. They now start after `shell`, `kbd` and `serial`. The desktop (`display`, `wm`, `term`) was already started first.

**Only that moved.** Services stop in the reverse of their start order (K149), so moving the shell further up would stop the swap service, the system log or the settings service while the shell still runs. Those stay before it. The network now stops before the shell at power-off, and the shell needs it for nothing then.

**A host test of the order's promises** (`servicefile/src/tests.rs`, `init_conf_keeps_its_order_promises`) reads the real `init.conf`:
- the boot checks' neighbours (`fs tmp`, `shell kbd`) and `power` last;
- the shell before the network;
- the registry, fs, logd, swapd and settingsd before the shell.

## How it was checked

- `cargo test` in `servicefile`: 12 tests pass, the new one included. `init` builds.
- **Boot tests: for the night** (the user's rule for the day). The exact list:
  - `make boot-timeline` on `main`, then on this branch, KVM. The milestone to compare is `[shell] ready` after `[kernel] boot done`, as medians.
  - `boot64-test`, `boot64-uefi-test`, `smp64-test`: `shell kbd` is still in init's line, and the boots work.
  - `power64-test`: the stop order, `power` still last.
  - `net64-test`: the network still comes up, now after the shell.
  - `handles64-test`: `fs tmp`.

## Testing note

- `servicefile`'s `init_conf_keeps_its_order_promises` reads the real `init.conf`. It fails if the shell is moved after the network, if the registry, fs, logd, swapd or settingsd are moved after the shell, or if `power` is not last.
- For the night: `make boot-timeline` on `main` and on this branch (the median of `[shell] ready` after `[kernel] boot done`), `boot64-test`, `boot64-uefi-test`, `smp64-test`, `power64-test`, `net64-test`, `handles64-test`.
- Order changes in `init.conf` also change the stop order (K149, the reverse). Check what stops before what, not only what starts first.

## Bugs

None found: the boot tests run tonight.

## What is left

- **The gain is small by design.** Init's part was 0.1-0.2 s, and the night's timeline will say how much of it moved. The boot's big parts are elsewhere: the self-tests (about 6 s under KVM; `selftest=quick`, the user's decision), the firmware (1.1-1.5 s of OVMF), and stage 2 reading the kernel (0.6 s, BIOS).
- K259 steps 5-6: programs started faster (K212) and a real PC's time (K1-K4).
