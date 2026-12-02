# Services described in files, `service`, and shutdown in order

*Journal entry #NNN · K143, K144 and K149, in one branch (`services-1`), from main after the night of 2026-12-01. Written on TheJat-WSL/ci. The `services` lane's wave 1, but for the watchdog (K145) and the poisoned request (K148), which are `services-2`.*

## Why

- **K143.** init carried its services in its own source:
  - an array of 71 handles, numbered by hand in comments (`// 34: requests, for net`);
  - for each service, a list of those numbers;
  - a dozen lines of conditions for which services run;
  - the priorities and the stop order in lists of names elsewhere.

  Adding a service, or a handle to one, meant keeping all of them in step. net-3 and net-4 met it: MaK's sound driver took grant 67 the same day, and three numbers moved in three places. The item asked for services described in files instead.
- **K144.** Nothing could see what init was supervising, or stop and start a service, short of killing processes by hand.
- **K149.** Shutdown stopped the services in a fixed list of names, written separately from the order they start in.

## What it is

### K143: the files

Each service is a file, `user/services/NAME.service`. `init.conf` says the order they start in, and which names init serves itself:

```
# The file service: the disk's files.
grant files.in receive
grant files.look.in receive
grant names send
uses disk
serves files files.out send delegable
serves files.look files.look.out send delegable
watch files.look.out files-access 400
priority watched
finish between-requests files.look.out
```

- **`program`:** the program to run. It is the file's name unless given; `tmp.service` runs `fs`. `$disk` and `$card` are whichever driver init chose for the disk and the card.
- **`when` and `unless`:** whether the service runs. Each names a *fact* init finds at boot: a framebuffer, a serial terminal, a disk, a USB stick as the disk, a card, PS/2, power, a recovery start, and the rest of `servicefile::FACTS`.
- **`grant HANDLE RIGHTS...`:** the startup handles, in order, by the names init keeps its handles under (`files.in`, `disk.look.out`, ...), with the rights the copy carries. `names` is the service's own channel to the registry, which init now makes for each service that has `uses` lines.
- **`uses`:** the names in that namespace.
- **`serves NAME HANDLE RIGHTS`:** told to the registry.
- **`watch HANDLE PING PATIENCE`:** the watchdog.
- **`priority`**, **`restart N in SECONDS`** (5 in 30 unless said), **`finish`** (below), and **`stop never`**.
- **`if FACT` / `unless FACT`** at the end of a `grant`, `serves`, `watch` or `finish` line makes it count only then. serial's first handle needs no rights on the PC (ports) and read-write on AArch64 (memory), so its file has one line for each.

The files are **built into init**. init runs before there is a file system, so it cannot read them from one. `user/build.rs` writes every `.service` file and `init.conf` into a table init includes, and init reads them at boot with the new **`servicefile`** crate.

That crate is host-tested at 100% coverage. Its tests also read the files init is built with, and check that:
- every file parses;
- every file is started, and every start names a file;
- only the seven channels that were delegable are;
- everything the shell `uses` is served by someone;
- the disk's driver starts before the file service, the shell before the keyboard, and a USB stick before fs.

At boot, init:
- keeps its handles in a table by name, where it kept them by number;
- works out the facts;
- builds its services from the files.

A file it cannot read, or a handle it does not have, is said in the log and that service is left out. Everything else still starts.

`ramdisk-src/config.cfg`, which nothing read, is removed.

### K144: `service`

```
service list
service status fs
service stop dev
service start dev
service restart net
```

- It goes through init, on a channel of its own: "init.services" (abi::init::services).
- `init.conf` serves the name, and the shell's file lists it. The shell gives it to one program, `service`, as it gives `net.admin` to a few (K56).
- A line says the service's state, its program if that differs from its name, its restarts, and whether it is watched. The states are:
  - running;
  - stopped (when asked, and left so until started);
  - given-up (it ended too often);
  - absent (not on this machine).
- The registry, the shell and power cannot be stopped. Everything else finds the others through the registry and runs under the shell, and power is what switches off.

### K149: shutdown in order

