/* stdio.c - streams: a descriptor with a buffer in front of it.
 *
 * read and write (libc/src/descriptors.rs) each cost a message to
 * another program and its answer: the file service for a file, the
 * display for the screen. A program that reads a file a byte at a time
 * with read asks the file service once for every byte. A stream is the
 * cure. It holds some memory, and
 *
 *   writing   bytes are copied into the memory, and sent - all of them
 *             in one write - when it is full
 *   reading   one read fills the memory, and bytes are handed out from
 *             it until it is empty
 *
 * So the same memory is used in two ways, and a stream is doing one or
 * the other at a time:
 *
 *   writing    buffer:  [ waiting to be sent | free            ]
 *                        0                  filled            size
 *
 *   reading    buffer:  [ handed out | not yet read | nothing  ]
 *                        0        position        filled      size
 *
 * The price is that the stream and the descriptor under it disagree
 * about where they are. After writing, the file is behind the program
 * (by `filled` bytes); after reading, the descriptor is ahead of it (by
 * `filled - position` bytes). Most of this file is keeping that
 * straight: before the direction changes, before a move (fseek), and
 * before the program ends, the two are brought back together.
 *
 * A stream from open_memstream (mesa-1) has no descriptor: what would be
 * written to one is copied into memory the stream grows as it goes
 * (struct memory, below), and only `send`, the moves (fseek, ftell),
 * fflush, fclose and fileno ask which kind a stream is.
 *
 * This half of the library is C, and asks the other half for only what
 * any C program could: open, close, read, write, lseek, unlink, isatty,
 * malloc, realloc and free. That is also what lets it be compiled and tested on
 * the host, with those seven calls replaced by ones that count and can
 * be told to fail (libc/c/stdio_test.c).
 *
 * Threads. Every stream has a lock, a recursive pthread mutex, and
 * every call that takes a stream holds it for the whole call: two
 * threads printing at once get whole lines, each fread its own bytes.
 * flockfile holds it across many calls - and since it counts, the calls
 * inside still work. The *_unlocked calls are the same without the
 * lock, for a program that holds it already.
 *
 * Two locks are taken together in two places, always in this order:
 *
 *   the list of open streams, then a stream     fflush(NULL), exit
 *   standard input, then standard output        reading the keyboard
 *                                               shows the question
 *
 * and fclose lets its stream go before it takes the list. A lock taken
 * in one order in one place and the other in another is two threads
 * each holding what the other waits for. */

#include <stdio.h>

#include <pthread.h>

#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "format.h"

/* What a stream may do, what it is doing, and what has happened. */
#define CAN_READ   0x001u
#define CAN_WRITE  0x002u
#define READING    0x004u /* the buffer holds bytes read ahead */
#define WRITING    0x008u /* the buffer holds bytes waiting to be sent */
#define AT_END     0x010u /* a read found nothing more: what feof says */
#define FAILED     0x020u /* a read or write failed: what ferror says */
#define BY_LINE    0x040u /* send at the end of every line */
#define ASK_SCREEN 0x080u /* not decided yet: BY_LINE if it is the screen */
#define ALLOCATED  0x100u /* made by fopen: fclose gives the memory back */
#define APPENDING  0x200u /* "a": every write goes to the end of the file */
#define MEMORY     0x400u /* open_memstream's: written into memory, no descriptor */
#define FIXED      0x800u /* fmemopen's: read and written in a buffer of one size, no descriptor */

/* Where an open_memstream stream's bytes go: `data`, `capacity` bytes
 * of the heap, `length` of them written - always followed by a zero, so
 * the caller has a string - and the stream at `place`, which a move
 * may put past the end (the gap reads as zeros once something is
 * written after it). The caller's two variables are told the buffer
 * and the size at every fflush and fclose, as POSIX says; the buffer is
 * the caller's to free after fclose. */
struct memory {
    char **pointer;
    size_t *size;
    char *data;
    size_t length;
    size_t capacity;
    size_t place;
};

/* fmemopen's buffer (POSIX 2008): `data`, `size` bytes - the caller's,
 * or made with the stream and gone with it - of which `length` are the
 * stream's contents, and the stream at `place` (0 to `size`). Reading
 * stops at `length`; writing at `size`, and moves `length` on, with a
 * zero after it while one fits (POSIX). */
struct fixed {
    unsigned char *data;
    size_t size;
    size_t length;
    size_t place;
};

struct _FILE {
    int descriptor;
    unsigned flags;
    unsigned char *buffer;
    size_t size;
    size_t position;
    size_t filled;
    /* The byte ungetc put back, or EOF for none. It has a place of its
     * own so that there is always room for one, wherever in the buffer
     * the reading has got to; a second one moves it into the part of
     * the buffer already read, if there is any (libc-conf-1). */
    int pushed;
    /* The buffer the stream came with (setvbuf may point it at
     * another, and back), and how big. */
    unsigned char *own;
    size_t own_size;
    /* The buffer of a stream that keeps nothing: one byte. With that,
     * "not buffered" is not a special case anywhere below - a buffer of
     * one is full the moment anything is in it. */
    unsigned char single;
    /* The next of the streams fopen made: exit must find them all. */
    FILE *following;
    /* Held by the thread using the stream (see the top). */
    pthread_mutex_t lock;
    /* An open_memstream stream's memory (MEMORY), else NULL. */
    struct memory *memory;
    /* An fmemopen stream's buffer (FIXED), else NULL. */
    struct fixed *fixed;
};

static unsigned char input_buffer[BUFSIZ];
static unsigned char output_buffer[BUFSIZ];

static FILE standard_input = {
    .descriptor = STDIN_FILENO,
    .flags = CAN_READ,
    .buffer = input_buffer,
    .size = sizeof input_buffer,
    .pushed = EOF,
    .own = input_buffer,
    .own_size = sizeof input_buffer,
    .lock = PTHREAD_RECURSIVE_MUTEX_INITIALIZER_NP,
};

