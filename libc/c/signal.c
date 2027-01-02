/* signal.c - signals: handlers, the mask, raise and kill, and the way
 * the kernel's signals come in (signals.rs has the system calls).
 *
 * The kernel delivers a signal only if this file told it the signal is
 * caught: then it starts a thread of the program at
 * __taaj_signal_entry (below) - wherever it was, at the end of a system
 * call or between two instructions - with the registers it had saved
 * on its stack. A signal not caught does what the kernel does by
 * default: nothing, for a few (SIGCHLD and its kin), or the end of the
 * program, which a shell then reports as ended by that signal.
 *
 * So what the kernel is told follows what the program asked:
 *   caught   signals with a handler - and signals blocked now, unless
 *            ignored: a blocked signal must wait (in `pending`) rather
 *            than end the program, so it comes here to be kept
 *   ignored  signals set to SIG_IGN
 * and it is told again whenever either changes (`tell_kernel`).
 *
 * Each thread has its own mask (sigprocmask and pthread_sigmask both
 * change the calling thread's, as on Linux; sigsuspend too), and its own
 * pending set, for signals sent to it (raise, pthread_kill) while it
 * blocks them. The process has one more pending set, for signals sent
 * to it while no thread could take them (sigmask-thread-1).
 *
 * The kernel keeps no mask: it gives a caught signal to whichever
 * thread of the process heads back to user mode first. A thread that
 * takes one it blocks hands it on, if another thread has it unblocked
 * or it was sent to another thread (`hand_off`): it refuses signals for
 * a moment (SIGNALS_REFUSE), sends it again, and waits until another
 * thread has taken it. A hand-off that cannot finish - the thread it
 * was meant for blocked it meanwhile, or ended - is not waited
 * through: the signal goes to the pending set it belongs in.
 *
 * Every set is changed with atomic operations, because a handler can
 * run in the middle of anything - including a change to them.
 *
 * Each signal comes with its info (sigqueue-1): who sent it and how, as
 * the kernel says, right above the context. It travels with the signal
 * through a hand-off and into a pending set (`kept_infos`), to the
 * SA_SIGINFO handler or sigtimedwait. The real-time signals every
 * thread blocks are left with the kernel (`tell_kernel`), which queues
 * each send; those this file keeps itself - deferred, pending for a
 * thread or for the process - are queued here too, each send its own
 * entry, taken in order (TheJat-WSL's review, mail 350). A signal sent
 * to one thread says which in its info, so every send stays that
 * thread's. */

#include <errno.h>
#include <limits.h>
#include <poll.h>
#include <setjmp.h>
#include <signal.h>
#include <stdatomic.h> /* TCC: __atomic_load_n, __atomic_store_n, __ATOMIC_SEQ_CST */
#include <stdint.h>
#include <stdlib.h>
#include <sys/auxv.h>
#include <sys/select.h>
#include <time.h>
#include <unistd.h>

int __taaj_signal_setup(uint64_t entry, uint64_t caught, uint64_t ignored, uint64_t on_stack);
int __taaj_signal_nocldstop(int on);
int __taaj_signal_self(int signal);
int __taaj_signal_child(int id, int signal);
/* spawn.rs (k45-tty-1): a group of this program's children - 0, ESRCH or EINVAL. */
int __taaj_signal_group(int group, int signal);
int __taaj_signals_must_wait(void);
void __taaj_signal_entry(void);
/* signals.rs and threads.rs: this thread's slot below; refusing the
 * process's signals or not; a futex wait of at most `ns`, and a wake. */
int __taaj_signal_slot(void);
void __taaj_signal_refuse(int refuse);
void __taaj_signal_wait(uint32_t *word, uint32_t seen, uint64_t ns);
void __taaj_signal_wake(uint32_t *word);

/* abi::signal::Info (sigqueue-1): who sent a signal and why, as the
 * kernel says - right above the context it delivers (CONTEXT_SIZE
 * bytes, abi::signal::CONTEXT_SIZE), or where SIGNAL_TAKE is asked to
 * write it. */
struct taaj_info {
    uint32_t signal;
    int32_t code;
    uint32_t pid;
    uint32_t uid;
    int64_t status;
    uint64_t value;
};
typedef char taaj_info_is_32_bytes[sizeof(struct taaj_info) == 32 ? 1 : -1];
#define CONTEXT_SIZE (36 * 8)
/* signals.rs and spawn.rs: a signal with an info, to this program or a
 * child (0 or an error number); the real-time signals every thread
 * blocks, held by the kernel; and sigtimedwait's take of one of those,
 * which may wait on a word first (its number, or 0). */
int __taaj_signal_queue_self(const struct taaj_info *info);
int __taaj_signal_queue_child(int id, const struct taaj_info *info);
void __taaj_signal_hold(uint64_t mask);
int __taaj_signal_take(uint64_t set, struct taaj_info *info, uint32_t *word, uint32_t seen, uint64_t ns);

/* The 64-bit words read and written atomically - signal sets, a kept
 * entry's word and target - aligned to their 8 bytes: i686 (K175) would
 * give a 64-bit integer 4 in a structure and behind a pointer, and an
 * atomic access to one clang cannot see aligned is a call to a library
 * function libc does not have. The members are of these types, so that
 * their addresses are too. Nothing changes on the 64-bit machines, where
 * they are so already. */
#if __SIZEOF_LONG__ == 4
typedef sigset_t aligned_set __attribute__((aligned(8)));
typedef uint64_t aligned_u64 __attribute__((aligned(8)));
typedef int64_t aligned_i64 __attribute__((aligned(8)));
#else
typedef sigset_t aligned_set;
typedef uint64_t aligned_u64;
typedef int64_t aligned_i64;
#endif

/* One thread's signals. Slot 0 is the main thread's; pthread_create
 * takes one for each thread it makes (as many as the kernel lets a
 * process have, abi::THREADS_MAX). */
struct thread_signals {
    uint32_t used;     /* 0 free, 1 a thread's, 2 being made */
    uint32_t refusing; /* in a hand-off: the kernel gives it none */
    aligned_set blocked;  /* its mask */
    aligned_set pending;  /* sent to it while it blocked them */
    /* Taken from the kernel while it was where no handler may run
     * (wake-lost-1: inside libc's descriptor table's lock), not yet
     * seen to: `__taaj_signal_run_waiting` does, as it leaves. */
    aligned_set deferred;
    /* Handed off and not taken (`hand_off` gave up): when this thread
     * takes one back from the kernel, it goes to the pending set it
     * belongs in (its info says which: `info_from`) - if it is that
     * one, which `retake_seen` (taken[signal] when it gave up) tells. */
    aligned_set retake;
    uint32_t retake_seen[NSIG];
    uint32_t handled; /* handlers run on it: sigsuspend's count */
    /* Of those, the handlers installed without SA_RESTART (eintr-1): a
     * call that waits and may restart (read, write, waitpid, accept,
     * recv, sem_wait, a lock) ends with EINTR if this moved while it
     * waited - libc/src/interrupt.rs. */
    uint32_t restartless;
    /* Made new each time the slot is given to a thread: a signal sent
     * to the thread that had it before (`target_of`) is not this one's. */
    uint32_t generation;
    /* Sent to it through the kernel and not yet taken, by signal
     * (`send_to`, `arrived`): what raise waits on. A count, not a bit
     * (TheJat-WSL's review, finding 3): two of one real-time signal may
     * be on their way. */
    uint32_t in_flight[NSIG];
};

#define SLOTS 64
static struct thread_signals slots[SLOTS] = {[0] = {.used = 1}};

static struct sigaction actions[NSIG];
/* Sent to the process while no thread could take them. */
static aligned_set pending;
/* Each signal's count of times a thread took it from the kernel: what a
 * thread handing one on waits on. */
static uint32_t taken[NSIG];
/* How many threads wait on `taken` now (a hand-off, a send to itself
 * that another thread took): only then does a take wake them. */
static uint32_t taken_waiters;
/* How many such waits have begun, ever: taken_waiters' rises, counted
 * and never taken back (sigqueue-check-1). A wait lasts at most
 * HAND_OFF_TRIES * HAND_OFF_NS (200 ms); a thread that looks at
 * taken_waiters now and then can miss one whole under load, where it
 * cannot miss this count passing a value it read before. */
static uint32_t waits_begun;
/* Signals the program is ending by (`die`): never caught again. */
static aligned_set dying;
/* Every change to what the kernel must be told (`tell_kernel`). */
static uint32_t changes;
/* Moved each time a signal is kept pending, for a thread's or the
 * process's set (`keep_for_thread`, `keep_for_process`): what sigwait
 * and its kin wait on (sigwait-1). */
static uint32_t kept;

/* How long a hand-off waits for another thread to take the signal: at
 * most HAND_OFF_TRIES waits of HAND_OFF_NS each. A thread running its
 * code takes it at its next tick (10 ms); one waiting, at once. */
#define HAND_OFF_TRIES 200
#define HAND_OFF_NS 1000000

/* SIGKILL and SIGSTOP are never blocked. (Sets are built from a
 * sigset_t 1, not 1UL: a long is 32 bits on i686, K175, a set 64.) */
#define UNBLOCKABLE (((sigset_t)1 << SIGKILL) | ((sigset_t)1 << SIGSTOP))
/* SIGRTMIN to SIGRTMAX (sigqueue-1). */
#define REALTIME (~(((sigset_t)1 << SIGRTMIN) - 1))

/* The signals kept pending here, with their infos (sigqueue-1): entries
 * for the signals in one of the sets - a thread's `pending` (its slot's
 * number), its `deferred` (SLOTS + its number), or the process's
 * `pending` (WHERE_PROCESS). Every change is atomic: a handler may run
 * in the middle of one. An entry is free (0), being written (1), kept
 * (2) or being taken (3); `seq` is the order it was kept in.
 *
 * A standard signal is its bit in the set, and one entry for its info:
 * put in before the bit is set and taken out after the bit is cleared,
 * the oldest first, so the one who clears a bit finds the info of the
 * send that set it. A second send while the bit is set merges into it,
 * as POSIX has it: its entry is let go.
 *
 * A real-time signal is its entries, each send its own, taken the
 * oldest first: a queue (TheJat-WSL's review of sigqueue-1, mail 350,
 * findings 1 and 2 - one bit for each kept only the first of them).
 * Taking one is claiming its entry, one step (finding 7). Its bit in
 * the set means only one kept with no entry free: libc's guess for its
 * info, and later ones merge into it, taken after every entry.
 *
 * Each entry also says where the signal was sent (`to`): the thread -
 * its slot and generation (`target_of`) - or TO_PROCESS. In a thread's
 * pending set it is that thread, as it was when the signal was kept: a
 * keep that raced the thread's end and its slot's reuse is told apart
 * from the new thread's own and dropped as it is taken (`take_from`; the
 * second review, finding 3 - it ran on the new thread). In a deferred
 * set it says how the signal is routed later. A standard signal merges
 * only into an entry sent to the same place: a process's send kept
 * beside a pthread_kill's deferred one stays the process's (the second
 * review, finding 2 - it merged into the thread's, and went with it).
 *
 * With every entry in use, a standard signal is kept with no info -
 * libc's guess (`info_for`) stands in - and so is a real-time one the
 * kernel gave; one raise or pthread_kill would keep is refused, EAGAIN.
 * Those two may use only REFUSABLE_INFOS of the entries (below). The
 * real-time signals every thread blocks are not here at all: the
 * kernel holds them, each send with its own info (`tell_kernel`). */
#define KEPT_INFOS 128
/* abi::signal::QUEUE_MAX: how many real-time sends the kernel holds for
 * the process at most. */
#define KERNEL_QUEUE_MAX 64
/* What raise and pthread_kill may keep (`put_info`'s `refuse`): never
 * the last KERNEL_QUEUE_MAX entries (the second review, finding 5 - a
 * program raising blocked real-time signals used all 128, and every
 * send the kernel had already taken from its queue then merged into
 * one bit). Those senders can be told EAGAIN; a signal the kernel has
 * delivered cannot be refused any more. The kernel delivers what it
 * queued, at most KERNEL_QUEUE_MAX at once of sigqueue's and
 * pthread_kill's; so the reserve holds a whole queue's worth handed to
 * libc at once - a thread deferring every send the kernel held, or
 * taking them to keep for a thread that blocks them - whatever raise
 * kept before. (kill's may be queued past that, up to twice as many -
 * mail 356, finding 2 - and those past the reserve fall back to the
 * bit too.) More than that is kept only if
 * libc keeps signals longer than the kernel would have (a thread that
 * stays deferring while the queue fills again); those fall back to the
 * bit, as before. */
#define REFUSABLE_INFOS (KEPT_INFOS - KERNEL_QUEUE_MAX)
typedef char refusable_leaves_a_queue[REFUSABLE_INFOS > 0 && REFUSABLE_INFOS >= KERNEL_QUEUE_MAX ? 1 : -1];
#define WHERE_PROCESS (2 * SLOTS)
#define WHERE_DEFERRED(slot) (SLOTS + (slot))
/* Where a signal was sent: a thread (`target_of`), or the process. */
#define TO_PROCESS (-1)
/* An entry's `word`: its state in the low byte - free (0), being
 * written (1), kept (2), claimed (3) - and its `seq` in the high 32
 * bits. One word, so that a compare-and-swap from kept to claimed
 * names the entry exactly: it succeeds only on the very send that was
 * looked at (a `seq` is never given twice, and a send kept again keeps
 * its own, in the same set). Nothing claims an entry only to look at
 * it and put it back (TheJat-WSL's mail 356, finding 5: with the seq
 * apart, a claim of an entry used again meanwhile was undone, and a
 * release or forget meeting that moment skipped the entry). */
#define ENTRY_FREE 0
#define ENTRY_WRITING 1
#define ENTRY_KEPT 2
#define ENTRY_CLAIMED 3
#define ENTRY_STATE(word) ((uint32_t)((word) & 0xff))
#define ENTRY_SEQ(word) ((uint32_t)((word) >> 32))
#define ENTRY_WORD(seq, state) (((uint64_t)(seq) << 32) | (state))
struct kept_info {
    aligned_u64 word;
    int where;
    int signal;
    aligned_i64 to;
    siginfo_t info;
};
static struct kept_info kept_infos[KEPT_INFOS];
/* The next entry's `seq`; how many entries are not free, and being
 * looked for (`put_info` counts one before it looks; `free_entry` after
 * it is free) - so that a look for kept real-time signals costs nothing
 * while there are none, and raise's part of the pool is exact. */
static uint32_t kept_seq;
static uint32_t kept_count;
/* Kept pending, for a thread that would take them now, after a send to
 * it the kernel refused (a full queue): slots with one in their
 * `pending`, and signals with one in the process's. `retry_stranded`
 * sends them on once there may be room (finding 4). */
static aligned_set stranded_slots; /* a bit for each slot */
static aligned_set stranded_signals;

static int valid(int signal)
{
    return signal > 0 && signal < NSIG;
}

static int is_realtime(int signal)
{
    return signal >= SIGRTMIN && signal <= SIGRTMAX;
}

static sigset_t bit(int signal)
{
    return (sigset_t)1 << signal;
}

/* What a signal does when nothing was said: most end the program;
 * these few are ignored, and SIGSTOP and its kin stop it (K45, job
 * control) until a SIGCONT. The kernel has the same lists
 * (abi::signal::IGNORED_BY_DEFAULT and STOPPED_BY_DEFAULT). SIGCONT
 * continues a stopped program whatever is said of it - the kernel's
 * doing - and is otherwise ignored. */
static int ignored_by_default(int signal)
{
    return signal == SIGCHLD || signal == SIGURG || signal == SIGWINCH || signal == SIGCONT;
}

static int stopped_by_default(int signal)
{
    return signal == SIGSTOP || signal == SIGTSTP || signal == SIGTTIN || signal == SIGTTOU;
}

/* Signals that mean a fault: the instruction that raised one will raise
 * it again if the handler returns to it. */
static int is_fault(int signal)
{
    return signal == SIGSEGV || signal == SIGBUS || signal == SIGILL || signal == SIGFPE;
}

static sigset_t load(aligned_set *set)
{
    return __atomic_load_n(set, __ATOMIC_SEQ_CST);
}

#if defined(__x86_64__) || defined(__i386__)
/* The bytes __taaj_signal_entry saves the vector registers in: xsave's
 * block for the parts the kernel turned on (CPUID leaf 13's EBX), when
 * it saves them with xsave (leaf 1's ECX bit 27, OSXSAVE) - which, with
 * AVX, has the upper halves of the YMM registers that fxsave leaves
 * out: a handler using AVX would otherwise change them under the code
 * it interrupted. 0: fxsave's 512 bytes, all a CPU without XSAVE has.
 * A multiple of 64, as xsave's alignment. Found once, before the first
 * signal can come. CPUID is written as its bytes: TCC compiles this
 * file too. */
uint64_t __taaj_signal_xsave;

static void find_xsave(void)
{
    static int found;
    if (found)
        return;
    found = 1;
    unsigned a, b, c, d;
    __asm__ volatile(".byte 0x0f, 0xa2" /* cpuid */ : "=a"(a), "=b"(b), "=c"(c), "=d"(d) : "a"(1), "c"(0));
    if (!(c & (1u << 27)))
        return;
    __asm__ volatile(".byte 0x0f, 0xa2" /* cpuid */ : "=a"(a), "=b"(b), "=c"(c), "=d"(d) : "a"(13), "c"(0));
    if (b >= 576)
        __taaj_signal_xsave = ((uint64_t)b + 63) & ~(uint64_t)63;
}
#endif

/* The running thread's slot. */
static struct thread_signals *me(void)
{
    int slot = __taaj_signal_slot();
    return &slots[slot >= 0 && slot < SLOTS ? slot : 0];
}

static uint32_t load32(uint32_t *word)
{
    return __atomic_load_n(word, __ATOMIC_SEQ_CST);
}

/* A pthread_kill's or raise's signal says the thread it was sent to, in
 * the kernel's info: this mark and `target_of` in `status` (SI_TKILL
 * has no status of its own, and the kernel gives a program's info to
 * itself back as it was). So each one the kernel delivers says its own
 * thread, and two of one real-time signal both stay that thread's
 * (TheJat-WSL's review, finding 3: a bit for each thread said only
 * that one was on its way). */
#define TARGET_MARK (1LL << 62)

/* The thread in `slot` now, as a send to it says it. */
static int64_t target_of(int slot)
{
    return ((int64_t)load32(&slots[slot].generation) << 16) | slot;
}

static int target_slot(int64_t to)
{
    return (int)(to & 0xffff);
}

