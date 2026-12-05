//! rusthello: Rust's std on TheTaaJ (J15), checked from a program -
//! what Era 9's R3 asks of it: files, directories, the environment,
//! threads, time, a child process; and the numbers std reads through
//! the C library (the processors, the program's own file); and since
//! J16, panics that unwind and a backtrace.
//!
//!   rusthello            every check below; "[rusthello] N checks, all
//!                        passed", or the first that failed (exit 1)
//!   rusthello child ...  what the check of Command starts: prints its
//!                        arguments and an environment variable, ends 7
//!   rusthello where      prints its current directory

use std::backtrace::{Backtrace, BacktraceStatus};
use std::collections::HashMap;
use std::env;
use std::fs;
use std::io::{Read, Write};
use std::panic;
use std::process::{Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

struct Checks(u32);

impl Checks {
    fn check(&mut self, ok: bool, what: &str) {
        if !ok {
            println!("[rusthello] FAILED: {what}");
            std::process::exit(1);
        }
        self.0 += 1;
    }
}

fn files(c: &mut Checks) {
    let dir = env::temp_dir().join("rusthello");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("inner")).expect("a directory made");
    let path = dir.join("inner/notes.txt");
    let text = "written by Rust's std\n".repeat(500);
    fs::write(&path, &text).expect("a file written");
    c.check(fs::read_to_string(&path).ok().as_deref() == Some(text.as_str()), "a file reads back as written");
    let meta = fs::metadata(&path).expect("its metadata");
    c.check(meta.is_file() && meta.len() == text.len() as u64, "its metadata: a file, of its length");
    c.check(meta.modified().is_ok(), "its modification time");
    let mut file = fs::OpenOptions::new().append(true).open(&path).expect("opened to append");
    file.write_all(b"one more line\n").expect("appended");
    drop(file);
    let mut back = String::new();
    fs::File::open(&path).and_then(|mut f| f.read_to_string(&mut back)).expect("read again");
    c.check(back.ends_with("one more line\n"), "appended text is at the end");
    fs::rename(&path, dir.join("moved.txt")).expect("renamed");
    let names: Vec<String> = fs::read_dir(&dir).expect("listed").map(|e| e.expect("an entry").file_name().to_string_lossy().into_owned()).collect();
    c.check(names.contains(&"moved.txt".to_string()) && names.contains(&"inner".to_string()), "a directory lists what is in it");
    c.check(fs::metadata(dir.join("inner")).map(|m| m.is_dir()).unwrap_or(false), "a directory's metadata says so");
    c.check(fs::read(dir.join("none")).map_err(|e| e.kind()).err() == Some(std::io::ErrorKind::NotFound), "a file that is not there is NotFound");
    fs::remove_dir_all(&dir).expect("removed with all it held");
    c.check(!dir.exists(), "and gone");
}

fn environment(c: &mut Checks) {
    // SAFETY: no other thread reads or writes the environment now.
    unsafe { env::set_var("RUSTHELLO_SAYS", "taaj") };
    c.check(env::var("RUSTHELLO_SAYS").ok().as_deref() == Some("taaj"), "an environment variable set and read");
    // SAFETY: as above.
    unsafe { env::remove_var("RUSTHELLO_SAYS") };
    c.check(env::var("RUSTHELLO_SAYS").is_err(), "and removed");
    c.check(env::args().next().is_some(), "the arguments have the program's name first");
    c.check(env::current_dir().is_ok(), "the current directory");
    c.check(env::current_exe().map(|p| p.to_string_lossy().contains("rusthello")).unwrap_or(false), "the program's own file");
}

fn threads(c: &mut Checks) {
    let count = Arc::new(AtomicU64::new(0));
    let handles: Vec<_> = (0..4)
        .map(|_| {
            let count = Arc::clone(&count);
            thread::spawn(move || {
                for _ in 0..10_000 {
                    count.fetch_add(1, Ordering::Relaxed);
                }
            })
        })
        .collect();
    for handle in handles {
        handle.join().expect("a thread joined");
    }
    c.check(count.load(Ordering::Relaxed) == 40_000, "four threads' additions, all counted");
    let shared = Arc::new(Mutex::new(HashMap::new()));
    let (send, receive) = mpsc::channel();
    for n in 0..3u32 {
        let (shared, send) = (Arc::clone(&shared), send.clone());
        thread::spawn(move || {
            shared.lock().expect("locked").insert(n, n * n);
            send.send(n).expect("sent");
        });
    }
    drop(send);
    let got: u32 = receive.iter().sum();
    c.check(got == 3 && shared.lock().expect("locked").len() == 3, "a mutex and a channel between threads");
    // A condition variable's wait with a time limit: CLOCK_MONOTONIC
    // (pthread_condattr_setclock, added to the C library for std).
    let pair = Arc::new((Mutex::new(false), Condvar::new()));
    let start = Instant::now();
    let (lock, signal) = &*pair;
    let (guard, timeout) = signal.wait_timeout(lock.lock().expect("locked"), Duration::from_millis(150)).expect("waited");
    drop(guard);
    let waited = start.elapsed();
    c.check(timeout.timed_out() && waited >= Duration::from_millis(150) && waited < Duration::from_secs(5), "a condition's wait ends at its time limit");
    let other = Arc::clone(&pair);
    let waker = thread::spawn(move || {
        thread::sleep(Duration::from_millis(30));
        *other.0.lock().expect("locked") = true;
        other.1.notify_one();
    });
    let guard = signal.wait_while(lock.lock().expect("locked"), |done| !*done).expect("woken");
    c.check(*guard, "and is woken by another thread");
    drop(guard);
    waker.join().expect("joined");
    c.check(thread::available_parallelism().map(|n| n.get() >= 1).unwrap_or(false), "the processors there are");
}

