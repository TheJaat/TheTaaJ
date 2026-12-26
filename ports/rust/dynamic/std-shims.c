/* std-shims.c - what Rust's std as a shared library (libstd-*.so,
 * tools/build-std-so.sh, K216 step 7) calls and TheTaaJ's libc.so does
 * not have yet, linked into the library alone and hidden there.
 *
 * A static std program never needs these: its link throws away every
 * function nobody calls (--gc-sections), and with them the calls. A
 * shared library keeps all of std, so each function std can call must
 * be found - imaged refuses a library that needs a symbol nobody has.
 *
 *   killpg   std::process::Child's process-group signal
 *            (std/src/sys/process/unix/unix.rs). POSIX defines it as
 *            kill(-pgrp, sig); TheTaaJ's kill signals the program
 *            itself or a child it started (libc/c/signal.c) and says
 *            ESRCH for anything else, so this does too - the right
 *            answer until libc has process groups and its own killpg,
 *            which then takes this one's place (libc is TheJat-WSL's). */

int kill(int process, int signal);

__attribute__((visibility("hidden"))) int killpg(int group, int signal)
{
    return kill(-group, signal);
}
