//! The pool's tests (fs-pool-1, docs/design/taajfs-pools.md part 5, the
//! pools' list): crash models with several members, members failing,
//! bit rot healed, degraded mounts, assembly, torn slot blocks, split
//! brain, generations, the configuration being written, format safety.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::*;
use crate::device::DeviceError;
use crate::format::{block_check, empty_block, Block, Superblock, BLOCK_SIZE, FEATURE_COPIES, FEATURE_ENCRYPTED, FEATURE_RECORD, SUPER_A, SUPER_B};
use crate::volume::{format_pool, Error, Volume};

/// Requests (writes and flushes) left before the power goes, shared by
/// every member of a test's pool; and every request made, counted.
#[derive(Clone, Default)]
struct Power {
    left: Rc<Cell<Option<usize>>>,
    made: Rc<Cell<usize>>,
}

/// A disk in memory with a write cache, for a pool's member: what
/// `CachingDisk` is, with the power shared by the members (one count of
/// requests across them all), a block that may land in part (any of its
/// eight sectors: a 512e disk writes them in any order), and faults to
/// make: writes and flushes failing from a request on, reads of some
/// blocks failing. Sparse: a block never written is zeros.
#[derive(Clone)]
struct Disk {
    size: u64,
    blocks: BTreeMap<u64, Box<Block>>,
    cached: Vec<(u64, Box<Block>)>,
    power: Power,
    /// Writes and flushes fail once `power.made` reaches it.
    fail_from: Option<usize>,
    /// Reads of these blocks fail.
    bad_reads: BTreeSet<u64>,
    discarded: Vec<(u64, u64)>,
}

const POWER_LOST: DeviceError = DeviceError::new("simulated power loss");
const FAILING: DeviceError = DeviceError::new("simulated failing disk");

impl Disk {
    fn new(size: u64) -> Disk {
        Disk { size, blocks: BTreeMap::new(), cached: Vec::new(), power: Power::default(), fail_from: None, bad_reads: BTreeSet::new(), discarded: Vec::new() }
    }

    fn request(&mut self) -> Result<(), DeviceError> {
        if self.fail_from.is_some_and(|from| self.power.made.get() >= from) {
            return Err(FAILING);
        }
        if let Some(left) = self.power.left.get() {
            if left == 0 {
                return Err(POWER_LOST);
            }
            self.power.left.set(Some(left - 1));
        }
        self.power.made.set(self.power.made.get() + 1);
        Ok(())
    }

    /// The power goes: of each cached write, the sectors `landed` says
    /// (a mask of the eight) reach the medium.
    fn lose_power(&mut self, mut landed: impl FnMut(u64) -> u8) {
        for (number, block) in std::mem::take(&mut self.cached) {
            let mask = landed(number);
            let medium = self.blocks.entry(number).or_insert_with(|| Box::new(empty_block()));
            for sector in 0..8 {
                if mask & (1 << sector) != 0 {
                    let range = sector * 512..(sector + 1) * 512;
                    medium[range.clone()].copy_from_slice(&block[range]);
                }
            }
        }
    }

    /// Back on, nothing failing: a fresh power for the next mount.
    fn fresh(mut self) -> Disk {
        self.power = Power::default();
        self.fail_from = None;
        self.cached.clear();
        self
    }

    /// Block `number` as on the medium.
    fn medium(&self, number: u64) -> Block {
        self.blocks.get(&number).map_or_else(empty_block, |b| **b)
    }

    fn rot(&mut self, number: u64) {
        let block = self.blocks.entry(number).or_insert_with(|| Box::new(empty_block()));
        block[100] ^= 0x5a;
    }
}

impl BlockDevice for Disk {
    fn read_block(&mut self, number: u64, buffer: &mut Block) -> Result<(), DeviceError> {
        if self.bad_reads.contains(&number) {
            return Err(DeviceError::new("simulated bad sector"));
        }
        if number >= self.size {
            return Err(DeviceError::new("read past the end"));
        }
        *buffer = match self.cached.iter().rev().find(|(n, _)| *n == number) {
            Some((_, block)) => **block,
            None => self.medium(number),
        };
        Ok(())
    }

    fn write_block(&mut self, number: u64, buffer: &Block) -> Result<(), DeviceError> {
        self.request()?;
        if number >= self.size {
            return Err(DeviceError::new("write past the end"));
        }
        self.cached.push((number, Box::new(*buffer)));
        Ok(())
    }

    fn flush(&mut self) -> Result<(), DeviceError> {
        self.request()?;
        for (number, block) in std::mem::take(&mut self.cached) {
            self.blocks.insert(number, block);
        }
        Ok(())
    }

    fn discard(&mut self, first: u64, count: u64) -> Result<(), DeviceError> {
        self.discarded.push((first, count));
        Ok(())
    }

    fn discards(&mut self) -> bool {
        true
    }

    fn blocks(&mut self) -> Option<u64> {
        Some(self.size)
    }
}

/// Random bytes for epochs: a counter mixed, the same in every run.
fn random(bytes: &mut [u8]) {
    static NEXT: AtomicU64 = AtomicU64::new(0x9e37_79b9_7f4a_7c15);
    for byte in bytes.iter_mut() {
        let mut x = NEXT.fetch_add(0x9e37_79b9_7f4a_7c15, Ordering::Relaxed);
        x ^= x >> 31;
        x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
        *byte = (x >> 56) as u8;
    }
}

fn options(degraded: bool) -> Options {
    Options { degraded, pool: None, random }
}

const POOL_ID: [u8; 16] = *b"pool-of-the-test";

fn member_id(n: usize) -> [u8; 16] {
    let mut id = *b"member-000000000";
    id[15] = b'a' + n as u8;
    id
}

/// A shape of a pool: K columns of n sides, stripe unit S.
#[derive(Clone, Copy, Debug)]
struct Shape {
    columns: u16,
    sides: u16,
    unit: u32,
}

const MIRROR2: Shape = Shape { columns: 1, sides: 2, unit: 64 };
const MIRROR3: Shape = Shape { columns: 1, sides: 3, unit: 64 };
const STRIPE2: Shape = Shape { columns: 2, sides: 1, unit: 64 };
const STRIPE3: Shape = Shape { columns: 3, sides: 1, unit: 1 };
const RAID10: Shape = Shape { columns: 2, sides: 2, unit: 64 };
const RAID10_UNIT1: Shape = Shape { columns: 2, sides: 2, unit: 1 };

/// Member disks of `blocks` each, a pool made on them in `shape`, its
/// volume made: the disks, flushed.
fn made(shape: Shape, blocks: u64) -> Vec<Disk> {
    let count = usize::from(shape.columns) * usize::from(shape.sides);
    let disks = (0..count).map(|_| Disk::new(blocks)).collect();
    let ids: Vec<[u8; 16]> = (0..count).map(member_id).collect();
    let mut pool = Pool::create(disks, shape.columns, shape.sides, shape.unit, None, POOL_ID, &ids, options(false)).unwrap();
    let total = pool.total();
    format_pool(&mut pool, total, POOL_ID).unwrap();
    pool.into_devices()
}

fn mount(disks: Vec<Disk>) -> Volume<Pool<Disk>> {
    try_mount(disks, false).unwrap_or_else(|e| panic!("no mount: {e}"))
}

fn try_mount(disks: Vec<Disk>, degraded: bool) -> Result<Volume<Pool<Disk>>, String> {
    let pool = Pool::assemble(disks, options(degraded))?;
    Volume::mount(pool).map_err(|e| e.to_string())
}

/// Why `disks` do not mount.
fn refusal(disks: Vec<Disk>, degraded: bool) -> String {
    match try_mount(disks, degraded) {
        Ok(_) => panic!("mounted"),
        Err(why) => why,
    }
}

fn contents<D: BlockDevice>(v: &mut Volume<D>, path: &str) -> Vec<u8> {
    let file = v.lookup(path).unwrap();
    v.read_all(&file).unwrap()
}

/// Bytes that differ from block to block.
fn pattern(length: usize, seed: u8) -> Vec<u8> {
    (0..length).map(|n| (n as u8).wrapping_mul(31).wrapping_add(seed).wrapping_add((n / BLOCK_SIZE) as u8 * 13)).collect()
}

/// The volume on the pool checked whole, as fsck does.
fn clean<D: BlockDevice>(device: &mut D, said: &str) {
    let report = crate::check::check(device).unwrap_or_else(|e| panic!("{said}: not checkable: {e}"));
    assert!(report.is_clean(), "{said}: {:?}", report.problems);
}

fn disks_of(v: Volume<Pool<Disk>>) -> Vec<Disk> {
    v.into_device().into_devices()
}

fn pool_disks(pool: &Pool<Disk>) -> Vec<Disk> {
    pool.members.iter().map(|m| m.device.clone()).collect()
}

#[test]
fn a_mirror_is_made_written_and_mounted_again_from_its_members_in_any_order() {
    let mut v = mount(made(MIRROR2, 2048));
    assert!(v.superblock().features() & FEATURE_POOL != 0);
    v.put("hello", b"world").unwrap();
    v.put("big", &pattern(300 * BLOCK_SIZE + 5, 7)).unwrap();
    let mut disks = disks_of(v);
    disks.reverse();
    let mut v = mount(disks);
    assert_eq!(contents(&mut v, "hello"), b"world");
    assert_eq!(contents(&mut v, "big"), pattern(300 * BLOCK_SIZE + 5, 7));
    let mut pool = v.into_device();
    clean(&mut pool, "a mirror");
    // Each side alone holds the whole volume.
    for side in 0..2 {
        let one = vec![pool_disks(&pool)[side].clone()];
        assert!(refusal(one.clone(), false).contains("degraded"));
        let mut v = try_mount(one, true).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(contents(&mut v, "big"), pattern(300 * BLOCK_SIZE + 5, 7), "side {side}");
    }
}

#[test]
fn every_shape_reads_back_what_it_wrote() {
    for shape in [MIRROR2, MIRROR3, STRIPE2, STRIPE3, RAID10, RAID10_UNIT1] {
        let mut v = mount(made(shape, 4096));
        for n in 0..20u8 {
            v.put(&format!("f{n}"), &pattern(n as usize * 1000 + 17, n)).unwrap();
        }
        let mut v = mount(disks_of(v));
        for n in 0..20u8 {
            assert_eq!(contents(&mut v, &format!("f{n}")), pattern(n as usize * 1000 + 17, n), "{shape:?}");
        }
        clean(&mut v.into_device(), &format!("{shape:?}"));
    }
}

// ---- crash models: a cut at every request --------------------------------

/// Which sectors of a cached write reach the medium when the power goes,
/// for member `member`'s block `number`.
type Landing = fn(usize, u64, u64) -> u8;

