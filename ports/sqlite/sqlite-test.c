/* sqlite-test.c - SQLite on TheTaaJ (ports/sqlite, webkit-1), run in a
 * boot by tools/port-boot-test.sh with the files and the right to start
 * programs (itself, once):
 *
 *   - the library is the one built (version, thread safety, options);
 *   - a database made, filled through prepared statements with every
 *     kind of value, read back and summed, rolled back, made durable:
 *     closed, opened again and found whole by integrity_check;
 *   - two connections in one process, in rollback-journal mode: a
 *     read held by one while the other reads and then writes, a
 *     journal left by an unfinished write not taken for a hot one;
 *   - WAL mode (WebKit's): two connections share the -shm index, a
 *     reader keeps its snapshot while a writer commits, a second writer
 *     is told SQLITE_BUSY at once and waits with a busy timeout, a
 *     checkpoint empties the -wal, the last close removes both files;
 *   - two processes (the program started again as `sqlite-test hold`):
 *     the child's unfinished write blocks the parent's and its journal
 *     is not taken for a hot one; its WAL write transaction blocks the
 *     parent's; what each commits the other reads through the shared
 *     -shm index;
 *   - two threads, each with its own connection, writing into one WAL
 *     database at once;
 *   - date and number functions (the C library's time and printf),
 *     temporary tables and a sort larger than the cache with no
 *     temporary directory (SQLITE_TEMP_STORE=2); random bytes that
 *     differ;
 *   - a file that is not a database refused (SQLITE_NOTADB). */
#define PORT_TEST "sqlite-test"
#include "port-test.h"

#include <errno.h>
#include <pthread.h>
#include <signal.h>
#include <sqlite3.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <spawn.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

static const char *const FILES[] = {
    "test.db", "test.db-journal", "wal.db", "wal.db-wal", "wal.db-shm",
    "threads.db", "threads.db-wal", "threads.db-shm", "notadb.db",
};

static void clean(void) {
    for (size_t i = 0; i < sizeof FILES / sizeof FILES[0]; i++)
        unlink(FILES[i]);
}

static int exists(const char *path) {
    struct stat st;
    return stat(path, &st) == 0;
}

static long long size_of(const char *path) {
    struct stat st;
    return stat(path, &st) == 0 ? (long long)st.st_size : -1;
}

static sqlite3 *open_db(const char *path) {
    sqlite3 *db = NULL;
    int rc = sqlite3_open_v2(path, &db, SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE | SQLITE_OPEN_FULLMUTEX, NULL);
    if (rc != SQLITE_OK) {
        printf("%s: cannot open %s: %s\n", PORT_TEST, path, db ? sqlite3_errmsg(db) : sqlite3_errstr(rc));
        sqlite3_close(db);
        return NULL;
    }
    return db;
}

static int run(sqlite3 *db, const char *sql) {
    char *error = NULL;
    int rc = sqlite3_exec(db, sql, NULL, NULL, &error);
    if (rc != SQLITE_OK && rc != SQLITE_BUSY)
        printf("%s: \"%s\": %s\n", PORT_TEST, sql, error ? error : sqlite3_errstr(rc));
    sqlite3_free(error);
    return rc;
}

/* sql, which must fail with SQLITE_BUSY: its transaction, if one was
 * left open, rolled back, so that nothing of it stays. */
static int busy(sqlite3 *db, const char *sql) {
    int rc = run(db, sql);
    if (!sqlite3_get_autocommit(db))
        run(db, "ROLLBACK");
    return rc == SQLITE_BUSY && sqlite3_get_autocommit(db);
}

/* The first column of the first row as an integer (-1 for no row or an
 * error). */
static long long number(sqlite3 *db, const char *sql) {
    sqlite3_stmt *st;
    long long value = -1;
    if (sqlite3_prepare_v2(db, sql, -1, &st, NULL) != SQLITE_OK)
        return -1;
    if (sqlite3_step(st) == SQLITE_ROW)
        value = sqlite3_column_int64(st, 0);
    sqlite3_finalize(st);
    return value;
}

