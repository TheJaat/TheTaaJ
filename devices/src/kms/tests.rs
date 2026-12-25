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
    Framebuffer { address, width: 1920, height: 1080, pitch: 7680, format: Format::Xrgb8888 }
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
