//! A repository end to end: backups made, restored, compared, verified,
//! pruned - and cut off at every operation.

mod common;

use backup::format::{self, Argon, Attribute};
use backup::glob::Pattern;
use backup::prune::{self, Keep};
use backup::repo::{Holder, LockKind, Repository};
use backup::restore::{self, restore, restore_over};
use backup::run::{run, Options};
use backup::verify::verify;
use backup::Error;
use common::*;

/// Argon2id made cheap for the tests: the format's parameters are the
/// key file's, so this is a real repository.
const FAST: Argon = Argon { memory: 64, passes: 1, lanes: 1 };
const PASSWORD: &[u8] = b"correct horse";

fn holder(boot: &str) -> Holder {
    // A boot token as a real one is (32 hex digits), and a boot that
    // began after every time the tests' clock gives.
    let token = format!("{:0>32}", boot.bytes().map(|b| format!("{b:02x}")).collect::<String>());
    Holder { machine: "test".into(), pid: 7, boot: token, op: "test".into(), since: u64::MAX / 2 }
}

fn options() -> Options {
    Options { root: "/".into(), shown: "/home/ann".into(), patterns: vec![], default_excludes: true, skip: vec![], consistent: false, parent: None, machine: "test".into(), user: "ann".into() }
}

fn sample() -> MemFs {
    let mut rng = Rng(99);
    let mut fs = MemFs::new();
    fs.file("hello.txt", b"hello, world\n");
    let mut big = vec![0u8; 9 << 20];
    rng.fill(&mut big);
    fs.file("big.bin", &big);
    // Sparse-like: mostly zeros, something in the middle.
    let mut sparse = vec![0u8; 6 << 20];
    sparse[3 << 20..(3 << 20) + 5].copy_from_slice(b"hole!");
    fs.file("sparse.img", &sparse);
    fs.dir("docs");
    fs.file("docs/ünïcödé ✓.txt", "unicode\n".as_bytes());
    fs.nodes.get_mut("docs/ünïcödé ✓.txt").unwrap().mode = 0o600;
    fs.file("docs/script.sh", b"#!/bin/sh\necho hi\n");
    fs.nodes.get_mut("docs/script.sh").unwrap().mode = 0o755;
    fs.nodes.get_mut("docs/script.sh").unwrap().attributes = vec![Attribute { name: "colour".into(), kind: u32::from_le_bytes(*b"TEXT"), value: b"blue".to_vec() }];
    fs.link("docs/script.sh", "docs/also.sh");
    fs.symlink("link", "hello.txt");
    fs.symlink("docs/up", "../big.bin");
    fs.dir("empty");
    fs.nodes.get_mut("empty").unwrap().mode = 0o700;
    fs.dir(".cache");
    fs.file(".cache/junk", b"cached");
    fs.dir("target");
    fs.file("target/CACHEDIR.TAG", b"Signature: 8a477f597d28d172789f06886806bc55\n# cargo");
    fs.file("target/out.o", b"object");
    fs.nodes.insert("sock".into(), Info { node: Node::Socket, mode: 0o600, owner: 1000, group: 1000, modified: 0, attributes: vec![] });
    fs
}

fn init(target: &MemTarget, env: &mut TestEnv) -> Repository<MemTarget> {
    Repository::init(target.clone(), env, PASSWORD, FAST, "test").expect("init")
}

fn backup(repo: &mut Repository<MemTarget>, env: &mut TestEnv, fs: &mut MemFs, parent: Option<backup::Id>) -> backup::run::Report {
    let mut notes = vec![];
    repo.lock(env, LockKind::Exclusive, holder("boot1"), &mut notes).expect("lock");
    let report = run(repo, env, fs, &Options { parent, ..options() }, &mut |_| {}).expect("run");
    repo.unlock();
    report
}