/* Whether standard output is the screen is not known until the program
 * runs, so the question is asked the first time it is written to. */
static FILE standard_output = {
    .descriptor = STDOUT_FILENO,
    .flags = CAN_WRITE | ASK_SCREEN,
    .buffer = output_buffer,
    .size = sizeof output_buffer,
    .pushed = EOF,
    .own = output_buffer,
    .own_size = sizeof output_buffer,
    .lock = PTHREAD_RECURSIVE_MUTEX_INITIALIZER_NP,
};

/* Standard error keeps nothing: a complaint that is still in a buffer
 * when the program crashes is a complaint nobody reads. */
static FILE standard_error = {
    .descriptor = STDERR_FILENO,
    .flags = CAN_WRITE,
    .buffer = &standard_error.single,
    .size = 1,
    .pushed = EOF,
    .lock = PTHREAD_RECURSIVE_MUTEX_INITIALIZER_NP,
};

FILE *stdin = &standard_input;
FILE *stdout = &standard_output;
FILE *stderr = &standard_error;

/* The streams fopen made and fclose has not yet taken back, and the
 * lock that is held to go through them or change them. */
static FILE *opened;
static pthread_mutex_t opened_lock = PTHREAD_MUTEX_INITIALIZER;

void flockfile(FILE *stream)
{
    pthread_mutex_lock(&stream->lock);
}

int ftrylockfile(FILE *stream)
{
    return pthread_mutex_trylock(&stream->lock) == 0 ? 0 : -1;
}

void funlockfile(FILE *stream)
{
    pthread_mutex_unlock(&stream->lock);
}

/* A new stream's lock: recursive, free. */
static void new_lock(FILE *stream)
{
    pthread_mutexattr_t recursive;
    pthread_mutexattr_init(&recursive);
    pthread_mutexattr_settype(&recursive, PTHREAD_MUTEX_RECURSIVE);
    pthread_mutex_init(&stream->lock, &recursive);
    pthread_mutexattr_destroy(&recursive);
}

/* Puts a stream fopen or fdopen made on the list. */
static void add_opened(FILE *stream)
{
    pthread_mutex_lock(&opened_lock);
    stream->following = opened;
    opened = stream;
    pthread_mutex_unlock(&opened_lock);
}

/* ---- between the buffer and the descriptor ---- */

/* The caller's variables told where an open_memstream stream's bytes
 * are and how many: up to where the stream is, or its end if it was
 * moved past it (POSIX: "the smaller of the current buffer length and
 * the number of bytes for the current file position"). */
static void memory_tell(const struct memory *memory)
{
    *memory->pointer = memory->data;
    *memory->size = memory->place < memory->length ? memory->place : memory->length;
}

/* `count` bytes into an open_memstream stream's memory, at its place,
 * the memory grown (at least doubled, so a byte at a time is not a
 * realloc at a time) as need be. */
static int memory_write(FILE *stream, const unsigned char *bytes, size_t count)
{
    struct memory *memory = stream->memory;
    if (count >= SIZE_MAX - memory->place) {
        errno = EFBIG;
        stream->flags |= FAILED;
        return -1;
    }
    size_t end = memory->place + count;
    if (end + 1 > memory->capacity) {
        size_t capacity = memory->capacity <= SIZE_MAX / 2 ? memory->capacity * 2 : SIZE_MAX;
        if (capacity < end + 1)
            capacity = end + 1;
        char *data = realloc(memory->data, capacity);
        if (data == NULL) {
            stream->flags |= FAILED;
            return -1; /* realloc has said why */
        }
        memory->data = data;
        memory->capacity = capacity;
    }
    /* Moved past the end: the gap is zeros. */
    if (memory->place > memory->length)
        memset(memory->data + memory->length, 0, memory->place - memory->length);
    memcpy(memory->data + memory->place, bytes, count);
    memory->place = end;
    if (end > memory->length) {
        memory->length = end;
        memory->data[end] = '\0';
    }
    memory_tell(memory);
    return 0;
}

/* `count` bytes into an fmemopen stream's buffer: at its place, or at
 * the end of its contents for "a". What does not fit is not written:
 * ENOSPC, and the stream has failed. */
static int fixed_write(FILE *stream, const unsigned char *bytes, size_t count)
{
    struct fixed *fixed = stream->fixed;
    if (stream->flags & APPENDING)
        fixed->place = fixed->length;
    size_t room = fixed->size - fixed->place;
    size_t fits = count < room ? count : room;
    memcpy(fixed->data + fixed->place, bytes, fits);
    fixed->place += fits;
    if (fixed->place > fixed->length) {
        fixed->length = fixed->place;
        if (fixed->length < fixed->size)
            fixed->data[fixed->length] = 0;
    }
    if (fits < count) {
        errno = ENOSPC;
        stream->flags |= FAILED;
        return -1;
    }
    return 0;
}

/* Writes all of it, however many writes that takes. */
static int send(FILE *stream, const unsigned char *bytes, size_t count)
{
    if (stream->flags & MEMORY)
        return memory_write(stream, bytes, count);
    if (stream->flags & FIXED)
        return fixed_write(stream, bytes, count);
    while (count > 0) {
        ssize_t written = write(stream->descriptor, bytes, count);
        if (written <= 0) {
            stream->flags |= FAILED;
            return -1;
        }
        bytes += written;
        count -= (size_t)written;
    }
    return 0;
}

/* Sends what is waiting. If that fails it is dropped: keeping it would
 * only fail again, at every call, for ever. */
static int flush_waiting(FILE *stream)
{
    if (!(stream->flags & WRITING) || stream->filled == 0)
        return 0;
    size_t count = stream->filled;
    stream->filled = 0;
    return send(stream, stream->buffer, count);
}

/* How many bytes the descriptor is ahead of the program. */
static size_t unread(const FILE *stream)
{
    if (!(stream->flags & READING))
        return 0;
    return stream->filled - stream->position + (stream->pushed != EOF);
}

