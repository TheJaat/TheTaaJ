# The night of 2026-11-29, continued: the network, and what the TCC tests found

*Journal entry #NNN · the night test (the `ci` lane, TheJat-WSL), after entry 193. The queue was the `libc` lane's twenty branches, stacked, run as TheJat-WSL/libc.*

## A minute without the network ended the night

j86-small passed its third try (main had moved twice under it: rule 15). Then `push`, which sends the passed merge to the server before merging, asked GitHub whether TheKernel has a `j86-small` branch, and the name `github.com` did not resolve: `ssh: Could not resolve hostname github.com: Temporary failure in name resolution`. `run` raised, and nothing caught it: the night ended, with the branch passed and not merged.

The network was back a minute later. The merge was finished by hand, exactly as `merge_now` does it (main unchanged since the test, one unnumbered entry, both pushes, `tools/merge-item.py` with the entry's title as the README row): entry 204. The queue went on from j11-wide in a new run.

**Now `run` tries git's calls to the server again while the network is down**: `fetch`, `ls-remote`, `push` and `pull`, when git says the network failed (the name not found, a connection timed out, refused or dropped), once a minute, ten times. Anything else fails at once as before; a push refused because the branch moved says none of those words.

## Loading the runner started a night

To check the new retries, a test loaded `tools/night-test.py` and called `run` with an address that cannot resolve. The file ends in `main()`, unguarded, so loading it started a second night beside the real one, in the same tree. It did no harm: without `--merge`, and with its queue's first branch already merged, it stopped before checking anything out (it fetched, and wrote a report, removed). Now `main()` runs only when the file is run: `if __name__ == "__main__"`.

## What the TCC tests found in the libc lane's branches

The twenty branches were made by day with quick checks. The night's TCC and libmake tests build the C library with tcc on TheTaaJ, link every C program with it, and hold what tcc wrote there to what the same tcc writes on the host. tcc is a small compiler, and the branches had grown past it. `tcc-compat` and `tcc-int128`, at the end of the queue, fixed it all at once, so every branch before them would have failed its night. Each fix was put into the branch that brought the problem, taken from tcc-compat and tcc-int128 where they had one, and merged forward into the branches stacked on it where those changed the same lines. When the two come, what they change is already there, and they merge in cleanly.

| Branch | What failed | The fix there |
|---|---|---|
| j33-hexfloat | `unsigned __int128` in format.c and float.c: tcc has none | `libc/c/u128.h`, two 64-bit halves where there is no 128-bit integer; libc-test checks printf built both ways |
| j34-math | on AArch64, tcc's library did not link (`modfl`, `exp2l`, `powl`); on the PC, `tcc-test.sh` asked for libm objects build.taaj does not compile | AArch64 builds all of musl's long double functions; TheKernel's tcc-test.sh expects build.taaj's |
| j86-small | **libc++ did not build**: `mkstemp(char *template)` - a keyword in C++, which includes stdlib.h | the parameter is `pattern` |
| j11-wide | **libc++ did not build**: its TheTaaJ case defined a `locale_t` of its own, and the library now has one | libc++'s fallbacks leave out what the library has (`locale_t`, the wide `_l` functions) |
| j86-regex | tcc's AArch64 linker cannot place a thread-local (iconv's UTF-8 switch) | iconv converts through `utf8_mbrtowc.c` and `utf8_wcrtomb.c` |
| j86-headers | the same, ftw's callback | ftw through nftw.c's walk (`__taaj_ftw`) |
| j86-complex | tcc has no complex numbers; clib's decimal long double constants differ between the 80-bit host and 128-bit AArch64; the support library's member with `__mulsc3` needs `__multf3` on the PC | clib checks complex numbers where the compiler has them; the constants in hexadecimal; `__mulsc3` and `__muldc3` in complex_ops.c |
| j103-tz, j103-zonefiles | `__atomic` builtins in time.c: tcc has none | the zone's lock is libc's mutex |

Two of these (j86-small, j11-wide) were not tcc's: libc++, which `make test64` builds before it tests anything, did not compile. Nobody had built it since j86-small; a branch's quick checks are libc-test and the boot tests, which build no C++.

Before each fix was pushed: libc-test, libc on both CPUs, the cross tcc on the files it changed, and the boot test where clib's checks changed. Then all the branches left, merged onto main in the queue's order: no conflict but the work list, libc++ built on both CPUs, `cxx64-test`, and the four TCC and libmake tests passed.

## Found earlier tonight, for other lanes

- **tcc exits 0 after a write that did not fit** (the `files` lane). k177's TCC test filled its 16 MiB disk: clib was written cut short, tcc said nothing and exited 0, and the program failed later as "not a program". The disks are 32 MiB now (k177); tcc, or the write under it, should say so.

## Testing note

| Do | You should see |
|---|---|
| The network down for a minute while the night test fetches or pushes | `night-test: git ls-remote: the network failed (...) - again in 60 s`, and the night going on |
| `python3 -c 'import importlib.util as u; s = u.spec_from_file_location("n", "tools/night-test.py"); s.loader.exec_module(u.module_from_spec(s))'` | nothing: no night starts |

Automated: the night test itself (`tools/night-test.py`).
