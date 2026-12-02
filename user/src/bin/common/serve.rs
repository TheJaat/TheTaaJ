//! The file protocol's server side, as a program runs it: requests on
//! channels in, answers out, and the streams and open files a client
//! asks for (J60) - for any store. `fs` serves the disk or memory with
//! it, `dev` its devices (J65). (Not a program: cargo builds the files
//! directly in src/bin, and each of the two includes this.)
//!
//! The protocol itself, each request's answer, is the `fileserver`
//! crate's, tested on the host; here it is only connected to channels.

use alloc::string::String;
use alloc::vec::Vec;

use fileserver::nodes::{NodeId, ROOT, ROOT_READ_ONLY};
use fileserver::protocol::{self, Request, Status, MESSAGE_MAX};
use fileserver::watch::{self, Change, What};
use fileserver::{Nodes, Store, Stream};
use taaj::{println, Error, Handle};

/// A READ_INTO: the file's bytes, straight into the memory object the
/// client sent. The reply, or None if the message was not a READ_INTO
/// or the object cannot be mapped for writing (then there is no answer
/// worth sending: the client sees its reply channel closed).
fn read_into(store: &mut impl Store, nodes: &Nodes, node: NodeId, message: &[u8], memory: Handle, reply: &mut [u8; MESSAGE_MAX]) -> Option<usize> {
    let size = usize::try_from(taaj::memory_size(memory).ok()?).ok()?;
    let base = match taaj::memory_map(memory, true) {
        Ok(base) => base,
        Err(error) => {
            println!("[fs] a READ_INTO's {size} bytes could not be mapped: {error:?}");
            return None;
        }
    };
    // SAFETY: the mapping is `size` bytes long, writable, and ours until
    // it is unmapped below; nothing else in this program touches it.
    let into = unsafe { core::slice::from_raw_parts_mut(base, size) };
    let length = nodes.serve_into(store, node, message, into, reply);
    let _ = taaj::memory_unmap(base);
    length
}

/// A WRITE_FROM: the bytes, straight from the memory object the client
/// sent. The reply, or None if the object cannot be mapped.
fn write_from(store: &mut impl Store, nodes: &mut Nodes, node: NodeId, message: &[u8], memory: Handle, reply: &mut [u8; MESSAGE_MAX]) -> Option<usize> {
    let size = usize::try_from(taaj::memory_size(memory).ok()?).ok()?;
    let base = taaj::memory_map(memory, false).ok()?;
    // SAFETY: the mapping is `size` bytes long and ours until it is
    // unmapped below; it is only read.
    let from = unsafe { core::slice::from_raw_parts(base, size) };
    let length = nodes.serve_from(store, node, message, from, reply);
    let _ = taaj::memory_unmap(base);
    length
}

/// A stream this service keeps: the channel it travels on, and what it
/// is.
struct Open {
    channel: Handle,
    /// Its number in the port's keys.
    id: u64,
    stream: Stream,
    /// An input stream whose next message found no room in the channel.
    full: bool,
}

/// Most messages taken from or sent on one stream at a time, so that
/// one busy stream does not keep the requests waiting.
const STREAM_TURN: usize = 64;

/// Most requests answered in one group (J71): one commit for all of
/// them, their answers sent after it. A request waits for the others in
/// its group to be served - at most this many - and then for one commit
/// instead of its own.
const GROUP_MAX: usize = 32;

/// An answer kept until its group's commit is on the disk.
struct Answer {
    to: Handle,
    bytes: Vec<u8>,
}

/// What serving one ready channel came to.
enum Served {
    /// An answer, to send once the group is committed.
    Answer(Answer),
    /// Nothing to answer: stream bytes taken, an open file closed, a
    /// message that was not a request.
    Nothing,
    /// A STALL request: its answer, then silence for this many ticks.
    Stall(Answer, u64),
    /// The request channel's last sender is gone: the service ends,
    /// once the group is answered.
    End,
    /// Waiting or receiving failed: the service ends with this code.
    Fail(i64),
}

