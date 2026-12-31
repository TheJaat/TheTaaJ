# 08. Services and supervision

In TheTaaJ, drivers, the file system, the network stack and the screen are ordinary programs called **services**. Programs crash and hang; what matters is what happens next. This chapter is about the machinery that keeps the system running when a service fails: init, the supervisor that restarts services that end; the watchdog, which replaces services that stop answering; keeper, the small first process that restarts init itself; and the state that has to live outside a service so that replacing it is invisible to its clients. It also covers how services are described (one file each), how they are listed, stopped and started (`service`), how the machine is switched off in order, what each program is given (manifests), and three small pieces of authority kept behind their own channels or rights: switching off, the audit log, and the kernel's log. Read [07-ipc-and-capabilities](07-ipc-and-capabilities.md) first: everything here is built from channels, handles, rights and the registry. [06-processes-and-system-calls](06-processes-and-system-calls.md) explains processes and how they end. The kernel's own last words and crash records are in [18-observability-and-debugging](18-observability-and-debugging.md); this chapter only gives the overview.

---

## 1. init: a supervisor that restarts crashed services

### The idea

A **microkernel** keeps as little as possible in the kernel: address spaces, threads, IPC. Drivers and services run as user programs. The reason is reliability. A driver is code that deals with hardware quirks, written against vague specifications. In Linux or Windows it runs in the kernel, where one bad pointer is a kernel panic. In user mode, the same bug kills one process.

That only helps if something notices the dead process and starts a new one. That something is a **supervisor**. The idea is old and general: Erlang/OTP builds programs as **supervision trees**, where each supervisor watches its children and restarts them by a policy; systemd, launchd and runit do the same for Unix services.

Three questions every supervisor answers:

1. **How does it notice a death?** It waits on the child process; the kernel tells it when the process ends.
2. **How do clients survive the restart?** If clients talk to the service through a connection that dies with it, they all see errors. Something must hold the connection open while the service is replaced.
3. **When does it give up?** A service that crashes the moment it starts would be restarted in a tight loop, burning the CPU and hiding the bug. A **restart intensity** limit ("at most N restarts in T seconds") stops that.

A second principle: **mechanism in the kernel, policy outside.** The kernel knows *how* to start a process. *Which* services exist and how they are wired is policy, and belongs to a program.

### An analogy

A stage manager at a theatre. When an actor falls ill mid-play, the stage manager sends in the understudy. The audience keeps their seats, the set stays up, and the scene continues. If understudy after understudy collapses within minutes, the stage manager stops the show rather than sending in a sixth.

Where it stops: the understudy does not remember what the first actor said a minute ago. In TheTaaJ, the new service also starts with nothing in its head; anything it needs to remember must be kept outside it (sections 4, 11 and 14).

### How TheTaaJ does it

init's own source describes its job:

`user/src/bin/init.rs:73-100`
```rust
//! init builds the system from these: it wires the services together
//! with channels and starts each one with only the handles it needs, and
//! fewer rights than init holds - kbd gets the interrupt as wait-only,
//! the ports without the right to pass them on.
//!
//! Then it watches. When a service ends - crashes, most likely - init
//! starts it again with fresh copies of the same handles. It keeps the
//! originals of everything, including both ends of the keyboard
//! channel, so a dying kbd does not close the shell's channel: the shell
//! never notices the driver was replaced. This is the point of drivers
//! in user mode: a driver bug costs a restart, not the system.
//!
//! A service can also fail without ending: stuck in a loop, or waiting
//! for something that never comes. Its process is alive, so nothing
//! above would notice. For the services that answer requests - fs and
//! blk - init keeps a watchdog: once a second it sends each a small
//! request of the kind any client could send, and expects an answer
//! within the service's patience. No answer, and init ends the process
//! (kill) - after which it is a service that ended, restarted like any
//! other, taking over the same queue with every request still in it.
//! init never *waits* for those answers: they are one more thing in the
//! set it watches, with a time limit. It must not hang because a
//! service did.
//!
//! A service that keeps crashing is not restarted forever. More than
//! its file's restarts (5 unless it says) in its time (30 s) and init
//! gives up on it - restarting in a tight loop would only hide the bug
//! and burn the CPU.
```

The key is the second paragraph: **init keeps the originals of every handle, and gives each service duplicates.** In particular, init holds *both ends* of each channel between a service and its clients. When a service dies, its handles close, but the channel does not: init still holds an end. Clients never see `PeerClosed`. The new process gets a fresh duplicate of the same end, and finds the same queue, with any requests still waiting in it:

```
   before the crash                       after the restart

   shell ----> [ queue ] ----> kbd #38    shell ----> [ queue ] ----> kbd #39
                  ^                                      ^
                  |  init holds both ends                |  init still holds them
                 init                                   init
```

Entry 10 calls this "supervision is a wiring problem": recovery works because of who holds which end of which channel, not because of clever recovery code.

init's main loop waits for any of its services to end, then restarts it, with the restart limit:

`user/src/bin/init.rs:2086-2133`
```rust
        // A service ended; it is ready, so this returns at once.
        let Ok((_, code)) = taaj::wait_any(&watched[index..=index]) else { return 3 };
        let service = &mut services[which[index]];
        let _ = taaj::close(service.process);

        // Too many restarts lately?
        let now = taaj::ticks();
        // Its file's policy: so many ends in so many seconds.
        let (most, seconds) = (service.file.restarts, service.file.restart_window);
        let recent = service.restarts[..service.restart_count].iter().filter(|&&t| now - t < seconds * TICKS_PER_SECOND).count();
        if recent >= most {
            println!("[init] {} ended (code {code}) {recent} times in {seconds} s - giving up on it", service.name);
            audit(&alloc::format!("init: gave up on {}, ended {recent} times in {seconds} s", service.name));
            service.given_up = true;
            let_go_of_hold(&keeper, service.name);
            // No disk driver will come: say so to whoever waits on one.
            // The requests' channels lose their reading end, every
            // request in them is dropped with its reply channel, and fs
            // - waiting for an answer - hears "peer closed" and goes on
            // with files in memory, as it does with no disk at all. (A
            // controller with no disk on it, say: an AHCI controller
            // whose only drive is the CD.)
            if service.name == disk_driver {
                keeper.close_end("disk.in", (disk_in, disk_out), 0);
        keeper.close_end("disk.look.in", (disk_look_in, disk_look_out), 0);
            }
            continue;
        }
        if service.restart_count == most {
            service.restarts.rotate_left(1);
            service.restart_count -= 1;
        }
        service.restarts[service.restart_count] = now;
        service.restart_count += 1;

        println!("[init] {} ended with code {code} - restarting it", service.name);
        match launch(service) {
            Ok(process) => service.process = process,
            Err(error) => {
                println!("[init] could not restart {}: {error:?}", service.name);
                service.given_up = true;
                let_go_of_hold(&keeper, service.name);
            }
        }
        if let Some(watch) = service.watch.as_mut() {
            watch.restarted(taaj::ticks());
        }
    }
```

Some Rust notes: `&watched[index..=index]` is a slice of one element (`..=` is an inclusive range). `|&&t| now - t < ...` is a closure whose parameter pattern `&&t` unpacks a reference to a reference to a number. `rotate_left(1)` shifts the array so the oldest restart time falls off the front.

Other details from entry 10 that still hold:

- The kernel starts only one program (today keeper, which starts init: section 10) and gives it the **launcher**, the right to start programs. Nothing else has it. The shell cannot start programs itself; it asks init.
- `process_spawn` loads the program **before** any handle moves into it. If loading fails, the parent still holds everything. "An operation that can fail halfway must not have side effects before the point of no return."
- The restart policy is now per service file (section 5): `restart N in SECONDS`, 5 in 30 unless the file says otherwise.

### Why this way

Entry 10 has no decision table; these rows are from its text.

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where drivers run | User mode, as ordinary processes | In the kernel: one bad pointer is a kernel panic; most crashes of mainstream systems are driver bugs (entry 10) |
| Who decides which services run | init, a program | The kernel: "which services exist and how they are wired is policy, and policy does not belong in a microkernel" (entry 10) |
| Handles a service gets | Duplicates; init keeps the originals and both ends of every channel | Giving away the originals: the channel would close when the service died, and every client would see `PeerClosed` (entry 10) |
| A service that keeps crashing | Given up on after 5 restarts in 30 s | Restarting forever: a tight loop that hides the bug and burns the CPU (entry 10) |

### See it work

On TheTaaJ (`make run64`), with the terminal log beside the QEMU window. **F12** makes the PS/2 keyboard driver read address 0 on purpose:

`user/src/bin/kbd.rs:324-334`
```rust
            if event.pressed && event.key == Key::Function(12) {
                println!("[kbd] F12: simulating a driver bug - reading address 0");
                // SAFETY: none - this is the bug.
                return unsafe { core::ptr::read_volatile(core::ptr::null::<i64>()) };
            }
            if event.pressed && event.key == Key::Function(11) {
                println!("[kbd] F11: simulating a driver bug - looping forever");
                loop {
                    core::hint::spin_loop();
                }
            }
```

| Do | You should see |
|---|---|
| `echo before` | `before` |
| Press F12 | Nothing on the screen. In the log: `[kbd] F12: simulating a driver bug - reading address 0`, the process killed by a page fault, then `[init] kbd ended with code -1000 - restarting it` and the driver ready again with a new process number |
| `echo after` | `after`: typed through the new driver, read by the same shell |
| `ps` | one `kbd`, with a new number; the shell's number unchanged |

