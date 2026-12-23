//! HID report descriptors (HID 1.11, section 6.2.2) and the reports they
//! describe.
//!
//! A descriptor is a list of items - a prefix byte (tag, type, size) and
//! 0, 1, 2 or 4 bytes of data. Global items (usage page, logical
//! minimum and maximum, report size, count and ID) hold until changed;
//! local ones (usages) only until the next main item; main items (Input,
//! Output, Feature, Collection, End Collection) make the fields. Each
//! Input, Output or Feature item is `count` fields of `size` bits, laid
//! one after another in the report with that ID.
//!
//! `Descriptor::parse` reads one into a table of fields - each with its
//! usage, place in its report, size, range and the collections it is in
//! - and `Field::value` takes a value out of a report. `touchpad` and
//! `pointer` are what a driver of a touchpad or a mouse asks of it.

/// A usage: its page in the high 16 bits, its ID in the low.
pub type Usage = u32;

pub const fn usage(page: u16, id: u16) -> Usage {
    (page as u32) << 16 | id as u32
}

pub const GENERIC_DESKTOP: u16 = 0x01;
pub const BUTTON: u16 = 0x09;
pub const DIGITIZER: u16 = 0x0D;

pub const MOUSE: Usage = usage(GENERIC_DESKTOP, 0x02);
pub const KEYBOARD: Usage = usage(GENERIC_DESKTOP, 0x06);
pub const X: Usage = usage(GENERIC_DESKTOP, 0x30);
pub const Y: Usage = usage(GENERIC_DESKTOP, 0x31);
pub const WHEEL: Usage = usage(GENERIC_DESKTOP, 0x38);
pub const TOUCH_SCREEN: Usage = usage(DIGITIZER, 0x04);
pub const TOUCH_PAD: Usage = usage(DIGITIZER, 0x05);
pub const FINGER: Usage = usage(DIGITIZER, 0x22);
pub const TIP_SWITCH: Usage = usage(DIGITIZER, 0x42);
pub const CONTACT_ID: Usage = usage(DIGITIZER, 0x51);
pub const CONTACT_COUNT: Usage = usage(DIGITIZER, 0x54);

/// The most fields one descriptor gives here: a five-finger touchpad has
/// about 40, a keyboard with media keys about 20.
pub const FIELDS_MAX: usize = 128;
/// The most collections (applications, fingers, ...).
pub const COLLECTIONS_MAX: usize = 32;
/// The longest descriptor read: a device's own words, so bounded. The
/// biggest real ones (a touchpad with its vendor reports) are under 1
/// KiB; USB asks for it in one control transfer of at most a page.
pub const DESCRIPTOR_MAX: usize = 4096;
/// The most collections open at once, and Push without Pop.
pub const DEPTH_MAX: usize = 16;
pub const PUSH_MAX: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Input,
    Output,
    Feature,
}

/// A field: one value (a variable item's) or one slot of an array
/// (whose value is a usage from `usage`..=`usage_max`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Field {
    pub kind: Kind,
    pub report_id: u8,
    /// Its first bit in the report, after the report ID's byte.
    pub bit: u32,
    pub size: u8,
    pub usage: Usage,
    /// An array's last usage; a variable's is `usage`.
    pub usage_max: Usage,
    pub variable: bool,
    pub relative: bool,
    pub constant: bool,
    pub logical_min: i32,
    pub logical_max: i32,
    /// The innermost collection it is in (an index into `collections`),
    /// and its application collection.
    pub collection: u8,
    pub application: u8,
}

impl Field {
    /// Its value in `report` (the report as the device sent it, the
    /// report ID's byte first if the descriptor has IDs): sign-extended
    /// when its range is signed. None if the report is too short.
    pub fn value(&self, report: &[u8], has_ids: bool) -> Option<i32> {
        let skip = if has_ids { 8 } else { 0 };
        let mut raw: u32 = 0;
        for n in 0..u32::from(self.size).min(32) {
            let at = skip + self.bit + n;
            let byte = *report.get((at / 8) as usize)?;
            raw |= u32::from((byte >> (at % 8)) & 1) << n;
        }
        if self.logical_min < 0 && self.size > 0 && self.size < 32 && raw & (1 << (self.size - 1)) != 0 {
            raw |= !0 << self.size;
        }
        Some(raw as i32)
    }
}

