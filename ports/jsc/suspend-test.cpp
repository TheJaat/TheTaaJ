/* suspend-test.cpp - how JavaScriptCore's collector stops a thread on
 * TheTaaJ (ports/jsc, webkit-1; docs/design/jsc.md sections 3 and 7), on
 * WTF alone: WTF::Thread::suspend, getRegisters and resume, with the
 * registers the suspended thread held looked for where the collector
 * looks, its PlatformRegisters copy and its stack.
 *
 *   - The copy itself (TheTaaJ only): a thread with SIGUSR1 blocked takes
 *     the signal suspend sent with sigtimedwait, then calls WTF's handler
 *     through an assembly trampoline that has just loaded a magic value
 *     into every callee-saved register. Every value must be in the copy
 *     getRegisters gives: nothing lies between the registers and the
 *     handler's copy of them.
 *   - The real paths: a thread keeps a magic value in every callee-saved
 *     register while it is suspended SUSPENSIONS times in each of three
 *     ways - its handler run by libc inside an unblock (synchronous), by
 *     libc after a lock of its own (deferred: malloc and free), or by the
 *     kernel (a plain loop). Every value must be in the copied registers
 *     or in the stack from the copied stack pointer up, as
 *     MachineStackMarker copies it. A wrapper around WTF's handler counts
 *     each path's entries: a context from the kernel, or none (libc's)
 *     while the thread is unblocking (synchronous) or not (deferred).
 *
 * Built by tools/build-jsc.sh for TheTaaJ (with port-test.h's checks) and
 * for the host, where the copy is the kernel's whole machine context and
 * only the real paths run. */
#include <cmakeconfig.h>

#include <wtf/Threading.h>

#include <atomic>
#include <pthread.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#define PORT_TEST "suspend-test"
#include "../../tools/port-test.h"

namespace {

constexpr int SUSPENSIONS = 10000;
#if OS(TAAJ)
constexpr int PATH_MINIMUM = 100;
#endif

#if CPU(X86_64)
constexpr int REGISTERS = 6; // rbx, rbp, r12-r15
#elif CPU(ARM64)
constexpr int REGISTERS = 19; // x19-x29, d8-d15
#endif

uintptr_t magic[REGISTERS];

void (*wtfHandler)(int, siginfo_t*, void*);

// Whether the PlatformRegisters copy (its `size` bytes) or the stack
// from its stack pointer to `top` holds every magic value.
bool allFound(const WTF::PlatformRegisters& registers, size_t size, const void* stackPointer, const void* top)
{
    for (int i = 0; i < REGISTERS; i++) {
        bool found = false;
        const uintptr_t* words = reinterpret_cast<const uintptr_t*>(&registers);
        for (size_t w = 0; !found && w < size / sizeof(uintptr_t); w++)
            found = words[w] == magic[i];
        for (const uintptr_t* at = static_cast<const uintptr_t*>(stackPointer); !found && at < top; at++)
            found = *at == magic[i];
        if (!found)
            return false;
    }
    return true;
}

const void* stackPointerOf(const WTF::PlatformRegisters& registers)
{
#if OS(TAAJ)
    return registers.stackPointer;
#elif CPU(X86_64)
    return reinterpret_cast<const void*>(registers.machineContext.gregs[REG_RSP]);
#elif CPU(ARM64)
    return reinterpret_cast<const void*>(registers.machineContext.sp);
#endif
}

} // namespace

// The callee-saved registers loaded from `values` (REGISTERS of them),
// the stack pointer at the call stored in trampolineStack, then
// `function(argument, 0, 0)` called (the loops below, or WTF's handler
// with SIGUSR1, no information and no context), then the registers put
// back.
extern "C" void withMagicRegisters(const uintptr_t* values, const void* function, void* argument);
extern "C" {
const void* trampolineStack;
}
#if CPU(X86_64)
asm(".text\n"
    ".globl withMagicRegisters\n"
    "withMagicRegisters:\n"
    "    push %rbx\n    push %rbp\n    push %r12\n    push %r13\n    push %r14\n    push %r15\n"
    "    sub $8, %rsp\n" // 16-byte aligned at the call
    "    mov %rsi, %rax\n"
    "    mov %rdx, %r11\n"
    "    mov %rsp, trampolineStack(%rip)\n"
    "    xor %esi, %esi\n"
    "    xor %edx, %edx\n"
    "    mov 0(%rdi), %rbx\n    mov 8(%rdi), %rbp\n    mov 16(%rdi), %r12\n"
    "    mov 24(%rdi), %r13\n    mov 32(%rdi), %r14\n    mov 40(%rdi), %r15\n"
    "    mov %r11, %rdi\n"
    "    call *%rax\n"
    "    add $8, %rsp\n"
    "    pop %r15\n    pop %r14\n    pop %r13\n    pop %r12\n    pop %rbp\n    pop %rbx\n"
    "    ret\n");
