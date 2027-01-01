//! registry: the service that knows where the services are.
//!
//! Startup handle, from init:
//!   0  the admin channel (receive only): init's registrations
//!   1  the audit log
//!   2  its record of the requests it died serving (K148)
//!   3  its hold (K146)
//!
//! init tells it two kinds of thing (registry::protocol). "This handle
//! answers to this name" - and the registry keeps the handle. "Here is
//! a client's channel, and the names that exist on it" - and from then
//! on the registry answers that channel: a lookup of one of those names
//! gets a fresh copy of the handle, with the rights init said a client
//! is to have; a lookup of anything else gets "not found".
//!
//! A client may also ask for a narrower namespace, to give to a
//! program it starts: some of its own names, perhaps called something
//! else. The registry makes the channel, answers it like any other,
//! and forgets it when the last holder of its other end has gone.
//!
//! And `login` may give one with handles in it (GIVE, K108, users-2):
//! a user's session, whose `files` and `files.look` are the file
//! service's view of that user's home - channels registered nowhere.
//! Only a namespace init made with "registry.give" in it may; each
//! handle must be the sending end of a channel; the registry holds it
//! while a namespace means it, and keeps it in the hold with them.
//!
//! So the registry holds a handle to every service, which makes it as
//! trusted as init. It is kept small for that reason: the deciding is
//! in the `registry` crate, tested on the host, and what is here is
//! receiving, copying a handle, and sending.
//!
//! It keeps nothing of init's that cannot be told again. When it
//! ends, init starts another and repeats every registration; clients
//! keep their channels, and a lookup that was waiting is answered by
//! the new one. The narrowed namespaces nobody can repeat: each is left
//! in its hold, channel and names (registry-hold-1), and the next
//! registry takes them back. Only once it has been there for HOLD_AFTER:
//! most programs are done sooner, and starting one is not to cost two
//! messages more. (Until registry-hold-1 a program that was running
//! when the registry crashed found its channel closed, and could not ask
//! for anything again: a shell's every command failed from then on.)

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;
use core::fmt::Write;

use registry::protocol::{Admin, Request, BAD_REQUEST, GIVE, NOT_FOUND, OK};
use registry::{Miss, Table};
use taaj::rights::{DEBUG, DUPLICATE, KILL, POWER, READ, RECEIVE, SEND, TRANSFER, WRITE};
use taaj::{println, Buffer, Error, Handle};

taaj::program!(main);

const MESSAGE_MAX: usize = abi::MESSAGE_MAX as usize;

fn close_all(handles: &[Handle]) {
    for &handle in handles {
        let _ = taaj::close(handle);
    }
}

/// The rights a client's copy of a given handle (K108) is to carry, if
/// the handle may be given at all: the sending end of a channel - SEND
/// and DUPLICATE (the registry copies it for each lookup), and none of
/// RECEIVE (another's messages), KILL, DEBUG or POWER (a process, the
/// machine). A client gets SEND, READ and WRITE of what it had.
fn given_rights(handle: Handle) -> Option<u32> {
    let held = taaj::rights_of(handle);
    let needed = SEND | DUPLICATE;
    (held & needed == needed && held & (RECEIVE | KILL | DEBUG | POWER) == 0).then_some(held & (SEND | READ | WRITE))
}

/// Takes in one message from init. Whatever handle is not kept - the
/// message was not understood, the table is full, a name was replaced -
/// is closed: a handle nobody uses must not be left open, or the
/// channel behind it never looks closed to its other end.
fn admin(table: &mut Table<Handle>, message: &[u8], handles: &[Handle]) {
    // WITHDRAW comes with no handle (K78): the registry's copy of the
    // name's handle is closed, nothing else - clients keep theirs.
    if let (Some(Admin::Withdraw { name }), []) = (Admin::decode(message), handles) {
        match table.withdraw(name) {
            Some(copy) => {
                close_all(&[copy]);
                println!("[registry] {name} withdrawn");
            }
            None => println!("[registry] {name} withdrawn, and was not registered"),
        }
        return;
    }
    let (Some(request), &[handle]) = (Admin::decode(message), handles) else {
        println!("[registry] a message from init was not understood");
        return close_all(handles);
    };
    let kept = match request {
        Admin::Register { name, rights } => table.register(name, handle, rights).inspect_err(|_| {
            println!("[registry] a registration was dropped: the service {name:?} - {}", table.register_refused(name));
        }),
        Admin::Namespace { label, names } => {
            let kept = table.add_namespace(label, &names, handle);
            if kept.is_err() {
                println!("[registry] a registration was dropped: the namespace {label:?} - {}", table.namespace_refused(label, &names));
            }
            if kept.is_ok() {
                let mut line = Buffer::<1024>::new();
                for name in &names {
                    let _ = write!(line, " {name}");
                }
                println!("[registry] {label} may ask for:{}", core::str::from_utf8(line.as_bytes()).unwrap_or(" ?"));
            }
            kept
        }
        Admin::Withdraw { .. } => return close_all(&[handle]), // with a handle: not one
    };
    match kept {
        Ok(None) => {}
        Ok(Some(replaced)) => close_all(&[replaced]),
        // Said above, with the name and why (usb-hotplug-fix-1).
        Err(refused) => close_all(&[refused]),
    }
}

