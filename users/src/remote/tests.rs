//! users::remote's host tests (K185 step 4, logind-1): the proof checked
//! field by field, the key lists, a session id used once, the limits,
//! and who may come in.

use super::*;
use crate::{Hash, Params, Start, User, SALT};
use alloc::format;
use alloc::string::ToString;
use alloc::vec;
use ssh::wire;

const ANN_SEED: [u8; 32] = [1; 32];
const BOB_SEED: [u8; 32] = [2; 32];

fn public(seed: &[u8; 32]) -> PublicKey {
    PublicKey::Ed25519(crypto::ed25519::public(seed))
}

fn line(seed: &[u8; 32], comment: &str) -> String {
    format!("{} {}", public(seed).line(), comment)
}

/// What a client signs (RFC 4252 7), field by field, so each can be made
/// wrong on its own.
struct Request<'a> {
    session: &'a [u8],
    kind: u8,
    user: &'a str,
    service: &'a str,
    method: &'a str,
    signed: bool,
    algorithm: &'a str,
    blob: Vec<u8>,
}

impl<'a> Request<'a> {
    fn new(session: &'a [u8], user: &'a str, key: &PublicKey) -> Request<'a> {
        Request { session, kind: 50, user, service: "ssh-connection", method: "publickey", signed: true, algorithm: key.algorithm(), blob: key.blob() }
    }

    fn bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        wire::string(&mut out, self.session);
        wire::byte(&mut out, self.kind);
        wire::string(&mut out, self.user.as_bytes());
        wire::string(&mut out, self.service.as_bytes());
        wire::string(&mut out, self.method.as_bytes());
        wire::boolean(&mut out, self.signed);
        wire::string(&mut out, self.algorithm.as_bytes());
        wire::string(&mut out, &self.blob);
        out
    }
}

fn signed_by(seed: &[u8; 32], bytes: &[u8]) -> [u8; 64] {
    crypto::ed25519::sign(seed, bytes)
}

#[test]
fn a_good_proof_gives_its_session_id() {
    let ann = public(&ANN_SEED);
    let session = [7u8; 32];
    let bytes = Request::new(&session, "ann", &ann).bytes();
    assert_eq!(check_proof("ann", &ann, &bytes, &signed_by(&ANN_SEED, &bytes)), Ok(session));
}

/// The ssh crate's own server checks the same bytes: a proof the server
/// took is one logind takes. Built here as the server builds it
/// (server.rs's authenticate: the session id, then the payload up to the
/// signature), from a whole USERAUTH_REQUEST with its signature.
#[test]
fn the_bytes_the_server_checks_are_the_bytes_logind_checks() {
    let ann = public(&ANN_SEED);
    let session = [9u8; 32];
    let mut payload = vec![50u8];
    wire::string(&mut payload, b"ann");
    wire::string(&mut payload, b"ssh-connection");
    wire::string(&mut payload, b"publickey");
    wire::boolean(&mut payload, true);
    wire::string(&mut payload, keys::ED25519.as_bytes());
    wire::string(&mut payload, &ann.blob());
    let mut signed = Vec::new();
    wire::string(&mut signed, &session);
    signed.extend_from_slice(&payload);
    let signature = signed_by(&ANN_SEED, &signed);
    assert_eq!(signed, Request::new(&session, "ann", &ann).bytes());
    assert_eq!(check_proof("ann", &ann, &signed, &signature), Ok(session));
}

