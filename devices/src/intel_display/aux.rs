//! DisplayPort's AUX channel: the sideband a source reads a sink's
//! capabilities (DPCD), trains the link and reads the EDID over (VESA
//! DisplayPort 1.2, "AUX CH"; Intel's side: Vol 2c DDI_AUX_CTL and
//! DDI_AUX_DATA, Vol 12 "DisplayPort AUX Channel").
//!
//! A request is at most 20 bytes - a command and a 20-bit address in the
//! first three, the length less one in the fourth, up to 16 bytes of data
//! - written into the five data registers (big-endian: the first byte in
//! a register's top byte), then sent by setting SEND_BUSY with the size;
//! the controller clears SEND_BUSY when the sink's reply is in the same
//! registers. The reply's first byte says ACK, NACK or DEFER (try again).
//!
//! Then link training (DP 1.2, "Link Training"): the sink is told the
//! rate and lanes, the source sends training pattern 1 until every lane
//! has its clock (CR_DONE), raising the voltage swing and pre-emphasis the
//! sink asks for; then pattern 2 until every lane is equalized, its
//! symbols locked and the lanes aligned. The swing and pre-emphasis are
//! chosen on Intel's side by which DDI_BUF_TRANS entry DDI_BUF_CTL
//! selects (`level_entry`).

use super::regs::{self, aux};
use super::{wait_for, Registers};

/// DPCD addresses (DP 1.2, "DPCD Field Address Mapping").
pub mod dpcd {
    pub const REVISION: u32 = 0x000;
    pub const MAX_LINK_RATE: u32 = 0x001;
    /// Lanes in 4:0; bit 7, enhanced framing.
    pub const MAX_LANE_COUNT: u32 = 0x002;
    pub const ENHANCED_FRAMING: u8 = 1 << 7;
    /// MAX_LANE_COUNT's bit 6: the sink takes training pattern 3 (DP 1.2).
    pub const TPS3_SUPPORTED: u8 = 1 << 6;
    /// TRAINING_AUX_RD_INTERVAL (6:0): how long the source waits before
    /// it reads the lanes' status in training - 0 the default (100 us in
    /// clock recovery, 400 us in equalization), else 4 ms times it (DP
    /// 1.2, values 1-4). From DP 1.4 it is equalization's alone.
    pub const TRAINING_AUX_RD_INTERVAL: u32 = 0x00E;
    /// DPCD revision 1.4: its clock recovery waits 100 us whatever the
    /// interval says, and tries at most 10 times.
    pub const REVISION_1_4: u8 = 0x14;
    /// DPCD revision 1.2: training pattern 3 is defined from it.
    pub const REVISION_1_2: u8 = 0x12;
    /// SUPPORTED_LINK_RATES (eDP 1.4): eight u16 rates, 200 kHz units, 0
    /// for none - read where MAX_LINK_RATE is 0; the rate then chosen by
    /// its index in LINK_RATE_SET, LINK_BW_SET left 0.
    pub const SUPPORTED_LINK_RATES: u32 = 0x010;
    pub const LINK_RATE_SET: u32 = 0x115;
    pub const LINK_BW_SET: u32 = 0x100;
    pub const LANE_COUNT_SET: u32 = 0x101;
    pub const TRAINING_PATTERN_SET: u32 = 0x102;
    /// Pattern 1 or 2, scrambling off (bit 5).
    pub const PATTERN_1: u8 = 0x21;
    pub const PATTERN_2: u8 = 0x22;
    /// Pattern 3, scrambling off (as i915 sends TPS2 and TPS3).
    pub const PATTERN_3: u8 = 0x23;
    pub const PATTERN_OFF: u8 = 0x00;
    pub const TRAINING_LANE0_SET: u32 = 0x103;
    pub const LANE0_1_STATUS: u32 = 0x202;
    pub const LANE_ALIGN_STATUS: u32 = 0x204;
    pub const ADJUST_REQUEST_LANE0_1: u32 = 0x206;
    pub const SET_POWER: u32 = 0x600;
    pub const POWER_D0: u8 = 1;
    /// A lane's status nibble.
    pub const CR_DONE: u8 = 1 << 0;
    pub const CHANNEL_EQ_DONE: u8 = 1 << 1;
    pub const SYMBOL_LOCKED: u8 = 1 << 2;
    pub const INTERLANE_ALIGN_DONE: u8 = 1 << 0;
    /// TRAINING_LANEx_SET: the swing in 1:0, "max reached" 2; the
    /// pre-emphasis in 4:3, "max reached" 5.
    pub const MAX_SWING_REACHED: u8 = 1 << 2;
    pub const MAX_PRE_EMPHASIS_REACHED: u8 = 1 << 5;
}

