use super::*;
use alloc::vec;

/// A device of two CRTCs, two encoders (the first fed by either CRTC,
/// the second by CRTC 1 only), two connectors (an HDMI monitor and an
/// empty DP socket) and a primary plane per CRTC. It records what it is
/// asked, and fails a commit when told to.
struct Recorder {
    resources: Resources,
    commits: Vec<State>,
    fail_next: bool,
    refuse: Option<&'static str>,
    flips: Vec<(usize, Framebuffer)>,
    latched: bool,
}

const M1080: Mode = Mode {
    clock_khz: 148_500,
    width: 1920,
    h_sync_start: 2008,
    h_sync_end: 2052,
    h_total: 2200,
    height: 1080,
    v_sync_start: 1084,
    v_sync_end: 1089,
    v_total: 1125,
    h_sync_positive: true,
    v_sync_positive: true,
};

fn plane(crtcs: u32) -> Plane {
    Plane { crtcs, primary: true, max_width: 4096, max_height: 4096, pitch_align: 64, address_align: 4096 }
}

fn recorder() -> Recorder {
    let resources = Resources {
        connectors: vec![
            Connector { kind: ConnectorKind::Hdmi, port: b'B', connected: true, modes: vec![M1080], any_size: false, encoders: 0b01 },
            Connector { kind: ConnectorKind::DisplayPort, port: b'C', connected: false, modes: vec![], any_size: false, encoders: 0b10 },
        ],
        encoders: vec![Encoder { crtcs: 0b11 }, Encoder { crtcs: 0b10 }],
        crtcs: vec![Crtc { name: "A" }, Crtc { name: "B" }],
        planes: vec![plane(0b01), plane(0b10)],
    };
    Recorder { resources, commits: vec![], fail_next: false, refuse: None, flips: vec![], latched: false }
}

impl Backend for Recorder {
    fn resources(&self) -> &Resources {
        &self.resources
    }
    fn check(&self, _state: &State) -> Result<(), Refused> {
        self.refuse.map_or(Ok(()), |why| Err(Refused::Hardware(why)))
    }
    fn commit(&mut self, _old: &State, new: &State) -> Result<(), Failed> {
        self.commits.push(new.clone());
        if core::mem::take(&mut self.fail_next) {
            return Err(Failed("the PLL did not lock"));
        }
        Ok(())
    }
    fn can_flip(&self) -> bool {
        true
    }
    fn flip(&mut self, crtc: usize, framebuffer: &Framebuffer) -> Result<(), Failed> {
        self.flips.push((crtc, *framebuffer));
        Ok(())
    }
    fn flip_done(&mut self, _crtc: usize) -> bool {
        self.latched
    }
}

fn fb(address: u64) -> Framebuffer {
    Framebuffer { memory: 0, address, width: 1920, height: 1080, pitch: 7680, format: Format::Xrgb8888 }
}

fn hdmi_on(crtc: usize) -> State {
    State::one(2, crtc, CrtcState { mode: Some(M1080), connector: Some(0), encoder: Some(0), plane: Some(crtc), framebuffer: Some(fb(0)) })
}

#[test]
fn a_whole_configuration_is_set_in_one_step() {
    let mut kms = Kms::new(recorder(), State::off(2));
    assert_eq!(kms.apply(hdmi_on(0)), Ok(()));
    assert_eq!(kms.current(), &hdmi_on(0));
    assert_eq!(kms.backend().commits, vec![hdmi_on(0)]);
    // The same again: nothing written.
    assert_eq!(kms.apply(hdmi_on(0)), Ok(()));
    assert_eq!(kms.backend().commits.len(), 1);
    // Moved to CRTC 1 (the encoder can be fed by either), then off.
    assert_eq!(kms.apply(hdmi_on(1)), Ok(()));
    assert_eq!(kms.apply(State::off(2)), Ok(()));
    assert_eq!(kms.backend().commits.len(), 3);
}

