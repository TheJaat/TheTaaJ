//! SAE, Simultaneous Authentication of Equals (802.11-2020 12.4): how a
//! WPA3-Personal station and access point make a PMK from a password,
//! in two Authentication frames each way - a commit and a confirm.
//!
//! Neither side ever sends anything an eavesdropper can test password
//! guesses against: each guess needs a new exchange with the access
//! point. The PMK then feeds the 4-way handshake (`handshake`, with
//! `keys::Akm::Sae`).
//!
//! Group 19 (NIST P-256, `crypto::p256`) only. The password element
//! (PWE) is made either way the standard allows:
//! - **hash-to-element** (H2E, 12.4.4.2.3): from the SSID and password,
//!   once (`Pt`), then per pair of addresses; constant time by its
//!   construction. WPA3 requires it of new devices.
//! - **hunting and pecking** (12.4.4.2.2): the older way, for access
//!   points without H2E (and 802.11's own test vector); 40 rounds
//!   always, each round's result chosen by mask.
//!
//! The station's side is a state machine (12.4.8.6): Nothing, Committed,
//! Confirmed, Accepted. Frames go in as Authentication frame bodies (the
//! algorithm number, sequence and status first); replies come out the
//! same way. Randomness is the caller's, as for the 4-way handshake.

use crate::{take, u16_le, Error, Mac};
use alloc::boxed::Box;
use alloc::vec::Vec;
use crypto::hmac::Hmac;
use crypto::p256::{map_to_curve, EcPoint, Fp, Scalar};
use crypto::sha2::Sha256;

/// The only group: 19, NIST P-256.
pub const GROUP: u16 = 19;
/// The Authentication algorithm number of SAE.
pub const ALGORITHM: u16 = 3;

/// The status codes SAE's frames carry (Table 9-50).
pub mod status {
    pub const SUCCESS: u16 = 0;
    pub const ANTI_CLOGGING_TOKEN_REQUIRED: u16 = 76;
    pub const UNSUPPORTED_GROUP: u16 = 77;
    pub const UNKNOWN_PASSWORD_IDENTIFIER: u16 = 123;
    /// A commit whose PWE was made by hash-to-element.
    pub const HASH_TO_ELEMENT: u16 = 126;
}

/// dot11RSNASAESync: how many retransmissions, retransmitted commits and
/// failed confirms are allowed before the exchange is given up.
pub const SYNC_MAX: u8 = 5;
/// Hunting and pecking's rounds: at least 40, all of them done whatever
/// round finds the point, so their number says nothing of the password.
const HUNTING_ROUNDS: u8 = 40;

/// How many random values may be refused before the source is.
const DRAWS: usize = 32;

/// Element ID Extension elements SAE's frames carry.
const EXTENSION: u8 = 255;
const PASSWORD_IDENTIFIER: u8 = 33;
const TOKEN_CONTAINER: u8 = 93;

/// P-256's prime, as hunting and pecking's KDF context.
const PRIME: [u8; 32] = [
    0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
];

/// The larger address, then the smaller.
fn ordered(a: &Mac, b: &Mac) -> [u8; 12] {
    let (high, low) = if a > b { (a, b) } else { (b, a) };
    let mut out = [0u8; 12];
    out[..6].copy_from_slice(high);
    out[6..].copy_from_slice(low);
    out
}

/// H2E's password token PT: a point from the SSID, the password and the
/// password identifier (if the network uses them). Derived once per
/// network and kept; each access point's PWE comes from it.
pub struct Pt(EcPoint);

impl Pt {
    pub fn derive(ssid: &[u8], password: &[u8], identifier: Option<&[u8]>) -> Pt {
        let mut ikm = Vec::with_capacity(password.len() + identifier.map_or(0, <[u8]>::len));
        ikm.extend_from_slice(password);
        ikm.extend_from_slice(identifier.unwrap_or(&[]));
        let mut seed = [0u8; 32];
        crypto::hkdf::extract::<Sha256>(ssid, &ikm, &mut seed);
        crypto::ct::wipe(&mut ikm);
        // Each u from 48 bytes: the prime's length and half again, so its
        // reduction mod p is near uniform.
        let mut value = [0u8; 48];
        let mut point = EcPoint::IDENTITY;
        for label in [&b"SAE Hash to Element u1 P1"[..], b"SAE Hash to Element u2 P2"] {
            // (48 bytes of SHA-256's HKDF: never too long.)
            let _ = crypto::hkdf::expand::<Sha256>(&seed, label, &mut value);
            point = point.add(&map_to_curve(Fp::reduce(&value)));
        }
        crypto::ct::wipe(&mut value);
        crypto::ct::wipe(&mut seed);
        Pt(point)
    }