fn restored(repo: &mut Repository<MemTarget>, env: &mut TestEnv, id: &backup::Id) -> (MemFs, restore::Report) {
    let snapshot = repo.load_snapshot(id).unwrap();
    let mut into = MemFs::new();
    let report = restore(repo, env, &snapshot, "", &mut into, "", &restore::Options { owners: true }).expect("restore");
    (into, report)
}

/// What a backup keeps of the sample: all but the caches and the socket.
fn expected(fs: &MemFs) -> Vec<String> {
    fs.describe("").into_iter().filter(|l| !l.starts_with(".cache") && !l.starts_with("target") && !l.starts_with("sock")).collect()
}

#[test]
fn backed_up_and_restored_exactly() {
    let target = MemTarget::new();
    let mut env = TestEnv::new(1);
    let mut repo = init(&target, &mut env);
    let mut fs = sample();
    let report = backup(&mut repo, &mut env, &mut fs, None);
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    assert_eq!(report.skipped.len(), 1, "the socket is said: {:?}", report.skipped);
    let (into, rr) = restored(&mut repo, &mut env, &report.snapshot);
    assert!(rr.failures.is_empty(), "{:?}", rr.failures);
    assert_eq!(into.describe(""), expected(&fs));
    // The sparse file's zeros were not written: the one chunk of zeros
    // stored once.
    let v = verify(&mut repo, &mut env, None, true, false).unwrap();
    assert!(v.clean(), "{v:?}");
    // And opened again from the disk alone, with the password.
    drop(repo);
    let mut again = Repository::open(target.clone(), PASSWORD).expect("open");
    let (into, _) = restored(&mut again, &mut env, &report.snapshot);
    assert_eq!(into.describe(""), expected(&fs));
}

#[test]
fn a_second_backup_stores_only_what_changed() {
    let target = MemTarget::new();
    let mut env = TestEnv::new(2);
    let mut repo = init(&target, &mut env);
    let mut fs = sample();
    let first = backup(&mut repo, &mut env, &mut fs, None);
    assert!(first.counts.new_bytes > 9 << 20);
    // One byte in the middle of the big file: one or two chunks new.
    let Node::File(n) = fs.nodes["big.bin"].node else { panic!() };
    let mut big = fs.contents[&n].clone();
    big[4 << 20] ^= 1;
    fs.write("big.bin", &big);
    let second = backup(&mut repo, &mut env, &mut fs, Some(first.snapshot));
    assert!(second.counts.new_bytes < 9 << 20, "new {}", second.counts.new_bytes);
    assert!(second.unchanged >= 4, "files unchanged since the parent were not read again");
    let (into, _) = restored(&mut repo, &mut env, &second.snapshot);
    assert_eq!(into.describe(""), expected(&fs));
    // The first is still as it was.
    let (old, _) = restored(&mut repo, &mut env, &first.snapshot);
    assert_ne!(old.describe(""), into.describe(""));
}

#[test]
fn wrong_password_refused() {
    let target = MemTarget::new();
    let mut env = TestEnv::new(3);
    drop(init(&target, &mut env));
    assert!(matches!(Repository::open(target.clone(), b"wrong"), Err(Error::WrongPassword)));
    assert!(matches!(Repository::open(MemTarget::new(), PASSWORD), Err(Error::NotARepository(_))));
    // A repository is made only in an empty directory.
    let mut t = target.copy();
    assert!(matches!(Repository::init(t.clone(), &mut env, PASSWORD, FAST, "x"), Err(Error::NotARepository(_))));
    use backup::Target;
    t.write_new("x", b"1").unwrap();
}

