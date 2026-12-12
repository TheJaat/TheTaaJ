# The host's gdb debugging a program on TheTaaJ (debug-server-1)

*Journal entry #NNN · debug-server-1, written on TheJat-WSL, 2026-12-10: K262's first step, "a real debugger... on TheTaaJ's own debugging calls (entry 170) - source lines, breakpoints". K262's row is on lanes-1, not yet on main; at merge its note is: "First step done in entry NNN (debug-server-1): debugserver - gdb's remote protocol over TheTaaJ's debugging calls, the host's gdb by source line; software single-step."*

## Why

Entry 170 gave TheTaaJ debugging calls (K142): stop a program, read and write its memory and registers, catch it at a breakpoint. `debug` drives them by hand, by address. Debugging by source line - a breakpoint on a function, a step to the next line, a variable by name, a backtrace - needs a debugger that reads the program's debug information: gdb or lldb. Both already speak a protocol to debug a program on another machine: gdb's remote serial protocol, which lldb speaks too. So the first step is the other end of that protocol on TheTaaJ. The host's own gdb then debugs a TheTaaJ program as it would a Linux one.

## What it is

- **`gdbremote`**, a new `no_std` crate, host-tested:
  - **`packet`**: `$data#cs` packets, their checksums, `+`/`-` acks, ^C, escaping and hex.
    - Bytes are read into packets with every bound checked.
    - A packet over 4096 bytes (the PacketSize it announces) is refused whole.
  - **`server`**: the commands, over two traits.
    - `Debugee` is the program: registers, memory, resume, interrupt, wait, kill.
    - `Link` is the connection.
    - It handles:
      - `qSupported`, `QStartNoAckMode`, `?`;
      - `g`/`G`/`p`/`P` in gdb's register order for x86-64 and for AArch64 (registers the calls do not give - x87, SSE, NEON - are "unavailable");
      - `m`/`M`/`X`;
      - `Z0`/`z0`;
      - `c`, `s`, `vCont`;
      - `k`, `vKill`, `D`;
      - `qXfer:features:read` (target.xml: the architecture, so that gdb uses its own register set for it) and `qXfer:exec-file:read`;
      - `qC`, `qfThreadInfo`/`qsThreadInfo`, `qAttached`, `H`, `T`;
      - lldb's `qHostInfo` and `qProcessInfo`.
    - Stop replies carry the signal and the thread, and `swbreak` at a breakpoint gdb set.
    - **Breakpoints**: the server keeps each one's original bytes.
      - `m` shows the originals, as gdb expects of breakpoints it set with `Z0`.
      - `M` over a breakpoint changes the original and keeps the breakpoint.
      - When a thread stops at one of them, its pc is put back on the breakpoint's address (the CPU reports the one after an `int3`).
  - **`x86` and `arm`**: where an instruction can go next, for single-stepping.
    - **x86-64**: a length decoder.
      - It reads legacy prefixes, REX, VEX and EVEX; the one-byte, 0F, 0F38 and 0F3A maps; ModRM, SIB, displacements and immediates.
      - Jumps, conditional branches, calls, `ret`, `loop`/`jrcxz`, and indirect `jmp`/`call` through a register or memory (rip-relative too) are followed.
      - Far transfers, `iret` and `int n` are not: the step is refused.
    - **AArch64**: `b`, `bl`, `b.cond`, `cbz`/`cbnz`, `tbz`/`tbnz`, `br`, `blr`, `ret`.
- **`debugserver`** (on every disk; `user/manifests/debugserver.manifest`: `init`, `files.look`, ordinary `net`).
  - `debugserver [--from ADDRESS] PORT PROGRAM [ARGUMENTS]`: it starts the program - and so holds its handle with DEBUG, which only a starter has - stops it, and waits for one connection.
  - The calls are underneath: `STOP`, `WAIT`, `CONTINUE`, `READ`/`WRITE` (in 4096-byte pieces), `GET_REGISTERS`/`SET_REGISTERS`.
  - The program's end is seen by polling its process handle while it runs.
  - The session ends when the program does, or gdb kills it or detaches - or the connection goes, and the program is killed with it.
- **`debugserver64-test`** (kernel64/scripts/debugserver-test.sh, with debugee.c):
  - debugserver on the machine; the host's gdb through a port QEMU forwards;
  - `break main`, `continue`, `step` into a function, `print`, `next`, `bt`, `continue` to the program's exit;
  - the program built `-O0 -g` and not stripped, the same file on the disk and in gdb.

## Who may run it, and who may connect

