# J122, j122-rest-1: the umask kept and handed down, open's mode read, the children's processor time told

*Journal entry · TheJat-WSL, 2026-12-25. From origin/main (831046758). TheTaaJ: libc/src (mask.rs new; status, descriptors, spawn, system, sh, sh_system, lib), libc/c/fcntl.c, libc/include (fcntl.h, sys/stat.h, sys/resource.h, sys/times.h), user/src (lib.rs, bin/shell.rs), the Makefile's libc-test, J122's row. TheKernel, branch `j122-rest-1` (3f4abea): abi (clock::PROCESS_CPU_OF, descriptors::MASK), kernel64/src (syscall.rs, ipc.rs), kernel64/scripts (basics.c, basics-test.sh).*

## Step 0: what was there before

The user's rule for this lane: nothing built twice. So, before any code:

- **J122's row** (docs/items/era-20.md): all eight builtins done in `sh-1` (entry 376). Left, "checked 2026-12-12":
  1. libc's files made with the shell's `umask` (libc's `umask` was a constant 022, libc/src/status.rs);
  2. `times` counting the children's time, not only the shell's own.
- **Branches.** `git branch -r | grep -iE 'j122|umask|sh-|times'` and `git log --all -i --grep=umask --grep=J122`. The shell's branches (sh-1, sh-fixes-1, sh-fixes-2, sh-jobs-2, dot-sh-1) are all merged into origin/main. Of the 111 branches not merged, none changes umask, open's mode, times or getrusage. The 23 that touch libc/src/status.rs, sh.rs or the keyboard's shell change other things (k175's i686 layouts, j99-system's /system/bin, K161's page size). TheKernel has no branch of those names.
- **So none of it was done anywhere.** What main had:
  - `umask()` returned 022 and kept nothing; sh's `umask` builtin kept its own copy and told libc, which forgot it;
  - open's third argument was never read (fcntl.c dropped it), so every file was made 0644 whatever was asked;
  - mkdir took its mode less a constant 022;
  - posix_spawn handed no mask down, and the keyboard's shell's `set_umask` did nothing;
  - `times`' tms_cutime, getrusage(RUSAGE_CHILDREN) and wait4's usage were all 0;
  - the kernel had no way for a parent to learn what a child used: clock::PROCESS_CPU is the caller's own, and ProcessEntry.cpu_ns needs the system handle (PROCESS_LIST).

## Why

POSIX scripts say `umask 077` before writing something private, and expect the files they make, and the programs they start, to follow it. TheTaaJ's files keep their modes since J76 (entry 282), but nothing a program asked for reached them. `times`, `time`'s children, make's and ctest's timings need what the children used, and the kernel already counts it per process. What was missing was a way for the parent to read it.

## What was done

### The umask (libc)

- **libc/src/mask.rs** (new, host-tested on its own like named.rs): the mask (an atomic, 022 to begin with), the children's time, and the deciding with no system calls:
  - `made(asked, mask)`: the mode less the mask's permission bits; set-user-ID, set-group-ID and sticky stay, as POSIX says.
  - `plan(create, exclusive, asked, mask)`: how open makes a file (below).
  - `directory(asked, mask)`: the mode to set on a new directory, or None for the service's own 0755.
  - `handed_down(mask)`: None for 022, so a child that would start with 022 anyway costs no channel.
- **`umask()`** (status.rs) keeps the mask and returns the one before. It first makes the descriptors' state, where a parent's mask is taken (below), so the parent's can never come after, and undo, one set here.
- **open's mode.** fcntl.c's `open` and `openat` read the third argument when O_CREAT says there is one (va_arg, unsigned) and call the new `__taaj_openat_mode`. `__taaj_open` and `__taaj_openat`, which libc's own Rust code calls (sh_system's redirections, opendir, the font and trust files), go through it with 0666.
- **Making a file with its mode** (descriptors.rs, `open_making`). The file service makes every file 0644, so:
  - a mode that comes to 0644 (0666 under 022, the common case) is one request, as before;
  - O_CREAT|O_EXCL with another mode: if the open succeeds the file is new, and its mode is set on the open file (CHMOD on its channel, not by name);
  - O_CREAT alone with another mode: opened with O_EXCL first. Made: its mode set. There already (Exists): opened as asked, a second request, and its mode left alone, as POSIX says.
  
  A store that keeps no modes refusing the CHMOD does not undo the open: the file is made, as POSIX's open must leave it.
