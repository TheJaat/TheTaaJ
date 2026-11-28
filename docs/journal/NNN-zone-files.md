# Zone files: TZ=Asia/Kolkata, and J103 done

*Journal entry #NNN · J103's second part (the `libc` lane, TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by day, with quick checks only. The item: "Time zones: the tz database (or the zones in use) on the disk, `TZ`, `localtime` that means local". The first part was TZ as POSIX writes it. This one is the database, so J103 is done.*

## What it is

- **A TZ that is not a POSIX string names a zone file:** `Asia/Kolkata`, `:America/New_York`, or a path from the root. Names are looked up in `/share/zoneinfo`, and a name with `..` in it is refused. Each file is TZif (RFC 8536), as the tz database's `zic` writes it (`libc/c/time.c`):
  - its transitions, every change of offset in the zone's history, found by halving;
  - before the first, the first type;
  - after the last, the footer: a POSIX string, through the reader the first part wrote.
- **The file is read whole and checked before any of it is used.** It is not a zone if:
  - a count is past what the file holds or past the limits (4096 transitions, 256 types, 512 bytes of names);
  - a type or name points at nothing, or a name doesn't end inside the names;
  - the times are out of order, or an offset is beyond ±26 hours.
  
  A file that isn't a zone, or isn't there, gives UTC, as for a TZ that is nothing.
- **`mktime` is one algorithm for both kinds of zone.** It reads the local time with each offset in force a day either side; a reading fits if the instant it gives has that offset. With `tm_isdst` -1, of two fitting readings the earlier, and of none the offset before. With `tm_isdst` 0 or 1, a fitting reading that is that; if none is, the offset of the nearest time that is. `%z` and `%Z` read the tm the same way.
- **`tzname`, `timezone` and `daylight` of a file**, as glibc gives them: its history's last standard name and offset, its last daylight name, and whether it ever had daylight time. India's is `IST/+0630` with `daylight` 1, for its summer time in 1942–45.
- **Leap seconds** ("right/" zones) are not counted.
- **On the disks** (`tools/put-zoneinfo.sh`, from the host's `/usr/share/zoneinfo`; the tz database is in the public domain):
  - the boot tests' disk has four zones (`TZ_TEST_ZONES`);
  - the run disks have 58: one or more for every offset there is, and the cities most people live by (`TZ_RUN_ZONES`);
  - the script with no zones named puts all 435 (3.5 MiB).
  
  A host without the tzdata package gets a warning and disks without zone files. A TZ naming a zone is then UTC there, and clib says it could not check.

## Checked

- **`make libc-test`:** `time: 2640843 checks of 15 time zones and 28 zone files, all the same as the host's`. time.c is built with `ZONEINFO` the host's, and compared with glibc over each zone's whole history from 1902 to 2096: `localtime`, `mktime`, `tzset`, `%z` and `%Z`.
  - The zones include the hard ones: Lord Howe's 30-minute daylight time, Casablanca's and Dublin's negative ones, Apia's day skipped at the date line, Troll's two hours, Chatham's 12:45, Kathmandu's 5:45, the `:name` form and a path.
  - `localtime` matches in every zone, at every time tried, with no exception.
  - Left out, and said in the test: `mktime` with `tm_isdst` against the date, in a zone file. glibc then takes the first time with that `tm_isdst` its search meets, stepping out a week at a time; time.c takes the nearest. POSIX leaves it open.
  - New York's and Dublin's files are also spoiled 400 ways, cut short and with bytes changed. Each is read as a zone or as nothing, never past its end; ASan watches.
- **`with programs clib`:** 3 new checks, on both CPUs. `Asia/Kolkata` at the epoch is 05:30, in 1944 summer time, with `daylight` 1 and `tzname[0]` IST. `:America/New_York` in July is EDT, -0400, from its footer. A zone with no file is UTC.
- **`boot64-test` and `aarch64-keys-test`:** `library: 221 checks, all passed`. The disk's root now has `share/` (`EXPECT_FILES`: 8 directories).
- **`make conformance64-test` and `make aarch64-conformance-test`:** every pass as before (70.6% and 69.5%): libc-test sets no TZ. On AArch64 three out-of-memory tests that fail fail as "timeout" this time, not "nostart": the known one of the memory lane.
- The full `make test64` is for the night.

## Testing note

| Do | You should see |
|---|---|
| `with programs clib` | `library: 221 checks, all passed` |
| A C program with `TZ=Asia/Kolkata`: `localtime` of 0 | 05:30, IST |
| `tools/put-zoneinfo.sh DISK` | `put-zoneinfo: 435 zones in /share/zoneinfo` |
| `make libc-test` | `time: 2640843 checks of 15 time zones and 28 zone files, all the same as the host's` |

Automated: `make libc-test` (in `make kernel64-test`); clib in `boot64-test` and `aarch64-keys-test` (all part of `make test64`).
