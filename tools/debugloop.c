/* debugloop: what tools/lldb-native-test.sh breaks into (TheTaaJ K262,
   k262-3; M4's "break into a running program with the debugger"). It
   says it has started, then computes for a long time in one function,
   `spinning`, making no system call there: lldb's `process interrupt`,
   and Ctrl+C typed at the terminal, find it running, and `bt` names
   `spinning`, called from main. Built -O0 -g and not stripped, as
   debugee is (kernel64/scripts/debugee.c), so that lldb has its lines.

   A program of its own, not a mode of debugee: debugee's main takes no
   arguments, and gdb and lldb show it as `main ()` / `main` in the
   other tests' checks - with argc and argv they would show them. */
#include <stdio.h>

static volatile unsigned long long turns;

/* Not for ever: 2^40 turns, a quarter of an hour or more even under
   KVM, so that a test that failed to stop it leaves nothing running for
   long. The loop on one line, so that wherever it is stopped the line
   is this one. */
static int spinning(void)
{
    while (turns < (1ULL << 40)) turns++; /* line: spinning's loop */
    return 3;
}

int main(void)
{
    printf("debugloop: spinning\n");
    fflush(stdout);
    return spinning(); /* line: main's call */
}
