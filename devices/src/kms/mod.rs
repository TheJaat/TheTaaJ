//! Mode setting, the same for every display driver (k217-kms-1, K217).
//!
//! Until now each display driver had its own idea of a mode: `bochs`
//! wrote six DISPI registers for a size, `gpu` sent virtio commands for
//! one. A real display engine (Intel's first, `intel_display`) has more
//! parts, and they are the same on every card - so they are named once
//! here, as Linux's DRM names them, and every driver describes its
//! hardware in them:
//!
//! - a **connector** is where a monitor plugs in (an HDMI socket, a
//!   laptop's panel): whether one is there, and the modes its EDID offers;
//! - an **encoder** turns pixels into the connector's signal (a DDI port
//!   in HDMI or DisplayPort mode);
//! - a **CRTC** (a pipe, with its transcoder) makes the timing - one mode;
//! - a **plane** scans a buffer of pixels out into a CRTC's picture;
//! - a **framebuffer** is that buffer, where the device reads it.
//!
//! A configuration (`State`) says, for each CRTC, its mode and which
//! connector, encoder, plane and framebuffer it uses. It is set in one
//! step, `Kms::apply`: first **checked** - by the rules every card shares
//! (`check_common`: the parts exist, belong together, are used once, the
//! mode is one the connector offers, the framebuffer covers it) and then by
//! the driver's (`Backend::check`: clocks, bandwidth, memory) - with
//! nothing written; only a configuration that passes both is
//! **committed**. So a refused request leaves the screen as it was. A
//! commit that fails half-way (a PLL that does not lock, a link that does
//! not train) is followed by a commit back to the old configuration.
//!
//! Page flips: a CRTC's framebuffer changed for another of the same shape,
//! taking effect at the next vertical blank, where the hardware latches
//! it (`Kms::flip`, then `Kms::flip_pending` until it has). Only where the
//! backend says it can (`Backend::can_flip`): QEMU's standard VGA has no
//! vertical blank to wait for.
//!
//! No allocation in the checks beyond the state's own vectors; no
//! `unsafe`. Host-tested (`tests.rs`) with a backend that records what it
//! is asked.

use alloc::vec::Vec;

pub mod bochs;
pub mod virtio_gpu;

#[cfg(test)]
mod tests;

/// A mode: the picture's size and its timing, in pixels and lines from
/// the start of the active area (the numbers a display engine's timing
/// registers take, and EDID's detailed timings give).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Mode {
    /// The pixel clock, in kHz; 0 for a mode of a device that has no
    /// clock to set (QEMU's VGA, `Mode::sized`).
    pub clock_khz: u32,
    pub width: u32,
    pub h_sync_start: u32,
    pub h_sync_end: u32,
    pub h_total: u32,
    pub height: u32,
    pub v_sync_start: u32,
    pub v_sync_end: u32,
    pub v_total: u32,
    pub h_sync_positive: bool,
    pub v_sync_positive: bool,
}

impl Mode {
    /// A mode of only a size: for a device that shows any size it is told
    /// and has no timing of its own (QEMU's standard VGA).
    pub const fn sized(width: u32, height: u32) -> Mode {
        Mode {
            clock_khz: 0,
            width,
            h_sync_start: width,
            h_sync_end: width,
            h_total: width,
            height,
            v_sync_start: height,
            v_sync_end: height,
            v_total: height,
            h_sync_positive: false,
            v_sync_positive: false,
        }
    }

    /// An EDID detailed timing as a mode. None for an interlaced one (no
    /// driver here scans out fields) and one whose porch and sync do not
    /// fit in its blanking. Without the sync polarities (an analog or
    /// composite sync), negative - what EDID's digital separate sync
    /// default is for the CVT timings monitors use.
    pub fn from_timing(t: &edid::DetailedTiming) -> Option<Mode> {
        if t.interlaced || t.h_front_porch + t.h_sync > t.h_blank || t.v_front_porch + t.v_sync > t.v_blank {
            return None;
        }
        let mode = Mode {
            clock_khz: t.pixel_clock_khz,
            width: t.h_active,
            h_sync_start: t.h_active + t.h_front_porch,
            h_sync_end: t.h_active + t.h_front_porch + t.h_sync,
            h_total: t.h_active + t.h_blank,
            height: t.v_active,
            v_sync_start: t.v_active + t.v_front_porch,
            v_sync_end: t.v_active + t.v_front_porch + t.v_sync,
            v_total: t.v_active + t.v_blank,
            h_sync_positive: t.h_sync_positive.unwrap_or(false),
            v_sync_positive: t.v_sync_positive.unwrap_or(false),
        };
        mode.valid().then_some(mode)
    }