/// How long a program has its namespace before it is left in the hold:
/// 0.2 s.
const HOLD_AFTER: u64 = 20;

/// What was asked of the hold, whose answers come in the same order.
#[derive(Clone, Copy)]
enum Asked {
    /// The names kept - asked this many times before, each answered
    /// FAILED (gaps-1).
    List(u32),
    /// What is kept under this one - and as List's.
    Take(u64, u32),
}

/// The narrowed namespaces in the hold (K146).
struct Held {
    /// init answers on it once it is in its loop, so never waited for:
    /// the answers are read as clients' requests are.
    channel: Option<Handle>,
    asked: alloc::collections::VecDeque<Asked>,
    /// Each narrowed namespace's channel, the number it is or will be
    /// kept under, and when to keep it (None: it is).
    known: Vec<(Handle, u64, Option<u64>)>,
    /// The next number: of this life's own, as the last one's may still
    /// be in the hold.
    next: u64,
    /// The KEEPs and FORGETs init's queue had no room for, sent again in
    /// order (keeper-leak-1): a FORGET dropped, init kept the namespace -
    /// and keeper its channel and the handles given to it - for ever; a
    /// KEEP dropped, the namespace was lost at the next restart.
    owed: servicefile::backlog::Owed<(Vec<u8>, Vec<Handle>)>,
    /// A keep refused for the owed list's bounds was said.
    refused_said: bool,
    /// The LIST and TAKEs init's queue had no room for (gaps-1): asked
    /// again in order, at `asks_next`, never dropped. Before, a TAKE at a
    /// start refused for room was not asked again - its program's
    /// namespace stayed in the hold for ever, and the program lost it.
    asks: servicefile::backlog::Backlog<(u8, alloc::string::String, Asked)>,
    /// When to ask what waits in `asks` again, and the wait after that:
    /// FIRST_WAIT once one went, else doubling up to MOST_WAIT - as the
    /// owed keeps (`Owed::flush`). Never waited for here: init may be
    /// waiting on the registry.
    asks_next: u64,
    asks_wait: u64,
}

/// How many times one LIST or TAKE answered "init could not ask keeper"
/// (abi::keeper::FAILED) is asked again (gaps-1: before, it was dropped
/// as a refused one was), each after the asks' doubling wait (up to
/// MOST_WAIT ticks): five seconds at the least in all, besides init's
/// own wait of up to a second before each FAILED (keeper-leak-1's
/// `settle`).
const ASK_AGAIN_MAX: u32 = 20;

impl Held {
    fn new(channel: Option<Handle>) -> Held {
        let mut held = Held {
            channel,
            asked: Default::default(),
            known: Vec::new(),
            next: (taaj::ticks() << 16) | 1,
            owed: servicefile::backlog::Owed::new(),
            refused_said: false,
            asks: servicefile::backlog::Backlog::new(),
            asks_next: 0,
            asks_wait: servicefile::backlog::FIRST_WAIT,
        };
        held.ask(abi::keeper::LIST, "ns.", Asked::List(0));
        held
    }

    /// What is kept under `name` let go: now, or once init's queue has
    /// room - in order, never dropped.
    fn forget(&mut self, name: &str) {
        self.put(name, servicefile::backlog::Op::Forget);
    }