/// Request commands (the first byte's high nibble).
const NATIVE_WRITE: u8 = 0x8;
const NATIVE_READ: u8 = 0x9;
const I2C_WRITE: u8 = 0x0;
const I2C_READ: u8 = 0x1;
/// I2C-over-AUX's "middle of transaction": no STOP after this request.
const I2C_MOT: u8 = 0x4;

/// Reply codes, bits 5:4 for native, 7:6 for I2C.
const REPLY_DEFER: u8 = 0b10;
const REPLY_NACK: u8 = 0b01;

/// How many times a deferred or timed-out request is sent again (DP's
/// minimum is 7 for DEFER).
const TRIES: usize = 7;
/// How long a transaction may take: the controller's own timeout is
/// 1600 us.
const WAIT_US: u64 = 10_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// No sink answered, or it kept deferring.
    NoReply,
    /// It refused the request.
    Nack,
    /// A reply too short for what was asked.
    Short,
}

/// One AUX transaction on DDI `port`'s channel: `request` sent, the reply
/// into `reply`; its length.
fn transfer<R: Registers>(r: &mut R, port: u8, request: &[u8], reply: &mut [u8; 20]) -> Result<usize, Error> {
    let ctl = regs::aux_ctl(port);
    // Not left busy by someone else (the firmware's last transaction).
    if !wait_for(r, ctl, aux::SEND_BUSY, 0, WAIT_US) {
        return Err(Error::NoReply);
    }
    for (word, chunk) in request.chunks(4).enumerate() {
        let mut bytes = [0u8; 4];
        bytes[..chunk.len()].copy_from_slice(chunk);
        r.write(regs::aux_data(port, word), u32::from_be_bytes(bytes));
    }
    r.write(ctl, aux::SEND_BUSY | aux::CLEAR | aux::TIMEOUT_1600US | aux::size(request.len()) | aux::SYNC_PULSES_32);
    if !wait_for(r, ctl, aux::SEND_BUSY, 0, WAIT_US) {
        return Err(Error::NoReply);
    }
    let status = r.read(ctl);
    // The status bits are cleared by writing them back.
    r.write(ctl, status | aux::CLEAR);
    if status & (aux::TIMEOUT | aux::RECEIVE_ERROR) != 0 || status & aux::DONE == 0 {
        return Err(Error::NoReply);
    }
    let length = aux::size_of(status).min(20);
    for word in 0..length.div_ceil(4) {
        let bytes = r.read(regs::aux_data(port, word)).to_be_bytes();
        for (k, byte) in bytes.iter().enumerate() {
            if 4 * word + k < length {
                reply[4 * word + k] = *byte;
            }
        }
    }
    if length == 0 {
        return Err(Error::Short);
    }
    Ok(length)
}

/// A request sent until it is neither deferred nor lost; the reply's data
/// (after its first byte) into `data`, its length.
fn request<R: Registers>(r: &mut R, port: u8, command: u8, address: u32, data: &[u8], read: usize, into: &mut [u8]) -> Result<usize, Error> {
    let mut message = [0u8; 20];
    message[0] = command << 4 | (address >> 16) as u8 & 0xF;
    message[1] = (address >> 8) as u8;
    message[2] = address as u8;
    let length = if read > 0 { read } else { data.len() };
    let mut size = 3;
    // An I2C address-only request (no data) has no length byte.
    if length > 0 {
        message[3] = (length - 1) as u8;
        size = 4;
    }
    message[size..size + data.len()].copy_from_slice(data);
    size += data.len();
    let i2c = command & 0x8 == 0;
    for _ in 0..TRIES {
        let mut reply = [0u8; 20];
        let got = match transfer(r, port, &message[..size], &mut reply) {
            Ok(got) => got,
            Err(Error::NoReply) => {
                r.delay_us(400);
                continue;
            }
            Err(other) => return Err(other),
        };
        let code = if i2c { reply[0] >> 6 & 3 } else { reply[0] >> 4 & 3 };
        // A native reply's code is all an I2C one has too, in 5:4.
        let native = reply[0] >> 4 & 3;
        if code == REPLY_DEFER || native == REPLY_DEFER {
            r.delay_us(400);
            continue;
        }
        if code == REPLY_NACK || native == REPLY_NACK {
            return Err(Error::Nack);
        }
        let payload = got - 1;
        if payload < read {
            return Err(Error::Short);
        }
        into[..read].copy_from_slice(&reply[1..1 + read]);
        return Ok(payload);
    }
    Err(Error::NoReply)
}

