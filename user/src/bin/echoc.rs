//! echod's client - and a test, from ring 3, of every rule of handles and
//! channels. Each check is something a hostile program would try.

#![no_std]
#![no_main]

use taaj::{println, rights, Error, Handle};

taaj::program!(main);

/// Fails the test (exit code = line number) unless `$cond` holds.
macro_rules! check {
    ($cond:expr, $what:literal) => {
        if !$cond {
            println!("[echoc] FAILED: {}", $what);
            return line!() as i64;
        }
    };
}

/// Sends `text` on `channel` and returns the reply's length in `buffer`.
fn ask(channel: Handle, text: &[u8], buffer: &mut [u8]) -> Result<usize, Error> {
    taaj::send(channel, text, &[])?;
    Ok(taaj::receive(channel, buffer, &mut [])?.0)
}

fn main() -> i64 {
    let boot = taaj::bootstrap();
    let mut buffer = [0u8; 64];

    // 1. A request and its reply.
    let n = ask(boot, b"hello, echod", &mut buffer);
    check!(n.map(|n| &buffer[..n]) == Ok(b"HELLO, ECHOD"), "echo over the bootstrap channel");
    println!("[echoc] echod replied {:?}", core::str::from_utf8(&buffer[..12]).unwrap_or("?"));

    // 2. Handles cannot be forged: numbers this process was never given
    //    name nothing - including the bootstrap handle's slot with the
    //    wrong generation.
    for forged in [0, boot + 1, boot ^ 1 << 32, u64::MAX] {
        check!(taaj::send(forged, b"x", &[]) == Err(Error::InvalidHandle), "forged handle accepted");
    }

    // 3. Rights: a receive-only copy cannot send, cannot be copied
    //    (no DUPLICATE), and once closed is dead - even for receiving.
    let Ok(receive_only) = taaj::duplicate(boot, rights::RECEIVE) else { return 100 };
    check!(taaj::send(receive_only, b"x", &[]) == Err(Error::AccessDenied), "sent without SEND");
    check!(taaj::duplicate(receive_only, rights::ALL) == Err(Error::AccessDenied), "rights widened");
    check!(taaj::close(receive_only) == Ok(()), "close");
    check!(taaj::close(receive_only) == Err(Error::InvalidHandle), "closed twice");
    check!(taaj::duplicate(boot, 1 << 20).is_err(), "made-up right accepted");

    // 3b. Starting programs needs the launcher, which only init has. A
    //     channel handle is not one; neither is a number.
    check!(taaj::spawn(boot, "hello", &[], 0) == Err(Error::WrongType), "spawned without a launcher");
    check!(taaj::spawn(0x4242, "hello", &[], 0) == Err(Error::InvalidHandle), "spawned with a forged launcher");
    check!(taaj::wait_any(&[boot]) == Err(Error::WrongType), "waited on a channel as a process");
    check!(taaj::wait_any(&[]) == Err(Error::InvalidArgument), "waited on nothing");
    // Looking at the system needs the system handle, which only init and
    // the shell have.
    check!(taaj::system_info(boot).is_err(), "read the system's state with a channel handle");
    check!(taaj::process_list(boot, &mut []) == Err(Error::WrongType), "listed processes without the right");
    check!(taaj::object_wait(&[]) == Err(Error::InvalidArgument), "object_wait on nothing");
    check!(taaj::object_wait(&[0x777]) == Err(Error::InvalidHandle), "object_wait on a forged handle");

    // 4. A channel end cannot be sent through its own channel (it would
    //    keep itself alive forever).
    check!(taaj::send(boot, b"", &[boot]) == Err(Error::InvalidArgument), "sent a channel through itself");

    // 5. Backpressure and message boundaries, on a channel of our own:
    //    the inbox holds 32 messages, then sends fail; a message too big
    //    for the buffer stays queued instead of being cut or lost.
    let Ok((a, b)) = taaj::channel_create() else { return 101 };
    // object_wait: b has nothing yet; after a send it is ready - and the
    // message is still there to receive (waiting consumes nothing).
    check!(taaj::send(a, b"ping", &[]) == Ok(()), "send for object_wait");
    check!(taaj::object_wait(&[boot, b]) == Ok(1), "object_wait found the ready channel");
    check!(taaj::receive(b, &mut buffer, &mut []) == Ok((4, 0)), "the message is still there");
    // Waiting with a limit: asking without waiting, and giving up on time.
    check!(taaj::poll(&[b]) == Ok(None), "poll found a message in an empty channel");
    // Never shorter than 3 ticks; at most 5, tried up to three times - a
    // host that stops this virtual machine for a moment makes one wait
    // late, a kernel that ends waits late does it every time (journal
    // entry 105).
    let mut waited = 0;
    for _ in 0..3 {
        let before = taaj::ticks();
        check!(taaj::object_wait_until(&[b], before + 3) == Ok(None), "a timed wait on an empty channel");
        waited = taaj::ticks() - before;
        check!(waited >= 3, "the timed wait ended before its 3 ticks");
        if waited <= 5 {
            break;
        }
    }
    check!(waited <= 5, "the timed wait of 3 ticks lasted over 5, three times");
    check!(taaj::send(a, b"pong", &[]) == Ok(()), "send for poll");
    check!(taaj::poll(&[boot, b]) == Ok(Some(1)), "poll missed the ready channel");
    check!(taaj::object_wait_until(&[b], taaj::ticks() + 500) == Ok(Some(0)), "a timed wait with a message waiting");
    check!(taaj::receive(b, &mut buffer, &mut []) == Ok((4, 0)), "poll must not consume the message");
    check!(taaj::poll(&[]) == Err(Error::InvalidArgument), "poll on nothing");
    for n in 0..abi::CHANNEL_QUEUE_MAX {
        check!(taaj::send(a, &[n as u8; 5], &[]) == Ok(()), "send within the limit");
    }
    check!(taaj::send(a, b"one more", &[]) == Err(Error::QueueFull), "the queue grew without bound");
    // K64: a full channel is not writable; it is once a message is taken.
    check!(taaj::wait_writable(a, Some(taaj::ticks())) == Ok(false), "a full channel said it had room");
    let mut small = [0u8; 2];
    check!(taaj::receive(b, &mut small, &mut []) == Err(Error::BufferTooSmall), "small buffer");
    check!(taaj::receive(b, &mut buffer, &mut []) == Ok((5, 0)), "the message stayed queued");
    check!(buffer[..5] == [0; 5], "the first message first");
    check!(taaj::wait_writable(a, Some(taaj::ticks())) == Ok(true), "no room after a receive");
    check!(taaj::object_wait_for(&[[b, abi::wait::WRITABLE + 7]], None) == Err(Error::InvalidArgument), "an unknown wait");
    check!(taaj::receive(b, &mut buffer, &mut []) == Ok((5, 0)) && buffer[0] == 1, "in order");
    check!(taaj::receive(0x7000_0000_0000, &mut buffer, &mut []) == Err(Error::InvalidHandle), "bad handle");
    // A buffer in unmapped memory: an error, and the message survives.
    check!(
        taaj::syscall5(taaj::call::CHANNEL_RECEIVE, b, 0x7000_0000_0000, 64, 0, 0)
            == abi::encode(Err(Error::BadAddress)),
        "receive into unmapped memory"
    );
    check!(taaj::receive(b, &mut buffer, &mut []) == Ok((5, 0)) && buffer[0] == 2, "still queued");
    check!(taaj::close(a) == Ok(()) && taaj::close(b) == Ok(()), "close the pair");
    println!("[echoc] forged handles, missing rights, a full queue and bad buffers were all refused");

    // 6. Passing a capability: a new channel, one end sent to echod. The
    //    handle leaves this process - it is echod's now.
    let Ok((mine, theirs)) = taaj::channel_create() else { return 102 };
    check!(taaj::send(boot, b"", &[theirs]) == Ok(()), "sending a handle");
    check!(taaj::close(theirs) == Err(Error::InvalidHandle), "a sent handle stayed behind");
    let n = taaj::receive(mine, &mut buffer, &mut []);
    check!(n.map(|(n, _)| &buffer[..n]) == Ok(b"welcome"), "greeting on the private channel");
    let n = ask(mine, b"private line", &mut buffer);
    check!(n.map(|n| &buffer[..n]) == Ok(b"PRIVATE LINE"), "echo on the private channel");
    check!(taaj::close(mine) == Ok(()), "hang up");
    println!("[echoc] handed echod a private channel and talked over it");

    // 6b. Shared memory: three pages, a sentence in the third. echod gets
    //     a handle, maps the same pages and upper-cases the sentence in
    //     place; this process sees the change in its own mapping.
    check!(taaj::memory_create(0) == Err(Error::InvalidArgument), "an empty memory object");
    check!(taaj::memory_create(abi::MEMORY_MAX + 1) == Err(Error::InvalidArgument), "an oversized one");
    check!(taaj::memory_map(boot, false) == Err(Error::WrongType), "mapped a channel");
    let Ok(memory) = taaj::memory_create(3 * taaj::page_size()) else { return 104 };
    check!(taaj::object_wait(&[memory]) == Err(Error::WrongType), "waited on memory");
    let Ok(base) = taaj::memory_map(memory, true) else { return 105 };
    let sentence = b"shared memory, no copies";
    // SAFETY: the mapping is three pages; this writes into the third.
    let text = unsafe { core::slice::from_raw_parts_mut(base.add(2 * taaj::page_size() as usize), sentence.len()) };
    check!(text.iter().all(|&b| b == 0), "a new memory object is zeroed");
    text.copy_from_slice(sentence);
    let Ok(lent) = taaj::duplicate(memory, rights::READ | rights::WRITE | rights::TRANSFER) else { return 106 };
    check!(taaj::send(boot, b"mem", &[lent]) == Ok(()), "lend the memory");
    let reply = taaj::receive(boot, &mut buffer, &mut []);
    check!(reply.map(|(n, _)| &buffer[..n]) == Ok(b"done"), "echod finished");
    // SAFETY: re-reading the mapping, which echod wrote to.
    let text = unsafe { core::slice::from_raw_parts(base.add(2 * taaj::page_size() as usize), sentence.len()) };
    check!(text == b"SHARED MEMORY, NO COPIES", "echod's writes are visible here");
    // The handle can go while the mapping stays: the mapping keeps the
    // pages alive.
    check!(taaj::close(memory) == Ok(()), "close the memory handle");
    // SAFETY: the same third page, still mapped: only the handle is gone.
    check!(unsafe { base.add(2 * taaj::page_size() as usize).read_volatile() } == b'S', "the mapping outlives the handle");
    check!(taaj::memory_unmap(base) == Ok(()), "unmap");
    check!(taaj::memory_unmap(base) == Err(Error::InvalidArgument), "unmapped twice");
    println!("[echoc] shared three pages with echod; it wrote, we read - no copies");

    // 7. Closing must not recurse: a chain of 2000 channels, each end
    //    queued in the next one's inbox, held by a single handle. Closing
    //    it destroys all 2000 - without blowing the kernel stack.
    let mut chain: Handle = 0;
    for _ in 0..2000 {
        let Ok((x, y)) = taaj::channel_create() else { return 103 };
        if chain != 0 {
            check!(taaj::send(x, b"", &[chain]) == Ok(()), "nest");
        }
        check!(taaj::close(x) == Ok(()), "close x");
        chain = y;
    }
    check!(taaj::close(chain) == Ok(()), "close the chain");
    println!("[echoc] built and destroyed a chain of 2000 nested channels");

    // 8. No cycles (K66): an end may not go where its channel would be
    //    kept alive by its own inbox - here, channel 1's end into
    //    channel 2, which channel 1 already holds an end of. Nobody could
    //    ever free the two.
    let (Ok((a1, b1)), Ok((a2, b2)), Ok((a3, b3))) = (taaj::channel_create(), taaj::channel_create(), taaj::channel_create()) else {
        return 107;
    };
    check!(taaj::send(a1, b"", &[a2]) == Ok(()), "an end into another channel");
    check!(taaj::send(b2, b"", &[b1]) == Err(Error::InvalidArgument), "a cycle of two channels was let form");
    check!(taaj::send(b2, b"", &[a3]) == Ok(()), "a chain: 1 holds 2's end, 2 holds 3's");
    check!(taaj::send(b3, b"", &[b1]) == Err(Error::InvalidArgument), "a cycle of three channels was let form");
    for end in [a1, b1, b2, b3] {
        check!(taaj::close(end) == Ok(()), "close what is left");
    }
    println!("[echoc] cycles of two and three channels refused; a chain let through");

    // 9. A request and its reply in one call (K61).
    let n = taaj::call(boot, b"one call", &[], &mut buffer, &mut [], None);
    check!(n.map(|(n, _)| &buffer[..n]) == Ok(b"ONE CALL"), "channel_call's reply");
    println!("[echoc] a request and its reply in one call");

    // 10. Sealed memory (J58): read-only for good, and only once nobody
    //     can write it.
    let Ok(sealed) = taaj::memory_create(2 * taaj::page_size()) else { return 108 };
    let Ok(writing) = taaj::memory_map(sealed, true) else { return 109 };
    // SAFETY: two pages, mapped writable just above.
    unsafe { writing.write_volatile(b'J') };
    check!(taaj::memory_seal(sealed) == Err(Error::AccessDenied), "sealed while mapped writable");
    check!(taaj::memory_unmap(writing) == Ok(()), "unmap the writable mapping");
    let Ok(read_only) = taaj::duplicate(sealed, rights::READ) else { return 110 };
    check!(taaj::memory_seal(read_only) == Err(Error::AccessDenied), "sealed through a handle without WRITE");
    check!(taaj::memory_seal(sealed) == Ok(()), "seal");
    check!(taaj::memory_seal(sealed) == Ok(()), "a second seal");
    // Sealed, it is sealed again through any handle: nothing changes, so
    // no WRITE is asked (full-1220-fix-1: a kept image's READ copy).
    check!(taaj::memory_seal(read_only) == Ok(()), "a sealed object sealed again through a handle without WRITE");
    check!(taaj::memory_map(sealed, true) == Err(Error::AccessDenied), "a sealed object mapped writable");
    let Ok(reading) = taaj::memory_map(sealed, false) else { return 111 };
    // SAFETY: mapped readable just above.
    check!(unsafe { reading.read_volatile() } == b'J', "a sealed object keeps its bytes");
    check!(taaj::memory_unmap(reading) == Ok(()), "unmap the sealed object");
    // memrw-1: read by MEMORY_READ through the read-only handle, never
    // written by MEMORY_WRITE.
    let mut first = [0u8; 1];
    check!(taaj::memory_read(read_only, 0, &mut first) == Ok(()) && first[0] == b'J', "a sealed object read by memory_read");
    check!(taaj::memory_write(sealed, 0, b"X") == Err(Error::AccessDenied), "a sealed object written by memory_write");
    check!(taaj::close(read_only) == Ok(()) && taaj::close(sealed) == Ok(()), "close the sealed object");
    println!("[echoc] sealed memory: refused while writable, then never writable again");

    // 10b. Memory copied in and out without a mapping (memrw-1): across
    //      a page's edge, as a mapping sees it; bounds, rights and bad
    //      buffers refused; a writer let go when the copy is done.
    let page = taaj::page_size() as u64;
    let Ok(object) = taaj::memory_create(3 * page) else { return 130 };
    let mut pattern = [0u8; 300];
    for (n, byte) in pattern.iter_mut().enumerate() {
        *byte = n as u8 ^ 0x5A;
    }
    check!(taaj::memory_write(object, page - 100, &pattern) == Ok(()), "memory_write across a page's edge");
    let Ok(mapped) = taaj::memory_map(object, false) else { return 131 };
    // SAFETY: three pages, mapped just above; the bytes read lie in them.
    let seen = unsafe { core::slice::from_raw_parts(mapped.add((page - 100) as usize), 300) };
    check!(seen == pattern, "a mapping sees what memory_write wrote");
    check!(taaj::memory_unmap(mapped) == Ok(()), "unmap the copied object");
    let mut back = [0u8; 300];
    check!(taaj::memory_read(object, page - 100, &mut back) == Ok(()) && back == pattern, "memory_read gives it back");
    check!(taaj::memory_read(object, 3 * page - 10, &mut back) == Err(Error::InvalidArgument), "a read past the object's end");
    check!(taaj::memory_write(object, u64::MAX - 5, &pattern) == Err(Error::InvalidArgument), "an offset that wraps");
    check!(taaj::memory_read(object, 0, &mut []) == Err(Error::InvalidArgument), "a read of nothing");
    let bad = abi::decode(taaj::syscall5(abi::call::MEMORY_READ, object, 0, 16, 64, 0));
    check!(bad == Err(Error::BadAddress), "a read into memory the program does not have");
    let bad = abi::decode(taaj::syscall5(abi::call::MEMORY_WRITE, object, page - 100, 16, 64, 0));
    check!(bad == Err(Error::BadAddress), "a write from memory the program does not have");
    check!(taaj::memory_read(object, page - 100, &mut back) == Ok(()) && back == pattern, "a refused write changed nothing");
    let Ok(look) = taaj::duplicate(object, rights::READ) else { return 132 };
    check!(taaj::memory_write(look, 0, b"no") == Err(Error::AccessDenied), "memory_write through a handle without WRITE");
    let Ok((ours, theirs)) = taaj::channel_create() else { return 133 };
    check!(taaj::memory_read(ours, 0, &mut back) == Err(Error::WrongType), "memory_read of a channel");
    // Every writer let go: the object seals once the copies are done.
    check!(taaj::memory_seal(object) == Ok(()), "sealed after memory_write (its writer let go)");
    check!(taaj::close(look) == Ok(()) && taaj::close(object) == Ok(()) && taaj::close(ours) == Ok(()) && taaj::close(theirs) == Ok(()), "close the copied object");
    println!("[echoc] memory copied in and out without a mapping: across a page's edge, bounds, rights and bad buffers checked");

    // 11. A port (K?-port): one wait for more channels than object_wait
    //     takes (WAIT_HANDLES_MAX), each key handed out once until bound
    //     again.
    const PORTED: usize = abi::WAIT_HANDLES_MAX as usize + 44;
    let Ok(port) = taaj::port_create() else { return 112 };
    let mut senders = [0 as Handle; PORTED];
    let mut receivers = [0 as Handle; PORTED];
    for n in 0..PORTED {
        let Ok((a, b)) = taaj::channel_create() else { return 113 };
        senders[n] = a;
        receivers[n] = b;
        check!(taaj::port_bind(port, b, n as u64, abi::wait::READY) == Ok(()), "bind a channel to the port");
    }
    let mut keys = [0u64; 8];
    let now = || Some(taaj::ticks());
    check!(taaj::port_wait(port, &mut keys, now()) == Ok(None), "a port with nothing ready");
    check!(taaj::send(senders[297], b"port", &[]) == Ok(()), "send on the 298th channel");
    check!(taaj::port_wait(port, &mut keys, None) == Ok(Some(1)) && keys[0] == 297, "the port named the ready channel");
    check!(taaj::port_wait(port, &mut keys, now()) == Ok(None), "a key handed out twice without being bound again");
    check!(taaj::port_bind(port, receivers[297], 297, abi::wait::READY) == Ok(()), "bind again");
    check!(taaj::port_wait(port, &mut keys, now()) == Ok(Some(1)) && keys[0] == 297, "bound again, still ready, named again");
    check!(taaj::receive(receivers[297], &mut buffer, &mut []) == Ok((4, 0)), "take the message");
    check!(taaj::port_bind(port, receivers[297], 297, abi::wait::READY) == Ok(()), "bind again once more");
    check!(taaj::port_wait(port, &mut keys, now()) == Ok(None), "an empty channel named");
    check!(taaj::send(senders[5], b"a", &[]) == Ok(()) && taaj::send(senders[250], b"b", &[]) == Ok(()), "two sends");
    let two = taaj::port_wait(port, &mut keys, None);
    check!(two == Ok(Some(2)) && keys[..2].contains(&5) && keys[..2].contains(&250), "two ready keys in one wait");
    check!(taaj::port_bind(port, senders[0], 1000, abi::wait::WRITABLE) == Ok(()), "bind for room to send");
    check!(taaj::port_wait(port, &mut keys, None) == Ok(Some(1)) && keys[0] == 1000, "room to send named");
    check!(taaj::port_bind(port, receivers[250], 250, abi::wait::READY) == Ok(()), "bind again a channel with a message");
    check!(taaj::close(receivers[250]) == Ok(()), "close a bound end");
    check!(taaj::port_wait(port, &mut keys, now()) == Ok(None), "a closed end named");
    check!(taaj::send(senders[7], b"w", &[]) == Ok(()), "send for object_wait");
    check!(taaj::object_wait_until(&[port], taaj::ticks() + 500) == Ok(Some(0)), "object_wait on a port");
    check!(taaj::port_unbind(port, 7) == Ok(()), "unbind");
    check!(taaj::port_wait(port, &mut keys, now()) == Ok(None), "an unbound key named");
    check!(taaj::port_bind(port, port, 9, abi::wait::READY) == Err(Error::WrongType), "a port bound to a port");
    check!(taaj::port_bind(port, senders[1], 9, 7) == Err(Error::InvalidArgument), "an unknown what");
    for n in 0..PORTED {
        let _ = taaj::close(senders[n]);
        if n != 250 {
            let _ = taaj::close(receivers[n]);
        }
    }
    check!(taaj::close(port) == Ok(()), "close the port");
    println!("[echoc] a port: {PORTED} channels in one wait; a key handed out once, again when bound again");

    // 12. The service crashes. The kernel kills it and closes its handles;
    //    this client gets PeerClosed - an error to handle, not a hang and
    //    not a crash of its own.
    check!(taaj::send(boot, b"crash", &[]) == Ok(()), "send crash");
    check!(taaj::receive(boot, &mut buffer, &mut []) == Err(Error::PeerClosed), "a dead service");
    println!("[echoc] echod died; the channel reported PeerClosed and echoc carried on");
    0
}
