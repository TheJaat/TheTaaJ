# A process's scheduling group, readable: `Group:` in /proc/PID/status (k100-proc-group-1)

*Journal entry #1407 · k100-proc-group-1, written on MaK-WSL, 2026-12-24. The `sched` lane, for K100 (fairness between groups of processes): the third thing k100-spawn-1 (entry 1407) left.*

## Why

Since `sched-18` a process can be put in a group of processes that shares one fair share (call 87, `startup::GROUP`); init's services and sessions, the shell's jobs (`sched-20`) and libc's `posix_spawn` (entry 384) use it. But nothing said which group a process was in. Entry 384 left it as "Not done": a test could check that a spawn with a group was accepted, not where the child went. A person looking at a slow machine could not tell which processes shared a share either.

## What it is

- **The kernel (TheKernel, `kernel64/src/sched.rs`):** each `Group` gets a number when it is made (`Group::id`), from 1 up, from one counter (`NEXT_GROUP_ID`). A number is never given twice while the machine runs (a u64 does not wrap), and 0 is never given. `Group::outer_id` is the number of the group around this one, 0 for none.
- **What "a process's group" is:** every process has a group of its own, made for it at its start (its threads share one share). So the group a process is *in* is the one around that: the job, the group libc made for it, or the services' or sessions' group. Processes that show the same number share one fair share. A process at the top (init) shows none.
- **`abi::ProcessEntry`** gets a `group` word, the last one (`WORDS` 9 -> 10). `process_list` (call 20) fills it with `p.sched_group().outer_id()`.
- **/proc (`fileserver/src/proc.rs`):** `PID/status` gets a last line, `Group:\tN`, or `Group:\tnone` for 0. It is the last line, so a reader of the lines before it sees them where they were.
- **Docs:** `documentation/18-observability-and-debugging.md` (what `Group` says), K100's row in `docs/items/era-17.md` and its line in `docs/lanes.md`.

## Design decisions

| Decision | Why |
|---|---|
| A number, not a handle or an address | Reading it gives nothing to act with: a group is reached only through a handle (`Object::SchedGroup`), and holding one lets a process make groups inside it. An address would tell a reader where kernel memory is. A counter's number tells only the order groups were made in. |
| The number of the group *around* the process's own, not of its own | A process's own group holds only that process, so its number would differ for every process and say nothing. The one around it is what processes share. |
| 0 shown as `none` | A process at the top has no group around it. Two processes showing `0` would look as if they shared one, but each has its own share. `none` cannot be read that way. |
| One number, not the whole chain (job in sessions in ...) | The smallest thing that answers "which processes share a share". The chain would need a word per level in a fixed-size record. It can be added later as a second word if someone needs it. |
| `group` added as the last word, `WORDS` 9 -> 10, `SYSCALLS_VERSION` not raised | As `wakeups` was added (power-2, TheKernel b88e1520). Only Rust programs built with the system ask for the list (`taaj::process_list`: proc, top, shell's `ps`, trace, profile, netbench). libc and C programs do not call it. A program built before this change, run on this kernel, would get 10-word entries in a 9-word-per-entry buffer: the same as after b88e1520, and the reason those programs are rebuilt with the kernel. |
| Numbers given in every `Group::new` and `Group::within`, one atomic add each | A group is made once per process start and exec. One `fetch_add` beside the `Arc` allocation costs nothing measurable. |

## Bugs

- None found.

## Tests

All run on MaK-WSL, capped (`systemd-run --user --scope -p CPUQuota=100% ... nice -n 19`, `cargo -j 1`), as a full test was running on the machine. No boot was run.

- **Kernel host tests** (`cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu`): 744 passed, 0 failed, 3 ignored (128 s). One new test, `sched::tests::a_processs_group_is_shown_by_the_number_of_the_one_around_it`: every group has its own number, never 0; the processes of one job show the job's number; a group at the top shows 0; a child handed no group (`sibling`) shows its starter's group, with a number of its own. The `sched::` tests alone before that: 107 passed.
- **abi** (`cd kernel/abi && cargo test`): 101 passed. `a_process_entry_survives_its_words` now carries a `group` and checks it is word 9, the last.
- **fileserver** (`cd fileserver && cargo test`): 244 + 3 passed. `the_files_say_what_the_kernel_said` checks the whole text of two status files, one with `Group:\t4`, one with `Group:\tnone`; the status file's size (86 -> 95 bytes) in it and in `lists_files_and_processes_in_name_order`.
- **Hand mutations**, each made alone, its test run, and the file put back: 9 of 9 caught.
  - fileserver (`proc` tests, 1 of 8 fails each): `none` printed as `0`; the line filled from `handles`; `Group: ` with a space for the tab.
  - abi (`process_entry`): `from_words` reading word 8 for the group; `to_words` with group and wakeups swapped.
  - kernel (`a_processs_group`): `outer_id` giving the group's own number; `within` reusing its parent's number; `outer_id` giving 1 for none; the counter starting at 0. The last is caught when the test runs alone or first; in a full run other tests have taken the first number already, so the counter starting at 0 would show only for the first group made.
  - Not host-testable: the one line in `kernel64/src/ipc.rs` (`process_list`) that fills the word - the kernel's binary crate has no host tests. It is read by the boot tests below.
- **`make user64`** (capped, one job): built, 0 warnings (16 min). **The x86_64 kernel** (`cd kernel/kernel64 && cargo build --release`, with user/target from that build): built, 0 warnings.
- **Clippy:** no warning on a changed line in kernel64, abi or fileserver. (kernel64's `cargo clippy` stops on 6 errors that were there before - `mm.rs`'s `AHEAD > 0`, `tlb.rs`'s `u64::MAX..0` - none in a file this branch changes.)
- `make idl-check` was not run: `ProcessEntry` is a system call's record in the abi crate, not a protocol in `idl/`.
- `python3 tools/journal-check.py` and `python3 tools/lanes-check.py`: passed.

## Testing note

- **Boot tests that read /proc/PID/status, to run before merging:** `make handles64-test` (it runs `proctest`, `kernel/kernel64/scripts/proc.c`: it looks for `Name:`, `Pid:` and `State:` lines with `has_line`, so a new last line changes nothing it checks; its buffer is 256 bytes, and proctest's status is about 100), `make jobs64-test` (`tools/jobs-script.sh` reads every `/proc/*/status` line by line, by key), and `make basics64-test` (`basics.c`'s `handles_now` reads the `Handles:` line by its start, so the line after it changes nothing). `make top64-test` for `top`, which reads `process_list` (the record's size changed). The same on AArch64: `aarch64-handles-test`, `aarch64-jobs-test`, `aarch64-basics-test`.
- **By hand, on a booted TheTaaJ:** at the shell, `ps` for init's number, then `cat /proc/N/status` for it: the last line is `Group:	none`. Start a pipeline that waits, `sleep 100 | cat &`, then `ps` for the two processes' numbers, and `cat /proc/N/status` for each: both show the same `Group:` number, a number other than the shell's own. A C program that spawns two children with `posix_spawn`: each child's `Group:` is a different number, and neither is the parent's.