/* The first column of the first row as text, copied into out. */
static int text(sqlite3 *db, const char *sql, char *out, size_t size) {
    sqlite3_stmt *st;
    int ok = 0;
    out[0] = 0;
    if (sqlite3_prepare_v2(db, sql, -1, &st, NULL) != SQLITE_OK)
        return 0;
    if (sqlite3_step(st) == SQLITE_ROW && sqlite3_column_text(st, 0)) {
        snprintf(out, size, "%s", (const char *)sqlite3_column_text(st, 0));
        ok = 1;
    }
    sqlite3_finalize(st);
    return ok;
}

/* got is expected; if not, both are printed. */
static int same(const char *got, const char *expected) {
    if (strcmp(got, expected) == 0)
        return 1;
    printf("%s: got \"%s\", expected \"%s\"\n", PORT_TEST, got, expected);
    return 0;
}

static double now(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec + t.tv_nsec / 1e9;
}

/* FNV-1a over bytes, to sum what came back. */
static uint64_t fnv(uint64_t h, const void *data, size_t size) {
    const unsigned char *p = data;
    for (size_t i = 0; i < size; i++)
        h = (h ^ p[i]) * 0x100000001b3ULL;
    return h;
}

#define ROWS 2000

static void library(void) {
    check(sqlite3_libversion_number() == SQLITE_VERSION_NUMBER);
    check(SQLITE_VERSION_NUMBER == 3055000);
    check(strcmp(sqlite3_sourceid(), SQLITE_SOURCE_ID) == 0);
    check(sqlite3_threadsafe() == 1);
    check(sqlite3_compileoption_used("OMIT_LOAD_EXTENSION"));
    check(sqlite3_compileoption_used("TEMP_STORE=2"));
    check(sqlite3_compileoption_used("SECURE_DELETE"));
}

/* The rows written: row i has a text, a blob, an integer and a real
 * made from i, so the sums below are known. */
static void row_text(int i, char *out, size_t size) {
    snprintf(out, size, "row %05d \xc3\xa9t\xc3\xa9 %d", i, i * 7);
}

static void fill_and_read(void) {
    sqlite3 *db = open_db("test.db");
    check(db != NULL);
    if (!db)
        return;
    char mode[32];
    check(text(db, "PRAGMA journal_mode=DELETE", mode, sizeof mode) && same(mode, "delete"));
    check(run(db, "CREATE TABLE t(id INTEGER PRIMARY KEY, name TEXT NOT NULL, data BLOB, n INTEGER, x REAL)") == SQLITE_OK);
    check(run(db, "CREATE INDEX t_name ON t(name)") == SQLITE_OK);

    sqlite3_stmt *st;
    check(run(db, "BEGIN") == SQLITE_OK);
    check(sqlite3_prepare_v2(db, "INSERT INTO t(id, name, data, n, x) VALUES (?, ?, ?, ?, ?)", -1, &st, NULL) == SQLITE_OK);
    int inserted = 0;
    uint64_t written = 0xcbf29ce484222325ULL;
    for (int i = 1; i <= ROWS; i++) {
        char name[64];
        unsigned char blob[48];
        row_text(i, name, sizeof name);
        for (size_t b = 0; b < sizeof blob; b++)
            blob[b] = (unsigned char)(i * 31 + b * 17);
        sqlite3_bind_int(st, 1, i);
        sqlite3_bind_text(st, 2, name, -1, SQLITE_TRANSIENT);
        sqlite3_bind_blob(st, 3, blob, sizeof blob, SQLITE_TRANSIENT);
        sqlite3_bind_int64(st, 4, (long long)i * 1000003LL);
        sqlite3_bind_double(st, 5, i / 4.0);
        if (sqlite3_step(st) == SQLITE_DONE)
            inserted++;
        sqlite3_reset(st);
        written = fnv(written, name, strlen(name));
        written = fnv(written, blob, sizeof blob);
    }
    sqlite3_finalize(st);
    check(inserted == ROWS);
    check(exists("test.db-journal"));
    check(run(db, "COMMIT") == SQLITE_OK);
    check(!exists("test.db-journal"));

    check(number(db, "SELECT count(*) FROM t") == ROWS);
    check(number(db, "SELECT sum(n) FROM t") == 1000003LL * ROWS * (ROWS + 1) / 2);
    check(number(db, "SELECT sum(x) * 4 FROM t") == (long long)ROWS * (ROWS + 1) / 2);
    check(number(db, "SELECT id FROM t WHERE name = 'row 01234 \xc3\xa9t\xc3\xa9 8638'") == 1234);
    /* Everything read back in order, summed as it was written. */
    check(sqlite3_prepare_v2(db, "SELECT name, data FROM t ORDER BY id", -1, &st, NULL) == SQLITE_OK);
    uint64_t read = 0xcbf29ce484222325ULL;
    int rows = 0;
    while (sqlite3_step(st) == SQLITE_ROW) {
        read = fnv(read, sqlite3_column_text(st, 0), (size_t)sqlite3_column_bytes(st, 0));
        read = fnv(read, sqlite3_column_blob(st, 1), (size_t)sqlite3_column_bytes(st, 1));
        rows++;
    }
    sqlite3_finalize(st);
    check(rows == ROWS);
    check(read == written);

    /* A transaction rolled back leaves nothing. */
    check(run(db, "BEGIN; DELETE FROM t WHERE id % 2 = 0; UPDATE t SET n = 0") == SQLITE_OK);
    check(number(db, "SELECT count(*) FROM t") == ROWS / 2);
    check(run(db, "ROLLBACK") == SQLITE_OK);
    check(number(db, "SELECT count(*) FROM t") == ROWS);
    check(number(db, "SELECT sum(n) FROM t") == 1000003LL * ROWS * (ROWS + 1) / 2);
    check(sqlite3_close(db) == SQLITE_OK);

    /* Durable: opened again, whole. */
    db = open_db("test.db");
    check(db != NULL);
    if (!db)
        return;
    char result[64];
    check(text(db, "PRAGMA integrity_check", result, sizeof result) && same(result, "ok"));
    check(number(db, "SELECT count(*) FROM t") == ROWS);
    check(number(db, "SELECT max(id) FROM t") == ROWS);
    check(sqlite3_close(db) == SQLITE_OK);
}