/// A watch a client asked for (J69): the end of its channel the service
/// keeps, and what it watches.
struct Watcher {
    channel: Handle,
    path: String,
    directory: bool,
    /// Its name in the hold (K146): "watch.KEY".
    key: u64,
    /// An event found the channel full: OVERFLOWED goes first, as soon
    /// as there is room.
    overflowed: bool,
}

/// Everything the service keeps between requests.
struct Service<'a, S: Store> {
    name: &'a str,
    store: &'a mut S,
    nodes: Nodes,
    /// The root open to change: requests on it may change files.
    requests: Handle,
    /// The root open to read only, while anyone holds its other end.
    look: Option<Handle>,
    streams: Vec<Open>,
    /// The open files and directories: each its channel, node, and
    /// number in the port's keys.
    opened: Vec<(Handle, NodeId, u64)>,
    /// The watches (J69): each its channel, what it watches, and
    /// whether events were lost on it since the last that went.
    watchers: Vec<Watcher>,
    /// The requests this service died serving (K148), if init keeps a
    /// record for it.
    crashes: Option<servicefile::crashes::Crashes<'static>>,
    /// Where it leaves its clients' channels (K146), if it has a hold:
    /// each open node's and each watch's, taken back when it is started
    /// again.
    hold: Option<taaj::hold::Hold>,
    message: [u8; MESSAGE_MAX],
    reply: [u8; MESSAGE_MAX],
}

// Every channel the service waits on is bound to one port (K?-port), each
// under a key that says what it is: the root's two, then a kind in the
// high half and a number of its own in the low. A wait costs what is
// ready, not what is open; the open files are no longer bounded by what
// one object_wait takes. A key handed out sleeps until bound again: each
// channel is bound again once it has been served.
const REQUESTS: u64 = 0;
const LOOK: u64 = 1;
/// A stream's channel: messages for an output stream, or its reader gone.
const STREAM: u64 = 1 << 32;
/// An input stream's channel has room again.
const ROOM: u64 = 2 << 32;
/// An open file's or directory's channel.
const NODE: u64 = 3 << 32;
const KIND: u64 = !0xFFFF_FFFF;

/// The service's port: what closing a stream unbinds it from.
static PORT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

fn port() -> Handle {
    PORT.load(core::sync::atomic::Ordering::Relaxed)
}

/// `channel` bound (again) under `key`, to hear when it has a message.
fn bind(channel: Handle, key: u64) {
    let _ = taaj::port_bind(port(), channel, key, abi::wait::READY);
}

