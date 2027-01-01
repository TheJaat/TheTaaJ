//! Wi-Fi above the card (K218): what a station does with 802.11 frames
//! once a driver has them, written as bytes in and bytes out, so all of
//! it is tested on the host with no card. The card's driver and its
//! firmware are the `devices` lane's (MaK-WSL's half of K218); this is
//! the `network` lane's half.
//!
//! | Module | What |
//! |---|---|
//! | `frame` | the MAC header, management frames' bodies, building them |
//! | `element` | information elements: SSID, rates, the RSN element |
//! | `llc` | data frames to Ethernet frames and back, so the network service sees a Wi-Fi card as any other |
//! | `eapol` | EAPOL-Key frames |
//! | `eap` | 802.1X's EAPOL-Start and EAP packets, the peer's EAP and EAP-TLS with TLS 1.3 (RFC 9190): Enterprise networks' MSK (k218-eap-1); the authenticator's EAP server for `sim` |
//! | `keys` | WPA2's PSK, PRF and KDF, the pairwise keys, the MIC |
//! | `sae` | WPA3-Personal's SAE (commit and confirm): the PMK from a password |
//! | `handshake` | the 4-way and group key handshakes, as the station (supplicant) |
//! | `ccmp` | CCMP: data frames encrypted and checked, with replay counters; unicast robust management frames too once 802.11w is agreed (k218-wifi-2) |
//! | `bip` | BIP-CMAC-128: group-addressed robust management frames checked under the IGTK, and the SA Query frame (k218-wifi-2) |
//! | `ap` | the 4-way and group key handshakes as the access point (k218-sim-1) |
//! | `station` | scanning and joining (WPA2's PSK, or WPA3's SAE since k218-wifi-1), then Ethernet frames over CCMP; the `Radio` a card's driver gives (k218-sim-1) |
//! | `rejoin` | joining again after the link drops: the same network with backoff, then the strongest kept (k218-wifi-2) |
//! | `roam` | roaming between the access points of one network: when to scan while connected, which access point to move to (k218-wifi-3) |
//! | `keep` | the networks kept across boots: their table, sealed by the keyring, and the rules for reading and writing it (k218-wifi-1) |
//! | `sim` | simulated access points (WPA2, WPA3 or both), their networks and a radio (the `sim` feature: TheTaaJ's mac80211_hwsim) |
//!
//! No randomness of its own: the station's nonce is given (from the
//! system's random source). No allocation but the frames it builds.
//! Every frame read is bounds-checked: a bad one is an `Error`, never a
//! panic.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod ap;
pub mod bip;
pub mod ccmp;
pub mod eap;
pub mod eapol;
pub mod element;
pub mod frame;
pub mod ft;
pub mod handshake;
pub mod keep;
pub mod keys;
pub mod llc;
pub mod rejoin;
pub mod roam;
pub mod sae;
#[cfg(any(test, feature = "sim"))]
pub mod sim;
pub mod station;
pub mod tunnel;
#[cfg(test)]
mod test_ap;
#[cfg(test)]
mod tests_eap;
#[cfg(test)]
mod tests_roam;
#[cfg(test)]
mod tests_sim;
#[cfg(test)]
mod tests_station;
#[cfg(test)]
mod tests_ft;
#[cfg(test)]
mod tests_tunnel;

/// A MAC address.
pub type Mac = [u8; 6];

/// What can be wrong with a frame or a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Shorter than its fields, or a length inside it past its end.
    Truncated,
    /// Well formed, but not what this is or can read: a version, type
    /// or cipher not known.
    Unsupported,
    /// A field with a value it cannot have.
    Malformed,
    /// The MIC (or CCMP's tag) does not match: changed, or not from who
    /// holds the key. Dropped, as the standard says, with no reply.
    Mic,
    /// A replay counter or packet number not past the last one seen.
    Replay,
    /// Not the message expected at this point of a handshake.
    Unexpected,
    /// A passphrase or SSID of a length WPA2 does not allow.
    Length,
    /// The RSN element in the 4-way handshake's third message is not the
    /// one the access point's beacon had: someone in between offered a
    /// weaker cipher. The standard's answer is to leave the network.
    Downgrade,
    /// The access point answered with this status code: no.
    Refused(u16),
    /// SAE gave up: too many retransmissions or failed confirms
    /// (dot11RSNASAESync), or its send-confirm counter ran out.
    Failed,
}

/// Bytes from `data` at `at`, or `Truncated`.
pub(crate) fn take(data: &[u8], at: usize, length: usize) -> Result<&[u8], Error> {
    data.get(at..at.checked_add(length).ok_or(Error::Truncated)?).ok_or(Error::Truncated)
}

pub(crate) fn u16_le(data: &[u8], at: usize) -> Result<u16, Error> {
    Ok(u16::from_le_bytes(take(data, at, 2)?.try_into().map_err(|_| Error::Truncated)?))
}

pub(crate) fn u16_be(data: &[u8], at: usize) -> Result<u16, Error> {
    Ok(u16::from_be_bytes(take(data, at, 2)?.try_into().map_err(|_| Error::Truncated)?))
}

pub(crate) fn mac(data: &[u8], at: usize) -> Result<Mac, Error> {
    take(data, at, 6)?.try_into().map_err(|_| Error::Truncated)
}

#[cfg(test)]
pub(crate) fn hex(text: &str) -> alloc::vec::Vec<u8> {
    let text: alloc::string::String = text.split_whitespace().collect();
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}