    /// `op` sent now if nothing is owed and init has room, else owed in
    /// place of anything owed under `name` (the last asked is what keeper
    /// must end with). A keep's copies are closed if refused.
    fn put(&mut self, name: &str, op: servicefile::backlog::Op<(Vec<u8>, Vec<Handle>)>) {
        use servicefile::backlog::{Op, Try};
        self.flush_owed();
        if self.owed.is_empty() {
            match Held::send_op(self.channel, name, &op) {
                Try::Sent => return,
                Try::Failed => {
                    if let Op::Keep((_, copies)) = op {
                        close_all(&copies);
                    }
                    return;
                }
                Try::Full => {}
            }
        }
        let handles = match &op {
            Op::Keep((_, copies)) => copies.len(),
            Op::Forget => 0,
        };
        match self.owed.owe(name, op, handles, taaj::ticks()) {
            Ok(Some((_, copies))) => close_all(&copies),
            Ok(None) => {}
            Err((_, copies)) => {
                // Once until the owed list has emptied.
                if !self.refused_said {
                    self.refused_said = true;
                    println!("[registry] {name} could not be kept: init's queue stayed full, and as many keeps as may wait wait already");
                }
                close_all(&copies);
            }
        }
    }

    fn send_op(channel: Option<Handle>, name: &str, op: &servicefile::backlog::Op<(Vec<u8>, Vec<Handle>)>) -> servicefile::backlog::Try {
        use servicefile::backlog::{Op, Try};
        let sent = match op {
            Op::Keep((data, copies)) => Held::send_on(channel, abi::keeper::KEEP, name, data, copies),
            Op::Forget => Held::send_on(channel, abi::keeper::FORGET, name, &[], &[]),
        };
        match sent {
            Ok(()) => Try::Sent,
            Err(Error::QueueFull) => Try::Full,
            Err(_) => Try::Failed,
        }
    }

    /// What is owed sent, as far as init's queue has room.
    fn flush_owed(&mut self) {
        if self.owed.is_empty() {
            return;
        }
        let channel = self.channel;
        for (sent, (_, copies)) in self.owed.flush(taaj::ticks(), |name, op| Held::send_op(channel, name, op)) {
            if !sent {
                close_all(&copies);
            }
        }
        if self.owed.is_empty() {
            self.refused_said = false;
        }
    }

    fn send_on(channel: Option<Handle>, op: u8, name: &str, data: &[u8], handles: &[Handle]) -> Result<(), Error> {
        let channel = channel.ok_or(Error::InvalidArgument)?;
        let mut message = alloc::vec![op, name.len() as u8];
        message.extend_from_slice(name.as_bytes());
        message.extend_from_slice(data);
        taaj::send(channel, &message, handles)
    }

    /// `op` of `name` asked of the hold, its answer awaited as `asked`:
    /// now if init has room and nothing asked waits, else in order after
    /// what waits (`flush_asks`). One refused for good (init's end gone)
    /// is not asked: nothing would answer it.
    fn ask(&mut self, op: u8, name: &str, asked: Asked) {
        let (channel, answers) = (self.channel, &mut self.asked);
        let waited = !self.asks.is_empty();
        let _ = self.asks.send((op, alloc::string::String::from(name), asked), |(op, name, asked)| Held::ask_on(channel, answers, *op, name, *asked));
        if !waited && !self.asks.is_empty() {
            self.asks_wait = servicefile::backlog::FIRST_WAIT;
            self.asks_next = taaj::ticks() + self.asks_wait;
        }
    }

    /// `ask`, not now: behind what waits, asked again after `tries`
    /// FAILED answers (gaps-1: init could not ask keeper just now, and
    /// asking again at once would only be FAILED again) - FIRST_WAIT
    /// doubled once for each, up to MOST_WAIT ticks.
    fn ask_later(&mut self, op: u8, name: &str, asked: Asked, tries: u32) {
        let _ = self.asks.send((op, alloc::string::String::from(name), asked), |_| servicefile::backlog::Try::Full);
        let wait = (servicefile::backlog::FIRST_WAIT << tries.min(16)).min(servicefile::backlog::MOST_WAIT);
        self.asks_next = self.asks_next.max(taaj::ticks() + wait);
    }