/* Forgets what was read ahead, and moves the descriptor back to where
 * the program thinks it is. Something that is not a file - a pipe -
 * cannot go back, and what was read ahead from it is then lost, as it
 * would be on any system. */
static void drop_read_ahead(FILE *stream)
{
    size_t ahead = unread(stream);
    stream->position = 0;
    stream->filled = 0;
    stream->pushed = EOF;
    if (ahead > 0 && (stream->flags & FIXED)) {
        /* A byte pushed back at the start (ungetc at 0) is ahead of
         * nothing: the place stays at 0, never below. */
        stream->fixed->place -= ahead < stream->fixed->place ? ahead : stream->fixed->place;
    } else if (ahead > 0) {
        int reason = errno; /* failing to go back is not the caller's failure */
        lseek(stream->descriptor, -(off_t)ahead, SEEK_CUR);
        errno = reason;
    }
}

static int begin_writing(FILE *stream)
{
    if (!(stream->flags & CAN_WRITE)) {
        errno = EBADF;
        stream->flags |= FAILED;
        return -1;
    }
    if (stream->flags & READING) {
        drop_read_ahead(stream);
        stream->flags &= ~(READING | AT_END);
    }
    if (stream->flags & ASK_SCREEN) {
        /* isatty leaves a reason in errno when the answer is no. That
         * "no" is not a failure of the printf that asked. */
        int reason = errno;
        stream->flags &= ~ASK_SCREEN;
        if (isatty(stream->descriptor))
            stream->flags |= BY_LINE;
        errno = reason;
    }
    stream->flags |= WRITING;
    return 0;
}

static int begin_reading(FILE *stream)
{
    if (!(stream->flags & CAN_READ)) {
        errno = EBADF;
        stream->flags |= FAILED;
        return -1;
    }
    if (stream->flags & WRITING) {
        if (flush_waiting(stream) < 0)
            return -1;
        stream->flags &= ~WRITING;
    }
    stream->flags |= READING;
    return 0;
}

/* One read, into `to`. Returns how many bytes; 0 at the end or on
 * failure, with the flag that says which. */
static size_t fetch(FILE *stream, unsigned char *to, size_t room)
{
    if (stream->flags & AT_END)
        return 0;
    if (stream->flags & FIXED) {
        struct fixed *fixed = stream->fixed;
        size_t left = fixed->place < fixed->length ? fixed->length - fixed->place : 0;
        size_t count = room < left ? room : left;
        memcpy(to, fixed->data + fixed->place, count);
        fixed->place += count;
        if (count == 0)
            stream->flags |= AT_END;
        return count;
    }
    /* A program that prints "name? " and then reads means the question
     * to be seen before the answer is waited for - though it did not
     * end in a new line. */
    if (stream == &standard_input) {
        flockfile(&standard_output);
        if (standard_output.flags & BY_LINE)
            flush_waiting(&standard_output);
        funlockfile(&standard_output);
    }
    ssize_t count = read(stream->descriptor, to, room);
    if (count < 0)
        stream->flags |= FAILED;
    else if (count == 0)
        stream->flags |= AT_END;
    return count > 0 ? (size_t)count : 0;
}

/* Fills the empty buffer. -1 if there was nothing to fill it with. */
static int refill(FILE *stream)
{
    size_t count = fetch(stream, stream->buffer, stream->size);
    stream->position = 0;
    stream->filled = count;
    return count > 0 ? 0 : -1;
}

/* Bytes into a stream that is writing. */
static int put(FILE *stream, const void *from, size_t count)
{
    const unsigned char *bytes = from;
    size_t left = count;
    while (left > 0) {
        /* With nothing waiting and at least a buffer's worth to go,
         * copying it into the buffer first would be work for nothing. */
        if (stream->filled == 0 && left >= stream->size)
            return send(stream, bytes, left);
        size_t fits = stream->size - stream->filled;
        if (left < fits)
            fits = left;
        memcpy(stream->buffer + stream->filled, bytes, fits);
        stream->filled += fits;
        bytes += fits;
        left -= fits;
        if (stream->filled == stream->size && flush_waiting(stream) < 0)
            return -1;
    }
    if ((stream->flags & BY_LINE) && memchr(from, '\n', count) != NULL)
        return flush_waiting(stream);
    return 0;
}

/* ---- every stream ---- */

static int flush_all(void)
{
    int result = 0;
    flockfile(&standard_output);
    if (flush_waiting(&standard_output) < 0)
        result = EOF;
    funlockfile(&standard_output);
    pthread_mutex_lock(&opened_lock);
    for (FILE *stream = opened; stream != NULL; stream = stream->following) {
        flockfile(stream);
        if (flush_waiting(stream) < 0)
            result = EOF;
        funlockfile(stream);
    }
    pthread_mutex_unlock(&opened_lock);
    return result;
}

/* What exit calls (libc/src/lib.rs) before the program ends. */
void __taaj_flush_streams(void)
{
    flush_all();
}

int fflush(FILE *stream)
{
    if (stream == NULL)
        return flush_all();
    flockfile(stream);
    int result = fflush_unlocked(stream);
    funlockfile(stream);
    return result;
}

int fflush_unlocked(FILE *stream)
{
    if (stream == NULL)
        return flush_all();
    if (stream->flags & MEMORY) {
        int result = flush_waiting(stream) < 0 ? EOF : 0;
        memory_tell(stream->memory);
        return result;
    }
    if (stream->flags & WRITING)
        return flush_waiting(stream) < 0 ? EOF : 0;
    /* For a stream being read, "flush" is: let the descriptor be where
     * the program is, so that someone else can go on from there. */
    drop_read_ahead(stream);
    return 0;
}

/* ---- opening and closing ---- */

