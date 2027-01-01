//! Starting a program from the disk, from a program (K142's `debug`,
//! K60's `ipcbench`): the file read here and handed to init as a memory
//! object (abi::init::IMAGE), as libc's spawn does for C programs. The
//! process handle comes back - with KILL and DEBUG, as the starter's.
//!
//! Needs the services `init` and `files` (the shell gives them to
//! `with programs ...`, and to `debug`), looked up at the first start
//! and kept (`kept`, spawn-10).

use crate::files::{FileError, Files};
use crate::images::{ImageError, Images};
use crate::Handle;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};

/// A service a start needs, kept (spawn-10, K212): looked up in the
/// registry at this process's first start and held from then on, by
/// `start` here and by libc's posix_spawn alike - one handle each per
/// process. A lookup is a round trip to the registry, 23 us of a start on
/// 1 CPU and about 100 us on 4 under KVM (spawn-10's journal), and
/// `start` looked up two at every start and closed neither: two handles
/// lost per start, for good, in a program that starts many (sshd, a
/// command each). Every thread shares them: a channel's sending end
/// takes sends from any thread, and each start's answer comes on a
/// channel of its own.
#[derive(Clone, Copy)]
pub enum Kept {
    Init,
    Files,
}

impl Kept {
    fn name(self) -> &'static str {
        match self {
            Kept::Init => "init",
            Kept::Files => "files",
        }
    }
}

/// The kept handles, by `Kept`; 0 until first looked up.
static KEPT: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// The program images `start` has read (images-1): a program started
/// again from an unchanged file is not read again. The namespace is the
/// kept file service's, replaced only when that one has ended.
static IMAGES: crate::sync::Mutex<Images> = crate::sync::Mutex::new(Images::new());

/// `which`'s kept handle, or one looked up now and kept. None if this
/// program's registry has no such name (it may not start programs), or
/// has none at all. Two threads looking up at once each get one; the one
/// kept second is closed unused - neither was handed out before the swap
/// decided.
///
/// Kept for the process's life: right while nothing narrows its own
/// registry and no child inherits handle numbers (`fork` is ENOSYS). A
/// call that narrows the caller's own rights (pledge-like), or a `fork`,
/// must empty `KEPT` (TheJat-WSL's review of spawn-10, mail 290).
pub fn kept(which: Kept) -> Option<Handle> {
    let slot = &KEPT[which as usize];
    match slot.load(Ordering::Acquire) {
        0 => {}
        handle => return Some(handle),
    }
    let found = crate::services()?.lookup(which.name()).ok()?;
    match slot.compare_exchange(0, found, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => Some(found),
        Err(kept) => {
            let _ = crate::close(found);
            Some(kept)
        }
    }
}

/// `which` looked up again after `dead` - the handle kept - found its
/// peer closed (the service started again), and kept in its place
/// unless another thread has put a newer one there first, which is then
/// used. `dead` is left open, not closed: another thread may be in a call
/// on it at this moment, and a closed number may name a new handle by the
/// time that thread uses it - a start sent somewhere else. One dead
/// handle per service started again is what that costs.
pub fn kept_again(which: Kept, dead: Handle) -> Option<Handle> {
    let slot = &KEPT[which as usize];
    let found = crate::services()?.lookup(which.name()).ok()?;
    match slot.compare_exchange(dead, found, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => Some(found),
        Err(newer) if newer != 0 => {
            let _ = crate::close(found);
            Some(newer)
        }
        // Never: a kept handle is only replaced, never taken away.
        Err(_) => Some(found),
    }
}

