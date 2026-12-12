# 01. Overview

This chapter says what TheTaaJ is, why it is built the way it is, and how its parts fit together. It covers the idea of a microkernel and how it differs from a monolithic kernel, capabilities, services that talk over channels, the native API with POSIX on top, the ten goals every design is judged by, the repositories and the source tree, the eras of the roadmap, and one request followed all the way through the system: `cat notes`, from the key press to the text on the screen. Nothing here needs another chapter first. Every later chapter takes one of these topics and goes deep; the first stop after this one is [Booting](02-booting.md), which explains how the machine gets from power-on to the kernel's first line.

---

## 1. What TheTaaJ is, and why

### The idea

An **operating system** (OS) is the software that sits between the hardware and the programs a person runs. It does three jobs:

- **It shares the machine.** Many programs run at once on a few CPUs and one memory. The OS decides who runs when (scheduling), who owns which memory (memory management), and who may use which device.
- **It hides the hardware.** A program says "read this file". It does not say "send command 0x25 to the SATA controller at port 3". The OS turns the first into the second.
- **It protects programs from each other.** A bug in one program must not crash another, and a hostile program must not read another's secrets.

The part of the OS that runs with the CPU's full privileges is the **kernel**. On x86_64 the CPU has privilege levels called **rings**: ring 0 can do anything (change page tables, talk to devices, turn interrupts off); ring 3 can only compute and ask ring 0 for help. Kernel code runs in ring 0. Ordinary programs run in ring 3, in **user space**. A program asks the kernel for something through a **system call**: a special instruction (`syscall` on x86_64) that jumps into the kernel at an address the kernel chose, so a program can enter ring 0 only through a door the kernel controls.

A **hobby OS** is one built by a person to learn, not by a company to sell. It does not have to be compatible with anything, so it can try designs a commercial system cannot afford to change to.

### An analogy

An OS is like the management of a large office building. Tenants (programs) rent rooms (memory), book meeting rooms by the hour (CPU time) and use shared equipment (printers, the mail room) through the front desk. The building manager (the kernel) holds the master keys and is the only one allowed into the electrical room. The analogy breaks in one important place: in a real building, tenants can talk to each other in the corridor freely. In an OS, two programs can only talk if the kernel connects them. There is no corridor the kernel does not own.

### How TheTaaJ does it

TheTaaJ started as a 32-bit x86 microkernel in C, tagged `v0.1-x86-32`. It had its own two-stage bootloader, threads and paging, three kinds of IPC, capabilities with badges, a registry server for names, an `init` supervisor, user-space disk drivers and two file systems (FAT32 and TaajFS). Journal entry 001 then wrote down what it should become and rebuilt the base:

- **64-bit only**, on **x86_64 first, then AArch64**, with every CPU that has an MMU as the long-term aim.
- **Its own bootloader**, for **BIOS and UEFI**, handing the kernel one structure, `TaajBootInfo`, so the kernel never knows how it was booted (chapter [02](02-booting.md)).
- **The kernel rewritten in Rust**, because the 64-bit port was a new kernel anyway, and Rust rules out use-after-free, buffer overflows and data races at compile time.
- **Clang/LLVM instead of GCC**, so one compiler targets every architecture and rustc (also LLVM) links with C and C++ cleanly.
- **A native capability API, with POSIX on top** in user space (section 5).

The old C kernel is still in the TheKernel repository as the reference design. The 64-bit kernel lives in `kernel/kernel64/`; its `src/` holds about 40,000 lines of Rust, comments included.

The design rule from the first entry still holds, and the kernel's own interrupt code says it in its first lines:

`kernel/kernel64/src/interrupts.rs:1-6`
```rust
//! What interrupts do, independent of the hardware that raises them.
//!
//! Handlers here run with interrupts disabled, on whatever stack was
//! interrupted, so they do the minimum: count a tick, or note that a
//! device interrupted and wake its driver. Device drivers run in user
//! mode; the kernel never touches their hardware.
```

A note on Rust syntax: `//!` starts a documentation comment for the file (the "module") it is in; `///` documents the item below it. Both are ordinary comments to the compiler, but `cargo doc` turns them into documentation.

### Why this way

From entry 001's decisions:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Word size | 64-bit only | Keeping 32-bit: one set of assumptions in every data structure is simpler, and every machine worth running on is 64-bit |
| Architectures | x86_64, then AArch64, then RISC-V and others | An "x86 OS": a microkernel is the easiest kind of OS to port, because the CPU-specific part is small |
| Bootloader | Its own, for BIOS and UEFI | An existing one (GRUB, Limine): the boot process is exactly what the project wants to understand |
| Kernel language | Rust | C: cannot rule out memory bugs and data races, which matter more once the kernel runs on several cores |
| Compiler | Clang + LLD with rustc | GCC: needs a separate cross compiler per architecture, and a different backend from rustc |
| Native API | Capability-based, POSIX in user space | Pure POSIX drags the design toward `fork` and a global descriptor table; pure native means every program is written from scratch |

### See it work

On the host, `make run64` builds everything and boots TheTaaJ in QEMU from BIOS (on four CPUs with 512 MiB, according to `docs/using-taaj.md`). The QEMU window is the screen; the terminal `make` ran in shows the serial log. Near the top of the log the kernel prints:

| Line | Meaning |
|---|---|
| `Hello from TheTaaJ!` | The kernel reached Rust code, and the serial console works |
| `  loader         TheTaaJBoot (BIOS)` | The boot info came from the BIOS loader |

`make run64-uefi` boots the same image by UEFI, and `make run-aarch64` boots the AArch64 build (emulated, so slower). `poweroff` typed at TheTaaJ's shell stops the services and switches the machine off.

### Read more

- [001 Vision and architecture](../docs/journal/001-vision-and-architecture.md)
- [002 The 64-bit Rust kernel](../docs/journal/002-the-64-bit-rust-kernel.md)

---

## 2. Microkernel and monolithic kernel

### The idea

The big question in kernel design is **how much code runs in ring 0**.