- **The order.** Shutdown stops the services in the reverse of the order they started in. For that to be the right order, the disk's driver now starts before the file service (and a USB stick's driver too, when it is the disk). In reverse, the shell stops before the files, fs before the disk's driver, and the registry last.
- **The finish steps.** Before a service is stopped, its file's `finish` lines are done:
  - the file service is waited for until it is between two requests;
  - the disk's driver is told to write its cache and that the power is going (K8's SHUT_DOWN).
- **Then the stop**, with 2 s to end, as before.
- **The terminal** no longer needs its own case: it was stopped first so that it would not wait for a display already gone, and in reverse order it stops before the display anyway.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the files are read from | Built into init, read at boot | From the disk: init starts the file service, and must not depend on it (it restarts it). From the ramdisk: the PC's loader has one, AArch64's does not |
| A file per service, or one file | One per service, plus `init.conf` for the order | One file: the item asks for a service's whole description in one place, and K105 (a manifest per program) wants the same shape |
| Handles in the files | By name, with the rights in the file | By number, as before: the numbers were the problem |
| Which services run | Facts init finds, named in the files (`when`, `if`) | Code per service in init: what the files were for |
| A service's names channel | Made by init for each service that `uses` names | Fixed channels per service, as before (`shell_names`, `fs_names`, `net_names`) |
| Names whose service is absent | Still registered (asking finds nobody), as before | Left out: the shell's `services` and boot64's lists would change with the hardware |
| Who may change services | Whoever holds "init.services": the shell gives it to `service` | Anyone with "init": every program the shell runs has that |
| Stop order | The reverse of the start order, the disk's driver started before fs | A separate list: two lists to keep in step |
| A stopped service | Stays stopped until `start`, even across ends | Restarted by the supervisor: then `stop` would not stop |

## Bugs met

- None that reached a boot test. Every service-related test passed on the first run with the files: boot64, aarch64, power64 (stop order), log64, handles64, ahci64, nvme64, ab64 (recovery: no card, no net), stick64 (a USB stick as the disk), net64, aarch64-net, install64, basics64, e1000-64.
- A `|` in the K144 item's text split its table row, so lanes-check read the item as open. Said with commas instead.

## How I checked it

- **Host:** servicefile, 6 tests:
  - every line kind, read;
  - every error, with its line;
  - `init.conf`'s order with and without a condition;
  - the shipped files, as above.
- **Coverage:** servicefile 100% (floor 100), registry unchanged.
- **unsafe-check:** passed.
- **Boot tests, all passed:**
  - boot64, aarch64, power64, log64, handles64, ahci64, nvme64, ab64, stick64, net64, aarch64-net, install64, basics64, e1000-64;
  - then, with K144, boot64 and aarch64 again: they list the services, stop dev, see it stopped, start it again, and are refused the registry and a name that is no service.
- power64's stop-order check now reads: anything, the shell, fs then the disk's driver, the registry last. The started and stopped lines in its log are each other's reverse.

## Not done

- **Asking every service to end by itself.** K16's wish: each is still killed after its `finish` steps. The file service is only waited for until it is between requests, and the disk's driver flushes; nothing else holds state that would be lost.
- **Reading the files from the disk** after the file service is up (say, `/etc/services` to override the built-in ones), and K105's per-program manifests in the same format.
- **The watchdog per service (K145)** and the poisoned request (K148): `services-2`.
- **shell.rs** (MaK's file) gained one line: `service` given "init.services", as `timesync` was given `net.admin`.

## What I learned

The table of 71 numbered handles was the whole difficulty, and naming the handles was most of the fix. Once a grant says `files.look.out send delegable`, a file can say what a service needs, and a test can check the files without booting anything.

Two of the old special cases turned out to be accidents of order. The terminal's "stop first" and the disk driver's place after fs both went away once the start order was made the one source, and the stop order its reverse.

## Testing note

Start: `make run64`

| Type | You should see |
|---|---|
| `service list` | a line per service: `fs running, watched`, `tmp running (the fs program)`... |
| `service stop dev` then `service status dev` | `dev stopped` twice, and `[init] stopped dev, when asked` in the log |
| `service start dev` | `dev started` |
| `service stop registry` | `service: registry cannot be stopped: the system runs on it` |
| `poweroff` | the services stopped in the reverse of the `[init] started:` line |

Automated: `make boot64-test`, `make power64-test`, `cargo test` in `servicefile/`, `make test64`.