/// A collection: its usage, its type (0 physical, 1 application, 2
/// logical, ...), its parent's index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Collection {
    pub usage: Usage,
    pub kind: u8,
    pub parent: Option<u8>,
}

/// A descriptor read.
pub struct Descriptor {
    fields: [Field; FIELDS_MAX],
    count: usize,
    collections: [Collection; COLLECTIONS_MAX],
    collection_count: usize,
    /// Whether the reports begin with an ID byte.
    pub has_ids: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// An item cut short at its end.
    Truncated,
    /// More fields or collections than fit here.
    TooBig,
    /// End Collection with none open, or Pop with nothing pushed.
    Unbalanced,
    /// Report Size of more than 32 bits.
    FieldTooWide,
}

#[derive(Clone, Copy, Default)]
struct Globals {
    page: u16,
    logical_min: i32,
    logical_max: i32,
    size: u32,
    count: u32,
    report_id: u8,
}

/// A long item's prefix, which no device this reads uses: skipped.
const LONG_ITEM: u8 = 0xFE;

impl Descriptor {
    /// Reads a descriptor. Everything in it is the device's say, so it
    /// is bounded: `DESCRIPTOR_MAX` bytes (so at most that many items),
    /// `FIELDS_MAX` fields, `COLLECTIONS_MAX` collections, `DEPTH_MAX`
    /// open at once, `PUSH_MAX` pushes - past any, `Error::TooBig`.
    pub fn parse(bytes: &[u8]) -> Result<Descriptor, Error> {
        if bytes.len() > DESCRIPTOR_MAX {
            return Err(Error::TooBig);
        }
        let blank = Field {
            kind: Kind::Input,
            report_id: 0,
            bit: 0,
            size: 0,
            usage: 0,
            usage_max: 0,
            variable: false,
            relative: false,
            constant: true,
            logical_min: 0,
            logical_max: 0,
            collection: 0,
            application: 0,
        };
        let mut d = Descriptor {
            fields: [blank; FIELDS_MAX],
            count: 0,
            collections: [Collection { usage: 0, kind: 0, parent: None }; COLLECTIONS_MAX],
            collection_count: 0,
            has_ids: false,
        };
        let mut globals = Globals::default();
        let mut stack = [Globals::default(); PUSH_MAX];
        let mut pushed = 0;
        // Local items: usages (up to 16), a usage range.
        let mut usages = [0 as Usage; 16];
        let mut usage_count = 0;
        let mut range: (Option<Usage>, Option<Usage>) = (None, None);
        let mut open = [0u8; DEPTH_MAX];
        let mut depth = 0;
        // Where the next field of each kind goes, per report ID (IDs are
        // a byte; reports are kept apart by ID).
        let mut offsets = [[0u32; 3]; 256];

        let mut at = 0;
        while at < bytes.len() {
            let prefix = bytes[at];
            if prefix == LONG_ITEM {
                let size = *bytes.get(at + 1).ok_or(Error::Truncated)? as usize;
                // A long item's tag and data: past the end is the same
                // mistake as a short item's (the loop ends either way).
                if at + 3 + size > bytes.len() {
                    return Err(Error::Truncated);
                }
                at += 3 + size;
                continue;
            }
            let size = [0, 1, 2, 4][usize::from(prefix & 3)];
            let data = bytes.get(at + 1..at + 1 + size).ok_or(Error::Truncated)?;
            at += 1 + size;
            let unsigned = data.iter().rev().fold(0u32, |v, &b| v << 8 | u32::from(b));
            let signed = match size {
                1 => unsigned as u8 as i8 as i32,
                2 => unsigned as u16 as i16 as i32,
                _ => unsigned as i32,
            };
            // A usage of one or two bytes is on the current page; of four,
            // it names its page itself.
            let full = |page: u16| if size == 4 { unsigned } else { usage(page, unsigned as u16) };
            match (prefix >> 2) & 3 {
                // Main items.
                0 => {
                    match prefix >> 4 {
                        tag @ (0x8 | 0x9 | 0xB) => {
                            let kind = match tag {
                                0x8 => Kind::Input,
                                0x9 => Kind::Output,
                                _ => Kind::Feature,
                            };
                            if globals.size > 32 {
                                return Err(Error::FieldTooWide);
                            }
                            let variable = unsigned & 0x02 != 0;
                            let offset = &mut offsets[usize::from(globals.report_id)][kind as usize];
                            let collection = if depth > 0 { open[depth - 1] } else { 0 };
                            let application = (0..depth).map(|n| open[n]).find(|&c| d.collections[usize::from(c)].kind == 1).unwrap_or(collection);
                            for n in 0..globals.count {
                                let (first, last) = match (variable, range) {
                                    (true, (Some(min), Some(max))) => {
                                        // The device's numbers: a range
                                        // near the top must not overflow.
                                        let u = min.saturating_add(n).min(max);
                                        (u, u)
                                    }
                                    (true, _) if usage_count > 0 => {
                                        let u = usages[(n as usize).min(usage_count - 1)];
                                        (u, u)
                                    }
                                    (false, (Some(min), Some(max))) => (min, max),
                                    (false, _) if usage_count > 0 => (usages[0], usages[usage_count - 1]),
                                    _ => (0, 0),
                                };
                                if d.count == FIELDS_MAX {
                                    return Err(Error::TooBig);
                                }
                                d.fields[d.count] = Field {
                                    kind,
                                    report_id: globals.report_id,
                                    bit: *offset,
                                    size: globals.size as u8,
                                    usage: first,
                                    usage_max: last,
                                    variable,
                                    relative: unsigned & 0x04 != 0,
                                    constant: unsigned & 0x01 != 0,
                                    logical_min: globals.logical_min,
                                    logical_max: globals.logical_max,
                                    collection,
                                    application,
                                };
                                d.count += 1;
                                *offset += globals.size;
                            }
                        }
                        0xA => {
                            if d.collection_count == COLLECTIONS_MAX || depth == open.len() {
                                return Err(Error::TooBig);
                            }
                            let usage = if usage_count > 0 { usages[0] } else { range.0.unwrap_or(0) };
                            let parent = if depth > 0 { Some(open[depth - 1]) } else { None };
                            d.collections[d.collection_count] = Collection { usage, kind: unsigned as u8, parent };
                            open[depth] = d.collection_count as u8;
                            depth += 1;
                            d.collection_count += 1;
                        }
                        0xC => {
                            if depth == 0 {
                                return Err(Error::Unbalanced);
                            }
                            depth -= 1;
                        }
                        _ => {}
                    }
                    usage_count = 0;
                    range = (None, None);
                }
                // Global items.
                1 => match prefix >> 4 {
                    0x0 => globals.page = unsigned as u16,
                    0x1 => globals.logical_min = signed,
                    // A maximum is read as unsigned when the minimum is not
                    // negative (0..255 in one byte is common).
                    0x2 => globals.logical_max = if globals.logical_min >= 0 { unsigned as i32 } else { signed },
                    0x7 => globals.size = unsigned,
                    0x8 => {
                        globals.report_id = unsigned as u8;
                        d.has_ids = true;
                    }
                    0x9 => globals.count = unsigned,
                    0xA => {
                        if pushed == stack.len() {
                            return Err(Error::TooBig);
                        }
                        stack[pushed] = globals;
                        pushed += 1;
                    }
                    0xB => {
                        if pushed == 0 {
                            return Err(Error::Unbalanced);
                        }
                        pushed -= 1;
                        globals = stack[pushed];
                    }
                    _ => {} // physical range, units: not needed here
                },
                // Local items.
                2 => match prefix >> 4 {
                    0x0 => {
                        if usage_count < usages.len() {
                            usages[usage_count] = full(globals.page);
                            usage_count += 1;
                        }
                    }
                    0x1 => range.0 = Some(full(globals.page)),
                    0x2 => range.1 = Some(full(globals.page)),
                    _ => {}
                },
                _ => {}
            }
        }
        if depth != 0 {
            return Err(Error::Unbalanced);
        }
        Ok(d)
    }

