//! The shell (sh.rs) on TheTaaJ: what it asks of a system, done with
//! this library - programs started as posix_spawn starts them
//! (spawn.rs `start_jobs`), wildcards matched by `glob` (unix.c), the
//! current directory and the files as the rest of the library has them.
//! And `__taaj_sh`, the shell program's whole `main` (programs/sh.c):
//!
//!   sh [-eux] -c COMMAND [NAME [ARGUMENT...]]   runs COMMAND; $0 NAME
//!   sh [-eux] FILE [ARGUMENT...]                runs the script in FILE
//!
//! A builtin or function in a pipeline, a compound command that is
//! (`for ...; done | wc`), a subshell and a command substitution are
//! run by another copy of this program - the file it was started from
//! (`__taaj_executable`) - as a Unix shell forks one: `sh -c '"$@"' sh
//! echo hi`, the functions defined first. Its output goes where the
//! redirections say, with nobody here to copy it.
//!
//! A builtin, function or compound command with redirections, alone,
//! runs here: this program's own descriptors are changed with dup2 and
//! put back after, from copies kept out of the way (10 and up, marked
//! close-on-exec so that no program started meanwhile gets them).
//!
//! A here-document is a pipe, its text written into it before the
//! command starts and the write end closed: the reader sees the text,
//! then the end. So it must fit in what a pipe holds unread
//! (abi::CHANNEL_QUEUE_MAX messages) - a longer one is refused rather
//! than left waiting for a reader that has not started.

use crate::sh::{Command, Disposition, Kind, Redirection, Shell, System};
use crate::spawn::{close_fd, output_flags, reap, start_jobs, Action, Failed, Job, INPUT_FLAGS, READ_WRITE_FLAGS};
use alloc::ffi::CString;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::{c_char, c_int, CStr};
use core::sync::atomic::{AtomicU64, Ordering};

/// TheTaaJ, as the shell sees it.
struct TheTaaJ {
    /// This program's own file, from the root: "/sh".
    myself: String,
    /// Whether `&` runs here (J84): in `sh`, yes; in wordexp's shell,
    /// which runs no list of its own, no, as before.
    backgrounds: bool,
    /// The jobs started with `&` and not yet waited for, oldest first.
    started: Vec<Background>,
    /// `$!`: the last process started with `&`.
    last: Option<c_int>,
    /// The next job's number: 1, 2, ... as at the keyboard.
    next: u32,
    /// `set -m` (sh-jobs-2): a job keeps the script's input.
    monitor: bool,
}

/// A job started with `&` (J84): its processes (a pipeline's, in
/// order) and what each ended with, once known.
struct Background {
    number: u32,
    ids: Vec<c_int>,
    statuses: Vec<Option<i32>>,
    text: String,
}

impl Background {
    /// Each process that has ended noted, without waiting (WNOHANG).
    /// Whether they all have.
    fn ended(&mut self) -> bool {
        for (id, status) in self.ids.iter().zip(self.statuses.iter_mut()) {
            if status.is_none() {
                let mut waited = 0;
                // SAFETY: a pointer to our own int.
                if unsafe { crate::spawn::waitpid(*id, &mut waited, 1) } == *id {
                    *status = Some(status_of(waited));
                }
            }
        }
        self.statuses.iter().all(Option::is_some)
    }

    /// Waits for each process not yet known to have ended.
    fn finish(&mut self) {
        for (id, status) in self.ids.iter().zip(self.statuses.iter_mut()) {
            if status.is_none() {
                *status = Some(status_of(reap(*id)));
            }
        }
    }

    /// The job's status: its last process's, as a pipeline's is.
    fn status(&self) -> i32 {
        self.statuses.last().copied().flatten().unwrap_or(0)
    }

    /// Its processes not known to have ended, with their handles.
    fn running(&self) -> Vec<[taaj::Handle; 2]> {
        self.ids
            .iter()
            .zip(self.statuses.iter())
            .filter(|(_, status)| status.is_none())
            .filter_map(|(&id, _)| crate::spawn::child_process(id))
            .map(|handle| [handle, abi::wait::READY])
            .collect()
    }
}

/// How long one wait of `wait` lasts at most (sh-jobs-2). It ends as soon
/// as a process ends or a signal comes - one that came just before the
/// wait began too, by the handler's message (WOKEN_RECEIVE). This is only
/// a safety net: for a job past the most handles one wait takes, or a
/// channel that could not be made.
const WAIT_STEP_NS: u64 = 1_000_000_000;

/// A signal with a trap that has come and whose trap has not run yet:
/// 128 + its number, the status `wait` then returns (POSIX 2.11: the wait
/// ends at once and the trap is taken). None if none has.
///
/// The handler's messages are taken first, then CAUGHT read: a signal
/// after the read has its message still waiting, so the wait that
/// follows returns at once - no wake-up is lost between the two.
fn trapped() -> Option<i32> {
    drain_woken();
    let pending = CAUGHT.load(Ordering::Acquire);
    (pending != 0).then(|| 128 + pending.trailing_zeros() as i32)
}

/// Waits until one of `entries` (process handles) ends, a signal comes
/// (or came since `trapped` looked), or WAIT_STEP_NS - whichever is
/// first. The caller looks again.
fn wait_step(entries: &[[taaj::Handle; 2]]) {
    test_gap();
    let most = abi::WAIT_HANDLES_MAX as usize - 1;
    let mut entries: Vec<[taaj::Handle; 2]> = entries.iter().copied().take(most).collect();
    let receive = WOKEN_RECEIVE.load(Ordering::Acquire);
    if receive != 0 {
        entries.push([receive, abi::wait::READY]);
    }
    let until = taaj::monotonic_ns().saturating_add(WAIT_STEP_NS);
    let _ = taaj::object_wait_for_or_signal_ns(&entries, Some(until));
}

