# 10. Storage and file systems

This chapter is about how TheTaaJ keeps data on a disk and gives it to programs as files. It starts at the bottom: a disk as a row of numbered blocks, the protocol that moves them, and the cache in front of them. Then it builds TaajFS, TheTaaJ's own file system, from first principles: two superblocks, copy-on-write, and the single write that commits a change. After that it follows the file system through its twenty format versions, and the file service through everything it learned to do: directories, a current directory, moves, read-only access, fast writes, group commits, open files as channels, per-program namespaces, `/tmp`, `/dev`, `/proc`, `/bin`, FAT and `/mnt`, change notification, and a page cache shared between programs. It ends with the tools that check all of it.

Read [07-ipc-and-capabilities.md](07-ipc-and-capabilities.md) first: channels, handles, rights and memory objects are used on every page here. [08-services-and-supervision.md](08-services-and-supervision.md) explains how init starts, watches and restarts services, and [09-drivers-and-devices.md](09-drivers-and-devices.md) explains the disk drivers under the block protocol. The shell that types the commands is in [11-shell-terminal-and-tools.md](11-shell-terminal-and-tools.md), the C library's view of files (`open`, `stat`, descriptors) in [12-the-c-library.md](12-the-c-library.md), and the test machinery in [19-testing-and-workflow.md](19-testing-and-workflow.md).

---

## 10.1 Blocks and block devices

### The idea

A disk does not know about files. It stores a long row of fixed-size pieces, each with a number. On most disks the piece is a **sector** of 512 bytes. The disk understands two requests: "give me sector N" and "store these bytes as sector N". Anything bigger, such as a file, a name or a folder, is an agreement made by software on top.

A **block device** is the software view of such a disk: numbered blocks, read and written whole. A file system usually picks a **block** larger than a sector, often 4 KiB, because bookkeeping per block costs space and time, and fewer, larger blocks cost less of both.

Three facts about real disks shape everything above them:

- **A request has a fixed cost.** Each trip to the device costs roughly the same, whatever the size. Moving many sectors in one request is much cheaper than many one-sector requests.
- **A disk has its own write cache.** It may answer "done" before the data is on the medium, and it may write cached data in any order. A **flush** request asks it to put everything already answered onto the medium.
- **Several requests can be in flight.** Modern disks keep a queue and finish requests in whatever order is fastest.

### An analogy

A disk is a wall of numbered lockers, all the same size. The attendant will open one locker for you, or, if you bring a trolley, a row of neighbouring lockers in one trip. The attendant also has a cart of items "already accepted" that are not yet in the lockers; only when you say "flush" does the cart get emptied into them.

The analogy stops at speed and failure: a real disk can lose the whole cart in a power cut, and it may put cart items into lockers in any order before you ask.

### How TheTaaJ does it

TaajFS talks to storage through one Rust **trait**. A trait is a list of methods a type promises to have; code written against the trait works with any type that keeps the promise. This is how one file system serves a disk in QEMU, an image file on the host and a disk in memory for tests.

`taajfs/src/device.rs:44-57`

```rust
pub trait BlockDevice {
    fn read_block(&mut self, number: u32, buffer: &mut Block) -> Result<(), DeviceError>;
    fn write_block(&mut self, number: u32, buffer: &Block) -> Result<(), DeviceError>;

    /// Every block written so far, on the medium - not only in the
    /// device's cache, where a power cut would lose it, or let a later
    /// write land before an earlier one. A disk answers a write as soon
    /// as it has the data; this is how a file system knows the order
    /// it wrote in is the order that survives (Volume's commit).
    ///
    /// No default: each device says what it means for it - a disk
    /// sends a FLUSH, an image file on the host may leave it to the
    /// host, a disk in memory has nothing to do.
    fn flush(&mut self) -> Result<(), DeviceError>;
```

Some Rust in these lines:

- `&mut self` means the method borrows the device exclusively while it runs. Nobody else can use it at the same time; the compiler checks this.
- `&mut Block` is a buffer the method may write into; `&Block` is one it may only read. A `Block` is `[u8; 4096]`, an array of 4096 bytes.
- `Result<(), DeviceError>` is the return type of something that can fail: `Ok(())` (success, nothing to return) or `Err(error)`. The caller cannot use a `Result` without looking at which one it is.

The trait also has `read_blocks`, `write_blocks` and `write_runs`, which move runs of neighbouring blocks. They have default bodies that loop over single blocks, so a simple device needs only the three methods above; a real disk overrides them to send one request per run.

**The block protocol.** The disk driver is a separate program (chapter 09). The file service talks to it over a channel, in 512-byte sectors. A channel message is small, so the first protocol carried one sector per message. Entry 018 measured the cost: a 33 KB program took about 800 round trips to the device. The fix was to stop sending data in messages:

`kernel/abi/src/lib.rs:7074-7086`

```rust
    /// Payload: the first sector (u64 LE) and how many (u32 LE, 1 to
    /// SECTORS_MAX). The data does not travel in messages: the request
    /// carries a second handle, after the reply channel - a memory
    /// object, whose first `count` sectors' worth of bytes the driver
    /// fills (READ_MANY; the handle needs READ and WRITE) or writes to
    /// the disk (WRITE_MANY; READ). The driver maps it for the one
    /// request and keeps nothing: any client, any buffer, any time.
    pub const READ_MANY: u8 = 4;
    pub const WRITE_MANY: u8 = 5;
    /// Most sectors one READ_MANY or WRITE_MANY moves: 128 KiB. (It was
    /// 16 KiB; a program of 80 MB took 20,000 requests to load - journal
    /// entry 080.)
    pub const SECTORS_MAX: u32 = 256;
```

The request is tiny ("sectors 800 to 807"); the bytes sit in a **memory object** that both the client and the driver can map. The handle's rights say which way data may flow: for a read the driver's copy may write the memory, for a write it may only read it. The driver first asks the kernel how big the object is (`memory_size`), so a client that lends a one-page object for a 16 KiB transfer gets "bad request" instead of crashing the driver.

On the file service's side, `taaj::disk::Region` turns a disk (or a partition of it) into a `BlockDevice`. Since entry 322 it keeps several requests in flight:

`user/src/disk.rs:331-371`

```rust
const IN_FLIGHT: usize = 4;
// ...
    /// How many windows reads and writes may use at once: the driver's depth, and
    /// IN_FLIGHT, at most - as many as could be made.
    fn windows_at_once(&mut self) -> usize {
        let depth = *self.depth.get_or_insert_with(|| self.disk.info_depth().map_or(1, |(_, _, depth)| depth.max(1)));
        let wanted = depth.min(IN_FLIGHT);
```

A **window** is one memory object shared with the driver. With four windows, four runs of blocks are sent before the first answer is awaited. The driver reports its queue depth in its `INFO` answer; the file service never sends more than that.

```
 file service (Region)                       disk driver
 ─────────────────────                       ───────────
 window 0 ── WRITE_MANY 2048..2303 ─────────►
 window 1 ── WRITE_MANY 2304..2559 ─────────►     (up to its depth,
 window 2 ── WRITE_MANY 4096..4103 ─────────►      in any order)
 wait for window 0's answer ◄────────────────
 reuse window 0 for the next run ...
```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How bulk data reaches the driver | A memory object lent with each request (entry 018) | Data in messages: a message is for control and kept small; 8 requests per 4 KiB block made `ls` take 0.57 s |
| Registering a buffer once | Not done: every request carries its handle, and the driver keeps nothing (entry 018) | A registered buffer is driver state, lost when init restarts the driver; and the driver cannot tell clients apart on one shared channel |
| Size check in the driver | `memory_size` asked before mapping (entry 018) | Trusting the client: one request with a small object would crash the driver |
| Zero-copy into client pages | Not done: one copy through the driver's DMA buffer (entry 018) | The driver would need physical addresses of any client page; doing that safely needs an IOMMU |
| How large a transfer | 256 sectors, 128 KiB (entry 080) | 32 sectors: loading an 82 MB program took 20,000 requests |
| How many requests at once | Up to 4 windows, never more than the driver's depth (entry 322) | One big window: one request is still one request, and the driver's queue stays idle |

### See it work