    pub fn fields(&self) -> &[Field] {
        &self.fields[..self.count]
    }

    pub fn collections(&self) -> &[Collection] {
        &self.collections[..self.collection_count]
    }

    /// The top-level applications: what the device is (a mouse, a
    /// keyboard, a touchpad, ...), in order.
    pub fn applications(&self) -> impl Iterator<Item = Usage> + '_ {
        self.collections().iter().filter(|c| c.kind == 1 && c.parent.is_none()).map(|c| c.usage)
    }

    /// The first input field with `usage`, in collection `within` (or
    /// anywhere, with None), in report `report_id`.
    pub fn input(&self, usage: Usage, report_id: u8, within: Option<u8>) -> Option<&Field> {
        self.fields().iter().find(|f| {
            f.kind == Kind::Input && f.variable && f.usage == usage && f.report_id == report_id && within.is_none_or(|c| f.collection == c)
        })
    }

    /// How long a report with this ID is, in bytes, without the ID.
    pub fn report_length(&self, kind: Kind, report_id: u8) -> usize {
        let bits = self.fields().iter().filter(|f| f.kind == kind && f.report_id == report_id).map(|f| f.bit + u32::from(f.size)).max().unwrap_or(0);
        bits.div_ceil(8) as usize
    }
}

/// A finger on a touchpad or touchscreen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Contact {
    pub id: i32,
    pub touching: bool,
    pub x: i32,
    pub y: i32,
}