/// Reads `out.len()` (at most 16) DPCD bytes from `address`.
pub fn read<R: Registers>(r: &mut R, port: u8, address: u32, out: &mut [u8]) -> Result<(), Error> {
    let n = out.len().min(16);
    request(r, port, NATIVE_READ, address, &[], n, &mut out[..n]).map(|_| ())
}

/// Writes `data` (at most 16 bytes) to the DPCD at `address`.
pub fn write<R: Registers>(r: &mut R, port: u8, address: u32, data: &[u8]) -> Result<(), Error> {
    request(r, port, NATIVE_WRITE, address, &data[..data.len().min(16)], 0, &mut []).map(|_| ())
}

/// The EDID over I2C-over-AUX (DP's "I2C over AUX"): the offset written
/// to 0x50, then 16 bytes at a time read, each request but the last
/// "middle of transaction", then an address-only read to end it (STOP).
pub fn edid<R: Registers>(r: &mut R, port: u8) -> Option<([u8; 256], usize)> {
    let mut bytes = [0u8; 256];
    let address = u32::from(super::gmbus::EDID_ADDRESS);
    request(r, port, I2C_WRITE | I2C_MOT, address, &[0], 0, &mut []).ok()?;
    let mut have = 0;
    let mut want = 128;
    while have < want {
        request(r, port, I2C_READ | I2C_MOT, address, &[], 16, &mut bytes[have..have + 16]).ok()?;
        have += 16;
        if have == 128 && bytes[126] != 0 {
            want = 256;
        }
    }
    let _ = request(r, port, I2C_READ, address, &[], 0, &mut []);
    Some((bytes, want))
}

/// A sink's link: what it says it can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sink {
    pub revision: u8,
    pub max_bw_code: u8,
    pub max_lanes: u8,
    pub enhanced_framing: bool,
    /// TRAINING_AUX_RD_INTERVAL's value (k217-kms-2's review): 0-4.
    pub aux_rd_interval: u8,
    /// It takes training pattern 3 for equalization (DPCD 0x002 bit 6,
    /// from DPCD 1.2).
    pub tps3: bool,
    /// An eDP 1.4 panel's rate table (MAX_LINK_RATE 0): the index in it
    /// of RBR, HBR and HBR2 (`pll::RATES`' order), where it lists them.
    /// None: the rate is set by its code (LINK_BW_SET).
    pub rate_index: Option<[Option<u8>; 3]>,
}

impl Sink {
    /// Whether this sink takes the rate of `pll::RATES` whose code is
    /// `bw_code`: one at most its MAX_LINK_RATE (a code past HBR2's -
    /// HBR3's 0x1E - takes every one), or one its rate table lists.
    pub fn takes(&self, bw_code: u8) -> bool {
        match self.rate_index {
            Some(index) => RATE_CODES.iter().zip(index).any(|(&code, i)| code == bw_code && i.is_some()),
            None => bw_code <= self.max_bw_code,
        }
    }
}

/// `pll::RATES`' codes, in its order: RBR, HBR, HBR2.
const RATE_CODES: [u8; 3] = [0x06, 0x0A, 0x14];