/* Whether `to` names a thread's slot (it may have ended): never
 * TO_PROCESS, whose slot bits are 0xffff (mail 356, finding 1). Every
 * index into `slots` by a send's `to` is behind this or `target_alive`. */
static int target_valid(int64_t to)
{
    return to >= 0 && target_slot(to) < SLOTS;
}

/* Whether the thread a send went to is still the one in its slot (and
 * the slot one: a program can send itself any info). */
static int target_alive(int64_t to)
{
    if (!target_valid(to))
        return 0;
    struct thread_signals *slot = &slots[target_slot(to)];
    return load32(&slot->used) == 1 && load32(&slot->generation) == (uint32_t)(to >> 16);
}

/* `__taaj_signal_target(slot)`: the thread in `slot` now, as a send to
 * it names it - its slot and generation. pthread_create keeps it in the
 * thread's record, so pthread_kill names the thread, not its slot,
 * which a thread made after its end may have (the second review,
 * finding 10). */
int64_t __taaj_signal_target(int slot)
{
    return slot >= 0 && slot < SLOTS ? target_of(slot) : -1;
}

/* An entry's set, signal and thread: atomic loads, as `put_info` stores
 * them - a look at an entry that is not this thread's (state 2, kept)
 * may meet its writer (the second review, finding 11). Relaxed: the
 * state's load or compare-and-swap orders them. */
static int entry_where(struct kept_info *entry)
{
    return __atomic_load_n(&entry->where, __ATOMIC_RELAXED);
}

static int entry_signal(struct kept_info *entry)
{
    return __atomic_load_n(&entry->signal, __ATOMIC_RELAXED);
}

static int64_t entry_to(struct kept_info *entry)
{
    return __atomic_load_n(&entry->to, __ATOMIC_RELAXED);
}

/* Whether a kept entry is one in the set `where` and `signal`'s. */
static int entry_is(struct kept_info *entry, int where, int signal)
{
    return entry_where(entry) == where && entry_signal(entry) == signal;
}

/* `info` kept for `signal` in the set `where`, sent to `to`: the entry,
 * and its place in the order in *order; -1 if there is no info or no
 * entry free. `seq` its place (one taken out and kept again keeps its
 * own), or -1 for a new one: after every other. With `refuse` (raise,
 * pthread_kill) only while fewer than REFUSABLE_INFOS are in use.
 *
 * A place is counted in `kept_count` before the look, so the limit is
 * exact however many threads put at once; and as at most KEPT_INFOS are
 * counted, each holding at most one entry, one is free whenever this
 * looks - a pass may still miss it if it was freed behind the pass, so
 * there are a few. */
static int put_info(int where, int signal, const siginfo_t *info, int64_t to, int64_t seq, int refuse,
                    uint32_t *order)
{
    if (info == 0)
        return -1;
    uint32_t used = __atomic_fetch_add(&kept_count, 1, __ATOMIC_SEQ_CST);
    if (used >= (uint32_t)(refuse ? REFUSABLE_INFOS : KEPT_INFOS)) {
        __atomic_fetch_sub(&kept_count, 1, __ATOMIC_SEQ_CST);
        return -1;
    }
    for (int pass = 0; pass < 4; pass++) {
        for (int i = 0; i < KEPT_INFOS; i++) {
            uint64_t free = ENTRY_FREE;
            if (!__atomic_compare_exchange_n(&kept_infos[i].word, &free, ENTRY_WRITING, 0, __ATOMIC_SEQ_CST,
                                             __ATOMIC_SEQ_CST))
                continue;
            struct kept_info *entry = &kept_infos[i];
            __atomic_store_n(&entry->where, where, __ATOMIC_RELAXED);
            __atomic_store_n(&entry->signal, signal, __ATOMIC_RELAXED);
            __atomic_store_n(&entry->to, to, __ATOMIC_RELAXED);
            /* Read only by a thread that has claimed the entry (claimed,
             * after this one's store of kept): a plain copy. */
            entry->info = *info;
            *order = seq >= 0 ? (uint32_t)seq : __atomic_fetch_add(&kept_seq, 1, __ATOMIC_SEQ_CST);
            __atomic_store_n(&entry->word, ENTRY_WORD(*order, ENTRY_KEPT), __ATOMIC_SEQ_CST);
            return i;
        }
    }
    __atomic_fetch_sub(&kept_count, 1, __ATOMIC_SEQ_CST);
    return -1;
}

static uint64_t load64(aligned_u64 *word)
{
    return __atomic_load_n(word, __ATOMIC_SEQ_CST);
}

/* Claims the entry whose word was `seen` (kept): 1 if it was still that
 * very send - then it is this thread's alone - or 0 if it has been
 * claimed, or freed and used again, since. The set, signal and thread
 * read after `seen` (and before this) are that send's if this succeeds:
 * the word did not change between. */
static int claim(struct kept_info *entry, uint64_t seen)
{
    return __atomic_compare_exchange_n(&entry->word, &seen, ENTRY_WORD(ENTRY_SEQ(seen), ENTRY_CLAIMED), 0,
                                       __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST);
}

/* A claimed entry made free; counted out after, so that `kept_count` is
 * never below the entries in use. */
static void free_entry(struct kept_info *entry)
{
    __atomic_store_n(&entry->word, ENTRY_FREE, __ATOMIC_SEQ_CST);
    __atomic_fetch_sub(&kept_count, 1, __ATOMIC_SEQ_CST);
}

/* The entry `put_info` gave (`entry`, at `order`), let go again: a
 * standard signal that merged into one already kept. 1 if it was, 0 if
 * a thread taking the signal claimed it meanwhile (it is then that
 * thread's to free). Named by its `seq` in the claim, never by its
 * number alone: freed and given to another send, it is not that send's
 * (the second review, finding 1 - a stranger's was freed, and lost). */
static int release_info(int entry, uint32_t order)
{
    if (entry < 0)
        return 0;
    struct kept_info *kept_one = &kept_infos[entry];
    if (!claim(kept_one, ENTRY_WORD(order, ENTRY_KEPT)))
        return 0;
    free_entry(kept_one);
    return 1;
}

/* Lets go the newest entry kept for `signal` in the set `where`, sent to
 * `to`: a merged send whose own entry a taker claimed first (mail 356,
 * finding 4). Its own was then the older, taken for the bit; the one
 * left was the send that set the bit, and with no bit of its own it was
 * taken for the next send's - every info after one behind, for good. */
static void release_newest(int where, int signal, int64_t to)
{
    for (;;) {
        int newest = -1;
        uint64_t newest_word = 0;
        for (int i = 0; i < KEPT_INFOS; i++) {
            struct kept_info *entry = &kept_infos[i];
            uint64_t word = load64(&entry->word);
            if (ENTRY_STATE(word) != ENTRY_KEPT || !entry_is(entry, where, signal) || entry_to(entry) != to)
                continue;
            if (newest < 0 || (int32_t)(ENTRY_SEQ(word) - ENTRY_SEQ(newest_word)) > 0) {
                newest = i;
                newest_word = word;
            }
        }
        if (newest < 0)
            return;
        if (claim(&kept_infos[newest], newest_word)) {
            free_entry(&kept_infos[newest]);
            return;
        }
        /* Taken meanwhile: look again. */
    }
}

/* Claims the oldest entry kept for `signal` in the set `where`: it is
 * then this thread's alone (claimed). Its number, or -1 if none is. */
static int claim_oldest(int where, int signal)
{
    for (;;) {
        int oldest = -1;
        uint64_t oldest_word = 0;
        for (int i = 0; i < KEPT_INFOS; i++) {
            struct kept_info *entry = &kept_infos[i];
            uint64_t word = load64(&entry->word);
            if (ENTRY_STATE(word) != ENTRY_KEPT || !entry_is(entry, where, signal))
                continue;
            if (oldest < 0 || (int32_t)(ENTRY_SEQ(word) - ENTRY_SEQ(oldest_word)) < 0) {
                oldest = i;
                oldest_word = word;
            }
        }
        if (oldest < 0)
            return -1;
        if (claim(&kept_infos[oldest], oldest_word))
            return oldest;
        /* Taken, or freed and used again, meanwhile: look again. */
    }
}

/* Every info kept in the set `where`: freed (a thread ended, or its slot
 * is made new). An entry whose claim fails was taken meanwhile; one put
 * there again meanwhile is looked at again. */
static void forget_infos(int where)
{
    for (int i = 0; i < KEPT_INFOS; i++) {
        struct kept_info *entry = &kept_infos[i];
        for (;;) {
            uint64_t word = load64(&entry->word);
            if (ENTRY_STATE(word) != ENTRY_KEPT || entry_where(entry) != where)
                break;
            if (claim(entry, word)) {
                free_entry(entry);
                break;
            }
        }
    }
}

/* Whether an entry kept in a thread's pending set is for the thread in
 * that slot now, not one before it (finding 3). Every other set's are. */
static int entry_current(struct kept_info *entry, int where)
{
    return where >= SLOTS || entry_to(entry) == target_of(where);
}

/* The real-time signals with an entry kept in the set `where`. */
static sigset_t realtime_kept(int where)
{
    sigset_t found = 0;
    if (load32(&kept_count) == 0)
        return 0;
    for (int i = 0; i < KEPT_INFOS; i++) {
        struct kept_info *entry = &kept_infos[i];
        if (ENTRY_STATE(load64(&entry->word)) != ENTRY_KEPT)
            continue;
        int signal = entry_signal(entry);
        if (entry_where(entry) == where && is_realtime(signal) && entry_current(entry, where))
            found |= bit(signal);
    }
    return found;
}

/* How many entries are kept for `signal` in the set `where`. */
static int count_kept(int where, int signal)
{
    int found = 0;
    for (int i = 0; i < KEPT_INFOS; i++)
        if (ENTRY_STATE(load64(&kept_infos[i].word)) == ENTRY_KEPT && entry_is(&kept_infos[i], where, signal))
            found++;
    return found;
}

/* Whether an entry other than `except` is kept for `signal` in the set
 * `where`, sent to `to`: one a second send of a standard signal there
 * merges into. */
static int kept_for(int where, int signal, int64_t to, int except)
{
    for (int i = 0; i < KEPT_INFOS; i++) {
        struct kept_info *entry = &kept_infos[i];
        if (i != except && ENTRY_STATE(load64(&entry->word)) == ENTRY_KEPT && entry_is(entry, where, signal) &&
            entry_to(entry) == to)
            return 1;
    }
    return 0;
}

/* Every signal kept in `set` (the set `where`): its bits, and the
 * real-time signals' entries. */
static sigset_t kept_in_set(aligned_set *set, int where)
{
    return load(set) | realtime_kept(where);
}

/* `signal` kept pending in `set` (the set `where`) with `info`, sent to
 * `to`, in its place `seq` (-1: a new one, last). A standard signal:
 * the info first, then the bit; already pending there, sent to the same
 * place, it is one signal still, with the first one's info. Sent to
 * another place - a deferred process send beside a pthread_kill's
 * (finding 2), a thread's own beside one kept for the thread its slot
 * had (finding 3) - its entry is kept beside it, and taken as its own.
 * A real-time one: an entry of its own - or, with none free, the bit
 * (libc's guess) unless `refuse`. 1 kept with its info, 0 without, -1
 * refused. */
static int keep_in(aligned_set *set, int where, int signal, const siginfo_t *info, int64_t to, int64_t seq, int refuse)
{
    uint32_t order = 0;
    int entry = put_info(where, signal, info, to, seq, refuse, &order);
    if (is_realtime(signal)) {
        if (entry >= 0)
            return 1;
        if (refuse)
            return -1;
        __atomic_fetch_or(set, bit(signal), __ATOMIC_SEQ_CST);
        return 0;
    }
    if (__atomic_fetch_or(set, bit(signal), __ATOMIC_SEQ_CST) & bit(signal)) {
        /* The process's set holds only sends to the process: always the
         * same place. */
        if (entry >= 0 && where != WHERE_PROCESS && !kept_for(where, signal, to, entry))
            return 1;
        /* Merged: one entry of this place let go - its own, or, if a
         * taker claimed that first, the newest (mail 356, finding 4).
         * Why one is always there: for each place, the entries kept
         * are the bit, plus the sends between their put and this
         * fetch_or (this one among them), plus the takers between their
         * bit's clear and their claim. A put adds one entry and one
         * such send; a send that sets the bit trades itself for the
         * bit; one that merges lets one entry go with itself; a taker
         * trades the bit for itself, then itself for its claim. So
         * here, with this send still counted, one is kept, and once no
         * send or take is under way the entries are the bit: 0 or 1.
         * Letting its own go only, when a taker had claimed it, left
         * one entry with no bit, which the next send's take found -
         * the info one send behind from then on (SIGCHLD's si_pid the
         * child before). (An entry with none free - libc's guess - is
         * neither counted nor let go.) */
        if (entry >= 0 && !release_info(entry, order))
            release_newest(where, signal, to);
        return 1;
    }
    return entry >= 0;
}

/* A signal taken out of a pending set: its info, where it was sent, and
 * its place in the order (-1: none, it had no entry). */
struct taken_one {
    siginfo_t info;
    int64_t to;
    int64_t seq;
};

static void info_for(int signal, siginfo_t *info);

/* A claimed entry's signal into *one, and the entry freed. */
static void take_entry(int entry, struct taken_one *one)
{
    struct kept_info *kept_one = &kept_infos[entry];
    one->info = kept_one->info;
    one->to = entry_to(kept_one);
    one->seq = ENTRY_SEQ(load64(&kept_one->word));
    free_entry(kept_one);
}

/* `signal` taken out of `set` (the set `where`), into *one: 1, or 0 if
 * it was not there. A real-time one is its oldest entry - claimed, so
 * no other thread takes it too - or else the bit. A standard one: the
 * bit first, then the oldest info (the one that set it). In a thread's
 * pending set an entry kept for the thread its slot had before is
 * dropped (finding 3): the next is taken; a standard signal's bit with
 * only such entries was theirs, and is gone with them. */
static int take_from(aligned_set *set, int where, int signal, struct taken_one *one)
{
    int had_bit = 0, dropped = 0;
    if (!is_realtime(signal)) {
        if (!(__atomic_fetch_and(set, ~bit(signal), __ATOMIC_SEQ_CST) & bit(signal)))
            return 0;
        had_bit = 1;
    }
    for (;;) {
        int entry = claim_oldest(where, signal);
        if (entry < 0)
            break;
        if (!entry_current(&kept_infos[entry], where)) {
            free_entry(&kept_infos[entry]);
            dropped = 1;
            continue;
        }
        take_entry(entry, one);
        return 1;
    }
    if (is_realtime(signal))
        had_bit = (__atomic_fetch_and(set, ~bit(signal), __ATOMIC_SEQ_CST) & bit(signal)) != 0;
    if (!had_bit || (dropped && !is_realtime(signal)))
        return 0;
    info_for(signal, &one->info);
    /* The bit alone: kept with no entry free. In a thread's pending set
     * it was sent to the thread there now - a raise or pthread_kill
     * (SI_TKILL), or one the kernel delivered marked for it - and it
     * stays that thread's: `send_on` sends it on to it. It said
     * TO_PROCESS, and `send_to` then counted it in slot 0xffff's
     * in_flight, far past `slots` (TheJat-WSL's mail 356, finding 1).
     * Anywhere else it says the process: a deferred one's thread is not
     * known with no entry (What is still missing). */
    if (where < SLOTS) {
        one->info.si_code = SI_TKILL;
        one->info.si_pid = getpid();
        one->to = target_of(where);
    } else {
        one->to = TO_PROCESS;
    }
    one->seq = -1;
    return 1;
}

/* A signal's info as the kernel gave it; where it was sent (a thread,
 * or TO_PROCESS). */
static int64_t info_from(const struct taaj_info *from, siginfo_t *info)
{
    siginfo_t none = {0};
    *info = none;
    info->si_signo = (int)from->signal;
    info->si_code = from->code;
    info->si_pid = (pid_t)from->pid;
    info->si_uid = (uid_t)from->uid;
    info->si_status = (int)from->status;
    info->si_value.sival_ptr = (void *)(uintptr_t)from->value;
    if (from->code == SI_TKILL && (from->status & TARGET_MARK)) {
        info->si_status = 0;
        return from->status & ~TARGET_MARK;
    }
    return TO_PROCESS;
}

/* The kernel's info from `info`: to send the signal on with it, to `to`. */
static void info_to(int signal, const siginfo_t *info, int64_t to, struct taaj_info *out)
{
    out->signal = (uint32_t)signal;
    out->code = info->si_code;
    out->pid = (uint32_t)info->si_pid;
    out->uid = (uint32_t)info->si_uid;
    out->status = to >= 0 ? TARGET_MARK | to : info->si_status;
    out->value = (uint64_t)(uintptr_t)info->si_value.sival_ptr;
}

/* The info of a signal this program sends itself with `code`. */
static void own_info(int signal, int code, siginfo_t *info)
{
    siginfo_t none = {0};
    *info = none;
    info->si_signo = signal;
    info->si_code = code;
    info->si_pid = getpid();
    info->si_uid = getuid();
}

/* Whether the thread in `slot` would take `signal` now: it is a thread,
 * not in a hand-off, and does not block it. */
static int takes(struct thread_signals *slot, int signal)
{
    return load32(&slot->used) == 1 && !load32(&slot->refusing) && !(load(&slot->blocked) & bit(signal));
}

/* Whether a thread other than `self` would take `signal` now. */
static int another_takes(struct thread_signals *self, int signal)
{
    for (int i = 0; i < SLOTS; i++)
        if (&slots[i] != self && takes(&slots[i], signal))
            return 1;
    return 0;
}

/* Tells the kernel which signals to deliver here and which to drop. A
 * signal with no handler is caught only while every thread blocks it:
 * then it must wait, here; while any thread does not, the kernel does
 * what it does by default - to the whole process, as POSIX has it.
 * Told again until no change came while it was told (another thread's,
 * or a handler's on this one), so the kernel is left with the last. */
