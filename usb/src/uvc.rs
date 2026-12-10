//! USB Video Class (UVC 1.0-1.5): a webcam's descriptors read, the
//! format and frame size chosen with the probe and commit controls, the
//! streaming interface's alternate setting chosen for the bandwidth, and
//! the stream's payloads put together into frames (K220).
//!
//! A webcam has two interfaces of class 0E (video): Video Control
//! (subclass 01) - its terminals and units (the camera, the processing:
//! brightness, contrast...) - and Video Streaming (subclass 02), whose
//! class-specific descriptors list the formats (uncompressed YUY2/NV12,
//! MJPEG) and each format's frame sizes and intervals. Streaming
//! interfaces have alternate setting 0 with no endpoint and settings
//! 1..n with an isochronous IN endpoint of growing size: the host picks
//! the smallest that carries what the camera will send.
//!
//! The order (UVC 1.5, 4.3.1.1): PROBE (SET_CUR the format, frame and
//! interval wanted; GET_CUR what the camera agrees to - with its
//! dwMaxPayloadTransferSize), COMMIT (SET_CUR that), then the alternate
//! setting, then the isochronous transfers. Each payload starts with a
//! header: its length, and bits for "frame ID" (toggles each frame) and
//! "end of frame".
//!
//! Not yet: isochronous transfers in `xhci` (the streaming itself), the
//! program that drives a camera, a way to show what it sees. Nothing here
//! has met a camera; QEMU has no USB video device.

use crate::descriptor::Interface;

pub const CLASS_VIDEO: u8 = 0x0E;
pub const SUBCLASS_CONTROL: u8 = 0x01;
pub const SUBCLASS_STREAMING: u8 = 0x02;

/// Class-specific descriptor types and subtypes.
pub const CS_INTERFACE: u8 = 0x24;
pub const VS_INPUT_HEADER: u8 = 0x01;
pub const VS_FORMAT_UNCOMPRESSED: u8 = 0x04;
pub const VS_FRAME_UNCOMPRESSED: u8 = 0x05;
pub const VS_FORMAT_MJPEG: u8 = 0x06;
pub const VS_FRAME_MJPEG: u8 = 0x07;
pub const VC_HEADER: u8 = 0x01;

/// The GUIDs of the uncompressed formats: their first four bytes are the
/// FourCC ("YUY2", "NV12"), the rest the same for every one.
pub const GUID_TAIL: [u8; 12] = [0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    /// An uncompressed format: its FourCC and bits per pixel.
    Uncompressed { fourcc: [u8; 4], bits: u8 },
    Mjpeg,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    pub index: u8,
    pub encoding: Encoding,
    pub default_frame: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    /// Its format's index, its own.
    pub format: u8,
    pub index: u8,
    pub width: u16,
    pub height: u16,
    pub max_frame_size: u32,
    /// In 100 ns units: 333333 is 30 frames a second.
    pub default_interval: u32,
    /// The shortest interval it offers (the most frames a second).
    pub min_interval: u32,
}

/// An isochronous IN endpoint of an alternate setting: its address, and
/// how many bytes it moves per (micro)frame - the packet size times the
/// transactions (USB 2's high-bandwidth "mult").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Alternate {
    pub setting: u8,
    pub address: u8,
    pub bytes: u32,
}

pub const FORMATS_MAX: usize = 4;
pub const FRAMES_MAX: usize = 32;
pub const ALTERNATES_MAX: usize = 16;

