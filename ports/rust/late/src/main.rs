//! rustlate (k261-macros-1): the shape of rustc loading proc-macros on
//! TheTaaJ, with what can be built today. rustc has std inside (rustc's
//! own build links std statically into rustc_driver) and loads each
//! proc-macro crate with dlopen; the macro is linked against Rust's
//! shared std, which comes into the process with the first macro - a
//! second std beside rustc's, sharing nothing with it but libc.so's heap
//! and libunwind.so. So this program is built with std inside (static,
//! -Zbuild-std) and libc.so and libunwind.so shared (the dynamic target,
//! linked ahead of time by imaged), and loads two Rust libraries built
//! against libstd-HASH.so: liblatea.so (it brings libstd in, late image
//! 1) and liblateb.so (late image 2: std's thread-locals, and latea's,
//! are an earlier image's).
//!
//! From the main thread, from a thread running before the loads and
//! from one made after: each library's thread-locals are the thread's
//! own and start as their templates say; a panic thrown and caught
//! inside each library; latea's thread-local written through lateb's
//! reference is what latea reads.
//!
//!   rustlate   "[rustlate] N checks, all passed", exit 0; or
//!              "[rustlate] FAILED: ..." for each failed check, exit 1

use std::ffi::{c_char, c_int, c_void, CStr};
use std::sync::mpsc;
use std::thread;

extern "C" {
    fn dlopen(path: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
}
const RTLD_NOW: c_int = 0x002;

type Look = extern "C" fn(*mut u8, usize) -> usize;
type LookB = extern "C" fn(u64, *mut u8, usize) -> usize;
type Set = extern "C" fn(u64);

#[derive(Clone, Copy)]
struct Late {
    a_look: Look,
    a_set: Set,
    b_look: LookB,
    b_set: Set,
}

fn why() -> String {
    // SAFETY: dlerror's text, or null.
    let text = unsafe { dlerror() };
    if text.is_null() {
        "(no reason)".into()
    } else {
        // SAFETY: a C string from libc.
        unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned()
    }
}

fn open(name: &CStr) -> Result<*mut c_void, String> {
    // SAFETY: a C string.
    let handle = unsafe { dlopen(name.as_ptr(), RTLD_NOW) };
    if handle.is_null() {
        Err(format!("dlopen({name:?}): {}", why()))
    } else {
        Ok(handle)
    }
}

fn symbol(handle: *mut c_void, name: &CStr) -> Result<*mut c_void, String> {
    // SAFETY: a handle dlopen gave, a C string.
    let found = unsafe { dlsym(handle, name.as_ptr()) };
    if found.is_null() {
        Err(format!("dlsym({name:?}): {}", why()))
    } else {
        Ok(found)
    }
}

fn load() -> Result<Late, String> {
    let a = open(c"liblatea.so")?;
    let b = open(c"liblateb.so")?;
    // SAFETY: the libraries' functions have these types (latea.rs, lateb.rs).
    unsafe {
        Ok(Late {
            a_look: std::mem::transmute::<*mut c_void, Look>(symbol(a, c"latea_look")?),
            a_set: std::mem::transmute::<*mut c_void, Set>(symbol(a, c"latea_set_shared")?),
            b_look: std::mem::transmute::<*mut c_void, LookB>(symbol(b, c"lateb_look")?),
            b_set: std::mem::transmute::<*mut c_void, Set>(symbol(b, c"lateb_set_shared")?),
        })
    }
}

fn a_look(late: &Late) -> String {
    let mut buffer = [0u8; 160];
    let n = (late.a_look)(buffer.as_mut_ptr(), buffer.len());
    String::from_utf8_lossy(&buffer[..n]).into_owned()
}

fn b_look(late: &Late, value: u64) -> String {
    let mut buffer = [0u8; 160];
    let n = (late.b_look)(value, buffer.as_mut_ptr(), buffer.len());
    String::from_utf8_lossy(&buffer[..n]).into_owned()
}

/// `key=VALUE` out of a library's answer.
fn field<'a>(text: &'a str, key: &str) -> &'a str {
    text.split(' ').find_map(|word| word.strip_prefix(key).and_then(|rest| rest.strip_prefix('='))).unwrap_or("")
}

/// One thread's checks; `who` names it. Its first calls into either
/// library: the templates' values; then its own writes.
fn checks(late: &Late, who: &str, base: u64) -> Vec<String> {
    let mut failed = Vec::new();
    let mut check = |good: bool, what: String| {
        if !good {
            failed.push(format!("{who}: {what}"));
        }
    };
    let first = a_look(late);
    check(field(&first, "calls") == "1" && field(&first, "shared") == "5eed" && field(&first, "caught") == "yes", format!("latea's first look: {first}"));
    let second = a_look(late);
    check(field(&second, "calls") == "2" && field(&second, "thread") == field(&first, "thread"), format!("latea's second look: {second}"));
    let b1 = b_look(late, base);
    check(field(&b1, "seen") == "1" && field(&b1, "sum") == base.to_string() && field(&b1, "shared") == "5eed" && field(&b1, "caught") == "yes", format!("lateb's first look: {b1}"));
    let b2 = b_look(late, 2);
    check(field(&b2, "seen") == "2" && field(&b2, "sum") == (base + 2).to_string(), format!("lateb's second look: {b2}"));
    check(field(&b1, "thread") == field(&first, "thread"), format!("libstd's thread differs between the libraries: {first} / {b1}"));
    // latea's thread-local, written through lateb's reference, read by
    // latea; and the other way.
    (late.b_set)(base + 0x100);
    let after = a_look(late);
    check(field(&after, "shared") == format!("{:x}", base + 0x100), format!("lateb's write to latea's thread-local, read by latea: {after}"));
    (late.a_set)(base + 0x200);
    let after = b_look(late, 0);
    check(field(&after, "shared") == format!("{:x}", base + 0x200), format!("latea's write, read by lateb: {after}"));
    println!("[rustlate] {who}: {first}; {b1}");
    failed
}

fn main() -> std::process::ExitCode {
    let mut failed: Vec<String> = Vec::new();
    // A thread running before the loads: it looks once they are done.
    let (go, wait) = mpsc::channel::<Option<Late>>();
    let early = thread::spawn(move || match wait.recv() {
        Ok(Some(late)) => checks(&late, "a thread running before the loads", 1000),
        _ => Vec::new(),
    });
    let late = match load() {
        Ok(late) => late,
        Err(why) => {
            println!("[rustlate] FAILED: {why}");
            let _ = go.send(None);
            let _ = early.join();
            return std::process::ExitCode::FAILURE;
        }
    };
    failed.extend(checks(&late, "the main thread", 10));
    let _ = go.send(Some(late));
    failed.extend(early.join().unwrap_or_else(|_| vec!["the early thread panicked".into()]));
    let after = thread::spawn(move || checks(&late, "a thread made after the loads", 50000));
    failed.extend(after.join().unwrap_or_else(|_| vec!["the late thread panicked".into()]));
    // Each thread its own: the main thread's values stayed.
    let again = a_look(&late);
    if field(&again, "calls") != "4" || field(&again, "shared") != format!("{:x}", 10 + 0x200) {
        failed.push(format!("the main thread's thread-locals changed: {again}"));
    }
    let checked = 3 * 7 + 1;
    for f in &failed {
        println!("[rustlate] FAILED: {f}");
    }
    if failed.is_empty() {
        println!("[rustlate] {checked} checks, all passed");
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}
