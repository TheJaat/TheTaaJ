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
//! - **Sharing is explicit** (k229-compose-1): a program's resource
//!   reaches one other context only - the driver's own compositor's,
//!   which draws windows into the screen - and only once the program
//!   has asked (Share), the display has passed on the share's proof
//!   with a window (gpu.idl's Bind), and the driver has recognised the
//!   proof (`proven`). The compositor's context only reads it (BLIT
//!   from it); no program's stream ever names it or the screen.
//!   Destroying the resource, or closing the connection, takes it out
//!   of the compositor's context first.
//! - **A window's memory is only read** (k229-blend-2, K229's part 4):
//!   the display may hand the driver a READ-only handle of a window's
//!   memory (gpu.idl's Adopt); the driver keeps a texture of its own
//!   (made by it, attached to the compositor's context alone) with the
//!   window's pixels, backed through the IOMMU by that memory, mapped
//!   for the device to read only, or - with no IOMMU - by DMA memory of
//!   the driver's into which it copies what the program drew (Upload).
//!   No program's context can name the texture.
//! What it does not do: limit how much GPU time or host memory a
//!   program's commands take (a host GL driver has no such limit either),
//!   or check what the commands mean - shaders are TGSI text the host
//!   compiles. That is the host's surface, as for any guest.

use abi::rights::{READ, TRANSFER, WRITE};
use alloc::boxed::Box;
use alloc::vec::Vec;
use protocols::gpu3d::{Capset, Create, Created, Destroy, Done, Open, Opened, Share, Shared, Submit, Transfer};
use taaj::{println, Handle};
use virtio::compose::{self, Extra, Shares};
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
    /// What each resource was made as (k229-compose-1): its number and
    /// description, for Share's checks and the compositor's blits.
    made: Vec<(u32, Resource3d)>,
}

/// gallium's texture targets a share may be: a 2D texture, or a
/// rectangle one (OSMesa's colour buffer is PIPE_TEXTURE_RECT).
const TEXTURE_2D: u32 = 2;
const TEXTURE_RECT: u32 = 5;
/// virgl's VIRGL_BIND_RENDER_TARGET: a texture drawn into.
const BIND_RENDER_TARGET: u32 = 1 << 1;

/// What the display is to be told on the Hello's channel
/// (k229-compose-1, idl/gpu.idl): Bound and Unbound answers, in order.
#[derive(Clone, Copy, Debug)]
pub enum Tell {
    Bound { window: u32, status: u32, width: u32, height: u32 },
    Unbound { window: u32, why: u32, share: u32 },
}

// A batch's blits fit in the stream's area.
const _: () = assert!(compose::BLITS_MAX * compose::BLIT_WORDS * 4 <= virgl::SUBMIT_MAX);

/// Bound's statuses past compose::Refused's (idl/gpu.idl).
const BOUND_NO_CONTEXT: u32 = 4;
pub const BOUND_NO_3D: u32 = 5;
/// Adopt's (k229-blend-2): the sizes do not fit the memory given, or
/// there is no room (TEXTURES_MAX, or DMA memory for the copy).
pub const BOUND_DOES_NOT_FIT: u32 = 6;
const BOUND_NO_ROOM: u32 = 7;
/// An Adopt of memory that is not plain (a pager's, K88, or a device's):
/// a copy would wait on the pager, and with it the screen.
const BOUND_NOT_PLAIN: u32 = 8;
/// An Adopt's answer (k229-blend-2) has this bit in its status, and the
/// size adopted: the display tells it from a Bind's, and a late answer
/// to an older Adopt (a resized window's) from the newest one's.
pub const BOUND_ADOPT: u32 = 0x100;

/// A window's memory kept as the compositor's texture (k229-blend-2):
/// the window, the driver's resource, its size and the memory's row
/// stride, the READ handle the display gave; and its backing - the
/// memory itself mapped for the device through the IOMMU (`mapping`),
/// or the driver's DMA memory (`copy`: the handle and where it is
/// mapped here, with the window's memory mapped read-only at `source`).
/// Where a Blit reads (`Three::source`): a program's share or a
/// window's memory (k229-blend-2).
struct Source {
    resource: u32,
    size: (u32, u32),
    format: u32,
    /// A TEXTURE_RECT (texels counted in pixels, not 0 to 1).
    rect: bool,
    /// A window's memory, not a program's share: always drawn.
    memory: bool,
}