/// Whether test_gap has sent its signal: it sends one, once.
static GAP_SIGNALLED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// For a test only (tools/jobs-gap.sh): with TAAJ_SH_WAIT_GAP_SIGNAL=N in
/// sh's environment, the first wait step sends this sh signal N between
/// looking at CAUGHT and waiting - exactly where a wake-up could be lost.
/// Unset, nothing.
fn test_gap() {
    extern "C" {
        fn getenv(name: *const c_char) -> *const c_char;
        fn raise(signal: c_int) -> c_int;
    }
    if GAP_SIGNALLED.load(Ordering::Acquire) {
        return;
    }
    // SAFETY: a string ending in a zero; getenv's answer is null or one.
    let Some(text) = (unsafe { getenv(c"TAAJ_SH_WAIT_GAP_SIGNAL".as_ptr()).as_ref() }) else {
        return;
    };
    // SAFETY: getenv's answer, a string.
    let text = unsafe { core::ffi::CStr::from_ptr(text) };
    let Some(signal) = text.to_str().ok().and_then(|text| text.parse::<c_int>().ok()) else {
        return;
    };
    GAP_SIGNALLED.store(true, Ordering::Release);
    // SAFETY: signal.c's raise, with a signal number.
    unsafe { raise(signal) };
}

/// Waits until every process of `job` has ended: Ok; or Err(128 + N) if
/// signal N, which has a trap, came first - the job stays, to be waited
/// for again. No wake-up is lost: a process that ends before the wait
/// begins leaves its handle ready, and the wait returns at once.
fn finish_or_trap(job: &mut Background) -> Result<(), i32> {
    loop {
        if job.ended() {
            return Ok(());
        }
        if let Some(status) = trapped() {
            return Err(status);
        }
        let entries = job.running();
        if entries.is_empty() {
            // Not children of this program any more: reap says so (127).
            job.finish();
            return Ok(());
        }
        wait_step(&entries);
    }
}

impl TheTaaJ {
    /// The job a job spec names (sh-jobs-2, POSIX 2.12's forms, as the
    /// keyboard's K45 reads them): `%N`; `%%`, `%+`, `%` the current job
    /// (the newest), `%-` the one before; `%TEXT` the one whose line
    /// starts so, `%?TEXT` the one whose line has it. Ok(None) for `%N`
    /// or the current or previous job when there is none - `wait` then
    /// gives 127, as shell-4b's did for an unknown `%N`; Err for a name
    /// that fits none, or two.
    fn job_named(&self, spec: &str) -> Result<Option<usize>, String> {
        let name = spec.strip_prefix('%').unwrap_or(spec);
        let mut order: Vec<usize> = (0..self.started.len()).collect();
        order.sort_by_key(|&at| self.started[at].number);
        let found: Vec<usize> = match name {
            "" | "%" | "+" => return Ok(order.last().copied()),
            "-" => return Ok(order.iter().rev().nth(1).copied()),
            _ if name.bytes().all(|b| b.is_ascii_digit()) => {
                let number = name.parse::<u32>().map_err(|_| format!("wait: {spec}: not a job"))?;
                return Ok(self.started.iter().position(|job| job.number == number));
            }
            _ => match name.strip_prefix('?') {
                Some(text) => order.into_iter().filter(|&at| self.started[at].text.contains(text)).collect(),
                None => order.into_iter().filter(|&at| self.started[at].text.starts_with(name)).collect(),
            },
        };
        match found[..] {
            [at] => Ok(Some(at)),
            [] => Err(format!("wait: {spec}: no such job")),
            _ => Err(format!("wait: {spec}: names more than one job")),
        }
    }

    /// `wait -n [OPERAND]...` (sh-jobs-2; bash's, beside POSIX's wait): until the
    /// next of the jobs named - or of all - ends (one already ended
    /// counts), its status, and it is forgotten; 127 if there is none.
    fn wait_next(&mut self, which: &[String]) -> Result<i32, String> {
        let mut chosen = Vec::new();
        for operand in which {
            let at = match operand.strip_prefix('%') {
                Some(_) => self.job_named(operand)?,
                None => {
                    let id = operand.parse::<c_int>().map_err(|_| format!("wait: {operand}: not a process number"))?;
                    self.started.iter().position(|job| job.ids.contains(&id))
                }
            };
            chosen.extend(at.map(|at| self.started[at].number));
        }
        loop {
            let mut entries = Vec::new();
            for at in 0..self.started.len() {
                let job = &mut self.started[at];
                if !which.is_empty() && !chosen.contains(&job.number) {
                    continue;
                }
                if job.ended() {
                    return Ok(self.started.remove(at).status());
                }
                entries.extend(job.running());
            }
            if entries.is_empty() {
                return Ok(127);
            }
            if let Some(status) = trapped() {
                return Ok(status);
            }
            wait_step(&entries);
        }
    }

    fn new(myself: String, backgrounds: bool) -> TheTaaJ {
        TheTaaJ { myself, backgrounds, started: Vec::new(), last: None, next: 1, monitor: false }
    }
}

/// An environment's strings, as a Run request has them.
fn environment_bytes(environment: &[String]) -> Vec<u8> {
    let mut out = Vec::new();
    for entry in environment {
        out.extend_from_slice(&crate::sh::text_bytes(entry));
        out.push(0);
    }
    out
}

/// What waitpid says, as `$?` says it.
fn status_of(waited: c_int) -> i32 {
    if waited & 0x7f == 0 {
        (waited >> 8) & 0xff
    } else {
        128 + (waited & 0x7f)
    }
}

/// open's flags, as fcntl.h has them.
const O_RDONLY: c_int = 0;
const O_WRONLY: c_int = 1;
const O_CREAT: c_int = 0o100;
const O_TRUNC: c_int = 0o1000;
const O_APPEND: c_int = 0o2000;
/// fcntl's: a copy at the lowest free descriptor from the argument on,
/// close-on-exec.
const F_DUPFD_CLOEXEC: c_int = 1030;
/// Where the copies that put this shell's descriptors back are kept:
/// above what scripts use (`exec 3<`... up to 9).
const SAVED_FROM: c_int = 10;