/// Serves `store` until nobody holds the other end of `requests`: the
/// root, open to change; `look`, if given, the root open to read only.
/// `name` is how this service signs what it prints. Returns the exit
/// code.
///
/// Group commits (J71). Once a channel is ready, every request already
/// waiting - on any channel, up to GROUP_MAX - is served before any is
/// answered, with the store holding: their changes go to the disk in
/// one commit, and the answers go out after it, so an answer still
/// means "on the disk". A program alone never waits for a group: its
/// next request comes only after its answer, and a group of one is a
/// commit of one, as before. Many programs at once share commits, and
/// each costs the disk far less (journal entry 226).
pub fn serve<S: Store>(name: &str, store: &mut S, requests: Handle, look: Option<Handle>) -> i64 {
    let nodes = Nodes::new(store);
    let mut service = Service {
        name,
        store,
        nodes,
        requests,
        look,
        streams: Vec::new(),
        opened: Vec::new(),
        watchers: Vec::new(),
        crashes: None,
        hold: taaj::hold::Hold::find(),
        message: [0u8; MESSAGE_MAX],
        reply: [0u8; MESSAGE_MAX],
    };
    // The record of requests that crashed this service (K148): whether
    // the last process died serving one.
    if let Some((crashes, died)) = taaj::crash_record() {
        if let Some((hash, deaths)) = died {
            let refused = if deaths >= servicefile::crashes::REFUSED_AFTER { ": refused from now on" } else { "" };
            let times = if deaths == 1 { alloc::string::String::from("once") } else { alloc::format!("{deaths} times") };
            println!("[{name}] the last one died serving a request ({hash:016x}): {times} now{refused}");
        }
        service.crashes = Some(crashes);
    }

    let Ok(port) = taaj::port_create() else {
        println!("[{name}] no port to wait on");
        return 2;
    };
    PORT.store(port, core::sync::atomic::Ordering::Relaxed);
    bind(requests, REQUESTS);
    if let Some(look) = look {
        bind(look, LOOK);
    }
    // What the last process left in the hold (K146), once the port is
    // there to bind them to: its open nodes and watches, served again -
    // the clients never know it was started again. Each is kept anew
    // under its new key.
    if let Some(hold) = service.hold.as_ref() {
        let (mut nodes_back, mut watches_back, mut lost) = (0, 0, 0);
        for name in hold.list("node.") {
            let taken = hold.take(&name);
            hold.forget(&name);
            let Some((bytes, handles)) = taken else { continue };
            match (service.nodes.restore(service.store, &bytes), &handles[..]) {
                (Some(node), &[channel]) => {
                    let id = next_id();
                    hold.keep(&alloc::format!("node.{id}"), &bytes, &[channel]);
                    service.opened.push((channel, node, id));
                    bind(channel, NODE | id);
                    nodes_back += 1;
                }
                (node, _) => {
                    if let Some(node) = node {
                        service.nodes.close(service.store, node);
                    }
                    for handle in handles {
                        let _ = taaj::close(handle);
                    }
                    lost += 1;
                }
            }
        }
        for name in hold.list("watch.") {
            let taken = hold.take(&name);
            hold.forget(&name);
            let Some((bytes, handles)) = taken else { continue };
            match (bytes.split_first(), &handles[..]) {
                (Some((&directory, path)), &[channel]) if core::str::from_utf8(path).is_ok() => {
                    let key = next_id();
                    hold.keep(&alloc::format!("watch.{key}"), &bytes, &[channel]);
                    let path = String::from(core::str::from_utf8(path).unwrap_or(""));
                    service.watchers.push(Watcher { channel, path, directory: directory == 1, key, overflowed: false });
                    watches_back += 1;
                }
                _ => {
                    for handle in handles {
                        let _ = taaj::close(handle);
                    }
                    lost += 1;
                }
            }
        }
        if nodes_back + watches_back + lost > 0 {
            println!("[{name}] taken back from the last one: {nodes_back} open files and directories, {watches_back} watches; {lost} gone");
        }
    }
    let mut answers: Vec<Answer> = Vec::new();
    let mut keys = [0u64; 1];
    loop {
        send_inputs(service.store, &mut service.streams, &mut service.message);
        // An input stream that found no room, or has more to send: told
        // when there is room (K64's WRITABLE, through the port).
        for open in service.streams.iter().filter(|open| open.full) {
            let _ = taaj::port_bind(port, open.channel, ROOM | open.id, abi::wait::WRITABLE);
        }
        let mut from = match taaj::port_wait(port, &mut keys, None) {
            Ok(Some(_)) => keys[0],
            Ok(None) => continue,
            Err(error) => {
                println!("[{name}] cannot wait: {error:?}");
                return 2;
            }
        };

        // The group: this request, and every one already waiting.
        service.store.hold();
        let mut stall = None;
        let mut end = None;
        let mut served = 0;
        loop {
            match serve_one(&mut service, from) {
                Served::Answer(answer) => answers.push(answer),
                Served::Nothing => {}
                Served::Stall(answer, ticks) => {
                    answers.push(answer);
                    stall = Some(ticks);
                }
                Served::End => end = Some(0),
                Served::Fail(code) => end = Some(code),
            }
            served += 1;
            if stall.is_some() || end.is_some() || served >= GROUP_MAX {
                break;
            }
            match taaj::port_wait(port, &mut keys, Some(taaj::ticks())) {
                Ok(Some(_)) => from = keys[0],
                _ => break,
            }
        }

        // On the disk, then answered.
        if let Err(status) = service.store.commit_held() {
            // Every answer said what its request did, and none of it is
            // on the disk: each is told so instead. What this service
            // keeps in memory - the open files' paths, renamed with the
            // tree - is no longer what the disk holds, so it ends, and
            // init starts it again from what the disk does hold.
            println!("[{name}] cannot write the disk: {}; {} requests answered with that, and ending", status.describe(), answers.len());
            for answer in answers.drain(..) {
                let _ = taaj::send(answer.to, &[status as u8], &[]);
                let _ = taaj::close(answer.to);
            }
            return 3;
        }
        for answer in answers.drain(..) {
            // A client that gave up has closed its end: nothing to do.
            let _ = taaj::send(answer.to, &answer.bytes, &[]);
            let _ = taaj::close(answer.to);
        }
        // And the watches told what changed: on the disk, and answered.
        let changes = service.nodes.take_changes();
        tell_watchers(&mut service.watchers, &changes, service.hold.as_ref());
        if let Some(code) = end {
            return code;
        }
        // The test of a service that stops answering: answered - so
        // the one who asked is not the one kept waiting - then silence.
        if let Some(ticks) = stall {
            println!("[{name}] asked to stall: answering nothing for {ticks} ticks");
            taaj::sleep(ticks);
            println!("[{name}] answering again");
        }
    }
}