#[test]
fn a_refused_configuration_writes_nothing() {
    let mut kms = Kms::new(recorder(), State::off(2));
    let refused = |kms: &mut Kms<Recorder>, state: State| match kms.apply(state) {
        Err(NotSet::Refused(why)) => why,
        other => panic!("not refused: {other:?}"),
    };
    let with = |change: &dyn Fn(&mut CrtcState)| {
        let mut state = hdmi_on(0);
        change(&mut state.crtcs[0]);
        state
    };
    assert_eq!(refused(&mut kms, State::off(1)), Refused::WrongCrtcCount);
    assert_eq!(refused(&mut kms, with(&|c| c.framebuffer = None)), Refused::Incomplete);
    assert_eq!(refused(&mut kms, with(&|c| c.encoder = None)), Refused::Incomplete);
    // Off, but still naming a connector.
    let mut half_off = State::off(2);
    half_off.crtcs[1].connector = Some(0);
    assert_eq!(refused(&mut kms, half_off), Refused::Incomplete);
    assert_eq!(refused(&mut kms, with(&|c| c.connector = Some(5))), Refused::NoSuchPart);
    assert_eq!(refused(&mut kms, with(&|c| c.plane = Some(9))), Refused::NoSuchPart);
    // The empty DP socket.
    assert_eq!(refused(&mut kms, with(&|c| { c.connector = Some(1); c.encoder = Some(1) })), Refused::NotConnected);
    // Encoder 1 cannot drive the HDMI connector; plane 1 is CRTC 1's.
    assert_eq!(refused(&mut kms, with(&|c| c.encoder = Some(1))), Refused::NotWired);
    assert_eq!(refused(&mut kms, with(&|c| c.plane = Some(1))), Refused::NotWired);
    // A mode not in order, and one the monitor does not offer.
    assert_eq!(refused(&mut kms, with(&|c| c.mode = Some(Mode { h_sync_end: 2000, ..M1080 }))), Refused::BadMode);
    assert_eq!(refused(&mut kms, with(&|c| c.mode = Some(Mode { clock_khz: 148_352, ..M1080 }))), Refused::ModeNotOffered);
    // A sized mode on a connector that wants timings.
    assert_eq!(refused(&mut kms, with(&|c| c.mode = Some(Mode::sized(1920, 1080)))), Refused::ModeNotOffered);
    // Framebuffers: too small, a pitch too small, a pitch not aligned,
    // an address not aligned, wider than the plane.
    for bad in [
        Framebuffer { height: 1079, ..fb(0) },
        Framebuffer { pitch: 7616, ..fb(0) },
        Framebuffer { pitch: 7700, ..fb(0) },
        Framebuffer { address: 0x800, ..fb(0) },
        Framebuffer { width: 4100, pitch: 16448, ..fb(0) },
    ] {
        assert_eq!(refused(&mut kms, with(&|c| c.framebuffer = Some(bad))), Refused::BadFramebuffer, "{bad:?}");
    }
    // The same connector on both CRTCs.
    let mut twice = hdmi_on(0);
    twice.crtcs[1] = CrtcState { plane: Some(1), ..twice.crtcs[0] };
    assert_eq!(refused(&mut kms, twice), Refused::UsedTwice);
    // The driver's own rule, after the common ones passed.
    kms.backend_mut().refuse = Some("over the pixel clock");
    assert_eq!(refused(&mut kms, hdmi_on(0)), Refused::Hardware("over the pixel clock"));
    assert!(kms.backend().commits.is_empty(), "a refusal wrote something");
    assert_eq!(kms.current(), &State::off(2));
}

#[test]
fn a_failed_commit_sets_the_old_configuration_again() {
    let mut kms = Kms::new(recorder(), hdmi_on(0));
    kms.backend_mut().fail_next = true;
    assert_eq!(kms.apply(hdmi_on(1)), Err(NotSet::Failed { why: Failed("the PLL did not lock"), restored: true }));
    // Asked for the new, then the old again; the old is still current.
    assert_eq!(kms.backend().commits, vec![hdmi_on(1), hdmi_on(0)]);
    assert_eq!(kms.current(), &hdmi_on(0));
}

