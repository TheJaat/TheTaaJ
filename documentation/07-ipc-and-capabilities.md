# 07. Inter-process communication and capabilities

In TheTaaJ, the file system, the drivers, the network stack and the screen are separate programs. The system works only because those programs can talk to each other, and it is safe only because each of them can do no more than it was given. This chapter is about both: how processes send each other messages (inter-process communication, IPC), and how the kernel decides who may do what (capabilities). It starts with the theory, then walks through the kernel's handle tables and channels, the costs of a message and how they were measured and reduced, the service registry that lets a program ask for a service by name, and the language that describes every protocol. Read [04-memory](04-memory.md) (memory objects, user memory), [05-threads-and-scheduling](05-threads-and-scheduling.md) (wait queues, waking a thread) and [06-processes-and-system-calls](06-processes-and-system-calls.md) (what a process and a system call are) first. [08-services-and-supervision](08-services-and-supervision.md) builds on this chapter: it shows how init uses channels to restart services that fail.

---

## 1. What a capability is

### The idea

Every operating system has to answer one question again and again: *may this process do this thing?* There are two classic answers.

**Access-control lists (ACLs).** Objects have global names: a path like `/etc/passwd`, a process ID like 1234. Any process may *name* any object. When it uses the name, the kernel looks up a list attached to the object ("user alice may read, group staff may write") and checks the process's identity against it. Unix file permissions and Windows security descriptors work this way.

The weakness is called **ambient authority**: a program runs with all the rights of its user, all the time, whether it needs them or not. A text viewer started by you can delete all your files, because *you* can. If the viewer is tricked by a malicious document, it misuses your rights. A program that is tricked into using its authority on someone else's behalf is called a **confused deputy**.

**Capabilities.** A capability is an unforgeable token that both *names* an object and *grants* a right to it. There is no global name space to look things up in. If you hold a token for a channel with the right to send, you may send on it. If you hold no token, the channel does not exist for you: you cannot even say its name. Authority travels only when someone who holds a token hands it over.

The result: who can do what is visible in who holds what. A program's power is the list of tokens it was given. That list can be read, and kept short.

Three words appear everywhere in this chapter:

- **Handle:** the form a capability takes for a process. It is a number that names a slot in that process's own table in the kernel.
- **Right:** one permission carried by a handle: send, receive, duplicate, and so on.
- **Least privilege:** the rule that each program should get the smallest set of handles and rights that lets it do its job.

### An analogy

A capability is like a physical key. You do not need to show an identity card to open the door: having the key is enough, and someone without the key cannot open the door however important they are. You can cut a copy of the key and give it to a friend, and the friend can now open the door too. An access list is like a guard at the door with a list of names.

Where it stops being accurate: a physical key can be copied by anyone with a file and a blank. A kernel handle cannot be forged at all, and a copy can be made *weaker* than the original (open the door but not lock it), which no locksmith can do. And with a real key, the lock does not know who has keys; the kernel can at least count them.

### How TheTaaJ does it

The kernel's handle table module says it in its first lines:

`kernel/kernel64/src/cap.rs:1-8`
```rust
//! Capabilities: a process's handle table.
//!
//! In a capability system, holding a handle *is* the permission. There is
//! no global namespace to look things up in and no access-control list to
//! consult: if a process has a handle to a channel with the SEND right,
//! it may send on it; if it has no handle, the channel does not exist as
//! far as it is concerned. Authority flows only along handles, so who can
//! do what is visible in who holds what.
```

A handle can refer to many kinds of kernel object, not only channels. The kernel lists them in one Rust `enum` (a type whose value is exactly one of several variants, each possibly carrying data):

`kernel/kernel64/src/ipc.rs:46-66`
```rust
/// Something a handle can refer to.
#[derive(Clone)]
pub enum Object {
    Channel(Arc<ChannelEnd>),
    /// A device's interrupt line: lets its holder wait for it.
    Interrupt(&'static InterruptLine),
    /// A range of I/O ports its holder may enable for itself.
    IoPorts(Range<u32>),
    /// Physical pages that can be mapped, and shared.
    Memory(Arc<MemoryObject>),
    /// The authority to start programs. Only init has one.
    Launcher,
    /// A process: lets its holder wait for it to end. A process holding
    /// a handle to itself would be a cycle - but a process's handles
    /// are all closed the moment it ends, which breaks it.
    Process(Arc<process::Process>),
    /// Memory running low (K86): ready while free frames are under
    /// twice the kernel's reserve. Anyone may have one.
    Pressure,
    /// The right to look at the whole system: memory, processes.
    System,
```

(The list goes on: ports, power, devices, DMA mappings, scheduling contexts.) `Arc<T>` is Rust's "atomically reference-counted pointer": several owners share one value, and the value is freed when the last `Arc` is dropped. That is how one channel end can be referred to from several handle tables at once.

Notice `Launcher`: the right to start programs is itself a capability. Only init holds one. Even the power to create processes is something you are handed, not something every process has.

The kernel enforced this from the start. But entry 21 found that least privilege can be lost one level up, by a generous parent: the shell gave *every* program it started a channel to the file service, so `primes`, which prints fifteen numbers, could have deleted every file. The fix was in the shell, not the kernel. Today each program gets exactly what its manifest says (section 15 of this chapter, and [08-services-and-supervision](08-services-and-supervision.md)).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The security model | Capabilities: holding a handle is the permission | Global names and access lists: "ambient authority", a program runs with all its user's rights and a fooled program misuses them (entry 9) |
| Who decides what a program gets | The holder of the authority (the shell, init) | The program asking: asking for authority and getting it because you asked is no restriction. A list in a file on the disk: any program that can write files could add itself (entry 21) |

### See it work

The kernel's own self-test programs check the rules from user mode at every boot. `echoc` is a client of the `echod` service, and is really a test suite in ring 3. On TheTaaJ, start with `make run64` and read the terminal you started it from. Among the boot lines:

```
[echoc] forged handles, missing rights, a full queue and bad buffers were all refused
```

(The text is from `user/src/bin/echoc.rs`.) Then type `given` at the shell. It is a program that reports what it was started with; it has no manifest, so it gets nothing beyond its screen and arguments. The boot test expects `given: the screen, no files`.

### Read more

- [009 IPC: Capabilities, Handle Tables and Channels](../docs/journal/009-ipc-capabilities-and-channels.md)
- [021 What a Program Is Given, and a Client That Does Not Wait Forever](../docs/journal/021-what-a-program-is-given.md)

---

## 2. Handles and handle tables

### The idea

If a capability is a key, where does a process keep its keys? It cannot keep them in its own memory: memory can be written, so a process could invent a key. The keys must stay in the kernel. The process gets only a *reference* to a key: a small number, like a file descriptor on Unix.

The kernel keeps one **handle table** per process. A handle is an index into the calling process's table. The kernel checks every handle on every use. Three properties make this safe:

1. **Unforgeable.** A number means something only in the table of the process that uses it. Process A's handle 5 and process B's handle 5 are unrelated. Guessing a number gets you either an error or one of your own handles: never someone else's.
2. **No reuse confusion.** If a slot is freed and later reused, an old copy of the number must not silently reach the new object. Otherwise a "use after close" bug in a program would act on the wrong object.
3. **Bounded.** The table has a limit, so a process cannot fill kernel memory with handles.

### An analogy

A cloakroom ticket. You hand in your coat and get ticket number 17. The ticket is only good at this cloakroom, and only the attendant (the kernel) touches the coats. If coat 17 is collected and a new coat gets hook 17, a careful cloakroom prints a different colour on the new ticket, so an old ticket 17 no longer works.

Where it stops: a cloakroom ticket can be handed to a stranger, who can collect your coat. A handle number given to another process is useless to it: the number would be looked up in *its* table.

### How TheTaaJ does it

The table is generic: `CapTable<T>` stores any type `T`. The angle brackets are Rust's **generics**: one piece of code that works for many types. The kernel stores its real `Object`s in it, and the host tests store plain strings, so every rule is tested on a normal computer with `cargo test`.

A handle value packs two numbers into 64 bits: a **generation** in the high 32 bits and the slot number plus one in the low 32 bits.

`kernel/kernel64/src/cap.rs:78-88`
```rust
    fn encode(slot: u32, generation: u32) -> Handle {
        (u64::from(generation) << 32) | (u64::from(slot) + 1)
    }

    /// The slot a handle names, if its generation is current and the slot
    /// is in use.
    fn slot(&self, handle: Handle) -> Option<usize> {
        let index = (handle as u32).checked_sub(1)? as usize;
        let slot = self.slots.get(index)?;
        (slot.generation == (handle >> 32) as u32 && slot.entry.is_some()).then_some(index)
    }
```

- The `+ 1` means 0 is never a valid handle, so zeroed memory is never mistaken for one.
- `Option<usize>` is Rust's way to say "maybe a value": either `Some(index)` or `None`. The `?` after `checked_sub(1)` means "if this is `None`, return `None` from the whole function now". `checked_sub` returns `None` instead of wrapping around when the result would be negative.
- `then_some(index)` turns a `bool` into an `Option`: `Some(index)` if true, `None` if false.

When a slot is freed, its generation goes up by one:

`kernel/kernel64/src/cap.rs:150-160`
```rust
    /// Removes `handle` from the table, returning what it held. The
    /// handle - and any copy of its number - is dead from now on.
    pub fn remove(&mut self, handle: Handle) -> Result<(T, Rights), Error> {
        let index = self.slot(handle).ok_or(Error::InvalidHandle)?;
        let slot = &mut self.slots[index];
        let entry = slot.entry.take().expect("checked");
        slot.generation = slot.generation.wrapping_add(1);
        self.free.push(index as u32);
        self.used -= 1;
        Ok(entry)
    }
```

`Result<T, E>` is the sibling of `Option`: either `Ok(value)` or `Err(error)`. `ok_or` turns a `None` into an `Err`. `&mut self` means the method may change the table. Rust lets only one `&mut` borrow exist at a time, which is why the kernel's locks (a `Mutex`-like lock around each table) fit naturally around it.

A diagram of one process's table after handle 2 was closed and its slot reused:

```
  process 37's handle table
  slot  generation  entry                 handle value seen by the process
  ----  ----------  --------------------  --------------------------------
   0        0       Channel end (SEND)    0x0000_0000_0000_0001
   1        1       Memory (READ|WRITE)   0x0000_0001_0000_0002   <- reused
   2        0       Process (KILL)        0x0000_0000_0000_0003

  an old copy of 0x0000_0000_0000_0002 (generation 0) -> InvalidHandle
```

The host test that pins this down:

`kernel/kernel64/src/cap.rs:317-328`
```rust
    #[test]
    fn a_closed_handle_stays_dead_when_its_slot_is_reused() {
        let mut t = table();
        let old = t.insert("old", Rights::ALL).unwrap();
        t.remove(old).unwrap();
        let new = t.insert("new", Rights::ALL).unwrap();
        assert_eq!(old as u32, new as u32, "same slot");
        assert_ne!(old, new, "different generation");
        assert_eq!(t.get(old, Rights(0)), Err(Error::InvalidHandle));
        assert_eq!(t.remove(old), Err(Error::InvalidHandle));
        assert_eq!(t.get(new, Rights(0)), Ok(&"new"));
    }
```

The limit is `abi::HANDLES_MAX`, 1024 handles per process. A new process's first handles are numbered 1, 2, 3...: these are its **startup handles**, the ones its parent chose to give it.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Stale handles | A generation per slot, inside the handle value | Plain slot numbers: a stale copy would reach whatever was put in the slot next (entry 9) |
| Where the rules live | A generic table, tested on the host with plain values | Rules only in the kernel: testable only by booting (entry 9) |
| 0 | Never a handle (`slot + 1`) | 0 valid: zeroed memory would look like a handle (the code comment says so) |

### See it work

On the host, from the repository root:

```
cd kernel/kernel64 && cargo test --lib
```

The tests in `cap.rs` include `made_up_numbers_are_not_handles`, `a_closed_handle_stays_dead_when_its_slot_is_reused` and `the_table_has_a_limit`. `make kernel64-test` runs these with every other host test of the kernel and its crates.

On TheTaaJ, `ps` shows a handle count per process (`process_list` reports `handles` for each).

### Read more

- [009 IPC: Capabilities, Handle Tables and Channels](../docs/journal/009-ipc-capabilities-and-channels.md)

---

## 3. Rights

### The idea

A handle names an object; its **rights** say what the holder may do with it. Two handles to the same channel can carry different rights: one may send, the other may only receive. The important rule is **attenuation**: a holder can make a copy with *fewer* rights, never more. This is how authority is handed out safely: you give away a weaker version of what you hold.

### An analogy

A hotel key card. The manager's card opens every door. The manager can program a guest card that opens only room 214, only until Friday. The guest cannot reprogram their card to open room 215.

Where it stops: a hotel can cancel a guest card remotely. A TheTaaJ handle cannot be revoked by whoever gave it; the closest thing is to close the object's other end, or to restart the service behind it (chapter 08).

### How TheTaaJ does it

The rights are bits:

`kernel/abi/src/lib.rs:1399-1422`
```rust
/// What a handle permits. A right, once removed, cannot be added back:
/// duplicates and transfers keep or narrow rights, never widen them.
pub mod rights {
    /// Send on a channel.
    pub const SEND: u32 = 1 << 0;
    /// Receive from a channel.
    pub const RECEIVE: u32 = 1 << 1;
    /// Make another handle to the object.
    pub const DUPLICATE: u32 = 1 << 2;
    /// Send the handle to another process.
    pub const TRANSFER: u32 = 1 << 3;
    /// Map a memory object for reading.
    pub const READ: u32 = 1 << 4;
    /// Map a memory object for writing.
    pub const WRITE: u32 = 1 << 5;
    /// End a process. Whoever started it holds this; a copy of the
    /// handle made without it can only wait.
    pub const KILL: u32 = 1 << 6;
    /// Debug a process: stop it, read and write its memory and its
    /// registers, set breakpoints (K142, `call::PROCESS_DEBUG`). Whoever
    /// started it holds this, as KILL; a copy made without it cannot.
    pub const DEBUG: u32 = 1 << 7;
    pub const ALL: u32 = SEND | RECEIVE | DUPLICATE | TRANSFER | READ | WRITE | KILL | DEBUG;
}
```

Every use checks the rights the operation needs:

`kernel/kernel64/src/cap.rs:133-142`
```rust
    /// The object behind `handle`, if the handle has every right in
    /// `needed`.
    pub fn get(&self, handle: Handle, needed: Rights) -> Result<&T, Error> {
        let index = self.slot(handle).ok_or(Error::InvalidHandle)?;
        let (object, rights) = self.slots[index].entry.as_ref().expect("checked");
        if !rights.contains(needed) {
            return Err(Error::AccessDenied);
        }
        Ok(object)
    }
```

And duplication can only narrow:

`kernel/kernel64/src/cap.rs:211-223`
```rust
impl<T: Clone> CapTable<T> {
    /// A second handle to the same object, with `rights`. The original
    /// needs DUPLICATE, and `rights` must be a subset of its rights.
    pub fn duplicate(&mut self, handle: Handle, rights: Rights) -> Result<Handle, Error> {
        let index = self.slot(handle).ok_or(Error::InvalidHandle)?;
        let (object, held) = self.slots[index].entry.as_ref().expect("checked");
        if !held.contains(Rights(abi::rights::DUPLICATE)) || !held.contains(rights) {
            return Err(Error::AccessDenied);
        }
        let object = object.clone();
        self.insert(object, rights)
    }
}
```

`impl<T: Clone>` is a **trait bound**: this method exists only when `T` can be cloned. A **trait** in Rust is a set of methods a type promises to have (like an interface in other languages). `Clone` is the trait for "can make a copy of itself". Cloning an `Object::Channel` clones the `Arc`, so both handles point at the same channel end.

The rights show up concretely in what each service is given. Entry 10 lists the PS/2 keyboard driver's entire power: the keyboard's interrupt (wait only), ports 0x60 and 0x64 without the right to pass them on, and a send-only channel. Today the same list is written in its service file:

`user/services/kbd.service:5-8`
```
grant interrupt receive
grant input.first none
grant input.second none
grant keys.out send
```

If the driver were taken over by an attacker, that is all the attacker would get.

There is no way to ask the kernel "what rights does this handle have?" in one call. When keeper needed to know (chapter 08), it found out by trying: a copy with one right succeeds only if the handle has that right.

`user/src/lib.rs:1686-1701`
```rust
/// The rights `handle` carries, found out (K147): a copy with one right
/// can be made only if the handle has it, and DUPLICATE. Each test copy
/// is closed at once. 0 for a handle that cannot be copied at all.
pub fn rights_of(handle: Handle) -> u32 {
    let mut held = 0;
    for bit in 0..8 {
        let right = 1u32 << bit;
        if right & abi::rights::ALL != 0 {
            if let Ok(copy) = duplicate(handle, right) {
                let _ = close(copy);
                held |= right;
            }
        }
    }
    held
}
```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Copying a handle | Only with DUPLICATE, and only to a subset of the rights held | Copies with any rights: a weaker handle could be turned back into a stronger one (entry 9) |
| Passing a handle on | Needs TRANSFER, so the holder decides whether a capability can spread | Any handle may travel (entry 9) |
| Finding a handle's rights (keeper) | Try a copy per right (`taaj::rights_of`) | A new system call to ask: "not needed for this" (entry 299) |

### See it work

The host test `rights_are_checked_and_only_ever_narrow` in `kernel/kernel64/src/cap.rs` (run with `cd kernel/kernel64 && cargo test --lib`). From ring 3, `echoc` at every boot checks that a send-only handle cannot receive and that a duplicate cannot gain rights; its line `forged handles, missing rights, a full queue and bad buffers were all refused` says they passed.

### Read more

- [009 IPC: Capabilities, Handle Tables and Channels](../docs/journal/009-ipc-capabilities-and-channels.md)
- [010 A Driver in User Mode, and init](../docs/journal/010-user-mode-keyboard-driver-and-init.md)

---

## 4. Channels

### The idea

Processes need a way to send each other data. The common designs:

- **Pipes and sockets as byte streams.** Unix pipes carry bytes; the reader has to work out where one message ends and the next begins.
- **Message passing.** The kernel moves whole messages. A message arrives complete or not at all.
- **Shared memory.** Two processes map the same physical pages and read each other's writes (section 13).

Microkernels mostly use message passing for requests and replies. A **channel** in TheTaaJ is a two-ended pipe for messages: each end has an inbox, and a message sent on one end lands in the other end's inbox. One channel carries traffic both ways: a request one way, the reply back.

Three questions every message system must answer:

1. **What if the receiver is slower than the sender?** If the queue can grow without limit, one runaway sender can use all kernel memory. A bounded queue pushes back instead: this is **backpressure**.
2. **Does sending wait?** If a send can block, a sender can be held hostage by a receiver that stopped reading.
3. **What happens when one side dies?** A client waiting for a reply from a crashed service must not wait forever.

### An analogy

A pair of letterboxes joined by a tube. Each person has one end. A letter posted at your end drops into the other person's box. Each box holds at most 32 letters; if it is full, the post office hands your letter back at once instead of making you stand there. If the other person moves away, the post office tells you so the next time you post or look in your box.

Where it stops: letters in a real letterbox can be read in any order; channel messages are taken strictly in the order they were sent. And a letter cannot carry a key that disappears from your pocket when you post it, which a message can (next section).

### How TheTaaJ does it

The channel's state is plain data, in a host-testable module:

`kernel/kernel64/src/channel.rs:29-48`
```rust
pub struct Message<H> {
    pub data: Vec<u8>,
    pub handles: Vec<H>,
    /// Its bytes, counted against its sender until it is received or
    /// dropped (K103); None for the kernel's own.
    pub charge: Option<crate::account::Charge>,
    /// The priority its sender ran at (K65), lent to the thread that
    /// takes it while it serves it; None for the kernel's own.
    pub priority: Option<i8>,
    /// Its sender's scheduling context, if it lent its priority and
    /// runs on one (K98): what the thread that serves it is charged to.
    pub client: Option<alloc::sync::Arc<crate::policy::SchedContext>>,
}

pub struct Channel<H> {
    /// inbox[n]: messages waiting to be received at end n.
    inbox: [VecDeque<Message<H>>; 2],
    open: [bool; 2],
    capacity: usize,
}
```

A message is bytes plus handles. (The priority and scheduling-context fields belong to [05-threads-and-scheduling](05-threads-and-scheduling.md): a server works at its client's priority while it serves the client's call.) `VecDeque` is a double-ended queue: push at the back, pop at the front.

The send rule, and its two refusals:

`kernel/kernel64/src/channel.rs:64-84`
```rust
    /// Whether a send from `end` would be accepted now.
    pub fn can_send(&self, end: usize) -> Result<(), Error> {
        let to = peer(end);
        if !self.open[to] {
            Err(Error::PeerClosed)
        } else if self.inbox[to].len() >= self.capacity {
            Err(Error::QueueFull)
        } else {
            Ok(())
        }
    }

    /// Queues `message` for the other end. On error the message comes
    /// back, so the caller keeps its handles.
    pub fn send(&mut self, end: usize, message: Message<H>) -> Result<(), (Error, Message<H>)> {
        if let Err(error) = self.can_send(end) {
            return Err((error, message));
        }
        self.inbox[peer(end)].push_back(message);
        Ok(())
    }
```

Look at the return type of `send`: on failure it gives the message *back* inside the error. This is Rust's **ownership** at work. A value has exactly one owner. Passing `message` into `send` moves it there; if `send` did not hand it back, the caller would have lost it, and with it any handles it carried. The type makes losing them impossible to forget.

The limits are in the ABI crate, shared by the kernel and every program:

`kernel/abi/src/lib.rs:2159-2173`
```rust
/// Most bytes in one message: 16 KiB (K63, TheTaaJ ipc-3; 1 KiB before).
/// A file read, a stream's piece, a pipe's write go in one message of up
/// to this. Not more: a channel's queue of CHANNEL_QUEUE_MAX full
/// messages is then 512 KiB, an eighth of what a program may have queued
/// in all; and programs keep buffers of this size, often on the stack.
pub const MESSAGE_MAX: u64 = 16 << 10;
/// What MESSAGE_MAX was before K63: the protocols that keep their
/// pieces to it (a NIC's frame pieces, a datagram) say so with this.
pub const MESSAGE_SMALL: u64 = 1024;
/// The u64s channel_call's request is made of (K61).
pub const CALL_REQUEST_WORDS: usize = 9;
/// Most handles in one message.
pub const MESSAGE_HANDLES_MAX: u64 = 8;
/// Messages waiting at one channel end before sends fail with QueueFull.
pub const CHANNEL_QUEUE_MAX: usize = 32;
```

So: a message is at most 16 KiB and 8 handles; an inbox holds at most 32 messages. A send never waits; it fails at once with `QueueFull` (section 8 shows how a sender can wait for room if it wants to). A receive may wait.

**`PeerClosed`.** When the last handle to an end goes, the end closes. Its unread inbox is thrown away and the other side is told:

`kernel/kernel64/src/channel.rs:106-111`
```rust
    /// Closes `end`. Returns the messages that were waiting for it, for
    /// the caller to drop (outside any lock).
    pub fn close(&mut self, end: usize) -> VecDeque<Message<H>> {
        self.open[end] = false;
        core::mem::take(&mut self.inbox[end])
    }
```

Sends to a closed end fail with `PeerClosed`. A receiver first gets every message that was sent before the close, then `PeerClosed`. A process's handles all close when it exits or is killed. So a client waiting on a service that crashed is woken with an error instead of waiting forever. Entry 9 calls this the one rule that makes crash recovery possible; chapter 08 is built on it.

The kernel wraps this plain `Channel` in a `Shared` struct with a lock and **wait queues** (lists of threads sleeping until something happens):

`kernel/kernel64/src/ipc.rs:273-285`
```rust
fn channel_with(account: Option<Arc<Account>>, room: usize) -> (Object, Object) {
    LIVE.fetch_add(1, Ordering::Relaxed);
    let shared = Arc::new(Shared {
        state: IrqLock::new(State { channel: Channel::new(room), waiting: [None, None] }),
        readable: [WaitQueue::new(), WaitQueue::new()],
        writable: [WaitQueue::new(), WaitQueue::new()],
        carried: AtomicUsize::new(0),
        account,
        watches: IrqLock::new(Vec::new()),
    });
    let end = |n| Object::Channel(Arc::new(ChannelEnd { shared: Arc::clone(&shared), end: n }));
    (end(0), end(1))
}
```

`|n| ...` is a **closure**: a small unnamed function that can use variables around it (here `shared`). Each end is its own `Arc<ChannelEnd>`, and both point at one `Arc<Shared>`. When every handle to an end is gone, Rust runs that end's `Drop` code (the `Drop` trait is Rust's destructor):

`kernel/kernel64/src/ipc.rs:338-353`
```rust
impl Drop for ChannelEnd {
    fn drop(&mut self) {
        // Its receiver's place too (K62): nobody will receive here now.
        let (unread, waiting) = {
            let mut state = self.shared.state.lock();
            (state.close(self.end), state.waiting[self.end].take())
        };
        drop(waiting);
        let ends: usize = unread.iter().map(|m| ends_in(&m.handles)).sum();
        self.shared.carried.fetch_sub(ends, Ordering::Relaxed);
        self.shared.readable_now(peer(self.end));
        // A send to a closed end fails at once: no longer a wait.
        self.shared.writable_now(peer(self.end));
        bury(unread);
    }
}
```

There is no "close channel" protocol message in TheTaaJ. The lifetime of a channel *is* the lifetime of its handles. Entry 35 counts this trick being reused four times (end of a stream, end of a pipe, end of a namespace...).

The system calls a program uses are `channel_create`, `channel_send`, `channel_receive`, `handle_close` and `handle_duplicate`. In the user library they are thin wrappers:

`user/src/lib.rs:561-572`
```rust
/// Sends `data` and `handles` (which leave this process) on `channel`.
pub fn send(channel: Handle, data: &[u8], handles: &[Handle]) -> Result<(), Error> {
    abi::decode(syscall5(
        call::CHANNEL_SEND,
        channel,
        data.as_ptr() as u64,
        data.len() as u64,
        handles.as_ptr() as u64,
        handles.len() as u64,
    ))
    .map(|_| ())
}
```

`&[u8]` is a **slice**: a borrowed view of some bytes, a pointer and a length. The kernel copies the bytes in from user memory itself; it never trusts the pointer.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Unit of transfer | Messages with boundaries | Byte streams: the receiver would have to find boundaries (entry 9) |
| Queue size | Bounded (32), `QueueFull` at once | Unbounded queues: one runaway sender could use all kernel memory (entry 9) |
| Send | Never blocks | Blocking send: a sender could be held hostage by a receiver that stopped reading (entry 9) |
| A dead peer | `PeerClosed` to the other side | Silence: a client of a crashed service would wait forever (entry 9) |

### See it work

Host: `cd kernel/kernel64 && cargo test --lib` runs `messages_cross_both_ways_in_order`, `a_full_inbox_pushes_back_and_returns_the_message` and `closing_an_end_tells_the_other_and_discards_its_inbox`.

On TheTaaJ (`make run64`), the boot log shows `echoc` making `echod` crash on purpose and noticing:

```
[echoc] echod died; the channel reported PeerClosed and echoc carried on
```

Entry 9's leak test, by hand: type `ps`, note the `N channels` count, run `ls` a few times, then `ps` again. The count is the same: every reply channel and arguments channel was closed when its command ended.

### Read more

- [009 IPC: Capabilities, Handle Tables and Channels](../docs/journal/009-ipc-capabilities-and-channels.md)

---

## 5. Handles passed in messages

### The idea

If authority travels only along handles, there must be a way to give a handle to another process. In a capability system that way is the message itself: a message carries bytes *and* handles. This is how everything gets wired. To give a program the screen, you send it a handle to a channel whose other end the display service holds.

Two rules matter:

- **Move or copy?** If sending a handle copies it, the sender keeps its power and the receiver gains it. If it *moves*, the sender loses it. Moving keeps the number of holders under control; a sender who wants to keep one makes a copy first (with DUPLICATE) and sends the copy.
- **All or nothing.** A message may carry several handles. If one of them is invalid, none may move. A half-moved set would be a leak (some handles nowhere) or a theft (some handles in two places).

### An analogy

Handing over a bunch of keys in an envelope at a counter. The clerk checks every key first. If one is wrong, the whole envelope comes back to you untouched. Only when all are good does the envelope go through, and then the keys are no longer in your pocket.

Where it stops: a real envelope can be opened in transit. A message in a channel's inbox is held by the kernel, and nobody can take a handle out of it except the receiver.

### How TheTaaJ does it

The table has one operation for moving several handles at once, which checks everything before it removes anything:

`kernel/kernel64/src/cap.rs:162-181`
```rust
    /// Removes several handles at once - all of them, or none if any
    /// fails a check. Each needs `needed`, may appear only once, and must
    /// pass `allowed`. This is what sending handles in a message uses: a
    /// half-moved set of handles would be lost or duplicated authority.
    pub fn remove_all(
        &mut self,
        handles: &[Handle],
        needed: Rights,
        allowed: impl Fn(&T) -> bool,
    ) -> Result<Vec<(T, Rights)>, Error> {
        for (n, &handle) in handles.iter().enumerate() {
            if !allowed(self.get(handle, needed)?) {
                return Err(Error::InvalidArgument);
            }
            if handles[..n].contains(&handle) {
                return Err(Error::InvalidArgument);
            }
        }
        Ok(handles.iter().map(|&h| self.remove(h).expect("checked")).collect())
    }
```

