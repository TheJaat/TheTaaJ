# Time zones: TZ as POSIX writes it

*Journal entry #218 · J103's first part (the `libc` lane, TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by day, with quick checks only. The item: "Time zones: the tz database (or the zones in use) on the disk, `TZ`, `localtime` that means local". This part is `TZ` itself; the zone files are the second, so J103 stays open.*

## What it is

`localtime` was `gmtime`, and `mktime` was UTC. Now both are in the time zone `TZ` says, as POSIX writes it (`libc/c/time.c`):

| TZ | Means |
|---|---|
| `IST-5:30` | 5 h 30 min east of UTC, all year (POSIX counts west) |
| `EST5EDT,M3.2.0,M11.1.0` | daylight time from the 2nd Sunday of March to the 1st of November, at 2:00 |
| `AEST-10AEDT,M10.1.0,M4.1.0/3` | the southern hemisphere: summer across the new year, ending at 3:00 |
| `<+0330>-3:30` | a name in `<>`, digits and signs allowed |
| `PST8PDT,J60/2,J300/2` | days counted 1-365 without 29 February (`Jn`), or from 0 with it (`n`) |

- **Rules:** start and end at any time, `/hh[:mm[:ss]]`, even negative or past 24 hours, as POSIX 2024 allows. Daylight time named without rules has America's current ones, as glibc gives them.
- **`mktime`** honours `tm_isdst` as glibc does. With -1 it finds the offset under which the time is what it says.
  - In the hour that never happens (clocks going forward) it uses standard time's offset, so 2:30 becomes 3:30 daylight time.
  - In the hour that happens twice it takes the first, daylight time's.
  - POSIX leaves both choices to the library.
- **`tzset`** sets `tzname`, `timezone` and `daylight`. `strftime`'s `%z` and `%Z` give the zone's offset and name for the tm's `tm_isdst`.
- **`struct tm` keeps its layout:** no `tm_gmtoff` or `tm_zone`. libc++ and the LLVM port were built with today's struct, and a longer one would have `localtime_r` write past their copies.
- **TZ is read again whenever it changes,** under a lock of its own, held to copy a few hundred bytes: libc's own mutex (`pthread_mutex_lock`). (A first version spun on an int with `__atomic` builtins; tcc, which builds time.c in the TCC tests, has none. In the host test the two calls go to a spin lock of the test's own, `time_test_lock` and `time_test_unlock`, which the Makefile renames them to: our `pthread_mutex_t` isn't glibc's.)
- **No TZ, or an empty one, is UTC,** as before, so nothing changes for a program that never sets it. A zone's name (`Asia/Kolkata`, `:UTC`) is UTC too, until the zone files.

## Checked

- **`make libc-test`:** `time: 1800015 checks of 15 time zones, all the same as the host's` (new, `libc/c/time_test.c`).
  - time.c is built with its names prefixed `taaj_` and compared with glibc for the same TZ, field by field: `tzname`, `timezone` and `daylight`; `localtime` of 20 000 random times from 1971 to 2096 in each zone; `%z %Z`; and `mktime` back, with `tm_isdst` unknown, as found and the other way, and with fields out of range.
  - The zones include the five in the table, New Zealand, Nepal's 5:45, rule times with seconds and negative ones, and a day counted from 0.
  - In the hour that happens twice, glibc's choice depends on its search: in New York it takes daylight time, in Sydney standard. There either answer is taken, as long as it is that local time.
- **Where glibc is not POSIX,** the test says so and leaves it out:
  - glibc gives no daylight time before 1970 in a TZ string's zone; POSIX, musl and time.c apply the rules every year.
  - For `EST5EDT` without rules glibc reads New York's history from `/usr/share/zoneinfo/posixrules`; time.c gives the current rules.
  - For a rule that runs past the year's end, glibc takes the year from the UTC date, where POSIX writes rules in local dates.
- **`with programs clib`:** 6 new checks, on both CPUs. `IST-5:30` at the epoch is 05:30 with `%z %Z` = `+0530 IST`; New York in July is in daylight time. `mktime` of 2024-03-10 02:30 gives 03:30 daylight time, and of 01:30 on 3 November, said to be standard, the second one. No TZ is UTC.
- **`boot64-test` and `aarch64-keys-test`:** `library: 218 checks, all passed`.
- **`make conformance64-test` and `make aarch64-conformance-test`:** every result as before (70.6% and 69.5%): libc-test sets no TZ, so its tests stay in UTC.
- The full `make test64` is for the night.

## Testing note

| Do | You should see |
|---|---|
| `with programs clib` | `library: 218 checks, all passed` |
| A C program with `TZ=IST-5:30`: `strftime(..., "%H:%M %z %Z", localtime(&t))` for t = 0 | `05:30 +0530 IST` |
| `make libc-test` | `time: 1800015 checks of 15 time zones, all the same as the host's` |

Automated: `make libc-test` (in `make kernel64-test`); clib in `boot64-test` and `aarch64-keys-test` (all part of `make test64`).