/// What a webcam's configuration says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Camera {
    /// The UVC version (0x0100, 0x0110, 0x0150): the probe control's
    /// length depends on it.
    pub uvc: u16,
    pub control_interface: u8,
    pub streaming_interface: u8,
    pub formats: [Option<Format>; FORMATS_MAX],
    pub frames: [Option<Frame>; FRAMES_MAX],
    pub alternates: [Option<Alternate>; ALTERNATES_MAX],
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// Reads a configuration descriptor (all of it) for a camera: None if
/// it has no video streaming interface.
pub fn camera(config: &[u8]) -> Option<Camera> {
    let mut camera = Camera {
        uvc: 0,
        control_interface: 0,
        streaming_interface: 0,
        formats: [None; FORMATS_MAX],
        frames: [None; FRAMES_MAX],
        alternates: [None; ALTERNATES_MAX],
    };
    let mut found = false;
    // The interface the descriptors read are in: (class, subclass, number, alternate).
    let mut current = (0u8, 0u8, 0u8, 0u8);
    let mut format = 0u8;
    let (mut formats, mut frames, mut alternates) = (0, 0, 0);
    let mut at = 0;
    while at + 2 <= config.len() {
        let length = usize::from(config[at]);
        if length < 2 || at + length > config.len() {
            break;
        }
        let d = &config[at..at + length];
        at += length;
        match d[1] {
            // An interface (or one of its alternate settings).
            4 if length >= 9 => current = (d[5], d[6], d[2], d[3]),
            // An endpoint: an isochronous IN one of the streaming interface.
            5 if length >= 7 && (current.0, current.1) == (CLASS_VIDEO, SUBCLASS_STREAMING) && current.2 == camera.streaming_interface => {
                let (address, attributes, packet) = (d[2], d[3], u16_at(d, 4)?);
                if address & 0x80 != 0 && attributes & 3 == 1 && current.3 > 0 && alternates < ALTERNATES_MAX {
                    let size = u32::from(packet & 0x7FF);
                    let transactions = 1 + u32::from((packet >> 11) & 3);
                    camera.alternates[alternates] = Some(Alternate { setting: current.3, address, bytes: size * transactions });
                    alternates += 1;
                }
            }
            CS_INTERFACE if length >= 3 => match (current.1, d[2]) {
                (SUBCLASS_CONTROL, VC_HEADER) if length >= 5 => {
                    camera.uvc = u16_at(d, 3)?;
                    camera.control_interface = current.2;
                }
                (SUBCLASS_STREAMING, VS_INPUT_HEADER) => {
                    found = true;
                    camera.streaming_interface = current.2;
                }
                (SUBCLASS_STREAMING, VS_FORMAT_UNCOMPRESSED) if length >= 27 && formats < FORMATS_MAX => {
                    format = d[3];
                    let fourcc = [d[5], d[6], d[7], d[8]];
                    camera.formats[formats] = Some(Format { index: format, encoding: Encoding::Uncompressed { fourcc, bits: d[21] }, default_frame: d[22] });
                    formats += 1;
                }
                (SUBCLASS_STREAMING, VS_FORMAT_MJPEG) if length >= 11 && formats < FORMATS_MAX => {
                    format = d[3];
                    camera.formats[formats] = Some(Format { index: format, encoding: Encoding::Mjpeg, default_frame: d[6] });
                    formats += 1;
                }
                (SUBCLASS_STREAMING, VS_FRAME_UNCOMPRESSED | VS_FRAME_MJPEG) if length >= 26 && frames < FRAMES_MAX => {
                    let default_interval = u32_at(d, 21)?;
                    // Discrete intervals (bFrameIntervalType n > 0: n of
                    // them) or a range (0: min, max, step).
                    let kinds = usize::from(d[25]);
                    let min_interval = if kinds == 0 {
                        u32_at(d, 26)?
                    } else {
                        (0..kinds).filter_map(|n| u32_at(d, 26 + 4 * n)).min()?
                    };
                    camera.frames[frames] = Some(Frame {
                        format,
                        index: d[3],
                        width: u16_at(d, 5)?,
                        height: u16_at(d, 7)?,
                        max_frame_size: u32_at(d, 17)?,
                        default_interval,
                        min_interval,
                    });
                    frames += 1;
                }
                _ => {}
            },
            _ => {}
        }
    }
    found.then_some(camera)
}

impl Camera {
    /// The frame of `format` closest to `width` x `height` without being
    /// larger, else the smallest.
    pub fn frame(&self, format: u8, width: u16, height: u16) -> Option<Frame> {
        let frames = || self.frames.iter().flatten().filter(move |f| f.format == format);
        frames()
            .filter(|f| f.width <= width && f.height <= height)
            .max_by_key(|f| u32::from(f.width) * u32::from(f.height))
            .or_else(|| frames().min_by_key(|f| u32::from(f.width) * u32::from(f.height)))
            .copied()
    }

    /// The smallest alternate setting that moves `payload` bytes per
    /// (micro)frame: what the camera's probe answer asked for.
    pub fn alternate_for(&self, payload: u32) -> Option<Alternate> {
        self.alternates.iter().flatten().filter(|a| a.bytes >= payload).min_by_key(|a| a.bytes).copied()
    }

