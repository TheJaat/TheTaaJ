# Switching off asked apart, and a manifest per program

*Journal entry #298 · K28 and K105, in one branch (`services-3`), stacked on `services-2`. Written on TheJat-WSL/ci. The `services` lane's wave 2, its first half.*

## Why

- **K28.** Switching the machine off or resetting it was asked on "init", init's request channel. The shell gives "init" to programs too: `with programs`, and `debug`, which asks init to start the program it debugs. Any of them could switch the machine off.
- **K105.** What each program on the disk is given was 17 lists of program names in the shell's source, and 17 arms of a `match` beside them. A new program meant editing both, in a file whose real work is something else. The item asked for a manifest per program, in the same shape as K143's service files.

## What it is

### K28: "init.power"

- **Its own channel.** Switching off and resetting are asked on "init.power" (abi::power's ASK_OFF and ASK_RESET), and answered there only when they cannot be done.
- **Who holds it.** `init.conf` serves it, and the shell's file lists it. The shell keeps it for its own `poweroff` and `reboot`, and no program is ever given it.
- **On "init"** the same request is now refused:

  ```
  askoff: init said: error: switching off is not asked on this channel
  ```
- **`askoff`** asks there, as a program run `with programs` may. boot64 runs it and expects that refusal.
- **The power button** (K15) is unchanged: power tells init on power's own channel.

### K105: manifests

- **One file per program on the disk** that is given anything, `user/manifests/NAME.manifest`, saying what it is given and why:

  ```
  # httpd: a web server: the network (as "net.admin", K56: port 80), and
  # the files to read only - it gives files out and must never change one.
  uses net from net.admin
  uses files from files.look
  uses tmp from tmp.look
  uses dev
  uses proc
  ```

  `uses files from files.look` gives the program the registry's "files.look" under the name "files": the files, to read only.
- **Built into the shell**, as the service files are into init (user/build.rs), and read with `servicefile::manifest`.
- **What went out of the shell:** the 17 lists and their 17 match arms became 39 manifests, one per program. Each manifest carries the reason its list had in a comment.
- **A program without a manifest is given nothing**, as before.
- **`servicefile`'s tests** read every manifest. Each must give something, and only names the shell itself has to give (its file's `uses`).

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who may switch off | Whoever holds "init.power": the shell alone, for `poweroff` and `reboot` | A `poweroff` program with a manifest: the shell's own commands would need it from the disk, and a recovery start may have no disk |
| On "init" | Refused, saying where to ask | Ignored: a program would wait for an answer that never comes |
| Where manifests live | Files beside the programs' sources, built into the shell | Beside each program on the disk: a program could then write its own manifest, and the shell would be granting from what the program says about itself |
| Their format | `uses NAME [from OTHER]` lines, as service files' | A field in the ELF file: the same objection, and every program's build would change |
| Directories in a manifest (J62's mounts) | Not yet: the programs get /tmp, /dev and /proc as names, as before | Mount lines: no program needs a directory of its own yet |
| Read by init too | Not needed: init grants a program only what the shell sends it (abi::init's Run). Its services have K143's files | init reading manifests: a second place deciding the same thing |

## Bugs met

- **tcp64's network-time check failed once**, on a test of mine from net-4 (K156). The time server counts from 03:04:05 when it starts, and the check wanted 03:04. A boot slowed by sixteen others running beside it reached `timesync` after 03:05. The check now takes anything up to six minutes after the server's start. The program itself had its manifest's `net.admin` and set the clock.

## How I checked it

- **Host:** servicefile, 9 tests: a manifest read, its errors, and every shipped manifest checked against the shell's names.
- **Boot tests, all passed:**
  - K28: boot64 (`askoff` refused), power64 (`poweroff` through "init.power"), aarch64, ab64, log64;
  - K105, the programs that use manifests: boot64 and aarch64 (ls, cat, write, rm, mkdir, mv, cp, wc, service, askoff), net64 (ping, netinfo), tcp64 and aarch64-tcp (tcpecho, udpecho, netfilter, timesync), http64 (httpd), trace64, profile64, top64, debug64, gui64 and edit64 (counter, notify, calc, settings, edit, fileman, view), install64 (install), ab64 (kernels), audio64 (beep, play), tcc64 (tcc), screen64, log64 (log).
- **unsafe-check and coverage (servicefile 100%):** passed.

## Not done

- **Mounts in manifests**, for a program that needs a directory of its own (J62's per-process namespaces).
- **Manifests for programs built into the kernel image:** they are started by name, as tests, and get nothing.
- **shell.rs** (MaK's file) changed more than in any branch before:
  - its 17 program lists and their match arms are gone, in favour of the manifests;
  - `poweroff` and `reboot` use "init.power".

  A branch of MaK's that adds a program to one of the lists will conflict here. The fix there is a manifest file in place of the list entry.

## What I learned

Moving the lists out of the shell turned each list's comment into what it always was: a statement about one program. Ten of the seventeen lists had one program in them.

## Testing note

Start: `make run64`

| Type | You should see |
|---|---|
| `with programs askoff` | `askoff: init said: error: switching off is not asked on this channel` |
| `poweroff` | the machine switches off, as before |
| `ls`, `cat`, `ping 10.0.2.2`, `httpd` | each works as before: each now gets what its manifest says |

Automated: `make boot64-test`, `make power64-test`, `cargo test` in `servicefile/`, `make test64`.