struct Texture {
    window: u32,
    resource: u32,
    width: u32,
    height: u32,
    stride: u32,
    memory: Handle,
    bytes: u64,
    mapping: Option<Handle>,
    copy: Option<(Handle, *mut u8, *const u8)>,
    /// What keeping it cost: uploads, bytes copied, their time.
    uploads: u64,
    copied: u64,
    nanoseconds: u64,
}
/// Unbound's whys.
const GONE_DESTROYED: u32 = 1;
const GONE_CLOSED: u32 = 2;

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
    /// The display's composition on the GPU (k229-compose-1): the
    /// shares, each share's proof's receiving end (the driver's to
    /// recognise it by) and its sending end (copies given out), the
    /// compositor's context once made, the screen's resource attached
    /// to it, and what the display is to be told.
    shares: Shares,
    proofs: Vec<(u32, Handle, Handle)>,
    compositor: Option<u32>,
    screen_attached: Option<u32>,
    pub tell: Vec<Tell>,
    /// What draws the shades over the blits (k229-blend-1,
    /// virtio::blend): the compositor's vertex buffer (a resource of the
    /// driver's own, attached to that context only), whether its
    /// pipeline's objects are made, the screen's resource its surface
    /// was made of, and whether shading is off for good (the buffer
    /// could not be made).
    vertices: Option<u32>,
    pipeline_made: bool,
    surface_of: Option<u32>,
    surface_made: bool,
    shading_off: bool,
    /// Windows' memory kept as textures (k229-blend-2), and whether the
    /// translucent windows' objects are made (`blend::textured_pipeline`).
    textures: Vec<Texture>,
    textured_made: bool,
    /// The textures' uploads since the last bench report: how many,
    /// bytes copied, their time.
    since_report: (u64, u64, u64),
    /// The display's Unbinds kept until the batch they came in is shown
    /// (blend-unbind-1, `unbind_later`).
    unbinds: compose::Unbinds,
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
        let mut three = Three { server, device, virgl: false, area: core::ptr::null_mut(), area_physical: 0, capset: None, capsets, clients: Vec::new(), next_context: 1, next_resource: 0x1000, shares: Shares::new(), proofs: Vec::new(), compositor: None, screen_attached: None, tell: Vec::new(), vertices: None, pipeline_made: false, surface_of: None, surface_made: false, shading_off: false, textures: Vec::new(), textured_made: false, since_report: (0, 0, 0), unbinds: compose::Unbinds::default() };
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
        self.clients.push(Client { channel, context, arena, mapped, runs, count, pieces: Box::new(Pieces::new(bytes)), refused: 0, made: Vec::new() });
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
            Some(protocols::gpu3d::OP_SHARE) => {
                let (status, share, proof) = match Share::decode(request) {
                    Some(asked) => self.share(n, asked.resource),
                    None => (BAD_REQUEST, 0, None),
                };
                let length = (Shared { status, share }).encode(&mut out).unwrap_or(0);
                let handles: &[Handle] = match proof.as_ref() {
                    Some(proof) => core::slice::from_ref(proof),
                    None => &[],
                };
                if taaj::send(channel, &out[..length], handles).is_err() {
                    if let Some(proof) = proof {
                        let _ = taaj::close(proof);
                    }
                    self.close(device, n);
                }
                return;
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
        self.clients[n].made.push((id, r));
        (OK, id, offset)
    }

    fn destroy(&mut self, device: &mut impl Device, n: usize, resource: u32) -> u8 {
        if !self.clients[n].pieces.owns(resource) {
            return self.refused(n, "Destroy", Refusal::Resource { at: 0, word: 0, resource });
        }
        let context = self.clients[n].context;
        // Its share first (k229-compose-1): out of the compositor's
        // context before the resource goes.
        if let Some(share) = self.shares.forget(context, resource) {
            self.share_gone(device, share, GONE_DESTROYED);
        }
        self.clients[n].made.retain(|(id, _)| *id != resource);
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
        // Its shares first (k229-compose-1), bound or not.
        let mut gone = Vec::new();
        self.shares.forget_context(client.context, |share| gone.push(share));
        for share in gone {
            self.share_gone(device, share, GONE_CLOSED);
        }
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

    /// Share (k229-compose-1): the program's render target offered to
    /// the display - its share's number, and a proof (a copy of the
    /// share's channel's sending end; the driver keeps the receiving
    /// end, by which it recognises the proof when the display passes it
    /// on).
    fn share(&mut self, n: usize, resource: u32) -> (u8, u32, Option<Handle>) {
        let context = self.clients[n].context;
        let Some(&(_, r)) = self.clients[n].made.iter().find(|(id, _)| *id == resource) else {
            return (self.refused(n, "Share", Refusal::Resource { at: 0, word: 0, resource }), 0, None);
        };
        // Only what the compositor can blit from: a 2D picture drawn into.
        let drawable = matches!(r.target, TEXTURE_2D | TEXTURE_RECT)
            && r.bind & BIND_RENDER_TARGET != 0
            && r.depth <= 1
            && r.array_size <= 1
            && r.nr_samples <= 1
            && (1..=compose::SIDE_MAX).contains(&r.width)
            && (1..=compose::SIDE_MAX).contains(&r.height);
        if !drawable {
            return (self.refused(n, "Share", Refusal::Resource { at: 0, word: 0, resource }), 0, None);
        }
        let Some(number) = self.shares.offer(context, resource, r.width, r.height, r.format) else {
            return (NO_ROOM, 0, None);
        };
        if !self.proofs.iter().any(|(share, _, _)| *share == number) {
            match taaj::channel_create() {
                Ok((ours, theirs)) => self.proofs.push((number, ours, theirs)),
                Err(_) => {
                    self.shares.forget(context, resource);
                    return (NO_ROOM, 0, None);
                }
            }
        }
        let Some(&(_, _, theirs)) = self.proofs.iter().find(|(share, _, _)| *share == number) else { return (NO_ROOM, 0, None) };
        // Only to send on: the holder cannot read what the driver checks.
        match taaj::duplicate(theirs, abi::rights::SEND | abi::rights::DUPLICATE | abi::rights::TRANSFER) {
            Ok(proof) => {
                println!("[gpu] 3D: context {context}'s resource {resource:#x} ({}x{}) shared as {number}", r.width, r.height);
                (OK, number, Some(proof))
            }
            Err(_) => (NO_ROOM, 0, None),
        }
    }

    /// Whether `handle` is share `number`'s proof: a fresh random word
    /// sent on it must arrive at the receiving end the driver kept. Only
    /// a copy of that channel's sending end delivers there; the program
    /// that holds one cannot know the word in advance. What the holder
    /// may have sent there itself is read away first.
    fn proven(&self, number: u32, handle: Handle) -> bool {
        let Some(&(_, ours, _)) = self.proofs.iter().find(|(share, _, _)| *share == number) else { return false };
        let mut buffer = [0u8; 64];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        let drain = |buffer: &mut [u8], handles: &mut [Handle]| -> Option<usize> {
            if !matches!(taaj::poll(&[ours]), Ok(Some(_))) {
                return None;
            }
            let (length, got) = taaj::receive(ours, buffer, handles).ok()?;
            for &stray in &handles[..got] {
                let _ = taaj::close(stray);
            }
            Some(length)
        };
        while drain(&mut buffer, &mut handles).is_some() {}
        let mut word = [0u8; 16];
        if taaj::random(&mut word).is_err() || taaj::send(handle, &word, &[]).is_err() {
            return false;
        }
        let mut found = false;
        while let Some(length) = drain(&mut buffer, &mut handles) {
            found |= buffer[..length] == word;
        }
        found
    }

    /// The display's Bind: share `number` shown as window `window`, if
    /// `proof` is the share's proof. The compositor's context made the
    /// first time, the screen's resource attached to it; the share's
    /// resource attached too. The window's old share, if another, let
    /// go first. Answered (Bound) either way.
    pub fn bind(&mut self, device: &mut impl Device, window: u32, number: u32, proof: Handle, screen: u32) {
        // An Unbind waiting for the batch, of this window or of the one
        // the share is bound to: done first, in the display's order.
        let holder = self.shares.iter().find(|s| s.number == number).and_then(|s| s.window);
        for w in core::iter::once(window).chain(holder) {
            if self.unbinds.take(w) {
                self.unbind(device, w);
            }
        }
        let proven = self.proven(number, proof);
        let _ = taaj::close(proof);
        if !self.virgl {
            self.tell.push(Tell::Bound { window, status: BOUND_NO_3D, width: 0, height: 0 });
            return;
        }
        if self.shares.of_window(window).is_some_and(|s| s.number != number) {
            self.unbind(device, window);
        }
        let share = match self.shares.bind(number, window, proven) {
            Ok(share) => share,
            Err(why) => {
                println!("[gpu] 3D: window {window}'s share {number} refused: {why:?}");
                self.tell.push(Tell::Bound { window, status: why as u32, width: 0, height: 0 });
                return;
            }
        };
        let attached = self.compositor(device, screen).is_some_and(|compositor| self.ok(device, |out| virgl::ctx_resource(out, true, compositor, share.resource)));
        if !attached {
            self.shares.unbind(window);
            println!("[gpu] 3D: window {window}'s share {number} could not be put in the compositor's context");
            self.tell.push(Tell::Bound { window, status: BOUND_NO_CONTEXT, width: 0, height: 0 });
            return;
        }
        println!("[gpu] 3D: window {window} composed on the GPU from share {number} (context {}'s resource {:#x}, {}x{})", share.context, share.resource, share.width, share.height);
        self.tell.push(Tell::Bound { window, status: 0, width: share.width, height: share.height });
    }

    /// The display's Unbind as it comes in a batch (blend-unbind-1): kept
    /// until the batch is shown (`unbinds_due`), so that the batch's
    /// blits from before it still find the window's share or texture.
    /// Done at once, as before, it dropped them under those blits, and
    /// the frame showed that piece missing. With no room to keep it:
    /// done now.
    pub fn unbind_later(&mut self, device: &mut impl Device, window: u32) {
        if !self.unbinds.defer(window) {
            self.unbind(device, window);
        }
    }

    /// Whether an Unbind is waiting for its batch to be shown.
    pub fn unbinds_waiting(&self) -> bool {
        !self.unbinds.is_empty()
    }

    /// The batch shown: the Unbinds kept for it done, in their order.
    pub fn unbinds_due(&mut self, device: &mut impl Device) {
        while let Some(window) = self.unbinds.next() {
            self.unbind(device, window);
        }
    }

    /// The display's Unbind: the window's share out of the compositor's
    /// context. Not answered: the display already shows its memory.
    pub fn unbind(&mut self, device: &mut impl Device, window: u32) {
        if let (Some(share), Some(compositor)) = (self.shares.unbind(window), self.compositor) {
            let _ = self.ok(device, |out| virgl::ctx_resource(out, false, compositor, share.resource));
        }
        // Its texture (k229-blend-2), if its memory was kept as one.
        if let Some(at) = self.textures.iter().position(|t| t.window == window) {
            let texture = self.textures.swap_remove(at);
            self.drop_texture(device, texture);
        }
    }

    /// Every window unbound: a display started again (its Hello) has
    /// other windows by those numbers.
    pub fn unbind_all(&mut self, device: &mut impl Device) {
        // Those waiting are among all.
        self.unbinds = compose::Unbinds::default();
        let mut was = Vec::new();
        self.shares.unbind_all(|share| was.push(share));
        if let Some(compositor) = self.compositor {
            for share in was {
                let _ = self.ok(device, |out| virgl::ctx_resource(out, false, compositor, share.resource));
            }
        }
        for texture in core::mem::take(&mut self.textures) {
            self.drop_texture(device, texture);
        }
    }

    /// The display's Adopt (k229-blend-2): window `a.window`'s memory
    /// (`memory`, READ) kept as a texture of the compositor's, `a.width`
    /// x `a.height`. Through the IOMMU if the device can read the memory
    /// itself (read only); else copied into DMA memory of the driver's.
    /// The whole picture uploaded once; answered (Bound) either way. A
    /// window's share or texture before is let go first.
    pub fn adopt(&mut self, device: &mut impl Device, a: virtio::texture::Adopt, memory: Handle, screen: u32) {
        let window = a.window;
        // This window's Unbind waiting for the batch: done first, in the
        // display's order (left waiting, it would let go the texture
        // made here).
        if self.unbinds.take(window) {
            self.unbind(device, window);
        }
        let refuse = |three: &mut Three, status: u32, why: &str| {
            let _ = taaj::close(memory);
            println!("[gpu] 3D: window {window}'s memory not kept as a texture: {why}");
            three.tell.push(Tell::Bound { window, status: status | BOUND_ADOPT, width: a.width & 0xFFFF, height: a.height & 0xFFFF });
        };
        if !self.virgl {
            return refuse(self, BOUND_NO_3D, "the device has no 3D");
        }
        let size = taaj::memory_size(memory).unwrap_or(0);
        if !a.fits(size) {
            return refuse(self, BOUND_DOES_NOT_FIT, "its sizes do not fit its memory");
        }
        // Plain memory only: MEMORY_READ answers WrongType for a pager's
        // object or a device's, without touching it (a copy of a pager's
        // page would wait for its pager - and the screen with it).
        if taaj::memory_read(memory, 0, &mut [0u8; 4]).is_err() {
            return refuse(self, BOUND_NOT_PLAIN, "not plain memory (a pager's or a device's)");
        }
        self.unbind(device, window);
        // Textures of windows whose Unbinds wait for the batch count
        // until done: done now rather than refuse this one (their last
        // frame may miss a piece; only at the most textures).
        if self.textures.len() >= virtio::texture::TEXTURES_MAX {
            self.unbinds_due(device);
        }
        if self.textures.len() >= virtio::texture::TEXTURES_MAX {
            return refuse(self, BOUND_NO_ROOM, "too many textures");
        }
        let Some(compositor) = self.compositor(device, screen) else {
            return refuse(self, BOUND_NO_CONTEXT, "no compositor's context");
        };
        // A window's memory is drawn, never blitted (`compose`): no
        // vertex buffer, no texture.
        if self.vertex_buffer(device, compositor).is_none() {
            return refuse(self, BOUND_NO_CONTEXT, "no vertex buffer to draw it with");
        }
        let bytes = a.bytes().min(size);
        let id = self.next_resource;
        if !self.ok(device, |out| virgl::create_3d(out, id, &virtio::texture::resource(a.width, a.height))) {
            return refuse(self, BOUND_NO_CONTEXT, "the device refused its resource");
        }
        self.next_resource += 1;
        let mut texture = Texture { window, resource: id, width: a.width, height: a.height, stride: a.stride, memory, bytes, mapping: None, copy: None, uploads: 0, copied: 0, nanoseconds: 0 };
        // Through the IOMMU: the window's memory itself, the device
        // reading it only. (A handle that let the device write is not
        // used: the display gives READ alone.)
        let backed = match taaj::device::dma_map_for(self.device, memory, 0) {
            Ok((mapping, at, false)) => {
                texture.mapping = Some(mapping);
                self.ok(device, |out| virtio::gpu::attach_backing_pieces(out, id, &[(at, bytes)], bytes))
            }
            Ok((mapping, _, true)) => {
                let _ = taaj::close(mapping);
                false
            }
            Err(_) => false,
        } || self.copy_backing(device, &mut texture);
        if !backed || !self.ok(device, |out| virgl::ctx_resource(out, true, compositor, id)) {
            let _ = self.ok(device, |out| virtio::gpu::unref(out, id));
            let through = texture.mapping.is_some();
            texture.resource = 0;
            self.drop_texture(device, texture);
            self.tell.push(Tell::Bound { window, status: BOUND_NO_ROOM | BOUND_ADOPT, width: a.width, height: a.height });
            println!("[gpu] 3D: window {window}'s memory not kept as a texture: no backing for it{}", if through { "" } else { " (no DMA memory for a copy)" });
            return;
        }
        let how = if texture.mapping.is_some() { "read by the device through the IOMMU, nothing copied" } else { "copied into the driver's memory as it changes" };
        println!("[gpu] 3D: window {window}'s memory kept as a texture ({}x{}, resource {id:#x}): {how}", a.width, a.height);
        let whole = virtio::gpu::Rect { x: 0, y: 0, width: a.width, height: a.height };
        let (width, height) = (a.width, a.height);
        self.textures.push(texture);
        let at = self.textures.len() - 1;
        if !self.upload_texture(device, at, whole) {
            println!("[gpu] 3D: window {window}'s first upload failed: its texture let go");
            let t = self.textures.swap_remove(at);
            self.drop_texture(device, t);
            self.tell.push(Tell::Bound { window, status: BOUND_NO_CONTEXT | BOUND_ADOPT, width, height });
            return;
        }
        self.tell.push(Tell::Bound { window, status: BOUND_ADOPT, width, height });
    }

    /// The copy path's backing: DMA memory as big as the window's rows,
    /// in runs (the GPU's screens' budget), mapped here; the window's
    /// memory mapped read-only to copy from. False if either fails.
    fn copy_backing(&mut self, device: &mut impl Device, t: &mut Texture) -> bool {
        let pages = t.bytes.div_ceil(taaj::page_size());
        let mut runs = [(0u64, 0u64); abi::device::PIECES_MAX];
        let Ok((dma, count)) = taaj::device::dma_pieces(self.device, pages, &mut runs) else { return false };
        let Ok(to) = taaj::memory_map(dma, true) else {
            let _ = taaj::close(dma);
            return false;
        };
        let Ok(from) = taaj::memory_map(t.memory, false) else {
            let _ = taaj::memory_unmap(to);
            let _ = taaj::close(dma);
            return false;
        };
        t.copy = Some((dma, to, from.cast_const()));
        let (resource, bytes) = (t.resource, t.bytes);
        self.ok(device, |out| virtio::gpu::attach_backing_pieces(out, resource, &runs[..count], bytes))
    }

    /// Texture `at`'s rectangle `r` (the window's own pixels) brought up
    /// to date on the host: its rows copied first if there is no IOMMU,
    /// then one TRANSFER_TO_HOST_3D of that box.
    fn upload_texture(&mut self, device: &mut impl Device, at: usize, r: virtio::gpu::Rect) -> bool {
        let Some(compositor) = self.compositor else { return false };
        let t = &self.textures[at];
        let Some(r) = virtio::texture::cut(r, t.width, t.height) else { return true };
        let start = taaj::monotonic_ns();
        let (resource, stride, bytes) = (t.resource, t.stride, t.bytes as usize);
        if let Some((_, to, from)) = t.copy {
            // SAFETY: `from` maps the window's memory (READ, at least
            // `bytes` long: `Adopt::fits` against its size) and `to` the
            // DMA memory made for it (`bytes`, rounded up to pages); both
            // stay mapped while the texture is kept. The program may
            // write its memory meanwhile: a torn frame, drawn right at
            // its next damage, as the CPU's composition reads it.
            let (from, to) = unsafe { (core::slice::from_raw_parts(from, bytes), core::slice::from_raw_parts_mut(to, bytes)) };
            if !virtio::texture::copy_rows(from, to, stride, r) {
                return false;
            }
            self.textures[at].copied += u64::from(r.width) * u64::from(r.height) * 4;
        }
        let transfer = virtio::texture::transfer(r, stride);
        let sent = self.ok(device, |out| virgl::transfer_3d(out, true, compositor, resource, &transfer, None));
        let took = taaj::monotonic_ns() - start;
        let t = &mut self.textures[at];
        t.uploads += 1;
        t.nanoseconds += took;
        let copied = if t.copy.is_some() { u64::from(r.width) * u64::from(r.height) * 4 } else { 0 };
        self.since_report = (self.since_report.0 + 1, self.since_report.1 + copied, self.since_report.2 + took);
        sent
    }

    /// `display bench`'s report (k229-blend-2): the textures' uploads
    /// since the last - each a copy (no IOMMU) and a TRANSFER_TO_HOST_3D,
    /// waited for.
    pub fn report(&mut self, part: u32) {
        let (uploads, copied, took) = core::mem::take(&mut self.since_report);
        if uploads > 0 {
            println!("[gpu] bench part {part}: {uploads} uploads to windows' textures, {} KiB copied, {} us each", copied / 1024, took / uploads / 1000);
        }
    }

    /// A batch's uploads (k229-blend-2), before its blits: each window's
    /// texture brought up to date where its program drew. An upload for
    /// a window without a texture does nothing.
    pub fn upload(&mut self, device: &mut impl Device, uploads: &virtio::texture::Uploads) {
        for u in uploads.iter() {
            if let Some(at) = self.textures.iter().position(|t| t.window == u.window) {
                if !self.upload_texture(device, at, u.rect) {
                    println!("[gpu] 3D: window {}'s upload failed", u.window);
                }
            }
        }
    }

    /// A texture let go: out of the compositor's context and freed, its
    /// backing and the window's memory let go - and what keeping it
    /// cost, said.
    fn drop_texture(&mut self, device: &mut impl Device, t: Texture) {
        if t.resource != 0 {
            if let Some(compositor) = self.compositor {
                let _ = self.ok(device, |out| virgl::ctx_resource(out, false, compositor, t.resource));
            }
            // UNREF detaches the backing: the memory is free once answered.
            let _ = self.ok(device, |out| virtio::gpu::unref(out, t.resource));
            println!(
                "[gpu] 3D: window {}'s texture let go: {} uploads, {} KiB copied, {} us an upload",
                t.window,
                t.uploads,
                t.copied / 1024,
                t.nanoseconds / t.uploads.max(1) / 1000
            );
        }
        if let Some((dma, to, from)) = t.copy {
            let _ = taaj::memory_unmap(to);
            let _ = taaj::memory_unmap(from.cast_mut());
            let _ = taaj::close(dma);
        }
        if let Some(mapping) = t.mapping {
            let _ = taaj::close(mapping);
        }
        let _ = taaj::close(t.memory);
    }

    /// What window `window` is drawn from (a share or, k229-blend-2, its
    /// memory's texture): the resource, its size and format, and whether
    /// it is a rectangle texture.
    fn source(&self, window: u32) -> Option<Source> {
        if let Some(share) = self.shares.of_window(window) {
            let rect = self.clients.iter().find(|c| c.context == share.context).and_then(|c| c.made.iter().find(|(id, _)| *id == share.resource)).is_some_and(|(_, r)| r.target == TEXTURE_RECT);
            return Some(Source { resource: share.resource, size: (share.width, share.height), format: share.format, rect, memory: false });
        }
        self.textures.iter().find(|t| t.window == window).map(|t| Source { resource: t.resource, size: (t.width, t.height), format: virtio::blend::FORMAT_B8G8R8X8, rect: false, memory: true })
    }

    /// A share gone with its resource or its program: out of the
    /// compositor's context if bound, and the display told; its proof's
    /// channel closed.
    fn share_gone(&mut self, device: &mut impl Device, share: compose::Share, why: u32) {
        if let (Some(window), Some(compositor)) = (share.window, self.compositor) {
            let _ = self.ok(device, |out| virgl::ctx_resource(out, false, compositor, share.resource));
            println!(
                "[gpu] 3D: window {window}'s share {} gone ({}): out of the compositor's context, the display told",
                share.number,
                if why == GONE_CLOSED { "its program's context closed" } else { "its resource destroyed" }
            );
            self.tell.push(Tell::Unbound { window, why, share: share.number });
        }
        if let Some(at) = self.proofs.iter().position(|(number, _, _)| *number == share.number) {
            let (_, ours, theirs) = self.proofs.swap_remove(at);
            let _ = (taaj::close(ours), taaj::close(theirs));
        }
    }

    /// The compositor's context, made the first time, with the screen's
    /// resource `screen` attached (again, if the screen was made anew).
    fn compositor(&mut self, device: &mut impl Device, screen: u32) -> Option<u32> {
        let compositor = match self.compositor {
            Some(made) => made,
            None => {
                if !self.capset(device) {
                    return None;
                }
                let context = self.next_context;
                if !self.ok(device, |out| virgl::ctx_create(out, context, b"gpu3d compositor (the display)")) {
                    return None;
                }
                self.next_context += 1;
                self.compositor = Some(context);
                println!("[gpu] 3D: the compositor's context {context} made");
                context
            }
        };
        if self.screen_attached != Some(screen) {
            if !self.ok(device, |out| virgl::ctx_resource(out, true, compositor, screen)) {
                return None;
            }
            self.screen_attached = Some(screen);
        }
        Some(compositor)
    }

    /// The screen's resource made anew (a new layout): attached again
    /// at the next blit.
    pub fn screen_changed(&mut self) {
        self.screen_attached = None;
        // Its surface too (k229-blend-1), even if the new resource has
        // the old one's number: the old surface is of the old resource.
        self.surface_of = None;
    }

    /// Whether any window is composed on the GPU now.
    pub fn composing(&self) -> bool {
        self.shares.iter().any(|share| share.window.is_some()) || !self.textures.is_empty()
    }

    /// The batch's blits (`extra`) into the screen's resource `screen`,
    /// `size` big in `format`: one stream in the compositor's context,
    /// each opaque one a BLIT from a bound window's resource (a share, or
    /// k229-blend-2's texture of a window's memory). A Blit for a window
    /// with nothing bound draws nothing. Then, in the same stream - so in
    /// the GL's order - the translucent ones (k229-blend-2: the texture
    /// laid over the screen at its opacity, `blend::textured`) and the
    /// shades over them all (k229-blend-1: shadows and grips). The pieces
    /// of different windows never overlap (each is cut by the frames of
    /// the windows above it), so the blits and the translucent draws
    /// need no order among them; the shades of a piece come after its
    /// own picture. The number of blits sent; None if the device refused
    /// the stream.
    pub fn compose(&mut self, device: &mut impl Device, extra: &Extra, screen: u32, size: (u32, u32), format: u32) -> Option<usize> {
        if extra.blits().is_empty() || !self.composing() {
            return Some(0);
        }
        let compositor = self.compositor(device, screen)?;
        let mut words = 0;
        let mut count = 0;
        let mut quads: Vec<virtio::blend::Quad> = Vec::new();
        for place in extra.blits() {
            let Some(source) = self.source(place.window) else { continue };
            let Some(boxes) = compose::place(place, source.size, size) else { continue };
            // A window's memory is always drawn, opaque or not: a BLIT
            // from a texture of the screen's own format is a straight
            // copy on the host (glCopyImageSubData: neither box turned
            // to the GL's rows - the window landed upside down, its
            // place counted from the screen's top; k229-blend-2's Bugs).
            // Without the draws (`shading_off`) no memory is adopted.
            if (source.memory || place.opacity() < 255) && !self.shading_off {
                quads.push(virtio::blend::Quad { resource: source.resource, format: source.format, rect: source.rect, size: source.size, boxes, opacity: place.opacity() });
                count += 1;
                continue;
            }
            if source.memory {
                continue;
            }
            let (resource, source_format) = (source.resource, source.format);
            let at = virgl::SUBMIT_HEADER + words * 4;
            // SAFETY: inside the stream's part of the 3D area (BLITS_MAX
            // blits are far less than SUBMIT_MAX), 4-aligned as `submit`'s.
            let out = unsafe { core::slice::from_raw_parts_mut(self.area.add(at).cast::<u32>(), compose::BLIT_WORDS) };
            words += compose::blit(out, screen, format, resource, source_format, &boxes)?;
            count += 1;
        }
        if count == 0 {
            return Some(0);
        }
        if !quads.is_empty() || !extra.shades().is_empty() {
            match self.drawing(device, compositor, words, screen, size, &quads, extra.shades()) {
                Some(drawn) => words += drawn,
                // No pipeline: the translucent pieces blitted opaque
                // rather than not at all (the window's memory, stale for
                // a program's GPU window, is all that would show).
                None => {
                    for q in quads.iter().filter(|q| self.shares.iter().any(|s| s.resource == q.resource)) {
                        let at = virgl::SUBMIT_HEADER + words * 4;
                        // SAFETY: as the blits' above.
                        let out = unsafe { core::slice::from_raw_parts_mut(self.area.add(at).cast::<u32>(), compose::BLIT_WORDS) };
                        words += compose::blit(out, screen, format, q.resource, q.format, &q.boxes)?;
                    }
                }
            }
        }
        virgl::submit_3d(self.area(0, virgl::SUBMIT_HEADER), compositor, (words * 4) as u32, None)?;
        match self.send(device, 0, virgl::SUBMIT_HEADER + words * 4, virtio::gpu::HEADER) {
            Some(virtio::gpu::OK_NODATA) => Some(count),
            _ => None,
        }
    }

    /// The compositor's vertex buffer (k229-blend-1), made the first
    /// time: a 3D buffer of the driver's own, no guest memory behind it
    /// (the vertices go in inline), attached to the compositor's context
    /// alone. None, said once and for good (`shading_off`), if it cannot
    /// be.
    fn vertex_buffer(&mut self, device: &mut impl Device, compositor: u32) -> Option<u32> {
        use virtio::blend;
        if self.shading_off {
            return None;
        }
        match self.vertices {
            Some(made) => Some(made),
            None => {
                let id = self.next_resource;
                let r = Resource3d { target: blend::TARGET_BUFFER, format: blend::FORMAT_R8, bind: blend::BIND_VERTEX_BUFFER, width: blend::BUFFER_SIZE, height: 1, depth: 1, array_size: 1, last_level: 0, nr_samples: 0, flags: 0 };
                if !self.ok(device, |out| virgl::create_3d(out, id, &r)) {
                    println!("[gpu] 3D: the compositor's vertex buffer was refused: no shadows, grips or translucency over GPU windows");
                    self.shading_off = true;
                    return None;
                }
                self.next_resource += 1;
                if !self.ok(device, |out| virgl::ctx_resource(out, true, compositor, id)) {
                    let _ = self.ok(device, |out| virtio::gpu::unref(out, id));
                    println!("[gpu] 3D: the compositor's vertex buffer could not be attached: no shadows, grips or translucency over GPU windows");
                    self.shading_off = true;
                    return None;
                }
                self.vertices = Some(id);
                println!("[gpu] 3D: the compositor's vertex buffer made ({} bytes, resource {id:#x}): shadows, grips and translucent windows drawn on the GPU", blend::BUFFER_SIZE);
                Some(id)
            }
        }
    }

    /// The draws' words, written into the stream after its first `from`
    /// words: the pipelines' objects the first time (the shades',
    /// k229-blend-1, and the translucent windows', k229-blend-2), the
    /// screen's surface when the screen is new, then the translucent
    /// quads and the shades (`virtio::blend`). The vertex buffer is made
    /// the first time - a 3D buffer of the driver's own, no guest memory
    /// behind it (the vertices go in inline), attached to the
    /// compositor's context alone. None (nothing written) if it cannot
    /// be: draws are then left out for good, said once - the windows are
    /// still blitted.
    #[allow(clippy::too_many_arguments)]
    fn drawing(&mut self, device: &mut impl Device, compositor: u32, from: usize, screen: u32, size: (u32, u32), quads: &[virtio::blend::Quad], shades: &[virtio::blend::Shade]) -> Option<usize> {
        use virtio::blend;
        if self.shading_off {
            return None;
        }
        let vertices = self.vertex_buffer(device, compositor)?;
        let at = virgl::SUBMIT_HEADER + from * 4;
        let room = (virgl::SUBMIT_MAX / 4).saturating_sub(from);
        // SAFETY: the stream's part of the 3D area, past the blits'
        // words, up to SUBMIT_MAX; 4-aligned as `submit`'s.
        let out = unsafe { core::slice::from_raw_parts_mut(self.area.add(at).cast::<u32>(), room) };
        let mut words = 0;
        if !self.pipeline_made {
            words += blend::pipeline(&mut out[words..])?;
        }
        if !self.textured_made && !quads.is_empty() {
            words += blend::textured_pipeline(&mut out[words..])?;
        }
        if self.surface_of != Some(screen) {
            words += blend::surface(&mut out[words..], screen, self.surface_made)?;
        }
        if !quads.is_empty() {
            words += blend::textured(&mut out[words..], vertices, size, quads)?;
        }
        if !shades.is_empty() {
            words += blend::draw(&mut out[words..], vertices, size, shades)?;
        }
        // Made once the stream goes (a refused stream leaves the context
        // in error, and nothing more would draw anyway).
        self.pipeline_made = true;
        self.textured_made |= !quads.is_empty();
        self.surface_of = Some(screen);
        self.surface_made = true;
        Some(words)
    }
}
