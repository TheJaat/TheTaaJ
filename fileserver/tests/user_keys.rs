//! Per-user keys through the file service (K184, k184-2): USER_KEY on a
//! TaajFS volume made with them, as the log-in will use it - the volume's
//! id, a home given a user's key, the key added and removed - and what a
//! file of theirs answers without it (Locked).

use std::cell::Cell;
use std::rc::Rc;

use crypto::{Ours, Suite};
use fileserver::protocol::{self, Request, Status, MESSAGE_MAX};
use fileserver::{serve, serve_admin, Access, DiskStore};
use taajfs::cache::Cache;
use taajfs::device::MemDevice;
use taajfs::format::FEATURE_USER_KEYS;
use taajfs::seal::{Crypto, Sealed, WRAPPED_SIZE};
use taajfs::{format_encrypted, format_encrypted_with};

const ID: [u8; 16] = *b"fileserver-keys!";
const ANN: u16 = 1001;
const ANN_KEY: [u8; 32] = [0xA1; 32];

#[derive(Clone)]
struct Test(Rc<Cell<u64>>);

impl Crypto for Test {
    fn seal(&mut self, key: &[u8; 32], aad: &[u8], data: &mut [u8]) -> [u8; 16] {
        Ours::chacha20poly1305_seal(key, &[0; 12], aad, data)
    }
    fn open(&mut self, key: &[u8; 32], aad: &[u8], data: &mut [u8], tag: &[u8; 16]) -> bool {
        Ours::chacha20poly1305_open(key, &[0; 12], aad, data, tag).is_ok()
    }
    fn blake2b(&mut self, out: &mut [u8], key: &[u8], data: &[u8]) {
        Ours::blake2b(out, key, data).expect("1 to 64 bytes");
    }
    fn random(&mut self, out: &mut [u8]) {
        for byte in out {
            self.0.set(self.0.get().wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407));
            *byte = (self.0.get() >> 33) as u8;
        }
    }
}

type Store = DiskStore<Cache<Sealed<MemDevice, Test>>>;

fn made(user_keys: bool) -> Store {
    let crypto = Test(Rc::new(Cell::new(7)));
    let master = [3u8; 32];
    let wrapped = [0u8; WRAPPED_SIZE];
    let mut sealed = Sealed::create(MemDevice::new(2048), crypto, 2048, &master, ID, "test key", &wrapped).unwrap();
    let total = sealed.blocks();
    if user_keys {
        sealed.start_user_keys().unwrap();
        format_encrypted_with(&mut sealed, total, ID, FEATURE_USER_KEYS).unwrap();
    } else {
        format_encrypted(&mut sealed, total, ID).unwrap();
    }
    DiskStore::mount(Cache::new(sealed, 64)).unwrap()
}

fn admin(store: &mut Store, root: bool, name: &str, number: u64, data: &[u8]) -> (Status, Vec<u8>) {
    let mut message = [0u8; MESSAGE_MAX];
    let n = Request { op: protocol::USER_KEY, name, number, data }.encode(&mut message).unwrap();
    let mut reply = [0u8; MESSAGE_MAX];
    let length = serve_admin(store, Access::ReadWrite, root, &message[..n], &mut reply).expect("an admin request");
    (Status::from_u8(reply[0]), reply[1..length].to_vec())
}

fn ask(store: &mut Store, op: u8, name: &str, data: &[u8]) -> (Status, Vec<u8>) {
    let mut message = [0u8; MESSAGE_MAX];
    let n = Request { op, name, number: 0, data }.encode(&mut message).unwrap();
    let mut reply = [0u8; MESSAGE_MAX];
    let length = serve(store, Access::ReadWrite, &message[..n], &mut reply);
    (Status::from_u8(reply[0]), reply[1..length].to_vec())
}

fn key_data(user: u16, key: &[u8; 32]) -> Vec<u8> {
    let mut data = user.to_le_bytes().to_vec();
    data.extend_from_slice(key);
    data
}

#[test]
fn a_users_home_opens_only_while_the_log_in_has_given_their_key() {
    let mut store = made(true);
    // The volume's id: what the log-in asks keyd to derive the key for.
    assert_eq!(admin(&mut store, true, "", protocol::USER_KEY_VOLUME, &[]), (Status::Ok, ID.to_vec()));
    // useradd: the home made, given ann's key.
    assert_eq!(ask(&mut store, protocol::MKDIR, "home", &[]).0, Status::Ok);
    assert_eq!(ask(&mut store, protocol::MKDIR, "home/ann", &[]).0, Status::Ok);
    assert_eq!(admin(&mut store, true, "home/ann", protocol::USER_KEY_SET, &ANN.to_le_bytes()).0, Status::Ok);
    // Without her key, nothing can be made in it.
    assert_eq!(ask(&mut store, protocol::WRITE, "home/ann/diary", b"page one").0, Status::Locked);
    // The log-in: her key added; her file written and read.
    assert_eq!(admin(&mut store, true, "", protocol::USER_KEY_ADD, &key_data(ANN, &ANN_KEY)).0, Status::Ok);
    let text = b"ann's diary, page one. ".repeat(300);
    assert_eq!(ask(&mut store, protocol::WRITE, "home/ann/diary", &text[..1000]).0, Status::Ok);
    assert_eq!(ask(&mut store, protocol::READ, "home/ann/diary", &[]).1, &text[..1000]);
    // Her last session ends: the key removed. Her file: Locked, but there.
    assert_eq!(admin(&mut store, true, "", protocol::USER_KEY_REMOVE, &ANN.to_le_bytes()).0, Status::Ok);
    assert_eq!(ask(&mut store, protocol::READ, "home/ann/diary", &[]).0, Status::Locked);
    assert_eq!(ask(&mut store, protocol::STAT, "home/ann/diary", &[]).0, Status::Ok);
    // Logged in again: the same key opens it.
    assert_eq!(admin(&mut store, true, "", protocol::USER_KEY_ADD, &key_data(ANN, &ANN_KEY)).0, Status::Ok);
    assert_eq!(ask(&mut store, protocol::READ, "home/ann/diary", &[]).1, &text[..1000]);
}