impl Sink {
    /// How long clock recovery waits before reading the lanes' status
    /// (DP 1.2, "Link Training"; Linux's drm_dp_helper does the same):
    /// 100 us from DPCD 1.4 or with no interval, else 4 ms times it.
    pub fn clock_recovery_us(&self) -> u32 {
        if self.revision >= dpcd::REVISION_1_4 || self.aux_rd_interval == 0 {
            100
        } else {
            4_000 * u32::from(self.aux_rd_interval)
        }
    }

    /// How long equalization waits: 400 us with no interval, else 4 ms
    /// times it.
    pub fn equalization_us(&self) -> u32 {
        match self.aux_rd_interval {
            0 => 400,
            n => 4_000 * u32::from(n),
        }
    }

    /// The most clock recovery tries in all, whatever the swing does:
    /// DP 1.4's 10; before it, 80 - every swing and pre-emphasis level
    /// (4 x 4) tried 5 times, as Linux's i915 bounds it.
    pub fn clock_recovery_tries(&self) -> u32 {
        if self.revision >= dpcd::REVISION_1_4 {
            10
        } else {
            80
        }
    }
}

/// The sink's first DPCD bytes; None if nothing answers (no DP monitor).
pub fn sink<R: Registers>(r: &mut R, port: u8) -> Option<Sink> {
    let mut caps = [0u8; 15];
    read(r, port, dpcd::REVISION, &mut caps).ok()?;
    let lanes = caps[2] & 0x1F;
    if caps[0] == 0 || !matches!(lanes, 1 | 2 | 4) {
        return None;
    }
    // Values above 4 are reserved: the longest defined is used.
    let aux_rd_interval = (caps[dpcd::TRAINING_AUX_RD_INTERVAL as usize] & 0x7F).min(4);
    // No MAX_LINK_RATE: an eDP 1.4 panel's table of rates (k217-kms-2's
    // third review: it was taken for a sink of no rate at all). Of its
    // rates, those the source makes: 1.62, 2.7, 5.4 Gbps - 8100, 13500,
    // 27000 in 200 kHz units (the intermediate eDP rates are not made).
    let rate_index = if caps[1] == 0 {
        let mut table = [0u8; 16];
        read(r, port, dpcd::SUPPORTED_LINK_RATES, &mut table).ok()?;
        let mut index = [None; 3];
        for (i, pair) in table.chunks(2).enumerate() {
            let rate = u16::from_le_bytes([pair[0], pair[1]]);
            if let Some(k) = [8100u16, 13500, 27000].iter().position(|&r| r == rate) {
                index[k] = Some(i as u8);
            }
        }
        Some(index)
    } else {
        None
    };
    let tps3 = caps[0] >= dpcd::REVISION_1_2 && caps[2] & dpcd::TPS3_SUPPORTED != 0;
    Some(Sink { revision: caps[0], max_bw_code: caps[1], max_lanes: lanes, enhanced_framing: caps[2] & dpcd::ENHANCED_FRAMING != 0, aux_rd_interval, tps3, rate_index })
}

/// The DDI_BUF_TRANS entry for a swing and pre-emphasis level (Vol 12,
/// "DDI Buffer": generation 9's nine DisplayPort entries, 0-8, are swing
/// 0 with pre-emphasis 0-3, swing 1 with 0-2, swing 2 with 0-1; swing 3
/// is not among them - `MAX_SWING`). None for a combination past them.
pub fn level_entry(swing: u8, pre_emphasis: u8) -> Option<u8> {
    match (swing, pre_emphasis) {
        (0, p @ 0..=3) => Some(p),
        (1, p @ 0..=2) => Some(4 + p),
        (2, p @ 0..=1) => Some(7 + p),
        _ => None,
    }
}

/// The highest swing the entries have.
pub const MAX_SWING: u8 = 2;

/// What link training needs of the port: pattern and level changes on the
/// source's side, through the same registers.
pub trait Source<R> {
    /// Sends training pattern `pattern` (regs::tp::PATTERN_1/2/3).
    fn pattern(&mut self, r: &mut R, pattern: u32);
    /// Drives the lanes at DDI_BUF_TRANS entry `entry`.
    fn level(&mut self, r: &mut R, entry: u8);
    /// Whether its drive level is fixed (k217-kms-2: a generation 11-12
    /// combo PHY keeps the firmware's swing, its tables not written here):
    /// then the sink is told level 0 and that both maximums are reached,
    /// so it asks for nothing the source cannot do.
    fn fixed(&self) -> bool {
        false
    }
}