`impl Fn(&T) -> bool` means "any function or closure that takes a `&T` and returns a `bool`". The caller passes in a rule; the send path passes "not an end of the very channel it is being sent on".

The kernel's `send` puts it together. It copies the bytes in first, takes the locks, does every check, and only then moves handles:

`kernel/kernel64/src/ipc.rs:475-514`
```rust
    // Copy everything in first: user memory is read once, so the process
    // cannot change it while the kernel is looking.
    let data = process::copy_from_user(data, length)?;
    let to_move = handles_from_user(handles, count)?;

    let process = me()?;
    let mut table = process.handles.lock();
    let end = Arc::clone(table.get(handle, Rights(rights::SEND))?.channel()?);
    // Its bytes counted against the sender while they wait (K103): a
    // program cannot fill the kernel's heap with messages nobody reads.
    // A message's handles are counted where they came from.
    let charge = account::Charge::take(&process.account, account::Object::MessageBytes, length).ok_or(Error::OutOfMemory)?;
    // A channel end may not travel where it would close a cycle (K66).
    let travelling: Vec<Arc<Shared>> = to_move
        .iter()
        .filter_map(|&h| match table.get(h, Rights(0)) {
            Ok(Object::Channel(other)) => Some(Arc::clone(&other.shared)),
            _ => None,
        })
        .collect();
    let nesting = (!travelling.is_empty()).then(|| NESTING.lock());
    if travelling.iter().any(|other| reaches(other, &end.shared)) {
        return Err(Error::InvalidArgument);
    }
    let mut state = end.shared.state.lock();
    // Every check before anything moves: after this point nothing fails.
    state.can_send(end.end)?;
    let moved = table.remove_all(&to_move, Rights(rights::TRANSFER), |o| !end.same_channel(o))?;
    end.shared.carried.fetch_add(ends_in(&moved), Ordering::Relaxed);
    if state.send(end.end, Message { data, handles: moved, charge: Some(charge), priority, client }).is_err() {
        unreachable!("can_send said yes");
    }
    drop(state);
    drop(nesting);
    drop(table);
    crate::tracing::point(abi::trace::kind::IPC, abi::trace::ipc::QUEUED);
    crate::tracing::point(abi::trace::kind::SEND, length);
    end.shared.readable_after_send(peer(end.end), priority, answering);
    crate::tracing::point(abi::trace::kind::IPC, abi::trace::ipc::WOKEN);
    Ok(0)
```

