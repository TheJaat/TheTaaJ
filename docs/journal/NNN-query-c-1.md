# Queries from C: fs_query.h, fs_index.h and fs_attr.h (query-c-1)

*Journal entry #NNN · query-c-1, written on TheJat-WSL, 2026-12-09, after the user's "go ahead with the C query API". After live-1 (J113), whose queries it opens from C.*

## Why

Attributes (J111), indexes and queries (J112) and live queries (J113) could be used from Rust and from the programs `attr`, `index` and `query`. A C program had only `sys/xattr.h`, which writes bytes and cannot say that they are an int32. An index needs that, so a C program could not make a file that a query finds by number, and it could not ask a query at all. Haiku has a C API for all of this, and a program written for it is the one most likely to want these calls. So TheTaaJ now has Haiku's calls, with Haiku's names and type codes.

## What it is

- **`fs_attr.h`**: an attribute with its type.
  - `fs_write_attr(fd, name, type, pos, buffer, length)` and `fs_read_attr(fd, name, type, pos, buffer, length)`, `fs_stat_attr` (type and size) and `fs_remove_attr`.
  - The attribute directory: `fs_open_attr_dir(path)`, `fs_fopen_attr_dir(fd)`, `fs_read_attr_dir`, `fs_rewind_attr_dir`, `fs_close_attr_dir`.
  - The type codes are Haiku's: `B_STRING_TYPE` ("CSTR"), `B_INT32_TYPE` ("LONG"), `B_INT64_TYPE`, `B_DOUBLE_TYPE`, `B_BOOL_TYPE`, `B_TIME_TYPE`, `B_RAW_TYPE`. TaajFS used these codes from J111 on, so they needed no translation.
- **`fs_index.h`**: `fs_create_index(path, name, type, flags)`, `fs_remove_index`, `fs_stat_index`, and the index directory (`fs_open_index_dir`, `fs_read_index_dir`, `fs_rewind_index_dir`, `fs_close_index_dir`).
- **`fs_query.h`**:
  - `fs_open_query(directory, query, flags)` returns a `DIR`. `fs_read_query` (or `readdir`) reads it, and each name is the path of a match from the directory asked. `fs_close_query` ends it.
  - `get_path_for_dirent(entry, buffer, length)` gives the whole path from the root, which `d_name` may be too short for.
  - With `B_LIVE_QUERY`, the `DIR` holds the matches of when it was opened. Then `fs_read_query_update(query, update, timeout)` gives each change: `B_ENTRY_CREATED` or `B_ENTRY_REMOVED` with a path, `B_QUERY_OVERFLOWED`, or `B_QUERY_ENDED`. It returns 1 for a change, 0 if none came within `timeout` milliseconds (-1 waits), and -1 with errno.
- **libc**: `libc/src/fsquery.rs`, on `taaj::files`. The `DIR` of `status.rs` gained a constructor for a list of names and room for a live query. `xattr.rs`'s helpers are now shared with it.

## Design decisions

- **A path instead of a device number.** Haiku names a volume by its `dev_t`. TheTaaJ has no device numbers a program could give, and its QUERY asks a directory anyway. So a query takes a directory, and the index calls take any path on the volume. Everything else keeps Haiku's shape, so a port changes only that argument.
- **A query is a `DIR`**, as on Haiku, where `fs_open_query` also returns a `DIR *`. `readdir` and `fs_read_query` are the same call, and the attribute and index directories are `DIR`s too, so `closedir` closes any of them.
- **errno, not Haiku's status codes.** The rest of the C library returns -1 and sets errno, and mixing the two would be worse than differing from Haiku. A missing attribute or index is ENOENT (Haiku's B_ENTRY_NOT_FOUND), not ENODATA as `getxattr` says.
- **Live updates are read, not sent to a port.** Haiku sends each change as a BMessage to a port it is given. TheTaaJ has no BMessage, and the live query is already a channel, so the program asks for the next change with a timeout. Overflow and end are two more opcodes, because Haiku has no word for them.
- **A live query's first answer is read at open.** `fs_open_query` reads ENTERED events up to CURRENT, so the `DIR` reads as a plain query does, and every update after it is a change.
- **`pos` is honoured, but a value is still kept whole.** Writing at `pos` reads the value, writes into a copy, and writes it back. Writing at a position into a value of another type starts from nothing, since the old bytes mean something else.

## How it was written

The Rust side first, then the headers, then the checks in `clib.c`, which runs on both CPUs in the boot tests and is compiled by TCC too.

## Bugs

1. **`LiveQuery::next` would overflow** on "wait for ever": it added the ticks to the clock. It now saturates, and so does `Watch::next`, written the same way.

## How I checked it

- **`clib`'s `queries()`**, 32 new checks (321 in all):
  - Typed values: written, read back, stat'ed, written at a position, refused when they cannot be of their type, and seen by `getxattr` too.
  - An index made, refused twice (again, and of raw values), stat'ed and listed.
  - A query answered from the index in order, with `get_path_for_dirent`, ERANGE, and a query of a subdirectory.
  - The refusals: not a query (EINVAL), nothing indexed (ENOTSUP), a file asked (ENOTDIR).
  - A live query's first answer, then no change, then a file coming into range, going out of it, and being removed. `fs_read_query_update` on a query that is not live (EINVAL). Then the index removed, which ends it.
- `make boot64-test`, then `tcc64-test`, `aarch64-tcc-test`, `libmake64-test`, `aarch64-libmake-test` and `aarch64-test`: `clib` built by Clang, by TCC on TheTaaJ, and by make on TheTaaJ, on both CPUs.
- The headers compile as C11 and as C++ with `-Wall -Wextra`.

## Not done

- **No Haiku `BQuery` or `BNode`.** Those are C++ classes over these calls, for the Haiku API layer if it ever comes.
- **`fs_open_query` waits up to ten seconds** for a live query's first answer, and fails with ETIMEDOUT after that.
- **A volume's indexes are found from a path**, so there is no `fs_open_index_dir(dev_t)`, and no `fs_stat_dev` or `next_dev` to walk volumes with.

## What I learned

- Haiku's API fitted almost unchanged because TaajFS had kept Haiku's type codes from the start. The only real change was the device number.

## Testing note

- `make boot64-test`: the line "library: 321 checks, all passed" in `build/serial64.log`.
- From C on TheTaaJ: `#include <fs_query.h>`, `fs_open_query("/", "rating > 3", 0)`, and `readdir` the result.