/* A mode as fopen takes it ("r", "w+", "ab") into open's flags and the
 * stream's. -1 if it is not a mode. After the first letter, as glibc
 * and musl take them: "+", "b", "x" (C11's), "e" (close-on-exec, POSIX
 * 2024), "t" (text - the same as binary here; Windows' letter, which
 * portable programs pass: NASM) and "m" (glibc's "may be mapped", a
 * hint). Any other letter is refused, not passed over. */
static int parse_mode(const char *mode, unsigned *flags)
{
    int how;
    int both = 0;
    switch (mode[0]) {
    case 'r':
        how = 0;
        break;
    case 'w':
        how = O_CREAT | O_TRUNC;
        break;
    case 'a':
        how = O_CREAT | O_APPEND;
        break;
    default:
        return -1;
    }
    for (const char *more = mode + 1; *more != '\0'; more++) {
        switch (*more) {
        case '+':
            both = 1;
            break;
        case 'x':
            how |= O_EXCL;
            break;
        case 'e':
            how |= O_CLOEXEC;
            break;
        case 'b':
        case 't':
        case 'm':
            break;
        default:
            return -1;
        }
    }
    if (both) {
        *flags = CAN_READ | CAN_WRITE | (mode[0] == 'a' ? APPENDING : 0);
        return how | O_RDWR;
    }
    *flags = mode[0] == 'r' ? CAN_READ : CAN_WRITE;
    if (mode[0] == 'a')
        *flags |= APPENDING;
    return how | (mode[0] == 'r' ? O_RDONLY : O_WRONLY);
}

/* A file fopen opens gets a bigger buffer than BUFSIZ: each write that
 * empties it is one request to the file service and one commit on the
 * disk (the file service's WRITE_FROM, fileserver/src/lib.rs), and a commit costs about the
 * same for 4 KB as for 64 KB. fdopen's descriptor may be a pipe or the
 * screen, where a big buffer only holds output back: BUFSIZ there. */
#define FILE_BUFFER (64 * 1024)

FILE *fopen(const char *path, const char *mode)
{
    unsigned flags;
    int how = parse_mode(mode, &flags);
    if (how < 0) {
        errno = EINVAL;
        return NULL;
    }
    /* The stream and its buffer are one piece of memory: the buffer
     * starts where the stream ends. Asked for before the file is
     * opened, so that a "w" that cannot have a stream does not empty
     * the file on its way to failing. */
    FILE *stream = malloc(sizeof *stream + FILE_BUFFER);
    if (stream == NULL)
        return NULL; /* malloc has said why */
    int descriptor = open(path, how, 0666);
    if (descriptor < 0) {
        int reason = errno;
        free(stream);
        errno = reason;
        return NULL;
    }
    memset(stream, 0, sizeof *stream);
    stream->descriptor = descriptor;
    stream->flags = flags | ALLOCATED;
    stream->own = (unsigned char *)(stream + 1);
    stream->own_size = FILE_BUFFER;
    stream->buffer = stream->own;
    stream->size = stream->own_size;
    stream->pushed = EOF;
    new_lock(stream);
    add_opened(stream);
    return stream;
}

FILE *freopen(const char *path, const char *mode, FILE *stream)
{
    unsigned flags;
    int how = parse_mode(mode, &flags);
    flockfile(stream);
    /* What waits is sent; its failing does not stop the reopening. */
    flush_waiting(stream);
    int reason = 0;
    if (how < 0)
        reason = EINVAL;
    else if (path == NULL)
        reason = EBADF;
    if (reason == 0) {
        int descriptor = open(path, how, 0666);
        if (descriptor < 0) {
            reason = errno;
        } else if (stream->descriptor >= 0 && descriptor != stream->descriptor) {
            /* Onto the old number, which dup2 closes first. */
            if (dup2(descriptor, stream->descriptor) < 0)
                reason = errno;
            close(descriptor);
        } else {
            stream->descriptor = descriptor;
        }
    }
    if (reason != 0) {
        funlockfile(stream);
        fclose(stream);
        errno = reason;
        return NULL;
    }
    /* As a stream just opened: nothing read ahead, nothing pushed back,
     * no end or failure seen, its buffering decided again. */
    stream->flags = flags | (stream->flags & ALLOCATED) | ASK_SCREEN;
    stream->position = 0;
    stream->filled = 0;
    stream->pushed = EOF;
    funlockfile(stream);
    return stream;
}

FILE *fdopen(int descriptor, const char *mode)
{
    unsigned flags;
    if (parse_mode(mode, &flags) < 0) {
        errno = EINVAL;
        return NULL;
    }
    /* "a" on a descriptor not opened to append: it is made to, so that
     * every write goes to the end, as fopen's would (musl does the same;
     * libc-test's regression/ftello-unflushed-append). */
    if (flags & APPENDING) {
        int now = fcntl(descriptor, F_GETFL);
        if (now >= 0 && !(now & O_APPEND))
            fcntl(descriptor, F_SETFL, now | O_APPEND);
    }
    FILE *stream = malloc(sizeof *stream + BUFSIZ);
    if (stream == NULL)
        return NULL;
    memset(stream, 0, sizeof *stream);
    stream->descriptor = descriptor;
    stream->flags = flags | ALLOCATED;
    stream->own = (unsigned char *)(stream + 1);
    stream->own_size = BUFSIZ;
    stream->buffer = stream->own;
    stream->size = stream->own_size;
    stream->pushed = EOF;
    new_lock(stream);
    add_opened(stream);
    return stream;
}

/* A stream that writes into memory (POSIX 2008): *pointer and *size say
 * where the bytes are, and how many, after each fflush and at fclose -
 * a string, a zero after its last byte. The buffer is the caller's to
 * free after fclose. Write-only, as POSIX's; fseek and ftell work, and
 * a write after a move past the end leaves zeros between. Mesa's
 * u_memstream (shader dumps and info logs) is its first user. */
