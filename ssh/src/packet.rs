//! The binary packet protocol (RFC 4253 section 6): each message as
//!
//! ```text
//! uint32 packet_length   byte padding_length   payload   padding   tag
//! ```
//!
//! with 4 to 255 bytes of random padding bringing it to a multiple of
//! the cipher's block, and after the key exchange sealed by one of two
//! AEAD ciphers - the only ones this side offers, so there are no
//! separate MACs:
//!
//!   - **chacha20-poly1305@openssh.com** (OpenSSH's PROTOCOL.chacha20poly1305):
//!     64 bytes of key, the first 32 the main key K_2, the last 32 the
//!     header key K_1. The packet's sequence number is the nonce of both
//!     (Bernstein's ChaCha20, 8-byte nonce). K_1 encrypts the 4-byte
//!     length alone; K_2's block 0 gives the Poly1305 key, its blocks
//!     from 1 on encrypt the rest; the tag is Poly1305 of all of it as
//!     sent. The length is encrypted, so the reader decrypts it to know
//!     how much to wait for - and checks the tag before anything else of
//!     the packet is used;
//!   - **aes256-gcm@openssh.com** (RFC 5647): a 32-byte key and a 12-byte
//!     IV, its last 8 bytes a counter that counts packets; the length in
//!     the clear, as the additional data.
//!
//! In both the padding brings what follows the length (not the length
//! itself) to the block: 8 bytes for ChaCha20, 16 for AES. Before the
//! keys, in the clear, the block is 8 and the length counts.

use alloc::vec::Vec;
use core::marker::PhantomData;

use crypto::{ct, Suite};

use crate::Error;

/// The longest packet_length taken: OpenSSH's own limit. RFC 4253 asks
/// for at least 35000.
pub const MAX_PACKET: usize = 256 * 1024;

/// A cipher's keys, for one direction.
pub enum Keys {
    Plain,
    ChaCha { main: [u8; 32], header: [u8; 32] },
    Gcm { key: [u8; 32], iv: [u8; 12] },
}

impl Keys {
    /// From the key exchange's key (and IV) for this direction.
    pub fn chacha(key: &[u8; 64]) -> Keys {
        let mut main = [0u8; 32];
        let mut header = [0u8; 32];
        main.copy_from_slice(&key[..32]);
        header.copy_from_slice(&key[32..]);
        Keys::ChaCha { main, header }
    }

    fn block(&self) -> usize {
        match self {
            Keys::Plain | Keys::ChaCha { .. } => 8,
            Keys::Gcm { .. } => 16,
        }
    }

    fn tag(&self) -> usize {
        match self {
            Keys::Plain => 0,
            _ => 16,
        }
    }
}

impl Drop for Keys {
    fn drop(&mut self) {
        match self {
            Keys::Plain => {}
            Keys::ChaCha { main, header } => {
                ct::wipe(main);
                ct::wipe(header);
            }
            Keys::Gcm { key, iv } => {
                ct::wipe(key);
                ct::wipe(iv);
            }
        }
    }
}

/// Bernstein's ChaCha20 block `counter` under `key` for packet `sequence`.
fn chacha<S: Suite>(key: &[u8; 32], sequence: u32, counter: u64, data: &mut [u8]) {
    S::chacha20_djb_xor(key, &u64::from(sequence).to_be_bytes(), counter, data);
}

/// The Poly1305 key for packet `sequence`: K_2's block 0, its first half.
fn poly_key<S: Suite>(main: &[u8; 32], sequence: u32) -> [u8; 32] {
    let mut block = [0u8; 64];
    chacha::<S>(main, sequence, 0, &mut block);
    let mut key = [0u8; 32];
    key.copy_from_slice(&block[..32]);
    ct::wipe(&mut block);
    key
}

/// The IV's packet counter, one on (RFC 5647 7.1).
fn next_iv(iv: &mut [u8; 12]) {
    let counter = u64::from_be_bytes(iv[4..].try_into().expect("8 bytes")).wrapping_add(1);
    iv[4..].copy_from_slice(&counter.to_be_bytes());
}

/// A random generator from 32 seed bytes: ChaCha20's stream, its key
/// replaced after each use with more of the stream (so what it gave
/// cannot be found again from what it holds).
pub struct Random<S: Suite> {
    key: [u8; 32],
    suite: PhantomData<S>,
}

impl<S: Suite> Random<S> {
    pub fn new(seed: [u8; 32]) -> Random<S> {
        Random { key: seed, suite: PhantomData }
    }