/// A touchpad's report read: up to 5 fingers, the button, how many
/// fingers the report says are down (across several reports, on
/// "hybrid" touchpads that send two or three at a time).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Touches {
    pub contacts: [Option<Contact>; 5],
    pub count: Option<i32>,
    pub button: bool,
}

/// A touchscreen's report (usb-touch-1): its fingers as `touchpad` reads
/// them, each X and Y put on 0..=ABSOLUTE_MAX from its own field's
/// logical range - a finger whose range is empty is left out. None if
/// `report` is not one with fingers.
pub fn touchscreen(d: &Descriptor, report: &[u8]) -> Option<Touches> {
    let id = if d.has_ids { *report.first()? } else { 0 };
    let mut touches = touchpad(d, report)?;
    // The same fingers `touchpad` walked, in the same order: their
    // fields' ranges.
    let mut n = 0;
    for (index, collection) in d.collections().iter().enumerate() {
        if collection.usage != FINGER || n == touches.contacts.len() {
            continue;
        }
        let index = index as u8;
        let (Some(x), Some(y)) = (d.input(X, id, Some(index)), d.input(Y, id, Some(index))) else { continue };
        if let Some(contact) = touches.contacts[n].as_mut() {
            match (scale(contact.x, x.logical_min, x.logical_max), scale(contact.y, y.logical_min, y.logical_max)) {
                (Some(sx), Some(sy)) => (contact.x, contact.y) = (sx, sy),
                _ => touches.contacts[n] = None,
            }
        }
        n += 1;
    }
    Some(touches)
}

/// The most fingers a frame has: the display's (abi::display::TOUCH_MAX).
pub const FRAME_FINGERS: usize = 10;

/// A frame of fingers, for the display: each finger's number (0 to
/// FRAME_FINGERS - 1, the same while it is down), x and y on
/// 0..=ABSOLUTE_MAX. No fingers: all lifted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Frame {
    pub fingers: [(u8, i32, i32); FRAME_FINGERS],
    pub count: usize,
}

impl Frame {
    pub fn fingers(&self) -> &[(u8, i32, i32)] {
        &self.fingers[..self.count]
    }
}

/// The most fingers a frame's contact count is believed for: a report
/// carries five, so a frame of this many is 51 reports. A count past it
/// is a device's mistake, and is cut to it.
const COUNT_MAX: usize = 255;

/// Makes frames out of a touchscreen's reports (usb-touch-1).
///
/// A report carries up to five fingers, and its contact count says how
/// many are in the frame (Microsoft's touchscreen rules): all of them in
/// one report, the rest of a report's finger slots unused - or, on a
/// "hybrid" device, the first part, with the next reports carrying the
/// rest and a count of 0. So fingers are collected until the count is
/// reached, and only that many are taken. A device with no count field
/// has its fingers in one report.
///
/// The device's contact IDs are any numbers it likes; the display wants
/// a finger's number to stay while it is down, and to be small. Each ID
/// is given the lowest number free when it touches, and keeps it until
/// it lifts. A frame with no finger touching is sent once - "all lifted"
/// - not again for every report after it.
#[derive(Default)]
pub struct Frames {
    /// Number n is held by contact ID ids[n].
    ids: [Option<i32>; FRAME_FINGERS],
    pending: [Option<Contact>; FRAME_FINGERS],
    got: usize,
    expected: usize,
    lifted: bool,
}