#[test]
fn a_flip_takes_effect_at_the_vertical_blank() {
    let mut kms = Kms::new(recorder(), hdmi_on(0));
    assert_eq!(kms.flip(1, fb(0x80_0000)), Err(FlipRefused::Off));
    assert_eq!(kms.flip(0, Framebuffer { pitch: 8192, ..fb(0x80_0000) }), Err(FlipRefused::NotSameShape));
    assert_eq!(kms.flip(0, fb(0x80_0800)), Err(FlipRefused::NotSameShape), "not aligned for the plane");
    assert_eq!(kms.flip(0, fb(0x80_0000)), Ok(()));
    assert_eq!(kms.flip(0, fb(0x100_0000)), Err(FlipRefused::Busy));
    // Not yet latched: still the old one.
    assert!(kms.flip_pending(0));
    assert_eq!(kms.current().crtcs[0].framebuffer, Some(fb(0)));
    kms.backend_mut().latched = true;
    assert!(!kms.flip_pending(0));
    assert_eq!(kms.current().crtcs[0].framebuffer, Some(fb(0x80_0000)));
    assert_eq!(kms.backend().flips, vec![(0, fb(0x80_0000))]);
    assert!(!kms.flip_pending(0), "nothing pending any more");
}

#[test]
fn modes_come_from_the_monitors_detailed_timings() {
    // 1080p60's detailed timing (CTA-861's VIC 16), as an EDID gives it.
    let dtd = [0x02, 0x3A, 0x80, 0x18, 0x71, 0x38, 0x2D, 0x40, 0x58, 0x2C, 0x45, 0x00, 0x56, 0x50, 0x21, 0x00, 0x00, 0x1E];
    let timing = edid::DetailedTiming::parse(&dtd).unwrap();
    let mode = Mode::from_timing(&timing).unwrap();
    assert_eq!(mode, M1080);
    assert_eq!(mode.refresh(), 60);
    // Interlaced: none. A sync past the blanking: none.
    let mut interlaced = dtd;
    interlaced[17] |= 0x80;
    assert_eq!(Mode::from_timing(&edid::DetailedTiming::parse(&interlaced).unwrap()), None);
    let mut overlong = timing;
    overlong.h_sync = 300;
    assert_eq!(Mode::from_timing(&overlong), None);
    // A mode read back from registers (no clock) is the same timing.
    assert!(Mode { clock_khz: 0, ..M1080 }.same_timing(&M1080));
    assert!(!Mode { clock_khz: 0, v_total: 1126, ..M1080 }.same_timing(&M1080));
    assert!(!Mode { clock_khz: 74_250, ..M1080 }.same_timing(&M1080));
    // Sized modes: valid with a size, never with 0.
    assert!(Mode::sized(800, 600).valid() && !Mode::sized(0, 600).valid() && !Mode::sized(800, 0).valid());
    assert_eq!(Mode::sized(800, 600).refresh(), 0);
}

/// QEMU's DISPI registers: what is written is read back, but the ID and
/// the memory's size.
struct Dispi16 {
    regs: [u16; 16],
    writes: Vec<(usize, u16)>,
}

impl ::bochs::Registers for Dispi16 {
    fn read(&mut self, index: usize) -> u16 {
        self.regs[index]
    }
    fn write(&mut self, index: usize, value: u16) {
        self.writes.push((index, value));
        if index != ::bochs::index::ID && index != ::bochs::index::VIDEO_MEMORY_64K {
            self.regs[index] = value;
        }
    }
    fn vga_read(&mut self, _port: u16) -> u8 {
        0
    }
    fn vga_write(&mut self, _port: u16, _value: u8) {}
}

fn qemu_vga() -> ::bochs::Dispi<Dispi16> {
    use ::bochs::index;
    let mut regs = [0u16; 16];
    regs[index::ID] = 0xB0C5;
    regs[index::VIDEO_MEMORY_64K] = 16 * 16;
    regs[index::XRES] = 1024;
    regs[index::YRES] = 768;
    regs[index::BPP] = 32;
    regs[index::VIRT_WIDTH] = 1024;
    regs[index::ENABLE] = ::bochs::ENABLED | ::bochs::LINEAR_FRAMEBUFFER;
    ::bochs::Dispi::new(Dispi16 { regs, writes: vec![] }, 16 << 20).unwrap()
}

