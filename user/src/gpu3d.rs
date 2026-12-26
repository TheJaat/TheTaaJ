//! A program's own 3D context on the GPU (K229, k229-virgl-1): the
//! client side of the gpu3d protocol (idl/gpu3d.idl), served by the
//! virtio GPU's driver when the host offers VIRGL.
//!
//! ```ignore
//! let mut gpu = Gpu3d::open(0)?;            // a context and an arena
//! let (id, offset) = gpu.create(&texture, 64 * 64 * 4)?;
//! gpu.arena()[..n].copy_from_slice(&commands); // virgl's words
//! gpu.submit(0, n as u32)?;
//! gpu.transfer(id, FROM_HOST, &area, offset, 256, 0)?;
//! ```
//!
//! Every request is answered before the next is sent: one at a time,
//! in order. Dropping the `Gpu3d` closes the connection; the driver then
//! frees everything the context made, and the arena is unmapped here.
//! Used by `virglcheck` and, under C names, by libc's taaj/gpu3d.h (Mesa's
//! virgl winsys).

use protocols::gpu3d::{Caps, Capset, Create, Created, Destroy, Done, Open, Opened, Share, Shared, Submit, Transfer};

use crate::{Error, Handle};

/// How long the driver has to answer one request, in ticks: a request
/// waits only for the host (a big transfer, a long stream).
pub const ANSWER_WAIT: u64 = 500;
/// And an Open: the driver may be busy with the display's batch.
pub const OPEN_WAIT: u64 = 300;

/// The directions of a transfer.
pub const TO_HOST: u8 = 1;
pub const FROM_HOST: u8 = 2;

/// Why a request failed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Gpu3dError {
    /// No "gpu3d" for this program, no GPU driver, or the device has no
    /// VIRGL (NO_3D): draw on the CPU.
    No3d,
    /// The driver's answer: a status of idl/gpu3d.idl (1 REFUSED,
    /// 2 NO_ROOM, 3 DEVICE, 4 BAD_REQUEST).
    Status(u8),
    /// The driver did not answer, or answered what is no answer.
    Gone,
    /// A system call failed on the way.
    System(Error),
}

impl From<Error> for Gpu3dError {
    fn from(error: Error) -> Self {
        Gpu3dError::System(error)
    }
}

/// A resource's description, as virgl's (RESOURCE_CREATE_3D).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Resource {
    pub target: u32,
    pub format: u32,
    pub bind: u32,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub array_size: u32,
    pub last_level: u32,
    pub nr_samples: u32,
    pub flags: u32,
}

/// A box of a resource.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Area {
    pub x: u32,
    pub y: u32,
    pub z: u32,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
}

/// An open context.
pub struct Gpu3d {
    channel: Handle,
    arena: Handle,
    mapped: *mut u8,
    bytes: u64,
    context: u32,
    capset: u32,
    capset_version: u32,
}

impl Gpu3d {
    /// A context of this program's own, with an arena of `pages` pages
    /// (0: the driver's default).
    pub fn open(pages: u32) -> Result<Gpu3d, Gpu3dError> {
        let server = crate::services().ok_or(Gpu3dError::No3d)?.lookup("gpu3d").map_err(|_| Gpu3dError::No3d)?;
        let result = Self::open_on(server, pages);
        let _ = crate::close(server);
        result
    }