On TheTaaJ (`make run64`, a minute or so to boot): `disk check` runs the driver's refusal tests over the shell's read-only channel. The boot test expects `disk check: all 10 checks passed` (the Makefile's `EXPECT_DISK`; entry 018 had nine). `disk write 5 x` answers `disk: sector 5: the disk is read-only`, because the shell's channel to the driver is the read-only one.

On the host, the J78 numbers come from `make fsbench64-test` (about a minute and a half on TheJat-WSL, entry 190): a big file was written at 32 MB/s before several requests were in flight, and 165 MB/s after (entry 322).

### Read more

- [018 A faster disk: shared memory and a block cache](../docs/journal/018-a-faster-disk.md)
- [080 Fast tests](../docs/journal/080-fast-tests.md)
- [322 Several disk requests in flight, and a page cache shared with programs](../docs/journal/322-taajfs-10.md)

---

## 10.2 The block cache

### The idea

A file system reads the same few blocks again and again: the root directory, the directory a file is in, the file's inode. A **block cache** keeps recently used blocks in memory, so a second read of the same block costs no trip to the disk. When the cache is full, something must go; the common rule is **LRU**, least recently used: drop the block nobody has touched for longest.

A cache can also hold **writes**. A **write-through** cache sends every write to the device at once and only remembers it. A **write-back** cache keeps written blocks in memory ("dirty" blocks) and writes them later, which lets it merge neighbours and write them in order. Write-back is fast, but it changes *when* and *in what order* blocks reach the disk, and a file system's crash safety often depends on exactly that order.

### An analogy

A clerk keeps photocopies of the most-used pages on the desk, and only walks to the archive for pages not on the desk. When the desk is full, the copy untouched for longest goes in the bin. For changes, the clerk may stack the new pages in an out-tray and carry them to the archive in one trip, sorted by shelf.

The analogy hides the danger: if the building loses power, the out-tray is lost, and the clerk must know which pages had to arrive before which.

### How TheTaaJ does it

`taajfs::Cache` wraps any `BlockDevice` and is itself a `BlockDevice`, so TaajFS does not know it is there. It is a **generic** type, `Cache<D: BlockDevice>`: `D` stands for whatever device is underneath, and the compiler makes one version of the code per device type.

Entry 018 made it write-through on purpose: a write reached the device before `write_block` returned. Entry 322 (J78) changed that. Writes are now held until the volume flushes, and then written in block order, neighbours merged into runs:

`taajfs/src/cache.rs:311-320`

```rust
    fn flush(&mut self) -> Result<(), DeviceError> {
        self.write_back()?;
        self.device.flush()
    }

    /// Held, to be written at the next flush (or when the cache needs
    /// the room).
    fn write_block(&mut self, number: u32, buffer: &Block) -> Result<(), DeviceError> {
        self.remember(number, buffer, true)
    }
```

The `?` after `self.write_back()` is Rust's early return: if the call gives `Err`, the function returns that error at once; if `Ok`, it goes on.

Why holding writes is safe here, when entry 018 said it was not: TaajFS itself flushes **before** it writes a superblock and **after** it (section 10.4). Everything held between two flushes is part of one commit, and no block of that commit is reachable until the superblock lands. So those writes may go in any order, and the cache sorts them. The order that matters is still kept, by the flushes.

Two more rules from the cache's own comments: a dirty block is never dropped unwritten (a full cache of dirty blocks writes them all to make room), and if a write fails, what was held is forgotten, so the volume's change fails and commits nothing.

Reads of long runs (a program being loaded) go past the cache: blocks already in it come from memory, the rest are read in one request and **not kept**, so an 80 MB program does not push out the directory and inode blocks every request needs (entry 080). In the file service the cache holds 256 blocks, 1 MiB (`CACHE_BLOCKS` in `user/src/bin/fs.rs`).

The cache is correct only while nothing else writes the disk. In TheTaaJ that is guaranteed by capability, not by convention: the file service holds the only read-write channel to the disk driver.

Until entry 322 every write went straight to the disk. Now writes wait in the cache until the volume flushes, before and after each superblock, so a commit is still on the disk before `fs` answers. The cache's header (`taajfs/src/cache.rs`) says why that order is enough.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Writes, at first | Write-through (entry 018) | Write-back without knowing the commit order could break "old state or new state" without a line of TaajFS changing |
| Writes, since J78 | Held until the volume's flushes, written in sorted runs (entry 322) | A write-back thread or timer: the order a commit needs would be the cache's to know; the flushes already say it |
| Eviction | LRU by scanning every entry (entry 018) | A cleverer structure: 256 entries scan in far less time than one disk read |
| Long reads | Not kept in the cache (entry 080) | Keeping them: a big program pushes out the metadata every request needs |
| The blocks' memory | One arena for the whole cache, a block-sized slot each, slots let go reused (block-arena-1) | A `Box` per block: measured, in the guest every later lookup and read was slower, with fs-defer on up to a fifth, and 4 KiB files' reads took twice as long |

### See it work

On the host (seconds once compiled; it compiles the crate first):

```
cd taajfs && cargo test cache
```

The cache tests check that a second read does not reach the device, that the least recently used block is evicted, that held writes are written in runs at a flush, and a power cut at every request through a small cache (entry 322).

On TheTaaJ, the fs ready line at boot names the cache: `[fs] ready: TaajFS on the disk, N of M blocks free; a cache of C blocks; mounted in X ms`. C is a thirty-second of the memory the service may use, from 256 blocks (1 MiB) to 4096 (16 MiB): about 3800 on a 512 MiB machine (entry 493, smallfiles-2, which found that 256 blocks could not hold a thousand files' inodes). The pattern `\[fs\] ready: TaajFS on the disk` is in the Makefile's `EXPECT_FILES`.

### Read more

- [018 A faster disk: shared memory and a block cache](../docs/journal/018-a-faster-disk.md)
- [080 Fast tests](../docs/journal/080-fast-tests.md)
- [322 Several disk requests in flight, and a page cache shared with programs](../docs/journal/322-taajfs-10.md)

---

## 10.3 The file service: a program, not the kernel

### The idea

In a **monolithic kernel** (Linux, the BSDs) the file system runs inside the kernel. Every `open` and `read` is a system call, and the kernel's virtual file system layer (VFS) sends it to the right file system code. In a **microkernel** the kernel knows nothing about files. A file system is an ordinary program, a **server** or **service**, and programs reach it by sending it messages.

What a file service needs, wherever it runs:

- a **protocol**: how a request and its reply are laid out in bytes;
- **limits**, because it holds other programs' data;
- a rule for what happens when it **dies** in the middle of a request.

### An analogy

The file service is a library's front desk. Nobody walks into the stacks. You hand a slip to the desk ("chapter 3 of this book"), and the answer comes back through a hatch made for your slip alone. If the librarian collapses, your hatch closes and you know at once.

It stops being accurate in one way: here the "stacks" are on a disk that only this desk may touch, and the desk can be replaced by a new librarian who finds every book where the last one left it.

### How TheTaaJ does it

The service is split the way the kernel is. The **logic** is a library crate, `fileserver`, tested on the host. The **program** `fs` (`user/src/bin/fs.rs`) is a loop that receives messages and hands them to the library. Clients build their requests with the same crate, so client and server cannot disagree about the protocol (entry 013).

The protocol, from the crate's header:

`fileserver/src/lib.rs:64-78`

```rust
/// The protocol: one request per message, one reply per request.
///
/// A request:   [op: u8] [path length: u16 LE] [path] [number: u64 LE] [data]
/// A reply:     [status: u8] [payload]
///
/// That is version 2 of the protocol (J118, names255-2). Version 1 said
/// a path's length in one byte, and numbered its requests from 1; version
/// 2 numbers them from LONG + 1, so a request of version 1 is never read
/// as one of 2 - it is answered OldProtocol, and nothing else is done.
///
/// `number` is an offset, a length or an index, depending on `op`. Each
/// request carries a channel end for its reply as its one handle, so a
/// client waiting for an answer from a service that crashed hears
/// PeerClosed - the reply end died with the service - and does not wait
/// forever.
```

**A reply channel per request.** Each request brings, as its handle, the sending end of a fresh channel. The client waits on the other end. Replies cannot cross between clients, and if `fs` dies before answering, that end dies with it and the client hears `PeerClosed` instead of waiting forever (entry 013).

**One store trait, several stores.** The service is generic over a trait, `Store`. Each method is one request's worth of work, and "a refused request must change nothing":

`fileserver/src/lib.rs:1076-1089`

```rust
/// Wherever files are kept. Each method is one request's worth of work;
/// a refused request must change nothing.
pub trait Store {
    /// Calls `each` with the name, kind and size of everything in
    /// `directory` ("" is the root) from the `from`th on, in name order,
    /// until it returns false.
    fn list(
        &mut self,
        directory: &str,
        from: usize,
        each: &mut dyn FnMut(&str, Kind, u64) -> bool,
    ) -> Result<(), Status>;
    /// What `path` names, and its size (0 for a directory).
    fn stat(&mut self, path: &str) -> Result<(Kind, u64), Status>;
```

`&mut dyn FnMut(...)` is a **closure** passed by reference: a small function, possibly holding variables from where it was written, that `list` calls once per entry. `dyn` means the exact closure type is decided at run time.

Today there are five stores: `RamStore` (files in memory), `DiskStore` (a TaajFS volume), `DevStore` (`/dev`), `ProcStore` (`/proc`) and `FatStore` (a FAT volume). The request loop is shared by every service that uses them (`user/src/bin/common/serve.rs`).

**Never formatting.** `fs` asks the registry for `disk`, finds the volume, and mounts it. If there is no volume, it serves files from memory and says so. It never formats a disk: "a disk with something else on it is not this service's to erase" (the comment at the top of `fs.rs`). Volumes are made on the host with `tfstool`.

`user/src/bin/fs.rs:176-195`

```rust
    let found = taajfs::partition::find_volume(sectors, &mut |lba, out| disk.read(lba, out).is_ok());
    let (start, sectors) = match found {
        Some((first, count)) => {
            println!("[fs] TaajFS partition: sectors {first} to {}", first + count - 1);
            (first, count)
        }
        None => (0, sectors),
    };
    // ...
    let mut region = Region::new(disk, window, start, sectors);
    let discards = region.discard_info();
    match DiskStore::mount(Cache::new(region, cache_blocks())) {
        Ok(mut store) if u64::from(store.total_blocks()) * SECTORS_PER_BLOCK <= sectors => {
```

Read from the inside out: a `Region` (the disk or a partition of it), first asked whether the disk takes discards (section 10.36), is wrapped in a `Cache`, which is mounted as a `DiskStore`. The `if` after the pattern is a **match guard**: the volume is used only if it fits on the disk.

**Who may write the disk.** The disk driver serves two channels: read-write for `fs`, read-only for the shell. If the shell could write raw sectors, it could corrupt the file system under the service that owns it (entry 015).

**When the service dies.** init restarts it with the same request channels, so clients keep their handles. With a RAM store the files were gone (entry 013). With a disk, the restarted `fs` mounts the same volume and finds every committed change: "the first time a stateful service in TheTaaJ can crash and come back whole" (entry 015). Since entry 300 even **open files and watches** survive: the service leaves a copy of each client's channel with init (in its *hold*, kept by `keeper`), and a new `fs` takes them back:

```
[fs] taken back from the last one: 1 open files and directories, 1 watches; 0 gone
```

Streams (a file as a program's output) are not kept; their client is told to open the file again (entry 300).

**When the disk's driver hangs.** init stops `blk` if it does not answer for 2 seconds and starts another. Entry 328 wrote 400 small timed files while the driver was stopped in the middle, and found every file and every time as written: a write that could not reach the disk is now told so and retried, and what was answered is on the medium.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the file system runs | A user program, `fs`; the kernel carries messages only (entries 013, 028) | In the kernel: the kernel would keep facts about a service it does not know exists |
| Protocol definition | One crate used by client and server (entry 013) | Two copies: they could drift apart |
| How replies come back | A fresh channel per request (entry 013) | One shared reply channel: replies could cross, and a dead service would leave clients waiting forever |
| Unknown disk | Never formatted; files in memory instead (entry 015) | Formatting it: destroys someone's data the day the wrong disk is attached |
| Open files across a crash | Their channels kept with init through keeper (entry 300) | In a memory object: a channel cannot be written into memory, only held |
| Streams across a crash | Not kept; the client is told (entry 300) | Kept: bytes on their way would be lost or doubled |

### See it work

On TheTaaJ (`make run64`), from the boot test's typed keys and expectations in the Makefile:

| Type | You should see |
|---|---|
| `write notes hello` | `notes: 6 bytes` |
| `append notes world` | `notes: 12 bytes` |
| `cat notes` | `hello` then `world` |
| `rm notes` then `cat notes` | `cat: notes: no such file` |
| `with files survive` | `survive: the open file was read through the same handle: kept` and `survive: the watch heard of survive/new` (entry 300) |

At every boot the kernel's self-test runs `fscheck`, a client that sends long files, boundary reads, 104-file listings, refusals and garbage, against a fresh `fs`, twice. Its last line is `[selftest] files: fs and fscheck, twice - every check passed, 0 channels and no frames left` (`kernel/kernel64/src/selftest/user.rs`).

On the host: `cd fileserver && cargo test` (76 tests in the source today).

`make stall64-test` (x86_64) and `make aarch64-stall-test` run entry 328's test: `with files killcheck times t 400 &`, then `disk stall 3` in the middle, then `with files killcheck check-times t 400`.

### Read more

- [013 A user heap and a file service](../docs/journal/013-a-user-heap-and-a-file-service.md)
- [015 Files on the disk, and programs from it](../docs/journal/015-files-on-the-disk-and-programs-from-it.md)
- [300 Open files and watches outlive the file service](../docs/journal/300-services-5.md)
- [328 Files while the disk's driver is stopped as hung](../docs/journal/328-services-7.md)

---

## 10.4 TaajFS from first principles: two superblocks and copy-on-write

### The idea

A file system must answer one hard question: **what happens if the power fails in the middle of a change?** Writing a file touches several blocks: the data, the record that says where the data is, the directory entry that names the file. If only some of them reach the disk, the file is neither old nor new. It is corrupt.

Three classic answers:

1. **Check and repair at boot** (`fsck` on old Unix file systems): accept damage, find it later.
2. **Journaling** (ext4, NTFS): first write a description of the change to a log, then make the change. After a crash, replay or discard the log.
3. **Copy-on-write** (ZFS, Btrfs, TaajFS): never write over anything that is in use. Write the new version somewhere free, then switch to it with one small write.

Some vocabulary:

- A **superblock** is the block at a known place that describes the whole volume: its size, its version, and where the root of the tree is.
- An **inode** is a block that describes one file: its size and which blocks hold its data.
- A **directory** maps names to files.
- **Atomic** means "all or nothing": after the operation, either everything happened or nothing did, with no visible state in between.
- A **commit** is the moment a change becomes the official state.
- A **generation** is a counter that goes up by one at every commit.

### An analogy

Imagine a ledger that may never be erased. To change an entry, you write a fresh copy of the page (and of the contents page that points to it) on blank pages at the back. Two bookmarks sit at the front, each with a number. To publish your change, you move the *older* bookmark to the new contents page and write a higher number on it. Whoever opens the ledger follows the bookmark with the higher number.

If you are interrupted before the bookmark moves, the old pages are untouched and the other bookmark still points at them. The analogy breaks at the bookmark itself: moving a bookmark cannot be half done, but writing a block can be. TaajFS handles that with a checksum (below).

### How TheTaaJ does it

TaajFS keeps three rules (from entry 015 and the top of `taajfs/src/volume.rs`):

1. A block reachable from the committed superblock is never written.
2. A change writes **new** blocks, the new data, a new inode, new directories, into free space.
3. The change is committed by writing **one** block: a new superblock, into whichever of the two superblock slots is *not* the live one.

The layout of a volume (blocks of 4096 bytes):

```
 block 0        block 1        block 2 ...
┌─────────────┬─────────────┬──────────────────────────────────────────┐
│ superblock A│ superblock B│ data: directories, inodes, file blocks,   │
│ (slot A)    │ (slot B)    │ free blocks (FIRST_DATA = 2)              │
└─────────────┴─────────────┴──────────────────────────────────────────┘
```

The superblock is plain data with explicit fields:

`taajfs/src/format.rs:626-647`

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Superblock {
    pub magic: u32,
    pub version: u32,
    pub block_size: u32,
    pub total_blocks: u32,
    pub generation: u32,
    pub root_dir: u32,
    /// Unused, but covered by the checksum - so it is kept exactly as
    /// read, or a volume with anything here would fail to verify.
    pub reserved: [u32; 2],
    pub checksum: u32,
    /// Version 8: the CRC32 of the root's first block and of the free
    /// map's index (their pointers' checks), after the old 36 bytes with
    /// the numbers again as u64 and a CRC32 over all of it
    /// (SUPER8_SIZE). 0 below version 8.
    pub root_check: u32,
    pub map_check: u32,
    /// Version 20 (volid-1): the volume's id, if its features say it has
    /// one; all zeros if not.
    pub volume_id: [u8; VOLUME_ID_SIZE],
}
```

`#[derive(...)]` asks the compiler to write standard code for the type: `Debug` for printing, `Clone, Copy` so it can be copied like a number, `PartialEq, Eq` so two superblocks can be compared with `==`. The on-disk bytes are 36 (version 8 adds 36 more, and version 20 a volume id and its check, 20 more: 92, still inside one 512-byte sector). Every field is read and written at an explicit offset, little-endian, rather than trusting a compiler's struct layout as the original C version did; "the layout is written down rather than implied" (entry 015). The magic number is `0x5346_414A`, which reads `JAFS` as bytes on disk.

**Mounting: choose the newest valid slot.** The checksum covers every other field. A superblock torn by a power cut fails it, and the other slot, the previous state, is used:

`taajfs/src/volume.rs:1079-1105`

```rust
        for slot in [SUPER_A, SUPER_B] {
            // A slot that cannot be read is treated like an invalid one.
            if device.read_block(slot, &mut block).is_err() {
                continue;
            }
            // Version 8's 36 more bytes are checked too.
            if !Superblock::block_is_valid(&block) {
                continue;
            }
            let sb = Superblock::parse(&block);
            lowest = lowest.min(sb.version);
            // Strictly greater: on a tie, slot A wins, as in C.
            let newer = match best {
                None => true,
                Some((_, current)) => sb.generation > current.generation,
            };
            if newer {
                best = Some((slot, sb));
            }
            if wanted == Some(slot) {
                chosen = Some((slot, sb));
            }
        }
        let picked = if wanted.is_some() { chosen } else { best };
        let Some((slot, sb)) = picked else {
            return Err((device, Error::NoSuper));
        };
```

`Option<T>` is Rust's "maybe": `Some(value)` or `None`. `let Some(...) = picked else { ... }` unpacks it, or runs the `else` block (which must leave the function) if it is `None`.

`Volume::mount` takes the device **by value**: "the volume owns it from now on, so nothing else can write to the disk behind the volume's back" (its doc comment). This is Rust **ownership**: once a value is moved into a function, the caller can no longer use it.

**Committing.** Every change ends with a call to `commit` with the first block of a new root directory. `commit_as` writes it with `commit_now`, then tells the device which blocks became free (TRIM, section 10.36):

`taajfs/src/volume.rs:3172-3279`

```rust
    fn commit_now(&mut self, new_root: Ptr, version: u32) -> Result<()> {
        let target = if self.slot == SUPER_A {
            SUPER_B
        } else {
            SUPER_A
        };

        // A wrapped generation would make the new superblock look OLDER
        // than the one it replaces, and mount would pick the old one.
        let generation = self
            .sb
            .generation
            .checked_add(1)
            .ok_or_else(|| Error::Corrupt("generation counter exhausted".to_string()))?;
        // ...
        // Every block of the new tree on the medium before the
        // superblock that points to it: a disk with a cache may write
        // what it holds in any order, and a superblock that landed
        // before its tree would point at blocks that never arrived.
        self.flush()?;
        self.write(target, &sb.to_block())?;
        // And the superblock itself: a change is committed when it
        // would survive the power going, not when the disk has it.
        self.flush()?;

        let old_root = self.committed_root();
        self.sb = sb;
        self.slot = target;
```

`checked_add(1)` returns `None` instead of silently wrapping a full `u32` round to 0. Wrapping here would make the newest superblock look oldest. `ok_or_else` turns that `None` into an error.

A commit step by step, for a change to file `a`:

```
 before                                 during (not yet committed)
 slot A (gen 7, LIVE) ─► root ─► a      slot A (gen 7, LIVE) ─► root ─► a
 slot B (gen 6)                         slot B (gen 6)
                                        free space: root' ─► a'   (new blocks)
                                        flush: root', a' on the medium

 commit: write slot B                   after
 slot B (gen 8) ─► root'                slot A (gen 7)        ─► root ─► a
 flush                                  slot B (gen 8, LIVE)  ─► root' ─► a'
                                        root and a are unreachable: free again
```

Power cut before the slot B write lands: slot A (gen 7) is the newest valid one; the old tree is intact. Power cut during it: slot B fails its checksum; slot A wins. After it: slot B (gen 8) wins. "There is no moment in between" (entry 015).

**The free space.** Until version 7 there was no free-space map on the disk at all: mount worked it out by walking the tree, so "nothing on disk can disagree with the tree, because only the tree exists" (entry 015). Entry 080 stopped rebuilding it after every commit: since a committed block is never written, a block number both the old and the new tree reach has the same contents, and so does everything below it. `changed_blocks` walks only where the two trees differ. Version 7 then put the map on disk (section 10.9).

**One request, one commit.** The file service makes each request one commit (later, one group of requests; section 10.16), and sends the reply only after the commit is on the disk. When a client hears "ok", the data is durable (entry 015). Since write-batch-1 a plain write is the exception: it is answered at once and committed with others within 50 ms, or at the next fsync, sync or change of names (section 10.16); every commit is still one whole tree, so what a power cut leaves is a whole prefix of the requests.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Crash safety | Copy-on-write with one superblock write as the commit (entry 015) | A repair tool at boot, or a journal: repair accepts damage; a journal is a second structure to keep right |
| Field layout | Explicit offsets, little-endian (entry 015) | C struct layout: implied, and wrong on a big-endian machine |
| Free map (until version 7) | Not stored; rebuilt from the tree (entry 015) | Stored: one more thing that could disagree with the tree |
| Freeing blocks after a commit | Compare old and new trees where they differ (entry 080) | Recording each replaced block where a change copies it: many places, and one missed means a block lost or given out twice |
| Flushes | Before and after the superblock write | Trusting the order of writes: a disk cache may reorder them |

### See it work

On the host:

```
cd taajfs && cargo test
```

166 tests are in the crate's source today (entry 322 counted 162). The ones named `a_power_cut_at_any_write_leaves_old_or_new_state...` are the core of this section (next section).

Look at a real volume's superblocks from the host, with QEMU closed:

```
tools/tfstool-rs/target/release/tfstool dump build/taaj-disk.img
```

The dump prints the version and the tree; the boot test also checks `disk read 0` in TheTaaJ, whose first line must match `0000  4a 41 46 53 .*JAFS` (the Makefile's `EXPECT_DISK`).

### Read more

- [015 Files on the disk, and programs from it](../docs/journal/015-files-on-the-disk-and-programs-from-it.md)
- [080 Fast tests](../docs/journal/080-fast-tests.md)

---

## 10.5 Crash-proof by design, and tested by simulated crashes

### The idea

"Crash-proof" is a claim about every possible moment, and there are many moments. The way to test it is to **simulate a power cut** at every point: run an operation, let the disk accept only the first N writes, then "restore power", mount, and check the result. Do this for N = 0, 1, 2, ... until the operation completes. If every run gives either the complete old state or the complete new state, the claim holds for that operation.

Real disks add a second kind of failure: their **write cache** may lose writes that were already answered, and may have written later writes before earlier ones. A good test also simulates that.

### An analogy

A stunt coordinator who tests a car crash not once but at every metre of the road: stop here, inspect; restart, stop one metre later, inspect. The analogy stops because a real crash test destroys the car; here the "car" is a copy of a disk in memory, made again for every metre.

### How TheTaaJ does it

The test disk is a vector of blocks in memory with a write counter. When it reaches zero, every later write fails and changes nothing:

`taajfs/src/device.rs:171-181`

```rust
    fn write_block(&mut self, number: u32, buffer: &Block) -> Result<(), DeviceError> {
        if let Some(left) = self.writes_left.as_mut() {
            if *left == 0 {
                return Err(DeviceError::new("simulated power loss"));
            }
            *left -= 1;
        }
        let block = self.blocks.get_mut(number as usize).ok_or(DeviceError::new("write past the end"))?;
        *block = *buffer;
        Ok(())
    }
```

The test tries every cut point:

`taajfs/src/volume.rs:7578-7610`

```rust
        for writes_allowed in 0.. {
            let device = MemDevice {
                blocks: base.blocks.clone(),
                writes_left: Some(writes_allowed),
            };
            let mut v = Volume::mount(device).unwrap();

            // Overwrite "old" and add "new" - two separate commits.
            let first = v.put("old", b"after");
            let second = first.is_ok().then(|| v.put("new", &new_data));
            let finished = matches!(second, Some(Ok(())));

            let mut device = v.into_device();
            device.writes_left = None; // power is back
            let mut v = Volume::mount(device).expect("volume must always mount");

            let old = contents(&mut v, "old");
            let has_new = v.lookup("new").is_ok();

            if first.is_err() {
                // Cut during the first change: nothing of it is visible.
                assert_eq!(old, b"before", "after {writes_allowed} writes");
                assert!(!has_new);
            } else {
                // The first change committed, completely.
                assert_eq!(old, b"after", "after {writes_allowed} writes");
                assert_eq!(has_new, finished, "after {writes_allowed} writes");
                let file = v.lookup("old").unwrap();
                assert_eq!(v.stamp(&file).unwrap() > 0, stamping, "after {writes_allowed} writes");
                if has_new {
                    assert_eq!(contents(&mut v, "new"), new_data);
                }
            }
```

`0..` is an endless range; the loop ends with `break` when the operation finishes. `.clone()` makes an independent copy of the disk for each run. The same function runs at version 1, at version 4 and at version 8 (`power_cuts(version)`), and the test checks at the end that more than five cut points were really tried.

A second device, `CachingDisk`, models a disk with a write cache: writes sit in a list until `flush`, and `lose_power` lets the test choose which cached writes "happened to land". Its test cuts power at every request, writes and flushes alike, and each time lets the worst happen: only the superblocks reached the medium, or nothing did. The volume must still mount with the old or the new state, and a change that returned `Ok` must be there (`a_disk_that_reorders_its_cache_still_leaves_old_or_new_state`).

The same method is applied to every feature that changes what a commit writes:

- nested changes in directories (entry 026), the first directory on a version-1 volume, and the version rule at every cut point (entry 026);
- moves of a file and of a directory: each thing in exactly one of its two places (entry 029);
- the first long name (entry 094);
- held changes in a group commit: none or all of them (entry 226);
- the free map on disk and the change that hashes a directory (entry 230);
- version 8 and mixed-version volumes (entry 282); link, link again and unlink (entry 321);
- held writes in the cache, with the requests reordered (entry 322).

In test builds, every commit also compares the kept free map with one rebuilt from nothing, and panics if they differ (entry 080). So every power-cut test also checks that no block was lost or counted twice.

**Mutation experiments** check the tests themselves: break the code on purpose, see that a test fails, then undo. Entry 080 removed the freeing of old blocks (10 tests failed); entry 094 put back a version cap in `mount` (one test failed).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Proof of crash safety | Every cut point of every operation, on the host (entry 015) | A few hand-picked cuts: the dangerous moment is usually one nobody thought of |
| Disk model | Both a write-counting disk and a reordering write cache | Only in-order writes: a real disk's cache reorders |
| Checking the free map | Rebuilt and compared at every commit in test builds (entry 080) | Trusting it: tests run every kind of change, so comparing costs nothing there |
| Real power cuts in QEMU | Not done; a stalled disk driver instead (entry 328) | The host tests cover the order of writes exactly; a VM's power cut is hard to place |

### See it work

On the host:

```
cd taajfs && cargo test power_cut
cd taajfs && cargo test held
```

The second runs entry 226's group-commit tests, including `a_power_cut_while_holding_leaves_none_or_all_of_the_changes`.

On TheTaaJ: `make stall64-test`. Its summary line reads `x86_64: 400 files written and timed with the disk's driver stopped as hung in the middle (N acked before, M after, K tries again); every file and its time as written...` (entry 328 measured 234 before, 154 after, 1 retry).

### Read more

- [015 Files on the disk, and programs from it](../docs/journal/015-files-on-the-disk-and-programs-from-it.md)
- [026 Directories](../docs/journal/026-directories.md)
- [029 Moving and copying](../docs/journal/029-moving-and-copying.md)
- [226 Group commits](../docs/journal/226-group-commits.md)
- [328 Files while the disk's driver is stopped as hung](../docs/journal/328-services-7.md)

---

## 10.6 The on-disk format and its versions

### The idea

An **on-disk format** is a contract between every program that will ever read a disk, including programs written years apart. When the format grows a new feature, old readers are a danger: an old program that misreads a new structure may not just fail, it may confidently **write** over live data.

File systems protect against this with **feature flags** or **version numbers**. ext4 calls the dangerous ones *incompatible feature flags*: if a reader does not know a flag, it must refuse to mount. The rule is: a change that an old reader would misinterpret must make the old reader refuse.

A second, subtler rule appears with two superblocks: the switch to the new version must itself be atomic **from the old reader's point of view**.

### An analogy

A binder of forms gets a new kind of form. Clerks trained on the old forms would file it wrongly and throw away pages. So a sticker goes on the binder, "new forms inside, trained clerks only". The binder has two covers that are both read, so the sticker must go on both covers *before* the first new form goes in.

The analogy stops because a clerk could be retrained in an afternoon. Old code on old disks and tools stays old.

### How TheTaaJ does it

Every superblock carries a `version`. Each step that added something an older reader would misread raised it. The current list, from the constants in `taajfs/src/format.rs`:

| Version | Adds | Journal | An older reader would |
|---|---|---|---|
| 1 | Files in one directory: what the original C tool reads and writes | 015 | (the base) |
| 2 | Directories in directories | 026 | read a directory's block as an inode and give its "blocks" out again |
| 3 | Big files, through index blocks | (in code) | read index block numbers as the file's data |
| 4 | Change stamps in inodes (magic `JAFT`) | 078 | take a stamped inode for a damaged one |
| 5 | Long names, up to 64 bytes, in a second slot | 094 | take the second slot for a file whose "inode" is four letters of the name |
| 6 | File times in nanoseconds (magic `JAFU`) | 101 | take a timed inode for a damaged one |
| 7 | The free map on disk, and hashed directories | 230 | write over the map's blocks; misread a hash index |
| 8 | Checked blocks (CRC32 in every pointer), 64-bit sizes, owners and modes, symbolic links | 282 | misread every new layout |
| 9 | Hard links, through an inode table | 321 | read a link number as an inode's block |

`taajfs/src/format.rs:16-25`

```rust
/// "JAFS" when read as bytes on disk.
pub const MAGIC: u32 = 0x5346_414A;
/// Version 1: files, in one directory. What the C implementation
/// reads and writes, and what a new volume is.
pub const VERSION: u32 = 1;
/// Version 2: there may be directories in directories. A volume becomes
/// this when its first directory is made, and stays it. The number is
/// what keeps a version-1 implementation away: it would take a
/// directory's blocks for a file's, and write over them.
pub const VERSION_DIRECTORIES: u32 = 2;
```

**Raising a version, the safe way.** Entry 026 found the trap while adding directories. The first idea was "directories mean version 2; the C tool mounts only version 1". But a commit writes **one** slot. After the first version-2 commit, the other slot still says version 1, still verifies, and points at the tree *before* the directory, whose free blocks the new tree is now using. The C tool would mount that stale tree and overwrite the current one.

The fix commits the current tree, unchanged, **twice** as the new version, once into each slot, before the new kind of thing is written (changes still held are committed first, by a commit of their own, `commit_held_first`):

`taajfs/src/volume.rs:3669-3679`

```rust
    fn raise_version(&mut self, version: u32) -> Result<()> {
        if self.lowest >= version {
            return Ok(());
        }
        self.commit_held_first()?;
        let version = version.max(self.sb.version);
        self.commit_as(self.committed_root(), version)?;
        self.commit_as(self.committed_root(), version)?;
        self.lowest = version;
        Ok(())
    }
```

Cut the power at each point (entry 026's table):

| Cut after | Slots say | An old reader sees |
|---|---|---|
| nothing | 1, 1 | the volume, correctly |
| first raise commit | 1 and 2, **same tree** | the same tree as the live one: safe |
| second raise commit | 2, 2 | nothing it will mount |
| the real change | 2, 2 | nothing it will mount |

`lowest` is the lowest version either valid slot says, worked out at mount. Inodes are written in a new layout only when no slot says less (`stamping()`, `timing()`), and a volume cut between the two raise commits simply finishes the job next time.

**Who raises.** TheTaaJ's file service raises a disk it mounts to 8 (`allow_times`, `allow_free_map`, `allow_checksums` in `DiskStore::mount`, `fileserver/src/disk.rs:97-103`). Versions 2, 3, 5 and 9 are raised only when the first directory, big file, long name or hard link is about to be written. The host's `tfstool` never raises a version on its own, so a fresh volume it makes stays version 1, byte for byte what the C tool writes; `crosscheck.sh` keeps checking that (entries 078, 101, 230).

**A limit old code already refuses needs no version.** Version 6's code raised the most blocks a volume may have from 65,536 (256 MiB) to 2^20 (4 GiB) without a new number: older code checks the block count against its own maximum in `is_valid`, so it refuses a bigger volume anyway (entry 101).

**Version 4: change stamps (entry 078).** `make` decides what to rebuild by asking which file changed last. TheTaaJ had no clock that survives a power cut, so a stamp is the **generation of the commit** the inode goes into:

`taajfs/src/volume.rs:3644-3647`

```rust
    /// The stamp the next commit gives what it changes: its generation.
    fn next_stamp(&self) -> u64 {
        u64::from(self.sb.generation) + 1
    }
```

Generations only grow, so a file written later has a higher stamp, across reboots too. A stamped inode has a 24-byte header with a 64-bit stamp, so it names 1018 blocks itself where the old one names 1020. `STAT`'s reply grew to carry it, and a new `TOUCH` request gives a file a new stamp without changing it.

**Version 6: file times (entry 101).** A stamp orders changes but is not a time of day. A timed inode adds the time of the change in **nanoseconds since 1970** (32-byte header, 1016 slots). Two clocks write to the same disk: the host's `tfstool` with the host's clock, and TheTaaJ with one that starts from the real-time clock's whole seconds. So the volume never stores a time that goes backwards:

`taajfs/src/volume.rs:3606-3611`

```rust
    fn time_now(&mut self) -> u64 {
        let now = self.clock.map_or(0, |clock| clock());
        let time = if self.newest == 0 { now } else { now.max(self.newest + 1) };
        self.newest = time;
        time
    }
```

`self.clock` is an `Option<fn() -> u64>`: maybe a plain **function pointer**. The file service passes `taaj::realtime_ns`, the host tool a function reading `SystemTime`, tests a fixed one. A function pointer carries no state, so `Volume` needs no extra generic parameter for it (entry 101). `map_or(0, |clock| clock())` means "if there is a clock, call it; otherwise 0".

Version 8 (section 10.10) replaced these inode layouts with its own, which carry the modified, changed and accessed times. Older inodes are still read as they were.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Protecting old readers | A version number, raised in both slots before the first new thing is written (entry 026) | One commit as the new version: the other slot still says the old version and points at a stale tree |
| When to raise | Only when the new thing is about to be written; the file service raises at mount for stamps, times, free map and checksums (entries 078, 094, 101) | Always: the host's C tool reads only version 1, and the crosscheck would stop working |
| Where the stamp lives | In the inode (entry 078) | In the directory entry: a file renamed or in two places would need it twice |
| Setting a time, at version 4-7 | Only "now" (entry 078) | Any number: a stamp from the past would break "later than" (version 8 later allowed `utimensat` with a time) |
| Times that disagree | `max(clock, newest + 1)` (entry 101) | Trusting the clocks: a host-written file could look newer than a fresh object file |
| Batching format changes | Several items per version, e.g. J74-J77 in one version 8 (entries 111, 282) | One version per item: every version is an upgrade path to keep and test forever |

### See it work

On the host, with QEMU closed:

```
tools/tfstool-rs/target/release/tfstool dump build/taaj-disk.img | grep version
```

After TheTaaJ has mounted the disk once, the dump says `format version 8` (or 9 if a hard link was made); entry 282's testing note says the dump also shows each file's mode and owner.

`make tfscheck` (host) runs tfstool's tests, `crosscheck.sh` (the C and Rust tools must still write identical version-1 images) and `gpt-check.sh`; it ends with `crosscheck passed` and `gpt-check passed`.

On TheTaaJ (entry 101's testing note): `write t one`, `write u two`, then `ls -l` shows `u` a little later than `t`, with date and time in UTC.

`make times64-test` and `make aarch64-times-test` run `times.c` (73 checks after entry 282), including a 300 MiB file on a 320 MiB volume and times ordered to the nanosecond.

### Read more

- [026 Directories](../docs/journal/026-directories.md)
- [078 make on TheTaaJ (the stamps part)](../docs/journal/078-make-on-taaj.md)
- [101 TaajFS version 6](../docs/journal/101-taajfs-6.md)
- [111 The TaajFS items: speed, scale and checking](../docs/journal/111-fs-items.md)

---

## 10.7 Directories as a tree

### The idea

A flat list of names stops working once there are more than a few dozen files. A **hierarchical** file system lets a directory contain other directories, forming a **tree**. A **path** like `docs/notes/today` names a walk from the **root** down.

In Unix, a directory has an inode like a file, and every directory has the special entries `.` (itself) and `..` (its parent).

A copy-on-write tree has a specific cost: changing a leaf means the leaf gets a new block, so its parent must point to the new block, so the parent gets a new block, and so on up to the root. This is called **path copying**. Its gift is that a change deep in the tree is still one commit.

### An analogy

A family tree on paper, where nothing may be erased. To add a grandchild, you redraw the grandchild's parent's box, then that parent's parent, up to the top, and pin the new top sheet over the old one. Every branch you did not touch is reused by pointing at the old drawing.

The analogy weakens because paper drawings cannot point; disk blocks can, which is what makes reuse free.

### How TheTaaJ does it

**What a directory is.** A directory entry already had a `kind` field. Entry 026 gave it a second value:

`taajfs/src/format.rs:239-243`

```rust
pub const TYPE_FILE: u32 = 1;
/// A directory inside a directory. Its entry's `inode` is not an inode
/// but the first block of its own chain of directory blocks, and its
/// `size` is 0. Only on a volume of VERSION_DIRECTORIES.
pub const TYPE_DIR: u32 = 2;
```

A subdirectory points straight at a chain of directory blocks, the same kind of chain as the root. So the root is not special: "the entries of the directory starting at block N" is one function, and the root is the N the superblock names (entry 026). Version 8 later put a directory's owner, mode and times in the header of its *first* block, so a directory still needs no inode (entry 282).

**Paths.** The volume splits a path into names and refuses what must never reach it:

`taajfs/src/volume.rs:374-383`

```rust
fn components(path: &str) -> Result<Vec<&str>> {
    let names: Vec<&str> = path.split('/').filter(|name| !name.is_empty()).collect();
    // (Nor the DEL byte: the inode table's name begins with it, J109,
    // and no path may reach the table.)
    let bad = |name: &&str| name.len() > LONG_NAME_MAX || name.contains('\0') || name.contains('\x7f') || *name == "." || *name == "..";
    if names.len() > MAX_DEPTH + 1 || names.iter().any(bad) {
        return Err(Error::Name);
    }
    Ok(names)
}
```

`Vec<&str>` is a list of **borrowed views** into the original string: no name is copied. The **lifetime** rule (the views cannot outlive the string) is checked by the compiler. Three rules are in these lines: empty names (from `//` or a trailing `/`) mean nothing; `.` and `..` are refused, because "up" is resolved by whoever types the path (section 10.13); and paths are at most 16 directories deep (`MAX_DEPTH`).

**Walking down** returns the first block of every directory on the way, not just the last, because a change needs all of them:

`taajfs/src/volume.rs:4113-4124`

```rust
    fn descend_from(&mut self, root: Ptr, dirs: &[&str]) -> Result<Vec<Ptr>> {
        let mut firsts = vec![root];
        for name in dirs {
            let here = firsts[firsts.len() - 1];
            let entry = self.find_in(here, name)?.ok_or(Error::NotFound)?;
            if entry.kind != TYPE_DIR {
                return Err(Error::NotDirectory);
            }
            firsts.push((entry.inode, entry.check));
        }
        Ok(firsts)
    }
```

`Ptr` is a type alias, `(u32, u32)`: a block number and the CRC32 its parent says it has (0 before version 8).

**Path copying.** The bottom directory gets a new copy with one entry changed, then each parent gets a new copy pointing at its child's new first block, up to a new root:

`taajfs/src/volume.rs:4300-4336`

```rust
    fn rewrite_path_from(&mut self, root: Ptr, dirs: &[&str], leaf: &str, replacement: Option<DirEntry>) -> Result<Ptr> {
        let firsts = self.descend_from(root, dirs)?;
        // ...
        let mut new = self.rewrite_directory(firsts[dirs.len()], leaf, replacement)?;
        for depth in (0..dirs.len()).rev() {
            let entry = DirEntry::new(dirs[depth], new.0, 0, TYPE_DIR).checked(new.1);
            new = self.rewrite_directory(firsts[depth], dirs[depth], Some(entry))?;
        }
        // ...
    }
```

(The first skipped lines redirect a write to a file with several names into the inode table, section 10.11; the last number a new file where its size or name is indexed, section 10.32.) `(0..dirs.len()).rev()` counts down from the deepest directory to the root.

```
        before                         after (old blocks still there, unreferenced)

   superblock ─► root                 superblock ─► root'
                 ├─ top                             ├─ top        (same blocks as before)
                 └─ docs                            └─ docs'
                    ├─ plan                            ├─ plan    (same blocks as before)
                    └─ notes                           └─ notes'
                       └─ today                           └─ today'
```

(Diagram from entry 026.) Every operation that changes something ends the same way: build a new root with `rewrite_path`, then `commit` it.

**Believing nothing the disk says.** At mount (before version 7, and whenever the map on disk is not believed) TaajFS walks the tree. A damaged or hostile disk could hold a directory that points back at the root, so the walk has three protections (entry 026): a list of directories still to visit instead of recursion (recursion depth would be chosen by the disk, inside a service with a small stack), the depth limit, and "a directory block reached twice is corruption".

**Removing.** Only an empty directory can be removed. Removing a whole tree would be the easiest thing to write here, which is exactly why it is not offered: "one mistyped name should not cost more than one thing" (entry 026).

**The memory store has no tree.** `RamStore` keeps one sorted map keyed by whole paths: `"docs"`, `"docs/notes"`, `"docs/notes/today"`. What is in `docs` is the keys that start with `docs/` and have no further slash; a `BTreeMap` keeps them together. The same test client (`fscheck`) runs against both stores, which keeps "two structures, one behaviour" honest (entry 026). This design tripped twice on sort order: `docs.txt` sorts between `docs` and `docs/notes` because `.` (0x2E) comes before `/` (0x2F) (entries 026, 029).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What a directory is on disk | An entry of kind 2 pointing at a chain of directory blocks; no inode (entry 026) | An inode per directory: at the time, 4096 bytes holding one number; later (version 8) every lookup would read one block more |
| Changing deep in the tree | Path copying, one commit at the end (entry 026) | Writing in place: breaks the copy-on-write rule |
| `.` and `..` | Refused by the volume and the service (entry 026) | Real entries as in Unix: a file system that never sees `..` cannot be tricked by it |
| Depth | At most 16 (entry 026) | No limit: a walk of a hostile disk must end on its own terms |
| Removing a tree | Not offered; only empty directories (entry 026) | Recursive remove: one typo could cost everything under a name |
| Memory store | One sorted map keyed by path (entry 026) | A tree: more code; the shared test suite keeps both honest |

### See it work

On TheTaaJ (`make run64`), from the boot test's keys (the Makefile's `TEST_KEYS`) and `EXPECT_DIRS`:

| Type | You should see |
|---|---|
| `ls docs` | `      23  readme` and `1 file, 23 bytes` (the boot test's disk) |
| `mkdir docs/deep work` | nothing |
| `write docs/deep/note nested` | `docs/deep/note: 7 bytes` |
| `ls docs docs/deep` | `docs:`, then `     dir  deep/`, ..., `docs/deep:`, `       7  note` |
| `rm docs` | `rm: docs: the directory is not empty` |
| `mkdir docs` | `mkdir: docs: there is already something with that name` |
| `cat docs` | `cat: docs: is a directory` |
| `write welcome/x y` | `write: welcome/x: not a directory` |
| `rm work` then `ls work` | `ls: work: no such file or directory` |

On the host: `tools/tfstool-rs/target/release/tfstool ls build/taaj-disk.img docs` lists a directory; `tfstool mkdir IMAGE DIR` makes one.

### Read more

- [026 Directories](../docs/journal/026-directories.md)

---

## 10.8 Long names

### The idea

A **directory entry** has a fixed-size slot for its name in many file systems. A fixed slot is simple and fast, but sets a limit. The original FAT had 8.3 names; early Unix had 14 bytes; most systems today allow 255. Extending a format to longer names means choosing between making every slot bigger (which changes every directory on every disk) and letting long names take more than one slot.

### An analogy

A form with a name box of 28 characters. Someone with a longer name continues on the next line, and that line is marked "continued". Old clerks who do not know the mark would think the second line is another person.

That is exactly the danger, which is why the binder's version sticker (section 10.6) is needed too.

### How TheTaaJ does it

A directory block has a 16-byte header and 102 slots of 40 bytes. A slot holds 28 bytes of name (NUL-terminated, so 27 usable), then the inode, size and type. Version 5 (entry 094) lets a name of 28 to 64 bytes continue in the **next slot of the same block**:

`taajfs/src/format.rs:949-957`

```rust
/// One name in a directory. On disk, a slot of 40 bytes: 28 bytes of
/// name, then inode, size, type. A name of 28 bytes or more (version 5)
/// goes on in a second slot right after: 36 more bytes of the name, NUL
/// padded, and the type TYPE_MORE.
///
/// ```text
///  slot:   [ name 0..28            ][ inode ][ size ][ type 1|2 ]
///  second: [ name 28..64                              ][ type 3  ]
/// ```
```

The second slot is told apart by its type field, at the same offset as every slot's type: `TYPE_MORE` (3). A `TYPE_MORE` slot with no entry before it "is nothing a volume writes", so it is read as unused rather than trusted.

Other details (entry 094):

- `pack()` cuts a directory's entries into blocks by **slots**, so a long name never straddles two blocks. With only short names it cuts exactly as before, so the C tool still reads every old volume.
- `allow_name(name)` raises the volume to 5 only when a long name is about to be written, and is called **before** the change, never inside it: raising commits twice, and doing that inside a change would commit half of it.
- The file service always allowed 64-byte names (`COMPONENT_MAX`); only the disk said no. The C library got `NAME_MAX` 64 and `ENAMETOOLONG`.

Version 8's directory blocks (`JAF8`) have 64-byte slots with a 40-byte name, 63 to a block; a long name there also takes a second slot (entry 282).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the rest of the name goes | A second slot right after the first, same block (entry 094) | Wider slots for every name: every directory changes and the C tool reads none; a name block per directory: one more block to read and commit per lookup |
| The longest name | 64 bytes (entry 094) | 255 as Linux: up to eight slots, for names nobody here has; 64 covers every clang and libc++ header |
| Marking the second slot | Its type field (entry 094) | A flag in the name bytes: a name may hold any byte but NUL and `/` |
| When to raise to 5 | Only before the first long name (entry 094) | At mount: a volume with no long names would stop being readable by older code for nothing |
| A stray second slot | Read as unused (entry 094) | Refusing the block: one damaged slot would hide every other name |

### See it work

On TheTaaJ (`make run-disk`, then `make run64`), from entry 094's testing note:

| Type | You should see |
|---|---|
| `with files mkdir a-directory-whose-name-is-longer-than-27` | nothing: the name is 40 bytes |
| `with files write this-name-is-sixty-five-bytes-long-which-is-one-more-than-allowed x` | `... not a valid name`: 65 bytes is one too many |

On the host: `cd taajfs && cargo test long_name` runs tests such as `a_long_name_takes_a_second_slot` and `the_first_long_name_locks_old_readers_out_before_it_exists`.

### Read more

- [094 Long names](../docs/journal/094-long-names.md)

---

## 10.9 Version 7: the free map on the disk, and hashed directories

### The idea

A file system needs to know which blocks are **free**. A **free map** (or bitmap) is one bit per block: 1 in use, 0 free. If it is not stored, it must be worked out at mount by walking every file, which grows with the size of the tree.

Finding a name in a directory stored as a **list** means reading from the start until the name is found: cost grows with the directory. A **hashed** directory computes a number from the name (a **hash**) and looks only in one **bucket**. A **B-tree** is the other common answer.

### An analogy

A car park can count free spaces by walking every floor, or keep an occupancy board at the entrance. A phone book can be read from page one, or opened at the tab for the name's first letter.

The analogy breaks for the board: in a copy-on-write file system, the board itself may never be written over, so each update needs a new board, and the new board takes a space of its own.

### How TheTaaJ does it

Entry 190's benchmark measured what to bring down: mounting read about 2,100 blocks of a 32 MiB volume, and a name made in a directory of 2000 wrote 13 blocks.

**The free map (J73).** One index block (`JAFM`) holds the in-use bits of the first 31,616 blocks, about 123 MiB, so a small volume's whole map is one block. Chunks after it cover 32,768 blocks each. The superblock's first reserved word says where the index is. Each commit writes the map as it will be once the commit lands, copy-on-write like everything else:

- what only the old tree reached, and what was handed out since the last commit but is not in the new tree, becomes free;
- what only the new tree reaches becomes used;
- the map's own new blocks are used, the ones they replace free. A new block for one chunk can change another chunk, so this repeats until nothing more changes.

`taajfs/src/volume.rs:1045-1053`

```rust
    pub fn mount(device: D) -> Result<Volume<D>> {
        let mut volume = Self::open(device, None).map_err(|(_, error)| error)?;
        // Version 7: the map on the disk, if it reads as a sound one;
        // else - or below version 7 - the walk of the whole tree.
        if volume.sb.free_map() == 0 || volume.read_free_map().is_err() {
            volume.map = None;
            volume.stale_map = volume.named_by_map();
            volume.rebuild_free_map()?;
        }
```

A map is believed only if it holds together (right magic and chunk count, every chunk inside the volume, nothing past the end marked, the superblocks and its own blocks marked). A map that is not believed keeps its blocks out of use until the next commit writes a new one: "file data there could one day read as a map" (entry 230). The newest time on the volume, which mount used to learn from the walk, is kept in the index too.

**Hashed directories (J72).** Past four blocks (about 400 names), a directory on a version-7 volume becomes hashed: its first block is an index (`JAFH`) of buckets, each an ordinary chain. A name lives in bucket `FNV-1a(name) % buckets`. There are 16 buckets to start, doubled whenever a bucket would need a second block, up to 512 (256 at version 8). A lookup reads the index and one bucket; a change writes a new copy of that bucket and the index.

```
 directory "big" (hashed)
 ┌──────────────── index (JAFH) ────────────────┐
 │ bucket 0 ─► chain │ bucket 1 ─► chain │ ...  │
 └──────────────────────────────────────────────┘
 lookup("x"): FNV-1a("x") % buckets = 1  ─►  read bucket 1's chain only
```

At a commit, two hashed directories with the same number of buckets are compared bucket by bucket: a bucket both point to is the same blocks, so it is skipped.

Results (entry 230, exact block counts from fileserver's `blocks` example):

| Request | Before | After |
|---|---|---|
| A new file of 1 KiB, blocks written | 10.0 | 12.0 |
| An empty file made in a directory of 2000, blocks written | 13.3 | 6.1 |
| A file renamed in it | 22.0 | 5.0 |
| Mounting a volume, blocks read | 2,083 to 2,098 | 3 |

Timed under KVM, a lookup in a directory of 2000 went from 716 to 166 microseconds, and mounting a full volume from 16.2 to 2.1 ms. Small files got 10 to 18% slower to make, because every commit writes one more block (the map's index), and listing a big directory took twice as long, because buckets are half empty.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The first map bits | Inside the index block (entry 230) | A separate chunk even on a small volume: two blocks more per commit, 10 to 60% slower small files |
| Bucket count | 16, doubling as needed, up to 512 (entry 230) | A fixed 256: a directory of 2000 was 257 mostly empty blocks, more than the cache, and listing took 992 ms |
| Comparing trees at commit | Bucket by bucket (entry 230) | Whole directories: blocks read per new name went from 0 to 326 |
| A damaged map | Passed over for the walk; its blocks kept out of use until the next commit (entry 230) | Using it, or freeing its blocks at once |
| Checksums for the map | Left to version 8 (entry 230) | In version 7: they change the shape of every pointer, a format of its own |

### See it work

On the host (exact numbers, a few seconds once built):

```
cd fileserver && cargo run --release --example blocks
```

Entry 230's testing note: `Mounting ... 3` blocks read; a new name in a directory of 2000: about 6 blocks written.

`make fsbench64-test` (about a minute and a half): the mount of a full volume in about 2 ms under KVM. `make boot64-test`, then `tfstool dump build/serial64.log.disk` shows the free map line (entry 230 quoted `free map: index at block N, 0 chunks` at version 7).

### Read more

- [190 The file-system benchmark](../docs/journal/190-fsbench.md)
- [230 TaajFS version 7](../docs/journal/230-taajfs-7.md)

---

## 10.10 Version 8: checked blocks, big files, owners and symbolic links

### The idea

Copy-on-write protects against a **crash**: what was committed stays consistent. It says nothing about whether the disk gives back what was written. Disks, cables and controllers occasionally return wrong bytes, or write a block to the wrong place. A **checksum** is a short number computed from a block's bytes; if the bytes change, the number almost surely does. **CRC32** is a common 32-bit one.

Where to keep the checksum matters. If a block carries its own checksum, a block written to the wrong place still agrees with itself. If the **parent's pointer** carries the child's checksum, the whole tree checks itself from the superblock down. ZFS does this.

The other version-8 items:

- **64-bit sizes and block numbers**: 32 bits limit a file to 4 GiB.
- **Holes** (a **sparse file**): a pointer to "nothing" reads as zeros and costs no block.
- **Metadata**: owner, group, permission bits (**mode**), and the modified, changed and accessed times.
- A **symbolic link** is a small file whose content is a path; whoever opens it is sent to that path.

### An analogy

A parcel's weight is written on the delivery note, not on the parcel. If the parcel that arrives does not weigh what the note says, it is the wrong parcel or it was damaged, whatever the parcel's own label claims. A symbolic link is a forwarding address card.

The analogy breaks for "wrong parcel": a CRC catches accidents, not someone forging a parcel on purpose.

### How TheTaaJ does it

**Pointers carry checks.** At version 8 a pointer is 12 bytes: the block number (u64) and the CRC32 of the block. Every read through a pointer is verified:

`taajfs/src/volume.rs:1199-1219`

```rust
    /// A block read through a pointer: checked against the CRC32 the
    /// pointer carries, if it carries one (J74).
    ///
    /// On a volume of version 16 a block that cannot be read, or is not
    /// what was written, is read from its copy (`copy_of`) - which is
    /// believed only if it is what the pointer's check says. (A data
    /// block has no copy: the block there is another, and its check is
    /// not this one's.)
    fn read_checked(&mut self, (number, check): Ptr) -> Result<Block> {
        let primary = self.read(number).and_then(|block| verify(number, check, &block).map(|()| block));
        match primary {
            Err(error) if self.sb.copies() && check != 0 && number < self.sb.total_blocks => {
                let copy = copy_of(self.sb.total_blocks, number);
                match self.read(copy) {
                    Ok(block) if block_check(&block) == check => Ok(block),
                    _ => Err(error),
                }
            }
            result => result,
        }
    }
```

The parameter `(number, check): Ptr` **destructures** the pair right in the function signature. (The second half, reading a copy, came with version 16: section 10.34.) Copy-on-write makes this cheap: a parent is always written after its children, so it knows their checks when it is written, and a block never changes while anything points at it, so a check once written stays true (the header of `volume.rs`).

**Old blocks.** A volume is raised in place. A block written before version 8 has no known check; its new parent's pointer says 0, "unchecked", until the block itself is written again. `tfstool fsck --upgrade` rewrites every block in the new layouts. Summing every old block at the first change was tried first and failed: the first write into a 300 MiB file read all 77,000 data blocks, longer than init lets the file service go unanswered (entry 282).

**The new layouts.** `JAF8` directory blocks (64-byte slots, 63 to a block, the directory's own metadata in the first block's header), `JAI8` inodes (64-bit size, owner, group, mode, three times, a link count, and a depth of index: 0 means up to 334 pointers straight to data, 1 means index blocks of 341 pointers each, 2 means two levels), `JAH8` hashed directories, `JAM8` free maps (up to about 32 GiB). A pointer to block 0 is a hole.

**Symbolic links: followed by the client.** TaajFS never follows a link itself: a path through one is `NotDirectory`, reading one is `IsLink`. The file service answers `Link` with how much of the path it used and the target, and the client library goes on from there **through the program's own mounts** (section 10.18). After 8 links it gives up with `ELOOP`. The reason: an absolute target must mean what it means *to the program*, and only the program knows its namespace (entry 282).

**Metadata is stored, not enforced.** `chmod`, `chown` and times are kept and shown; enforcing them waits for users (K108, entry 282). Access times are off unless asked for, because otherwise every read would be a commit.

**fsck (E1).** `taajfs::check` checks the whole volume block by block and goes on past damage; repair is made of ordinary copy-on-write commits (section 10.25).

### Why this way

From entry 282's table:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where a block's check lives | In the pointer to it (12-byte pointers) | In the block itself: a misdirected write carries a right sum. A table of sums: one more structure to keep in step |
| Which checksum | CRC32 (`partition.rs` already had it) | BLAKE2s: no attacker to stop here, and it costs more. Fletcher: weaker for little gain |
| One version or several | One, 8, for J74-J77 and E1 together | Two format changes and two raising paths for one lane's work |
| A directory's metadata | In its first block's header | An inode per directory: every lookup through a directory would read one more block |
| Old blocks at the first change | Pointed to unchecked (0) until written again; `fsck --upgrade` to sum them all | Summing every old block then: the first write into a big old file read all of it, and timed out |
| Who follows a symbolic link | The client, from a `Link` answer | The file service: it cannot see the program's own mounts |
| Access times | Off unless asked for | On: every read would be a commit |
| Hard links | A separate item, version 9 | In this version: a directory entry points straight at an inode's block, and copy-on-write gives a changed inode a new block, so a second name would keep the old file |

A cost noted in entry 282: the CRC is computed a byte at a time through a table, about 600 MB/s. On the host an 8 MiB read took 14 ms at version 8 against 2 ms at version 7.

### See it work

On the host, after a run, with QEMU closed (entry 282's testing note):

```
tools/tfstool-rs/target/release/tfstool fsck build/taaj-disk.img
```

exits 0 when the volume is clean (1 when problems were found, 2 when it cannot be checked). `tfstool dump` shows `format version 8` and each file's mode and owner.

On TheTaaJ: `ls -l /` shows names, sizes and times. `make times64-test` checks modes, owners, times and links through libc (73 checks).

On the host: `cd taajfs && cargo test` includes "damage (a flipped byte anywhere) is an error, never data" and a 5 GiB file on a sparse 8 GiB volume (entry 282).

### Read more

- [111 The TaajFS items: speed, scale and checking](../docs/journal/111-fs-items.md)
- [282 TaajFS version 8](../docs/journal/282-taajfs-8.md)

---

## 10.11 Version 9: hard links

### The idea

A **hard link** is a second name for the same file. Both names are equal: writing through one is seen through the other, and the file is deleted only when its last name goes. Unix does this with a **link count** in the inode and directory entries that hold an **inode number**, looked up in an inode table.

In a copy-on-write file system a direct pointer is a problem: every change gives the inode a **new block**, so a second name holding the old block number would keep pointing at the old file.

### An analogy

Two doors into one room. Painting the room is seen from either door. The room is demolished only when both doors are bricked up.

The analogy fails for copy-on-write: here "painting" builds a new room next door. So instead of doors pointing at the room, both doors point at a room *number*, and a directory board says where room number N currently is.

### How TheTaaJ does it

Entry 321 added an **inode table**: a hidden directory in the root, whose entries are the files that have more than one name, each named by its number in hex. Its name begins with the DEL byte (`TABLE_NAME = "\x7finodes"`), which no path may hold (see `components` in section 10.7), so no client can reach it and no listing shows it.

- A file with **one** name is as before: no extra read, no change on the disk.
- At its **second** name, its inode moves into the table under a new number with link count 2, and both names become entries of kind `TYPE_LINKED` holding that number.
- A write through any name is redirected to the table's entry, in the one place where paths are rewritten (`rewrite_path_from`), so every name sees it.
- Removing a name lowers the count; at the last, the table's entry goes, and its blocks are freed at the commit.

`taajfs/src/volume.rs:4238-4251`

```rust
    pub fn link(&mut self, from: &str, to: &str) -> Result<()> {
        let (from_dirs, from_name) = split_leaf(from)?;
        let (to_dirs, to_name) = split_leaf(to)?;
        let entry = self.find_name(&from_dirs, from_name)?.ok_or(Error::NotFound)?;
        if entry.kind == TYPE_DIR {
            return Err(Error::IsDirectory);
        }
        if self.find_name(&to_dirs, to_name)?.is_some() {
            return Err(Error::Exists);
        }
        self.allow_name(to_name)?;
        self.allow_checksums()?;
        self.raise_version(VERSION_LINKS)?;
        self.change(|v| {
```

`self.change(|v| { ... })` runs the change as a closure; if it fails, `change` gives back every block the change had taken. That cleanup is written once, not at every call site.

Through the system: a `LINK` request (24) in the protocol, with the second path in the data field as `RENAME` does; `NotPermitted` (`EPERM`) from stores with no hard links, `/tmp` and FAT; libc's `link` and `linkat`; the `ln` program (`ln -s` for symbolic links); `tfstool link`.

### Why this way

From entry 321's table:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the table lives | A hidden directory in the root | A tree of its own from the superblock: a new superblock layout, and the free map's diff, the walks, the check and repair all taught a second tree |
| Which files are in it | Only those with two or more names | Every file numbered: a read more for every file, and every directory of every volume written again |
| Writes through a name | Redirected where the path is rewritten | At each operation: one place cannot be forgotten by the next operation added |
| A directory | Refused (`EPERM`) | As Unix: two parents is a loop waiting |
| `/tmp` and FAT | `NotPermitted` | `/tmp`'s store would need shared data and its sizes counted once |

### See it work

On TheTaaJ (`make run64`), typed by the boot test (`TEST_KEYS`, `EXPECT_MOVE`):

| Type | You should see |
|---|---|
| `write barn hay`, `ln barn hut`, `append hut thatched`, `cat barn` | `hay` then `thatched` |
| `rm barn`, `append hut roof`, `cat hut` | still the lines, ending `roof` |
| `ln docs hut2` | `ln: docs as hut2: is a directory` |
| `ln hut tmp/hut` | `ln: hut as tmp/hut: not under the same mount` |
| `rm hut`, `cat hut` | `cat: hut: no such file` |

On the host: `cd taajfs && cargo test` includes a power cut at every write of link, link again and unlink (entry 321).

### Read more

- [321 Hard links: TaajFS version 9](../docs/journal/321-taajfs-9.md)

---

## 10.12 Read-only files: a permission that is a place

### The idea

An operating system must decide who may change which files. Unix checks a user and permission bits at every `open`. A **capability** system works differently: what a program may do is decided by which handles it holds. A **capability** is an unforgeable reference that both names a thing and carries the right to use it.

### An analogy

A bank with two counters: one window where you can look at your statement, and one teller who can move money. Which counter you were sent to *is* your permission; nobody checks your name.

It stops short because a bank can see your face. A channel request carries no identity at all, which is the point.

### How TheTaaJ does it

The kernel knows nothing about files, so it cannot tell a "read" message from a "remove" message. Entry 022 weighed three options: the client says "I am read-only" (useless; a cheat leaves it out), the service keeps a table of clients (channels are anonymous on purpose), or **a different channel for each kind of access**. The third was chosen. `fs` listens on two request channels; requests on the second may only read.

The rule is checked once, at the door, before the operation runs and before the name is looked at. This is `fileserver/src/lib.rs:1478-1504`, shown in full:

```rust
pub(crate) fn answer_request(store: &mut impl Store, access: Access, request: &Request, out: &mut [u8], hidden: Option<(&str, usize)>) -> Result<usize, Status> {
    let request = *request;
    // Checked here, once, before anything is done - not in each
    // operation, where a new one could forget.
    let changes = matches!(
        request.op,
        protocol::WRITE
            | protocol::TRUNCATE
            | protocol::REMOVE
            | protocol::STALL
            | protocol::CRASH
            | protocol::MKDIR
            | protocol::RENAME
            | protocol::TOUCH
            | protocol::CHMOD
            | protocol::CHOWN
            | protocol::UTIMES
            | protocol::SYMLINK
            | protocol::LINK
            | protocol::ATTR_WRITE
            | protocol::ATTR_REMOVE
            | protocol::MKINDEX
            | protocol::RMINDEX
    );
    if changes && access == Access::ReadOnly {
        return Err(Status::ReadOnly);
    }
```

`matches!` is a **macro** (its name ends in `!`) that answers "does this value match any of these patterns?" as a `bool`. Every operation added later (`MKDIR`, `RENAME`, `TOUCH`, `CHMOD`, `LINK`, `ATTR_WRITE`, `MKINDEX` ...) joined this one list; that was its whole permission work (entries 026, 029).

Refusing before the name is examined matters: a read-only client that tries to remove `secret` gets `ReadOnly` whether or not `secret` exists, so the refusal does not leak which files exist (entry 022).

The shell gives programs one channel or the other: `with files COMMAND` grants the changing channel, `with readonly COMMAND` the reading one. Since entry 115 the idea goes further: a node opened from a read-only channel, or without `WRITE`, refuses every change, so a program can be handed **one file** to read and nothing else (section 10.17).

The same entry added `STALL`, a test request that makes the service answer and then sleep, to test clients facing a hung service. It is allowed only on the changing channel, capped at 30 seconds, and logged every time (entry 022).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where read-only lives | Which channel a request came on (entry 022) | A flag in the request: anyone can leave it out. A client table: channels carry no identity |
| Where it is checked | One list, before any operation runs (entry 022) | In each operation: the next one added could forget |
| Order of checks | Refused before the name is looked at (entry 022) | Answering `NotFound` or `ReadOnly` depending on the name: tells which files exist |
| A test hook for hangs | `STALL`, changing channel only, 30 s at most, logged (entry 022) | No hook: a hung service could not be tested on demand |

### See it work

On TheTaaJ (`make run64`), from entry 022's testing note and the boot test's `EXPECT_GIVEN`:

| Type | You should see |
|---|---|
| `with readonly given` | `given: the screen, and the files (N of them), to read only` |
| `write t hello` then `with readonly cat t` | `t: 6 bytes`, then `hello` |
| `with readonly write t gone` | `write: t: the files are read-only here` |
| `with readonly mkdir x` | `mkdir: x: the files are read-only here` |

On the host: `cd fileserver && cargo test` includes the refusal of every changing request on a read-only channel.

### Read more

- [022 Read-only files, a stalled service, and a kernel too big to boot](../docs/journal/022-read-only-files-a-stalled-service-and-a-kernel-too-big-to-boot.md)

---

## 10.13 The current directory: a place the file service never hears about

### The idea

The **current directory** (or working directory) is where relative names start. `notes` means "notes in the current directory"; `/notes` means "notes in the root". `..` means the parent. In Unix the kernel stores each process's current directory; `chdir()` is a system call and a child inherits its parent's.

### An analogy

You remember which aisle of the warehouse you are standing in, and tell the forklift driver "shelf 3 of aisle 12", never "shelf 3 here". The driver never needs to know where you are.

It stops being exact when someone removes aisle 12 while you stand in it: you still believe you are there, and only find out when you next ask.

### How TheTaaJ does it

Entry 028 weighed the places the current directory could live: the kernel (which knows nothing of files), the file service (which would hold state about clients, lost on restart, and cannot tell clients apart anyway), or **the client**. It chose the client. The file service still receives only whole paths; turning `../plan` into `docs/plan` happens before the request is sent, by one 12-line function:

`fileserver/src/path.rs:34-51`

```rust
pub fn resolve(directory: &str, path: &str) -> String {
    // Where to start: nowhere for a path from the root, else the names
    // of the directory. `chain` runs through one list of names and then
    // the other, as if they were a single path.
    let from = if path.starts_with('/') { "" } else { directory };
    // Views into the two strings: no name is copied until the join.
    let mut names: Vec<&str> = Vec::new();
    for name in from.split('/').chain(path.split('/')) {
        match name {
            "" | "." => {}
            ".." => {
                names.pop(); // at the root: nothing to pop, and no error
            }
            name => names.push(name),
        }
    }
    names.join("/")
}
```

It is a **stack of names**: a name is pushed, `..` pops one, `.` and empty names do nothing.

| I am in | I type | Result |
|---|---|---|
| `docs/notes` | `today` | `docs/notes/today` |
| `docs/notes` | `../plan` | `docs/plan` |
| `docs/notes` | `/welcome` | `welcome` |
| `docs` | `../../..` | `` (the root) |

(From entry 028.) `split` gives an **iterator**, and `chain` glues two iterators end to end; nothing is built in between. The function returns an owned `String` because the result is new text; the borrowed views (`&str`) cannot outlive the strings they look into.

It works on the **text alone**. That is correct only because, at the time, TheTaaJ had no symbolic links: with links, `a/..` may not be the directory `a` sits in. Entry 028 said this is the function that must change if links arrive. When they did (version 8), they were made the client's job too: the service answers `Link`, and the client re-resolves from the link's target (section 10.10).

**The shell** keeps one string and has `cd` and `pwd`. The check is one question to the service, "is that a directory?", over the read-only channel:

`user/src/bin/shell.rs:1114-1127`

```rust
    fn chdir(&self, argument: &str) -> Result<(), String> {
        let wanted = path::resolve(&self.directory.borrow(), argument);
        let Some(files) = self.look.as_ref().or(self.files.as_ref()) else {
            return Err(String::from("no file service"));
        };
        match files.stat(&wanted) {
            Ok((Kind::Directory, _)) => {
                *self.directory.borrow_mut() = wanted;
                Ok(())
            }
            Ok((Kind::File | Kind::Symlink, _)) => Err(String::from("not a directory")),
            Err(error) => Err(String::from(error.describe())),
        }
    }
```

`self.directory` is a `RefCell<String>`. The shell's methods take `&self`, a shared borrow, through which Rust normally forbids changes. `RefCell` moves that check to run time: `borrow()` gives a reader, `borrow_mut()` the one writer, and a conflict panics. The price is keeping borrows short (entry 028). `cd` must be a shell built-in: a program is another process, and changing its own directory would not change the shell's.

**Programs are told their directory** the way they are told their arguments: init puts it, as one message, in a channel handed to the program at start (`abi::startup::DIRECTORY`). `taaj::file_service()` reads it and builds the client's `Files` in that directory, so `cat`, `write` and `rm` understand `../plan` without a line of them changing.

**Which `ls` is `ls`?** A bare command name is not resolved against the current directory, or a file called `ls` in whatever directory you stand in would replace the real one. The shell looks in the root and then in `/bin` (section 10.20); a name with a `/` in it is a path.

**The directory can vanish.** The shell holds a name, not the directory. `cd gone`, then `rm ../gone`, then `ls` answers `ls: .: no such file or directory`; `cd ..` gets out (entry 028).

### Why this way

From entry 028's table:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the current directory lives | In the client (the shell; each program) | The kernel (knows nothing of files); the file service (per-client state, lost on restart) |
| How `..` is resolved | On the text, by a stack of names | Asking the disk at each step: needed only with symbolic links, and costs a request per name |
| `..` at the root | Stays at the root | An error: the result would depend on depth |
| Does the service accept `..` | No, still refused | A second, different resolver in the service |
| How a program learns the directory | A startup message, like the arguments | The shell rewriting arguments: it cannot know which words are paths |
| A bare command name | The program in the root (later root, then `/bin`) | The current directory first: a file there could replace `ls` |
| The directory as authority | A name only | A directory handle that confines the program: better, bigger, later (entry 120 built it, section 10.19) |

### See it work

On TheTaaJ (`make run64`), from the boot test's keys and `EXPECT_CD`:

| Type | You should see |
|---|---|
| `pwd` | `/` |
| `cd docs` then `pwd` | `/docs` |
| `write here inside` | `here: 7 bytes` |
| `cd deep`, `pwd`, `cat ../here` | `/docs/deep`, then `inside` |
| `append /docs/here more` | `/docs/here: 12 bytes` |
| `cd /welcome` | `cd: /welcome: not a directory` |
| `cd nowhere` | `cd: nowhere: no such file or directory` |
| `mkdir gone`, `cd gone`, `rm ../gone`, `ls` | `ls: .: no such file or directory` |

On the host: `cd fileserver && cargo test path` runs the tests of `resolve`.

### Read more

- [028 The current directory](../docs/journal/028-the-current-directory.md)

---

## 10.14 Moving versus copying

### The idea

**Moving** (renaming) a file changes **names**: the data stays where it is, and only directory entries change. **Copying** changes **data**: afterwards there are twice as many blocks.

A safe move must be **atomic**: at every instant, including the instant the power dies, the thing is wholly in the old place or wholly in the new one. Doing it by hand as "copy, then delete" leaves a moment with two copies; "delete, then write" leaves a moment with none.

POSIX's `rename()` also **replaces** an existing destination atomically. Programs depend on this to save safely: write `x.tmp`, then rename it over `x`.

### An analogy

Moving a book between shelves is changing its label in the catalogue; copying it is photocopying every page. One is a pen stroke, the other takes as long as the book is thick.

The analogy misses what makes a two-directory move hard: both catalogue cards must change together, or none.

### How TheTaaJ does it

**Rename in one commit.** A move between two directories changes two paths of the tree. Entry 029 rejected a clever "find the fork and patch both branches" in favour of two plain steps on an **uncommitted** tree: remove the entry from the old directory (producing a new root, written but not committed), then add it to the new directory *starting from that root*, then commit once. This is the end of `Volume::rename`:

`taajfs/src/volume.rs:6609-6617`

```rust
                // (What it replaces is taken out first here too: put
                // over a name of a file in the inode table, J109, it
                // would be written into the table, as a write is.)
                let mut without = v.rewrite_path(&from_dirs, from_name, None)?;
                if target.is_some() {
                    without = v.rewrite_path_from(without, &to_dirs, to_name, None)?;
                }
                v.rewrite_path_from(without, &to_dirs, to_name, Some(moved))?
            };
```

Why it is safe: the intermediate tree, where the file is in neither place, really is on the disk for a moment, but nothing points at it. After a power cut, mount follows the old superblock and counts those blocks as free. "Atomic is about what is reachable, not about what is written" (entry 029). No data block is touched: the moved entry keeps the same inode, size and kind.

**What a move refuses**, checked before anything is written:

`taajfs/src/volume.rs:6566-6576`

```rust
        if entry.kind == TYPE_DIR {
            // Inside itself: the way to the new place leads through the
            // old one. (Slices compare element by element.)
            let through = from_dirs.len() + 1;
            if to_dirs.len() >= through && to_dirs[..through - 1] == from_dirs[..] && to_dirs[through - 1] == from_name {
                return Err(Error::IntoItself);
            }
            if to_dirs.len() + 1 + self.height((entry.inode, entry.check))? > MAX_DEPTH {
                return Err(Error::Name);
            }
        }
```

A directory may not move into itself (it would be cut loose from the tree), and a move may not bury directories deeper than 16 levels (the next mount would refuse the volume). The second was found by listing the invariants `mkdir` protects and asking, for each, whether `rename` could break it without calling `mkdir` (entry 029). `to_dirs[..through - 1]` is a **slice**, a view of part of a list; `==` on slices compares them element by element.

**Replacing.** Entry 029 first refused to replace an existing destination, so a typo could not destroy a file. Entry 101 changed this to POSIX's rule because compilers, `make` and editors depend on write-then-rename: a file over a file, or a directory over an *empty* directory, in the same commit; other pairs are refused (`IsDirectory`, `NotDirectory`, `NotEmpty`).

**`mv`** is now `mv FROM... TO`: one `RENAME` request per source; if `TO` is a directory, each source goes into it (`user/src/bin/mv.rs`). "Into a directory" is decided in the program, by a `stat` first, not in the service: "a convenience belongs in the program that offers it" (entry 029).

**`cp`** is an ordinary client loop: read the source, append to the destination. It is **not atomic**: a power cut in the middle leaves a short copy. A truly atomic copy would need two entries sharing blocks (a "reflink"), which would end the rule that a block belongs to exactly one file; entry 029 left that as a format decision of its own. Since entry 093, `cp` gathers a megabyte before each append, so a big copy is a few commits, not one per kilobyte.

Between two mounts (two file services) a rename fails with `EXDEV`, as between two file systems on Unix (section 10.18).

### Why this way

From entries 029 and 101:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How a move across directories stays atomic | Two rewrites, the second on the first's uncommitted root; one commit | Finding the fork and patching both branches: fewer blocks written, many more cases |
| Destination exists | Replaced as POSIX does (entry 101; first refused in entry 029) | Refusing: every safe save needed a `remove` first, with a moment where `x` did not exist |
| A directory into itself | Refused, by comparing names | (It would orphan the directory) |
| Depth after a move | Checked: place + height within 16 | Not checking: the volume would stop mounting |
| The second path in the protocol | In the data field | A new request layout |
| "Into a directory" | In `mv`/`cp`, by a `stat` first | In the service: a command-line habit, not a file-system fact |
| `cp` | A client loop of read and append | Shared blocks (a reflink): a format change that needs its own thinking |

The cost entry 029 noted: the shared part of the two paths is written twice, so a move on a completely full disk can fail with "the file system is full" though it keeps no space.

### See it work

On TheTaaJ (`make run64`), from the boot test's keys and `EXPECT_MOVE`:

| Type | You should see |
|---|---|
| `write home yes`, `mv home house`, `cat house` | `yes` |
| `mv house docs`, `ls docs/house` | `       4  docs/house` |
| `cp welcome docs` | `docs/welcome: 20 bytes` |
| `mv docs docs` | `mv: docs to docs/docs: a directory cannot be moved into itself` |
| `mv docs rooted` (a file) | `mv: docs to rooted: not a directory` |
| `mv none x` | `mv: none to x: no such file or directory` |
| `cp docs x` | `cp: docs: is a directory` |
| `mv one` | `usage: mv FROM... TO` |
| `with readonly mv rooted x` | `mv: rooted to x: the files are read-only here` |

On the host: `tools/tfstool-rs/target/release/tfstool mv IMAGE FROM TO` renames on an image. `cd taajfs && cargo test rename` runs the volume's rename tests.

### Read more

- [029 Moving and copying](../docs/journal/029-moving-and-copying.md)
- [101 TaajFS version 6 (the rename that replaces)](../docs/journal/101-taajfs-6.md)

---

## 10.15 Faster writes through memory objects

### The idea

When every operation has a fixed cost, the way to go faster is to do **fewer operations**, each carrying more. On TaajFS each change costs a new data block, a new inode, new directories up to the root and a superblock with two flushes, whether it changes one byte or a megabyte. So the size of each write request decides the speed.

### An analogy

Sending a book as a thousand postcards, each needing its own stamp and its own signature on delivery, versus sending it in one box by courier.

The analogy holds well; it only hides that the courier's box must be checked carefully on arrival, because the sender packed it.

### How TheTaaJ does it

Entry 093 measured five ways of writing a megabyte; all took about 2.4 s, which said the cost was per request, not per byte. A request carried at most one message, about 1 KB then. Four changes followed:

- **`WRITE_FROM`** (request 15): the bytes travel in a memory object lent with the request, up to 1 MiB per request, one commit per request.
- **Streams gathered**: when a program's output goes into a file, `fs` takes every message already waiting on that stream (up to 64) and adds them in one write.
- **stdio**: `fopen` gives a file a 64 KB buffer.
- **`cp`** gathers 8 MiB and writes them at once (cp-big-1).

The client side copies the data into a new memory object, then lends it, read-only, once per megabyte. It sends eight of those requests before it takes any answer, so the service finds them waiting and commits them as one group:

`user/src/files.rs:1171-1203`

```rust
fn write_through_memory(channel: Handle, patience: u64, name: &str, offset: u64, data: &[u8]) -> Result<u64, FileError> {
    let memory = crate::memory_create(data.len() as u64).map_err(FileError::Unreachable)?;
    let filled = crate::memory_map(memory, true).map(|base| {
        // SAFETY: the object is at least data.len() bytes, mapped
        // writable, and ours alone until unmapped.
        unsafe { core::ptr::copy_nonoverlapping(data.as_ptr(), base, data.len()) };
        let _ = crate::memory_unmap(base);
    });
    // ...
    let mut starts = (0..data.len()).step_by(protocol::WRITE_FROM_MAX).peekable();
    while starts.peek().is_some() && written.is_ok() {
        let mut answers: [Handle; WRITES_IN_FLIGHT] = [0; WRITES_IN_FLIGHT];
        let mut sent = 0;
        for start in starts.by_ref().take(WRITES_IN_FLIGHT) {
            let length = (data.len() - start).min(protocol::WRITE_FROM_MAX);
            let place = [(start as u64).to_le_bytes(), (length as u64).to_le_bytes()].concat();
            let request = Request { op: protocol::WRITE_FROM, name, number: offset, data: &place };
            match crate::duplicate(memory, crate::rights::READ | crate::rights::TRANSFER)
                .map_err(FileError::Unreachable)
                .and_then(|lent| send_request(channel, request, &[lent]))
```

`unsafe` marks code the compiler cannot check, here copying raw bytes to an address. Rust requires the programmer to say so, and the project's habit is a `SAFETY:` comment saying why it holds. `step_by` gives the start of each megabyte with no counter to get wrong (entry 093).

The service checks everything before touching the store, inside a closure called at once so that `?` can be used for every early refusal:

`fileserver/src/lib.rs:1540-1553`

```rust
    let written = (|| {
        if access == Access::ReadOnly {
            return Err(Status::ReadOnly);
        }
        let start = request.data.get(..8).and_then(protocol::number).ok_or(Status::BadRequest)?;
        let length = request.data.get(8..16).and_then(protocol::number).ok_or(Status::BadRequest)?;
        let start = usize::try_from(start).map_err(|_| Status::BadRequest)?;
        let length = usize::try_from(length).map_err(|_| Status::BadRequest)?;
        if length > protocol::WRITE_FROM_MAX {
            return Err(Status::BadRequest);
        }
        let bytes = start.checked_add(length).and_then(|end| from.get(start..end)).ok_or(Status::BadRequest)?;
        store.write(request.name, request.number, bytes)
    })();
```

`start.checked_add(length)` matters: a hostile client could send `u64::MAX`, and plain `+` would wrap round to a small number that passes the bounds check. A host test sends exactly that (entry 093).

Results (entry 093, x86_64 in QEMU, about 1 MB each):

| Write | Before | After |
|---|---|---|
| `write()`, 64 KB at a time | 2.41 s | 0.24 s |
| stdio, 100-byte lines | 2.39 s | 0.25 s |
| a stream, `pipes lines 100000 > d.txt` | 2.36 s | 0.39 s |
| `cp d.txt e.txt` | 4.44 s | 0.36 s |

The reverse direction already existed: `READ_INTO` (request 11) fills a lent memory object with up to 4 MiB of a file, which is how programs are loaded.

### Why this way

From entry 093's table:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How big writes travel | A memory object, like `READ_INTO` | Many messages in one "transaction": fs would hold half a change between requests, and a client dying in the middle would leave it hanging |
| When fs commits | Still before answering: every answered write is on the disk | Write-back (answer first, commit later): an error such as "disk full" could no longer reach the `write()` that caused it. (write-batch-1 took write-back after all: TaajFS gives a held write its blocks and counts its quota when it is made, so "disk full" still reaches the `write()`; only a disk error at the later commit cannot, and that is told at the next fsync.) |
| The largest `WRITE_FROM` | 1 MiB | 4 MiB like `READ_INTO`: writing is slower, and fs must answer others within init's 4 seconds |
| Gathering stream messages | What is already waiting, up to 64 | Waiting a little for more: a program that writes one line and waits for its reader would wait for nothing |
| stdio's buffer | 64 KB for files, `BUFSIZ` for the rest | Raising `BUFSIZ`: programs size arrays by it, and screen output would come in lumps |

### See it work

On TheTaaJ (`make run-disk`, then `make run64`), from entry 093's testing note:

| Type | You should see |
|---|---|
| `time with files cp src/tcc/tccgen.c copy.c` | `copy.c: 273655 bytes`, then `took 0.xx s` (0.17 s in the entry's scripted boot) |
| `with files wc copy.c` | `9197 lines, 32363 words, 273655 bytes` |

On the host: `cd fileserver && cargo test writes_from_memory` (both stores; past the object, wrapping round, more than 1 MiB and the read-only channel are each refused and change nothing).

### Read more

- [093 Faster writes](../docs/journal/093-faster-writes.md)

---

## 10.16 Group commits

### The idea

A **flush** is the slowest thing a disk does. If every request commits on its own, many programs writing at once cause many flushes in a row, each waiting for the last. A **group commit** puts the changes of all requests that are already waiting into one commit, with one set of flushes. Databases have done this for decades. The rule that must survive: a reply still means "it is on the disk".

### An analogy

A lift that waits for everyone already standing in the lobby before it leaves, instead of carrying one person per trip. Nobody waits for people who have not arrived yet.

The analogy stops at failure: if the lift breaks down, everyone in it is affected, so every request in a failed group must be told it failed.

### How TheTaaJ does it

The file service's loop (shared by `fs`, `tmp`, `dev`, `proc` and `mnt`) holds the store, serves the request that woke it and every request already waiting, up to 32, then commits once and only then sends the answers:

`user/src/bin/common/serve.rs:888-972`

```rust
        // The group: this request, and every one already waiting.
        service.store.hold();
        service.must_commit = false;
        service.made = false;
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
            // Requests waiting share this group's commit. With nothing
            // held there is no commit to share: answered now, without the
            // look - a system call, 17 us under KVM (smallfiles-2). The
            // next ones are the next group's, served as soon.
            // (Nor where this group has nothing of its own to commit:
            // only reads - whatever the store says it may hold, /dev and
            // memory saying yes - or only files made while they may wait
            // (the default; not with etc/fs-no-defer). A change, or a file made while they may
            // not, looks - smallfiles-3.)
            let commits = service.must_commit || (service.made && !service.defer);
            if !commits || !service.store.holds_changes() {
                break;
            }
            let more = taaj::port_wait(port, &mut keys, Some(taaj::ticks()));
            service.times.lap(POLL);
            match more {
                Ok(Some(_)) => from = keys[0],
                _ => break,
            }
        }
        // (A group of more than one: the steps after it are counted to
        // its last request.)

        // Only files made, empty, by OPEN (smallfiles-3): answered now,
        // committed with the next change, at the next request on an open
        // file, or when DEFER_TICKS have passed - POSIX promises no more
        // of a file made until fsync, and Linux keeps no more without one.
        // A crash before loses an empty file nobody wrote to.
        // (Only where a file was made, now or before and still held: a
        // store that holds nothing, or says it might - /dev, memory -
        // answers as before.)
        if service.defer && !service.must_commit && (service.made || deferred.is_some()) && service.store.holds_changes() && stall.is_none() && end.is_none() {
            service.times.answered_early = true;
            service.times.lap(COMMIT);
            for answer in answers.drain(..) {
                answer.send();
            }
            service.times.lap(SEND);
            // The watches are told once it is on the disk; the MAP cache
            // forgets what changed now.
            service.maps.forget_changed(&service.nodes);
            deferred.get_or_insert(taaj::ticks() + DEFER_TICKS);
            service.times.lap(UPKEEP);
            continue;
        }
        deferred = None;

        // On the disk, then answered.
        let committed = service.store.commit_held();
        service.times.lap(COMMIT);
        if let Err(status) = committed {
            // Every answer said what its request did, and none of it is
            // on the disk: each is told so instead. What this service
            // keeps in memory - the open files' paths, renamed with the
            // tree - is no longer what the disk holds, so it ends, and
            // init starts it again from what the disk does hold.
            println!("[{name}] cannot write the disk: {}; {} requests answered with that, and ending", status.describe(), answers.len());
            for answer in answers.drain(..) {
                answer.refuse(status);
            }
            return 3;
        }
        for answer in answers.drain(..) {
```

`port_wait` with a deadline of "now" (`Some(taaj::ticks())`) asks "is anything else already waiting?" without sleeping. A program alone never waits for a group: its next request comes only after its answer, so its group is a group of one. The look is asked only for a group that will commit something of its own (entries 494, smallfiles-2 and -3): a group of reads has no commit to share, on any store - `/dev` and memory included - and the look is a system call that cost 17 µs under KVM, at every request. An OPEN that only made an empty file is answered before its commit, and committed with the next change, the next request on an open file, or 10 to 20 ms later (smallfiles-3). It was off at first: it made a small file faster to make, and every later request in the guest slower. The slower requests were the block cache's blocks, each its own allocation on the heap; with the cache's blocks in one arena they read as fast as before, and the deferral is the default (block-arena-1). A file `etc/fs-no-defer` on the store turns it off. Since write-batch-1 plain writes (WRITE, WRITE_FROM, WRITE_WHOLE, TRUNCATE, a stream's bytes, an OPEN that empties a file) are held the same way, for at most 50 ms (`fileserver::writeback`); a request judged "now" - fsync's STAT with `STAT_SYNC`, and every other change - commits everything held first, a read asks nothing, and a close no longer commits. libc's `fsync`, `fdatasync`, `syncfs` and `sync` send that STAT; a SIGTERM (a switch-off, `service stop`) makes the service commit and end. The steps of each request can be timed: with a file `etc/fs-times` on the store when the service starts, it says every 1000 requests where each kind of request's time went (`[fs] times, STAT x1000: receive N, outputs N, serve N, ...`).

Inside TaajFS, `hold` makes `commit` record the new root as **pending** instead of writing a superblock; the next change builds on the pending tree, and `commit_held` publishes the last one:

`taajfs/src/volume.rs:2330-2346`

```rust
    fn commit(&mut self, new_root: Ptr) -> Result<()> {
        let (new_root, counted) = self.count_quotas(new_root)?;
        if self.holding {
            self.pending = Some(new_root);
            if counted.is_some() {
                self.quotas = counted;
            }
            return Ok(());
        }
        self.commit_as(new_root, self.sb.version)?;
        if counted.is_some() {
            self.quotas = counted;
        }
        #[cfg(test)]
        self.quotas_against_walk()?;
        Ok(())
    }
```

Three things had to be right (entry 226): a request that fails in the middle of a group must not free the earlier held changes' blocks (the free map rebuild walks the pending tree too); a version raised in the middle of a group first commits what is held (see `raise_version` in section 10.6); and a group whose commit fails answers every request with `DiskError`, then `fs` ends so init restarts it from what the disk holds.

Numbers (entry 226): eight programs each making a 1 KiB file needed 0.5 flushes per file instead of 4.0. With four writers at once, small files were 22% faster emulated and 18% on two CPUs under KVM. The test disks use QEMU's `cache=unsafe`, which answers flushes without waiting, so on a real disk the saving is larger than these times show.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who is in a group | Only requests already waiting, up to 32 (entry 226) | Waiting for more: a lone program would be slowed for nothing |
| Meaning of an answer | Unchanged: sent after the group's commit (entry 226) | Answering first: an answer would no longer mean "on the disk" |
| A failed group commit | Every request told `DiskError`; the service ends and is restarted (entry 226) | Carrying on: its memory (open files' paths) no longer matches the disk |
| Without `hold` | Every call commits before it returns, as the C tool does (entry 226) | Always holding: `crosscheck.sh` could no longer compare the two tools |

Not done (entry 226): each change in a group still writes its own copy of the directories above it; only the superblock and flushes are shared.

### See it work

On the host:

```
cd taajfs && cargo test held
cd fileserver && cargo run --release --example blocks
```

The second prints the `8 programs at once` rows, with 0.5 and 0.2 flushes per file (entry 226).

`make fsbench64-test` prints `fsbench: small files, 1 KiB, 200 of them from 4 threads at once: made and written N us each`, and a column for it in the summary table.

### Read more

- [226 Group commits](../docs/journal/226-group-commits.md)

---

## 10.17 Open files as handles: OPEN gives a channel

### The idea

An **open file** in Unix is an object in the kernel: a **file descriptor** points at it, it points at the file's inode, and it keeps the **offset**. Because it points at the file and not at the name, a program that has a file open keeps reading the same file even if it is renamed, and even if it is **unlinked**: the data stays until the last descriptor closes. Descriptors can also be handed to child processes.

### An analogy

Having the book in your hands versus having its call number. If the library re-shelves the book, a call number leads you to whatever is on that shelf now; the book in your hands is still the book.

The analogy breaks for removal: a removed book here is not destroyed while you hold it, it waits in a back room until the last reader gives it back.

### How TheTaaJ does it

Before entry 115 an open file was a path, an offset and flags kept by libc; the service remembered nothing. Renaming a file made the next read find whatever had that name now. Entry 115 added **`OPEN`** (request 16): it names a path and flags (`READ`, `WRITE`, `DIRECTORY`, `CREATE`, `EXCLUSIVE`, `TRUNCATE`) and brings one end of a new channel. The service keeps that end; every later request on it is about that file or directory.

The service keeps a table of **nodes**, one per channel:

`fileserver/src/nodes.rs:86-101`

```rust
pub struct Node {
    /// Where it is now, from the root of the volume ("" is the root).
    pub path: String,
    pub kind: Kind,
    /// What its channel allows.
    pub access: Access,
    /// Whether it was opened from a channel that may change files: then
    /// it may be marked changed now (TOUCH) even if it was opened only to
    /// read, as POSIX lets anyone who may write a file stamp it
    /// (futimens on a descriptor opened O_RDONLY).
    pub may_touch: bool,
    /// A file removed while open: it waits in REMOVED.
    removed: bool,
    /// A directory that was removed: there is nothing here any more.
    gone: bool,
}
```

Slots 0 and 1 are the root, open to change and open to read: the service's two request channels. So **every channel speaks one protocol**: a file's channel takes requests with no name; a directory's channel takes names inside that directory:

`fileserver/src/nodes.rs:163-183`

```rust
    pub fn resolve(&self, id: NodeId, name: &str) -> Result<(String, Access), Status> {
        let node = self.get(id).ok_or(Status::BadRequest)?;
        if node.gone {
            return Err(Status::NotFound);
        }
        if names(name).next().is_none() {
            return Ok((node.path.clone(), node.access));
        }
        if node.kind == Kind::File {
            return Err(Status::NotDirectory);
        }
        let path = if node.path.is_empty() { names(name).collect::<Vec<_>>().join("/") } else { format!("{}/{}", node.path, names(name).collect::<Vec<_>>().join("/")) };
        // Reached through a name: REMOVED is the service's own.
        if names(&path).next() == Some(REMOVED) {
            return Err(Status::NotFound);
        }
        if path.len() > protocol::NAME_MAX {
            return Err(Status::BadName);
        }
        Ok((path, node.access))
    }
```

Because `..` was never a valid name in the protocol, a name on a directory's channel cannot climb out of that directory. That property is what sections 10.18 and 10.19 build on.

**Following the file.** The stores still work by path. After a successful rename, every node whose path is the old one, or under it, gets its path rewritten. A removal of an open file only takes its name away: the file is renamed into a hidden directory, `.taaj-removed`, until its last channel closes ("NFS's silly rename, done by the service itself", entry 115). If the service stops with files there, `Nodes::new` empties it at the next start, as Unix empties its orphan list at mount.

**The offset stays in the client**, in libc: every read says where it reads from. **libc's descriptors** hold a `taaj::files::File` shared through an `Arc` (Rust's reference-counted shared pointer); when the last `dup` of a descriptor goes, the `File` is dropped and its `Drop` closes the channel. A descriptor handed to a child by `posix_spawn` is the file's channel, not its name.

**Waiting on many channels.** The service waits on every open file's channel. Entry 115 raised the kernel's single-wait limit from 32 to 256 and capped open files at 200. Today the service waits through one **port** (the loop above uses `port_wait`), and `OPEN_MAX` is 768 (`fileserver/src/lib.rs`).

### Why this way

From entry 115's decisions:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where open files are kept | A table in the file service; the kernel sees only channels | Kernel open-file objects: against the pure microkernel |
| How a node follows its file | Paths kept up to date on rename | Opening by inode number: a second way into every store; at the time a format change |
| A removed open file | Set aside in `.taaj-removed` | An unlinked inode outside the tree: before version 7 mount would have reused its blocks |
| Protocol | One protocol, the root as a directory | A second protocol for open files |
| The offset | In the client | In the service: a place per channel, shared with children in ways POSIX only half promises |
| Stamping a file opened to read | Allowed if opened from a changing channel (`may_touch`) | Refusing: stricter than POSIX; `clib`'s `futimens` check caught it |

What it costs: one more channel per open file, and the service waiting on many channels.

### See it work

On TheTaaJ (`make run64`): `with programs handles` prints `handles: 45 checks, all passed` (the count is the `check(` calls in `kernel/kernel64/scripts/handles.c`, minus one). `echo hello > note`, `mv note memo`, `cat memo` prints `hello`.

On the host: `cd fileserver && cargo test nodes` runs `open_files_follow_their_file_in_memory`, `..._on_disk` and `a_removed_open_file_left_by_a_stop_is_removed_at_the_start` (entry 115).

Automated: `make handles64-test` and `make aarch64-handles-test`; one boot per architecture runs `handles.c`, `namespace.c`, `at.c`, `tmp.c`, `dev.c` and `proc.c`.

### Read more

- [115 Open files as handles](../docs/journal/115-file-handles.md)

---

## 10.18 A namespace per process: mount and unmount

### The idea

A **namespace** is the map from path names to the things they name. **Mounting** attaches a file system at a path (a **mount point**), so that everything under that path comes from it. In classic Unix there is one mount table for the whole machine, kept by the kernel; Linux later added mount namespaces per group of processes. Plan 9 went further: every process has its own namespace, built from the file servers it holds connections to.

### An analogy

Each worker in an office has a personal map of the filing cabinets, with sticky notes like "the drawer labelled /tmp is really that cabinet in the basement". Two workers can have different notes; the cabinets do not know about either map.

The analogy stops at sharing: a new worker starts with a copy of their manager's notes, and from then on the two copies are separate.

### How TheTaaJ does it

A pure microkernel has no file systems to mount. But since entry 115 a directory is a channel a program holds. So a mount is **a path and a directory handle, in the program's own memory** (entry 118). The table lives in `taaj::files::Files`, the client library both libc and Rust programs use, and every request goes through `route`:

`user/src/files.rs:267-278`

```rust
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

1. The name is resolved against the current directory, `..` included, by text (section 10.13). That is where `..` crosses mounts: `/m/..` is `/`, whatever is mounted at `/m`.
2. The **deepest** mount the path is under wins (`max_by_key` on the length of the mount path).
3. What goes on the wire is the rest of the path, a name inside the mounted directory. The service's `Nodes::resolve` never lets it out of that directory.

The iterator chain reads left to right: take each mount, keep those the path is under (`filter_map` both filters and transforms), and pick the one with the longest path.

The rules a C program sees (entry 118): `rename` between two mounts fails with `EXDEV`; a mount point cannot be removed or renamed (`EBUSY`); a listing shows a mount in its parent directory even if nothing there has that name. The C calls are `taaj_mount(at, directory, flags)` and `taaj_unmount(at)` in `taaj.h`; `TAAJ_MOUNT_READ_ONLY` makes everything under the mount read-only.

**A `Files` is never changed in place.** `mounted`, `unmounted` and `moved_to` (chdir) each return a new one, sharing the directories through `Arc`. libc keeps the current one in an `Arc<Files>` and swaps it, so a thread in the middle of a request finishes it with the namespace it started with (entry 118).

**A child gets its parent's mounts.** `posix_spawn` sends each mount, with a copy of its directory's channel, on the channel that already carries descriptors 3 and up. The child's libc reads them before `main`. After that the two tables are separate.

Every program's own start builds its namespace this way:

`user/src/lib.rs:2154-2161`

```rust
pub const MOUNTS: [(&str, &str, &str); 6] = [
    ("/tmp", "tmp", "tmp.look"),
    ("/mnt", "mnt", "mnt.look"),
    ("/efi", "efi", "efi.look"),
    ("/dev", "dev", "dev"),
    ("/system", "packages", "packages"),
    ("/proc", "proc", "proc"),
];
```

Each place, then the service mounted there for a program that may change files, then the one for a program that only reads. `taaj::with_mounts` mounts each of them; `file_service` uses it for every program, and the shell for its own listing, so its wildcards and `cd` reach the same places (shell-glob-1).

Each mount happens only if the program was given that service by name (section 10.20).

### Why this way

From entry 118's decisions:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the namespace lives | In the client library | A "mount service" every name goes through: one more hop per request, and one more program everything depends on |
| The call | `taaj_mount(at, directory, flags)` | Linux's `mount(source, target, type, ...)`: there is nothing to start; the directory is already served |
| What a mount follows | The directory, opened once at mount time (a bind mount) | The name: a renamed directory would vanish from the mount |
| How a child gets mounts | On the descriptors channel, before `main` | A new startup handle every starter of programs must know |
| A mount point that does not exist | Allowed, as Plan 9 | Unix's rule: a sandbox mounting at `/data` would have to make `/data` in a tree it cannot write |

### See it work

On TheTaaJ (`make run64`): `with programs namespace` prints `namespace: 38 checks, all passed`. In the boot test, `ln hut tmp/hut` answers `ln: hut as tmp/hut: not under the same mount`.

On the host: `cd kernel/abi && cargo test` includes `a_mount_goes_with_the_descriptors` (entry 118).

### Read more

- [118 A namespace per process](../docs/journal/118-namespaces.md)

---

## 10.19 Names from a directory, and a program given one directory

### The idea

POSIX added `openat` and its family in 2008. `openat(dirfd, "b.o", ...)` opens a name **relative to an open directory**, wherever that directory has been moved since. It serves two purposes: tools such as `find` and `rm -r` cannot be tricked into acting on the wrong files by a rename in the middle; and **sandboxes** (FreeBSD's Capsicum, Linux's `openat2` with `RESOLVE_BENEATH`, WASI) give a program one directory descriptor and nothing else.

### An analogy

Being handed the key to one room of a building, and no map of the building. Everything you can reach, you reach from that room.

It stops being exact because a key could be copied or lost; a handle in a capability system cannot be forged, and holding nothing else really means reaching nothing else.

### How TheTaaJ does it

Entry 120 added the `*at` calls to libc (`openat`, `fstatat`, `mkdirat`, `unlinkat`, `renameat`, `faccessat`, `utimensat` and others). The old calls became the new ones with `AT_FDCWD`: `stat(p)` is `fstatat(AT_FDCWD, p, 0)`, so each operation has one implementation. Where a name goes (`libc/src/at.rs`, `place`):

- a name from the root, or `AT_FDCWD`: the namespace, as every other call;
- a plain name (`"f"`, `"sub/g"`): **on the directory's own channel**, so it is a name in that directory wherever it is now;
- a name with `..`: by name in the namespace, from where the directory was opened, because a directory's channel takes no `..`.

A `Files` made on a directory's channel is a whole client library rooted there, which worked at once because every channel speaks the same protocol (section 10.17).

**The sandbox.** `posix_spawn_file_actions_addroot_np(actions, path)` (in `spawn.h`, `_np` meaning non-portable) starts a program whose whole tree is one directory: its channel is mounted at `/`, and its current directory is `/`. It also gets **a registry without `files` and `files.look`** (and, later, without `tmp`, `dev`, `proc`). So it holds no way to any file outside that directory. "A namespace is libc's, in the child's own memory, and a program can change it ... What a program holds is the only boundary in a capability system" (entry 120). The test does exactly that: the boxed child unmounts its `/` and finds nothing else to ask.

### Why this way

From entry 120's decisions:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Implementation | One per operation; old calls are `*at` with `AT_FDCWD` | Separate copies: `stat` and `fstatat` could drift |
| A name with `..` from a directory | By name in the namespace, from where it was opened | Following the real parent: needs the service to know a directory's parent |
| The sandbox's limit | `files` removed from the child's registry | Only from its namespace: a program can unmount `/` or skip libc |
| A directory descriptor's rights | The program's rights over that directory | "Read-only because opened `O_RDONLY`": every ported program would fail to create files through it |

### See it work

On TheTaaJ (`make run64`): `with programs at` prints `at: 30 checks, all passed` (entry 120; the count is today's `at.c`). `ls` afterwards shows no `atdir`, `moved`, `box` or `outside` left behind.

### Read more

- [120 Names from a directory, and a program given one directory](../docs/journal/120-openat.md)

---

## 10.20 /tmp in memory, /dev, /proc and /bin

### The idea

Unix-like systems have a few standard places:

- **`/tmp`**: scratch files that matter only while programs run. Linux usually mounts `tmpfs` there, files in memory, gone at shutdown.
- **`/dev`**: **device files** that are not files at all. `/dev/null` swallows writes, `/dev/zero` gives zeros, `/dev/urandom` random bytes, `/dev/full` fails every write with "no space".
- **`/proc`**: the kernel's numbers as text files: uptime, memory, one directory per process.
- **`/bin`**: programs, kept apart from users' files.

On Unix the first three are file systems inside the kernel. In a microkernel each can be a small service speaking the file protocol.

### An analogy

`/tmp` is a whiteboard wiped every night. `/dev/null` is a shredder slot; `/dev/zero` a tap of blank paper. `/proc` is a dashboard whose dials are read fresh every time you look.

The analogy breaks for `/proc/self`: a dashboard cannot know who is looking at it, and neither can the `/proc` service (below).

### How TheTaaJ does it

**`/tmp` (entry 126)** is the same `fs` program started a second time, under the service name `tmp`, with no registry. With no registry it cannot ask for `disk`, so it serves a `RamStore`. Today services are described in files:

`user/services/tmp.service:1-14`

```
# /tmp: the fs program with no registry, and so no disk - its files in
# memory. Restarted empty, as /tmp is after a reboot.
program fs
grant tmp.in receive
grant tmp.look.in receive
# The requests it died serving (K148): one that did twice is refused.
grant crashes read write
# Where it leaves its clients' channels - open files, watches - to
# take back when it is started again (K146). Right after `crashes`.
grant hold send receive
serves tmp tmp.out send delegable
serves tmp.look tmp.look.out send delegable
# Watched (K145), as fs is: "what does this channel allow?"
watch tmp.look.out files-access 200
```

It has two channels like `fs`, so a program given the disk's files read-only gets `/tmp` read-only too. Being a separate service makes `rename` out of `/tmp` fail with `EXDEV`, as on Linux.

**`/dev` (entry 127)** is a small service, `dev`, whose store is a table of five names:

`fileserver/src/dev.rs:139-149`

```rust
    fn read(&mut self, name: &str, _offset: u64, out: &mut [u8]) -> Result<usize, Status> {
        match device(name)? {
            Device::Null => Ok(0),
            Device::Zero | Device::Full => {
                out.fill(0);
                Ok(out.len())
            }
            Device::Random if (self.random)(out) => Ok(out.len()),
            Device::Random => Err(Status::DiskError),
        }
    }
```

A `match` arm can carry a **guard** (`if (self.random)(out)`): `Random` is answered with bytes only if the generator succeeded; otherwise the next arm gives an error. Zeros in place of random bytes "would be a key nobody knew was weak" (entry 127). `self.random` is a function the service passes in (`taaj::random`), so the crate makes no system calls and a host test can pass its own. `/dev/stdin`, `/dev/stdout`, `/dev/stderr` and `/dev/tty` are **libc's**, because they mean "this program's own descriptor", which a service cannot know.

**`/proc` (entry 188)** is a service, `proc`, holding the system handle (which can only look). Its store makes text on each request: `uptime`, `meminfo`, `cpuinfo`, `devices`, `stat`, `version` and `PID/status` (what `cpuinfo`, `devices` and `version` say: chapter [18](18-observability-and-debugging.md), section 12). Its store says `read_only()`, so every channel to it is read-only and an open to write fails at once with `EROFS`. `/proc/self` is resolved by libc into `/proc/PID`, because the service sees a channel, not a process; `/proc/self/exe` and `/proc/self/fd/N` are answered by libc alone.

**`/bin` (entry 187).** Programs moved from the root into `/bin` on the run disks and the shared test disk. Nothing in TheTaaJ changed for it: the shell's search and libc's `exec` already looked in `/` and then `/bin` (entries 100, 101):

`user/src/bin/shell.rs:2360-2370`

```rust
    fn program_path(&self, name: &str) -> String {
        if name.contains('/') {
            return path::resolve(&self.directory.borrow(), name);
        }
        let in_bin = alloc::format!("bin/{name}");
        let files = self.look.as_ref().or(self.files.as_ref());
        match files {
            Some(files) if files.size(name).is_err() && matches!(files.stat(&in_bin), Ok((Kind::File, _))) => in_bin,
            _ => String::from(name),
        }
    }
```

A kept run disk has old copies in the root, which would be found first; the Makefile's `put-program` removes the root's copy as it puts the new one in `/bin`, so one `make run64` migrates an old disk without touching the user's files.

**Who gets them.** Each is mounted in a program only if the program was given that service: the shell gives `tmp`, `dev` and `proc` with `files` (and `tmp=tmp.look` with `files=files.look`). A program in a box (`addroot_np`) gets none of them: "a box is what it was given" is easier to check than "what it was given, plus whatever seemed harmless" (entry 127).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| `/tmp`'s program | `fs` again, with no disk (entry 126) | A new `tmpfs` program: a second copy of the protocol to keep in step |
| `/tmp` as a separate service | Yes (entry 126) | A directory on the disk with a flag: fills the disk's cache, and a crash would not stay inside `/tmp` |
| `/dev/null` and friends | A service (entry 127) | libc pretending: programs without libc would find nothing |
| `/dev/stdout`, `/proc/self` | libc (entries 127, 188) | The service: it cannot know who is asking |
| `/dev`'s channels | One, no read-only one (entry 127) | A read-only `/dev` protects nothing and breaks `> /dev/null` |
| Search order | Root first, then `/bin` (entry 187) | `/bin` first: programs put in the root by hand would stop running by name |

### See it work

On TheTaaJ (`make run64`), from the entries' testing notes:

| Type | You should see |
|---|---|
| `echo hi > /tmp/x` then `ls /tmp` | `x` (reboot: `/tmp` is empty again) |
| `with programs tmptest` | `tmp: 11 checks, all passed` |
| `echo hi > /dev/null` | nothing |
| `ls /dev` | `full`, `null`, `random`, `urandom`, `zero` |
| `with programs devtest` | `dev: 24 checks, all passed` |
| `cat /proc/uptime` | two numbers, like `18.67 1.93` |
| `ls /` | `bin/`, `dev/`, `proc/`, `tmp/` among the directories, and no programs |

After a boot, on the host, `tfstool ls DISK tmp` must fail: nothing of `/tmp` is on the disk (entry 126).

### Read more

- [126 /tmp in memory](../docs/journal/126-tmp.md)
- [127 /dev](../docs/journal/127-dev.md)
- [187 Programs in /bin](../docs/journal/187-bin.md)
- [188 /proc](../docs/journal/188-proc.md)

---

## 10.21 GPT partitions

### The idea

A disk is often divided into **partitions**, each holding its own file system. A **partition table** says where each one starts and ends. The old **MBR** table sits in sector 0: four 16-byte entries with a one-byte type each. The **GUID Partition Table (GPT)**, used on nearly every disk since about 2010, sits in sector 1 with a backup copy at the disk's last sector. Each entry names its type with a 16-byte **GUID** (a globally unique identifier), and both the header and the entries carry a **CRC32**. Sector 0 then holds a "protective" MBR with one entry of type 0xEE covering the whole disk, so MBR-only tools see the disk as full.

### An analogy

A book's table of contents, printed twice: once at the front and once at the back, each with a checksum at the bottom of the page. If the front copy is torn, you use the back one.

The analogy is close; real books just lack the checksum.

### How TheTaaJ does it

`taajfs::partition::find_volume` (entry 236) looks for an MBR partition of type 0x7F first (the USB stick's layout, entry 145), and otherwise for a GPT partition of TaajFS's own type GUID, `63269D6B-DB35-4854-9CD8-787AF848B87B`, a random version-4 GUID made for it:

`taajfs/src/partition.rs:181-199`

```rust
pub fn find_partition_of(disk_sectors: u64, mbr_types: &[u8], gpt_types: &[[u8; 16]], read: &mut dyn FnMut(u64, &mut [u8; SECTOR]) -> bool) -> Option<(u64, u64)> {
    let mut sector0 = [0u8; SECTOR];
    if !read(0, &mut sector0) {
        return None;
    }
    if let Some(found) = mbr_partition(&sector0, disk_sectors, mbr_types) {
        return Some(found);
    }
    // A GPT disk says so in its MBR: an entry of type 0xEE.
    let protective = sector0[510] == 0x55 && sector0[511] == 0xAA && (0..4).any(|n| sector0[446 + 16 * n + 4] == PROTECTIVE_TYPE);
    if !protective || disk_sectors < 3 {
        return None;
    }
    // The primary table, or - if it is damaged - the copy at the end.
    match gpt_at(1, disk_sectors, read, gpt_types) {
        Some(found) => found,
        None => gpt_at(disk_sectors - 1, disk_sectors, read, gpt_types).flatten(),
    }
}
```

It reads through a closure (`read`) rather than a device, so the same code serves `fs` (through the disk driver) and `tfstool` (from an image file). `gpt_at` believes a table only when both CRCs say it is whole, and refuses headers that claim entries past the disk or a million of them. `Option<Option<...>>` distinguishes "no valid table here" (outer `None`) from "a valid table with no TaajFS partition" (inner `None`); `.flatten()` merges the two for the backup copy.

`tfstool gpt DISK IMAGE` makes a GPT disk whose one partition, starting 1 MiB in, holds a volume image. Its CRC32 is checked against the standard check value (`123456789` gives `CBF43926`), and `make tfscheck` holds the tool to `sgdisk` and `sfdisk` (`gpt-check.sh`).

### Why this way

Entry 236 has no decisions table; the choices below are from its "What it is" and "Checked", and the rejected options in the first two rows are inferred.

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which table first | The MBR's 0x7F entry, then GPT (entry 236) | GPT only: the boot stick's layout is MBR |
| TaajFS's type | A GUID of its own (entry 236) | Borrowing another system's type: other tools would take the partition for theirs |
| A damaged primary table | The backup at the last sector, as the UEFI specification says (entry 236) | Giving up: the backup exists for exactly this |
| Trust | Both CRCs must hold; sizes and counts checked before reading (entry 236) | Reading whatever the header claims: a hostile header could ask for millions of entries |

### See it work

`make gpt64-test` (both CPUs): `fs` must print `[fs] TaajFS partition: sectors 2048 to 18431` and the shell's `cat welcome` must read `Hello from the host` from the partition (`gpt-test.sh`).

`make tfscheck` ends with `gpt-check passed` (or a `skip` line without sgdisk).

On the host: `cd taajfs && cargo test partition`.

### Read more

- [236 GPT](../docs/journal/236-gpt.md)

---

## 10.22 FAT: USB sticks, the EFI partition, and /mnt on a second disk

### The idea

**FAT** (File Allocation Table) is the file system of USB sticks, SD cards, cameras and every **EFI system partition**. Its idea is simple: the disk is divided into **clusters**; a table (the FAT) has one entry per cluster saying which cluster comes next in a file, so a file is a **chain** of clusters. FAT12, FAT16 and FAT32 differ in the width of those entries. Long names (VFAT) are stored in extra directory entries beside an 8.3 short name.

FAT is **not** copy-on-write: it changes the table and directories in place. After a crash it relies on a checker (`fsck.fat`, `chkdsk`) to find **lost clusters**.

### An analogy

A treasure hunt: each clue (cluster) says where the next one is, and an index card at the start says where the hunt begins.

The analogy breaks when the card is updated before the clues are laid: someone could follow it into clues that belong to another hunt. FAT's write order is designed to avoid exactly that.

### How TheTaaJ does it

**The `fat` crate** (entry 248) is `core` and `alloc` only, like TaajFS, so it serves the host and TheTaaJ. It reads and writes FAT12, FAT16 and FAT32 with long names, and can `format` a new volume. Its crash rule is an order of writes:

`fat/src/lib.rs:18-22`

```rust
//! FAT is not copy-on-write. Each change is written in the order that
//! leaves the least wrong if the power goes: a file's data, then the
//! table's links, then its directory entry. What a cut can leave is
//! what FAT's own checkers find and mend - clusters lost, never a file
//! with another's data.
```

A test cuts the power at each of 40 points in two writes and checks just that (entry 248).

**`FatStore`** puts a FAT volume behind the same `Store` trait as every other file service. What FAT lacks, it adds: **stamps** that only grow (a file unchanged since the service started has its FAT time, shifted; a changed one a stamp past every other given), and a **rename that replaces**, done in two writes because FAT cannot do it in one (a cut between leaves the old name only).

**The `mnt` service** (entry 320) serves the first FAT volume it finds on a disk other than the system's: the whole disk (as sticks are made), or a partition found in its MBR or GPT (`taajfs::partition::find_data`: every partition of files, the biggest first, until one mounts; the EFI partition only where there are none). It is mounted at `/mnt` in every program that gets `/tmp`, read-only where `/tmp` is. Because the installer may write the same disks, `mnt` reads the volume's boot sector again before each write, and writes nothing if it is not the one it mounted.

### Why this way

The first two rows are from entry 248, which has no decisions table; their rejected options are inferred. The rest are entry 320's table.

| Decision | Chosen | Rejected, and why |
|---|---|---|
| FAT's crash safety | Data, then table, then directory entry; removal the other way (entry 248) | Any order: a cut could leave a file with free or another file's clusters |
| How it is tested | Against mtools and fsck.fat on real images (entry 248) | Only its own tests: a reader and writer by the same author can agree on the same mistake |
| Which disks `mnt` serves | The other disks, by the installer's names (entry 320) | The system disk's EFI partition: another program writes it, and two writers that do not know of each other damage a FAT |
| Which volume | The first FAT found (entry 320) | One mount point per volume: nothing yet has more than one |
| `mnt` and the installer | A boot-sector check before each write (entry 320) | A protocol between them for a case a check covers |
| Hard links on FAT | `NotPermitted`, EPERM (entry 321) | Links on FAT: the entry gives no reason for FAT (for `/tmp` it says the store would need shared data); inferred: FAT's directory entries have no link count |

`make fatcheck` found five mistakes when it was first run, including names past ASCII read as Latin-1 instead of code page 437 (entry 248).

### See it work

On the host: `make fatcheck` runs the crate's 16 tests, builds the `fattool` example and runs `tools/fat-check.sh`; it ends with `fat-check: 40 checks, mtools and fsck.fat agree` (needs mtools and dosfstools installed). `cd fileserver && cargo test fat::` runs the store's tests.

`make mnt64-test` boots the PC twice with a second disk (a FAT32 volume on virtio, then an MBR with a FAT16 partition on NVMe) and types, among others, `ls /mnt`, `cat /mnt/hello.txt`, `write /mnt/made.txt written by taaj`, `mkdir /mnt/made`, `cp /mnt/hello.txt /mnt/made/copy.txt`, `rm /mnt/dir/note.txt`. Afterwards, on the host, `mtype` must find `written by taaj` and `hello from the host`, and `fsck.fat -n` must find both volumes clean (`mnt-test.sh`).

### Since entry 486: exFAT, read

Most USB sticks and every SD card over 32 GiB are **exFAT**, not FAT. exFAT keeps the table of links between clusters, and changes nearly everything else:
- a **bitmap** says which clusters are used;
- a file whose clusters follow each other needs no links at all;
- a name is up to 255 UTF-16 units, compared without case through an **up-case table** the volume carries;
- each directory entry is a **set** of 32-byte entries with a checksum, and a hash of the name to find it fast.

The `fat` crate's `exfat` module (entry 486, J119's first step) reads it. It checks:
- the boot region's checksum, falling back to its backup;
- each set's checksum, and the name's hash;
- every cluster against the volume and the bitmap.

What is wrong is an error saying what. The tests' volumes come from a builder that shares no code with the reader, and `fsck.exfat` checks them. Volumes `mkfs.exfat` makes are read too, and they found the one bug the builder could not, because the builder and the reader made the same assumption:

`fat/src/exfat/mod.rs:882-905`

```rust
fn expand_upcase(bytes: &[u8]) -> Result<Vec<u16>, Error> {
    let mut table: Vec<u16> = Vec::new();
    let mut units = bytes.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    while let Some(unit) = units.next() {
        // (The last unit's own mapping, 0xFFFF to itself, as mkfs.exfat
        // and Windows write it, is no run: nothing could follow it.)
        if unit == 0xFFFF && table.len() != 0xFFFF {
            let count = units.next().ok_or(Error::Corrupt("the up-case table ends in the middle of a run"))?;
            for _ in 0..count {
                let next = table.len() as u16;
                table.push(next);
                if table.len() > 65536 {
                    return Err(Error::Corrupt("the up-case table maps more than every code unit"));
                }
            }
        } else {
            table.push(unit);
        }
        if table.len() > 65536 {
            return Err(Error::Corrupt("the up-case table maps more than every code unit"));
        }
    }
    Ok(table)
}
```

`make fatcheck` now also ends with `exfat-check: 67 checks, fsck.exfat and dump.exfat agree` (with exfatprogs installed).

### Since entry 487: exFAT at /mnt, read only

`mnt` now serves an exFAT volume too (J119's second step). Three small pieces join the reader to the service:
- **`ExFatStore`** (`fileserver/src/exfat.rs`), beside `FatStore`. In this step it says it is read-only, so every channel to it is, and an open to write is refused at once. A change asked for anyway is refused with `ReadOnly` (`the files are read-only here`), or with what another store would say first: `NotFound`, `Exists`, `IsDirectory`. Files show as `r--`, directories as `r-x`.
- **`find_fat`** also takes MBR type 0x07, which exFAT shares with NTFS. GPT's basic data type was already taken.
- **`mnt` looks at the boot sector**: `EXFAT   ` at byte 3 gives the exFAT store, anything else the FAT one. It says which: `[mnt] ready: install.disk's exFAT at sectors 0 to 16439, 8004 of 8192 KiB free, at /mnt, read only`, and warns when the volume was not put away cleanly.

The test disk comes from the same builder as the reader's tests, moved into the crate as `fat::exfat::make` behind a feature, and run by `examples/exfatmake.rs`. Linux cannot fill an exFAT volume without root, and the builder shares no code with the reader.

`make mnt64-test` (and `aarch64-mnt-test`) now ends with `tools/mnt-exfat-test.sh`: two more boots, the volume on a whole disk and in an MBR partition. They type `ls`, `cat` and `wc` (a file whose clusters lie apart, and one with no chain), then `write`, `mkdir` and `rm`, which must each say `the files are read-only here`. Afterwards the disk must be byte for byte as it was made.

### Since entry 488: exFAT written

The `fat` crate writes exFAT too (`fat/src/exfat/write.rs`, J119's third step), and `mnt` mounts it read-write.

exFAT has no journal, so what a pulled stick leaves depends only on the order of the writes:
- **The dirty flag first.** The volume is marked dirty before the first change, and clean again at the flush the file service does after each group of requests. A volume found dirty at mount stays so, and `mnt` serves it read only and says why.
- **Growing:** the bitmap, then zeros (for a directory), then the table's links, then the data, and **last the entry set**, which gives the file its new length and ValidDataLength.
- **Shrinking and removing** go the other way: the set first, then the clusters freed.
- **A move** within a directory is one sector written, when the new name's set fits the old one's place. Across directories the new name comes first, then the old one goes.

A file is kept in a row (NoFatChain) while it can grow in place. When it cannot, it becomes a chain in two whole steps before it grows, because fsck.exfat follows the table even for a file in a row.

The tests cut a run of changes off after each of its writes. `make fatcheck` holds each cut volume to fsck.exfat: it must be clean, or show only clusters past a file's end, or two names from a move across directories. `fsck.exfat -y` must then make it clean. Random runs of changes are compared with a model, and dump.exfat's free clusters must be the model's count.

`make mnt64-test` now writes on `/mnt`. It runs `write`, `mkdir`, `cp` of 78,000 bytes, a `mv` across directories, a rename and an `rm`. Then, on the host, fsck.exfat must find the volume clean, its dirty flag clear, and every file as written. A second boot gives `mnt` a dirty volume, which it must serve read only.

### Since entry 489: ext4, read

Linux's disks, and many of its sticks, are ext4 (or ext2 and ext3, which it grew from). A crate of its own, `ext4`, reads them, for the same `mnt` (J119):
- the **superblock**, and the features it says; an incompatible one it does not know is refused by name;
- **group descriptors** and **inodes**, each checked against its checksum (CRC32C with metadata_csum, CRC16 for older descriptors), a failing one named with its block;
- a file's blocks, from an **extent tree** of any depth or ext2's **direct and indirect** blocks, holes and unwritten extents reading as zeros; small files kept **inline** in the inode;
- **directories**: linear, inline, or **hashed** (htree). A name in a hashed one is found through its index, by the volume's own hash (half-MD4, TEA or the legacy one), as Linux does;
- **symbolic links**, fast (in the inode) and slow (in a block). The file service follows them itself, as it does on its own disk;
- modes, owners, groups, link counts and times to the nanosecond, which FAT never had.

A volume whose journal needs recovery was refused at first: what its blocks hold is not what was last written, and replaying a journal is writing. (Since ext4-2, below, it is read.) A volume that was not unmounted cleanly but has nothing to replay is read, and `mnt` says so.

The tests make volumes with Linux's own `mkfs.ext4 -d` (no root needed) in seven shapes: ext4 as mkfs makes it, without checksums or 64bit, with inline data, with meta_bg and TEA's hash, with the legacy hash, ext3, and ext2. They read each back against the tree it was made from, and flip random bytes in small ones, which must give errors, never a panic. `make ext4check` runs them and `tools/ext4-check.sh`. `make mnt64-test` then boots a volume in a Linux partition (MBR type 0x83) and reads it at `/mnt`.

### Since entry 646: ext4 pulled out, read through its journal

A Linux disk pulled out without unmounting is the common case for a stick, and its last changes may be only in its **journal** (jbd2): transactions, each a list of blocks with their new bytes, ended by a commit block. Linux writes them home at its next mount; until then the superblock says `needs_recovery`.

TheTaaJ reads such a volume **as the replay would leave it, without writing the replay**:
- the journal is read in jbd2's three passes: find the transactions that are whole (each block numbered in order, its checksums right, ended by a commit), gather the blocks later transactions **revoked**, then replay;
- the replayed blocks go into an **overlay** in memory, block number to bytes, and every read of the volume looks there first. The superblock and the group descriptors may themselves be in it, so the volume is opened again through it;
- nothing is written to the disk, ever. The volume is read-only, and `mnt` says `was not unmounted cleanly: its journal (N transactions) replayed in memory, read only`;
- a transaction without a good commit ends the replay, as in jbd2. A replay that would hold more than 64 MiB is refused with its reason, and so is a journal on another device.

The tests make real unclean volumes with Linux's own `debugfs`: a copy of a volume is changed, and the blocks that changed are written into the first volume's journal as transactions, not yet written home (`jo`, `jw`, `jc`). Then the crate's reading must be what `e2fsck` makes of the same volume after its own replay, on a copy:
- with checksums v3 and v2 and without (ext3's 32-bit tags);
- with a revoked block, and a damaged commit, where both stop in the same place;
- with random damage to the journal, which gives errors, never a panic.

`make mnt64-test` boots an unclean volume too and reads the files only its journal holds.

### Since entry 490: NTFS, read

Windows' own disks, and the external disks and sticks people carry from it, are NTFS. A crate of its own, `ntfs`, reads them for `mnt`. In NTFS everything is a file, its table of files ($MFT) too, and everything about a file is an **attribute** in its 1 KiB record. The crate reads:
- **records**, each checked by its update sequence: the last two bytes of every 512 are saved aside and replaced by a number, so a write cut in the middle shows. A torn record is an error naming its byte. A file too big for one record has an **attribute list**, naming the other records its attributes are in;
- a file's bytes: in its record (resident), or in **runs** of clusters, sparse runs reading as zeros. **Compressed** files come in units of 16 clusters, which hold LZNT1 chunks; every length and back reference is checked before it is used;
- **directories**: the B+ tree of an index root and its index blocks. A listing walks it in order; a lookup goes down it one node a level, comparing names as NTFS orders them, through the volume's own $UpCase table. DOS 8.3 names are hidden, and a file's other names are its hard links;
- **links**: Windows' symbolic links and ntfs-3g's own, when the target is a plain relative path. A junction, an absolute link and an encrypted file are listed, and opening one says why it is not read.

Two states are refused, because what the disk holds is not what Windows last wrote: a Windows **hibernated** on it (or shut down with fast startup, which is a hibernation), and a **log** with changes not yet made. A volume only marked dirty is read, and `mnt` says chkdsk is wanted.

The tests make volumes with `mkntfs` and fill them through `ntfs-3g`, by FUSE, with no root needed. They use clusters of 512 bytes, 4 KiB and 64 KiB, with compressed and sparse files, 3000 names in one directory, hard links, links of both kinds and a junction. Random byte flips must give errors, never a panic. `make ntfscheck` runs them and `tools/ntfs-check.sh`, which compares free clusters with `ntfsinfo` too. `make mnt64-test` boots a volume in a partition of type 0x07, the type exFAT shares, which `mnt` tells apart by the boot sector.

With this, all four systems J119 names are read: FAT, exFAT, ext4 and NTFS.

### Read more

- [248 FAT](../docs/journal/248-fat.md)
- [320 /mnt: a FAT volume on a second disk](../docs/journal/320-files-1.md)
- Entry 486, exfat-1: exFAT, read only ([the journal's list](../docs/journal/README.md))
- Entry 487, exfat-2: exFAT at /mnt, read only ([the journal's list](../docs/journal/README.md))
- Entry 488, exfat-3: exFAT written ([the journal's list](../docs/journal/README.md))
- Entry 489, ext4-1: ext4, read only ([the journal's list](../docs/journal/README.md))
- Entry 646, ext4-2: an unclean ext4, its journal replayed in memory ([the journal's list](../docs/journal/README.md))
- Entry 490, ntfs-1: NTFS, read only ([the journal's list](../docs/journal/README.md))

---

## 10.23 Change notification: watches

### The idea

An editor showing a file, a build tool waiting for a source to be saved, a file manager's window: each needs to know when something changes. Asking again and again (**polling**) wastes work and is always late. **Change notification** (Linux's inotify, macOS's FSEvents) lets a program register interest and be told.

### An analogy

Subscribing to a newsletter instead of visiting the shop every day. If you do not read your mail for a long time and the mailbox fills, a final note says "you missed some issues; come and look".

### How TheTaaJ does it

`WATCH` (request 17, entry 233) is sent on any channel, naming what to watch, with one end of a new channel. The service keeps that end and sends events on it; closing it ends the watch. At most 16 watches at once.

- A **directory** hears of the names in it: `MADE`, `CHANGED`, `REMOVED`, `RENAMED` (`old\0new`), and of itself removed or renamed. One level only, as inotify.
- A **file** hears of itself, and `MADE` when something else takes its name.
- **Only what is on the disk.** Changes are noted only while someone watches, and events go out after the group's commit, with the answers, so a watch never hears of a change a power cut could still take back.
- **Overflow.** A watch channel holds 32 messages. An event that finds it full is lost, and the watch is told `OVERFLOWED` as soon as there is room: the client looks again.

Who hears what is pure logic over paths, tested on the host:

`fileserver/src/watch.rs:68-90`

```rust
pub fn event(watched: &str, directory: bool, change: &Change) -> Option<Vec<u8>> {
    let to = change.to.as_deref();
    // What is watched, itself.
    if change.path == watched {
        return Some(match change.what {
            What::Made => message(event::MADE, ""),
            What::Changed => message(event::CHANGED, ""),
            What::Removed => message(event::REMOVED, ""),
            What::Renamed => {
                let mut bytes = message(event::RENAMED, "");
                bytes.push(0);
                bytes.extend_from_slice(to.unwrap_or("").as_bytes());
                bytes
            }
        });
    }
    // Something else took its name: it is new.
    if to == Some(watched) {
        return Some(message(event::MADE, ""));
    }
    if !directory {
        return None;
    }
```

`as_deref()` turns an `Option<String>` into an `Option<&str>`, a borrowed view, so it can be compared with `Some(watched)`.

A watch follows a **path**, not a file: renamed, it is told the new path and then hears nothing more. Watches survive a restart of the service, kept with its open files in init's hold (entry 300).

### Why this way

Entry 233 has no decisions table; these are from its "What it is" and "Not done", and the rejected options in the first three rows are inferred.

| Decision | Chosen | Rejected, and why |
|---|---|---|
| When events go out | After the commit, with the answers (entry 233) | At the change: a watch could hear of something a power cut takes back |
| A full watch channel | Event lost, then `OVERFLOWED` (entry 233) | Blocking the service until the client reads: one slow client would stall everyone |
| Cost when nobody watches | Nothing noted, no extra question to the store (entry 233) | Always noting changes |
| What a watch follows | A path (entry 233) | The node, as open files do: possible later, when something needs it |

### See it work

`make watch64-test` prints `change notification (x86_64): watchcheck: 17 checks passed`, and the same for aarch64. On TheTaaJ, `with files watchcheck` prints `watchcheck: 17 checks passed`. On the host, `cd fileserver && cargo test watch`.

### Read more

- [233 Change notification](../docs/journal/233-watch.md)
- [300 Open files and watches outlive the file service](../docs/journal/300-services-5.md)

---

## 10.24 The page cache shared with programs

### The idea

`mmap` maps a file into a program's memory. On Unix the kernel keeps a **page cache**: one copy of each file page in memory, mapped by every program that maps that file. Ten programs mapping one data file use one copy of it, not ten.

### An analogy

A reading room with one reference copy of each book, which everyone reads in place, instead of each reader photocopying the whole book. A reader who wants to scribble gets a private photocopy of just the page they scribble on.

The analogy breaks at updates: here, when the book changes, the reading-room copy is not edited; a new one is made, and readers who had the old one keep it.

### How TheTaaJ does it

There is no kernel page cache: the kernel knows no files. Entry 322 (J79) added **`MAP`** (request 25): some bytes of a file, from a page-aligned offset, at most 4 MiB. The answer is a **sealed** memory object: it holds those bytes (zeros past the end of the file), may be read, duplicated and passed on, and can never be written by any handle. The service keeps the copies it made and gives the **same object** to anyone who asks for the same bytes of the same file, unchanged since. libc's `mmap` of a file asks for `MAP` first and maps the answer read-only, or copy-on-write if writable, so a written page becomes the writer's own.

A copy goes stale at the first change that touches it, told from the same list as the watches. Some files are never kept:

`fileserver/src/mapcache.rs:72-77`

```rust
/// Whether the file at `path`, with `links` names, may be kept: one
/// name, and not a removed file still open (whose place in REMOVED a
/// later one may have once this one is closed, with no change told).
pub fn cacheable(path: &str, links: u32) -> bool {
    links <= 1 && !under(path, REMOVED)
}
```

A file with two names could be written through the other name, with no change to this path. Only the disk's store shares maps at all (`Store::shares_maps`); FAT, memory, `/dev` and `/proc` answer `NotPermitted`, and the program reads the file itself as before.

**Who pays.** A memory object is counted against the program that made it: here, the file service. So the service makes a copy only while its own count stays within 32 MiB of where it started and 16 MiB below its limit; the cache holds at most 16 MiB and 64 copies, least recently given first; past the budget `MAP` answers `Busy`. While machine memory runs low, the service keeps nothing.

### Why this way

From entry 322's table:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who makes the shared copy | The file service | The client filling an object for the service to seal: it could write between the fill and the seal |
| Filled when | Whole, before the answer (sealed) | Page by page through a pager: the file can change while pages are still missing, and a restarted pager leaves every mapping faulting |
| When a copy goes stale | At every change to its path or a directory above it | By the change stamp alone: every change in one commit has one stamp |
| Who pays | The service, within a budget | The first program to map it: it would pay while others use it |
| How big | 4 MiB a request, 16 MiB kept | Bigger: the service reads it all before answering anyone else |

### See it work

`make pages64-test` and `make aarch64-pages-test` (118 checks in entry 322): a mapping of a 256 KiB file cost the program 0 KiB, another program's mapping of the same bytes cost it 12 KiB of bookkeeping, a new mapping after a change saw the change and the old one did not. On the host, `cd fileserver && cargo test mapcache`.

### Read more

- [322 Several disk requests in flight, and a page cache shared with programs](../docs/journal/322-taajfs-10.md)

---

## 10.25 Checking: fscheck, fsck and tfstool on the host

### The idea

Three different kinds of checking:

- a **protocol test client** sends every kind of request, good and bad, and checks the answers;
- a **file system checker** (`fsck`) reads every block of a volume, reports what is inconsistent and can repair it;
- a **second implementation** of the format, run against the first, catches bugs that one implementation would happily agree with itself about.

### An analogy

A mystery shopper (the test client), an auditor going through every ledger (fsck), and a second accountant doing the same books independently (the cross-check).

The analogy stops at repair: an auditor reports, while `fsck --repair` also fixes, and it does so with ordinary copy-on-write commits.

### How TheTaaJ does it

**`fscheck`** (`user/src/bin/fscheck.rs`, entry 013) is a client the kernel's self-test runs against a fresh file service at every boot, twice: files many messages long, reads ending exactly on a message boundary, a listing of 104 files, every refusal, and careless or hostile requests (no reply channel, extra handles, garbage). It exits with the **line number** of the first failed check, which made entry 028's failure take seconds to find. Afterwards the self-test checks that no channel and no frame was left behind.

**`fsck`** (`taajfs::check`, entry 282) checks both slots, every block of the live tree (magic, bounds, CRC, loops, depth, counts, sizes), links and kinds, and the free map against what the tree reaches. It reports each problem with its path and goes on past damage. Repair removes an entry whose subtree is damaged, rewrites a partly unreadable directory with what can be read, fixes a wrong size, rewrites the free map from the tree, and if the live tree cannot be read from its root, makes the other slot's tree the volume's. Version 9 added the inode table's checks (entry 321). It runs from `tfstool` on the host; there is no `fsck` program on TheTaaJ itself (entry 282).

**`tfstool`** (`tools/tfstool-rs`) is the host's tool for images: `mkfs`, `dump`, `fsck`, `ls`, `mkdir`, `put`, `get`, `rm`, `mv`, `link`, `touch`, `write`, `snapshot`, `copies`, `grow`, `shrink`, `trim`, `quota`, `compress`, `gpt`, `bios`. It uses the same `taajfs` crate as the file service, so "a format read and written by the same code on both sides cannot drift" (`taajfs/src/lib.rs`). Its command line is a `match` on **slice patterns**: each arm matches the exact shape of the arguments:

`tools/tfstool-rs/src/main.rs:174-179`

```rust
        ["fsck", image, flags @ ..] if flags.iter().all(|f| matches!(*f, "--repair" | "--upgrade")) => {
            fsck(image, flags.contains(&"--repair"), flags.contains(&"--upgrade"))
        }

        ["ls", image] => ls(image, ""),
        ["ls", image, directory] => ls(image, directory),
```

`flags @ ..` binds "the rest of the slice" to `flags`. A wrong number of arguments matches no arm and gets the usage text.

**The C tool** (`tools/tfs/tfstool.c`, the original implementation) is kept as a reference for version 1. `crosscheck.sh` requires both tools to produce byte-identical images for the same operations, and, since entry 026, the C tool to *refuse* a volume with a directory and leave it untouched. This is why the host's Rust tool never raises a version on its own.

The boot tests close the loop: after QEMU exits, the host's `tfstool` reads the disk image and checks what TheTaaJ wrote (entries 015, 026, 029), and most disk-using boot tests dump the disk clean at version 8 afterwards (entry 282).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| One crate for host and OS | `taajfs` is `no_std` + `alloc`, used by both (`taajfs/src/lib.rs`: "cannot drift") | Two implementations of the current format (inferred): they would drift |
| Keeping the C tool | As a version-1 reference, byte-identical (entries 015, 026) | Dropping it (inferred): in entry 026 it showed that an old reader must be made to refuse a new format |
| fsck's repair | Ordinary copy-on-write commits (entry 282) | Writing in place (inferred): a repair cut short by a power cut would add damage |
| Where fsck runs | On the host, through `tfstool` (entry 282) | On TheTaaJ itself: listed as not done in entry 282 |

### See it work

On the host, with QEMU closed:

```
T=tools/tfstool-rs/target/release/tfstool
$T ls   build/taaj-disk.img
$T put  build/taaj-disk.img notes my.txt
$T get  build/taaj-disk.img notes
$T fsck build/taaj-disk.img
$T dump build/taaj-disk.img
```

(The first three are from `docs/using-taaj.md`.) `put` prints `put: N bytes -> notes (ok)`; `fsck` exits 0 on a clean volume.

`make tfscheck` runs tfstool's tests, `crosscheck.sh` and `gpt-check.sh` (needs the C tool built; the target builds both). `make kernel64-test` runs the host tests of the kernel crates; `make test64` runs everything, including `cargo test` in `taajfs` and `fileserver` (it boots QEMU many times, so it is long).

At every boot, the terminal log of `make run64` shows `[selftest] files: fs and fscheck, twice - every check passed, 0 channels and no frames left`.

### Read more

- [013 A user heap and a file service](../docs/journal/013-a-user-heap-and-a-file-service.md)
- [015 Files on the disk, and programs from it](../docs/journal/015-files-on-the-disk-and-programs-from-it.md)
- [282 TaajFS version 8](../docs/journal/282-taajfs-8.md)
- [321 Hard links: TaajFS version 9](../docs/journal/321-taajfs-9.md)

---

## 10.26 The file-system benchmark

### The idea

Before speeding something up, **measure** it, and keep the numbers so later changes can be compared against them. A useful file-system benchmark covers the different shapes of work: many small files, one big file, a big directory, mount time, and how many blocks each request writes. Times vary with the machine's load; **counts** of blocks and flushes do not, so both are worth keeping.

### An analogy

A stopwatch and a pedometer. The stopwatch says how long a walk took today, which depends on the weather. The pedometer says how many steps the route takes, which does not.

### How TheTaaJ does it

Entry 111 reviewed TaajFS and listed ten items (J70 to J79), with "measure first" as the first. Entry 190 built it:

- **`fsbench`** (`user/src/bin/fsbench.rs`), run as `with files fsbench all`: 200 small files of 1 KiB made, read and removed; an 8 MiB file written 1 MiB a request and read back both into memory (`READ_INTO`) and by messages; 2000 names made, looked up in a mixed order, listed and removed. Entry 226 added four writer threads at once. `with files fsbench fill` writes until the volume is full.
- **Mount time** is `fs`'s own: its ready line ends `mounted in N ms`.
- **Exact block counts** come from the host: `fileserver/examples/blocks.rs` runs the same `DiskStore` and `Cache` on a disk in memory that counts reads, writes and flushes.
- **`fsbench64-test`** boots four machines at once (PC and AArch64, 1 and 2 CPUs), each twice on one disk (empty, then full), then runs the host count, and prints a summary table. It checks that every measurement ran, never how fast.

What the first run showed (entry 190): every change is two flushes; a new 1 KiB file wrote 10 blocks; a lookup in a directory of 2000 walked the whole directory; mounting read about 2,100 blocks. Each later item was measured against it: group commits (a new 1 KiB file: 4.0 flushes with one program, 0.5 each with eight at once, entry 226), version 7 (mount 2,098 to 3 blocks read, entry 230), several requests in flight (a big file written at 32 to 165 MB/s, entry 322).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Order of work | "Measure first, as with the IPC items" (entry 111) | Changing first (inferred): without numbers before, nothing shows a change helped |
| Six format changes | One, TaajFS version 7, designed and upgraded once (entry 111) | Six versions and six in-place upgrades |
| What is exact | Block counts on the host: "the count depends only on TaajFS's code" (entry 190) | Only timings: the same code moved 10% between two runs (entry 226) |
| What the test checks | That every measurement ran, never how fast (entry 190) | Speed limits (inferred): a busy machine would fail them |
| Not a new era | A section of work items (entry 111) | An era of its own: every item serves an era that already exists. (Entry 112, merged with it, made them half of Era 14 after all, when the user asked for every area as an era.) |

### See it work

| Do | Where | You should see |
|---|---|---|
| `cd fileserver && cargo run --release --example blocks` | host | the table of blocks written, flushes and blocks read per request |
| `make fsbench64-test` | host (four machines, each booted twice; about a minute and a half on TheJat-WSL, entry 190) | the tables for 1 and 2 CPUs, PC and AArch64, in `build/fsbench64.log.summary` |
| `with files fsbench all` | TheTaaJ, with `fsbench` on the disk | the three measurements and `done in ... ms` |
| a boot with a TaajFS disk | TheTaaJ's log | `[fs] ready: TaajFS on the disk, ...; mounted in N ms` |

### Read more

- [111 The TaajFS items: speed, scale and checking](../docs/journal/111-fs-items.md)
- [190 The file-system benchmark](../docs/journal/190-fsbench.md)
- [226 Group commits](../docs/journal/226-group-commits.md)
- [230 TaajFS version 7](../docs/journal/230-taajfs-7.md)

---

## 10.27 Version 10: attributes

### The idea

An **attribute** is a small named value kept with a file but outside its bytes: a mail's sender, a song's artist, a rating. A program reads one without opening the file or knowing its format. Haiku's BFS keeps them typed, so that it can index them and answer questions such as "every mail from alice" (section 10.28). Linux has untyped ones, "extended attributes", through `getxattr` and `setxattr`.

### An analogy

Labels tied to a parcel. You can read the label without unwrapping the parcel, change it without touching what is inside, and a sorting office can arrange parcels by what their labels say.

### How TheTaaJ does it

Entry 358 (`attrs-1`) added version 10:
- Each file's attributes are in one block of their own, "JAA8". It holds each attribute's type, the lengths of its name and value, then the name and the value, sorted by name.
- The version-8 inode had 8 spare bytes; they now name that block and carry its CRC32. 0 means the file has none.
- All of a file's attributes together fit in that one block: 4088 bytes.
- A type is four letters, as BFS's: `CSTR`, `LONG`, `LLNG`, `DBLE`, `BOOL`, `TIME`, `RAWT`.

Setting one is one commit, like any change. The volume writes a new attribute block, a new copy of the inode, and the path above it. The file's stamp stays the same, so `make` does not rebuild because a tag was added.

`taajfs/src/volume.rs:4873-4892`

```rust
    pub fn set_attribute(&mut self, path: &str, attribute: Attribute) -> Result<()> {
        if !valid_attribute_name(&attribute.name) {
            return Err(Error::Name);
        }
        if !valid_attribute_value(attribute.kind, attribute.value.len()) {
            return Err(Error::BadSize);
        }
        if attribute.name == COMPRESS_ATTRIBUTE {
            self.allow_compression()?;
        }
        self.change_attributes(path, |list| {
            match list.binary_search_by(|a| a.name.as_str().cmp(&attribute.name)) {
                Ok(at) if list[at] == attribute => return false,
                Ok(at) => list[at] = attribute,
                Err(at) => list.insert(at, attribute),
            }
            true
        })
        .map(|_| ())
    }
```

The same value again changes nothing (`return false`), and so writes nothing.

The attribute block is listed with the file's index blocks (`file_layout8`). Because of that, the free map, removing the file and the commit's diff all count it without code of their own.

Through the system:
- **The file protocol**: ATTRS, ATTR_READ, ATTR_WRITE and ATTR_REMOVE (requests 26 to 29), with the statuses NoAttribute (`ENODATA`) and NotSupported (`ENOTSUP`).
- **`/tmp`'s memory store** keeps attributes too. /dev, /proc and FAT keep none.
- **libc**: `getxattr`, `setxattr`, `listxattr` and `removexattr`, each also in its `l` and `f` forms (`sys/xattr.h`).
- **libc, with types** (entry 468, `query-c-1`): `fs_write_attr`, `fs_read_attr`, `fs_stat_attr`, `fs_remove_attr` and the attribute directory calls (`fs_attr.h`), after Haiku's - `setxattr` writes bytes and cannot say that they are an int32, which an index needs. The type codes are Haiku's too: `B_INT32_TYPE` is "LONG".
- **The `attr` program**.
- **`cp`** keeps a file's attributes; a move keeps them anyway, being the same file.
- **On the host**: `tfstool attrs` and `tfstool setattr`.

### Why this way

From entry 358's table:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where they live | One block per file, named by the inode's spare bytes | Inside the inode's pointer area: its room depends on the file's size |
| How much | 4 KiB per file | Any size: the first uses are small, and one block keeps a change one block |
| Typed | Yes, BFS's types | Bytes only: queries (J112) compare values and need to know what they are |
| Directories | None yet | Their first block has no spare room: a version of its own when needed |

### See it work

On TheTaaJ (`make run64`):

| Type | You should see |
|---|---|
| `write mail hello`, `attr set mail MAIL:from alice`, `attr mail` | `MAIL:from  string  alice` |
| `attr set -t int32 mail rating 4`, `attr get mail rating` | `4` |
| `cp mail copy`, `attr copy` | both attributes on the copy |
| `attr set docs a b` | `attr: docs: a: is a directory` |

The test is `make attrs64-test`, on x86_64 and AArch64; the host checks the disk afterwards with `tfstool attrs` and `tfstool fsck`.

### Read more

- Entry 358, attrs-1: Attributes, TaajFS version 10 ([the journal's list](../docs/journal/README.md))

---

## 10.28 Version 11: indexes and queries

### The idea

An **index** lists, for one attribute name, every file that has it, in order of its value. A **query** asks a directory which files under it have attributes with given values - `MAIL:from == "alice" && rating > 3` - and is answered from the indexes: only the part of an index the values fall in is read, and only the files it names. Nothing walks the tree. This is what Haiku's BFS does for its `query` command and its live search windows.

### An analogy

The index at the back of a book. To find every page that mentions "rivers", you look under R and read off the page numbers; you do not read the book. A new edition must update the index whenever a page changes, or the index lies.

### How TheTaaJ does it

Entry 466 (`query-1`) added version 11:
- **Indexes are files** in a hidden directory of the root, "\x7findexes", one file per indexed attribute: its name, its type, and a record for each file - the value as a sort key and the file's number - in key order. A key is bytes that compare as the values do: a number with its sign bit flipped, big end first; a double's bits turned so negative ones come first; text as its bytes, the first 255 of them.
- **A file in an index is known by a number**, not a path, so that a rename does not touch the indexes. It is the file's number in the inode table of hard links (section 10.11): a file is given one, with its single name, when it first gets an indexed attribute.
- **The names map**, a file beside the indexes, says the paths of each numbered file. A query reads it to turn numbers into paths; a rename of a numbered file, or of a directory, updates it.
- **Every change keeps them true in the same commit**: setting or removing an attribute, deleting a file's last name, renaming, linking. A power cut leaves the old indexes with the old tree, or the new with the new.
- **Making an index** walks the tree once, for the files that have the attribute already; each directory it numbers files in is written once, not once per file.

A query is parsed, then **planned**: which records of which indexes hold every file it can find. A term on an indexed attribute gives a range of keys; `&&` takes the files both sides find, or one side's if only it has an index; `||` needs both sides to have one. A query with no such term - only `name == "x"`, or `!(rating > 3)` - is refused, not answered by walking. Then each file the plan names is checked against the whole query.

`taajfs/src/volume.rs:5266-5281`

```rust
    fn run_plan(&mut self, indexes: &mut Indexes, plan: &Plan) -> Result<BTreeSet<u32>> {
        Ok(match plan {
            Plan::Range { index, from, to } => match indexes.list.iter_mut().find(|i| i.name == *index) {
                Some(index) => self.index_range(index, from.as_deref(), to.as_deref())?.into_iter().collect(),
                None => BTreeSet::new(),
            },
            Plan::Both(a, b) => {
                let a = self.run_plan(indexes, a)?;
                a.intersection(&self.run_plan(indexes, b)?).copied().collect()
            }
            Plan::Either(a, b) => {
                let a = self.run_plan(indexes, a)?;
                a.union(&self.run_plan(indexes, b)?).copied().collect()
            }
        })
    }
```

The paths come back from the directory asked, and only those under it: a program given one directory finds nothing outside it.

Through the system:
- **The file protocol**: QUERY, INDEXES, MKINDEX and RMINDEX (requests 30 to 33), with the statuses BadQuery and NotIndexed. QUERY's answers page, as LIST's do.
- **The programs** `query` and `index`; **on the host**, `tfstool query`, `mkindex` and `indexes`.
- **The check** (`tfstool fsck`) compares every index and the names map with the tree, and repair makes them again from it.
- **libc** (entry 468, `query-c-1`): `fs_create_index`, `fs_remove_index`, `fs_stat_index` and the index directory (`fs_index.h`); `fs_open_query`, `fs_read_query`, `fs_close_query` and `get_path_for_dirent` (`fs_query.h`). They are Haiku's calls, with one change: Haiku names a volume by its device number, and TheTaaJ asks a directory by its path. A query is a `DIR`, so `readdir` reads it too.

### Why this way

From entry 466's table:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What an index holds | The file's number | Its path: a rename of a directory would rewrite every index |
| Where indexes live | Files in a hidden directory, rewritten whole | A B+tree of its own blocks, as BFS's: more code, worth it when indexes grow large (and done since, as version 12: section 10.30) |
| A query no index answers | Refused | Answered by walking the tree: slow without saying so, and the reason indexes exist |
| `name`, `size`, `modified` | In queries, not indexed | Indexing them means numbering every file on the volume (done since, as version 14: section 10.32) |

### See it work

On TheTaaJ (`make run64`):

| Type | You should see |
|---|---|
| `index make from`, `attr set mail from alice`, `query 'from == "alice"'` | `mail` |
| `query 'from == "a*" && size > 3'` | the files from someone whose name starts with a, bigger than 3 bytes |
| `mv mail old`, `query 'from == "alice"'` | `old` |
| `query 'name == "x"'` | `query: no index answers it: ...` |

The test is `make query64-test`, on x86_64 and AArch64; the host asks the disks the same queries afterwards with `tfstool query`, and `tfstool fsck` checks the indexes.

### Read more

- Entry 466, query-1: Indexes and queries, TaajFS version 11 ([the journal's list](../docs/journal/README.md))

## 10.29 Live queries

### The idea

A query (section 10.28) answers once. A **live query** stays open: it answers, then says whenever a file starts or stops matching. A mail reader's "unread from alice", or a music player's "rated 4 and up", stays true without asking again.

### An analogy

A saved search that emails you. You search once and get the results, then get a note whenever something new matches or an old result no longer does.

### How TheTaaJ does it

Entry 467 (`live-1`) added the LIVE request (34), built on watches (section 10.23):
- **The client hands over a channel**, as for a watch, with the query. The service sends ENTERED with each path that matches, then CURRENT: the first answer is complete.
- **After each commit** whose changes touch the directory - anything at or under it, or a move into or out of it - the service asks the query again and sends the difference: LEFT for paths gone, ENTERED for paths new.
- **It ends with ENDED** when it cannot be asked any more: its index was removed, or its directory. A full channel loses events and says OVERFLOWED first, as a watch does, so the client asks again.
- **It survives a restart** of the file service, kept in the hold like a watch, and asked again.
- **From C** (entry 468, `query-c-1`): `fs_open_query` with `B_LIVE_QUERY` reads the first answer as a `DIR`, then `fs_read_query_update` gives each change - `B_ENTRY_CREATED` or `B_ENTRY_REMOVED` with a path, `B_QUERY_OVERFLOWED`, `B_QUERY_ENDED`. Haiku sends these as messages to a port instead.

`fileserver/src/live.rs:87-96`

```rust
    pub fn update(&mut self, store: &mut impl Store, changes: &[Change]) -> Result<Vec<Vec<u8>>, Status> {
        if !changes.iter().any(|change| self.concerns(change)) {
            return Ok(Vec::new());
        }
        let now = matches(store, &self.dir, &self.text)?;
        let mut events: Vec<Vec<u8>> = self.matches.difference(&now).map(|path| message(event::LEFT, path)).collect();
        events.extend(now.difference(&self.matches).map(|path| message(event::ENTERED, path)));
        self.matches = now;
        Ok(events)
    }
```

Changes the service commits together are told as one difference: a value set and set back within one group is never seen.

### Why this way

From entry 467's table:

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What is sent | The difference between the answers before and after a commit | One event per change, as BFS sends: each change would need its own test against the query |
| When it is asked again | After a commit that touches its directory | Only after attribute changes: a move changes a path without touching an attribute |
| An index removed under it | ENDED | Walking the tree instead: what a query refuses too |

### See it work

On TheTaaJ (`make run64`), with an index of `rating`:

| Type | You should see |
|---|---|
| `query -l 'rating > 3'` | the matches, then `-- N now; changes follow` |
| (in another shell) `attr set -t int32 song rating 5` | `+ song` in the first |
| `mv song old-song` | `- song`, `+ old-song` |
| `index rm rating` and another change | `query: the query has ended: its directory or its index is gone` |

The test is `make live64-test`, on x86_64 and AArch64: `livecheck` checks each of these events, and the host checks the disks afterwards.

### Read more

- Entry 467, live-1: Live queries ([the journal's list](../docs/journal/README.md))

## 10.30 Version 12: indexes as trees

### The idea

Version 11 kept each index as one sorted list in a file, and every change to it wrote the whole file again: on a volume with a million rated songs, rating one more song rewrote the whole rating index. Version 12 keeps an index as a **B+tree**, as BFS does: records in small sorted blocks (leaves), and above them blocks of separators that say which block below holds which keys. A change goes down the tree to one leaf, changes it, and writes that leaf and little else.

### An analogy

A library's card catalogue in drawers. Adding a card means opening one drawer, not reprinting the catalogue. When a drawer overflows it is split in two, and the label on the cabinet is changed to say where the split is.

### How TheTaaJ does it

Entry 469 (`index-tree-1`) added version 12:
- **The tree is the index file's own blocks.** Node 0 is a header (the attribute, its type, the root, the height, the record count, the free list); every other block is a leaf, an inner node or free. A node names others by their block number in the file, so a node that changes is written to a new place on the disk (copy-on-write, as every block) without its parent changing: only the file's pointers to its blocks are written again.
- **Leaves split when they pass 4 KiB, and are joined or refilled from a neighbour when they fall under a quarter full.** A freed node goes on a free list in the file and is used again before the file grows.
- **The code is in `taajfs/src/btree.rs`**, which reads nothing itself: the volume gives it nodes, and it hands back the nodes to write. It is tested against Rust's own ordered set with 20,000 random changes.
- **Version 11's lists still read.** A list on a volume raised to version 12 is written as a tree the next time it changes, and making an index makes every index again, as trees. `tfstool mkindex` and `index make` raise a volume to 12.
- **The check** reads a tree whole and checks it as a tree: each node reached once, every leaf at the same depth, each record within its parent's bounds, the count right, the free list free, and no node lost.

`taajfs/src/volume.rs:5312-5328`

```rust
    fn write_tree(&mut self, name: &str, tree: &mut Tree, inode: Option<&Inode>) -> Result<DirEntry> {
        let count = tree.node_count() as usize;
        let mut blocks = match inode {
            Some(inode) => self.file_blocks(inode)?,
            None => Vec::new(),
        };
        blocks.resize(count, (0, 0));
        for (number, block) in tree.written() {
            blocks[number as usize] = self.write_new(&block)?;
        }
        if let Some(at) = blocks.iter().position(|b| b.0 == 0) {
            return Err(Error::Corrupt(format!("index tree {name} has a node {at} never written")));
        }
        let size = (count * BLOCK_SIZE) as u64;
        let new = self.write_inode(size, TYPE_FILE, blocks, inode)?;
        Ok(DirEntry::new(name, new.0, size, TYPE_FILE).checked(new.1))
    }
```

On a test volume whose index is 38 blocks long, one attribute change writes 48 blocks with a list and 13 with a tree; the list's number grows with the index, the tree's does not.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the nodes are | The blocks of the index's file, numbered within it | Blocks of the volume, named by a pointer: a changed node would change its parent, and so on to the root, on every change |
| Underfull nodes | Joined or refilled below a quarter | Left as they are: a tree emptied would keep its size |
| Version 11's lists | Read, and written as trees when they change | Converted when the volume is mounted: a mount that writes |
| The names map | Still a list, but read only when a change or query needs it | A tree of whole paths: a renamed directory would still rewrite every path under it (a tree by directory since, as version 13: section 10.31) |

### See it work

`make query64-test` and `make live64-test` make their indexes on a version-12 disk, and `tfstool fsck` checks the trees afterwards. On the host, `cargo test` in `taajfs/` runs the tree's own tests.

### Read more

- Entry 469, index-tree-1: Indexes as B+trees, TaajFS version 12 ([the journal's list](../docs/journal/README.md))

## 10.31 Version 13: the names map by directory

### The idea

The names map (section 10.28) turns a file's number into its paths. Until version 13 it was a list of whole paths: making, renaming or removing an indexed file wrote the whole list again, and renaming a directory changed the path of every indexed file under it. Version 13 keeps it as a B+tree, like the indexes (section 10.30), and keeps **names a directory at a time**: each directory on the way to an indexed file has a number, and records say which name each file and directory has in which directory. Renaming a directory then changes its own two records, and nothing under it.

### An analogy

Addresses on letters versus a street directory. If every letter in a filing cabinet carries the full address, renaming a street means rewriting every letter. If letters carry only a house number and a street code, renaming the street is one change in the street directory.

### How TheTaaJ does it

Entry 470 (`names-tree-1`) added version 13. The names map's file is a B+tree (`taajfs/src/names.rs` over `btree.rs`) of four kinds of record:
- **`f` number dir name**: file `number` is called `name` in directory `dir`. A file with two names (a hard link) has two.
- **`d` dir name → parent**: directory `dir` is called `name` in `parent`, so a path can be built back up to the root (number 1).
- **`p` parent name → dir**: the same, found from a path going down.
- **`n` → next**: the number the next directory gets.

Numbers are written big end first, so all the names of one file, or the record of one directory, sit next to each other and are found by one range of keys. A record is never longer than a tag, two numbers and one name.

- **A query** reads each found file's `f` records, then walks `d` records up to the root for each: at most 16 steps.
- **A directory's records** are made when the first indexed file under it is named, and go when it is removed. One renamed over an empty one takes its place.
- **A list still reads**, and on a volume raised to 13 it is written as a tree the next time it changes. `make_index` raises a volume to 13 and makes the names map again as a tree.
- **The check** reads the tree whole and checks that every directory is found both ways (by number, and by parent and name), that no number is past the next one, and that every file's directory leads to the root; then it compares the paths with the tree of files, as before.

`taajfs/src/names.rs:201-215`

```rust
    pub fn moved_dir<N: Nodes>(&mut self, nodes: &mut N, from: &str, to: &str) -> Result<bool, N::Error> {
        let Some(dir) = self.dir(nodes, from, false)? else { return Ok(false) };
        if self.dir(nodes, to, false)?.is_some_and(|there| there != dir) {
            self.dir_removed(nodes, to)?;
        }
        let (old_parent, old_name) = split(from);
        let old_parent = self.dir(nodes, old_parent, false)?.ok_or_else(|| nodes.corrupt(format!("the names map has {from} but not what holds it")))?;
        self.tree.remove(nodes, &(tagged(b'p', old_parent, old_name), dir))?;
        self.tree.remove(nodes, &(tagged(b'd', dir, old_name), old_parent))?;
        let (new_parent, new_name) = split(to);
        let new_parent = self.dir(nodes, new_parent, true)?.expect("made");
        self.tree.insert(nodes, (tagged(b'p', new_parent, new_name), dir))?;
        self.tree.insert(nodes, (tagged(b'd', dir, new_name), new_parent))?;
        Ok(true)
    }
```

On a test volume, renaming a directory with 300 indexed files under it writes 21 blocks with a list and 9 with the tree; the list's number grows with the files, the tree's does not.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What a record holds | A name and a directory's number | A whole path: a directory renamed changes every path under it |
| Finding a directory | Two records, by number and by parent and name | One: either a path cannot be built up, or a directory cannot be found down |
| A directory's number | Its own, from a counter in the map | Its place on the disk: copy-on-write moves it on every change |
| Records of a removed directory | Taken out with it | Left: a directory made again with that name would take the old number, harmlessly, but the map would only grow |

### See it work

`make query64-test`'s disks are made at version 13; it renames a directory of indexed files and queries again, and `tfstool fsck` checks the names tree afterwards. On the host, `cargo test` in `taajfs/`.

### Read more

- Entry 470, names-tree-1: The names map by directory, TaajFS version 13 ([the journal's list](../docs/journal/README.md))

---

## 10.32 Version 14: a file's own name, size and time indexed

### The idea

A query could always ask about a file's `name`, `size` and `modified`, but only to narrow what an attribute's index had found: `size > 1000000` alone was refused. Version 14 lets these three be indexed like attributes. The cost is that every regular file gets a number in the inode table, and every write keeps the indexes true.

### An analogy

A library catalogue by author only, versus one also by title and by date. The author catalogue only lists books someone has catalogued; a title catalogue has to list every book, and must be updated whenever a book is retitled.

### How TheTaaJ does it

Entry 471 (`own-index-1`) added version 14.
- **`make_index` takes `name` (a string), `size` (an int64) and `modified` (a time, in seconds).** Any other type for them is refused. The `index` program picks the type when none is given.
- **Only regular files are held**: not symbolic links, not directories.
- **One function gives a file's keys** for any index, an attribute's or a file's own: `Indexed::keys`. Building an index, keeping it and checking it all ask it.
- **The keeping happens where the change is written.** Every write, truncation and new time ends by writing a new entry for the file (`rewrite_path_from`); for a numbered file that entry is in the inode table, and the size and time are compared there with the ones before. A new regular file is numbered there too. Renames, links and unlinks change the `name` index, which holds the last part of each of a file's names.
- **Version 14 is raised only by the first such index.** A volume with only attributes' indexes stays 13, so older software still reads it. Older software would not keep a `size` index true, so a disk that has one is refused by it.

`taajfs/src/query.rs:63-82`

```rust
    pub fn keys(&self, name: &str, kind: u32) -> Vec<Vec<u8>> {
        let Some(built_in) = built_in_kind(name) else {
            return self.attributes.iter().find(|a| a.name == name && a.kind == kind).and_then(|a| index_key(a.kind, &a.value)).into_iter().collect();
        };
        let Some((size, time, leaves)) = self.own else { return Vec::new() };
        if kind != built_in {
            return Vec::new();
        }
        let int = |n: i64| index_key(attribute_type::INT64, &n.to_le_bytes());
        match name {
            "size" => int(size.min(i64::MAX as u64) as i64).into_iter().collect(),
            "modified" => int((time / 1_000_000_000) as i64).into_iter().collect(),
            _ => {
                let mut keys: Vec<Vec<u8>> = leaves.iter().filter_map(|leaf| index_key(attribute_type::STRING, leaf.as_bytes())).collect();
                keys.sort();
                keys.dedup();
                keys
            }
        }
    }
```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which files | Regular files | Symbolic links too: their size is their target's length, never what is searched for |
| The `name` key | The last part of each name | The whole path: a directory renamed would change every key under it |
| `modified`'s unit | Seconds | Nanoseconds: a query compares seconds, and every write within a second would move the key |
| Where the keeping happens | Where a file's new entry is written | In each write function: a new one would have to remember |
| A new version | 14, only for these indexes | 13: older software would leave a `size` index wrong on its first write |

### See it work

`make query64-test` types `index make size`, then `query -d /docs 'size == 6 && name == "c*"'`, on both CPUs; the host asks the disk the same afterwards and `tfstool fsck` checks it. On the host, `cargo test` in `taajfs/`.

### Read more

- Entry 471, own-index-1: A file's own name, size and time indexed, TaajFS version 14 ([the journal's list](../docs/journal/README.md))

---

## 10.33 Version 15: snapshots

### The idea

A **snapshot** is the whole tree of a volume, kept read only as it was at one moment, while the live tree goes on changing. A copy-on-write file system gets one almost free. A change never writes over a committed block: it writes new blocks up to a new root. So the old tree is still on the disk, whole. Keeping it costs one pointer, plus not giving its blocks away while it is kept. A **roll back** makes the live tree a snapshot again: an update that failed is undone in one commit.

### An analogy

A photograph of a whiteboard. Taking it costs nothing, and the board can be wiped and written over. But here the photograph is not a copy: it is the same ink, and the board keeps every stroke the photograph shows until the photograph is thrown away.

### How TheTaaJ does it

Entry 472 (`snap-1`) added version 15.
- **A snapshot is a directory entry.** The root has a hidden directory (`SNAPSHOTS_DIR`, its name starting with the DEL byte, as the inode table's and the indexes' do), and each entry in it is a root directory: the live root as it was, less that directory.
- **Taking one** writes a copy of the root's directory without the snapshots' entry, and the entry. Everything else is shared.
- **Freeing** is the work. A block is free when neither the live tree nor any snapshot reaches it. An ordinary commit still compares the old tree with the new (entry 080's way, section 10.4) and frees what only the old one reached, except what a snapshot reaches. Those blocks are walked once, and walked again only when a snapshot is taken or deleted, since a snapshot never changes. A commit that takes or deletes one walks the whole new tree instead.
- **Rolling back** makes the live root the snapshot's root with the snapshots' directory put back. The inode table and the indexes are inside the root, so they go back too, and every snapshot stays.
- **The check** walks each snapshot after the live tree. Damage in one is reported as one problem, and repair deletes that snapshot, which it cannot mend.

`taajfs/src/volume.rs:1984-2000`

```rust
    fn tree_changes(&mut self, old_root: Ptr, new_root: Ptr) -> Result<Option<(Vec<u32>, Vec<u32>)>> {
        // The tree written with copies, the one before without (the
        // commit that raises the volume to version 16): walked.
        if self.repairing || self.copies != self.sb.copies() {
            return Ok(None);
        }
        let snapshots = self.snapshots_dir(new_root)?;
        if self.snapshots_dir(old_root)? != snapshots {
            return Ok(None);
        }
        let (mut gone, came) = self.changed_blocks(old_root, new_root)?;
        if let Some(dir) = snapshots {
            let pinned = self.pin(dir)?;
            gone.retain(|&number| pinned.get(number as usize) != Some(true));
        }
        Ok(Some((gone, came)))
    }
```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where snapshots live | A hidden directory of the root | The superblock: a new layout in a sector with little room left |
| A snapshot's root | The live root less the snapshots | The live root whole: snapshots would hold older ones, and deleting one would free nothing |
| Freeing | Compare, less a cached walk of the snapshots | A walk at every commit (what entry 080 removed); a count per block (a write per shared block) |
| Damage in a snapshot | Repair deletes it | Mending it: it is read only, and shared |

### See it work

On the host: `tfstool snapshot v.img take before`, change a file, then `tfstool snapshot v.img get before NAME` shows the old contents, and `tfstool snapshot v.img rollback before` brings them back. `cargo test` in `taajfs/` runs a power cut at every write of a take, a roll back and a delete. TheTaaJ's file service has no request for snapshots yet: that is the next step.

### Read more

- Entry 472, snap-1: Snapshots of a TaajFS volume, version 15 ([the journal's list](../docs/journal/README.md))

---

## 10.34 Version 16: a copy of every metadata block

### The idea

A checksum finds a bad block, but cannot bring it back. A file system that keeps **two copies of its metadata** (directories, inodes, index blocks) can: it reads the good copy, and a **scrub**, a read of everything, writes the bad copy again from the good one. ZFS calls these "ditto blocks" and Btrfs "DUP". Data is not copied, which would double every write. The names and the structure that lead to the data are copied, because one bad block there loses many files.

### An analogy

A spare key kept at a fixed place, say under the third flowerpot. Nobody writes down where it is; everyone knows the rule. And the key proves itself: if it opens the door, it is the right key.

### How TheTaaJ does it

Entry 473 (`copies-1`) added version 16.
- **The copy of block `n` is at `copy_of(n)`,** half the data area further on. Nothing records it. The pointer to `n` carries `n`'s CRC32 (section 10.10), and a block at the copy's place is believed only if it has that sum.
- **Every metadata block is written with its copy**, to a pair of blocks found free together. Every walk that counts a metadata block for the free map counts its copy, so a copy is used exactly while its block is.
- **A read that fails its check reads the copy.**
- **Turning copies on** writes every metadata block again with its copy, in the commit that raises the version. On a volume of 16, every one has a copy.
- **The check is the scrub.** It reads each copy too, and says which of a pair is bad. Repair writes it again from the other, in place: the same bytes the pointer's check already names.

`taajfs/src/volume.rs:1207-1219`

```rust
    fn read_checked(&mut self, (number, check): Ptr) -> Result<Block> {
        let primary = self.read(number).and_then(|block| verify(number, check, &block).map(|()| block));
        match primary {
            Err(error) if self.sb.copies() && check != 0 && number < self.sb.total_blocks => {
                let copy = copy_of(self.sb.total_blocks, number);
                match self.read(copy) {
                    Ok(block) if block_check(&block) == check => Ok(block),
                    _ => Err(error),
                }
            }
            result => result,
        }
    }
```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where a copy is | A fixed function of the block's number | Two numbers in every pointer: a new layout for every block that holds a pointer |
| What is copied | Metadata | Data too: every write doubled |
| Mending | In place, from the other copy | A new block and a commit per mend |
| Turning it on | Every metadata block rewritten in the commit that raises the version | Copies from then on only: a walk could not tell which blocks have one |

### The scrub, on TheTaaJ

A read falls back to the copy, but the bad block stays bad until something writes it again. **A scrub** reads every metadata block with its copy and writes the bad one of a pair again from the good one, while the volume is in use. Entry 480 (`copies-2`) added it to the file service, as the file protocol's SCRUB request, and a `scrub` program to ask for it.
- **The list:** the walk that builds the free map, run on a bitmap of its own, records every block it marks as metadata, with the check its pointer carries. Only those are on the list: a data block has no copy, and what lies at its "copy's" place belongs to another file.
- **The reads go past the cache to the disk** (`read_medium`): a block cached before the disk went bad would look good.
- **In steps:** 32 pairs at a time, whenever no request is waiting, and after every group of requests, so other programs are never kept waiting long.
- **No walk at the start** (entry 484, `scrub-steps-1`): the walk itself goes in steps, a stack of what is left to visit and two bits a block (done, finished), with no list of every block. On a volume of 50,000 files the start took 4.2 seconds before, longer than init's watchdog allows, and the longest step 4.4 seconds; now the start takes microseconds and the longest step about 8 ms.
- **A commit between steps:** it tells the scrub what it freed and what it wrote, which it works out for its free map anyway. The scrub clears the freed blocks' marks, takes the written ones as done (written with their copies), and starts again at the new root, passing over finished subtrees. Every pointer it follows is read in the tree as it is now, so a mend never writes old bytes to a block given out again.

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The list | The free-map walk, recorded | A walk of its own: a second place that must know every kind of metadata block |
| After a commit | The list made again, going on by number | The old list: a freed block given out again would be "mended" with stale bytes |

### See it work

On the host: `tfstool copies v.img`, then damage a byte of a directory block. `tfstool ls v.img` still lists it; `tfstool fsck v.img` says "mended from its copy"; `tfstool fsck v.img --repair` writes it again, and the next `fsck` is clean. `cargo test` in `taajfs/` damages a directory block, an inode, an index block and an attribute block at once, and reads every file whole.

On TheTaaJ, on a disk with copies, type `scrub`: it says how many metadata blocks were read with their copies, and how many were mended. `make scrub64-test` damages three blocks on the host before the boot. `cat` reads one file whole and mends its two damaged blocks as it reads them, `scrub` mends the third ("1 mended"), and the disk checks clean afterwards.

To try it by hand (`damage-1`), damage a file's block on the host with the machine shut down:

    tfstool copies DISK            # once: the volume keeps copies from now on
    tfstool damage DISK d/kept.txt # one byte of its inode block flipped; its copy kept

Then boot, and type `scrub`, or read the file. `tfstool damage` refuses a volume without copies (nothing could mend the block) and an encrypted one. It reads the volume to find the file, and TaajFS mends a damaged block as it reads it, on the host too: damaging a second file, or reading it with any tfstool command, mends a block damaged earlier on the way to it, if it lies on that way (the directory above both, say).

### Read more

- Entry 473, copies-1: A copy of every metadata block, and mending from it, version 16 ([the journal's list](../docs/journal/README.md))
- Entry 480, copies-2: A scrub on TheTaaJ ([the journal's list](../docs/journal/README.md))
- Entry 484, scrub-steps-1: the scrub's walk in steps ([the journal's list](../docs/journal/README.md))

---

## 10.35 Version 17: longer names, bigger volumes, and resizing

### The idea

Three limits every file system meets, and how each is raised:
- **The longest name.** Linux and the BSDs allow 255 bytes in one name (`NAME_MAX`); TaajFS allowed 64. Room for a name is a trade: a slot big enough for 255 bytes wastes space in every directory of short names. ext4 and TaajFS both use **variable-length entries**: a short name takes one slot, a long one more.
- **The biggest volume.** A file system that keeps a **free map** (a bit for each block: in use or not) needs a way to find the map's pieces. One index block naming every piece runs out; a **second level** of index - an index of indexes, as a big file has - goes much further.
- **Resizing.** A volume made bigger gets free blocks at its end. A volume made smaller must have nothing at its end, or must move it first.

### An analogy

A notebook's index: one page of entries is enough for a thin notebook. A thick one gets an index of index pages. And a name too long for one line of the index continues on the next lines.

### How TheTaaJ does it

Entry 474 (`names255-1`) added version 17.
- **Names of up to 255 bytes.** An entry of a version-8 directory block takes up to five 64-byte slots: 40 bytes of name in the first, then 60 in each slot after. A name of up to 64 bytes is written byte for byte as before, so only a longer name raises the volume.
- **Programs reach them** since entry 478 (`names255-2`): the file protocol's version 2 sends a path's length in two bytes, takes names of 255 bytes (`COMPONENT_MAX`) and paths of 4095 (`NAME_MAX`, one less than C's `PATH_MAX`, 4 KiB). libc's `NAME_MAX`, `PATH_MAX` and `pathconf` are read from those constants. Version 2's requests are numbered from 65, so a program built for version 1 is answered `OldProtocol` and its request is never misread.
- **A free map of two levels.** A map of more chunks than its index names (past about 32 GiB) has the magic "JAM9". Each pointer in its index names a group block of 341 chunk pointers. That reaches about 10.6 TiB. A commit writes again only the groups whose chunks moved.
- **A features word.** Version 16 meant "every metadata block has a copy" (section 10.34). From 17 on, copies are a bit in the superblock's spare word, so a volume can have long names without paying for copies.
- **`Volume::resize`** changes the block count in one commit, the tree unchanged. Growing needs the device to have the blocks. Shrinking first moves every block in use past the new end below it, in every tree (the live one, snapshots, clones), in a commit of its own (`shrink-1`); if they do not fit, it fails with how many there were, changing nothing. Copies are placed by the volume's size (`copy_of`), so a volume with them has them dropped, resized, and made again at their new places.
- **Growing while mounted** (entry 481, `fstools-1`): the file protocol's RESIZE (104) and the program `growfs` make the volume as big as its disk or partition, or a number of blocks given, while programs use it. Never smaller: that is asked for by name, with `shrinkfs [PATH] BLOCKS` or, on a volume nothing has mounted, `tfstool shrink`. An encrypted volume shrinks too, its seal tree written again after the new end (`shrink-2`), by about 3% at least; it does not grow. A volume with copies has them dropped and made again, as `Volume::resize` does offline; the service refuses while a scrub or a trim runs, whose places would move.

`taajfs/src/format.rs:1034-1043`

```rust
    /// How many version-8 slots it takes: 1 for a name shorter than 40
    /// bytes (a NUL after it in the slot); else 1 and a slot for each 60
    /// bytes after the 40 - at least one, which for a name of 40 holds
    /// only its end.
    pub fn slots8(&self) -> usize {
        match self.name_bytes().len() {
            short if short < NAME8 => 1,
            long => 1 + (long - NAME8).div_ceil(MORE_NAME8).max(1),
        }
    }

```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Long names | More slots of the same 64 bytes | Bigger slots: every short name pays |
| Version 16's copies | A feature bit from 17 on | Version numbers alone: long names would force copies |
| A bigger map | A second level, only when needed | The second level always: a block more for every small volume |
| Resizing with copies | Dropped, resized, made again | Moving every copy within one commit: the old tree's copies and the new ones in one free map, two sizes at once |

### See it work

On the host: `tfstool put v.img "$(printf 'L%.0s' {1..255})" file` raises the volume to 17. `tfstool grow v.img 10000` and `tfstool shrink v.img 5000` change its size; `tfstool fsck v.img` is clean after each. `cargo test` in `taajfs/` grows a sparse volume past 32 GiB, cuts the power at every write of a resize, and fills a hashed directory with names of 255 bytes. On TheTaaJ, `make longnames64-test` makes, lists, renames and removes names of 255 bytes through libc and the shell, and reads the disk back on the host.

### Read more

- Entry 474, names255-1: Names of 255 bytes, a free map of two levels, and resizing, version 17 ([the journal's list](../docs/journal/README.md))
- Entry 478, names255-2: the file protocol's version 2, names of 255 bytes for programs ([the journal's list](../docs/journal/README.md))

---

## 10.36 Version 18: TRIM, quotas and compression

### The idea

Three ways a file system saves or shares space:
- **TRIM** (a **discard**): a flash disk does not know which of its blocks hold nothing. Told, it can erase them ahead of time and wear evenly; a disk image on a host becomes smaller (a **hole**). The danger is telling it too early: a discarded block may read back as anything.
- **Quotas**: a limit for each owner (a user id), in blocks and in files. A write that would take the owner past it fails with `EDQUOT`. The file system must know what each owner uses without counting the whole disk for each write.
- **Compression**: text and logs shrink to a fraction under a fast compressor such as **LZ4**. A file system compresses a group of blocks together (a **cluster**) and keeps the result only if it saves space. A write into the middle must decompress, change and compress the whole cluster again.

### An analogy

A library returns shelves to the building only after the new catalogue is printed and the old one is no longer consulted. And it keeps a running tally of each member's loans: it adds and subtracts at the desk, and an audit now and then counts the shelves to check the tally.

### How TheTaaJ does it

Entry 475 (`trim-1`) added version 18.
- **Discards, a commit late.** A commit writes its new tree into one superblock slot; the other slot still names the tree before. That older tree is what a check falls back to, so its blocks must stay readable. So the blocks a commit frees are discarded at the next commit, and only those still free then. They are told in runs, one request per run. `BlockDevice::discard` does nothing unless a device says otherwise; the host tool punches holes in the image. On TheTaaJ (entry 477, `trim-2`) the file service asks its disk once, at mount, whether it takes the block protocol's DISCARD, and sends each range rounded inward to the disk's unit and split at its largest count. A disk that answers Unsupported is asked for none again.
- **On TheTaaJ** (entry 481, `fstools-1`): `fstrim` asks the file service's TRIM (101), done in steps between other requests, as a scrub is. A commit between two steps changes which tree the other slot holds, so the next step walks it again first. The whole-volume pass also keeps the other slot's free map, which a mount of that slot reads. A disk that takes no discards answers NotSupported: no count of blocks nothing was told of. `quota` reads and sets quotas through QUOTA_GET (102) and QUOTA_SET (103), and libc's `quotactl` (Q_GETQUOTA, Q_SETQUOTA) does the same for C programs. All four requests are answered only on the root channel that may change files: ReadOnly on one for reading, NotPermitted on an opened file's.
- **A whole-volume pass** (`Volume::trim`, `tfstool trim`, like Linux's `fstrim`) tells every free block, except those the other slot's tree reaches.
- **Quotas in a hidden file.** `\x7fquotas` in the root, beside the inode table and the snapshots, holds each owner's limits and use. A feature bit in the superblock says the volume keeps them.
- **Counted at each commit.** What a change does to each owner is found from the two trees' difference, the way the free map is kept: only the directories whose blocks differ are read. A directory moved whole is no change. A change that takes an owner past a limit is refused, and nothing is written. Shrinking and deleting are always allowed, and so is a roll back to a snapshot.
- **Checked.** `fsck` counts each owner's files as it walks and compares the count with the file. Repair counts again and keeps the limits.
- **Compressed clusters.** A file with the attribute `taaj:compress` has its data written 8 blocks (32 KiB) at a time through an LZ4 encoder written for TaajFS (`taajfs/src/lz4.rs`). A cluster that compresses into fewer blocks keeps its stream in its first slots and a **marker** in each slot after: a pointer to no block whose check says how many blocks the stream takes. A hole is `(0, 0)`, so a marker cannot be mistaken for one. A cluster that saves nothing is written plain. `fsck` checks each cluster's shape and decompresses its stream.

`taajfs/src/format.rs:1893-1898`

```rust
impl Quota {
    /// Whether it uses more than a limit allows.
    pub fn over(&self) -> bool {
        (self.block_limit != 0 && self.blocks > self.block_limit) || (self.file_limit != 0 && self.files > self.file_limit)
    }
}
```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| When to discard | One commit after the free, if still free | At the free: the other slot's tree, the fallback, would read back as anything |
| Where use is kept | A file in the tree, written with each commit | In the superblock: no room; outside the tree: not crash-safe with it |
| Counting use | From the two trees' difference | A walk for each write: the whole disk read |
| What a snapshot holds | No one's | Charged to the owner: deleting a file would free nothing until the snapshot went |
| Compressed data's place | Clusters of 8 blocks, markers in the slots they free | Extents of any length: a new kind of pointer list, and every reader of one changed |

### See it work

At TheTaaJ's shell: `quota set 0 1 0`, then any write is refused, "over the disk quota"; `quota` lists each owner; `fstrim` says how many blocks it discarded; `growfs` grows `/` to its disk. `make fstools64-test` does all of it on a disk the host made 4 MiB bigger. On the host: `tfstool quota v.img 0 100 5` sets owner 0's limits; `tfstool quota v.img` lists every owner. A `put` past the limit says "would be past its quota". `tfstool rm` then `tfstool trim v.img` gives the space back: `du v.img` shrinks. `tfstool compress v.img log` compresses a file already there; a log of 47 blocks takes 12. `cargo test` in `taajfs/` cuts the power at every write while discarding, counting quotas and compressing, checks the counts against a walk after every commit, and compares 120 random writes and cuts to a compressed file with a plain copy.

### Read more

- Entry 475, trim-1: TRIM, quotas per owner and compressed files, version 18 ([the journal's list](../docs/journal/README.md))
- Entry 477, trim-2: TRIM on TheTaaJ's own disks, through the block protocol's DISCARD ([the journal's list](../docs/journal/README.md))
- Entry 481, fstools-1: TRIM, quotas and growth on TheTaaJ - fstrim, quota, growfs, quotactl ([the journal's list](../docs/journal/README.md))

---

## 10.37 How full: SPACE, statvfs and df

### The idea

A program about to write a big file, an installer, or a person wondering why a write failed all need to know how big the volume is and how much room is left. POSIX's `statvfs` says it for the file system a path is on, and `df` prints it for each one.

### An analogy

The gauge on a fuel tank. It tells you nothing about any one trip, only how much the tank holds and how much is left.

### How TheTaaJ does it

Entry 481 (`df-1`, K227) added the file protocol's request 35, **SPACE** (99 since the protocol's version 2, entry 481 `names255-2`). It goes to the volume a path is on, as STAT does. Its answer is the block size, the blocks, the free blocks and those a program may have, the longest name, and a read-only flag. Each store says what it knows:
- **TaajFS:** the superblock's blocks and the free map's count. Every free block is a program's to have, since a commit that would not fit is refused (Full) and leaves the volume as it was.
- **FAT:** its clusters and the free ones, which FSInfo says or the table is counted for.
- **Files in memory, `/proc`, `/dev`, `/system`:** cannot say, and answer NotSupported rather than make a number up.

The service adds the read-only flag when the channel the request came on can only look:

`fileserver/src/lib.rs:1885-1890`

```rust
        protocol::SPACE => {
            store.stat(name)?;
            let mut space = store.space()?;
            if access == Access::ReadOnly || store.read_only() {
                space.flags |= protocol::SPACE_READ_ONLY;
            }
```

On top of it:
- **The client:** `Files::space` and `File::space`.
- **libc:** `statvfs` and `fstatvfs` (`libc/src/statvfs.rs`), which said ENOSYS before. TaajFS has no fixed table of files, so `f_files` is the blocks, as btrfs says. A store that cannot say is ENOSYS.
- **`df`:** a C program on `statvfs` alone, so the same file builds on the host and agrees with GNU's `df` there. With no paths it shows `/`, and `/mnt`, `/tmp` and `/system` when their numbers are not `/`'s. A program here cannot read a table of mounts.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the numbers come from | A request of the file service, per volume | A kernel call: the kernel does not know what a file system holds |
| A store that cannot say | NotSupported, and ENOSYS from libc | A made-up size for files in memory: a number nobody could act on |
| `df` | C on `statvfs`, built like the other C programs | A Rust program: `statvfs` would then be tested by no program |
| `df`'s list | `/`, then the mount points whose numbers differ | A mount table: the namespace is each program's own, and the file service does not give it out |

### See it work

At TheTaaJ's shell: `df`, `df -h`, `df /mnt /tmp` (with a FAT volume on a second disk). `/mnt`'s size is the one the `[mnt] ready:` line says; `/tmp` says it cannot say. On the host: `cargo test` in `fileserver/` (SPACE on TaajFS, on each kind of FAT, in memory), and `make mnt64-test aarch64-mnt-test`.

### Read more

- Entry 479, df-1: How full a volume is, SPACE, statvfs and df ([the journal's list](../docs/journal/README.md))

---

## 10.38 Version 19: small files in their inodes

### The idea

A file of a hundred bytes needs an inode, which says who owns it and how big it is, and a data block for its bytes. Most of the data block is empty. ext4's **inline data** keeps such a file's bytes in the inode's spare room instead, so the file is one block, read and written once.

### An analogy

A small note pinned to the front of a folder, instead of filed inside it: one thing to pick up, not two.

### How TheTaaJ does it

Entry 482 (`inline-1`) added version 19.
- **How much fits:** a version-8 inode is one 4 KiB block whose header takes 80 bytes. Pointers to the data blocks go after it, or a symbolic link's target. A file kept in its inode needs no pointers, so the rest, **4016 bytes**, holds its bytes.
- **When:** every change that leaves a file that small stores it in its inode: a write, a whole file put, a cut. One that grows it past 4016 bytes writes its bytes out to a block first. A big file cut small moves back in.
- **The mark:** the inode's depth says `INLINE_DEPTH`, which no other inode has. A feature bit says the volume keeps such files, in both superblock slots before the first one is written. Code of version 18 would read an inline file as holes, so it refuses the volume by its version.
- **When the volume is raised:** as every feature is, at its first use. The file service lets the first write that would keep a file in its inode raise the volume to 19, before that write. A volume only mounted, read, or mounted read-only keeps its version, byte for byte: a stick shared with an older build still reads there. The host's tool never raises it.
- **Everything else follows the inode:** a snapshot keeps the old inode and so the old bytes; a copy of the inode holds them; the scrub mends them with it. A quota counts an inline file as its inode alone. A small file is kept inline rather than compressed. The free map, TRIM and `check` see no data block.
- **`check`** finds an inline file whose size is more than the inode can hold, and repair cuts it to the bytes the inode has.

`taajfs/src/format.rs:450-457`

```rust
/// The most bytes a file keeps in its inode (version 19, inline-1): the
/// room after the header, where a bigger file's pointers go and a
/// symbolic link's target - 4016 bytes.
pub const INLINE_MAX: usize = BLOCK_SIZE - INODE8_HEADER;
/// The depth an inline file's inode says (its high byte): no pointers,
/// no blocks - its bytes after the header. No other inode has a depth
/// past 2.
pub const INLINE_DEPTH: u16 = 0xFF00;
```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How many bytes | Every byte after the header: 4016 | A fixed small number (ext4's 60 in the inode itself): the rest of the block is empty anyway |
| Moving back in | Whenever a change leaves the file small | Never: a file once big would cost a block for good |
| The mark | A depth no other inode has | A flag in the type: every reader of the type would have to mask it |
| Quotas | The inode alone | The length in blocks: a block charged that is never used |

### See it work

After a boot test has written small files, its disk is version 19 and `tfstool dump` marks those files `(inline)`. `cargo test` in `taajfs/` moves files in and out at every size, cuts the power at every write while they do, and compares 300 random changes with a plain copy. Measured in TheTaaJ with smallfiles-2's harness (KVM, one CPU, 1000 files of 100 bytes, three runs each, µs per file): made 1529 → 1285, looked up 56 → 31, read 147 → 66. Files of 4096 bytes, past the room, are as before.

### Read more

- Entry 482, inline-1: small files in their inodes, version 19 ([the journal's list](../docs/journal/README.md))

---

## 10.39 Version 20: a volume id

### The idea

A disk has an identity of its own: an MBR's signature, a GPT's GUID. Those describe the disk, not what is on it. A volume copied to another disk, or a partition moved, would lose its identity, and two images made from one keep the same. A **volume id** is 16 random bytes kept in the volume itself, as ext4's UUID is.

### An analogy

A serial number engraved on a book rather than written on the shelf it stands on: move the book, and the number goes with it.

### How TheTaaJ does it

Entry 483 (`volid-1`) added version 20.
- **Where:** in the superblock, right after version 8's extension: 16 bytes at byte 72, then a CRC32 of the 88 bytes before it at byte 88. Feature bit 16 says it is there. A slot whose id is not what was written is not trusted, as any damaged superblock.
- **Made:** `tfstool mkfs` gives a new volume a random id. `--volume-id` sets one, and `--no-volume-id` gives none, for a version-1 image the C tool can read. The file service gives a volume without an id one at its first change, from the kernel's random source. A volume only mounted or only read keeps its version.
- **Kept:** every commit carries it over, so it survives a resize, copies, snapshots, a roll back and repair. `tfstool clone-id` gives a copied image a new one, so two copies can be told apart.
- **Said:** by `tfstool dump`, by the file protocol's SPACE after its first 36 bytes, and by `statvfs`'s `f_fsid`.

`taajfs/src/format.rs:653-658`

```rust
/// Where a version-20 superblock keeps its volume id (FEATURE_VOLUME_ID):
/// right after version 8's extension, at byte 72, 16 bytes; then a CRC32
/// of the 88 bytes before it, at 88. 92 bytes in all, inside one sector.
pub const VOLUME_ID_AT: usize = SUPER8_SIZE;
pub const VOLUME_ID_SIZE: usize = 16;
pub const SUPER20_SIZE: usize = VOLUME_ID_AT + VOLUME_ID_SIZE + 4;
```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where | After version 8's extension, with a check of its own | In a file of the tree: a loader would have to walk the tree to find it |
| A copy told apart | `tfstool clone-id` | A new id at every mount: a volume's id would not be its own for life |
| Said to programs | SPACE's answer, 16 bytes more | A new request: SPACE already says what a volume is |

### See it work

`tfstool mkfs a.img 1024` twice gives two ids, which `tfstool dump` shows; `tfstool clone-id copy.img` gives a copy its own. `cargo test` in `taajfs/` keeps one id through a resize, copies, a snapshot and a roll back, and a repair, and cuts the power at every write while a volume is given one.

### Read more

- Entry 483, volid-1: a volume id, version 20 ([the journal's list](../docs/journal/README.md))

## 10.40 Version 22: a commit's record, one flush a commit

### The idea

A commit wrote its tree, flushed, wrote the superblock, and flushed again: the first flush so that a superblock never reaches the disk before the blocks it points to. Each flush is a round trip to the driver and a wait for the disk, and a small file's create is one commit. A **commit record** makes the first flush unnecessary: the commit writes, next to its tree, a list of every block it wrote with each block's CRC32, and the superblock points to that list. The superblock then goes to the disk together with its tree, and a mount checks the list. If any block on it did not land, the commit was cut short, and the slot before it is used instead.

### An analogy

A parcel with a packing list taped inside the lid. You no longer wait for the parcel to be packed before writing the label: whoever opens it checks the list, and an incomplete parcel is sent back.

### How TheTaaJ does it

j115-3 added version 22.
- **The record:** one block, holding "TFCR", the generation it was written for, the count, then (block, CRC32) pairs, and a CRC32 of the whole block at its end. A record lists up to 510 blocks: every block written since the last commit that the new free map keeps used, data included. A commit that wrote more writes an empty record and flushes before its superblock, as below version 22.
- **The superblock:** feature bit 256 says it has a record. The pointer is at byte 488, with a CRC32 of the generation and the pointer, all in the first sector.
- **Mount:** of the two slots, it takes the newer one whose record holds. If neither holds, that is damage, not a cut (a cut leaves the slot before it whole), so it takes the newer one as before. `tfstool check` says when a slot was passed over.
- **Kept used:** the committed record, until the next commit lands, so a cut commit can still be told from a whole one.
- **Not used:** on an encrypted volume, whose device already flushes before each superblock to seal it, and on a volume that keeps copies. There a block that does not match its pointer is read from its copy, and a record could not tell that apart from a block that never landed.
- **Raised:** by the file service at a volume's first change, once both slots are version 8 or above. A volume only mounted or only read keeps its version.

`taajfs/src/format.rs:681-688`

```rust
/// Where a version-22 superblock keeps its commit's record (j115-3): a
/// pointer (12 bytes) after where an encrypted volume keeps its crypto
/// header (92..488, `seal.rs`; such a volume keeps no records, but the
/// two never share a byte), then a CRC32 of the generation and the
/// pointer (`record_crc`) - all in the first sector, which a disk
/// writes whole or not at all. A plain volume leaves 92..488 zero.
pub const RECORD_AT: usize = 488;
```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What is checked | Each block's CRC32, listed | The tree walked at mount: as slow as the volume is big |
| Which blocks | Those written since the last commit that the new map keeps used | All written: a block freed again could be overwritten by the next commit, and a whole commit would then look cut |
| A bad block in the newest commit | The slot before it, said by `tfstool check` | Refusing to mount: a cut commit is normal after a power cut |
| Volumes with copies | Two flushes, no record | A record that accepts either copy: a cut commit would leave one copy only until a scrub, and fsck would call it damage |

### See it work

`cargo test` in `taajfs/` cuts the power at every request of two commits, on a disk that writes its cache out in any order. Each time a different part of the cache reaches the disk: the superblocks only, nothing, everything, or one of 197 seeded random halves, half of them with the superblocks always among it. The volume mounts with the old state or the new, and fsck finds nothing wrong. The same runs through the block cache. A record that lists only half its blocks fails these tests. The host's smallfiles example counts one flush per commit, where it counted two.

### Read more

- j115-3: commit records, version 22 ([the journal's list](../docs/journal/README.md))

## 10.41 Version 26: block numbers past 2^32

### The idea

Every block number TaajFS kept in a superblock, an attribute pointer or a commit's record was a u32, so no volume could pass 16 TiB, and a file could not pass what two levels of index reach (148 GiB). The superblock's generation was a u32 too: 2^32 commits, about 64 days of creating small files without a pause. Version 26 gives each of those 64 bits, and changes nothing for a volume that does not need them.

### An analogy

House numbers on a street that keeps growing. The street gets six-digit numbers, but a house keeps its old door plate until it is rebuilt, and a new plate is only made for a house whose number does not fit the old one.

### How TheTaaJ does it

fs-pool-1 added version 26 (the design: `docs/design/taajfs-pools.md`, Part 1).
- **The superblock:** the block count, the root and the free map are the u64s of version 8's extension; the u32 words at 12, 20 and 24 keep their low halves. The generation's high word is at byte 504, then a CRC32 of the generation's two words at 508, all in the first sector. A slot whose high word does not match its CRC is not trusted.
- **Pointers:** any 12-byte pointer may name a block past 2^32. Below version 26 such a number is still damage.
- **Only where needed:** a file, directory or hashed directory whose attribute block is past 2^32 is written as JAI9, JAF9 or JAH9, which name that block with a 12-byte pointer. A JAI9 holds 4012 bytes of a link's target or an inline file (JAI8: 4016), and a JAF9 first block 62 slots (JAF8: 63). A link of 4013 to 4016 bytes gets its attribute block below 2^32, or the change fails with TooBig and changes nothing; an inline file of that size moves to a block; a full first directory block moves its last entry on. A commit's record that lists a block past 2^32 is a TFC2 (339 entries, a 64-bit generation); otherwise it stays a TFCR, checked against the generation's low word.
- **Bigger files:** three and four levels of index, up to 334 x 341^4 blocks (about 16.4 PiB).
- **Raised:** in both slots first, as every version, and only when needed: a file that needs a third level of index, a generation within 2^20 of 2^32 (after any commit), a grow past `MAX_BLOCKS17`, `tfstool mkfs --version 26` or of more blocks than `MAX_BLOCKS17`. Never on an encrypted volume, whose superblock's MAC does not cover the high word: there a file that needs three levels is TooBig, and a commit past 2^32 is refused, as before.
- **Bigger volumes:** past `MAX_BLOCKS17` (about 10.6 TiB) a volume keeps its free map as a JAMA tree (10.42), up to `MAX_BLOCKS26`, 2^51 blocks (8 EiB).

`taajfs/src/format.rs:1361-1369`

```rust
/// Where a version-26 superblock keeps its generation's high 32 bits
/// (the low ones are the u32 at 16): after version 22's record, at 504;
/// then at 508 a CRC32 of the two words (`generation_crc`), as
/// `record_crc` checks the record's pointer - all inside the first
/// sector, which a disk writes whole or not at all. An encrypted
/// volume's crypto header (92..488) never shares a byte with them, and
/// no such volume is of version 26.
pub const GENERATION_HIGH_AT: usize = SUPER22_SIZE;
pub const SUPER26_SIZE: usize = GENERATION_HIGH_AT + 4 + 4;
```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How many versions | One for every 64-bit change | One per change: every version is an upgrade path to keep and test |
| The 9 layouts | Only for an attribute block past 2^32 | Always at 26: every raised volume's files would be written again, and small volumes would lose 4 bytes of inline room |
| A link of 4013 to 4016 bytes | Its attribute block below 2^32, else TooBig | A JAI10 with the target cut: a second layout to read for four bytes |
| Encrypted volumes | Never raised | Raised: the high word would not be under the MAC, and the seals keep 32-bit generations |

### See it work

`cargo test` in `taajfs/` runs with a test switch that writes blocks from a chosen number on as numbers past 2^32 (just past it, and at 2^48), so inodes, directories, attribute blocks, index blocks, records and the free map all land there, then reads them back and checks the volume. It cuts the power at every write of a commit that writes a TFC2 record and of a raise to 26, takes a generation across 2^32, and writes files of three and four levels of index. `tfstool mkfs --version 26` makes a version-26 volume, which `tfstool dump` and `fsck` read.

### Read more

- `docs/design/taajfs-pools.md`, Part 1: bigger volumes, version 26

---

## 10.42 JAMA: a free map for volumes up to 8 EiB

### The idea

The free map of 10.9 is a list of chunks, each a bitmap of 32,768 blocks, named from an index (JAM8) or from groups under it (JAM9). Past about 10.6 TiB the groups no longer fit one block, and a map of every chunk would be read and kept whole: 640 MiB of memory for 20 TiB, almost all of it zeros. JAMA, version 26's map past `MAX_BLOCKS17`, is a tree of the same chunks in which a region with nothing in use is a hole: it has no block on the disk and no page in memory. A volume of 8 EiB with one file in it takes a few blocks of map.

### An analogy

A register of seats in a stadium of a million rows. The old register had one page per row, printed whether anyone sat there or not. The new one has a page per section saying how many seats in it are taken, and a row's page is only printed if someone sits in that row; an empty section is a blank line on the section's page.

### How TheTaaJ does it

fs-pool-1 added JAMA (the design: `docs/design/taajfs-pools.md`, Part 1, The JAMA free map).
- **Leaves:** a leaf is a JAM8 chunk, cut where JAM8 cuts them: leaf 0 holds the first 8,064 blocks in its first bytes, each leaf after it 32,768 blocks. A leaf is a page of the volume's `Bitmap`, the same memory in use and on the disk.
- **Nodes:** above the leaves, nodes of 203 children, each a 12-byte pointer and how many blocks below it are used; a node's own `used` is their sum, and the root's is the volume's. The superblock's free-map pointer names the root; its level is the tree's height, the least that reaches every leaf (5 for 2^51 blocks).
- **Holes:** a child of block 0 and check 0 has nothing used below it. A subtree with nothing used is always a hole, never a node or a leaf of zeros.
- **One form:** a map in any other form - a count that is not the geometry's, a node whose used disagrees with its children's, bytes past the children, a node or leaf of zeros, a leaf whose bits are not its count - is not believed, and mount walks the tree instead (10.9). `check` says why. The blocks such a map names are kept out of use until the next commit, and finding them keeps to the geometry: each node read once, followed only where the one form puts it, at most one read for each place a map of the volume's size has, however damaged.
- **No map at mkfs:** `mkfs` writes the root directory and the superblock, naming no map; the first mount walks the tree (the root directory alone) and the first commit writes the map. A volume below the line whose JAMA root cannot be read at all cannot tell it was JAMA, and writes JAM8 or JAM9 again.
- **Room for the map:** a change leaves free what the next commit's map may take: each leaf there written again, two more, and their nodes (`jama::worst`), which the `Bitmap`'s count of its pages gives at once. A commit that rewrites very many leaves at once may need more; it then fails as full and writes over nothing in use.
- **The commit:** it visits the leaves in memory and those the old map has (a pass over each leaf there, so its time grows with the regions in use), and writes only the leaves that changed and the nodes on their paths, each somewhere new; a leaf emptied becomes a hole and its block is freed. The root is written every commit. A grow or a shrink that changes the height writes the new root in the same commit. As in 10.9, the map's own blocks are marked, and the commit repeats until nothing changes.
- **Memory:** the volume's `Bitmap` keeps a 4 KiB page only for a region that holds anything, under a small table for each 512 regions (64 GiB); a mount of a 20 TiB volume with files in four places far apart keeps four to six pages. Check, repair and `tfstool dump` read the tree the same way, so none of them takes memory for the volume's size.
- **When:** every map of a version-26 volume past `MAX_BLOCKS17`. A grow across the line raises the volume to 26 first, then turns JAM9 into JAMA in the resize's commit, keeping each chunk that holds anything as a leaf where it is (on a volume with copies the resize writes every block again, so none is kept). Once a volume has a JAMA map it keeps one, below the line too. An encrypted volume is never of version 26, so it stops at the line.
- **Files:** the walks of a file - marking its blocks, holding it, freeing it and the check - go down its index a block at a time (`IndexWalk`), and a hole in the index is one step however many blocks it covers, so a sparse file of more than 2^32 blocks takes memory for its depth. What they collect is only the blocks in use: a hold and a removal list those, 8 bytes each. A change that writes a file again - a cut or a growth, a put, a write that is not of the fast kind, a touch, a file written again for copies or an upgrade - streams it: the pointers kept go from the old index into the new one as they come, an index block at a time at each height, a hole as one pointer at the highest height it covers, and an index block the same as the old one is kept where it is (not while copies are turned on or off, a shrink moves blocks, or a repair or an upgrade writes the file again). Its memory is the depth plus what it writes. The check reads the indexes' files and the quotas file whole; they are written without holes, so a hole in one - a damaged inode that claims 2^40 blocks of them, say - is damage, not memory.

`taajfs/src/jama.rs:41-48`

```rust
/// A JAMA node's magic: "JAMA".
pub const MAP_MAGICA: u32 = u32::from_le_bytes(*b"JAMA");
/// Bytes before a node's first child.
pub const NODE_HEADER: usize = 32;
/// A child: its pointer, then the blocks used below it (u64).
pub const CHILD: usize = POINTER + 8;
/// The children a node holds.
pub const FANOUT: usize = 203;
```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The map's shape | A radix tree of bitmap leaves, with holes and counts | Extents in a B-tree (XFS, Btrfs): splits and rebalancing to keep crash-safe, and every user of the bitmap rewritten |
| A leaf | A JAM8 chunk, where JAM8 cuts it | A new size: the conversion from JAM9 could not keep the chunks where they are |
| Empty regions | Holes, never written | Leaves of zeros: a map as big as the volume |
| A map in another form | Not believed: mount walks | Believed when its bits look right: two maps of one state would compare unequal, and a damaged count could hide a block in use |
| Below the line | JAMA stays once written | Back to JAM9: one more conversion to keep crash-safe, for no gain |

### See it work

`cargo test` in `taajfs/` makes volumes of 2^36 and 2^51 blocks on a sparse disk in memory and writes files, directories and attributes past 2^32 on them; grows a volume of version 17 from 10 TiB to 20 TiB and shrinks it back; raises and lowers the tree's height; breaks each rule of the one form and checks that mount walks; and cuts the power at every write of a commit on a 20 TiB volume, of a grow and a shrink across the line and of a height change, with the disk's cache landing in every way. `tfstool mkfs IMAGE 3221225472` makes a 12 TiB image that takes about 50 KiB of disk, and `tfstool dump` prints its map: `free map: JAMA, root at block 9 (level 3), 2 nodes below it, 1 of 98305 leaves (the rest holes)`.

### Read more

- `docs/design/taajfs-pools.md`, Part 1: the JAMA free map; Part 5: its tests

---

## 10.43 Pools: one volume on several disks

### The idea

A volume on one disk is lost with the disk, and is as big and as fast as that disk. A pool puts one volume on several: a **mirror** keeps every block on two or more disks, a **stripe** spreads blocks over several for room and speed, and a **stripe of mirrors** does both. The volume above it is unchanged: its block numbers become *logical*, and the pool turns each into a place on its members by arithmetic. Each member's two slot blocks carry the superblock and a **label** saying who the member is and what the pool looks like, so a change of members commits in the same write as the tree it goes with.

### An analogy

A library that keeps its catalogue in several branches. Every branch's copy of the catalogue page says the date it was printed and which branches hold the books. A new edition is printed only after the books are on the shelves of at least one branch for every shelf number, and a branch whose truck broke down is written off in the next edition's list. On a morning after a storm the librarians compare the dates: the newest edition that the previous edition's list vouches for is the catalogue; a branch whose page names an edition nobody else knows went its own way, and is not let back in by itself.

### How TheTaaJ does it

fs-pool-1 phase 2a added the pool device, phase 2b the scrub, the resilver and the changes of members, and phase 3 pools in the running system (the design: `docs/design/taajfs-pools.md`, Parts 2 and 4).
- **The label:** bytes 512 to 4096 of each slot block (`taajfs/src/pool.rs`): magic `TFPL`, label version 1, the generation (the superblock's), the generation it was built on, the pool id (the volume id: a pool needs one), the member's id and place, a lineage of the pool's last eight **epochs**, up to 16 groups at byte 712 and 64 members at byte 1480, a CRC32 at 4092. A label that breaks any rule - a count, a place, a state that disagrees with the size, a spare byte not zero, a member's *replaced* mark (byte 39 of its record) on a member that is not gone - makes its slot invalid, and the member's other slot is used, as for a torn superblock. `FEATURE_POOL` (512) is of version 26 only, and refuses records, copies and encryption.
- **The mapping:** a group is K columns of n sides with a stripe unit S (64 blocks unless made otherwise), from block 256 of each member. Logical block L of a group: unit = (L - first) / S, column = unit mod K, offset = 256 + (unit / K) x S + (L - first) mod S, on every side of that column. Logical 0 and 1 are each member's own slots. A group not yet in use (EMPTY) is not counted in `blocks()`.
- **The commit:** the volume's commit is unchanged - flush, superblock, flush - and the pool does a step at each. A write is answered Ok when a good side of every column it touched took it; a member whose write or flush fails is not written or read again until the pool is assembled again, and the next commit's labels say FAULTED. The flush before the superblock goes on only if every column keeps a good side; the superblock is written, with each member's label, to every member that is written; the last flush is acknowledged only if every column keeps a good side whose slot write and flush landed. A commit that fails ends the mount. A durable run (the cache's write with its flush) flushes every member holding writes, not only those it carries blocks for.
- **Generations:** the pool keeps a floor, the highest generation of any valid slot it saw or wrote, and the volume's next commit is one past the floor (`BlockDevice::generation_floor`), so a fallback or a retry never uses a number twice.
- **Assembly and the mount:** `Pool::assemble` reads every device's slots, refuses two devices with one member id and two different slots of one generation (naming a split brain when their lineages differ), and finds G, the highest generation that landed: not one held only by members its previous generation does not list as written, nor one held only by sides being rebuilt (a commit is acknowledged only once a good side of every column holds it). It offers the volume G and, at the other slot, only the generation G was built on. Before the volume chooses, blocks come only from members that may give them, and a block none may give is a checksum mismatch, so the volume's fallback works. The volume then calls `mounted(M)`: the pool takes M's configuration, judges each member by the lineage (a member written in an epoch the pool does not know, or after the pool went on without it, refuses the mount and is named), refuses a mount that needs `degraded`, and writes M's slot block to every current member lacking it, then flushes, before it takes any write.
- **Reads and self-healing:** a mirror's 1 MiB region is read from one side in turn, so a long read streams from all of them; a read error goes to the next side. A read through a pointer that does not match its CRC tries the other good sides, then those being rebuilt. The pool never writes a side on its own: `read_checked_heal` says which sides gave other bytes, and the volume, in the same call and only if the block is the committed tree's and nothing since wrote it (the guard its copies' mend has), calls `mend_sides`. Reads from `&mut` entry points heal; a `View`'s reads do not. The cache carries checks down on a pool: it keeps only blocks that matched, and lets go of bytes it read plainly that turn out not to match.
- **Scrub and resilver:** on a pool the scrub walks every block the tree reaches - data, snapshots, held files and the free map's own blocks included - and for each calls `scrub_block`: the pool reads every side below the cache, and writes a matching good side's bytes to each side that differs, under the volume's guard. A block whose check is 0 is compared byte for byte (`unknown` if good sides differ; only sides being rebuilt are written). A device's error is never damage: the walk counts it and is not whole. The same walk is the **resilver**: a member made RESILVERING (a replace, an attach, an online, a stale member found at mount) is rebuilt by a walk that started with no marks after the commit that made it so - a walk running when another member is made RESILVERING starts again from nothing - and every such commit commits held changes first. When a whole walk ends, a commit with the tree unchanged marks the targets ONLINE and removes the members they replace; a block no source could be read for keeps them RESILVERING for another walk. Nothing about a resilver is kept: a crash or a remount starts it again.
- **Changing members:** `replace` (OLD OUTGOING, still written and read, until NEW is ONLINE; one gone is marked *replaced*), `attach`, `detach` (only while the column keeps an ONLINE side, or gives up a replace whose OLD is then ONLINE again; the slots of what leaves are cleared once the next commit is acknowledged), `offline` and `online` (checked against the lineage; `--discard` for a member older than it) are each one commit of the tree unchanged (`Volume::pool_change`). A device about to be written first raises the generation floor past any old slot it holds.
- **Adding room:** `pool add` puts a new group, EMPTY, with its members JOINING, in commit A; commit B is the volume's resize over it. A group is ONLINE in a label exactly when its range ends within that label's superblock size, so a cut anywhere leaves it EMPTY or ONLINE, and the same command finishes an EMPTY one. At most one group is EMPTY.
- **One device made a pool:** offline, `Pool::convert` takes a volume on one device with a volume id and no copies, as a group starting at block 2 so its block n stays logical n, and `Volume::make_pool` commits it twice as version 26 with `FEATURE_POOL`; a cut between leaves the plain volume or the pool, the same tree.
- **A split brain settled:** `Pool::import_only` assembles the members named; the others are compared with nothing and, if listed, taken back as new disks.
- **A change refused changes nothing:** `replace`, `attach`, `detach`, `offline`, `online` and `add` only check and stage; the volume then commits what it held (`commit_held_first`) and the pool applies the change, checking again (`Pool::apply_staged`). A disk given as new that holds something - another pool's member, a TaajFS volume, a partition table, a boot sector, ext2/3/4 - is refused, named, unless forced (`Options::overwrite`, `--force`).
- **In the running system:** mnt, at its start, reads every disk beside the system's, whole and each TaajFS GPT partition on it, for pool slots, assembles each pool by its labels and mounts it at `/mnt/NAME` (`user/src/bin/common/mnt_pools.rs`): NAME, and `degraded`, from `/etc/mnt/pools` (`ID NAME [degraded]`), else `/mnt/pool`, never degraded. A pool refused - a member missing, a split brain - is said in the log and waits for `pool import NAME --only MEMBER`. The `pool` program asks mnt with the file protocol's POOL request (`fileserver/src/pool.rs`): `pool status`, `pool scrub`, `pool replace /mnt/pool OLD disk.2`, `attach`, `detach`, `offline`, `online [--discard]`, `add`, `import`, members by id or by disk (`disk`, `disk.2`, `disk.2:1`); only an administrator is answered. The scrub and a resilver run in steps of 32 blocks when no request waits, their progress, end and every mend or read error said in the log.
- **On the host:** `tfstool mkpool OUT --mirror A B` (or `--mirror A B --mirror C D`, a stripe of mirrors, or `--stripe A B C`) makes a pool on existing sparse images and writes OUT, a pool file holding `pool:A,B`. Every command takes OUT, or `pool:A,B` itself, wherever it takes an image; `--degraded` mounts one with a member missing, and `tfstool pool status OUT` prints its members. `tfstool pool replace|attach|detach|offline|online|add|scrub OUT ...` change it (a member named by its id or its image) and rebuild what needs it before they end, keeping OUT naming its images; `tfstool pool attach IMAGE NEW` makes a volume on one image a mirror; `tfstool pool import --only MEMBER OUT` settles a split brain; `tfstool damage OUT --member M NAME` damages one side for a test by hand. `fsck`, `dump` and `pool status` judge a pool as a mount would, writing nothing.

`taajfs/src/pool.rs:1367-1382`

```rust
    fn whole(&self, ok: impl Fn(usize) -> bool) -> bool {
        for (g, group) in self.config.groups.iter().enumerate() {
            if !self.counted_online(group) {
                continue;
            }
            if group.state == GroupState::Empty && self.column_all(g).any(|i| self.failed(i) || self.device_of[i].is_none()) {
                return false;
            }
            for column in 0..group.columns {
                if !self.column(g, column).any(|i| self.roles[i] == Role::Good && ok(i)) {
                    return false;
                }
            }
        }
        true
    }
```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where a block lives | Fixed groups, logical numbers mapped by arithmetic | Device and offset in every pointer (ZFS): a new pointer layout in every block; a chunk tree (Btrfs): a second copy-on-write tree to keep crash-safe |
| The label | In the slot block, after the superblock | A label block of its own: a change of members would need its own crash-safe update |
| Healing | The volume mends, under its guard | The pool mending on a mismatch: a pointer may be older than the last commit, and its block given to other data since |
| Records on a pool | None: two flushes a commit | Version 22's one-flush record: checked through a mirror it holds when one side holds a block |
| Split brain | Epochs in a lineage, judged at mount | Generations alone: two worlds that each made one commit have the same number |
| A failed commit | The mount ends | Retrying in the same mount: the cache forgot the blocks that failed, so a retry would commit a tree missing them |

### See it work

`cargo test` in `taajfs/` (the `pool::tests` module) cuts the power at every request of seven commits on a mirror of two and of three, a stripe of two and of three and a 2x2 stripe of mirrors, each member keeping its own part of what it held (nothing, everything, alternate members, whole blocks or single sectors at random), then mounts, checks and commits again, and mounts each side alone; does the same with the volume straight on the pool (no cache: the slot torn on every member at once), on a one-device pool and on degraded mirrors; fails a member at every request of the same commits; rots blocks on one side and reads them whole; mounts degraded, brings a member back (also after its first commit back landed on it alone and the pool went on without it), refuses two kinds of split brain; checks a pool with rot on one side and repairs nothing; and tears a slot block in all 256 ways. Phase 2b's tests cut the power at every request of a replace and its resilver with commits between its steps, of an attach followed by ordinary commits, of an offline, an online and a detach, of both commits of `pool add`, and of a conversion (also of a volume with records), and after each check that no member is ONLINE without the whole tree; they scrub bit rot on each side, lose a block on every side, fail reads on the only source, restart a walk when a member is made RESILVERING during it, settle a split brain with `import_only`, take a member older than the lineage back only with `--discard`, and trim and fall back on a pool whose last commit changed its members. `tfstool mkpool m.pool --mirror a.img b.img`, then `tfstool put m.pool f FILE`, `tfstool damage m.pool --member a.img f`, `tfstool pool scrub m.pool`, `tfstool pool replace m.pool b.img c.img`, `tfstool fsck pool:c.img,a.img` and `tfstool pool status m.pool`. `make pool64-test` boots a mirror of two disks at `/mnt/pool`, takes one away (not mounted, then mounted degraded when `/etc/mnt/pools` asks), replaces it with a blank disk and waits for the rebuild, rots blocks of a file on one disk between boots and sees each mended as it is read, refuses a disk holding a partition table, mounts a stripe of two mirrors on four GPT partitions, and refuses `pool status` to a user who is not an administrator.

### Read more

- `docs/design/taajfs-pools.md`, Part 2: pools; Part 4: the tools; Part 5: the pool tests
- 10.4 (the commit), 10.34 (copies) and 10.40 (records): what a pool keeps of them, and why it keeps neither copies nor records

---

## Summary

- A disk is numbered sectors; TaajFS uses 4 KiB blocks through the `BlockDevice` trait, so the same code runs on a real disk, an image file and a disk in memory.
- Bulk data moves to and from the disk driver in memory objects lent with each request, up to 128 KiB per request and up to four requests in flight; the driver keeps nothing between requests.
- The block cache answers repeated reads from memory and holds writes until the volume flushes, then writes them in sorted runs. The two flushes around every superblock write keep the order that crash safety needs. From version 22 a commit's record (the blocks it wrote, each with its CRC32) lets the superblock go with its tree, in one flush; a mount passes over a slot whose record does not hold.
- The file system is a program, `fs`, not part of the kernel. Each request carries its own reply channel. `fs` never formats a disk, and init restarts it; open files and watches survive the restart.
- TaajFS is copy-on-write: a committed block is never written; a change writes new blocks, then one superblock into the slot that is not live, with a higher generation. A torn superblock fails its checksum and the other slot wins.
- Crash safety is tested by cutting the power at every write of every operation, on a plain disk and on one whose cache reorders writes.
- Twenty format versions, each raised in both superblock slots before the first new thing is written, so old readers refuse rather than corrupt: directories, big files, stamps, long names, times, free map and hashed directories, checksums and metadata and symbolic links, hard links, attributes, indexes, index trees, names trees, indexes of a file's own fields, snapshots, copies of metadata, longer names and bigger volumes, quotas and compression, small files in their inodes, and a volume id.
- Freed blocks are told to the device (TRIM) one commit later, once no slot's tree needs them.
- Past about 10.6 TiB the free map is a JAMA tree whose empty regions are holes, so volumes up to 8 EiB take memory and map blocks only for what they hold.
- A pool puts one volume on several disks - mirrors, stripes, stripes of mirrors - each member's label in its slot blocks; a commit lands only if every column keeps a good side, a mount finds the newest commit that landed and refuses a split brain, and a read that meets a bad side heals it through the volume.
- Attributes can be indexed, and a query on a directory is answered from the indexes, never by walking the tree. An index is a B+tree, so a change writes a few of its blocks; the names map is one too, kept a directory at a time, so renaming a directory changes two records. A file's own name, size and time can be indexed too.
- A live query stays open and is told, after each commit, which files started or stopped matching.
- Directories form a tree; a change copies the path from the leaf to the root and is still one commit.
- The current directory lives in the client; the file service only ever sees whole paths, and refuses `.` and `..`.
- A move is one commit and copies no data; a copy is a client loop and is not atomic.
- Read-only access is a different channel, checked once before any operation.
- Big writes go in memory objects (1 MiB per commit); waiting requests are committed together in groups of up to 32.
- `OPEN` gives a channel per file or directory; the service keeps nodes whose paths follow renames, and removed open files wait in `.taaj-removed`.
- Each program has its own namespace in its client library: `/tmp`, `/dev`, `/proc` and `/mnt` are separate services mounted there, and a sandboxed program can be given one directory and nothing else.
- GPT and MBR partitions are found by one function shared with the host tool; FAT volumes are served at `/mnt` by a service using the `fat` crate.
- Watches report changes only after they are on the disk; `MAP` shares sealed copies of files between programs.
- `fscheck`, `fsck` in `tfstool`, the C reference tool, and the benchmark check correctness, consistency and speed.

## Glossary

- **Atomic**: all or nothing; no visible state in between.
- **Attribute**: a small named, typed value kept with a file outside its bytes (version 10).
- **B+tree**: a tree of blocks with records in its leaves and separators above them, which a change writes only a few blocks of; TaajFS's indexes since version 12.
- **Block**: the unit a file system reads and writes; 4096 bytes in TaajFS.
- **Block cache**: blocks kept in memory in front of a slower device.
- **Block device**: storage seen as numbered blocks, read and written whole (`BlockDevice`).
- **Bucket**: one chain of directory blocks in a hashed directory, chosen by a name's hash.
- **Capability**: an unforgeable handle that names something and carries the right to use it.
- **Change stamp**: the generation of the commit that last changed a file; only grows (version 4).
- **Checksum / CRC32**: a short number computed from bytes, used to detect that they changed.
- **Cluster**: FAT's allocation unit; a file is a chain of clusters.
- **Commit**: the moment a change becomes the official state; in TaajFS, one superblock write.
- **Copy-on-write**: never writing over data in use; writing a new copy and switching to it.
- **Current directory**: where relative names start; kept by the client in TheTaaJ.
- **Directory entry**: a name with a block number, size and kind, in a slot of a directory block.
- **Dirty block**: a block written in the cache and not yet on the device.
- **EXDEV**: the error for a rename between two different file systems (two mounts).
- **FAT**: File Allocation Table; the file system of USB sticks and EFI partitions.
- **Flush**: a request that makes a disk put everything it has answered onto the medium.
- **Free map**: one bit per block, in use or free; on disk since version 7.
- **Generation**: a counter in the superblock, raised by one at every commit.
- **GPT**: GUID Partition Table; partition entries with GUID types and CRC32s, plus a backup copy.
- **Group commit**: one commit for the changes of several waiting requests.
- **Hard link**: a second name for the same file; in TaajFS through the inode table (version 9).
- **Hash / hashed directory**: a number computed from a name; a directory whose names are found by it in one bucket.
- **Hold (service)**: where a service leaves copies of its clients' channels with init, to take back after a restart.
- **Hole**: a part of a sparse file that reads as zeros and uses no block.
- **Inode**: a block describing one file: size, metadata, and where its data is.
- **JAMA**: version 26's free map past about 10.6 TiB: a radix tree of bitmap leaves, empty regions holes (10.42).
- **Index (attribute)**: a list of the files with one attribute, in order of its value, that a query reads instead of the tree (version 11).
- **Inode table**: TaajFS's hidden root directory of files that have more than one name, or an indexed attribute.
- **Live query**: a query that stays open and is told when files start or stop matching it.
- **LRU**: least recently used; the eviction rule of the block cache.
- **MAP**: the request that gives a sealed, shared memory object holding part of a file.
- **MBR**: master boot record; the old partition table in sector 0.
- **Memory object**: a kernel object holding pages that can be mapped and lent by handle.
- **Mount / mount point**: attaching a directory at a path in a namespace / that path.
- **Namespace**: a program's own map from paths to directories, kept in its client library.
- **Node**: the file service's record of one open file or directory, one per channel.
- **Path copying**: giving every directory from a changed leaf up to the root a new copy.
- **Pointer (version 8)**: a block number plus the CRC32 of that block, 12 bytes.
- **Pool**: one volume on several disks, its members described by the labels in their slot blocks (10.43); a **mirror** keeps every block on each of its sides, a **stripe** spreads blocks over its columns.
- **Raise (a version)**: committing the unchanged tree twice as the new version, once per slot.
- **Sector**: the disk's own unit, 512 bytes.
- **Sealed memory object**: one that no handle can ever write.
- **Slot**: a fixed-size place for one directory entry in a directory block.
- **Store**: the trait behind every file service (`RamStore`, `DiskStore`, `DevStore`, `ProcStore`, `FatStore`).
- **Superblock**: the block that describes the volume and points at its root; TaajFS keeps two.
- **Symbolic link**: a small file holding a path; followed by the client in TheTaaJ.
- **Watch**: a channel on which the file service reports changes to a file or directory.
- **Window**: a memory object shared with the disk driver for one request at a time.
- **Write-back / write-through**: a cache that holds writes for later / one that sends each write at once.