Debugging is control: whoever is connected reads and writes the program's memory and registers and decides where it goes, with every right the program was given. So:

- **It can debug only the program it starts.** The DEBUG right is on the handle init gives a program's starter, and nobody else's (entry 170). `--attach PID` is refused for that reason: a running program's handle with DEBUG is its starter's alone.
- **Its manifest** gives it init (to start the program), the files to read (its file), and the ordinary network: ports of 1024 and up, no packet filter, no clock.
- **One peer.** The network service has no listening on a single address: `tcp_listen` takes every address the machine has. So debugserver checks the connection's peer, and refuses any other before reading a byte. The peer is 127.0.0.1 unless `--from` names one: under QEMU's user network, 10.0.2.2 is the host.
- **Who should run it:** whoever may run the program itself, debugging their own program. The program gets nothing it would not get started from the shell. But anyone at the allowed address can take control of it, so `--from` should name a machine the user trusts. The protocol has no authentication and no encryption: on a real network, use it only behind a tunnel.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which debugger | gdb's remote serial protocol, so the host's gdb (and lldb, which speaks it) does the debug information, the source lines, the expressions | A port of lldb to TheTaaJ (K262's later steps): a debugger on the machine needs LLVM's whole debug-info stack running there first; the remote protocol gives source-level debugging today, with the debugger where the source is |
| Single-stepping | In software: the instruction at pc decoded, a breakpoint on each place it can go next, the program let go to one of them | The trap flag (RFLAGS.TF; MDSCR_EL1.SS on AArch64): the kernel does not turn a program's debug exception into a debugger's stop (vector 1 is the kernel's gdb stub's only), and the kernel is MaK-WSL's lane: a request instead. And gdb needs `s` even to go on from a breakpoint: without stepping there is no debugging at all |
| The x86 decoder's truth | GNU objdump's lengths for 13456 instructions sampled from the host's libc (with its SSE, AVX and AVX-512 string functions), bash and libstdc++ | Hand-picked cases only: a length table has hundreds of entries; a wrong one shows only when a program steps over that instruction |
| Threads | One thread shown | Each thread its own: the calls number a stopped thread afresh at every stop (`WAIT`'s number), so no number lasts from one stop to the next - and gdb's threads must. A request: stable thread numbers |
| Where it starts | Stopped at its next return to the program, at once after it starts (its first system call's return if it has already run) | At its entry exactly: the calls cannot start a program stopped. In the test it stopped in `_start`, before main |
| Registers sent | The general registers, rip/pc, flags; zeros for x86's segment registers; the x87, SSE and NEON ones "unavailable" | A fuller target.xml: the calls give no floating-point registers |
| Listening | Every address, the peer checked | A bind address: the network service has none to give |
| A hung or gone gdb | The connection's end kills the program | Leaving it stopped: nobody could go on with it, and only its starter - this program - could end it |

## How it was written

The crate first, against a pretend program and a pretend connection: packets, then the commands, then stepping. The x86 decoder was then checked against objdump. Then the server against the host's real gdb over TCP, still with the pretend program. Then `debugserver` on the calls, and the boot test with gdb on the host.

## Bugs

### 1. The program's own output did not reach the console (open)

- **Evidence.** debugserver64-test's first run: gdb saw everything right - main's line, n = 6, result = 36, the backtrace, exit code 7 - and debugserver saw the program end with 7. But `debugee: 36`, which the program prints with `printf` before it returns, was nowhere in the log.
- **Cause.** Not found. The program is started through `taaj::start`, as `debug` starts programs, with debugserver's standard output given as its own. libc takes that handle as descriptor 1 and flushes its streams at exit. No test so far has looked at the output of a C program started this way: `debug64-test`'s program is Rust, and prints nothing it checks.
- **What was done.** The test checks the answer through gdb (`print result`) and the exit code. The output is a request in this entry: it needs a boot to find, in `start`, init's IMAGE path or libc's descriptor 1.

### 2. The test's own mistakes, found by running it

- **gdb's exit line.** A remote program's end is "[Inferior 1 (Remote target) exited with code 07]", not "(process N)": the test's pattern was fixed.
- **The host-gdb test** started gdb and waited for it to finish before serving it, so every packet timed out. gdb is now started first, served, then waited for.

## How I checked it

- **`cargo test` in `gdbremote/`: 18 tests and the length test.**
  - **Packets:** framing, checksums, ^C, a cut-off packet, an over-long one, escapes, hex.
  - **Registers:** in gdb's order on both CPUs - x86 rsp at 7, r8 from the Context's 8th, eflags 4 bytes, AArch64 sp/pc/cpsr. `p` with hex numbers, unavailable registers as `x`, `P` and `G`. The x86 instruction numbering of all 16 registers.
  - **Memory:** reads with breakpoints shadowed, a write over a breakpoint, `X`'s escapes and gdb's zero-length probe.
  - **Running:** continue to a breakpoint (swbreak, pc put back), step off it, `vCont;s`, continue to the exit (`W2a`), an exit code that is no byte (`X09`).
  - **Stepping:** a jmp, a ret through the stack, AArch64's `b`. Refusals: `int 0x80`, an instruction at the end of the code, a branch whose target cannot take a breakpoint (the first one taken back), a breakpoint where there is no memory.
  - **The wire:** a whole session; acks until QStartNoAckMode and none after; ^C (`T02`); a bad checksum answered `-` before no-ack mode and not after; `-` resending; the connection closing (the program killed); `k` and `vKill`; packets while running not answered.
  - **Bad packets:** 35 malformed ones, each `E01` or empty; then 20000 random packets, never a panic.
  - **The host's own gdb** against the server and the pretend program over TCP: the architecture from target.xml, `$rip` and `$rsp`, `x/4xb`, `break *ADDRESS`, `continue`, `stepi`, `set var $rax`, `kill`.
  - **The length test:** each of the 13456 instructions decoded to objdump's length, and refused cut short. A mutation (byte immediates as two bytes) makes 3879 of them fail.
  - **The decoder's own:** everyday encodings, cut-off ones, jumps and calls through registers and memory, 32-bit addressing, far transfers refused.
- **`python3 tools/coverage.py gdbremote`:** 96.0% of lines (new floor 96).
- **`debugserver64-test`** (new), on the machine with the host's gdb 17.1:
  - `Breakpoint 1, main () at .../debugee.c:15`;
  - `step` to `square (n=6) at .../debugee.c:9`;
  - `$1 = 6`;
  - `next` to line 10, `$2 = 36`;
  - `#0 square (n=6) ... :10`, `#1 ... in main () ... :15`;
  - `[Inferior 1 (Remote target) exited with code 07]`.
  - On the machine: debugserver started the program stopped (in `_start`), gdb connected from 10.0.2.2, and the program exited with code 7.
- **boot64-test and aarch64-test** (touched-parts: always): see the testing note.

## Not done

- **Hardware single-step** (requests for the kernel, MaK-WSL's): a program's debug exception (#DB with RFLAGS.TF on x86-64, a software step on AArch64) turned into a debugger stop, as a breakpoint is. Software stepping cannot follow far transfers, and lets the other threads run during a step.
- **Threads** (request): stable thread numbers in the calls, and a way to list a process's threads, so that gdb's `info threads`, `thread N` and per-thread stepping work. Today the program is one thread.
- **Starting a program stopped at its entry** (request): a flag to `IMAGE`, or a stop set before its first instruction.
- **Hardware breakpoints and watchpoints** (`Z1`-`Z4`): not supported; no call sets the debug registers.
- **The program's output** under debugserver (bug 1).
- **Attaching** to a running program (`--attach`): only its starter holds DEBUG, by design.
- **lldb on the host**: the packets it asks first are answered, but no lldb was installed here to test; gdb was.
- **AArch64 with a debugger**: the server and its stepping are host-tested for AArch64, and `debugserver` builds for it, but this host's gdb debugs x86-64 only (no gdb-multiarch), so no boot test runs it there.
- **A bind address** for listening, in the network service: the peer is checked instead.
- **The `x` packet** (binary reads, which gdb uses only when told it can): `m` is used.

## Testing note

- `cd gdbremote && cargo test` (also in `make kernel64-test`); `python3 tools/coverage.py gdbremote`.
- Run on TheJat-WSL, 2026-12-10, one at a time under `/tmp/taaj-test64.lock`: debugserver64-test passed, boot64-test passed, aarch64-test "all passed"; no gdb left running after them.
- `make debugserver64-test` (needs gdb on the host): "debugserver64-test passed"; gdb's session is `build/debugserver64.log.gdb`.
- By hand, under QEMU with `-netdev user,id=n0,hostfwd=tcp:127.0.0.1:1234-:1234`: on TheTaaJ, `debugserver --from 10.0.2.2 1234 PROGRAM`; on the host, `gdb PROGRAM-WITH-SYMBOLS`, then `target remote 127.0.0.1:1234`.