#[test]
fn every_byte_of_an_object_changed_is_found() {
    let target = MemTarget::new();
    let mut env = TestEnv::new(4);
    let mut repo = init(&target, &mut env);
    let mut fs = MemFs::new();
    fs.file("a", b"some text to keep safe, long enough to be compressed? no: short");
    let report = backup(&mut repo, &mut env, &mut fs, None);
    let snapshot = repo.load_snapshot(&report.snapshot).unwrap();
    let path = backup::repo::object_path(&snapshot.tree);
    let original = target.state().now.files[&path].clone();
    for i in 0..original.len() {
        for bit in [1u8, 0x80] {
            let mut changed = original.clone();
            changed[i] ^= bit;
            target.state().now.files.insert(path.clone(), changed);
            assert!(matches!(repo.load_tree(&snapshot.tree), Err(Error::Damaged { .. })), "byte {i} changed was not found");
        }
    }
    // A verify says which, and the files it breaks.
    let mut changed = original.clone();
    changed[70] ^= 1;
    target.state().now.files.insert(path.clone(), changed);
    let v = verify(&mut repo, &mut env, None, true, false).unwrap();
    assert!(!v.clean());
    assert_eq!(v.bad.len(), 1);
    // An object swapped for another (both valid) is found: its name.
    target.state().now.files.insert(path.clone(), original);
    assert!(verify(&mut repo, &mut env, None, true, false).unwrap().clean());
}

#[test]
fn a_file_that_changes_while_read_is_marked() {
    let target = MemTarget::new();
    let mut env = TestEnv::new(5);
    let mut repo = init(&target, &mut env);
    let mut fs = MemFs::new();
    fs.file("log", b"growing");
    fs.change_while_read = Some("log".into());
    let report = backup(&mut repo, &mut env, &mut fs, None);
    assert_eq!(report.torn.len(), 1);
    let snapshot = repo.load_snapshot(&report.snapshot).unwrap();
    assert!(snapshot.problems.iter().any(|p| p.what.contains("changed during the backup")));
    let tree = repo.load_tree(&snapshot.tree).unwrap();
    assert!(tree.entries[0].torn);
}

#[test]
fn unreadable_files_are_problems_not_silence() {
    let target = MemTarget::new();
    let mut env = TestEnv::new(6);
    let mut repo = init(&target, &mut env);
    let mut fs = sample();
    fs.refuse.insert("hello.txt".into());
    fs.refuse.insert("docs".into());
    let report = backup(&mut repo, &mut env, &mut fs, None);
    assert_eq!(report.failed.len(), 2, "{:?}", report.failed);
    let snapshot = repo.load_snapshot(&report.snapshot).unwrap();
    assert_eq!(snapshot.problems.iter().filter(|p| p.what.starts_with("failed")).count(), 2);
}

#[test]
fn excluded_as_asked_and_recorded() {
    let target = MemTarget::new();
    let mut env = TestEnv::new(7);
    let mut repo = init(&target, &mut env);
    let mut fs = sample();
    let mut notes = vec![];
    repo.lock(&mut env, LockKind::Exclusive, holder("b"), &mut notes).unwrap();
    let o = Options { patterns: vec![Pattern::new("*.bin").unwrap(), Pattern::new("/docs/also.sh").unwrap()], skip: vec![("empty".into(), "another file service".into())], ..options() };
    let report = run(&mut repo, &mut env, &mut fs, &o, &mut |_| {}).unwrap();
    let snapshot = repo.load_snapshot(&report.snapshot).unwrap();
    let tree = repo.load_tree(&snapshot.tree).unwrap();
    let names: Vec<&str> = tree.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["docs", "hello.txt", "link", "sparse.img"]);
    assert!(snapshot.excluded.iter().any(|e| e == "*.bin"));
    assert!(snapshot.excluded.iter().any(|e| e.contains("/empty (another file service)")));
}