/// What the last call that failed said, as text.
fn why() -> &'static str {
    let code = crate::errno::errno.load(core::sync::atomic::Ordering::Relaxed);
    crate::errno::message(code).trim_end_matches('\0')
}

/// `path` opened with `flags`: its descriptor, or why not.
fn open(path: &str, flags: c_int) -> Result<c_int, String> {
    let name = CString::new(crate::sh::outside(path)).map_err(|_| format!("{path}: a zero byte in the name"))?;
    // SAFETY: a string ending in a zero byte.
    let fd = unsafe { crate::descriptors::__taaj_open(name.as_ptr(), flags) };
    if fd < 0 {
        return Err(format!("{path}: {}", why()));
    }
    Ok(fd)
}

/// A pipe with `text` in it and its write end closed: the read end,
/// close-on-exec until dup2 makes it the descriptor meant.
fn here_document(text: &str) -> Result<c_int, String> {
    let room = abi::CHANNEL_QUEUE_MAX * abi::stream::DATA_MAX;
    if text.len() > room {
        return Err(format!("a here-document of {} bytes: more than a pipe holds ({room})", text.len()));
    }
    let mut ends = [0; 2];
    if crate::pipes::private_pipe(&mut ends) != 0 {
        return Err(String::from("no descriptor for a here-document's pipe"));
    }
    let bytes = crate::sh::text_bytes(text);
    let mut rest = &bytes[..];
    while !rest.is_empty() {
        // SAFETY: the bytes of a live string.
        let wrote = unsafe { crate::descriptors::write(ends[1], rest.as_ptr().cast(), rest.len()) };
        if wrote <= 0 {
            break;
        }
        rest = &rest[wrote as usize..];
    }
    crate::descriptors::close(ends[1]);
    Ok(ends[0])
}

/// Makes `fd` what `from` is, and closes `from`.
fn move_to(from: c_int, fd: c_int) {
    if from != fd {
        crate::descriptors::dup2(from, fd);
        crate::descriptors::close(from);
    }
}

impl TheTaaJ {
    /// What starts `command`. The read ends of its here-documents'
    /// pipes are added to `heres`: the caller closes them once it has
    /// started.
    fn job(&self, command: &Command, heres: &mut Vec<c_int>) -> Result<Job, String> {
        let mut actions = Vec::new();
        for redirection in &command.redirections {
            actions.push(match redirection {
                Redirection::In { fd, path } => Action::Open { descriptor: *fd as c_int, path: path.clone(), flags: INPUT_FLAGS, mode: 0o666 },
                Redirection::Out { fd, path, append } => {
                    Action::Open { descriptor: *fd as c_int, path: path.clone(), flags: output_flags(*append), mode: 0o666 }
                }
                Redirection::ReadWrite { fd, path } => {
                    Action::Open { descriptor: *fd as c_int, path: path.clone(), flags: READ_WRITE_FLAGS, mode: 0o666 }
                }
                Redirection::Copy { fd, to } => Action::Dup2 { from: *to as c_int, to: *fd as c_int },
                Redirection::Close { fd } => Action::Close(*fd as c_int),
                Redirection::Here { fd, text } => {
                    let read = here_document(text)?;
                    heres.push(read);
                    Action::Dup2 { from: read, to: *fd as c_int }
                }
            });
        }
        let environment = environment_bytes(&command.environment);
        if let Some(copy) = &command.shell {
            let script = format!("{}{}", copy.functions, copy.script);
            // The copy's script and words go as text: kept bytes put back
            // (sh::outside), and kept again when the copy reads them.
            let mut words: Vec<String> = alloc::vec![String::from("sh"), String::from("-c"), crate::sh::outside(&script), crate::sh::outside(&copy.zero)];
            words.extend(command.words.iter().map(|word| crate::sh::outside(word)));
            Ok(Job { path: self.myself.clone(), words, actions, environment })
        } else {
            let words: Vec<String> = command.words.iter().map(|word| crate::sh::outside(word)).collect();
            Ok(Job { path: words[0].clone(), words, actions, environment })
        }
    }

    /// The jobs for `commands`, and their here-documents' read ends;
    /// or why not, said, and nothing left open.
    fn jobs(&mut self, commands: &[Command]) -> Option<(Vec<Job>, Vec<c_int>)> {
        let mut heres = Vec::new();
        let mut jobs = Vec::new();
        for command in commands {
            match self.job(command, &mut heres) {
                Ok(job) => jobs.push(job),
                Err(why) => {
                    heres.into_iter().for_each(|fd| close_fd(Some(fd)));
                    self.write(2, &format!("sh: {why}\n"));
                    return None;
                }
            }
        }
        Some((jobs, heres))
    }

    /// Does one redirection to this program's own descriptors.
    fn apply(&mut self, redirection: &Redirection) -> Result<(), String> {
        let fd = redirection.fd() as c_int;
        match redirection {
            Redirection::In { path, .. } => move_to(open(path, O_RDONLY)?, fd),
            Redirection::Out { path, append, .. } => {
                // Always appending, the file emptied first for `>`: a
                // program started with this as its output adds to the
                // end of the file (spawn.rs), and what this shell writes
                // after must come after that, not over it.
                if !append {
                    crate::descriptors::close(open(path, O_WRONLY | O_CREAT | O_TRUNC)?);
                }
                move_to(open(path, O_WRONLY | O_CREAT | O_APPEND)?, fd);
            }
            Redirection::ReadWrite { path, .. } => move_to(open(path, READ_WRITE_FLAGS)?, fd),
            Redirection::Copy { to, .. } => {
                if crate::descriptors::dup2(*to as c_int, fd) < 0 {
                    return Err(format!("{to}: not an open descriptor"));
                }
            }
            Redirection::Close { .. } => {
                crate::descriptors::close(fd);
            }
            Redirection::Here { text, .. } => move_to(here_document(text)?, fd),
        }
        Ok(())
    }
}