#[test]
fn user_key_is_refused_where_it_may_not_be_asked_or_means_nothing() {
    let mut store = made(true);
    // Not on an opened file's channel; not a bad request.
    assert_eq!(admin(&mut store, false, "", protocol::USER_KEY_VOLUME, &[]).0, Status::NotPermitted);
    assert_eq!(admin(&mut store, true, "", protocol::USER_KEY_ADD, &[1, 2, 3]).0, Status::BadRequest);
    assert_eq!(admin(&mut store, true, "", protocol::USER_KEY_ADD, &key_data(0, &ANN_KEY)).0, Status::BadRequest, "user 0 is no user");
    assert_eq!(admin(&mut store, true, "", 9, &[]).0, Status::BadRequest);
    // A directory with something in it keeps the key it has.
    assert_eq!(ask(&mut store, protocol::MKDIR, "full", &[]).0, Status::Ok);
    assert_eq!(ask(&mut store, protocol::WRITE, "full/x", b"x").0, Status::Ok);
    assert_eq!(admin(&mut store, true, "full", protocol::USER_KEY_SET, &ANN.to_le_bytes()).0, Status::NotEmpty);
    // A volume made without per-user keys: NotSupported, every one.
    let mut plain = made(false);
    for (number, data) in [(protocol::USER_KEY_VOLUME, vec![]), (protocol::USER_KEY_ADD, key_data(ANN, &ANN_KEY)), (protocol::USER_KEY_REMOVE, ANN.to_le_bytes().to_vec())] {
        assert_eq!(admin(&mut plain, true, "", number, &data).0, Status::NotSupported);
    }
}

/// Two sessions of one user (k184-3, MaK-WSL's review in mailbox 290):
/// the first to end keeps the key for the other; only the last takes it
/// back. A second session with another key is refused and not counted.
#[test]
fn a_users_key_stays_until_their_last_session_ends() {
    let mut store = made(true);
    assert_eq!(ask(&mut store, protocol::MKDIR, "home", &[]).0, Status::Ok);
    assert_eq!(ask(&mut store, protocol::MKDIR, "home/ann", &[]).0, Status::Ok);
    assert_eq!(admin(&mut store, true, "home/ann", protocol::USER_KEY_SET, &ANN.to_le_bytes()).0, Status::Ok);
    // Two terminals: two log-ins, the same key.
    assert_eq!(admin(&mut store, true, "", protocol::USER_KEY_ADD, &key_data(ANN, &ANN_KEY)).0, Status::Ok);
    assert_eq!(admin(&mut store, true, "", protocol::USER_KEY_ADD, &key_data(ANN, &ANN_KEY)).0, Status::Ok);
    assert_eq!(ask(&mut store, protocol::WRITE, "home/ann/notes", b"from the first terminal").0, Status::Ok);
    // Another key for her: refused, and not a session more.
    assert_eq!(admin(&mut store, true, "", protocol::USER_KEY_ADD, &key_data(ANN, &[0xEE; 32])).0, Status::Exists);
    assert_eq!(ask(&mut store, protocol::READ, "home/ann/notes", &[]).1, b"from the first terminal", "the loaded key is still hers");
    // One terminal logs out: the other still reads and writes.
    assert_eq!(admin(&mut store, true, "", protocol::USER_KEY_REMOVE, &ANN.to_le_bytes()).0, Status::Ok);
    assert_eq!(ask(&mut store, protocol::READ, "home/ann/notes", &[]).1, b"from the first terminal");
    assert_eq!(ask(&mut store, protocol::WRITE, "home/ann/more", b"from the second").0, Status::Ok);
    // The last one: locked, the refused key having counted for nothing.
    assert_eq!(admin(&mut store, true, "", protocol::USER_KEY_REMOVE, &ANN.to_le_bytes()).0, Status::Ok);
    assert_eq!(ask(&mut store, protocol::READ, "home/ann/notes", &[]).0, Status::Locked);
    assert_eq!(ask(&mut store, protocol::READ, "home/ann/more", &[]).0, Status::Locked);
    // A remove with no session left changes nothing, and is not an error.
    assert_eq!(admin(&mut store, true, "", protocol::USER_KEY_REMOVE, &ANN.to_le_bytes()).0, Status::Ok);
    // Back: one log-in opens both files.
    assert_eq!(admin(&mut store, true, "", protocol::USER_KEY_ADD, &key_data(ANN, &ANN_KEY)).0, Status::Ok);
    assert_eq!(ask(&mut store, protocol::READ, "home/ann/more", &[]).1, b"from the second");
}