/// Serves what the channel under port key `key` has: a stream's
/// messages, or one request. A request's answer is returned, not sent: it
/// goes once its group is on the disk. The channel is bound again if it
/// stays.
fn serve_one<S: Store>(service: &mut Service<S>, key: u64) -> Served {
    // Changes are noted only while someone watches (J69).
    service.nodes.watching = !service.watchers.is_empty();
    match key & KIND {
        STREAM => {
            if let Some(index) = service.streams.iter().position(|open| open.id == key & !KIND) {
                if take_from(service.store, &mut service.nodes, &mut service.streams, index, &mut service.message) {
                    bind(service.streams[index].channel, key);
                }
            }
            return Served::Nothing;
        }
        // Room on an input stream: the loop's send_inputs sends.
        ROOM => return Served::Nothing,
        _ => {}
    }
    let (channel, from) = match key {
        REQUESTS => (service.requests, 0),
        LOOK => match service.look {
            Some(look) => (look, 1),
            None => return Served::Nothing,
        },
        _ => match service.opened.iter().position(|&(_, _, id)| NODE | id == key) {
            Some(index) => (service.opened[index].0, 2 + index),
            None => return Served::Nothing,
        },
    };
    let served = serve_request(service, channel, from);
    // Served, and the service lived: no request in the record (K148).
    if let Some(crashes) = service.crashes.as_mut() {
        crashes.end();
    }
    // Still there: bound again, for its next request.
    let stays = match from {
        0 => !matches!(served, Served::End | Served::Fail(_)),
        1 => service.look.is_some(),
        _ => service.opened.iter().any(|&(c, _, _)| c == channel),
    };
    if stays {
        bind(channel, key);
    }
    served
}

