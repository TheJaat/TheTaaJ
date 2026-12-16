//! Starting a program from the disk, from a program (K142's `debug`,
//! K60's `ipcbench`): the file read here and handed to init as a memory
//! object (abi::init::IMAGE), as libc's spawn does for C programs. The
//! process handle comes back - with KILL and DEBUG, as the starter's.
//!
//! Needs the services `init` and `files` (the shell gives them to
//! `with programs ...`, and to `debug`).

use crate::files::Files;
use crate::Handle;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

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
    /// Started stopped (`abi::init::STOPPED`, debug-server-2): its first
    /// thread waits before its first instruction, for the debugger that
    /// holds the returned handle (`op::WAIT` says `reason::ENTRY`).
    pub stopped: bool,
    /// Not to pass on the right to write the kernel's log (K111), which
    /// the program is otherwise given if this one has it.
    pub no_log: bool,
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
        Given { output, input: None, error: copy(crate::stderr()), screen: output.is_some() && crate::output_is_screen(), stopped: false, no_log: false, services: false }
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
    let close_given = || {
        for handle in [given.output, given.input, given.error].into_iter().flatten() {
            let _ = crate::close(handle);
        }
    };
    let services = crate::services().ok_or("given no services");
    let (init, files) = match services {
        Ok(services) => match (services.lookup("init"), services.lookup("files")) {
            (Ok(init), Ok(files)) => (init, Files::new(files)),
            _ => {
                close_given();
                return Err(String::from("not given init and the files"));
            }
        },
        Err(why) => {
            close_given();
            return Err(String::from(why));
        }
    };
    let path = [format!("/{name}"), format!("/bin/{name}")].into_iter().find(|path| files.size(path).is_ok()).unwrap_or_else(|| format!("/{name}"));
    let image = match files.size(&path) {
        Ok(size) if size > 0 && size <= abi::PROGRAM_IMAGE_MAX => match crate::memory_create(size) {
            Ok(image) if files.read_into(&path, image) == Ok(size) => {
                // Read-only for good (J58); still mapped writable by the
                // file service, it stays as it was.
                let _ = crate::memory_seal(image);
                image
            }
            Ok(image) => {
                let _ = crate::close(image);
                close_given();
                return Err(String::from("its file could not be read"));
            }
            Err(_) => {
                close_given();
                return Err(String::from("no memory for its file"));
            }
        },
        _ => {
            close_given();
            return Err(String::from("no such program on the disk"));
        }
    };
    let mut encoded = [0u8; abi::MESSAGE_MAX as usize];
    let Some(mut length) = abi::arguments::encode(arguments.iter().copied(), &mut encoded) else {
        let _ = crate::close(image);
        close_given();
        return Err(String::from("arguments too long"));
    };
    if !environment.is_empty() {
        let mut words = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
        let mut packed = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
        let packed_length = abi::arguments::encode(environment.iter().copied(), &mut words)
            .and_then(|words_length| abi::init::pack(&encoded[..length], &words[..words_length], &mut packed));
        let Some(packed_length) = packed_length else {
            let _ = crate::close(image);
            close_given();
            return Err(String::from("arguments and environment too long"));
        };
        encoded[..packed_length].copy_from_slice(&packed[..packed_length]);
        length = packed_length;
    }
    let mut flags = 0u64;
    // The handles in the flags' order (STDOUT, SERVICES, STDIN, STDERR,
    // GROUP), after the image; the reply's last. SCREEN brings no
    // handle: it says what the output is.
    let mut handles: Vec<Handle> = alloc::vec![image];
    if let Some(output) = given.output {
        flags |= abi::startup::STDOUT;
        if given.screen {
            flags |= abi::startup::SCREEN;
        }
        handles.push(output);
    }
    if given.services {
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
        handles.push(error);
    }
    // Its group of processes (K100, startup::GROUP in the request's
    // flags): a new one beside
    // this program, in this program's group - so a program started here
    // shares its starter's share (a service's helper the service's, a
    // job's the job's), though init starts it. Without one, init would
    // put it among the sessions.
    if let Ok(made) = crate::sched_group_create(None) {
        handles.push(made);
        flags |= abi::startup::GROUP;
    }
    let request = abi::init::Run {
        // The kernel's log (K111): passed on only if this program may.
        kind: abi::init::IMAGE
            | abi::init::REPLY
            | if crate::may_log() && !given.no_log { abi::init::LOG } else { 0 }
            | if given.stopped { abi::init::STOPPED } else { 0 }
            | if environment.is_empty() { 0 } else { abi::init::ENVIRONMENT },
        flags: flags as u16,
        name,
        directory: "",
        file: &path,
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
    if let Err(error) = crate::send(init, &message[..size], &handles) {
        for handle in handles {
            let _ = crate::close(handle);
        }
        let _ = crate::close(mine);
        return Err(format!("init did not take the request: {error:?}"));
    }
    let mut answer = [0u8; 128];
    let mut process = [0u64; 1];
    let reply = crate::receive(mine, &mut answer, &mut process);
    let _ = crate::close(mine);
    match reply {
        Ok((2, 1)) if &answer[..2] == b"ok" => Ok(process[0]),
        Ok((n, _)) => Err(String::from(core::str::from_utf8(&answer[..n]).unwrap_or("error"))),
        Err(error) => Err(format!("no answer from init: {error:?}")),
    }
}