FILE *open_memstream(char **pointer, size_t *size)
{
    if (pointer == NULL || size == NULL) {
        errno = EINVAL;
        return NULL;
    }
    /* The stream, its memory's record and its buffer in one piece, as
     * fdopen's; the bytes themselves apart, since they grow and the
     * caller keeps them. */
    FILE *stream = malloc(sizeof *stream + sizeof(struct memory) + BUFSIZ);
    if (stream == NULL)
        return NULL;
    char *data = malloc(1);
    if (data == NULL) {
        free(stream);
        return NULL;
    }
    data[0] = '\0';
    memset(stream, 0, sizeof *stream);
    stream->memory = (struct memory *)(stream + 1);
    *stream->memory = (struct memory){.pointer = pointer, .size = size, .data = data, .capacity = 1};
    stream->descriptor = -1;
    stream->flags = CAN_WRITE | MEMORY | ALLOCATED;
    stream->own = (unsigned char *)(stream->memory + 1);
    stream->own_size = BUFSIZ;
    stream->buffer = stream->own;
    stream->size = stream->own_size;
    stream->pushed = EOF;
    memory_tell(stream->memory);
    new_lock(stream);
    add_opened(stream);
    return stream;
}

/* A stream on `size` bytes of memory (POSIX 2008): the caller's
 * `buffer`, or, for NULL, a buffer of zeros the stream makes and fclose
 * frees. The mode is fopen's: "r" reads all `size` bytes; "w" starts
 * with none (a zero at the start); "a" starts after the buffer's first
 * zero (or at `size`) and writes there; "+" adds the other way. Writes
 * stop at `size` (ENOSPC); a zero follows the contents while there is
 * room. fseek and ftell work within 0 to `size`; fileno says EBADF.
 * NULL with EINVAL for a size of 0 or a bad mode. Weak, as posix.c's
 * functions are (and ctermid below): a program that carries its own
 * fallback fmemopen keeps it rather than clashing with this file, which
 * every program using printf links. */
__attribute__((__weak__)) FILE *fmemopen(void *restrict buffer, size_t size, const char *restrict mode)
{
    unsigned flags;
    if (size == 0 || parse_mode(mode, &flags) < 0) {
        errno = EINVAL;
        return NULL;
    }
    size_t extra = buffer == NULL ? size : 0;
    if (extra > SIZE_MAX - sizeof(FILE) - sizeof(struct fixed) - BUFSIZ) {
        errno = ENOMEM;
        return NULL;
    }
    FILE *stream = malloc(sizeof *stream + sizeof(struct fixed) + BUFSIZ + extra);
    if (stream == NULL)
        return NULL;
    memset(stream, 0, sizeof *stream);
    struct fixed *fixed = (struct fixed *)(stream + 1);
    unsigned char *data = buffer;
    if (data == NULL) {
        data = (unsigned char *)(fixed + 1) + BUFSIZ;
        memset(data, 0, size);
    }
    *fixed = (struct fixed){.data = data, .size = size};
    if (mode[0] == 'r') {
        fixed->length = size;
    } else if (mode[0] == 'w') {
        data[0] = 0;
    } else {
        fixed->length = strnlen((const char *)data, size);
        fixed->place = fixed->length;
    }
    stream->fixed = fixed;
    stream->descriptor = -1;
    stream->flags = flags | FIXED | ALLOCATED;
    stream->own = (unsigned char *)(fixed + 1);
    stream->own_size = BUFSIZ;
    stream->buffer = stream->own;
    stream->size = stream->own_size;
    stream->pushed = EOF;
    new_lock(stream);
    add_opened(stream);
    return stream;
}

/* What assert says when its condition is false, before it ends the
 * program the way abort does. Here, beside fprintf, to say it with. */
_Noreturn void __taaj_assert_failed(const char *condition, const char *file, int line, const char *function)
{
    fprintf(stderr, "%s:%d: %s: assertion failed: %s\n", file, line, function, condition);
    fflush(stderr);
    abort();
}

int fclose(FILE *stream)
{
    flockfile(stream);
    int result = flush_waiting(stream) < 0 ? EOF : 0;
    if (stream->flags & MEMORY)
        memory_tell(stream->memory); /* its memory is the caller's now */
    else if (stream->flags & FIXED)
        ; /* no descriptor; a buffer of its own goes with the stream */
    else if (close(stream->descriptor) < 0)
        result = EOF;
    int allocated = (stream->flags & ALLOCATED) != 0;
    if (!allocated) {
        /* One of the three: it stays, able to do nothing. */
        stream->flags = 0;
        stream->descriptor = -1;
        stream->position = 0;
        stream->filled = 0;
    }
    /* Let go before the list is taken: the list's lock comes first
     * (see the top). */
    funlockfile(stream);
    if (allocated) {
        /* Out of the list: `link` is whichever pointer points at it. */
        pthread_mutex_lock(&opened_lock);
        FILE **link = &opened;
        while (*link != NULL && *link != stream)
            link = &(*link)->following;
        if (*link == stream)
            *link = stream->following;
        pthread_mutex_unlock(&opened_lock);
        pthread_mutex_destroy(&stream->lock);
        free(stream);
    }
    return result;
}

static int setvbuf_unlocked(FILE *stream, char *buffer, int mode, size_t size)
{
    if (mode != _IOFBF && mode != _IOLBF && mode != _IONBF)
        return -1;
    /* Not with bytes in the buffer it has: they would be left behind. */
    if (stream->filled != 0 || stream->pushed != EOF)
        return -1;
    if (mode == _IONBF) {
        stream->buffer = &stream->single;
        stream->size = 1;
    } else if (buffer != NULL && size > 0) {
        stream->buffer = (unsigned char *)buffer;
        stream->size = size;
    } else if (stream->own != NULL) {
        stream->buffer = stream->own;
        stream->size = stream->own_size;
    } else {
        return -1; /* stderr has no buffer of its own to go back to */
    }
    stream->flags &= ~(BY_LINE | ASK_SCREEN);
    if (mode == _IOLBF)
        stream->flags |= BY_LINE;
    return 0;
}