- **mkdir** takes the mask, not a constant 022, and still sets nothing for 0755.
- **Handed down.** posix_spawn and exec put the mask in the descriptors' channel when it is not 022: a new entry, `abi::descriptors::MASK` (`[0] [MASK] [mask, 2 bytes]`, no handle). libc's start (`State::inherit`) takes it before anything can read the mask. A child's library from before drops it, as any entry it does not know.
- **posix_spawn's file actions:** `addopen`'s mode, ignored until now, is kept in `Action::Open`:
  - beyond descriptor 2 the file is opened as open opens it (`open_making`);
  - as 0, 1 or 2 it is a stream (STREAM_OUT/STREAM_IN), which has no EXCLUSIVE, so a file not there before is given its mode by name once the stream is made.
  
  sh's redirections for a child (`ls > f`) and `system`'s pipelines ask 0666.

### The shells

- **sh** (libc/src/sh.rs) starts with the mask it was given (`System::mask_now`: libc's), not a 022 of its own. `sh -c umask` under `umask 077` says 0077. sh_system's `set_umask` was already libc's `umask`; it now works.
- **The keyboard's shell** (user/src/bin/shell.rs):
  - its `umask` is kept in the shell;
  - a file it makes for `>` gets 0666 less it, set only if that is not 0644 and the file was not there;
  - a program it starts gets it, in a descriptors channel with the MASK entry alone (abi::init::DESCRIPTORS, after the flags' handles, before the group's: the order init takes them in);
  - a copy of the language (`( ... )`, `$( ... )`) starts with the shell's mask, and what the copy sets is its own: restored after, as the current directory is.

### The children's time

- **TheKernel: clock(PROCESS_CPU_OF, process)**, `abi::clock::PROCESS_CPU_OF` = 3:
  - the CPU time of the process a handle names. The second word of the CLOCK call, unused until now, is the handle, so the call is the same one;
  - any handle to the process will do, as for waiting: whoever may wait for a process may know what it used;
  - it reads the record the process is now (`Process::now`: an exec's next self took the time used before over) up to its threads' last switch or tick: all of it once the process has ended;
  - WrongType for a handle that is no process; InvalidArgument from a kernel from before (unknown `which`), which libc takes as 0.
  
  `taaj::process_cpu_ns_of(handle)` asks it.
- **libc** (spawn.rs, `reaped`): when waitpid or waitid lets a child that has ended go, it reads the child's time from its handle before closing it and adds it to the children's sum. Then:
  - `times` gives that sum as tms_cutime;
  - getrusage(RUSAGE_CHILDREN) gives it as ru_utime;
  - wait4 (and wait3) fill the child's own time as ru_utime, getrusage's layout (`Rusage::of`), every other field 0, as for RUSAGE_SELF;
  - sh's `times` prints it on its second line (sh_system's `cpu_times`).
- **The keyboard's shell** counts the same, in `Shell::let_go`, where it lets go of a program it waited for (a pipeline's, a single program's, a background job's that ended, `fg`'s). A program killed and not yet ended is not counted: its time is not all there.
- **Theirs only.** tms_cutime should also hold what the children's own waited-for children used (POSIX: "the sum of the tms_utime and tms_cutime of the child processes"). A child's sum lives in its own libc and dies with it. The kernel starts every program for init, so it knows no parents to add it to. So `sh -c 'make'`'s compilers are counted to that sh, not to the shell above it.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How the mask reaches a child | An entry in the descriptors' channel, which the same library writes and reads | A field in init's Run request: init's protocol, and init would carry what is libc's business; an environment variable: a program could see and change it |
| A child under 022 | Nothing sent | Always an entry: a channel made for every start that has no descriptors, a cost every posix_spawn would pay |
| Telling a file made from one that was there | O_EXCL first, only when the mode is not the service's | A STAT first: a second request for every O_CREAT, and a race; a mode in the OPEN request: a file protocol change for every store |
| The mode set | On the open file's channel | By name: a rename between would set another file's |
| The children's time | Read by the parent from the handle it waits with (a CLOCK id) | A new call: CLOCK's second word was free; the kernel summing into the parent: it knows no parents (init starts everything); PROCESS_LIST: needs the system handle |
| Whose time is in tms_cutime | The children waited for, their own | Grandchildren too, as POSIX asks: needs a child's sum handed back at its end (above) |

## How I checked it

- **Host:** `make libc-test`, all passed:
  - mask-test (new, 5 tests): the mask's bits, open's plan, a directory's mode, what goes down, the mask and the children's sum kept;
  - sh-test: `the_mask_given_and_the_childrens_time` (new) - a shell given 077 says 0077 and -S, `umask g+r` tells the system 037, special bits dropped, none given is 022, `times` prints the children's line;
  - the rest unchanged.
  
  TheKernel's abi: `cargo test --release`, 104 passed, `a_mask_goes_with_the_descriptors` new (the bytes, no handle, for no descriptor, past 0o777 refused, cut short and too long refused).
- **Hand mutants, each alone, on copies** (scratchpad; the worktree never changed):
  - mask.rs, 13, all caught by mask-test: the mask ignored, the special bits masked, set-user-ID dropped, the 0644 short cut gone, O_EXCL taken as without, a mode set with no O_CREAT, a directory always set, `handed_down`'s test wrong two ways, `set` keeping all bits, `set` not returning the mask before, the sum wrapping, the sum not summed.
  - sh.rs, 3, all caught by sh-test: starting at 022 whatever it is given, the given mask's special bits kept, the children's line always 0.
  - abi, 2, caught by its tests: MASK's 0o777 bound gone, `has_handle` true for MASK.
  - In a boot (basics64-test), 3, each alone, all caught:
    - libc's start not taking the parent's mask: "a child starts with its parent's mask (posix_spawn)" failed;
    - `reaped` not counting: "getrusage(RUSAGE_CHILDREN): the same time" failed;
    - `Shell::let_go` not counting: "times' children's line (0m0.000s 0m0.000s) is under basics spin's 200 ms".
- **Boots** (all through the shared boot lock):
  - `basics64-test`: 13 checks more in basics.c (62 in all), and a keyboard part:
    - `umask 027`, then `echo x > m1` makes m1 0640;
    - a program it starts says `umask 0027` and makes its file 0640;
    - `(umask 077); umask` still says 0027;
    - after `umask 022` a program makes 0644;
    - `basics spin` (200 ms), then `times`: its second line 0m2.245s.
    
    basics.c's new checks: umask 022 at the start and kept; open O_CREAT 0666 under 077 makes 0600; a file there already keeps its mode; O_CREAT|O_EXCL 0751 makes 0700; 022 makes 0644 as before; fopen under 027 makes 0640; mkdir 0777 makes 0750; a child (posix_spawn) says 0027, and 0022 with none sent; wait4's ru_utime is at least the child's 200 ms; tms_cutime counts it; getrusage(RUSAGE_CHILDREN) agrees to the microsecond; counted once.
  - `quickboot64-test`, `jobs64-test`, `conformance64-test`: passed (results below).

## Bugs

None found in what was built: every boot passed the first time. What the step 0 reading found is the item itself: a mask set was forgotten, open's mode was dropped in fcntl.c, and wait4 wrote zeros where the kernel had the time.

## Not done

- What the children's own children used (above): needs a way to hand a child's sum back at its end.
- tms_stime and tms_cstime stay 0: the kernel keeps no separate system time (entry 114).
- The AArch64 boots of basics: the change is the same code on both CPUs (syscall.rs, libc), and not booted there.

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| `umask 027` then `sh -c umask` | `0027`: a program started gets the shell's mask (022 before, whatever was set) |
| `(umask 077); umask` | `0027` still: a subshell's mask is its own |
| `umask` after `umask 022` | `0022` |
| a few commands (`ls`, `ps`), then `times` | the second line, the programs' time, no longer always `0m0.000s` |

A file's mode has no program to show it on the run disk (`ls -l` shows no modes); basics64-test checks the modes by stat.

Automated: `make basics64-test` (the umask and the children's time, in basics.c and from the keyboard), `make libc-test` (mask-test, sh-test).