    /// The PWE for two addresses: PT times (H(0, max || min) mod (r-1)) + 1.
    pub fn pwe(&self, a: &Mac, b: &Mac) -> EcPoint {
        let mut value = [0u8; 32];
        crypto::hkdf::extract::<Sha256>(&[0; 32], &ordered(a, b), &mut value);
        self.0.multiply(&Scalar::from_hash_nonzero(&value))
    }
}

/// Hunting and pecking's PWE (12.4.4.2.2). None only if 40 rounds find
/// no point, which is about one chance in 2^40.
pub fn hunting_and_pecking(password: &[u8], identifier: Option<&[u8]>, a: &Mac, b: &Mac) -> Option<EcPoint> {
    let key = ordered(a, b);
    let mut found = 0u64;
    let mut x = Fp::reduce(&[]);
    let mut odd = 0u64;
    let mut seed = [0u8; 32];
    let mut value = [0u8; 32];
    for counter in 1..=HUNTING_ROUNDS {
        let mut mac = Hmac::<Sha256>::new(&key);
        mac.update(password);
        mac.update(identifier.unwrap_or(&[]));
        mac.update(&[counter]);
        mac.finish_into(&mut seed);
        crate::keys::kdf_sha256(&seed, b"SAE Hunting and Pecking", &PRIME, &mut value);
        let (candidate, in_range) = Fp::from_bytes_masked(&value);
        let good = in_range & candidate.is_x_mask();
        let first = good & !found;
        x = Fp::select(first, candidate, x);
        // The seed's low bit is y's.
        let parity = 0u64.wrapping_sub(u64::from(seed[31] & 1));
        odd = (parity & first) | (odd & !first);
        found |= good;
    }
    crypto::ct::wipe(&mut seed);
    crypto::ct::wipe(&mut value);
    (found != 0).then(|| EcPoint::from_x(x, odd & 1))
}

/// Where the exchange is (12.4.8.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Nothing,
    /// Our commit sent.
    Committed,
    /// The peer's commit taken, our confirm sent.
    Confirmed,
    /// The peer's confirm checked: the PMK is ready.
    Accepted,
    /// Given up.
    Failed,
}

/// What to do after a frame.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// Send this Authentication frame body.
    Send(Vec<u8>),
    /// Done: the PMK, and its PMKID (for the association request's RSN
    /// element and PMK caching).
    Accepted { pmk: [u8; 32], pmkid: [u8; 16] },
}

/// One station's SAE exchange with one access point.
pub struct Sae {
    pwe: EcPoint,
    h2e: bool,
    identifier: Option<Vec<u8>>,
    random: Box<dyn FnMut() -> [u8; 32] + Send>,
    state: State,
    rand: Scalar,
    scalar: Scalar,
    element: [u8; 64],
    peer: Option<(Scalar, [u8; 64])>,
    token: Option<Vec<u8>>,
    tokens: u8,
    sync: u8,
    send_confirm: u16,
    kck: [u8; 32],
    pmk: [u8; 32],
    pmkid: [u8; 16],
}

impl Drop for Sae {
    fn drop(&mut self) {
        self.rand.wipe();
        crypto::ct::wipe(&mut self.kck);
        crypto::ct::wipe(&mut self.pmk);
    }
}

impl Sae {
    /// With hash-to-element: `pt` for the network, the two addresses.
    /// `random` gives 32 random bytes each call (the system's source).
    /// `Length` if the password identifier is over 253 bytes (an element
    /// holds 255, with its extension ID).
    pub fn new(pt: &Pt, station: Mac, ap: Mac, identifier: Option<&[u8]>, random: impl FnMut() -> [u8; 32] + Send + 'static) -> Result<Sae, Error> {
        check_identifier(identifier)?;
        Ok(Sae::with_pwe(pt.pwe(&station, &ap), true, identifier, Box::new(random)))
    }