/// One request on `channel`: the root's (`from` 0), the read-only
/// root's (1), or open node `from - 2`'s.
fn serve_request<S: Store>(service: &mut Service<S>, channel: Handle, from: usize) -> Served {
    // Before any request is served, every output stream is emptied into
    // its file: a program that waited for another to end, and then reads
    // what it wrote, finds all of it there.
    empty_outputs(service.store, &mut service.nodes, &mut service.streams, &mut service.message);
    let node = match from {
        0 => ROOT,
        1 => ROOT_READ_ONLY,
        _ => service.opened[from - 2].1,
    };
    let name = service.name;
    let (store, nodes, message, reply) = (&mut *service.store, &mut service.nodes, &mut service.message, &mut service.reply);
    // Room for the largest message and the most handles one can carry:
    // a message that did not fit would stay at the head of the queue,
    // and be refused again, forever.
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let (n, count) = match taaj::receive(channel, message, &mut handles) {
        Ok(received) => received,
        // The service lives as long as its first channel has a sender;
        // the second going only means fewer to watch.
        Err(Error::PeerClosed) if from == 0 => return Served::End,
        Err(Error::PeerClosed) if from == 1 => {
            let _ = taaj::port_unbind(port(), LOOK);
            service.look = None;
            return Served::Nothing;
        }
        // Every handle to an open file closed: the client is done with it.
        Err(Error::PeerClosed) => {
            let (channel, node, id) = service.opened.remove(from - 2);
            if let Some(hold) = service.hold.as_ref() {
                hold.forget(&alloc::format!("node.{id}"));
            }
            let _ = taaj::port_unbind(port(), NODE | id);
            let _ = taaj::close(channel);
            nodes.close(store, node);
            return Served::Nothing;
        }
        Err(error) => {
            println!("[{name}] cannot receive: {error:?}");
            return Served::Fail(2);
        }
    };
    let answer = |to: Handle, reply: &[u8]| Answer { to, bytes: reply.to_vec() };
    // A request this service died serving twice is refused, unserved
    // (K148): it would only take the service down again, for everyone.
    // Otherwise it is in the record until it has been served.
    if let Some(crashes) = service.crashes.as_mut() {
        if let Err(deaths) = crashes.begin(&message[..n]) {
            println!("[{name}] a request it died serving {deaths} times: refused");
            for &extra in handles.iter().take(count).skip(1) {
                let _ = taaj::close(extra);
            }
            return match handles[..count].first() {
                Some(&to) => Served::Answer(answer(to, &[Status::Poisoned as u8])),
                None => Served::Nothing,
            };
        }
    }
    // Two handles: a file to open, with its channel; a stream to open,
    // with its channel; or a READ_INTO or WRITE_FROM, with its memory
    // object. The object is let go before the answer goes: a client that
    // starts a program from it at once must find it its own alone, or
    // the kernel copies it first (ipc::spawn).
    // A watch: its channel kept, events sent on it after each commit.
    if count == 2 && message[0] == protocol::WATCH {
        if service.watchers.len() >= protocol::WATCHES_MAX {
            let mut index = 0;
            while index < service.watchers.len() {
                if closed(service.watchers[index].channel) {
                    let gone = service.watchers.remove(index);
                    if let Some(hold) = service.hold.as_ref() {
                        hold.forget(&alloc::format!("watch.{}", gone.key));
                    }
                    let _ = taaj::close(gone.channel);
                } else {
                    index += 1;
                }
            }
        }
        let (length, watching) = if service.watchers.len() >= protocol::WATCHES_MAX {
            reply[0] = Status::Busy as u8;
            (1, None)
        } else {
            nodes.watch(store, node, &message[..n], reply)
        };
        match watching {
            Some((path, directory)) => {
                let key = next_id();
                if let Some(hold) = service.hold.as_ref() {
                    let mut bytes = alloc::vec![u8::from(directory)];
                    bytes.extend_from_slice(path.as_bytes());
                    hold.keep(&alloc::format!("watch.{key}"), &bytes, &[handles[1]]);
                }
                service.watchers.push(Watcher { channel: handles[1], path, directory, key, overflowed: false })
            }
            None => {
                let _ = taaj::close(handles[1]);
            }
        }
        return Served::Answer(answer(handles[0], &reply[..length]));
    }
    if count == 2 && message[0] == protocol::OPEN {
        let (length, opened) = nodes.open(store, node, &message[..n], reply);
        match opened {
            Some(opened) => {
                let id = next_id();
                if let (Some(hold), Some(bytes)) = (service.hold.as_ref(), nodes.describe(opened)) {
                    hold.keep(&alloc::format!("node.{id}"), &bytes, &[handles[1]]);
                }
                service.opened.push((handles[1], opened, id));
                bind(handles[1], NODE | id);
            }
            None => {
                let _ = taaj::close(handles[1]);
            }
        }
        return Served::Answer(answer(handles[0], &reply[..length]));
    }
    if count == 2 && Stream::is_opened_by(&message[..n]) {
        let (length, stream) = if service.streams.len() >= protocol::STREAMS_MAX {
            reply[0] = Status::Busy as u8;
            (1, None)
        } else {
            nodes.open_stream(store, node, &message[..n], reply)
        };
        match stream {
            Some(stream) => {
                let id = next_id();
                service.streams.push(Open { channel: handles[1], id, stream, full: false });
                bind(handles[1], STREAM | id);
            }
            None => {
                let _ = taaj::close(handles[1]);
            }
        }
        return Served::Answer(answer(handles[0], &reply[..length]));
    }
    if count == 2 {
        let length = if message[0] == protocol::WRITE_FROM {
            write_from(store, nodes, node, &message[..n], handles[1], reply)
        } else {
            read_into(store, nodes, node, &message[..n], handles[1], reply)
        };
        let _ = taaj::close(handles[1]);
        return match length {
            Some(length) => Served::Answer(answer(handles[0], &reply[..length])),
            // No answer worth sending: the client sees its reply
            // channel closed.
            None => {
                let _ = taaj::close(handles[0]);
                Served::Nothing
            }
        };
    }
    // One handle, the reply channel. Anything else: not a request.
    if count != 1 {
        for &handle in &handles[..count] {
            let _ = taaj::close(handle);
        }
        return Served::Nothing;
    }
    let length = nodes.serve(store, node, &message[..n], reply);
    // A rename or a remove may have moved open nodes (K146): what the hold
    // says of each is said again.
    if let (Some(hold), Some(Request { op: protocol::RENAME | protocol::REMOVE, .. })) = (service.hold.as_ref(), Request::decode(&message[..n])) {
        for &(channel, opened, id) in &service.opened {
            if let Some(bytes) = nodes.describe(opened) {
                hold.keep(&alloc::format!("node.{id}"), &bytes, &[channel]);
            }
        }
    }
    // K148's test: a request that kills the service, unanswered - only
    // on a channel that may change files (`serve` checked it).
    if reply[0] == Status::Ok as u8 && matches!(Request::decode(&message[..n]), Some(Request { op: protocol::CRASH, .. })) {
        panic!("[{name}] asked to crash (fileserver::protocol::CRASH)");
    }
    let kept = answer(handles[0], &reply[..length]);
    if reply[0] == Status::Ok as u8 {
        if let Some(Request { op: protocol::STALL, number, .. }) = Request::decode(&message[..n]) {
            return Served::Stall(kept, number);
        }
    }
    Served::Answer(kept)
}