    /// As `open`, on `server` - a channel to "gpu3d" already looked up.
    pub fn open_on(server: Handle, pages: u32) -> Result<Gpu3d, Gpu3dError> {
        let (ours, theirs) = crate::channel_create()?;
        let mut message = [0u8; 16];
        let length = (Open { pages }).encode(&mut message).ok_or(Gpu3dError::Status(4))?;
        if let Err(error) = crate::send(server, &message[..length], &[theirs]) {
            let _ = crate::close(theirs);
            let _ = crate::close(ours);
            // Nobody serves it: init closed it, there is no GPU driver.
            return Err(if error == Error::PeerClosed { Gpu3dError::No3d } else { Gpu3dError::System(error) });
        }
        let mut answer = [0u8; 64];
        let mut handles = [0u64; 1];
        let got = match crate::object_wait_until(&[ours], crate::ticks() + OPEN_WAIT) {
            Ok(Some(_)) => crate::receive(ours, &mut answer, &mut handles),
            Ok(None) => Err(Error::TimedOut),
            Err(error) => Err(error),
        };
        let (n, count) = match got {
            Ok(got) => got,
            Err(_) => {
                let _ = crate::close(ours);
                return Err(Gpu3dError::Gone);
            }
        };
        let opened = Opened::decode(&answer[..n]);
        match (opened, count) {
            (Some(o), 1) if o.status == 0 => {
                let arena = handles[0];
                let mapped = match crate::memory_map(arena, true) {
                    Ok(at) => at,
                    Err(error) => {
                        let _ = crate::close(arena);
                        let _ = crate::close(ours);
                        return Err(error.into());
                    }
                };
                Ok(Gpu3d { channel: ours, arena, mapped, bytes: o.bytes, context: o.context, capset: o.capset, capset_version: o.capset_version })
            }
            (o, count) => {
                for &handle in &handles[..count] {
                    let _ = crate::close(handle);
                }
                let _ = crate::close(ours);
                Err(match o {
                    Some(o) if o.status == 5 => Gpu3dError::No3d,
                    Some(o) => Gpu3dError::Status(o.status),
                    None => Gpu3dError::Gone,
                })
            }
        }
    }

    /// The context's number (the host's log names it).
    pub fn context(&self) -> u32 {
        self.context
    }

    /// The capability set the context speaks: its id (2 VIRGL2, 1 VIRGL)
    /// and version.
    pub fn capset(&self) -> (u32, u32) {
        (self.capset, self.capset_version)
    }

    /// The arena's size in bytes.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// The arena, mapped: resources' memory at the offsets Create gave,
    /// and room for command streams.
    pub fn arena_ptr(&self) -> *mut u8 {
        self.mapped
    }

    /// The arena as bytes. The driver copies a stream out before it
    /// reads it, and the host touches a resource's piece only during a
    /// transfer of it: nothing else writes it while this is borrowed.
    pub fn arena(&mut self) -> &mut [u8] {
        // SAFETY: the mapping is `bytes` long (the driver made it so) and
        // lives as long as `self`.
        unsafe { core::slice::from_raw_parts_mut(self.mapped, self.bytes as usize) }
    }

    /// One request sent and its answer read into `answer`: its length.
    fn ask(&mut self, request: &[u8], answer: &mut [u8]) -> Result<usize, Gpu3dError> {
        crate::send(self.channel, request, &[]).map_err(|_| Gpu3dError::Gone)?;
        match crate::object_wait_until(&[self.channel], crate::ticks() + ANSWER_WAIT) {
            Ok(Some(_)) => {}
            _ => return Err(Gpu3dError::Gone),
        }
        let mut handles = [0u64; 1];
        let (n, count) = crate::receive(self.channel, answer, &mut handles).map_err(|_| Gpu3dError::Gone)?;
        for &handle in &handles[..count] {
            let _ = crate::close(handle);
        }
        Ok(n)
    }

    fn done(&mut self, request: &[u8]) -> Result<(), Gpu3dError> {
        let mut answer = [0u8; 8];
        let n = self.ask(request, &mut answer)?;
        match Done::decode(&answer[..n]) {
            Some(Done { status: 0 }) => Ok(()),
            Some(Done { status }) => Err(Gpu3dError::Status(status)),
            None => Err(Gpu3dError::Gone),
        }
    }

    /// The capability set's bytes into `out`: how many.
    pub fn caps(&mut self, out: &mut [u8]) -> Result<usize, Gpu3dError> {
        let mut request = [0u8; 4];
        let length = Caps.encode(&mut request).ok_or(Gpu3dError::Status(4))?;
        let mut answer = alloc::vec![0u8; 8 + 4096];
        let n = self.ask(&request[..length], &mut answer)?;
        match Capset::decode(&answer[..n]) {
            Some(Capset { status: 0, data }) => {
                let take = data.len().min(out.len());
                out[..take].copy_from_slice(&data[..take]);
                Ok(take)
            }
            Some(Capset { status, .. }) => Err(Gpu3dError::Status(status)),
            None => Err(Gpu3dError::Gone),
        }
    }

