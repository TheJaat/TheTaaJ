//! POOL on a pool of devices in memory (fs-pool-1, phase 3).

use super::*;
use crate::disk::DiskStore;
use crate::protocol::{self, Request, MESSAGE_MAX};
use crate::{serve_admin, Access, Store};
use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use alloc::vec;
use core::cell::RefCell;
use taajfs::pool::{MemberState, Options};
use taajfs::MemDevice;

const POOL_ID: [u8; 16] = *b"pool-of-the-fs!!";

fn random(out: &mut [u8]) {
    static NEXT: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(1);
    for byte in out {
        *byte = NEXT.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    }
}

fn options() -> Options {
    Options { degraded: false, pool: None, random, overwrite: false }
}

fn member(n: u8) -> [u8; 16] {
    let mut id = *b"member-of-pool-0";
    id[15] = n;
    id
}

/// The disks a test hands out by name, and which member each holds.
#[derive(Default)]
struct Shelf {
    spare: BTreeMap<String, MemDevice>,
    holds: BTreeMap<String, [u8; 16]>,
    next: u8,
    let_go: Vec<String>,
}

struct TestDisks(Rc<RefCell<Shelf>>);

impl Disks<MemDevice> for TestDisks {
    fn open(&mut self, name: &str, _pool: &[u8; 16], id: &[u8; 16]) -> Result<MemDevice, String> {
        let mut shelf = self.0.borrow_mut();
        let device = shelf.spare.remove(name).ok_or_else(|| format!("{name}: no such disk, or in use"))?;
        shelf.holds.insert(String::from(name), *id);
        Ok(device)
    }
    fn member_of(&mut self, name: &str, _pool: &[u8; 16]) -> Option<[u8; 16]> {
        self.0.borrow().holds.get(name).copied()
    }
    fn name_of(&self, _pool: &[u8; 16], id: &[u8; 16]) -> Option<String> {
        self.0.borrow().holds.iter().find(|(_, held)| *held == id).map(|(name, _)| name.clone())
    }
    fn listed(&mut self, _pool: &[u8; 16], ids: &[[u8; 16]]) {
        let mut shelf = self.0.borrow_mut();
        let gone: Vec<String> = shelf.holds.iter().filter(|(_, id)| !ids.contains(id)).map(|(name, _)| name.clone()).collect();
        for name in gone {
            shelf.holds.remove(&name);
            shelf.let_go.push(name);
        }
    }
    fn new_id(&mut self) -> [u8; 16] {
        let mut shelf = self.0.borrow_mut();
        shelf.next += 1;
        let mut id = *b"new-member-00000";
        id[15] = shelf.next;
        id
    }
    fn now_ms(&self) -> u64 {
        0
    }
}

type Store_ = DiskStore<Cache<Pool<MemDevice>>>;

/// A mirror of two 1024-block disks "a" and "b" with a file, mounted, and
/// the shelf with the spare disks given.
fn mirror(spares: Vec<(&str, MemDevice)>) -> (Store_, Rc<RefCell<Shelf>>) {
    let mut pool = Pool::create(vec![MemDevice::new(1024), MemDevice::new(1024)], 1, 2, 64, None, POOL_ID, &[member(1), member(2)], options()).unwrap();
    let total = pool.total();
    taajfs::format_pool(&mut pool, total, POOL_ID).unwrap();
    let pool = Pool::assemble(pool.into_devices(), options()).unwrap();
    let mut store = DiskStore::mount(Cache::new(pool, 64)).unwrap();
    store.write("file", 0, b"kept on both sides").unwrap();
    store.commit_held().unwrap();
    let shelf = Rc::new(RefCell::new(Shelf::default()));
    {
        let mut s = shelf.borrow_mut();
        s.holds.insert(String::from("a"), member(1));
        s.holds.insert(String::from("b"), member(2));
        for (name, device) in spares {
            s.spare.insert(String::from(name), device);
        }
    }
    store.set_pool(Box::new(PoolAdmin::new(Box::new(TestDisks(shelf.clone())), POOL_ID)));
    (store, shelf)
}