/// A number for a new stream's or open node's keys.
fn next_id() -> u64 {
    static NEXT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
    NEXT.fetch_add(1, core::sync::atomic::Ordering::Relaxed) & 0xFFFF_FFFF
}

/// Lets stream `index` go: its channel closed, and no longer watched.
/// For an output stream the program writing finds nobody reading; for
/// an input stream the program reading finds the end.
fn close_stream(streams: &mut Vec<Open>, index: usize) {
    let open = streams.remove(index);
    let _ = taaj::port_unbind(port(), STREAM | open.id);
    let _ = taaj::port_unbind(port(), ROOM | open.id);
    let _ = taaj::close(open.channel);
}

/// Stream `index`'s channel is ready: messages for an output stream,
/// or the reader of an input stream gone. Every message already waiting
/// (up to STREAM_TURN) is taken, and their bytes added to the file
/// together: one commit. Returns whether the stream is still open.
fn take_from(store: &mut impl Store, nodes: &mut Nodes, streams: &mut Vec<Open>, index: usize, message: &mut [u8; MESSAGE_MAX]) -> bool {
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let mut gathered: Vec<u8> = Vec::new();
    let mut open = true;
    for taken in 0..STREAM_TURN {
        // The first was said to be there; the rest only if they are.
        if taken > 0 && !matches!(taaj::poll(&[streams[index].channel]), Ok(Some(_))) {
            break;
        }
        match taaj::receive(streams[index].channel, message, &mut handles) {
            Ok((n, count)) => {
                for &handle in &handles[..count] {
                    let _ = taaj::close(handle); // not part of a stream
                }
                if let Some(bytes) = fileserver::stream_data(&message[..n]) {
                    gathered.extend_from_slice(bytes);
                }
            }
            Err(_) => {
                // The writer is gone: what it sent first still counts.
                open = false;
                break;
            }
        }
    }
    // A file that cannot take more: the writer is told the only way a
    // stream can tell it, by nobody being there.
    let added = streams[index].stream.add(store, &gathered).is_ok();
    // Bytes added to a file: a change, for the watches.
    if added && !gathered.is_empty() {
        if let Stream::Out { path } = &streams[index].stream {
            nodes.note(Change::new(What::Changed, path));
        }
    }
    if !added || !open {
        close_stream(streams, index);
        return false;
    }
    true
}