/// The signals caught for `trap` and not yet run, a bit each.
static CAUGHT: AtomicU64 = AtomicU64::new(0);

/// A channel's two ends, made when the first trap is set (0 before): the
/// handler sends on WOKEN_SEND, and `wait` waits on WOKEN_RECEIVE beside
/// its jobs. A signal that comes after `wait` last looked at CAUGHT, but
/// before its wait began, leaves a message there, and the wait returns
/// at once (a self-pipe, without the descriptor table a handler must not
/// take a lock of).
static WOKEN_SEND: AtomicU64 = AtomicU64::new(0);
static WOKEN_RECEIVE: AtomicU64 = AtomicU64::new(0);

/// A trapped signal's handler: it only says the signal came - in CAUGHT,
/// and by a message to whoever waits. A full channel (QueueFull) is
/// already ready to wake the wait: nothing more to send.
extern "C" fn on_signal(signal: c_int) {
    if (1..64).contains(&signal) {
        CAUGHT.fetch_or(1 << signal, Ordering::AcqRel);
        let send = WOKEN_SEND.load(Ordering::Acquire);
        if send != 0 {
            let _ = taaj::send(send, &[0], &[]);
        }
    }
}

/// Makes the channel the handler wakes `wait` by, once.
fn make_woken() {
    if WOKEN_RECEIVE.load(Ordering::Acquire) != 0 {
        return;
    }
    if let Ok((send, receive)) = taaj::channel_create() {
        WOKEN_RECEIVE.store(receive, Ordering::Release);
        WOKEN_SEND.store(send, Ordering::Release);
    }
}

/// Takes every message the handler has sent: what is there is from
/// signals already in CAUGHT, which the caller looks at next.
fn drain_woken() {
    let receive = WOKEN_RECEIVE.load(Ordering::Acquire);
    if receive == 0 {
        return;
    }
    let mut byte = [0u8; 1];
    while matches!(taaj::poll(&[receive]), Ok(Some(_))) {
        if taaj::receive(receive, &mut byte, &mut []).is_err() {
            return;
        }
    }
}

/// signal.h's SIG_DFL, SIG_IGN and SIG_ERR.
const SIG_DFL: usize = 0;
const SIG_IGN: usize = 1;
const SIG_ERR: usize = usize::MAX;

extern "C" {
    /// signal.c's `signal`.
    #[link_name = "signal"]
    fn signal_c(signal: c_int, handler: usize) -> usize;
    /// signal.c's `kill`.
    #[link_name = "kill"]
    fn kill_c(process: c_int, signal: c_int) -> c_int;
}

impl System for TheTaaJ {
    /// Each descriptor changed, with a copy of what it was (-1 if it was
    /// not open).
    type Saved = Vec<(c_int, c_int)>;

    fn redirect(&mut self, redirections: &[Redirection], save: bool) -> Result<Self::Saved, String> {
        let mut saved = Vec::new();
        for redirection in redirections {
            let fd = redirection.fd() as c_int;
            if save && !saved.iter().any(|&(n, _)| n == fd) {
                saved.push((fd, crate::descriptors::__taaj_fcntl(fd, F_DUPFD_CLOEXEC, SAVED_FROM.into())));
            }
            if let Err(why) = self.apply(redirection) {
                self.restore(saved);
                return Err(why);
            }
        }
        Ok(saved)
    }

    fn restore(&mut self, saved: Self::Saved) {
        for (fd, copy) in saved.into_iter().rev() {
            if copy < 0 {
                crate::descriptors::close(fd);
            } else {
                move_to(copy, fd);
            }
        }
    }

    fn pipeline(&mut self, commands: &[Command]) -> i32 {
        self.pipeline_statuses(commands).last().copied().unwrap_or(0)
    }

    /// Each command's status, in order: every one is waited for.
    fn pipeline_statuses(&mut self, commands: &[Command]) -> Vec<i32> {
        let Some((jobs, heres)) = self.jobs(commands) else { return alloc::vec![1] };
        let started = start_jobs(&jobs, None, None, "sh");
        heres.into_iter().for_each(|fd| close_fd(Some(fd)));
        match started {
            Ok(ids) => ids.into_iter().map(|id| status_of(reap(id))).collect(),
            Err(Failed::NotStarted(code)) if code == crate::errno::ENOEXEC => alloc::vec![126],
            Err(Failed::NotStarted(_)) => alloc::vec![127],
            // Not given the right to start programs, or no descriptor
            // for a pipe: said already.
            Err(Failed::Refused(_)) => alloc::vec![126],
        }
    }

    /// Through libc's `signal` (signal.c): a caught signal sets its bit
    /// in CAUGHT, and the shell runs its trap between commands.
    fn trap_signal(&mut self, signal: c_int, how: Disposition) -> bool {
        let handler = match how {
            Disposition::Catch => {
                make_woken();
                on_signal as extern "C" fn(c_int) as usize
            }
            Disposition::Ignore => SIG_IGN,
            Disposition::Default => SIG_DFL,
        };
        // SAFETY: a signal number and a handler, as signal.c takes them;
        // on_signal only sets a bit of an atomic and makes one send.
        !(1..64).contains(&signal) || unsafe { signal_c(signal, handler) } != SIG_ERR
    }

    fn caught(&mut self) -> Option<c_int> {
        let pending = CAUGHT.load(Ordering::Acquire);
        if pending == 0 {
            return None;
        }
        let signal = pending.trailing_zeros();
        CAUGHT.fetch_and(!(1 << signal), Ordering::AcqRel);
        Some(signal as c_int)
    }

    fn find_program(&mut self, name: &str) -> Option<String> {
        crate::spawn::find_command(name)
    }

    fn limit(&mut self, resource: c_int) -> Option<(u64, u64)> {
        let mut limit = crate::system::Rlimit { current: 0, maximum: 0 };
        // SAFETY: `limit` is writable.
        (unsafe { crate::system::getrlimit(resource, &mut limit) } == 0).then_some((limit.current, limit.maximum))
    }