/// The ssh crate's real client and server, in memory (sshd-4): the
/// proof the server hands its caller in `Question::Login` - what sshd
/// passes to logind - is one `check_proof` takes, for this user and key
/// only, and its session id is the connection's. So the two sides agree
/// on the bytes by running them, not only by building them alike.
#[test]
fn the_proof_a_real_server_gives_is_one_logind_takes() {
    use crypto::Ours;
    use ssh::{Client, Config, Question, Server, ServerConfig};
    let ann = public(&ANN_SEED);
    let identity = |seed: [u8; 32]| keys::Identity { seed, public: crypto::ed25519::public(&seed), comment: String::new() };
    let mut client = Client::<Ours>::new(Config { user: String::from("ann"), command: String::from("true"), identity: identity(ANN_SEED).into(), random: [0x61; 32], host_keys: String::new() });
    let mut server = Server::<Ours>::new(ServerConfig { hosts: vec![identity([0x21; 32]).into()], random: [0x62; 32] });
    let mut proofs = Vec::new();
    for _ in 0..10_000 {
        if client.receive(&server.take_output()).is_err() || client.is_finished() || client.error().is_some() {
            break;
        }
        if client.host_key().is_some() {
            let _ = client.trust_host_key();
        }
        let _ = server.receive(&client.take_output());
        match server.question().cloned() {
            Some(Question::Login { user, key, proof }) => {
                assert_eq!((user.as_str(), key), ("ann", ann));
                proofs.extend(proof);
                let _ = server.answer(true);
            }
            Some(_) => {
                // Logged in: the proof is all this test wanted.
                break;
            }
            None => {}
        }
        if server.user().is_some() {
            break;
        }
    }
    assert_eq!(proofs.len(), 1, "the client signed once");
    let proof = &proofs[0];
    assert!(proof.signed.len() <= 175, "a proof fits login.idl's bytes8 with room: {} bytes", proof.signed.len());
    let id = check_proof("ann", &ann, &proof.signed, &proof.signature).expect("logind takes the server's proof");
    // The session id in it is the connection's: the first 4 + 32 bytes.
    assert_eq!(&proof.signed[4..36], &id);
    // And for nobody else, nor another key.
    assert_eq!(check_proof("bob", &ann, &proof.signed, &proof.signature), Err(ProofError::OtherUser));
    assert_eq!(check_proof("ann", &public(&BOB_SEED), &proof.signed, &proof.signature), Err(ProofError::OtherKey));
    let mut changed = proof.signature;
    changed[0] ^= 1;
    assert_eq!(check_proof("ann", &ann, &proof.signed, &changed), Err(ProofError::BadSignature));
}

#[test]
fn a_proof_for_another_name_key_or_request_is_refused_however_good_its_signature() {
    let ann = public(&ANN_SEED);
    let bob = public(&BOB_SEED);
    let session = [7u8; 32];
    let check = |request: &Request, user: &str, key: &PublicKey, seed: &[u8; 32]| {
        let bytes = request.bytes();
        check_proof(user, key, &bytes, &signed_by(seed, &bytes))
    };
    // Ann's proof shown for bob: her name in it.
    assert_eq!(check(&Request::new(&session, "ann", &ann), "bob", &ann, &ANN_SEED), Err(ProofError::OtherUser));
    // Bob's key's proof shown as ann's key.
    assert_eq!(check(&Request::new(&session, "ann", &bob), "ann", &ann, &BOB_SEED), Err(ProofError::OtherKey));
    // Signed by bob over a request naming ann's key.
    assert_eq!(check(&Request::new(&session, "ann", &ann), "ann", &ann, &BOB_SEED), Err(ProofError::BadSignature));
    let mut other = Request::new(&session, "ann", &ann);
    other.service = "ssh-userauth";
    assert_eq!(check(&other, "ann", &ann, &ANN_SEED), Err(ProofError::OtherRequest));
    let mut other = Request::new(&session, "ann", &ann);
    other.method = "password";
    assert_eq!(check(&other, "ann", &ann, &ANN_SEED), Err(ProofError::OtherRequest));
    // A question (no signature in the request) is not a proof.
    let mut other = Request::new(&session, "ann", &ann);
    other.signed = false;
    assert_eq!(check(&other, "ann", &ann, &ANN_SEED), Err(ProofError::OtherRequest));
    let mut other = Request::new(&session, "ann", &ann);
    other.algorithm = "ssh-rsa";
    assert_eq!(check(&other, "ann", &ann, &ANN_SEED), Err(ProofError::OtherKey));
    let mut other = Request::new(&session, "ann", &ann);
    other.kind = 51;
    assert_eq!(check(&other, "ann", &ann, &ANN_SEED), Err(ProofError::Malformed));
    // A session id of another length.
    let short = [7u8; 20];
    assert_eq!(check(&Request::new(&short, "ann", &ann), "ann", &ann, &ANN_SEED), Err(ProofError::Malformed));
    // A name that only begins as the user's.
    assert_eq!(check(&Request::new(&session, "anne", &ann), "ann", &ann, &ANN_SEED), Err(ProofError::OtherUser));
}