    /// A resource described by `r`, with `size` bytes of the arena (0:
    /// none): its number and where its piece starts.
    pub fn create(&mut self, r: &Resource, size: u32) -> Result<(u32, u64), Gpu3dError> {
        let mut request = [0u8; 64];
        let c = Create {
            target: r.target,
            format: r.format,
            bind: r.bind,
            width: r.width,
            height: r.height,
            depth: r.depth,
            array_size: r.array_size,
            last_level: r.last_level,
            nr_samples: r.nr_samples,
            flags: r.flags,
            size,
        };
        let length = c.encode(&mut request).ok_or(Gpu3dError::Status(4))?;
        let mut answer = [0u8; 32];
        let n = self.ask(&request[..length], &mut answer)?;
        match Created::decode(&answer[..n]) {
            Some(Created { status: 0, resource, offset }) => Ok((resource, offset)),
            Some(Created { status, .. }) => Err(Gpu3dError::Status(status)),
            None => Err(Gpu3dError::Gone),
        }
    }

    /// `resource` (a render target this context made) shared with the
    /// display (k229-compose-1, idl/gpu3d.idl's Share): the share's
    /// number and its proof, a handle - give both to the window
    /// (`window::Window::buffer`), and the display composes the window
    /// from the resource on the GPU.
    pub fn share(&mut self, resource: u32) -> Result<(u32, Handle), Gpu3dError> {
        let mut request = [0u8; 8];
        let length = (Share { resource }).encode(&mut request).ok_or(Gpu3dError::Status(4))?;
        crate::send(self.channel, &request[..length], &[]).map_err(|_| Gpu3dError::Gone)?;
        match crate::object_wait_until(&[self.channel], crate::ticks() + ANSWER_WAIT) {
            Ok(Some(_)) => {}
            _ => return Err(Gpu3dError::Gone),
        }
        let mut answer = [0u8; 16];
        let mut handles = [0u64; 1];
        let (n, count) = crate::receive(self.channel, &mut answer, &mut handles).map_err(|_| Gpu3dError::Gone)?;
        match (Shared::decode(&answer[..n]), count) {
            (Some(Shared { status: 0, share }), 1) => Ok((share, handles[0])),
            (shared, _) => {
                for &handle in &handles[..count] {
                    let _ = crate::close(handle);
                }
                Err(match shared {
                    Some(s) => Gpu3dError::Status(s.status),
                    None => Gpu3dError::Gone,
                })
            }
        }
    }

    pub fn destroy(&mut self, resource: u32) -> Result<(), Gpu3dError> {
        let mut request = [0u8; 8];
        let length = (Destroy { resource }).encode(&mut request).ok_or(Gpu3dError::Status(4))?;
        self.done(&request[..length])
    }

    /// `length` bytes of virgl's commands at `offset` of the arena run in
    /// this context.
    pub fn submit(&mut self, offset: u64, length: u32) -> Result<(), Gpu3dError> {
        let mut request = [0u8; 16];
        let length = (Submit { offset, length }).encode(&mut request).ok_or(Gpu3dError::Status(4))?;
        self.done(&request[..length])
    }

    /// `area` of `level` of `resource` copied to (TO_HOST) or from
    /// (FROM_HOST) the host, its bytes at `offset` of the resource's
    /// piece, rows `stride` apart, layers `layer_stride`.
    #[allow(clippy::too_many_arguments)]
    pub fn transfer(&mut self, resource: u32, direction: u8, level: u32, area: &Area, offset: u64, stride: u32, layer_stride: u32) -> Result<(), Gpu3dError> {
        let mut request = [0u8; 64];
        let t = Transfer { resource, direction, level, x: area.x, y: area.y, z: area.z, width: area.width, height: area.height, depth: area.depth, offset, stride, layer_stride };
        let length = t.encode(&mut request).ok_or(Gpu3dError::Status(4))?;
        self.done(&request[..length])
    }
}

impl Drop for Gpu3d {
    fn drop(&mut self) {
        let _ = crate::memory_unmap(self.mapped);
        let _ = crate::close(self.arena);
        let _ = crate::close(self.channel);
    }
}