    pub fn fill(&mut self, out: &mut [u8]) {
        out.fill(0);
        S::chacha20_djb_xor(&self.key, &[0; 8], 1, out);
        let mut next = [0u8; 32];
        S::chacha20_djb_xor(&self.key, &[0; 8], 0, &mut next);
        self.key = next;
        ct::wipe(&mut next);
    }

    pub fn array<const N: usize>(&mut self) -> [u8; N] {
        let mut out = [0u8; N];
        self.fill(&mut out);
        out
    }
}

impl<S: Suite> Drop for Random<S> {
    fn drop(&mut self) {
        ct::wipe(&mut self.key);
    }
}

/// One direction: its keys and its sequence number - the count of
/// packets, from 0, which goes on through a key exchange (reset only by
/// the strict one, kex.rs) and wraps at 2^32.
pub struct Direction<S: Suite> {
    pub keys: Keys,
    pub sequence: u32,
    suite: PhantomData<S>,
}

impl<S: Suite> Default for Direction<S> {
    fn default() -> Self {
        Direction { keys: Keys::Plain, sequence: 0, suite: PhantomData }
    }
}

impl<S: Suite> Direction<S> {
    /// `payload` as a packet, onto `out`.
    pub fn seal(&mut self, payload: &[u8], random: &mut Random<S>, out: &mut Vec<u8>) {
        let block = self.keys.block();
        let counted = 1 + payload.len() + if matches!(self.keys, Keys::Plain) { 4 } else { 0 };
        let mut padding = block - counted % block;
        if padding < 4 {
            padding += block;
        }
        let length = 1 + payload.len() + padding;
        let start = out.len();
        out.extend_from_slice(&(length as u32).to_be_bytes());
        out.push(padding as u8);
        out.extend_from_slice(payload);
        let mut pad = [0u8; 2 * 16];
        random.fill(&mut pad[..padding]);
        out.extend_from_slice(&pad[..padding]);
        let sequence = self.sequence;
        self.sequence = sequence.wrapping_add(1);
        match &mut self.keys {
            Keys::Plain => {}
            Keys::ChaCha { main, header } => {
                chacha::<S>(header, sequence, 0, &mut out[start..start + 4]);
                chacha::<S>(main, sequence, 1, &mut out[start + 4..]);
                let mut key = poly_key::<S>(main, sequence);
                let tag = S::poly1305(&key, &out[start..]);
                ct::wipe(&mut key);
                out.extend_from_slice(&tag);
            }
            Keys::Gcm { key, iv } => {
                let (aad, data) = out[start..].split_at_mut(4);
                let tag = S::aes_gcm_seal(key, iv, aad, data).expect("a 32-byte key and a 12-byte nonce");
                next_iv(iv);
                out.extend_from_slice(&tag);
            }
        }
    }