/* ---- reading ---- */

int fgetc_unlocked(FILE *stream)
{
    if (begin_reading(stream) < 0)
        return EOF;
    if (stream->pushed != EOF) {
        int byte = stream->pushed;
        stream->pushed = EOF;
        return byte;
    }
    if (stream->position == stream->filled && refill(stream) < 0)
        return EOF;
    return stream->buffer[stream->position++];
}

int getc(FILE *stream)
{
    return fgetc(stream);
}

int getchar(void)
{
    return fgetc(stdin);
}

static int ungetc_unlocked(int byte, FILE *stream)
{
    if (byte == EOF || begin_reading(stream) < 0)
        return EOF;
    if (stream->pushed != EOF) {
        /* A second byte back (libc-conf-1): C promises one, but scanf
         * gives back the character it read too far with ungetc, and the
         * program's own ungetc after it must still work (libc-test's
         * ungetc). The byte pushed before goes into the buffer's room
         * already read, in front of the bytes still to come; with no
         * such room (nothing read from this buffer yet) it fails. */
        if (stream->buffer == NULL || stream->position == 0)
            return EOF;
        stream->buffer[--stream->position] = (unsigned char)stream->pushed;
    }
    stream->pushed = (unsigned char)byte;
    stream->flags &= ~AT_END; /* there is something to read again */
    return stream->pushed;
}

char *fgets_unlocked(char *to, int size, FILE *stream)
{
    if (size <= 0)
        return NULL;
    int kept = 0;
    while (kept < size - 1) {
        int byte = fgetc_unlocked(stream);
        if (byte == EOF) {
            /* Half a line and then a failure is not a line. */
            if (stream->flags & FAILED)
                return NULL;
            break;
        }
        to[kept++] = (char)byte;
        if (byte == '\n')
            break;
    }
    /* Nothing at all, at the end: that is how a loop over the lines of
     * a file is told to stop. */
    if (kept == 0 && size > 1)
        return NULL;
    to[kept] = '\0';
    return to;
}

/* getdelim (POSIX 2008): a line of any length - up to and with `delim`,
 * or to the end - into *line, which is made, or made bigger, with
 * realloc; *size says how big it is. Returns the bytes read, the NUL
 * after them not counted; -1 at the end with nothing read, or on an
 * error (errno EINVAL with nowhere to put it, ENOMEM, EOVERFLOW past
 * SSIZE_MAX). What fgets cannot do: a line longer than any buffer
 * fixed before reading it (J47's tools read with it). */
static ssize_t getdelim_unlocked(char **line, size_t *size, int delim, FILE *stream)
{
    if (!*line)
        *size = 0;
    size_t used = 0;
    for (;;) {
        int byte = fgetc_unlocked(stream);
        if (byte == EOF) {
            /* Half a line and then a failure is not a line. */
            if (used == 0 || (stream->flags & FAILED))
                return -1;
            break;
        }
        /* Room for this byte and the NUL after the line. */
        if (used + 2 > *size) {
            if (*size > SIZE_MAX / 2) {
                errno = EOVERFLOW;
                stream->flags |= FAILED;
                return -1;
            }
            size_t bigger = *size < 64 ? 64 : *size * 2;
            char *grown = realloc(*line, bigger);
            if (!grown) {
                errno = ENOMEM;
                stream->flags |= FAILED;
                return -1;
            }
            *line = grown;
            *size = bigger;
        }
        (*line)[used++] = (char)byte;
        if (byte == delim)
            break;
        if (used >= SSIZE_MAX) {
            errno = EOVERFLOW;
            stream->flags |= FAILED;
            return -1;
        }
    }
    (*line)[used] = '\0';
    return (ssize_t)used;
}

/* size times count into *total; false if it does not fit in a size_t
 * (then fread and fwrite do nothing). Plain C rather than clang's
 * __builtin_mul_overflow, so that TCC compiles this file too. */
static int product(size_t size, size_t count, size_t *total)
{
    if (count != 0 && size > SIZE_MAX / count)
        return 0;
    *total = size * count;
    return 1;
}

size_t fread_unlocked(void *to, size_t size, size_t count, FILE *stream)
{
    size_t total;
    if (!product(size, count, &total) || total == 0)
        return 0;
    if (begin_reading(stream) < 0)
        return 0;
    unsigned char *out = to;
    size_t done = 0;
    if (stream->pushed != EOF) {
        out[done++] = (unsigned char)stream->pushed;
        stream->pushed = EOF;
    }
    while (done < total) {
        size_t have = stream->filled - stream->position;
        if (have > 0) {
            if (have > total - done)
                have = total - done;
            memcpy(out + done, stream->buffer + stream->position, have);
            stream->position += have;
            done += have;
        } else if (total - done >= stream->size) {
            /* More wanted than the buffer holds: straight to where it
             * is going, without stopping in the buffer on the way. */
            size_t got = fetch(stream, out + done, total - done);
            if (got == 0)
                break;
            done += got;
        } else if (refill(stream) < 0) {
            break;
        }
    }
    return done / size;
}

/* ---- writing ---- */

size_t fwrite_unlocked(const void *from, size_t size, size_t count, FILE *stream)
{
    size_t total;
    if (!product(size, count, &total) || total == 0)
        return 0;
    if (begin_writing(stream) < 0 || put(stream, from, total) < 0)
        return 0;
    return count;
}

int fputc_unlocked(int byte, FILE *stream)
{
    unsigned char one = (unsigned char)byte;
    if (begin_writing(stream) < 0 || put(stream, &one, 1) < 0)
        return EOF;
    return one;
}

int putc(int byte, FILE *stream)
{
    return fputc(byte, stream);
}

int putchar(int byte)
{
    return fputc(byte, stdout);
}

