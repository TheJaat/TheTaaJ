# Writing a C program for TheTaaJ

How to write a program in C, build it on Linux, put it on TheTaaJ's disk and run it. The story of how the library came to be is in journal entries 036 to 043; this page is only the recipe.

## What you need

- `clang` and `lld` on the host (`sudo apt install clang lld`). GCC will not do: it has no target for a bare x86-64 machine without building a cross-compiler.
- TheTaaJ built once (`make run64` does it).

## The short way

Put the program in `libc/programs/`, one file:

```c
/* libc/programs/mine.c */
#include <stdio.h>

int main(int argc, char **argv)
{
    printf("hello from mine, with %d arguments\n", argc - 1);
    return 0;
}
```

Close QEMU if it is running (the disk is QEMU's while it runs), and:

```
make cput C=mine
make run64
```

and type `mine one two`. `make cput` builds `libc/programs/mine.c`, links it with the library, and puts the result on `build/taaj-disk.img`, the disk `make run64` uses.

The program stays on that disk. It is *not* added to the programs the tests use or to the disk a fresh checkout builds; for that, add its name to `C_PROGRAMS` in the Makefile.

## The long way: any files, anywhere

`make cput` is three commands. For a program of several files, or one that lives outside this repository, run them yourself from the root of TheTaaJ:

```
make libc64        # once, and after the library changes: makes build/c/libc.a

CFLAGS="--target=x86_64-unknown-none-elf -std=c11 -O2 -Wall -Wextra \
        -ffreestanding -fstack-protector-strong -Xclang -fstack-clash-protection \
        -fno-pic -mno-red-zone -nostdlibinc -isystem libc/include"

clang $CFLAGS -c ~/shout/main.c  -o /tmp/main.o
clang $CFLAGS -c ~/shout/shout.c -o /tmp/shout.o

ld.lld -static -nostdlib --gc-sections -s -T user/user.ld \
       /tmp/main.o /tmp/shout.o build/c/libc.a -o /tmp/shout

tools/tfstool-rs/target/release/tfstool put build/taaj-disk.img shout /tmp/shout
```

Three things are needed from TheTaaJ, and only three:

| What | Where | What it is |
|---|---|---|
| The headers | `libc/include/` | what the library's functions are called and take |
| The library | `build/c/libc.a` | the functions themselves, and the code that runs before `main` |
| The linker script | `user/user.ld` | where in memory a TheTaaJ program is put |

### What the flags are for

| Flag | Why |
|---|---|
| `--target=x86_64-unknown-none-elf` | Code for an x86-64 machine with no operating system the compiler knows about. Without it Clang builds a Linux program. |
| `-ffreestanding` | Do not assume the host's C library: no "I know what `printf` does, I will call `puts` instead". |
| `-nostdlibinc -isystem libc/include` | Do not look in `/usr/include`; look in TheTaaJ's headers. Clang's own (`stddef.h`, `stdint.h`, `stdarg.h`, `stdbool.h`, `limits.h`) are still found. |
| `-mno-red-zone` | Do not use the memory just below the stack pointer without moving it. |
| `-fno-pic` | The program is linked for one fixed address; it does not need to work at any other. |
| `-fstack-protector-strong` | A function with an array or an address-taken local checks a guard value before it returns; the library's `__stack_chk_fail` stops the program if it was overwritten. |
| `-Xclang -fstack-clash-protection` | A frame bigger than a page is entered a page at a time, so the guard page under a stack is hit, not stepped over. Clang takes it only for the systems it knows, so it goes straight to the compiler proper. |
| `ld.lld -static -nostdlib` | One file with everything in it, and no host libraries. |
| `--gc-sections -s` | Leave out what is not used, and the symbol names. |
| `-T user/user.ld` | Lay the program out as TheTaaJ loads it. |

The object files come before `libc.a` on the linker's command line: a library is searched for what the files before it still need.

## What a program is given

- **Its arguments**, as `argc` and `argv`, divided as the shell divided them (`mine "two words" three` is two arguments). `argv[0]` is the name the program was started by, as on Unix: `mine` for `mine "two words" three`, `tools/mine` for `tools/mine`. The program can also learn its own file, as a path from the root (`/mine`), from `__taaj_executable()` (declare it `const char *__taaj_executable(void);`; null for a program built into the kernel image): what Linux tells a program in `/proc/self/exe`. LLVM's `getMainExecutable` uses it, and clang finds its headers with it.
- **Standard output** (`stdout`, descriptor 1): the screen, or a file (`mine > out`), or the next program (`mine | wc`).
- **Standard error** (`stderr`, descriptor 2): the screen, unless the line said otherwise (`2> FILE`, `2>&1`: j82-shell-1, at the keyboard as in `sh`). Complaints go here, so that they are seen even when the output is going into a file.
- **Standard input** (`stdin`, descriptor 0): a file (`mine < notes`), the program before it (`cat notes | mine`), or — with neither — **the keyboard**. From the keyboard a program gets whole lines: the shell shows what is typed and lets Backspace correct it, and Enter sends the line. Ctrl+D at the start of a line ends the input (`fgets` returns `NULL`); Ctrl+C stops the program. A program started in the background (`mine &`) has no input at all. `isatty(0)` says whether the input is being typed.
- **Its exit code**: what `main` returns, or what `exit` is given. The shell says so when it is not 0.

### Files are not given unless asked for

A program started by name can open **no files at all**. `fopen` and `open` fail, and `strerror(errno)` says `this program was not given the files`. Whoever starts the program decides:

```
mine notes                  no files: fopen fails with EACCES
with readonly mine notes    may read every file, change none (writing fails with EROFS)
with files mine notes       may read and change files
```

A program that only reads standard input and writes standard output needs neither: `mine < notes > out` works, because the *shell* opened those files.

## What the library has

| Header | What is in it |
|---|---|
| `stdio.h` | `printf` `fprintf` `snprintf` `sprintf` and their `v` forms; `puts` `fputs` `putchar` `putc` `fputc`; `fopen` `fdopen` `fclose` `fflush` `setvbuf`; `popen` `pclose` (a command, with a pipe to it); `fgetc` `getc` `getchar` `ungetc` `fgets`; `scanf` `fscanf` `sscanf` and their `v` forms; `fread` `fwrite`; `fseek` `ftell` `rewind`; `feof` `ferror` `clearerr` `fileno`; `perror`; `remove` `rename`; `stdin` `stdout` `stderr` |
| `stdlib.h` | `malloc` `calloc` `realloc` `free`; `exit` `_Exit` `atexit`; `getenv` `setenv` `unsetenv` `putenv` (passed to a program it starts, through init; one the shell starts has none); `system` (commands, pipes and redirections without a shell: below); `rand` `srand`; `strtol` `strtoul` `atoi` `atol`; `abs` `labs`; `qsort` `bsearch` |
| `string.h` | `strlen` `strnlen` `strcmp` `strncmp` `strcpy` `strncpy` `strcat` `strncat` `strchr` `strrchr` `strstr` `strspn` `strcspn` `strdup` `strndup` `stpcpy` `strerror` `strerror_r` `strsignal`; `memcpy` `memmove` `memset` `memcmp` `memchr` |
| `ctype.h` | `isalpha` `isdigit` `isalnum` `isupper` `islower` `isxdigit` `isspace` `isblank` `isprint` `isgraph` `ispunct` `iscntrl`; `toupper` `tolower` |
| `errno.h` | `errno`, and the numbers Linux uses for the errors that can happen here |
| `unistd.h` | `read` `write` `close` `lseek` `unlink` `isatty` `_exit`; `dup` `dup2` `fsync`; `getcwd` `chdir` `rmdir` `access` `truncate` `ftruncate` `readlink`; `getpid` `sysconf` `getpagesize` `usleep`; `getopt`; `pipe` `pipe2`; `fork` (which fails with `ENOSYS`); `execv` `execve` `execvp` `execvpe` (J57: the pid kept); `environ` (empty) |
| `strings.h`, `libgen.h`, `fnmatch.h`, `glob.h` | `strcasecmp` `strncasecmp`; `basename` `dirname`; `fnmatch`; `glob` `globfree` |
| `spawn.h`, `sys/wait.h` | `posix_spawn` `posix_spawnp`, with file actions (`adddup2` `addopen` `addclose`); `waitpid` `wait` `wait3` `wait4` `waitid`, with `WUNTRACED` and `WCONTINUED` (see "Starting another program") |
| `fcntl.h` | `open` `fcntl`, and `O_RDONLY` `O_WRONLY` `O_RDWR` `O_CREAT` `O_EXCL` `O_TRUNC` `O_APPEND` and the rest of the `O_` flags |
| `sys/stat.h` | `stat` `fstat` `lstat` `mkdir` `chmod` `umask`: a file's kind, size, a number for it and its change stamp (`st_mtime`, below); no owners or permissions are kept. `utimensat` `futimens`, and `utime` (`utime.h`) and `utimes` (`sys/time.h`), mark a file changed |
| `dirent.h` | `opendir` `readdir` `rewinddir` `closedir` |
| `sys/mman.h` | `mmap` `munmap`: a file is read into memory, not mapped; changes are not written back |
| `signal.h` | `signal` `sigaction` `raise` `kill` `sigprocmask`: only signals a process sends itself |
| `math.h` | all of C's functions, for `double`, `float` and `long double`: musl's (`libc/c/libm`), within an ulp or two of the exact answer |
| `pthread.h` | `pthread_create` `pthread_join` `pthread_detach` `pthread_exit` `pthread_self`; mutexes (normal, recursive, error-checking), condition variables, rwlocks, `pthread_once`, keys. Threads are real and run on every CPU; `errno` is each thread's own |
| `termios.h` | `tcgetattr` `tcsetattr`: the line edited by the terminal or every key as it comes (`ICANON`), `ECHO`, `ISIG`; the size through `ioctl`'s `TIOCGWINSZ` |
| `wchar.h`, `wctype.h` | wide characters as Unicode code points, UTF-8 outside: conversions, the wide string functions, `wcwidth`, wide streams and `swprintf`; Unicode's classes and case mapping |
| `time.h` | `time` `clock` `clock_gettime` `nanosleep` |
| `sys/types.h` | `ssize_t` `off_t` `pid_t` `uid_t` `mode_t` and the other POSIX types |

Each header says in its comments what its functions do and where they differ from other systems.

### Starting another program

```c
#include <spawn.h>
#include <sys/wait.h>

char *args[] = { "chello", "one", "two", NULL };
pid_t child;
int error = posix_spawnp(&child, "chello", NULL, NULL, args, NULL);
if (error == 0) {
    int status;
    waitpid(child, &status, 0);
    if (WIFEXITED(status)) printf("chello said %d\n", WEXITSTATUS(status));
}
```

- The program must be run `with programs` (`with programs mine`): that gives it the files and the right to start programs. Otherwise `posix_spawn` returns `EPERM`.
- `posix_spawnp` finds a bare name (`chello`) in the root, as the shell does; `posix_spawn` takes the name as a path from the current directory.
- The new program gets its arguments (`argv[0]` included), its file, this program's current directory, standard output and standard error, and the same services as this one - no more. It gets no standard input.
- File actions (redirections) cannot be added yet: `posix_spawn_file_actions_addopen` and its kin return `ENOSYS`.
- `waitpid` gives the exit code (`WEXITSTATUS`), or a signal (`WTERMSIG`): `SIGSEGV` for a program the kernel killed for breaking a rule, `SIGKILL` for one stopped by Ctrl+C or `kill`. With `WUNTRACED`, a child stopped by `SIGSTOP` or an uncaught `SIGTSTP` is reported too (`WIFSTOPPED`, `WSTOPSIG`), and with `WCONTINUED` one continued by `SIGCONT` (`WIFCONTINUED`). With `WNOHANG` as well, `waitpid` returns 0 if nothing asked for has happened yet; each stop and continue is told once.

This is how `clang x.c -o x` works on TheTaaJ: clang starts `/ld.lld`.

## What it does not have

Code that needs any of these will not compile or link:

- **An exact `strtold`**: a long double is read through a double, so text with more digits than a double keeps is not rounded to the nearest long double.
- **Processes, the Unix way**: `fork` is declared but fails (`ENOSYS`); the `exec` family (`execv`, `execve`, `execvp`, `execvpe`) replaces the program and keeps its process ID (J57, journal j57-5): the new program gets the arguments, the environment, the current directory, every descriptor not marked close-on-exec (closed by the kernel at the swap) - standard input too, the keyboard among them, so the new program reads what is typed next (j57-7, once init gives the keyboard to be handed on: its journal) - the signal mask and the ignored signals, and whoever waits for the process sees the new program end; an exec that fails returns -1 with the caller as it was; `pipe` gives a channel as two descriptors, which `posix_spawn`'s file actions can hand a program as its input or output; a file can be handed the same way, as a stream the file service keeps. `system` and `popen` start a plain pipeline themselves - words split as `sh` does (quotes and backslashes too), pipes (`|`) and redirections (`<`, `>`, `>>`, `2>`, `2>&1`, `>&2`), each program by `posix_spawnp` - and hand anything more to `/sh -c`: lists (`;`, `&&`, `||`), variables, `$(...)`, wildcards, and builtins such as `cd` and `exit`. `sh` is a C program on the disk (`libc/programs/sh.c`, its language in `libc/src/sh.rs`); it has no `if`, `for`, `while`, `case`, subshells, here-documents or `&` yet, and refuses them by name (journal entry 081). Without `/sh`, such a command is refused (-1, `ENOSYS`, a line on standard error). A program starts another with `posix_spawn` (above). Signals reach a process only from itself (`raise`, or `kill` of its own number).
- **Links, owners, permissions and times of day for files**: `link` and `symlink` fail with `EPERM`; every owner is 0. `flock` and `fcntl`'s locks fail with `ENOLCK`. A file's `st_mtime` (and `st_atime`, `st_ctime`) is its change stamp, not a time of day: a number the file system gives each change, so the file changed later has the higher one - what `make` needs - but it says nothing about when. It is at least 1. A stamp can be made newer (`utimensat` with no times or `UTIME_NOW`) but not set: a time given as a time fails with `EPERM`.
- **Sleeping by seconds**: `nanosleep` and `usleep` are there, `sleep` is not. (`time`, `clock` and `clock_gettime` count from the moment the system started.)
- Locales other than "C": text is always UTF-8.

And things that are there but are not what a Unix program expects:

- `rename` onto a file that exists fails with `EEXIST`; it does not replace it.
- An open file follows its *name*: if another program renames or removes it meanwhile, the descriptor reads whatever has that name now, or fails.
- No single block of memory can be bigger than 128 MiB, and a program file no bigger than 128 MiB either.
- `printf` and `write(1, …)` do not come out in the order they were called: `printf`'s text waits in a buffer (for the end of the line on the screen, for 4096 bytes otherwise). Use one or the other, or `fflush(stdout)` between.
- Text still in a buffer is lost if the program is stopped with Ctrl+C or ends with `_exit`.

## When it does not work

| What you see | What it means |
|---|---|
| `fatal error: 'something.h' file not found` | The library has no such header. See the two lists above. |
| `ld.lld: error: undefined symbol: something` | The header may exist, but the library has no such function — or `libc.a` is not last on the linker's line. |
| `unknown command: mine (try help)` in the OS | It is not on the disk: `tfstool ls build/taaj-disk.img`. |
| `tfstool put` fails or the file does not appear | QEMU was running. Close it, put the file again. |
| `this program was not given the files` | Start it `with readonly mine …` or `with files mine …`. |
| The program seems to hang, doing nothing | It is reading standard input, and that is the keyboard: type a line, or Ctrl+D for "no more". |
| Output is missing at the end | The program ended by `_exit` or was stopped; or it printed without a new line and is still running. |
| `mine exited with code N` | `main` returned N. |
| A line like `[process] page fault at 0x… in user mode` in the terminal `make run64` was started from | The program crashed (a bad pointer, most often) and the kernel ended it. The address is the instruction that did it. |

To see what a program printed after the fact, look in the terminal `make run64` was started from: everything shown on TheTaaJ's screen is also written there.

## A program that also runs on Linux

If a program uses only what is in the table above, the same file compiles on the host with the host's compiler and library:

```
cc -std=c11 -Wall -Wextra mine.c -o mine-host
```

That is the quickest way to find out whether a bug is in the program or in TheTaaJ's library: run both on the same input and compare. `libc/programs/cwords.c` is tested exactly this way on every `make test64`.

## C++

A C++ program is built the same way, from one `.cpp` file in `libc/programs/`, and linked with LLVM's C++ library (`ports/llvm`, built for TheTaaJ by `tools/build-cxx.sh`) as well as the C library:

```
make cxx64 CXX_PROGRAMS=mine        # libc/programs/mine.cpp -> build/cxx/x86_64/bin/mine
tools/tfstool-rs/target/release/tfstool put build/taaj-disk.img mine build/cxx/x86_64/bin/mine
```

The first `make cxx64` builds `libc++.a`, which takes a few minutes; after that only the program is compiled. Exceptions, `dynamic_cast` and `typeid`, global constructors and destructors, the containers and algorithms, `iostream`, `<format>` and `<regex>` work; `libc/programs/cxxlib.cpp` checks them all. `std::thread`, `std::mutex` and `thread_local` work too, on real threads. What is left out: `<filesystem>`, `std::random_device`, wide characters (`std::wstring`: libc++ is built without them), and every locale but "C". The linker script is `user/cxx.ld`, not `user.ld`: it keeps the tables an exception needs to find its way up the stack, and `--eh-frame-hdr` makes the linker add a sorted index to them, so that a throw finds its way faster.