/* Two connections to test.db in one process, rollback-journal mode. A
 * read transaction held by a, b reads meanwhile and then writes once a
 * is done: the lock a took must be let go by a, not left behind. Then a
 * write left unfinished by a (its journal there, RESERVED held) while
 * b reads: b must not take the journal for a hot one and roll it back. */
static void two_connections(void) {
    sqlite3 *a = open_db("test.db"), *b = open_db("test.db");
    check(a != NULL && b != NULL);
    if (!a || !b) {
        sqlite3_close(a);
        sqlite3_close(b);
        return;
    }
    check(run(a, "BEGIN") == SQLITE_OK);
    check(number(a, "SELECT count(*) FROM t") == ROWS);
    check(number(b, "SELECT count(*) FROM t") == ROWS);
    /* b cannot write while a reads (b's commit needs EXCLUSIVE). */
    check(busy(b, "INSERT INTO t(id, name) VALUES (100001, 'b')"));
    check(run(a, "COMMIT") == SQLITE_OK);
    check(run(b, "INSERT INTO t(id, name) VALUES (100001, 'b')") == SQLITE_OK);
    check(number(a, "SELECT count(*) FROM t") == ROWS + 1);
    /* And the other way round, a writes after b read. */
    check(number(b, "SELECT count(*) FROM t") == ROWS + 1);
    check(run(a, "INSERT INTO t(id, name) VALUES (100002, 'a')") == SQLITE_OK);
    check(number(b, "SELECT count(*) FROM t") == ROWS + 2);
    /* Both read at once, and a ends first: the lock a took must not
     * outlive b's, which ends last. Then each can write. */
    check(run(a, "BEGIN") == SQLITE_OK);
    check(number(a, "SELECT count(*) FROM t") == ROWS + 2);
    check(run(b, "BEGIN") == SQLITE_OK);
    check(number(b, "SELECT count(*) FROM t") == ROWS + 2);
    check(run(a, "COMMIT") == SQLITE_OK);
    check(run(b, "COMMIT") == SQLITE_OK);
    check(run(b, "INSERT INTO t(id, name) VALUES (100004, 'b')") == SQLITE_OK);
    check(run(a, "INSERT INTO t(id, name) VALUES (100005, 'a')") == SQLITE_OK);
    check(number(b, "SELECT count(*) FROM t") == ROWS + 4);

    /* a's unfinished write: RESERVED, its journal on the disk. */
    check(run(a, "BEGIN; UPDATE t SET n = -1 WHERE id <= 100") == SQLITE_OK);
    check(exists("test.db-journal"));
    check(number(b, "SELECT count(*) FROM t WHERE n = -1") == 0);
    check(exists("test.db-journal"));
    check(busy(b, "INSERT INTO t(id, name) VALUES (100003, 'b')"));
    check(run(a, "COMMIT") == SQLITE_OK);
    check(!exists("test.db-journal"));
    check(number(b, "SELECT count(*) FROM t WHERE n = -1") == 100);
    char result[64];
    check(text(b, "PRAGMA integrity_check", result, sizeof result) && same(result, "ok"));
    check(sqlite3_close(a) == SQLITE_OK);
    check(sqlite3_close(b) == SQLITE_OK);
}