static void tell_kernel(void)
{
#if defined(__x86_64__) || defined(__i386__)
    find_xsave();
#endif
    __atomic_fetch_add(&changes, 1, __ATOMIC_SEQ_CST);
    uint32_t seen;
    do {
        seen = load32(&changes);
        sigset_t every = ~(sigset_t)0;
        for (int i = 0; i < SLOTS; i++)
            if (load32(&slots[i].used) == 1)
                every &= load(&slots[i].blocked);
        every &= ~load(&dying);
        sigset_t caught = 0, ignored = 0, on_stack = 0;
        for (int signal = 1; signal < NSIG; signal++) {
            sighandler_t handler = actions[signal].sa_handler;
            if (handler == SIG_IGN)
                ignored |= bit(signal);
            else if (handler != SIG_DFL || (every & bit(signal)))
                caught |= bit(signal);
            /* On the thread's signal stack (sigaltstack), if it has one. */
            if (actions[signal].sa_flags & SA_ONSTACK)
                on_stack |= bit(signal);
        }
        /* The real-time signals every thread blocks wait in the kernel,
         * each send its own with its info (sigqueue-1): kept here, in a
         * bit, they would merge. Let go, the kernel delivers them, one
         * at a time, as a call returns. Said before the setup: a
         * program an exec started has them held by the kernel until its
         * setup (J57), and this keeps them held past it. */
        __taaj_signal_hold(every & REALTIME);
        __taaj_signal_setup((uint64_t)(uintptr_t)__taaj_signal_entry, caught, ignored, on_stack);
    } while (load32(&changes) != seen);
}

/* What a signal does to this program now, as write (descriptors.rs)
 * asks of SIGPIPE: 0 its default (the kernel's: the program ends), 1
 * ignored (SIG_IGN), 2 caught or blocked by the calling thread - then it
 * must be raised, to run or to wait (k264-1). */
int __taaj_signal_disposition(int signal)
{
    if (signal <= 0 || signal >= NSIG)
        return 0;
    sighandler_t handler = actions[signal].sa_handler;
    if (handler == SIG_IGN)
        return 1;
    if (handler != SIG_DFL || (load(&me()->blocked) & bit(signal)))
        return 2;
    return 0;
}

/* The running thread's mask now: what an exec gives the program after
 * (J57, spawn.rs) - the mask of the thread that called it. */
uint64_t __taaj_signal_blocked(void)
{
    return load(&me()->blocked);
}

/* The signals kept here, pending (blocked when they came): an exec hands
 * them to the kernel, which keeps them pending for the program after -
 * the process's and the calling thread's, as Linux keeps them. */
uint64_t __taaj_signal_kept(void)
{
    struct thread_signals *self = me();
    int slot = (int)(self - slots);
    return kept_in_set(&pending, WHERE_PROCESS) | kept_in_set(&self->pending, slot) |
           kept_in_set(&self->deferred, WHERE_DEFERRED(slot));
}

/* How many threads wait now for another to take a signal: in a hand-off
 * (`hand_off`), or a send to itself another thread took. Only clib's
 * check of mail 356's finding 1 asks: it waits for a hand-off to begin,
 * where it slept a fixed time (TheJat-WSL's review, mail 360). */
int __taaj_signal_handing_off(void)
{
    return (int)load32(&taken_waiters);
}

/* How many hand-offs (and waits for a send to itself) have begun since
 * the program started: only clib's check asks, read before what starts
 * one and waited for to pass (sigqueue-check-1). boot64-test's load
 * kept the refusing thread asleep past a whole 200 ms hand-off, and
 * its look at __taaj_signal_handing_off never saw it (TheJat-WSL's
 * boot of full-m4b, mail 367). */
unsigned __taaj_signal_waits_begun(void)
{
    return load32(&waits_begun);
}

/* A program started by an exec (J57, abi::startup::EXEC) learns the mask
 * and the ignored signals of the program before, as Unix's exec leaves
 * them - caught ones are back to their default, which the kernel did
 * already. The kernel has held the masked signals pending since the
 * swap; telling it where signals go ends that hold, and from then this
 * file keeps them (a blocked signal is caught, and waits in `pending`).
 * Called by _start (lib.rs) before the program's code runs, on the main
 * thread. */
void __taaj_signal_inherit(uint64_t mask, uint64_t ignored)
{
    for (int signal = 1; signal < NSIG; signal++)
        if (ignored & bit(signal))
            actions[signal].sa_handler = SIG_IGN;
    mask &= ~UNBLOCKABLE;
    __atomic_store_n(&slots[0].blocked, mask, __ATOMIC_SEQ_CST);
    if (mask || ignored)
        tell_kernel();
}

/* How many threads the process has now - the slots in use, the first
 * thread's from the start - and the most it has had at once
 * (taaj_threads_peak, pthread.h; webkit-1's jsc thread check). */
static uint32_t threads_now = 1, threads_most = 1;

static void thread_counted(void)
{
    uint32_t now = __atomic_fetch_add(&threads_now, 1, __ATOMIC_SEQ_CST) + 1;
    uint32_t most = load32(&threads_most);
    while (now > most && !__atomic_compare_exchange_n(&threads_most, &most, now, 0, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST))
        ;
}

unsigned taaj_threads_peak(void)
{
    return load32(&threads_most);
}

/* pthread_create, before the thread starts: a slot for it, with the
 * creating thread's mask (POSIX). -1 if every slot is taken.
 *
 * `hold` non-null: the thread starts at threads.rs's gate, waiting for
 * its creator to give it its scheduling policy (threads-sched-1). It
 * then starts with every signal blocked, and the creator's mask, read
 * now - at pthread_create, as POSIX has it - goes in *hold, which the
 * thread takes as its own once let go (`__taaj_signal_thread_go`).
 * With the creator's mask from the start, a signal sent to the process
 * could run a handler of the program's on the thread while it waits,
 * before its policy is set, or on a thread whose creation then fails
 * and which never was the program's (TheJat-WSL's review, mail 302;
 * threads-sched-2). Blocked, such a signal is handed to another thread
 * or kept pending for the process, as for any thread blocking it. */
int __taaj_signal_thread_new(sigset_t *hold)
{
    sigset_t mask = load(&me()->blocked);
    if (hold) {
        *hold = mask;
        mask = ~UNBLOCKABLE;
    }
    /* From 0: the main thread's slot is free once it has ended
     * (pthread_exit), as any other (TheJat-WSL's review, finding 5). */
    for (int i = 0; i < SLOTS; i++) {
        uint32_t free = 0;
        if (!__atomic_compare_exchange_n(&slots[i].used, &free, 2, 0, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST))
            continue;
        struct thread_signals *slot = &slots[i];
        __atomic_store_n(&slot->refusing, 0, __ATOMIC_SEQ_CST);
        __atomic_store_n(&slot->blocked, mask, __ATOMIC_SEQ_CST);
        __atomic_store_n(&slot->pending, 0, __ATOMIC_SEQ_CST);
        __atomic_store_n(&slot->deferred, 0, __ATOMIC_SEQ_CST);
        __atomic_store_n(&slot->retake, 0, __ATOMIC_SEQ_CST);
        __atomic_store_n(&slot->handled, 0, __ATOMIC_SEQ_CST);
        __atomic_store_n(&slot->restartless, 0, __ATOMIC_SEQ_CST);
        for (int signal = 0; signal < NSIG; signal++)
            __atomic_store_n(&slot->in_flight[signal], 0, __ATOMIC_SEQ_CST);
        /* A send to the thread this slot had is not this one's. */
        __atomic_fetch_add(&slot->generation, 1, __ATOMIC_SEQ_CST);
        /* What was kept for the thread this slot had went with it (its
         * end freed it; this is what came after). */
        forget_infos(i);
        forget_infos(WHERE_DEFERRED(i));
        __atomic_store_n(&slot->used, 1, __ATOMIC_SEQ_CST);
        thread_counted();
        return i;
    }
    return -1;
}

/* A thread let go at its gate (threads-sched-1): its creator's mask,
 * kept by `__taaj_signal_thread_new`, becomes its own, and what came
 * for it or the process while it held every signal and is not blocked
 * now runs here (sigprocmask's deliver_pending) - before the program's
 * start function, as a signal pending at a thread's start would. */
void __taaj_signal_thread_go(sigset_t mask)
{
    sigprocmask(SIG_SETMASK, &mask, 0);
}

/* A slot pthread_create took for a thread it could not start. */
void __taaj_signal_thread_free(int slot)
{
    if (slot >= 0 && slot < SLOTS) {
        __atomic_store_n(&slots[slot].used, 0, __ATOMIC_SEQ_CST);
        __atomic_fetch_sub(&threads_now, 1, __ATOMIC_SEQ_CST);
        tell_kernel();
    }
}

/* pthread_exit: the running thread takes no more signals, and its slot
 * is free - the main thread's too, when it ends before the others. What
 * was pending for it alone is gone with it (POSIX), and so are the
 * entries that kept it: freed here, before the slot is free (after, a
 * new thread given it may have kept its own), not only when the slot
 * is given again - slot 0 never was, and a slot nobody takes kept its
 * entries for ever (TheJat-WSL's review, finding 5). One kept for it by
 * another thread between this and the slot's end is freed when the
 * slot is given again. */
void __taaj_signal_thread_end(void)
{
    struct thread_signals *self = me();
    int slot = (int)(self - slots);
    __taaj_signal_refuse(1);
    __atomic_store_n(&self->refusing, 1, __ATOMIC_SEQ_CST);
    __atomic_store_n(&self->pending, 0, __ATOMIC_SEQ_CST);
    forget_infos(slot);
    forget_infos(WHERE_DEFERRED(slot));
    __atomic_store_n(&self->used, 0, __ATOMIC_SEQ_CST);
    __atomic_fetch_sub(&threads_now, 1, __ATOMIC_SEQ_CST);
    tell_kernel();
}

/* libc's own helper thread (timers.rs): every signal blocked, so no
 * signal is ever handed to it. It refuses them in the kernel too. */
void __taaj_signal_helper(void)
{
    __atomic_store_n(&me()->blocked, ~UNBLOCKABLE, __ATOMIC_SEQ_CST);
}

/* The program ends by `signal`, as if nothing had caught it: the kernel
 * is told it is not caught any more, and sent it. */
_Noreturn static void die(int signal)
{
    actions[signal].sa_handler = SIG_DFL;
    __atomic_fetch_or(&dying, bit(signal), __ATOMIC_SEQ_CST);
    __atomic_fetch_and(&me()->blocked, ~bit(signal), __ATOMIC_SEQ_CST);
    tell_kernel();
    __taaj_signal_self(signal);
    _exit(128 + signal); /* not reached: the kernel ends it on the way back */
}

static void deliver_pending(void);

/* libc's guess at a signal's siginfo, where it has no info of the
 * kernel's (sigqueue-1): one kept pending with every entry of
 * `kept_infos` in use. si_code SI_USER's 0; si_pid this process's own,
 * and 0 for SIGCHLD, whose child it cannot tell (waitid and waitpid
 * can). */
static void info_for(int signal, siginfo_t *info)
{
    siginfo_t none = {0};
    *info = none;
    info->si_signo = signal;
    info->si_pid = signal == SIGCHLD ? 0 : getpid();
}

/* Runs what `signal` does now that it is not blocked, on this thread:
 * an SA_SIGINFO handler is told `info` (null: libc's guess). */
static void deliver(int signal, void *context, const siginfo_t *info)
{
    struct thread_signals *self = me();
    struct sigaction action = actions[signal];
    if (action.sa_handler == SIG_IGN)
        return;
    if (action.sa_handler == SIG_DFL) {
        if (ignored_by_default(signal))
            return;
        /* A stop signal that waited while blocked: the kernel stops the
         * program for one it does not hand here, and it hands this one
         * no more (it is not blocked now, and its action is the
         * default: tell_kernel has said so) - so it is sent again, to
         * be the kernel's. Back here after a SIGCONT. (Without this,
         * a SIGTSTP blocked across a critical section would be lost.) */
        if (stopped_by_default(signal)) {
            /* Told now: sigprocmask and `deliver` run what is pending
             * before they tell the kernel the new mask (mail 356,
             * finding 3), and a kernel still told the signal is caught
             * (every thread blocked it) would hand it back here, for
             * ever. */
            tell_kernel();
            __taaj_signal_self(signal);
            return;
        }
        die(signal);
    }
    if (action.sa_flags & SA_RESETHAND)
        actions[signal].sa_handler = SIG_DFL;
    /* While the handler runs, its mask is blocked too - and the signal
     * itself, unless SA_NODEFER. */
    sigset_t extra = action.sa_mask & ~UNBLOCKABLE;
    if (!(action.sa_flags & SA_NODEFER))
        extra |= bit(signal);
    sigset_t before = __atomic_fetch_or(&self->blocked, extra, __ATOMIC_SEQ_CST);
    /* Told the kernel before the handler runs - always, for a signal
     * the kernel delivered (`context`): its first system call ends the
     * signal's entry (TheKernel sigqueue-2), before which no other
     * signal comes on an interrupt's way back. A handler with nothing
     * new to block (SA_NODEFER, an empty mask) would otherwise run in
     * the entry, every other signal kept off it until it made a call. */
    if ((extra & ~before) || context)
        tell_kernel();
    /* Counted before `handled`: a wait that sees `handled` move and
     * looks at this then sees it moved too (interrupt.rs's Rule). */
    if (!(action.sa_flags & SA_RESTART))
        __atomic_fetch_add(&self->restartless, 1, __ATOMIC_SEQ_CST);
    __atomic_fetch_add(&self->handled, 1, __ATOMIC_SEQ_CST);
    /* A sigtimedwait on this thread that has looked at `handled` but not
     * yet slept must not sleep through this: its wait on `kept` then
     * returns at once. No wake: the waiter is this thread. */
    __atomic_fetch_add(&kept, 1, __ATOMIC_SEQ_CST);
    if (action.sa_flags & SA_SIGINFO) {
        siginfo_t given;
        if (info)
            given = *info;
        else
            info_for(signal, &given);
        action.sa_sigaction(signal, &given, context);
    } else {
        action.sa_handler(signal);
    }
    __atomic_store_n(&self->blocked, before, __ATOMIC_SEQ_CST);
    /* The next kept here first, then the kernel told (as sigprocmask):
     * told first, a send the kernel held ran before a second one libc
     * kept (mail 356, finding 3). */
    deliver_pending();
    tell_kernel();
}

/* Takes `signal` out of `set` (the set `where`) and runs it, with its
 * info, if it was there: 1 if it was. */
static int deliver_from(aligned_set *set, int where, int signal)
{
    struct taken_one one;
    if (!take_from(set, where, signal, &one))
        return 0;
    deliver(signal, 0, &one.info);
    return 1;
}

/* Delivers what waited while it was blocked and no longer is: sent to
 * this thread, or to the process. Of a real-time signal, the oldest kept
 * - the end of its handler, in `deliver`, comes back here for the next,
 * so each runs, in order. */
static void deliver_pending(void)
{
    struct thread_signals *self = me();
    int where = (int)(self - slots);
    sigset_t mine = realtime_kept(where), theirs = realtime_kept(WHERE_PROCESS);
    for (int signal = 1; signal < NSIG; signal++) {
        if (load(&self->blocked) & bit(signal))
            continue;
        int ran = 0;
        if ((load(&self->pending) | mine) & bit(signal))
            ran |= deliver_from(&self->pending, where, signal);
        if (!(load(&self->blocked) & bit(signal)) && ((load(&pending) | theirs) & bit(signal)))
            ran |= deliver_from(&pending, WHERE_PROCESS, signal);
        /* A handler ran: what is kept may have changed meanwhile. */
        if (ran) {
            mine = realtime_kept(where);
            theirs = realtime_kept(WHERE_PROCESS);
        }
    }
}

/* `signal`, pending for the process: kept, unless a thread unblocked it
 * while this one looked (its own look at `pending` may have come
 * first) - then the oldest kept is taken back and handed on. */
static void keep_for_process(struct thread_signals *self, int signal, const siginfo_t *info);

/* `signal`, pending for the thread `to` (`target_of`): kept, unless that
 * thread unblocked it meanwhile - then the oldest kept is taken back and
 * sent to it again. With `refuse` (raise, pthread_kill: the sender can
 * be told), a real-time one with no entry free is not kept: EAGAIN. 0,
 * or that. Kept with `to` in its entry: if the thread has ended and its
 * slot is another's by the time it is kept, the new thread drops it
 * (`take_from`, finding 3). */
static int keep_for_thread(int64_t to, int signal, const siginfo_t *info, int refuse);

static void hand_off(struct thread_signals *self, int signal, int64_t to, const siginfo_t *info, int64_t seq);

/* `*count` one less, never below 0 (a slot made new meanwhile has set it
 * to 0). A compare-and-swap loop: another thread may change it too. */
static void count_down(uint32_t *count)
{
    uint32_t now = load32(count);
    while (now > 0 && !__atomic_compare_exchange_n(count, &now, now - 1, 0, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST))
        ;
}

/* Sends `signal` to the thread `to` through the kernel, marked for it,
 * with `info` - which the kernel gives back as it delivers it. 0, or an
 * error number (EAGAIN: a real-time signal, too many waiting). */
static int send_to(int64_t to, int signal, const siginfo_t *info)
{
    struct taaj_info sent;
    if (!target_valid(to)) {
        /* No thread (none of the callers passes one since mail 356's
         * finding 1): the process's, with nothing counted. */
        info_to(signal, info, TO_PROCESS, &sent);
        return __taaj_signal_queue_self(&sent);
    }
    int slot = target_slot(to);
    info_to(signal, info, to, &sent);
    __atomic_fetch_add(&slots[slot].in_flight[signal], 1, __ATOMIC_SEQ_CST);
    int error = __taaj_signal_queue_self(&sent);
    if (error != 0)
        count_down(&slots[slot].in_flight[signal]);
    return error;
}

/* A signal sent to thread `slot` through the kernel was taken - run, or
 * kept for it: one fewer on its way. Every send of a standard signal on
 * its way merged into this one in the kernel: none is left. */
static void arrived(int slot, int signal)
{
    if (is_realtime(signal))
        count_down(&slots[slot].in_flight[signal]);
    else
        __atomic_store_n(&slots[slot].in_flight[signal], 0, __ATOMIC_SEQ_CST);
}

/* A signal was kept pending: a thread in sigwait may take it now. */
static void tell_waiters(void)
{
    __atomic_fetch_add(&kept, 1, __ATOMIC_SEQ_CST);
    __taaj_signal_wake(&kept);
}

/* `one`, taken out of thread `slot`'s pending set, sent to it again.
 * Refused - a real-time signal, the kernel's queue full - it is kept
 * again, in its place, and sent once there may be room
 * (`retry_stranded`). It was lost (TheJat-WSL's review, finding 4). */
static void send_on(int slot, int signal, const struct taken_one *one)
{
    if (send_to(one->to, signal, &one->info) == 0)
        return;
    keep_in(&slots[slot].pending, slot, signal, &one->info, one->to, one->seq, 0);
    __atomic_fetch_or(&stranded_slots, bit(slot), __ATOMIC_SEQ_CST);
}

