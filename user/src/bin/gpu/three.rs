//! gpu's 3D contexts for programs (K229, k229-virgl-1, step 1): the
//! `gpu3d` protocol (idl/gpu3d.idl), served beside the display's
//! flushes when the device offers VIRGL (QEMU's `virtio-gpu-gl-pci`).
//!
//! A program given "gpu3d" opens a connection (Open, with a channel).
//! It gets a context of its own on the host (CTX_CREATE, one number
//! each) and an arena: DMA memory (the kernel's DMA_PIECES, the GPU's
//! screens' budget) mapped into it, that its resources' guest memory is
//! cut from. Then it makes resources (Create), copies boxes of them to
//! and from the host (Transfer) and sends virgl command streams
//! (Submit), each answered once the host has taken it.
//!
//! What keeps one program from another's (the security of it):
//! - **Numbers are the driver's.** A program never chooses a resource
//!   number or a context number: the driver gives them, and keeps which
//!   resources are whose (`Pieces`). Destroy and Transfer of a number not
//!   the program's are refused.
//! - **Memory is the driver's to give.** A resource's backing is a piece
//!   of the program's own arena, cut by the driver; the program never
//!   names a physical address. So the device reads and writes, for a
//!   program's resources, only memory that program already maps.
//! - **Contexts confine streams on the host.** Each resource is attached
//!   (CTX_ATTACH_RESOURCE) to its program's context alone, and
//!   virglrenderer looks a stream's resources up in the context's table.
//! - **And the driver checks every stream anyway** (`virgl::check`), on
//!   its own copy - copied out of the arena first, so the program cannot
//!   change a word between the check and the host's read: only commands
//!   it knows, no resource that is not the program's, nothing that makes
//!   resources inside a stream, at most SUBMIT_MAX bytes. Transfers stay
//!   the driver's own control commands, because QEMU looks their
//!   resource up globally, not in the context.
//! - **Closing ends it.** A connection that closes - the program ended,
//!   however - has its resources detached and freed and its context
//!   destroyed before its arena is let go.
//! What it does not do: limit how much GPU time or host memory a
//!   program's commands take (a host GL driver has no such limit either),
//!   or check what the commands mean - shaders are TGSI text the host
//!   compiles. That is the host's surface, as for any guest.

use abi::rights::{READ, TRANSFER, WRITE};
use alloc::boxed::Box;
use alloc::vec::Vec;
use protocols::gpu3d::{Capset, Create, Created, Destroy, Done, Open, Opened, Submit, Transfer};
use taaj::{println, Handle};
use virtio::virgl::{self, Box3d, Pieces, Refusal, Resource3d, Transfer3d};

/// An arena's pages when Open asks for 0, and the most it may ask for:
/// 8 and 16 MiB, out of the device's 32 MiB of DMA_PIECES (the screens
/// take theirs first).
pub const ARENA_PAGES_DEFAULT: u32 = 2048;
pub const ARENA_PAGES_MAX: u32 = 4096;
/// A program's resources at once.
const PIECES: usize = 1024;
/// Programs at once.
const CLIENTS_MAX: usize = 8;
/// How many refusals a program's log lines say, before only counting.
const REFUSALS_SAID: u32 = 8;

/// The statuses (idl/gpu3d.idl).
pub const OK: u8 = 0;
pub const REFUSED: u8 = 1;
pub const NO_ROOM: u8 = 2;
pub const DEVICE: u8 = 3;
pub const BAD_REQUEST: u8 = 4;
pub const NO_3D: u8 = 5;

/// The 3D area, the driver's own DMA memory: a stream's SUBMIT_3D header
/// and the stream (copied out of the arena), then a page for one
/// command, then a page for its answer (a capset is the longest).
const STREAM_AREA: usize = (virgl::SUBMIT_HEADER + virgl::SUBMIT_MAX).next_multiple_of(4096);
const COMMAND_AT: usize = STREAM_AREA;
const ANSWER_AT: usize = COMMAND_AT + 4096;
pub const AREA: usize = ANSWER_AT + virgl::CAPSET_MAX + 4096;
// The longest command in the command page: an ATTACH_BACKING of a
// piece over every run of an arena, and one more.
const _: () = assert!(virtio::gpu::HEADER + 8 + (abi::device::PIECES_MAX + 1) * 16 <= 4096);

/// One program's connection.
struct Client {
    channel: Handle,
    context: u32,
    /// Its arena: the memory object, mapped here, and its physical runs.
    arena: Handle,
    mapped: *mut u8,
    runs: [(u64, u64); abi::device::PIECES_MAX],
    count: usize,
    pieces: Box<Pieces<PIECES>>,
    refused: u32,
}

