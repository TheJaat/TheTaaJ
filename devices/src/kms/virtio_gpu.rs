//! A virtio GPU's scanouts as a `kms` device (k217-kms-2, K217 step 2):
//! the second driver on the common layer, after QEMU's standard VGA.
//!
//! virtio-gpu (virtio 1.2, 5.7 "GPU Device") has no clocks, ports or
//! planes of its own: a **scanout** shows a rectangle of a 2D resource
//! (SET_SCANOUT: scanout, resource id, rectangle), and the host draws it
//! in a window of whatever size that rectangle is. In `kms`'s words:
//!
//! - one **connector** per scanout ("virtual"), any size - the host shows
//!   what it is given - with its monitor's sizes from GET_EDID when the
//!   driver read one (`set_modes`);
//! - one **encoder** and one **CRTC** per scanout, wired only to each
//!   other: scanout n's picture is always output n's;
//! - one **plane** per scanout, its framebuffer a rectangle of **the
//!   screen's resource** (`Screen`): `Framebuffer::address` is the byte
//!   offset of the rectangle's top left corner in the resource, its pitch
//!   the resource's row - so x = address % pitch / 4, y = address / pitch.
//!
//! The commit is a SET_SCANOUT per scanout that changed: those going off
//! first (resource 0, an empty rectangle - the spec's "disable"), then
//! those coming on. The driver's own commands stay its own (`Scanouts`):
//! this module holds no queue and writes no memory, so it is host-tested
//! with a device that records what it is asked (`tests.rs`).
//!
//! What the driver does around it is unchanged: the resource is made,
//! backed and let go by `gpu` (user/src/bin/gpu.rs) before and after a
//! layout is applied; this backend is told which resource the scanouts
//! show (`set_screen`). No flips: the host shows a resource's new pixels
//! when it is flushed, not at a vertical blank the guest can wait for.

use super::{Backend, Connector, ConnectorKind, Crtc, CrtcState, Encoder, Failed, Format, Framebuffer, Mode, Plane, Refused, Resources, State};
use alloc::vec::Vec;
use virtio::gpu::Rect;

/// The scanouts a virtio GPU may have (`virtio::gpu::SCANOUTS_MAX`).
pub const SCANOUTS_MAX: usize = virtio::gpu::SCANOUTS_MAX;

/// The largest scanout side taken: QEMU's own limit for a virtio GPU's
/// resource is 16384 (its `virtio-gpu` max_hostmem aside).
pub const MAX_SIDE: u32 = 16384;

/// The driver's half: one SET_SCANOUT, sent and answered.
pub trait Scanouts {
    /// Shows `rect` of `resource` on `scanout` (resource 0: nothing - the
    /// scanout off). Whether the device answered OK_NODATA.
    fn set_scanout(&mut self, scanout: u32, resource: u32, rect: Rect) -> bool;
}

impl<T: Scanouts> Scanouts for &mut T {
    fn set_scanout(&mut self, scanout: u32, resource: u32, rect: Rect) -> bool {
        (**self).set_scanout(scanout, resource, rect)
    }
}

/// The resource the scanouts show: its id and size (32 bits a pixel,
/// rows `width * 4` bytes apart, as `gpu` makes it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Screen {
    pub resource: u32,
    pub width: u32,
    pub height: u32,
}

impl Screen {
    pub const fn pitch(&self) -> u32 {
        self.width.saturating_mul(4)
    }

    /// The framebuffer that is `rect` of it.
    pub fn framebuffer(&self, rect: Rect) -> Framebuffer {
        let address = u64::from(rect.y) * u64::from(self.pitch()) + u64::from(rect.x) * 4;
        Framebuffer { address, width: rect.width, height: rect.height, pitch: self.pitch(), format: Format::Xrgb8888 }
    }

    /// The rectangle `framebuffer` is of it; None if it is not one
    /// (another pitch, not on a pixel, past its right or bottom edge).
    pub fn rect(&self, framebuffer: &Framebuffer) -> Option<Rect> {
        let pitch = u64::from(self.pitch());
        if framebuffer.pitch != self.pitch() || pitch == 0 || framebuffer.address % 4 != 0 {
            return None;
        }
        let y = framebuffer.address / pitch;
        let x = framebuffer.address % pitch / 4;
        let fits = x + u64::from(framebuffer.width) <= u64::from(self.width) && y + u64::from(framebuffer.height) <= u64::from(self.height);
        fits.then_some(Rect { x: x as u32, y: y as u32, width: framebuffer.width, height: framebuffer.height })
    }
}

/// The device: its scanouts, and the resource they show.
pub struct VirtioGpu<S: Scanouts> {
    pub device: S,
    resources: Resources,
    screen: Option<Screen>,
}