static void wal(void) {
    sqlite3 *a = open_db("wal.db");
    check(a != NULL);
    if (!a)
        return;
    char mode[32];
    check(text(a, "PRAGMA journal_mode=WAL", mode, sizeof mode) && same(mode, "wal"));
    check(run(a, "CREATE TABLE w(k INTEGER PRIMARY KEY, v TEXT)") == SQLITE_OK);
    check(run(a, "INSERT INTO w(v) VALUES ('one'), ('two'), ('three')") == SQLITE_OK);
    check(exists("wal.db-wal") && exists("wal.db-shm"));
    check(size_of("wal.db-wal") > 0);

    /* b sees a's commits through the shared index. */
    sqlite3 *b = open_db("wal.db");
    check(b != NULL);
    if (!b) {
        sqlite3_close(a);
        return;
    }
    check(text(b, "PRAGMA journal_mode", mode, sizeof mode) && same(mode, "wal"));
    check(number(b, "SELECT count(*) FROM w") == 3);

    /* b's snapshot stays while a commits. */
    check(run(b, "BEGIN") == SQLITE_OK);
    check(number(b, "SELECT count(*) FROM w") == 3);
    check(run(a, "INSERT INTO w(v) VALUES ('four')") == SQLITE_OK);
    check(number(b, "SELECT count(*) FROM w") == 3);
    check(number(a, "SELECT count(*) FROM w") == 4);
    check(run(b, "COMMIT") == SQLITE_OK);
    check(number(b, "SELECT count(*) FROM w") == 4);

    /* One writer at a time: at once without a busy timeout, after
     * waiting it out with one. */
    check(run(a, "BEGIN IMMEDIATE") == SQLITE_OK);
    check(busy(b, "BEGIN IMMEDIATE"));
    check(sqlite3_busy_timeout(b, 300) == SQLITE_OK);
    double start = now();
    check(busy(b, "BEGIN IMMEDIATE"));
    double waited = now() - start;
    check(waited >= 0.25 && waited < 5.0);
    check(run(a, "INSERT INTO w(v) VALUES ('five'); COMMIT") == SQLITE_OK);
    check(run(b, "BEGIN IMMEDIATE; INSERT INTO w(v) VALUES ('six'); COMMIT") == SQLITE_OK);
    check(number(a, "SELECT count(*) FROM w") == 6);
    char last[16];
    check(text(a, "SELECT v FROM w ORDER BY k DESC LIMIT 1", last, sizeof last) && same(last, "six"));

    /* A checkpoint puts the log into the database and empties it. */
    sqlite3_stmt *st;
    check(sqlite3_prepare_v2(a, "PRAGMA wal_checkpoint(TRUNCATE)", -1, &st, NULL) == SQLITE_OK);
    check(sqlite3_step(st) == SQLITE_ROW && sqlite3_column_int(st, 0) == 0);
    sqlite3_finalize(st);
    check(size_of("wal.db-wal") == 0);
    check(sqlite3_close(b) == SQLITE_OK);
    check(sqlite3_close(a) == SQLITE_OK);
    /* The last close checkpoints and removes the log and the index. */
    check(!exists("wal.db-wal") && !exists("wal.db-shm"));

    a = open_db("wal.db");
    check(a != NULL);
    if (!a)
        return;
    check(text(a, "PRAGMA journal_mode", mode, sizeof mode) && same(mode, "wal"));
    check(number(a, "SELECT count(*) FROM w") == 6);
    char result[64];
    check(text(a, "PRAGMA integrity_check", result, sizeof result) && same(result, "ok"));
    check(sqlite3_close(a) == SQLITE_OK);
}