static int keep_for_thread(int64_t to, int signal, const siginfo_t *info, int refuse)
{
    /* No thread (every caller passes one it has looked at): the
     * process's, never an index past `slots`. */
    if (!target_valid(to)) {
        keep_for_process(me(), signal, info);
        return 0;
    }
    int slot = target_slot(to);
    struct thread_signals *thread = &slots[slot];
    if (keep_in(&thread->pending, slot, signal, info, to, -1, refuse) < 0)
        return EAGAIN;
    tell_waiters();
    /* (One in a hand-off is left to find it there as the hand-off ends.) */
    if (takes(thread, signal)) {
        struct taken_one one;
        if (take_from(&thread->pending, slot, signal, &one)) {
            if (thread == me())
                deliver(signal, 0, &one.info);
            else
                send_on(slot, signal, &one);
        }
    }
    return 0;
}

static void keep_for_process(struct thread_signals *self, int signal, const siginfo_t *info)
{
    keep_in(&pending, WHERE_PROCESS, signal, info, TO_PROCESS, -1, 0);
    tell_waiters();
    if (another_takes(self, signal)) {
        struct taken_one one;
        if (take_from(&pending, WHERE_PROCESS, signal, &one))
            hand_off(self, signal, TO_PROCESS, &one.info, one.seq);
    }
}

/* This thread took `signal` from the kernel and may not run it: another
 * thread should - `to`'s, or any that has it unblocked (TO_PROCESS).
 * This one refuses signals, sends it again, and waits until a thread
 * has taken it (`taken` moved). It waits no longer than HAND_OFF_TRIES
 * times HAND_OFF_NS, and not at all once no thread would take it: then
 * it takes the signal back from the kernel itself (on its way back from
 * SIGNALS_REFUSE), and keeps it pending where it belongs (`retake`).
 * `seq`: its place, if it was taken out of a pending set (-1: none). */
static void hand_off(struct thread_signals *self, int signal, int64_t to, const siginfo_t *info, int64_t seq)
{
    /* Counted before `seen` is read: a take that does not see the count
     * moved `taken` first, and the wait below sees that. */
    __atomic_fetch_add(&waits_begun, 1, __ATOMIC_SEQ_CST);
    __atomic_fetch_add(&taken_waiters, 1, __ATOMIC_SEQ_CST);
    uint32_t seen = load32(&taken[signal]);
    __atomic_store_n(&self->refusing, 1, __ATOMIC_SEQ_CST);
    __taaj_signal_refuse(1);
    /* Sent again with the info it came with (sigqueue-1), and the thread
     * it was sent to. Refused - a real-time signal whose queue other
     * senders filled meanwhile - it is kept where it belongs, in its
     * place, and sent on once there may be room (`retry_stranded`): the
     * thread that would take it was not told, and ran it only when it
     * next changed its mask (TheJat-WSL's review, finding 4). */
    struct taaj_info sent;
    info_to(signal, info, to, &sent);
    if (__taaj_signal_queue_self(&sent) != 0) {
        __atomic_fetch_sub(&taken_waiters, 1, __ATOMIC_SEQ_CST);
        __atomic_store_n(&self->refusing, 0, __ATOMIC_SEQ_CST);
        __taaj_signal_refuse(0);
        if (to == TO_PROCESS) {
            keep_in(&pending, WHERE_PROCESS, signal, info, TO_PROCESS, seq, 0);
            __atomic_fetch_or(&stranded_signals, bit(signal), __ATOMIC_SEQ_CST);
        } else if (target_alive(to)) {
            int slot = target_slot(to);
            arrived(slot, signal);
            keep_in(&slots[slot].pending, slot, signal, info, to, seq, 0);
            __atomic_fetch_or(&stranded_slots, bit(slot), __ATOMIC_SEQ_CST);
        }
        tell_waiters();
        deliver_pending();
        return;
    }
    int moved = 0;
    for (int i = 0; i < HAND_OFF_TRIES; i++) {
        if (load32(&taken[signal]) != seen) {
            moved = 1;
            break;
        }
        int would = to != TO_PROCESS ? target_alive(to) && takes(&slots[target_slot(to)], signal)
                                     : another_takes(self, signal);
        if (!would)
            break;
        __taaj_signal_wait(&taken[signal], seen, HAND_OFF_NS);
    }
    __atomic_fetch_sub(&taken_waiters, 1, __ATOMIC_SEQ_CST);
    if (!moved && load32(&taken[signal]) == seen) {
        __atomic_store_n(&self->retake_seen[signal], seen, __ATOMIC_SEQ_CST);
        __atomic_fetch_or(&self->retake, bit(signal), __ATOMIC_SEQ_CST);
    }
    __atomic_store_n(&self->refusing, 0, __ATOMIC_SEQ_CST);
    __taaj_signal_refuse(0);
    /* What was kept for this thread, or the process, while it refused. */
    deliver_pending();
}

/* What a full queue left kept (`send_on`, `hand_off`), sent on to the
 * thread that would take it now that there may be room: called where
 * the queue has just given one up - a delivery (`__taaj_signal_dispatch`,
 * `__taaj_signal_run_waiting`) or sigtimedwait's take. Refused again,
 * it is marked again, for the next. */
static void retry_stranded(struct thread_signals *self)
{
    if ((load(&stranded_slots) | load(&stranded_signals)) == 0)
        return;
    sigset_t slots_now = __atomic_fetch_and(&stranded_slots, 0, __ATOMIC_SEQ_CST);
    sigset_t signals_now = __atomic_fetch_and(&stranded_signals, 0, __ATOMIC_SEQ_CST);
    for (int i = 0; i < SLOTS; i++) {
        struct thread_signals *to = &slots[i];
        /* This thread's own: deliver_pending, below. */
        if (!(slots_now & bit(i)) || to == self)
            continue;
        sigset_t kept_there = kept_in_set(&to->pending, i);
        for (int signal = 1; signal < NSIG; signal++) {
            struct taken_one one;
            if ((kept_there & bit(signal)) && takes(to, signal) && take_from(&to->pending, i, signal, &one))
                send_on(i, signal, &one);
        }
    }
    for (int signal = 1; signal < NSIG; signal++) {
        struct taken_one one;
        /* One this thread does not block: deliver_pending, below. One no
         * thread would take: pending until one unblocks it, which then
         * runs it. */
        if (!(signals_now & bit(signal)) || !(load(&self->blocked) & bit(signal)) || !another_takes(self, signal))
            continue;
        if (take_from(&pending, WHERE_PROCESS, signal, &one))
            hand_off(self, signal, TO_PROCESS, &one.info, one.seq);
    }
    deliver_pending();
}

/* Sees to `signal`, taken from the kernel by this thread - `count`
 * taken[signal] before it took it; `fresh` 0 if it was deferred, and
 * taken a while ago; `to` the thread it was sent to, or TO_PROCESS. */
static void route(struct thread_signals *self, int signal, void *context, uint32_t count, int fresh,
                  const siginfo_t *info, int64_t to)
{
    sigset_t one = bit(signal);
    int is_blocked = (load(&self->blocked) & one) != 0;
    /* Taken back after a hand-off that gave up (and not someone else's
     * since): pending where it belongs. */
    if (__atomic_fetch_and(&self->retake, ~one, __ATOMIC_SEQ_CST) & one) {
        if (fresh && load32(&self->retake_seen[signal]) == count) {
            if (to == TO_PROCESS) {
                keep_for_process(self, signal, info);
            } else if (target_alive(to)) {
                arrived(target_slot(to), signal);
                keep_for_thread(to, signal, info, 0);
            }
            return;
        }
    }
    /* Sent to a thread (raise, pthread_kill): run here if it is this one
     * and it does not block it; handed on to it, or pending for it while
     * it blocks it; nothing if it has ended. Each delivery says its own
     * thread (`info_from`), so a second of one real-time signal stays
     * that thread's too (finding 3). The thread may end between the look
     * and the keep, and its slot be given to a new one: the entry says
     * the thread it was kept for, and the new one drops it (the second
     * review, finding 3). */
    if (to != TO_PROCESS) {
        if (!target_alive(to))
            return;
        int slot = target_slot(to);
        if (&slots[slot] == self) {
            arrived(slot, signal);
            if (is_blocked)
                keep_for_thread(to, signal, info, 0);
            else
                deliver(signal, context, info);
        } else if (takes(&slots[slot], signal)) {
            hand_off(self, signal, to, info, -1);
        } else {
            arrived(slot, signal);
            keep_for_thread(to, signal, info, 0);
        }
        return;
    }
    /* Sent to the process. */
    if (!is_blocked) {
        deliver(signal, context, info);
        return;
    }
    if (another_takes(self, signal))
        hand_off(self, signal, TO_PROCESS, info, -1);
    else
        keep_for_process(self, signal, info);
}

/* Where the entry below brings every signal the kernel delivers:
 * `context` is the abi::signal::Context of the code it interrupted, and
 * the signal's abi::signal::Info is right above it (sigqueue-1). */
void __taaj_signal_dispatch(int signal, void *context)
{
    if (!valid(signal))
        return;
    siginfo_t info;
    int64_t to = info_from((const struct taaj_info *)((const char *)context + CONTEXT_SIZE), &info);
    if (info.si_signo != signal) {
        info_for(signal, &info);
        to = TO_PROCESS;
    }
    struct thread_signals *self = me();
    sigset_t one = bit(signal);
    uint32_t count = __atomic_fetch_add(&taken[signal], 1, __ATOMIC_SEQ_CST);
    /* Woken only if a thread waits on it. A wake is a system call, and
     * its way back to the program is where the kernel delivers the next
     * signal - before this one is blocked for its handler (`deliver`):
     * a queued real-time signal's handlers then ran newest first
     * (sigqueue-1, the first boot of its checks). */
    if (load32(&taken_waiters) != 0)
        __taaj_signal_wake(&taken[signal]);
    int is_blocked = (load(&self->blocked) & one) != 0;
    /* A fault is this thread's own. One that cannot be handled -
     * blocked, or meant to end the program - must not return to its
     * instruction, which would only fault again: it ends the program
     * now. */
    if (is_fault(signal)) {
        if (is_blocked || actions[signal].sa_handler == SIG_DFL)
            die(signal);
        deliver(signal, context, &info);
        return;
    }
    /* The thread is where no handler may run (libc's descriptor table's
     * lock held - threads.rs, `signals_wait`): the signal waits, this
     * thread's, and is seen to when that part ends
     * (`__taaj_signal_run_waiting`) - run, handed on, or kept pending,
     * as it would have been now. Run now, a handler calling write()
     * would wait for a lock its own thread holds, for ever (wake-lost-1:
     * ctest's hang, TheJat-WSL's mailbox 37); nor may a hand-off's wait
     * happen there. A real-time one is kept with every other that comes
     * (finding 1), with the thread it was sent to. */
    /* Or a real-time one with one of its own deferred still (sigqueue-2):
     * kept behind it, as the kernel queues them. `__taaj_signal_run_waiting`
     * sees to the deferred ones one at a time, and each handler's end
     * tells the kernel, which then delivers what it held - a newer one
     * of the same signal ran before the older ones still deferred. The
     * run that is seeing to them takes this one too: deferred ones
     * exist only from a wait's start to the end of the run that follows
     * it (`with`, descriptors.rs). */
    int deferred_at = WHERE_DEFERRED((int)(self - slots));
    if (__taaj_signals_must_wait() || (is_realtime(signal) && (kept_in_set(&self->deferred, deferred_at) & one))) {
        keep_in(&self->deferred, deferred_at, signal, &info, to, -1, 0);
        return;
    }
    route(self, signal, context, count, 1, &info, to);
    /* The kernel's queue has given this one up: room, maybe, for what a
     * full one refused. */
    retry_stranded(self);
}

/* What waited while this thread was where no handler may run, seen to
 * now that it has left (descriptors.rs, `with`) - each in the order it
 * came, every real-time one its own; and what was pending for it and is
 * not blocked. */
void __taaj_signal_run_waiting(void)
{
    struct thread_signals *self = me();
    int where = WHERE_DEFERRED((int)(self - slots));
    sigset_t waiting = kept_in_set(&self->deferred, where);
    for (int signal = 1; signal < NSIG; signal++) {
        struct taken_one one;
        if (!(waiting & bit(signal)))
            continue;
        if (is_realtime(signal)) {
            while (take_from(&self->deferred, where, signal, &one))
                route(self, signal, 0, 0, 0, &one.info, one.to);
            continue;
        }
        /* A standard one: its bit, and an entry for each place it was
         * sent - a pthread_kill's and the process's are kept apart
         * (`keep_in`, the second review, finding 2) - each routed, the
         * oldest first. Only those there now: a handler routed meanwhile
         * may defer it again (a write inside it), and that one is the
         * next run_waiting's. */
        if (!(__atomic_fetch_and(&self->deferred, ~bit(signal), __ATOMIC_SEQ_CST) & bit(signal)))
            continue;
        int entries = count_kept(where, signal), routed = 0;
        for (; routed < entries; routed++) {
            int entry = claim_oldest(where, signal);
            if (entry < 0)
                break;
            take_entry(entry, &one);
            route(self, signal, 0, 0, 0, &one.info, one.to);
        }
        if (routed == 0) {
            info_for(signal, &one.info);
            route(self, signal, 0, 0, 0, &one.info, TO_PROCESS);
        }
    }
    retry_stranded(self);
    deliver_pending();
}

/* The entry: started by the kernel with the signal in the first
 * argument register and the context in the second, the stack pointer
 * at the context (16-byte aligned). The kernel saved the general
 * registers; the floating-point ones are saved here, around the C
 * code, which may use them. Then signal_return (37) with the context:
 * the kernel puts everything back as it was, and never returns here.
 *
 * The instructions TCC's assemblers do not know - fxsave64, fxrstor64,
 * xsave64 and xrstor64; AArch64's q registers, FPSR/FPCR, svc and brk -
 * are written as their encodings (what clang assembles them to), each
 * named beside it: TheTaaJ compiles this file with TCC too.
 *
 * On x86_64 with XSAVE on (__taaj_signal_xsave not 0) the block is
 * xsave's, 64-byte aligned, every part the kernel turned on in it; its
 * whole 64-byte header is zeroed first - this is the program's stack,
 * with whatever was left on it, and xsave64 writes XSTATE_BV's bits
 * only for the parts it saves (keeping the others) and leaves the rest
 * of the header alone, while xrstor64 faults on a bit XCR0 lacks or on
 * anything but 0 after XSTATE_BV.
 *
 * Debuggers unwind through it (k262-4): LLDB on TheTaaJ takes a frame
 * of __taaj_signal_entry for a signal's, and finds the interrupted
 * code's registers in the context - from the stack pointer before the
 * instruction at offset 4, from rbx (x19) after it (PlatformTaaJ's
 * GetTrapHandlerUnwindPlan, ports/llvm/lldb). So the context's address
 * stays in rbx (x19) from offset 4 to the end, and the stack pointer
 * stays at the context until then: a change to the first instructions
 * changes that plan too. Its labels are numbered, not named: a named one
 * is a symbol, and lldb took the return from the C code for a function
 * of that name's (`__taaj_signal_fxsave + 17`), not this one's. */
#if defined(__x86_64__)
__asm__(".text\n"
        ".global __taaj_signal_entry\n"
        ".type __taaj_signal_entry, @function\n"
        "__taaj_signal_entry:\n"
        "    cld\n"                     /* C code expects the direction flag clear */
        "    mov %rsi, %rbx\n"          /* the context, across the call (rbx is saved in it) */
        "    mov __taaj_signal_xsave(%rip), %rcx\n"
        "    test %rcx, %rcx\n"
        "    jz 1f\n"                  /* fxsave instead */
        "    sub %rcx, %rsp\n"          /* xsave's block, 64-byte aligned */
        "    and $-64, %rsp\n"
        "    xor %eax, %eax\n"          /* its whole header: 0 */
        "    mov %rax, 512(%rsp)\n"
        "    mov %rax, 520(%rsp)\n"
        "    mov %rax, 528(%rsp)\n"
        "    mov %rax, 536(%rsp)\n"
        "    mov %rax, 544(%rsp)\n"
        "    mov %rax, 552(%rsp)\n"
        "    mov %rax, 560(%rsp)\n"
        "    mov %rax, 568(%rsp)\n"
        "    mov $-1, %eax\n"           /* every part the kernel turned on */
        "    mov $-1, %edx\n"
        "    .byte 0x48, 0x0f, 0xae, 0x24, 0x24\n" /* xsave64 (%rsp) */
        "    call __taaj_signal_dispatch\n"
        "    mov $-1, %eax\n"
        "    mov $-1, %edx\n"
        "    .byte 0x48, 0x0f, 0xae, 0x2c, 0x24\n" /* xrstor64 (%rsp) */
        "    jmp 2f\n"
        "1:\n"
        "    sub $512, %rsp\n"          /* fxsave's 512 bytes, still 16-byte aligned */
        "    .byte 0x48, 0x0f, 0xae, 0x04, 0x24\n" /* fxsave64 (%rsp) */
        "    call __taaj_signal_dispatch\n"
        "    .byte 0x48, 0x0f, 0xae, 0x0c, 0x24\n" /* fxrstor64 (%rsp) */
        "2:\n"
        "    mov %rbx, %rdi\n"
        "    mov $37, %eax\n"
        "    syscall\n"
        "    ud2\n");
#elif defined(__i386__)
/* i686 (K175): the kernel enters with the signal in eax and the context
 * in edx - its registers, not the stack, as on the 64-bit CPUs; k175-5's
 * delivery is to match - and the stack pointer at the context, 16-byte
 * aligned. __taaj_signal_dispatch is called the i386 way, its two
 * arguments on the stack. ebx keeps the context and edi the FP block
 * across the call (both callee-saved; the kernel puts every register
 * back at signal_return anyway). __taaj_signal_xsave is read relative
 * to a label: i686 has no rip-relative address, and the code stays
 * position-independent. The instructions are written as their 32-bit
 * encodings, as the 64-bit ones above. signal_return (37) is the 32-bit
 * trap (abi::ARGUMENTS): int 0x80, the number in eax, in ebx the address
 * of the six u64 arguments - here the context, then zeros. */