The skipped lines charge the message's bytes to the sender's account (so a program cannot fill the kernel's heap with messages nobody reads) and run the cycle check of section 9.

The receiving side installs the handles in the receiver's table. It checks first that they fit:

`kernel/kernel64/src/ipc.rs:710-744`
```rust
        let mut table = process.handles.lock();
        let mut state = end.shared.state.lock();
        // Someone else holding this end may have taken it meanwhile (and
        // the loan its wake-up came with is given back above).
        let Some((length, count)) = state.peek(end.end)? else { continue };
        if length as u64 > capacity || count as u64 > handle_capacity {
            return Err(Error::BufferTooSmall);
        }
        process::check_writable(buffer, length as u64)?;
        process::check_writable(handles, count as u64 * 8)?;
        if table.room() < count {
            return Err(Error::TooManyHandles);
        }
        // Nothing can fail now: take the message, install its handles.
        let message = state.receive(end.end).expect("peeked");
        drop(state);
        let (sender, client) = (message.priority, message.client);
        end.shared.carried.fetch_sub(ends_in(&message.handles), Ordering::Relaxed);
        // Room for one more: who waits to send to this end (K64).
        end.shared.writable_now(peer(end.end));
        let installed: Vec<Handle> = message
            .handles
            .into_iter()
            .map(|(object, rights)| table.insert(object, rights).expect("room checked"))
            .collect();
        drop(table);
        // Served at its sender's priority, if that is more important
        // than this thread's own (K65) - with no lock held.
        if serving {
            crate::threads::serve_at(sender, client);
        }
        process::copy_to_user(buffer, &message.data)?;
        process::copy_to_user(handles, &handles_to_bytes(&installed))?;
        crate::tracing::point(abi::trace::kind::RECEIVE, length as u64);
        return Ok(length as u64 | (count as u64) << 32);
```

`let Some(...) = ... else { continue };` is Rust's **let-else**: destructure a value, and if it does not match, run the `else` block (which must leave, here by going round the loop again).

A message that does not fit the receiver's buffer **stays queued**: `BufferTooSmall` is returned and nothing is taken. This lets the receiver try again with more room. It also means a receiver that never makes room is stuck for good: entry 24 found that the display received with no room for handles, so one message carrying a handle would have sat at the head of its queue forever, and no text would ever have been drawn again. Since then every service loop receives with room for `MESSAGE_HANDLES_MAX` handles, as the registry's comment says: "one that did not fit would stay at the head of its queue for ever".

**The 2000-deep chain.** Because a message can carry a channel end, and that channel's inbox can hold a message carrying another channel end, objects can nest without limit. Rust frees nested values by recursion: dropping the outer drops the inner, which drops the next. Entry 9 built a chain 2000 deep and dropped it: the 64 KiB kernel stack overflowed, and the guard page caught it. Any program could have crashed the kernel by building such a chain and exiting. The fix destroys messages from a work list instead of recursively:

`kernel/kernel64/src/ipc.rs:359-389`
```rust
/// Destroys messages - iteratively, not recursively.
///
/// Destroying a message drops its handles; dropping the last handle to a
/// channel end destroys *its* inbox, and so on. Done by plain recursion,
/// a chain of channels nested in each other's inboxes - which a process
/// can build as deep as it likes while holding a single handle - would
/// recurse once per link and overflow the kernel stack. So the messages
/// go into a graveyard, and only the outermost call empties it: inner
/// drops just add to the pile. The stack stays a few frames deep however
/// long the chain.
fn bury(messages: impl IntoIterator<Item = Message<Capability>>) {
    GRAVEYARD.lock().extend(messages);
    loop {
        if DRAINING.swap(true, Ordering::Acquire) {
            return; // someone further out is draining; they will get these
        }
        loop {
            let next = GRAVEYARD.lock().pop();
            match next {
                Some(message) => drop(message), // may bury more
                None => break,
            }
        }
        DRAINING.store(false, Ordering::Release);
        // Something buried between the last pop and the store above saw
        // DRAINING still set and left it to us.
        if GRAVEYARD.lock().is_empty() {
            return;
        }
    }
}
```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| A handle in a message | Moves (needs TRANSFER) | Copied: authority would spread without the sender giving anything up (entry 9) |
| Several handles | All or nothing (`remove_all`) | One at a time: a failure halfway would lose or duplicate authority (entry 9, `cap.rs`) |
| Destroying nested channels | Iteratively, from a graveyard list | Recursion: a 2000-deep chain overflowed the 64 KiB kernel stack; depth is chosen by the attacker (entry 9) |

### See it work

At every boot (`make run64`), `echoc` sends `echod` a channel end and talks over it, and builds the deep chain:

```
[echoc] handed echod a private channel and talked over it
[echoc] built and destroyed a chain of 2000 nested channels
```

Host test: `moving_several_handles_is_all_or_nothing` in `kernel/kernel64/src/cap.rs`.

### Read more

- [009 IPC: Capabilities, Handle Tables and Channels](../docs/journal/009-ipc-capabilities-and-channels.md)
- [024 Every Service Watched](../docs/journal/024-every-service-watched.md) (the display that could be wedged by one message)

---

## 6. Waiting with a deadline

### The idea

`PeerClosed` covers a service that *dies*. It does not cover one that is alive but stuck: in a loop, or waiting for something that never comes. Its handles stay open, so its clients' receives wait forever. The usual answer is a **timeout**: wait, but only until a deadline.

Timeouts are dangerous in request-reply protocols. If a client gives up and the reply arrives later, the client may take it for the answer to its *next* request, and every exchange after that is off by one. And a timeout does not tell the client whether the request was carried out: it means "unknown", not "did not happen".

### An analogy

Calling a shop and being put on hold. You can hang up after five minutes. But if you hang up, you do not know whether they processed your order. And you must not take the next call you receive as their answer to the old question.

Where it stops: on the phone you recognise the voice. A program only sees bytes, so it needs a structural guarantee, not recognition.

### How TheTaaJ does it

Every request to a service in TheTaaJ carries a **fresh reply channel**: the client makes a channel, sends one end with the request, and waits on the other. Giving up closes the client's end of *that* channel. A late reply finds nobody; the service's send fails, and services already ignore that (a client may always have died). The next request has its own new channel. A design chosen for crash safety (entry 13) made timeouts safe too.

The registry client in `user/src/services.rs` shows the pattern:

`user/src/services.rs:57-77`
```rust
    /// One exchange: the reply's length (status byte included), and
    /// the handle that came with it, if one did.
    fn call(&self, request: Request, reply: &mut [u8]) -> Result<(usize, Option<Handle>), ServiceError> {
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        // A name too long to ask for is a name nothing has.
        let length = request.encode(&mut message).ok_or(ServiceError::NotFound)?;
        let (answer, theirs) = crate::channel_create().map_err(ServiceError::Unreachable)?;
        let sent = crate::send(self.registry, &message[..length], &[theirs]);
        if sent.is_err() {
            let _ = crate::close(theirs); // not sent: still ours
        }
        // The wait has a limit, and it is a long one: while the
        // registry is being replaced the request waits in the channel,
        // and the new registry answers it.
        let deadline = crate::ticks() + crate::ANSWER_WAIT;
        let mut handles = [0u64; 1];
        let received = sent.and_then(|()| crate::receive_until(answer, reply, &mut handles, deadline));
        let _ = crate::close(answer);
        let (length, count) = received.map_err(ServiceError::Unreachable)?;
        Ok((length, (count == 1).then_some(handles[0])))
    }
```

The deadline wait is built from `object_wait_until`, which waits for a handle to become ready without taking anything:

`user/src/lib.rs:589-597`
```rust
/// As `receive`, but waits only until the tick count reaches
/// `deadline`: `TimedOut` if no message (and no closed peer) by then.
/// For a wait on someone who may never answer.
pub fn receive_until(channel: Handle, buffer: &mut [u8], handles: &mut [Handle], deadline: u64) -> Result<(usize, usize), Error> {
    match object_wait_until(&[channel], deadline)? {
        Some(_) => receive(channel, buffer, handles),
        None => Err(Error::TimedOut),
    }
}
```

The patience is one constant:

`user/src/lib.rs:623-630`
```rust
/// How long a client waits for a service's answer before it gives up,
/// in ticks: 10 seconds. A service that is merely busy answers far
/// sooner; one that has stopped answering must not take its clients
/// with it. Longer than init takes to notice a silent service and
/// start another (see its watchdog): a request that was waiting when
/// the service was replaced is answered by the new one, and the client
/// sees a pause, not a failure.
pub const ANSWER_WAIT: u64 = 1000;
```

History: entry 21 set it to 5 seconds. Entry 23 raised it to 10 when the watchdog arrived, because a client's patience must be longer than the time to detect and replace a stuck service (chapter 08 explains this rule).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Reply routing | A fresh reply channel per request | One shared reply channel: a late reply would be read as the answer to the next request (entry 21) |
| A timeout's meaning | "Unknown": the request may still be carried out | "Did not happen": not true for a slow service (entry 21) |
| Patience | 10 s, longer than detection plus restart | 5 s (entry 21's first value): clients would fail just before the replacement service could answer (entry 23) |

### See it work

`fscheck` runs at every boot inside the kernel's self-test: it points a file client at a channel nobody reads, with a patience of 10 ticks, and requires `TimedOut` after 10 to 13 ticks (entry 21). The boot log line ends in `all passed`. The stuck-service case by hand is in chapter 08: `fs stall 20`, then `ls`.

### Read more

- [021 What a Program Is Given, and a Client That Does Not Wait Forever](../docs/journal/021-what-a-program-is-given.md)
- [023 A Watchdog](../docs/journal/023-a-watchdog.md)

---

## 7. A call in one step

### The idea

Almost all IPC in a microkernel is a **call**: the client sends a request and waits for the reply. Done with plain send and receive, one call costs four system calls (send and receive on each side) and two context switches. Many kernels add a combined operation: "send this, then wait for the reply on the same channel", in one system call. L4-family kernels go further and switch the CPU straight from the client's thread to the server's.

### An analogy

Asking a question at a counter and waiting there for the answer, instead of posting a letter, going home, and coming back to check your letterbox.

Where it stops: at a counter, the clerk is right in front of you. In TheTaaJ the server thread may be asleep on another CPU, and waking it is a large part of the cost (section 17).

### How TheTaaJ does it

`CHANNEL_CALL` (system call 54) sends a request on an end and waits for the next message at the same end. The handle needs both SEND and RECEIVE. Nine words in memory describe the request, the reply buffers and a deadline:

`kernel/kernel64/src/ipc.rs:566-588`
```rust
/// call::CHANNEL_CALL (K61): a send, then a receive at the same end.
pub fn call(handle: Handle, request: u64) -> Result<u64, Error> {
    let words = words_from_user::<{ abi::CALL_REQUEST_WORDS }>(request)?;
    // Looked up once, for the send and the receive both (K251): its
    // rights checked for both here. (A handle closed meanwhile by
    // another thread does not stop the call - as it does not stop a
    // receive already waiting on it.)
    let process = me()?;
    let end = Arc::clone(process.handles.lock().get(handle, Rights(rights::SEND | rights::RECEIVE))?.channel()?);
    crate::tracing::point(abi::trace::kind::IPC, abi::trace::ipc::LOOKED_UP);
    // The request carries the caller's priority (K65, K98's first step):
    // the server works at it until it takes its next message. Only a
    // call's: its caller waits for the answer, so the server is working
    // for it. A plain send may be anything - a driver's news to a
    // program that then computes for an hour - and lends nothing. Read
    // here, before any lock is taken: the scheduler has locks of its own.
    let priority = crate::threads::running_priority();
    send_lending(handle, words[0], words[1], words[2], words[3], priority, Some((&process, &end)))?;
    let deadline = (words[8] != abi::wait::FOREVER).then_some(words[8]);
    // The answer is not a new request: whatever this thread was lent for
    // the one it is serving (a server calling another) it keeps.
    receive_serving(handle, words[4], words[5], words[6], words[7], deadline, false, Some((&process, &end)))
}
```

A send that fails waits for nothing. A reply that does not come by the deadline is `TimedOut`, and the request stays sent. The program side, `taaj::call`, fills in the nine words:

`user/src/lib.rs:935-959`
```rust
/// Sends a request on `channel` and waits for the next message at the
/// same end, its reply, in one call (K61): as `send`, then `receive`.
/// Until `deadline`, if there is one (TimedOut, the request sent).
pub fn call(
    channel: Handle,
    request: &[u8],
    handles: &[Handle],
    reply: &mut [u8],
    reply_handles: &mut [Handle],
    deadline: Option<u64>,
) -> Result<(usize, usize), Error> {
    let words: [u64; abi::CALL_REQUEST_WORDS] = [
        request.as_ptr() as u64,
        request.len() as u64,
        handles.as_ptr() as u64,
        handles.len() as u64,
        reply.as_mut_ptr() as u64,
        reply.len() as u64,
        reply_handles.as_mut_ptr() as u64,
        reply_handles.len() as u64,
        deadline.unwrap_or(abi::wait::FOREVER),
    ];
    let packed = abi::decode(syscall(call::CHANNEL_CALL, channel, words.as_ptr() as u64, 0))?;
    Ok(((packed & 0xffff_ffff) as usize, (packed >> 32) as usize))
}
```

What the measurements said (entry 269): on its own, the call is *as fast as* a send and a receive. One system call fewer saves little next to two context switches. On two CPUs, most of the 21 us of a round trip was waking a thread on the other CPU. Entry 269 left "switch straight to the server on the caller's CPU" to the scheduler's lane. Entry 314 later did it: a call's request, and the server's answer, each wake their thread onto the waker's CPU (a "sync" wake-up). After that, a `channel_call` between two programs on 2 CPUs cost what it costs on 1 (about 7-9 us under that machine's KVM). You can see the hook in the kernel: a message sent by a thread serving a call wakes its reader "answering":

`kernel/kernel64/src/ipc.rs:189-206`
```rust
    /// `readable_now` for a message sent by a thread serving a call
    /// (K199): most likely the answer its caller waits for, woken onto
    /// this CPU (`WaitQueue::wake_all_answering`).
    fn readable_answering(&self, end: usize) {
        self.readable[end].wake_all_answering();
        self.tell_ports(end, abi::wait::READY);
    }

    /// The wake-up a sent message makes: lending for a call's request
    /// (`priority`), as an answer if the sender serves a call and lends
    /// nothing, else plain.
    fn readable_after_send(&self, end: usize, priority: Option<i8>, answering: bool) {
        if priority.is_none() && answering {
            self.readable_answering(end);
        } else {
            self.readable_lending(end, priority);
        }
    }
```

The scheduling side of this is in [05-threads-and-scheduling](05-threads-and-scheduling.md).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The call | Send, then wait, in the kernel, one system call | Switching straight to the server's waiting thread in the same call: that is the scheduler's (`sched.rs`), so it became its own item, K199 (entry 269). It was done later as a wake-up on the same CPU, not one call (entry 314) |
| Priority | A call's request lends the caller's priority; a plain send lends nothing | Lending on every send: "a driver's news to a program that then computes for an hour" would carry a priority it should not (code comment above) |

### See it work

On TheTaaJ, at every boot: `[echoc] a request and its reply in one call`. Then type `with programs ipcbench all` (with `ipcbench` on the disk; see section 17). One of its lines compares a send-and-receive round trip with a `channel_call` round trip on the same channel; entry 269 found the two about the same.

### Read more

- [269 Channels: a call in one step, a wait for room, and no cycles](../docs/journal/269-ipc-1.md)
- [314 A call on the caller's CPU both ways](../docs/journal/314-sched-5.md)

---

## 8. Waiting for room

### The idea

A bounded queue refuses a send when it is full. What should the sender do then? It can give up, or try again. Trying again in a loop (yield, retry; sleep a tick, retry) wastes CPU and adds delay, and it asks the sender to guess when to look. The kernel knows the exact moment there is room: when the receiver takes a message. A better design lets the sender **wait for room**, and be woken then.

In Unix this is `poll` with `POLLOUT`, or `select`'s write set: "tell me when this descriptor can be written".

### An analogy

A car park with a full sign. You can circle the block again and again, or you can wait at the barrier, and the barrier opens the moment a car leaves.

Where it stops: at the barrier, only one car gets the space. In TheTaaJ every waiting sender is woken; the first to send gets the slot and the others may find the queue full again and wait again.

### How TheTaaJ does it

Each channel end has a second pair of wait queues, `writable`, beside the readers' `readable`. A receive wakes the writers of the end that sent to it; a closing end wakes the writers of its peer (a send to a closed end fails at once, so there is nothing to wait for). Both are visible in the receive code and the `Drop` code above: `end.shared.writable_now(peer(end.end))`.

A new system call, `OBJECT_WAIT_FOR` (53), is like `object_wait_until` but takes a word per handle saying what to wait for: `wait::READY` (a message, a closed peer, an interrupt) or `wait::WRITABLE`. The kernel decides readiness here:

`kernel/kernel64/src/ipc.rs:1295-1307`
```rust
impl Waitable {
    fn ready(&self) -> bool {
        match self {
            // Ready if a receive would not wait: a message, or a closed peer.
            Waitable::Channel(end) => !matches!(end.shared.state.lock().peek(end.end), Ok(None)),
            // Ready if a send would not wait: room, or a closed peer.
            Waitable::Writable(end) => !matches!(end.shared.state.lock().can_send(end.end), Err(Error::QueueFull)),
            Waitable::Process(p) => p.exit_code().is_some(),
            Waitable::Interrupt(line) => line.is_pending(),
            Waitable::Pressure => crate::pressure::ready(),
            Waitable::Port(port) => port.has_pending(),
        }
    }
```

`matches!` is a macro that tests whether a value fits a pattern and returns a `bool`.

For programs:

`user/src/lib.rs:898-903`
```rust
/// Waits until a send on `channel` would not find its queue full (room,
/// or a closed peer), until `deadline` if there is one: false if it
/// did not come by then (K64).
pub fn wait_writable(channel: Handle, deadline: Option<u64>) -> Result<bool, Error> {
    object_wait_for(&[[channel, abi::wait::WRITABLE]], deadline).map(|ready| ready.is_some())
}
```

The user library's two writers moved to it: `write_to_stream` (pipes, output to a file), which used to yield 64 times and then sleep a tick at a time, and `write_to_display`. keeper uses it too: while sending init its device messages, it waits for room *or* a request from init *or* init's end, in one wait (chapter 08).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How to say "writable" | A new call with a word per handle | A bit in the handle: a handle's high half is its generation, all 32 bits of it. A blocking send: a program waiting for room on one channel and a message on another needs one wait for both (entry 269) |

### See it work

At every boot, `echoc` checks that a full channel is not writable, and is once a message is taken, and that an unknown wait is `InvalidArgument` (entry 269). These checks are part of the `echoc` lines in the boot log; a failure prints `[echoc] FAILED: ...`.

### Read more

- [269 Channels: a call in one step, a wait for room, and no cycles](../docs/journal/269-ipc-1.md)

---

## 9. No cycles

### The idea

Reference counting frees an object when nothing refers to it. Its classic weakness is a **cycle**: A refers to B and B refers to A, and nothing else refers to either. Each keeps the other's count above zero, so neither is ever freed. That is a leak.

Channels in a capability system can form exactly such cycles. Put end A in channel B's inbox and end B in channel A's inbox, then close every handle you hold. Both channels stay alive, held only by each other, and no process can ever reach them. A program could make kernel memory that nobody can give back.

There are two general cures:

- **A cycle collector** (as in Python, or garbage-collected languages): find, from time to time, groups of objects that only refer to each other, and free them.
- **A rule that stops cycles forming**: check at the moment a reference is created.

### An analogy

Two lockboxes, each holding the only key to the other. Once you put the last key in, neither box can ever be opened. The safe answer is to refuse to put a key into a box if that key's box already (directly or indirectly) holds the key to this one.

Where it stops: real lockboxes are rare and few. Here a program can make thousands, nested in long chains, and the check has to be fast for the common case of messages with no channel ends at all.

### How TheTaaJ does it

TheTaaJ chose the rule. Before a channel end travels, the kernel follows what that end's channel holds: the ends waiting in its inboxes, the channels those belong to, and what they hold. If the channel the end is being sent on is among them, the send would close a cycle, and it is refused with `InvalidArgument`:

`kernel/kernel64/src/ipc.rs:307-331`
```rust
/// Whether a channel holding an end of `from` would be in a cycle with
/// `to`: whether `to` is `from`, or among the channels whose ends `from`
/// holds, and theirs (K66). Under NESTING: nothing else can add an end to
/// any inbox meanwhile. Each channel's lock is taken alone, in turn.
fn reaches(from: &Arc<Shared>, to: &Arc<Shared>) -> bool {
    let mut seen = alloc::collections::BTreeSet::new();
    let mut next = alloc::vec![Arc::clone(from)];
    while let Some(channel) = next.pop() {
        if Arc::ptr_eq(&channel, to) {
            return true;
        }
        if channel.carried.load(Ordering::Relaxed) == 0 || !seen.insert(Arc::as_ptr(&channel) as usize) {
            continue;
        }
        let state = channel.state.lock();
        for message in state.queued() {
            for (object, _) in &message.handles {
                if let Object::Channel(end) = object {
                    next.push(Arc::clone(&end.shared));
                }
            }
        }
    }
    false
}
```

This is a depth-first search with a `seen` set, using an explicit stack (`next`) instead of recursion, for the same stack-depth reason as `bury`. `Arc::ptr_eq` asks "are these the same object?" (same address), not "are they equal in value?".

Two things keep it cheap:

- Each channel counts the ends waiting in its inboxes (`carried`). A channel holding none is passed without even taking its lock.
- A message with no channel ends in it, which is nearly every message, does no search at all.

The search and the send must be one atomic step. Otherwise two sends could each search, each find no cycle, and close one between them (A's end into B while B's end goes into A). So every send that carries channel ends takes one global lock, `NESTING`:

`kernel/kernel64/src/ipc.rs:487-498`
```rust
    // A channel end may not travel where it would close a cycle (K66).
    let travelling: Vec<Arc<Shared>> = to_move
        .iter()
        .filter_map(|&h| match table.get(h, Rights(0)) {
            Ok(Object::Channel(other)) => Some(Arc::clone(&other.shared)),
            _ => None,
        })
        .collect();
    let nesting = (!travelling.is_empty()).then(|| NESTING.lock());
    if travelling.iter().any(|other| reaches(other, &end.shared)) {
        return Err(Error::InvalidArgument);
    }
```

The lock order is documented in `ipc.rs`: the handle table, then `NESTING`, then a channel's state. A fixed lock order is what prevents deadlock (two threads each holding one lock and waiting for the other's).

History: entry 110 found this leak while reviewing the IPC code ("`ipc.rs` says it itself"): only the one-step cycle, an end sent through its own channel, was refused. Entry 269 closed it.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How | A rule: a search at send time | A cycle collector: it must find, while channels keep changing, sets of channels that only hold each other; much more code, on its own schedule (entry 269) |
| Which rule | Refuse only a send that closes a cycle | Refuse sending any end whose channel holds ends: simpler, but it forbids chains, which programs may use; `echoc` builds one (entry 269) |
| The race | One lock for every send that carries channel ends | A lock per channel, taken in address order along the search: many locks for a rare case (entry 269) |

### See it work

At every boot (`make run64`):

```
[echoc] cycles of two and three channels refused; a chain let through
```

Entry 269 tells how the first version of this test was wrong: its "three-channel cycle" had all three edges pointing into channel 2, which is not a cycle, and the kernel rightly let it through.

### Read more

- [110 The IPC items: measuring and speeding up messages, and the cycle leak](../docs/journal/110-ipc-items.md)
- [269 Channels: a call in one step, a wait for room, and no cycles](../docs/journal/269-ipc-1.md)

---

## 10. Ports, and services with several threads

### The idea

A server usually has many clients, each on its own channel. It needs one wait that wakes when *any* of them has a message. The simple design (Unix `select` and `poll`, and TheTaaJ's `object_wait`) passes the whole list on every wait. The kernel joins the wait queue of every handle and checks each when it wakes. Its cost grows with the number of handles watched, not with the number that are ready.

The scalable design (Linux `epoll`, BSD `kqueue`, Windows I/O completion ports) registers interest once, in a kernel object. Each source, when it becomes ready, puts a note into that object's queue. A wait just takes notes off the queue: its cost grows with what is ready.

Two ways to report readiness:

- **Level-triggered:** a ready source is reported at every wait until it is drained.
- **Edge-triggered:** a source is reported once per change (per message).
- **One-shot:** a source is reported once, then not again until the program re-arms it.

Once several threads wait on the same object, this choice decides whether one client's requests can be served by two threads at once, out of order.

### An analogy

A restaurant with a ticket rail. Instead of each waiter walking round every table asking "ready to order?", a table that is ready clips a ticket on the rail. A waiter takes the next ticket. One-shot means: once a waiter has taken table 5's ticket, table 5 cannot put up another ticket until that waiter is done with it, so two waiters never serve table 5 at once.

Where it stops: tables that are not ready cost nothing on the rail, as in the port. But a restaurant does not lose a ticket when a table leaves; a port forgets a channel whose holder closed it, the next time its key comes up.

### How TheTaaJ does it

A **port** is a kernel object with three system calls: `PORT_CREATE` (56), `PORT_BIND` (57) and `PORT_WAIT` (58). A program binds a channel end to a port under a key (any 64-bit number it chooses), saying what to wait for: a message (`wait::READY`) or room to send (`wait::WRITABLE`). A wait returns ready keys.

`kernel/kernel64/src/ipc.rs:2501-2528`
```rust
// A key, once handed out, sleeps until it is bound again (one-shot): with
// several threads waiting on one port, one channel is served by one of
// them at a time, and a key cannot be handed out twice for one message.
// A key handed out is checked first: a queued key whose channel is no
// longer ready (its message taken meanwhile) is passed over, and stays
// armed.

pub struct Port {
    state: IrqLock<PortState>,
    waiters: WaitQueue,
    /// Whose it is: counted as a channel (K103).
    account: Option<Arc<Account>>,
}

struct PortState {
    bindings: alloc::collections::BTreeMap<u64, Binding>,
    /// Keys told ready, in order, each at most once.
    queued: alloc::collections::VecDeque<u64>,
}

struct Binding {
    end: alloc::sync::Weak<ChannelEnd>,
    what: u64,
    /// Handed out only while armed: binding again arms it.
    armed: bool,
    /// In `queued` now.
    queued: bool,
}
```

`Weak<T>` is the non-owning sibling of `Arc<T>`: it points at the value but does not keep it alive. `upgrade()` gives an `Arc` if the value still exists, `None` if not. The port holds weak references to channel ends, and each channel holds weak references to its ports. So a binding keeps nothing open: a client that closes its channel is not kept alive by the server's port.

When a channel becomes ready it posts the key, once:

`kernel/kernel64/src/ipc.rs:2530-2542`
```rust
impl Port {
    /// `key`'s channel is ready: queued, if armed and not queued yet.
    fn post(&self, key: u64) {
        let mut state = self.state.lock();
        let Some(binding) = state.bindings.get_mut(&key) else { return };
        if !binding.armed || binding.queued {
            return;
        }
        binding.queued = true;
        state.queued.push_back(key);
        drop(state);
        self.waiters.wake_all();
    }
```

A port holds up to `port::BINDINGS_MAX` = 4096 keys, against `WAIT_HANDLES_MAX` = 256 for `object_wait`.

**A pool of threads.** With one-shot keys, a server can run several threads on one port. `taaj::pool::serve` does it:

`user/src/pool.rs:32-59`
```rust
/// Starts `threads` threads, each waiting on `port` and calling `work`
/// with each key it is handed. `work` binds the key's channel again when
/// it wants to hear of it again (`port_bind`). Key STOP is the pool's.
pub fn serve(threads: usize, port: Handle, work: impl Fn(u64) + Send + Sync + 'static) -> Result<Pool, Error> {
    let (stop, stopped) = crate::channel_create()?;
    crate::port_bind(port, stopped, STOP, abi::wait::READY)?;
    let work = Arc::new(work);
    let mut started = Vec::with_capacity(threads);
    for _ in 0..threads.max(1) {
        let work = Arc::clone(&work);
        started.push(thread::spawn(move || {
            let mut keys = [0u64; 1];
            loop {
                match crate::port_wait(port, &mut keys, None) {
                    // Bound again, still ready: the next thread hears it.
                    Ok(Some(_)) if keys[0] == STOP => {
                        let _ = crate::port_bind(port, stopped, STOP, abi::wait::READY);
                        return;
                    }
                    Ok(Some(_)) => work(keys[0]),
                    Ok(None) => {}
                    Err(_) => return,
                }
            }
        })?);
    }
    Ok(Pool { threads: started, stop, stopped })
}
```

`Send + Sync + 'static` are trait bounds that the compiler checks: the closure `work` may be moved to another thread (`Send`), shared between threads (`Sync`), and borrows nothing that could disappear (`'static`). This is how Rust stops data races at compile time. `move ||` makes the thread's closure take ownership of what it uses.

Stopping a pool had a trap: a thread waiting in `PORT_WAIT` holds the port itself, so closing the port's handle wakes nobody. `Pool::stop` sends on a channel bound under its own key, and each thread that gets that key binds it again before ending, so the next thread gets it too.

The file service now waits on a port: each open file, directory and stream is bound under a key that says what it is (see `user/src/bin/common/serve.rs`). Files open at once went from 200 to 768, the service's handle table being the limit now. It still serves with one thread, because TaajFS served one request at a time when this was written (entry 275).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Hand a key out once (one-shot) | Yes: bound again to hear of it again | Level: two threads would both take one client's key and serve its requests out of order. Edge: a program that takes one message of several hears nothing of the rest (entry 275) |
| What a binding holds | Weak references, both ways | The port holding the channel open: a closed client would live on as long as the service (entry 275) |
| Ports for what | Channel ends: messages, room | Processes, interrupts, pressure: few waiters, and `object_wait` serves them (entry 275) |
| Several threads | A pool in the user library, on a port | Threads in the kernel's own services: there are none; services are programs (entry 275) |
| The file service's threads | One thread, on a port | Several threads over the store of that time: TaajFS served one request at a time, so threads would only queue on its lock (entry 275) |

### See it work

At every boot (`make run64`):

```
[echoc] a port: 300 channels in one wait; a key handed out once, again when bound again
```

(300 is 44 more than `object_wait` takes.) And `with programs ipcbench all` prints a pool measurement that the benchmark test requires in this form:

```
ipcbench: 4 clients, 50 us of work a request: a server with 1 thread N requests/s, with 4 threads M requests/s; every reply its own request's, no client served by two threads at once: yes
```

Entry 275's numbers on the PC under KVM: 1 CPU, 17008 / 17110 requests per second (four threads change nothing: the work is the one CPU's either way); 2 CPUs, 13320 / 31201 (four threads serve 2.3 times as many).

### Read more

- [275 Ports, and services with several threads](../docs/journal/275-ipc-2.md)

---

## 11. Messages of 16 KiB

### The idea

The maximum size of a message is a trade-off. Small messages keep kernel buffers and queues small, but anything bigger must be cut into pieces, each costing system calls and context switches. Big messages move data with fewer crossings, but every full queue holds more kernel memory, and programs need bigger buffers (often on the stack).

### An analogy

Moving house with a car or with a van. The van carries 16 times as much per trip. But a parking space for a van is bigger, and every street with 32 parked vans needs much more room.

Where it stops: a van trip costs more fuel than a car trip. A 16 KiB message costs barely more than a 1 KiB one: the fixed cost of a message (the system calls and the switches) dominates.

### How TheTaaJ does it

Until entry 276 a message carried at most 1 KiB. Every bigger transfer was cut into pieces of 1023 bytes (one byte for the kind): a file read through the file service, a stream (a program's output written to a file), a pipe, text for the screen. A 1 MiB file was a thousand requests.

Entry 276 changed one constant, `MESSAGE_MAX`, to 16 KiB (the ABI snippet in section 4). Everything that took its size from it now carries 16 times as much at once: the file protocol's reads (`READ_MAX`), stream pieces and listings; programs' standard input and output (`stream::DATA_MAX`); TCP data between the network service and a program; libc's pipes. Two protocols keep 1 KiB through the new `MESSAGE_SMALL`: a network card's frame pieces, and a UDP datagram, because their limit is really a packet's.

"The one number touched 40 files, but almost all of them took it from the abi already" (entry 276). The ones that had written 1023 or 1024 themselves were tests.

The measured effect, with `fsbench` (entry 276, PC, 1 CPU):

| | Before (1 KiB) | After (16 KiB) |
|---|---|---|
| An 8 MiB file read by messages | 7 MB/s | 111 MB/s |
| 2000 names listed | 28 ms | 2 ms |
| A small file read | 381, 343 us | 207, 268 us |
| An 8 MiB file written | 35, 33 MB/s | 35, 34 MB/s |

Reads and listings gained about 16 times; writes did not change, because they wait for the disk's commits, not for messages.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Bigger messages or shared rings | Bigger messages | Shared rings for streams: a protocol of their own for every stream, and a memory object each; bigger messages change one number and every protocol gains (entry 276) |
| How big | 16 KiB | 64 KiB: a full queue (32 messages) would be 2 MiB, half of what a program may have queued in all; programs keep buffers of this size, many on the stack; 16 KiB still fits a 16-bit length (entry 276) |
| The NIC and UDP | Kept at 1 KiB | Grown with the rest: a frame or datagram bigger than a packet is refused below, and their tests are about those edges (entry 276) |

### See it work

`make fsbench64-test` runs the file-system benchmark on 1 and 2 CPUs, on the PC and on AArch64, and writes its table to `build/fsbench64.log.summary`. On TheTaaJ: `with programs fsbench` (with `fsbench` on the disk).

### Read more

- [276 Messages of 16 KiB](../docs/journal/276-ipc-3.md)

---

## 12. One copy per message

### The idea

A message usually crosses memory twice: from the sender into a kernel buffer, and from the kernel buffer into the receiver. The middle buffer exists so the message can wait in a queue. But in the most common case, a service answering a client who is already waiting, nothing needs to wait: the kernel could copy straight from one process's memory into the other's, once, with no allocation.

### An analogy

Handing a parcel directly to someone standing at the door, instead of putting it in a depot and having them collect it from there.

Where it stops: you can only hand it over if they are at the door at that moment, with empty hands big enough for the parcel. Otherwise it goes to the depot as before.

### How TheTaaJ does it

A thread blocked in `receive` with nothing waiting leaves a note at its end: its process, its buffer, its room (`Waiting`, in `ipc.rs`). A sender whose message has no handles, sending to that end while its inbox is empty, copies straight into that buffer:

`kernel/kernel64/src/ipc.rs:521-560`
```rust
fn send_direct(
    end: &Arc<ChannelEnd>,
    data: u64,
    length: u64,
    priority: Option<i8>,
    client: Option<Arc<kernel64::policy::SchedContext>>,
    answering: bool,
) -> Option<Result<u64, Error>> {
    let to = peer(end.end);
    // The receiver, claimed: nobody else copies into it meanwhile.
    let (receiver, buffer) = {
        let mut state = end.shared.state.lock();
        if state.can_send(end.end).is_err() || state.peek(to) != Ok(None) {
            return None;
        }
        let waiting = state.waiting[to].as_mut().filter(|w| !w.busy && w.delivered.is_none() && length <= w.capacity)?;
        waiting.busy = true;
        (Arc::clone(&waiting.process), waiting.buffer)
    };
    let copied = process::copy_between(&receiver, buffer, data, length);
    if copied.is_ok() {
        crate::tracing::point(abi::trace::kind::IPC, abi::trace::ipc::COPIED);
    }
    {
        let mut state = end.shared.state.lock();
        if let Some(waiting) = state.waiting[to].as_mut() {
            waiting.busy = false;
            if copied.is_ok() {
                waiting.delivered = Some(length);
                waiting.priority = priority;
                waiting.client = client;
            }
        }
    }
    copied.ok()?;
    crate::tracing::point(abi::trace::kind::SEND, length);
    end.shared.readable_after_send(to, priority, answering);
    crate::tracing::point(abi::trace::kind::IPC, abi::trace::ipc::WOKEN);
    Some(Ok(0))
}
```

Returning `None` means "could not do it directly: queue it as before". `process::copy_between` holds both processes' page tables while it copies, taken in the order of their process numbers, so that two processes copying towards each other cannot deadlock. The pieces of the copy are kept on the stack: nothing is allocated with locks held.

Everything else still goes through the queue: a message with handles, a receiver not waiting, a receiver waiting through a port, a copy that fails. And no message may be lost or doubled: a receiver interrupted while a copy into it is under way waits for it to finish (the `busy` flag).

Measured (entry 302): the median round trip between two programs went from 6.4 to 5.0 us on the first PC configuration (22% faster), and 16% and 12% faster on the two emulated AArch64 configurations. On the second PC configuration it did not change: "whatever dominates it there, it is not this copy".

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Reach | Messages with no handles, to a receiver blocked in receive | Every message: moving handles straight into another table would mean two handle tables locked at once, for the few messages that carry them (entry 302) |
| Two processes' pages at once | Locked in the order of their process numbers | One after the other: the receiver's pages could be unmapped by another of its threads in between (entry 302) |
| Pieces | On the stack: a message is 16 KiB at most | A list allocated with the locks held: not allowed there (entry 302) |

### See it work

`make ipcbench64-test` (section 17). Entry 302's lesson: "The one-copy path is mostly the cases it refuses."

### Read more

- [302 The kernel's log behind a right, and one copy per message](../docs/journal/302-ipc-4.md)

---

## 13. Shared memory for big transfers

### The idea

For really large data (a framebuffer, a disk's DMA buffers, a file of megabytes), even one copy per message is too many. **Shared memory** maps the same physical pages into two address spaces. One process writes; the other reads the same bytes, with no copy at all. What remains is coordination: a short message to say "the data is ready", and agreement on who may write when.

In a capability system, the shared pages are themselves an object reached through a handle. Rights decide who may map them for writing and who only for reading.

### An analogy

A shared whiteboard in a corridor between two offices. Instead of photocopying a page and posting it, you write on the board and send a one-line note: "board is ready". The other office reads it in place.

Where it stops: two people can see each other writing on a whiteboard. Two processes cannot: they must agree by message who writes and when, or they may read half-written data.

### How TheTaaJ does it

A **memory object** is a set of physical pages behind a handle (chapter [04-memory](04-memory.md) covers them in depth). `memory_create` makes one and charges its pages to the maker. With `READ` and `WRITE` rights, `memory_map` maps it. A handle copied with only `READ` maps read-only.

The IPC benchmark shows the pattern. It lends a read-only copy of a 1 MiB object to the other program, then for each round writes the whole MiB and sends a one-byte message; the other side sums what it reads and sends the sum back:

`user/src/bin/ipcbench.rs:376-391`
```rust
    let (memory, base) = shared;
    let lent = taaj::duplicate(memory, abi::rights::READ | abi::rights::TRANSFER);
    let mut ok = lent.is_ok_and(|lent| send(to_it, &[MEMORY], &[lent]).is_ok());
    let mut reply = [0u8; 16];
    ok = ok && taaj::receive(from_it, &mut reply, &mut []).is_ok_and(|(n, _)| &reply[..n] == b"ok");
    let start = taaj::monotonic_ns();
    for round in 0..SHARED_ROUNDS {
        // SAFETY: SHARED bytes, mapped writable above.
        let words = unsafe { core::slice::from_raw_parts_mut(base.cast::<u64>(), (SHARED / 8) as usize) };
        let mut sum = 0u64;
        for (n, word) in words.iter_mut().enumerate() {
            *word = round << 32 | n as u64;
            sum = sum.wrapping_add(*word);
        }
        ok = ok && send(to_it, &[GO], &[]).is_ok() && receive_u64(from_it) == Some(sum);
    }
```

`unsafe` marks code where the programmer, not the compiler, promises the rules hold. Turning a raw address into a Rust slice is such a place: the compiler cannot know that `base` points at `SHARED` mapped bytes. The `// SAFETY:` comment says why it is true; the project's `unsafe-check` requires such comments.

The numbers (entry 186, PC under KVM, 1 CPU): shared memory moved 14768 MB/s, against 1057 MB/s through 1 KiB messages. On 2 CPUs, 12422 against 591 MB/s. That gap is the argument for big transfers through memory objects: the disk drivers' DMA memory, the screen's framebuffer, and the block protocol's "many sectors through a memory object" all use them (chapters 09 and 15).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Bulk data | Memory objects behind handles, mapped with the rights of the handle | Copying through messages: 0.6 to 1 GB/s against 12 to 15 GB/s through shared memory (entry 186, which calls this "the case for" bigger messages or rings, K63, and frames through shared rings, K54) |

### See it work

`with programs ipcbench all` prints, among others:

```
ipcbench: shared memory, 1 MiB at a time: N MB/s (16 MiB), every byte checked
```

(The format is what `ipcbench-test.sh` requires.) The sum check means a wrong byte fails the run.

### Read more

- [186 The IPC benchmark](../docs/journal/186-ipc-benchmark.md)

---

## 14. The service registry

### The idea

Once there are many services, programs need to find them. Handing every program its channels in a fixed order ("startup handle 5 is the files") works, but it is a fact kept in two source files and checked by nothing. Most microkernel systems have a **name server** (also called a service manager, a broker): a table from names to services. A program asks for `"files"` and gets a channel to the file service.

Done the obvious way, a name server destroys a capability system. If there is one global table and anyone may ask it for anything, the name `"disk"` is all it takes to reach the disk. The name server has become ambient authority: power you have just by being there and knowing a word.

The question is therefore not "how to store names", but **how a program can ask for services by name without names becoming power**.

### An analogy

A hotel concierge. A naive concierge gives anyone the key to any room they name. A careful concierge has a separate list for each guest, decided by the manager: guest A may ask for the gym and the pool, guest B only for the pool. If B asks for the gym, the concierge says "we have no gym", not "you are not allowed in the gym".

Where it stops: in a hotel, guests can talk to each other and learn there is a gym. In TheTaaJ, a program sees only its own list.

### How TheTaaJ does it

The answer uses the mechanism the system already trusts: **which channel a request arrived on**. There is not one channel to the registry. Every client has its own, and on each channel a different set of names exists. That set is the channel's **namespace**:

```
                       +----------- registry ------------+
   init == admin =====>|  services: keys display init    |
                       |            system files ...     |
                       |                                 |
   shell =============>|  "shell": keys display init     |
                       |           system files ...      |
                       |           disk.look             |
                       |                                 |
   fs ================>|  "fs":    disk                   |
                       +---------------------------------+
```

The shell's channel has many names; the file service's has one. When the shell asks for `"disk"`, which *is* registered, the answer is the same as for a name nobody ever heard of.

The logic is a host-tested crate, `registry/`, generic over the handle type `H`. The lookup:

`registry/src/table.rs:158-168`
```rust
    /// The service `name`, as seen from the namespace at `index`: its
    /// handle, and the rights a copy is to carry.
    pub fn lookup(&self, index: usize, name: &str) -> Result<(&H, u32), Miss> {
        let meant = self.namespaces.get(index).and_then(|namespace| namespace.names.iter().find(|(allowed, _)| allowed == name));
        let Some((_, meant)) = meant else { return Err(Miss::NotInNamespace) };
        self.services
            .iter()
            .find(|service| service.name == *meant)
            .map(|service| (&service.handle, service.rights))
            .ok_or(Miss::NotRegistered)
    }
```

The two ways to miss are kept apart for the log, but the client is told the same thing:

`registry/src/table.rs:47-56`
```rust
/// Why a lookup found nothing. The client is told only "not found"
/// either way; the difference is for the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Miss {
    /// The name is not in the client's namespace.
    NotInNamespace,
    /// It is, but nothing is registered under it - the service has not
    /// started, or the machine has no such device.
    NotRegistered,
}
```

The registry program answers a lookup with a fresh copy of the service's handle, with the rights init said, plus TRANSFER so it can leave:

`user/src/bin/registry.rs:107-126`
```rust
        Some(Request::Lookup(name)) => {
            let found = table.lookup(index, name).map_err(|miss| match miss {
                Miss::NotInNamespace => "it is not in its namespace",
                Miss::NotRegistered => "nothing is registered under that name",
            });
            // A copy for this client: the rights init said, and the
            // right to be sent - without which it could not leave here.
            let copy = found.and_then(|(&handle, rights)| taaj::duplicate(handle, rights | TRANSFER).map_err(|_| "it could not be copied"));
            match copy {
                Ok(copy) => {
                    if taaj::send(reply, &[OK], &[copy]).is_err() {
                        let _ = taaj::close(copy); // not sent: still ours
                    }
                }
                Err(why) => {
                    println!("[registry] {} asked for {name:?}: {why}", table.label(index));
                    let _ = taaj::send(reply, &[NOT_FOUND], &[]);
                }
            }
        }
```

Names are deliberately dull, because they are compared byte for byte and shown to the user:

`registry/src/protocol.rs:64-73`
```rust
/// Most bytes in a name.
pub const NAME_MAX: usize = 32;

/// Whether `name` can name a service: 1 to NAME_MAX of a-z, 0-9, '.'
/// and '-'. Strict, because names are compared byte for byte and shown
/// to the user: no two names should look alike.
pub fn valid_name(name: &str) -> bool {
    (1..=NAME_MAX).contains(&name.len())
        && name.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'.' || byte == b'-')
}
```

**Who registers.** Only init, on an admin channel nobody else holds. init is told what each service serves by the service files (chapter 08): `serves files files.out send delegable` in `fs.service`.

**An ordering that matters.** The registry drains everything init has said before it answers any client, and init sends every service before any namespace. So by the time the registry knows a client's channel exists, it knows everything that client may find:

`user/src/bin/registry.rs:198-208`
```rust
    loop {
        // What init has said comes first, all of it: a client must not
        // be answered from a table that is only half filled. init
        // sends the services before the namespaces, so by the time a
        // client's channel is known here, so is everything it may find.
        while let Ok(Some(_)) = taaj::poll(&[init]) {
            match taaj::receive(init, &mut message, &mut handles) {
                Ok((length, count)) => admin(&mut table, &message[..length], &handles[..count]),
                Err(_) => return 0, // init is gone: so is the system
            }
        }
```

Entry 34 says this race was found by reading the design, not by testing: without the ordering, a freshly started registry could have answered the shell's first lookup "not found" for a service two messages away from being registered, about one boot in a hundred.

**What moved to names and what did not.** A service gets what it *works on* (an interrupt line, ports, the framebuffer, its own request channel) as startup handles: nobody else should ever find those. What it *uses of another service* it asks the registry for. kbd, the display and the disk driver use no other service, so they have no names at all.

**Handles come back by type.** The table never closes a handle; it cannot, since `H` might be a number in a test. Anything it stops holding or refuses comes back through the return value: `register` returns `Ok(Some(old))` when a name is replaced and `Err(handle)` when it is refused. A dropped handle would be a channel whose other end never sees it close. Making that part of the signature means the compiler asks "what happens to the handle?".

A Rust detail from the same crate: `#[derive(Default)]` on `Table<H>` would have required `H: Default`, though an empty table contains no `H`. The derive adds the bound to every type parameter without looking. So it is written by hand:

`registry/src/table.rs:63-69`
```rust
// Written out, not derived: `#[derive(Default)]` would demand that H
// have a default too, and an empty table holds no H at all.
impl<H> Default for Table<H> {
    fn default() -> Self {
        Table { services: Vec::new(), namespaces: Vec::new() }
    }
}
```

**The registry can crash.** It keeps nothing init cannot tell it again. init holds the original of every handle and both ends of every client channel. When the registry ends, init starts another and sends the whole list again. A lookup sent while there was no registry waits in its channel's queue and is answered by the new one. And services already found are unaffected: **the registry is needed to find a service, not to use it.**

### Why this way

From entry 34's table:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who may look up what | A namespace per client channel | One global table: a name becomes ambient authority |
| A name outside the namespace | "Not found", same as a name that does not exist | "Not allowed": says the thing exists, and for whom it does not |
| What moved to names | What a service uses of other services | Everything: an interrupt line is not a service; nothing else should find it |
| Where the logic is | A crate generic over the handle type, host-tested | In the program: the policy testable only by booting |
| Registry state | Nothing init cannot repeat | A registry that remembers, and loses it when it crashes |
| Who registers | init only, on an admin channel | Services registering themselves: needs a rule for who may claim a name |
| A handle the table does not keep | Returned to the caller, by type | Dropped: a channel that never closes |
| Is the registry a separate process | Yes | Inside init: init stays the one process that only supervises |

### See it work

On TheTaaJ (`make run64`), typed at the shell; the expected lines are from the boot test's `EXPECT_NAMES` in the Makefile:

| Type | You should see |
|---|---|
| `services` | the names that exist for the shell, starting `keys display init system files files.look tmp tmp.look ...` |
| `services files` | `files: there for the shell` |
| `services disk` | `disk: no such service - for the shell`, and in the terminal log `[registry] shell asked for "disk": it is not in its namespace` |
| `services nosuch` | `nosuch: no such service - for the shell` |
| `registry crash` | in the log `[registry] asked to crash (a test)`, then `[init] registry ended with code 1 - restarting it` |
| `services files.look` | `files.look: there for the shell`: the new registry was told everything again |

Host: `cd registry && cargo test` (23 tests pass at the time of writing, in a few seconds).

### Read more

- [034 The Service Registry](../docs/journal/034-the-service-registry.md)

---

## 15. Namespaces per program: the shell decides what "files" means

### The idea

Entry 34 moved the wiring *between services* to names. Programs the shell starts still needed theirs. The general idea is **attenuation by naming**: give a program a name, not a thing, and decide separately what the name means. A program asks for "files"; whoever started it decided whether "files" is the channel that can change files or the one that can only read them. The program is the same program either way.

The one rule that keeps this safe: **you cannot give what you cannot find**. A new namespace can only be made from the asker's own, by leaving names out or renaming them. Authority can be passed on and cut down, never created.

### An analogy

A parent gives a child a phone with one contact saved as "Home". For one child, "Home" dials the house. For another, staying with grandparents, "Home" dials the grandparents. The child presses "Home" the same way in both cases. And the parent can only save numbers they have themselves.

Where it stops: a child can still dial a number by hand. A TheTaaJ program cannot: outside its namespace there is nothing to dial.

### How TheTaaJ does it

A client may send the registry a `NARROW` request: "make me a namespace; in it there shall be a name `new`, and it shall mean what `old` means in mine". The registry makes a channel, keeps the receiving end (and from then on answers it like any client's), and returns the sending end. The asker passes it to the program it starts.

`registry/src/table.rs:127-150`
```rust
    /// Adds a namespace made from the one at `index`: each of `names`
    /// is a name it is to have, and the name in the namespace at
    /// `index` that it is to mean. `Err(channel)` if one of those is
    /// not there - a client cannot give away what it cannot find - or
    /// a name is not valid, there are too many, or the table is full.
    ///
    /// What is recorded is the *service* each name means, looked up
    /// now: the new namespace does not depend on the old one staying.
    pub fn narrow(&mut self, index: usize, label: &str, names: &[(&str, &str)], channel: H) -> Result<(), H> {
        let Some(from) = self.namespaces.get(index) else { return Err(channel) };
        if !valid_name(label) || names.len() > NAMES_MAX || self.namespaces.len() == NAMESPACES_MAX {
            return Err(channel);
        }
        let mut meant = Vec::new();
        for &(new, old) in names {
            let found = from.names.iter().find(|(name, _)| name == old);
            match found {
                Some((_, service)) if valid_name(new) => meant.push((String::from(new), service.clone())),
                _ => return Err(channel),
            }
        }
        self.namespaces.push(Namespace { label: String::from(label), names: meant, channel, narrowed: true });
        Ok(())
    }
```

That `find` in the asker's own names is the whole security argument. The host test:

`registry/src/table.rs:303-303`
```rust
        assert_eq!(table.narrow(0, "sneak", &[("disk", "disk")], 300), Err(300));
```

(the disk is registered, but not in the shell's namespace).

```
   shell's namespace                        ls's namespace
   -----------------                        --------------
   files       --> the read-write channel
   files.look  --> the read-only channel  <-- files
   tmp.look    --> /tmp, read-only        <-- tmp
   dev, proc   --> /dev, /proc            <-- dev, proc
   display, keys, init, ...                  (nothing else)
```

The narrowed namespace records the *service* a name meant at that moment, not "look it up in the shell's namespace". So a program keeps what it was given even if the shell is restarted.

**Where the shell gets the names: manifests.** Entry 35 left the decision as lists of program names in the shell. Entry 298 replaced the lists with one file per program, `user/manifests/NAME.manifest`, built into the shell. `ls`'s:

`user/manifests/ls.manifest:1-7`
```
# ls: its whole job is files, and it only reads them: the channel that
# cannot change anything.
uses files from files.look
uses tmp from tmp.look
uses mnt from mnt.look
uses dev
uses proc
```

The shell turns a manifest into (program's name, shell's name) pairs:

`user/src/bin/shell.rs:155-165`
```rust
// What each program on the disk is given when run by name (K105): its
// manifest, `user/manifests/NAME.manifest`, built in - MANIFESTS, each
// program's name and its text (user/manifests/list.rs). Without one, none.
include!("../../manifests/list.rs");

/// The names `name`'s manifest gives it: each as (its name for it, the
/// registry's). None if it has none, or one the shell cannot read.
fn manifest(name: &str) -> Vec<(&'static str, &'static str)> {
    let Some(&(_, text)) = MANIFESTS.iter().find(|&&(program, _)| program == name) else { return Vec::new() };
    servicefile::manifest(text).unwrap_or_default()
}
```

`include!` pastes in `user/manifests/list.rs`, a list of `include_str!`s of the manifest files, one per program, written by hand. A host test (`servicefile/tests/user_files.rs`, run by `make user-files-check` before every build of user/) checks that it names every manifest in the directory, in order, and that the shell can read each one. Until buildrs-1 a build script (`user/build.rs`) wrote the list at compile time; it went because cargo hashes the name of the machine that builds into a build script's crate, and from there into every program's, so TheTaaJ could not build the same bytes as the host. And when it starts a program:

`user/src/bin/shell.rs:1942-1982`
```rust
        // The program's services: the names that will exist for it,
        // and what each means here. Every program that uses files asks
        // for "files"; what it gets by that name is decided by its
        // manifest (K105) - the channel that can change them, or the one
        // that can only read. (A manifest is for a program from a file:
        // "ls" built into the kernel image would be another program of
        // the same name.)
        let from_manifest = if image.is_some() { manifest(name) } else { Vec::new() };
        // ...
        let names: &[(&str, &str)] = match grant {
            Grant::Terminal => &[("windows", "windows")],
            Grant::Shell => &shell_names,
            // With the files, /tmp (J64): to change if the files may be
            // changed, to read if not; and /dev (J65) and /proc (J66),
            // which are the same for both - writing to /dev/null changes
            // nothing, and nothing in /proc can be written.
            Grant::Files => &[("files", "files"), ("tmp", "tmp"), ("dev", "dev"), ("proc", "proc")],
            Grant::Programs => &[("files", "files"), ("tmp", "tmp"), ("dev", "dev"), ("proc", "proc"), ("init", "init")],
            Grant::ReadOnly => &[("files", "files.look"), ("tmp", "tmp.look"), ("dev", "dev"), ("proc", "proc")],
            // A program run by name, from the disk: what its manifest says.
            Grant::Usual => &from_manifest,
        };
        // The registry makes a channel on which only those names exist,
        // and the program gets it. With no names there is nothing to
        // ask for, and no channel.
        let services = match names {
            [] => None,
            names => match self.services.narrow(&label(name), names) {
                Ok(channel) => Some(channel),
                Err(error) => {
                    close_all([image, stdout, stdin].into_iter().flatten());
                    tell!(self, "run: {name}: it cannot be given its services: {}\n", error.describe());
                    return None;
                }
            },
        };
```

`with files COMMAND`, `with readonly COMMAND` and `with programs COMMAND` are the user's own override, per run.

On the program side, every program that works with files does the same thing:

`user/src/lib.rs:1642-1644`
```rust
pub fn file_service() -> Option<files::Files> {
    let services = services()?;
    let channel = services.lookup("files").ok()?;
```

A namespace lasts as long as its channel: when the program exits, its handles close, the registry's next receive on that channel says "every sender is gone", and the registry forgets it. Nobody has to delete anything.

### Why this way

From entry 35's table, with entry 298's manifests:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How a program gets services | One channel to the registry, with its own namespace | A startup flag per service: the ABI grows with every service (entry 35) |
| Who makes the namespace | The registry, on the starter's request | The starter filtering lookups itself: every shell would be a registry (entry 35) |
| What may go in it | Only names the asker can find | Anything registered: authority from nowhere (entry 35) |
| Renaming | Allowed: `files = files.look` | Subsets only: the program would have to know, and choose, its own restriction (entry 35) |
| What a narrowed name stores | The service it means | A reference to the parent's name: breaks when the parent goes (entry 35) |
| End of a namespace | The last holder of its channel going | An explicit "forget it": a crashed program never sends it (entry 35) |
| Where manifests live | Files beside the programs' sources, built into the shell | Beside each program on the disk: a program could then write its own manifest (entry 298) |

### See it work

On TheTaaJ (`make run64`). The lines are from the boot test's `EXPECT_GIVE` and `EXPECT_GIVEN`:

| Type | You should see |
|---|---|
| `ls` | the listing; in the terminal log `[registry] shell gave ls: files=files.look tmp=tmp.look mnt=mnt.look dev proc` |
| `write notes hello` | in the log `[registry] shell gave write: files tmp mnt dev proc` |
| `given a b` | `given: the screen, no files`: with nothing to give, no channel at all |
| `with files given` | `given: it may ask for: files tmp dev proc`, then `given: the screen, and the files (N of them), to read and to change` |
| `with readonly given` | `... to read only`; in the log `shell gave given: files=files.look tmp=tmp.look dev proc` |
| `with readonly write saved lost` | `write: saved: the files are read-only here`: the same program, the same name, a different meaning |

Host: `cd servicefile && cargo test` checks every manifest the shell is built with (`the_manifests_the_shell_is_built_with_are_right`): each gives something, and only names the shell itself has.

### Read more

- [035 Namespaces for Programs](../docs/journal/035-namespaces-for-programs.md)
- [298 Switching off asked apart, and a manifest per program](../docs/journal/298-services-3.md)

---

## 16. A directory seen where a program chooses

### The idea

Unix has one tree of files, and `mount` attaches file systems to it. The mount table belongs to the kernel (since Linux's mount namespaces, one per group of processes). Plan 9, in 1992, made the namespace **per process** and inherited by children: each program sees its own arrangement of directories. This is the basis of sandboxes and containers.

A microkernel has no file systems to mount. But if a directory is a channel (a handle the program holds), a mount is nothing more than "a handle and a path", which a program can keep in its own memory. Looking up a path is then a routing problem: find the longest mount path the name starts with, and send the rest of the name to that directory's channel. This is the same longest-prefix match an IP router uses.

### An analogy

A personal address book that says "anything for 'Work/...' goes to the office building, anything for 'Work/Lab/...' goes to the lab". When you send a letter, you look for the most specific entry that matches.

Where it stops: an address book is a convenience; nobody else reads it. That is actually true here too: no other program can see or change a program's namespace.

### How TheTaaJ does it

The table is in the client library both C and Rust programs use, `taaj::files::Files`:

`user/src/files.rs:263-278`
```rust
    /// Where a request about `name` goes: the channel, and the name to
    /// send on it - the whole path on the root's, the rest of it on a
    /// mounted directory's. The deepest mount the path is under wins;
    /// and the third answer is whether `name` is a mount itself.
    fn route(&self, name: &str) -> (Handle, String, bool) {
        let whole = self.path(name);
        let deepest = self
            .mounts
            .iter()
            .filter_map(|mount| under(&mount.at, &whole).map(|rest| (mount, rest)))
            .max_by_key(|(mount, _)| mount.at.len());
        match deepest {
            Some((mount, rest)) => (mount.directory.channel(), String::from(rest), rest.is_empty()),
            None => (self.requests, whole, false),
        }
    }
```

`..` is resolved by name in the namespace first, so a program can go up past a mount and down somewhere else. The service never sees `..`: a name on a directory's channel cannot contain it, so a mount cannot be escaped through the service.

C programs call `taaj_mount(at, directory, flags)` and `taaj_unmount(at)` (header `taaj.h`); `TAAJ_MOUNT_READ_ONLY` makes a mount read-only. A child started with `posix_spawn` gets a copy of its parent's mounts. The same mechanism gives every program `/tmp`, `/dev`, `/proc` and `/mnt`: `taaj::file_service()` looks up "tmp", "dev", "proc" and "mnt" in the program's registry namespace and mounts each one it was given.

A `Files` is never changed in place: mounting or changing directory returns a new one, sharing directories through `Arc`. libc swaps a pointer to the current one. A thread in the middle of a request finishes it with the namespace it started with.

### Why this way

From entry 118:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the namespace lives | In the client, not in a server | A "mount service" every name goes through: one more hop per request, and one more program everything depends on |
| The call | `taaj_mount(at, directory, flags)` | Linux's `mount(source, target, type, flags, data)`: it names a device and a file-system type for the kernel to start; here the directory is already served |
| What a mount follows | The directory, opened once at mount time | Its name: a renamed directory would vanish from the mount (this is a bind mount on Linux) |
| `at` | Need not exist | Unix's rule: a sandbox mounting at `/data` would have to make `/data` first in a tree it cannot write |

### See it work

On TheTaaJ, `with programs namespace` (with the `namespace` C program on the disk) prints `namespace: N checks, all passed`. `make handles64-test` runs it (and `aarch64-handles-test` on AArch64). Host: `cd kernel/abi && cargo test` includes `a_mount_goes_with_the_descriptors`.

### Read more

- [118 A namespace per process](../docs/journal/118-namespaces.md)

---

## 17. The IPC benchmark: what a message costs, and where the time goes

### The idea

A microkernel moves work out of the kernel into services, and so turns many function calls into messages. Whether that is affordable depends on what a message costs. "Measure first" is the only reliable rule: a faster IPC that nobody measured is a guess.

A good IPC benchmark separates the parts of the cost:

- **Round trip:** a small request and its reply. This is latency: system calls, context switches, wake-ups.
- **Between two processes vs two threads of one process:** the difference is the cost of changing address space.
- **Bulk through messages vs shared memory:** throughput, and the cost of copying.
- **One CPU vs two:** whether waking a thread on another CPU dominates.

Report a median and a high percentile (99%), not an average: a few slow outliers should be visible, not hidden.

### An analogy

Timing a relay race leg by leg instead of only the whole race. Only then do you know whether to train the runners or fix the baton handover.

Where it stops: athletes are timed on a quiet track. These measurements run on a shared host, under KVM or emulation; the same run can differ by tens of percent.

### How TheTaaJ does it

Entry 110 reviewed the IPC and wrote down what it cost: a request and its reply were four system calls and two context switches; each message was copied in from the sender into a kernel `Vec` and out to the receiver; messages were at most 1 KiB. It turned that into work items: the benchmark first (K60), then the one-step call (K61), one copy (K62), bigger messages (K63), waiting for room (K64), priority across a call (K65) and the cycle leak (K66). This chapter has covered each.

`ipcbench` (`user/src/bin/ipcbench.rs`) is a program on the disk. It measures:

- round trips of 16 bytes with another program (`ipcbench serve`, a copy of itself started through init) and with another thread: 5000 each, timed one by one, median and 99th percentile;
- 8 MiB in 1 KiB messages, one way;
- 16 rounds of 1 MiB through a shared memory object;
- the thread pool (section 10).

`make ipcbench64-test` boots four machines at once (a PC and AArch64, each on 1 and 2 CPUs), runs `with programs ipcbench all` on each, and writes a table. It checks that every measurement ran and nothing failed, never how fast: "a busy host or an emulated CPU is slower, and that is not a failure".

The first numbers (entry 186, TheJat-WSL, KVM):

| Machine | CPUs | Round trip, two programs (median, 99%) | Round trip, two threads | Messages, 1 KiB | Shared memory |
|---|---|---|---|---|---|
| PC (KVM) | 1 | 2756 ns, 2936 ns | 2382 ns, 2574 ns | 1057 MB/s | 14768 MB/s |
| PC (KVM) | 2 | 21439 ns, 35045 ns | 20995 ns, 30560 ns | 591 MB/s | 12422 MB/s |
| AArch64 (emulated) | 1 | 53744 ns, 135920 ns | 17984 ns, 35648 ns | 115 MB/s | 950 MB/s |
| AArch64 (emulated) | 2 | 57408 ns, 139552 ns | 39120 ns, 96736 ns | 173 MB/s | 1139 MB/s |

What they said:

- On one CPU, a round trip between programs was 2.8 us, between threads 2.4 us: changing address space cost about 0.4 us. L4-family kernels do a round trip in well under a microsecond.
- On two CPUs it was eight times slower, programs and threads alike. The server waits on the other CPU, so each message must wake a thread there; that wake-up, not the address space, dominated.
- Shared memory moved 12 to 15 GB/s against 0.6 to 1 GB/s through messages.
- Emulated AArch64 was 10 to 20 times slower everywhere.

What happened next, measured with the same test:

| Change | Entry | Effect on the measured round trip |
|---|---|---|
| `channel_call`, waiting for room, cycle check | 269 | No change: "a call is as fast as a send and a receive" |
| One copy per message | 302 | 6.4 to 5.0 us on the first PC configuration (22%); 12-16% on AArch64 |
| Request and answer woken on the caller's CPU | 314 | `channel_call` on 2 CPUs: 38 us to 7-9 us, about what it is on 1 CPU |

The numbers move from run to run and from machine to machine; entry 186 calls them "a baseline, not a constant". Entries 269 and 302 ran each branch three times, or alone on the machine, to tell a change from noise.

#### One round trip taken apart (K251)

K251 asks for IPC "as fast as seL4" and starts by measuring each part of one round trip. The kernel writes a trace event at each step of a message's way. These are events of kind `ipc` (*looked up*, *copied*, *queued*, *woken*, *waiting*) and of kind `return` at every system call's end, added to K139's tracer. `abi::trace::round_trip` takes a `channel_call` apart from those events into 16 steps, each timed from the one it depends on. `trace -c` prints each step's median. `make ipcparts64-test` runs `trace -c` while `ipcbench calls` makes paced calls, on a PC and on AArch64, on 1 and 2 CPUs.

On the PC (KVM, 1 CPU) a round trip was about 5.0 us:

- The two switches between threads took about 1.45 us. That is 29%, the biggest part.
- Getting the message after each switch, which includes the change of address space, took 0.86 us.
- Each system call costs 350 ns, and a round trip makes three.
- The lookup, the copies and the wake-ups took 200-300 ns each.

seL4's figure is about 0.1-0.3 us. The difference is in the scheduler's path and the number of system calls, not in the handle table: looking a call's handle up once instead of three times saved about 1%. So the next steps are a direct switch to the waiting thread (the scheduler's) and a reply-and-receive call.

The fast path must give the same answers as the general one. `ipcbench calls` sends the same requests by `channel_call` and by a send and a receive, and the test requires:

```
ipcbench: a call and a send with a receive gave the same answers, 0 to 16 bytes, and the same refusals
```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Order of work | The benchmark before any change, and every change says what it moved | Speeding up first: "A faster IPC that nobody measured is a guess" (entry 110) |
| The design | Stays: the items change what a message costs, not what a program may do | Changing the capability model for speed (entry 110: "The design stays") |
| What the test checks | That every measurement ran, never how fast | Thresholds: a busy host or an emulated CPU is slower, and that is not a failure (entry 186) |

### See it work

On the host, `make ipcbench64-test` (about 24 seconds in entry 186; it needs the PC and AArch64 builds). Its table is in `build/ipcbench64.log.summary`. On TheTaaJ, put the program on the disk (`tfstool put DISK ipcbench user/target/x86_64-unknown-none/release/ipcbench`, as entry 186 says), then type `with programs ipcbench all`. The lines the test requires include:

```
ipcbench: round trip, two programs, 16 bytes: median N ns, 99% N ns (5000 times)
ipcbench: round trip, two programs, one channel: send and receive median N ns, 99% N ns; channel_call median N ns, 99% N ns
ipcbench: round trip, two threads, 16 bytes: median N ns, 99% N ns (5000 times)
ipcbench: messages, 1024 bytes: N MB/s (8 MiB)
ipcbench: shared memory, 1 MiB at a time: N MB/s (16 MiB), every byte checked
```

and `done in N ms`. (The "(5000 times)" and the `channel_call` line are printed by `user/src/bin/ipcbench.rs`; the test's patterns do not require them.)

### Read more

- [110 The IPC items](../docs/journal/110-ipc-items.md)
- [186 The IPC benchmark](../docs/journal/186-ipc-benchmark.md)
- [269 Channels: a call in one step, a wait for room, and no cycles](../docs/journal/269-ipc-1.md)
- [302 The kernel's log behind a right, and one copy per message](../docs/journal/302-ipc-4.md)
- [314 A call on the caller's CPU both ways](../docs/journal/314-sched-5.md)

---

## 18. The interface description language

### The idea

A protocol between two programs is an agreement on bytes: the first byte says what the message is, the next eight are a number, and so on. If each side writes its own code to lay out and read those bytes, the two copies can drift apart, and nothing notices until a client gets garbage at run time.

An **interface description language (IDL)** states each message once, in a small language, and a tool generates the code for every side from that description. Examples are CORBA's IDL, Google's Protocol Buffers, Cap'n Proto, and Fuchsia's FIDL.

### An analogy

A printed form. Instead of each office drawing its own form for a change of address, one master form is printed and every office uses copies of it. When the master changes, every copy changes with it.

Where it stops: offices can phone each other to ask what a box means. Programs cannot; if they disagree on a byte, they just misread it. That is why section 19's check exists.

### How TheTaaJ does it

Before entry 303, every protocol in TheTaaJ was laid out by hand on both sides, in Rust in the service, again in the client, and in C again in libc. Now each protocol is a file in `idl/`. The audit log's whole description:

`idl/audit.idl:1-20`
```
# The audit log (K113): what init and the registry do with their power, kept by auditd. Records come on "audit.in", which only they hold; reading takes "audit".
protocol audit 1

# Init's watchdog asks: answered Answer with OK.
request Ping 1
    handle answer

# A record: one line of what was done. Never answered.
request Record 2
    text: text

# The records kept from number `from` on; answered Answer with OK and a line each: NUMBER TICKS TEXT.
request Read 3
    from: u64
    handle answer

# What a request is answered: 0 OK, 2 REFUSED; and text.
reply Answer
    status: u8
    text: text
```

- A protocol has a name and a version.
- A request has a first byte (1 to 255) that says what it is; a reply has no byte of its own.
- Fields come one after another, little-endian: `u8`, `u16`, `u32`, `u64`, `i64`; `text8` and `bytes8` (a length in a byte, then the bytes); `text` and `bytes` (the rest of the message, last field only); `words` (the rest too, texts each ending in a zero byte).
- Handles are named, in order, beside the bytes.
- A comment just before a line describes it.

`tools/idl` reads these and writes each out three ways: Rust in the `protocols` crate (`no_std`), a C header in `protocols/include/taaj/`, and a page in `docs/protocols/`. The generated Rust for `Read`:

`protocols/src/audit.rs:102-131`
```rust
/// The records kept from number `from` on; answered Answer with OK and a line each: NUMBER TICKS TEXT.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Read {
    pub from: u64,
}

impl Read {
    pub const OP: u8 = 3;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u64(out, &mut at, self.from)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let from = get_u64(message, &mut at)?;
        (at == message.len()).then_some(Read { from })
    }
}
```

The decoder refuses a message with a byte too many (`at == message.len()`): a wrong message is `None`, never a half-read value. `#[derive(...)]` asks the compiler to write standard trait implementations (printing with `{:?}`, copying, comparing).

`auditd` reads its requests through this code:

`user/src/bin/auditd.rs:50-52`
```rust
        // The protocol, written out from idl/audit.idl (K151).
        match (index, audit::Request::decode(message)) {
            (0, Some(audit::Request::Record(audit::Record { text }))) => {
```

The generated code is committed to the repository, not produced at build time, so it can be read like any other source and no crate needs the tool to build.

### Why this way

From entry 303:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The language | Our own, small: what TheTaaJ's protocols use | FIDL or Cap'n Proto: their tools, their wire formats, and much TheTaaJ does not need |
| Fields | Fixed numbers, a length-prefixed or trailing text or bytes | Structures, arrays, unions: no protocol used them yet |
| Written-out code | Committed, and checked to be what `idl/` says | Written at every build: the code would be in nobody's tree to read, and every crate would need the tool to build |

### See it work

On the host:

```
make idl          # writes protocols/ and docs/protocols/ from idl/
cd tools/idl && cargo test
cd protocols && cargo test
```

On TheTaaJ, `audit` and `setting get time.zone` work as before (entry 303): the two services speak the generated code, byte for byte the same as the hand-written code they replaced.

### Read more

- [303 An interface description language, versions, an ABI check, and pages](../docs/journal/303-ipc-5.md)

---

## 19. Protocol versions and the ABI check

### The idea

Protocols change. A new field is added; a number grows from 32 to 64 bits. Old clients and new services must still understand each other, or at least know that they do not. Two tools for this:

- **Version numbers.** Each side can say which version it speaks, and a service can answer an old client the old way.
- **An ABI check.** ABI means **application binary interface**: the exact layout of bytes (and system call numbers and arguments) that compiled programs depend on. Once a layout is released, changing it under the same version breaks every program built against it. A check that compares current layouts with released ones turns "a client finds it at run time" into "the build refuses".

### An analogy

Editions of a textbook. If page numbers change, the edition number must change, or students quoting "page 52" will talk past each other. A publisher's check: compare every page of the new printing with the last edition; any changed page with the same edition number is an error.

Where it stops: a textbook's old edition is still on the shelf. A TheTaaJ service that does not serve an old version can only refuse it.

### How TheTaaJ does it

**Request 0.** Every protocol has a request `Version` with byte 0: the client's version, answered with the service's (a byte, 0, then a u16). The lock file shows it for audit: `audit 1 Version 0 version:u16 &answer`.

**The system calls' version.** `abi::SYSCALLS_VERSION` is 1. Every program states it as it starts, in start code that Rust and C programs share:

`user/src/lib.rs:1749-1767`
```rust
#[doc(hidden)]
pub fn set_startup(count: u64, argument: u64) {
    STARTUP_HANDLES.store(count, Ordering::Relaxed);
    STARTUP_ARGUMENT.store(argument, Ordering::Relaxed);
    // The version of the system calls this program was built against
    // (K153), stated first. A kernel too old for it refuses: then nothing
    // the program does would mean what it meant.
    if abi::decode(syscall(call::ABI_VERSION, abi::SYSCALLS_VERSION, 0, 0)).is_err() {
        let _ = debug_write(b"this program was built for newer system calls than this kernel has\n");
        exit(-60);
    }
}
```

and the kernel notes it per process:

`kernel/kernel64/src/syscall.rs:194-202`
```rust
fn abi_version(version: u64) -> Result<u64, Error> {
    if version == 0 || version > abi::SYSCALLS_VERSION {
        return Err(Error::InvalidArgument);
    }
    if let Some(process) = process::current() {
        process.set_abi_version(version);
    }
    Ok(abi::SYSCALLS_VERSION)
}
```

**The lock.** `idl/abi.lock` keeps every released layout, one line per message:

```
audit 1 Version 0 version:u16 &answer
audit 1 Ping 1 &answer
audit 1 Record 2 text:text
audit 1 Read 3 from:u64 &answer
audit 1 Answer reply status:u8 text:text
```

(these are the file's first five lines). `make idl` adds the layouts of each new version. `make idl-check` fails if the generated code is not what `idl/` says, if a layout in the lock changed while its protocol's version stayed, or if a C header does not compile. The comparison:

`tools/idl/src/lib.rs:528-547`
```rust
/// What `lock` (the released layouts) says against `protocol`: each
/// message whose layout changed while the version stayed. Empty if none.
pub fn breaks(protocol: &Protocol, lock: &str) -> Vec<String> {
    let mut broken = Vec::new();
    let released: Vec<&str> = lock.lines().filter(|l| l.split(' ').next() == Some(protocol.name.as_str())).collect();
    for line in signatures(protocol) {
        let mut words = line.splitn(4, ' ');
        let (name, version, message) = (words.next().unwrap_or(""), words.next().unwrap_or(""), words.next().unwrap_or(""));
        let before = released.iter().find(|l| {
            let mut w = l.splitn(4, ' ');
            w.next() == Some(name) && w.next() == Some(version) && w.next() == Some(message)
        });
        if let Some(before) = before {
            if **before != line {
                broken.push(format!("{name} {message}: was `{before}`, now `{line}`, and the version is still {version}"));
            }
        }
    }
    broken
}
```

It works. Entry 304 reports that main's entry 287 grew the block protocol's INFO answer by one byte after it had been described. The lock refused the old layout changed under version 1, and the block protocol became version 2.

### Why this way

From entry 303:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the version is said | Request 0 of every protocol, asked when a client wants to know | In every message: a byte more in each, for a question asked once |
| The system calls' version | Stated by each program as it starts | An ELF note read by the loader: every program's link would change |
| The ABI lock | The released layouts, a line each | A hash per protocol: when it fails, it cannot say what changed |

### See it work

On the host: `make idl-check`. It ends with `idl-check: every protocol is what idl/ says, no released layout changed under its version, and the C headers compile`. Entry 303 describes the failing case, by changing a field's type in `idl/audit.idl`:

```
idl: audit Read: was `audit 1 Read 3 from:u64 &answer`, now `audit 1 Read 3 from:u32 &answer`, and the version is still 1: a new version is needed (K154)
```

`make idl-check` is part of `make test64`.

### Read more

- [303 An interface description language, versions, an ABI check, and pages](../docs/journal/303-ipc-5.md)
- [304 Every protocol described](../docs/journal/304-ipc-6.md)

---

## 20. Every protocol described

### The idea

A description language is only worth it if every protocol is in it. Describing an existing protocol from its code is also an audit: you must read every place that writes or reads it, and you find where they disagree.

### An analogy

Writing the dictionary of a language that people already speak. You do not invent words; you record what is said, and check each entry against real speech.

Where it stops: a dictionary may record two pronunciations. A protocol description must be exact to the byte, and a test checks it against the real code.

### How TheTaaJ does it

Entry 304 described the remaining protocols. Today `idl/` has fifteen: `audit`, `block`, `display`, `files`, `init`, `init_power`, `init_services`, `keyring`, `net`, `nic`, `power`, `registry`, `settings`, `swap`, `window` (entry 304 says fourteen; `keyring` and `swap` were added after it). Each has a page in `docs/protocols/`. For example [docs/protocols/registry.md](../docs/protocols/registry.md) describes the registry's Register, Namespace, Lookup, List, Crash and Narrow; [docs/protocols/files.md](../docs/protocols/files.md) the file services' requests; [docs/protocols/audit.md](../docs/protocols/audit.md) begins:

```
# The `audit` protocol

*Version 1. Written by `tools/idl` from `idl/audit.idl`.*
```

and lists each message as a byte table.

**Held to the hand-written code.** Most services still run their hand-written code; only audit and settings run on the generated types. A test per protocol holds the generated code to the bytes the real code uses: abi's helpers, the window protocol's every request and event, the file protocol's 23 requests, the registry's messages. So a hand-written layout that changes, with a description that does not, fails a test; a description that changes without a new version fails `make idl-check`.

**What the language could not say,** and how it is said instead (entry 304): the window protocol's three sets of messages share first bytes; init's Run and the power asks have no first byte of their own; big-endian fields, a six-byte address, repeated records, and handles whose number depends on the contents. Each is written as the nearest exact type, or `bytes`, with the real layout in the comment.

### Why this way

From entry 304:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| "Moved onto it" | Described, locked, and held to the hand-written code by tests | Every service rewritten onto the generated types now: no change in any byte, a change to every service and to MaK's files |
| The registry | Described too | Left out, as the item's list did: every program speaks it |
| init's three channels | Three protocols | One: their first bytes overlap |

### See it work

On the host: `make idl-check`, and `cd protocols && cargo test` (the generated round-trip tests: every message encoded and decoded back the same, a request found by its first byte, a byte too many refused). Read the pages in `docs/protocols/`.

### Read more

- [304 Every protocol described](../docs/journal/304-ipc-6.md)
- The pages themselves: [audit](../docs/protocols/audit.md), [block](../docs/protocols/block.md), [display](../docs/protocols/display.md), [files](../docs/protocols/files.md), [init](../docs/protocols/init.md), [init_power](../docs/protocols/init_power.md), [init_services](../docs/protocols/init_services.md), [keyring](../docs/protocols/keyring.md), [net](../docs/protocols/net.md), [nic](../docs/protocols/nic.md), [power](../docs/protocols/power.md), [registry](../docs/protocols/registry.md), [settings](../docs/protocols/settings.md), [swap](../docs/protocols/swap.md), [window](../docs/protocols/window.md)

---

## Summary

- In TheTaaJ, holding a handle is the permission. There is no global name space and no access list; a program's power is the list of handles it was given.
- A handle is a slot number plus a generation, in a per-process table of at most 1024 entries. Stale handles fail with `InvalidHandle`; rights can only shrink when a handle is copied.
- A channel has two ends, each with an inbox of at most 32 messages of at most 16 KiB and 8 handles. Sends never wait; a full inbox gives `QueueFull`. When an end's last handle closes, the other side gets `PeerClosed`.
- Handles travel inside messages, moved (not copied), all or nothing, with the TRANSFER right. Nested channels are destroyed from a work list, not by recursion.
- Every request carries its own reply channel, which makes both crashes and timeouts safe. Clients wait at most `ANSWER_WAIT`, 10 seconds.
- `channel_call` does a request and its reply in one system call; `OBJECT_WAIT_FOR` waits for room to send; a search under one lock refuses any send that would close a cycle of channels.
- A port is one wait for up to 4096 channels, with one-shot keys, so a pool of threads can serve many clients without serving one client twice at once.
- A message with no handles sent to a receiver already waiting is copied once, straight between the two processes.
- For bulk data, memory objects are mapped by both sides: 12 to 15 GB/s against under 1 GB/s through messages (entry 186).
- The registry finds services by name, but each client's channel has its own namespace, and a name outside it is "not found". Programs get a narrowed namespace from the shell, built from their manifest; you cannot give what you cannot find.
- Each program can mount directories in its own namespace; routing is a longest-prefix match in the client library.
- `ipcbench` measured the cost before and after each change: one copy saved 22% on one configuration; waking the server and the client on the caller's CPU brought a two-CPU call down from 38 us to 7-9 us.
- Every protocol is described in `idl/`, generated into Rust, C and a page, versioned (request 0), and locked: `make idl-check` refuses a released layout changed under the same version.

## Glossary

- **ABI (application binary interface):** the exact byte layouts and call conventions that compiled programs depend on.
- **Access-control list (ACL):** a list attached to an object saying which identities may do what with it.
- **Ambient authority:** power a program has just by running as some user, whether or not it was handed anything.
- **Attenuation:** handing on a weaker version of a capability (fewer rights, or a narrower namespace).
- **Backpressure:** a full queue refusing more work, so a fast sender is slowed instead of exhausting memory.
- **Capability:** an unforgeable token that both names an object and grants rights to it.
- **Channel:** TheTaaJ's two-ended message pipe; each end has a bounded inbox.
- **`channel_call`:** one system call that sends a request and waits for the reply on the same end.
- **Confused deputy:** a program tricked into using its own authority on someone else's behalf.
- **Cycle (of channels):** channels that keep each other alive through ends waiting in each other's inboxes; refused at send time.
- **Generation:** a counter in each handle-table slot, part of the handle value, raised when the slot is freed.
- **Handle:** a process's reference to a kernel object: a slot number and a generation in its own table.
- **Handle table:** the kernel's per-process table of objects and their rights (`CapTable`).
- **IDL (interface description language):** a small language that describes messages once, from which code is generated.
- **Least privilege:** giving each program only the handles and rights it needs.
- **Manifest:** `user/manifests/NAME.manifest`: the names a program on the disk is given, built into the shell.
- **Memory object:** physical pages behind a handle, which several processes can map.
- **Namespace (registry):** the set of names that exist on one client's channel to the registry.
- **Namespace (files):** a program's own table of mounted directories, routed by longest prefix.
- **Narrowing:** asking the registry for a new namespace made from one's own, with fewer or renamed names.
- **One-shot:** a port key that is handed out once and must be bound again to be reported again.
- **`PeerClosed`:** the error a channel end gets once its other end has closed and its inbox is drained.
- **Port:** a kernel object that collects ready keys from many channels for one wait.
- **Pool:** threads that all wait on one port and serve whichever client is ready (`taaj::pool`).
- **`QueueFull`:** the error for a send to an inbox that already holds 32 messages.
- **Registry:** the service that maps names to service handles, per client namespace.
- **Right:** one permission a handle carries: SEND, RECEIVE, DUPLICATE, TRANSFER, READ, WRITE, KILL, DEBUG.
- **Startup handles:** the handles a process starts with, numbered 1, 2, 3..., chosen by its parent.
- **`TimedOut`:** the error for a wait whose deadline passed; for a request it means "unknown", not "not done".
- **Wait queue:** a list of threads sleeping until an event; each channel end has one for readers and one for writers.