    /// With hunting and pecking, for an access point without H2E.
    pub fn hunting(password: &[u8], station: Mac, ap: Mac, identifier: Option<&[u8]>, random: impl FnMut() -> [u8; 32] + Send + 'static) -> Result<Sae, Error> {
        check_identifier(identifier)?;
        let pwe = hunting_and_pecking(password, identifier, &station, &ap).ok_or(Error::Failed)?;
        Ok(Sae::with_pwe(pwe, false, identifier, Box::new(random)))
    }

    fn with_pwe(pwe: EcPoint, h2e: bool, identifier: Option<&[u8]>, random: Box<dyn FnMut() -> [u8; 32] + Send>) -> Sae {
        let zero = Scalar::reduce(&[]);
        Sae {
            pwe,
            h2e,
            identifier: identifier.map(<[u8]>::to_vec),
            random,
            state: State::Nothing,
            rand: zero,
            scalar: zero,
            element: [0; 64],
            peer: None,
            token: None,
            tokens: 0,
            sync: 0,
            send_confirm: 0,
            kck: [0; 32],
            pmk: [0; 32],
            pmkid: [0; 16],
        }
    }

    pub fn state(&self) -> State {
        self.state
    }

    /// A random scalar with 1 < s < r. A value outside is drawn again;
    /// `Failed` after `DRAWS` of them - a source that broken (each value
    /// fails about once in 2^32) is not random.
    fn draw(&mut self) -> Result<Scalar, Error> {
        for _ in 0..DRAWS {
            let mut bytes = (self.random)();
            let scalar = Scalar::from_bytes(&bytes).filter(|s| s.above_one());
            crypto::ct::wipe(&mut bytes);
            if let Some(scalar) = scalar {
                return Ok(scalar);
            }
        }
        Err(Error::Failed)
    }

    /// Starts the exchange: our commit (12.4.5.3). rand and mask are
    /// drawn; the commit scalar is their sum, the commit element the
    /// inverse of mask times the PWE.
    pub fn commit(&mut self) -> Result<Vec<u8>, Error> {
        if self.state != State::Nothing {
            return Err(Error::Unexpected);
        }
        for _ in 0..DRAWS {
            self.rand = self.draw()?;
            let mut mask = self.draw()?;
            self.scalar = self.rand.add(mask);
            let element = self.pwe.multiply(&mask).negate();
            mask.wipe();
            if let (true, Some(bytes)) = (self.scalar.above_one(), element.to_bytes()) {
                self.element = bytes;
                self.state = State::Committed;
                return Ok(self.commit_frame());
            }
        }
        Err(Error::Failed)
    }

    fn commit_frame(&self) -> Vec<u8> {
        let status = if self.h2e { status::HASH_TO_ELEMENT } else { status::SUCCESS };
        let mut out = header(1, status);
        out.extend_from_slice(&GROUP.to_le_bytes());
        if let (false, Some(token)) = (self.h2e, &self.token) {
            out.extend_from_slice(token);
        }
        out.extend_from_slice(&self.scalar.to_bytes());
        out.extend_from_slice(&self.element);
        if let Some(identifier) = &self.identifier {
            extension(&mut out, PASSWORD_IDENTIFIER, identifier);
        }
        if let (true, Some(token)) = (self.h2e, &self.token) {
            extension(&mut out, TOKEN_CONTAINER, token);
        }
        out
    }

    fn confirm_frame(&mut self) -> Result<Vec<u8>, Error> {
        let (peer_scalar, peer_element) = self.peer.ok_or(Error::Unexpected)?;
        self.send_confirm = self.send_confirm.checked_add(1).filter(|&sc| sc < u16::MAX).ok_or(Error::Failed)?;
        let confirm = confirm(&self.kck, self.send_confirm, &self.scalar, &self.element, &peer_scalar, &peer_element);
        let mut out = header(2, status::SUCCESS);
        out.extend_from_slice(&self.send_confirm.to_le_bytes());
        out.extend_from_slice(&confirm);
        Ok(out)
    }

    /// Counts a retransmission or a failure; gives up past the limit.
    fn count(&mut self) -> Result<(), Error> {
        self.sync += 1;
        if self.sync > SYNC_MAX {
            self.state = State::Failed;
            return Err(Error::Failed);
        }
        Ok(())
    }