__asm__(".text\n"
        ".global __taaj_signal_entry\n"
        ".type __taaj_signal_entry, @function\n"
        "__taaj_signal_entry:\n"
        "    cld\n"
        "    mov %edx, %ebx\n"          /* the context */
        "    mov %eax, %esi\n"          /* the signal */
        "    call 1f\n"
        "1:  pop %ecx\n"
        "    mov __taaj_signal_xsave-1b(%ecx), %ecx\n" /* its low half: the size is small */
        "    test %ecx, %ecx\n"
        "    jz 2f\n"
        "    sub %ecx, %esp\n"          /* xsave's block, 64-byte aligned */
        "    and $-64, %esp\n"
        "    xor %eax, %eax\n"          /* its whole header: 0 */
        "    mov %eax, 512(%esp)\n"
        "    mov %eax, 516(%esp)\n"
        "    mov %eax, 520(%esp)\n"
        "    mov %eax, 524(%esp)\n"
        "    mov %eax, 528(%esp)\n"
        "    mov %eax, 532(%esp)\n"
        "    mov %eax, 536(%esp)\n"
        "    mov %eax, 540(%esp)\n"
        "    mov %eax, 544(%esp)\n"
        "    mov %eax, 548(%esp)\n"
        "    mov %eax, 552(%esp)\n"
        "    mov %eax, 556(%esp)\n"
        "    mov %eax, 560(%esp)\n"
        "    mov %eax, 564(%esp)\n"
        "    mov %eax, 568(%esp)\n"
        "    mov %eax, 572(%esp)\n"
        "    mov $-1, %eax\n"           /* every part the kernel turned on */
        "    mov $-1, %edx\n"
        "    .byte 0x0f, 0xae, 0x24, 0x24\n" /* xsave (%esp) */
        "    mov %esp, %edi\n"
        "    sub $8, %esp\n"            /* 16-byte aligned at the call */
        "    push %ebx\n"
        "    push %esi\n"
        "    call __taaj_signal_dispatch\n"
        "    mov %edi, %esp\n"
        "    mov $-1, %eax\n"
        "    mov $-1, %edx\n"
        "    .byte 0x0f, 0xae, 0x2c, 0x24\n" /* xrstor (%esp) */
        "    jmp 3f\n"
        "2:  sub $512, %esp\n"          /* fxsave's 512 bytes, still 16-byte aligned */
        "    .byte 0x0f, 0xae, 0x04, 0x24\n" /* fxsave (%esp) */
        "    mov %esp, %edi\n"
        "    sub $8, %esp\n"
        "    push %ebx\n"
        "    push %esi\n"
        "    call __taaj_signal_dispatch\n"
        "    mov %edi, %esp\n"
        "    .byte 0x0f, 0xae, 0x0c, 0x24\n" /* fxrstor (%esp) */
        "3:  sub $48, %esp\n"           /* signal_return's six arguments */
        "    mov %ebx, (%esp)\n"
        "    xor %eax, %eax\n"
        "    mov %eax, 4(%esp)\n"
        "    mov %eax, 8(%esp)\n"
        "    mov %eax, 12(%esp)\n"
        "    mov %eax, 16(%esp)\n"
        "    mov %eax, 20(%esp)\n"
        "    mov %eax, 24(%esp)\n"
        "    mov %eax, 28(%esp)\n"
        "    mov %eax, 32(%esp)\n"
        "    mov %eax, 36(%esp)\n"
        "    mov %eax, 40(%esp)\n"
        "    mov %eax, 44(%esp)\n"
        "    mov %esp, %ebx\n"
        "    mov $37, %eax\n"
        "    int $0x80\n"
        "    ud2\n");
#elif defined(__aarch64__)
__asm__(".text\n"
        ".global __taaj_signal_entry\n"
        ".type __taaj_signal_entry, %function\n"
        "__taaj_signal_entry:\n"
        "    mov x19, x1\n"             /* the context, across the call (x19 is saved in it) */
        "    sub sp, sp, #528\n"        /* FPSR and FPCR, then q0-q31 */
        "    .int 0xad0087e0\n" /* stp q0, q1, [sp, #16] */
        "    .int 0xad018fe2\n" /* stp q2, q3, [sp, #48] */
        "    .int 0xad0297e4\n" /* stp q4, q5, [sp, #80] */
        "    .int 0xad039fe6\n" /* stp q6, q7, [sp, #112] */
        "    .int 0xad04a7e8\n" /* stp q8, q9, [sp, #144] */
        "    .int 0xad05afea\n" /* stp q10, q11, [sp, #176] */
        "    .int 0xad06b7ec\n" /* stp q12, q13, [sp, #208] */
        "    .int 0xad07bfee\n" /* stp q14, q15, [sp, #240] */
        "    .int 0xad08c7f0\n" /* stp q16, q17, [sp, #272] */
        "    .int 0xad09cff2\n" /* stp q18, q19, [sp, #304] */
        "    .int 0xad0ad7f4\n" /* stp q20, q21, [sp, #336] */
        "    .int 0xad0bdff6\n" /* stp q22, q23, [sp, #368] */
        "    .int 0xad0ce7f8\n" /* stp q24, q25, [sp, #400] */
        "    .int 0xad0deffa\n" /* stp q26, q27, [sp, #432] */
        "    .int 0xad0ef7fc\n" /* stp q28, q29, [sp, #464] */
        "    .int 0xad0ffffe\n" /* stp q30, q31, [sp, #496] */
        "    .int 0xd53b4429\n" /* mrs x9, fpsr */
        "    .int 0xd53b440a\n" /* mrs x10, fpcr */
        "    stp x9, x10, [sp, #0]\n"
        "    bl __taaj_signal_dispatch\n"
        "    ldp x9, x10, [sp, #0]\n"
        "    .int 0xd51b4429\n" /* msr fpsr, x9 */
        "    .int 0xd51b440a\n" /* msr fpcr, x10 */
        "    .int 0xad4087e0\n" /* ldp q0, q1, [sp, #16] */
        "    .int 0xad418fe2\n" /* ldp q2, q3, [sp, #48] */
        "    .int 0xad4297e4\n" /* ldp q4, q5, [sp, #80] */
        "    .int 0xad439fe6\n" /* ldp q6, q7, [sp, #112] */
        "    .int 0xad44a7e8\n" /* ldp q8, q9, [sp, #144] */
        "    .int 0xad45afea\n" /* ldp q10, q11, [sp, #176] */
        "    .int 0xad46b7ec\n" /* ldp q12, q13, [sp, #208] */
        "    .int 0xad47bfee\n" /* ldp q14, q15, [sp, #240] */
        "    .int 0xad48c7f0\n" /* ldp q16, q17, [sp, #272] */
        "    .int 0xad49cff2\n" /* ldp q18, q19, [sp, #304] */
        "    .int 0xad4ad7f4\n" /* ldp q20, q21, [sp, #336] */
        "    .int 0xad4bdff6\n" /* ldp q22, q23, [sp, #368] */
        "    .int 0xad4ce7f8\n" /* ldp q24, q25, [sp, #400] */
        "    .int 0xad4deffa\n" /* ldp q26, q27, [sp, #432] */
        "    .int 0xad4ef7fc\n" /* ldp q28, q29, [sp, #464] */
        "    .int 0xad4ffffe\n" /* ldp q30, q31, [sp, #496] */
        "    mov x0, x19\n"
        "    mov x8, #37\n"
        "    .int 0xd4000001\n" /* svc #0 */
        "    .int 0xd4200000\n" /* brk #0 */);
#elif defined(__riscv)
/* RISC-V 64 (K169): the kernel enters with a0 the signal and a1 the
 * context, as the other two. f0-f31 and fcsr are kept around the
 * handler, as q0-q31 and FPSR/FPCR are on AArch64: the kernel's context
 * holds no FP registers, and a handler using them would otherwise
 * change the interrupted code's. If this thread never used FP before
 * (sstatus.FS off), the first fsd traps and the kernel turns the
 * registers on, zeroed - one trap, and nothing else changes. 272
 * bytes: fcsr, the 32 registers, and 8 to keep sp a multiple of 16.
 * RV32 (K175, k175-rv32-2): fcsr in 4 of its 8 bytes, and
 * signal_return's argument is the address of the six u64 arguments
 * (abi::ARGUMENTS, as every 32-bit CPU's call): the context, then zeros,
 * on the stack. */
#if __riscv_xlen == 32
#define TAAJ_RV_FCSR_SAVE "    sw t0, 0(sp)\n"
#define TAAJ_RV_FCSR_LOAD "    lw t0, 0(sp)\n"
#define TAAJ_RV_RETURN_ARGUMENT \
    "    addi sp, sp, -48\n" \
    "    sw s1, 0(sp)\n" \
    "    sw zero, 4(sp)\n" \
    "    sw zero, 8(sp)\n" \
    "    sw zero, 12(sp)\n" \
    "    sw zero, 16(sp)\n" \
    "    sw zero, 20(sp)\n" \
    "    sw zero, 24(sp)\n" \
    "    sw zero, 28(sp)\n" \
    "    sw zero, 32(sp)\n" \
    "    sw zero, 36(sp)\n" \
    "    sw zero, 40(sp)\n" \
    "    sw zero, 44(sp)\n" \
    "    mv a0, sp\n"
#else
#define TAAJ_RV_FCSR_SAVE "    sd t0, 0(sp)\n"
#define TAAJ_RV_FCSR_LOAD "    ld t0, 0(sp)\n"
#define TAAJ_RV_RETURN_ARGUMENT "    mv a0, s1\n"
#endif
__asm__(".text\n"
        ".global __taaj_signal_entry\n"
        ".type __taaj_signal_entry, %function\n"
        "__taaj_signal_entry:\n"
        "    mv s1, a1\n"              /* the context, across the call (s1 is saved in it) */
        "    addi sp, sp, -272\n"
        "    fsd f0, 8(sp)\n"
        "    fsd f1, 16(sp)\n"
        "    fsd f2, 24(sp)\n"
        "    fsd f3, 32(sp)\n"
        "    fsd f4, 40(sp)\n"
        "    fsd f5, 48(sp)\n"
        "    fsd f6, 56(sp)\n"
        "    fsd f7, 64(sp)\n"
        "    fsd f8, 72(sp)\n"
        "    fsd f9, 80(sp)\n"
        "    fsd f10, 88(sp)\n"
        "    fsd f11, 96(sp)\n"
        "    fsd f12, 104(sp)\n"
        "    fsd f13, 112(sp)\n"
        "    fsd f14, 120(sp)\n"
        "    fsd f15, 128(sp)\n"
        "    fsd f16, 136(sp)\n"
        "    fsd f17, 144(sp)\n"
        "    fsd f18, 152(sp)\n"
        "    fsd f19, 160(sp)\n"
        "    fsd f20, 168(sp)\n"
        "    fsd f21, 176(sp)\n"
        "    fsd f22, 184(sp)\n"
        "    fsd f23, 192(sp)\n"
        "    fsd f24, 200(sp)\n"
        "    fsd f25, 208(sp)\n"
        "    fsd f26, 216(sp)\n"
        "    fsd f27, 224(sp)\n"
        "    fsd f28, 232(sp)\n"
        "    fsd f29, 240(sp)\n"
        "    fsd f30, 248(sp)\n"
        "    fsd f31, 256(sp)\n"
        "    frcsr t0\n"
        TAAJ_RV_FCSR_SAVE
        "    call __taaj_signal_dispatch\n"
        TAAJ_RV_FCSR_LOAD
        "    fscsr t0\n"
        "    fld f0, 8(sp)\n"
        "    fld f1, 16(sp)\n"
        "    fld f2, 24(sp)\n"
        "    fld f3, 32(sp)\n"
        "    fld f4, 40(sp)\n"
        "    fld f5, 48(sp)\n"
        "    fld f6, 56(sp)\n"
        "    fld f7, 64(sp)\n"
        "    fld f8, 72(sp)\n"
        "    fld f9, 80(sp)\n"
        "    fld f10, 88(sp)\n"
        "    fld f11, 96(sp)\n"
        "    fld f12, 104(sp)\n"
        "    fld f13, 112(sp)\n"
        "    fld f14, 120(sp)\n"
        "    fld f15, 128(sp)\n"
        "    fld f16, 136(sp)\n"
        "    fld f17, 144(sp)\n"
        "    fld f18, 152(sp)\n"
        "    fld f19, 160(sp)\n"
        "    fld f20, 168(sp)\n"
        "    fld f21, 176(sp)\n"
        "    fld f22, 184(sp)\n"
        "    fld f23, 192(sp)\n"
        "    fld f24, 200(sp)\n"
        "    fld f25, 208(sp)\n"
        "    fld f26, 216(sp)\n"
        "    fld f27, 224(sp)\n"
        "    fld f28, 232(sp)\n"
        "    fld f29, 240(sp)\n"
        "    fld f30, 248(sp)\n"
        "    fld f31, 256(sp)\n"
        TAAJ_RV_RETURN_ARGUMENT
        "    li a7, 37\n"
        "    ecall\n"
        "    ebreak\n");
#elif defined(__loongarch64)
/* LoongArch64 (K170, k170-loong-1): as RISC-V 64's - a0 the signal, a1
 * the context, s1 keeping the context across the call (it is saved in
 * the context). The FP state kept around the handler: fcsr0 at 0,
 * f0-f31 from 8, the eight condition flags fcc0-7 a byte each from 264
 * - 272 bytes, a multiple of 16. As on RISC-V, a thread that never
 * used FP traps once at the first fst.d and the kernel turns the FPU
 * on, zeroed (arch/loongarch64/context.rs). No LSX or LASX: programs
 * are built without them (the Makefile's TAAJ_LA64_CFLAGS). */
__asm__(".text\n"
        ".global __taaj_signal_entry\n"
        ".type __taaj_signal_entry, @function\n"
        "__taaj_signal_entry:\n"
        "    move $s1, $a1\n"          /* the context, across the call (s1 is saved in it) */
        "    addi.d $sp, $sp, -272\n"
        "    fst.d $f0, $sp, 8\n"
        "    fst.d $f1, $sp, 16\n"
        "    fst.d $f2, $sp, 24\n"
        "    fst.d $f3, $sp, 32\n"
        "    fst.d $f4, $sp, 40\n"
        "    fst.d $f5, $sp, 48\n"
        "    fst.d $f6, $sp, 56\n"
        "    fst.d $f7, $sp, 64\n"
        "    fst.d $f8, $sp, 72\n"
        "    fst.d $f9, $sp, 80\n"
        "    fst.d $f10, $sp, 88\n"
        "    fst.d $f11, $sp, 96\n"
        "    fst.d $f12, $sp, 104\n"
        "    fst.d $f13, $sp, 112\n"
        "    fst.d $f14, $sp, 120\n"
        "    fst.d $f15, $sp, 128\n"
        "    fst.d $f16, $sp, 136\n"
        "    fst.d $f17, $sp, 144\n"
        "    fst.d $f18, $sp, 152\n"
        "    fst.d $f19, $sp, 160\n"
        "    fst.d $f20, $sp, 168\n"
        "    fst.d $f21, $sp, 176\n"
        "    fst.d $f22, $sp, 184\n"
        "    fst.d $f23, $sp, 192\n"
        "    fst.d $f24, $sp, 200\n"
        "    fst.d $f25, $sp, 208\n"
        "    fst.d $f26, $sp, 216\n"
        "    fst.d $f27, $sp, 224\n"
        "    fst.d $f28, $sp, 232\n"
        "    fst.d $f29, $sp, 240\n"
        "    fst.d $f30, $sp, 248\n"
        "    fst.d $f31, $sp, 256\n"
        "    movfcsr2gr $t0, $fcsr0\n"
        "    st.d $t0, $sp, 0\n"
        "    movcf2gr $t0, $fcc0\n"
        "    st.b $t0, $sp, 264\n"
        "    movcf2gr $t0, $fcc1\n"
        "    st.b $t0, $sp, 265\n"
        "    movcf2gr $t0, $fcc2\n"
        "    st.b $t0, $sp, 266\n"
        "    movcf2gr $t0, $fcc3\n"
        "    st.b $t0, $sp, 267\n"
        "    movcf2gr $t0, $fcc4\n"
        "    st.b $t0, $sp, 268\n"
        "    movcf2gr $t0, $fcc5\n"
        "    st.b $t0, $sp, 269\n"
        "    movcf2gr $t0, $fcc6\n"
        "    st.b $t0, $sp, 270\n"
        "    movcf2gr $t0, $fcc7\n"
        "    st.b $t0, $sp, 271\n"
        "    bl __taaj_signal_dispatch\n"
        "    ld.bu $t0, $sp, 264\n"
        "    movgr2cf $fcc0, $t0\n"
        "    ld.bu $t0, $sp, 265\n"
        "    movgr2cf $fcc1, $t0\n"
        "    ld.bu $t0, $sp, 266\n"
        "    movgr2cf $fcc2, $t0\n"
        "    ld.bu $t0, $sp, 267\n"
        "    movgr2cf $fcc3, $t0\n"
        "    ld.bu $t0, $sp, 268\n"
        "    movgr2cf $fcc4, $t0\n"
        "    ld.bu $t0, $sp, 269\n"
        "    movgr2cf $fcc5, $t0\n"
        "    ld.bu $t0, $sp, 270\n"
        "    movgr2cf $fcc6, $t0\n"
        "    ld.bu $t0, $sp, 271\n"
        "    movgr2cf $fcc7, $t0\n"
        "    ld.d $t0, $sp, 0\n"
        "    movgr2fcsr $fcsr0, $t0\n"
        "    fld.d $f0, $sp, 8\n"
        "    fld.d $f1, $sp, 16\n"
        "    fld.d $f2, $sp, 24\n"
        "    fld.d $f3, $sp, 32\n"
        "    fld.d $f4, $sp, 40\n"
        "    fld.d $f5, $sp, 48\n"
        "    fld.d $f6, $sp, 56\n"
        "    fld.d $f7, $sp, 64\n"
        "    fld.d $f8, $sp, 72\n"
        "    fld.d $f9, $sp, 80\n"
        "    fld.d $f10, $sp, 88\n"
        "    fld.d $f11, $sp, 96\n"
        "    fld.d $f12, $sp, 104\n"
        "    fld.d $f13, $sp, 112\n"
        "    fld.d $f14, $sp, 120\n"
        "    fld.d $f15, $sp, 128\n"
        "    fld.d $f16, $sp, 136\n"
        "    fld.d $f17, $sp, 144\n"
        "    fld.d $f18, $sp, 152\n"
        "    fld.d $f19, $sp, 160\n"
        "    fld.d $f20, $sp, 168\n"
        "    fld.d $f21, $sp, 176\n"
        "    fld.d $f22, $sp, 184\n"
        "    fld.d $f23, $sp, 192\n"
        "    fld.d $f24, $sp, 200\n"
        "    fld.d $f25, $sp, 208\n"
        "    fld.d $f26, $sp, 216\n"
        "    fld.d $f27, $sp, 224\n"
        "    fld.d $f28, $sp, 232\n"
        "    fld.d $f29, $sp, 240\n"
        "    fld.d $f30, $sp, 248\n"
        "    fld.d $f31, $sp, 256\n"
        "    move $a0, $s1\n"
        "    ori $a7, $zero, 37\n"
        "    syscall 0\n"
        "    break 0\n");