#define THREAD_ROWS 300

struct writer {
    int id;
    int written;
};

static void *write_rows(void *argument) {
    struct writer *w = argument;
    sqlite3 *db = open_db("threads.db");
    if (!db)
        return NULL;
    /* Long: under emulation one writer can hold the other off for a
     * while, and the count below must not lose rows to a timeout. */
    sqlite3_busy_timeout(db, 60000);
    sqlite3_stmt *st;
    if (sqlite3_prepare_v2(db, "INSERT INTO r(thread, i) VALUES (?, ?)", -1, &st, NULL) == SQLITE_OK) {
        for (int i = 0; i < THREAD_ROWS; i++) {
            sqlite3_bind_int(st, 1, w->id);
            sqlite3_bind_int(st, 2, i);
            if (sqlite3_step(st) == SQLITE_DONE)
                w->written++;
            else
                printf("%s: thread %d: %s\n", PORT_TEST, w->id, sqlite3_errmsg(db));
            sqlite3_reset(st);
        }
        sqlite3_finalize(st);
    }
    sqlite3_close(db);
    return NULL;
}

static void threads(void) {
    sqlite3 *db = open_db("threads.db");
    check(db != NULL);
    if (!db)
        return;
    char mode[32];
    check(text(db, "PRAGMA journal_mode=WAL", mode, sizeof mode) && same(mode, "wal"));
    check(run(db, "CREATE TABLE r(thread INTEGER, i INTEGER, UNIQUE(thread, i))") == SQLITE_OK);
    struct writer writers[2] = {{1, 0}, {2, 0}};
    pthread_t thread[2];
    int started = 0;
    for (int t = 0; t < 2; t++)
        if (pthread_create(&thread[t], NULL, write_rows, &writers[t]) == 0)
            started++;
    check(started == 2);
    for (int t = 0; t < started; t++)
        pthread_join(thread[t], NULL);
    check(writers[0].written == THREAD_ROWS);
    check(writers[1].written == THREAD_ROWS);
    check(number(db, "SELECT count(*) FROM r") == 2 * THREAD_ROWS);
    check(number(db, "SELECT count(DISTINCT thread) FROM r") == 2);
    check(sqlite3_close(db) == SQLITE_OK);
}