- A **monolithic kernel** puts almost everything there: the scheduler, memory management, every file system, the network stack, every device driver. Linux and the BSDs are monolithic (Linux can load modules at run time, but they run in ring 0 too). A call from the file system to the disk driver is an ordinary function call: fast and simple. The cost is that a bug anywhere in that huge body of code (Linux has many millions of lines, most of them drivers) can crash or compromise the whole machine.
- A **microkernel** keeps in ring 0 only what cannot be anywhere else: address spaces, threads and their scheduling, a way for processes to talk (**IPC**, inter-process communication), and a way to grant access to things. File systems, drivers and network stacks are ordinary processes in ring 3, called **servers** or **services**. seL4, QNX, MINIX 3 and Fuchsia's Zircon are microkernels. A bug in a driver crashes one process, which can be restarted. The cost is that what was a function call becomes a message between processes: a system call to send, a switch to another process, and a reply.
- Between them sit **hybrid** kernels (Windows NT, macOS's XNU), which started as microkernels and moved servers back into ring 0 for speed.

The distinction is often summed up as **mechanism versus policy**. Mechanism is "how": how to switch threads, how to map a page, how to move a message. Policy is "what" and "who": which file a name means, which program may use the network, what to do when memory runs out. A microkernel tries to hold only mechanism.

### An analogy

A monolithic kernel is a restaurant where the chef does everything: takes orders, cooks, washes up, does the accounts. Nothing is lost in hand-offs, but if the chef cuts a hand, the restaurant closes. A microkernel is a restaurant where the head waiter only passes order slips between the tables and separate cooks, each at their own station; if the pastry cook falls ill, a replacement steps in and the other tables never notice. The analogy is weak on cost: in a restaurant the slips are cheap, while in a computer each hand-off costs real time (two context switches and copies), which is why TheTaaJ measures IPC speed (Era 13).

### How TheTaaJ does it

TheTaaJ is a microkernel, and calls itself a **pure** one. The first of its ten goals says what may and may not be in the kernel:

`docs/who-does-what.md:23`
```
| **A pure microkernel** | The kernel holds only generic mechanisms: handles and their rights, channels, memory objects, threads, interrupts, waiting (and later a generic pager). Files, paths, mount tables, a page cache, file permissions, network protocols and drivers live in user-space services and libraries. If an item seems to need one of them in the kernel, the item is redesigned; the kernel does not grow |
```

The layers, from the bottom (after the diagram in entry 001):

```
  +--------------------------------------------------------------+
  |  programs: shell, ls, cat, edit, clang, rustc ...     ring 3 |
  +--------------------------------------------------------------+
  |  services: init, registry, fs, net, display, term,     ring 3|
  |  drivers: blk, ahci, nvme, kbd, usb, e1000 ...               |
  +====================== system calls ==========================+
  |  kernel core (portable Rust): scheduler, IPC,          ring 0|
  |  capabilities, virtual memory                                |
  |  arch/x86_64, arch/aarch64: entry, traps, page tables, timers|
  +--------------------------------------------------------------+
  |  bootloaders: BIOS (stage1, stage2), UEFI x86_64, UEFI AArch64|
  +--------------------------------------------------------------+
```

The same stack today, with the names you will find in the source tree (`user/src/bin`, the top-level crates and `kernel/kernel64/src`):

```
 APPLICATIONS (ring 3 / EL0)
   desktop   wm  fileman  edit  term  calc  view  settings  play  record
   tools     shell  cat  ls  cp  mv  rm  mkdir  wc  top  ping  tlsget
   ports     tcc  clang  rustc  httpd  your C and C++ programs
 ----------------------------------------------------------------------
 LIBRARIES (linked into each program)
   system    libc (POSIX)  libc++  Rust std  user  librt
   graphics  gui  gfx  ttf  image  fonts
   other     net  tls  crypto  lineedit  script  idl/protocols
 ----------------------------------------------------------------------
 SERVICES (long-lived programs, restarted by keeper)
   core      keeper/init  registry  service  proc  dev
   data      fs (TaajFS, FAT)  swapd  settingsd  keyring
   system    net  display  logd  auditd  notify  mixer  keyd  timesync
             btd (Bluetooth host)
 ----------------------------------------------------------------------
 DRIVERS (user space, one process each)
   storage   blk (virtio)  ahci  nvme  usbstorage
   devices   usb  usbhid  usbbt  hid  kbd  e1000  nic  gpu  audio (hda)
             serial  power
 ======================  user / kernel boundary  ======================
 MICROKERNEL (ring 0 / EL1, kernel/kernel64)
   run       threads  sched  smp  futex  signals  alarms  clock
   memory    mm  paging  memory_object  regions  tlb  reclaim  pressure
   ipc       channel  ipc  cap  queue  policy
   programs  process  elf  syscall  spaces  account
   hardware  interrupts  devices  pci  iommu/vtd  acpi  mmio_devices
   insight   logring  tracing  crashreport  gdbstub  selftest
 ----------------------------------------------------------------------
 ARCH        x86_64  |  aarch64 (gic, psci, devicetree)
 BOOT        TheBootloader: BIOS, UEFI, Secure Boot -> TaajBootInfo
 HARDWARE    QEMU  |  VMware  |  a real PC  |  AArch64 virt
```

Every line between two bands is crossed by a message on a channel, never by a direct call. One `read()` by `cat`, for example, goes down and back up like this:

```
 cat --read()--> libc --message--> [kernel: check the handle's rights]
     --> fs --message--> blk --MMIO and DMA--> the disk
 the disk --interrupt--> kernel --wakes--> blk --reply--> fs --reply--> cat
```

Bulk data does not travel in the messages: a large read or a frame of pixels goes through a memory object that both sides map (`READ_INTO` and `WRITE_FROM` for files, a shared frame for a window), instead of being copied through the kernel in messages.

A device driver is a normal program. The kernel hands it its device's registers, its DMA memory and its interrupt as handles, and when the device interrupts, the kernel only wakes the driver (the snippet in section 1). The keyboard driver `kbd`, for example, waits for its interrupt with a system call and reads I/O port 0x60 itself, in ring 3, because the kernel gave it the right to use exactly that port.

There is also a "before merging" check that every change goes through. From `docs/who-does-what.md`, it says that nothing new in the kernel may know about files, paths, mounts, protocols or devices, and that anything added must be a generic mechanism whose journal entry says why it could not live in user space.

Entry 112 tested this rule on the hardest case, a **VFS** (virtual file system, the layer that joins several file systems into one tree). In Linux the VFS and the mount table are in the kernel, because that is where access is decided. In TheTaaJ, access is decided by capabilities, so the mount table can live in each process (in libc), and an open file is a channel to the service that owns it. The kernel stays out.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Kernel kind | Pure microkernel | Monolithic: a driver bug would be a crashed machine, against the Reliable and Secure goals |
| VFS (entry 112) | No central VFS server; an open file is a handle to its service; the mount table in each process's libc | A VFS in the kernel (Linux), or one VFS server (MINIX 3, the Hurd): an extra hop on every request, and one process whose crash takes every file away |
| Speed | Accepted cost of a message per operation, then measured and reduced in Era 13 | Moving servers back into the kernel (the hybrid path) |
| Device discovery | Today the kernel still decides which devices exist (`offered()` in `devices.rs`), named a flaw in entry 112 | Era 15's device manager moves that policy to user space, as Zircon does |

### See it work

At TheTaaJ's shell (after `make run64`), the boot test types these and checks the answers (`kernel/kernel64/scripts/check-boot.sh` and `EXPECT_SHELL` in the `Makefile`):

| Type | You should see |
|---|---|
| `ps` | A table with `PID  NAME`, and `init` among the running processes |
| F12 (the key) | The keyboard driver reads address 0 on purpose; the log says `[kbd] F12: simulating a driver bug - reading address 0`, and then `[init] kbd ended ... restarting it` |
| any key after that | It still works: init started a new `kbd` with the same channels |

The F12 crash is the microkernel argument in one key: a driver fault that would be a kernel panic in a monolithic system is one process ending and being replaced.

### Read more

- [001 Vision and architecture](../docs/journal/001-vision-and-architecture.md)
- [112 New eras](../docs/journal/112-new-eras.md): the reviews, and "A VFS with the kernel left out"

---

## 3. Capabilities and handles

### The idea

Every OS has to answer: **may this program do this to that object?** There are two broad answers.

- **Access control lists (ACLs).** Each object keeps a list of who may do what ("user alice may read `/etc/passwd`"). When a program asks, the OS checks the program's identity (its user ID) against the list. Unix permission bits and Windows ACLs work this way. The problem is **ambient authority**: a program carries all the power of the user who ran it. A text editor run by you may delete all your files, because you may.
- **Capabilities.** A capability is an unforgeable token that both **names** an object and **grants** some rights to it. A program can only touch objects it holds a capability for, and only with the rights that capability carries. No identity is checked. Power is passed explicitly, by giving someone a capability. This makes **least privilege** (also called least authority: give each part only what it needs) the natural state rather than extra work.

In an OS, a capability is usually held by the kernel in a per-process table; the program sees only a small number, a **handle** (like a file descriptor in Unix), that indexes its own table. The number means nothing in another process, so it cannot be forged by guessing.

A capability carries a set of **rights**. A key property is **attenuation**: when a capability is copied or passed on, its rights may be narrowed but never widened.

### An analogy

ACLs are a guest list at a door: the guard checks your name. Capabilities are door keys: whoever holds the key gets in, and nobody checks names. You can cut a copy of your key for a friend, and you can cut one that only opens the front door, not the back. You cannot cut a key for a door you never had a key to. Where it stops being accurate: a real key can be copied by anyone with a key-cutting machine, while a capability can only be duplicated through the kernel, which checks the DUPLICATE right and never widens the rights.

### How TheTaaJ does it

The kernel's interface is one crate, `abi`, shared by the kernel and every program. Its header says what a handle is:

`kernel/abi/src/lib.rs:16-28`
```rust
//! This is the native interface, deliberately small. The POSIX layer will
//! sit on top of it, in user space.
//!
//! Capabilities: a process reaches kernel objects only through handles -
//! small numbers naming entries in its own handle table, each with a set
//! of `rights`. A handle is meaningful only to the process holding it;
//! the same number in another process names something else, or nothing.
//! Handles are passed between processes by sending them in messages.
//!
//! A program starts with the handles its parent gave it - its startup
//! handles - and nothing else. They are numbered 1, 2, ... n, in the
//! order the parent listed them, with n in RDI. By convention handle 1
//! is the bootstrap channel, when there is one.
```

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

Rust notes: `pub mod rights { ... }` makes a **module**, a named group of items; code elsewhere writes `abi::rights::SEND`. `pub const SEND: u32 = 1 << 0;` is a compile-time constant of type `u32` (an unsigned 32-bit integer); `1 << 3` is 1 shifted left three bits, 8. Rights combine with `|` (bitwise or).

The kinds of objects a handle can name are few, which is what keeps the kernel small: channels, memory objects, processes, interrupt lines, I/O port ranges, and a few special ones (the **launcher**, which is the right to start programs, and the **system** handle, the right to look at memory and processes).

What the capability model buys in practice shows in how a program is described. Each service has a file listing exactly what init hands it. This is the PS/2 keyboard driver's:

`user/services/kbd.service:1-12`
```
# The PS/2 keyboard's driver - the mouse's too, so it may send to the
# display.
when ps2
unless serial-terminal
grant interrupt receive
grant input.first none
grant input.second none
grant keys.out send
grant kbd.ping.rx receive
grant display.tx send
watch kbd.ping.tx ping 200
priority interactive
```

`kbd` gets its interrupt with RECEIVE only (it may wait on it, nothing more), its two I/O ports with no rights beyond using them (`none`: it cannot pass them on or copy them), and two channels it may only send on. It cannot open a file, reach the network or start a program, because it was handed nothing for those.

A program started from the shell gets what its **manifest** says. `cat` only reads files, so it gets the read-only channel to the file service:

`user/manifests/cat.manifest:1-7`
```
# cat: its whole job is files, and it only reads them: the channel that
# cannot change anything.
uses files from files.look
uses tmp from tmp.look
uses mnt from mnt.look
uses dev
uses proc
```

The file service tells reading from writing by **which channel** a request came in on, not by who sent it (entry 022: "a permission can be a place"). `files` is its read-write channel and `files.look` its read-only one.

There are no user IDs in the kernel at all. Entry 112 plans users as capability sets: a login service hands a session its home directory and its allowed services; the kernel never checks a uid.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Access model | Capabilities (handles with rights) | ACLs and user IDs: ambient authority, and a policy the kernel would have to know |
| Read-only files (entry 022) | A second channel; which channel a client holds is its permission | A flag in the request ("I am read-only"): a cheating client leaves it out. A table of clients: channels are anonymous on purpose |
| Narrowing | Rights only shrink on duplicate and transfer | Widening on request: one bug would be a privilege escalation |
| Ending processes | Only the holder of a process handle with KILL; no kill by process number | Unix's `kill PID`: any program could end any other of the same user (entry 112's security review) |
| Users (planned, entry 112) | A user is a set of capabilities | User IDs checked by the kernel: keeps policy out of the kernel and makes a user the same kind of thing as everything else |