    /// Whether it has a timing (a clock), or only a size.
    pub const fn timed(&self) -> bool {
        self.clock_khz != 0
    }

    /// Its numbers in order: a size, then (if timed) the sync inside the
    /// blanking, and a sync pulse at least a pixel or a line long.
    pub fn valid(&self) -> bool {
        if self.width == 0 || self.height == 0 {
            return false;
        }
        if !self.timed() {
            return true;
        }
        self.width < self.h_sync_start
            && self.h_sync_start < self.h_sync_end
            && self.h_sync_end <= self.h_total
            && self.height < self.v_sync_start
            && self.v_sync_start < self.v_sync_end
            && self.v_sync_end <= self.v_total
    }

    /// Its refresh rate in Hz, rounded; 0 for one only sized.
    pub fn refresh(&self) -> u32 {
        let total = u64::from(self.h_total) * u64::from(self.v_total);
        if !self.timed() || total == 0 {
            return 0;
        }
        ((u64::from(self.clock_khz) * 1000 + total / 2) / total) as u32
    }

    /// The same picture and timing, the clock aside when either does not
    /// know it: a mode read back from a display engine's timing registers
    /// has no clock (that is in a PLL), and is the same mode as the EDID's
    /// that the firmware set.
    pub fn same_timing(&self, other: &Mode) -> bool {
        let clock = self.clock_khz == other.clock_khz || self.clock_khz == 0 || other.clock_khz == 0;
        clock && Mode { clock_khz: 0, ..*self } == Mode { clock_khz: 0, ..*other }
    }
}

/// The modes a monitor's EDID gives with their timings, its preferred
/// first: the base block's detailed timings, then the CTA block's. (Its
/// other modes - established, standard, by CTA code - are only sizes:
/// a display engine needs a whole timing, which would have to be worked
/// out by VESA's DMT or CVT rules - not done in this step.) Each timing
/// once.
pub fn modes_of(monitor: &edid::Monitor) -> Vec<Mode> {
    let mut modes: Vec<Mode> = Vec::new();
    let timings = monitor.edid.detailed_timings().chain(monitor.cta.iter().flat_map(edid::cta::Cta::detailed_timings));
    for mode in timings.filter_map(|t| Mode::from_timing(&t)) {
        if !modes.contains(&mode) {
            modes.push(mode);
        }
    }
    modes
}

/// How pixels are laid out in a framebuffer. One for now: 32 bits, the
/// top byte unused, red in 23:16 - what TheTaaJ's display draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Xrgb8888,
}

impl Format {
    pub const fn bytes_per_pixel(self) -> u32 {
        match self {
            Format::Xrgb8888 => 4,
        }
    }
}

/// A buffer of pixels, where the device reads it: `address` is in the
/// device's own space (an offset in QEMU's VGA's video memory; a graphics
/// address in Intel's GTT).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Framebuffer {
    /// The memory object it lies in, by the device's own numbering: 0 for
    /// a device with one (stolen memory, VRAM); a virtio GPU's resource id
    /// (k217-kms-2's review: the same rectangle of another resource is
    /// another framebuffer, so a commit sees the change).
    pub memory: u32,
    /// Its first byte's offset in that memory.
    pub address: u64,
    pub width: u32,
    pub height: u32,
    /// Bytes from one row to the next.
    pub pitch: u32,
    pub format: Format,
}

impl Framebuffer {
    pub fn bytes(&self) -> u64 {
        u64::from(self.pitch) * u64::from(self.height)
    }

    /// The same size, pitch and format: what a flip may swap.
    pub fn same_shape(&self, other: &Framebuffer) -> bool {
        (self.width, self.height, self.pitch, self.format) == (other.width, other.height, other.pitch, other.format)
    }
}

/// What a connector is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectorKind {
    /// A laptop's own panel, on embedded DisplayPort.
    Edp,
    DisplayPort,
    Hdmi,
    Dvi,
    /// A virtual machine's screen: any size it is told.
    Virtual,
}