static void functions(void) {
    sqlite3 *db = open_db(":memory:");
    check(db != NULL);
    if (!db)
        return;
    char out[64];
    check(text(db, "SELECT date('2026-12-31', '+1 day')", out, sizeof out) && same(out, "2027-01-01"));
    check(text(db, "SELECT strftime('%Y-%m-%d %H:%M:%S', 1798675200, 'unixepoch')", out, sizeof out)
          && same(out, "2026-12-31 00:00:00"));
    check(number(db, "SELECT julianday('2027-03-01') - julianday('2027-02-01')") == 28);
    /* 'now' comes from the C library's clock: after this program was
     * written. */
    check(number(db, "SELECT CAST(strftime('%Y', 'now') AS INTEGER)") >= 2026);
    check(text(db, "SELECT printf('%.3f|%d|%s|%e', 3.14159265, -42, 'x', 12345.678)", out, sizeof out)
          && same(out, "3.142|-42|x|1.234568e+04"));
    check(text(db, "SELECT 0.1 + 0.2", out, sizeof out) && same(out, "0.30000000000000004"));
    check(text(db, "SELECT 1e300 * 1e300", out, sizeof out) && same(out, "Inf"));
    check(text(db, "SELECT upper('abc') || lower('DEF') || length('\xc3\xa9t\xc3\xa9')", out, sizeof out)
          && same(out, "ABCdef3"));
    /* The local time (the C library's localtime_r): within a zone's
     * reach of UTC, and back again. The way back uses the same offset,
     * so it only shows the two directions agree. */
    check(number(db, "SELECT abs(julianday(1798675200, 'unixepoch', 'localtime') - julianday(1798675200, 'unixepoch')) * 24 <= 14") == 1);
    check(text(db, "SELECT datetime(datetime(1798675200, 'unixepoch', 'localtime'), 'utc')", out, sizeof out)
          && same(out, "2026-12-31 00:00:00"));
    /* The seed, from the VFS itself (the patch's getentropy): all 64
     * bytes asked for, different each time. Upstream's fallback without
     * /dev/urandom gives 12 (the time and the process id). */
    sqlite3_vfs *vfs = sqlite3_vfs_find(NULL);
    unsigned char seed[64], again[64];
    check(vfs && vfs->xRandomness(vfs, 64, (char *)seed) == 64 && vfs->xRandomness(vfs, 64, (char *)again) == 64
          && memcmp(seed, again, 64) != 0);

    /* Temporary tables and a sort larger than the cache, with no
     * temporary directory: in memory. */
    check(run(db, "PRAGMA cache_size = 16") == SQLITE_OK);
    check(run(db, "CREATE TEMP TABLE s(v TEXT)") == SQLITE_OK);
    check(run(db, "WITH RECURSIVE c(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM c WHERE i < 20000) "
                  "INSERT INTO s SELECT printf('%08d-%s', (i * 7919) % 20000, hex(randomblob(16))) FROM c") == SQLITE_OK);
    check(number(db, "SELECT count(*) FROM (SELECT v FROM s ORDER BY v)") == 20000);
    check(text(db, "SELECT substr(v, 1, 8) FROM s ORDER BY v LIMIT 1", out, sizeof out) && same(out, "00000000"));
    check(sqlite3_close(db) == SQLITE_OK);
}

static void not_a_database(void) {
    FILE *f = fopen("notadb.db", "wb");
    check(f != NULL);
    if (!f)
        return;
    for (int i = 0; i < 4096; i++)
        fputc("not a database "[i % 15], f);
    fclose(f);
    sqlite3 *db = open_db("notadb.db");
    check(db != NULL);
    if (!db)
        return;
    check(run(db, "SELECT count(*) FROM sqlite_master") == SQLITE_NOTADB);
    check(sqlite3_close(db) == SQLITE_OK);
}

/* Two processes: this program started again as `sqlite-test hold`,
 * told when to go on by a line on its standard input, answering on
 * descriptor 3. Between processes nothing of SQLite's own bookkeeping
 * is shared: the locks are the file service's (fcntl), and the WAL index
 * is the -shm file mapped by both. */
static int hold_step(int answer, int number_said) {
    char line[64];
    int size = snprintf(line, sizeof line, "%d\n", number_said);
    if (write(answer, line, (size_t)size) != size)
        return 0;
    char go;
    return read(0, &go, 1) == 1;
}

static int hold(void) {
    int answer = 3;
    sqlite3 *db = open_db("test.db"), *w = open_db("wal.db");
    if (!db || !w)
        return 2;
    /* 1: an unfinished write, RESERVED, its journal on the disk. */
    if (run(db, "BEGIN; UPDATE t SET n = -2 WHERE id <= 10") != SQLITE_OK || !hold_step(answer, 1))
        return 3;
    /* 2: committed; a WAL write transaction held open. */
    if (run(db, "COMMIT") != SQLITE_OK || run(w, "BEGIN IMMEDIATE; INSERT INTO w(v) VALUES ('child')") != SQLITE_OK
        || !hold_step(answer, 2))
        return 4;
    /* 3: committed, the connection kept open; then what the parent
     * wrote meanwhile is read through the shared index. */
    if (run(w, "COMMIT") != SQLITE_OK || !hold_step(answer, 3))
        return 5;
    char line[64];
    int size = snprintf(line, sizeof line, "%lld\n", number(w, "SELECT count(*) FROM w"));
    if (write(answer, line, (size_t)size) != size)
        return 6;
    if (sqlite3_close(db) != SQLITE_OK || sqlite3_close(w) != SQLITE_OK)
        return 7;
    return 0;
}