/// Every program's 3D, and what serving them needs.
pub struct Three {
    /// The receiving end of "gpu3d".
    pub server: Handle,
    device: Handle,
    /// Whether the device took VIRGL: without it every Open is NO_3D.
    virgl: bool,
    /// The 3D area, mapped, and where it is.
    area: *mut u8,
    area_physical: u64,
    /// The capability set the contexts speak: its id, version and bytes
    /// (asked at the first Open).
    capset: Option<(u32, u32, Vec<u8>)>,
    capsets: u32,
    clients: Vec<Client>,
    next_context: u32,
    next_resource: u32,
}

/// How the driver sends one 3D command: `length` bytes at `command`
/// (physical), its answer of `answer_size` bytes to `answer` - false if
/// the device did not answer. On the control queue, waited for, as
/// every control command (gpu.rs).
pub trait Device {
    fn exchange(&mut self, command: u64, length: usize, answer: u64, answer_size: usize) -> bool;
}

impl Three {
    /// The 3D side, with `server` ("gpu3d"'s receiving end). `virgl`: the
    /// device took the feature; then its 3D area is asked for (`device`'s
    /// DMA), and without it every Open is answered NO_3D.
    pub fn new(server: Handle, device: Handle, virgl: bool, capsets: u32) -> Three {
        let mut three = Three { server, device, virgl: false, area: core::ptr::null_mut(), area_physical: 0, capset: None, capsets, clients: Vec::new(), next_context: 1, next_resource: 0x1000 };
        if virgl {
            let pages = (AREA as u64).div_ceil(taaj::page_size());
            match taaj::device::dma(device, pages).and_then(|(memory, physical)| taaj::memory_map(memory, true).map(|at| (at, physical))) {
                Ok((at, physical)) => {
                    (three.area, three.area_physical, three.virgl) = (at, physical, true);
                    println!("[gpu] 3D: VIRGL taken, {capsets} capability sets; programs' contexts served on gpu3d");
                }
                Err(error) => println!("[gpu] 3D: VIRGL offered, but no DMA memory for its commands ({error:?}): no 3D"),
            }
        }
        three
    }

    /// The handles to wait on: "gpu3d", then each connection.
    pub fn handles(&self, out: &mut Vec<Handle>) {
        out.push(self.server);
        out.extend(self.clients.iter().map(|c| c.channel));
    }

    /// `n` of `handles` is ready: an Open, or a connection's request.
    pub fn serve(&mut self, device: &mut impl Device, n: usize, message: &mut [u8]) {
        if n == 0 {
            self.serve_open(device, message);
        } else if n - 1 < self.clients.len() {
            self.serve_client(device, n - 1, message);
        }
    }

    fn area(&mut self, at: usize, length: usize) -> &mut [u8] {
        debug_assert!(at + length <= AREA);
        // SAFETY: inside the 3D area (asserted), mapped while this runs;
        // the device reads it only during an exchange, which waits.
        unsafe { core::slice::from_raw_parts_mut(self.area.add(at), length) }
    }

    /// A command written by `write` into the command page, sent, and its
    /// answer's type.
    fn command(&mut self, device: &mut impl Device, answer_size: usize, write: impl FnOnce(&mut [u8]) -> Option<usize>) -> Option<u32> {
        let length = write(self.area(COMMAND_AT, 4096))?;
        self.send(device, COMMAND_AT, length, answer_size)
    }

    /// `length` bytes at `at` of the 3D area sent; the answer's type.
    fn send(&mut self, device: &mut impl Device, at: usize, length: usize, answer_size: usize) -> Option<u32> {
        // No answer is read from a command before: its header cleared.
        self.area(ANSWER_AT, virtio::gpu::HEADER).fill(0);
        if !device.exchange(self.area_physical + at as u64, length, self.area_physical + ANSWER_AT as u64, answer_size) {
            return None;
        }
        virtio::gpu::answer(self.area(ANSWER_AT, virtio::gpu::HEADER))
    }

    fn ok(&mut self, device: &mut impl Device, write: impl FnOnce(&mut [u8]) -> Option<usize>) -> bool {
        self.command(device, virtio::gpu::HEADER, write) == Some(virtio::gpu::OK_NODATA)
    }