    fn ask_on(channel: Option<Handle>, answers: &mut alloc::collections::VecDeque<Asked>, op: u8, name: &str, asked: Asked) -> servicefile::backlog::Try {
        use servicefile::backlog::Try;
        match Held::send_on(channel, op, name, &[], &[]) {
            Ok(()) => {
                answers.push_back(asked);
                Try::Sent
            }
            Err(Error::QueueFull) => Try::Full,
            Err(_) => Try::Failed,
        }
    }

    /// What was asked and found no room asked again, oldest first, as
    /// far as init's queue has room.
    fn flush_asks(&mut self) {
        if self.asks.is_empty() {
            return;
        }
        let (channel, answers) = (self.channel, &mut self.asked);
        let before = self.asks.len();
        let _ = self.asks.flush(|(op, name, asked)| Held::ask_on(channel, answers, *op, name, *asked));
        let went = self.asks.len() < before;
        self.asks_wait = if went { servicefile::backlog::FIRST_WAIT } else { (self.asks_wait * 2).clamp(servicefile::backlog::FIRST_WAIT, servicefile::backlog::MOST_WAIT) };
        self.asks_next = taaj::ticks() + self.asks_wait;
    }

    /// A namespace was made for a program, answered on `channel`.
    fn made(&mut self, channel: Handle) {
        self.known.push((channel, self.next, Some(taaj::ticks() + HOLD_AFTER)));
        self.next += 1;
    }

    /// Its program has gone; `channel` is still open here.
    fn gone(&mut self, channel: Handle) {
        let Some(at) = self.known.iter().position(|known| known.0 == channel) else { return };
        let (_, number, due) = self.known.swap_remove(at);
        if due.is_none() {
            self.forget(&alloc::format!("ns.{number}"));
        }
    }

    /// When the next one is to be kept.
    fn wake(&self) -> Option<u64> {
        let asks = (!self.asks.is_empty()).then_some(self.asks_next);
        self.channel.and(self.known.iter().filter_map(|known| known.2).chain(self.owed.deadline()).chain(asks).min())
    }

    /// Those whose time has come, kept.
    fn keep(&mut self, table: &Table<Handle>) {
        // What is owed first, at its time; and what was asked and found
        // no room (gaps-1).
        if self.owed.deadline().is_some_and(|when| taaj::ticks() >= when) {
            self.flush_owed();
        }
        if !self.asks.is_empty() && taaj::ticks() >= self.asks_next {
            self.flush_asks();
        }
        let now = taaj::ticks();
        for at in 0..self.known.len() {
            let (channel, number, Some(due)) = self.known[at] else { continue };
            if due > now {
                continue;
            }
            self.known[at].2 = None;
            let Some(index) = table.channels().position(|&c| c == channel) else { continue };
            let Some(described) = table.describe(index).filter(|bytes| bytes.len() <= abi::keeper::DATA_MAX) else { continue };
            // The channel, then copies of the handles given to it (K108),
            // in the order its description numbers them.
            let mut copies = Vec::new();
            for &handle in core::iter::once(&channel).chain(table.given_of(index)) {
                match taaj::duplicate(handle, taaj::rights_of(handle)) {
                    Ok(copy) => copies.push(copy),
                    Err(_) => break,
                }
            }
            if copies.len() != 1 + table.given_of(index).len() || copies.len() > abi::MESSAGE_HANDLES_MAX as usize {
                close_all(&copies);
                continue;
            }
            self.put(&alloc::format!("ns.{number}"), servicefile::backlog::Op::Keep((described, copies)));
        }
    }