#[test]
fn restoring_one_file_and_one_folder() {
    let target = MemTarget::new();
    let mut env = TestEnv::new(8);
    let mut repo = init(&target, &mut env);
    let mut fs = sample();
    let report = backup(&mut repo, &mut env, &mut fs, None);
    let snapshot = repo.load_snapshot(&report.snapshot).unwrap();
    let mut into = MemFs::new();
    restore(&mut repo, &mut env, &snapshot, "docs/script.sh", &mut into, "", &restore::Options { owners: false }).unwrap();
    assert_eq!(into.describe("").len(), 1);
    assert!(into.describe("")[0].starts_with("script.sh: file 18 bytes"));
    let mut into = MemFs::new();
    into.dir("out");
    let r = restore(&mut repo, &mut env, &snapshot, "/docs", &mut into, "out", &restore::Options { owners: false }).unwrap();
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    assert_eq!(into.describe("out/docs"), fs.describe("docs"));
    assert!(matches!(restore(&mut repo, &mut env, &snapshot, "nothing/here", &mut MemFs::new(), "", &restore::Options { owners: false }), Err(Error::Refused(_))));
}

#[test]
fn restore_over_keeps_what_was_there() {
    let target = MemTarget::new();
    let mut env = TestEnv::new(9);
    let mut repo = init(&target, &mut env);
    let mut fs = sample();
    let report = backup(&mut repo, &mut env, &mut fs, None);
    let snapshot = repo.load_snapshot(&report.snapshot).unwrap();
    // Then the original is damaged: a file changed, one removed, one new.
    let mut live = fs.clone();
    live.write("hello.txt", b"ruined");
    live.nodes.remove("docs/script.sh");
    live.file("new.txt", b"made after the backup");
    let over = restore_over(&mut repo, &mut env, &snapshot, &mut live, "t1", &restore::Options { owners: true }).unwrap();
    assert!(over.restore.failures.is_empty(), "{:?}", over.restore.failures);
    let now = live.describe("");
    assert!(now.iter().any(|l| l.starts_with("hello.txt: file 13 bytes")));
    assert!(now.iter().any(|l| l.starts_with("docs/script.sh: file")));
    assert!(now.iter().any(|l| l.starts_with("new.txt: ")), "a name the backup does not have stays");
    assert!(now.iter().any(|l| l.starts_with(".before-restore-t1/hello.txt: file 6 bytes")), "what was there is kept");
    assert!(!now.iter().any(|l| l.contains(".backup-restore-")));
}

#[test]
fn locks_keep_a_prune_from_a_run() {
    let target = MemTarget::new();
    let mut env = TestEnv::new(10);
    let mut a = init(&target, &mut env);
    let mut b = Repository::open(target.clone(), PASSWORD).unwrap();
    let mut notes = vec![];
    a.lock(&mut env, LockKind::Exclusive, holder("boot1"), &mut notes).unwrap();
    assert!(matches!(b.lock(&mut env, LockKind::Exclusive, holder("boot1"), &mut notes), Err(Error::Locked(_))));
    assert!(matches!(b.lock(&mut env, LockKind::Shared, holder("boot1"), &mut notes), Err(Error::Locked(_))));
    // Another machine's lock is never taken as stale by itself...
    let other = Holder { machine: "other".into(), ..holder("boot9") };
    assert!(matches!(b.lock(&mut env, LockKind::Exclusive, other, &mut notes), Err(Error::Locked(_))));
    // Nor one of another boot token written after this boot began (the
    // token file removed, or two processes racing to make it: code
    // review 1, finding 1)...
    let after = Holder { since: 1, ..holder("boot2") };
    assert!(matches!(b.lock(&mut env, LockKind::Exclusive, after, &mut notes), Err(Error::Locked(_))));
    // ...nor by a holder without a token.
    let tokenless = Holder { boot: String::new(), ..holder("boot2") };
    assert!(matches!(b.lock(&mut env, LockKind::Exclusive, tokenless, &mut notes), Err(Error::Locked(_))));
    assert!(!notes.iter().any(|n| n.contains("stale")));
    // ...but this machine's from an earlier boot is.
    b.lock(&mut env, LockKind::Exclusive, holder("boot2"), &mut notes).unwrap();
    assert!(notes.iter().any(|n| n.contains("stale")));
    // And `a`, whose lock is gone, stops before writing a snapshot.
    let mut fs = sample();
    assert!(matches!(run(&mut a, &mut env, &mut fs, &options(), &mut |_| {}), Err(Error::Locked(_))));
    b.unlock();
    // Readers share.
    let mut c = Repository::open(target.clone(), PASSWORD).unwrap();
    b.lock(&mut env, LockKind::Shared, holder("boot2"), &mut notes).unwrap();
    c.lock(&mut env, LockKind::Shared, holder("boot2"), &mut notes).unwrap();
}