impl ConnectorKind {
    pub const fn name(self) -> &'static str {
        match self {
            ConnectorKind::Edp => "eDP",
            ConnectorKind::DisplayPort => "DP",
            ConnectorKind::Hdmi => "HDMI",
            ConnectorKind::Dvi => "DVI",
            ConnectorKind::Virtual => "virtual",
        }
    }
}

/// Where a monitor plugs in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connector {
    pub kind: ConnectorKind,
    /// Which of its kind, for its name: the port's letter for Intel's
    /// (b'A' for DDI A), b'0' for a virtual one.
    pub port: u8,
    /// A monitor answers on it.
    pub connected: bool,
    /// The modes it offers, its monitor's preferred first.
    pub modes: Vec<Mode>,
    /// Any size, not only `modes` (QEMU's VGA): only sized modes then.
    pub any_size: bool,
    /// The encoders it can be driven by: bit n for `Resources::encoders[n]`.
    pub encoders: u32,
}

/// What turns pixels into a connector's signal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Encoder {
    /// The CRTCs that can feed it: bit n for `Resources::crtcs[n]`.
    pub crtcs: u32,
}

/// A pipe: one mode's timing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Crtc {
    pub name: &'static str,
}

/// A plane: a framebuffer scanned out into a CRTC's picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plane {
    /// The CRTCs it can be on: bit n for `Resources::crtcs[n]`.
    pub crtcs: u32,
    /// The plane that fills the picture (the only kind used so far).
    pub primary: bool,
    pub max_width: u32,
    pub max_height: u32,
    /// A framebuffer's pitch is a multiple of this many bytes.
    pub pitch_align: u32,
    /// A framebuffer's address is a multiple of this.
    pub address_align: u64,
}

/// A device's parts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Resources {
    pub connectors: Vec<Connector>,
    pub encoders: Vec<Encoder>,
    pub crtcs: Vec<Crtc>,
    pub planes: Vec<Plane>,
}

/// One CRTC's part of a configuration: on (a mode) with its connector,
/// encoder, primary plane and framebuffer; or off (`CrtcState::default`,
/// all None).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrtcState {
    pub mode: Option<Mode>,
    pub connector: Option<usize>,
    pub encoder: Option<usize>,
    pub plane: Option<usize>,
    pub framebuffer: Option<Framebuffer>,
}

impl CrtcState {
    pub const fn active(&self) -> bool {
        self.mode.is_some()
    }
}

/// A whole configuration: one entry per CRTC, in `Resources::crtcs`'
/// order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    pub crtcs: Vec<CrtcState>,
}

impl State {
    /// Every one of `crtcs` CRTCs off.
    pub fn off(crtcs: usize) -> State {
        State { crtcs: alloc::vec![CrtcState::default(); crtcs] }
    }

    /// One CRTC on, the others off: the configuration of one screen.
    pub fn one(crtcs: usize, crtc: usize, on: CrtcState) -> State {
        let mut state = State::off(crtcs);
        if let Some(slot) = state.crtcs.get_mut(crtc) {
            *slot = on;
        }
        state
    }

    /// The CRTCs on.
    pub fn active(&self) -> impl Iterator<Item = (usize, &CrtcState)> + '_ {
        self.crtcs.iter().enumerate().filter(|(_, c)| c.active())
    }
}

/// Why a configuration was refused - nothing was written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Not one entry per CRTC.
    WrongCrtcCount,
    /// A CRTC on without its connector, encoder, plane or framebuffer, or
    /// one off that still names some.
    Incomplete,
    /// A connector, encoder or plane that does not exist.
    NoSuchPart,
    /// The connector has no monitor.
    NotConnected,
    /// The encoder cannot drive this connector, or this CRTC cannot feed
    /// the encoder, or the plane cannot be on this CRTC.
    NotWired,
    /// A connector, encoder or plane in two places at once.
    UsedTwice,
    /// The mode's numbers are not in order.
    BadMode,
    /// The connector does not offer the mode.
    ModeNotOffered,
    /// The framebuffer is smaller than the mode, of a pitch too small or
    /// not aligned, at an address not aligned, or over the plane's size.
    BadFramebuffer,
    /// The driver's own rules: why, in its words.
    Hardware(&'static str),
}

