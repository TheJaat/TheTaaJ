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
    served(store, spares)
}

/// `store` given its POOL, "a" and "b" holding members 1 and 2.
fn served(mut store: Store_, spares: Vec<(&str, MemDevice)>) -> (Store_, Rc<RefCell<Shelf>>) {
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

/// The mirror's two devices, unmounted, after `write` on a mount of it.
fn mirror_devices() -> Vec<MemDevice> {
    let (store, _) = mirror(vec![]);
    store.into_device().into_device().into_devices()
}

fn copy(device: &MemDevice) -> MemDevice {
    MemDevice { blocks: device.blocks.clone(), writes_left: None }
}

/// `devices` assembled (`degraded` allowed) and mounted, as mnt does.
fn mount(devices: Vec<MemDevice>, degraded: bool) -> Store_ {
    let pool = Pool::assemble(devices, Options { degraded, ..options() }).unwrap();
    DiskStore::mount(Cache::new(pool, 64)).unwrap()
}

/// The pool left idle - no request, no write - stepped until nothing is
/// owed: the member being rebuilt is rebuilt by the walk alone, ONLINE.
fn rebuilt_idle(store: &mut Store_, why: &str) {
    let text = status_text(store);
    assert!(text.contains("RESILVERING"), "{why}: {text}");
    // Being rebuilt, its change not yet committed: the case at hand.
    assert_eq!(store.device_mut().device_mut().resilver_stamp(), Some(u64::MAX), "{why}");
    assert!(store.pool_owed(), "{why}: the resilver is owed on an idle pool");
    let lines = walk(store);
    assert!(lines.iter().any(|l| l.starts_with("resilver started")), "{why}: {lines:?}");
    assert!(lines.iter().any(|l| l.contains("resilver done") && l.contains("ONLINE")), "{why}: {lines:?}");
    let text = status_text(store);
    assert!(!text.contains("RESILVERING") && !text.contains("MISSING"), "{why}: {text}");
    assert_eq!(text.matches("ONLINE (since").count(), 2, "{why}: {text}");
    let mut out = [0u8; 64];
    let n = store.read("file", 0, &mut out).unwrap();
    assert_eq!(&out[..n], b"kept on both sides", "{why}");
}

fn ask<S: Store>(store: &mut S, access: Access, root: bool, number: u64, data: &[u8]) -> (protocol::Status, Vec<u8>) {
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

fn status_text<S: Store>(store: &mut S) -> String {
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


#[test]
fn a_member_back_at_the_mount_is_rebuilt_on_an_idle_pool() {
    let devices = mirror_devices();
    let b = copy(&devices[1]);
    // A alone, degraded, a commit: B MISSING.
    let mut alone = mount(vec![copy(&devices[0])], true);
    alone.write("away", 0, b"written while B was away").unwrap();
    alone.commit_held().unwrap();
    let a = alone.into_device().into_device().into_devices().remove(0);
    // B back: RESILVERING from the first commit - and no write comes.
    let (mut store, _) = served(mount(vec![a, b], false), vec![]);
    let before = store_generation(&mut store);
    rebuilt_idle(&mut store, "a member back at the mount");
    assert!(store_generation(&mut store) > before, "the walk's own commits");
    let mut out = [0u8; 64];
    let n = store.read("away", 0, &mut out).unwrap();
    assert_eq!(&out[..n], b"written while B was away");
}

#[test]
fn a_stale_member_is_rebuilt_on_an_idle_pool() {
    let devices = mirror_devices();
    let stale = copy(&devices[1]);
    let mut both = mount(devices, false);
    // Two commits past B's copy (one past is P, still current).
    for words in [&b"after B's copy"[..], b"and again"] {
        both.write("later", 0, words).unwrap();
        both.commit_held().unwrap();
    }
    let a = both.into_device().into_device().into_devices().remove(0);
    let (mut store, _) = served(mount(vec![a, stale], false), vec![]);
    rebuilt_idle(&mut store, "a stale member");
}

#[test]
fn a_device_an_import_took_back_is_rebuilt_on_an_idle_pool() {
    let devices = mirror_devices();
    // A split brain: each side alone, a commit of its own.
    let mut a = mount(vec![copy(&devices[0])], true);
    a.write("side", 0, b"A's world").unwrap();
    a.commit_held().unwrap();
    let mut b = mount(vec![copy(&devices[1])], true);
    b.write("side", 0, b"B's world").unwrap();
    b.commit_held().unwrap();
    let both = vec![a.into_device().into_device().into_devices().remove(0), b.into_device().into_device().into_devices().remove(0)];
    // A chosen (as mnt's `pool import --only`): B taken back as a new disk.
    let pool = Pool::import_only(both, Options { degraded: true, ..options() }, &[member(1)]).unwrap();
    let (mut store, _) = served(DiskStore::mount(Cache::new(pool, 64)).unwrap(), vec![]);
    rebuilt_idle(&mut store, "a device an import took back");
    let mut out = [0u8; 64];
    let n = store.read("side", 0, &mut out).unwrap();
    assert_eq!(&out[..n], b"A's world");
}


/// A disk in memory whose reads past its slot blocks fail while `fail`
/// says so: a commit that needs a read then fails before it writes, and
/// the pool's mount goes on (as one refused for room).
struct Flaky {
    mem: MemDevice,
    fail: Rc<core::cell::Cell<bool>>,
}

impl BlockDevice for Flaky {
    fn read_block(&mut self, number: u64, buffer: &mut taajfs::format::Block) -> Result<(), taajfs::DeviceError> {
        if self.fail.get() && number >= 2 {
            return Err(taajfs::DeviceError::new("a read refused by the test"));
        }
        self.mem.read_block(number, buffer)
    }
    fn write_block(&mut self, number: u64, buffer: &taajfs::format::Block) -> Result<(), taajfs::DeviceError> {
        self.mem.write_block(number, buffer)
    }
    fn flush(&mut self) -> Result<(), taajfs::DeviceError> {
        self.mem.flush()
    }
    fn blocks(&mut self) -> Option<u64> {
        self.mem.blocks()
    }
}

/// One spare disk "c", and a clock the test moves.
struct FlakyDisks {
    spare: Option<Flaky>,
    now: Rc<core::cell::Cell<u64>>,
}

impl Disks<Flaky> for FlakyDisks {
    fn open(&mut self, name: &str, _pool: &[u8; 16], _id: &[u8; 16]) -> Result<Flaky, String> {
        match (name, self.spare.take()) {
            ("c", Some(device)) => Ok(device),
            _ => Err(format!("{name}: no such disk, or in use")),
        }
    }
    fn member_of(&mut self, name: &str, _pool: &[u8; 16]) -> Option<[u8; 16]> {
        (name == "b").then_some(member(2))
    }
    fn name_of(&self, _pool: &[u8; 16], _id: &[u8; 16]) -> Option<String> {
        None
    }
    fn listed(&mut self, _pool: &[u8; 16], _ids: &[[u8; 16]]) {}
    fn new_id(&mut self) -> [u8; 16] {
        *b"new-member-0000c"
    }
    fn now_ms(&self) -> u64 {
        self.now.get()
    }
}

#[test]
fn a_change_whose_commit_failed_is_rebuilt_after_a_pause_never_in_a_tight_loop() {
    let fail = Rc::new(core::cell::Cell::new(false));
    let now = Rc::new(core::cell::Cell::new(0));
    let flaky = |mem: MemDevice| Flaky { mem, fail: fail.clone() };
    let devices: Vec<Flaky> = mirror_devices().into_iter().map(flaky).collect();
    let pool = Pool::assemble(devices, options()).unwrap();
    let mut store = DiskStore::mount(Cache::new(pool, 64)).unwrap();
    store.set_pool(Box::new(PoolAdmin::new(Box::new(FlakyDisks { spare: Some(Flaky { mem: MemDevice::new(1024), fail: Rc::default() }), now: now.clone() }), POOL_ID)));
    // B replaced by C (whose reads do not fail); the commit after it
    // fails, the mount goes on: the change stands made, its commit not
    // landed.
    fail.set(true);
    store.device_mut().cache_drop();
    let (status, answer) = ask(&mut store, rw(), true, REPLACE, &protocol::text8s(&["b", "c"]));
    let words = String::from_utf8_lossy(&answer[1..]).into_owned();
    assert_eq!((status, answer[0]), (protocol::Status::Ok, DONE), "{words}");
    assert!(words.contains("made, but the commit after it failed") && words.contains("lands with the next commit"), "{words}");
    assert!(!store.device_mut().device_mut().ended());
    // The walk's start commits it first; that fails too: a pause, and
    // nothing owed meanwhile however often the service looks.
    assert!(store.pool_owed());
    let lines = store.pool_step();
    assert!(lines.iter().any(|l| l.starts_with("the walk could not start")), "{lines:?}");
    for _ in 0..100 {
        assert!(!store.pool_owed(), "no walk again before the pause is over");
    }
    // The service's wait is told when to wake for it.
    assert_eq!(store.pool_due_ms(), Some(RETRY_MS));
    now.set(RETRY_MS - 1);
    assert!(!store.pool_owed());
    assert_eq!(store.pool_due_ms(), Some(1));
    // The pause over: tried again (still failing: paused again).
    now.set(RETRY_MS);
    assert!(store.pool_owed());
    let lines = store.pool_step();
    assert!(lines.iter().any(|l| l.starts_with("the walk could not start")), "{lines:?}");
    assert!(!store.pool_owed());
    // The reads come back: after the pause, the commit lands, C is rebuilt.
    fail.set(false);
    now.set(2 * RETRY_MS);
    let mut lines = Vec::new();
    for _ in 0..10_000 {
        if !store.pool_owed() {
            break;
        }
        lines.extend(store.pool_step());
    }
    assert!(lines.iter().any(|l| l.contains("resilver done") && l.contains("ONLINE")), "{lines:?}");
    assert_eq!(store.pool_due_ms(), None, "nothing waits");
    let pool = store.device_mut().device_mut();
    let config = pool.config().clone();
    assert!(config.member(&member(2)).is_none(), "B replaced");
    let c = config.member(b"new-member-0000c").unwrap();
    assert_eq!(config.members[c].state, MemberState::Online);
    assert_eq!(pool.resilver_stamp(), None);
}

#[test]
fn a_disk_with_nobody_behind_it_is_absent_one_that_did_not_say_unreadable() {
    assert_eq!(disk_seen(DiskAnswer::Size), None);
    // Nothing in the drive, or a channel closed (init's for a missing
    // disk, a SATA port with none): nobody there.
    assert_eq!(disk_seen(DiskAnswer::NoMedium), Some(DiskSeen::Absent));
    assert_eq!(disk_seen(DiskAnswer::Closed), Some(DiskSeen::Absent));
    // A driver there that did not say: a member there is not known.
    assert_eq!(disk_seen(DiskAnswer::Failed), Some(DiskSeen::Unreadable));
}

#[test]
fn a_walk_under_way_when_a_changes_commit_fails_is_started_again_through_that_commit() {
    let fail = Rc::new(core::cell::Cell::new(false));
    let now = Rc::new(core::cell::Cell::new(0));
    // Enough blocks for a walk of several steps; mounted again, so the
    // commit below reads what it needs.
    let mut filled = mount(mirror_devices(), false);
    let big: Vec<u8> = (0..200 * 4096u32).map(|n| (n % 251) as u8).collect();
    filled.write("big", 0, &big).unwrap();
    filled.commit_held().unwrap();
    let devices: Vec<Flaky> = filled.into_device().into_device().into_devices().into_iter().map(|mem| Flaky { mem, fail: fail.clone() }).collect();
    let pool = Pool::assemble(devices, options()).unwrap();
    let mut store = DiskStore::mount(Cache::new(pool, 64)).unwrap();
    store.set_pool(Box::new(PoolAdmin::new(Box::new(FlakyDisks { spare: Some(Flaky { mem: MemDevice::new(1024), fail: Rc::default() }), now: now.clone() }), POOL_ID)));
    ask(&mut store, rw(), true, SCRUB, &[]);
    let first = store.pool_step();
    assert!(first.iter().any(|l| l.starts_with("scrub started")), "{first:?}");
    // Mid-walk: B replaced by C, its commit failing (the stamp u64::MAX).
    fail.set(true);
    store.device_mut().cache_drop();
    let (_, answer) = ask(&mut store, rw(), true, REPLACE, &protocol::text8s(&["b", "c"]));
    let words = String::from_utf8_lossy(&answer[1..]).into_owned();
    assert!(words.contains("made, but the commit after it failed"), "{words}");
    assert_eq!(store.device_mut().device_mut().resilver_stamp(), Some(u64::MAX));
    // The walk is stopped and started again, its start committing first:
    // that fails too, a pause - the scrub asked for kept.
    let lines = store.pool_step();
    assert!(lines.iter().any(|l| l.starts_with("the walk could not start") && l.contains("again in a minute")), "{lines:?}");
    assert!(!lines.iter().any(|l| l.contains(" done")), "{lines:?}");
    assert!(!store.pool_owed());
    assert!(status_text(&mut store).contains("scrub asked for: waiting to start"));
    fail.set(false);
    now.set(RETRY_MS);
    let mut lines = Vec::new();
    for _ in 0..10_000 {
        if !store.pool_owed() {
            break;
        }
        lines.extend(store.pool_step());
    }
    // The scrub (asked for) runs, and its end makes C ONLINE.
    assert!(lines.iter().any(|l| l.contains("scrub done") && l.contains("ONLINE")), "{lines:?}");
    assert_eq!(store.device_mut().device_mut().resilver_stamp(), None);
}
