/* debugsignal: what tools/lldb-native-test.sh unwinds a signal handler
   in (TheTaaJ K262, k262-4). It sets an alarm and then computes, making
   no system call, in one function, `waiting`, until the alarm's handler
   says it rang: the kernel interrupts `waiting` between two of its
   instructions and runs the handler through libc's
   __taaj_signal_entry. Stopped at a breakpoint in the handler, lldb's
   `bt` goes from `on_alarm` through libc's frames and the signal's to
   `waiting`, at its loop's line, and on to main. Built -O0 -g and not
   stripped, as debugee is (kernel64/scripts/debugee.c), so that lldb has
   its lines. */
#include <signal.h>
#include <stdio.h>
#include <unistd.h>

static volatile sig_atomic_t rang;

static void on_alarm(int signal)
{
    rang = signal; /* line: on_alarm's */
}

/* The loop on one line, so that wherever the signal comes the line is
   this one. */
static void waiting(void)
{
    while (!rang) continue; /* line: waiting's loop */
}

int main(void)
{
    signal(SIGALRM, on_alarm);
    alarm(1);
    waiting(); /* line: main's call */
    printf("debugsignal: rang %d\n", (int)rang);
    fflush(stdout);
    return 5;
}
