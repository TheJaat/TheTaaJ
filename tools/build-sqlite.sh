#!/bin/sh
# build-sqlite.sh - SQLite (ports/sqlite, webkit-1: WebKit's storage and
# libsoup's cookie jar) as a static library for TheTaaJ, and its boot
# test program.
#
#   usage: build-sqlite.sh ARCH OUT CFLAGS LDFLAGS LIBC_A
#
#   ARCH     x86_64 or aarch64
#   OUT      where it is built: OUT/src (sqlite3.c and sqlite3.h taken
#            from the release), OUT/obj, and the results:
#            OUT/include/sqlite3.h, OUT/lib/libsqlite3.a and
#            OUT/sqlite-test (ports/sqlite/sqlite-test.c)
#   CFLAGS   the Makefile's TAAJ_CFLAGS (or TAAJ_A64_CFLAGS)
#   LDFLAGS  its TAAJ_LDFLAGS (or TAAJ_A64_LDFLAGS); LIBC_A TheTaaJ's C
#            library
#
# The release (ports/sqlite/UPSTREAM: its "autoconf" tarball, which
# carries the amalgamation) is downloaded once into host-tools/ and
# checked against its SHA-256 every time. Only sqlite3.c and sqlite3.h
# are taken out of it, and ports/sqlite/sqlite-taaj.patch is applied to
# sqlite3.c (its random seed from getentropy). No configure script is
# run: the options are below.
set -eu
PORT_NAME=sqlite
PATCH=$(cd "$(dirname "$0")/.." && pwd)/ports/sqlite/sqlite-taaj.patch
. "$(dirname "$0")/port-common.sh"
port_args "$@"

VERSION=3550000
SHA256=1d9c4569215c99f8e8e1c4a8aa405a89105de45bb1ce010a6bfba9dfa74049e8
TARBALL=$PORT_ROOT/host-tools/sqlite-autoconf-$VERSION.tar.gz
port_fetch "$TARBALL" "https://sqlite.org/2026/sqlite-autoconf-$VERSION.tar.gz" "$SHA256" "SQLite $VERSION's source"

# The options (https://sqlite.org/compile.html), each for a reason:
#   SQLITE_THREADSAFE=1       serialized: WebKit uses connections from
#                             several threads
#   SQLITE_OMIT_LOAD_EXTENSION  no SQL statement can load code from a
#                             file (and no dlopen is linked)
#   SQLITE_TEMP_STORE=2       temporary tables, indices and the files of
#                             large sorts in memory unless a connection
#                             asks for files: a Web process has no
#                             writable directory, and others need not
#                             have /tmp
#   SQLITE_SECURE_DELETE      deleted content is overwritten with
#                             zeros, so cookies and history a user
#                             removes do not stay in the free pages
#   SQLITE_DEFAULT_FOREIGN_KEYS is not set: WebKit turns them on itself
#   HAVE_PREAD, HAVE_PWRITE   positioned reads and writes (one call, not
#                             lseek then read: safe between threads)
#   HAVE_LOCALTIME_R, HAVE_GMTIME_R, HAVE_STRERROR_R (POSIX's form)
#                             the thread-safe calls, which TheTaaJ's C
#                             library has (localtime would share one
#                             buffer between threads)
#   HAVE_FDATASYNC            the C library's (today the same as fsync)
#   SQLITE_TAAJ_GETENTROPY    the patch's: the random seed (WAL salts,
#                             random(), temporary names) from getentropy,
#                             which every program has; /dev/urandom is
#                             only a program's that was given /dev
# Sleeps use nanosleep (SQLite's default, HAVE_NANOSLEEP unset), which
# the C library has. Memory-mapped database I/O is off by itself on a
# system SQLite does not know (SQLITE_MAX_MMAP_SIZE 0, no mremap); only
# a WAL database's -shm index is mapped. SQLite's unix VFS needs nothing
# else: TheTaaJ's fcntl record locks are the process's, as POSIX says
# (locks-1), which is what its sharing of one lock state among a
# process's connections to a file assumes.
OPTIONS="-DSQLITE_THREADSAFE=1 -DSQLITE_OMIT_LOAD_EXTENSION=1 -DSQLITE_TEMP_STORE=2 -DSQLITE_SECURE_DELETE=1 \
-DHAVE_PREAD=1 -DHAVE_PWRITE=1 -DHAVE_LOCALTIME_R=1 -DHAVE_GMTIME_R=1 -DHAVE_STRERROR_R=1 -DHAVE_FDATASYNC=1 \
-DSQLITE_TAAJ_GETENTROPY=1"

# The sources, taken out again (and everything compiled again) when
# anything that shapes the build changes.
headers=$(find "$PORT_ROOT/libc/include" -name '*.h' | sort)
stamp=$( (echo "$VERSION $ARCH $CFLAGS $LDFLAGS $OPTIONS $PORT_CC"; cat "$0" "$PORT_ROOT/tools/port-common.sh" "$PATCH" $headers) | sha256sum | cut -d' ' -f1)
SRC=$OUT/src
OBJ=$OUT/obj
if [ ! -f "$OUT/.taaj-stamp" ] || [ "$(cat "$OUT/.taaj-stamp")" != "$stamp" ]; then
    echo "build-sqlite: taking the sources out into $OUT..."
    rm -rf "$SRC" "$OBJ" "$OUT/include" "$OUT/lib" "$OUT/.taaj-stamp"
    : > "$OUT/warnings.log"
    mkdir -p "$SRC" "$OBJ" "$OUT/include" "$OUT/lib"
    tar -xzf "$TARBALL" -C "$SRC" --strip-components=1 \
        "sqlite-autoconf-$VERSION/sqlite3.c" "sqlite-autoconf-$VERSION/sqlite3.h"
    patch -s -d "$SRC" -p1 < "$PATCH" || port_fail "the patch does not apply"
    cp "$SRC/sqlite3.h" "$OUT/include/"
    echo "$stamp" > "$OUT/.taaj-stamp"
fi

port_compile "$SRC/sqlite3.c" "$OBJ/sqlite3.o" $OPTIONS
port_archive "$OUT/lib/libsqlite3.a" "$OBJ/sqlite3.o"

# The test, with every warning an error.
TEST=$PORT_ROOT/ports/sqlite/sqlite-test.c
if [ ! -f "$OBJ/sqlite-test.o" ] || [ -n "$(find "$TEST" "$PORT_ROOT/tools/port-test.h" "$OUT/.taaj-stamp" -newer "$OBJ/sqlite-test.o")" ]; then
    echo "  CC      sqlite-test.c ($ARCH)"
    clang $TEST_CFLAGS $MAP -I "$OUT/include" -I "$PORT_ROOT/tools" -c "$TEST" -o "$OBJ/sqlite-test.o" \
        || port_fail "sqlite-test.c did not compile"
fi
port_link "$OUT/sqlite-test" "$OBJ/sqlite-test.o" "$OUT/lib/libsqlite3.a"
echo "build-sqlite: $OUT/lib/libsqlite3.a ($(wc -c < "$OUT/lib/libsqlite3.a") bytes), $OUT/sqlite-test ($(wc -c < "$OUT/sqlite-test") bytes)"