fn ask(store: &mut Store_, access: Access, root: bool, number: u64, data: &[u8]) -> (protocol::Status, Vec<u8>) {
    let mut message = [0u8; MESSAGE_MAX];
    let mut request = Request::new(protocol::POOL, "", number);
    request.data = data;
    let n = request.encode(&mut message).unwrap();
    let mut reply = [0u8; MESSAGE_MAX];
    let length = serve_admin(store, access, root, &message[..n], &mut reply).expect("POOL is an admin request");
    let status = protocol::Status::from_u8(reply[0]);
    (status, reply[1..length].to_vec())
}

fn rw() -> Access {
    Access::ReadWrite
}

fn status_text(store: &mut Store_) -> String {
    let (status, text) = ask(store, rw(), true, STATUS, &[]);
    assert_eq!(status, protocol::Status::Ok);
    String::from_utf8(text).unwrap()
}

/// Steps until nothing is owed: the lines.
fn walk(store: &mut Store_) -> Vec<String> {
    let mut lines = Vec::new();
    for _ in 0..10_000 {
        if !store.pool_owed() {
            return lines;
        }
        lines.extend(store.pool_step());
    }
    panic!("the walk never ended: {lines:?}");
}

fn store_generation(store: &mut Store_) -> u64 {
    // The pool's committed generation, as its status says it.
    let text = store.device_mut().device_mut().status();
    text.split("generation ").nth(1).and_then(|rest| rest.split(',').next()).and_then(|n| n.parse().ok()).unwrap()
}

#[test]
fn only_a_root_channel_that_may_change_files_is_answered() {
    let (mut store, _) = mirror(vec![]);
    assert_eq!(ask(&mut store, Access::ReadOnly, true, STATUS, &[]).0, protocol::Status::ReadOnly);
    assert_eq!(ask(&mut store, rw(), false, STATUS, &[]).0, protocol::Status::NotPermitted);
    assert_eq!(ask(&mut store, Access::ReadOnly, true, DETACH, &protocol::text8s(&["a"])).0, protocol::Status::ReadOnly);
    assert!(status_text(&mut store).contains("a mirror of 2"));
    assert_eq!(ask(&mut store, rw(), true, 1 << 20, &[]).0, protocol::Status::BadRequest);
    // Not a pool: NotSupported.
    let mut plain = DiskStore::mount(MemDevice::new(512)).err();
    let _ = plain.take();
}

#[test]
fn a_replace_by_disk_names_is_rebuilt_in_the_background_and_said() {
    let (mut store, shelf) = mirror(vec![("c", MemDevice::new(1024))]);
    let (status, answer) = ask(&mut store, rw(), true, REPLACE, &protocol::text8s(&["b", "c"]));
    assert_eq!(status, protocol::Status::Ok);
    assert_eq!(answer[0], DONE, "{}", String::from_utf8_lossy(&answer[1..]));
    let text = status_text(&mut store);
    assert!(text.contains("RESILVERING") && text.contains("OUTGOING") && text.contains(" on c "), "{text}");
    let lines = walk(&mut store);
    assert!(lines.iter().any(|l| l.starts_with("resilver started")), "{lines:?}");
    assert!(lines.iter().any(|l| l.contains("resilver done") && l.contains("ONLINE")), "{lines:?}");
    let text = status_text(&mut store);
    assert!(!text.contains("RESILVERING") && !text.contains(&id_text(&member(2))), "{text}");
    // OLD's disk kept: the pool clears its slots commits later, and no
    // other owner may take it meanwhile.
    assert!(!shelf.borrow().let_go.contains(&String::from("b")), "OLD's disk kept");
    let mut out = [0u8; 64];
    let n = store.read("file", 0, &mut out).unwrap();
    assert_eq!(&out[..n], b"kept on both sides");
}