### See it work

At TheTaaJ's shell (from the boot test's `EXPECT_NAMES`, `EXPECT_GIVEN` in the `Makefile`):

| Type | You should see |
|---|---|
| `services` | The names the shell may ask the registry for: `keys display init system files files.look tmp ...` |
| `services disk` | `disk: no such service - for the shell` (and in the log `[registry] shell asked for "disk": it is not in its namespace`): the disk's writing channel is the file service's alone |
| `tools/given` (a test program that reports what it was handed; it has no manifest) | `given: the screen, no files`: a program granted nothing has nothing |
| `with readonly write saved lost` | `write: saved: the files are read-only here` |

### Read more

- [022 Read-only files, a stalled service, and a kernel too big to boot](../docs/journal/022-read-only-files-a-stalled-service-and-a-kernel-too-big-to-boot.md)
- [110 The IPC items](../docs/journal/110-ipc-items.md)
- [112 New eras](../docs/journal/112-new-eras.md): "What the security review found"
- Deeper: [IPC and capabilities](07-ipc-and-capabilities.md), [Security](16-security.md)

---

## 4. Services behind channels

### The idea

If drivers and file systems are separate processes, they need a way to talk. The usual microkernel answer is **message passing**: one process sends a small block of bytes to another through a kernel object, and the kernel copies it across address spaces. The common pattern on top is **request and reply** (a remote procedure call): a client sends a request and waits; the server receives it, does the work, and sends a reply.

Three more pieces make a system of services work:

- **Naming.** A client has to find the service. Something must map a name ("files") to a way of reaching it. In a microkernel this is usually itself a service, not the kernel.
- **Bulk data.** Copying megabytes through small messages is slow, so a second mechanism shares memory between processes: a **memory object** that two processes can map.
- **Supervision.** When a service crashes, something must notice and start it again, and its clients must find out rather than wait forever.

### An analogy

Services behind channels are like departments in a company that only communicate by internal mail. Each department has a mail slot (a channel). A request goes in an envelope with a return envelope inside, already addressed (a reply channel). The company directory (the registry) tells you which slot is the accounts department, but each employee is given a directory with only the departments they are allowed to contact. A manager (init) walks the floors and replaces anyone who has collapsed. The analogy stops at the envelope: in TheTaaJ the "return envelope" is a fresh channel end that travels inside the message, and when the server drops it, the client is told at once (`PeerClosed`), which no paper envelope can do.

### How TheTaaJ does it

The kernel provides **channels**. A channel has two ends; each end is a handle. Sending on one end queues a message at the other. A message carries up to 16 KiB of bytes and up to 8 handles (it was 1 KiB until item K63 raised it). An end holds at most 32 waiting messages, so a sender cannot grow kernel memory without limit:

`kernel/abi/src/lib.rs:1424-1438`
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

The basic system calls are few:

`kernel/abi/src/lib.rs:65-86`
```rust
    /// channel_create(out: *mut [u64; 2]) - a new channel; writes the
    /// handles of its two ends, each with all rights.
    pub const CHANNEL_CREATE: u64 = 6;
    /// channel_send(handle, data, data_length, handles, handle_count) -
    /// queues a message on the other end. Never blocks: a full queue is
    /// `QueueFull`. The handles move with the message - they leave the
    /// sender's table, all of them or (on any error) none.
    pub const CHANNEL_SEND: u64 = 7;
    /// channel_receive(handle, buffer, buffer_length, handles,
    /// handle_capacity) - takes the next message, waiting for one if
    /// needed. Returns `data_length | handle_count << 32`. A message that
    /// does not fit is left queued (`BufferTooSmall`).
    pub const CHANNEL_RECEIVE: u64 = 8;
    /// handle_close(handle).
    pub const HANDLE_CLOSE: u64 = 9;
    /// handle_duplicate(handle, rights) - a second handle to the same
    /// object, with `rights`, which must be a subset of the original's.
    /// Needs DUPLICATE.
    pub const HANDLE_DUPLICATE: u64 = 10;
    /// interrupt_wait(handle) - waits until the interrupt has fired;
    /// returns how many times it did since the last wait. Needs RECEIVE.
    pub const INTERRUPT_WAIT: u64 = 11;
```

Entry 110 reviewed this IPC and found the design right and its speed unmeasured: a request and its reply were four system calls and two context switches, each message copied into a kernel buffer and out again. Era 13 then added `CHANNEL_CALL` (one system call for a request and its reply, item K61) and the larger messages; chapter [07](07-ipc-and-capabilities.md) covers those.

**The request-reply pattern.** Every request in TheTaaJ carries a fresh channel end for its reply. This is how the user-space library sends a request to the file service:

`user/src/files.rs:954-989`
```rust
fn exchange_for(channel: Handle, patience: u64, request: Request, more: &[Handle], reply: &mut [u8; MESSAGE_MAX], received: &mut [Handle]) -> Result<(usize, usize), FileError> {
    let mut message = [0u8; MESSAGE_MAX];
    let Some(length) = request.encode(&mut message) else {
        close_all(more);
        return Err(FileError::Refused(Status::BadName));
    };
    let (answer, theirs) = match crate::channel_create() {
        Ok(pair) => pair,
        Err(error) => {
            close_all(more);
            return Err(FileError::Unreachable(error));
        }
    };
    let mut handles = [theirs, 0];
    handles[1..=more.len()].copy_from_slice(more);
    let sent = crate::send(channel, &message[..length], &handles[..=more.len()]);
    if sent.is_err() {
        // not sent: still ours
        close_all(&handles[..=more.len()]);
    }
    let deadline = crate::ticks() + patience;
    let answered = sent.and_then(|()| crate::receive_until(answer, reply, received, deadline));
    let _ = crate::close(answer);
    let (n, count) = answered.map_err(FileError::Unreachable)?;
    match (n, Status::from_u8(reply[0])) {
        (1.., Status::Ok) => Ok((n - 1, count)),
        (0, _) => {
            close_all(&received[..count]);
            Err(FileError::Refused(Status::BadRequest))
        }
        (_, status) => {
            close_all(&received[..count]);
            Err(FileError::Refused(status))
        }
    }
}
```

What it does, step by step:

1. It encodes the request into a buffer on the stack (`[0u8; MESSAGE_MAX]` is an array of 16,384 zero bytes).
2. It creates a new channel: `answer` stays here, `theirs` goes in the message.
3. It sends the request with `theirs` (and any extra handles) attached. The handles leave this process's table; if the send fails they are still ours, so they are closed.
4. It waits on `answer` until a deadline (`patience`, in ticks). A file service that hangs costs a timeout, not a hung client.
5. The first byte of the reply is a status; the rest is the payload.

Rust notes for this snippet:

- `Result<T, E>` is a value that is either `Ok(T)` or `Err(E)`. Rust has no exceptions; errors are ordinary return values.
- `let Some(length) = ... else { ...; return ... };` is **let-else**: if the pattern does not match (here, `encode` returned `None`), the `else` block runs and must leave the function.
- `match` compares a value against patterns, in order. `(1.., Status::Ok)` matches a pair whose first part is 1 or more and whose second is `Ok`.
- The `?` after `map_err(...)` means: if this is an `Err`, return it from the function now; otherwise unwrap the `Ok` value.
- `&mut [u8; MESSAGE_MAX]` is a **mutable borrow** of a fixed-size array: the function may write into the caller's buffer, but does not own it. The borrow checker guarantees nobody else touches the buffer while this function holds it.

**Naming: the registry.** Every process starts with very few handles. A service's own resources (its interrupt, ports, the channel its requests arrive on) come from init at start. Everything it uses of other services it asks the **registry** for, by name. init gives each client its own channel to the registry on which only the names meant for that client exist:

`user/src/bin/init.rs:56-70`
```rust
//! What a service works *on* - an interrupt line, ports, the
//! framebuffer's memory, the channel its requests arrive on - init
//! hands it at its start, in the order its file gives: those are its
//! own, and nobody else's. What a service *uses of another service* it asks the
//! registry for, by name. init tells the registry what answers to each
//! name, and gives each client a channel to the registry on which only
//! the names meant for that client exist (the `registry` crate): the
//! shell can ask for the screen, the files, the keyboard; fs can ask
//! for the disk, and for nothing else.
//!
//! init also runs programs for the shell. The shell has no launcher; it
//! sends a request (abi::init) on a channel to init, with the handles
//! the program is to have - the shell's own, handed down. init starts
//! the program with exactly those, and replies "ok" with a handle to
//! the new process, or an error.
```

**Supervision: init.** init is the first process. It starts the services in the order `init.conf` gives, keeps the originals of every handle, and restarts a service that ends with fresh copies of the same handles, so its clients keep their channels. For `fs` and the disk driver it also runs a watchdog that kills a service that stops answering. A service that crashes more than 5 times in 30 seconds is given up on.

`user/src/bin/init.rs:77-82`
```rust
//! Then it watches. When a service ends - crashes, most likely - init
//! starts it again with fresh copies of the same handles. It keeps the
//! originals of everything, including both ends of the keyboard
//! channel, so a dying kbd does not close the shell's channel: the shell
//! never notices the driver was replaced. This is the point of drivers
//! in user mode: a driver bug costs a restart, not the system.
```

The order in which init starts things:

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

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Reply path | A fresh channel end in every request | A server table of clients: channels are anonymous on purpose, and a reply channel the client closed just makes the server's send fail, harmlessly (entry 022) |
| Queues | Bounded, 32 messages per end | Unbounded: a sender could grow kernel memory (entry 110) |
| Handles in messages | Moved all-or-nothing | Partial moves: a failed send would leave handles in limbo |
| Naming | A user-space registry, one narrowed view per client | Names in the kernel: policy in the kernel; one global namespace: every program could find every service |
| Configuration | Service files (`user/services/*.service`) and `init.conf`, built into init | Wiring in init's code (as before K143): every change a code change |
| Bulk data | Memory objects shared without copying | Large messages: copies on both sides, and kernel memory per message |

### See it work

At TheTaaJ's shell, from the boot test (`EXPECT_GIVEN`, `EXPECT_SERVICE` in the `Makefile`):

| Type | You should see |
|---|---|
| `fs stall 6` | `fs: the file service will answer nothing for 6 s`; then the log shows `[init] fs has not answered for 4 s - stopping it` and `[init] fs ended with code -1001 - restarting it` |
| `service list` | A line per service, among them `registry running` and `fs running, watched` |
| `service stop registry` | `service: registry cannot be stopped: the system runs on it` |

On the host, the registry's logic is tested without booting: `cd registry && cargo test`.

### Read more

- [022 Read-only files, a stalled service, and a kernel too big to boot](../docs/journal/022-read-only-files-a-stalled-service-and-a-kernel-too-big-to-boot.md)
- [110 The IPC items](../docs/journal/110-ipc-items.md)
- Deeper: [IPC and capabilities](07-ipc-and-capabilities.md), [Services and supervision](08-services-and-supervision.md)

---

## 5. Native API first, POSIX on top

### The idea

**POSIX** is the standard interface of Unix-like systems: `open`, `read`, `write`, `fork`, `exec`, signals, file descriptors, and the C library that wraps them. Most existing software (compilers, shells, editors) is written against it. An OS that offers POSIX can run that software after recompiling it; this is called **porting**.

POSIX also brings assumptions. `fork` copies a whole running process. A file descriptor is a small integer in a per-process table the kernel keeps. Permissions come from user IDs. A kernel built to provide POSIX directly ends up shaped like Unix.

The alternative is a **native API** designed around the kernel's own ideas (here, handles and channels), with POSIX built **on top of it, in user space**, as a library. Fuchsia and Redox do this. Native programs use the clean interface; ported programs get a familiar C library that translates.

### An analogy

The native API is a country's own language; POSIX is a phrasebook for visitors. Visitors can get around with the phrasebook, and residents speak the language directly. Where it stops being accurate: some phrases have no translation at all. `fork` ("make an exact copy of me") has no equivalent in TheTaaJ, and the phrasebook simply says so.

### How TheTaaJ does it

The kernel's interface is the `abi` crate (sections 3 and 4). Rust programs in `user/` use it through a small library, `taaj`. C and C++ programs use **libc** (`libc/`), whose system half is written in Rust on the same `taaj` runtime, with printf, stdio, math and locale in C. libc's file descriptors, its mount table and its open files are all in user space, in the process.

`fork` is refused on purpose:

`libc/src/system.rs:376-382`
```rust
/// `fork()`: copying a running program is not how TheTaaJ starts
/// programs: a new one is started from its file, as a new process
/// (posix_spawn, in spawn.rs). -1, ENOSYS.
#[no_mangle]
pub extern "C" fn fork() -> c_int {
    crate::descriptors::fail(ENOSYS)
}
```

Rust notes: `extern "C"` makes the function use the C calling convention, so C code can call it. `#[no_mangle]` keeps its symbol name exactly `fork` (Rust normally adds a hash to names). `c_int` is C's `int`.

Programs are started with `posix_spawn`, which maps directly onto TheTaaJ's way: start a program from its file with a chosen set of handles.

