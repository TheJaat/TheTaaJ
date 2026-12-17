# libc's terminal: getpass reads the keyboard, never a pipe; /dev/tty read-write is the terminal (j65-tty-1, J65)

*Journal entry #NNN · TheJat-WSL, the night of 2026-12-16 to 17. On `rows-true-2`. libc (J65's /dev/tty, entry 127), found while building git-login-1.*

## The bug

git-login-1 runs `git credential fill` from TheTaaJ's own git remote helper, git's input being a channel the helper keeps open until git's output closes. With no login and no credential helper, git asked for the user name, and **waited for ever**. I put that down to /dev/tty, but it was not:

- The port builds git with `uname_S=TheTaaJ`, a system config.mak.uname does not know, so HAVE_DEV_TTY is not set, and git's prompt is plain `getpass()` (compat/terminal.c).
- **libc's `getpass` read standard input.** That was the helper's channel, still open, so it waited for a line that never came, while the helper waited for git.

glibc does the same when there is no /dev/tty; musl's getpass returns NULL. On TheTaaJ, /dev/tty already means "the keyboard, if this program has one", so musl's way is the right one: a password is asked of a person, and never read from what a program was handed as its input.

The second half: `/dev/tty` opened to read and write was standard error, the screen alone. A program that opens it O_RDWR and reads (git built with HAVE_DEV_TTY, editors, pagers) got EBADF on the read.

## What changed

- **`getpass`** (libc/c/termios.c) opens `/dev/tty` to read. With no keyboard it returns NULL with ENXIO, and it reads nothing. The echo is turned off on that descriptor, and the prompt goes to the screen, as before.
- **`/dev/tty`** (libc/src/descriptors.rs):

  | Opened | With a keyboard | Without |
  |---|---|---|
  | O_RDONLY | the keyboard | ENXIO |
  | O_WRONLY | the screen | the screen |
  | O_RDWR | **the terminal**: keyboard in, screen out (was the screen alone) | **ENXIO** (was the screen) |

  The new kind, `Open::Terminal`:
  - reads as standard input does when it is the keyboard;
  - writes as standard error does;
  - is a tty, with F_GETFL O_RDWR;
  - polls as the keyboard, and always writable;
  - is not handed down to a child, as the keyboard on 0 is not: a child reaches the keyboard and the screen itself.
- **git_remote.rs:** the comment that blamed /dev/tty now says what it was. The helper still sets `GIT_TERMINAL_PROMPT=0`: no prompt is wanted there, and now one would fail at once rather than wait.

## Testing note

`dev.c` (handles-test), 29 checks, 6 new:

- **in the program, started at the shell (the keyboard its input):**
  - /dev/tty read-write is a terminal with F_GETFL O_RDWR;
  - it writes to the screen;
  - it polls writable;
  - /dev/tty to read is the keyboard;
- **in a child whose input is a pipe holding "secret" (one check of five steps, numbered 2 to 6, the failing step's number as its exit code):**
  - /dev/tty read-write gives ENXIO;
  - to read gives ENXIO;
  - to write is still the screen;
  - `getpass` returns NULL with ENXIO;
  - and "secret" is still in the pipe to be read.

Results:

- **`handles64-test`** passed ("dev: 29 checks, all passed"), and so did **`aarch64-handles-test`**.
- **`githttp64-test`** passed: logins by address and by helper; a wrong password and none refused.
- **The bug put back** (getpass reading standard input, `dup(STDIN_FILENO)` for the open): handles64-test failed, "dev: failed: with a pipe for its input: no /dev/tty to read, and getpass reads no pipe (errno: the step) (errno 5)", which is step 5, getpass. Then the change was restored and rebuilt.