#[test]
fn qemus_vga_sets_its_modes_through_the_common_layer() {
    use self::bochs::Bochs;
    let mut device = Bochs::new(qemu_vga());
    let now = device.now();
    assert_eq!(now, Bochs::<Dispi16>::screen(1024, 768), "the firmware's mode read");
    let mut kms = Kms::new(device, now);
    assert_eq!(kms.apply(Bochs::<Dispi16>::screen(800, 600)), Ok(()));
    // The writes are `Dispi::set`'s, in its order: off, 32 bits, the
    // size, bank 0, the virtual size, the offsets, on.
    use ::bochs::index;
    let on = ::bochs::ENABLED | ::bochs::LINEAR_FRAMEBUFFER;
    let expected = [
        (index::ENABLE, 0),
        (index::BPP, 32),
        (index::XRES, 800),
        (index::YRES, 600),
        (index::BANK, 0),
        (index::VIRT_WIDTH, 800),
        (index::VIRT_HEIGHT, 600),
        (index::X_OFFSET, 0),
        (index::Y_OFFSET, 0),
        (index::ENABLE, on),
    ];
    assert_eq!(kms.backend().dispi.registers.writes, expected);
    // Refused with the driver's words, nothing written: a width not a
    // multiple of 8, more than the memory, a framebuffer elsewhere.
    kms.backend_mut().dispi.registers.writes.clear();
    let refused = |kms: &mut Kms<Bochs<Dispi16>>, state: State| match kms.apply(state) {
        Err(NotSet::Refused(why)) => why.why(),
        other => panic!("not refused: {other:?}"),
    };
    assert_eq!(refused(&mut kms, Bochs::<Dispi16>::screen(801, 600)), "not a size it takes: each side from 8, the width a multiple of 8");
    assert_eq!(refused(&mut kms, Bochs::<Dispi16>::screen(4096, 2160)), "more than its video memory holds");
    let mut elsewhere = Bochs::<Dispi16>::screen(800, 600);
    elsewhere.crtcs[0].framebuffer.as_mut().unwrap().address = 4096;
    assert_eq!(refused(&mut kms, elsewhere), "its screen is the video memory's start, the mode's own width");
    // A timed mode: QEMU's VGA takes sizes only.
    let mut timed = Bochs::<Dispi16>::screen(1920, 1080);
    timed.crtcs[0].mode = Some(M1080);
    assert_eq!(refused(&mut kms, timed), Refused::BadMode.why());
    assert!(kms.backend().dispi.registers.writes.is_empty());
    assert!(!kms.backend().can_flip());
    assert_eq!(kms.flip(0, Bochs::<Dispi16>::screen(800, 600).crtcs[0].framebuffer.unwrap()), Err(FlipRefused::Unsupported));
    // Off: the display disabled.
    assert_eq!(kms.apply(State::off(1)), Ok(()));
    assert_eq!(kms.backend().dispi.registers.writes, [(index::ENABLE, 0)]);
}

#[test]
fn a_mode_qemu_did_not_take_is_set_back() {
    use self::bochs::Bochs;
    // A device that ignores a width over 2048 (as if its memory said
    // more than it has): the read-back differs, the old mode is set again.
    struct Stubborn(Dispi16);
    impl ::bochs::Registers for Stubborn {
        fn read(&mut self, index: usize) -> u16 {
            self.0.read(index)
        }
        fn write(&mut self, index: usize, value: u16) {
            if !(index == ::bochs::index::XRES && value > 2048) {
                self.0.write(index, value);
            }
        }
        fn vga_read(&mut self, port: u16) -> u8 {
            self.0.vga_read(port)
        }
        fn vga_write(&mut self, port: u16, value: u8) {
            self.0.vga_write(port, value)
        }
    }
    let inner = qemu_vga();
    let memory = inner.memory;
    let dispi = ::bochs::Dispi { registers: Stubborn(inner.registers), memory };
    let mut device = Bochs::new(dispi);
    let now = device.now();
    let mut kms = Kms::new(device, now.clone());
    assert_eq!(kms.apply(Bochs::<Stubborn>::screen(2560, 1440)), Err(NotSet::Failed { why: Failed("the device did not take it"), restored: true }));
    assert_eq!(kms.current(), &now);
    assert_eq!(kms.backend_mut().dispi.current().map(|m| (m.width, m.height)), Some((1024, 768)));
}