    /// The capability set, asked once: VIRGL2 if the device has it, else
    /// VIRGL, each at its highest version.
    fn capset(&mut self, device: &mut impl Device) -> bool {
        if self.capset.is_some() {
            return true;
        }
        let mut best: Option<(u32, u32, u32)> = None;
        for index in 0..self.capsets.min(8) {
            if self.command(device, virgl::CAPSET_INFO_ANSWER, |out| virgl::get_capset_info(out, index)).is_none() {
                continue;
            }
            if let Some((id, version, size)) = virgl::capset_info(self.area(ANSWER_AT, virgl::CAPSET_INFO_ANSWER)) {
                if (id == virgl::CAPSET_VIRGL || id == virgl::CAPSET_VIRGL2) && best.is_none_or(|(b, _, _)| id > b) && size as usize <= virgl::CAPSET_MAX {
                    best = Some((id, version, size));
                }
            }
        }
        let Some((id, version, size)) = best else {
            println!("[gpu] 3D: the device has no virgl capability set");
            return false;
        };
        let answer = virtio::gpu::HEADER + size as usize;
        if self.command(device, answer, |out| virgl::get_capset(out, id, version)) != Some(virgl::OK_CAPSET) {
            println!("[gpu] 3D: the device would not give capability set {id}");
            return false;
        }
        let bytes = self.area(ANSWER_AT + virtio::gpu::HEADER, size as usize).to_vec();
        println!("[gpu] 3D: capability set {} (VIRGL{}), version {version}, {size} bytes", id, if id == virgl::CAPSET_VIRGL2 { "2" } else { "" });
        self.capset = Some((id, version, bytes));
        true
    }

    fn serve_open(&mut self, device: &mut impl Device, message: &mut [u8]) {
        let mut handles = [0u64; 1];
        let (n, got) = match taaj::receive(self.server, message, &mut handles) {
            Ok(received) => received,
            Err(_) => return,
        };
        let (Some(open), 1) = (Open::decode(&message[..n]), got) else {
            // Not an Open with its channel: dropped, handles closed.
            for &handle in &handles[..got] {
                let _ = taaj::close(handle);
            }
            return;
        };
        let channel = handles[0];
        let refuse = |status: u8| {
            let mut out = [0u8; 32];
            if let Some(length) = (Opened { status, context: 0, bytes: 0, capset: 0, capset_version: 0 }).encode(&mut out) {
                let _ = taaj::send(channel, &out[..length], &[]);
            }
            let _ = taaj::close(channel);
        };
        if !self.virgl {
            return refuse(NO_3D);
        }
        let pages = if open.pages == 0 { ARENA_PAGES_DEFAULT } else { open.pages };
        if pages > ARENA_PAGES_MAX {
            return refuse(BAD_REQUEST);
        }
        if self.clients.len() >= CLIENTS_MAX {
            println!("[gpu] 3D: a program's context refused: {CLIENTS_MAX} are open");
            return refuse(NO_ROOM);
        }
        if !self.capset(device) {
            return refuse(NO_3D);
        }
        let mut runs = [(0u64, 0u64); abi::device::PIECES_MAX];
        let (arena, count) = match taaj::device::dma_pieces(self.device, u64::from(pages), &mut runs) {
            Ok(made) => made,
            Err(error) => {
                println!("[gpu] 3D: no arena of {pages} pages for a program ({error:?})");
                return refuse(NO_ROOM);
            }
        };
        let mapped = match taaj::memory_map(arena, true) {
            Ok(at) => at,
            Err(_) => {
                let _ = taaj::close(arena);
                return refuse(NO_ROOM);
            }
        };
        let context = self.next_context;
        self.next_context += 1;
        let mut name = *b"gpu3d context 00000000";
        let mut digits = context;
        for at in (14..22).rev() {
            name[at] = b"0123456789abcdef"[(digits & 15) as usize];
            digits >>= 4;
        }
        let bytes = u64::from(pages) * taaj::page_size();
        let given = taaj::duplicate(arena, READ | WRITE | TRANSFER);
        if !self.ok(device, |out| virgl::ctx_create(out, context, &name)) || given.is_err() {
            println!("[gpu] 3D: the device would not make context {context}");
            let _ = taaj::memory_unmap(mapped);
            let _ = taaj::close(arena);
            if let Ok(given) = given {
                let _ = taaj::close(given);
            }
            return refuse(DEVICE);
        }
        let (capset, capset_version) = self.capset.as_ref().map_or((0, 0), |c| (c.0, c.1));
        let mut out = [0u8; 32];
        let length = (Opened { status: OK, context, bytes, capset, capset_version }).encode(&mut out).unwrap_or(0);
        let given = given.unwrap_or(0);
        if taaj::send(channel, &out[..length], &[given]).is_err() {
            let _ = taaj::close(given);
        }
        println!("[gpu] 3D: context {context} made for a program, its arena {} KiB in {count} runs", bytes / 1024);
        self.clients.push(Client { channel, context, arena, mapped, runs, count, pieces: Box::new(Pieces::new(bytes)), refused: 0 });
    }