#elif defined(__s390x__)
/* s390x (K172, k172-4): the kernel enters with r2 the signal, r3 the
 * context and r15 the context's address (signals.rs: the context is the
 * top of the stack it gives). The FP state is kept around the handler,
 * as on RISC-V: the kernel's context holds r0-r15 only. 680 bytes: the
 * 160 of the ABI's register save area at the stack pointer, which the
 * called function may write, then the FPC (8, keeping 8-byte alignment)
 * and 512 for the registers. Where the kernel keeps v0-v31 (k172-6:
 * AT_HWCAP's VXRS, `__taaj_signal_vectors`), all 32 vectors - f0-f15
 * are v0-v15's left halves, and the right halves and v16-v31 are the
 * interrupted code's too, which a handler built for z13 may change;
 * else f0-f15, each where its vector's place is. r11 holds which across
 * the handler (the kernel's context has the program's r11). The system
 * call is s390x's: `svc 0`, its number in r1, the context in r2. The
 * halfword 0 after it is an illegal instruction, never reached. */
__attribute__((visibility("hidden"))) unsigned char __taaj_signal_vectors;
__asm__(".text\n"
        ".global __taaj_signal_entry\n"
        ".type __taaj_signal_entry, @function\n"
        "__taaj_signal_entry:\n"
        "    lgr %r10, %r3\n"          /* the context, across the call (r10 is saved in it) */
        "    aghi %r15, -680\n"
        "    stfpc 160(%r15)\n"
        "    larl %r1, __taaj_signal_vectors\n"
        "    llgc %r11, 0(%r1)\n"
        "    ltgr %r11, %r11\n"
        "    je 1f\n"
        "    .machine push\n"
        "    .machine z13\n"
        "    vstm %v0, %v15, 168(%r15)\n"
        "    vstm %v16, %v31, 424(%r15)\n"
        "    .machine pop\n"
        "    j 2f\n"
        "1:\n"
        "    std %f0, 168(%r15)\n"
        "    std %f1, 184(%r15)\n"
        "    std %f2, 200(%r15)\n"
        "    std %f3, 216(%r15)\n"
        "    std %f4, 232(%r15)\n"
        "    std %f5, 248(%r15)\n"
        "    std %f6, 264(%r15)\n"
        "    std %f7, 280(%r15)\n"
        "    std %f8, 296(%r15)\n"
        "    std %f9, 312(%r15)\n"
        "    std %f10, 328(%r15)\n"
        "    std %f11, 344(%r15)\n"
        "    std %f12, 360(%r15)\n"
        "    std %f13, 376(%r15)\n"
        "    std %f14, 392(%r15)\n"
        "    std %f15, 408(%r15)\n"
        "2:\n"
        "    brasl %r14, __taaj_signal_dispatch\n"
        "    lfpc 160(%r15)\n"
        "    ltgr %r11, %r11\n"
        "    je 3f\n"
        "    .machine push\n"
        "    .machine z13\n"
        "    vlm %v0, %v15, 168(%r15)\n"
        "    vlm %v16, %v31, 424(%r15)\n"
        "    .machine pop\n"
        "    j 4f\n"
        "3:\n"
        "    ld %f0, 168(%r15)\n"
        "    ld %f1, 184(%r15)\n"
        "    ld %f2, 200(%r15)\n"
        "    ld %f3, 216(%r15)\n"
        "    ld %f4, 232(%r15)\n"
        "    ld %f5, 248(%r15)\n"
        "    ld %f6, 264(%r15)\n"
        "    ld %f7, 280(%r15)\n"
        "    ld %f8, 296(%r15)\n"
        "    ld %f9, 312(%r15)\n"
        "    ld %f10, 328(%r15)\n"
        "    ld %f11, 344(%r15)\n"
        "    ld %f12, 360(%r15)\n"
        "    ld %f13, 376(%r15)\n"
        "    ld %f14, 392(%r15)\n"
        "    ld %f15, 408(%r15)\n"
        "4:\n"
        "    lgr %r2, %r10\n"
        "    lghi %r1, 37\n"
        "    svc 0\n"
        "    .short 0\n");
#elif defined(__mips64)
/* MIPS64 (K173, k173-7), n64: the kernel enters with a0 the signal, a1
 * the context, sp the context's address and t9 the entry's own (as a
 * call through a register: position-independent code finds its GOT
 * from it, so gp is computed first). f0-f31 and the FCSR are kept
 * around the handler, as on RISC-V: the kernel's context holds r1-r31
 * only. 272 bytes: the FCSR, the 32 registers (64 bits each: n64's
 * FR=1), and 8 to keep sp a multiple of 16. The delay slots are filled
 * here (noreorder). The system call is n64's: `syscall`, its number in
 * v0, the context in a0. `break` after it is never reached. */
__asm__(".text\n"
        ".set push\n"
        ".set noreorder\n"
        ".global __taaj_signal_entry\n"
        ".type __taaj_signal_entry, @function\n"
        "__taaj_signal_entry:\n"
        "    lui $gp, %hi(%neg(%gp_rel(__taaj_signal_entry)))\n"
        "    daddu $gp, $gp, $25\n"
        "    daddiu $gp, $gp, %lo(%neg(%gp_rel(__taaj_signal_entry)))\n"
        "    move $16, $5\n"           /* the context, across the call (s0 is saved in it) */
        "    daddiu $sp, $sp, -272\n"
        "    cfc1 $8, $31\n"
        "    sd $8, 0($sp)\n"
        "    sdc1 $f0, 8($sp)\n"
        "    sdc1 $f1, 16($sp)\n"
        "    sdc1 $f2, 24($sp)\n"
        "    sdc1 $f3, 32($sp)\n"
        "    sdc1 $f4, 40($sp)\n"
        "    sdc1 $f5, 48($sp)\n"
        "    sdc1 $f6, 56($sp)\n"
        "    sdc1 $f7, 64($sp)\n"
        "    sdc1 $f8, 72($sp)\n"
        "    sdc1 $f9, 80($sp)\n"
        "    sdc1 $f10, 88($sp)\n"
        "    sdc1 $f11, 96($sp)\n"
        "    sdc1 $f12, 104($sp)\n"
        "    sdc1 $f13, 112($sp)\n"
        "    sdc1 $f14, 120($sp)\n"
        "    sdc1 $f15, 128($sp)\n"
        "    sdc1 $f16, 136($sp)\n"
        "    sdc1 $f17, 144($sp)\n"
        "    sdc1 $f18, 152($sp)\n"
        "    sdc1 $f19, 160($sp)\n"
        "    sdc1 $f20, 168($sp)\n"
        "    sdc1 $f21, 176($sp)\n"
        "    sdc1 $f22, 184($sp)\n"
        "    sdc1 $f23, 192($sp)\n"
        "    sdc1 $f24, 200($sp)\n"
        "    sdc1 $f25, 208($sp)\n"
        "    sdc1 $f26, 216($sp)\n"
        "    sdc1 $f27, 224($sp)\n"
        "    sdc1 $f28, 232($sp)\n"
        "    sdc1 $f29, 240($sp)\n"
        "    sdc1 $f30, 248($sp)\n"
        "    sdc1 $f31, 256($sp)\n"
        "    lui $25, %call_hi(__taaj_signal_dispatch)\n"
        "    daddu $25, $25, $gp\n"
        "    ld $25, %call_lo(__taaj_signal_dispatch)($25)\n"
        "    jalr $25\n"
        "    nop\n"
        "    ld $8, 0($sp)\n"
        "    ctc1 $8, $31\n"
        "    ldc1 $f0, 8($sp)\n"
        "    ldc1 $f1, 16($sp)\n"
        "    ldc1 $f2, 24($sp)\n"
        "    ldc1 $f3, 32($sp)\n"
        "    ldc1 $f4, 40($sp)\n"
        "    ldc1 $f5, 48($sp)\n"
        "    ldc1 $f6, 56($sp)\n"
        "    ldc1 $f7, 64($sp)\n"
        "    ldc1 $f8, 72($sp)\n"
        "    ldc1 $f9, 80($sp)\n"
        "    ldc1 $f10, 88($sp)\n"
        "    ldc1 $f11, 96($sp)\n"
        "    ldc1 $f12, 104($sp)\n"
        "    ldc1 $f13, 112($sp)\n"
        "    ldc1 $f14, 120($sp)\n"
        "    ldc1 $f15, 128($sp)\n"
        "    ldc1 $f16, 136($sp)\n"
        "    ldc1 $f17, 144($sp)\n"
        "    ldc1 $f18, 152($sp)\n"
        "    ldc1 $f19, 160($sp)\n"
        "    ldc1 $f20, 168($sp)\n"
        "    ldc1 $f21, 176($sp)\n"
        "    ldc1 $f22, 184($sp)\n"
        "    ldc1 $f23, 192($sp)\n"
        "    ldc1 $f24, 200($sp)\n"
        "    ldc1 $f25, 208($sp)\n"
        "    ldc1 $f26, 216($sp)\n"
        "    ldc1 $f27, 224($sp)\n"
        "    ldc1 $f28, 232($sp)\n"
        "    ldc1 $f29, 240($sp)\n"
        "    ldc1 $f30, 248($sp)\n"
        "    ldc1 $f31, 256($sp)\n"
        "    move $4, $16\n"
        "    li $2, 37\n"
        "    syscall\n"
        "    break\n"
        ".set pop\n");
#elif defined(__sparc__) && defined(__arch64__)
/* SPARC64 (K173, k173-7): the kernel enters as if the handler had been
 * called - %o0 the signal, %o1 the context, %sp (biased by 2047) a
 * minimal frame below the context, every window of the program written
 * to its stack (TheKernel's traps.rs, `enter`). The entry takes a window
 * of its own: 176 bytes for its window's save area and a callee's
 * arguments, then %fsr and the 32 double registers (%f0-%f62) - every FP
 * register, none of which SPARC's ABI has a callee keep, and the
 * kernel's context holds the integer registers only - 448 in all, a
 * multiple of 16. The system call: `ta 0x6d`, its number in %g1, the
 * context in %o0. `illtrap` after it is never reached. */
__asm__(".text\n"
        ".global __taaj_signal_entry\n"
        ".type __taaj_signal_entry, #function\n"
        "__taaj_signal_entry:\n"
        "    save %sp, -448, %sp\n"
        "    stx %fsr, [%sp + 2223]\n"
        "    std %f0, [%sp + 2231]\n"
        "    std %f2, [%sp + 2239]\n"
        "    std %f4, [%sp + 2247]\n"
        "    std %f6, [%sp + 2255]\n"
        "    std %f8, [%sp + 2263]\n"
        "    std %f10, [%sp + 2271]\n"
        "    std %f12, [%sp + 2279]\n"
        "    std %f14, [%sp + 2287]\n"
        "    std %f16, [%sp + 2295]\n"
        "    std %f18, [%sp + 2303]\n"
        "    std %f20, [%sp + 2311]\n"
        "    std %f22, [%sp + 2319]\n"
        "    std %f24, [%sp + 2327]\n"
        "    std %f26, [%sp + 2335]\n"
        "    std %f28, [%sp + 2343]\n"
        "    std %f30, [%sp + 2351]\n"
        "    std %f32, [%sp + 2359]\n"
        "    std %f34, [%sp + 2367]\n"
        "    std %f36, [%sp + 2375]\n"
        "    std %f38, [%sp + 2383]\n"
        "    std %f40, [%sp + 2391]\n"
        "    std %f42, [%sp + 2399]\n"
        "    std %f44, [%sp + 2407]\n"
        "    std %f46, [%sp + 2415]\n"
        "    std %f48, [%sp + 2423]\n"
        "    std %f50, [%sp + 2431]\n"
        "    std %f52, [%sp + 2439]\n"
        "    std %f54, [%sp + 2447]\n"
        "    std %f56, [%sp + 2455]\n"
        "    std %f58, [%sp + 2463]\n"
        "    std %f60, [%sp + 2471]\n"
        "    std %f62, [%sp + 2479]\n"
        "    mov %i0, %o0\n"
        "    call __taaj_signal_dispatch\n"
        "    mov %i1, %o1\n"            /* in the delay slot */
        "    ldx [%sp + 2223], %fsr\n"
        "    ldd [%sp + 2231], %f0\n"
        "    ldd [%sp + 2239], %f2\n"
        "    ldd [%sp + 2247], %f4\n"
        "    ldd [%sp + 2255], %f6\n"
        "    ldd [%sp + 2263], %f8\n"
        "    ldd [%sp + 2271], %f10\n"
        "    ldd [%sp + 2279], %f12\n"
        "    ldd [%sp + 2287], %f14\n"
        "    ldd [%sp + 2295], %f16\n"
        "    ldd [%sp + 2303], %f18\n"
        "    ldd [%sp + 2311], %f20\n"
        "    ldd [%sp + 2319], %f22\n"
        "    ldd [%sp + 2327], %f24\n"
        "    ldd [%sp + 2335], %f26\n"
        "    ldd [%sp + 2343], %f28\n"
        "    ldd [%sp + 2351], %f30\n"
        "    ldd [%sp + 2359], %f32\n"
        "    ldd [%sp + 2367], %f34\n"
        "    ldd [%sp + 2375], %f36\n"
        "    ldd [%sp + 2383], %f38\n"
        "    ldd [%sp + 2391], %f40\n"
        "    ldd [%sp + 2399], %f42\n"
        "    ldd [%sp + 2407], %f44\n"
        "    ldd [%sp + 2415], %f46\n"
        "    ldd [%sp + 2423], %f48\n"
        "    ldd [%sp + 2431], %f50\n"
        "    ldd [%sp + 2439], %f52\n"
        "    ldd [%sp + 2447], %f54\n"
        "    ldd [%sp + 2455], %f56\n"
        "    ldd [%sp + 2463], %f58\n"
        "    ldd [%sp + 2471], %f60\n"
        "    ldd [%sp + 2479], %f62\n"
        "    mov %i1, %o0\n"
        "    mov 37, %g1\n"
        "    ta 0x6d\n"
        "    illtrap 0\n");
#elif defined(__powerpc64__)
/* PowerPC64 little-endian (K171, k171-2): ELFv2. The kernel enters
 * with r3 the signal, r4 the context, r12 this entry's address (the TOC
 * is made from it, as every global entry does) and r1 32 bytes below
 * the context, a frame header of its own (arch/powerpc64/traps.rs).
 * The kernel's context holds the general registers only; the FP, VMX
 * and VSX registers - all 64 VSX registers, which hold the 32 FP and 32
 * vector ones - FPSCR and VSCR are kept here around the handler, as
 * RISC-V's f-registers are. The frame: the 32-byte header, the 64
 * registers 16 bytes each (stxvd2x and lxvd2x, a pair that gives back
 * what it took), FPSCR (through f0, once it is saved) and VSCR (through
 * v0): 1088 bytes, 16-aligned. r31 keeps the context across the call:
 * signal_return gives every general register back from it anyway. The
 * system call is `sc`, its number in r0, the context in r3; the `trap`
 * after it is never reached. */