fn mix(member: usize, number: u64, seed: u64) -> u64 {
    let mut x = (member as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ number.wrapping_mul(0xbf58_476d_1ce4_e5b9) ^ seed.wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^= x >> 29;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^ (x >> 32)
}

/// The landing models: each member its own subset of what it held.
const LANDINGS: [(&str, Landing); 5] = [
    ("nothing", |_, _, _| 0),
    ("everything", |_, _, _| 0xff),
    ("even members", |member, _, _| if member % 2 == 0 { 0xff } else { 0 }),
    ("whole blocks at random", |member, number, seed| if mix(member, number, seed) & 1 == 0 { 0xff } else { 0 }),
    // Any subset of the eight sectors: torn slot blocks among them.
    ("sectors at random", |member, number, seed| mix(member, number, seed) as u8),
];

/// What the volume holds: every name the workload uses, with its contents
/// or none.
type State = Vec<Option<Vec<u8>>>;

const NAMES: [&str; 4] = ["a", "b", "c", "d"];

fn state<D: BlockDevice>(v: &mut Volume<D>) -> State {
    NAMES
        .iter()
        .map(|name| match v.lookup(name) {
            Ok(file) => Some(v.read_all(&file).unwrap()),
            Err(Error::NotFound) => None,
            Err(e) => panic!("{name}: {e}"),
        })
        .collect()
}

/// The workload: commits of the kinds a volume makes, small and big,
/// creating, overwriting and deleting.
fn step<D: BlockDevice>(v: &mut Volume<D>, n: usize) -> Result<(), Error> {
    match n {
        0 => v.put("a", b"first"),
        1 => v.put("b", &pattern(40 * BLOCK_SIZE + 3, 1)),
        2 => v.write_at("b", 5 * BLOCK_SIZE as u64, &pattern(3 * BLOCK_SIZE, 2)).map(|_| ()),
        3 => v.put("c", &pattern(9000, 3)),
        4 => v.delete("a"),
        5 => v.put("d", &pattern(20 * BLOCK_SIZE, 4)),
        _ => v.truncate("b", 7 * BLOCK_SIZE as u64 + 11),
    }
}

const STEPS: usize = 7;

fn cached(pool: Pool<Disk>) -> crate::Cache<Pool<Disk>> {
    // Small: the cache writes back early to make room.
    crate::Cache::new(pool, 24)
}

fn mount_cached(disks: Vec<Disk>, degraded: bool) -> Result<Volume<crate::Cache<Pool<Disk>>>, String> {
    let pool = Pool::assemble(disks, options(degraded))?;
    Volume::mount(cached(pool)).map_err(|e| e.to_string())
}

fn cached_disks(v: Volume<crate::Cache<Pool<Disk>>>) -> Vec<Disk> {
    v.into_device().into_device().into_devices()
}

/// How the volume sits on the pool in a crash model: through the cache
/// (whose flush is a durable run: the slot block reaches each member as a
/// write and its flush), or on the pool itself (as tfstool mounts it: the
/// slot written to every member, then one flush of them all - so a cut
/// can tear it on every member at once).
trait Way {
    type D: BlockDevice;
    fn mount(disks: Vec<Disk>, degraded: bool) -> Result<Volume<Self::D>, String>;
    fn disks(v: Volume<Self::D>) -> Vec<Disk>;
}

struct Cached;
struct Bare;

impl Way for Cached {
    type D = crate::Cache<Pool<Disk>>;
    fn mount(disks: Vec<Disk>, degraded: bool) -> Result<Volume<Self::D>, String> {
        mount_cached(disks, degraded)
    }
    fn disks(v: Volume<Self::D>) -> Vec<Disk> {
        cached_disks(v)
    }
}

impl Way for Bare {
    type D = Pool<Disk>;
    fn mount(disks: Vec<Disk>, degraded: bool) -> Result<Volume<Self::D>, String> {
        try_mount(disks, degraded)
    }
    fn disks(v: Volume<Self::D>) -> Vec<Disk> {
        disks_of(v)
    }
}

/// The workload on `disks` until a request fails: the states after each
/// acknowledged step (the first, before any), and the step that failed.
fn run(disks: Vec<Disk>, power: &Power, fail: Option<(usize, usize)>) -> (Vec<Disk>, Vec<State>, Option<usize>) {
    run_as::<Cached>(disks, power, fail, false)
}

fn run_as<W: Way>(disks: Vec<Disk>, power: &Power, fail: Option<(usize, usize)>, degraded: bool) -> (Vec<Disk>, Vec<State>, Option<usize>) {
    let mut disks = disks;
    for disk in &mut disks {
        disk.power = power.clone();
    }
    if let Some((member, from)) = fail {
        disks[member].fail_from = Some(from);
    }
    let template = disks.clone();
    let mut v = match W::mount(disks, degraded) {
        Ok(v) => v,
        // Cut while the mount restored the slot rule: nothing changed.
        Err(_) => return (template, Vec::new(), Some(0)),
    };
    let mut states = vec![state(&mut v)];
    let mut failed = None;
    for n in 0..STEPS {
        if step(&mut v, n).is_err() {
            failed = Some(n);
            break;
        }
        states.push(state(&mut v));
    }
    (W::disks(v), states, failed)
}

/// After a cut: each member keeps what `landing` says, and the pool
/// mounts with the state before the step cut or after it, checks clean,
/// takes another commit, and mounts with it again.
fn after_cut<W: Way>(disks: Vec<Disk>, sides: usize, degraded: bool, landing: Landing, seed: u64, allowed: &[State], said: &str) {
    let disks: Vec<Disk> = disks
        .into_iter()
        .enumerate()
        .map(|(member, mut disk)| {
            disk.lose_power(|number| landing(member, number, seed));
            disk.fresh()
        })
        .collect();
    let mut v = W::mount(disks, degraded).unwrap_or_else(|e| panic!("{said}: no mount: {e}"));
    let found = state(&mut v);
    assert!(allowed.contains(&found), "{said}: a state no commit made: {found:?}");
    v.put("after", b"the cut").unwrap_or_else(|e| panic!("{said}: no commit after: {e}"));
    let disks = W::disks(v);
    let mut v = W::mount(disks.clone(), degraded).unwrap_or_else(|e| panic!("{said}: no mount after: {e}"));
    assert_eq!(state(&mut v), found, "{said}");
    assert_eq!(contents(&mut v, "after"), b"the cut", "{said}");
    clean(&mut v.into_device(), said);
    each_side_alone(disks, sides, &found, said);
}

/// After a commit acknowledged with every member good, each side of
/// every column holds it whole: one side of each column, the others left
/// out, mounts degraded with that state (the slot rule: a member that
/// missed a slot write before the cut got it back at the mount).
fn each_side_alone(disks: Vec<Disk>, sides: usize, found: &State, said: &str) {
    if sides < 2 {
        return;
    }
    for side in 0..sides {
        let alone: Vec<Disk> = disks.iter().enumerate().filter(|(n, _)| n % sides == side).map(|(_, d)| d.clone()).collect();
        let mut v = mount_cached(alone, true).unwrap_or_else(|e| panic!("{said}: side {side} alone: no mount: {e}"));
        assert_eq!(&state(&mut v), found, "{said}: side {side} alone");
        assert_eq!(contents(&mut v, "after"), b"the cut", "{said}: side {side} alone");
        clean(&mut v.into_device(), &format!("{said}: side {side} alone"));
    }
}

/// Every cut of the workload on `shape`, under every landing model: the
/// number of cuts.
fn cuts(shape: Shape, blocks: u64) -> usize {
    cuts_as::<Cached>(shape, blocks, None)
}

/// The same, the volume on the pool by `W`, and with member `left_out`
/// (if given) not there: mounted degraded throughout.
fn cuts_as<W: Way>(shape: Shape, blocks: u64, left_out: Option<usize>) -> usize {
    let mut base = made(shape, blocks);
    if let Some(member) = left_out {
        base.remove(member);
    }
    let degraded = left_out.is_some();
    let sides = if degraded { 1 } else { usize::from(shape.sides) };
    let power = Power::default();
    let (_, full, failed) = run_as::<W>(base.clone(), &power, None, degraded);
    assert_eq!(failed, None, "{shape:?}: the workload runs whole");
    assert_eq!(full.len(), STEPS + 1);
    let requests = power.made.get();
    let mut count = 0;
    for cut in 0..requests {
        for (name, landing) in LANDINGS {
            let power = Power { left: Rc::new(Cell::new(Some(cut))), made: Rc::default() };
            let (disks, states, failed) = run_as::<W>(base.clone(), &power, None, degraded);
            let allowed: Vec<State> = match failed {
                // The states before and after the step cut.
                Some(n) => full[n..=n + 1].to_vec(),
                None => vec![full[STEPS].clone()],
            };
            assert_eq!(states[..], full[..states.len()], "{shape:?}: the workload's own states");
            after_cut::<W>(disks, sides, degraded, landing, cut as u64, &allowed, &format!("{shape:?}, cut at request {cut} of {requests}, {name}"));
            count += 1;
        }
    }
    count
}

#[test]
fn a_cut_at_every_request_of_commits_on_a_mirror_leaves_a_committed_state() {
    let count = cuts(MIRROR2, 640);
    eprintln!("mirror of 2: {count} cuts");
}

#[test]
fn a_cut_at_every_request_of_commits_on_a_stripe_leaves_a_committed_state() {
    let count = cuts(STRIPE2, 640);
    eprintln!("stripe of 2: {count} cuts");
}

#[test]
fn a_cut_at_every_request_of_commits_on_a_stripe_of_mirrors_leaves_a_committed_state() {
    let count = cuts(RAID10_UNIT1, 640);
    eprintln!("2x2 stripe of mirrors: {count} cuts");
}

#[test]
fn a_cut_at_every_request_without_the_cache_leaves_a_committed_state() {
    // The slot block written to every member before one flush: torn on
    // all of them at once by the sector model.
    let mirror = cuts_as::<Bare>(MIRROR2, 640, None);
    let raid10 = cuts_as::<Bare>(RAID10, 640, None);
    let one = cuts_as::<Bare>(Shape { columns: 1, sides: 1, unit: 64 }, 640, None);
    eprintln!("without the cache: mirror of 2 {mirror}, 2x2 {raid10}, one device {one} cuts");
}

#[test]
fn a_cut_at_every_request_of_a_degraded_mirror_leaves_a_committed_state() {
    let bare = cuts_as::<Bare>(MIRROR2, 640, Some(1));
    let cached = cuts_as::<Cached>(MIRROR3, 640, Some(0));
    eprintln!("degraded: mirror of 2 with one side {bare}, mirror of 3 with two {cached} cuts");
}

#[test]
fn a_cut_at_every_request_on_three_members_leaves_a_committed_state() {
    let mirror = cuts(MIRROR3, 640);
    let stripe = cuts(STRIPE3, 640);
    eprintln!("mirror of 3: {mirror} cuts, stripe of 3: {stripe} cuts");
}

/// A member failing at every request of the workload: on a mirror the
/// workload goes on, the member FAULTED from the next commit; on a stripe
/// the commit fails and the mount ends. Either way the pool mounts again
/// with all its devices with a state a commit made, checks clean, and
/// takes commits. The number of runs.
fn failures(shape: Shape, member: usize) -> usize {
    let base = made(shape, 640);
    let power = Power::default();
    let (_, full, _) = run(base.clone(), &power, None);
    let requests = power.made.get();
    let mirrored = shape.sides >= 2;
    for from in 0..requests {
        let power = Power::default();
        let (disks, states, failed) = run(base.clone(), &power, Some((member, from)));
        let said = format!("{shape:?}, member {member} failing from request {from}");
        let allowed: Vec<State> = match failed {
            None => vec![full[STEPS].clone()],
            Some(n) => {
                assert!(!mirrored, "{said}: a mirror went on without the failed side, but step {n} failed");
                full[n..=n + 1].to_vec()
            }
        };
        assert_eq!(states[..], full[..states.len()], "{said}");
        // A failing disk lands nothing it held; the others all of it.
        let disks: Vec<Disk> = disks.into_iter().enumerate().map(|(m, mut d)| {
            d.lose_power(|_| if m == member { 0 } else { 0xff });
            d.fresh()
        }).collect();
        let mut v = mount_cached(disks, false).unwrap_or_else(|e| panic!("{said}: no mount: {e}"));
        let found = state(&mut v);
        assert!(allowed.contains(&found), "{said}: {found:?}");
        if mirrored && failed.is_none() {
            let config = v.device().device().config().clone();
            let state = config.members[member].state;
            assert!(matches!(state, MemberState::Faulted | MemberState::Online), "{said}: {state:?}");
        }
        v.put("after", b"the failure").unwrap_or_else(|e| panic!("{said}: no commit after: {e}"));
        let mut v = mount_cached(cached_disks(v), false).unwrap_or_else(|e| panic!("{said}: no mount after: {e}"));
        assert_eq!(state(&mut v), found, "{said}");
        clean(&mut v.into_device(), &said);
    }
    requests
}

#[test]
fn a_member_failing_mid_commit_is_faulted_on_a_mirror_and_ends_the_mount_on_a_stripe() {
    let mirror = failures(MIRROR2, 1);
    let raid10 = failures(RAID10, 2);
    let stripe = failures(STRIPE2, 0);
    eprintln!("member failures: mirror {mirror}, 2x2 {raid10}, stripe {stripe} runs");
}

// ---- the pool's own I/O -------------------------------------------------

/// A pool made on fresh disks, its volume made, assembled and mounted
/// again: the Pool itself, its phase Mounted.
fn mounted_pool(shape: Shape, blocks: u64) -> Pool<Disk> {
    let v = mount(made(shape, blocks));
    v.into_device()
}

#[test]
fn logical_blocks_map_through_the_groups_as_the_design_says() {
    let pool = mounted_pool(Shape { columns: 3, sides: 1, unit: 4 }, 1024);
    let group = pool.config.groups[0];
    assert_eq!((group.first, group.start, group.unit, group.columns), (2, 256, 4, 3));
    assert_eq!(group.column_blocks, (1024 - 256) / 4 * 4);
    for logical in 2..group.end() {
        let r = logical - 2;
        let unit = r / 4;
        let piece = pool.locate(logical, u64::MAX).unwrap();
        assert_eq!(u64::from(piece.column), unit % 3, "{logical}");
        assert_eq!(piece.offset, 256 + (unit / 3) * 4 + r % 4, "{logical}");
        // To the end of its unit, never past its region.
        assert_eq!(piece.blocks, (4 - r % 4).min(REGION - logical % REGION), "{logical}");
    }
    assert_eq!(pool.locate(group.end(), 1).unwrap_err(), OUTSIDE);
    assert_eq!(pool.locate(1, 1).unwrap_err(), OUTSIDE);
    // A mirror's column is the smallest member's room exactly.
    let mut disks = vec![Disk::new(1000), Disk::new(1003)];
    disks[0].size = 1001;
    let pool = Pool::create(disks, 1, 2, 64, None, POOL_ID, &[member_id(0), member_id(1)], options(false)).unwrap();
    assert_eq!(pool.config.groups[0].column_blocks, 1001 - 256);
    assert_eq!(pool.total(), 2 + 1001 - 256);
}

#[test]
fn an_empty_group_is_not_counted_in_the_size_and_takes_no_io() {
    let mut pool = mounted_pool(MIRROR2, 640);
    let before = pool.blocks().unwrap();
    let first = pool.config.groups[0].end();
    pool.config.groups.push(Group { first, column_blocks: 1000, start: 256, unit: 64, columns: 1, sides: 1, state: GroupState::Empty });
    assert_eq!(pool.blocks(), Some(before));
    assert_eq!(pool.total(), before);
    // Growing over it is the volume's resize: only to a group's end.
    assert_eq!(pool.grow_own(first + 5), Err(NO_GROW));
    assert_eq!(pool.shrink_own(before - 1), Err(NO_SHRINK));
}

#[test]
fn trim_is_split_at_the_units_and_merged_per_member() {
    let mut pool = mounted_pool(Shape { columns: 2, sides: 2, unit: 4 }, 640);
    for member in &mut pool.members {
        member.device.discarded.clear();
    }
    // Logical 2.. 2+16: units 0..4, columns 0 1 0 1: each member's
    // pieces lie one after another, so one run each.
    pool.discard(2, 16).unwrap();
    for (n, member) in pool.members.iter().enumerate() {
        assert_eq!(member.device.discarded, vec![(256, 8)], "member {n}");
    }
    // The slots are never discarded.
    for member in &mut pool.members {
        member.device.discarded.clear();
    }
    pool.discard(0, 3).unwrap();
    assert_eq!(pool.members[0].device.discarded, vec![(256, 1)]);
    assert!(pool.members[2].device.discarded.is_empty());
}

#[test]
fn reads_rotate_over_the_sides_by_region_and_fail_over_on_errors() {
    let mut pool = mounted_pool(MIRROR2, 1024);
    let reads = |pool: &Pool<Disk>| pool.members.iter().map(|m| m.counts.reads).collect::<Vec<_>>();
    let before = reads(&pool);
    let mut block = empty_block();
    pool.read_block(256, &mut block).unwrap(); // region 1: side 1
    pool.read_block(300, &mut block).unwrap(); // region 1
    pool.read_block(600, &mut block).unwrap(); // region 2: side 0
    let after = reads(&pool);
    let side = |n: usize| pool.config.member(&pool.members[n].id).unwrap();
    let (zero, one) = if side(0) == 0 { (0, 1) } else { (1, 0) };
    assert_eq!(after[one] - before[one], 2);
    assert_eq!(after[zero] - before[zero], 1);
    // A side that errs is passed over.
    let mut want = empty_block();
    pool.read_block(300, &mut want).unwrap();
    pool.members[one].device.bad_reads.insert(300 - 2 + 256);
    pool.read_block(300, &mut block).unwrap();
    assert_eq!(block, want);
    // Both: the device error.
    pool.members[zero].device.bad_reads.insert(300 - 2 + 256);
    assert!(pool.read_block(300, &mut block).is_err());
}

#[test]
fn a_checked_read_fails_over_and_says_which_sides_to_mend() {
    let mut pool = mounted_pool(MIRROR3, 1024);
    let logical = 400;
    let offset = logical - 2 + 256;
    let mut good = empty_block();
    pool.read_block(logical, &mut good).unwrap();
    let check = block_check(&good);
    let chosen = pool.read_order(&pool.locate(logical, 1).unwrap(), logical, true)[0];
    let d = pool.device_of[chosen].unwrap();
    pool.members[d].device.rot(offset);
    let mut block = empty_block();
    let heal = pool.read_checked_heal(logical, &mut block, check).unwrap();
    assert!(heal.matched);
    assert_eq!(block, good);
    assert_eq!(heal.sides, bit(chosen));
    // The mend writes exactly those sides.
    pool.mend_sides(logical, &block, heal.sides).unwrap();
    pool.flush().unwrap();
    assert_eq!(pool.members[d].device.medium(offset), good);
    assert_eq!(pool.members[d].counts.mends, 1);
    // No side matches: a mismatch; one side erring among them: its error.
    for member in &mut pool.members {
        member.device.rot(offset);
    }
    assert_eq!(pool.read_checked_heal(logical, &mut block, check).unwrap(), Heal { matched: false, sides: 0 });
    pool.members[0].device.bad_reads.insert(offset);
    assert!(pool.read_checked_heal(logical, &mut block, check).is_err());
}

#[test]
fn a_block_matched_only_on_a_resilvering_side_is_given_but_mends_nothing() {
    let mut pool = mounted_pool(MIRROR2, 640);
    let logical = 300;
    let offset = logical - 2 + 256;
    let mut good = empty_block();
    pool.read_block(logical, &mut good).unwrap();
    let check = block_check(&good);
    // Member 1 is being rebuilt; member 0's copy is bad.
    let one = pool.config.member(&pool.members[1].id).unwrap();
    pool.pending[one] = Some(MemberState::Resilvering);
    pool.refresh_roles();
    pool.members[0].device.rot(offset);
    let mut block = empty_block();
    let heal = pool.read_checked_heal(logical, &mut block, check).unwrap();
    assert_eq!(heal, Heal { matched: true, sides: 0 });
    assert_eq!(block, good);
    // A plain read never takes it from the side being rebuilt.
    pool.read_block(logical, &mut block).unwrap();
    assert_ne!(block, good);
}

#[test]
fn a_durable_write_flushes_every_member_holding_writes_and_failures_show_at_once() {
    let mut pool = mounted_pool(Shape { columns: 2, sides: 1, unit: 4 }, 640);
    let block = [7u8; BLOCK_SIZE];
    // Logical 6: column 1. Held in member 1's cache.
    pool.write_block(6, &block).unwrap();
    assert!(!pool.members[1].device.cached.is_empty());
    // A durable run for column 0 only: member 1 flushed too.
    pool.write_runs_durable(&[(2, &block[..])]).unwrap();
    for member in &pool.members {
        assert!(member.device.cached.is_empty());
    }
    assert_eq!(pool.members[1].device.medium(256), block);
    // A stripe's member failing: the write's error, and the mount over.
    pool.members[1].device.fail_from = Some(0);
    assert!(pool.write_block(6, &block).is_err());
    assert!(matches!(pool.phase, Phase::Ended(_)));
    assert!(pool.write_block(2, &block).is_err());
    assert!(pool.flush().is_err());
}

#[test]
fn a_mirror_write_is_ok_while_a_good_side_takes_it() {
    let mut pool = mounted_pool(MIRROR2, 640);
    let block = [9u8; BLOCK_SIZE];
    pool.members[1].device.fail_from = Some(0);
    pool.write_block(10, &block).unwrap();
    pool.flush().unwrap();
    assert!(pool.members[1].failed);
    // Never written or read again in this mount.
    let mut read = empty_block();
    for _ in 0..4 {
        pool.read_block(10, &mut read).unwrap();
        assert_eq!(read, block);
    }
    assert_eq!(pool.roles[pool.config.member(&pool.members[1].id).unwrap()], Role::None);
}

#[test]
fn before_the_mount_nothing_is_written_and_a_block_no_side_may_give_is_a_mismatch() {
    let disks = made(MIRROR2, 640);
    let mut pool = Pool::assemble(disks, options(false)).unwrap();
    let block = [1u8; BLOCK_SIZE];
    assert_eq!(pool.write_block(10, &block), Err(NOT_MOUNTED));
    assert_eq!(pool.mend_sides(10, &block, 1), Err(NOT_MOUNTED));
    assert_eq!(pool.discard(10, 1), Err(NOT_MOUNTED));
    // Nothing failed by it.
    assert!(pool.members.iter().all(|m| !m.failed));
    // No eligible side: a checked read says mismatch, a plain one NO_SIDE,
    // which the volume takes as a checksum mismatch.
    pool.early_checked[0][0].clear();
    pool.early_plain[0][0].clear();
    let mut read = empty_block();
    assert_eq!(pool.read_checked_block(300, &mut read, 5), Ok(false));
    assert_eq!(pool.read_block(300, &mut read), Err(NO_SIDE));
    // The slots: the superblock's bytes, the label left out.
    pool.read_block(SUPER_A, &mut read).unwrap();
    assert!(Superblock::block_is_valid(&read[..512]));
    assert!(read[512..].iter().all(|&b| b == 0));
}

#[test]
fn a_generation_used_before_or_a_slot_out_of_order_ends_the_mount() {
    let mut v = mount(made(MIRROR2, 640));
    v.put("x", b"1").unwrap();
    let generation = v.superblock().generation;
    let mut pool = v.into_device();
    assert_eq!(pool.generation_floor(), generation);
    let mut sb = Superblock::parse(&pool.offered[0].clone().or(pool.offered[1].clone()).unwrap()[..512]);
    sb.generation = generation;
    let block = sb.sealed().to_block();
    assert_eq!(pool.write_block(SUPER_A, &block), Err(NOT_A_COMMIT));
    assert!(pool.write_block(10, &[0; BLOCK_SIZE]).is_err());
    // A blank over a committed slot, too.
    let mut pool = mounted_pool(MIRROR2, 640);
    assert_eq!(pool.write_block(SUPER_B, &empty_block()), Err(NOT_A_COMMIT));
}

// ---- self-healing through the volume ------------------------------------

/// A mirror small enough that every logical block is in region 0, whose
/// rotation reads member 0 first: each read meets member 0's rot.
fn small_mirror() -> Volume<crate::Cache<Pool<Disk>>> {
    mount_cached(made(MIRROR2, 400), false).unwrap()
}

/// Every block of member 0's data area made bad, the cache emptied.
fn rot_member_0(v: &mut Volume<crate::Cache<Pool<Disk>>>) {
    v.device_mut().cache_drop();
    let disk = &mut v.device_mut().device_mut().members[0].device;
    let used: Vec<u64> = disk.blocks.keys().copied().filter(|&b| b >= START).collect();
    for b in used {
        disk.rot(b);
    }
}

#[test]
fn bit_rot_on_one_side_is_read_from_the_other_and_mended_by_reads_with_mut() {
    let data = pattern(10 * BLOCK_SIZE, 11);
    let mut v = small_mirror();
    v.put("f", &data).unwrap();
    v.make_directory("dir").unwrap();
    v.put("dir/g", b"in a directory").unwrap();
    rot_member_0(&mut v);
    assert_eq!(contents(&mut v, "f"), data);
    assert_eq!(contents(&mut v, "dir/g"), b"in a directory");
    // The data blocks, and metadata: directories and inodes.
    let mended = v.mended_on_reads();
    assert!(mended > 10, "{mended}");
    v.put("h", b"a commit flushes the mends").unwrap();
    // Member 0 alone now holds all of it.
    let disks = cached_disks(v);
    let mut alone = mount_cached(vec![disks[0].clone()], true).unwrap();
    assert_eq!(contents(&mut alone, "f"), data);
    assert_eq!(contents(&mut alone, "dir/g"), b"in a directory");
    clean(&mut alone.into_device(), "member 0 alone, mended");
}

#[test]
fn a_view_reads_through_bit_rot_and_mends_nothing() {
    let data = pattern(6 * BLOCK_SIZE, 12);
    let mut v = small_mirror();
    v.put("f", &data).unwrap();
    rot_member_0(&mut v);
    {
        let view = v.view();
        assert_eq!(view.read_all("f").unwrap(), data);
    }
    assert_eq!(v.mended_on_reads(), 0);
    // The good bytes are held verified: a read with &mut finds them here.
    assert_eq!(contents(&mut v, "f"), data);
    // Dropped, read again with &mut: mended now.
    v.device_mut().cache_drop();
    assert_eq!(contents(&mut v, "f"), data);
    assert!(v.mended_on_reads() >= 6);
}

#[test]
fn a_mend_is_not_written_over_a_block_written_since_the_commit() {
    let mut v = small_mirror();
    v.put("f", &pattern(3 * BLOCK_SIZE, 1)).unwrap();
    v.hold();
    v.write_at("f", 0, &pattern(BLOCK_SIZE, 2)).unwrap();
    // The cache dropped (what it held to be written stays), member 0 bad.
    rot_member_0(&mut v);
    let mut want = pattern(3 * BLOCK_SIZE, 1);
    want[..BLOCK_SIZE].copy_from_slice(&pattern(BLOCK_SIZE, 2));
    assert_eq!(contents(&mut v, "f"), want);
    v.commit_held().unwrap();
    let mended = v.mended_on_reads();
    // Mended only blocks of the committed tree nothing since wrote.
    let disks = cached_disks(v);
    let mut alone = mount_cached(vec![disks[1].clone()], true).unwrap();
    assert_eq!(contents(&mut alone, "f"), want, "{mended}");
}

#[test]
fn bit_rot_on_a_cached_pool_is_not_believed_while_cached() {
    // A block read plainly (unchecked) from the bad side, then read
    // through its check: the cache lets it go and asks the pool.
    let data = pattern(4 * BLOCK_SIZE, 5);
    let mut v = small_mirror();
    v.put("f", &data).unwrap();
    rot_member_0(&mut v);
    let total = v.superblock().total_blocks;
    let mut block = empty_block();
    for n in 2..total {
        let _ = v.device_mut().read_block(n, &mut block);
    }
    // The data path: a run read through the cache.
    assert_eq!(contents(&mut v, "f"), data);
    // One block, through the cache's checked read.
    let mut cache = cached(mounted_pool(MIRROR2, 400));
    let logical = 40;
    let mut good = empty_block();
    cache.read_block(logical, &mut good).unwrap();
    let check = block_check(&good);
    cache.cache_drop();
    cache.device_mut().members[0].device.rot(logical - 2 + START);
    cache.read_block(logical, &mut block).unwrap();
    assert_ne!(block, good, "read plainly from the rotation's side");
    assert!(cache.read_checked_block(logical, &mut block, check).unwrap());
    assert_eq!(block, good);
    // Kept verified now: the pool is not asked again.
    let reads = cache.device_mut().members.iter().map(|m| m.counts.reads).sum::<u64>();
    assert!(cache.read_checked_block(logical, &mut block, check).unwrap());
    assert_eq!(cache.device_mut().members.iter().map(|m| m.counts.reads).sum::<u64>(), reads);
    // A block held to be written that does not match is never dropped:
    // the mismatch is the answer.
    cache.write_block(logical, &[3; BLOCK_SIZE]).unwrap();
    assert!(!cache.read_checked_block(logical, &mut block, check).unwrap());
    assert_eq!(block, [3; BLOCK_SIZE]);
}

#[test]
fn a_run_read_with_checks_keeps_only_the_blocks_that_matched() {
    let mut cache = cached(mounted_pool(MIRROR2, 400));
    let mut good = vec![0u8; 4 * BLOCK_SIZE];
    cache.read_blocks(40, &mut good).unwrap();
    let checks: Vec<u32> = good.chunks(BLOCK_SIZE).map(block_check).collect();
    cache.cache_drop();
    cache.device_mut().members[0].device.rot(41 - 2 + START);
    let mut read = vec![0u8; 4 * BLOCK_SIZE];
    assert_eq!(cache.read_checked_blocks(40, &mut read, &checks).unwrap(), Some(1));
    // The bad one is not kept: asked through its check, another side.
    let mut block = empty_block();
    assert!(cache.read_checked_block(41, &mut block, checks[1]).unwrap());
    assert_eq!(&block[..], &good[BLOCK_SIZE..2 * BLOCK_SIZE]);
    assert_eq!(cache.read_checked_blocks(40, &mut read, &checks).unwrap(), None);
    assert_eq!(read, good);
}

// ---- assembly and the mount ---------------------------------------------

fn config_of(v: &Volume<Pool<Disk>>) -> Config {
    v.device().config().clone()
}

fn state_of(config: &Config, member: usize) -> MemberState {
    config.members[config.member(&member_id(member)).unwrap()].state
}

#[test]
fn a_stripe_of_mirrors_assembles_from_its_members_in_any_order() {
    let mut v = mount(made(RAID10, 640));
    v.put("f", &pattern(50 * BLOCK_SIZE, 3)).unwrap();
    let disks = disks_of(v);
    let mut order: Vec<usize> = (0..4).collect();
    let mut count = 0;
    // Every permutation (Heap's algorithm).
    fn permute(k: usize, order: &mut Vec<usize>, visit: &mut dyn FnMut(&[usize])) {
        if k == 1 {
            visit(order);
            return;
        }
        for i in 0..k {
            permute(k - 1, order, visit);
            let j = if k.is_multiple_of(2) { i } else { 0 };
            order.swap(j, k - 1);
        }
    }
    permute(4, &mut order, &mut |order| {
        let given: Vec<Disk> = order.iter().map(|&n| disks[n].clone()).collect();
        let mut v = mount(given);
        assert_eq!(contents(&mut v, "f"), pattern(50 * BLOCK_SIZE, 3), "{order:?}");
        count += 1;
    });
    assert_eq!(count, 24);
    // With a device of no pool among them, and one of another pool.
    let mut given = disks.clone();
    given.insert(1, Disk::new(300));
    let mut v = mount(given);
    assert!(v.device().notes().iter().any(|n| n.contains("hold no slot")));
    assert_eq!(contents(&mut v, "f"), pattern(50 * BLOCK_SIZE, 3));
}

#[test]
fn a_stripe_missing_a_column_is_not_mounted_and_a_mirror_missing_a_side_only_degraded() {
    let disks = made(RAID10, 640);
    // Both sides of column 0 gone: its blocks are gone.
    let why = refusal(vec![disks[2].clone(), disks[3].clone()], true);
    assert!(why.contains("no current member to read from"), "{why}");
    // One side of each column: degraded.
    let why = refusal(vec![disks[0].clone(), disks[3].clone()], false);
    assert!(why.contains("degraded"), "{why}");
    let mut v = try_mount(vec![disks[0].clone(), disks[3].clone()], true).unwrap();
    assert!(v.device().notes().iter().any(|n| n.contains("degraded")));
    // Its first commit marks the absent MISSING and begins an epoch.
    let epochs = config_of(&v).lineage.len();
    v.put("x", b"degraded").unwrap();
    let config = config_of(&v);
    assert_eq!(state_of(&config, 1), MemberState::Missing);
    assert_eq!(state_of(&config, 2), MemberState::Missing);
    assert_eq!(state_of(&config, 0), MemberState::Online);
    assert_eq!(config.lineage.len(), epochs + 1);
    assert_eq!(config.lineage[0].start, v.superblock().generation);
    let missing_since = config.members[config.member(&member_id(1)).unwrap()].since;
    assert_eq!(missing_since, v.superblock().generation);
    // The next commit: no new epoch.
    v.put("y", b"again").unwrap();
    assert_eq!(config_of(&v).lineage.len(), epochs + 1);
    // Mounted again with the two left: no longer degraded (MISSING is not
    // ONLINE), and still no new epoch.
    let mut v = mount(disks_of(v));
    v.put("z", b"three").unwrap();
    assert_eq!(config_of(&v).lineage.len(), epochs + 1);
}

#[test]
fn a_member_back_from_away_is_made_resilvering_and_read_only_through_checks() {
    let disks = made(MIRROR2, 640);
    let away = disks[1].clone();
    let mut v = try_mount(vec![disks[0].clone()], true).unwrap();
    v.put("f", &pattern(5 * BLOCK_SIZE, 9)).unwrap();
    let a = disks_of(v).remove(0);
    let mut v = mount(vec![a, away]);
    // MISSING in the configuration, present, not diverged: RESILVERING.
    assert_eq!(state_of(&config_of(&v), 1), MemberState::Missing);
    v.put("g", b"first commit back").unwrap();
    let config = config_of(&v);
    assert_eq!(state_of(&config, 1), MemberState::Resilvering);
    // Written again: an epoch begins (the written set changed).
    assert_eq!(config.lineage[0].start, v.superblock().generation);
    // It holds none of f: its reads come from member 0, through checks.
    assert_eq!(contents(&mut v, "f"), pattern(5 * BLOCK_SIZE, 9));
    // Member 0 cannot be left out: member 1 is no source.
    let disks = disks_of(v);
    let why = refusal(vec![disks[1].clone()], true);
    assert!(why.contains("no current member") || why.contains("landed"), "{why}");
}

#[test]
fn a_stale_member_is_made_resilvering_by_the_first_commit() {
    let mut v = mount(made(MIRROR2, 640));
    v.put("f", b"one").unwrap();
    let old = disks_of(v);
    let stale = old[1].clone();
    let mut v = mount(old);
    v.put("f", b"two").unwrap();
    v.put("f", b"three").unwrap();
    let a = disks_of(v).remove(0);
    // Member 1 as it was two commits ago: ONLINE in the configuration,
    // older than P. Not degraded, not diverged: made RESILVERING.
    let mut v = mount(vec![stale, a]);
    assert_eq!(contents(&mut v, "f"), b"three");
    v.put("g", b"x").unwrap();
    assert_eq!(state_of(&config_of(&v), 1), MemberState::Resilvering);
    assert_eq!(contents(&mut v, "f"), b"three");
}

#[test]
fn a_split_brain_by_one_commit_is_refused_naming_both_sides() {
    let disks = made(MIRROR2, 640);
    let mut a = try_mount(vec![disks[0].clone()], true).unwrap();
    a.put("f", b"world a").unwrap();
    let mut b = try_mount(vec![disks[1].clone()], true).unwrap();
    b.put("f", b"world b").unwrap();
    let a = disks_of(a).remove(0);
    let b = disks_of(b).remove(0);
    // One generation, two slots that differ in epochs.
    let why = refusal(vec![a.clone(), b.clone()], false);
    assert!(why.contains("split brain"), "{why}");
    assert!(why.contains(&id_text(&member_id(0))) && why.contains(&id_text(&member_id(1))), "{why}");
    // B one commit further: its generation is the newest, and A - MISSING
    // in it - was written in an epoch B's lineage does not know.
    let mut b = try_mount(vec![b], true).unwrap();
    b.put("f", b"world b again").unwrap();
    let b = disks_of(b).remove(0);
    let why = refusal(vec![a.clone(), b.clone()], true);
    assert!(why.contains("split brain") && why.contains(&id_text(&member_id(0))), "{why}");
    let why = refusal(vec![b, a], true);
    assert!(why.contains("split brain"), "{why}");
}

#[test]
fn a_side_that_went_on_alone_after_the_other_left_is_refused() {
    // A degraded mount of B commits generation g; A, meanwhile, holds a
    // commit of its own world at g too, one acknowledged on it alone, then
    // B goes on: A is diverged (its epoch is older but its generation is
    // past the next epoch's start).
    let disks = made(MIRROR2, 640);
    let mut both = mount(disks);
    both.put("f", b"together").unwrap();
    let disks = disks_of(both);
    let mut a = try_mount(vec![disks[0].clone()], true).unwrap();
    a.put("f", b"a alone").unwrap();
    a.put("f", b"a alone 2").unwrap();
    let a = disks_of(a).remove(0);
    let mut b = try_mount(vec![disks[1].clone()], true).unwrap();
    for n in 0..4u8 {
        b.put("f", &[n]).unwrap();
    }
    let b = disks_of(b).remove(0);
    let why = refusal(vec![a, b], true);
    assert!(why.contains("split brain") && why.contains(&id_text(&member_id(0))), "{why}");
}

#[test]
fn two_devices_saying_one_member_id_are_refused_naming_it() {
    let disks = made(MIRROR2, 640);
    let why = match Pool::assemble(vec![disks[0].clone(), disks[1].clone(), disks[0].clone()], options(false)) {
        Ok(_) => panic!("assembled"),
        Err(why) => why,
    };
    assert!(why.contains("both say they are member") && why.contains(&id_text(&member_id(0))), "{why}");
}

/// A device that says it is a member the configuration does not list: a
/// copy of `disk` whose slots are relabelled as member `id`, at side
/// `side` of column 0 in `state`, its configuration listing it so - an
/// attach whose commit did not land - its generation `raise` past the
/// slot's own, built on it.
fn unlisted(disk: &Disk, id: [u8; 16], side: u16, state: MemberState, raise: u64) -> Disk {
    let mut copy = disk.clone();
    for index in [SUPER_A, SUPER_B] {
        let block = copy.medium(index);
        let Some((mut sb, mut label)) = parse_slot(&block) else { continue };
        label.config.members.push(MemberEntry { id, since: sb.generation + raise, blocks: 640, group: 0, column: 0, side, state });
        label.member = id;
        if raise > 0 {
            label.previous = sb.generation;
        }
        sb.generation += raise;
        label.generation = sb.generation;
        let mut new = sb.sealed().to_block();
        label.put(&mut new);
        assert!(parse_slot(&new).is_some(), "a valid slot");
        copy.blocks.insert(index, Box::new(new));
    }
    copy
}

#[test]
fn a_device_added_by_a_commit_that_did_not_land_is_ignored_and_raises_the_floor() {
    let mut v = mount(made(MIRROR2, 640));
    v.put("f", b"kept").unwrap();
    let generation = v.superblock().generation;
    let disks = disks_of(v);
    // Labelled RESILVERING, two generations past the others.
    let new = unlisted(&disks[0], member_id(9), 2, MemberState::Resilvering, 2);
    let mut given = disks.clone();
    given.push(new);
    let mut v = mount(given);
    assert_eq!(v.superblock().generation, generation);
    assert!(v.device().notes().iter().any(|n| n.contains("did not land")), "{:?}", v.device().notes());
    assert_eq!(v.device().generation_floor(), generation + 2);
    v.put("g", b"next").unwrap();
    // Generations are never reused: past the floor.
    assert_eq!(v.superblock().generation, generation + 3);
    // It was never written.
    let pool = v.into_device();
    assert_eq!(pool.members[2].device.cached.len(), 0);
}

/// A copy of `disk` with each valid slot's label changed by `change`.
fn relabel(disk: &Disk, change: impl Fn(&mut Label)) -> Disk {
    let mut copy = disk.clone();
    for index in [SUPER_A, SUPER_B] {
        let block = copy.medium(index);
        let Some((_, mut label)) = parse_slot(&block) else { continue };
        change(&mut label);
        let mut new = block;
        label.put(&mut new);
        assert!(parse_slot(&new).is_some(), "a valid slot");
        copy.blocks.insert(index, Box::new(new));
    }
    copy
}

#[test]
fn a_former_member_is_ignored_and_one_that_went_on_alone_refuses_the_mount() {
    let first = made(MIRROR2, 640);
    let mut v = mount(first.clone());
    v.put("f", b"x").unwrap();
    v.put("f", b"y").unwrap();
    let disks = disks_of(v);
    // A former member: member 1 as it was at the first commit, under an
    // id the pool no longer lists (replaced since, say). Its epoch is the
    // pool's, its generation before the next epoch: ignored.
    let renamed = |label: &mut Label| {
        let at = label.config.member(&member_id(1)).unwrap();
        label.config.members[at].id = member_id(7);
        if label.member == member_id(1) {
            label.member = member_id(7);
        }
    };
    let former = relabel(&first[1], renamed);
    let mut v = mount(vec![disks[0].clone(), disks[1].clone(), former.clone()]);
    assert!(v.device().notes().iter().any(|n| n.contains("former member")), "{:?}", v.device().notes());
    v.put("g", b"z").unwrap();
    assert!(v.device().members[2].device.cached.is_empty());
    // One whose epoch the pool does not know, at or past its oldest epoch:
    // mounted and changed apart from the others. Refused, named.
    let apart = relabel(&former, |label| label.config.lineage[0].id = *b"elsewher");
    let why = refusal(vec![disks[0].clone(), disks[1].clone(), apart], false);
    assert!(why.contains("split brain") && why.contains(&id_text(&member_id(7))), "{why}");
}

#[test]
fn a_fallback_takes_only_the_previous_generation_and_the_next_commit_is_past_the_floor() {
    let mut v = mount(made(MIRROR2, 640));
    v.put("f", b"one").unwrap();
    v.put("f", b"two").unwrap();
    let g = v.superblock().generation;
    let root = v.superblock().root_dir;
    let mut disks = disks_of(v);
    // G's root bad on every side: the volume falls back to P_G.
    for disk in &mut disks {
        disk.rot(root - 2 + START);
    }
    let mut v = mount(disks.clone());
    assert_eq!(v.superblock().generation, g - 1);
    assert_eq!(contents(&mut v, "f"), b"one");
    v.put("f", b"three").unwrap();
    assert!(v.superblock().generation > g, "a generation is never used twice");
    // No copy of P_G: nothing older is offered, and nothing mounts.
    let older = disks_of(mount(made(MIRROR2, 640)));
    for disk in &mut disks {
        let other = if parse_slot(&disk.medium(SUPER_A)).is_some_and(|(sb, _)| sb.generation == g) { SUPER_B } else { SUPER_A };
        let stale = older[0].medium(other);
        disk.blocks.insert(other, Box::new(stale));
    }
    assert!(try_mount(disks, false).is_err());
}

#[test]
fn a_slot_block_torn_in_any_of_its_sectors_on_one_member_is_set_right_at_the_mount() {
    let mut v = mount(made(MIRROR2, 640));
    v.put("f", b"one").unwrap();
    let g = v.superblock().generation;
    let before = disks_of(v);
    let mut v = mount(before.clone());
    v.put("f", b"two").unwrap();
    let after = disks_of(v);
    // The commit's slot block on member 1, torn: each subset of its eight
    // sectors over what the slot held before (the commit two back).
    let index = if parse_slot(&after[1].medium(SUPER_A)).is_some_and(|(sb, _)| sb.generation > g) { SUPER_A } else { SUPER_B };
    let old = before[1].medium(index);
    let new = after[1].medium(index);
    for mask in 0u16..256 {
        let mut disks = after.clone();
        let mut torn = old;
        for sector in 0..8 {
            if mask & (1 << sector) != 0 {
                let range = sector * 512..(sector + 1) * 512;
                torn[range.clone()].copy_from_slice(&new[range]);
            }
        }
        disks[1].blocks.insert(index, Box::new(torn));
        let mut v = mount(disks);
        assert_eq!(contents(&mut v, "f"), b"two", "mask {mask:#x}");
        v.put("g", b"after").unwrap();
        // Member 1 got the mounted slot back before that commit, so holds
        // it whole now: alone, it mounts.
        let disks = disks_of(v);
        let mut alone = try_mount(vec![disks[1].clone()], true).unwrap_or_else(|e| panic!("mask {mask:#x}: {e}"));
        assert_eq!(contents(&mut alone, "g"), b"after", "mask {mask:#x}");
    }
}

#[test]
fn the_last_good_side_failing_fails_the_commit_and_ends_the_mount() {
    let disks = made(MIRROR2, 640);
    let mut v = try_mount(vec![disks[0].clone()], true).unwrap();
    v.put("f", b"kept").unwrap();
    // The configuration being written lists member 1 MISSING: member 0 is
    // the only good side, and it fails.
    v.device_mut().members[0].device.fail_from = Some(0);
    assert!(v.put("f", b"lost").is_err());
    assert!(matches!(v.device().phase, Phase::Ended(_)));
    assert!(v.put("g", b"no more").is_err());
    let mut disks = disks_of(v);
    let disk = disks.remove(0).fresh();
    let mut v = mount(vec![disk]);
    assert_eq!(contents(&mut v, "f"), b"kept");
}

/// `length` bytes whose last block's CRC32 is 0: its last four bytes
/// solved for (CRC32 is affine over GF(2) in the message's bits).
fn crc_zero_block(seed: u8) -> Block {
    let mut block = [0u8; BLOCK_SIZE];
    for (n, byte) in block.iter_mut().enumerate() {
        *byte = (n as u8).wrapping_mul(7).wrapping_add(seed);
    }
    block[BLOCK_SIZE - 4..].fill(0);
    let base = block_check(&block);
    let mut columns = Vec::new();
    for bit in 0..32 {
        let mut one = block;
        one[BLOCK_SIZE - 4 + bit / 8] ^= 1 << (bit % 8);
        columns.push((block_check(&one) ^ base, 1u32 << bit));
    }
    // Gaussian elimination: find bits whose columns sum to `base`.
    let mut rows: Vec<(u32, u32)> = Vec::new();
    for (mut value, mut picks) in columns {
        for &(row, row_picks) in &rows {
            if value ^ row < value {
                value ^= row;
                picks ^= row_picks;
            }
        }
        if value != 0 {
            rows.push((value, picks));
            rows.sort_unstable_by_key(|row| core::cmp::Reverse(row.0));
        }
    }
    let (mut target, mut picks) = (base, 0u32);
    for &(row, row_picks) in &rows {
        if target ^ row < target {
            target ^= row;
            picks ^= row_picks;
        }
    }
    assert_eq!(target, 0);
    for bit in 0..32 {
        if picks & (1 << bit) != 0 {
            block[BLOCK_SIZE - 4 + bit / 8] ^= 1 << (bit % 8);
        }
    }
    assert_eq!(block_check(&block), 0);
    block
}

#[test]
fn a_block_whose_crc_is_zero_is_read_plainly_from_a_good_side() {
    let zero = crc_zero_block(3);
    let mut data = pattern(3 * BLOCK_SIZE, 1);
    data[BLOCK_SIZE..2 * BLOCK_SIZE].copy_from_slice(&zero);
    let mut v = mount(made(MIRROR2, 640));
    v.put("z", &data).unwrap();
    let mut v = mount(disks_of(v));
    assert_eq!(contents(&mut v, "z"), data);
    let pool = v.into_device();
    let found = pool.members[0].device.blocks.values().any(|b| block_check(&b[..]) == 0 && b[..] == zero[..]);
    assert!(found, "stored as written");
    clean(&mut { pool }, "a CRC-0 block");
}

// ---- format safety, refusals, caps --------------------------------------

#[test]
fn the_pool_feature_is_of_version_26_alone_and_refuses_what_it_cannot_carry() {
    use crate::format::{features_of, VERSION_BIG, VERSION_RECORD};
    assert!(features_of(VERSION_BIG) & FEATURE_POOL != 0);
    for version in 0..VERSION_BIG {
        assert_eq!(features_of(version) & FEATURE_POOL, 0, "version {version}");
    }
    let disks = made(MIRROR2, 640);
    let slot = disks[0].medium(SUPER_A);
    let sb = Superblock::parse(&slot[..512]);
    assert!(sb.is_valid());
    // A slot of 22 to 25 saying FEATURE_POOL is invalid.
    for version in VERSION_RECORD..VERSION_BIG {
        let mut old = sb;
        old.version = version;
        assert!(!old.sealed().is_valid(), "version {version}");
    }
    for (with, name) in [(FEATURE_RECORD, "records"), (FEATURE_COPIES, "copies"), (FEATURE_ENCRYPTED, "encryption")] {
        let mut bad = sb;
        bad.features_word |= with;
        assert!(!bad.sealed().is_valid(), "{name}");
    }
    let mut bad = sb;
    bad.features_word &= !crate::format::FEATURE_VOLUME_ID;
    assert!(!bad.sealed().is_valid(), "a pool without its id");
}

#[test]
fn a_member_mounted_alone_as_a_plain_volume_is_refused() {
    let disks = made(MIRROR2, 640);
    let why = match Volume::mount(disks[0].clone()) {
        Ok(_) => panic!("mounted"),
        Err(e) => e.to_string(),
    };
    assert!(why.contains("a member of pool") && why.contains(&id_text(&POOL_ID)), "{why}");
    // And a plain volume is not a pool's.
    let mut plain = Disk::new(640);
    crate::volume::format26(&mut plain, 640).unwrap();
    assert!(Pool::assemble(vec![plain], options(false)).is_err());
    // A pool takes no copies of its metadata.
    let mut v = mount(disks);
    assert!(v.allow_copies().is_err());
    assert!(v.superblock().features() & (FEATURE_COPIES | FEATURE_RECORD) == 0);
}

#[test]
fn shapes_and_sizes_out_of_bounds_are_refused_before_anything_is_written() {
    let ids: Vec<[u8; 16]> = (0..65).map(|n| { let mut id = [1u8; 16]; id[0] = n as u8; id }).collect();
    let many = (0..65).map(|_| Disk::new(400)).collect();
    assert!(Pool::create(many, 65, 1, 64, None, POOL_ID, &ids, options(false)).is_err());
    let two = || vec![Disk::new(400), Disk::new(400)];
    assert!(Pool::create(two(), 2, 1, 8192, None, POOL_ID, &ids[..2], options(false)).is_err());
    assert!(Pool::create(two(), 2, 1, 3, None, POOL_ID, &ids[..2], options(false)).is_err());
    assert!(Pool::create(two(), 2, 1, 64, None, [0; 16], &ids[..2], options(false)).is_err());
    assert!(Pool::create(two(), 2, 1, 64, None, POOL_ID, &[ids[0], ids[0]], options(false)).is_err());
    assert!(Pool::create(vec![Disk::new(256), Disk::new(256)], 1, 2, 64, None, POOL_ID, &ids[..2], options(false)).is_err());
    assert!(Pool::create(two(), 1, 3, 64, None, POOL_ID, &ids[..2], options(false)).is_err());
    // Nothing written.
    let mut disks = two();
    disks[1].size = 100;
    let pool = Pool::create(disks, 2, 1, 64, None, POOL_ID, &ids[..2], options(false));
    assert!(pool.is_err());
    // A size given: cut to it, in whole units.
    let pool = Pool::create(two(), 2, 1, 16, Some(100), POOL_ID, &ids[..2], options(false)).unwrap();
    assert_eq!(pool.total(), 2 + 2 * 48);
}

/// A slot of the made pool, its label changed by `change` and its CRC
/// summed again: whether it is still valid.
fn relabelled(change: impl Fn(&mut Block)) -> bool {
    let disks = made(RAID10, 640);
    let mut block = disks[0].medium(SUPER_A);
    change(&mut block);
    let sum = block_check(&block[LABEL_AT..LABEL_CRC_AT]);
    put_u32(&mut block, LABEL_CRC_AT, sum);
    parse_slot(&block).is_some()
}

#[test]
fn every_damage_rule_of_the_label_makes_its_slot_invalid() {
    assert!(relabelled(|_| {}));
    let member = MEMBERS_AT;
    let group = GROUPS_AT;
    type Change = Box<dyn Fn(&mut Block)>;
    let cases: Vec<(&str, Change)> = vec![
        ("magic", Box::new(|b| b[LABEL_AT] ^= 1)),
        ("label version", Box::new(|b| put_u32(b, LABEL_AT + 4, 2))),
        ("generation", Box::new(|b| { let g = get_u64(b, GENERATION_AT); put_u64(b, GENERATION_AT, g + 1) })),
        ("previous not below", Box::new(|b| { let g = get_u64(b, GENERATION_AT); put_u64(b, PREVIOUS_AT, g) })),
        ("pool id", Box::new(|b| b[POOL_ID_AT] ^= 1)),
        ("own place", Box::new(|b| b[PLACE_AT + 4] ^= 1)),
        ("place spare", Box::new(|b| b[PLACE_AT + 6] = 1)),
        ("own id unlisted", Box::new(|b| b[MEMBER_ID_AT] ^= 0x80)),
        ("no epoch", Box::new(|b| b[LINEAGE_AT..LINEAGE_AT + 16].fill(0))),
        ("epoch past the generation", Box::new(|b| put_u64(b, LINEAGE_AT + 8, u64::MAX))),
        ("group count 0", Box::new(|b| put_u32(b, COUNTS_AT, 0))),
        ("group count 17", Box::new(|b| put_u32(b, COUNTS_AT, 17))),
        ("member count 65", Box::new(|b| put_u32(b, COUNTS_AT + 4, 65))),
        ("member count short", Box::new(|b| put_u32(b, COUNTS_AT + 4, 3))),
        ("group first", Box::new(move |b| put_u64(b, group, 3))),
        ("unit not a power of two", Box::new(move |b| put_u32(b, group + 24, 48))),
        ("unit too big", Box::new(move |b| put_u32(b, group + 24, 8192))),
        ("C not whole units", Box::new(move |b| { let c = get_u64(b, group + 8); put_u64(b, group + 8, c - 1) })),
        ("start below 2", Box::new(move |b| put_u64(b, group + 16, 1))),
        ("state", Box::new(move |b| b[group + 32] = 1)),
        ("parity", Box::new(move |b| b[group + 33] = 1)),
        ("group spare", Box::new(move |b| b[group + 40] = 1)),
        ("record past the count", Box::new(move |b| b[group + GROUP_SIZE] = 1)),
        ("member state 0", Box::new(move |b| b[member + 38] = 0)),
        ("member state 8", Box::new(move |b| b[member + 38] = 8)),
        ("member column", Box::new(move |b| put_u16(b, member + 34, 9))),
        ("member too small", Box::new(move |b| put_u64(b, member + 24, 300))),
        ("member since", Box::new(move |b| put_u64(b, member + 16, u64::MAX))),
        ("member spare", Box::new(move |b| b[member + 39] = 1)),
        ("two places alike", Box::new(move |b| { let other: [u8; 6] = b[member + MEMBER_SIZE + 32..member + MEMBER_SIZE + 38].try_into().unwrap(); b[member + 32..member + 38].copy_from_slice(&other) })),
        ("member past the count", Box::new(move |b| b[member + 4 * MEMBER_SIZE] = 1)),
        ("tail", Box::new(|b| b[4050] = 1)),
    ];
    for (name, change) in cases {
        assert!(!relabelled(change), "{name}");
    }
    // The CRC itself.
    let disks = made(MIRROR2, 640);
    let mut block = disks[0].medium(SUPER_A);
    block[LABEL_CRC_AT] ^= 1;
    assert!(parse_slot(&block).is_none());
}

// ---- after review: more cases -------------------------------------------

#[test]
fn a_member_back_whose_first_commit_landed_on_it_alone_is_not_taken_for_a_split_brain() {
    let disks = made(MIRROR2, 640);
    let mut a = try_mount(vec![disks[0].clone()], true).unwrap();
    a.put("f", b"while b was away").unwrap();
    let a0 = disks_of(a).remove(0);
    let b0 = disks[1].clone();
    // Back together: the first commit makes B RESILVERING and begins an
    // epoch. Its slot lands on B; on A it does not.
    let v = mount(vec![a0, b0]);
    let m = v.superblock().generation;
    let before = disks_of(v);
    let mut v = mount(before.clone());
    v.put("g", b"cut").unwrap();
    let after = disks_of(v);
    let index = if parse_slot(&after[1].medium(SUPER_A)).is_some_and(|(sb, _)| sb.generation > m) { SUPER_A } else { SUPER_B };
    let (_, label) = parse_slot(&after[1].medium(index)).unwrap();
    assert_eq!(label.own().state, MemberState::Resilvering);
    assert_eq!(label.previous, m);
    let mut a = after[0].clone();
    a.blocks.insert(index, Box::new(before[0].medium(index)));
    let mut v = mount(vec![a, after[1].clone()]);
    assert_eq!(v.superblock().generation, m);
    assert_eq!(contents(&mut v, "f"), b"while b was away");
    assert!(v.lookup("g").is_err());
    v.put("h", b"goes on").unwrap();
    assert_eq!(state_of(&config_of(&v), 1), MemberState::Resilvering);
}

#[test]
fn a_member_back_whose_first_commit_landed_on_it_alone_rejoins_after_the_pool_went_on_without_it() {
    let disks = made(MIRROR2, 640);
    let mut a = try_mount(vec![disks[0].clone()], true).unwrap();
    a.put("f", b"while b was away").unwrap();
    let a0 = disks_of(a).remove(0);
    let v = mount(vec![a0, disks[1].clone()]);
    let m = v.superblock().generation;
    let before = disks_of(v);
    let mut v = mount(before.clone());
    v.put("g", b"cut").unwrap();
    let after = disks_of(v);
    let index = if parse_slot(&after[1].medium(SUPER_A)).is_some_and(|(sb, _)| sb.generation > m) { SUPER_A } else { SUPER_B };
    let mut a = after[0].clone();
    a.blocks.insert(index, Box::new(before[0].medium(index)));
    let b = after[1].clone();
    // B away again; A goes on alone (B is MISSING at M: no --degraded),
    // once - the same generation as B's slot, other bytes - and then on.
    for commits in 1..=2 {
        let mut alone = try_mount(vec![a.clone()], false).unwrap();
        for n in 0..commits {
            alone.put(&format!("h{n}"), b"without b").unwrap();
        }
        let a1 = disks_of(alone).remove(0);
        for order in [[a1.clone(), b.clone()], [b.clone(), a1.clone()]] {
            let mut v = try_mount(order.to_vec(), false).unwrap_or_else(|e| panic!("{commits} commit(s) alone: {e}"));
            assert_eq!(v.superblock().generation, m + commits);
            assert_eq!(contents(&mut v, "f"), b"while b was away");
            assert!(v.lookup("g").is_err());
            v.put("k", b"together").unwrap();
            assert_eq!(state_of(&config_of(&v), 1), MemberState::Resilvering);
        }
    }
}

#[test]
fn fsck_on_a_pool_reads_past_rot_on_one_side_and_repairs_nothing() {
    let mut v = small_mirror();
    v.put("f", &pattern(3 * BLOCK_SIZE, 4)).unwrap();
    let g = v.superblock().generation;
    let (root, map) = (v.superblock().root_dir, v.superblock().free_map());
    let mut disks = cached_disks(v);
    // In region 0: the rotation reads member 0 first.
    disks[0].rot(root - 2 + START);
    disks[0].rot(map - 2 + START);
    let mut pool = Pool::assemble(disks.clone(), options(false)).unwrap();
    let report = crate::check::check(&mut pool).unwrap();
    assert!(report.is_clean(), "{:?}", report.problems);
    assert!(report.fallen_back.is_none(), "{:?}", report.fallen_back);
    assert_eq!(report.slots[report.live].sb.unwrap().generation, g);
    let pool = Pool::assemble(disks, options(false)).unwrap();
    let (pool, repairs, _) = crate::check::repair(pool).map_err(|(_, e)| e).unwrap();
    assert!(repairs.is_empty(), "{repairs:?}");
    let mut v = Volume::mount(Pool::assemble(pool.into_devices(), options(false)).unwrap()).unwrap();
    assert_eq!(v.superblock().generation, g);
    assert_eq!(contents(&mut v, "f"), pattern(3 * BLOCK_SIZE, 4));
}

#[test]
fn the_pool_told_again_what_it_was_told_goes_on_and_another_generation_is_refused() {
    let mut pool = Pool::assemble(made(MIRROR2, 640), options(false)).unwrap();
    let g = pool.newest;
    pool.mounted(g).unwrap();
    pool.mounted(g).unwrap();
    assert!(pool.mounted(g + 1).is_err());
    assert_eq!(pool.phase, Phase::Mounted);
    pool.write_block(10, &[1; BLOCK_SIZE]).unwrap();
}

#[test]
fn a_device_smaller_than_its_label_says_is_left_out_as_if_absent() {
    let mut disks = made(MIRROR2, 640);
    disks[1].size = 600;
    let pool = Pool::assemble(disks.clone(), options(false)).unwrap();
    assert!(pool.notes().iter().any(|n| n.contains("its label says")), "{:?}", pool.notes());
    assert!(refusal(disks.clone(), false).contains("degraded"));
    let mut v = try_mount(disks, true).unwrap();
    v.put("f", b"on one side").unwrap();
}

/// The slot index of `disk` holding a generation above `m`.
fn index_above(disk: &Disk, m: u64) -> u64 {
    if parse_slot(&disk.medium(SUPER_A)).is_some_and(|(sb, _)| sb.generation > m) {
        SUPER_A
    } else {
        SUPER_B
    }
}

/// A mirror whose member 1 is stale and was made RESILVERING by an
/// acknowledged commit: (its disks, member 1 first; the generation).
fn mirror_rebuilding() -> (Vec<Disk>, u64) {
    let mut v = mount(made(MIRROR2, 640));
    v.put("f", b"one").unwrap();
    let old = disks_of(v);
    let stale = old[1].clone();
    let mut v = mount(old);
    v.put("f", b"two").unwrap();
    v.put("f", b"three").unwrap();
    let a = disks_of(v).remove(0);
    let mut v = mount(vec![stale, a]);
    v.put("g", b"x").unwrap();
    let m = v.superblock().generation;
    (disks_of(v), m)
}

#[test]
fn a_stale_member_whose_first_commit_landed_on_it_alone_is_not_taken_back_as_current() {
    let mut v = mount(made(MIRROR2, 640));
    v.put("f", b"one").unwrap();
    let old = disks_of(v);
    let stale = old[1].clone();
    let mut v = mount(old);
    v.put("f", b"two").unwrap();
    v.put("f", b"three").unwrap();
    let a = disks_of(v).remove(0);
    let v = mount(vec![stale, a]);
    let m = v.superblock().generation;
    let before = disks_of(v);
    let mut v = mount(before.clone());
    v.put("g", b"cut").unwrap();
    let after = disks_of(v);
    // Its slot of the commit that made it RESILVERING landed on it; on
    // the good side it did not.
    let index = index_above(&after[0], m);
    let mut a = after[1].clone();
    a.blocks.insert(index, Box::new(before[1].medium(index)));
    let mut v = mount(vec![after[0].clone(), a]);
    assert_eq!(v.superblock().generation, m);
    assert_eq!(contents(&mut v, "f"), b"three");
    // Still rebuilt: not a good side again.
    let i = config_of(&v).member(&member_id(1)).unwrap();
    assert_eq!(v.device().roles[i], Role::Resilvering);
    v.put("h", b"y").unwrap();
    assert_eq!(state_of(&config_of(&v), 1), MemberState::Resilvering);
}

#[test]
fn a_rebuilt_member_whose_slot_landed_on_it_alone_rejoins_after_the_pool_took_that_generation_again() {
    let (before, m) = mirror_rebuilding();
    let mut v = mount(before.clone());
    v.put("h", b"lost").unwrap();
    let after = disks_of(v);
    let index = index_above(&after[0], m);
    let (_, label) = parse_slot(&after[0].medium(index)).unwrap();
    assert_eq!(label.own().state, MemberState::Resilvering);
    assert!(label.own().since < label.generation);
    let mut a = after[1].clone();
    a.blocks.insert(index, Box::new(before[1].medium(index)));
    let x = after[0].clone();
    for commits in 1..=3 {
        // The member being rebuilt away: no source, so not degraded.
        let mut alone = try_mount(vec![a.clone()], false).unwrap();
        for n in 0..commits {
            alone.put(&format!("k{n}"), b"without x").unwrap();
        }
        let a1 = disks_of(alone).remove(0);
        for order in [[a1.clone(), x.clone()], [x.clone(), a1.clone()]] {
            let mut v = try_mount(order.to_vec(), false).unwrap_or_else(|e| panic!("{commits} commit(s) alone: {e}"));
            assert_eq!(v.superblock().generation, m + commits);
            assert_eq!(contents(&mut v, "k0"), b"without x");
            assert!(v.lookup("h").is_err());
            v.put("z", b"together").unwrap();
            assert_eq!(state_of(&config_of(&v), 1), MemberState::Resilvering);
        }
    }
}

#[test]
fn the_previous_generation_is_offered_from_a_good_member_never_from_a_slot_set_aside() {
    let (before, m) = mirror_rebuilding();
    // Commit N lands on B (being rebuilt) alone.
    let mut v = mount(before.clone());
    v.put("h", b"lost").unwrap();
    let after = disks_of(v);
    let x = index_above(&after[0], m);
    let mut a = after[1].clone();
    a.blocks.insert(x, Box::new(before[1].medium(x)));
    let b = after[0].clone();
    // A goes on alone: N again, other bytes, in the same slot index.
    let mut alone = try_mount(vec![a], false).unwrap();
    alone.put("k", b"acknowledged").unwrap();
    let a = disks_of(alone).remove(0);
    assert_eq!(parse_slot(&a.medium(x)).unwrap().0.generation, m + 1);
    // B back, first in device order: commit K brings it back.
    let mut v = mount(vec![b, a]);
    v.put("z", b"together").unwrap();
    let root = v.superblock().root_dir;
    let disks = disks_of(v);
    let pool = Pool::assemble(disks.clone(), options(false)).unwrap();
    assert_eq!(pool.before, Some(m + 1));
    let offered = pool.offered[x as usize].as_ref().expect("P_G offered");
    assert_eq!(offered[..LABEL_AT], disks[1].medium(x)[..LABEL_AT], "P_G from A, not B's slot of that number");
    // The volume falling back to it (K's root rotten on both sides)
    // mounts what A acknowledged.
    let mut disks = disks;
    for disk in &mut disks {
        disk.rot(root - 2 + START);
    }
    let mut v = mount(disks);
    assert_eq!(v.superblock().generation, m + 1);
    assert_eq!(contents(&mut v, "k"), b"acknowledged");
}

#[test]
fn two_slots_of_one_number_on_sides_being_rebuilt_alone_are_no_split_brain() {
    let mut v = mount(made(MIRROR3, 640));
    v.put("f", b"one").unwrap();
    let old = disks_of(v);
    let mut v = mount(old.clone());
    v.put("f", b"two").unwrap();
    v.put("f", b"three").unwrap();
    let a = disks_of(v).remove(0);
    // B and C stale, made RESILVERING.
    let mut v = mount(vec![old[1].clone(), old[2].clone(), a]);
    v.put("g", b"x").unwrap();
    let m = v.superblock().generation;
    let before = disks_of(v);
    // Commit N lands on B alone.
    let mut v = mount(before.clone());
    v.put("h", b"lost on b").unwrap();
    let after = disks_of(v);
    let x = index_above(&after[0], m);
    let unland = |disk: &Disk, from: &Disk| {
        let mut disk = disk.clone();
        disk.blocks.insert(x, Box::new(from.medium(x)));
        disk
    };
    let (b, c, a) = (after[0].clone(), unland(&after[1], &before[1]), unland(&after[2], &before[2]));
    // Without B: N again, landed on C alone.
    let mut v = try_mount(vec![c.clone(), a.clone()], false).unwrap();
    v.put("k", b"lost on c").unwrap();
    let again = disks_of(v);
    let (c, a) = (again[0].clone(), unland(&again[1], &a));
    assert_eq!(parse_slot(&c.medium(x)).unwrap().0.generation, m + 1);
    let mut v = try_mount(vec![a, b, c], false).unwrap();
    assert_eq!(v.superblock().generation, m);
    assert_eq!(contents(&mut v, "g"), b"x");
    v.put("z", b"goes on").unwrap();
}

#[test]
fn a_device_left_out_for_its_size_still_raises_the_floor() {
    let mut v = mount(made(MIRROR2, 640));
    v.put("f", b"one").unwrap();
    let m = v.superblock().generation;
    let before = disks_of(v);
    let mut v = mount(before.clone());
    v.put("g", b"lost").unwrap();
    let after = disks_of(v);
    let x = index_above(&after[1], m);
    let mut a = after[0].clone();
    a.blocks.insert(x, Box::new(before[0].medium(x)));
    let mut b = after[1].clone();
    b.size = 600;
    let mut v = try_mount(vec![a, b.clone()], true).unwrap();
    assert_eq!(v.superblock().generation, m);
    v.put("k", b"degraded").unwrap();
    assert!(v.superblock().generation > m + 1, "the floor saw B's slot");
    let a = disks_of(v).remove(0);
    // B back at its size, holding the commit the pool without it never
    // got: no number taken twice (no "different slots of one
    // generation"), and a side that went its own way - refused.
    b.size = 640;
    let why = refusal(vec![a, b], false);
    assert!(why.contains("split brain") && !why.contains("different slots"), "{why}");
}

#[test]
fn a_commit_that_landed_on_a_side_being_rebuilt_alone_is_never_mounted() {
    let (before, m) = mirror_rebuilding();
    // Commit N lands on B (being rebuilt) alone.
    let mut v = mount(before.clone());
    v.put("h", b"lost").unwrap();
    let after = disks_of(v);
    let x = index_above(&after[0], m);
    let mut a = after[1].clone();
    a.blocks.insert(x, Box::new(before[1].medium(x)));
    let b = after[0].clone();
    // A alone takes N again - its blocks, maybe N's on A - and is cut
    // before its slot lands: A still says m.
    let mut alone = try_mount(vec![a.clone()], false).unwrap();
    alone.put("k", b"cut too").unwrap();
    let mut a2 = disks_of(alone).remove(0);
    a2.blocks.insert(x, Box::new(a.medium(x)));
    for order in [[a2.clone(), b.clone()], [b.clone(), a2.clone()]] {
        let mut v = try_mount(order.to_vec(), false).unwrap();
        assert_eq!(v.superblock().generation, m, "B's slot of N is no state");
        assert!(v.lookup("h").is_err());
        assert_eq!(contents(&mut v, "g"), b"x");
        v.put("z", b"goes on").unwrap();
        assert_eq!(state_of(&config_of(&v), 1), MemberState::Resilvering);
    }
}

#[test]
fn a_member_being_rebuilt_is_not_judged_by_its_slot_of_a_commit_that_landed_on_it_alone() {
    // B back (MISSING at m); its first commit back lands on B alone.
    let disks = made(MIRROR2, 640);
    let mut a = try_mount(vec![disks[0].clone()], true).unwrap();
    a.put("f", b"while b was away").unwrap();
    let a0 = disks_of(a).remove(0);
    let v = mount(vec![a0, disks[1].clone()]);
    let m = v.superblock().generation;
    let before = disks_of(v);
    let mut v = mount(before.clone());
    v.put("g", b"cut").unwrap();
    let after = disks_of(v);
    let x = index_above(&after[1], m);
    let mut a = after[0].clone();
    a.blocks.insert(x, Box::new(before[0].medium(x)));
    let b = after[1].clone();
    // A goes on alone twice: B's slot of that number stays, below P.
    let mut alone = try_mount(vec![a], false).unwrap();
    alone.put("h0", b"without b").unwrap();
    alone.put("h1", b"without b").unwrap();
    let a = disks_of(alone).remove(0);
    // Together: B made RESILVERING; that commit lands on A alone.
    let v = mount(vec![a, b]);
    let r = v.superblock().generation;
    let before = disks_of(v);
    let mut v = mount(before.clone());
    v.put("k", b"b missed this slot").unwrap();
    let after = disks_of(v);
    let y = index_above(&after[0], r);
    let mut b = after[1].clone();
    b.blocks.insert(y, Box::new(before[1].medium(y)));
    let mut v = try_mount(vec![after[0].clone(), b], false).unwrap();
    assert_eq!(v.superblock().generation, r + 1);
    assert_eq!(contents(&mut v, "k"), b"b missed this slot");
    v.put("z", b"goes on").unwrap();
    assert_eq!(state_of(&config_of(&v), 1), MemberState::Resilvering);
}

#[test]
fn a_member_left_out_holding_a_commit_the_pool_never_got_is_refused_even_past_a_raised_floor() {
    // A and B good, C stale and made RESILVERING.
    let mut v = mount(made(MIRROR3, 640));
    v.put("f", b"one").unwrap();
    let old = disks_of(v);
    let mut v = mount(old.clone());
    v.put("f", b"two").unwrap();
    v.put("f", b"three").unwrap();
    let ab = disks_of(v);
    let mut v = mount(vec![ab[0].clone(), ab[1].clone(), old[2].clone()]);
    v.put("g", b"x").unwrap();
    let g = v.superblock().generation;
    let before = disks_of(v);
    // Commit G+1 lands on A and C, not on B.
    let mut v = mount(before.clone());
    v.put("h", b"on a and c").unwrap();
    let after = disks_of(v);
    let x = index_above(&after[0], g);
    let mut b = after[1].clone();
    b.blocks.insert(x, Box::new(before[1].medium(x)));
    let (a, c) = (after[0].clone(), after[2].clone());
    // B and C without A: G mounted (C's slot is no state), the floor
    // past G+1; the pool goes on.
    let mut v = try_mount(vec![b, c], true).unwrap();
    assert_eq!(v.superblock().generation, g);
    v.put("k", b"without a").unwrap();
    assert_eq!(v.superblock().generation, g + 2);
    let bc = disks_of(v);
    // A, holding G+1, which the pool never got: refused, not rebuilt.
    let why = refusal(vec![a, bc[0].clone(), bc[1].clone()], false);
    assert!(why.contains("split brain"), "{why}");
}

#[test]
fn a_member_whose_slot_block_does_not_read_is_refused_and_the_pool_mounts_without_it() {
    let mut v = mount(made(MIRROR2, 640));
    v.put("f", b"one").unwrap();
    let mut disks = disks_of(v);
    disks[1].bad_reads.insert(SUPER_B);
    let why = match Pool::assemble(disks.clone(), options(false)) {
        Ok(_) => panic!("assembled"),
        Err(why) => why,
    };
    assert!(why.contains("cannot be read"), "{why}");
    let mut v = try_mount(vec![disks[0].clone()], true).unwrap();
    assert_eq!(contents(&mut v, "f"), b"one");
}

#[test]
fn a_member_being_rebuilt_is_no_source_of_an_older_slot_of_its_own() {
    let disks = made(MIRROR2, 640);
    let mut v = mount(disks.clone());
    v.put("f", b"one").unwrap();
    let both = disks_of(v);
    // B alone goes on (A MISSING); then A is brought back and rebuilt.
    let mut b = try_mount(vec![both[1].clone()], true).unwrap();
    b.put("g", b"without a").unwrap();
    let b = disks_of(b).remove(0);
    let mut v = mount(vec![both[0].clone(), b]);
    v.put("h", b"together").unwrap();
    assert_eq!(state_of(&config_of(&v), 0), MemberState::Resilvering);
    let after = disks_of(v);
    // A alone, even degraded: its older slot is no tree to mount.
    assert!(try_mount(vec![after[0].clone()], true).is_err());
}