    fn set_limit(&mut self, resource: c_int, soft: Option<u64>, hard: Option<u64>) -> Result<(), String> {
        let (now_soft, now_hard) = self.limit(resource).ok_or_else(|| String::from("no such limit"))?;
        let wanted = crate::system::Rlimit { current: soft.unwrap_or(now_soft), maximum: hard.unwrap_or(now_hard) };
        // SAFETY: `wanted` is readable.
        match unsafe { crate::system::setrlimit(resource, &wanted) } {
            0 => Ok(()),
            _ => Err(String::from("this limit cannot be raised, or changed, here")),
        }
    }

    /// libc's own (J122): open's and mkdir's modes lose its bits, and
    /// the programs this shell starts begin with it.
    fn set_umask(&mut self, mask: u32) {
        crate::status::umask(mask);
    }

    /// The mask this shell was started with: its starter's (J122).
    fn mask_now(&mut self) -> u32 {
        crate::status::mask_now()
    }

    /// This shell's own time, and its children's that it waited for
    /// (J122: libc counts each as waitpid lets it go, spawn.rs) - theirs
    /// only, not what their own children used.
    fn cpu_times(&mut self) -> (Option<u64>, Option<u64>) {
        (Some(taaj::process_cpu_ns()), Some(crate::mask::children_ns()))
    }

    fn backgrounds(&self) -> bool {
        self.backgrounds
    }

    /// `LIST &` in a script, as at the keyboard (J84): started as
    /// `pipeline` starts it, and not waited for. Its input is /dev/null
    /// unless redirected - POSIX's rule for a shell without job control,
    /// so that a job in the background does not take the script's input
    /// from what runs after it. Nothing is said: a script's shell does
    /// not print job numbers (`jobs` lists them).
    fn background(&mut self, commands: &[Command], text: &str) -> i32 {
        let Some((mut jobs, heres)) = self.jobs(commands) else { return 1 };
        // Opened here, not by the job's actions: a system with no
        // /dev/null still starts the job, with the script's input.
        let null = if self.monitor || commands[0].redirections.iter().any(|redirection| redirection.fd() == 0) {
            None
        } else {
            open("/dev/null", O_RDONLY).ok()
        };
        if let Some(null) = null {
            jobs[0].actions.insert(0, Action::Dup2 { from: null, to: 0 });
        }
        let started = start_jobs(&jobs, None, None, "sh");
        heres.into_iter().for_each(|fd| close_fd(Some(fd)));
        close_fd(null);
        match started {
            Ok(ids) => {
                self.last = ids.last().copied();
                let statuses = alloc::vec![None; ids.len()];
                self.started.push(Background { number: self.next, ids, statuses, text: String::from(text.trim()) });
                self.next += 1;
                0
            }
            Err(Failed::NotStarted(code)) if code == crate::errno::ENOEXEC => 126,
            Err(Failed::NotStarted(_)) => 127,
            Err(Failed::Refused(_)) => 126,
        }
    }

    fn last_background(&self) -> Option<i32> {
        self.last
    }

    /// sh-jobs-2 adds to shell-4b's: `wait -n`; the job specs `%%`,
    /// `%+`, `%-`, `%TEXT` and `%?TEXT` beside `%N`; and a signal with a
    /// trap ending the wait (128 + N, the job kept).
    fn wait_jobs(&mut self, which: &[String]) -> Result<i32, String> {
        if which.first().is_some_and(|first| first == "-n") {
            return self.wait_next(&which[1..]);
        }
        if which.is_empty() {
            for job in self.started.iter_mut() {
                if let Err(status) = finish_or_trap(job) {
                    return Ok(status);
                }
            }
            self.started.clear();
            return Ok(0);
        }
        let mut status = 0;
        for operand in which {
            let found = match operand.strip_prefix('%') {
                Some(_) => self.job_named(operand)?.map(|at| (at, None)),
                None => {
                    let id = operand.parse::<c_int>().map_err(|_| format!("wait: {operand}: not a process number"))?;
                    self.started.iter().position(|job| job.ids.contains(&id)).map(|at| (at, Some(id)))
                }
            };
            // POSIX: one that is not a job of this shell's - never
            // started here, or already waited for - is 127.
            status = match found {
                None => 127,
                Some((at, id)) => {
                    if let Err(status) = finish_or_trap(&mut self.started[at]) {
                        return Ok(status);
                    }
                    let job = self.started.remove(at);
                    match id.and_then(|id| job.ids.iter().position(|&each| each == id)) {
                        Some(k) => job.statuses[k].unwrap_or(0),
                        None => job.status(),
                    }
                }
            };
        }
        Ok(status)
    }

    fn reap_jobs(&mut self) {
        for job in self.started.iter_mut() {
            job.ended();
        }
    }

    fn kill_jobs(&mut self, signal: c_int, which: &[String]) -> Result<(), Vec<String>> {
        let mut problems = Vec::new();
        for operand in which {
            let ids: Vec<c_int> = if operand.starts_with('%') {
                match self.job_named(operand) {
                    Ok(Some(at)) => {
                        let job = &mut self.started[at];
                        job.ended();
                        job.ids.iter().zip(job.statuses.iter()).filter(|(_, status)| status.is_none()).map(|(&id, _)| id).collect()
                    }
                    Ok(None) => {
                        problems.push(format!("kill: {operand}: no such job"));
                        continue;
                    }
                    Err(why) => {
                        problems.push(why.replacen("wait:", "kill:", 1));
                        continue;
                    }
                }
            } else {
                match operand.parse::<c_int>() {
                    Ok(id) if id > 0 => alloc::vec![id],
                    _ => {
                        problems.push(format!("kill: {operand}: not a process number or a job (there are no process groups)"));
                        continue;
                    }
                }
            };
            for id in ids {
                // SAFETY: two numbers, as signal.c's kill takes them.
                if unsafe { kill_c(id, signal) } != 0 {
                    problems.push(format!("kill: {operand}: {}", why()));
                }
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems)
        }
    }

