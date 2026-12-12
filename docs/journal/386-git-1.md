# Git on TheTaaJ: upstream git 2.56.1, built for it, making repositories any git reads (git-1, K260 first step)

## Why

K260 is the first of the tools that let TheTaaJ work on its own code
(K260-K264): with git, a tree can be committed to on TheTaaJ, and later
cloned and pushed (after K185, SSH). This is the port's first step:
git itself, built for TheTaaJ, doing the work that needs no network -
`init`, `add`, `commit`, `status`, `diff`, `log`, `tag`, `cat-file`,
`hash-object`, `ls-files`, `fsck` - on a TaajFS disk, and what it
writes checked by the host's own git.

## What it is

| Part | What |
|---|---|
| `ports/git/UPSTREAM` | Where the source comes from (kernel.org's release, its SHA-256) and what TheTaaJ changes |
| `ports/git/git-taaj.patch` | `run-command.c`: with `NO_FORK`, programs are started by `posix_spawn` with the fork path's redirections as file actions; the PATH search takes what TheTaaJ's own does |
| `ports/git/config.mak` | git's Makefile told what TheTaaJ has |
| `tools/build-git.sh` | Downloads the release once into `host-tools/` (ignored), checks it, unpacks and patches it in the build directory, builds `git` with git's own Makefile; links with `ld.lld` through a small `taaj-cc` |
| Makefile | `git64`, `git-aarch64`, `git64-test`, `aarch64-git-test`; the two tests in `TEST64_PARTS` |
| `user/manifests/git.manifest` | What the shell gives git: files, tmp, dev, init |
| `kernel64/scripts/git-test.sh` (TheKernel) | The boot test |
| libc | What git needed that was missing (below), and `unlinkat` on a symbolic link (bug 4) |

The libc additions: `grp.h` (no groups are ever found, as no users
are); `freopen`; `strtoimax`, `strtoumax`; every C11 `PRI` and `SCN`
macro in `inttypes.h`, type-checked against `stdint.h` on both CPUs;
`DT_LNK` (and the other `DT_` numbers), with `readdir` saying
`DT_LNK` for a symbolic link; `sleep`; `getpgid`, `getpgrp`,
`getppid`; `tcgetpgrp`, `tcsetpgrp`; `getpass`; `getnameinfo` (numbers
only), with `NI_*` and `EAI_OVERFLOW`.

## Design decisions

| Question | Chosen | Why |
|---|---|---|
| A port of git, or a smaller program writing the same format? | The port, of git 2.56.1 | The format is more than objects (index versions, packs, reflogs, the commit-graph, refs' locking); only git keeps up with git. TheTaaJ's libc had nearly all git needs - the gaps above were small - and `posix_spawn` with `chdir` and `dup2` actions stands in for `fork` |
| Vendor the source, or download it? | Download once into `host-tools/`, checked by SHA-256, as `ports/rustc` does | The release is 62 MB unpacked, mostly tests, documentation and translations; what TheTaaJ changes is a 200-line patch |
| How to replace `fork` in `start_command`? | A `NO_FORK` branch using `posix_spawn`, its file actions in the order the fork path's child makes its `dup2`s and `close`s | One place starts every program git runs (subcommands, hooks, pager, editor); the Windows branch shows git already lives with spawn-style starts |
| Threads or not? | Threads (no `NO_PTHREADS`) | Without threads git's async work (fetch, push) forks; with them it runs on a thread, and TheTaaJ's threads work |
| git's regex or libc's? | git's (`NO_REGEX=NeedsStartEnd`) | musl's TRE has no `REG_STARTEND`, which git's grep and diff need |
| Compile warnings | `-Wall` kept, `-Wextra -Werror` dropped for git's code | They are TheTaaJ's rules for its own code; git's own are its `DEVELOPER` flags. 8 `-Wunused-function` warnings remain, from git's compat code |
| How to link | `taaj-cc`: clang for every step but the link, which goes to `ld.lld` with TheTaaJ's `LDFLAGS` | The clang driver for `*-none-elf` links through the host's gcc, which cannot link for AArch64 |
| The PATH search, with no PATH | The root, then `/bin`, and any non-empty file | What TheTaaJ's `posix_spawnp` does; TheTaaJ runs any program file, and its tools put programs on disks as 0644, so git's execute-bit check found none. Hooks keep the execute-bit check |
| The manifest | files, tmp, dev, init - not proc | files: the repository and work tree; tmp: `tempfile.c`'s files outside a repository; dev: `/dev/null`, which every git opens at its start; init: starting its own commands (fsck runs `git refs verify` and more), hooks, a pager. git reads nothing in `/proc` |

## Bugs

1. **git found no `/dev/null`.** Every git opens it at its start
   (`sanitize_stdfds`); the shell gives a program from a file only what
   its manifest names, and git had none: `fatal: could not open
   '/dev/null'`. Fixed: `user/manifests/git.manifest`.
2. **git could not start itself.** `git fsck` runs `git refs verify`,
   `git multi-pack-index verify` and `git commit-graph verify`; git's
   PATH search returned nothing with no PATH set (TheTaaJ sets none),
   and then nothing either with a default, because `/bin/git` has no
   execute bit. Fixed in the patch: the root then `/bin`, and a
   non-empty file, as `posix_spawnp` finds programs.
3. **`inttypes.h` had only some of the `PRI` macros, and no `SCN` ones**
   (`PRIoMAX`, `SCNuMAX` stopped git's build). All of C11's are there
   now.
4. **`unlink` followed symbolic links.** `unlinkat` checked what the
   name was with a `stat` that follows links, before asking the file
   service to remove it. A link to a file was removed (the check saw a
   file), but a link to nothing failed with ENOENT and stayed, and a
   link to a directory was refused with EISDIR. git's `init` makes a
   link to `testing` (which does not exist) to see whether links work,
   and removes it: it was left in `.git`, and the host's copy of the
   repository found it. The file service was right - REMOVE takes the
   link itself (`follows_last`), now tested in
   `remove_takes_a_symbolic_link_not_what_it_names` - so the fix is in
   libc: `lstat`, and `AT_REMOVEDIR` on a link is ENOTDIR. clib checks
   all three cases on TheTaaJ (`unlinking_links`).
5. **A changed libc was not linked into git.** git's Makefile does not
   know `libc.a`; `build-git.sh` now links git again on every build.

## How I checked it

- `make libc-test`: all passed; `freopen`'s new checks in
  `stdio_test.c` (151 checks), `getnameinfo` against glibc's in
  `inet_test.c` (numbers for 8 addresses and 6 ports, the overflow,
  `NI_NAMEREQD`, short and unknown addresses).
- Every `PRI`/`SCN` macro type-checked with `-Wformat -Werror` against
  its `stdint.h` type, for x86_64 and AArch64.
- `fileserver`: `cargo test`, 87 passed, the new REMOVE test with them.
- `git64-test`: git on TheTaaJ makes `/repo`, commits twice, tags,
  shows status, diff, log, the commit and the index, and runs `fsck
  --strict`; `git cat-file` of a missing object fails with 128. Then
  the host's git (2.53) checks the repository copied off the disk:
  `fsck --strict`, the two commits and their author, the annotated tag,
  the files and their contents, `hash-object`'s name, `status` clean
  (the index agrees), and a clone.
- The boot tests touched-parts asks for, and `tcc64-test` and
  `libmake64-test` for libc's change (they run clib): see the testing
  note.

## Not done

- `aarch64-git-test` was not run tonight (the Makefile target and test
  are there; git builds for AArch64 the same way).
- Network: `clone`, `fetch` and `push` need git's transports - `git://`
  (sockets, there), SSH after K185, HTTPS with curl (not ported).
- The commands git writes in shell or Perl (`git submodule`, `git
  add -p`'s helpers are C now, `git send-email`), translations,
  `git gc --auto`'s detached run (`daemonize` forks: refused).
- `git` on the default disk: it is only on its test's disk.
- What K261-K264 can reuse: `tools/build-git.sh`'s shape (download once
  into `host-tools/`, checked; patch; the project's own build system
  with a `config.mak`-like file; `taaj-cc` for linking with `ld.lld`),
  the `NO_FORK` spawn pattern for programs written around fork/exec
  (CPython's `_posixsubprocess` and cargo's process starts are next),
  a manifest per program, and the test's shape: make something on
  TheTaaJ, check it on the host with the host's own tool.

## Testing note

Automated: `make git64-test` (the host needs git; the first build
downloads git-2.56.1.tar.xz, 8 MB, into `host-tools/`).