#[test]
fn a_signature_of_another_session_does_not_do() {
    let ann = public(&ANN_SEED);
    let one = Request::new(&[1u8; 32], "ann", &ann).bytes();
    let two = Request::new(&[2u8; 32], "ann", &ann).bytes();
    assert_eq!(check_proof("ann", &ann, &two, &signed_by(&ANN_SEED, &one)), Err(ProofError::BadSignature));
}

#[test]
fn a_proof_cut_short_or_with_more_after_it_is_malformed() {
    let ann = public(&ANN_SEED);
    let bytes = Request::new(&[7u8; 32], "ann", &ann).bytes();
    for cut in 0..bytes.len() {
        let short = &bytes[..cut];
        let got = check_proof("ann", &ann, short, &signed_by(&ANN_SEED, short));
        assert!(got.is_err(), "cut at {cut}");
    }
    let mut longer = bytes.clone();
    longer.push(0);
    assert_eq!(check_proof("ann", &ann, &longer, &signed_by(&ANN_SEED, &longer)), Err(ProofError::Malformed));
}

#[test]
fn a_session_id_is_taken_once_and_the_oldest_forgotten_past_the_limit() {
    let mut used = Used::new();
    assert!(used.take(&[1; 32]));
    assert!(!used.take(&[1; 32]));
    assert!(used.take(&[2; 32]));
    let id = |n: usize| {
        let mut id = [0u8; 32];
        id[..8].copy_from_slice(&(n as u64).to_le_bytes());
        id[31] = 0xee;
        id
    };
    for n in 0..USED_KEPT {
        assert!(used.take(&id(n)));
    }
    // [1; 32] and [2; 32] were the oldest: forgotten. The rest are kept.
    assert!(!used.take(&id(USED_KEPT - 1)));
    assert!(!used.take(&id(5)));
    assert!(used.take(&[1; 32]));
}

#[test]
fn key_lists_take_only_plain_ed25519_lines() {
    let ann = public(&ANN_SEED);
    let bob = public(&BOB_SEED);
    let text = format!(
        "# ann's keys\n\n{}\nfrom=\"10.0.0.1\" {}\nssh-rsa AAAAB3NzaC1yc2E ann@old\n   {}   \nssh-ed25519 not-base64\nssh-ed25519\n",
        line(&ANN_SEED, "ann@laptop"),
        bob.line(),
        bob.line()
    );
    assert_eq!(listed(&text), vec![ann, bob]);
    let shown = describe(&text);
    assert_eq!(shown.len(), 2);
    assert_eq!(shown[0], (1, ann.fingerprint(), "ann@laptop".to_string()));
    assert_eq!(shown[1], (2, bob.fingerprint(), String::new()));
    // A blob of another type under the ed25519 word is not a key either.
    let mut rsa_blob = Vec::new();
    wire::string(&mut rsa_blob, b"ssh-rsa");
    wire::string(&mut rsa_blob, &[0u8; 32]);
    assert_eq!(listed(&format!("ssh-ed25519 {}\n", keys::base64(&rsa_blob))), Vec::<PublicKey>::new());
    // Nor an Ed25519 blob under another type's word: the line says what
    // it is, and a line that says two things is neither.
    let blob = keys::base64(&ann.blob());
    for word in ["ssh-rsa", "ecdsa-sha2-nistp256", "sk-ssh-ed25519@openssh.com", "SSH-ED25519"] {
        assert_eq!(listed(&format!("{word} {blob} ann\n")), Vec::<PublicKey>::new(), "{word}");
    }
}