/// What the started program is given besides its arguments: channels
/// for its output, its input and its errors, each optional (its startup
/// handles `startup::STDOUT`, `STDIN` and `STDERR`).
#[derive(Default, Clone, Copy)]
pub struct Given {
    pub output: Option<Handle>,
    pub input: Option<Handle>,
    pub error: Option<Handle>,
    /// The output is the screen (`startup::SCREEN`). A program writes
    /// to the screen as it would to any stream (the same message), but
    /// copies what it shows there to the kernel's log - which the
    /// serial line shows, and every boot test reads - and gives up on a
    /// screen that has stopped instead of waiting. A starter that hands
    /// on its own output says so when its own is the screen
    /// (`Given::inherited`): without it, what the program printed
    /// reached the screen and never the log (start-stdout-1).
    pub screen: bool,
    /// The error channel is not the screen (`startup::ERROR_ELSEWHERE`,
    /// j82-shell-1): this program's own, sent to a file at the keyboard
    /// (`Given::inherited`) - so the program writes it as a stream.
    pub error_elsewhere: bool,
    /// Started stopped (`abi::init::STOPPED`, debug-server-2): its first
    /// thread waits before its first instruction, for the debugger that
    /// holds the returned handle (`op::WAIT` says `reason::ENTRY`).
    pub stopped: bool,
    /// Not to pass on the right to write the kernel's log (K111), which
    /// the program is otherwise given if this one has it.
    pub no_log: bool,
    /// The group of processes to start it in (K100's group handle, kept
    /// by the caller - a copy without KILL is handed over), instead of
    /// one made for it beside this program. A job's group, with its word
    /// at the terminal (K45's SIGTTOU, k45-2): the program is behind or
    /// in front as the group's word says from its first instruction.
    pub group: Option<Handle>,
    /// This program's names (its channel to the registry,
    /// startup::SERVICES) handed down, so the new one has the services
    /// this one has and no more - as libc's posix_spawn does. Without
    /// it, it gets none (git-login-1: git started for its credentials
    /// needs its files and /dev).
    pub services: bool,
}

impl Given {
    /// This program's own output and standard error, copied for the
    /// program it starts, said to be the screen if this program's is.
    pub fn inherited() -> Given {
        let rights = abi::rights::SEND | abi::rights::DUPLICATE | abi::rights::TRANSFER;
        let copy = |handle: Option<Handle>| handle.and_then(|handle| crate::duplicate(handle, rights).ok());
        let output = copy(crate::stdout());
        let error = copy(crate::stderr());
        Given {
            output,
            input: None,
            error,
            screen: output.is_some() && crate::output_is_screen(),
            error_elsewhere: error.is_some() && !crate::error_is_screen(),
            stopped: false,
            no_log: false,
            services: false,
            group: None,
        }
    }
}

/// Starts `name` with `arguments`: the file `/name`, or `/bin/name`
/// (J55: programs live in /bin; the shell and libc look in / first). The handles in
/// `given` are handed over: they are not this program's any more,
/// whether it started or not.
pub fn start(name: &str, arguments: &[&str], given: Given) -> Result<Handle, String> {
    start_with_environment(name, arguments, &[], given)
}

/// `start`, the program given `environment` too - `NAME=value` words
/// (abi::init::ENVIRONMENT), which C programs read as their environ:
/// git-remote-http hands git's own on to the `git credential` it starts
/// (git-login-1), so that `git -c credential.helper=...` holds there.
/// None at all is no environment, as `start` gives.
pub fn start_with_environment(name: &str, arguments: &[&str], environment: &[&str], given: Given) -> Result<Handle, String> {
    start_from_disk(name, arguments, environment, given, false).map(|started| started.process)
}

/// A program started tied to this one (`start_tied`): its process
/// handle, and its lifeline.
pub struct Tied {
    /// The process, as `start` returns it (KILL and DEBUG).
    pub process: Handle,
    /// Its lifeline (K300, `crate::lifeline`): the program is ended when
    /// this is closed, or when this program ends - exited, killed or
    /// crashed - and with it all its handles. Close it to end the
    /// program; keep it while the program is wanted.
    pub lifeline: Handle,
}

/// `start`, the program tied to this one (map-limit-1, K300): it cannot
/// outlive this program. For a helper this program does not trust - a
/// renderer of untrusted files, which an attacker may take over: it
/// goes when its starter goes, however that ends. init makes the
/// lifeline before it answers (abi::init::ENDS_WITH_ASKER), so there is
/// no moment in which the program runs untied: a starter that dies
/// before it reads the answer leaves the lifeline unread in its channel,
/// and the kernel's burying it ends the program. The handles in `given`
/// are handed over, started or not.
pub fn start_tied(name: &str, arguments: &[&str], given: Given) -> Result<Tied, String> {
    let started = start_from_disk(name, arguments, &[], given, true)?;
    match started.lifeline {
        Some(lifeline) => Ok(Tied { process: started.process, lifeline }),
        // Never: asked tied, `ask_init` gives a lifeline or an error.
        None => {
            let _ = crate::kill(started.process);
            let _ = crate::close(started.process);
            Err(String::from("started without a lifeline: ended"))
        }
    }
}

/// What `ask_init` started: the process, and its lifeline if asked for.
struct Started {
    process: Handle,
    lifeline: Option<Handle>,
}