/// Everything already sent on the output streams, into their files.
fn empty_outputs(store: &mut impl Store, nodes: &mut Nodes, streams: &mut Vec<Open>, message: &mut [u8; MESSAGE_MAX]) {
    let mut index = 0;
    while index < streams.len() {
        if !matches!(streams[index].stream, Stream::Out { .. }) {
            index += 1;
            continue;
        }
        let mut open = true;
        let mut turns = 0;
        // A turn takes up to STREAM_TURN messages; a few turns, so that
        // a writer that keeps the channel full cannot hold the requests
        // back for ever.
        while open && turns < 4 && matches!(taaj::poll(&[streams[index].channel]), Ok(Some(_))) {
            open = take_from(store, nodes, streams, index, message);
            turns += 1;
        }
        // A stream closed is out of the list: the next is at `index`.
        if open {
            index += 1;
        }
    }
}

/// The input streams, sent on as far as their channels have room; one
/// at its end is closed.
fn send_inputs(store: &mut impl Store, streams: &mut Vec<Open>, message: &mut [u8; MESSAGE_MAX]) {
    let mut index = 0;
    while index < streams.len() {
        let mut open = true;
        streams[index].full = false;
        for _ in 0..STREAM_TURN {
            let Open { channel, stream, full, .. } = &mut streams[index];
            if !matches!(stream, Stream::In { .. }) {
                break;
            }
            let length = match stream.next(store, message) {
                Ok(0) | Err(_) => 0,
                Ok(length) => length,
            };
            if length == 0 {
                open = false;
                break;
            }
            match taaj::send(*channel, &message[..length], &[]) {
                Ok(()) => stream.sent(length),
                Err(Error::QueueFull) => {
                    *full = true;
                    break;
                }
                Err(_) => {
                    open = false;
                    break;
                }
            }
        }
        // Sent its turn and more to come: tried again soon.
        if open && matches!(streams[index].stream, Stream::In { .. }) && !streams[index].full {
            streams[index].full = true;
        }
        if open {
            index += 1;
        } else {
            close_stream(streams, index);
        }
    }
}

/// Whether the client's end of `channel` is closed: the channel says it
/// is ready, and has nothing but that to give. Anything a client sends
/// on a watch's channel is not for the service: dropped.
fn closed(channel: Handle) -> bool {
    let mut message = [0u8; MESSAGE_MAX];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    while matches!(taaj::poll(&[channel]), Ok(Some(_))) {
        match taaj::receive(channel, &mut message, &mut handles) {
            Ok((_, count)) => {
                for &handle in &handles[..count] {
                    let _ = taaj::close(handle);
                }
            }
            Err(_) => return true,
        }
    }
    false
}

/// Every watch told of `changes`, in order (J69). A channel that is full
/// loses the event, and the watch hears OVERFLOWED first once there is
/// room; a channel whose client has gone ends its watch.
fn tell_watchers(watchers: &mut Vec<Watcher>, changes: &[Change], hold: Option<&taaj::hold::Hold>) {
    for change in changes {
        let mut index = 0;
        while index < watchers.len() {
            let watcher = &mut watchers[index];
            let keep = match watch::event(&watcher.path, watcher.directory, change) {
                Some(event) => send_event(watcher, &event),
                None => true,
            };
            if keep {
                index += 1;
            } else {
                let gone = watchers.remove(index);
                if let Some(hold) = hold {
                    hold.forget(&alloc::format!("watch.{}", gone.key));
                }
                let _ = taaj::close(gone.channel);
            }
        }
    }
}

/// Sends one event on a watch's channel; false if its client has gone.
fn send_event(watcher: &mut Watcher, event: &[u8]) -> bool {
    if watcher.overflowed {
        match taaj::send(watcher.channel, &[protocol::event::OVERFLOWED], &[]) {
            Ok(()) => watcher.overflowed = false,
            Err(Error::QueueFull) => return true,
            Err(_) => return false,
        }
    }
    match taaj::send(watcher.channel, event, &[]) {
        Ok(()) => true,
        Err(Error::QueueFull) => {
            watcher.overflowed = true;
            true
        }
        Err(_) => false,
    }
}