With this layer, TheTaaJ runs ported software: LLVM, Clang and lld, libc++, tcc, make, and since entry 347 rustc itself (chapter [13](13-toolchains-and-self-hosting.md)).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| API (entry 001) | Native capability API; POSIX as a user-space library | Pure POSIX: drags in `fork`, a global descriptor table, signals. Pure native: every program written from scratch |
| `fork` | Refused (`ENOSYS`); `posix_spawn` instead | Implementing `fork`: copying an address space and all its handles goes against the capability design, and the kernel "never has to learn what `fork` is" (entry 001) |
| libc's system half | Rust on the same runtime as Rust programs | Separate C code: two clients of every protocol to keep in step (entry 112 still notes `taaj::Files` and libc each have one) |

### See it work

The C library's host tests run on the host (see [The C library](12-the-c-library.md) for the commands). At TheTaaJ's shell, C programs run like any other; `docs/using-taaj.md` lists compiling with clang on TheTaaJ itself.

### Read more

- [001 Vision and architecture](../docs/journal/001-vision-and-architecture.md): decision 6
- [112 New eras](../docs/journal/112-new-eras.md): "What the shell and libc review found"
- Deeper: [Processes and system calls](06-processes-and-system-calls.md), [The C library](12-the-c-library.md)

---

## 6. The ten goals

### The idea

A large project needs a fixed way to decide between two designs. Without one, each decision is argued from scratch, and the system drifts. A short list of **design goals**, written down where everyone working on the project reads them, turns "which is better?" into "which goal does each serve, and which does it cost?". Good goals are concrete: each says what it means in this system, so it can be checked.

### An analogy

The goals are a building code. An architect may design anything, but every plan is checked against the same rules (fire exits, load limits). The analogy stops at enforcement: a building inspector has legal power, while TheTaaJ's goals are enforced by a checklist ("Before merging") and by tests, which only catch what they were written to catch.

### How TheTaaJ does it

Entry 001 listed ten qualities for a desktop OS used daily. Entry 112 turned them into the goals at the top of `docs/who-does-what.md`, at the user's request: "always remember our goal as pure microkernel, secure, reliable, modular, scalable, portable, maintainable, extensible, performance, stable".

`docs/who-does-what.md:17-32`
```
## Goals

Every design, review and item is judged against these. When a choice helps one and costs another, its journal entry says so.

| Goal | What it means here |
|---|---|
| **A pure microkernel** | The kernel holds only generic mechanisms: handles and their rights, channels, memory objects, threads, interrupts, waiting (and later a generic pager). Files, paths, mount tables, a page cache, file permissions, network protocols and drivers live in user-space services and libraries. If an item seems to need one of them in the kernel, the item is redesigned; the kernel does not grow |
| **Secure** | Capabilities: a program reaches only what it was handed, with only the rights it was handed. Least authority by default; untrusted input checked |
| **Reliable** | A crash is contained in its process; services are restarted, and their clients told (`PeerClosed`), never left waiting |
| **Modular** | Each driver, file system and protocol a separate program behind a protocol |
| **Scalable** | No global locks or fixed-size tables on a hot path; it uses every CPU of a real PC |
| **Portable** | **Every architecture with an MMU** (the user's goal): x86_64 and AArch64 fully, then RISC-V, LoongArch, PowerPC, s390x, MIPS, SPARC (Era 28). What is specific to a CPU sits behind `arch/` and a few per-CPU files in libc; nothing assumes a word size, byte order, page size or page-table shape; formats and protocols are little-endian at explicit offsets |
| **Maintainable** | Logic in crates tested on the host; rules written down where they are kept; small, documented changes |
| **Extensible** | Open protocols that a new service can speak, not closed lists that must be edited |
| **Performant** | Measured first: each speed item starts from a benchmark, and says what it moved |
| **Stable** | `make test64` on both CPUs, race hunts under KVM, and no merge with a failing test |
```

Two of these are worth a word each:

- **Portable** was raised by the user in entry 112 from "x86_64, AArch64, RISC-V" to "every architecture available in the world". The review then made it precise: every architecture **with an MMU** (memory management unit), because a microkernel's isolation is separate address spaces, and a CPU without an MMU cannot provide them. Most microcontrollers are out by the design's nature, not by choice.
- **Performant** means "measured first". Every era from 13 on starts with a benchmark item, and every speed change says what it moved. The reviews in entries 110 to 112 found the same thing each time: the code was correct and tested, and its cost had never been measured.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the goals live (entry 112) | In `docs/who-does-what.md`, which every machine reads after each pull, and in the merge checklist | Only in a session's memory: the rule that keeps the kernel pure must be where everyone will see it |
| "Every architecture" | Every one with an MMU, in tiers | Literally every CPU: without an MMU there are no separate address spaces, so no microkernel isolation |
| Portability checks | A big-endian CPU and a page size other than 4 KiB in CI | Claimed portability: "the two assumptions most likely to hide are kept away by running where they are false" (entry 112) |

### See it work

On the host: `grep -n '^## Goals' docs/who-does-what.md` finds the table. `grep -n 'kernel stays pure' docs/who-does-what.md` finds the merge check that enforces the first goal. `make test64` is the Stable goal in one command (all of it took 105 minutes in one night test of entry 349; it is the heaviest command in the project).

### Read more

- [001 Vision and architecture](../docs/journal/001-vision-and-architecture.md): the goal table
- [112 New eras](../docs/journal/112-new-eras.md)

---

## 7. The repositories and the source layout

### The idea

A project can keep all its code in one repository (a **monorepo**) or split it into several. Splitting makes boundaries visible: what depends on what is written in the repository structure itself. Git joins repositories with **submodules**: the outer repository stores, for each inner one, its address and **one commit ID**. The outer repository does not contain the inner one's files, only a pointer to a commit.

Two consequences follow (entry 027):

- **A change inside a submodule is two commits**: one in the inner repository, one in the outer to move the pointer.
- **The pointer can dangle**: if the outer repository is pushed while the inner commit exists only locally, a clone fails. So inner repositories are pushed first, then the outer one.

### An analogy

A submodule pointer is a library card that says "volume 3 of the encyclopedia, edition of March". The card does not contain the book; it says exactly which printing to fetch. If someone writes a card for an edition that was never sent to the library, the card points to nothing.

### How TheTaaJ does it

Four repositories:

`.gitmodules:1-9`
```
[submodule "bootloader"]
	path = bootloader
	url = git@github.com:TheJaat/TheBootloader.git
[submodule "kernel"]
	path = kernel
	url = git@github.com:TheJaat/TheKernel.git
[submodule "toolchain"]
	path = toolchain
	url = git@github.com:TheJaat/TheToolchain.git
```

`docs/start-here.md:24-29`
```
| Repository | Path in TheTaaJ | What | Who changes it |
|---|---|---|---|
| TheTaaJ | `.` | Services, libc, ports, tools, docs, the `Makefile` | Everyone |
| TheKernel | `kernel/` (submodule) | The Rust kernel (`kernel64/`), `abi/` (the system-call ABI, shared by kernel, `user/` and libc), the boot-test scripts (`kernel64/scripts/`) | Everyone |
| TheBootloader | `bootloader/` (submodule) | The BIOS and UEFI loaders | **MaK-WSL only** (rule 7) |
| toolchain | `toolchain/` (submodule) | Scripts for the i686 cross compiler; `toolchain/i686` is built locally and never committed | Nobody, normally |
```

The 64-bit kernel was first written in a directory `kernel64/` at TheTaaJ's top level. Entry 027 moved it, and `abi/`, into TheKernel with their history (`git subtree split` and `git subtree add`). `abi` went with the kernel because it is the boundary the kernel defines: a program is compiled against the interface of the kernel it will run on.

The main directories:

```
TheTaaJ/
├── bootloader/        TheBootloader: stage1, stage2 (BIOS), uefi/ (x86_64 and AArch64)
├── kernel/            TheKernel
│   ├── kernel64/src/  the Rust kernel: sched.rs, channel.rs, ipc.rs, cap.rs, memory/,
│   │                  paging.rs, syscall.rs, devices.rs, arch/x86_64, arch/aarch64 ...
│   ├── kernel64/scripts/   the boot-test scripts (qemu-boot.sh, check-boot.sh, ...)
│   ├── abi/src/lib.rs      system-call numbers, rights, limits, message layouts
│   └── (the 32-bit C kernel, kept as a reference)
├── user/src/bin/      services and programs in Rust: init, registry, fs, net, display,
│                      term, shell, drivers (blk, ahci, nvme, usb, e1000, kbd), tools
├── user/services/     one file per service: what init hands it; init.conf: the order
├── user/manifests/    one file per program: which services it may ask for
├── libc/              the C library: src/*.rs, include/, c/, programs/
├── taajfs/ fileserver/ net/ gui/ gfx/ input/ console/ registry/ ...
│                      crates with the logic, each tested on the host with cargo test
├── ports/             LLVM, Clang, lld, libc++, zlib, tcc, make, rustc ...
├── tools/             tfstool-rs, mkiso, testing-notes.py, merge-item.py, ...
├── docs/journal/      one entry per change: NUMBER-name.md
└── Makefile           the build and the test suite (make test64)
```