#elif CPU(ARM64)
asm(".text\n"
    ".globl withMagicRegisters\n"
    "withMagicRegisters:\n"
    "    stp x29, x30, [sp, #-160]!\n"
    "    stp x19, x20, [sp, #16]\n    stp x21, x22, [sp, #32]\n    stp x23, x24, [sp, #48]\n"
    "    stp x25, x26, [sp, #64]\n    stp x27, x28, [sp, #80]\n"
    "    stp d8, d9, [sp, #96]\n    stp d10, d11, [sp, #112]\n    stp d12, d13, [sp, #128]\n    stp d14, d15, [sp, #144]\n"
    "    mov x16, x1\n"
    "    mov x17, x0\n"
    "    mov x0, x2\n"
    "    mov x9, sp\n"
    "    adrp x10, trampolineStack\n"
    "    str x9, [x10, :lo12:trampolineStack]\n"
    "    mov x1, xzr\n"
    "    mov x2, xzr\n"
    "    ldp x19, x20, [x17, #0]\n    ldp x21, x22, [x17, #16]\n    ldp x23, x24, [x17, #32]\n"
    "    ldp x25, x26, [x17, #48]\n    ldp x27, x28, [x17, #64]\n    ldr x29, [x17, #80]\n"
    "    ldp d8, d9, [x17, #88]\n    ldp d10, d11, [x17, #104]\n    ldp d12, d13, [x17, #120]\n    ldp d14, d15, [x17, #136]\n"
    "    blr x16\n"
    "    ldp d8, d9, [sp, #96]\n    ldp d10, d11, [sp, #112]\n    ldp d12, d13, [sp, #128]\n    ldp d14, d15, [sp, #144]\n"
    "    ldp x19, x20, [sp, #16]\n    ldp x21, x22, [sp, #32]\n    ldp x23, x24, [sp, #48]\n"
    "    ldp x25, x26, [sp, #64]\n    ldp x27, x28, [sp, #80]\n"
    "    ldp x29, x30, [sp], #160\n"
    "    ret\n");
#endif

