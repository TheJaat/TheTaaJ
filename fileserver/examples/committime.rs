//! committime - what one small file's commit costs on the CPU (TheTaaJ
//! J115): on the store `fs` serves from (DiskStore, on fs's cache of 256
//! blocks), over a disk in memory - so a write to the disk costs a copy,
//! and what is timed is TaajFS's and the store's own work: the tree, the
//! checksums, the cache, the free map, the commit record.
//!
//!   cargo run --release --example committime [FILES]
//!
//! For files of 0 B, 100 B (inline in the inode) and 4 KiB (a block of
//! data), made one at a time in a directory of their own, each with its
//! own commit, as `smallfiles` makes them on TheTaaJ: the median and the
//! 90th percentile of a file's time, in µs, for the first files and the
//! last.
//!
//!   FS=1 cargo run --release --example committime [FILES]
//!
//! does each file as `fs` does for a program's open(O_CREAT), write and
//! close: the changes held (`hold`), OPEN's stat, an empty write that
//! makes the file and the stat answered; then the WRITE and the commit of
//! what was held - each part timed apart.
//!
//!   PROFILE=OUT RUSTFLAGS="-C force-frame-pointers=yes" \
//!       cargo run --release --example committime 20000
//!
//! (x86_64 Linux only) PROFILE also samples where the time goes: SIGPROF every
//! 200 µs of CPU, the interrupted instruction and the return addresses up
//! the frame pointers, written to OUT a sample a line ("S rip ret ret
//! ...", hexadecimal) after the program's name and base, for
//! `tools/profile-report.py` to name and count.

use std::time::Instant;

use fileserver::{DiskStore, Store};
use taajfs::cache::Cache;
use taajfs::device::MemDevice;

/// The volume: 32 MiB, as fsbench64-test's disk; more for a long run.
const BLOCKS: u32 = 8192;
/// fs's cache.
const CACHE_BLOCKS: usize = 256;

fn ok<T, E: std::fmt::Debug>(result: Result<T, E>, what: &str) -> T {
    result.unwrap_or_else(|error| panic!("{what}: {error:?}"))
}

/// The median and 90th percentile of `times`, in µs.
fn spread(times: &mut [f64]) -> (f64, f64) {
    times.sort_by(|a, b| a.partial_cmp(b).expect("no NaN"));
    (times[times.len() / 2], times[times.len() * 9 / 10])
}