impl Frames {
    pub fn new() -> Frames {
        Frames { lifted: true, ..Frames::default() }
    }

    /// A report's fingers; a frame when the report ends one.
    pub fn feed(&mut self, touches: &Touches) -> Option<Frame> {
        match touches.count {
            // A frame's first report: how many fingers it has. All of
            // them are counted off, to know where the frame ends - but
            // only a frame's worth are kept.
            Some(count) if count > 0 => self.start(usize::try_from(count).unwrap_or(0).min(COUNT_MAX)),
            // A hybrid frame's next report.
            Some(_) if self.expected > self.got => {}
            // A count of 0 with no frame begun: no frame (a device's
            // stray report), not "all lifted".
            Some(_) => return None,
            None => self.start(touches.contacts.iter().flatten().count()),
        }
        for contact in touches.contacts.iter().flatten() {
            if self.got >= self.expected {
                break;
            }
            if let Some(free) = self.pending.iter_mut().find(|p| p.is_none()) {
                *free = Some(*contact);
            }
            self.got += 1;
        }
        if self.got < self.expected {
            return None;
        }
        let frame = self.finish();
        self.expected = 0;
        self.got = 0;
        let empty = frame.count == 0;
        if empty && self.lifted {
            return None;
        }
        self.lifted = empty;
        Some(frame)
    }

    fn start(&mut self, expected: usize) {
        self.pending = [None; FRAME_FINGERS];
        self.got = 0;
        self.expected = expected;
    }

    fn finish(&mut self) -> Frame {
        let touching = |id: i32, pending: &[Option<Contact>]| pending.iter().flatten().any(|c| c.touching && c.id == id);
        // Numbers of fingers no longer down are free again.
        for slot in self.ids.iter_mut() {
            if slot.is_some_and(|id| !touching(id, &self.pending)) {
                *slot = None;
            }
        }
        let mut frame = Frame::default();
        for contact in self.pending.iter().flatten().filter(|c| c.touching) {
            let number = match self.ids.iter().position(|&slot| slot == Some(contact.id)) {
                Some(number) => number,
                None => match self.ids.iter().position(Option::is_none) {
                    Some(free) => {
                        self.ids[free] = Some(contact.id);
                        free
                    }
                    None => continue,
                },
            };
            // The same ID twice in a frame (a device's mistake): once.
            if frame.fingers().iter().any(|&(n, _, _)| usize::from(n) == number) {
                continue;
            }
            frame.fingers[frame.count] = (number as u8, contact.x, contact.y);
            frame.count += 1;
        }
        frame
    }
}

/// The precision touchpad's input report (Windows' "PTP"): the touchpad
/// application's report with fingers in it. Returns None if `report` is
/// not that report.
pub fn touchpad(d: &Descriptor, report: &[u8]) -> Option<Touches> {
    let id = if d.has_ids { *report.first()? } else { 0 };
    let application = d.collections().iter().position(|c| c.kind == 1 && matches!(c.usage, TOUCH_PAD | TOUCH_SCREEN))? as u8;
    let mut touches = Touches::default();
    let mut n = 0;
    for (index, collection) in d.collections().iter().enumerate() {
        if collection.usage != FINGER || n == touches.contacts.len() {
            continue;
        }
        let index = index as u8;
        let (Some(x), Some(y)) = (d.input(X, id, Some(index)), d.input(Y, id, Some(index))) else { continue };
        if x.application != application {
            continue;
        }
        let value = |field: Option<&Field>| field.and_then(|f| f.value(report, d.has_ids));
        touches.contacts[n] = Some(Contact {
            id: value(d.input(CONTACT_ID, id, Some(index))).unwrap_or(n as i32),
            touching: value(d.input(TIP_SWITCH, id, Some(index))).unwrap_or(0) != 0,
            x: x.value(report, d.has_ids)?,
            y: y.value(report, d.has_ids)?,
        });
        n += 1;
    }
    if n == 0 {
        return None;
    }
    touches.count = d.input(CONTACT_COUNT, id, None).and_then(|f| f.value(report, d.has_ids));
    touches.button = d.input(usage(BUTTON, 1), id, None).and_then(|f| f.value(report, d.has_ids)).unwrap_or(0) != 0;
    Some(touches)
}