    /// The probe and commit control's length for this camera's UVC
    /// version: 26 bytes (1.0), 34 (1.1), 48 (1.5).
    pub fn probe_length(&self) -> usize {
        match self.uvc {
            0x0150.. => 48,
            0x0110.. => 34,
            _ => 26,
        }
    }
}

/// The video streaming interface the descriptor parser found as an
/// ordinary interface, for `usb::device`'s tables.
pub fn is_streaming(interface: &Interface) -> bool {
    (interface.class, interface.subclass) == (CLASS_VIDEO, SUBCLASS_STREAMING)
}

/// The probe and commit control's selectors, and the requests.
pub const VS_PROBE_CONTROL: u8 = 0x01;
pub const VS_COMMIT_CONTROL: u8 = 0x02;
pub const SET_CUR: u8 = 0x01;
pub const GET_CUR: u8 = 0x81;

/// The setup of a SET_CUR (or GET_CUR) of `selector` on the streaming
/// interface: class request to the interface, the selector in the high
/// byte of the value. (request type, request, value, index, length).
pub fn control_setup(get: bool, selector: u8, interface: u8, length: u16) -> (u8, u8, u16, u16, u16) {
    let (request_type, request) = if get { (0xA1, GET_CUR) } else { (0x21, SET_CUR) };
    (request_type, request, u16::from(selector) << 8, u16::from(interface), length)
}

/// The probe control's fields this host sets and reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Probe {
    /// bmHint: bit 0, "keep the frame interval".
    pub hint: u16,
    pub format: u8,
    pub frame: u8,
    pub interval: u32,
    pub max_frame_size: u32,
    pub max_payload: u32,
}

impl Probe {
    /// Its bytes, `length` of them (the rest zero: "the camera chooses").
    pub fn write(&self, out: &mut [u8; 48], length: usize) -> usize {
        out.fill(0);
        out[0..2].copy_from_slice(&self.hint.to_le_bytes());
        out[2] = self.format;
        out[3] = self.frame;
        out[4..8].copy_from_slice(&self.interval.to_le_bytes());
        out[18..22].copy_from_slice(&self.max_frame_size.to_le_bytes());
        out[22..26].copy_from_slice(&self.max_payload.to_le_bytes());
        length
    }

    pub fn read(b: &[u8]) -> Option<Probe> {
        Some(Probe {
            hint: u16_at(b, 0)?,
            format: *b.get(2)?,
            frame: *b.get(3)?,
            interval: u32_at(b, 4)?,
            max_frame_size: u32_at(b, 18)?,
            max_payload: u32_at(b, 22)?,
        })
    }
}

/// A payload's header bits (UVC 1.5, 2.4.3.3).
pub const HEADER_FRAME_ID: u8 = 1 << 0;
pub const HEADER_END_OF_FRAME: u8 = 1 << 1;
pub const HEADER_ERROR: u8 = 1 << 6;

/// Frames put together from payloads, into a buffer of the frame's size.
pub struct Assembler<'a> {
    buffer: &'a mut [u8],
    have: usize,
    frame_id: Option<bool>,
    bad: bool,
    /// Frames thrown away: an error in a payload, or larger than the
    /// buffer.
    pub dropped: u32,
}