    /// The retransmission timer ran out: our last frame again.
    pub fn timeout(&mut self) -> Result<Vec<u8>, Error> {
        match self.state {
            State::Committed => {
                self.count()?;
                Ok(self.commit_frame())
            }
            State::Confirmed => {
                self.count()?;
                self.confirm_frame()
            }
            State::Failed => Err(Error::Failed),
            _ => Err(Error::Unexpected),
        }
    }

    /// Takes an Authentication frame body from the access point. An error
    /// other than `Failed` or `Refused` means the frame is dropped and the
    /// exchange goes on.
    pub fn receive(&mut self, body: &[u8]) -> Result<Step, Error> {
        if self.state == State::Failed {
            return Err(Error::Failed);
        }
        if u16_le(body, 0)? != ALGORITHM {
            return Err(Error::Unsupported);
        }
        let sequence = u16_le(body, 2)?;
        let code = u16_le(body, 4)?;
        let rest = &body[6..];
        match (sequence, self.state) {
            (1, State::Committed) => self.peer_commit(code, rest),
            (1, State::Confirmed) => {
                // Its commit again: our confirm was lost.
                let (scalar, element) = self.parse_commit(code, rest)?;
                let same = self.peer.is_some_and(|(s, e)| s.equal(scalar) && e == element);
                if !same {
                    return Err(Error::Unexpected);
                }
                self.count()?;
                Ok(Step::Send(self.confirm_frame()?))
            }
            (2, State::Confirmed) => self.peer_confirm(code, rest),
            _ => Err(Error::Unexpected),
        }
    }

    fn fail(&mut self, error: Error) -> Error {
        self.state = State::Failed;
        error
    }

    /// The commit's scalar and element, checked; the status first.
    fn parse_commit(&self, code: u16, rest: &[u8]) -> Result<(Scalar, [u8; 64]), Error> {
        let expected = if self.h2e { status::HASH_TO_ELEMENT } else { status::SUCCESS };
        if code != expected {
            return Err(Error::Unexpected);
        }
        if u16_le(rest, 0)? != GROUP {
            return Err(Error::Unsupported);
        }
        let scalar: &[u8; 32] = take(rest, 2, 32)?.try_into().map_err(|_| Error::Truncated)?;
        let element: [u8; 64] = take(rest, 34, 64)?.try_into().map_err(|_| Error::Truncated)?;
        // The scalar in 1 < s < r; the element a point of the curve (and
        // so not the identity, which has no x and y).
        let scalar = Scalar::from_bytes(scalar).filter(|s| s.above_one()).ok_or(Error::Malformed)?;
        EcPoint::from_bytes(&element).ok_or(Error::Malformed)?;
        Ok((scalar, element))
    }

    fn peer_commit(&mut self, code: u16, rest: &[u8]) -> Result<Step, Error> {
        match code {
            status::ANTI_CLOGGING_TOKEN_REQUIRED => return self.anti_clogging(rest),
            status::UNSUPPORTED_GROUP | status::UNKNOWN_PASSWORD_IDENTIFIER => return Err(self.fail(Error::Refused(code))),
            status::SUCCESS | status::HASH_TO_ELEMENT => {}
            other => return Err(self.fail(Error::Refused(other))),
        }
        let (scalar, element) = self.parse_commit(code, rest)?;
        // Our own commit sent back: a reflection (12.4.5.4).
        if scalar.equal(self.scalar) || crypto::ct::equal(&element, &self.element) {
            return Err(Error::Malformed);
        }
        let point = EcPoint::from_bytes(&element).ok_or(Error::Malformed)?;
        // K = rand (scalar PWE + element); k its x.
        let shared = self.pwe.multiply(&scalar).add(&point).multiply(&self.rand);
        let mut k = shared.to_bytes().ok_or(Error::Malformed)?;
        let mut keyseed = [0u8; 32];
        crypto::hkdf::extract::<Sha256>(&[0; 32], &k[..32], &mut keyseed);
        let context = self.scalar.add(scalar).to_bytes();
        let mut keys = [0u8; 64];
        crate::keys::kdf_sha256(&keyseed, b"SAE KCK and PMK", &context, &mut keys);
        self.kck.copy_from_slice(&keys[..32]);
        self.pmk.copy_from_slice(&keys[32..]);
        self.pmkid.copy_from_slice(&context[..16]);
        crypto::ct::wipe(&mut keys);
        crypto::ct::wipe(&mut keyseed);
        crypto::ct::wipe(&mut k);
        self.rand.wipe();
        self.peer = Some((scalar, element));
        self.state = State::Confirmed;
        Ok(Step::Send(self.confirm_frame()?))
    }