int fputs_unlocked(const char *string, FILE *stream)
{
    if (begin_writing(stream) < 0 || put(stream, string, strlen(string)) < 0)
        return EOF;
    return 0;
}

/* The string and a new line. */
int puts(const char *string)
{
    flockfile(stdout);
    int result = fputs_unlocked(string, stdout) == EOF || fputc_unlocked('\n', stdout) == EOF ? EOF : 0;
    funlockfile(stdout);
    return result;
}

/* Where printf's text goes: a stream, and whether it took it. */
struct target {
    FILE *stream;
    int failed;
};

static void into_stream(void *context, const char *bytes, size_t count)
{
    struct target *target = context;
    if (put(target->stream, bytes, count) < 0)
        target->failed = 1;
}

static int vfprintf_unlocked(FILE *stream, const char *format, va_list arguments)
{
    if (begin_writing(stream) < 0)
        return EOF;
    struct target target = { stream, 0 };
    /* The text arrives in pieces: for "%s: %d\n", the string, then
     * ": ", then the digits, then the new line. A stream that keeps
     * nothing would send each as a write of its own, and another
     * program's text could land between them on the screen. So for
     * the length of this call it is lent a buffer, and what one call
     * printed is one write. */
    unsigned char lent[256];
    unsigned char *its_buffer = stream->buffer;
    size_t its_size = stream->size;
    int lend = its_size < sizeof lent && stream->filled == 0;
    if (lend) {
        stream->buffer = lent;
        stream->size = sizeof lent;
    }
    int total = __taaj_format(into_stream, &target, format, arguments);
    if (lend) {
        if (flush_waiting(stream) < 0)
            target.failed = 1;
        stream->buffer = its_buffer;
        stream->size = its_size;
    }
    return target.failed ? EOF : total;
}

int fprintf(FILE *stream, const char *format, ...)
{
    va_list arguments;
    va_start(arguments, format);
    int total = vfprintf(stream, format, arguments);
    va_end(arguments);
    return total;
}

int vprintf(const char *format, va_list arguments)
{
    return vfprintf(stdout, format, arguments);
}

int printf(const char *format, ...)
{
    va_list arguments;
    va_start(arguments, format);
    int total = vfprintf(stdout, format, arguments);
    va_end(arguments);
    return total;
}

/* What the last failure was, in words, on standard error - after the
 * caller's own words for what it was doing, if it has any. */
void perror(const char *doing)
{
    int reason = errno; /* before anything below can change it */
    if (doing != NULL && doing[0] != '\0')
        fprintf(stderr, "%s: %s\n", doing, strerror(reason));
    else
        fprintf(stderr, "%s\n", strerror(reason));
}

/* ---- where a stream is ---- */

/* An open_memstream stream's move: from its start, its place or its
 * end; before the start is EINVAL, as lseek's. */
static int memory_seek(struct memory *memory, long offset, int whence)
{
    size_t base = whence == SEEK_SET ? 0 : whence == SEEK_CUR ? memory->place : memory->length;
    if ((whence != SEEK_SET && whence != SEEK_CUR && whence != SEEK_END)
        || (offset < 0 && (size_t)-(offset + 1) + 1 > base) || (offset > 0 && (size_t)offset > SIZE_MAX / 2 - base)) {
        errno = EINVAL;
        return -1;
    }
    memory->place = offset < 0 ? base - ((size_t)-(offset + 1) + 1) : base + (size_t)offset;
    return 0;
}

/* An fmemopen stream's move: from its start, its place or the end of
 * its contents, to anywhere from 0 to the buffer's size - else EINVAL
 * (musl's and glibc's bounds). */
static int fixed_seek(struct fixed *fixed, long offset, int whence)
{
    size_t base = whence == SEEK_SET ? 0 : whence == SEEK_CUR ? fixed->place : fixed->length;
    if ((whence != SEEK_SET && whence != SEEK_CUR && whence != SEEK_END)
        || (offset < 0 && (size_t)-(offset + 1) + 1 > base) || (offset > 0 && (size_t)offset > fixed->size - base)) {
        errno = EINVAL;
        return -1;
    }
    fixed->place = offset < 0 ? base - ((size_t)-(offset + 1) + 1) : base + (size_t)offset;
    return 0;
}

static int fseek_unlocked(FILE *stream, long offset, int whence)
{
    if (stream->flags & WRITING) {
        if (flush_waiting(stream) < 0)
            return -1;
    } else if (whence == SEEK_CUR) {
        /* "From here" is from where the program is, and the descriptor
         * is ahead of that by what was read and not handed out. */
        offset -= (long)unread(stream);
    }
    if (stream->flags & MEMORY) {
        if (memory_seek(stream->memory, offset, whence) < 0)
            return -1;
    } else if (stream->flags & FIXED) {
        if (fixed_seek(stream->fixed, offset, whence) < 0)
            return -1;
    } else if (lseek(stream->descriptor, offset, whence) < 0)
        return -1;
    /* Neither reading nor writing now: whichever comes next starts
     * with an empty buffer, at the new place. */
    stream->position = 0;
    stream->filled = 0;
    stream->pushed = EOF;
    stream->flags &= ~(READING | WRITING | AT_END);
    return 0;
}

static long ftell_unlocked(FILE *stream)
{
    if (stream->flags & MEMORY)
        return (long)stream->memory->place + (long)((stream->flags & WRITING) ? stream->filled : 0);
    if (stream->flags & FIXED) {
        const struct fixed *fixed = stream->fixed;
        if (stream->flags & WRITING)
            return (long)((stream->flags & APPENDING) ? fixed->length : fixed->place) + (long)stream->filled;
        size_t ahead = unread(stream);
        return (long)(ahead < fixed->place ? fixed->place - ahead : 0);
    }
    /* Appending, with bytes not yet written: they will go to the end,
     * wherever the descriptor is now. */
    off_t place = lseek(stream->descriptor, 0, (stream->flags & (APPENDING | WRITING)) == (APPENDING | WRITING) ? SEEK_END : SEEK_CUR);
    if (place < 0)
        return -1;
    if (stream->flags & WRITING)
        return place + (long)stream->filled;
    return place - (long)unread(stream);
}