impl<S: Scanouts> VirtioGpu<S> {
    /// A device of `scanouts` scanouts (1 to `SCANOUTS_MAX`), none of them
    /// with a monitor's modes yet, showing nothing known.
    pub fn new(device: S, scanouts: usize) -> VirtioGpu<S> {
        let n = scanouts.clamp(1, SCANOUTS_MAX);
        let resources = Resources {
            connectors: (0..n).map(|k| Connector { kind: ConnectorKind::Virtual, port: b'0' + k as u8, connected: true, modes: Vec::new(), any_size: true, encoders: 1 << k }).collect(),
            encoders: (0..n).map(|k| Encoder { crtcs: 1 << k }).collect(),
            crtcs: (0..n).map(|_| Crtc { name: "scanout" }).collect(),
            planes: (0..n).map(|k| Plane { crtcs: 1 << k, primary: true, max_width: MAX_SIDE, max_height: MAX_SIDE, pitch_align: 4, address_align: 4 }).collect(),
        };
        VirtioGpu { device, resources, screen: None }
    }

    /// The resource the next configuration's framebuffers are rectangles
    /// of (made by the driver before it is applied).
    pub fn set_screen(&mut self, screen: Screen) {
        self.screen = Some(screen);
    }

    pub fn screen(&self) -> Option<Screen> {
        self.screen
    }

    /// Output `scanout`'s monitor's sizes (from its EDID), its preferred
    /// first - for a list of modes; any size is still taken.
    pub fn set_modes(&mut self, scanout: usize, sizes: &[(u32, u32)]) {
        if let Some(connector) = self.resources.connectors.get_mut(scanout) {
            connector.modes = sizes.iter().map(|&(w, h)| Mode::sized(w, h)).collect();
        }
    }

    /// The configuration showing `rects` of `screen`, the first on scanout
    /// `scanouts[0]` and so on; every other scanout off.
    pub fn layout(&self, screen: Screen, scanouts: &[(u32, Rect)]) -> State {
        let mut state = State::off(self.resources.crtcs.len());
        for &(scanout, rect) in scanouts {
            let n = scanout as usize;
            if let Some(slot) = state.crtcs.get_mut(n) {
                *slot = CrtcState { mode: Some(Mode::sized(rect.width, rect.height)), connector: Some(n), encoder: Some(n), plane: Some(n), framebuffer: Some(screen.framebuffer(rect)) };
            }
        }
        state
    }

    /// The scanouts `state` shows, with their rectangles, in order.
    pub fn shown(&self, state: &State) -> Vec<(u32, Rect)> {
        let Some(screen) = self.screen else { return Vec::new() };
        state.active().filter_map(|(n, crtc)| Some((n as u32, screen.rect(&crtc.framebuffer?)?))).collect()
    }
}

impl<S: Scanouts> Backend for VirtioGpu<S> {
    fn resources(&self) -> &Resources {
        &self.resources
    }

    fn check(&self, state: &State) -> Result<(), Refused> {
        if state.active().next().is_none() {
            return Ok(());
        }
        let Some(screen) = self.screen.filter(|s| s.resource != 0) else {
            return Err(Refused::Hardware("no screen resource to show"));
        };
        for (_, crtc) in state.active() {
            let (Some(mode), Some(fb)) = (crtc.mode, crtc.framebuffer) else { continue };
            // A scanout shows its rectangle at that size: the mode is it.
            if screen.rect(&fb).is_none() || (fb.width, fb.height) != (mode.width, mode.height) {
                return Err(Refused::Hardware("a scanout's rectangle is not inside the screen's resource"));
            }
        }
        Ok(())
    }

    fn commit(&mut self, old: &State, new: &State) -> Result<(), Failed> {
        let screen = self.screen;
        // What goes off first, then what comes on or moves.
        for (n, (o, c)) in old.crtcs.iter().zip(&new.crtcs).enumerate() {
            if o.active() && !c.active() && !self.device.set_scanout(n as u32, 0, Rect::default()) {
                return Err(Failed("a scanout would not go off"));
            }
        }
        for (n, (o, c)) in old.crtcs.iter().zip(&new.crtcs).enumerate() {
            let Some(fb) = c.framebuffer.filter(|_| c.active() && o != c) else { continue };
            let (Some(screen), Some(rect)) = (screen, screen.and_then(|s| s.rect(&fb))) else {
                return Err(Failed("no screen resource to show"));
            };
            if !self.device.set_scanout(n as u32, screen.resource, rect) {
                return Err(Failed("an output refused its part of the screen"));
            }
        }
        Ok(())
    }
}