/// A virtio GPU's control queue as the backend sees it: SET_SCANOUTs
/// recorded; a resource shown on the scanouts in `refuse` refused (as a
/// host refuses a rectangle it cannot show), turning one off never.
#[derive(Default)]
struct ControlQueue {
    sent: Vec<(u32, u32, virtio::gpu::Rect)>,
    refuse: Vec<u32>,
    /// Scanouts whose "off" is refused too.
    refuse_off: Vec<u32>,
    /// What each scanout shows, as the device has it: (resource, rect).
    showing: Vec<(u32, u32, virtio::gpu::Rect)>,
}

impl virtio_gpu::Scanouts for ControlQueue {
    fn set_scanout(&mut self, scanout: u32, resource: u32, rect: virtio::gpu::Rect) -> bool {
        self.sent.push((scanout, resource, rect));
        let taken = if resource == 0 { !self.refuse_off.contains(&scanout) } else { !self.refuse.contains(&scanout) };
        if taken {
            self.showing.retain(|&(s, _, _)| s != scanout);
            if resource != 0 {
                self.showing.push((scanout, resource, rect));
                self.showing.sort_by_key(|&(s, _, _)| s);
            }
        }
        taken
    }
}

fn rect(x: u32, y: u32, width: u32, height: u32) -> virtio::gpu::Rect {
    virtio::gpu::Rect { x, y, width, height }
}

#[test]
fn a_virtio_gpus_scanouts_are_set_through_the_common_layer() {
    use self::virtio_gpu::{Screen, VirtioGpu};
    let mut device = VirtioGpu::new(ControlQueue::default(), 2);
    assert_eq!((device.resources().connectors.len(), device.resources().crtcs.len()), (2, 2));
    // Two monitors side by side in one 3840x1080 resource (K232's layout).
    let screen = Screen { resource: 2, width: 3840, height: 1080 };
    device.set_screen(screen);
    let both = device.layout(screen, &[(0, rect(0, 0, 1920, 1080)), (1, rect(1920, 0, 1920, 1080))]).unwrap();
    // The second one's framebuffer starts 1920 pixels in, the resource's
    // row apart.
    assert_eq!(both.crtcs[1].framebuffer, Some(Framebuffer { memory: 2, address: 1920 * 4, width: 1920, height: 1080, pitch: 3840 * 4, format: Format::Xrgb8888 }));
    let mut kms = Kms::new(device, State::off(2));
    assert_eq!(kms.apply(both.clone()), Ok(()));
    assert_eq!(kms.backend().device.sent, [(0, 2, rect(0, 0, 1920, 1080)), (1, 2, rect(1920, 0, 1920, 1080))]);
    assert_eq!(kms.backend().shown(kms.current()), [(0, rect(0, 0, 1920, 1080), 2), (1, rect(1920, 0, 1920, 1080), 2)]);
    // The second monitor taken away: only it is turned off - resource 0,
    // an empty rectangle - before anything else.
    kms.backend_mut().device.sent.clear();
    let one = kms.backend().layout(screen, &[(0, rect(0, 0, 1920, 1080))]).unwrap();
    assert_eq!(kms.apply(one), Ok(()));
    assert_eq!(kms.backend().device.sent, [(1, 0, rect(0, 0, 0, 0))]);
    // Off altogether (the screen off, K244), and on again.
    kms.backend_mut().device.sent.clear();
    assert_eq!(kms.apply(State::off(2)), Ok(()));
    assert_eq!(kms.apply(both), Ok(()));
    assert_eq!(kms.backend().device.sent, [(0, 0, rect(0, 0, 0, 0)), (0, 2, rect(0, 0, 1920, 1080)), (1, 2, rect(1920, 0, 1920, 1080))]);
}