    fn job_control(&mut self, on: bool) -> bool {
        self.monitor = on;
        true
    }

    fn list_jobs(&mut self) -> Vec<String> {
        let mut lines = Vec::new();
        self.started.retain_mut(|job| {
            if !job.ended() {
                lines.push(format!("[{}] Running {}", job.number, job.text));
                return true;
            }
            // Said once, then forgotten, as a shell's jobs are.
            lines.push(match job.status() {
                0 => format!("[{}] Done {}", job.number, job.text),
                status => format!("[{}] Done({status}) {}", job.number, job.text),
            });
            false
        });
        lines
    }

    fn capture(&mut self, command: &Command) -> (String, i32) {
        let (output, status) = self.capture_bytes(command);
        (String::from_utf8_lossy(&output).into_owned(), status)
    }

    /// The bytes the command wrote, every one (sh-fixes-2).
    fn capture_bytes(&mut self, command: &Command) -> (Vec<u8>, i32) {
        let mut ends = [0; 2];
        if crate::pipes::private_pipe(&mut ends) != 0 {
            self.write(2, "sh: no descriptor for a command substitution's pipe\n");
            return (Vec::new(), 126);
        }
        let Some((jobs, heres)) = self.jobs(core::slice::from_ref(command)) else {
            close_fd(Some(ends[0]));
            close_fd(Some(ends[1]));
            return (Vec::new(), 1);
        };
        let started = start_jobs(&jobs, None, Some(ends[1]), "sh");
        heres.into_iter().for_each(|fd| close_fd(Some(fd)));
        let mut output = Vec::new();
        if started.is_ok() {
            let mut buffer = [0u8; 4096];
            loop {
                // SAFETY: a buffer of our own.
                let got = unsafe { crate::descriptors::read(ends[0], buffer.as_mut_ptr().cast(), buffer.len()) };
                if got <= 0 {
                    break;
                }
                output.extend_from_slice(&buffer[..got as usize]);
            }
        }
        close_fd(Some(ends[0]));
        let status = match started {
            Ok(ids) => ids.into_iter().fold(0, |_, id| status_of(reap(id))),
            Err(_) => 127,
        };
        (output, status)
    }

    fn glob(&mut self, pattern: &str) -> Vec<String> {
        #[repr(C)]
        struct Glob {
            count: usize,
            paths: *mut *mut c_char,
            offsets: usize,
        }
        extern "C" {
            fn glob(pattern: *const c_char, flags: c_int, errors: *const u8, found: *mut Glob) -> c_int;
            fn globfree(found: *mut Glob);
        }
        let Ok(pattern) = CString::new(crate::sh::outside(pattern)) else { return Vec::new() };
        let mut found = Glob { count: 0, paths: core::ptr::null_mut(), offsets: 0 };
        // SAFETY: a string ending in a zero byte, and a glob_t of ours.
        let matched = unsafe { glob(pattern.as_ptr(), 0, core::ptr::null(), &mut found) };
        let mut out = Vec::new();
        if matched == 0 {
            for n in 0..found.count {
                // SAFETY: glob gave `count` strings.
                let path = unsafe { CStr::from_ptr(*found.paths.add(n)) };
                out.push(crate::sh::text_from_bytes(path.to_bytes()));
            }
        }
        if !found.paths.is_null() {
            // SAFETY: what glob made.
            unsafe { globfree(&mut found) };
        }
        out
    }

    fn chdir(&mut self, path: &str) -> Result<(), String> {
        match self.kind(path) {
            Some(Kind::Directory) => {}
            Some(Kind::File { .. }) => return Err(String::from("not a directory")),
            None => return Err(String::from("no such directory")),
        }
        let name = CString::new(crate::sh::outside(path)).map_err(|_| String::from("no such directory"))?;
        // SAFETY: a string ending in a zero byte.
        match unsafe { crate::status::chdir(name.as_ptr()) } {
            0 => Ok(()),
            _ => Err(String::from("cannot go there")),
        }
    }

    fn cwd(&mut self) -> String {
        crate::descriptors::with(|state| state.files().map(|files| format!("/{}", files.directory())))
            .unwrap_or_else(|| String::from("/"))
    }

    /// `. FILE` and `source FILE` (J82's `.` in the sh program): the
    /// script read whole, as `<` would open it - from the current
    /// directory, through the program's namespace - and taken as the
    /// sh program's own script is (`text_from_bytes`), up to SCRIPT_MAX.
    fn read_file(&mut self, path: &str) -> Result<String, String> {
        // The caller says the name (".: FILE: why"): only why, here.
        let fd = open(path, O_RDONLY).map_err(|_| String::from(why()))?;
        let mut bytes = Vec::new();
        let mut piece = [0u8; 4096];
        let read = loop {
            // SAFETY: `piece` is writable for its length.
            let got = unsafe { crate::descriptors::read(fd, piece.as_mut_ptr().cast(), piece.len()) };
            if got < 0 {
                break Err(String::from(why()));
            }
            if got == 0 {
                break Ok(());
            }
            bytes.extend_from_slice(&piece[..got as usize]);
            if bytes.len() > SCRIPT_MAX {
                break Err(format!("longer than a script may be ({SCRIPT_MAX} bytes)"));
            }
        };
        crate::descriptors::close(fd);
        read.map(|()| crate::sh::text_from_bytes(&bytes))
    }

    fn kind(&mut self, path: &str) -> Option<Kind> {
        crate::descriptors::with(|state| match state.files()?.stat(&crate::sh::outside(path)).ok()? {
            (taaj::files::Kind::Directory, _) => Some(Kind::Directory),
            (taaj::files::Kind::File, size) => Some(Kind::File { size }),
            (taaj::files::Kind::Symlink | taaj::files::Kind::Socket, _) => None,
        })
    }

    fn write(&mut self, fd: u32, text: &str) {
        // A byte the shell kept (sh::text_bytes) goes out as itself.
        self.write_bytes(fd, &crate::sh::text_bytes(text));
    }