The pattern under `user/` and the crates is deliberate: a service's **logic** lives in a crate that runs on the host (`cargo test` in its directory), and the program in `user/src/bin/` only connects that logic to channels. The file service says so in its header: "All the logic ... is in the `fileserver` crate, tested on the host. This program only connects it to channels".

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the kernel lives (entry 027) | TheKernel, as a submodule | TheTaaJ's top level: "a mistake of convenience", which erased the statement that the kernel is its own repository |
| Moving it | `git subtree split` and `add`, keeping 27 commits of history | Copying the files: throws away why each line is the way it is. Cost: new commit IDs |
| `abi` | In TheKernel, beside the kernel | In TheTaaJ: the boundary belongs to whoever defines it |
| The old C kernel | Left where it was in TheKernel | Moving it to its own directory: its build uses relative paths, and it would be an edit for neatness alone |
| Logic and wiring | Logic in host-tested crates; the program only wires channels | Logic in the program: testable only by booting |

### See it work

On the host, in the TheTaaJ checkout:

| Do | You should see |
|---|---|
| `git submodule status` | Three lines: `bootloader`, `kernel`, `toolchain`, each with the commit TheTaaJ points to (a `+` in front means the checked-out commit differs from the recorded one) |
| `ls kernel` | `kernel64` and `abi`, beside the C kernel's files |
| `cd taajfs && cargo test` | The file system's host tests, no boot needed |

### Read more

- [027 The kernel goes home](../docs/journal/027-the-kernel-goes-home.md)
- [113 Lanes](../docs/journal/113-lanes.md): the map of files per lane

---

## 8. Eras, the roadmap and how the work is organised

### The idea

A long project needs milestones that can be checked, not felt. A useful milestone names **a thing someone can see happen** ("the kernel boots from both BIOS and UEFI and runs the registry and init"), so that "done" is a test, not an opinion. Big goals are cut into such milestones and ordered by what depends on what.

When several people (or several working sessions) work at once, the work must also be cut so they do not collide. Two people collide when they change the same lines of the same files, so the useful unit for parallel work is **a set of files**, not a topic.

### An analogy

Eras are the chapters of a construction plan: foundations, walls, roof, wiring, decoration, each with an inspection before the next begins. Lanes are the crews: the electricians and the plumbers work at the same time because they work on different pipes. The analogy breaks where TheTaaJ's crews do share some files (the `Makefile`, `README.md`); the rules for those say to keep changes small and merge often.

### How TheTaaJ does it

Entry 001 set the first eight eras, each with a "done when":

| Era | Goal | Done when |
|---|---|---|
| 0 Foundations | Boot, memory, IPC, capabilities, user-space drivers, two file systems | Done: `v0.1-x86-32` |
| 1 New base | x86_64; own BIOS and UEFI loaders; `TaajBootInfo`; Rust kernel with IPC and capabilities | The Rust kernel boots from both BIOS and UEFI and runs the registry and init |
| 2 Usable system | VFS, ELF programs from disk, libc, pipes, several cores | A C program compiled on the host, copied to the disk, run from the shell, on four cores |
| 3 Portable | AArch64 on QEMU `virt`, then real boards; every architecture booted on every commit | The same user space boots on x86_64 and AArch64 |
| 4 Connected | A network driver and TCP/IP | TheTaaJ serves a page of thejat.in itself |
| 5 Desktop | Framebuffer, window server, toolkit, apps | A journal entry written in a text editor on TheTaaJ |
| 6 Self-hosting | A C compiler: TCC, then Clang | TheTaaJ builds TheTaaJ |
| 7 Daily driver | NVMe, USB, ACPI, real hardware | It boots from a USB stick on a real PC and is used for a day |

Later eras were added as the work grew (`docs/items/later.md`): Era 8 the AI engine, Era 9 rustc on TheTaaJ (entry 347 brought rustc up on TheTaaJ), Eras 10 and 11 sound and voice, Era 12 the web. Entry 112 then reviewed every part of the system and gave each its own era, 13 to 29, each starting with a benchmark and ending with a visible milestone:

```
13 A fast core: IPC, threads and several CPUs      22 Observability
14 Files: a VFS and TaajFS version 7               23 Services, recovery and configuration
15 Devices: a device manager and confined drivers  24 Protocols and the ABI (an IDL)
16 Memory: sharing, reclaim and hardening          25 Build, toolchain and tests
17 Scheduling: contexts, classes and fairness      26 Packages and updates
18 Security: hardening, trust and people           27 Time and power
19 Desktop: applications people can use daily      28 Portability: every architecture
20 The command line and libc                       29 Cryptography and encryption
21 Boot: recoverable, verified and unlimited       30 The assistant (planned)
```

Entries 110 and 111 were the first two reviews (IPC and TaajFS) and became Eras 13 and 14. Each item in an era has a number: `K` items and `J` items (`K60` to `K66` are the IPC items, `J70` to `J79` the TaajFS ones). The items are listed in `docs/items/`, one file per era.

Entry 113 made the eras workable in parallel: **fourteen lanes**, each a set of files owned by one session on one machine.

`docs/journal/113-lanes.md` (the table "How the lanes were cut", abridged here to the lanes' names and machines):

| Lane | Machine | Owns (examples) |
|---|---|---|
| `ipc`, `memory`, `ci`, `network`, `services` | TheJat-WSL | `channel.rs`, `ipc.rs`, `cap.rs`; `memory/`, `mm.rs`; the test rules; `net/`; `init`, the registry |
| `sched`, `boot`, `devices`, `desktop` | MaK-WSL | `sched.rs`, `smp.rs`; TheBootloader; `pci.rs`, `devices.rs`, the drivers; `gui/`, `display` |
| `files`, `taajfs`, `libc`, `crypto`, `arch` | TheJat-VM | `descriptors.rs`, `fileserver/`; `taajfs/`; `libc/`; new crates; `arch/` |

The three machines are described in `docs/who-does-what.md`: TheJat-VM (a VMware virtual machine without KVM, so every QEMU boot is emulated), MaK-WSL (the real PC, with KVM, and the only one that changes TheBootloader) and TheJat-WSL (with KVM and 24 CPUs). `docs/lanes.md` notes that TheJat-VM has been unavailable since 2026-11-28 and its lanes run on TheJat-WSL.

A new session is started with one line such as `You are TheJat-WSL/ipc. Read docs/start-here.md.`, and `docs/start-here.md` is the whole brief: what TheTaaJ is, the user's wishes, how to do an item, how to merge, and what never to do.

### Why this way

From entry 113's design decisions (and 112's):

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Unit of parallel work | A lane: a set of files | An era: Era 18 (security) touches nearly every file, so sessions by era would collide |
| Status | Only in the work list (`docs/items/`); `lanes.md` holds order | Status in both: two files that can disagree. `tools/lanes-check.py` checks every open item is in exactly one lane |
| Test runs | One `make test64` per machine at a time, by a lock (`flock /tmp/taaj-test64.lock make test64`) | By agreement: five sessions cannot keep it, and timing tests fail when two compete |
| Numbers | Journal numbers, item numbers and `abi` numbers given at merge | On the branch: two branches would take the same number |
| A new era per area (entry 112) | Every area as an era with a visible milestone | Sections of a machine's list: the user asked for every area as an era |
| One TaajFS format change (entry 111) | Six on-disk changes together as version 7 | Six format versions, each an upgrade path to keep forever |
| Measuring (entries 110, 111) | The benchmark item first in every era | Speed changes without a baseline: "a faster IPC that nobody measured is a guess" |