/// Why training failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrainingFailed {
    Aux(Error),
    ClockRecovery,
    Equalization,
}

/// Trains `lanes` lanes at `bw_code` on DDI `port` (DP 1.2's procedure,
/// with the bounds Linux's i915 keeps): the levels the sink asks for are
/// taken while the pattern runs. The sink is told to stop training at
/// the end only by `finish`.
///
/// Clock recovery ends, failed, at the first of: the same swing driven 5
/// times; a status read after the source has driven its maximum swing
/// (it has nothing more to give); `Sink::clock_recovery_tries` reads in
/// all (k217-kms-2's review: a sink alternating its swing requests,
/// 1, 0, 1 ..., kept the count of "the same swing" from ever reaching 5
/// and looped forever). Each status is read after the sink's
/// TRAINING_AUX_RD_INTERVAL.
pub fn train<R: Registers, S: Source<R>>(r: &mut R, source: &mut S, port: u8, sink: &Sink, bw_code: u8, lanes: u8) -> Result<(), TrainingFailed> {
    let aux = TrainingFailed::Aux;
    let enhanced = sink.enhanced_framing;
    write(r, port, dpcd::SET_POWER, &[dpcd::POWER_D0]).map_err(aux)?;
    let lane_count = lanes | if enhanced { dpcd::ENHANCED_FRAMING } else { 0 };
    // A rate table's sink: LINK_BW_SET 0, the rate by its index.
    let index = sink.rate_index.and_then(|index| RATE_CODES.iter().zip(index).find(|&(&code, _)| code == bw_code).and_then(|(_, i)| i));
    match (sink.rate_index, index) {
        (None, _) => write(r, port, dpcd::LINK_BW_SET, &[bw_code, lane_count]).map_err(aux)?,
        (Some(_), Some(i)) => {
            write(r, port, dpcd::LINK_BW_SET, &[0, lane_count]).map_err(aux)?;
            write(r, port, dpcd::LINK_RATE_SET, &[i]).map_err(aux)?;
        }
        (Some(_), None) => return Err(TrainingFailed::ClockRecovery),
    }
    let (mut swing, mut emphasis) = (0u8, 0u8);
    let max = if source.fixed() { 0 } else { MAX_SWING };
    source.pattern(r, regs::tp::PATTERN_1);
    set_levels(r, source, port, lanes, swing, emphasis, Some(dpcd::PATTERN_1)).map_err(aux)?;
    // The first setting is the first try at its swing.
    let mut same = 1;
    let mut max_reached = false;
    let mut recovered = false;
    for _ in 0..sink.clock_recovery_tries() {
        r.delay_us(sink.clock_recovery_us());
        let status = lane_status(r, port).map_err(aux)?;
        if (0..lanes).all(|lane| nibble(&status, lane) & dpcd::CR_DONE != 0) {
            recovered = true;
            break;
        }
        if same == 5 || max_reached {
            break;
        }
        let (want_swing, want_emphasis) = adjust(r, port, lanes).map_err(aux)?;
        // The swing that will be driven, not the one asked for: a request
        // past the source's maximum is clamped to the same swing each time.
        let (next_swing, next_emphasis) = clamp(want_swing, want_emphasis, max);
        same = if next_swing == swing { same + 1 } else { 1 };
        (swing, emphasis) = (next_swing, next_emphasis);
        set_levels(r, source, port, lanes, swing, emphasis, None).map_err(aux)?;
        max_reached = swing == max;
    }
    if !recovered {
        return Err(TrainingFailed::ClockRecovery);
    }
    // Channel equalization, up to 5 tries: on pattern 3 where the sink
    // takes it (i915's intel_dp_training_pattern: every source here can
    // send it; DP 1.2 asks for it at HBR2, and an HBR2 sink may lock only
    // to it - k217-kms-2's second review), else pattern 2.
    let (pattern, told) = if sink.tps3 { (regs::tp::PATTERN_3, dpcd::PATTERN_3) } else { (regs::tp::PATTERN_2, dpcd::PATTERN_2) };
    source.pattern(r, pattern);
    write(r, port, dpcd::TRAINING_PATTERN_SET, &[told]).map_err(aux)?;
    for _ in 0..5 {
        r.delay_us(sink.equalization_us());
        let status = lane_status(r, port).map_err(aux)?;
        let done = dpcd::CR_DONE | dpcd::CHANNEL_EQ_DONE | dpcd::SYMBOL_LOCKED;
        if (0..lanes).all(|lane| nibble(&status, lane) & done == done) && status[2] & dpcd::INTERLANE_ALIGN_DONE != 0 {
            return Ok(());
        }
        let (want_swing, want_emphasis) = adjust(r, port, lanes).map_err(aux)?;
        (swing, emphasis) = clamp(want_swing, want_emphasis, max);
        set_levels(r, source, port, lanes, swing, emphasis, None).map_err(aux)?;
    }
    Err(TrainingFailed::Equalization)
}