(Entry 10's testing note. `make boot64-test` presses F12 and types on.)

### Read more

- [010 A Driver in User Mode, and init: a Supervisor That Restarts Crashed Services](../docs/journal/010-user-mode-keyboard-driver-and-init.md)

---

## 2. The watchdog

### The idea

Software fails in two ways: by ending (a crash) and by **not ending** (a hang: an endless loop, a wait for something that never comes). The kernel's idea of "alive" is "the process exists". That catches crashes and misses hangs completely: a hung process exists, its handles are open, and nothing wakes the supervisor.

A **watchdog** checks liveness actively. In hardware, a watchdog timer resets the machine unless software "kicks" it regularly. In a service system, the supervisor sends each service a **ping** (a heartbeat request) and expects an answer within a **patience**. No answer: the service is declared dead and replaced.

Two pitfalls:

- **A private health line can lie.** If a service answers pings from a separate thread, it can say "alive" while its real work loop is stuck. The honest check goes **through the same door the clients use**, answered by the same loop.
- **The supervisor must not hang.** If it waits for the answer to a ping and the service is stuck, the supervisor is stuck too, and then nothing restarts anything.

### An analogy

A lifeguard who calls out to each swimmer every minute and expects a wave back. A swimmer who does not wave within a few seconds gets pulled out, whether they are drowning or just not paying attention. The lifeguard never swims out to wait beside one swimmer: they keep watching everyone.

Where it stops: a swimmer pulled out can explain. A killed service cannot; and a service doing honest slow work for longer than its patience would be killed too ("slow is not dead", entry 23's warning).

### How TheTaaJ does it

**The ping is an ordinary request.** For the file service it is "what does this channel allow?" (the `ACCESS` request), sent on its read-only channel; for the disk driver, "what disk is this?" (`INFO`). Neither service knows it is being watched.

`user/src/bin/init.rs:385-386`
```rust
/// The file service's ping: "what does this channel allow?"
const FILES_PING: [u8; 11] = [fileserver::protocol::ACCESS, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
```

**init's state per watched service:**

`user/src/bin/init.rs:432-457`
```rust
/// The watchdog's view of one service.
struct Watch {
    /// Where its requests go - init's own end of that channel.
    requests: Handle,
    /// A request that changes nothing and is answered at once.
    ping: [u8; 16],
    ping_length: usize,
    /// One channel for all its answers, kept for good: each ping carries
    /// a copy of the sending end. (A fresh channel per ping, as other
    /// clients make, would do - but the number of channels in the system
    /// would flicker, and the tests count them.)
    answers_tx: Handle,
    answers_rx: Handle,
    /// Ticks an answer may take. Longer for a service that itself waits
    /// on another: fs is silent while blk is being replaced.
    patience: u64,
    /// When to ask next.
    next_ping: u64,
    /// While a ping is unanswered: when to stop believing.
    deadline: Option<u64>,
    /// Whether that ping could be sent, or is still to be tried.
    sent: bool,
    /// Whether the process has not answered once yet: then the time
    /// limit is START_PATIENCE, if longer.
    starting: bool,
}
```

**Asking.** A ping that cannot be sent because the queue is full is retried; the clock runs anyway, so a queue that stays full for the whole patience counts as silence:

`user/src/bin/init.rs:467-486`
```rust
    /// Sends a ping, if one is due. The time limit starts with the first
    /// attempt, sent or not: a ping that cannot be sent - the queue is
    /// full - is tried again each time round, and a service that leaves
    /// its queue full for all of its patience is not answering either.
    fn ask(&mut self, now: u64) {
        if now < self.next_ping || (self.deadline.is_some() && self.sent) {
            return;
        }
        self.sent = match taaj::duplicate(self.answers_tx, SEND | TRANSFER) {
            Ok(copy) => taaj::send(self.requests, &self.ping[..self.ping_length], &[copy])
                .inspect_err(|_| {
                    let _ = taaj::close(copy); // not sent: still ours
                })
                .is_ok(),
            Err(_) => false,
        };
        if self.deadline.is_none() {
            self.deadline = Some(now + self.limit());
        }
    }
```

**Never waiting.** init's main loop is one wait over everything: the services' processes, the shell's requests, and each service's answer channel. The wait has a deadline: the next moment the watchdog has something to do. A service that never answers costs init nothing but a deadline passing.

`user/src/bin/init.rs:1955-1976`
```rust
        // The watchdog. Ask whoever is due; end whoever has been silent
        // too long - its process then ends, and is restarted below like
        // any service that ended.
        let now = taaj::ticks();
        let mut wake = u64::MAX;
        for (n, service) in services.iter_mut().enumerate() {
            let (process, name) = (service.process, service.name);
            let Some(watch) = service.watch.as_mut().filter(|_| !service.given_up) else { continue };
            watch.ask(now);
            if watch.deadline.is_some_and(|deadline| now >= deadline) {
                println!("[init] {name} has not answered for {} s - stopping it", watch.limit() / 100);
                audit(&alloc::format!("init: {name} did not answer its watchdog: stopped"));
                let _ = taaj::kill(process);
                // Until it has ended and been replaced: nothing to ask.
                watch.deadline = None;
                watch.next_ping = u64::MAX;
            }
            wake = wake.min(watch.wake_at(now));
            count += 1;
            watched[count] = watch.answers_rx;
            which[count] = n;
        }
```

**Converting a new failure into an old one.** The watchdog's whole action is `taaj::kill(process)`. A killed process ends; init already restarts services that end. The watchdog turns "hung" into "ended", and everything after that is section 1's code. The restart limit applies unchanged.

**Any answer means alive.** All of a service's answers come back on one long-lived channel and are not matched to pings. A late answer still proves the loop is turning. (Why one long-lived channel, when every other client makes a reply channel per request? Entry 23 is frank: the boot test counts channels, and a channel made and destroyed twice a second would make the count flicker.)

**The clients see a pause, not an error.** Because init holds both ends of the request channel, the requests waiting in a hung service's queue stay there when it is killed. The new process finds them and answers them. For that to work, one number had to change. Entry 23's design rule:

> **client patience > detection time + restart time.**

The file service is replaced at most 5 seconds after it goes silent (a ping at most 1 s later, then 4 s of patience). So the clients' `ANSWER_WAIT` went from 5 to 10 seconds ([07-ipc-and-capabilities](07-ipc-and-capabilities.md), section 6).

**Patience follows dependencies.** The file service waits on the disk driver. If the driver hangs, the file service goes silent too. With equal patience both would be killed at once, the file service for nothing. So the disk driver gets 2 s and the file service 4 s: the driver is replaced first, its queue (also kept by init) still holds the file service's request, and the file service answers its ping in time. Entry 23's second rule:

> **A service that waits on another must be given longer than it takes to replace the other.**

Today the patience is in each service's file (section 5): `watch files.look.out files-access 400` in `fs.service` (400 ticks, 4 s) and `watch disk.look.out block-info 200` in `disk.service`. A newly started service gets at least `START_PATIENCE` (500 ticks) for its first answer, because it may be mounting a disk first.

**Is it safe to kill the file service mid-request?** Yes, because every change is one copy-on-write commit, and a reply is sent only after the commit (entry 23; chapter [10-storage-and-file-systems](10-storage-and-file-systems.md)). A request that was being worked on when the service was killed is lost; its client times out and is told the service is not answering. Section 14 deals with a request that hangs the service every time.

### Why this way

From entry 23's text.

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What "alive" means | Answering an ordinary request, through the clients' door | "The process exists": misses hangs. A private health line: could report health while the request loop was stuck |
| How init waits | One timed wait over deaths, requests and answers | Send a ping and wait for its answer: init would hang with the service |
| What the watchdog does | Kills the process; the existing restart path does the rest | Restart code of its own: a second path to get right |
| A full queue | Counted as silence if it stays full for the whole patience | "Could not ask" taken as "fine": blind in exactly the overload case |
| Answer channel | One long-lived channel per service | A fresh channel per ping: the channel count would flicker and the leak test would fail at random |
| Patience | Longer for a service that depends on another | Equal: both would be killed together, the dependent one for nothing |

### See it work

On TheTaaJ (`make run64`):

| Type | You should see |
|---|---|
| `ps` | note `fs`'s process number |
| `fs stall 20` | `fs: the file service will answer nothing for 20 s` |
| `ls` (at once) | a pause of about 4-5 seconds, then the listing. No error |
| `ps` | `fs` with a new number |

In the log, in order (from entry 23's testing note and the boot test's `EXPECT_GIVEN`):

```
[init] fs has not answered for 4 s - stopping it
[process] N "fs" stopped: killed by request
[init] fs ended with code -1001 - restarting it
```

`make boot64-test` types `fs stall 6` then `ls`, and requires these lines.

### Read more

- [023 A Watchdog: Replacing a Service That Has Stopped Answering](../docs/journal/023-a-watchdog.md)

---

## 3. Every service watched

### The idea

The watchdog's rule is "health is answering". Some services answer nobody: a display takes text and draws pixels; a keyboard driver only sends keys. There is nothing to ask them. The fix is to give each one a question it can answer: a **ping channel**. The danger is the private-health-line problem from section 2. It is avoided if the ping is answered by the **same loop** that does the work, at a fixed point in each turn. If that loop is stuck, no answer comes.

A second trap is **starvation**. If a loop waits for "whichever is ready first", and one input is always ready (a flood of text), the other input (the ping) may never be looked at. Anything that must not starve is checked on every turn, not only when the wait points at it.

### An analogy

A night guard who must press a button at the guard station every hour. The button is not on their patrol route, but they pass the station once per round. If the guard is stuck somewhere, the button is not pressed.

Where it stops: a guard could press the button and go back to sleep. A service loop cannot, because the answer comes from the same loop that does the work, each turn.

### How TheTaaJ does it

The convention is one constant in the ABI and one library function:

`kernel/abi/src/lib.rs:5543-5548`
```rust
/// A ping: the one message a service's ping channel carries - this
/// byte, and one handle, a channel to answer on. The answer is one
/// byte. For services with no requests to answer otherwise (the
/// display, the keyboard driver), so that init can tell a service that
/// is running from one that only exists.
pub const PING: u8 = 1;
```

`user/src/lib.rs:599-621`
```rust
/// Answers every ping waiting on `pings` (abi::PING): init's way of
/// asking a service whether it is still running. Called from the
/// service's own loop - the point is that the loop is turning. False
/// once the channel is closed: nobody is asking any more.
pub fn answer_pings(pings: Handle) -> bool {
    let mut message = [0u8; 8];
    while let Ok(Some(_)) = poll(&[pings]) {
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        match receive(pings, &mut message, &mut handles) {
            Ok((_, count)) => {
                if count == 1 {
                    let _ = send(handles[0], &[abi::PING], &[]);
                }
                for &handle in &handles[..count] {
                    let _ = close(handle);
                }
            }
            Err(Error::BufferTooSmall) => return false, // not a ping: stop listening
            Err(_) => return false,
        }
    }
    true
}
```

The display answers at the top of each turn of its loop, before it waits:

`user/src/bin/display.rs:3530-3535`
```rust
        // First, between batches, whoever asks if this loop is turning.
        if let Some(channel) = pings {
            if !taaj::answer_pings(channel) {
                pings = None;
            }
        }
```

Why a separate channel for the display, and not the display's own queue as for the file service? Entry 24 found one case that killed the idea: a flood. `cat` of a big file keeps the display's queue full for seconds; a ping could not get in, and the watchdog would kill a display working flat out. A ping channel of its own is never full. The same thought fixed the watchdog itself: an unsent ping is retried every tenth of a second (`RETRY_EVERY`, 10 ticks) instead of "counted as sent".

Entry 24 made four services hang on purpose and required the system to carry on: `fs stall N`, `disk stall N`, `display stall N`, and **F11** for the keyboard driver (it has no input channel to ask through, but it has keys). All are capped at 30 seconds (`abi::STALL_MAX`, 3000 ticks). The most telling line was from `write during x` while the disk driver was stalled: the write reached the file service, which asked the disk driver, which was playing dead; the request sat in the driver's queue through the kill and the restart; the new driver wrote it; the program printed `during: 2 bytes`. And the file service was not killed, which proved the patience ordering of section 2.

Entry 24 also found two bugs on the way: the display could be wedged forever by one message carrying a handle (it received with no room for handles), and init died silently because its wait set had grown to ten handles while the kernel's limit was eight. The limit is now its own constant (`WAIT_HANDLES_MAX`, 256 today) and init says why before it gives up.

**Every service that answers requests is watched.** Entry 297 (K145) added the registry, `/tmp`, `/dev` and `/proc` once services were described in files and a watch was a line in one:

| Service | Asked | On |
|---|---|---|
| registry | the registry's LIST | init's own names channel, which has nothing on it |
| tmp | the file protocol's ACCESS | `tmp.look.out` |
| dev | ACCESS | `dev.out` |
| proc | ACCESS | `proc.out` |

`user/services/registry.service:1-8`
```
# The service registry: who answers to which name, and who may ask.
# Started first: everything after it may ask it for something.
grant admin.rx receive
# Watched (K145): asked on init's own names channel, with nothing on it,
# what it may ask for - nothing, at once.
watch init.names.tx names-list 200
# The audit log (K113): every name it gives a program is said there.
grant audit.out send
```

Why LIST and not a lookup of a name nobody has? The registry logs every refused lookup, and the watchdog asks every second. LIST is answered without a word, and on a namespace with no names it is one byte.

Still not watched: the shell, the terminal, the window manager, logd and power. They answer no requests, so there is nothing to ask (entry 297).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Services that answer nobody | A ping channel, answered by the work loop itself | A second thread answering pings: it could run beside a stuck loop (entry 24) |
| The display's ping | A channel of its own | Its text queue: full under a flood, so a busy display would be killed (entry 24) |
| When to answer | At the top of every turn | Only when the wait points at the ping channel: under a flood it would starve (entry 24) |
| The registry's ping | LIST, on a names channel of init's own | A lookup of a name nobody has: logged every second. A request kind of its own: a change to the registry for nothing more (entry 297) |

### See it work

On TheTaaJ (`make run64`), one at a time, watching the log (entry 24's testing note):

| Type | You should see |
|---|---|
| `disk stall 20`, then `write t hello` at once | a pause of 2-3 s, then `t: 6 bytes`; in the log `[init] blk has not answered for 2 s - stopping it`, and **no** `fs has not answered` |
| `display stall 20` | the screen freezes; about 3 s later it comes back |
| F11, wait about 3 s, then `echo keys` | `[kbd] F11: simulating a driver bug - looping forever`, `[init] kbd has not answered for 2 s - stopping it`, then the line runs |
| `service list` | `registry running, watched`, `fs running, watched`, `tmp running (the fs program), watched`... |

`make boot64-test` does all four hangs; its `EXPECT_WATCH` requires the `has not answered` and `ended with code -1001 - restarting it` lines for blk, display and kbd.

### Read more

- [024 Every Service Watched](../docs/journal/024-every-service-watched.md)
- [297 Every service watched, and a request that kills one refused](../docs/journal/297-services-2.md)

---

## 4. Last words and crash records (an overview)

### The idea

When something dies, two questions follow: *what survives?* and *who says why?*

- **What survives** depends on where the state lives. A restartable service is only as good as the state it does **not** keep inside itself. State that must survive has to live somewhere the service's death does not touch: on disk, in a channel someone else holds, or in memory someone else owns.
- **State left by a dead process is suspect.** The process may have died halfway through a change; its bug may be what corrupted the state. Loading it blindly can turn one crash into a crash loop. The safe approach is to **adopt** it after checking exactly what the code relies on, and to fall back to empty otherwise.
- **The last supervisor's death must be loud.** If the process that restarts everything ends, nothing can recover, and the system should stop at once with the reason, instead of falling apart quietly.

### An analogy

A shift worker who keeps notes on a whiteboard in the office, not in their head. When they are replaced, the next worker reads the board, but checks first that it makes sense: a note scrawled during a fire alarm might be garbage.

Where it stops: a person can judge a note by its meaning. The code can only check numbers against ranges; that is why the kept state is plain numbers, with no pointers in it.

### How TheTaaJ does it

**A screen that survives its display.** Entry 25 gave the screen's text a home outside the display: a memory object owned by init, mapped into each display process in turn. Today it is the terminal (`term`) that keeps the text, through the same mechanism (`grant screen.text read write if screen-text` in `term.service`). The check is in the `console` crate:

`console/src/lib.rs:187-197`
```rust
    pub fn adopt(&mut self, columns: usize, rows: usize) -> bool {
        let sound = self.columns == columns
            && self.rows == rows
            && (1..=MAX_COLUMNS).contains(&columns)
            && (1..=MAX_ROWS).contains(&rows)
            && self.column <= self.columns // == columns: about to wrap
            && self.row < self.rows
            && self.continuation <= 3
            && (self.next_entry as usize) < MARK_ENTRIES
            && (self.last == (NOWHERE, NOWHERE) || ((self.last.0 as usize) < self.columns && (self.last.1 as usize) < self.rows));
        if sound {
```

Entry 25 lists three things that make this safe: every field is a plain integer, so any bytes are *a* grid and reading them is not undefined behaviour; the check is exactly what the drawing code indexes with; and the contents are sanitised (a cell that is no character becomes a space), not trusted.

**The end of the last supervisor.** Entry 24 found that when init exited, every service saw its peers vanish and exited too, each one correctly: "the system dismantled itself politely". Entry 25 made the kernel mark one process as **essential** and stop at once, with the reason, when it ends. Since entry 299 the essential process is keeper (section 10), not init:

`kernel/kernel64/src/process.rs:1630-1634`
```rust
        if process.ending.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok() {
            kprintln!("[process] {} {:?} {how}", process.pid, process.name);
            if process.pid == ESSENTIAL.load(Ordering::Acquire) {
                stop_the_system(&process.name, how);
            }
```

`kernel/kernel64/src/process.rs:2795-2816`
```rust
/// init has ended, and the system ends with it - here, in one place,
/// with the reason.
///
/// Left alone, it would end anyway, and worse: init holds one end of
/// every channel between the services, so as its handles close each
/// service sees its peers vanish and exits in turn, every one of them
/// correctly - a system that switches itself off in good order and
/// leaves a frozen screen and a log of ordinary exits. Nothing can be
/// restarted, because the thing that restarts is what ended. So the
/// kernel stops while the reason is still the last thing said.
fn stop_the_system(name: &str, how: core::fmt::Arguments) -> ! {
    crate::arch::stop_other_cpus();
    // SAFETY: halting right after; whoever held the console never resumes.
    unsafe { crate::console::break_lock() };
    kprintln!();
    kprintln!("*** THE SYSTEM HAS STOPPED: {name} {how}");
    kprintln!("    {name} is what starts the rest, and starts them again when they fail.");
    kprintln!("    Without it nothing can be started again, so the kernel has");
    kprintln!("    stopped here rather than let the services fall one by one.");
    kprintln!("    Restart the machine.");
    crate::arch::halt_forever()
}
```

`-> !` is Rust's "never returns" type. `compare_exchange` is an atomic operation: it sets `ending` to true only if it was false, so a process's end is handled exactly once even if two threads race to end it.

**The kernel's last words on the screen.** Entry 25 also made the kernel take the screen back at the moment of death: `lastwords.rs` prepares the framebuffer mapping at boot, and on a panic, a fatal exception or the essential process's end, paints the screen dark red and writes every line the console prints. That, the kernel's crash record found by the next boot (entry 164) and the crash reports of user processes are described in [18-observability-and-debugging](18-observability-and-debugging.md).

**Crash records of services** are covered in section 14 of this chapter: a page of memory init keeps for each file service, recording the request it was serving when it died.

### Why this way

From entry 25's text.

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the screen's text lives | A memory object init owns, lent to each display process | A `static` in the display: it died with the process |
| Using what a dead process left | Adopt after checking exactly what the code relies on; sanitise the rest | Load it blindly: one crash becomes a crash loop |
| When init (now keeper) ends | The kernel stops at once, with the reason | Start a new init: it would need the devices the kernel handed over once at boot. Entry 299 later solved this with keeper |

### See it work

On TheTaaJ (`make run64`): `help`, then `ls` to fill the screen, then `display stall 20`. About three seconds later the screen comes back with the same text. The boot test's `EXPECT_TERMINAL` looks for `[term] the text on the screen was kept: N lines shown again`.

On the host, `make fault64-test` boots one kernel per deliberate fault and checks that each one ends with the red screen; its `fault-init` case requires `THE SYSTEM HAS STOPPED` (entry 25).

### Read more

- [025 Last Words: the Kernel Says Why It Stopped, and a Screen That Survives Its Display](../docs/journal/025-last-words.md)
- [164 The crash record](../docs/journal/164-crash-record.md) (details in chapter 18)

---

## 5. Services described in files

### The idea

A supervisor needs to know, for each service: which program to run, what to give it, what it offers others, how to check it is alive, when to give up, and in which order to start and stop. That knowledge can live in the supervisor's code, or in **declarative files** the supervisor reads: systemd's unit files, launchd's property lists, runit's service directories. Files can be read by people, checked by tools, and changed without touching the supervisor.

### An analogy

A recipe card per dish, plus a menu that says the order of courses. The cook (init) does not need to remember every recipe; it follows the cards.

Where it stops: recipe cards are read from a drawer at cooking time. init runs before there is any file system to read from, so its cards are printed into the cook's head at build time.

### How TheTaaJ does it

Before entry 296, init carried its services in its own source: an array of 71 handles numbered by hand in comments, a list of those numbers for each service, a dozen lines of conditions, and priorities and stop orders in other lists. Adding one service meant keeping all of them in step. Now each service is a file, `user/services/NAME.service`. The file service's whole description:

`user/services/fs.service:1-17`
```
# The file service: the disk's files.
grant files.in receive
grant files.look.in receive
grant names send
# The requests it died serving (K148): one that did twice is refused.
grant crashes read write
# Where it leaves its clients' channels - open files, watches - to
# take back when it is started again (K146). Right after `crashes`.
grant hold send receive
uses disk
serves files files.out send delegable
serves files.look files.look.out send delegable
# The longer patience: it waits on the disk's driver, and must outlast
# that driver's replacement.
watch files.look.out files-access 400
priority watched
finish between-requests files.look.out
```

The line kinds, from the `servicefile` crate's documentation:

`servicefile/src/lib.rs:26-53`
```rust
//! - `program NAME`: the program to run - the file's own name if there
//!   is no such line. `$disk` and `$card` are whichever drives the disk
//!   and the network card, which only init knows.
//! - `when FACT`, `unless FACT`: whether it runs at all. Every such line
//!   must hold. A fact is something init finds at boot (`FACTS`).
//!   `when FACT FACT...` holds if any of them does (net-usb-1: `when
//!   card usb`, a network card or a USB bus that may have an adapter).
//! - `grant HANDLE RIGHTS...`: one of init's handles, copied with those
//!   rights, in the order the program expects them. `names` is the
//!   service's own channel to the registry, made for it; `crashes` is
//!   a page init makes for it and keeps, the record of the requests it
//!   died serving (K148, `crashes`); `hold`, right after it, a channel
//!   to init on which it leaves its clients' channels, to take back when
//!   it is started again (K146).
//! - `uses NAME...`: the names in that channel's namespace.
//! - `serves NAME HANDLE RIGHTS...`: a name the registry hands out - a
//!   copy of the handle, with those rights.
//! - `watch HANDLE PING PATIENCE`: the watchdog asks the service on
//!   HANDLE, and stops it if no answer comes within PATIENCE ticks.
//! - `priority interactive` or `priority watched`: above programs.
//! - `restart N in SECONDS`: given up on after N ends in that time.
//! - `finish between-requests HANDLE`, `finish shut-down HANDLE`: what
//!   is done before it is stopped at shutdown (K149).
//! - `stop never`: left running at shutdown (the service that switches
//!   the power off).
//!
//! `grant`, `serves`, `watch` and `finish` may end with `if FACT` or
//! `unless FACT`: the line counts only then.
```

Notice how the capability ideas of chapter 07 appear as words: `grant` lines are startup handles with rights, in order (what a service **works on**); `uses` lines are its registry namespace (what it **uses of other services**); `serves` lines tell the registry what to hand out, and `delegable` (DUPLICATE and TRANSFER) says whether a client may pass its copy on.

A later line kind, `weight N` (K100, k100-weight-1), gives the service's group of processes a weight, 1 to 10000, 100 if not said - Linux's `cpu.weight`. init makes each service's group inside the services' group, which it holds, so it may weigh it (SCHED_GROUP_WEIGHT, chapter 05); the service is handed its group without that right, so it cannot weigh itself up. The services share their group's one share in proportion: a busy indexer with `weight 25` gets a fifth of what a busy service of 100 gets, and the sessions' share is untouched. No shipped service file says one yet.

`init.conf` gives the start order:

`user/services/init.conf:1-34`
```
# What init starts, in this order (K143): the services' own files are
# NAME.service. A name already started is passed over - usb and
# usbstorage come early when a stick is the disk. At shutdown they are
# stopped in the reverse order (K149): the disk's driver after the file
# service, the registry last.
start registry
start display
start wm
start term
start disk
start usb if usb-disk
start usbstorage if usb-disk
start fs
start tmp
start mnt
start dev
start logd
start proc
start packages
start auditd
start settingsd
start swapd
start keyd
start card
start card2
start net
start shell
start kbd
start serial
start hid
start usb
start usbhid
start usbstorage
start power
```

**Facts** are what init finds at boot: a framebuffer, a serial terminal, a disk, a USB stick as the disk, a network card, PS/2, power, a recovery start, and so on (`servicefile::FACTS`). A service file says `when ps2` or `unless serial-terminal`; init leaves out what does not hold on this machine. A `when` of several facts holds if any of them does: `net.service`'s `when card usb` (net-usb-1). `tmp.service` runs the `fs` program (`program fs`), so the same file-service code serves both the disk and `/tmp`.

**Files of places** (K76 step 2). Some devices come several to a machine: USB controllers and network cards. Their services are one file each, started once per *place* - one place for each device of that kind the device table (`devices/drivers.table`, its `kind` lines) drives. `usb.service` says `instances usb`, and its lines say `$n` where a place's suffix goes: nothing for the first, `2`, `3` after, so the first controller's driver is `usb` with `usb.device` and `usb.hid.link`, the third's `usb3` with `usb3.device` and `usb3.hid.link`. A class driver that talks to every controller asks for a channel to each with one line, `each usb 2 grant usbhid.link$n send receive`: one grant per place from the second on, in order. The facts follow the places: `usb` is the first controller, `usb2`, `usb3` the others. `servicefile::expand` turns such a file into the plain file of one place, which is what init reads; raising the number of USB controllers is the table's `kind usb` line, up to what the class drivers have room for.

The files are **built into init**: `user/services/list.rs` lists them (`include_str!` of each, and of `init.conf`), and init includes that table. A host test (`make user-files-check`, before every build of user/) checks that the list names every file in the directory and that init can read each one. Until buildrs-1 a build script, `user/build.rs`, wrote the table (why it went: chapter 13, and the buildrs-1 journal entry). init reads them at boot with the `servicefile` crate. A file it cannot read, or a handle it does not have, is said in the log and that service is left out; everything else still starts.

The crate is host-tested at 100% coverage, and its tests read the very files init is built with. Among the checks: every file parses; every file is started and every start names a file; only the shell's screen and the file channels may be delegable; everything the shell uses is served by someone; and the order is right:

`servicefile/src/tests.rs:211-217`
```rust
    // A PC with a disk, a card and a screen: the disk's driver before
    // the file service, the shell before the keyboard, power last.
    let pc = |fact: &str| ["framebuffer", "terminal", "disk", "card", "ps2", "power", "log"].contains(&fact);
    let order = conf.order(pc);
    let at = |name: &str| order.iter().position(|n| *n == name).unwrap();
    assert!(at("registry") == 0 && at("disk") < at("fs") && at("shell") < at("kbd"));
    assert_eq!(order.last(), Some(&"power"));
```

Entry 296's lesson: "The table of 71 numbered handles was the whole difficulty, and naming the handles was most of the fix."

### Why this way

From entry 296:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the files are read from | Built into init, read at boot | From the disk: init starts the file service and must not depend on it. From the ramdisk: the PC's loader has one, AArch64's does not |
| A file per service, or one file | One per service, plus `init.conf` for the order | One file: the item asked for a service's whole description in one place, and manifests (K105) want the same shape |
| Handles in the files | By name, with the rights in the file | By number, as before: the numbers were the problem |
| Which services run | Facts init finds, named in the files | Code per service in init: what the files were for |
| A service's names channel | Made by init for each service that `uses` names | Fixed channels per service, as before |

### See it work

Host, about a second once built:

```
cd servicefile && cargo test
```

11 tests pass at the time of writing, among them `the_files_init_is_built_with_are_right`. On TheTaaJ, the boot log has one line listing what init started, in order, ending `; supervising` (for example `[init] started: registry display ... power; supervising`).

### Read more

- [296 Services described in files, `service`, and shutdown in order](../docs/journal/296-services-1.md)

---

## 6. The `service` command

### The idea

A supervisor should be observable and controllable: list what it supervises and in what state, stop a service on purpose (and keep it stopped), start or restart one. systemd's `systemctl` is the familiar example. In a capability system, *who may do this* must itself be a capability, not "anyone who can talk to init".

### An analogy

The control panel in a building's plant room: a light per machine (running, stopped, failed), and switches. The room is locked, and only maintenance staff have the key.

Where it stops: a plant room has one door. Here the "door" is a channel, and the shell hands a copy to exactly one program.

### How TheTaaJ does it

The requests go to init on a channel of their own, "init.services" (`serves init.services services.out send` in `init.conf`). The shell's namespace has it, and the shell gives it to one program through its manifest:

`user/manifests/service.manifest:1-3`
```
# service: it lists, stops and starts the services init supervises
# (K144).
uses init.services
```

The program looks the name up, and fails cleanly if it was not given it:

`user/src/bin/service.rs:36-39`
```rust
    let Some(channel) = taaj::services().and_then(|services| services.lookup("init.services").ok()) else {
        eprintln!("service: this program may not ask init about its services");
        return 1;
    };
```

A service is in one of four states:

`user/src/bin/init.rs:3510-3517`
```rust
fn state(service: &Service) -> &'static str {
    match service {
        Service { absent: true, .. } => "absent",
        Service { stopped: true, .. } => "stopped",
        Service { given_up: true, .. } => "given-up",
        _ => "running",
    }
}
```

`Service { absent: true, .. }` is a **struct pattern**: it matches any `Service` whose `absent` field is true; `..` ignores the other fields.

Some services cannot be stopped: the registry (everything finds the others through it), the shell (everything runs under it), and power (it is what switches off, `stop never`):

`user/src/bin/init.rs:3663-3678`
```rust
        (Some(op @ (STOP | START | RESTART)), Some(at)) => {
            let service = &mut services[at];
            let running = state(service) == "running";
            if op != START && (matches!(service.file.name, "registry" | "shell") || service.file.stays) {
                let _ = write!(text, "{} cannot be stopped: the system runs on it", service.name);
                REFUSED
            } else if service.absent && op != STOP {
                let _ = write!(text, "{} is not on this machine", service.name);
                REFUSED
            } else if op == STOP && !running {
                let _ = write!(text, "{} is not running", service.name);
                REFUSED
            } else if op == START && running {
                let _ = write!(text, "{} is already running", service.name);
                REFUSED
            } else {
```

`op @ (STOP | START | RESTART)` binds the matched value to the name `op` while also checking it is one of three constants.

A stopped service stays stopped, even across ends: otherwise `stop` would not stop, since the supervisor would restart it. `service restart init` is special: init ends, and keeper starts a new one (section 10).

### Why this way

From entry 296:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who may change services | Whoever holds "init.services": the shell gives it to `service` | Anyone with "init": every program the shell runs with `with programs` has that |
| A stopped service | Stays stopped until `start`, even across ends | Restarted by the supervisor: then `stop` would not stop |

### See it work

On TheTaaJ (`make run64`); the lines are the boot test's `EXPECT_SERVICE`:

| Type | You should see |
|---|---|
| `service list` | a line per service, including `registry running` and `fs running, watched` |
| `service stop dev` | `dev stopped`, and `[init] stopped dev, when asked` in the log |
| `service status dev` | `dev stopped` |
| `service start dev` | `dev started`, and `[init] started dev, when asked` in the log |
| `service stop registry` | `service: registry cannot be stopped: the system runs on it` |
| `service stop nosuch` | `service: no service is called nosuch` |

### Read more

- [296 Services described in files, `service`, and shutdown in order](../docs/journal/296-services-1.md)

---

## 7. Shutdown in order

### The idea

Switching off is supervision in reverse. Services must stop in an order that respects their dependencies: a service should stop before the services it uses, so that nothing is left waiting for a dependency that has already gone. The simplest correct order is the **reverse of the start order**, if the start order already puts dependencies first. Some services also need a last step before they stop: a disk cache must be written; a file system must be between two operations.

### An analogy

Taking down a stage set. You remove the lights hanging from the scaffolding before you take down the scaffolding, which is the reverse of how it went up.

Where it stops: stagehands can see what hangs from what. init only knows the order in `init.conf`, so that order has to be right, and a host test checks it.

### How TheTaaJ does it

The stop order is the reverse of the start order. For that to be right, entry 296 moved the disk driver to start **before** the file service. In reverse: the shell stops before the files, fs before the disk driver, the registry last. Before each service stops, its file's `finish` lines are done: the file service is waited for until it is between two requests; the disk driver is told to write its cache and that power is going.

`user/src/bin/init.rs:2675-2708`
```rust
/// Switches off or resets (K149): every service stopped in the reverse
/// of the order it started in - so each is stopped before what it
/// depends on: the shell before the files, the file service before the
/// disk's driver, the registry last. Before each is stopped, what its
/// file says it must finish: the file service between two requests,
/// the disk's driver told to write its cache and that the power is
/// going (K8). Each is given 2 s to end. Then power is asked.
fn shut_down(services: &mut [Service], action: u8, power: Handle) {
    let what = if action == abi::power::OFF { "switching off" } else { "resetting" };
    println!("[init] {what}: stopping the services");
    audit(&alloc::format!("init: {what}"));
    for service in services.iter_mut().rev() {
        // power switches off; it is not stopped.
        if service.given_up || service.file.stays {
            continue;
        }
        let mut between = true;
        for &(step, on) in &service.finish {
            match step {
                servicefile::Finish::BetweenRequests(_) => between &= between_requests(on),
                servicefile::Finish::ShutDown(_) => println!("[init] the disk: {}", disk_shut_down(on)),
            }
        }
        let _ = taaj::kill(service.process);
        let ended = matches!(taaj::object_wait_until(&[service.process], taaj::ticks() + 200), Ok(Some(_)));
        let _ = taaj::close(service.process);
        service.given_up = true; // never restarted: nothing watches any more
        println!(
            "[init] stopped {}{}{}",
            service.name,
            if between { "" } else { " (it did not answer first)" },
            if ended { "" } else { " (it did not end within 2 s)" }
        );
    }
```

`.iter_mut().rev()` walks the services backwards, with permission to change each one. "Between two requests" is reached by sending the file service its ping and waiting up to 4 s for the answer: the file service serves one request at a time, so once it has answered it is between two, with every change it answered for on the disk.

Two old special cases disappeared: the terminal no longer needs to be stopped first, and the disk driver's place after fs is gone. Both "turned out to be accidents of order" (entry 296).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Stop order | The reverse of the start order, the disk driver started before fs | A separate list: two lists to keep in step (entry 296) |
| Ending a service | Its `finish` steps, then a kill with 2 s to end | Asking every service to end by itself: not done; the file service and the disk driver are the ones holding state (entry 296, "Not done") |

### See it work

On TheTaaJ: `poweroff`. The log shows the services stopped in the reverse of the `[init] started:` line. `make power64-test` checks the order: anything, the shell, fs then the disk's driver, the registry last.

### Read more

- [296 Services described in files, `service`, and shutdown in order](../docs/journal/296-services-1.md)

---

## 8. A manifest per program

### The idea

Services have files saying what they get. Ordinary programs need the same: a statement of what each program may reach. Mobile systems call this a **manifest** (Android's permissions, for example). In a capability system, the important question is *who writes the manifest*. If a program can write its own, it grants itself whatever it likes.

### An analogy

A visitor's badge printed by reception, listing the floors the visitor may enter. The visitor does not get to print their own badge.

Where it stops: a badge is checked at each door. A TheTaaJ program's manifest is used once, at start, to build its registry namespace; after that, there is simply nothing else for it to find.

### How TheTaaJ does it

Before entry 298, what each program was given was 17 lists of program names in the shell's source, with 17 `match` arms beside them. Now each program that is given anything has a file, `user/manifests/NAME.manifest`, built into the shell like the service files into init. The web server's:

`user/manifests/httpd.manifest:1-8`
```
# httpd: a web server: the network (as "net.admin", K56: port 80), and
# the files to read only - it gives files out and must never change one.
uses net from net.admin
uses files from files.look
uses tmp from tmp.look
uses mnt from mnt.look
uses dev
uses proc
```

`uses files from files.look` gives the program the registry's "files.look" under the name "files": the files, to read only. The parser is small:

`servicefile/src/lib.rs:490-501`
```rust
pub fn manifest(text: &str) -> Result<Vec<(&str, &str)>, Error> {
    let mut uses = Vec::new();
    for (line, words) in lines(text) {
        match words[..] {
            ["uses", name] => uses.push((name, name)),
            ["uses", name, "from", other] => uses.push((name, other)),
            ["uses", ..] => return Err(Error { line, what: "uses NAME, or uses NAME from OTHER" }),
            _ => return Err(Error { line, what: "not a line a manifest has" }),
        }
    }
    Ok(uses)
}
```

`match words[..]` matches a slice against **slice patterns**: `["uses", name]` matches exactly two words, the first being "uses", and binds the second to `name`.

The shell turns the pairs into a narrowed registry namespace ([07-ipc-and-capabilities](07-ipc-and-capabilities.md), section 15 shows that code). A program without a manifest is given nothing. The host test `the_manifests_the_shell_is_built_with_are_right` checks every manifest: each must give something, and only names the shell itself has to give.

Entry 298's observation: "Moving the lists out of the shell turned each list's comment into what it always was: a statement about one program. Ten of the seventeen lists had one program in them."

### Why this way

From entry 298:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where manifests live | Files beside the programs' sources, built into the shell | Beside each program on the disk: a program could then write its own manifest, and the shell would grant from what the program says about itself |
| Their format | `uses NAME [from OTHER]` lines, as service files' | A field in the ELF file: the same objection, and every program's build would change |
| Read by init too | Not needed: init grants a program only what the shell sends it | init reading manifests: a second place deciding the same thing |

### See it work

On TheTaaJ: `ls`, `cat`, `ping 10.0.2.2`, `httpd` each work as before, each now getting what its manifest says (entry 298). In the log, `ls` shows `[registry] shell gave ls: files=files.look tmp=tmp.look mnt=mnt.look dev proc`. Host: `cd servicefile && cargo test`.

### Read more

- [298 Switching off asked apart, and a manifest per program](../docs/journal/298-services-3.md)

---

## 9. Switching off, asked apart

### The idea

Least privilege applies to rare, powerful actions too. If "switch off the machine" is a request on a channel that many programs hold for other reasons, then all of them can switch off the machine. The fix is the usual capability move: put the powerful request on **its own channel**, and give that channel to as few holders as possible.

### An analogy

A building's main power switch should not be on the same key as the stationery cupboard.

Where it stops: a building's switch is physical. Here the "key" is a registry name; a program without it cannot even find the switch.

### How TheTaaJ does it

Before entry 298, switching off was asked on "init", init's request channel. The shell gives "init" to programs run `with programs`, and to `debug`. Any of them could switch the machine off. Now it is asked on "init.power":

`user/services/init.conf:71-73`
```
# Switching off and resetting (K28): the shell keeps it for its own
# `poweroff` and `reboot`, and gives it to no program.
serves init.power off.out send receive
```

On "init", the same request is refused, with a word saying where to ask (not ignored: a program would wait for an answer that never comes):

`user/src/bin/init.rs:3147-3155`
```rust
    // Switching off, or resetting, is not asked here (K28): every program
    // the shell gives "init" could. It is asked on "init.power", which
    // the shell keeps for its own `poweroff` and `reboot`.
    let asked = &message[..n];
    if asked == abi::power::ASK_OFF || asked == abi::power::ASK_RESET {
        close(&handles[..count]);
        let _ = taaj::send(requests, b"error: switching off is not asked on this channel", &[]);
        return;
    }
```

The power button is unchanged: the power service tells init on power's own channel, and init switches off as `poweroff` does.

### Why this way

From entry 298:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who may switch off | Whoever holds "init.power": the shell alone, for `poweroff` and `reboot` | A `poweroff` program with a manifest: the shell's own commands would need it from the disk, and a recovery start may have no disk |
| On "init" | Refused, saying where to ask | Ignored: a program would wait for an answer that never comes |

### See it work

On TheTaaJ: `with programs askoff` (the program asks on "init") prints

```
askoff: init said: error: switching off is not asked on this channel
```

(the boot test's `EXPECT_ASKOFF`). `poweroff` still switches the machine off.

### Read more

- [298 Switching off asked apart, and a manifest per program](../docs/journal/298-services-3.md)

---

## 10. keeper: the first process, and init started again

### The idea

Who supervises the supervisor? Every supervision tree has a root, and if the root dies, nothing restarts it. The standard answer is to make the root **as small and simple as possible**, so that there is little in it to fail, and to let it do only one thing: restart the next level. (Erlang's application controller and Unix's PID 1 play this role; a crash of PID 1 on Linux is a kernel panic, "Attempted to kill init!")

Restarting the real supervisor is hard because it holds things nobody else has: devices the kernel handed over once, at boot; one end of every channel between services; the processes it started. A restarted supervisor must find them all again, and should **adopt** services that are still running instead of starting them twice.

### An analogy

A building's night porter who holds a spare copy of every key the facilities manager uses. If the manager leaves suddenly, the porter hands the whole key ring to the replacement, who walks round, sees which machines are still running, and leaves them running.

Where it stops: a porter might lose the ring. keeper keeps everything in its own handle table, and if keeper itself ends, the system stops (section 4): there is no level above it.

### How TheTaaJ does it

The kernel now starts **keeper**, not init, and marks keeper as the essential process:

`user/src/bin/keeper.rs:1-20`
```rust
//! keeper - the first process (K147): it starts init, keeps what init
//! must find again, and starts init again when it ends.
//!
//! init supervises every service and restarts the ones that fail; until
//! now nothing restarted init, and the kernel stopped the system when it
//! ended. keeper is the supervisor of that supervisor, and does as
//! little as it can, so that there is little in it to fail:
//!
//! - It takes the kernel's handles - the launcher, the keyboard's or
//!   the serial port's, the system - and reads every message on the
//!   kernel's channel of devices once, keeping each.
//! - It starts init with copies of those handles, a fresh channel on
//!   which the kept device messages are sent again (init reads them as
//!   it read the kernel's), and a channel to keeper, its last handle.
//! - On that channel init keeps, by name, every handle a new init must
//!   find again (abi::keeper): its channels, the services' processes.
//!   keeper holds them, so they do not close when init's do.
//! - When init ends, keeper starts it again - five times in a minute at
//!   most; after that it ends too, and the kernel stops the system, as
//!   it did when init ended.
```

Its main loop is the whole supervisor, in thirty lines:

`user/src/bin/keeper.rs:85-113`
```rust
    loop {
        let init = match start_init(&given, &kept_devices, inits, ours, &mut kept) {
            Ok(init) => init,
            Err(error) => {
                println!("[keeper] could not start init: {error:?}");
                return 1;
            }
        };
        // Serve init's requests until it ends.
        let code = loop {
            match taaj::object_wait(&[init, ours]) {
                Ok(0) => break taaj::wait_any(&[init]).map_or(-1, |(_, code)| code),
                Ok(_) => serve(ours, &mut kept),
                Err(error) => {
                    println!("[keeper] cannot wait for init: {error:?}");
                    return 1;
                }
            }
        };
        let _ = taaj::close(init);
        let now = taaj::ticks();
        restarts.retain(|&at| now - at < RESTART_WINDOW);
        if restarts.len() >= RESTARTS_MAX {
            println!("[keeper] init ended (code {code}) {RESTARTS_MAX} times in a minute - giving up");
            return 1;
        }
        restarts.push(now);
        println!("[keeper] init ended (code {code}) - starting it again");
    }
```

`let code = loop { ... break value; }` uses a Rust loop as an expression: `break taaj::wait_any(...)...` leaves the loop and gives `code` its value.

**What init keeps with keeper.** On keeper's channel (protocol `abi::keeper`: KEEP, TAKE, LIST, FORGET; a name, a few bytes, handles), init keeps everything a new init must find: every channel it makes (taken back if kept, else made and kept), memory (the screen's text, each service's crash record, each service's registry channel), each device's DMA memory with its physical address and size, and each service's process. keeper's side of KEEP:

`user/src/bin/keeper.rs:199-217`
```rust
/// One request from init: KEEP or TAKE (abi::keeper).
fn serve(channel: Handle, kept: &mut Vec<Entry>) {
    let mut message = [0u8; 2 + NAME_MAX + DATA_MAX];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let Ok((n, count)) = taaj::receive(channel, &mut message, &mut handles) else { return };
    let message = &message[..n];
    let length = usize::from(message.get(1).copied().unwrap_or(0));
    let name = message.get(2..2 + length).and_then(|name| core::str::from_utf8(name).ok()).unwrap_or("");
    let data = message.get(2 + length..).unwrap_or(&[]);
    match message.first() {
        Some(&KEEP) if !name.is_empty() => {
            let handles: Vec<Kept> = handles[..count].iter().map(|&handle| (handle, taaj::rights_of(handle))).collect();
            if let Some(at) = kept.iter().position(|(kept, _, _)| kept == name) {
                for (handle, _) in kept.swap_remove(at).2 {
                    let _ = taaj::close(handle);
                }
            }
            kept.push((String::from(name), data.to_vec(), handles));
        }
```

**An init started again** finds the mark the first one left, takes everything back, and adopts every service whose process is still running:

`user/src/bin/init.rs:1295-1302`
```rust
    let keeper = Keeper { channel: taaj::startup_handle(KEEPER_AT) };
    // An init ran before this one: its services are adopted, not started.
    let recovering = keeper.take(abi::keeper::STARTED).is_some();
    if recovering {
        println!("[init] started again: taking back what the last one kept");
    } else {
        keeper.keep(abi::keeper::STARTED, &[], &[]);
    }
```

Entry 299's bugs all came from one assumption, "that init holds the last copy of things": init was not in the kernel's table of programs a launcher may start (only the kernel had started it); init lost its scheduling ceiling (a process the kernel starts gets the highest, one started by another process the default), so keeper now gives init the highest; a process handle could not be copied, so the new init adopted nothing and started every service a second time; and init's way of saying "no disk" (closing its end of a channel) stopped working because keeper's copy kept the channel open.

### Why this way

From entry 299:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who restarts init | keeper, a first process that does nothing else | init and the registry watching each other: either one ending loses what the other needs, and the registry would need launch rights it should not have |
| How a new init gets its devices | keeper keeps the kernel's messages and sends them again | The kernel sending them again: the kernel keeps nothing, by design |
| What a new init keeps using | Everything it makes, kept by name with keeper, taken back | Making new channels: every service and client holds the old ones |
| DMA | Kept with its address | Asked for again: a device may still be writing the old memory, and each device has a limit |
| Services already running | Adopted | Restarted: the shell's programs and every open file would go with them |
| Rights of keeper's copies | Found out per handle (`taaj::rights_of`) and copied with exactly those | Copying with every right: fails for a handle that lacks one. A new system call to ask: not needed |

### See it work

On TheTaaJ: `service restart init`. The boot test's `EXPECT_KEEPER` requires:

```
init is starting again
[init] asked to start again: ending, for keeper to start the next
[keeper] init ended (code 0) - starting it again
[init] started again: taking back what the last one kept
[init] adopted, still running: registry ... shell
```

then `service status shell` answers `shell running`, and `service list` and `ls` work as before.

### Read more

- [299 init started again: keeper, the first process](../docs/journal/299-services-4.md)

---

## 11. Open files and watches that outlive the file service

### The idea

Restarting a stateless service is easy. A service with **sessions** is harder: a client's open file, a watch on a directory, a network socket. If the session's channel ends inside the service, a restart cuts every client off, even though the data (the file on the disk) is still there.

The trick from section 1 applies again: if the session's channel is held by someone outside the service, it survives. The client goes on talking into it while the service is away, and the new service takes it back, together with a description of what the session meant ("an open file, read-only, at this path").

What cannot be kept this way is state that changes all the time: bytes in flight on a stream, the sequence numbers and windows of a TCP connection.

### An analogy

A cloakroom attendant who goes off sick. The tickets are still in the guests' pockets, and the cloakroom manager has a copy of the ledger saying which hook each ticket belongs to. The replacement takes over the ledger and serves the same tickets.

Where it stops: if the ledger says "hook 17" but the coat on hook 17 is gone, the ticket cannot be honoured; the guest is told.

### How TheTaaJ does it

A service may have a **hold**: a channel to init on which it leaves copies of its clients' channels, each under a name with a few bytes describing it. init keeps each with keeper, as `held.SERVICE.NAME`, so a held channel outlives the service and init too.

`user/src/hold.rs:1-14`
```rust
//! A service's hold (K146): its clients' channels, left with init, and
//! taken back when the service is started again.
//!
//! A client's open file is a channel whose receiving end is in the file
//! service. When the service ended, that end went with it, and the
//! client's file was gone - though the file was still on the disk. With
//! a hold, the service leaves a copy of each such end with init (and a
//! few bytes saying what it is), forgets it when the client is done, and
//! a service started again takes them all back and goes on serving them:
//! the client never knows.
//!
//! The hold is the startup handle right after the service's crash record
//! (K148: `grant crashes read write`, then `grant hold send receive`).
//! Its protocol is keeper's (abi::keeper), answered by init.
```

`user/src/hold.rs:42-51`
```rust
    /// Keeps copies of `handles`, and `data`, under `name`; whatever was
    /// kept under it before is let go.
    pub fn keep(&self, name: &str, data: &[u8], handles: &[Handle]) {
        let copies: Vec<Handle> = handles.iter().filter_map(|&handle| crate::duplicate(handle, crate::rights_of(handle)).ok()).collect();
        if self.request(KEEP, name, data, &copies).is_err() {
            for copy in copies {
                let _ = crate::close(copy);
            }
        }
    }
```

The file-service loop (`serve.rs`, shared by fs, tmp, dev and proc) keeps each open file or directory as `node.ID` (its kind, access, whether it was removed, its path) and each watch as `watch.KEY` (and each live query as `live.KEY`, entry 467). It keeps a node again after a rename or remove, and forgets it when the client closes it. A service started again takes them back:

`user/src/bin/common/serve.rs:695-770`
```rust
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
                // ...
            }
        }
        // ...
        if nodes_back + watches_back + lives_back + lost > 0 {
            println!("[{name}] taken back from the last one: {nodes_back} open files and directories, {watches_back} watches, {lives_back} live queries; {lost} gone");
        }
    }
```

A node whose file is gone is not restored: its channel closes and the client is told. Streams are not kept: they are bytes in flight; a client that finds one closed is told "the file service stopped before answering - if it was started again, open the file again". The first version took nodes back before the port existed, so binding them did nothing and `survive`'s read was never answered; they are taken back once the port exists (entry 300).

When init gives up on a service, it lets go of its hold, so clients find their channels closed instead of waiting for a service that will never come:

`user/src/bin/init.rs:3424-3433`
```rust
/// What a service left in its hold (K146), let go once it will not be
/// started again (given up on): its clients find their channels closed
/// - a file gone, the network gone - instead of waiting for a service
/// that will not come. (One stopped when asked keeps it: it may be
/// started again, and take it all back.)
fn let_go_of_hold(keeper: &Keeper, service: &str) {
    for held in keeper.list(&alloc::format!("held.{service}.")) {
        keeper.forget(&held);
    }
}
```

**Sockets that outlive the network service** (entry 323, K59). The network service uses the same hold:

`user/services/net.service:11-15`
```
# Its crash record (K148) - unused, but the hold is found right after
# it - and its hold (K146): where its sockets and listeners wait while
# it is started again (K59).
grant crashes read write
grant hold send receive
```

Each UDP socket and each listening port is kept; a restarted network service takes them back before its first request, and its programs never know. A TCP connection cannot go on: what was sent, acknowledged and windowed went with the old process. Its channel closes, and the client library now says what that means (in C, `ENETDOWN`). Details are in [14-networking](14-networking.md).

**Files while the disk driver is stopped as hung** (entry 328, K186). Entry 117 had once seen wrong file times and a missing file after init stopped the disk driver as hung during a big write. Entry 328 wrote the test that stops the driver on purpose in the middle of 400 timed writes: `with files killcheck times t 400 &`, then `disk stall 3`, then a check of every file and time, and a check of the disk image from the host. It found nothing wrong: group commits (answers sent only after their commit is on the disk) and the hold had changed exactly what had failed. The test now runs in `make test64` on both CPUs.

### Why this way

From entries 300 and 323:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the clients' channels wait | With init, kept with keeper | In a memory object, as the item first said: a channel cannot be written into memory, only held (300) |
| What is kept of a node | Its path, kind and access, kept again after renames | Its number, or the store's own handles: the new process has none of the old one's (300) |
| A node whose file is gone | Not restored: its channel closes | Restored onto nothing: every request would fail more strangely (300) |
| Streams | Not kept | Kept: the bytes on their way would be lost or doubled (300) |
| Who keeps it | keeper, through init | init alone: an init started again would lose every held channel (300) |
| What survives a network restart | Sockets and listeners | Connections too: their sequence numbers, windows and unacknowledged bytes would have to be kept at every segment (323) |

### See it work

On TheTaaJ: `with files survive`. The boot test's `EXPECT_SURVIVE`:

```
survive: the file service died, and was started again
[fs] taken back from the last one: N open files and directories, N watches
survive: the open file was read through the same handle: kept
survive: the watch heard of survive/new
```

For the network: `netsurvive` prints `[netsurvive] 13 checks, all passed` (`make tcp64-test`). For the stalled disk driver: `make stall64-test` and `make aarch64-stall-test`; by hand, `with files killcheck times t 50 &`, then at once `disk stall 3`, then `with files killcheck check-times t 50`, which should end with `killcheck: 50 files of t, all as written, each with its time` (entry 328).

### Read more

- [300 Open files and watches outlive the file service](../docs/journal/300-services-5.md)
- [323 Sockets that outlive the network service, and TLS 1.3](../docs/journal/323-net-8.md)
- [328 Files while the disk's driver is stopped as hung](../docs/journal/328-services-7.md)

---

## 12. The machine's settings, and an audit log

### The idea

Two common system services:

- **A settings store**: one place for machine-wide values (time zone, keyboard layout), readable by many, changeable by few, and able to tell interested programs when a value changes (a **watch**), instead of every reader polling.
- **An audit log**: a record of what was done with power (services stopped, the machine switched off, programs given authority). An audit log is only worth something if not everyone can write it: "a log anyone can write proves nothing". And the act of logging must never block the thing being logged.

### An analogy

A notice board in the staff room (settings): everyone can read it; only the office manager pins notices; people who care can ask to be told when a notice changes. And a sealed ledger at the front desk (audit), where only the manager and the porter write, and anyone with the reading key can look.

Where it stops: a ledger that is full simply gets a new page. Here, if auditd cannot keep up, a record is lost rather than init waiting: the supervisor must never hang on a log.

### How TheTaaJ does it

Both are services described in files, watched by init with the plain `PING`. The settings service has three channels: one to read and watch, one to change, and one to change the guarded settings too:

`user/services/settingsd.service:1-18`
```
# The machine's settings (K150): kept in /etc/settings, and told to
# whoever watches when one changes. "settings" reads and watches;
# "settings.change" changes them too - all but the guarded ones;
# "settings.admin" changes the guarded ones too (settings-guard-1:
# ssh.admins, which lets administrators log in over SSH). The terminal
# and the display hold settings.change and read untrusted input all the
# time, so a broken one must not reach those: only the shell holds
# settings.admin, and gives it on only in an administrator's session.
# Its grant is the 4th (startup handle 3), after the files.
grant settings.in receive
grant settings.change.in receive
grant files.out send
grant settings.admin.in receive
serves settings settings.out send
serves settings.change settings.change.out send
serves settings.admin settings.admin.out send
watch settings.out ping 200
```

Settings are `name=value` lines in `/etc/settings`. The `setting` program's manifest gives it "settings.change" under the name "settings" (`uses settings from settings.change`), and "settings.admin" (`uses settings.admin`), which it uses when it has it.

**Guarded settings** (settings-guard-1). A change to a name under `servicefile::settings::GUARDED_PREFIXES` - today only `ssh.`, for `ssh.admins` (whether administrators may log in over SSH, read by logind) - is refused on "settings.change" with the text `guarded: changed in an administrator's session only (settings.admin)`, and taken only on "settings.admin". "settings.change" is held by the terminal and the display, which read untrusted input all day (escape sequences, client windows), and by the `settings`, `volume` and `setting` programs; "settings.admin" only by the shell, which gives it on only where it gives every name: the machine's own shell and an administrator's session. Neither a user's session (`USER_NAMES`) nor an SSH session (`REMOTE_NAMES`) gets it - a const assertion checks both lists against `taaj::session::ADMIN_ONLY`. On settings.change, `setting set ssh.admins yes` says `setting: ssh.admins can be changed only in an administrator's session`.

The audit log's writing channel, "audit.in", is held only by init and the registry; reading needs "audit", given only to the `audit` program:

`user/services/auditd.service:1-7`
```
# The audit log (K113): what init and the registry do with their power,
# numbered and kept in /var/log/audit. Readable only on "audit".
grant audit.in receive
grant audit.look.in receive
grant files.out send
serves audit audit.look.out send
watch audit.look.out ping 200
```

init records: a service stopped or started when asked, init started again and what it adopted, switching off or resetting, a service its watchdog stopped, a service it gave up on (the `audit(...)` calls in the init snippets of sections 1, 2 and 7). The registry records every set of names it gives a program:

`user/src/bin/registry.rs:152-158`
```rust
                    // And the audit log (K113): who was given what.
                    let audit = AUDIT.load(core::sync::atomic::Ordering::Relaxed);
                    if audit != 0 {
                        let mut record = alloc::vec![abi::audit::RECORD];
                        record.extend_from_slice(alloc::format!("registry: {} gave {label}:{line}", table.label(index)).as_bytes());
                        let _ = taaj::send(audit, &record, &[]);
                    }
```

`let _ = taaj::send(...)` ignores the result: if the queue is full, the record is lost, and the registry does not wait. auditd numbers each record, keeps the newest 512 in memory, and appends each to `/var/log/audit` with the time of day. It reads its requests through the code generated from `idl/audit.idl` ([07-ipc-and-capabilities](07-ipc-and-capabilities.md), section 18).

### Why this way

From entry 301:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where settings are kept | A file, `name=value` lines | A database, or a file per setting: a few dozen short values |
| Who may change them | Whoever holds "settings.change" (by manifest); the guarded ones (`ssh.`) only on "settings.admin" (settings-guard-1) | Anyone with "settings": every program could change the time zone. One channel for all: a broken terminal could let administrators in over SSH |
| Telling | A watcher's own channel, per prefix | Polling: every reader would ask again and again |
| What is audited | What init and the registry do with power | Every spawn: the shell's every `ls` would bury the rest |
| Who writes the log | Only init and the registry | Any service: a log anyone can write proves nothing |
| A full log | The record lost | Waiting: the supervisor must never hang on a log |

### See it work

On TheTaaJ; the lines are the boot test's `EXPECT_SETTINGS`:

| Type | You should see |
|---|---|
| `setting set time.zone utc` | `setting: time.zone=utc`, and `[settings] time.zone=utc` in the log |
| `setting get time.zone` | `utc` |
| `setting list time` | `time.zone=utc` |
| `service stop dev`, `service start dev`, then `audit` | numbered records, among them `N TICKS init: stopped dev, when asked` and `N TICKS registry: shell gave setting: settings=settings.change settings.admin` |

### Read more

- [301 The machine's settings, and an audit log](../docs/journal/301-services-6.md)
- [The guarded settings: settings.admin](../docs/journal/1178-settings-guard-1.md)

---

## 13. The kernel's log behind a right

### The idea

A kernel's debug log (the serial console, the system log) is trusted by people reading it: a line that looks like the kernel's is believed. If any process may write it, a program can fill it, or write lines that look like the kernel's own. So writing it is itself a privilege. Where a privilege is not an object (there is no "log object" to hold a handle to), it can be a **right given at start**: a flag on the process, passed down only by a parent that has it.

### An analogy

The right to make announcements on a ship's loudspeaker. The captain has it, and may give it to officers; an officer can pass it to a crew member only if the officer has it. A passenger can never get it from another passenger.

Where it stops: on a ship, the right is known by face. Here it is a bit in the kernel's record of the process, set once when the process starts.

### How TheTaaJ does it

`DEBUG_WRITE` is refused unless the process may log:

`kernel/kernel64/src/syscall.rs:204-213`
```rust
fn debug_write(pointer: u64, length: u64) -> Result<u64, Error> {
    // Behind a right (K111): whoever was not given it cannot fill the
    // console or the system log. (0 bytes: the way to ask whether one
    // may.)
    if !process::current().is_some_and(|process| process.may_log()) {
        return Err(Error::AccessDenied);
    }
    if length > abi::DEBUG_WRITE_MAX {
        return Err(Error::InvalidArgument);
    }
```

The right is decided when a process starts. A process the kernel starts (keeper, the self-test programs) may log; any other only if its starter may *and* asked for it to be passed on with the `startup::LOG` flag:

`kernel/kernel64/src/process.rs:1521-1529`
```rust
pub fn start(loaded: &Loaded, handles: Vec<(Object, Rights)>, argument: u64) -> ThreadId {
    let process = &loaded.process;
    // The kernel's log (K111): a process the kernel starts may write it;
    // one a process starts, if that one may and passed it on.
    let may_log = match current() {
        None => true,
        Some(starter) => starter.may_log() && argument & abi::startup::LOG != 0,
    };
    process.may_log.store(may_log, Ordering::Relaxed);
```

keeper passes it to init:

`user/src/bin/keeper.rs:181-187`
```rust
    // With the right to write the kernel's log (K111), which init passes
    // on to the services.
    let init = taaj::spawn(given[0].0, "init", &handles, abi::startup::LOG).inspect_err(|_| {
        for &(handle, _) in &handles {
            let _ = taaj::close(handle);
        }
    })?;
```

init passes it to every service and helper. The shell asks init to pass it to the programs it runs (the window programs say what they do in the log, and the tests read it). libc's `posix_spawn` and `taaj::start` pass it on only if the program asking has it. The first boot with this change refused every program the shell ran ("error: unknown request"): `Run::decode` read only the old bits of the request's kind byte, and the shell now set LOG there (entry 302).

### Why this way

From entry 302:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The form | A right given at start | A handle: a ninth startup handle, and the display is started with all eight already |
| Who keeps it | Every service, and every program the shell runs | Only the services: the window programs say what they do there, and the user's tests read it |

### See it work

On TheTaaJ: `with programs logcheck`. The boot test's `EXPECT_LOGRIGHT`:

```
logcheck: may write the kernel log: yes
logcheck: the child may write the kernel log: no; its write refused: yes
```

### Read more

- [302 The kernel's log behind a right, and one copy per message](../docs/journal/302-ipc-4.md)

---

## 14. A request that kills a service, refused

### The idea

Restarting a service and keeping its request queue (section 1) has a dark side: a **poisoned request**. If one particular request makes the service crash or hang, the new process finds it in the queue (or the client sends it again) and dies the same way, and the next, until the supervisor gives up on the service for *everyone*. One bad request takes down a service for all clients.

The cure is to remember which request was being served when the service died, somewhere the death does not erase, and to refuse that request after it has killed the service a set number of times. Only the service knows which request it was serving, and only until it dies; so it must write that down *before* serving each request, in memory that outlives it.

### An analogy

A vending machine that jams whenever someone inserts a particular bent coin. After the second jam, the repair person puts up a note: "this coin is not accepted". The person with the bent coin is turned away; everyone else gets their snacks.

Where it stops: the note recognises the coin by its exact bytes. A slightly different request is a different "coin".

### How TheTaaJ does it

Each file service (fs, tmp, dev, proc) has `grant crashes read write` in its file: a page of memory init makes once and keeps, given to every process started as that service. The record is plain words: a mark, the request being served (0 for none), then 31 (hash, deaths) pairs. A request's hash is FNV-1a over its bytes.

`servicefile/src/crashes.rs:91-114`
```rust
    /// Before a request is served: Err(deaths) if it is to be refused,
    /// else Ok, and it is the request being served until `end`.
    pub fn begin(&mut self, request: &[u8]) -> Result<(), u64> {
        let hash = hash(request);
        let deaths = self.deaths(hash);
        if deaths >= REFUSED_AFTER {
            return Err(deaths);
        }
        self.store(1, hash);
        Ok(())
    }

    /// The request was served: the service lived.
    pub fn end(&mut self) {
        self.store(1, 0);
    }

    /// A word written to the memory now, not later: the process may die
    /// in the next instruction, and what it wrote must be there.
    fn store(&mut self, at: usize, value: u64) {
        // SAFETY: a valid, aligned, exclusively borrowed word of the
        // record.
        unsafe { core::ptr::write_volatile(&mut self.words[at], value) };
    }
```

`write_volatile` tells the compiler that this write must really happen, now, and may not be delayed or removed: the process may die on the next instruction. `REFUSED_AFTER` is 2. When a new process opens the record and finds a hash still in the "being served" word, its predecessor died serving that request, and the death is counted.

The file-service loop checks before serving:

`user/src/bin/common/serve.rs:1157-1171`
```rust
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
```

and clears the record after:

`user/src/bin/common/serve.rs:1070-1073`
```rust
    // Served, and the service lived: no request in the record (K148).
    if let Some(crashes) = service.crashes.as_mut() {
        crashes.end();
    }
```

A refused request gets the file protocol's `Status::Poisoned` (libc turns it into `EIO`). A hang counts too: a request the watchdog had to end the service over is a death, since "a request that hangs a service is as poisonous as one that crashes it". The record is in memory, so a reboot forgets it, which entry 297 calls right "for a bug a fix may have removed".

To test it there is a `CRASH` request in the file protocol, checked like `STALL`, only on channels that may change files.

### Why this way

From entry 297:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the record lives | A page init makes per service and keeps across its restarts | In init: init cannot see which request a service was serving. In the kernel, a message not taken until answered: a change to every channel for one use |
| How the service finds its page | The one page of memory among its startup handles | A fixed place: fs has a names channel and tmp (the same program) does not |
| How a request is known again | A hash of its bytes (FNV-1a, 64 bits) | The client: the same request from another client is just as fatal. A cryptographic hash: no attacker gains by a collision except one refused request |
| Refused after | Two deaths | One: a crash for another reason while the request was in hand would refuse a good request |
| Which services | Those on serve.rs (fs, tmp, dev, proc) | All: each other service has a loop of its own; the record is a crate any of them can take up |
| Hung, not crashed | Counted too | Not counted: a request that hangs a service is as poisonous as one that crashes it |

### See it work

On TheTaaJ: `with files poisoned` (an ordinary program gets no names, hence `with files`). The boot test's `EXPECT_POISON`:

```
poisoned: 1: the file service died serving it
poisoned: 2: the file service died serving it
[fs] the last one died serving a request (HASH): 2 times now: refused from now on
[fs] a request it died serving 2 times: refused
poisoned: 3: refused - the file service died serving this request twice before: it is refused
poisoned: the file service is there
```

Host: `cd servicefile && cargo test` runs `a_request_that_died_twice_with_the_service_is_refused`.

### Read more

- [297 Every service watched, and a request that kills one refused](../docs/journal/297-services-2.md)

---

## Summary

- init starts every service with duplicates of its handles and keeps the originals, including both ends of every client channel. When a service ends, init starts it again on the same channels, and clients see nothing. More than 5 ends in 30 s (or what the service's file says) and init gives up.
- The watchdog pings each service that answers requests once a second, through the same door clients use, and kills one that does not answer within its patience; the normal restart path does the rest. init never waits on an answer.
- Two timing rules: a client's patience (10 s) is longer than detection plus restart; a service that depends on another has more patience than the other's replacement takes.
- Services that answer nobody (the display, keyboard drivers) get a ping channel answered by their own work loop, at the top of every turn. The registry, `/tmp`, `/dev` and `/proc` are watched too.
- State that must survive lives outside the service: on the disk, in channels init holds, in memory init owns. What a dead process left is adopted only after a check.
- Each service is a file in `user/services/`; `init.conf` gives the start order. The files are built into init and checked by host tests. Shutdown stops services in the reverse order, after their `finish` steps.
- `service list|status|stop|start|restart` works through "init.services", which only the `service` program is given. The registry, the shell and power cannot be stopped.
- Each program that is given anything has a manifest in `user/manifests/`, built into the shell. Switching off is asked only on "init.power", which the shell keeps.
- keeper, the first process, keeps the kernel's handles and everything init makes, starts init, and restarts it up to five times a minute. A new init adopts the running services. If keeper ends, the kernel stops with the reason.
- A service's hold keeps its clients' channels (open files, watches, sockets, listeners) with keeper, so they outlive the service. Streams and TCP connections do not survive.
- Settings live in `/etc/settings` behind "settings" and "settings.change". The audit log records what init and the registry do with power; only they can write it, and a full log loses a record rather than blocking.
- Writing the kernel's log is a right given at start and passed down only by a process that has it.
- A file service records the hash of each request before serving it, in a page init keeps; a request that has killed the service twice is refused with `Poisoned`, and the service stays up for everyone else.

## Glossary

- **Adopt (state):** take over state left by a dead process only after checking exactly what the code relies on.
- **Adopt (services):** what a restarted init does with services still running: keep them instead of starting them again.
- **Audit log:** auditd's numbered record of what init and the registry did with power, in `/var/log/audit`.
- **Crash record:** a page init keeps per file service, holding the hash of the request being served and how often each request killed the service.
- **Essential process:** the one process whose end stops the kernel; today keeper.
- **Fact:** something init finds at boot (a disk, a framebuffer, PS/2...) that a service file can depend on with `when`, `unless`, `if`.
- **Finish step:** what is done before a service is stopped at shutdown: wait until between requests, or tell the disk driver to shut down.
- **Hold:** a service's channel to init on which it keeps copies of its clients' channels, to take back after a restart.
- **init:** the supervisor: starts the services from their files, restarts them, runs the watchdog, and starts programs for the shell.
- **init.conf:** the file that gives the services' start order and the names init serves itself.
- **keeper:** the first process; keeps the kernel's handles and init's state, and restarts init.
- **Launcher:** the capability to start programs; only keeper and init hold one.
- **Manifest:** `user/manifests/NAME.manifest`, the names a program on the disk is given.
- **Patience:** how long the watchdog waits for a ping's answer, in ticks, set per service in its file.
- **Ping:** a request that changes nothing, sent by the watchdog to check a service's loop is turning.
- **Ping channel:** a channel of its own for pings, for services that answer no other requests.
- **Poisoned request:** a request that crashes or hangs the service each time it is served.
- **Restart intensity:** the limit on restarts in a time window, after which a supervisor gives up.
- **Service:** a long-running program started and supervised by init, described in `user/services/NAME.service`.
- **Service file:** the description of one service: its program, grants, names, watch, priority, restarts and finish steps.
- **Settings service:** settingsd, keeping `name=value` lines in `/etc/settings`, with watches per prefix.
- **Supervision tree:** supervisors that watch and restart their children by a policy; in TheTaaJ, keeper over init over the services.
- **Watchdog:** init's periodic check that each watched service still answers, and its replacement of one that does not.