    /// The access point is busy: it wants its token in our commit
    /// (12.4.6). Our commit again, with the token; at most SYNC_MAX times.
    fn anti_clogging(&mut self, rest: &[u8]) -> Result<Step, Error> {
        if u16_le(rest, 0)? != GROUP {
            return Err(Error::Unsupported);
        }
        let token = if self.h2e {
            // In H2E, the token is in its container element.
            let (id, length, extension) = (*take(rest, 2, 1)?.first().ok_or(Error::Truncated)?, *take(rest, 3, 1)?.first().ok_or(Error::Truncated)?, *take(rest, 4, 1)?.first().ok_or(Error::Truncated)?);
            if id != EXTENSION || extension != TOKEN_CONTAINER || length == 0 {
                return Err(Error::Malformed);
            }
            take(rest, 5, length as usize - 1)?
        } else {
            &rest[2..]
        };
        if token.is_empty() {
            return Err(Error::Malformed);
        }
        self.tokens += 1;
        if self.tokens > SYNC_MAX {
            return Err(self.fail(Error::Failed));
        }
        self.token = Some(token.to_vec());
        Ok(Step::Send(self.commit_frame()))
    }

    fn peer_confirm(&mut self, code: u16, rest: &[u8]) -> Result<Step, Error> {
        if code != status::SUCCESS {
            return Err(Error::Unexpected);
        }
        let send_confirm = u16_le(rest, 0)?;
        let theirs: &[u8] = take(rest, 2, 32)?;
        let (peer_scalar, peer_element) = self.peer.ok_or(Error::Unexpected)?;
        let mut expected = confirm(&self.kck, send_confirm, &peer_scalar, &peer_element, &self.scalar, &self.element);
        let good = crypto::ct::equal(&expected, theirs);
        crypto::ct::wipe(&mut expected);
        if !good {
            // Counted: a peer (or someone) cannot make us check forever.
            self.count()?;
            return Err(Error::Mic);
        }
        self.state = State::Accepted;
        crypto::ct::wipe(&mut self.kck);
        Ok(Step::Accepted { pmk: self.pmk, pmkid: self.pmkid })
    }
}

/// An Authentication frame body's start: SAE, the sequence, the status.
fn header(sequence: u16, status: u16) -> Vec<u8> {
    let mut out = Vec::with_capacity(130);
    out.extend_from_slice(&ALGORITHM.to_le_bytes());
    out.extend_from_slice(&sequence.to_le_bytes());
    out.extend_from_slice(&status.to_le_bytes());
    out
}

fn check_identifier(identifier: Option<&[u8]>) -> Result<(), Error> {
    match identifier {
        Some(identifier) if identifier.is_empty() || identifier.len() > 253 => Err(Error::Length),
        _ => Ok(()),
    }
}

/// An Element ID Extension element; `body` at most 254 bytes (checked by
/// the callers: an identifier by `check_identifier`, a token by its
/// container's length).
fn extension(out: &mut Vec<u8>, id: u8, body: &[u8]) {
    out.push(EXTENSION);
    out.push((body.len() + 1) as u8);
    out.push(id);
    out.extend_from_slice(body);
}

/// The confirm: HMAC-SHA-256 under the KCK of the send-confirm counter,
/// the sender's scalar and element, then the receiver's (12.4.5.5).
fn confirm(kck: &[u8; 32], send_confirm: u16, scalar: &Scalar, element: &[u8; 64], peer_scalar: &Scalar, peer_element: &[u8; 64]) -> [u8; 32] {
    let mut mac = Hmac::<Sha256>::new(kck);
    mac.update(&send_confirm.to_le_bytes());
    mac.update(&scalar.to_bytes());
    mac.update(element);
    mac.update(&peer_scalar.to_bytes());
    mac.update(peer_element);
    let mut out = [0u8; 32];
    mac.finish_into(&mut out);
    out
}

#[cfg(test)]
mod tests;