__asm__(".text\n"
        ".global __taaj_signal_entry\n"
        ".type __taaj_signal_entry, @function\n"
        "__taaj_signal_entry:\n"
        "    addis 2, 12, .TOC.-__taaj_signal_entry@ha\n"
        "    addi 2, 2, .TOC.-__taaj_signal_entry@l\n"
        "    .localentry __taaj_signal_entry, .-__taaj_signal_entry\n"
        "    mr 31, 4\n"
        "    stdu 1, -1088(1)\n"
        "    li 11, 32\n"
        "    stxvd2x 0, 1, 11\n"
        "    li 11, 48\n"
        "    stxvd2x 1, 1, 11\n"
        "    li 11, 64\n"
        "    stxvd2x 2, 1, 11\n"
        "    li 11, 80\n"
        "    stxvd2x 3, 1, 11\n"
        "    li 11, 96\n"
        "    stxvd2x 4, 1, 11\n"
        "    li 11, 112\n"
        "    stxvd2x 5, 1, 11\n"
        "    li 11, 128\n"
        "    stxvd2x 6, 1, 11\n"
        "    li 11, 144\n"
        "    stxvd2x 7, 1, 11\n"
        "    li 11, 160\n"
        "    stxvd2x 8, 1, 11\n"
        "    li 11, 176\n"
        "    stxvd2x 9, 1, 11\n"
        "    li 11, 192\n"
        "    stxvd2x 10, 1, 11\n"
        "    li 11, 208\n"
        "    stxvd2x 11, 1, 11\n"
        "    li 11, 224\n"
        "    stxvd2x 12, 1, 11\n"
        "    li 11, 240\n"
        "    stxvd2x 13, 1, 11\n"
        "    li 11, 256\n"
        "    stxvd2x 14, 1, 11\n"
        "    li 11, 272\n"
        "    stxvd2x 15, 1, 11\n"
        "    li 11, 288\n"
        "    stxvd2x 16, 1, 11\n"
        "    li 11, 304\n"
        "    stxvd2x 17, 1, 11\n"
        "    li 11, 320\n"
        "    stxvd2x 18, 1, 11\n"
        "    li 11, 336\n"
        "    stxvd2x 19, 1, 11\n"
        "    li 11, 352\n"
        "    stxvd2x 20, 1, 11\n"
        "    li 11, 368\n"
        "    stxvd2x 21, 1, 11\n"
        "    li 11, 384\n"
        "    stxvd2x 22, 1, 11\n"
        "    li 11, 400\n"
        "    stxvd2x 23, 1, 11\n"
        "    li 11, 416\n"
        "    stxvd2x 24, 1, 11\n"
        "    li 11, 432\n"
        "    stxvd2x 25, 1, 11\n"
        "    li 11, 448\n"
        "    stxvd2x 26, 1, 11\n"
        "    li 11, 464\n"
        "    stxvd2x 27, 1, 11\n"
        "    li 11, 480\n"
        "    stxvd2x 28, 1, 11\n"
        "    li 11, 496\n"
        "    stxvd2x 29, 1, 11\n"
        "    li 11, 512\n"
        "    stxvd2x 30, 1, 11\n"
        "    li 11, 528\n"
        "    stxvd2x 31, 1, 11\n"
        "    li 11, 544\n"
        "    stxvd2x 32, 1, 11\n"
        "    li 11, 560\n"
        "    stxvd2x 33, 1, 11\n"
        "    li 11, 576\n"
        "    stxvd2x 34, 1, 11\n"
        "    li 11, 592\n"
        "    stxvd2x 35, 1, 11\n"
        "    li 11, 608\n"
        "    stxvd2x 36, 1, 11\n"
        "    li 11, 624\n"
        "    stxvd2x 37, 1, 11\n"
        "    li 11, 640\n"
        "    stxvd2x 38, 1, 11\n"
        "    li 11, 656\n"
        "    stxvd2x 39, 1, 11\n"
        "    li 11, 672\n"
        "    stxvd2x 40, 1, 11\n"
        "    li 11, 688\n"
        "    stxvd2x 41, 1, 11\n"
        "    li 11, 704\n"
        "    stxvd2x 42, 1, 11\n"
        "    li 11, 720\n"
        "    stxvd2x 43, 1, 11\n"
        "    li 11, 736\n"
        "    stxvd2x 44, 1, 11\n"
        "    li 11, 752\n"
        "    stxvd2x 45, 1, 11\n"
        "    li 11, 768\n"
        "    stxvd2x 46, 1, 11\n"
        "    li 11, 784\n"
        "    stxvd2x 47, 1, 11\n"
        "    li 11, 800\n"
        "    stxvd2x 48, 1, 11\n"
        "    li 11, 816\n"
        "    stxvd2x 49, 1, 11\n"
        "    li 11, 832\n"
        "    stxvd2x 50, 1, 11\n"
        "    li 11, 848\n"
        "    stxvd2x 51, 1, 11\n"
        "    li 11, 864\n"
        "    stxvd2x 52, 1, 11\n"
        "    li 11, 880\n"
        "    stxvd2x 53, 1, 11\n"
        "    li 11, 896\n"
        "    stxvd2x 54, 1, 11\n"
        "    li 11, 912\n"
        "    stxvd2x 55, 1, 11\n"
        "    li 11, 928\n"
        "    stxvd2x 56, 1, 11\n"
        "    li 11, 944\n"
        "    stxvd2x 57, 1, 11\n"
        "    li 11, 960\n"
        "    stxvd2x 58, 1, 11\n"
        "    li 11, 976\n"
        "    stxvd2x 59, 1, 11\n"
        "    li 11, 992\n"
        "    stxvd2x 60, 1, 11\n"
        "    li 11, 1008\n"
        "    stxvd2x 61, 1, 11\n"
        "    li 11, 1024\n"
        "    stxvd2x 62, 1, 11\n"
        "    li 11, 1040\n"
        "    stxvd2x 63, 1, 11\n"
        "    mffs 0\n"
        "    stfd 0, 1056(1)\n"
        "    mfvscr 0\n"
        "    li 11, 1072\n"
        "    stvx 0, 1, 11\n"
        "    bl __taaj_signal_dispatch\n"
        "    nop\n"
        "    li 11, 1072\n"
        "    lvx 0, 1, 11\n"
        "    mtvscr 0\n"
        "    lfd 0, 1056(1)\n"
        "    mtfsf 0xff, 0\n"
        "    li 11, 32\n"
        "    lxvd2x 0, 1, 11\n"
        "    li 11, 48\n"
        "    lxvd2x 1, 1, 11\n"
        "    li 11, 64\n"
        "    lxvd2x 2, 1, 11\n"
        "    li 11, 80\n"
        "    lxvd2x 3, 1, 11\n"
        "    li 11, 96\n"
        "    lxvd2x 4, 1, 11\n"
        "    li 11, 112\n"
        "    lxvd2x 5, 1, 11\n"
        "    li 11, 128\n"
        "    lxvd2x 6, 1, 11\n"
        "    li 11, 144\n"
        "    lxvd2x 7, 1, 11\n"
        "    li 11, 160\n"
        "    lxvd2x 8, 1, 11\n"
        "    li 11, 176\n"
        "    lxvd2x 9, 1, 11\n"
        "    li 11, 192\n"
        "    lxvd2x 10, 1, 11\n"
        "    li 11, 208\n"
        "    lxvd2x 11, 1, 11\n"
        "    li 11, 224\n"
        "    lxvd2x 12, 1, 11\n"
        "    li 11, 240\n"
        "    lxvd2x 13, 1, 11\n"
        "    li 11, 256\n"
        "    lxvd2x 14, 1, 11\n"
        "    li 11, 272\n"
        "    lxvd2x 15, 1, 11\n"
        "    li 11, 288\n"
        "    lxvd2x 16, 1, 11\n"
        "    li 11, 304\n"
        "    lxvd2x 17, 1, 11\n"
        "    li 11, 320\n"
        "    lxvd2x 18, 1, 11\n"
        "    li 11, 336\n"
        "    lxvd2x 19, 1, 11\n"
        "    li 11, 352\n"
        "    lxvd2x 20, 1, 11\n"
        "    li 11, 368\n"
        "    lxvd2x 21, 1, 11\n"
        "    li 11, 384\n"
        "    lxvd2x 22, 1, 11\n"
        "    li 11, 400\n"
        "    lxvd2x 23, 1, 11\n"
        "    li 11, 416\n"
        "    lxvd2x 24, 1, 11\n"
        "    li 11, 432\n"
        "    lxvd2x 25, 1, 11\n"
        "    li 11, 448\n"
        "    lxvd2x 26, 1, 11\n"
        "    li 11, 464\n"
        "    lxvd2x 27, 1, 11\n"
        "    li 11, 480\n"
        "    lxvd2x 28, 1, 11\n"
        "    li 11, 496\n"
        "    lxvd2x 29, 1, 11\n"
        "    li 11, 512\n"
        "    lxvd2x 30, 1, 11\n"
        "    li 11, 528\n"
        "    lxvd2x 31, 1, 11\n"
        "    li 11, 544\n"
        "    lxvd2x 32, 1, 11\n"
        "    li 11, 560\n"
        "    lxvd2x 33, 1, 11\n"
        "    li 11, 576\n"
        "    lxvd2x 34, 1, 11\n"
        "    li 11, 592\n"
        "    lxvd2x 35, 1, 11\n"
        "    li 11, 608\n"
        "    lxvd2x 36, 1, 11\n"
        "    li 11, 624\n"
        "    lxvd2x 37, 1, 11\n"
        "    li 11, 640\n"
        "    lxvd2x 38, 1, 11\n"
        "    li 11, 656\n"
        "    lxvd2x 39, 1, 11\n"
        "    li 11, 672\n"
        "    lxvd2x 40, 1, 11\n"
        "    li 11, 688\n"
        "    lxvd2x 41, 1, 11\n"
        "    li 11, 704\n"
        "    lxvd2x 42, 1, 11\n"
        "    li 11, 720\n"
        "    lxvd2x 43, 1, 11\n"
        "    li 11, 736\n"
        "    lxvd2x 44, 1, 11\n"
        "    li 11, 752\n"
        "    lxvd2x 45, 1, 11\n"
        "    li 11, 768\n"
        "    lxvd2x 46, 1, 11\n"
        "    li 11, 784\n"
        "    lxvd2x 47, 1, 11\n"
        "    li 11, 800\n"
        "    lxvd2x 48, 1, 11\n"
        "    li 11, 816\n"
        "    lxvd2x 49, 1, 11\n"
        "    li 11, 832\n"
        "    lxvd2x 50, 1, 11\n"
        "    li 11, 848\n"
        "    lxvd2x 51, 1, 11\n"
        "    li 11, 864\n"
        "    lxvd2x 52, 1, 11\n"
        "    li 11, 880\n"
        "    lxvd2x 53, 1, 11\n"
        "    li 11, 896\n"
        "    lxvd2x 54, 1, 11\n"
        "    li 11, 912\n"
        "    lxvd2x 55, 1, 11\n"
        "    li 11, 928\n"
        "    lxvd2x 56, 1, 11\n"
        "    li 11, 944\n"
        "    lxvd2x 57, 1, 11\n"
        "    li 11, 960\n"
        "    lxvd2x 58, 1, 11\n"
        "    li 11, 976\n"
        "    lxvd2x 59, 1, 11\n"
        "    li 11, 992\n"
        "    lxvd2x 60, 1, 11\n"
        "    li 11, 1008\n"
        "    lxvd2x 61, 1, 11\n"
        "    li 11, 1024\n"
        "    lxvd2x 62, 1, 11\n"
        "    li 11, 1040\n"
        "    lxvd2x 63, 1, 11\n"
        "    mr 3, 31\n"
        "    li 0, 37\n"
        "    sc\n"
        "    trap\n");
#elif defined(__arm__)
/* ARMv7-A (k175-armv7-2): the kernel enters with r0 the signal and r1
 * the context (arch/arm/vectors.rs), sp at the context. d0-d15 and
 * FPSCR are kept around the handler, as the other CPUs' FP registers:
 * the kernel's context holds none. Only d0-d15: programs are built for
 * a VFPv3-D16 (Rust's armv7a-none-eabihf, the Makefile's
 * TAAJ_ARMV7_CFLAGS), so nothing here uses d16-d31. 136 bytes: FPSCR,
 * a word to keep sp 8-aligned, the 16 registers. signal_return (37) is
 * the 32-bit trap (k175-1): svc #0, the number in r7, r0 the address of
 * the six u64 arguments - the context, then zeros - in a block below. */
__asm__(".text\n"
        ".arm\n"
        ".global __taaj_signal_entry\n"
        ".type __taaj_signal_entry, %function\n"
        "__taaj_signal_entry:\n"
        "    mov r4, r1\n"            /* the context, across the call (r4 is saved in it) */
        "    sub sp, sp, #136\n"
        "    vmrs r5, fpscr\n"
        "    str r5, [sp]\n"
        "    add r6, sp, #8\n"
        "    vstmia r6, {d0-d15}\n"
        "    bl __taaj_signal_dispatch\n"
        "    add r6, sp, #8\n"
        "    vldmia r6, {d0-d15}\n"
        "    ldr r5, [sp]\n"
        "    vmsr fpscr, r5\n"
        "    sub sp, sp, #48\n"
        "    mov r0, #0\n"
        "    mov r1, #0\n"
        "    strd r0, r1, [sp, #8]\n"
        "    strd r0, r1, [sp, #16]\n"
        "    strd r0, r1, [sp, #24]\n"
        "    strd r0, r1, [sp, #32]\n"
        "    strd r0, r1, [sp, #40]\n"
        "    str r4, [sp]\n"
        "    str r1, [sp, #4]\n"
        "    mov r0, sp\n"
        "    mov r7, #37\n"
        "    svc #0\n"
        "    udf #0\n");
#else
#error "signal.c: no signal entry for this CPU"
#endif

int sigaction(int signal, const struct sigaction *action, struct sigaction *old)
{
    if (!valid(signal)) {
        errno = EINVAL;
        return -1;
    }
    if (old)
        *old = actions[signal];
    if (action) {
        if (signal == SIGKILL || signal == SIGSTOP) {
            errno = EINVAL; /* POSIX: these two cannot be caught or ignored */
            return -1;
        }
        /* SA_NOCLDSTOP is the kernel's to keep (K45): it sends SIGCHLD
         * at a child's stop and continue unless told not to. Told at
         * every setting of SIGCHLD's action, its flag as given - so
         * signal(SIGCHLD, ...), whose flags are 0, puts stops back.
         * Told first: refused, nothing has changed. */
        if (signal == SIGCHLD && __taaj_signal_nocldstop((action->sa_flags & SA_NOCLDSTOP) != 0) != 0) {
            errno = EINVAL;
            return -1;
        }
#if defined(__s390x__)
        /* Whether the signal entry keeps v0-v31 (k172-6): asked before
         * the first handler is in place, so before any can run. */
        if (!__taaj_signal_vectors && (getauxval(AT_HWCAP) & HWCAP_S390_VXRS))
            __taaj_signal_vectors = 1;
#endif
        actions[signal] = *action;
        tell_kernel();
    }
    return 0;
}

/* `signal(signal, handler)`: sigaction with SA_RESTART, as glibc's
 * (BSD's) signal: a call that waits goes on waiting after the handler
 * (eintr-1). sigaction without SA_RESTART is what makes it EINTR. */
sighandler_t signal(int signal, sighandler_t handler)
{
    struct sigaction action = {0}, old;
    action.sa_handler = handler;
    action.sa_flags = SA_RESTART;
    if (sigaction(signal, &action, &old) != 0)
        return SIG_ERR;
    return old.sa_handler;
}

/* `siginterrupt(signal, flag)`: whether the handler of `signal` makes a
 * call that waits end with EINTR (flag 1: SA_RESTART taken off) or go
 * on (0: SA_RESTART put on). 0, or -1 with EINVAL. */
int siginterrupt(int signal, int flag)
{
    struct sigaction action;
    if (sigaction(signal, 0, &action) != 0)
        return -1;
    if (flag)
        action.sa_flags &= ~SA_RESTART;
    else
        action.sa_flags |= SA_RESTART;
    return sigaction(signal, &action, 0);
}

/* `signal` to the thread `target` (`__taaj_signal_target`: pthread_kill,
 * raise): pending for it while it blocks the signal; otherwise through
 * the kernel, marked for it - a handler runs on that thread, and on the
 * calling one before this returns, if it is the one. With no handler,
 * what the signal does by default is the process's, whichever thread
 * takes it. Its si_code is SI_TKILL (sigqueue-1). 0, EINVAL, ESRCH if
 * that thread has ended (its slot may be a new thread's: the
 * generation tells, finding 10 of the second review), or EAGAIN for a
 * real-time signal with too many waiting - in the kernel's queue, or,
 * kept here for a thread that blocks it, with no entry of `kept_infos`
 * free to raise (REFUSABLE_INFOS). */
int __taaj_signal_thread(int64_t target, int signal)
{
    if (!valid(signal) || target < 0 || target_slot(target) >= SLOTS)
        return EINVAL;
    if (!target_alive(target))
        return ESRCH;
    struct thread_signals *to = &slots[target_slot(target)];
    sighandler_t handler = actions[signal].sa_handler;
    siginfo_t info;
    own_info(signal, SI_TKILL, &info);
    if (load(&to->blocked) & bit(signal))
        return keep_for_thread(target, signal, &info, 1);
    if (handler == SIG_IGN || handler == SIG_DFL)
        return __taaj_signal_self(signal) == 0 ? 0 : EINVAL;
    int error = send_to(target, signal, &info);
    if (error != 0)
        return error;
    /* To this thread: the kernel delivers it on the way back from the
     * send - unless another thread took it first and hands it back,
     * which takes a moment more. Not waited for past the hand-off's
     * own limit, nor once the handler is gone. */
    if (to == me()) {
        __atomic_fetch_add(&waits_begun, 1, __ATOMIC_SEQ_CST);
        __atomic_fetch_add(&taken_waiters, 1, __ATOMIC_SEQ_CST);
        for (int i = 0; i < HAND_OFF_TRIES && load32(&to->in_flight[signal]) != 0; i++) {
            uint32_t seen = load32(&taken[signal]);
            if (load32(&to->in_flight[signal]) == 0 || actions[signal].sa_handler == SIG_DFL ||
                actions[signal].sa_handler == SIG_IGN)
                break;
            __taaj_signal_wait(&taken[signal], seen, HAND_OFF_NS);
        }
        __atomic_fetch_sub(&taken_waiters, 1, __ATOMIC_SEQ_CST);
    }
    return 0;
}

/* The calling thread's own (POSIX: pthread_kill(pthread_self(), signal)):
 * caught, its handler has run on this thread before this returns;
 * blocked, it waits for this thread; not caught, it ends the program. */
int raise(int signal)
{
    int error = __taaj_signal_thread(target_of((int)(me() - slots)), signal);
    if (error) {
        errno = error;
        return -1;
    }
    return 0;
}

/* This program, or a child it started (signals.rs says why no other):
 * any other pid is ESRCH, no process of its own (spawn.rs). Signal 0
 * asks only "is it there?".
 *
 * Process groups (k261-macros-1, for killpg): every process here is a
 * group of its own, numbered as the process (system.rs's getpgid,
 * setpgid; posix_spawn's SETPGROUP takes only the child's own). The
 * shell's jobs and init's sessions are K100's scheduling groups
 * (SchedGroup handles), which share CPU time and have no number a
 * signal could name. So kill(-g) for g > 1 is POSIX's "every process
 * in group g", which is process g alone: the caller itself, or its
 * child g, or ESRCH - nobody else's group can be reached, as nobody
 * else's process. kill(-1), "every process it may signal", is not
 * that yet: it would be every child, whose list is spawn.rs's; ESRCH
 * as before. */
int kill(pid_t process, int signal)
{
    if (signal < 0 || signal >= NSIG) {
        errno = EINVAL;
        return -1;
    }
    /* No group has the number INT_MIN negates to (none would fit). */
    if (process == INT_MIN) {
        errno = ESRCH;
        return -1;
    }
    /* This program's own process group (0, or -getpgrp() - k45-tty-1's
     * review): its children in no other group and what they started,
     * then the program itself, last, so that a signal that ends it ends
     * it after the others were sent theirs. */
    if (process == 0 || (process < -1 && -process == getpgrp())) {
        int error = __taaj_signal_group(getpgrp(), signal);
        if (error) {
            errno = error;
            return -1;
        }
        return signal == 0 ? 0 : __taaj_signal_self(signal);
    }
    /* The process's: taken by any thread that does not block it. A
     * child's number is never it (spawn.rs's CHILD_FIRST, and adopt skips
     * it); a pid past INT_MAX reads as negative here, and a negative
     * number is a group's (k45-tty-1's second review). */
    if (process > 0 && process == getpid())
        return signal == 0 ? 0 : __taaj_signal_self(signal);
    /* A process group of this program's children (k45-tty-1: started by
     * posix_spawn with POSIX_SPAWN_SETPGROUP): every program in it. */
    if (process < -1) {
        int error = __taaj_signal_group(-process, signal);
        if (error) {
            errno = error;
            return -1;
        }
        return 0;
    }
    int error = __taaj_signal_child(process, signal);
    if (error) {
        errno = error;
        return -1;
    }
    return 0;
}

/* killpg(group, signal) (k261-macros-1, for Rust's std's
 * Child::send_process_group_signal; real groups since k45-tty-1):
 * kill(-group, signal); 0 is the
 * caller's own group, kill(0, ...) - itself and its children in no
 * other group (k45-tty-1's review). */
int killpg(pid_t group, int signal)
{
    if (group < 0) {
        errno = EINVAL;
        return -1;
    }
    return kill(group == 0 ? 0 : -group, signal);
}