    fn serve_client(&mut self, device: &mut impl Device, n: usize, message: &mut [u8]) {
        let channel = self.clients[n].channel;
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        let length = match taaj::receive(channel, message, &mut handles) {
            Ok((length, got)) => {
                // No request brings a handle: any that came are closed.
                for &handle in &handles[..got] {
                    let _ = taaj::close(handle);
                }
                length
            }
            Err(_) => return self.close(device, n),
        };
        let request = &message[..length];
        let mut out = [0u8; 8 + virgl::CAPSET_MAX];
        let reply: usize = match request.first().copied() {
            Some(protocols::gpu3d::OP_CAPS) => {
                let data = self.capset.as_ref().map_or(&[][..], |c| &c.2[..]);
                (Capset { status: OK, data }).encode(&mut out).unwrap_or(0)
            }
            Some(protocols::gpu3d::OP_CREATE) => {
                let (status, resource, offset) = match Create::decode(request) {
                    Some(create) => self.create(device, n, &create),
                    None => (BAD_REQUEST, 0, 0),
                };
                (Created { status, resource, offset }).encode(&mut out).unwrap_or(0)
            }
            Some(protocols::gpu3d::OP_DESTROY) => {
                let status = match Destroy::decode(request) {
                    Some(destroy) => self.destroy(device, n, destroy.resource),
                    None => BAD_REQUEST,
                };
                (Done { status }).encode(&mut out).unwrap_or(0)
            }
            Some(protocols::gpu3d::OP_SUBMIT) => {
                let status = match Submit::decode(request) {
                    Some(submit) => self.submit(device, n, submit.offset, submit.length),
                    None => BAD_REQUEST,
                };
                (Done { status }).encode(&mut out).unwrap_or(0)
            }
            Some(protocols::gpu3d::OP_TRANSFER) => {
                let status = match Transfer::decode(request) {
                    Some(transfer) => self.transfer(device, n, &transfer),
                    None => BAD_REQUEST,
                };
                (Done { status }).encode(&mut out).unwrap_or(0)
            }
            _ => (Done { status: BAD_REQUEST }).encode(&mut out).unwrap_or(0),
        };
        if taaj::send(channel, &out[..reply], &[]).is_err() {
            self.close(device, n);
        }
    }

    /// Create: a number, a piece of the arena, the host's resource with
    /// that piece as its memory, attached to the program's context.
    fn create(&mut self, device: &mut impl Device, n: usize, c: &Create) -> (u8, u32, u64) {
        let id = self.next_resource;
        let Some(offset) = self.clients[n].pieces.take(id, u64::from(c.size)) else { return (NO_ROOM, 0, 0) };
        self.next_resource += 1;
        let r = Resource3d { target: c.target, format: c.format, bind: c.bind, width: c.width, height: c.height, depth: c.depth, array_size: c.array_size, last_level: c.last_level, nr_samples: c.nr_samples, flags: c.flags };
        let context = self.clients[n].context;
        if !self.ok(device, |out| virgl::create_3d(out, id, &r)) {
            self.clients[n].pieces.give_back(id);
            return (DEVICE, 0, 0);
        }
        let mut entries = [(0u64, 0u64); abi::device::PIECES_MAX + 1];
        let client = &self.clients[n];
        let backed = c.size == 0
            || virgl::runs_of(&client.runs[..client.count], offset, u64::from(c.size), &mut entries).is_some_and(|count| {
                let entries = &entries[..count];
                self.ok(device, |out| virtio::gpu::attach_backing_pieces(out, id, entries, u64::from(c.size)))
            });
        if !backed || !self.ok(device, |out| virgl::ctx_resource(out, true, context, id)) {
            let _ = self.ok(device, |out| virtio::gpu::unref(out, id));
            self.clients[n].pieces.give_back(id);
            return (DEVICE, 0, 0);
        }
        (OK, id, offset)
    }

    fn destroy(&mut self, device: &mut impl Device, n: usize, resource: u32) -> u8 {
        if !self.clients[n].pieces.owns(resource) {
            return self.refused(n, "Destroy", Refusal::Resource { at: 0, word: 0, resource });
        }
        let context = self.clients[n].context;
        let detached = self.ok(device, |out| virgl::ctx_resource(out, false, context, resource));
        // UNREF detaches the memory too: the piece is free once answered.
        let gone = self.ok(device, |out| virtio::gpu::unref(out, resource));
        self.clients[n].pieces.give_back(resource);
        if detached && gone {
            OK
        } else {
            DEVICE
        }
    }