/// A mouse's report (any report protocol, not just the boot one): the
/// buttons (bit n for button n + 1), the movement, the wheel.
pub fn pointer(d: &Descriptor, report: &[u8]) -> Option<(u8, i32, i32, i32)> {
    let id = if d.has_ids { *report.first()? } else { 0 };
    let x = d.input(X, id, None).filter(|f| f.relative)?;
    let y = d.input(Y, id, None).filter(|f| f.relative)?;
    let mut buttons = 0u8;
    for n in 0..8u16 {
        if let Some(field) = d.input(usage(BUTTON, n + 1), id, None) {
            if field.value(report, d.has_ids)? != 0 {
                buttons |= 1 << n;
            }
        }
    }
    let wheel = d.input(WHEEL, id, None).and_then(|f| f.value(report, d.has_ids)).unwrap_or(0);
    Some((buttons, x.value(report, d.has_ids)?, y.value(report, d.has_ids)?, wheel))
}

/// The keyboard page's usages (HID Usage Tables, 10).
pub const KEYBOARD_PAGE: u16 = 0x07;

/// A keyboard's input report, in any report protocol (an LE keyboard's
/// Report Map, a classic keyboard's descriptor), as the boot protocol's
/// eight bytes - the modifiers' bits, a reserved byte, six keys - for
/// `input::usb::BootKeyboard`. The keys come from the report's fields on
/// the keyboard page: array slots (the usual six), each its usage
/// `usage + value - logical_min` if that is within its range; and
/// variable bits (modifiers, or a bitmap of every key: "n-key
/// rollover"), each its own usage when set. Modifiers (0xE0 to 0xE7) go
/// to the first byte. More than six keys down at once is said as the
/// boot protocol says it: every slot 0x01 (ErrorRollOver), which the
/// boot keyboard ignores. None if the report has no field on the
/// keyboard page (another report of the device: media keys, a mouse).
pub fn keyboard(d: &Descriptor, report: &[u8]) -> Option<[u8; 8]> {
    let id = if d.has_ids { *report.first()? } else { 0 };
    let mut boot = [0u8; 8];
    let mut keys = 0usize;
    let mut any = false;
    let mut rolled = false;
    let mut press = |usage: Usage, boot: &mut [u8; 8], keys: &mut usize| {
        match (usage & 0xFFFF) as u16 {
            0 => {}
            // ErrorRollOver, POSTFail, ErrorUndefined: the keyboard says
            // it cannot tell.
            1..=3 => rolled = true,
            m @ 0xE0..=0xE7 => boot[0] |= 1 << (m - 0xE0),
            key @ 4..=0xDF => {
                if boot[2..2 + *keys].contains(&(key as u8)) {
                    return;
                }
                if *keys == 6 {
                    rolled = true;
                } else {
                    boot[2 + *keys] = key as u8;
                    *keys += 1;
                }
            }
            _ => {}
        }
    };
    for f in d.fields().iter().filter(|f| f.kind == Kind::Input && f.report_id == id && !f.constant) {
        // Its usages all on the keyboard page (an array whose range leaves
        // it is no keyboard's).
        let page = u32::from(KEYBOARD_PAGE);
        if f.usage >> 16 != page || f.usage_max >> 16 != page {
            continue;
        }
        any = true;
        let value = f.value(report, d.has_ids)?;
        if f.variable {
            if value != 0 {
                press(f.usage, &mut boot, &mut keys);
            }
        } else if value >= f.logical_min && value <= f.logical_max {
            let usage = i64::from(f.usage) + i64::from(value) - i64::from(f.logical_min);
            if usage >= i64::from(f.usage) && usage <= i64::from(f.usage_max) {
                press(usage as Usage, &mut boot, &mut keys);
            }
        }
    }
    if rolled {
        boot[2..].fill(0x01);
    }
    any.then_some(boot)
}

