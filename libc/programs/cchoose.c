/* cchoose - files the user picks, from C (TheTaaJ k275-chooser-1), through
   taaj/window.h: taaj_window_choose, TAAJ_WINDOW_CHOSEN,
   taaj_window_chosen_fd and taaj_window_chosen_done, over the system's
   file chooser (K279). Its manifest gives it windows and nothing else:
   every file it reads or writes is one the user picked.
   For chooser-test.sh, which starts it in the background (`cchoose &`)
   and answers each choice in the chooser's window:
     choice 1, a save of fromc.txt     Enter: saved where the chooser is;
                                       TEXT written through the descriptor;
     choice 2, an open                 "fromc.txt" typed, Enter: TEXT read
                                       back, through read and through stdio;
     choice 3, an open                 Escape: cancelled, no file;
     choice 4, a save of fromc.txt     Enter, then y (replace it): given up
                                       before its file is taken, and no file
                                       after - fromc.txt stays TEXT (the
                                       test reads the disk after).
   And around them every check the header promises: names that are not
   plain refused, one choice at a time, a file taken once, an open's file
   read-only and a save's write-only, both close-on-exec and no path, a
   file kept through EMFILE for a second try, a done only for a picked
   save. (That the file service itself refuses a save's file a read -
   below libc - choosecheck checks: only Rust's taaj::files asks it
   straight.) Each step says so
   ("[cchoose] ..."); the last line counts the checks. */

#include <errno.h>
#include <fcntl.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/xattr.h>
#include <taaj/window.h>
#include <unistd.h>

_Static_assert(sizeof(struct taaj_window_event) == 40, "the event as libc's window.rs lays it out");
_Static_assert(offsetof(struct taaj_window_event, u) == 4, "the union after the kind");
_Static_assert(TAAJ_WINDOW_CHOSEN == 17, "17: 16 is TAAJ_WINDOW_BUFFERED's");

#define TEXT "written by C\n"
#define NAME "fromc.txt"

static int checks, failed;

#define CHECK(ok, what)                                                   \
    do {                                                                  \
        checks++;                                                         \
        if (!(ok)) {                                                      \
            failed++;                                                     \
            printf("[cchoose] FAILED: %s (errno %d)\n", what, errno);     \
        }                                                                 \
    } while (0)

/* -1 with this errno. */
#define REFUSED(call, code, what) CHECK((errno = 0, (call) == -1 && errno == (code)), what)

/* Waits for the chooser's answer, the other events skipped. */
static int answer(taaj_window *window, struct taaj_window_event *event) {
    for (;;) {
        if (taaj_window_event(window, event) != 0) {
            printf("[cchoose] FAILED: the display has gone (errno %d)\n", errno);
            return -1;
        }
        if (event->kind == TAAJ_WINDOW_CHOSEN)
            return 0;
    }
}