    /// An answer from the hold: what the last registry left there. By
    /// now init has said everything of its own - it did as it started
    /// this process, before it read anything asked here.
    fn answered(&mut self, table: &mut Table<Handle>, message: &[u8], handles: &[Handle]) {
        // init could not ask keeper (FAILED): neither what is kept nor
        // "nothing kept" - asked again (gaps-1), behind anything asked
        // since, whose answers come first.
        if abi::keeper::taken(message.first().copied()).is_none() {
            close_all(handles);
            let (op, name, again) = match self.asked.pop_front() {
                None => return,
                Some(Asked::List(tries)) => (abi::keeper::LIST, alloc::string::String::from("ns."), Asked::List(tries + 1)),
                Some(Asked::Take(number, tries)) => (abi::keeper::TAKE, alloc::format!("ns.{number}"), Asked::Take(number, tries + 1)),
            };
            let (Asked::List(tries) | Asked::Take(_, tries)) = again;
            if tries > ASK_AGAIN_MAX {
                println!("[registry] init could not ask the hold for {name} {ASK_AGAIN_MAX} times: given up on");
                return;
            }
            self.ask_later(op, &name, again, tries);
            return;
        }
        let kept = message.split_first().filter(|(&status, _)| status == abi::keeper::OK).map(|(_, rest)| rest);
        match (self.asked.pop_front(), kept, handles) {
            (Some(Asked::List(_)), Some(names), []) => {
                let numbers = names.split(|&b| b == b'\n').filter_map(|name| core::str::from_utf8(name).ok()?.strip_prefix("ns.")?.parse().ok());
                let numbers: Vec<u64> = numbers.collect();
                if !numbers.is_empty() {
                    println!("[registry] started again: {} programs' namespaces taken back", numbers.len());
                }
                for number in numbers {
                    self.ask(abi::keeper::TAKE, &alloc::format!("ns.{number}"), Asked::Take(number, 0));
                }
            }
            (Some(Asked::Take(number, _)), Some(described), &[channel, ref given @ ..]) => {
                // Handles given to it (K108) come after its channel; one
                // that may not be given is not taken back.
                let rights: Option<Vec<(Handle, u32)>> = given.iter().map(|&handle| given_rights(handle).map(|rights| (handle, rights))).collect();
                let restored = match rights {
                    Some(given) => table.restore_given(described, channel, given),
                    None => Err((channel, given.to_vec())),
                };
                match restored {
                    Ok(()) => {
                        self.known.push((channel, number, None));
                        close_all(&table.release());
                    }
                    Err((channel, given)) => {
                        println!("[registry] a program's namespace could not be taken back");
                        close_all(&[channel]);
                        close_all(&given);
                        self.forget(&alloc::format!("ns.{number}"));
                    }
                }
            }
            _ => close_all(handles),
        }
    }
}

/// The audit log's channel (K113): 0 if none was given.
static AUDIT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// The names `taaj::with_mounts` asks for at every program's start,
/// both kinds (`Miss::is_said`).
fn probed_names() -> [&'static str; 2 * taaj::MOUNTS.len()] {
    let mut names = [""; 2 * taaj::MOUNTS.len()];
    for (i, &(_, name, look)) in taaj::MOUNTS.iter().enumerate() {
        names[2 * i] = name;
        names[2 * i + 1] = look;
    }
    names
}

/// Says in the log and the audit log (K113) who was given what.
fn tell(line: &str) {
    println!("[registry] {line}");
    let audit = AUDIT.load(core::sync::atomic::Ordering::Relaxed);
    if audit != 0 {
        let mut record = alloc::vec![abi::audit::RECORD];
        record.extend_from_slice(alloc::format!("registry: {line}").as_bytes());
        let _ = taaj::send(audit, &record, &[]);
    }
}