/// The range absolute coordinates are given in: 0 to this, across the
/// device's whole surface (the display's `abi::display::ABSOLUTE_MAX`;
/// the driver checks they agree).
pub const ABSOLUTE_MAX: i32 = 0x7FFF;

/// `value` in `min..=max` put on 0..=ABSOLUTE_MAX: clamped to the range
/// first, so a device that says more than it promised lands on an edge,
/// never off the screen. None for a range with nothing in it (`max` not
/// above `min`), which would divide by zero.
pub fn scale(value: i32, min: i32, max: i32) -> Option<i32> {
    if max <= min {
        return None;
    }
    let span = i64::from(max) - i64::from(min);
    let at = i64::from(value.clamp(min, max)) - i64::from(min);
    Some((at * i64::from(ABSOLUTE_MAX) / span) as i32)
}

/// An absolute pointer's report read: a tablet, a touchscreen, a
/// virtual machine's mouse. `x` and `y` are on 0..=ABSOLUTE_MAX.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Absolute {
    pub buttons: u8,
    pub x: i32,
    pub y: i32,
    pub wheel: i32,
}

/// The report of a device with absolute X and Y (any report protocol):
/// buttons 1 to 8 - or, with none, the tip switch as the first - and a
/// wheel if it has one. None if `report` is not that report, or its X
/// or Y range is empty.
pub fn absolute(d: &Descriptor, report: &[u8]) -> Option<Absolute> {
    let id = if d.has_ids { *report.first()? } else { 0 };
    let x = d.input(X, id, None).filter(|f| !f.relative)?;
    let y = d.input(Y, id, None).filter(|f| !f.relative)?;
    let mut buttons = 0u8;
    let mut any = false;
    for n in 0..8u16 {
        if let Some(field) = d.input(usage(BUTTON, n + 1), id, None) {
            any = true;
            if field.value(report, d.has_ids)? != 0 {
                buttons |= 1 << n;
            }
        }
    }
    if !any {
        if let Some(tip) = d.input(TIP_SWITCH, id, None) {
            buttons = u8::from(tip.value(report, d.has_ids)? != 0);
        }
    }
    let wheel = d.input(WHEEL, id, None).and_then(|f| f.value(report, d.has_ids)).unwrap_or(0);
    Some(Absolute {
        buttons,
        x: scale(x.value(report, d.has_ids)?, x.logical_min, x.logical_max)?,
        y: scale(y.value(report, d.has_ids)?, y.logical_min, y.logical_max)?,
        wheel,
    })
}

/// What a device described this way is, for a driver to choose: a
/// touchscreen (its fingers, each with X and Y, in a touch screen
/// application - touch-2/usb-touch-1), an absolute pointer (X and Y not
/// relative), a relative one, or neither.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pointing {
    Touchscreen,
    Absolute,
    Relative,
    Neither,
}

pub fn pointing(d: &Descriptor) -> Pointing {
    // First: a touchscreen's fingers have absolute X and Y too, and read
    // as a tablet they would be one finger (the first) and no gestures.
    // A touch pad is not one: its fingers move a pointer, as a mouse's.
    let screen = d.collections().iter().position(|c| c.kind == 1 && c.usage == TOUCH_SCREEN);
    if let Some(screen) = screen {
        let fingers = d.collections().iter().enumerate().filter(|(_, c)| c.usage == FINGER).any(|(index, _)| {
            let within = |usage| d.fields().iter().any(|f| f.kind == Kind::Input && f.variable && !f.relative && f.usage == usage && f.collection as usize == index && f.application as usize == screen);
            within(X) && within(Y)
        });
        if fingers {
            return Pointing::Touchscreen;
        }
    }
    let xy = |relative: bool| {
        d.fields().iter().any(|f| f.kind == Kind::Input && f.variable && f.usage == X && f.relative == relative)
            && d.fields().iter().any(|f| f.kind == Kind::Input && f.variable && f.usage == Y && f.relative == relative)
    };
    if xy(false) {
        Pointing::Absolute
    } else if xy(true) {
        Pointing::Relative
    } else {
        Pointing::Neither
    }
}