fn time(c: &mut Checks) {
    let start = Instant::now();
    thread::sleep(Duration::from_millis(50));
    let slept = start.elapsed();
    c.check(slept >= Duration::from_millis(50) && slept < Duration::from_secs(5), "sleep and the monotonic clock");
    let now = SystemTime::now().duration_since(UNIX_EPOCH).expect("after 1970");
    c.check(now.as_secs() > 1_700_000_000, "the time of day is the machine's");
}

fn process(c: &mut Checks) {
    let exe = env::current_exe().expect("its own file");
    let output = Command::new(&exe)
        .args(["child", "one", "two words"])
        .env("RUSTHELLO_CHILD", "given")
        .stdout(Stdio::piped())
        .output()
        .expect("a child started");
    let said = String::from_utf8_lossy(&output.stdout);
    c.check(output.status.code() == Some(7), "the child's exit code");
    c.check(said.contains("child: [\"one\", \"two words\"] given"), "the child's arguments, environment and output");
    // Its own current directory (posix_spawn_file_actions_addchdir).
    let there = env::temp_dir();
    let output = Command::new(&exe).arg("where").current_dir(&there).stdout(Stdio::piped()).output().expect("a child started elsewhere");
    let said = String::from_utf8_lossy(&output.stdout);
    c.check(output.status.success() && said.trim() == there.to_string_lossy().trim_end_matches('/'), "a child started in another directory is there");
}

/// J16: panics unwind (panic = "unwind", the C++ port's libunwind): a
/// panic caught, the values on the way dropped, a thread's panic its
/// join's error, panics caught on four threads at once (libunwind's
/// caches shared between them), and a backtrace walked.
fn unwinding(c: &mut Checks) {
    // The panics below are on purpose: none of them printed.
    let hook = panic::take_hook();
    panic::set_hook(Box::new(|_| {}));
    let caught = panic::catch_unwind(|| -> u32 { panic!("on purpose") });
    let message = caught.as_ref().err().and_then(|e| e.downcast_ref::<&str>().copied());
    c.check(message == Some("on purpose"), "a panic caught by catch_unwind, with its message");
    static DROPPED: AtomicU64 = AtomicU64::new(0);
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            DROPPED.fetch_add(1, Ordering::SeqCst);
        }
    }
    let _ = panic::catch_unwind(|| {
        let _outer = Guard;
        let inner = || {
            let _inner = Guard;
            panic!("through two frames")
        };
        inner();
    });
    c.check(DROPPED.load(Ordering::SeqCst) == 2, "the values on the way dropped as the panic passed");
    let joined = thread::spawn(|| -> u32 { panic!("in a thread") }).join();
    c.check(joined.is_err(), "a thread's panic is its join's error, and the program goes on");
    let threads: Vec<_> = (0..4)
        .map(|n| {
            thread::spawn(move || {
                let mut caught = 0u32;
                for i in 0..500u32 {
                    if panic::catch_unwind(|| if i % 2 == 0 { panic!("{n}") } else { i }).is_err() {
                        caught += 1;
                    }
                }
                caught
            })
        })
        .collect();
    let caught: u32 = threads.into_iter().map(|t| t.join().unwrap_or(0)).sum();
    c.check(caught == 1000, "1000 panics caught on four threads at once");
    panic::set_hook(hook);
    let trace = Backtrace::force_capture();
    let text = format!("{trace}");
    let frames = text.lines().filter(|l| l.trim_start().split(':').next().is_some_and(|n| n.parse::<u32>().is_ok())).count();
    c.check(trace.status() == BacktraceStatus::Captured && frames >= 3, "a backtrace walked: its frames");
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    if args.get(1).map(String::as_str) == Some("where") {
        println!("{}", env::current_dir().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default());
        return ExitCode::SUCCESS;
    }
    if args.get(1).map(String::as_str) == Some("child") {
        println!("child: {:?} {}", &args[2..], env::var("RUSTHELLO_CHILD").unwrap_or_default());
        return ExitCode::from(7);
    }
    let mut c = Checks(0);
    files(&mut c);
    environment(&mut c);
    threads(&mut c);
    time(&mut c);
    process(&mut c);
    unwinding(&mut c);
    println!("[rusthello] {} checks, all passed", c.0);
    ExitCode::SUCCESS
}
