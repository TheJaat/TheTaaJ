//! QEMU's standard VGA as a `kms` device (k217-kms-1): the proof that the
//! common layer fits the driver that was there before it.
//!
//! DISPI has one of everything: one virtual connector (any size, as
//! QEMU shows whatever the registers say - so its modes are only sized),
//! one encoder, one CRTC, one plane, and the framebuffer is the video
//! memory's start (BAR 0), one mode wide - the registers' virtual width
//! is set to the mode's. `bochs` (user/src/bin/bochs.rs) sets its modes
//! through `Kms::apply` with this backend; the register writes are
//! `bochs::Dispi::set`'s, as before (bochs's tests check them; this
//! module's tests check they are what `apply` makes).
//!
//! No flips: QEMU's VGA has no vertical blank to wait for.

use super::{Backend, ConnectorKind, CrtcState, Failed, Format, Framebuffer, Mode, Refused, Resources, State};
use ::bochs::{index, Dispi, Registers};
use alloc::vec;

/// The device and its parts.
pub struct Bochs<R: Registers> {
    pub dispi: Dispi<R>,
    resources: Resources,
}

impl<R: Registers> Bochs<R> {
    pub fn new(dispi: Dispi<R>) -> Bochs<R> {
        let resources = Resources {
            connectors: vec![super::Connector { kind: ConnectorKind::Virtual, port: b'0', connected: true, modes: vec![], any_size: true, encoders: 1 }],
            encoders: vec![super::Encoder { crtcs: 1 }],
            crtcs: vec![super::Crtc { name: "DISPI" }],
            planes: vec![super::Plane {
                crtcs: 1,
                primary: true,
                max_width: ::bochs::MAX_WIDTH,
                max_height: ::bochs::MAX_HEIGHT,
                // Its pitch is a whole number of 32-bit pixels.
                pitch_align: 4,
                address_align: 1,
            }],
        };
        Bochs { dispi, resources }
    }

    /// What it shows now (the firmware's mode, at start): one screen, or
    /// nothing.
    pub fn now(&mut self) -> State {
        match self.dispi.current() {
            Some(mode) => {
                let framebuffer = Framebuffer { memory: 0, address: 0, width: mode.width, height: mode.height, pitch: mode.pitch, format: Format::Xrgb8888 };
                Bochs::<R>::on(Mode::sized(mode.width, mode.height), framebuffer)
            }
            None => State::off(1),
        }
    }

    /// The configuration of one screen of `width` by `height`: the video
    /// memory's start, one mode wide.
    pub fn screen(width: u32, height: u32) -> State {
        let framebuffer = Framebuffer { memory: 0, address: 0, width, height, pitch: width.saturating_mul(4), format: Format::Xrgb8888 };
        Bochs::<R>::on(Mode::sized(width, height), framebuffer)
    }

    fn on(mode: Mode, framebuffer: Framebuffer) -> State {
        State::one(1, 0, CrtcState { mode: Some(mode), connector: Some(0), encoder: Some(0), plane: Some(0), framebuffer: Some(framebuffer) })
    }
}

impl<R: Registers> Backend for Bochs<R> {
    fn resources(&self) -> &Resources {
        &self.resources
    }

    fn check(&self, state: &State) -> Result<(), Refused> {
        for (_, crtc) in state.active() {
            let (Some(mode), Some(fb)) = (crtc.mode, crtc.framebuffer) else { continue };
            // What the registers can say: the start of the memory, and a
            // virtual width (the pitch) of the mode's.
            if fb.address != 0 || fb.pitch != mode.width.saturating_mul(4) || (fb.width, fb.height) != (mode.width, mode.height) {
                return Err(Refused::Hardware("its screen is the video memory's start, the mode's own width"));
            }
            self.dispi.check(mode.width, mode.height).map_err(|refused| Refused::Hardware(refused.why()))?;
        }
        Ok(())
    }

    fn commit(&mut self, _old: &State, new: &State) -> Result<(), Failed> {
        match new.active().next().and_then(|(_, crtc)| crtc.mode) {
            Some(mode) => self.dispi.set(mode.width, mode.height).map(|_| ()).map_err(|refused| Failed(refused.why())),
            None => {
                self.dispi.registers.write(index::ENABLE, 0);
                Ok(())
            }
        }
    }
}