### See it work

On the host:

| Do | You should see |
|---|---|
| `grep -n '^## Goals\|kernel stays pure' docs/who-does-what.md` | The goals heading and the merge check |
| `ls docs/items` | `era-13.md` to `era-29.md`, `later.md`, the machines' lists |
| `python3 tools/lanes-check.py` | A count of open items and lanes, then `lanes-check: every open item is in one lane` (the counts change as items are done) |

### Read more

- [001 Vision and architecture](../docs/journal/001-vision-and-architecture.md): the first roadmap
- [110 The IPC items](../docs/journal/110-ipc-items.md)
- [111 The TaajFS items](../docs/journal/111-fs-items.md)
- [112 New eras](../docs/journal/112-new-eras.md)
- [113 Lanes](../docs/journal/113-lanes.md)
- Deeper: [Testing and workflow](19-testing-and-workflow.md)

---

## 9. How a request flows: `cat notes`, from the key to the screen

### The idea

The best way to understand an OS is to follow one action through every layer. In a monolithic kernel, `cat notes` is: keyboard interrupt, the kernel's keyboard driver, the terminal layer in the kernel, the shell reads a line, `fork` and `exec`, `cat` calls `open` and `read`, which go through the kernel's VFS, file system and disk driver, and `write` to the terminal, which draws on the screen. Almost all of it happens inside the kernel, as function calls.

In a microkernel the same action is a chain of **messages between processes**, with the kernel only switching between them and moving the messages. Following that chain shows every idea from the sections above at work at once.

### An analogy

It is a relay race where the baton is a message. Each runner (a process) runs only its own stretch and hands the baton to the next, and the track officials (the kernel) only check that each hand-off is between runners who are allowed to pass to each other. Where it stops being accurate: in a relay the runners wait in a line; in TheTaaJ many runners sleep until a baton arrives, and several races (other programs) run on the same track at once.

### How TheTaaJ does it

The machine is a PC booted with `make run64`: a PS/2 keyboard, a screen, a virtio disk with a TaajFS volume. The file `notes` holds `hello` and `world` (the boot test makes it with `write notes hello` and `append notes world`).

```
 key 'c' pressed ... Enter
   |
   | IRQ 1
   v
 [kernel] interrupt handler: notes the interrupt, wakes kbd             ring 0
   |
   v
 kbd ----KEY code----> display ----Event::Key (bytes)----> term ----keys----> shell
 (port 0x60, decode)   (keyboard layout, focus)            (terminal)        (edits the line)
                                                                               |
                     "cat notes" + Enter                                       |
                                                                               v
 shell: "cat" is not its own command -> a program on the disk; asks the registry
        for a narrowed channel holding cat's manifest names (files -> files.look ...)
   |
   | abi::init::Run { name: "cat", ... } + handles (program file, screen, services)
   v
 init: starts cat with exactly those handles (it holds the launcher); replies "ok" + process
   |
   v
 cat: taaj::file_service() -> "files" from its narrowed registry = fs's read-only channel
   |
   | READ "notes" offset 0, with a reply channel end
   v
 fs (fileserver crate + TaajFS + block cache) ---- "disk" channel ----> blk
                                                                         | virtqueue,
                                                                         | DMA, IRQ
                                                                         v
                                                                       virtio disk
   <---------------------- sectors ------------------------------------- 
 fs replies: status Ok + "hello\nworld\n"
   |
   v
 cat: taaj::write(piece) -> its standard output = the terminal's channel (TEXT)
   |
   v
 term: draws the characters into its window's memory (shared with display)
   |
   v
 display: composes the changed rectangle into the back buffer, copies it to the framebuffer
   |
   v
 the screen shows:  hello
                    world
 shell: waits on cat's process handle; cat exits 0; the prompt comes back
```

The steps, with the code behind each.

**1. The key and its driver.** The keyboard raises an interrupt. The kernel's handler only notes it and wakes the thread waiting on that interrupt line (section 1's snippet). That thread is `kbd`, in ring 3, blocked in `interrupt_wait`. It reads the byte from port 0x60, decodes it with the `input` crate, sends the key code to the display, and keeps the F12 and F11 test bugs:

`user/src/bin/kbd.rs:298-317`
```rust
            let Some(event) = decoder.feed(byte) else { continue };
            // The key itself, to the display, for a window that wants keys
            // and not bytes (K42) - Shift alone, a key going up.
            if let code @ 1.. = decoder.code() {
                out.code(code, event.pressed);
            }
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
            let Some(bytes) = terminal_bytes(event, decoder.control_held(), decoder.alt_held()) else { continue };
            // A reader that lags gets its keys later (held), not never.
            out.bytes(bytes.as_bytes());
```

Rust notes: `if let code @ 1.. = decoder.code()` binds `code` only when the value is 1 or more (`@` binds a name to a value that matched a pattern). `unsafe { ... }` marks code the compiler cannot check; here it is the deliberate bug of reading through a null pointer, which the CPU turns into a page fault in `kbd`, not in the kernel. A `// SAFETY:` comment before every `unsafe` block says why it is (or, here, is not) safe; that is a project convention.

**2. Display, terminal, shell.** The display turns key codes into the bytes a terminal expects, in the keyboard layout chosen there, and passes them to the window with the focus. That is the terminal program `term`, which forwards them to the shell on the shell's `keys` channel. At the prompt, the shell asks the terminal for every key raw and edits the line itself (the `lineedit` crate), so arrows, history and Tab work.

**3. The shell decides what `cat` is.** `cat` is not one of the shell's own commands, so it is a program on the disk. The shell builds the program's set of services: its manifest says `files from files.look` (section 3), and the registry makes a new channel on which only those names exist:

`user/src/bin/shell.rs:1969-1982`
```rust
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

**4. init starts `cat`.** The shell holds no launcher, so it cannot start programs itself. It sends a request to init with the handles `cat` is to have:

`user/src/bin/shell.rs:2019-2042`
```rust
        let request = abi::init::Run {
            // The programs it runs may write the kernel's log too (K111):
            // the window programs say what they do there.
            kind: (if image.is_some() { abi::init::IMAGE } else { abi::init::BUILT_IN }) | abi::init::LOG,
            flags,
            name,
            directory: &directory,
            file: &file,
            arguments,
        };
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        let sent = match (self.init, request.encode(&mut message)) {
            (Some(init), Some(length)) => taaj::send(init, &message[..length], handles).map(|()| init),
            _ => Err(Error::InvalidArgument),
        };
        let Ok(init) = sent else {
            close_all(handles.iter().copied()); // not sent: still ours
            self.tell(b"cannot reach init: cannot run programs\n");
            return None;
        };
        let mut reply = [0u8; 64];
        let mut handle = [0u64; 1];
        match taaj::receive(init, &mut reply, &mut handle) {
            Ok((2, 1)) if &reply[..2] == b"ok" => Some(handle[0]),
```

init starts `cat` through the kernel's `PROCESS_SPAWN_IMAGE` call with exactly those handles and replies `ok` with a handle to the new process. The shell keeps that handle: it is how it waits for `cat` to end and how Ctrl+C can stop it. There is no "kill by process number".

**5. `cat` reads the file.** This is the whole program:

`user/src/bin/cat.rs:12-56`
```rust
#![no_std]
#![no_main]

use taaj::{eprintln, println};

taaj::program!(main);

fn main() -> i64 {
    let arguments = taaj::arguments();
    let mut input = taaj::input();
    if arguments.is_empty() && input.is_given() {
        // No files to ask for, so the file service is not needed.
        input.each(|piece| {
            let _ = taaj::write(piece);
        });
        return 0;
    }
    let Some(files) = taaj::file_service() else {
        eprintln!("cat: started without the file service");
        return 2;
    };
    if arguments.is_empty() {
        eprintln!("usage: cat FILE...");
        return 2;
    }
    let mut failed = false;
    for name in &arguments {
        let mut last = b'\n';
        match files.read(name, |piece| {
            let _ = taaj::write(piece);
            last = piece[piece.len() - 1];
        }) {
            // Leave the next line - the prompt - a line of its own.
            // On the screen only: into a file, cat adds nothing to
            // what the files hold, or a copy would not be a copy.
            Ok(size) if size > 0 && last != b'\n' && taaj::output_is_screen() => println!(),
            Ok(_) => {}
            Err(error) => {
                eprintln!("cat: {name}: {}", error.describe());
                failed = true;
            }
        }
    }
    i64::from(failed)
}
```

Rust notes: `#![no_std]` means the program does not use Rust's standard library (TheTaaJ programs use `core`, `alloc` and the `taaj` library instead); `#![no_main]` means there is no ordinary `main` entry point, and `taaj::program!(main)` is a **macro** that generates the real entry point and calls `main`. `|piece| { ... }` is a **closure**, a small unnamed function; this one **captures** `last` by mutable reference so it can update it for each piece. `files.read(name, closure)` calls the closure once for each piece of the file as the replies come in. `i64::from(failed)` turns `false`/`true` into 0/1, the exit code.

`files.read` is the loop in `user/src/files.rs:388-403`: it sends `READ name offset` requests through `exchange` (section 4's snippet) until a reply comes back shorter than a full piece.

**6. The file service and the disk driver.** `fs` received the request on its read-only channel (so a `WRITE` there would be refused before the name is even looked at). It looks the name up in TaajFS through its block cache. Blocks it has not cached it asks the disk driver for, on the `disk` channel it got from the registry (its service file says `uses disk`, and `disk` is the only name fs may ask for). The virtio driver `blk` puts the request in the device's queue in its DMA memory, the device reads the sectors, raises an interrupt, and the kernel wakes `blk`, which replies to `fs`. `fs` replies to `cat`'s reply channel with status `Ok` and the bytes.

**7. Back to the screen.** `cat` calls `taaj::write`, which sends the bytes as a `TEXT` message on its standard output: the terminal's channel, handed down by the shell. `term` draws the characters into its window, which is memory shared with the display, and tells the display which cells changed. The display composes that rectangle into its back buffer and copies it to the framebuffer. Pixels never travel in messages.

**8. The end.** `cat` returns 0 and exits. Its handles are closed by the kernel. The shell, waiting on the process handle, sees it end and prints the next prompt.

Counting processes, one `cat notes` involved `kbd`, `display`, `term`, the shell, the registry, init, `cat`, `fs` and `blk`: nine programs, each holding only the handles its part needs. None of them except the kernel runs in ring 0.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who starts programs | init, which holds the launcher; the shell asks it | The shell holding the launcher: a bug in the shell could then start anything with anything |
| What `cat` gets | Its manifest's names, read-only files | Everything the shell has: `cat` would be able to delete files |
| The terminal | Its own program `term`, in a window (K115) | Drawn inside `display`: a bug in the console's drawing took the whole screen down (from `term.rs`'s header) |
| Where pixels go | Shared memory, damage rectangles in messages | Pixels in messages: copies of megabytes per frame |
| File reads | Pieces of up to `MESSAGE_MAX`, one request each | One message per byte range of unlimited size: unbounded kernel memory per message |

### See it work

At TheTaaJ's shell, after `make run64` (these are the lines the boot test `boot64-test` types; its checks are `EXPECT_FILES` and `EXPECT_RUN` in the `Makefile`):

| Type | You should see |
|---|---|
| `write notes hello` | `notes: 6 bytes` |
| `append notes world` | `notes: 12 bytes` |
| `cat notes` | `hello`, then `world` |
| `rm notes`, then `cat notes` | `cat: notes: no such file` and `cat exited with code 1` |
| `cat long \| wc` (on the boot test's disk) | `301 lines, 1212 words, ...`: what `cat` printed is what `wc` read, through a channel the shell made |

In the serial log, `[init] started ls for the shell, from a file` (for `ls`) shows the shell asking init to start a program from the disk. `boot64-test` runs this whole typed session headless and checks every line; with the tools it needs built, it is one of the quicker boot tests. Entry 144 measured a boot to the shell at about 3.3 seconds under KVM and 3.9 seconds emulated on MaK-WSL.

### Read more

- [022 Read-only files, a stalled service, and a kernel too big to boot](../docs/journal/022-read-only-files-a-stalled-service-and-a-kernel-too-big-to-boot.md)
- [112 New eras](../docs/journal/112-new-eras.md): the reviews of every part named here
- Deeper: [Processes and system calls](06-processes-and-system-calls.md), [Drivers and devices](09-drivers-and-devices.md), [Storage and file systems](10-storage-and-file-systems.md), [Shell, terminal and tools](11-shell-terminal-and-tools.md), [Graphics, desktop and input](15-graphics-desktop-and-input.md)

---

## Summary

- TheTaaJ is a hobby OS built to learn every concept deeply: a 64-bit Rust microkernel for x86_64 and AArch64, with its own BIOS and UEFI bootloaders, services, C library and ported toolchains. It grew out of a 32-bit C microkernel, which stays as the reference design.
- It is a **pure microkernel**: the kernel holds only generic mechanisms (handles, channels, memory objects, threads, interrupts, waiting). Drivers, file systems, the network and the window system are ordinary processes.
- **Capabilities**: a program reaches only what it holds a handle to, with only the handle's rights, and rights only narrow when passed on. Service files and program manifests say exactly what each gets.
- **Services behind channels**: request and reply over channels, a fresh reply channel in every request, a registry that shows each client only its own names, and init as the supervisor that restarts what crashes.
- **Native API first, POSIX on top**: libc is a user-space library; `fork` is refused and `posix_spawn` used instead.
- **Ten goals** (pure microkernel, secure, reliable, modular, scalable, portable, maintainable, extensible, performant, stable) judge every design, and a merge checklist keeps the kernel pure.
- **Four repositories**: TheTaaJ, TheKernel (`kernel/`), TheBootloader (`bootloader/`) and the toolchain, joined by submodules; logic sits in host-tested crates.
- **Eras** give every part of the system a milestone you can see; **lanes** cut the work by files so many sessions can work at once.
- One `cat notes` passes through nine processes, each holding only its part's handles; the kernel only switches threads and moves messages.

## Glossary

- **ABI**: application binary interface; here the `abi` crate, the numbers and layouts shared by the kernel and every program.
- **ACL**: access control list; a per-object list of who may do what, checked against identity.
- **Ambient authority**: power a program has because of who ran it, not because it was given it.
- **Attenuation**: narrowing a capability's rights when copying or passing it.
- **Capability**: an unforgeable token that names an object and grants rights to it.
- **Channel**: TheTaaJ's message-passing object, with two ends; messages carry bytes and handles.
- **Era**: a milestone-sized part of the roadmap with a visible "done when".
- **Handle**: a small number naming an entry in a process's own capability table.
- **Hybrid kernel**: a microkernel design that moved servers back into ring 0 for speed.
- **init**: the first process; starts every service with its handles and restarts those that end.
- **IPC**: inter-process communication.
- **Lane**: a set of files owned by one working session, so sessions do not collide.
- **Launcher**: the handle whose holder may start programs.
- **Least privilege (least authority)**: giving each part only what it needs.
- **Manifest**: a file listing which services a program started from the disk may ask for.
- **Memory object**: a kernel object holding pages that processes can map to share data without copying.
- **Microkernel**: a kernel that keeps only mechanism in ring 0 and runs drivers and file systems as processes.
- **Monolithic kernel**: a kernel with drivers, file systems and the network inside ring 0.
- **MMU**: memory management unit; the hardware that translates virtual addresses and enforces separate address spaces.
- **Mechanism / policy**: how something is done, versus what is done and who may do it.
- **PeerClosed**: the error a channel end gives when the other end is gone; how clients learn a service died.
- **Porting**: making existing software run on a new system.
- **POSIX**: the standard Unix programming interface.
- **Registry**: the service that maps names to channels, showing each client only its own names.
- **Ring 0 / ring 3**: the x86 CPU's most and least privileged levels.
- **Service (server)**: a user-space process that provides something (files, the screen, a disk) to others over channels.
- **Submodule**: a git repository inside another, recorded as an address and one commit ID.
- **System call**: the controlled way a program in ring 3 asks the kernel to act.
- **TaajBootInfo**: the one structure every TheTaaJ bootloader hands the kernel.
- **User space**: everything that runs in ring 3.
- **VFS**: virtual file system; the layer that joins several file systems into one tree.