    /// As they are: `printf '\303'` writes the one byte (sh-fixes-1).
    fn write_bytes(&mut self, fd: u32, bytes: &[u8]) {
        let mut rest = bytes;
        while !rest.is_empty() {
            // SAFETY: the bytes of a live string.
            let wrote = unsafe { crate::descriptors::write(fd as c_int, rest.as_ptr().cast(), rest.len()) };
            if wrote <= 0 {
                return;
            }
            rest = &rest[wrote as usize..];
        }
    }

    fn read_line(&mut self) -> Option<String> {
        // A byte at a time: what follows the line is the next command's.
        let mut line = Vec::new();
        loop {
            let mut byte = 0u8;
            // SAFETY: one byte of our own.
            let got = unsafe { crate::descriptors::read(0, (&mut byte as *mut u8).cast(), 1) };
            if got <= 0 {
                return (!line.is_empty()).then(|| crate::sh::text_from_bytes(&line));
            }
            if byte == b'\n' {
                return Some(crate::sh::text_from_bytes(&line));
            }
            line.push(byte);
        }
    }

    fn pid(&self) -> i32 {
        crate::system::getpid()
    }
}

extern "C" {
    /// This program's environment (libc/c/unix.c).
    static environ: *const *const c_char;
}

/// The longest script `sh` reads from its standard input (16 MiB).
const SCRIPT_MAX: usize = 16 << 20;

/// The shell program: its arguments as main has them; its status.
///
/// # Safety
/// `argv` holds `argc` strings ending in zero bytes, as main's does.
#[no_mangle]
pub unsafe extern "C" fn __taaj_sh(argc: c_int, argv: *const *const c_char) -> c_int {
    let mut arguments: Vec<String> = (0..argc.max(0) as usize)
        // SAFETY: the caller's promise.
        .map(|n| crate::sh::text_from_bytes(unsafe { CStr::from_ptr(*argv.add(n)) }.to_bytes()))
        .collect();
    let mut environment = Vec::new();
    // SAFETY: environ is always an array of strings, ending in null.
    unsafe {
        let mut at = environ;
        while let Some(entry) = at.read().as_ref() {
            environment.push(crate::sh::text_from_bytes(CStr::from_ptr(entry).to_bytes()));
            at = at.add(1);
        }
    }
    let name = if arguments.is_empty() { String::from("sh") } else { arguments.remove(0) };
    let myself = {
        let file = crate::__taaj_executable();
        if file.is_null() {
            String::from("/sh")
        } else {
            // SAFETY: a string the library keeps, ending in a zero byte.
            unsafe { CStr::from_ptr(file) }.to_string_lossy().into_owned()
        }
    };
    let mut system = TheTaaJ::new(myself, true);
    let usage = "usage: sh [-eux] -c COMMAND [NAME [ARGUMENT...]]\n       sh [-eux] FILE [ARGUMENT...]\n       sh [-eux] < SCRIPT\n";
    let (mut errexit, mut nounset, mut xtrace, mut command) = (false, false, false, false);
    while let Some(first) = arguments.first() {
        let on = match first.as_bytes() {
            [b'-', b'-'] => {
                arguments.remove(0);
                break;
            }
            [b'-', _, ..] => true,
            [b'+', _, ..] => false,
            _ => break,
        };
        for option in first.chars().skip(1) {
            match option {
                'e' => errexit = on,
                'u' => nounset = on,
                'x' => xtrace = on,
                'c' => command = true,
                _ => {
                    system.write(2, &format!("sh: -{option}: not an option this shell has\n{usage}"));
                    return 2;
                }
            }
        }
        arguments.remove(0);
    }
    let (script, zero) = if command {
        if arguments.is_empty() {
            system.write(2, &format!("sh: -c needs a command\n{usage}"));
            return 2;
        }
        let script = arguments.remove(0);
        let zero = if arguments.is_empty() { name } else { arguments.remove(0) };
        (script, zero)
    } else {
        let Some(file) = (!arguments.is_empty()).then(|| arguments.remove(0)) else {
            // No file: the commands are its standard input (POSIX's sh
            // with no operand), read to its end and then run - as
            // `ssh -T HOST < SCRIPT` gives them (sshd-3, K185's T7).
            // Read whole first, as a file is: not a command at a time.
            let mut text = Vec::new();
            let mut piece = [0u8; 4096];
            loop {
                // SAFETY: our own buffer, its length.
                let got = unsafe { crate::descriptors::read(0, piece.as_mut_ptr().cast(), piece.len()) };
                if got <= 0 {
                    break;
                }
                text.extend_from_slice(&piece[..got as usize]);
                if text.len() > SCRIPT_MAX {
                    system.write(2, "sh: the script on standard input is too long\n");
                    return 2;
                }
            }
            let mut shell = Shell::new(system, &environment, name, arguments);
            shell.set_errexit(errexit);
            shell.set_nounset(nounset);
            shell.set_xtrace(xtrace);
            return shell.run(&crate::sh::text_from_bytes(&text));
        };
        let mut text = Vec::new();
        let read = crate::descriptors::with(|state| {
            let files = state.files().ok_or("this program was not given the files")?;
            files.read(&crate::sh::outside(&file), |piece| text.extend_from_slice(piece)).map_err(|error| error.describe())
        });
        if let Err(why) = read {
            system.write(2, &format!("sh: {file}: {why}\n"));
            return 127;
        }
        (crate::sh::text_from_bytes(&text), file)
    };
    let mut shell = Shell::new(system, &environment, zero, arguments);
    shell.set_errexit(errexit);
    shell.set_nounset(nounset);
    shell.set_xtrace(xtrace);
    shell.run(&script)
}

// ---- wordexp (wordexp.h, J86) ---------------------------------------------

/// `wordexp_t`, as wordexp.h has it.
#[repr(C)]
pub struct WordExp {
    we_wordc: usize,
    we_wordv: *mut *mut c_char,
    we_offs: usize,
}

