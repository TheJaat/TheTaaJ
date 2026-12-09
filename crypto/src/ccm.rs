//! AES-CCM (NIST SP 800-38C, RFC 3610): authenticated encryption from
//! counter mode and a CBC-MAC over the same key. 802.11's CCMP is CCM
//! with an 8-byte tag and a 13-byte nonce (2 bytes of length).
//!
//! The nonce sets the length field: 15 - its length bytes (7 to 13
//! bytes of nonce, 8 to 2 of length). The tag is 4 to 16 bytes, even.

use crate::aes::Aes;
use crate::Error;

/// The CBC-MAC's tag over `aad` and `text` (the plaintext), and the
/// keystream block S0 it is encrypted with.
fn tag(aes: &Aes, nonce: &[u8], aad: &[u8], text: &[u8], length: usize, tag_size: usize) -> Result<[u8; 16], Error> {
    let mut b = [0u8; 16];
    let adata = u8::from(!aad.is_empty()) << 6;
    b[0] = adata | (((tag_size as u8 - 2) / 2) << 3) | (length as u8 - 1);
    b[1..1 + nonce.len()].copy_from_slice(nonce);
    let size = (text.len() as u64).to_be_bytes();
    if length < 8 && (text.len() as u64) >> (8 * length) != 0 {
        return Err(Error::Length);
    }
    b[16 - length..].copy_from_slice(&size[8 - length..]);
    let mut x = b;
    aes.encrypt(&mut x);
    let absorb = |x: &mut [u8; 16], data: &[u8]| {
        for chunk in data.chunks(16) {
            for (x, d) in x.iter_mut().zip(chunk) {
                *x ^= d;
            }
            aes.encrypt(x);
        }
    };
    if !aad.is_empty() {
        // Its length first: 2 bytes below 0xff00, else 0xfffe and 4.
        let mut header = [0u8; 6];
        let used = if aad.len() < 0xff00 {
            header[..2].copy_from_slice(&(aad.len() as u16).to_be_bytes());
            2
        } else {
            let length = u32::try_from(aad.len()).map_err(|_| Error::Length)?;
            header[..2].copy_from_slice(&[0xff, 0xfe]);
            header[2..].copy_from_slice(&length.to_be_bytes());
            6
        };
        // The header and the start of the data share the first block.
        let first = (16 - used).min(aad.len());
        let mut block = [0u8; 16];
        block[..used].copy_from_slice(&header[..used]);
        block[used..used + first].copy_from_slice(&aad[..first]);
        absorb(&mut x, &block);
        absorb(&mut x, &aad[first..]);
    }
    absorb(&mut x, text);
    Ok(x)
}

/// The counter block for block `counter`.
fn counter_block(nonce: &[u8], length: usize, counter: u64) -> [u8; 16] {
    let mut a = [0u8; 16];
    a[0] = length as u8 - 1;
    a[1..1 + nonce.len()].copy_from_slice(nonce);
    a[16 - length..].copy_from_slice(&counter.to_be_bytes()[8 - length..]);
    a
}

/// XORs the keystream from counter 1 on into `text`.
fn ctr(aes: &Aes, nonce: &[u8], length: usize, text: &mut [u8]) {
    for (i, chunk) in text.chunks_mut(16).enumerate() {
        let mut s = counter_block(nonce, length, i as u64 + 1);
        aes.encrypt(&mut s);
        for (t, s) in chunk.iter_mut().zip(s) {
            *t ^= s;
        }
    }
}

fn sizes(nonce: &[u8], tag: usize) -> Result<usize, Error> {
    if !(7..=13).contains(&nonce.len()) || !(4..=16).contains(&tag) || tag % 2 != 0 {
        return Err(Error::Length);
    }
    Ok(15 - nonce.len())
}

/// Encrypts `text` in place and writes its tag (`tag_out.len()` bytes).
pub fn seal(aes: &Aes, nonce: &[u8], aad: &[u8], text: &mut [u8], tag_out: &mut [u8]) -> Result<(), Error> {
    let length = sizes(nonce, tag_out.len())?;
    let mut t = tag(aes, nonce, aad, text, length, tag_out.len())?;
    let mut s0 = counter_block(nonce, length, 0);
    aes.encrypt(&mut s0);
    for ((out, t), s) in tag_out.iter_mut().zip(t).zip(s0) {
        *out = t ^ s;
    }
    crate::ct::wipe(&mut t);
    crate::ct::wipe(&mut s0);
    ctr(aes, nonce, length, text);
    Ok(())
}