#[test]
fn a_list_reads_at_most_keys_max_keys() {
    let mut text = String::new();
    for n in 0..(KEYS_MAX + 3) {
        let mut seed = [0u8; 32];
        seed[0] = n as u8;
        seed[1] = 0x55;
        text.push_str(&line(&seed, ""));
        text.push('\n');
    }
    assert_eq!(listed(&text).len(), KEYS_MAX);
    assert_eq!(describe(&text).len(), KEYS_MAX);
}

#[test]
fn sshkey_adds_a_key_once_and_removes_by_number() {
    let ann = line(&ANN_SEED, "ann@laptop");
    let bob = line(&BOB_SEED, "ann@desk");
    let one = add_key("", &ann).unwrap();
    assert_eq!(one, format!("{ann}\n"));
    assert_eq!(add_key(&one, &ann), Err(AddKeyError::Again));
    // The same key with another comment is the same key.
    assert_eq!(add_key(&one, &line(&ANN_SEED, "other")), Err(AddKeyError::Again));
    assert_eq!(add_key(&one, &format!("restrict {ann}")), Err(AddKeyError::NotAKey));
    assert_eq!(add_key(&one, "ssh-ed25519 AAAA"), Err(AddKeyError::NotAKey));
    assert_eq!(add_key(&one, &format!("{ann}\n{bob}")), Err(AddKeyError::TooLong));
    assert_eq!(add_key(&one, &format!("{bob} {}", "x".repeat(LINE_MAX))), Err(AddKeyError::TooLong));
    // A list without its last line break gets one before the new line.
    let two = add_key(one.trim_end(), &format!("  {bob}  ")).unwrap();
    assert_eq!(two, format!("{ann}\n{bob}\n"));
    // Comments stay; the number counts keys only.
    let commented = format!("# mine\n{two}");
    assert_eq!(remove_key(&commented, 2), Some(format!("# mine\n{ann}\n")));
    assert_eq!(remove_key(&commented, 1), Some(format!("# mine\n{bob}\n")));
    assert_eq!(remove_key(&commented, 3), None);
    assert_eq!(remove_key(&commented, 0), None);
}

#[test]
fn a_full_list_takes_no_more() {
    let mut text = String::new();
    for n in 0..KEYS_MAX {
        let mut seed = [0u8; 32];
        seed[0] = n as u8;
        seed[1] = 0x66;
        text = add_key(&text, &line(&seed, "")).unwrap();
    }
    assert_eq!(add_key(&text, &line(&ANN_SEED, "")), Err(AddKeyError::Full));
}

#[test]
fn a_list_path_is_made_only_of_a_users_name() {
    assert_eq!(authorized_path("ann").as_deref(), Some("etc/ssh/authorized/ann"));
    for bad in ["", "../etc", "ann/x", "Ann", ".", "a b"] {
        assert_eq!(authorized_path(bad), None, "{bad:?}");
    }
}

#[test]
fn sessions_are_four_per_user_and_sixteen_in_all() {
    let mut sessions = Sessions::new();
    let mut ann = Vec::new();
    for _ in 0..PER_USER {
        ann.push(sessions.begin(1000).unwrap());
    }
    assert_eq!(sessions.begin(1000), Err(Refusal::UserFull));
    assert!(sessions.end(ann[0]));
    assert!(!sessions.end(ann[0]));
    assert!(sessions.begin(1000).is_ok());
    for user in 1001..1004 {
        for _ in 0..PER_USER {
            sessions.begin(user).unwrap();
        }
    }
    assert_eq!(sessions.count(), ALL);
    assert_eq!(sessions.begin(1010), Err(Refusal::Full));
    assert_eq!(sessions.room(1010), Err(Refusal::Full));
}

const QUICK: Params = Params { passes: 1, memory: 8, lanes: 1 };