const WRDE_DOOFFS: c_int = 1;
const WRDE_APPEND: c_int = 2;
const WRDE_NOCMD: c_int = 4;
const WRDE_REUSE: c_int = 8;
const WRDE_SHOWERR: c_int = 16;
const WRDE_UNDEF: c_int = 32;
const WRDE_NOSPACE: c_int = 1;
const WRDE_BADCHAR: c_int = 2;
const WRDE_BADVAL: c_int = 3;
const WRDE_CMDSUB: c_int = 4;
const WRDE_SYNTAX: c_int = 5;

/// `wordexp(words, result, flags)`: `words` expanded as sh expands a
/// command's words (sh.rs `fields_of_checked`), the fields put in
/// `result` as wordexp.h says. 0, or one of WRDE_BADCHAR, WRDE_CMDSUB,
/// WRDE_BADVAL, WRDE_SYNTAX, WRDE_NOSPACE. With WRDE_NOSPACE what was
/// made is in `result`, for wordfree.
///
/// # Safety
/// `words` must be a string ending in a zero byte; `result` must point
/// to a `wordexp_t` - and with WRDE_APPEND or WRDE_REUSE, one a call
/// before filled and nothing since freed.
#[no_mangle]
pub unsafe extern "C" fn wordexp(words: *const c_char, result: *mut WordExp, flags: c_int) -> c_int {
    // SAFETY: the caller's promise.
    let text = unsafe { CStr::from_ptr(words) }.to_string_lossy().into_owned();
    match crate::sh::wordexp_check(&text, flags & WRDE_NOCMD != 0) {
        Ok(()) => {}
        Err(crate::sh::Unwordable::BadCharacter) => return WRDE_BADCHAR,
        Err(crate::sh::Unwordable::CommandSubstitution) => return WRDE_CMDSUB,
        Err(crate::sh::Unwordable::Syntax) => return WRDE_SYNTAX,
    }
    let mut environment = Vec::new();
    // SAFETY: environ is always an array of strings, ending in null.
    unsafe {
        let mut at = environ;
        while let Some(entry) = at.read().as_ref() {
            environment.push(CStr::from_ptr(entry).to_string_lossy().into_owned());
            at = at.add(1);
        }
    }
    // A command substitution runs sh, found as system() finds it - not
    // this program, which is not a shell.
    let system = TheTaaJ::new(String::from("sh"), false);
    let mut shell = Shell::new(system, &environment, String::from("sh"), Vec::new());
    let fields = match shell.fields_of_checked(&text, flags & WRDE_UNDEF != 0, flags & WRDE_SHOWERR != 0) {
        Ok(fields) => fields,
        Err(crate::sh::Unexpanded::Unset(_)) => return WRDE_BADVAL,
        Err(crate::sh::Unexpanded::Failed) => return WRDE_SYNTAX,
        Err(crate::sh::Unexpanded::Refused(_)) => return WRDE_SYNTAX,
    };
    if flags & WRDE_REUSE != 0 {
        // SAFETY: the caller's promise: a result a call before filled.
        unsafe { wordfree(result) };
    }
    // SAFETY: the caller's promise; with WRDE_APPEND its fields are ours
    // to add to, and without it nothing in it is looked at but we_offs.
    let result = unsafe { &mut *result };
    if flags & WRDE_APPEND == 0 {
        result.we_wordc = 0;
        result.we_wordv = core::ptr::null_mut();
    }
    let offs = if flags & WRDE_DOOFFS != 0 { result.we_offs } else { 0 };
    if flags & WRDE_DOOFFS == 0 {
        result.we_offs = 0;
    }
    let existing = result.we_wordc;
    let Some(total) = offs
        .checked_add(existing)
        .and_then(|n| n.checked_add(fields.len()))
        .and_then(|n| n.checked_add(1))
        .and_then(|n| n.checked_mul(core::mem::size_of::<*mut c_char>()))
    else {
        return WRDE_NOSPACE;
    };
    // SAFETY: we_wordv is null or an array wordexp made with malloc.
    let list = unsafe { crate::memory::realloc(result.we_wordv.cast(), total) }.cast::<*mut c_char>();
    if list.is_null() {
        return WRDE_NOSPACE;
    }
    // SAFETY: `list` holds offs + existing + fields + 1 pointers; the
    // nulls first are written only when the list is new.
    unsafe {
        if flags & WRDE_APPEND == 0 || result.we_wordv.is_null() {
            for n in 0..offs {
                list.add(n).write(core::ptr::null_mut());
            }
        }
        result.we_wordv = list;
        for (n, field) in fields.iter().enumerate() {
            let copy = crate::memory::malloc(field.len() + 1).cast::<c_char>();
            if copy.is_null() {
                list.add(offs + result.we_wordc).write(core::ptr::null_mut());
                return WRDE_NOSPACE;
            }
            core::ptr::copy_nonoverlapping(field.as_ptr().cast::<c_char>(), copy, field.len());
            copy.add(field.len()).write(0);
            list.add(offs + existing + n).write(copy);
            result.we_wordc = existing + n + 1;
        }
        list.add(offs + result.we_wordc).write(core::ptr::null_mut());
    }
    0
}

/// `wordfree(result)`: what wordexp put in `result` given back.
///
/// # Safety
/// `result` must point to a `wordexp_t` wordexp filled (or whose we_wordv
/// is null), not freed since.
#[no_mangle]
pub unsafe extern "C" fn wordfree(result: *mut WordExp) {
    // SAFETY: the caller's promise.
    let result = unsafe { &mut *result };
    if result.we_wordv.is_null() {
        return;
    }
    // SAFETY: we_offs nulls, then we_wordc strings from malloc, in an
    // array from malloc (wordexp).
    unsafe {
        for n in 0..result.we_wordc {
            crate::memory::free(result.we_wordv.add(result.we_offs + n).read().cast());
        }
        crate::memory::free(result.we_wordv.cast());
    }
    result.we_wordv = core::ptr::null_mut();
    result.we_wordc = 0;
}
