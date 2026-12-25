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
    // A directory with something in it keeps the key it has, unless...
    assert_eq!(ask(&mut store, protocol::MKDIR, "full", &[]).0, Status::Ok);
    assert_eq!(ask(&mut store, protocol::WRITE, "full/x", b"x").0, Status::Ok);
    // Taking a key away (0) only from an empty one; giving one to a
    // directory with files in it is a re-seal (k184-wipe-1), which needs
    // the user's key: Locked without it.
    assert_eq!(admin(&mut store, true, "full", protocol::USER_KEY_SET, &0u16.to_le_bytes()).0, Status::NotEmpty);
    assert_eq!(admin(&mut store, true, "full", protocol::USER_KEY_SET, &ANN.to_le_bytes()).0, Status::Locked);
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

/// A home made before per-user keys (k184-wipe-1): USER_KEY_SET on it,
/// not empty, begins its re-seal (answered 1) with the user's key loaded;
/// the service's steps seal each file; asked again once done, 0.
#[test]
fn an_existing_home_is_sealed_with_its_users_key_by_the_services_steps() {
    let mut store = made(true);
    assert_eq!(ask(&mut store, protocol::MKDIR, "home", &[]).0, Status::Ok);
    assert_eq!(ask(&mut store, protocol::MKDIR, "home/ann", &[]).0, Status::Ok);
    let text = b"written before her key ".repeat(200);
    assert_eq!(ask(&mut store, protocol::WRITE, "home/ann/old", &text[..2000]).0, Status::Ok);
    assert_eq!(ask(&mut store, protocol::MKDIR, "home/ann/d", &[]).0, Status::Ok);
    assert_eq!(ask(&mut store, protocol::WRITE, "home/ann/d/deep", b"deep and old").0, Status::Ok);
    // Not her key loaded: Locked, nothing begun.
    assert_eq!(admin(&mut store, true, "home/ann", protocol::USER_KEY_SET, &ANN.to_le_bytes()).0, Status::Locked);
    assert!(!fileserver::Store::reseal_owed(&store));
    // Her log-in: the key, then the home's re-seal begun.
    assert_eq!(admin(&mut store, true, "", protocol::USER_KEY_ADD, &key_data(ANN, &ANN_KEY)).0, Status::Ok);
    assert_eq!(admin(&mut store, true, "home/ann", protocol::USER_KEY_SET, &ANN.to_le_bytes()), (Status::Ok, vec![1]));
    assert_eq!(admin(&mut store, true, "home/ann", protocol::USER_KEY_SET, &ANN.to_le_bytes()), (Status::Ok, vec![1]), "under way: not begun twice");
    let mut steps = 0;
    let done = loop {
        assert!(fileserver::Store::reseal_owed(&store));
        // Answered meanwhile.
        assert_eq!(ask(&mut store, protocol::READ, "home/ann/d/deep", &[]).1, b"deep and old");
        steps += 1;
        if let Some(done) = fileserver::Store::reseal_step(&mut store) {
            break done;
        }
    };
    assert_eq!(done, fileserver::ResealStep::Done { user: ANN, files: 2, others: 0 });
    assert!(steps >= 4, "{steps}");
    assert!(!fileserver::Store::reseal_owed(&store));
    assert_eq!(admin(&mut store, true, "home/ann", protocol::USER_KEY_SET, &ANN.to_le_bytes()), (Status::Ok, vec![0]), "done: nothing begun");
    // Her last session ends: every file of hers Locked, as a new home's.
    assert_eq!(admin(&mut store, true, "", protocol::USER_KEY_REMOVE, &ANN.to_le_bytes()).0, Status::Ok);
    assert_eq!(ask(&mut store, protocol::READ, "home/ann/old", &[]).0, Status::Locked);
    assert_eq!(ask(&mut store, protocol::READ, "home/ann/d/deep", &[]).0, Status::Locked);
    assert_eq!(admin(&mut store, true, "", protocol::USER_KEY_ADD, &key_data(ANN, &ANN_KEY)).0, Status::Ok);
    assert_eq!(ask(&mut store, protocol::READ, "home/ann/old", &[]).1, &text[..2000]);
}

/// Her last session ends mid re-seal: it stops, and her next log-in's
/// USER_KEY_SET begins it again (the volume's record), to the end.
#[test]
fn a_reseal_stopped_by_a_log_out_is_begun_again_at_the_next_log_in() {
    let mut store = made(true);
    assert_eq!(ask(&mut store, protocol::MKDIR, "home", &[]).0, Status::Ok);
    assert_eq!(ask(&mut store, protocol::MKDIR, "home/ann", &[]).0, Status::Ok);
    for n in 0..5 {
        assert_eq!(ask(&mut store, protocol::WRITE, &format!("home/ann/f{n}"), b"old file").0, Status::Ok);
    }
    assert_eq!(admin(&mut store, true, "", protocol::USER_KEY_ADD, &key_data(ANN, &ANN_KEY)).0, Status::Ok);
    assert_eq!(admin(&mut store, true, "home/ann", protocol::USER_KEY_SET, &ANN.to_le_bytes()), (Status::Ok, vec![1]));
    assert!(fileserver::Store::reseal_step(&mut store).is_none());
    assert!(fileserver::Store::reseal_step(&mut store).is_none());
    assert_eq!(admin(&mut store, true, "", protocol::USER_KEY_REMOVE, &ANN.to_le_bytes()).0, Status::Ok);
    assert!(!fileserver::Store::reseal_owed(&store), "stopped with her key");
    assert_eq!(admin(&mut store, true, "", protocol::USER_KEY_ADD, &key_data(ANN, &ANN_KEY)).0, Status::Ok);
    assert_eq!(admin(&mut store, true, "home/ann", protocol::USER_KEY_SET, &ANN.to_le_bytes()), (Status::Ok, vec![1]), "still owed: begun again");
    let done = loop {
        if let Some(done) = fileserver::Store::reseal_step(&mut store) {
            break done;
        }
    };
    assert!(matches!(done, fileserver::ResealStep::Done { user: ANN, others: 0, .. }), "{done:?}");
    assert_eq!(admin(&mut store, true, "", protocol::USER_KEY_REMOVE, &ANN.to_le_bytes()).0, Status::Ok);
    for n in 0..5 {
        assert_eq!(ask(&mut store, protocol::READ, &format!("home/ann/f{n}"), &[]).0, Status::Locked, "f{n}");
    }
}

/// On an encrypted volume a wiped removal is the removal only, and says
/// so (WIPE_SEALED); nothing is owed.
#[test]
fn a_wiped_removal_on_an_encrypted_volume_says_it_only_removed() {
    let mut store = made(false);
    assert_eq!(ask(&mut store, protocol::WRITE, "disk.key", &[9; 32]).0, Status::Ok);
    let mut message = [0u8; MESSAGE_MAX];
    let n = Request { op: protocol::REMOVE, name: "disk.key", number: protocol::REMOVE_WIPED, data: &[] }.encode(&mut message).unwrap();
    let mut reply = [0u8; MESSAGE_MAX];
    let length = serve(&mut store, Access::ReadWrite, &message[..n], &mut reply);
    assert_eq!(Status::from_u8(reply[0]), Status::Ok);
    let mut said = protocol::WIPED.to_le_bytes().to_vec();
    said.push(protocol::WIPE_SEALED);
    assert_eq!(&reply[1..length], &said[..]);
    assert_eq!(ask(&mut store, protocol::STAT, "disk.key", &[]).0, Status::NotFound);
    assert!(!fileserver::Store::owed_wipe(&store));
}