#[test]
fn a_virtio_gpu_refuses_what_its_resource_cannot_show() {
    use self::virtio_gpu::{Screen, VirtioGpu};
    let refused = |kms: &mut Kms<VirtioGpu<ControlQueue>>, state: State| {
        kms.backend_mut().device.sent.clear();
        let why = match kms.apply(state) {
            Err(NotSet::Refused(why)) => why.why(),
            other => panic!("not refused: {other:?}"),
        };
        assert!(kms.backend().device.sent.is_empty(), "a refusal sent {:?}", kms.backend().device.sent);
        why
    };
    let screen = Screen { resource: 1, width: 1280, height: 800 };
    let mut kms = Kms::new(VirtioGpu::new(ControlQueue::default(), 1), State::off(1));
    // No resource known yet: nothing can be shown (but off is fine).
    let full = kms.backend().layout(screen, &[(0, rect(0, 0, 1280, 800))]).unwrap();
    assert_eq!(refused(&mut kms, full.clone()), "no screen resource to show");
    assert_eq!(kms.apply(State::off(1)), Ok(()));
    kms.backend_mut().set_screen(screen);
    // Past the resource's right edge, or its bottom.
    for bad in [rect(1, 0, 1280, 800), rect(0, 1, 1280, 800)] {
        let state = kms.backend().layout(screen, &[(0, bad)]).unwrap();
        assert_eq!(refused(&mut kms, state), "a scanout's rectangle is not inside the screen's resource", "{bad:?}");
    }
    // A pitch that is not the resource's, a mode not the rectangle's size.
    let mut pitch = full.clone();
    pitch.crtcs[0].framebuffer.as_mut().unwrap().pitch = 8192;
    assert_eq!(refused(&mut kms, pitch), "a scanout's rectangle is not inside the screen's resource");
    let mut scaled = full.clone();
    scaled.crtcs[0].mode = Some(Mode::sized(1024, 768));
    assert_eq!(refused(&mut kms, scaled), "a scanout's rectangle is not inside the screen's resource");
    // A scanout it does not have; a timed mode (the host has no clock).
    assert_eq!(kms.backend().layout(screen, &[(3, rect(0, 0, 640, 480))]), Err(Refused::NoSuchPart));
    let mut timed = full.clone();
    timed.crtcs[0].mode = Some(M1080);
    assert_eq!(refused(&mut kms, timed), Refused::BadMode.why());
    // The monitor's sizes are listed, but any size is still taken.
    kms.backend_mut().set_modes(0, &[(1280, 800), (1024, 768)]);
    assert_eq!(kms.resources().connectors[0].modes, [Mode::sized(1280, 800), Mode::sized(1024, 768)]);
    let small = kms.backend().layout(screen, &[(0, rect(0, 0, 640, 480))]).unwrap();
    assert_eq!(kms.apply(small), Ok(()));
    assert!(!kms.backend().can_flip());
}

#[test]
fn a_scanout_the_device_refuses_leaves_the_old_layout() {
    use self::virtio_gpu::{Screen, VirtioGpu};
    let screen = Screen { resource: 2, width: 2048, height: 768 };
    let mut device = VirtioGpu::new(ControlQueue::default(), 2);
    device.set_screen(screen);
    let one = device.layout(screen, &[(0, rect(0, 0, 1024, 768))]).unwrap();
    let mut kms = Kms::new(device, State::off(2));
    assert_eq!(kms.apply(one.clone()), Ok(()));
    kms.backend_mut().device.refuse = vec![1];
    kms.backend_mut().device.sent.clear();
    let two = kms.backend().layout(screen, &[(0, rect(0, 0, 1024, 768)), (1, rect(1024, 0, 1024, 768))]).unwrap();
    assert_eq!(kms.apply(two), Err(NotSet::Failed { why: Failed("an output refused its part of the screen"), restored: true }));
    // Scanout 1 tried, then turned off again: the old layout, one screen.
    assert_eq!(kms.backend().device.sent, [(1, 2, rect(1024, 0, 1024, 768)), (1, 0, rect(0, 0, 0, 0))]);
    assert_eq!(kms.current(), &one);
}