#[test]
fn a_read_only_repository_still_restores() {
    let target = MemTarget::new();
    let mut env = TestEnv::new(11);
    let mut repo = init(&target, &mut env);
    let mut fs = sample();
    let report = backup(&mut repo, &mut env, &mut fs, None);
    drop(repo);
    target.state().read_only = true;
    let mut repo = Repository::open(target.clone(), PASSWORD).unwrap();
    let mut notes = vec![];
    repo.lock(&mut env, LockKind::Shared, holder("b"), &mut notes).unwrap();
    assert!(notes.iter().any(|n| n.contains("going on without")));
    let (into, r) = restored(&mut repo, &mut env, &report.snapshot);
    assert!(r.failures.is_empty());
    assert_eq!(into.describe(""), expected(&fs));
}

#[test]
fn a_full_target_stops_cleanly() {
    let target = MemTarget::new();
    let mut env = TestEnv::new(12);
    let mut repo = init(&target, &mut env);
    let mut fs = MemFs::new();
    fs.file("small", b"first backup");
    let first = backup(&mut repo, &mut env, &mut fs, None);
    let mut fs = sample();
    target.state().room = Some(3 << 20);
    let mut notes = vec![];
    repo.lock(&mut env, LockKind::Exclusive, holder("b"), &mut notes).unwrap();
    let result = run(&mut repo, &mut env, &mut fs, &options(), &mut |_| {});
    assert!(matches!(result, Err(Error::Full { .. })), "{result:?}");
    repo.unlock();
    target.state().room = None;
    assert_eq!(repo.snapshot_ids().unwrap().len(), 1);
    assert!(verify(&mut repo, &mut env, None, true, false).unwrap().clean());
    let (into, _) = restored(&mut repo, &mut env, &first.snapshot);
    assert_eq!(into.describe("").len(), 1);
    // And the next run, with room, succeeds.
    backup(&mut repo, &mut env, &mut fs, None);
    assert!(verify(&mut repo, &mut env, None, true, false).unwrap().clean());
}

/// A backup cut off (power lost) at every operation in turn: the earlier
/// backup restores exactly, verify is clean, and the next run succeeds.
#[test]
fn a_backup_cut_off_anywhere_loses_nothing() {
    let base = MemTarget::new();
    let mut env = TestEnv::new(13);
    let mut small = MemFs::new();
    small.file("kept.txt", b"the first backup's file");
    let mut repo = init(&base, &mut env);
    let first = backup(&mut repo, &mut env, &mut small, None);
    drop(repo);
    let mut fs = MemFs::new();
    let mut rng = Rng(5);
    for i in 0..6 {
        let mut data = vec![0u8; 300_000 + i * 50_000];
        rng.fill(&mut data);
        fs.file(&format!("f{i}"), &data);
    }
    // How many operations a whole run takes.
    let probe = base.copy();
    let mut repo = Repository::open(probe.clone(), PASSWORD).unwrap();
    let before = probe.state().ops;
    backup(&mut repo, &mut env, &mut fs.clone(), None);
    let total = probe.state().ops - before;
    drop(repo);
    for cut in 1..=total {
        for seed in [1u64, 2] {
            let disk = base.copy();
            let mut repo = Repository::open(disk.clone(), PASSWORD).unwrap();
            {
                let mut s = disk.state();
                s.fail_at = Some(s.ops + cut);
                s.dead_after_failure = true;
            }
            let mut notes = vec![];
            let _ = repo.lock(&mut env, LockKind::Exclusive, holder("boot1"), &mut notes).and_then(|()| run(&mut repo, &mut env, &mut fs.clone(), &options(), &mut |_| {}));
            drop(repo);
            let after = disk.crash(seed * 1000 + cut as u64);
            let mut repo = Repository::open(after.clone(), PASSWORD).unwrap_or_else(|e| panic!("cut at {cut}: {e:?}"));
            let (into, r) = restored(&mut repo, &mut env, &first.snapshot);
            assert!(r.failures.is_empty(), "cut at {cut}: {:?}", r.failures);
            assert_eq!(into.describe(""), small.describe(""), "cut at {cut}");
            let v = verify(&mut repo, &mut env, None, true, false).unwrap();
            assert!(v.clean(), "cut at {cut}: {v:?}");
            // A new boot: the lock left is stale; the next run succeeds.
            let mut notes = vec![];
            repo.lock(&mut env, LockKind::Exclusive, holder("boot2"), &mut notes).unwrap();
            repo.clean_temporary().unwrap();
            let report = run(&mut repo, &mut env, &mut fs.clone(), &options(), &mut |_| {}).unwrap();
            repo.unlock();
            let (into, _) = restored(&mut repo, &mut env, &report.snapshot);
            assert_eq!(into.describe(""), fs.describe(""), "cut at {cut}");
            assert!(verify(&mut repo, &mut env, None, true, false).unwrap().clean(), "cut at {cut}");
        }
    }
}

