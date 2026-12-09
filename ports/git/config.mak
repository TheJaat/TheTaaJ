# Git for TheTaaJ (K260): git's own Makefile, told what TheTaaJ is.
# tools/build-git.sh copies this to the source tree's config.mak and
# gives, on make's command line, TAAJ_CFLAGS (the Makefile's TAAJ_CFLAGS
# or TAAJ_A64_CFLAGS), TAAJ_LIBS (TheTaaJ's zlib and C library) and
# uname_S/M/O/R: config.mak.uname sets those with := from the host's
# uname before this file is read, and Linux's settings (sysinfo,
# /proc) would follow them in.

CC = $(TAAJ_CC)
AR = $(TAAJ_AR)
# GNU's C (git uses typeof and statement expressions); git's own code
# warns where TheTaaJ's flags are stricter than its DEVELOPER ones.
CFLAGS = $(TAAJ_CFLAGS)
LDFLAGS =
EXTLIBS = $(TAAJ_LIBS)
ZLIB_PATH =
NEEDS_LIBICONV =
NEEDS_LIBRT =

# Not there on TheTaaJ, or not wanted in a first git: no network
# helpers (curl, OpenSSL), no Perl, Python or Tcl/Tk programs, no
# translations, no Rust parts (git's optional ones).
NO_RUST = YesPlease
NO_CURL = YesPlease
NO_OPENSSL = YesPlease
NO_EXPAT = YesPlease
NO_PERL = YesPlease
NO_PYTHON = YesPlease
NO_TCLTK = YesPlease
NO_GETTEXT = YesPlease
NO_GITWEB = YesPlease
NO_INSTALL_HARDLINKS = YesPlease
NO_FSMONITOR = YesPlease
# Unix domain sockets are not there (credential-cache's daemon).
NO_UNIX_SOCKETS = YesPlease
# iconv is musl's, which has fewer encodings than git's tests want:
# commits are UTF-8, and git converts nothing.
NO_ICONV = YesPlease
# The C library's regex (musl's TRE) has no REG_STARTEND: git's own.
NO_REGEX = NeedsStartEnd
# What libc has but git's guesses for an unknown system leave out.
HAVE_STRINGS_H = YesPlease
NO_STRLCPY = YesPlease
NO_STRCASESTR = YesPlease
NO_SYS_POLL_H =
# No fork: start_command makes its programs with posix_spawn
# (git-taaj.patch); git's async work runs on a thread, not a process.
BASIC_CFLAGS += -DNO_FORK

prefix = /
gitexecdir = /libexec/git-core