/// Training over: the sink told so.
pub fn finish<R: Registers>(r: &mut R, port: u8) -> Result<(), Error> {
    write(r, port, dpcd::TRAINING_PATTERN_SET, &[dpcd::PATTERN_OFF])
}

/// The levels to a combination the table has: the pre-emphasis lowered
/// until it does.
fn clamp(swing: u8, mut emphasis: u8, max: u8) -> (u8, u8) {
    let swing = swing.min(max);
    if max == 0 {
        return (0, 0);
    }
    while level_entry(swing, emphasis).is_none() && emphasis > 0 {
        emphasis -= 1;
    }
    (swing, emphasis)
}

/// The source to `swing`/`emphasis`, and the sink told it (with the
/// pattern first, when given, in the same write - DP's TRAINING_PATTERN_SET
/// and TRAINING_LANEx_SET are consecutive).
fn set_levels<R: Registers, S: Source<R>>(r: &mut R, source: &mut S, port: u8, lanes: u8, swing: u8, emphasis: u8, pattern: Option<u8>) -> Result<(), Error> {
    source.level(r, level_entry(swing, emphasis).unwrap_or(0));
    let mut lane = swing | emphasis << 3;
    if swing == MAX_SWING || source.fixed() {
        lane |= dpcd::MAX_SWING_REACHED;
    }
    if level_entry(swing, emphasis + 1).is_none() || source.fixed() {
        lane |= dpcd::MAX_PRE_EMPHASIS_REACHED;
    }
    let mut bytes = [0u8; 5];
    let mut n = 0;
    if let Some(pattern) = pattern {
        bytes[0] = pattern;
        n = 1;
    }
    for _ in 0..lanes {
        bytes[n] = lane;
        n += 1;
    }
    let address = if pattern.is_some() { dpcd::TRAINING_PATTERN_SET } else { dpcd::TRAINING_LANE0_SET };
    write(r, port, address, &bytes[..n])
}

/// LANE0_1_STATUS, LANE2_3_STATUS and LANE_ALIGN_STATUS_UPDATED.
fn lane_status<R: Registers>(r: &mut R, port: u8) -> Result<[u8; 3], Error> {
    let mut status = [0u8; 3];
    read(r, port, dpcd::LANE0_1_STATUS, &mut status)?;
    Ok(status)
}

/// A lane's 4-bit field in two bytes of two lanes each.
fn nibble(bytes: &[u8], lane: u8) -> u8 {
    bytes[usize::from(lane / 2)] >> (4 * (lane % 2)) & 0xF
}

/// The highest swing and pre-emphasis any lane asks for (ADJUST_REQUEST:
/// a lane's swing in its nibble's 1:0, pre-emphasis 3:2) - every lane
/// driven alike.
fn adjust<R: Registers>(r: &mut R, port: u8, lanes: u8) -> Result<(u8, u8), Error> {
    let mut asked = [0u8; 2];
    read(r, port, dpcd::ADJUST_REQUEST_LANE0_1, &mut asked)?;
    let (mut swing, mut emphasis) = (0, 0);
    for lane in 0..lanes {
        let n = nibble(&asked, lane);
        swing = swing.max(n & 3);
        emphasis = emphasis.max(n >> 2 & 3);
    }
    Ok((swing, emphasis))
}