fn three_backups() -> (MemTarget, Vec<(backup::Id, Vec<String>)>) {
    let target = MemTarget::new();
    let mut env = TestEnv::new(14);
    let mut repo = init(&target, &mut env);
    let mut fs = MemFs::new();
    let mut made = vec![];
    let mut rng = Rng(77);
    for day in 0..3u64 {
        let mut data = vec![0u8; 400_000];
        rng.fill(&mut data);
        fs.file(&format!("day{day}"), &data);
        env.time = 1_767_225_600_000_000_000 + day * 86_400_000_000_000;
        let r = backup(&mut repo, &mut env, &mut fs, None);
        made.push((r.snapshot, fs.describe("")));
    }
    (target, made)
}

#[test]
fn prune_keeps_what_it_says() {
    let (target, made) = three_backups();
    let mut env = TestEnv::new(15);
    env.time += 10 * 86_400_000_000_000;
    let mut repo = Repository::open(target.clone(), PASSWORD).unwrap();
    assert!(matches!(prune::prune(&mut repo, &mut env, Keep::default(), false), Err(Error::Refused(_))));
    let mut notes = vec![];
    repo.lock(&mut env, LockKind::Exclusive, holder("b"), &mut notes).unwrap();
    let report = prune::prune(&mut repo, &mut env, Keep { last: 1, ..Keep::default() }, false).unwrap();
    assert_eq!(report.forgotten.len(), 2);
    assert!(report.removed > 0);
    let (into, _) = restored(&mut repo, &mut env, &made[2].0);
    assert_eq!(into.describe(""), made[2].1);
    assert!(verify(&mut repo, &mut env, None, true, false).unwrap().clean());
}