/// Answers one request from the client whose namespace is at `index`.
/// `reply` is where the answer goes; it is closed by the caller.
/// `given` are the handles that came after it - GIVE's (K108), and only
/// GIVE's: they are the registry's to keep or close.
fn serve(table: &mut Table<Handle>, held: &mut Held, index: usize, message: &[u8], reply: Handle, given: &[Handle]) {
    let request = Request::decode(message);
    if !given.is_empty() && !matches!(request, Some(Request::Give { .. })) {
        close_all(given);
        let _ = taaj::send(reply, &[BAD_REQUEST], &[]);
        return;
    }
    match request {
        Some(Request::Lookup(name)) => {
            let found = table.lookup(index, name).map_err(|miss| {
                let why = match miss {
                    Miss::NotInNamespace => "it is not in its namespace",
                    Miss::NotRegistered => "nothing is registered under that name",
                };
                // "swap" is asked for by every heap that may be swapped
                // (swap-default-1), once, as it first grows: by programs
                // not given it, and by services started before swapd or
                // on a machine without it. Neither is news: not said.
                (why, name != "swap" && miss.is_said(name, &probed_names()))
            });
            // A copy for this client: the rights init said, and the
            // right to be sent - without which it could not leave here.
            let copy = found.and_then(|(&handle, rights)| taaj::duplicate(handle, rights | TRANSFER).map_err(|_| ("it could not be copied", true)));
            match copy {
                Ok(copy) => {
                    if taaj::send(reply, &[OK], &[copy]).is_err() {
                        let _ = taaj::close(copy); // not sent: still ours
                    }
                }
                Err((why, said)) => {
                    if said {
                        println!("[registry] {} asked for {name:?}: {why}", table.label(index));
                    }
                    let _ = taaj::send(reply, &[NOT_FOUND], &[]);
                }
            }
        }
        Some(Request::List) => {
            let mut answer = [0u8; MESSAGE_MAX];
            // NAMES_MAX names of NAME_MAX bytes fit (4224 of 16 KiB); if
            // they ever did not, NOT_FOUND - never an OK with fewer
            // names (k261-cargo-2: libc's posix_spawn reads the list to
            // know what not to pass on).
            let length = registry::protocol::list_reply(table.list(index).into_iter(), &mut answer);
            if answer[0] != OK {
                println!("[registry] {}'s names do not fit a reply: refused", table.label(index));
            }
            let _ = taaj::send(reply, &answer[..length], &[]);
        }
        Some(Request::Narrow { label, names }) => {
            // A new channel: one end kept here and answered like any
            // client's, the other sent to the asker - to pass on.
            let made = taaj::channel_create().ok().and_then(|(ours, theirs)| match table.narrow(index, label, &names, ours) {
                Ok(()) => {
                    held.made(ours);
                    Some(theirs)
                }
                Err(ours) => {
                    close_all(&[ours, theirs]);
                    None
                }
            });
            let mut line = Buffer::<1024>::new();
            for (new, old) in &names {
                let _ = if new == old { write!(line, " {new}") } else { write!(line, " {new}={old}") };
            }
            let line = core::str::from_utf8(line.as_bytes()).unwrap_or(" ?");
            match made {
                Some(theirs) => {
                    // And the audit log (K113): who was given what.
                    tell(&alloc::format!("{} gave {label}:{line}", table.label(index)));
                    if taaj::send(reply, &[OK], &[theirs]).is_err() {
                        // Not sent: closing it leaves the new
                        // namespace with no client, and it is
                        // forgotten like any other whose client left.
                        let _ = taaj::close(theirs);
                    }
                }
                None => {
                    println!("[registry] {} could not give {label}:{line}", table.label(index));
                    let _ = taaj::send(reply, &[NOT_FOUND], &[]);
                }
            }
        }
        Some(Request::Give { label, given: names_given, names }) => {
            let mut line = Buffer::<1024>::new();
            for name in &names_given {
                let _ = write!(line, " {name}=(given)");
            }
            for (new, old) in &names {
                let _ = if new == old { write!(line, " {new}") } else { write!(line, " {new}={old}") };
            }
            let line = alloc::string::String::from(core::str::from_utf8(line.as_bytes()).unwrap_or(" ?"));
            // As many handles as names for them, each one that may be given.
            let rights: Option<Vec<u32>> = given.iter().map(|&handle| given_rights(handle)).collect();
            let rights = rights.filter(|rights| rights.len() == names_given.len());
            let made = match (rights, taaj::channel_create()) {
                (Some(rights), Ok((ours, theirs))) => {
                    let handed: Vec<(&str, Handle, u32)> = names_given.iter().zip(given).zip(rights).map(|((&name, &handle), rights)| (name, handle, rights)).collect();
                    match table.give(index, label, handed, &names, ours) {
                        Ok(()) => {
                            held.made(ours);
                            Some(theirs)
                        }
                        Err((ours, handed_back)) => {
                            close_all(&[ours, theirs]);
                            close_all(&handed_back);
                            None
                        }
                    }
                }
                (_, made) => {
                    if let Ok((ours, theirs)) = made {
                        close_all(&[ours, theirs]);
                    }
                    close_all(given);
                    None
                }
            };
            match made {
                Some(theirs) => {
                    tell(&alloc::format!("{} gave {label}:{line}", table.label(index)));
                    if taaj::send(reply, &[OK], &[theirs]).is_err() {
                        // As NARROW's: forgotten with no client, and
                        // the given handles with it.
                        let _ = taaj::close(theirs);
                    }
                }
                None => {
                    println!("[registry] {} could not give {label}:{line}", table.label(index));
                    let _ = taaj::send(reply, &[NOT_FOUND], &[]);
                }
            }
        }
        // (Crash comes with nowhere to answer: `main`.)
        Some(Request::Crash) | None => {
            let _ = taaj::send(reply, &[BAD_REQUEST], &[]);
        }
    }
}