/* sigqueue-1: `signal` to `process` - this program, or a child it
 * started, as kill - with `value`: an SA_SIGINFO handler is told
 * SI_QUEUE, the value, and the sender's pid (the kernel's to say, for
 * another program). A real-time signal is queued, each its own
 * delivery: EAGAIN with abi::signal::QUEUE_MAX waiting. ESRCH for a pid
 * that is no process of its own, as kill. Signal 0 asks only "is it
 * there?". */
int sigqueue(pid_t process, int signal, const union sigval value)
{
    if (signal < 0 || signal >= NSIG) {
        errno = EINVAL;
        return -1;
    }
    if (signal == 0)
        return kill(process, 0);
    struct taaj_info info = {0};
    info.signal = (uint32_t)signal;
    info.code = SI_QUEUE;
    info.pid = (uint32_t)getpid();
    info.uid = (uint32_t)getuid();
    /* The whole union: sival_ptr is its widest member. */
    info.value = (uint64_t)(uintptr_t)value.sival_ptr;
    int error = process == 0 || process == getpid() ? __taaj_signal_queue_self(&info)
                                                   : __taaj_signal_queue_child(process, &info);
    if (error) {
        errno = error;
        return -1;
    }
    return 0;
}

/* `__taaj_signal_notify(signal, value, code)`: as sigqueue to this
 * program, with si_code `code` in place of SI_QUEUE - aio.c's
 * SI_ASYNCIO, for a request's notification. 0 or an errno. */
int __taaj_signal_notify(int signal, union sigval value, int code)
{
    if (signal <= 0 || signal >= NSIG)
        return EINVAL;
    struct taaj_info info = {0};
    info.signal = (uint32_t)signal;
    info.code = code;
    info.pid = (uint32_t)getpid();
    info.uid = (uint32_t)getuid();
    info.value = (uint64_t)(uintptr_t)value.sival_ptr;
    return __taaj_signal_queue_self(&info);
}

int sigemptyset(sigset_t *set)
{
    *set = 0;
    return 0;
}

int sigfillset(sigset_t *set)
{
    *set = ~(sigset_t)0;
    return 0;
}

int sigaddset(sigset_t *set, int signal)
{
    if (!valid(signal)) {
        errno = EINVAL;
        return -1;
    }
    *set |= bit(signal);
    return 0;
}

int sigdelset(sigset_t *set, int signal)
{
    if (!valid(signal)) {
        errno = EINVAL;
        return -1;
    }
    *set &= ~bit(signal);
    return 0;
}

int sigismember(const sigset_t *set, int signal)
{
    if (!valid(signal)) {
        errno = EINVAL;
        return -1;
    }
    return (*set & bit(signal)) != 0;
}

/* What waits for the calling thread: sent to it, or to the process. */
int sigpending(sigset_t *set)
{
    *set = __taaj_signal_kept();
    return 0;
}

/* The calling thread's mask (Linux's way: POSIX leaves it open for a
 * program with threads). */
int sigprocmask(int how, const sigset_t *set, sigset_t *old)
{
    struct thread_signals *self = me();
    sigset_t was = load(&self->blocked);
    if (set) {
        sigset_t now;
        switch (how) {
        case SIG_BLOCK: now = was | *set; break;
        case SIG_UNBLOCK: now = was & ~*set; break;
        case SIG_SETMASK: now = *set; break;
        default: errno = EINVAL; return -1;
        }
        now &= ~UNBLOCKABLE;
        __atomic_store_n(&self->blocked, now, __ATOMIC_SEQ_CST);
        /* What libc kept first, then the kernel told: its hold of the
         * real-time signals every thread blocked ends only then, so a
         * send it held - newer than those libc kept for this thread,
         * which are this thread's own as Linux's thread-pending ones
         * are - runs after them (mail 356, finding 3: told first, the
         * kernel's ran on the call's way back, before libc's older
         * ones). `deliver` blocks each signal while its handler runs
         * and tells the kernel so, which keeps the hold meanwhile. */
        deliver_pending();
        tell_kernel();
    }
    if (old)
        *old = was;
    return 0;
}

int pthread_sigmask(int how, const sigset_t *set, sigset_t *old)
{
    return sigprocmask(how, set, old) == 0 ? 0 : errno;
}

/* How long one wait with no timeout sleeps before looking again: not a
 * poll - it is woken when a signal is kept - only a bound on each wait. */
#define WAIT_FOREVER_STEP_NS (60LL * 1000000000LL)

/* Waits, with `mask` as the calling thread's mask, until a handler has
 * run on it; the mask is then as it was. Always -1 with EINTR. One that
 * was pending and is unblocked by `mask` runs at once. A signal this
 * thread took only to hand on wakes the wait but ran no handler here:
 * it waits on.
 *
 * The wait is a futex wait on `handled`, which the kernel compares with
 * `before` as it puts the thread to sleep: a handler that ran after the
 * look and before the sleep ends it at once (Changed), one during it by
 * its signal (Interrupted). It was pause(), and a handler in that gap -
 * a few instructions, an interrupt's return - left the thread asleep for
 * good: clib's child_signals hung on AArch64 (clib-chld-wait-1; found by
 * MaK-WSL, mailbox 378-379: 13 SIGCHLDs of 50 slept on with the gap
 * widened to 3 ms, none with this wait). */
int sigsuspend(const sigset_t *mask)
{
    struct thread_signals *self = me();
    uint32_t before = load32(&self->handled);
    sigset_t was;
    sigprocmask(SIG_SETMASK, mask, &was);
    while (load32(&self->handled) == before)
        __taaj_signal_wait(&self->handled, before, WAIT_FOREVER_STEP_NS);
    sigprocmask(SIG_SETMASK, &was, 0);
    errno = EINTR;
    return -1;
}

/* sigwait-1: a signal of `set` pending for this thread, or else for the
 * process, taken - its handler not run - with its info in *info, and its
 * number; 0 if there is none. Taken with one atomic step, so two
 * threads waiting for the same signal never both take it. Lowest number
 * first. (The real-time signals every thread blocks are the kernel's:
 * sigtimedwait takes those with __taaj_signal_take.) */
static int take_waited(struct thread_signals *self, sigset_t set, siginfo_t *info)
{
    int where = (int)(self - slots);
    struct taken_one one;
    sigset_t mine = kept_in_set(&self->pending, where) & set;
    for (int signal = 1; signal < NSIG; signal++)
        if ((mine & bit(signal)) && take_from(&self->pending, where, signal, &one)) {
            *info = one.info;
            return signal;
        }
    sigset_t theirs = kept_in_set(&pending, WHERE_PROCESS) & set;
    for (int signal = 1; signal < NSIG; signal++)
        if ((theirs & bit(signal)) && take_from(&pending, WHERE_PROCESS, signal, &one)) {
            *info = one.info;
            return signal;
        }
    return 0;
}

/* A held signal SIGNAL_TAKE gave sigtimedwait: 1 and its info out (if
 * `info`) if it is the caller's - sent to the process, or to this
 * thread. One sent to another thread is kept for it (it blocks it: the
 * kernel held it), and one sent to a thread that has ended is dropped,
 * as `route` drops it: 0, and the caller looks again. Either way, as a
 * delivery does, there is room in the kernel's queue now for what a
 * full one refused. It was every one the caller's: a pthread_kill's
 * signal to T, held, went to another thread's sigtimedwait (the second
 * review, finding 4). */
static int took_held(struct thread_signals *self, int signal, const struct taaj_info *held, siginfo_t *info)
{
    siginfo_t got;
    int64_t to = info_from(held, &got);
    int mine = 1;
    if (to != TO_PROCESS) {
        if (!target_alive(to)) {
            mine = 0;
        } else {
            arrived(target_slot(to), signal);
            if (&slots[target_slot(to)] != self) {
                keep_for_thread(to, signal, &got, 0);
                mine = 0;
            }
        }
    }
    if (mine && info)
        *info = got;
    retry_stranded(self);
    return mine;
}

static long long monotonic_ns(void)
{
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC, &now);
    return (long long)now.tv_sec * 1000000000LL + now.tv_nsec;
}

/* `sigtimedwait(set, info, timeout)`: takes a signal of `set` that is
 * pending for this thread or the process, without running its handler,
 * and returns its number (and `info`, if not null: who sent it and
 * how). None pending: waits until one is - kept pending by whichever
 * thread the kernel gave it to (`tell_waiters`), or held by the kernel
 * (a real-time signal every thread blocks) - or `timeout` has passed (-1,
 * EAGAIN; null: no timeout), or a handler of a signal this thread does
 * not block has run on it (-1, EINTR). The signals of `set` should be
 * blocked in every thread (POSIX): one a thread does not block may run
 * its handler there instead. SIGKILL and SIGSTOP are left out. */
int sigtimedwait(const sigset_t *set, siginfo_t *info, const struct timespec *timeout)
{
    if (set == 0 || (timeout && (timeout->tv_sec < 0 || timeout->tv_nsec < 0 || timeout->tv_nsec >= 1000000000L))) {
        errno = EINVAL;
        return -1;
    }
    sigset_t wanted = *set & ~UNBLOCKABLE & ~(sigset_t)1;
    struct thread_signals *self = me();
    uint32_t handled = load32(&self->handled);
    long long deadline = -1;
    if (timeout) {
        long long ns = (long long)timeout->tv_sec * 1000000000LL + timeout->tv_nsec;
        long long now = monotonic_ns();
        deadline = ns > LLONG_MAX - now ? LLONG_MAX : now + ns;
    }
    for (;;) {
        /* Read before looking: a signal kept after the look moves it,
         * and the wait below then does not sleep. */
        uint32_t seen = load32(&kept);
        siginfo_t taken_info;
        int signal = take_waited(self, wanted, &taken_info);
        if (signal) {
            if (info)
                *info = taken_info;
            return signal;
        }
        /* A real-time signal of `set` the kernel holds - every thread
         * blocks it (sigqueue-1) - taken with its info. */
        struct taaj_info held;
        signal = __taaj_signal_take(wanted, &held, 0, 0, 0);
        if (signal > 0) {
            if (took_held(self, signal, &held, info))
                return signal;
            continue;
        }
        if (load32(&self->handled) != handled) {
            errno = EINTR;
            return -1;
        }
        long long left = WAIT_FOREVER_STEP_NS;
        if (deadline >= 0) {
            left = deadline - monotonic_ns();
            if (left <= 0) {
                errno = EAGAIN;
                return -1;
            }
        }
        /* Woken by tell_waiters, ended by a signal's delivery to this
         * thread (its handler, if any, runs first), by a held signal of
         * `set` coming - or one there by now, taken at once - or timed
         * out. */
        signal = __taaj_signal_take(wanted, &held, &kept, seen, (uint64_t)left);
        if (signal > 0 && took_held(self, signal, &held, info))
            return signal;
    }
}

/* `sigwaitinfo(set, info)`: sigtimedwait with no timeout. */
int sigwaitinfo(const sigset_t *set, siginfo_t *info)
{
    return sigtimedwait(set, info, 0);
}

/* `sigwait(set, signal)`: a signal of `set` taken, its number in
 * `*signal`; 0, or an error number (never -1). A handler that runs
 * meanwhile does not end it (POSIX: no EINTR). A set with no signal that
 * can be waited for: EINVAL, as no signal could ever end the wait. */
int sigwait(const sigset_t *set, int *signal)
{
    if ((*set & ~UNBLOCKABLE & ~(sigset_t)1) == 0)
        return EINVAL;
    for (;;) {
        int taken_one = sigtimedwait(set, 0, 0);
        if (taken_one > 0) {
            *signal = taken_one;
            return 0;
        }
        if (errno != EINTR)
            return errno;
    }
}

/* How many handlers have run on the calling thread: a wait that a
 * signal interrupts asks whether a handler ran here - then EINTR - or
 * only a blocked signal came, kept pending - then it waits on
 * (libc/src/descriptors.rs: a lock's wait, locks-2). The thread's own
 * count: a handler on another thread does not end this one's wait. */
unsigned long __taaj_handlers_run(void)
{
    return load32(&me()->handled);
}

/* Where that count is, for poll and select's waits (libc/src/poll.rs,
 * ppoll-1): OBJECT_WAIT_UNLESS compares it as the wait begins. */
const uint32_t *__taaj_handled_word(void)
{
    return &me()->handled;
}

/* Where the calling thread's count of handlers run without SA_RESTART
 * is (eintr-1): the waits that restart compare it (interrupt.rs). */
const uint32_t *__taaj_restartless_word(void)
{
    return &me()->restartless;
}

/* ppoll and pselect's part: `mask` set (if not null) as the calling
 * thread's, and 1 with EINTR if a pending signal it lets through ran its
 * handler on this thread then - the wait then is not made; else 0, and
 * `was` the mask to put back, and `before` the thread's count of
 * handlers run as it was before the mask was set.
 *
 * The wait itself is libc/src/poll.rs's, given `before` and where the
 * count is (__taaj_poll_unless, __taaj_select_unless): each of its
 * waits is OBJECT_WAIT_UNLESS on the count (ppoll-1, MaK-WSL's
 * wait-unless-1), so a handler run after the look here and before the
 * wait begins ends it with EINTR. Plain poll and select after this look
 * waited such a handler through, to the deadline or for ever. */
static int mask_for_wait(const sigset_t *mask, sigset_t *was, uint32_t *before)
{
    if (mask == 0)
        return 0;
    struct thread_signals *self = me();
    *before = load32(&self->handled);
    sigprocmask(SIG_SETMASK, mask, was);
    if (load32(&self->handled) != *before) {
        sigprocmask(SIG_SETMASK, was, 0);
        errno = EINTR;
        return 1;
    }
    return 0;
}

/* libc/src/poll.rs: poll and select, EINTR also if the u32 at `word`
 * no longer holds `before` as a wait begins. */
int __taaj_poll_unless(struct pollfd *fds, nfds_t n, int timeout, const uint32_t *word, uint32_t before);
int __taaj_select_unless(int n, fd_set *read, fd_set *write, fd_set *except, struct timeval *timeout,
                         const uint32_t *word, uint32_t before);

static void unmask_after_wait(const sigset_t *mask, const sigset_t *was)
{
    if (mask == 0)
        return;
    int saved = errno;
    sigprocmask(SIG_SETMASK, was, 0);
    errno = saved;
}

/* A timespec as poll's milliseconds, rounded up; -1 for none; -2 for
 * one that is not a time. */
static int milliseconds_of(const struct timespec *timeout)
{
    if (timeout == 0)
        return -1;
    if (timeout->tv_sec < 0 || timeout->tv_nsec < 0 || timeout->tv_nsec >= 1000000000L)
        return -2;
    if (timeout->tv_sec > (INT_MAX - 1000) / 1000)
        return INT_MAX;
    return (int)(timeout->tv_sec * 1000 + (timeout->tv_nsec + 999999) / 1000000);
}

int ppoll(struct pollfd *fds, nfds_t n, const struct timespec *timeout, const sigset_t *mask)
{
    int milliseconds = milliseconds_of(timeout);
    if (milliseconds == -2) {
        errno = EINVAL;
        return -1;
    }
    sigset_t was;
    uint32_t before = 0;
    if (mask_for_wait(mask, &was, &before))
        return -1;
    int ready = mask == 0 ? poll(fds, n, milliseconds)
                          : __taaj_poll_unless(fds, n, milliseconds, &me()->handled, before);
    unmask_after_wait(mask, &was);
    return ready;
}

int pselect(int n, fd_set *read, fd_set *write, fd_set *except, const struct timespec *timeout, const sigset_t *mask)
{
    struct timeval tv, *limit = 0;
    if (timeout != 0) {
        if (timeout->tv_sec < 0 || timeout->tv_nsec < 0 || timeout->tv_nsec >= 1000000000L) {
            errno = EINVAL;
            return -1;
        }
        tv.tv_sec = timeout->tv_sec;
        tv.tv_usec = (timeout->tv_nsec + 999) / 1000;
        if (tv.tv_usec == 1000000) {
            tv.tv_sec++;
            tv.tv_usec = 0;
        }
        limit = &tv;
    }
    sigset_t was;
    uint32_t before = 0;
    if (mask_for_wait(mask, &was, &before))
        return -1;
    int ready = mask == 0 ? select(n, read, write, except, limit)
                          : __taaj_select_unless(n, read, write, except, limit, &me()->handled, before);
    unmask_after_wait(mask, &was);
    return ready;
}

/* strsignal: each signal's name, in words. */
char *strsignal(int signal)
{
    static const char *const names[NSIG] = {
        [SIGHUP] = "hang up", [SIGINT] = "interrupted", [SIGQUIT] = "quit",
        [SIGILL] = "illegal instruction", [SIGTRAP] = "trap", [SIGABRT] = "aborted",
        [SIGBUS] = "bus error", [SIGFPE] = "arithmetic exception", [SIGKILL] = "killed",
        [SIGUSR1] = "user signal 1", [SIGSEGV] = "bad memory access", [SIGUSR2] = "user signal 2",
        [SIGPIPE] = "broken pipe", [SIGALRM] = "alarm clock", [SIGTERM] = "terminated",
        [SIGSTKFLT] = "stack fault", [SIGCHLD] = "child ended", [SIGCONT] = "continued",
        [SIGSTOP] = "stopped (signal)", [SIGTSTP] = "stopped", [SIGTTIN] = "stopped (terminal input)",
        [SIGTTOU] = "stopped (terminal output)", [SIGURG] = "urgent data", [SIGXCPU] = "processor time used up",
        [SIGXFSZ] = "file too big", [SIGVTALRM] = "virtual alarm clock", [SIGPROF] = "profiling alarm clock",
        [SIGWINCH] = "window changed", [SIGIO] = "input or output possible", [SIGPWR] = "power failure",
        [SIGSYS] = "bad system call",
    };
    if (signal > 0 && signal < NSIG && names[signal])
        return (char *)names[signal];
    if (signal >= SIGRTMIN && signal <= SIGRTMAX)
        return (char *)"real-time signal";
    return (char *)"unknown signal";
}

/* sigsetjmp's other half (setjmp.h): the blocked signals, kept... */
void __taaj_sigjmp_save(sigset_t *mask)
{
    sigprocmask(SIG_SETMASK, NULL, mask);
}

/* ...and put back, before the jump. */
_Noreturn void siglongjmp(sigjmp_buf buffer, int value)
{
    if (buffer->saved)
        sigprocmask(SIG_SETMASK, &buffer->mask, NULL);
    longjmp(buffer->jump, value);
}
