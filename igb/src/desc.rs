//! The advanced descriptors (82576 datasheet 7.1.5 and 7.2.3): what the
//! driver writes, and the card's write-backs parsed into values. Nothing
//! here is a pointer or an index the card chose: a write-back is 16
//! bytes copied out of the ring and read as numbers, and the caller
//! decides what those numbers may mean (docs/design/igb.md, "the
//! hostile-device rules").

pub const SIZE: usize = 16;

/// Receive write-back, status (bits 19:0 of bytes 8-11): done, end of
/// packet, "ignore the checksum bits", UDP checksum computed, L4
/// integrity checked (TCP or UDP), IPv4 checksum checked.
pub const RX_DD: u32 = 1 << 0;
pub const RX_EOP: u32 = 1 << 1;
pub const RX_IXSM: u32 = 1 << 2;
pub const RX_UDPCS: u32 = 1 << 4;
pub const RX_L4I: u32 = 1 << 5;
pub const RX_IPCS: u32 = 1 << 6;
/// ... and errors (bits 31:20): CRC, symbol, sequence, carrier
/// extension, L4 checksum, IPv4 checksum, RX data.
pub const RX_ERR_CE: u32 = 1 << 24;
pub const RX_ERR_SE: u32 = 1 << 25;
pub const RX_ERR_SEQ: u32 = 1 << 26;
pub const RX_ERR_CXE: u32 = 1 << 28;
pub const RX_ERR_L4E: u32 = 1 << 29;
pub const RX_ERR_IPE: u32 = 1 << 30;
pub const RX_ERR_RXE: u32 = 1 << 31;
/// The errors that make a frame damaged (Linux igb's
/// E1000_RXDEXT_ERR_FRAME_ERR_MASK): dropped. The checksum errors are not
/// among them: such a frame goes on, unchecked.
pub const RX_FRAME_ERRORS: u32 = RX_ERR_CE | RX_ERR_SE | RX_ERR_SEQ | RX_ERR_CXE | RX_ERR_RXE;

/// The shortest frame a receive write-back may honestly say: an
/// Ethernet header (the card strips the CRC, SECRC).
pub const RX_LENGTH_MIN: usize = 14;

/// A receive descriptor as the card wrote it back, read as numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RxWriteBack {
    pub status_error: u32,
    pub length: u16,
}

impl RxWriteBack {
    /// The 16 bytes of a written-back descriptor.
    pub fn parse(bytes: &[u8; SIZE]) -> RxWriteBack {
        RxWriteBack { status_error: u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]), length: u16::from_le_bytes([bytes[12], bytes[13]]) }
    }

    pub fn done(self) -> bool {
        self.status_error & RX_DD != 0
    }

    pub fn end_of_packet(self) -> bool {
        self.status_error & RX_EOP != 0
    }

    /// What the descriptor says of its frame, or why it is not one - for
    /// a descriptor with DD, and a buffer of `buffer` bytes.
    pub fn verdict(self, buffer: usize) -> Verdict {
        let length = usize::from(self.length);
        if self.status_error & RX_FRAME_ERRORS != 0 {
            return Verdict::Damaged;
        }
        // Said by the card, so only believed within our buffer: a
        // length past it (or under a header) is a lie, never clamped
        // into a read.
        if length < RX_LENGTH_MIN || length > buffer {
            return Verdict::Lie;
        }
        // Checked: the card did not say to ignore its checksum bits,
        // checked IPv4's and the TCP or UDP one, and found neither
        // wrong. An IPv6 frame has no IPv4 sum: never called checked (as
        // e1000's). A sum it found wrong is not a reason to drop the
        // frame: it goes on unchecked, and software checks it (K58).
        let s = self.status_error;
        let checked = s & RX_IXSM == 0 && s & RX_IPCS != 0 && s & RX_L4I != 0 && s & (RX_ERR_IPE | RX_ERR_L4E) == 0;
        Verdict::Frame { length, checked }
    }
}

/// A done receive descriptor's meaning.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// `length` bytes of the buffer are the frame (14 to the buffer's
    /// size); `checked`: its IPv4 and TCP/UDP sums found right.
    Frame { length: usize, checked: bool },
    /// The card found an error in the frame (CRC, symbol, ...).
    Damaged,
    /// A length no frame in our buffer can have: the card lied, or broke.
    Lie,
}