impl Refused {
    /// Its reason, for the log and the user.
    pub const fn why(&self) -> &'static str {
        match self {
            Refused::WrongCrtcCount => "the configuration does not name every CRTC",
            Refused::Incomplete => "a screen without its connector, encoder, plane or framebuffer",
            Refused::NoSuchPart => "a part the device does not have",
            Refused::NotConnected => "no monitor there",
            Refused::NotWired => "those parts cannot be connected",
            Refused::UsedTwice => "a part used twice",
            Refused::BadMode => "the mode's timing is not in order",
            Refused::ModeNotOffered => "not a mode the monitor offers",
            Refused::BadFramebuffer => "the framebuffer does not fit the mode",
            Refused::Hardware(why) => why,
        }
    }
}

/// Why a checked configuration could not be set: the hardware did not
/// do what it was asked (a PLL that did not lock, a link that did not
/// train, a pipe that did not start).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Failed(pub &'static str);

/// What `Kms::apply` says when it did not set the configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotSet {
    /// Refused before anything was written.
    Refused(Refused),
    /// Failed while being set; `restored` whether the old configuration
    /// was then set again.
    Failed { why: Failed, restored: bool },
}

/// What a flip was refused for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlipRefused {
    /// The device has no vertical blank to flip at.
    Unsupported,
    /// The CRTC is off, or not there.
    Off,
    /// Not the same size, pitch and format as the framebuffer it replaces,
    /// or not aligned for the plane.
    NotSameShape,
    /// A flip on this CRTC is still waiting for its vertical blank.
    Busy,
    Failed(Failed),
}

/// A display driver's hardware, as `Kms` uses it.
pub trait Backend {
    /// Its parts.
    fn resources(&self) -> &Resources;
    /// Its own rules for `state` (clocks, bandwidth, memory): reads
    /// nothing that changes and writes nothing. Called only after the
    /// common rules passed.
    fn check(&self, state: &State) -> Result<(), Refused>;
    /// Sets `new` in place of `old`. Called only with a `new` both checks
    /// passed, and an `old` that is what the hardware does now.
    fn commit(&mut self, old: &State, new: &State) -> Result<(), Failed>;
    /// Whether `flip` takes effect at a vertical blank.
    fn can_flip(&self) -> bool {
        false
    }
    /// Starts showing `framebuffer` on `crtc` at its next vertical blank.
    fn flip(&mut self, _crtc: usize, _framebuffer: &Framebuffer) -> Result<(), Failed> {
        Err(Failed("no flips on this device"))
    }
    /// Whether the last flip on `crtc` has taken effect.
    fn flip_done(&mut self, _crtc: usize) -> bool {
        true
    }
}

/// The rules every device shares (see the module's comment).
pub fn check_common(resources: &Resources, state: &State) -> Result<(), Refused> {
    if state.crtcs.len() != resources.crtcs.len() {
        return Err(Refused::WrongCrtcCount);
    }
    let (mut connectors, mut encoders, mut planes) = (0u64, 0u64, 0u64);
    for (index, crtc) in state.crtcs.iter().enumerate() {
        let Some(mode) = crtc.mode else {
            if *crtc != CrtcState::default() {
                return Err(Refused::Incomplete);
            }
            continue;
        };
        let (Some(c), Some(e), Some(p), Some(fb)) = (crtc.connector, crtc.encoder, crtc.plane, crtc.framebuffer) else {
            return Err(Refused::Incomplete);
        };
        let (Some(connector), Some(encoder), Some(plane)) = (resources.connectors.get(c), resources.encoders.get(e), resources.planes.get(p)) else {
            return Err(Refused::NoSuchPart);
        };
        // Bits in a u64 (and the masks in u32): a part past 63 cannot be
        // named - nothing has that many.
        if c >= 64 || e >= 32 || p >= 64 || index >= 32 {
            return Err(Refused::NoSuchPart);
        }
        for (used, n) in [(&mut connectors, c), (&mut encoders, e), (&mut planes, p)] {
            if *used & 1 << n != 0 {
                return Err(Refused::UsedTwice);
            }
            *used |= 1 << n;
        }
        if !connector.connected {
            return Err(Refused::NotConnected);
        }
        if connector.encoders & 1 << e == 0 || encoder.crtcs & 1 << index == 0 || plane.crtcs & 1 << index == 0 || !plane.primary {
            return Err(Refused::NotWired);
        }
        if !mode.valid() || (connector.any_size && mode.timed()) {
            return Err(Refused::BadMode);
        }
        if !connector.any_size && !connector.modes.iter().any(|m| *m == mode) {
            return Err(Refused::ModeNotOffered);
        }
        let row = u64::from(mode.width) * u64::from(fb.format.bytes_per_pixel());
        let fits = fb.width >= mode.width && fb.height >= mode.height && u64::from(fb.pitch) >= u64::from(fb.width) * u64::from(fb.format.bytes_per_pixel()) && u64::from(fb.pitch) >= row;
        let aligned = plane.pitch_align != 0 && fb.pitch % plane.pitch_align == 0 && plane.address_align != 0 && fb.address % plane.address_align == 0;
        if !fits || !aligned || fb.width > plane.max_width || fb.height > plane.max_height {
            return Err(Refused::BadFramebuffer);
        }
    }
    Ok(())
}