namespace {

// ---- The copy itself (TheTaaJ). ----

#if OS(TAAJ)
void copyItself()
{
    std::atomic<bool> blocked { false };
    auto thread = Thread::create("copy"_s, [&] {
        sigset_t usr1;
        sigemptyset(&usr1);
        sigaddset(&usr1, SIGUSR1);
        pthread_sigmask(SIG_BLOCK, &usr1, nullptr);
        blocked = true;
        struct timespec wait = { 30, 0 };
        if (sigtimedwait(&usr1, nullptr, &wait) == SIGUSR1)
            withMagicRegisters(magic, reinterpret_cast<const void*>(wtfHandler), reinterpret_cast<void*>(SIGUSR1));
        // SIGUSR1 stays blocked here (sigsuspend put the mask back).
    });
    while (!blocked)
        sched_yield();
    {
        ThreadSuspendLocker locker;
        check(!!thread->suspend(locker));
        WTF::PlatformRegisters registers { };
        size_t size = thread->getRegisters(locker, registers);
        check(size == sizeof(registers));
        // Every value in the copy, or in the handler's own frame: from
        // the stack pointer it recorded up to the trampoline's call, with
        // nothing of libc's between. The compiler may set a register
        // before the copy (the frame pointer, the stack protector's
        // guard), having pushed the caller's value in that frame, where
        // the collector's stack scan finds it.
        bool every = true;
        int inCopy = 0;
        for (int i = 0; i < REGISTERS; i++) {
            bool found = false;
            for (int r = 0; r < REGISTERS; r++)
                found |= registers.calleeSaved[r] == magic[i];
            inCopy += found;
            for (const uintptr_t* at = static_cast<const uintptr_t*>(registers.stackPointer);
                !found && at < trampolineStack; at++)
                found = *at == magic[i];
            every &= found;
        }
        // The copy, not the frame, holds most: without it only the
        // registers the prologue pushed would be found.
        check(inCopy >= REGISTERS / 2);
        check(every);
        printf("suspend-test: the copy: %s (%d of %d in the copy, the rest in the handler's frame)\n",
            every ? "every callee-saved register" : "a register MISSING", inCopy, REGISTERS);
        thread->resume(locker);
    }
    thread->waitForCompletion();
}
#endif

// ---- The real paths. ----

enum Path { Synchronous, Deferred, Kernel, Paths };
std::atomic<int> entries[Paths];
int totals[Paths];
std::atomic<int> depth;
std::atomic<bool> unblocking;
std::atomic<bool> stop;

void wrapper(int signal, siginfo_t* info, void* context)
{
    if (!depth++) {
        if (context)
            entries[Kernel]++;
        else if (unblocking)
            entries[Synchronous]++;
        else
            entries[Deferred]++;
    }
    wtfHandler(signal, info, context);
    depth--;
}

void plainLoop(void*)
{
    while (!stop)
        asm volatile("" ::: "memory");
}

#if OS(TAAJ)
void mallocLoop(void*)
{
    while (!stop) {
        void* volatile block = malloc(64);
        free(block);
    }
}

void unblockLoop(void*)
{
    sigset_t usr1;
    sigemptyset(&usr1);
    sigaddset(&usr1, SIGUSR1);
    while (!stop) {
        sigset_t pending;
        sigpending(&pending);
        if (sigismember(&pending, SIGUSR1)) {
            unblocking = true;
            pthread_sigmask(SIG_UNBLOCK, &usr1, nullptr);
            unblocking = false;
            pthread_sigmask(SIG_BLOCK, &usr1, nullptr);
        }
    }
}
#endif

void realPath(const char* name, Path path, void (*loop)(void*))
{
    stop = false;
    for (auto& count : entries)
        count = 0;
    std::atomic<bool> started { false };
    auto thread = Thread::create("path"_s, [&] {
        if (path == Synchronous) {
            sigset_t usr1;
            sigemptyset(&usr1);
            sigaddset(&usr1, SIGUSR1);
            pthread_sigmask(SIG_BLOCK, &usr1, nullptr);
        }
        started = true;
        withMagicRegisters(magic, reinterpret_cast<const void*>(loop), nullptr);
    });
    while (!started)
        sched_yield();
    int found = 0, suspended = 0;
    struct timespec begin, end;
    clock_gettime(CLOCK_MONOTONIC, &begin);
    for (int i = 0; i < SUSPENSIONS; i++) {
        ThreadSuspendLocker locker;
        if (!thread->suspend(locker))
            continue;
        suspended++;
        WTF::PlatformRegisters registers { };
        size_t size = thread->getRegisters(locker, registers);
        if (allFound(registers, size, stackPointerOf(registers), thread->stack().origin()))
            found++;
        thread->resume(locker);
    }
    clock_gettime(CLOCK_MONOTONIC, &end);
    stop = true;
    thread->waitForCompletion();
    double seconds = (end.tv_sec - begin.tv_sec) + (end.tv_nsec - begin.tv_nsec) / 1e9;
    printf("suspend-test: %s: %d of %d suspensions found every register; entries %d synchronous, %d deferred, %d kernel; %.1f us each\n",
        name, found, suspended, entries[Synchronous].load(), entries[Deferred].load(), entries[Kernel].load(),
        seconds * 1e6 / (suspended ? suspended : 1));
    check(suspended == SUSPENSIONS);
    check(found == suspended);
    for (int kind = 0; kind < Paths; kind++)
        totals[kind] += entries[kind];
    // The whole run in a pinned time: a minute for 10,000 suspensions.
    check(seconds < 60);
}

} // namespace

int main()
{
    port_start();
    WTF::initialize();
    for (int i = 0; i < REGISTERS; i++)
        magic[i] = 0x5a17c0de00000001ull + (static_cast<uintptr_t>(i) << 8);
    struct sigaction wtf { };
    sigaction(SIGUSR1, nullptr, &wtf);
    check(wtf.sa_flags & SA_SIGINFO);
    wtfHandler = wtf.sa_sigaction;
#if OS(TAAJ)
    copyItself();
#endif
    struct sigaction wrapped = wtf;
    wrapped.sa_sigaction = wrapper;
    check(!sigaction(SIGUSR1, &wrapped, nullptr));
#if OS(TAAJ)
    realPath("synchronous", Synchronous, unblockLoop);
    realPath("deferred", Deferred, mallocLoop);
#endif
    realPath("kernel", Kernel, plainLoop);
#if OS(TAAJ)
    // Each of libc's three ways taken at least PATH_MINIMUM times over
    // the runs, every one checked above. Which run takes which is the
    // scheduler's: a signal the kernel gives another thread is handed on
    // and runs deferred - most of the plain loop's, emulated on AArch64.
    printf("suspend-test: in all: %d synchronous, %d deferred, %d kernel\n", totals[Synchronous], totals[Deferred], totals[Kernel]);
    for (int kind = 0; kind < Paths; kind++)
        check(totals[kind] >= PATH_MINIMUM);
#endif
    return port_done();
}
