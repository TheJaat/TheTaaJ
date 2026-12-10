# The first imaged: "not dynamic" answered, a trivial image prepared and started, the rest refused with a reason (imaged-1, K216)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-10. On `spawn-3` (libc asks imaged) with `shlib-1` (the protocol, `idl/imaged.idl`) merged in: merge after both.*

## What was asked

The coordinator, for K216: the first `imaged` service, so that spawn-3's path runs end to end. It must answer "not dynamic" correctly, and prepare a trivial image if that is feasible.

## What was done

- **`imaged`** (`user/src/bin/imaged/main.rs`): a service started by init (`user/services/imaged.service`, `init.conf` after swapd), serving "imaged". It holds nothing but its requests: no files, no other service.
  - It reads only the program it is handed, mapped read-only.
  - It answers Prepare (`idl/imaged.idl`) on the answer channel that came with the request, and Version.
  - Its buffers fit any message a channel can carry. A message too big for them would otherwise stay first in the queue for good, and every asker would wait behind it.
- **What it does with a program** (`user/src/bin/imaged/plan.rs`): only the deciding, with no system calls, tested on the host (`make libc-test`, 4 tests). It reads the header with libc's own code (`libc/src/imaged.rs`), so libc and imaged never disagree on what is dynamic.
  - **A static program: NOT_DYNAMIC.** libc never asks for one, but imaged reads the file itself rather than trust the asker.
  - **A program that names an interpreter (PT_INTERP) and needs nothing of it: the trivial image.** That means a fixed-address program (ET_EXEC) whose PT_DYNAMIC, if any, is empty: no library, nothing to relocate.
    - The image is a new memory object holding the same bytes, with the PT_INTERP header made PT_NULL. The kernel's loader refuses PT_INTERP, and starts the result as any static program.
    - It is sealed before it is sent (J58): neither the asker nor imaged can write the image init starts.
    - This is the path every image will take: prepared, sealed, handed back, started by init.
  - **Anything else dynamic: REFUSED, and why.** That covers libraries or relocations (a non-empty PT_DYNAMIC), a position-independent program (ET_DYN), and two PT_INTERPs. libc then fails the start with ENOEXEC, and the reason goes to standard error.
- **Who may ask** (`shell.rs`, `shell.service`):
  - Every program that may start programs (has "init") gets "imaged" too: `with programs`, and a manifest that names "init".
  - The keyboard's shell `uses imaged`.
  - A C program's children get their parent's names, as before.
- **TheKernel:** imaged among the programs built into the kernel, on both CPUs (`programs.rs`), and `scripts/imaged-test.sh`.
- **`imagedask`** (`user/src/bin/imagedask.rs`, put on the test's disk, not built in): asks imaged about files directly, as posix_spawn does. libc never asks about a static program, so imaged's "not dynamic" can only be seen this way.
- **`imaged64-test`, `aarch64-imaged-test`** (in `test64`). The test makes two copies of `chello` (a static C program), changed only in their headers:
  - `chello-interp`: its empty PT_DYNAMIC made PT_INTERP;
  - `chello-pie`: the same, and ET_DYN.
  
  The boot then runs two steps:
  - **imagedask** asks about the three files and about imaged's version. It must see "not dynamic", "an image of N bytes, sealed" (N the program's size) and "refused: a position-independent program ...", and version 1.
  - **The C `sh -c`** runs the three programs through posix_spawn:
    - `chello` starts as always, and imaged is not asked;
    - `chello-interp` starts from its image: it says hello and exits 0, and imaged logs that it prepared it;
    - `chello-pie` is refused: posix_spawn says why, sh's status is not 0, and the program never runs.

## Bugs

## The goals

| Goal | Kept? How |
|---|---|
| Fast | A static start is exactly what it was: libc reads the header it has already mapped and asks nobody (spawn-3, J90's comparison). imaged costs only programs that name an interpreter |
| Safe | imaged holds no files and no other service. It reads programs read-only, and hands back only sealed images. libc never trusts an image's status without the handle (`decide`), and imaged never trusts the asker's word that a program is dynamic |
| Reliable | A message imaged cannot read never blocks the queue. A Prepare with the wrong handles gets no answer, and libc's 200 ms patience then starts the program as before |
| Microkernel | All of it in user space: the kernel's loader still refuses PT_INTERP, and only sees images |
| Portable | Both CPUs, one test script |
| Self-hosting | Programs built on TheTaaJ are static, as before: nothing changed for them |

## Not done

- shlib-2: linking ahead of time (DT_NEEDED, relocations, `libc.so`), so that what is refused now gets an image.
- A cache of images keyed by the program object's contents (§3a): one image a start, now.
- imaged restarted by init when it ends (a `watch` line): the asker's 200 ms patience covers a missing imaged meanwhile.

## How it was checked