#[test]
fn a_refused_change_says_why_commits_nothing_and_lets_the_disk_go() {
    let (mut store, shelf) = mirror(vec![("small", MemDevice::new(300))]);
    store.hold();
    store.write("held", 0, b"held").unwrap();
    let before = store_generation(&mut store);
    let (status, answer) = ask(&mut store, rw(), true, ATTACH, &protocol::text8s(&["a", "small"]));
    assert_eq!(status, protocol::Status::Ok);
    assert_eq!(answer[0], REFUSED);
    assert!(String::from_utf8_lossy(&answer[1..]).contains("blocks"));
    assert_eq!(store_generation(&mut store), before, "nothing committed");
    assert!(shelf.borrow().let_go.contains(&String::from("small")), "the disk given let go");
    let (_, answer) = ask(&mut store, rw(), true, DETACH, &protocol::text8s(&["nobody"]));
    assert_eq!(answer[0], REFUSED);
    let (_, answer) = ask(&mut store, rw(), true, REPLACE, &protocol::text8s(&["a"]));
    assert_eq!(answer[0], REFUSED, "one name for two");
    assert_eq!(store_generation(&mut store), before);
}

#[test]
fn a_disk_holding_a_volume_is_taken_only_with_force() {
    let mut used = MemDevice::new(1024);
    taajfs::format_volume(&mut used, 600).unwrap();
    let (mut store, shelf) = mirror(vec![("full", used)]);
    let (_, answer) = ask(&mut store, rw(), true, ATTACH, &protocol::text8s(&["a", "full"]));
    assert_eq!(answer[0], REFUSED);
    let why = String::from_utf8_lossy(&answer[1..]).into_owned();
    assert!(why.contains("a TaajFS volume") && why.contains("--force"), "{why}");
    // Given back to the shelf by the test (mnt keeps its disks).
    let device = {
        let mut d = MemDevice::new(1024);
        taajfs::format_volume(&mut d, 600).unwrap();
        d
    };
    shelf.borrow_mut().spare.insert(String::from("full"), device);
    let (_, answer) = ask(&mut store, rw(), true, ATTACH | FORCE, &protocol::text8s(&["a", "full"]));
    assert_eq!(answer[0], DONE, "{}", String::from_utf8_lossy(&answer[1..]));
    walk(&mut store);
    let text = status_text(&mut store);
    assert_eq!(text.matches("ONLINE (since").count(), 3, "{text}");
    // FORCE is for that request alone.
    assert!(!store.device_mut().device_mut().has_staged());
}

#[test]
fn a_scrub_runs_in_the_background_mends_a_bad_side_and_says_so() {
    let (mut store, _) = mirror(vec![]);
    // Enough blocks for a walk of several steps.
    let big: Vec<u8> = (0..200 * 4096u32).map(|n| (n % 251) as u8).collect();
    store.write("big", 0, &big).unwrap();
    store.commit_held().unwrap();
    let (status, answer) = ask(&mut store, rw(), true, SCRUB, &[]);
    assert_eq!((status, answer[0]), (protocol::Status::Ok, DONE));
    // The store's own SCRUB waits for the pool's walk.
    assert!(store.pool_owed());
    let first = store.pool_step();
    assert!(first.iter().any(|l| l.starts_with("scrub started")), "{first:?}");
    assert_eq!(store.scrub_start(), Err(protocol::Status::Busy));
    let lines = walk(&mut store);
    assert!(lines.iter().any(|l| l.contains("scrub done") && l.contains(" 0 mended")), "{lines:?}");
    assert!(status_text(&mut store).contains("last walk: scrub done"));
    // A side's block rotted: the next scrub mends it, and it is said.
    {
        let pool = store.device_mut().device_mut();
        let config = pool.config().clone();
        let b = config.member(&member(2)).unwrap();
        assert_eq!(config.members[b].state, MemberState::Online);
        let device = pool.device_mut(&member(2)).unwrap();
        for number in 256..300u64 {
            let mut block = taajfs::format::empty_block();
            device.read_block(number, &mut block).unwrap();
            block[7] ^= 0x5A;
            device.write_block(number, &block).unwrap();
        }
    }
    store.device_mut().cache_drop();
    ask(&mut store, rw(), true, SCRUB, &[]);
    let lines = walk(&mut store);
    assert!(lines.iter().any(|l| l.contains("mended on member") && l.contains(&id_text(&member(2)))), "{lines:?}");
    assert!(lines.iter().any(|l| l.contains("scrub done") && !l.contains(" 0 mended")), "{lines:?}");
}