/// `start_with_environment`'s work, `tied` or not (`start_tied`).
fn start_from_disk(name: &str, arguments: &[&str], environment: &[&str], given: Given, tied: bool) -> Result<Started, String> {
    let close_given = || {
        for handle in [given.output, given.input, given.error].into_iter().flatten() {
            let _ = crate::close(handle);
        }
    };
    if crate::services().is_none() {
        close_given();
        return Err(String::from("given no services"));
    }
    // Both kept (spawn-10): not looked up, and not lost, at every start.
    let (Some(init), Some(files_kept)) = (kept(Kept::Init), kept(Kept::Files)) else {
        close_given();
        return Err(String::from("not given init and the files"));
    };
    let find = |files: &Files| [format!("/{name}"), format!("/bin/{name}")].into_iter().find(|path| files.size(path).is_ok()).unwrap_or_else(|| format!("/{name}"));
    let mut files = Files::new(files_kept);
    // Sealed, read-only for good (J58), and kept for the next start of
    // the same unchanged file (images-1): then not read again.
    let mut path = find(&files);
    let mut image = crate::images::image(&IMAGES, &files, &path);
    // The file service kept is one that has ended (started again since):
    // asked again of the one there now - and what was kept from the old
    // one let go: a memory store started again stamps from the start.
    if let Err(ImageError::Stat(FileError::Unreachable(crate::Error::PeerClosed))) = image {
        // Let go before the new service is kept for others to use: a
        // thread that found it there could otherwise be served an image
        // of the old one's (images-1's review). Nothing of the old one's
        // can be kept meanwhile: it has ended, so no STAT through it
        // succeeds.
        IMAGES.lock().clear();
        if let Some(again) = kept_again(Kept::Files, files_kept) {
            files = Files::new(again);
            path = find(&files);
            image = crate::images::image(&IMAGES, &files, &path);
        }
    }
    let image = match image {
        Ok((image, _)) => image,
        Err(why) => {
            close_given();
            return Err(String::from(match why {
                ImageError::Read(_) => "its file could not be read",
                ImageError::Memory => "no memory for its file",
                ImageError::Stat(_) | ImageError::NotFile | ImageError::Size(_) => "no such program on the disk",
            }));
        }
    };
    ask_init(init, name, &path, Some(image), arguments, environment, given, None, tied)
}

/// Starts `name`, a program built into the kernel image that init starts
/// for anyone who asks (init's RUNNABLE: `shell`, `term`, `hello`, ...),
/// with `arguments`, `environment` and `given`, as `start_with_environment`
/// starts one from the disk. For a shell on ends of the starter's own
/// (pty-2: `taaj::pty::Session`'s, for sshd): `shell` is not a file on
/// the disk, so `start` cannot find it. Needs only the service `init`.
/// The handles in `given` are handed over, started or not.
pub fn start_built_in(name: &str, arguments: &[&str], environment: &[&str], given: Given) -> Result<Handle, String> {
    let Some(init) = crate::services().and_then(|_| kept(Kept::Init)) else {
        for handle in [given.output, given.input, given.error].into_iter().flatten() {
            let _ = crate::close(handle);
        }
        return Err(String::from("not given init"));
    };
    ask_init(init, name, "", None, arguments, environment, given, None, false).map(|started| started.process)
}

/// What a program started for a user's session is given that its starter
/// does not have itself (logind-1, K185 step 4): the session's names (a
/// channel the registry's Give made for that user, `taaj::session::names`)
/// and where it starts, their home. logind starts a remote user's shell
/// or command so; the shell's log-in has its own start for the console.
pub struct ForSession<'a> {
    /// The init to ask: the starter's own "init" (a service is not given
    /// the runtime's names, so `kept` cannot find one for it).
    pub init: Handle,
    /// The session's names, handed over whatever happens.
    pub names: Handle,
    /// Its directory, from the root (`/home/NAME`).
    pub directory: &'a str,
}

/// `name` started for a user's session (ForSession): the program built
/// in under that name (`shell`), or, if `files` is given, the file
/// `/name` or `/bin/name` read through it (`sh`). The session's names
/// are its names - not this program's, whatever `given.services` says -
/// and it is not put in a group beside this program: init gives it a
/// group of its own among the sessions (K100), as the console's. The
/// handles in `given` and the session's names are handed over, started
/// or not.
pub fn start_for_session(name: &str, files: Option<&Files>, arguments: &[&str], environment: &[&str], given: Given, session: ForSession) -> Result<Handle, String> {
    let Some(files) = files else {
        return ask_init(session.init, name, "", None, arguments, environment, given, Some(&session), false).map(|started| started.process);
    };
    let path = [format!("/{name}"), format!("/bin/{name}")].into_iter().find(|path| files.size(path).is_ok()).unwrap_or_else(|| format!("/{name}"));
    match crate::images::image(&IMAGES, files, &path) {
        Ok((image, _)) => ask_init(session.init, name, &path, Some(image), arguments, environment, given, Some(&session), false).map(|started| started.process),
        Err(_) => {
            for handle in [given.output, given.input, given.error, Some(session.names)].into_iter().flatten() {
                let _ = crate::close(handle);
            }
            Err(String::from("no such program on the disk"))
        }
    }
}