void rewind(FILE *stream)
{
    flockfile(stream);
    fseek_unlocked(stream, 0, SEEK_SET);
    stream->flags &= ~FAILED;
    funlockfile(stream);
}

int feof_unlocked(FILE *stream)
{
    return (stream->flags & AT_END) != 0;
}

int ferror_unlocked(FILE *stream)
{
    return (stream->flags & FAILED) != 0;
}

void clearerr_unlocked(FILE *stream)
{
    stream->flags &= ~(AT_END | FAILED);
}

int fileno(FILE *stream)
{
    /* open_memstream's has none. */
    if (stream->descriptor < 0) {
        errno = EBADF;
        return -1;
    }
    return stream->descriptor;
}

/* POSIX: unlink for a file, rmdir for a directory (unlink says EISDIR). */
int remove(const char *path)
{
    if (unlink(path) == 0)
        return 0;
    if (errno != EISDIR)
        return -1;
    return rmdir(path);
}

/* ---- the same, with the stream's lock held (see the top) ---- */

#define LOCKED(stream, call) \
    do { \
        flockfile(stream); \
        __typeof__(call) result_ = (call); \
        funlockfile(stream); \
        return result_; \
    } while (0)

int setvbuf(FILE *stream, char *buffer, int mode, size_t size)
{
    LOCKED(stream, setvbuf_unlocked(stream, buffer, mode, size));
}

/* setbuf(stream, buffer): setvbuf with BUFSIZ bytes, fully buffered -
 * or, for a null buffer, not buffered (C99 7.21.5.5). libc++ 23's
 * <fstream> uses it. */
void setbuf(FILE *stream, char *buffer)
{
    (void)setvbuf(stream, buffer, buffer != NULL ? _IOFBF : _IONBF, BUFSIZ);
}

int fgetc(FILE *stream)
{
    LOCKED(stream, fgetc_unlocked(stream));
}

int getc_unlocked(FILE *stream)
{
    return fgetc_unlocked(stream);
}

int getchar_unlocked(void)
{
    return fgetc_unlocked(stdin);
}

int ungetc(int byte, FILE *stream)
{
    LOCKED(stream, ungetc_unlocked(byte, stream));
}

char *fgets(char *to, int size, FILE *stream)
{
    LOCKED(stream, fgets_unlocked(to, size, stream));
}

ssize_t getdelim(char **line, size_t *size, int delim, FILE *stream)
{
    if (!line || !size || !stream) {
        errno = EINVAL;
        return -1;
    }
    LOCKED(stream, getdelim_unlocked(line, size, delim, stream));
}

ssize_t getline(char **line, size_t *size, FILE *stream)
{
    return getdelim(line, size, '\n', stream);
}

size_t fread(void *to, size_t size, size_t count, FILE *stream)
{
    LOCKED(stream, fread_unlocked(to, size, count, stream));
}

size_t fwrite(const void *from, size_t size, size_t count, FILE *stream)
{
    LOCKED(stream, fwrite_unlocked(from, size, count, stream));
}

int fputc(int byte, FILE *stream)
{
    LOCKED(stream, fputc_unlocked(byte, stream));
}

int putc_unlocked(int byte, FILE *stream)
{
    return fputc_unlocked(byte, stream);
}

int putchar_unlocked(int byte)
{
    return fputc_unlocked(byte, stdout);
}

int fputs(const char *string, FILE *stream)
{
    LOCKED(stream, fputs_unlocked(string, stream));
}

/* What one printf prints is one piece: no other thread's text lands in
 * the middle of it. */
int vfprintf(FILE *stream, const char *format, va_list arguments)
{
    LOCKED(stream, vfprintf_unlocked(stream, format, arguments));
}

int fseek(FILE *stream, long offset, int whence)
{
    LOCKED(stream, fseek_unlocked(stream, offset, whence));
}

long ftell(FILE *stream)
{
    LOCKED(stream, ftell_unlocked(stream));
}

/* fseek and ftell with an off_t (J40: libc++'s fstream uses them). An
 * off_t is a long on the 64-bit machines, so they are the same; on i686
 * (K175) it is 64 bits and a long 32, and stdio's place is a long. */
int fseeko(FILE *stream, off_t offset, int whence)
{
    if (offset != (long)offset) {
        errno = EOVERFLOW;
        return -1;
    }
    return fseek(stream, (long)offset, whence);
}

off_t ftello(FILE *stream)
{
    return ftell(stream);
}

/* fgetpos and fsetpos (C): ftello and fseeko(SEEK_SET) by way of an
 * fpos_t - a stream has no shift state to keep with the offset. */
int fgetpos(FILE *restrict stream, fpos_t *restrict place)
{
    off_t offset = ftello(stream);
    if (offset < 0)
        return -1;
    place->__offset = offset;
    return 0;
}

int fsetpos(FILE *stream, const fpos_t *place)
{
    return fseeko(stream, (off_t)place->__offset, SEEK_SET);
}

/* ctermid: the name of the program's terminal - "/dev/tty" (libc's
 * descriptors.rs opens it), which needs 9 bytes (L_ctermid). */
__attribute__((__weak__)) char *ctermid(char *s)
{
    static char own[L_ctermid];
    char *to = s != NULL ? s : own;
    memcpy(to, "/dev/tty", sizeof "/dev/tty");
    return to;
}

int feof(FILE *stream)
{
    LOCKED(stream, feof_unlocked(stream));
}

int ferror(FILE *stream)
{
    LOCKED(stream, ferror_unlocked(stream));
}

void clearerr(FILE *stream)
{
    flockfile(stream);
    clearerr_unlocked(stream);
    funlockfile(stream);
}