    /// The first packet in `input`, if all of it has come: its payload
    /// and how many bytes of `input` it was. An error is the end of the
    /// connection: a length out of bounds or not a whole number of
    /// blocks, padding too short or longer than the packet (Malformed),
    /// a tag that does not match (Forged).
    pub fn open(&mut self, input: &[u8]) -> Result<Option<(Vec<u8>, usize)>, Error> {
        if input.len() < 4 {
            return Ok(None);
        }
        let mut length = [0u8; 4];
        length.copy_from_slice(&input[..4]);
        if let Keys::ChaCha { header, .. } = &self.keys {
            chacha::<S>(header, self.sequence, 0, &mut length);
        }
        let length = u32::from_be_bytes(length) as usize;
        let aligned = if matches!(self.keys, Keys::Plain) { length + 4 } else { length };
        if !(5..=MAX_PACKET).contains(&length) || aligned % self.keys.block() != 0 {
            return Err(Error::Malformed);
        }
        let whole = 4 + length + self.keys.tag();
        if input.len() < whole {
            return Ok(None);
        }
        let mut body = input[4..4 + length].to_vec();
        let tag: &[u8] = &input[4 + length..whole];
        let sequence = self.sequence;
        match &mut self.keys {
            Keys::Plain => {}
            Keys::ChaCha { main, .. } => {
                let mut key = poly_key::<S>(main, sequence);
                let expected = S::poly1305(&key, &input[..4 + length]);
                ct::wipe(&mut key);
                if !ct::equal(&expected, tag) {
                    return Err(Error::Forged);
                }
                chacha::<S>(main, sequence, 1, &mut body);
            }
            Keys::Gcm { key, iv } => {
                let tag: &[u8; 16] = tag.try_into().expect("16 bytes");
                S::aes_gcm_open(key, iv, &input[..4], &mut body, tag).map_err(|_| Error::Forged)?;
                next_iv(iv);
            }
        }
        self.sequence = sequence.wrapping_add(1);
        let padding = body[0] as usize;
        if padding < 4 || padding + 1 >= length {
            ct::wipe(&mut body);
            return Err(Error::Malformed);
        }
        body.truncate(length - padding);
        body.remove(0);
        Ok(Some((body, whole)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crypto::Ours;

    fn pair(keys: impl Fn() -> Keys) -> (Direction<Ours>, Direction<Ours>) {
        (Direction { keys: keys(), sequence: 7, suite: PhantomData }, Direction { keys: keys(), sequence: 7, suite: PhantomData })
    }

    fn all_keys() -> Vec<fn() -> Keys> {
        alloc::vec![|| Keys::Plain, || Keys::chacha(&[0x42; 64]), || Keys::Gcm { key: [0x17; 32], iv: [0x99; 12] }]
    }

    #[test]
    fn every_length_round_trips_and_is_aligned() {
        let mut random = Random::<Ours>::new([1; 32]);
        for keys in all_keys() {
            let (mut send, mut receive) = pair(keys);
            for n in 1..200 {
                let payload: Vec<u8> = (0..n).map(|i| i as u8).collect();
                let mut wire = Vec::new();
                send.seal(&payload, &mut random, &mut wire);
                let tag = send.keys.tag();
                let counted = wire.len() - tag - if matches!(send.keys, Keys::Plain) { 0 } else { 4 };
                assert_eq!(counted % send.keys.block(), 0);
                // A byte at a time: never early, never an error.
                for cut in 0..wire.len() {
                    assert_eq!(receive.open(&wire[..cut]).map(|o| o.is_some()), Ok(false), "cut {cut} of {}", wire.len());
                }
                let mut longer = wire.clone();
                longer.extend_from_slice(b"next");
                assert_eq!(receive.open(&longer), Ok(Some((payload, wire.len()))));
            }
        }
    }

    #[test]
    fn a_changed_bit_anywhere_is_refused() {
        let mut random = Random::<Ours>::new([2; 32]);
        for keys in all_keys().into_iter().skip(1) {
            let (mut send, _) = pair(keys);
            let mut wire = Vec::new();
            send.seal(b"\x05ssh-userauth", &mut random, &mut wire);
            for bit in 0..wire.len() * 8 {
                let (_, mut receive) = pair(keys);
                let mut changed = wire.clone();
                changed[bit / 8] ^= 1 << (bit % 8);
                // The length's bits make a length out of bounds (Malformed),
                // one longer than what came (wait: no packet yet), or a
                // packet whose tag fails (Forged); never a payload.
                match receive.open(&changed) {
                    Ok(None) | Err(Error::Malformed) | Err(Error::Forged) => {}
                    other => panic!("bit {bit}: {other:?}"),
                }
            }
        }
    }

    #[test]
    fn the_wrong_sequence_number_is_refused() {
        let mut random = Random::<Ours>::new([3; 32]);
        for keys in all_keys().into_iter().skip(1) {
            let (mut send, mut receive) = pair(keys);
            let mut wire = Vec::new();
            send.seal(b"\x02one", &mut random, &mut wire);
            receive.sequence += 1;
            if let Keys::Gcm { iv, .. } = &mut receive.keys {
                next_iv(iv);
            }
            assert!(matches!(receive.open(&wire), Err(Error::Forged) | Err(Error::Malformed)));
        }
    }

    #[test]
    fn lengths_and_padding_out_of_bounds() {
        let mut plain = Direction::<Ours>::default();
        // Too long, too short, not aligned.
        for length in [MAX_PACKET as u32 + 4, 4, 0, 13, u32::MAX] {
            let mut wire = length.to_be_bytes().to_vec();
            wire.resize(64, 0);
            assert_eq!(plain.open(&wire), Err(Error::Malformed), "length {length}");
        }
        // Padding under 4, and padding that leaves no payload.
        for padding in [3u8, 11] {
            let mut wire = 12u32.to_be_bytes().to_vec();
            wire.push(padding);
            wire.resize(16, 0);
            assert_eq!(Direction::<Ours>::default().open(&wire), Err(Error::Malformed), "padding {padding}");
        }
    }

    #[test]
    fn the_ivs_counter_carries() {
        let mut iv = [0, 0, 0, 1, 0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff];
        next_iv(&mut iv);
        assert_eq!(iv, [0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0]);
        let mut iv = [9; 12];
        iv[4..].fill(0xff);
        next_iv(&mut iv);
        assert_eq!(iv, [9, 9, 9, 9, 0, 0, 0, 0, 0, 0, 0, 0]);
    }
}