fn main() {
    let files: usize = std::env::args().nth(1).and_then(|n| n.parse().ok()).unwrap_or(1000);
    let profile = std::env::var("PROFILE").ok();
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    if profile.is_some() {
        sampler::start();
    }
    let blocks = BLOCKS.max((files as u32) * 4);
    if std::env::var("FS").is_ok() {
        as_fs_does(files, blocks);
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        if let Some(out) = profile {
            sampler::stop_and_write(&out);
        }
        return;
    }
    println!("| File | made (µs, median / p90), files 0-100 | files {}-{} |", files - 100, files);
    println!("|---|---|---|");
    for size in [0usize, 100, 4096] {
        let mut device = MemDevice::new(blocks);
        ok(taajfs::volume::format(&mut device, blocks), "format");
        let mut store = ok(DiskStore::mount(Cache::new(device, CACHE_BLOCKS)), "mount");
        ok(store.make_directory("small"), "mkdir small");
        let data = vec![b'x'; size];
        let mut times = Vec::with_capacity(files);
        for n in 0..files {
            let name = format!("small/f{n:05}");
            let start = Instant::now();
            ok(store.write(&name, 0, &data), "write");
            times.push(start.elapsed().as_secs_f64() * 1e6);
        }
        let (first_median, first_p90) = spread(&mut times[..100].to_vec());
        let (last_median, last_p90) = spread(&mut times[files - 100..].to_vec());
        println!("| {size} B | {first_median:.1} / {first_p90:.1} | {last_median:.1} / {last_p90:.1} |");
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    if let Some(out) = profile {
        sampler::stop_and_write(&out);
    }
}

/// Each file as `fs` makes it for open(O_CREAT), write, close (FS=1).
fn as_fs_does(files: usize, blocks: u32) {
    use fileserver::protocol::APPEND;
    println!("| File | OPEN with CREATE (µs, median / p90), last 100 | WRITE and the commit, last 100 |");
    println!("|---|---|---|");
    for size in [0usize, 100, 4096] {
        let mut device = MemDevice::new(blocks);
        ok(taajfs::volume::format(&mut device, blocks), "format");
        let mut store = ok(DiskStore::mount(Cache::new(device, CACHE_BLOCKS)), "mount");
        ok(store.make_directory("small"), "mkdir small");
        let data = vec![b'x'; size];
        let (mut opens, mut writes) = (Vec::with_capacity(files), Vec::with_capacity(files));
        for n in 0..files {
            let name = format!("small/f{n:05}");
            let start = Instant::now();
            store.hold();
            assert!(store.stat(&name).is_err(), "{name} is new");
            ok(store.write(&name, APPEND, &[]), "the empty write that makes it");
            ok(store.stat(&name), "OPEN's answer");
            let opened = Instant::now();
            if size > 0 {
                ok(store.write(&name, 0, &data), "WRITE");
            }
            ok(store.commit_held(), "the commit");
            opens.push((opened - start).as_secs_f64() * 1e6);
            writes.push(opened.elapsed().as_secs_f64() * 1e6);
        }
        let (open_median, open_p90) = spread(&mut opens[files - 100..].to_vec());
        let (write_median, write_p90) = spread(&mut writes[files - 100..].to_vec());
        println!("| {size} B | {open_median:.1} / {open_p90:.1} | {write_median:.1} / {write_p90:.1} |");
    }
}

/// A sampling profiler of this process alone, for the host: no perf, no
/// ptrace (neither is there on every machine that builds TheTaaJ).
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod sampler {
    use std::sync::atomic::{AtomicUsize, Ordering};

    const SIGPROF: i32 = 27;
    const SA_SIGINFO: u64 = 4;
    const SA_RESTART: u64 = 0x1000_0000;
    const SA_RESTORER: u64 = 0x0400_0000;
    const ITIMER_PROF: i32 = 2;
    /// Frames walked up from each sample.
    const DEPTH: usize = 24;
    /// Samples kept: each DEPTH + 1 addresses.
    const SAMPLES: usize = 200_000;
    /// ucontext_t's gregs on x86_64 Linux: RBP, RSP, RIP's places.
    const GREGS: usize = 40;
    const REG_RBP: usize = 10;
    const REG_RSP: usize = 15;
    const REG_RIP: usize = 16;

    static mut STACKS: [[usize; DEPTH + 1]; SAMPLES] = [[0; DEPTH + 1]; SAMPLES];
    static TAKEN: AtomicUsize = AtomicUsize::new(0);
    /// The program's mappings, from `start`: an address outside is a
    /// library's.
    static BASE: AtomicUsize = AtomicUsize::new(0);
    static END: AtomicUsize = AtomicUsize::new(0);

    #[repr(C)]
    struct SigAction {
        handler: usize,
        flags: u64,
        restorer: usize,
        mask: u64,
    }

    #[repr(C)]
    struct TimeVal {
        seconds: i64,
        micros: i64,
    }

    #[repr(C)]
    struct ITimerVal {
        interval: TimeVal,
        value: TimeVal,
    }

    extern "C" {
        fn setitimer(which: i32, new: *const ITimerVal, old: *mut ITimerVal) -> i32;
    }

    // The kernel's own rt_sigreturn, as libc's restorer is.
    std::arch::global_asm!(".globl committime_restorer", "committime_restorer:", "mov rax, 15", "syscall");
    extern "C" {
        fn committime_restorer();
    }

    /// The handler: the interrupted RIP, then return addresses up the
    /// chain of frame pointers - each read only while it stays on this
    /// thread's stack and goes up it.
    extern "C" fn on_sample(_signal: i32, _info: *const u8, context: *const u8) {
        let at = TAKEN.fetch_add(1, Ordering::Relaxed);
        if at >= SAMPLES {
            return;
        }
        // SAFETY: the kernel hands a ucontext_t; its gregs are 8-byte
        // words at GREGS.
        let reg = |n: usize| unsafe { *(context.add(GREGS + n * 8) as *const usize) };
        let (rip, mut rbp, rsp) = (reg(REG_RIP), reg(REG_RBP), reg(REG_RSP));
        // SAFETY: only this handler writes this slot (its own index).
        let stack = unsafe { &mut (*std::ptr::addr_of_mut!(STACKS))[at] };
        stack[0] = rip;
        let top = rsp + (8 << 20);
        let mut slots = stack.iter_mut().skip(1);
        // A leaf in a library (libc's memcpy, memset) keeps no frame of
        // its own: the word at the stack pointer is the return into its
        // caller, which the chain of frame pointers would skip.
        let (base, end) = (BASE.load(Ordering::Relaxed), END.load(Ordering::Relaxed));
        if !(base..end).contains(&rip) && rsp % 8 == 0 {
            // SAFETY: the interrupted thread's stack pointer.
            let ret = unsafe { *(rsp as *const usize) };
            if (base..end).contains(&ret) {
                if let Some(slot) = slots.next() {
                    *slot = ret;
                }
            }
        }
        for slot in slots {
            if rbp < rsp || rbp + 16 > top || rbp % 8 != 0 {
                break;
            }
            // SAFETY: within this thread's stack, checked above.
            let (next, ret) = unsafe { (*(rbp as *const usize), *((rbp + 8) as *const usize)) };
            *slot = ret;
            if next <= rbp {
                break;
            }
            rbp = next;
        }
    }

    pub fn start() {
        let (base, end) = mapped();
        BASE.store(base, Ordering::Relaxed);
        END.store(end, Ordering::Relaxed);
        let action = SigAction { handler: on_sample as *const () as usize, flags: SA_SIGINFO | SA_RESTART | SA_RESTORER, restorer: committime_restorer as *const () as usize, mask: 0 };
        // SAFETY: rt_sigaction(SIGPROF, &action, NULL, 8).
        let done: i64;
        unsafe {
            std::arch::asm!("syscall", inlateout("rax") 13i64 => done, in("rdi") SIGPROF as i64, in("rsi") &action as *const SigAction, in("rdx") 0i64, in("r10") 8i64, out("rcx") _, out("r11") _);
        }
        assert_eq!(done, 0, "rt_sigaction");
        let every = TimeVal { seconds: 0, micros: 200 };
        let timer = ITimerVal { interval: TimeVal { ..every }, value: every };
        // SAFETY: a valid ITimerVal.
        assert_eq!(unsafe { setitimer(ITIMER_PROF, &timer, std::ptr::null_mut()) }, 0, "setitimer");
    }

    pub fn stop_and_write(out: &str) {
        let off = ITimerVal { interval: TimeVal { seconds: 0, micros: 0 }, value: TimeVal { seconds: 0, micros: 0 } };
        // SAFETY: a valid ITimerVal.
        unsafe { setitimer(ITIMER_PROF, &off, std::ptr::null_mut()) };
        let taken = TAKEN.load(Ordering::Relaxed).min(SAMPLES);
        let exe = std::fs::read_link("/proc/self/exe").expect("/proc/self/exe");
        let (base, end) = mapped();
        let mut text = format!("EXE {}\nBASE {base:x}\nEND {end:x}\nSAMPLES {taken}\n", exe.display());
        for at in 0..taken {
            // SAFETY: the timer is off; no handler writes any more.
            let stack = unsafe { (*std::ptr::addr_of!(STACKS))[at] };
            text.push('S');
            for &address in stack.iter().take_while(|&&a| a != 0) {
                text.push_str(&format!(" {address:x}"));
            }
            text.push('\n');
        }
        std::fs::write(out, text).expect("the profile");
        eprintln!("committime: {taken} samples in {out}");
    }

    /// Where the program is mapped: its first mapping in /proc/self/maps,
    /// and where its last ends (past it is a library's).
    fn mapped() -> (usize, usize) {
        let exe = std::fs::read_link("/proc/self/exe").expect("/proc/self/exe");
        let maps = std::fs::read_to_string("/proc/self/maps").expect("/proc/self/maps");
        let ours = || maps.lines().filter(|line| line.ends_with(exe.to_str().unwrap_or("?")));
        let base = ours().next().and_then(|line| usize::from_str_radix(line.split('-').next()?, 16).ok()).expect("the program's mapping");
        let end = ours().filter_map(|line| usize::from_str_radix(line.split('-').nth(1)?.split(' ').next()?, 16).ok()).max().unwrap_or(base);
        (base, end)
    }
}