#[test]
fn a_new_resource_over_the_same_rectangles_is_set_and_restored() {
    use self::virtio_gpu::{Screen, VirtioGpu};
    // Scanout 0 shows resource 1's 1024x768; the same rectangle of
    // resource 2 is a change (before the review the commit compared the
    // rectangles alone and sent nothing).
    let (old, new) = (Screen { resource: 1, width: 1024, height: 768 }, Screen { resource: 2, width: 2048, height: 768 });
    let mut device = VirtioGpu::new(ControlQueue::default(), 2);
    device.set_screen(old);
    device.set_screen(new);
    let before = device.layout(old, &[(0, rect(0, 0, 1024, 768))]).unwrap();
    let after = device.layout(new, &[(0, rect(0, 0, 1024, 768))]).unwrap();
    let mut kms = Kms::new(device, before.clone());
    assert_eq!(kms.apply(after.clone()), Ok(()));
    assert_eq!(kms.backend().device.sent, [(0, 2, rect(0, 0, 1024, 768))]);
    assert_eq!(kms.backend().shown(kms.current()), [(0, rect(0, 0, 1024, 768), 2)]);
    // Back to resource 1 and two scanouts on resource 2, scanout 1
    // refused: the restore sets resource 1 on scanout 0 again.
    kms.backend_mut().device.sent.clear();
    assert_eq!(kms.apply(before.clone()), Ok(()));
    kms.backend_mut().device.refuse = vec![1];
    let both = kms.backend().layout(new, &[(0, rect(0, 0, 1024, 768)), (1, rect(1024, 0, 1024, 768))]).unwrap();
    assert_eq!(kms.apply(both), Err(NotSet::Failed { why: Failed("an output refused its part of the screen"), restored: true }));
    assert_eq!(kms.backend().device.showing, [(0, 1, rect(0, 0, 1024, 768))]);
    assert_eq!(kms.current(), &before);
}

#[test]
fn a_restore_goes_on_past_a_refused_scanout() {
    use self::virtio_gpu::{Screen, VirtioGpu};
    // Scanouts 0 and 1 shown; the new layout keeps only scanout 0, moved,
    // and the device refuses to turn scanout 1 off. The commit goes on to
    // scanout 0 all the same (before the review it stopped at the first
    // refusal), and the restore puts both back.
    let screen = Screen { resource: 3, width: 2048, height: 768 };
    let mut device = VirtioGpu::new(ControlQueue::default(), 2);
    device.set_screen(screen);
    let two = device.layout(screen, &[(0, rect(0, 0, 1024, 768)), (1, rect(1024, 0, 1024, 768))]).unwrap();
    let mut kms = Kms::new(device, State::off(2));
    assert_eq!(kms.apply(two.clone()), Ok(()));
    kms.backend_mut().device.refuse_off = vec![1];
    kms.backend_mut().device.sent.clear();
    let moved = kms.backend().layout(screen, &[(0, rect(512, 0, 1024, 768))]).unwrap();
    let result = kms.apply(moved);
    assert_eq!(result, Err(NotSet::Failed { why: Failed("a scanout would not go off"), restored: true }));
    // Sent: 1 off (refused), 0 moved; then the restore: 0 back. Scanout 1
    // never went off, so the device shows the old layout again.
    assert_eq!(kms.backend().device.sent, [(1, 0, rect(0, 0, 0, 0)), (0, 3, rect(512, 0, 1024, 768)), (0, 3, rect(0, 0, 1024, 768)), (1, 3, rect(1024, 0, 1024, 768))]);
    assert_eq!(kms.backend().device.showing, [(0, 3, rect(0, 0, 1024, 768)), (1, 3, rect(1024, 0, 1024, 768))]);
    assert_eq!(kms.current(), &two);
}
