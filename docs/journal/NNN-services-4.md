# init started again: keeper, the first process

*Journal entry #NNN · K147, in one branch (`services-4`), stacked on `services-3`. Written on TheJat-WSL/ci. K146 (state that survives a restart), planned with it, is `services-5`.*

## Why

init supervises every service, and restarts the ones that end. Nothing restarted init. If it ended, the kernel stopped the system ("THE SYSTEM HAS STOPPED"), because init held one end of every channel between the services: as its handles closed, the system would have fallen apart one service at a time. The item: "a small, fixed first process that only restarts init" - the last supervisor must be the simplest.

## What it is

### keeper

The kernel starts `keeper` now, not init, with init's handles. keeper is the essential process: its end is the system's. It does three things:

- **The kernel's handles:** it keeps them (the launcher with the right to hand it on), and reads the kernel's channel of devices once, keeping every message: the screen, each PCI and memory-mapped device, power, the log ring, tracing.
- **Starting init:** it starts init with copies of those handles, in the same places. The devices' channel is a fresh one on which the kept messages are sent again, and keeper's own channel comes last. init reads its devices as it always did.
- **When init ends:** it starts it again, five times a minute at most. After that it ends too, and the kernel stops the system as before.

### What init keeps with keeper

On keeper's channel (abi::keeper: KEEP and TAKE, a name, a few bytes, handles) init keeps everything a new init must find again:

- **Every channel it makes** (37 of them): taken back if kept, else made and kept (`Keeper::pair`). Clients and services keep the channels they hold, and a new init holds the same ones.
- **Memory:** the screen's kept text, each service's crash record (K148), each service's channel to the registry.
- **Each device's DMA memory, with its physical address and size.** A device may still be writing to it, and asking the device again would allocate more.
- **The screen a GPU's driver made** (K123): its description and memory.
- **Each service's process**, kept again whenever init (re)starts it.

### An init started again

- It finds the mark the first one left (`init.started`), takes everything back, and **adopts every service whose process is still running**. It starts only the rest. The one-shot drivers - the GPU's, the second disk's (K12), the sound card's (K47), `kernels` (K132) - are not started again.

  ```
  [keeper] init ended (code 0) - starting it again
  [init] started again: taking back what the last one kept
  [init] adopted, still running: registry display wm term blk fs tmp dev logd proc e1000 net shell kbd power
  ```
- **`service restart init`** (K144's command) makes init end, so that keeper starts the next one. It is refused where there is no keeper.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who restarts init | keeper, a first process that does nothing else | init and the registry watching each other: either one ending loses what the other needs, and the registry would need launch rights it should not have |
| How a new init gets its devices | keeper keeps the kernel's messages and sends them again | The kernel sending them again: the kernel keeps nothing, by design |
| What a new init keeps using | Everything it makes, kept by name with keeper, taken back | Making new channels: every service and client holds the old ones |
| DMA | Kept with its address | Asked for again: a device may still be writing the old memory, and each device has a limit |
| Services already running | Adopted | Restarted: the shell's programs and every open file would go with them |
| Rights of keeper's copies | Found out per handle (`taaj::rights_of`: a copy with one right succeeds only if the handle has it) and copied with exactly those | Copying with every right: fails for a handle that lacks one. A new system call to ask: not needed for this |

## Bugs met

- **usb64's stop order** was services-1's (K149): it expected the old fixed order. The services stop in the reverse of their start order now (kbd, shell, fs, then usb, the stick's driver). Fixed on services-1 and merged up.

- **No init at all on most boots:** "init" was not in the kernel's table of programs a launcher may start, since only the kernel had started it. Added.
- **init could not give the display, the shell and the drivers their priority** (AccessDenied). A process the kernel starts gets the highest scheduling ceiling; one started by another process gets the default. keeper now gives init the highest.
- **The new init adopted nothing, and started every service a second time beside the first.** A process's handle could be handed over but not copied, so none was kept. A process handle may now be copied (DUPLICATE). Its holder could already hand it on.
- **fs waited for ever for a disk on a machine with none** (power64's q35). init tells clients nobody is there by closing its end of a channel, and keeper's copy now kept the channel open. `close_end` closes that end in keeper too, and a new init finds it closed.

## How I checked it

- **boot64:** `service restart init`. keeper starts a new init, which adopts all fifteen services. `service status shell` answers afterwards, and everything typed after it works (files, programs, the screen cleared at the end).
- **The other boot tests, all passed:** power64, handles64, debug64, aarch64. Then a wider set: install64, stick64, ab64, ahci64, nvme64, usb64, kill64, crash64, fault64 (the kernel still stops when its first process ends), screen64, gui64, net64, tcp64, aarch64-net, log64, audio64, smp64.
- **unsafe-check:** passed.

## Not done

- **K146, state that survives a restart** (`services-5`): adopted services keep running, but a service that is restarted still loses what it held.
- **A watchdog for init itself:** keeper restarts init when it ends, not when it hangs. E3 stays open for that, and for the shell.
- **A stopped service (K144) is started again by a new init:** the "stopped" mark is not kept.
- **The fault-init test** still starts its program as init, the first process, to see the kernel stop.

## What I learned

Almost every bug came from one assumption: that init holds the last copy of things. Closing a channel to say "nobody is there", the kernel's ceiling for the first process, and the process handle nobody needed to copy all depended on it.

## Testing note

Start: `make run64`

| Type | You should see |
|---|---|
| `service restart init` | `init is starting again`, then `[keeper] init ended (code 0) - starting it again` and `[init] adopted, still running: ...` in the log |
| `service list`, `ls` | answered as before: the same services, the same files |

Automated: `make boot64-test`, `make power64-test`, `make test64`.