/// The request to init (abi::init::Run) and its answer, for both kinds of
/// start: from `image` - the program's file at `path`, IMAGE - or, with
/// none, the program built in under `name` (BUILT_IN, with no file). The
/// image and the handles in `given` are handed over whatever happens.
/// `tied` (K300): init is asked for the program's lifeline too
/// (abi::init::ENDS_WITH_ASKER), which comes back after the process.
#[allow(clippy::too_many_arguments)]
fn ask_init(init: Handle, name: &str, path: &str, image: Option<Handle>, arguments: &[&str], environment: &[&str], given: Given, session: Option<&ForSession>, tied: bool) -> Result<Started, String> {
    let close_given = || {
        for handle in [given.output, given.input, given.error, session.map(|session| session.names)].into_iter().flatten() {
            let _ = crate::close(handle);
        }
    };
    let close_image = || {
        if let Some(image) = image {
            let _ = crate::close(image);
        }
    };
    let mut encoded = [0u8; abi::MESSAGE_MAX as usize];
    let Some(mut length) = abi::arguments::encode(arguments.iter().copied(), &mut encoded) else {
        close_image();
        close_given();
        return Err(String::from("arguments too long"));
    };
    if !environment.is_empty() {
        let mut words = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
        let mut packed = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
        let packed_length = abi::arguments::encode(environment.iter().copied(), &mut words)
            .and_then(|words_length| abi::init::pack(&encoded[..length], &words[..words_length], &mut packed));
        let Some(packed_length) = packed_length else {
            close_image();
            close_given();
            return Err(String::from("arguments and environment too long"));
        };
        encoded[..packed_length].copy_from_slice(&packed[..packed_length]);
        length = packed_length;
    }
    let mut flags = 0u64;
    // The handles in the flags' order (STDOUT, SERVICES, STDIN, STDERR,
    // GROUP), after the image; the reply's last. SCREEN brings no
    // handle: it says what the output is. A built-in program has no
    // image: the flags' handles come first.
    let mut handles: Vec<Handle> = image.into_iter().collect();
    if let Some(output) = given.output {
        flags |= abi::startup::STDOUT;
        if given.screen {
            flags |= abi::startup::SCREEN;
        }
        handles.push(output);
    }
    if let Some(session) = session {
        flags |= abi::startup::SERVICES;
        handles.push(session.names);
    } else if given.services {
        let rights = abi::rights::SEND | abi::rights::DUPLICATE | abi::rights::TRANSFER;
        if let Some(registry) = crate::services().and_then(|services| crate::duplicate(services.handle(), rights).ok()) {
            flags |= abi::startup::SERVICES;
            handles.push(registry);
        }
    }
    if let Some(input) = given.input {
        flags |= abi::startup::STDIN;
        handles.push(input);
    }
    if let Some(error) = given.error {
        flags |= abi::startup::STDERR;
        if given.error_elsewhere {
            flags |= abi::startup::ERROR_ELSEWHERE;
        }
        handles.push(error);
    }
    // Its group of processes (K100, startup::GROUP in the request's
    // flags): a new one beside
    // this program, in this program's group - so a program started here
    // shares its starter's share (a service's helper the service's, a
    // job's the job's), though init starts it. Without one, init would
    // put it among the sessions.
    // A session's program is not this program's helper: init gives it a
    // group of its own among the sessions, as the console's shell has.
    // Or the one the caller names (`Given::group`, k45-2), a copy
    // without KILL: the program cannot set its job's word or signal it.
    let group = match given.group {
        Some(group) => crate::duplicate(group, abi::rights::DUPLICATE | abi::rights::TRANSFER).ok(),
        None if session.is_none() => crate::sched_group_create(None).ok(),
        None => None,
    };
    if let Some(group) = group {
        handles.push(group);
        flags |= abi::startup::GROUP;
    }
    if tied {
        flags |= u64::from(abi::init::ENDS_WITH_ASKER);
    }
    let request = abi::init::Run {
        // The kernel's log (K111): passed on only if this program may.
        kind: (if image.is_some() { abi::init::IMAGE } else { abi::init::BUILT_IN })
            | abi::init::REPLY
            | if crate::may_log() && !given.no_log { abi::init::LOG } else { 0 }
            | if given.stopped { abi::init::STOPPED } else { 0 }
            | if environment.is_empty() { 0 } else { abi::init::ENVIRONMENT },
        flags: flags as u16,
        name,
        directory: session.map_or("", |session| session.directory),
        file: path,
        arguments: &encoded[..length],
    };
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let Some(size) = request.encode(&mut message) else {
        for handle in handles {
            let _ = crate::close(handle);
        }
        return Err(String::from("request too long"));
    };
    let Ok((mine, theirs)) = crate::channel_create() else {
        for handle in handles {
            let _ = crate::close(handle);
        }
        return Err(String::from("no channel for the answer"));
    };
    handles.push(theirs);
    // One call for the request and its answer (spawn-10, as libc's since
    // call-reply-1): init is woken onto this CPU, and the answer back.
    let mut answer = [0u8; 128];
    // The process's handle, and its lifeline if `tied`.
    let mut process = [0u64; 2];
    let mut sent = crate::call_reply(init, &message[..size], &handles, mine, &mut answer, &mut process, None);
    // init's end gone, nothing sent: the init kept has ended - asked once
    // more of the one started in its place. The handles are still ours.
    if let Err(crate::CallReplyError { error: crate::Error::PeerClosed, sent: false }) = sent {
        if let Some(again) = kept_again(Kept::Init, init) {
            sent = crate::call_reply(again, &message[..size], &handles, mine, &mut answer, &mut process, None);
        }
    }
    let reply = match sent {
        Ok(reply) => Ok(reply),
        Err(failed) if !failed.sent => {
            for handle in handles {
                let _ = crate::close(handle);
            }
            let _ = crate::close(mine);
            return Err(format!("init did not take the request: {:?}", failed.error));
        }
        // Sent, the wait broken off: the answer still comes to `mine`.
        Err(crate::CallReplyError { error: crate::Error::Interrupted, .. }) => crate::receive(mine, &mut answer, &mut process),
        Err(failed) => Err(failed.error),
    };
    // Sent but no answer taken (an error other than Interrupted, or the
    // receive after it failing - e.g. BufferTooSmall): the answer may be
    // waiting in `mine`, with the new process's handle in it. Closed
    // unread, the kernel buries the message and drops that handle - and
    // a DEBUG handle dropped that way reaches neither `debug::closed`
    // nor `debug::ended`, so a STOPPED child (`given.stopped`) would
    // wait before its first instruction for ever (TheJat-WSL's mail 328,
    // the same bug libc-drain-1 fixed in libc's ask_init). So: read
    // whatever came and close every handle in it first. Only on this
    // path - a normal start pays nothing.
    if reply.is_err() {
        drain(mine);
    }
    let _ = crate::close(mine);
    match reply {
        Ok((2, 1)) if &answer[..2] == b"ok" && !tied => Ok(Started { process: process[0], lifeline: None }),
        Ok((2, 2)) if &answer[..2] == b"ok" && tied => Ok(Started { process: process[0], lifeline: Some(process[1]) }),
        Ok((n, count)) => {
            // Not "ok", or not what was asked for, but handles came with
            // it: ours to close (as libc's `count > 0`), never left open.
            // A program started without the lifeline asked for is ended
            // first: a tied start never leaves one running untied.
            if n == 2 && &answer[..2] == b"ok" && count >= 1 {
                let _ = crate::kill(process[0]);
            }
            for &handle in &process[..count.min(process.len())] {
                let _ = crate::close(handle);
            }
            Err(String::from(core::str::from_utf8(&answer[..n.min(answer.len())]).unwrap_or("error")))
        }
        Err(error) => Err(format!("no answer from init: {error:?}")),
    }
}

/// Reads every message waiting in `end` and closes every handle that
/// came with them - so nothing sent to us is dropped unread by the
/// kernel (see the caller). Stops at the first empty poll or error.
fn drain(end: Handle) {
    let mut bytes = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    while let Ok(Some(_)) = crate::poll(&[end]) {
        match crate::receive(end, &mut bytes, &mut handles) {
            Ok((_, count)) => {
                for &handle in &handles[..count] {
                    let _ = crate::close(handle);
                }
            }
            Err(_) => return,
        }
    }
}