fn main() -> i64 {
    // The audit log's channel (K113), if given: the names it hands out
    // are said there.
    if let Some(audit) = taaj::startup_handle(1) {
        AUDIT.store(audit, core::sync::atomic::Ordering::Relaxed);
    }
    let Some(init) = taaj::startup_handle(0) else {
        println!("[registry] started without its channel from init");
        return 1;
    };
    // The requests it died serving (K148): one that did twice is refused.
    let mut crashes = taaj::crash_record().map(|(crashes, died)| {
        if let Some((hash, deaths)) = died {
            println!("[registry] the last one died serving a request ({hash:016x}), its death number {deaths}");
        }
        crashes
    });
    let mut held = Held::new(taaj::hold::Hold::find().map(|hold| hold.channel()));
    println!("[registry] ready");
    let mut table: Table<Handle> = Table::new();
    let mut message = [0u8; MESSAGE_MAX];
    // Room for the most handles a message can carry: one that did not
    // fit would stay at the head of its queue for ever.
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    // Everything it waits on is a key of one port (K286): init's channel,
    // the hold's, and every namespace's channel, keyed by its handle - a
    // namespace's place in the table moves as others are removed, its
    // handle does not. Until K286 it waited on them all with one
    // object_wait, which takes 32 handles at most: 30 namespaces, and
    // swap-default-1's namespace for every service overflowed it (707
    // registrations dropped in one boot). A port costs as many as are
    // ready, not as many as are bound.
    let Ok(port) = taaj::port_create() else {
        println!("[registry] no port to wait on");
        return 2;
    };
    // The namespace channels bound now. A key handed out sleeps until it
    // is bound again: taken out of here when it is, and bound again by
    // `arm` once served, if its namespace is still there.
    let mut armed: Vec<Handle> = Vec::new();
    let hold_bound = match held.channel {
        Some(channel) => taaj::port_bind(port, channel, KEY_HOLD, abi::wait::READY).is_ok(),
        None => true,
    };
    if taaj::port_bind(port, init, KEY_INIT, abi::wait::READY).is_err() || !hold_bound {
        println!("[registry] cannot watch its channels");
        return 2;
    }
    let mut ready = [0u64; 64];
    loop {
        // What init has said comes first, all of it: a client must not
        // be answered from a table that is only half filled. init
        // sends the services before the namespaces, so by the time a
        // client's channel is known here, so is everything it may find.
        if !drain(init, &mut table, &mut message, &mut handles) {
            return 0; // init is gone: so is the system
        }
        held.keep(&table);
        if !arm(port, &table, &mut armed) {
            return 2;
        }
        let count = match taaj::port_wait(port, &mut ready, held.wake()) {
            Ok(Some(count)) => count,
            Ok(None) => continue,
            Err(error) => {
                println!("[registry] cannot wait: {error:?}");
                return 2;
            }
        };
        for &key in &ready[..count] {
            match key {
                // Drained at the top of the loop, after this batch.
                KEY_INIT => {
                    if taaj::port_bind(port, init, KEY_INIT, abi::wait::READY).is_err() {
                        return 2;
                    }
                }
                KEY_HOLD => {
                    let Some(channel) = held.channel else { continue };
                    if !matches!(taaj::poll(&[channel]), Ok(Some(_))) {
                        if taaj::port_bind(port, channel, KEY_HOLD, abi::wait::READY).is_err() {
                            return 2;
                        }
                        continue;
                    }
                    match taaj::receive(channel, &mut message, &mut handles) {
                        Ok((length, count)) => {
                            held.answered(&mut table, &message[..length], &handles[..count]);
                            if taaj::port_bind(port, channel, KEY_HOLD, abi::wait::READY).is_err() {
                                return 2;
                            }
                        }
                        // The hold gone: not watched again.
                        Err(_) => held.channel = None,
                    }
                }
                channel => {
                    // Handed out: asleep until bound again (`arm`).
                    armed.retain(|&bound| bound != channel);
                    // What the key stands for now: a namespace removed
                    // earlier in this batch is not in the table, and a
                    // handle closed then may name a new namespace since,
                    // whose channel may be empty - read, it would wait.
                    // Not ready: `arm` binds it again, and on.
                    // init first, before every request, as when one was
                    // served a turn: a batch of many is no reason to
                    // answer from a table init has more to say to.
                    if !drain(init, &mut table, &mut message, &mut handles) {
                        return 0;
                    }
                    let Some(index) = table.channels().position(|&bound| bound == channel) else { continue };
                    if !matches!(taaj::poll(&[channel]), Ok(Some(_))) {
                        continue;
                    }
                    if take(&mut table, &mut held, &mut crashes, index, channel, &mut message, &mut handles) {
                        return 1;
                    }
                }
            }
        }
    }
}