fn users() -> Vec<User> {
    let user = |name: &str, number, admin| User { name: name.into(), number, admin, hash: Hash::new(b"x", [3; SALT], QUICK) };
    vec![user("root", 1000, true), user("ann", 1001, false), user("bob", 1002, false)]
}

#[test]
fn who_may_log_in() {
    let ann = public(&ANN_SEED);
    let bob = public(&BOB_SEED);
    let start = Start::Login { users: users(), from_old: false };
    assert_eq!(may_log_in(&start, "ann", &ann, &[bob, ann], false).map(|u| u.number), Ok(1001));
    // Ann's key in bob's list lets nobody in as ann; bob's list does not
    // let ann's key in as bob.
    assert_eq!(may_log_in(&start, "bob", &ann, &[bob], false), Err(Refusal::NotListed));
    assert_eq!(may_log_in(&start, "ann", &ann, &[], false), Err(Refusal::NotListed));
    assert_eq!(may_log_in(&start, "eve", &ann, &[ann], false), Err(Refusal::NoSuchUser));
    // U2: administrators only once the setting allows it.
    assert_eq!(may_log_in(&start, "root", &ann, &[ann], false), Err(Refusal::Administrator));
    assert_eq!(may_log_in(&start, "root", &ann, &[ann], true).map(|u| u.number), Ok(1000));
    // U5: no user ever made - nobody. A damaged list - nobody.
    assert_eq!(may_log_in(&Start::Open, "ann", &ann, &[ann], true), Err(Refusal::NoUsers));
    assert_eq!(may_log_in(&Start::Damaged, "ann", &ann, &[ann], true), Err(Refusal::Damaged));
    // The previous list, when it is the one used, decides as the list.
    let old = Start::Login { users: users(), from_old: true };
    assert!(may_log_in(&old, "ann", &ann, &[ann], false).is_ok());
}

#[test]
fn checks_are_limited_per_name_in_a_minute() {
    let mut checks = Checks::new();
    for _ in 0..CHECKS_PER_MINUTE {
        assert!(checks.allow("ann", 1000));
    }
    assert!(!checks.allow("ann", 59_999));
    assert!(checks.allow("bob", 59_999));
    assert!(checks.allow("ann", 61_000));
    // Many names: the oldest forgotten, the newest kept.
    for n in 0..CHECKS_KEPT {
        assert!(checks.allow(&format!("u{n}"), 62_000));
    }
    assert!(checks.recent.len() <= CHECKS_KEPT);
}

#[test]
fn only_a_session_id_keyd_signed_just_now_goes_on() {
    // K185 step 7: keyd's yes, and nothing else.
    assert_eq!(signed_just_now::<()>(Some(Ok(true))), Ok(()));
    assert_eq!(signed_just_now::<()>(Some(Ok(false))), Err(Refusal::NotSigned));
    // keyd silent or refusing, or no keyring.admin: refused all the same.
    assert_eq!(signed_just_now(Some(Err("keyd did not answer"))), Err(Refusal::Unconfirmed));
    assert_eq!(signed_just_now::<()>(None), Err(Refusal::Unconfirmed));
    // Each says why in the log, and none as another's words.
    assert_ne!(Refusal::NotSigned.describe(), Refusal::Unconfirmed.describe());
    assert_ne!(Refusal::NotSigned.describe(), Refusal::Replayed.describe());
}