int main(void) {
    taaj_window *window = taaj_window_open("cchoose", 240, 80);
    if (window == NULL) {
        printf("[cchoose] FAILED: no window (errno %d)\n", errno);
        return 1;
    }
    uint32_t width, height;
    size_t stride;
    uint32_t *pixels = taaj_window_pixels(window, &width, &height, &stride);
    for (uint32_t row = 0; row < height; row++)
        for (uint32_t column = 0; column < width; column++)
            pixels[row * stride + column] = 0xffffffff;
    taaj_window_damage(window, 0, 0, width, height);

    /* Refused before anything is sent. */
    char long_name[TAAJ_WINDOW_CHOOSER_NAME_MAX + 2];
    memset(long_name, 'n', sizeof long_name - 1);
    long_name[sizeof long_name - 1] = 0;
    REFUSED(taaj_window_choose(NULL, 0, "t", NULL), EINVAL, "a NULL window");
    REFUSED(taaj_window_choose(window, 1, "t", "a/b"), EINVAL, "a path suggested");
    REFUSED(taaj_window_choose(window, 1, "t", "../up"), EINVAL, "a way up suggested");
    REFUSED(taaj_window_choose(window, 1, "t", NULL), EINVAL, "a save with no name");
    REFUSED(taaj_window_choose(window, 1, "t", "x.saving"), EINVAL, "the chooser's own name");
    REFUSED(taaj_window_choose(window, 1, "t", long_name), EINVAL, "a name of 65 bytes");
    REFUSED(taaj_window_choose(window, 0, "t", "x"), EINVAL, "a name for an open");
    REFUSED(taaj_window_chosen_fd(window, NULL, 0), ENOENT, "a file before any choice");
    REFUSED(taaj_window_chosen_fd(window, NULL, 4), EINVAL, "a NULL name with a size");
    REFUSED(taaj_window_chosen_done(window, 1), EINVAL, "a done before any choice");
    REFUSED(taaj_window_chosen_done(NULL, 1), EINVAL, "a done for a NULL window");
    printf("[cchoose] a path is not sent\n");

    struct taaj_window_event event;
    char name[TAAJ_WINDOW_CHOOSER_NAME_MAX + 1];

    /* 1. A save: TEXT written to the file the user picked. A title over
       48 bytes is cut, not refused. */
    CHECK(taaj_window_choose(window, 1, "Save from C - a title longer than the chooser's 48 bytes", NAME) == 0, "the save asked");
    REFUSED(taaj_window_choose(window, 0, "again", NULL), EBUSY, "a second choice while the first is open");
    printf("[cchoose] asked to save " NAME "\n");
    if (answer(window, &event) != 0)
        return 1;
    CHECK(event.u.chosen.status == TAAJ_WINDOW_PICKED, "the save picked");
    CHECK(event.u.chosen.length == strlen(NAME), "the picked name's length");
    int fd = taaj_window_chosen_fd(window, name, sizeof name);
    CHECK(fd >= 0, "the save's descriptor");
    CHECK(strcmp(name, NAME) == 0, "the save's name");
    REFUSED(taaj_window_chosen_fd(window, name, sizeof name), ENOENT, "the file taken twice");
    REFUSED(taaj_window_choose(window, 0, "again", NULL), EBUSY, "a choice while a save is written");
    CHECK(write(fd, TEXT, strlen(TEXT)) == (ssize_t)strlen(TEXT), "TEXT written");
    char back[64];
    REFUSED(read(fd, back, sizeof back), EBADF, "a save's file read");
    REFUSED(pread(fd, back, sizeof back, 0), EBADF, "a save's file read at an offset");
    CHECK((fcntl(fd, F_GETFL) & O_ACCMODE) == O_WRONLY, "a save's file write-only");
    CHECK(fcntl(fd, F_GETFD) & FD_CLOEXEC, "a save's file close-on-exec");
    struct stat status;
    CHECK(fstat(fd, &status) == 0 && S_ISREG(status.st_mode) && status.st_size == (off_t)strlen(TEXT), "a save's file's size, by fstat");
    REFUSED(fchdir(fd), ENOTDIR, "a picked file is not a path");
    /* Attributes: given through a write-only descriptor (libc writes the
       value as given when the service will not say its type), never read
       through one - the service refuses it, not libc (its attributes are
       the user's data, a replaced file's after a kept save). */
    CHECK(fsetxattr(fd, "user.from", "C", 1, 0) == 0, "an attribute given through a save's file");
    REFUSED(fgetxattr(fd, "user.from", back, sizeof back), EPERM, "an attribute read through a save's file");
    REFUSED(flistxattr(fd, back, sizeof back), EPERM, "the attributes listed through a save's file");
    REFUSED(fsetxattr(fd, "user.from", "C", 1, XATTR_REPLACE), EPERM, "XATTR_REPLACE, which a save's file cannot tell");
    REFUSED(fremovexattr(fd, "user.none"), EPERM, "an attribute removed through a save's file (its ENODATA would tell)");
    CHECK(close(fd) == 0, "the save's file closed");
    CHECK(taaj_window_chosen_done(window, 1) == 0, "the save done");
    REFUSED(taaj_window_chosen_done(window, 1), EINVAL, "done twice");
    printf("[cchoose] saved %s: %zu bytes\n", name, strlen(TEXT));

    /* 2. An open: TEXT read back. A short buffer has the name's start. */
    CHECK(taaj_window_choose(window, 0, "Open from C", NULL) == 0, "the open asked");
    printf("[cchoose] asked to open\n");
    if (answer(window, &event) != 0)
        return 1;
    CHECK(event.u.chosen.status == TAAJ_WINDOW_PICKED, "the open picked");
    /* No descriptor free: EMFILE, and the file kept for a second try. */
    static int spare[512];
    int spares = 0;
    errno = 0;
    for (int d; spares < (int)(sizeof spare / sizeof *spare) && (d = dup(1)) >= 0;)
        spare[spares++] = d;
    CHECK(spares > 0 && errno == EMFILE, "the descriptors all taken");
    char start[4];
    REFUSED(taaj_window_chosen_fd(window, start, sizeof start), EMFILE, "a file with no descriptor free");
    if (spares > 0)
        close(spare[--spares]);
    fd = taaj_window_chosen_fd(window, start, sizeof start);
    CHECK(fd >= 0, "the open's descriptor, after one was closed");
    while (spares > 0)
        close(spare[--spares]);
    CHECK(fcntl(fd, F_GETFD) & FD_CLOEXEC, "an open's file close-on-exec");
    CHECK(strcmp(start, "fro") == 0, "the name cut snprintf's way");
    memset(back, 0, sizeof back);
    CHECK(read(fd, back, sizeof back - 1) == (ssize_t)strlen(TEXT) && strcmp(back, TEXT) == 0, "TEXT read back");
    REFUSED(write(fd, "x", 1), EBADF, "an open's file written");
    CHECK((fcntl(fd, F_GETFL) & O_ACCMODE) == O_RDONLY, "an open's file read-only");
    CHECK(lseek(fd, 0, SEEK_SET) == 0, "back to its start");
    REFUSED(taaj_window_chosen_done(window, 1), EINVAL, "a done for an open");
    FILE *file = fdopen(fd, "r");
    CHECK(file != NULL, "fdopen of the picked file");
    if (file != NULL) {
        char line[64] = "";
        CHECK(fgets(line, sizeof line, file) != NULL && strcmp(line, TEXT) == 0, "TEXT read through stdio");
        CHECK(fclose(file) == 0, "the open's file closed");
    }
    printf("[cchoose] opened %s...: %zu bytes, as saved\n", start, strlen(TEXT));

    /* 3. Cancelled: no file. */
    CHECK(taaj_window_choose(window, 0, "Cancel this", NULL) == 0, "the third asked");
    printf("[cchoose] asked to open, to be cancelled\n");
    if (answer(window, &event) != 0)
        return 1;
    CHECK(event.u.chosen.status == TAAJ_WINDOW_CANCELLED && event.u.chosen.length == 0, "cancelled, no name");
    REFUSED(taaj_window_chosen_fd(window, name, sizeof name), ENOENT, "no file with a cancel");
    REFUSED(taaj_window_chosen_done(window, 1), EINVAL, "no done with a cancel");
    printf("[cchoose] cancelled: no file\n");

    /* 4. A save given up: fromc.txt as it was. */
    CHECK(taaj_window_choose(window, 1, "Save, then give up", NAME) == 0, "the fourth asked");
    printf("[cchoose] asked to save " NAME " again\n");
    if (answer(window, &event) != 0)
        return 1;
    CHECK(event.u.chosen.status == TAAJ_WINDOW_PICKED, "the second save picked");
    /* Said kept before its file is taken: nothing was written to it, so
       it is given up, not put in place of fromc.txt (which it would
       empty - the third review), and said EINVAL. The file goes with
       it, never handed out after (the second review's W2). The test
       script finds the chooser removed fromc.txt.saving, and fromc.txt
       as saved first. */
    REFUSED(taaj_window_chosen_done(window, 1), EINVAL, "a save kept with its file never taken");
    REFUSED(taaj_window_chosen_done(window, 0), EINVAL, "the save given up already");
    REFUSED(taaj_window_chosen_fd(window, NULL, 0), ENOENT, "no file after the save is given up");
    printf("[cchoose] gave up the second save\n");

    taaj_window_close(window);
    if (failed)
        printf("[cchoose] %d of %d checks failed\n", failed, checks);
    else
        printf("[cchoose] %d checks, all passed\n", checks);
    return failed != 0;
}