/* A line from the child: its number, or -1 at the end of the stream. */
static long long heard(int from) {
    char line[64];
    size_t used = 0;
    while (used + 1 < sizeof line) {
        ssize_t got = read(from, &line[used], 1);
        if (got != 1)
            return -1;
        if (line[used] == '\n')
            break;
        used++;
    }
    line[used] = 0;
    return atoll(line);
}

static void processes(const char *self) {
    /* A child that ended early is a FAILED line, not this program
     * ended by SIGPIPE. */
    signal(SIGPIPE, SIG_IGN);
    int to_child[2], from_child[2];
    check(pipe(to_child) == 0 && pipe(from_child) == 0);
    posix_spawn_file_actions_t actions;
    posix_spawn_file_actions_init(&actions);
    posix_spawn_file_actions_adddup2(&actions, to_child[0], 0);
    posix_spawn_file_actions_adddup2(&actions, from_child[1], 3);
    posix_spawn_file_actions_addclose(&actions, to_child[1]);
    posix_spawn_file_actions_addclose(&actions, from_child[0]);
    char *arguments[] = {(char *)self, "hold", NULL};
    pid_t child;
    int spawned = posix_spawn(&child, self, &actions, NULL, arguments, NULL) == 0;
    posix_spawn_file_actions_destroy(&actions);
    close(to_child[0]);
    close(from_child[1]);
    check(spawned);
    if (!spawned) {
        close(to_child[1]);
        close(from_child[0]);
        return;
    }
    sqlite3 *db = open_db("test.db"), *w = open_db("wal.db");
    check(db && w);
    if (!db || !w) {
        sqlite3_close(db);
        sqlite3_close(w);
        close(to_child[1]);
        close(from_child[0]);
        waitpid(child, NULL, 0);
        return;
    }

    check(heard(from_child[0]) == 1);
    /* The child's journal is no hot one (its RESERVED lock is seen
     * through F_GETLK), and its lock keeps this process from writing. */
    check(exists("test.db-journal"));
    check(number(db, "SELECT count(*) FROM t WHERE n = -2") == 0);
    check(exists("test.db-journal"));
    check(busy(db, "INSERT INTO t(id, name) VALUES (200001, 'p')"));
    check(write(to_child[1], "g", 1) == 1);

    check(heard(from_child[0]) == 2);
    check(number(db, "SELECT count(*) FROM t WHERE n = -2") == 10);
    check(busy(w, "BEGIN IMMEDIATE"));
    check(number(w, "SELECT count(*) FROM w") == 6);
    check(write(to_child[1], "g", 1) == 1);

    check(heard(from_child[0]) == 3);
    check(number(w, "SELECT count(*) FROM w") == 7);
    check(run(w, "INSERT INTO w(v) VALUES ('parent')") == SQLITE_OK);
    check(write(to_child[1], "g", 1) == 1);
    check(heard(from_child[0]) == 8);
    close(to_child[1]);
    close(from_child[0]);
    int status = -1;
    check(waitpid(child, &status, 0) == child);
    check(WIFEXITED(status) && WEXITSTATUS(status) == 0);

    char result[64];
    check(text(db, "PRAGMA integrity_check", result, sizeof result) && same(result, "ok"));
    check(text(w, "PRAGMA integrity_check", result, sizeof result) && same(result, "ok"));
    sqlite3_close(db);
    sqlite3_close(w);
}

int main(int argc, char **argv) {
    if (argc == 2 && strcmp(argv[1], "hold") == 0)
        return hold();
    port_start();
    clean();
    check(sqlite3_initialize() == SQLITE_OK);
    library();
    fill_and_read();
    two_connections();
    wal();
    processes(argc > 0 && argv[0] ? argv[0] : "sqlite-test");
    threads();
    functions();
    not_a_database();
    check(sqlite3_shutdown() == SQLITE_OK);
    clean();
    for (size_t i = 0; i < sizeof FILES / sizeof FILES[0]; i++)
        check(!exists(FILES[i]));
    return port_done();
}