/// ssh-ecdsa-1: an ECDSA P-256 key in a user's list, and its proof - from
/// the ssh crate's real client and server - checked field by field and
/// signature, as an Ed25519 key's is.
#[test]
fn an_ecdsa_key_is_listed_and_its_proof_checked() {
    use crypto::Ours;
    use ssh::keys::P256Identity;
    use ssh::{Client, Config, Question, Server, ServerConfig};
    let mut d = [0u8; 32];
    d[31] = 0x2a;
    let p256 = |d: [u8; 32]| P256Identity::new(d, String::new()).unwrap();
    let ann = PublicKey::P256(p256(d).public);
    // In the list, and in sshkey's: a line of its own type alone.
    let text = format!("{} ann@laptop\n{}\n", ann.line(), line(&BOB_SEED, ""));
    assert_eq!(listed(&text), vec![ann, public(&BOB_SEED)]);
    assert_eq!(describe(&text)[0], (1, ann.fingerprint(), "ann@laptop".to_string()));
    assert_eq!(add_key("", &ann.line()), Ok(format!("{}\n", ann.line())));
    assert_eq!(add_key(&text, &ann.line()), Err(AddKeyError::Again));
    let blob = keys::base64(&ann.blob());
    for word in ["ssh-ed25519", "ecdsa-sha2-nistp384", "ECDSA-SHA2-NISTP256"] {
        assert_eq!(listed(&format!("{word} {blob} ann\n")), Vec::<PublicKey>::new(), "{word}");
    }
    // The proof the real server hands sshd, for a 32-letter name: it fits
    // login.idl's bytes8 (255), and logind takes it.
    let user = "a".repeat(crate::NAME_MAX);
    let host = keys::Identity { seed: [0x21; 32], public: crypto::ed25519::public(&[0x21; 32]), comment: String::new() };
    let mut client = Client::<Ours>::new(Config { user: user.clone(), command: String::from("true"), identity: p256(d).into(), random: [0x61; 32], host_keys: String::new() });
    let mut server = Server::<Ours>::new(ServerConfig { hosts: vec![host.into()], random: [0x62; 32] });
    let mut proofs = Vec::new();
    for _ in 0..10_000 {
        if client.receive(&server.take_output()).is_err() || client.is_finished() || client.error().is_some() {
            break;
        }
        if client.host_key().is_some() {
            let _ = client.trust_host_key();
        }
        let _ = server.receive(&client.take_output());
        if let Some(Question::Login { key, proof, .. }) = server.question().cloned() {
            assert_eq!(key, ann);
            proofs.extend(proof);
            let _ = server.answer(true);
        }
        if server.user().is_some() {
            break;
        }
    }
    assert_eq!(proofs.len(), 1);
    let proof = &proofs[0];
    assert!(proof.signed.len() <= 255, "an ECDSA proof fits login.idl's bytes8: {} bytes", proof.signed.len());
    let id = check_proof(&user, &ann, &proof.signed, &proof.signature).expect("logind takes the ECDSA proof");
    assert_eq!(&proof.signed[4..36], &id);
    // Another key, of either type; another name; the signature changed,
    // r or s out of range.
    assert_eq!(check_proof(&user, &PublicKey::P256(p256([0x11; 32]).public), &proof.signed, &proof.signature), Err(ProofError::OtherKey));
    assert_eq!(check_proof(&user, &public(&ANN_SEED), &proof.signed, &proof.signature), Err(ProofError::OtherKey));
    assert_eq!(check_proof("ann", &ann, &proof.signed, &proof.signature), Err(ProofError::OtherUser));
    let mut changed = proof.signature;
    changed[63] ^= 1;
    assert_eq!(check_proof(&user, &ann, &proof.signed, &changed), Err(ProofError::BadSignature));
    let mut zero_r = proof.signature;
    zero_r[..32].fill(0);
    assert_eq!(check_proof(&user, &ann, &proof.signed, &zero_r), Err(ProofError::BadSignature));
    // An Ed25519 key's proof over the same request bytes names the
    // Ed25519 key: never one for the ECDSA key.
    let session = [7u8; 32];
    let bytes = Request::new(&session, "ann", &public(&ANN_SEED)).bytes();
    assert_eq!(check_proof("ann", &ann, &bytes, &signed_by(&ANN_SEED, &bytes)), Err(ProofError::OtherKey));
    // may_log_in finds the ECDSA key in a list by its whole point.
    assert!(listed(&text).iter().any(|have| crypto::ct::equal(have.raw(), ann.raw())));
}