/// A display device's mode setting: its backend, and what it shows now.
pub struct Kms<B: Backend> {
    backend: B,
    current: State,
    /// A flip waiting for its vertical blank, per CRTC.
    pending: Vec<Option<Framebuffer>>,
}

impl<B: Backend> Kms<B> {
    /// `current` is what the hardware shows now - read by the backend from
    /// its registers (the firmware's mode, at start).
    pub fn new(backend: B, current: State) -> Kms<B> {
        let pending = alloc::vec![None; current.crtcs.len()];
        Kms { backend, current, pending }
    }

    pub fn current(&self) -> &State {
        &self.current
    }

    pub fn backend(&self) -> &B {
        &self.backend
    }

    pub fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }

    /// The backend back, the layer done with.
    pub fn into_backend(self) -> B {
        self.backend
    }

    pub fn resources(&self) -> &Resources {
        self.backend.resources()
    }

    /// Whether `state` would be set: both checks, nothing written.
    pub fn check(&self, state: &State) -> Result<(), Refused> {
        check_common(self.backend.resources(), state)?;
        self.backend.check(state)
    }

    /// Sets `state`, all of it or nothing: checked first (nothing written
    /// if refused); the same as now, nothing written either. If the commit
    /// fails, the old configuration is committed again - a screen as it
    /// was rather than a dark one - and said in `NotSet::Failed`.
    pub fn apply(&mut self, state: State) -> Result<(), NotSet> {
        self.check(&state).map_err(NotSet::Refused)?;
        if state == self.current {
            return Ok(());
        }
        match self.backend.commit(&self.current, &state) {
            Ok(()) => {
                self.current = state;
                self.pending.iter_mut().for_each(|p| *p = None);
                Ok(())
            }
            Err(why) => {
                // Back from wherever the commit stopped: the backend's
                // commit works from what its registers say, not from
                // `old` alone, so a half-set `state` is a fine start.
                let restored = self.backend.commit(&state, &self.current).is_ok();
                Err(NotSet::Failed { why, restored })
            }
        }
    }

    /// Shows `framebuffer` on `crtc` from its next vertical blank - the
    /// same shape as the one it replaces. `flip_pending` says when it has.
    pub fn flip(&mut self, crtc: usize, framebuffer: Framebuffer) -> Result<(), FlipRefused> {
        if !self.backend.can_flip() {
            return Err(FlipRefused::Unsupported);
        }
        let Some(now) = self.current.crtcs.get(crtc).filter(|c| c.active()) else {
            return Err(FlipRefused::Off);
        };
        let plane = now.plane.and_then(|p| self.backend.resources().planes.get(p));
        let aligned = plane.is_some_and(|plane| framebuffer.address % plane.address_align.max(1) == 0);
        if !now.framebuffer.is_some_and(|fb| fb.same_shape(&framebuffer)) || !aligned {
            return Err(FlipRefused::NotSameShape);
        }
        if self.pending[crtc].is_some() {
            return Err(FlipRefused::Busy);
        }
        self.backend.flip(crtc, &framebuffer).map_err(FlipRefused::Failed)?;
        self.pending[crtc] = Some(framebuffer);
        Ok(())
    }

    /// Whether a flip on `crtc` still waits for its vertical blank. Once
    /// it has happened, the CRTC's framebuffer is the new one.
    pub fn flip_pending(&mut self, crtc: usize) -> bool {
        let Some(framebuffer) = self.pending.get(crtc).copied().flatten() else {
            return false;
        };
        if !self.backend.flip_done(crtc) {
            return true;
        }
        self.current.crtcs[crtc].framebuffer = Some(framebuffer);
        self.pending[crtc] = None;
        false
    }
}