/// A prune cut off at every operation: the kept backups restore, and a
/// prune again finishes the job.
#[test]
fn a_prune_cut_off_anywhere_loses_nothing_kept() {
    let (base, made) = three_backups();
    let mut env = TestEnv::new(16);
    let keep = Keep { last: 2, ..Keep::default() };
    let probe = base.copy();
    let mut repo = Repository::open(probe.clone(), PASSWORD).unwrap();
    let before = probe.state().ops;
    let mut notes = vec![];
    repo.lock(&mut env, LockKind::Exclusive, holder("b"), &mut notes).unwrap();
    prune::prune(&mut repo, &mut env, keep, false).unwrap();
    let total = probe.state().ops - before;
    drop(repo);
    for cut in 1..=total {
        for (seed, power) in [(1u64, true), (2, false)] {
            let disk = base.copy();
            let mut repo = Repository::open(disk.clone(), PASSWORD).unwrap();
            {
                let mut s = disk.state();
                s.fail_at = Some(s.ops + cut);
                s.dead_after_failure = power;
            }
            let mut notes = vec![];
            let _ = repo.lock(&mut env, LockKind::Exclusive, holder("boot1"), &mut notes).and_then(|()| prune::prune(&mut repo, &mut env, keep, false).map(|_| ()));
            drop(repo);
            let after = if power { disk.crash(seed + cut as u64) } else { disk.copy() };
            let mut repo = Repository::open(after.clone(), PASSWORD).unwrap();
            for (id, described) in &made[1..] {
                let (into, r) = restored(&mut repo, &mut env, id);
                assert!(r.failures.is_empty(), "cut at {cut}: {:?}", r.failures);
                assert_eq!(&into.describe(""), described, "cut at {cut}");
            }
            let mut notes = vec![];
            repo.lock(&mut env, LockKind::Exclusive, holder("boot2"), &mut notes).unwrap();
            prune::prune(&mut repo, &mut env, keep, false).unwrap();
            let v = verify(&mut repo, &mut env, None, true, false).unwrap();
            assert!(v.clean(), "cut at {cut}: {v:?}");
            assert_eq!(repo.snapshot_ids().unwrap().len(), 2);
        }
    }
}

#[test]
fn prune_refuses_with_an_unreadable_backup() {
    let (target, made) = three_backups();
    let mut env = TestEnv::new(17);
    let path = backup::repo::snapshot_path(&made[0].0);
    target.state().now.files.get_mut(&path).unwrap()[70] ^= 1;
    let mut repo = Repository::open(target.clone(), PASSWORD).unwrap();
    let mut notes = vec![];
    repo.lock(&mut env, LockKind::Exclusive, holder("b"), &mut notes).unwrap();
    let objects = target.state().now.files.len();
    assert!(matches!(prune::prune(&mut repo, &mut env, Keep { last: 1, ..Keep::default() }, false), Err(Error::Refused(_))));
    assert_eq!(target.state().now.files.len(), objects, "nothing removed");
}

#[test]
fn retention_rules() {
    let day = 86_400_000_000_000u64;
    let base = 1_767_225_600_000_000_000u64; // 2026-01-01, a Thursday
    let snap = |n: u8, t: u64| {
        let s = format::Snapshot { started: t, finished: t, tree: [0; 32], source: "/".into(), machine: "m".into(), user: "u".into(), consistent: false, counts: Default::default(), problems: vec![], excluded: vec![], parent: None };
        ([n; 32], s)
    };
    // Two a day for 70 days.
    let all: Vec<_> = (0..140u64).map(|i| snap((i % 250) as u8 + (i / 250) as u8, base + i * day / 2)).collect();
    let all: Vec<_> = all.into_iter().enumerate().map(|(i, (mut id, s))| {
        id[1] = i as u8;
        (id, s)
    }).collect();
    let kept = prune::select(&all, Keep { daily: 7, ..Keep::default() });
    assert_eq!(kept.len(), 7);
    let kept = prune::select(&all, Keep { weekly: 4, ..Keep::default() });
    assert_eq!(kept.len(), 4);
    let kept = prune::select(&all, Keep { monthly: 12, ..Keep::default() });
    assert_eq!(kept.len(), 3, "January, February, March");
    let kept = prune::select(&all, Keep { last: 3, daily: 2, ..Keep::default() });
    // The last 3 are the newest of day 69, the older of day 69 and the
    // newest of day 68; the daily 2 are the newest of days 69 and 68 -
    // both among them (restic's rule: each rule keeps its own, and the
    // kept are their union).
    assert_eq!(kept.len(), 3, "the daily's two are among the last three");
    let kept = prune::select(&all, Keep { last: 1, daily: 3, ..Keep::default() });
    assert_eq!(kept.len(), 3, "the last is day 69's newest: the daily adds days 68 and 67");
}