    /// A stream copied out of the arena into the driver's own memory,
    /// checked there, and sent from there.
    fn submit(&mut self, device: &mut impl Device, n: usize, offset: u64, length: u32) -> u8 {
        let length = length as usize;
        let client = &self.clients[n];
        let end = offset.checked_add(length as u64);
        if length == 0 || !length.is_multiple_of(4) || length > virgl::SUBMIT_MAX || end.is_none_or(|end| end > client.pieces.bytes()) {
            return self.refused(n, "Submit", Refusal::Size);
        }
        let from = client.mapped;
        let stream = self.area(virgl::SUBMIT_HEADER, length);
        // SAFETY: `offset..offset + length` is inside the arena (checked
        // above against its size), which is mapped at `from`. The program
        // may write it while this copies: what is checked is the copy.
        stream.copy_from_slice(unsafe { core::slice::from_raw_parts(from.add(offset as usize), length) });
        // SAFETY: the copy, 4-aligned (SUBMIT_HEADER is 32 bytes into a
        // page-aligned area) and `length` bytes, a multiple of 4.
        let words = unsafe { core::slice::from_raw_parts(self.area.add(virgl::SUBMIT_HEADER).cast::<u32>(), length / 4) };
        let pieces = &self.clients[n].pieces;
        if let Err(why) = virgl::check(words, |r| pieces.owns(r)) {
            return self.refused(n, "Submit", why);
        }
        let context = self.clients[n].context;
        if virgl::submit_3d(self.area(0, virgl::SUBMIT_HEADER), context, length as u32, None).is_none() {
            return BAD_REQUEST;
        }
        match self.send(device, 0, virgl::SUBMIT_HEADER + length, virtio::gpu::HEADER) {
            Some(virtio::gpu::OK_NODATA) => OK,
            _ => DEVICE,
        }
    }

    fn transfer(&mut self, device: &mut impl Device, n: usize, t: &Transfer) -> u8 {
        let to_host = match t.direction {
            1 => true,
            2 => false,
            _ => return BAD_REQUEST,
        };
        let Some((_, size)) = self.clients[n].pieces.piece(t.resource) else {
            return self.refused(n, "Transfer", Refusal::Resource { at: 0, word: 0, resource: t.resource });
        };
        // The transfer's first byte inside the resource's piece; its end
        // is the host's to check, against the memory attached - which is
        // that piece and no more (a format's bytes a pixel, or a
        // compressed one's blocks, are not the driver's to know).
        let one_byte = virgl::transfer_end(&Transfer3d { area: Box3d { x: 0, y: 0, z: 0, width: 1, height: 1, depth: 1 }, offset: t.offset, level: 0, stride: 0, layer_stride: 0 }, 1);
        if one_byte.is_none_or(|end| end > size) {
            return BAD_REQUEST;
        }
        let transfer = Transfer3d {
            area: Box3d { x: t.x, y: t.y, z: t.z, width: t.width, height: t.height, depth: t.depth },
            offset: t.offset,
            level: t.level,
            stride: t.stride,
            layer_stride: t.layer_stride,
        };
        let context = self.clients[n].context;
        if self.ok(device, |out| virgl::transfer_3d(out, to_host, context, t.resource, &transfer, None)) {
            OK
        } else {
            DEVICE
        }
    }

    /// A refusal: said in the log (the first REFUSALS_SAID a program has),
    /// and answered REFUSED.
    fn refused(&mut self, n: usize, what: &str, why: Refusal) -> u8 {
        let client = &mut self.clients[n];
        client.refused += 1;
        if client.refused <= REFUSALS_SAID {
            println!("[gpu] 3D: context {}'s {what} refused: {why:?}", client.context);
        }
        REFUSED
    }

    /// The connection closed: every resource it made detached and gone,
    /// its context destroyed, then its arena let go.
    fn close(&mut self, device: &mut impl Device, n: usize) {
        let client = self.clients.swap_remove(n);
        let resources: Vec<u32> = client.pieces.resources().collect();
        let mut failed = 0;
        for &resource in &resources {
            failed += usize::from(!self.ok(device, |out| virgl::ctx_resource(out, false, client.context, resource)));
            failed += usize::from(!self.ok(device, |out| virtio::gpu::unref(out, resource)));
        }
        failed += usize::from(!self.ok(device, |out| virgl::ctx_destroy(out, client.context)));
        let _ = taaj::memory_unmap(client.mapped);
        let _ = taaj::close(client.arena);
        let _ = taaj::close(client.channel);
        println!("[gpu] 3D: context {} closed, {} resources freed{}", client.context, resources.len(), if failed > 0 { " (the device refused some commands)" } else { "" });
    }
}