/// The keys of the registry's own channels. A namespace's key is its
/// channel's handle, which is never either.
const KEY_INIT: u64 = u64::MAX;
const KEY_HOLD: u64 = u64::MAX - 1;

/// Everything init has said, taken in. False if init is gone.
fn drain(init: Handle, table: &mut Table<Handle>, message: &mut [u8], handles: &mut [Handle]) -> bool {
    while let Ok(Some(_)) = taaj::poll(&[init]) {
        match taaj::receive(init, message, handles) {
            Ok((length, count)) => admin(table, &message[..length], &handles[..count]),
            Err(_) => return false,
        }
    }
    true
}

/// The port's namespace keys made the table's: each namespace channel not
/// bound is bound, and each bound with no namespace now is unbound. False
/// if the port refused a binding - a namespace never served again would
/// leave its programs waiting for good; init starts another registry.
fn arm(port: Handle, table: &Table<Handle>, armed: &mut Vec<Handle>) -> bool {
    armed.retain(|&channel| {
        let kept = table.channels().any(|&bound| bound == channel);
        if !kept {
            let _ = taaj::port_unbind(port, channel);
        }
        kept
    });
    for &channel in table.channels() {
        if !armed.contains(&channel) {
            if let Err(error) = taaj::port_bind(port, channel, channel, abi::wait::READY) {
                println!("[registry] cannot watch a namespace: {error:?}");
                return false;
            }
            armed.push(channel);
        }
    }
    true
}

/// One message on namespace `index`'s channel, `channel`: a request
/// answered, or the namespace gone. True if the registry is to end (a
/// crash asked for, by one who may).
fn take(table: &mut Table<Handle>, held: &mut Held, crashes: &mut Option<servicefile::crashes::Crashes<'static>>, index: usize, channel: Handle, message: &mut [u8], handles: &mut [Handle]) -> bool {
    match taaj::receive(channel, message, handles) {
        // A request brings exactly one handle: where to answer.
        // GIVE (K108) brings the handles it gives after that one.
        Ok((length, count)) if count == 1 || (count > 1 && message[0] == GIVE) => {
            let begun = crashes.as_mut().map_or(Ok(()), |crashes| crashes.begin(&message[..length]));
            match begun {
                Ok(()) => serve(table, held, index, &message[..length], handles[0], &handles[1..count]),
                Err(deaths) => {
                    println!("[registry] {} asked what this died serving {deaths} times: refused", table.label(index));
                    let _ = taaj::send(handles[0], &[BAD_REQUEST], &[]);
                    close_all(&handles[1..count]);
                }
            }
            if let Some(crashes) = crashes.as_mut() {
                crashes.end();
            }
            let _ = taaj::close(handles[0]);
        }
        Ok((length, count)) => {
            // None: nowhere to answer - though a crash needs none.
            // A test, for who may ask on a channel init made: the
            // shell. Any program could until registry-hold-1, and
            // five times in half a minute ended the registry for good.
            if count == 0 && Request::decode(&message[..length]) == Some(Request::Crash) {
                if table.describe(index).is_none() {
                    println!("[registry] asked to crash (a test)");
                    return true;
                }
                println!("[registry] {} may not ask for a crash", table.label(index));
            }
            close_all(&handles[..count]);
        }
        // Every sender has gone: the namespace has no client. Its key
        // is unbound by `arm`, which finds it no longer in the table.
        Err(_) => {
            if let Some(channel) = table.remove_namespace(index) {
                held.gone(channel);
                let _ = taaj::close(channel);
                // And the handles given to it (K108) that no other
                // namespace means.
                close_all(&table.release());
            }
        }
    }
    false
}