/// Decrypts `text` in place if `tag_in` is its tag. `Forged` if not -
/// and `text` is then as it was given, the ciphertext.
pub fn open(aes: &Aes, nonce: &[u8], aad: &[u8], text: &mut [u8], tag_in: &[u8]) -> Result<(), Error> {
    let length = sizes(nonce, tag_in.len())?;
    ctr(aes, nonce, length, text);
    let mut t = match tag(aes, nonce, aad, text, length, tag_in.len()) {
        Ok(t) => t,
        Err(error) => {
            ctr(aes, nonce, length, text);
            return Err(error);
        }
    };
    let mut s0 = counter_block(nonce, length, 0);
    aes.encrypt(&mut s0);
    for (t, s) in t.iter_mut().zip(s0) {
        *t ^= s;
    }
    let good = crate::ct::equal(&t[..tag_in.len()], tag_in);
    crate::ct::wipe(&mut t);
    crate::ct::wipe(&mut s0);
    if !good {
        ctr(aes, nonce, length, text);
        return Err(Error::Forged);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(hex: &str) -> Vec<u8> {
        let hex: String = hex.split_whitespace().collect();
        (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn rfc_3610s_packet_vectors() {
        let aes = Aes::new(&bytes("c0c1c2c3c4c5c6c7c8c9cacbcccdcecf")).unwrap();
        // #1, #2 and #3: an 8-byte header and 23 to 25 bytes, tag 8.
        for (nonce, packet, out) in [
            (
                "00000003020100a0a1a2a3a4a5",
                "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e",
                "0001020304050607588c979a61c663d2f066d0c2c0f989806d5f6b61dac38417e8d12cfdf926e0",
            ),
            (
                "00000004030201a0a1a2a3a4a5",
                "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f",
                "000102030405060772c91a36e135f8cf291ca894085c87e3cc15c439c9e43a3ba091d56e10400916",
            ),
            (
                "00000005040302a0a1a2a3a4a5",
                "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f20",
                "000102030405060751b1e5f44a197d1da46b0f8e2d282ae871e838bb64da8596574adaa76fbd9fb0c5",
            ),
        ] {
            let (nonce, packet, out) = (bytes(nonce), bytes(packet), bytes(out));
            let (aad, plain) = packet.split_at(8);
            let mut text = plain.to_vec();
            let mut tag = [0u8; 8];
            seal(&aes, &nonce, aad, &mut text, &mut tag).unwrap();
            assert_eq!([aad, &text, &tag].concat(), out);
            open(&aes, &nonce, aad, &mut text, &tag).unwrap();
            assert_eq!(text, plain);
        }
    }

    #[test]
    fn a_changed_message_header_or_tag_is_refused_and_left_as_it_was() {
        let aes = Aes::new(&[3; 16]).unwrap();
        let nonce = [9u8; 13];
        let mut text = *b"a frame of data, 33 bytes long..";
        let mut tag = [0u8; 8];
        seal(&aes, &nonce, b"header", &mut text, &mut tag).unwrap();
        let sealed = text;
        for at in 0..text.len() {
            let mut changed = sealed;
            changed[at] ^= 1;
            assert_eq!(open(&aes, &nonce, b"header", &mut changed, &tag), Err(Error::Forged));
            let mut expected = sealed;
            expected[at] ^= 1;
            assert_eq!(changed, expected, "the ciphertext is given back");
        }
        let mut copy = sealed;
        assert_eq!(open(&aes, &nonce, b"Header", &mut copy, &tag), Err(Error::Forged));
        let mut bad = tag;
        bad[7] ^= 0x80;
        assert_eq!(open(&aes, &nonce, b"header", &mut copy, &bad), Err(Error::Forged));
        assert_eq!(open(&aes, &[9; 6], b"", &mut copy, &tag), Err(Error::Length));
        assert_eq!(open(&aes, &nonce, b"", &mut copy, &tag[..5]), Err(Error::Length));
        // No data, and a long header (past 0xff00 bytes).
        let header = vec![7u8; 0xff10];
        let mut empty = [];
        seal(&aes, &nonce, &header, &mut empty, &mut tag).unwrap();
        // (Python's `cryptography`, AESCCM, gives the same.)
        assert_eq!(tag.to_vec(), bytes("ce8259986317d30b"));
        open(&aes, &nonce, &header, &mut empty, &tag).unwrap();
        // A 7-byte nonce (L = 8) and a 16-byte tag, the same way.
        let aes1 = Aes::new(&[3; 16]).unwrap();
        let mut text = *b"hello world, eighteen";
        let mut long_tag = [0u8; 16];
        seal(&aes1, &[1; 7], &[b'x'; 40], &mut text, &mut long_tag).unwrap();
        assert_eq!([&text[..], &long_tag].concat(), bytes("2434e1418781f81f2717ea2c9c2863a2015a35afa7fd7de8bca6002ed3432c295d2247e68d"));
        // A message too long for its length field (L = 2).
        let mut huge = vec![0u8; 0x1_0000];
        assert_eq!(seal(&aes, &nonce, b"", &mut huge, &mut tag), Err(Error::Length));
    }
}