/// The receive descriptor the driver gives the card (read format): the
/// packet buffer's address, and a header address of 0 - which also
/// clears DD, bit 0 of the same bytes.
pub fn rx_give(buffer: u64) -> [u8; SIZE] {
    let mut d = [0u8; SIZE];
    d[0..8].copy_from_slice(&buffer.to_le_bytes());
    d
}

/// Transmit, advanced: the data descriptor's command word (bytes 8-11):
/// the length (15:0), the type "data" (23:20 = 3), end of packet, insert
/// the CRC, report status, extended.
pub const TX_DTYP_DATA: u32 = 0x3 << 20;
pub const TX_DTYP_CONTEXT: u32 = 0x2 << 20;
pub const TX_EOP: u32 = 1 << 24;
pub const TX_IFCS: u32 = 1 << 25;
pub const TX_RS: u32 = 1 << 27;
pub const TX_DEXT: u32 = 1 << 29;
/// Bytes 12-15: DD in the write-back (bit 0); when written, the options
/// (TXSM: insert the TCP/UDP sum) and the payload length (31:14).
pub const TX_DD: u32 = 1 << 0;
pub const TX_POPTS_TXSM: u32 = 1 << 9;
pub const TX_PAYLEN_SHIFT: u32 = 14;
/// A context's TUCMD: IPv4, TCP (else UDP).
pub const TX_TUCMD_IPV4: u32 = 1 << 10;
pub const TX_TUCMD_TCP: u32 = 1 << 11;
/// A context's MACLEN (15:9) and IPLEN (8:0).
pub const TX_MACLEN_SHIFT: u32 = 9;
pub const TX_IPLEN_MAX: usize = 0x1FF;

/// A data descriptor: one buffer, the whole frame (`length` bytes on the
/// wire), its sum inserted if `checksum`; report status - the driver
/// looks for DD on every frame's last descriptor.
pub fn tx_data(buffer: u64, length: usize, checksum: bool) -> [u8; SIZE] {
    // DTALEN is 16 bits (and PAYLEN 18): a frame, at most a buffer, fits.
    assert!(length <= 0xFFFF);
    let mut d = [0u8; SIZE];
    d[0..8].copy_from_slice(&buffer.to_le_bytes());
    let command = length as u32 | TX_DTYP_DATA | TX_EOP | TX_IFCS | TX_RS | TX_DEXT;
    let options = (length as u32) << TX_PAYLEN_SHIFT | if checksum { TX_POPTS_TXSM } else { 0 };
    d[8..12].copy_from_slice(&command.to_le_bytes());
    d[12..16].copy_from_slice(&options.to_le_bytes());
    d
}

/// Where the card is to put a TCP or UDP sum (K58's hint): the header
/// at `start` in the frame, the sum `offset` (16 TCP, 6 UDP) into it.
/// None if the card's context cannot say it - then it is done in
/// software: MACLEN is 14 (no VLAN tag here), IPLEN 20 to 511.
pub fn tx_context(frame: &[u8], start: usize, offset: usize) -> Option<[u8; SIZE]> {
    let tcp = match offset {
        16 => true,
        6 => false,
        _ => return None,
    };
    let ip_length = start.checked_sub(14)?;
    if !(20..=TX_IPLEN_MAX).contains(&ip_length) || start + offset + 2 > frame.len() || frame.len() < 14 {
        return None;
    }
    let ipv4 = frame[12..14] == [0x08, 0x00];
    if !ipv4 && frame[12..14] != [0x86, 0xDD] {
        return None;
    }
    let mut d = [0u8; SIZE];
    let lens = (14u32 << TX_MACLEN_SHIFT) | ip_length as u32;
    d[0..4].copy_from_slice(&lens.to_le_bytes());
    let tucmd = TX_DEXT | TX_DTYP_CONTEXT | if ipv4 { TX_TUCMD_IPV4 } else { 0 } | if tcp { TX_TUCMD_TCP } else { 0 };
    d[8..12].copy_from_slice(&tucmd.to_le_bytes());
    // mss_l4len_idx: context 0, no segmenting.
    Some(d)
}

/// Whether a transmit descriptor's write-back says it is done.
pub fn tx_done(bytes: &[u8; SIZE]) -> bool {
    u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]) & TX_DD != 0
}