impl<'a> Assembler<'a> {
    pub fn new(buffer: &'a mut [u8]) -> Assembler<'a> {
        Assembler { buffer, have: 0, frame_id: None, bad: false, dropped: 0 }
    }

    /// Takes one payload (a packet of the isochronous endpoint, header
    /// and data). Returns the length of a frame its end-of-frame bit
    /// finished, which is then at the start of the buffer until the next
    /// call.
    pub fn push(&mut self, payload: &[u8]) -> Option<usize> {
        let header = usize::from(*payload.first()?);
        if header < 2 || header > payload.len() {
            return None; // an empty packet, or not a payload
        }
        let info = payload[1];
        let id = info & HEADER_FRAME_ID != 0;
        // A new frame ID with the frame before not ended: that frame is
        // incomplete (its end-of-frame packet lost) - dropped, as the
        // buffer is needed for this one.
        if self.frame_id.is_some_and(|before| before != id) && self.have > 0 {
            self.have = 0;
            self.bad = false;
            self.dropped += 1;
        }
        self.frame_id = Some(id);
        let data = &payload[header..];
        if info & HEADER_ERROR != 0 {
            self.bad = true;
        } else if self.have + data.len() > self.buffer.len() {
            self.bad = true;
        } else {
            self.buffer[self.have..self.have + data.len()].copy_from_slice(data);
            self.have += data.len();
        }
        if info & HEADER_END_OF_FRAME != 0 {
            return self.finish();
        }
        None
    }

    fn finish(&mut self) -> Option<usize> {
        let (have, bad) = (self.have, self.bad);
        self.have = 0;
        self.bad = false;
        if bad || have == 0 {
            self.dropped += u32::from(bad);
            return None;
        }
        Some(have)
    }

    /// The frame just finished.
    pub fn frame(&self, length: usize) -> &[u8] {
        &self.buffer[..length]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    /// A typical laptop webcam's configuration (UVC 1.0): an interface
    /// association, Video Control with its header, Video Streaming with
    /// YUY2 at 640x480 and 1280x720 and MJPEG at 1280x720 and 1920x1080,
    /// and three alternate settings (128, 1024, 3 x 1024 bytes).
    fn webcam() -> Vec<u8> {
        let mut c = vec![9, 2, 0, 0, 2, 1, 0, 0x80, 250];
        c.extend_from_slice(&[8, 0x0B, 0, 2, 0x0E, 0x03, 0, 0]); // interface association
        c.extend_from_slice(&[9, 4, 0, 0, 1, 0x0E, 0x01, 0, 0]); // VC
        c.extend_from_slice(&[13, 0x24, 0x01, 0x00, 0x01, 0x4D, 0, 0x80, 0xC3, 0xC9, 0x01, 1, 1]); // VC header 1.00
        c.extend_from_slice(&[7, 5, 0x83, 3, 16, 0, 6]); // the status endpoint
        c.extend_from_slice(&[9, 4, 1, 0, 0, 0x0E, 0x02, 0, 0]); // VS, alt 0
        c.extend_from_slice(&[15, 0x24, 0x01, 2, 0, 0, 0x81, 0, 2, 0, 0, 0, 1, 0, 0]); // input header, 2 formats
        let mut yuy2 = vec![27, 0x24, 0x04, 1, 2];
        yuy2.extend_from_slice(b"YUY2");
        yuy2.extend_from_slice(&GUID_TAIL);
        yuy2.extend_from_slice(&[16, 1, 0, 0, 0, 0]);
        c.extend_from_slice(&yuy2);
        let frame = |subtype: u8, index: u8, w: u16, h: u16, intervals: &[u32]| {
            let mut f = vec![0, 0x24, subtype, index, 0];
            f.extend_from_slice(&w.to_le_bytes());
            f.extend_from_slice(&h.to_le_bytes());
            f.extend_from_slice(&[0; 8]); // bit rates
            f.extend_from_slice(&(u32::from(w) * u32::from(h) * 2).to_le_bytes());
            f.extend_from_slice(&intervals[0].to_le_bytes());
            f.push(intervals.len() as u8);
            for i in intervals {
                f.extend_from_slice(&i.to_le_bytes());
            }
            f[0] = f.len() as u8;
            f
        };
        c.extend_from_slice(&frame(VS_FRAME_UNCOMPRESSED, 1, 640, 480, &[333_333, 666_666]));
        c.extend_from_slice(&frame(VS_FRAME_UNCOMPRESSED, 2, 1280, 720, &[1_000_000]));
        c.extend_from_slice(&[11, 0x24, 0x06, 2, 2, 1, 1, 0, 0, 0, 0]); // MJPEG format
        c.extend_from_slice(&frame(VS_FRAME_MJPEG, 1, 1280, 720, &[333_333]));
        c.extend_from_slice(&frame(VS_FRAME_MJPEG, 2, 1920, 1080, &[333_333]));
        for (alt, packet) in [(1u8, 128u16), (2, 1024), (3, 1024 | 2 << 11)] {
            c.extend_from_slice(&[9, 4, 1, alt, 1, 0x0E, 0x02, 0, 0]);
            let p = packet.to_le_bytes();
            c.extend_from_slice(&[7, 5, 0x81, 5, p[0], p[1], 1]);
        }
        let total = (c.len() as u16).to_le_bytes();
        c[2] = total[0];
        c[3] = total[1];
        c
    }

    #[test]
    fn a_webcams_formats_frames_and_alternates_are_read() {
        let camera = camera(&webcam()).unwrap();
        assert_eq!((camera.uvc, camera.control_interface, camera.streaming_interface), (0x0100, 0, 1));
        assert_eq!(camera.formats[0], Some(Format { index: 1, encoding: Encoding::Uncompressed { fourcc: *b"YUY2", bits: 16 }, default_frame: 1 }));
        assert_eq!(camera.formats[1].unwrap().encoding, Encoding::Mjpeg);
        assert_eq!(camera.frames.iter().flatten().count(), 4);
        let vga = camera.frame(1, 640, 480).unwrap();
        assert_eq!((vga.index, vga.max_frame_size, vga.min_interval), (1, 640 * 480 * 2, 333_333));
        // 1920x1080 asked of YUY2: the largest that fits, 1280x720.
        assert_eq!(camera.frame(1, 1920, 1080).unwrap().index, 2);
        assert_eq!(camera.frame(2, 1920, 1080).unwrap().width, 1920);
        // Smaller than any: the smallest.
        assert_eq!(camera.frame(2, 320, 240).unwrap().width, 1280);
        assert_eq!(camera.alternates.iter().flatten().map(|a| a.bytes).collect::<Vec<_>>(), [128, 1024, 3072]);
        assert_eq!(camera.alternate_for(1000).unwrap().setting, 2);
        assert_eq!(camera.alternate_for(3072).unwrap().setting, 3);
        assert_eq!(camera.alternate_for(4000), None);
        assert_eq!(camera.probe_length(), 26);
        // A stick's configuration is no camera.
        assert!(super::camera(&[9, 2, 18, 0, 1, 1, 0, 0x80, 50, 9, 4, 0, 0, 2, 8, 6, 0x50, 0]).is_none());
    }

    #[test]
    fn probe_and_commit_bytes() {
        let probe = Probe { hint: 1, format: 1, frame: 1, interval: 333_333, max_frame_size: 0, max_payload: 0 };
        let mut out = [0u8; 48];
        let n = probe.write(&mut out, 26);
        assert_eq!(&out[..8], &[1, 0, 1, 1, 0x15, 0x16, 0x05, 0x00]);
        // The camera's answer: its payload size filled in.
        out[22..26].copy_from_slice(&3072u32.to_le_bytes());
        let answer = Probe::read(&out[..n]).unwrap();
        assert_eq!(answer.max_payload, 3072);
        assert_eq!(control_setup(false, VS_PROBE_CONTROL, 1, 26), (0x21, 0x01, 0x0100, 1, 26));
        assert_eq!(control_setup(true, VS_COMMIT_CONTROL, 1, 34), (0xA1, 0x81, 0x0200, 1, 34));
    }

    #[test]
    fn payloads_make_frames() {
        let mut buffer = [0u8; 16];
        let mut frames = Assembler::new(&mut buffer);
        assert_eq!(frames.push(&[2, 0x00, 1, 2, 3]), None);
        assert_eq!(frames.push(&[2, 0x02, 4, 5]), Some(5));
        assert_eq!(frames.frame(5), &[1, 2, 3, 4, 5]);
        // A frame with an error bit is dropped; one whose end was lost
        // too (the frame ID changed first).
        assert_eq!(frames.push(&[2, 0x41, 9, 9]), None);
        assert_eq!(frames.push(&[2, 0x03, 9]), None);
        assert_eq!(frames.push(&[2, 0x00, 7]), None);
        assert_eq!(frames.push(&[2, 0x01, 8]), None, "frame ID changed: the 7 lost");
        assert_eq!(frames.push(&[2, 0x03, 9]), Some(2));
        assert_eq!(frames.frame(2), &[8, 9]);
        assert_eq!(frames.dropped, 2);
        // Too big for the buffer: dropped. An empty packet: nothing.
        assert_eq!(frames.push(&[2, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]), None);
        assert_eq!(frames.dropped, 3);
        assert_eq!(frames.push(&[]), None);
        assert_eq!(frames.push(&[12, 0]), None);
    }
}
