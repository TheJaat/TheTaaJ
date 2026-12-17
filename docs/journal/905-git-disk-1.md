# git on the disk a machine runs from: a public repository cloned over HTTPS (git-disk-1, K260)

*Journal entry #905 · TheJat-WSL, the night of 2026-12-16 to 17. On `j65-tty-1`. The last part of the night's "C" (git login, then git's package): git was on the git tests' disks only.*

## What changed

- **`make run-disk`** and **`make run-aarch64-disk`** put `git` and TheTaaJ's own remote helpers, `git-remote-http` and `git-remote-https`, in /bin. They are signed like every program there (K106), so the shell grants them their names.
- **Both depend on `git64` and `git-aarch64`.** The first build of a fresh tree downloads git's source once, 8 MB from kernel.org. build-git.sh keeps it under build/ and checks its SHA-256, so later builds don't fetch it again, and a built git is not built again. Until now the run disk needed no download; this is the one it needs. Without clang and lld, the run disk has no git, as it has no tcc.
- The run disk (x86_64) went from 147 signed programs (k106-3) to 152.

## Not done

- **A test in the suite** for git on the run disk. githttp64-test covers git over HTTP(S), with logins, against a server on the host.
- **`install`** copies the run disk (MaK-WSL's). It gets git with it; nothing was changed there.

## Testing note

**Tested by hand.**

A copy of the run disk was booted with QEMU's user network, trusting only the roots `make roots` puts on it (https-roots-1). At the shell:

- `git --version`: "git version 2.56.1";
- `git clone https://github.com/octocat/Hello-World hello; echo cloned:$?`: "Cloning into 'hello'...", then "cloned:0";
- `cat hello/README`: "Hello World!".

The commit count asked for after it is not in the log: the boot ended first. The script is not a test in the suite, because it needs the internet.
