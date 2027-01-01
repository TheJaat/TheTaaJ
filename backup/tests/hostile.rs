//! A hostile or damaged repository: made by someone with the password
//! who wants to hurt the machine restoring it, or rotted. Nothing here
//! may panic, hang, or write outside the restore's directory.

mod common;

use backup::format::{self, Argon, Content, Entry, Keys, Kind, Snapshot, Tree, What};
use backup::repo::{object_path, Repository};
use backup::restore::{self, restore};
use backup::verify::verify;
use backup::{Error, Target};
use common::*;

const FAST: Argon = Argon { memory: 64, passes: 1, lanes: 1 };

fn entry(name: &str, what: What) -> Entry {
    Entry { name: name.into(), mode: 0o644, owner: 0, group: 0, modified: 0, changed: 0, file: 0, torn: false, link_group: None, attributes: vec![], what }
}

/// A repository with the given tree as a backup's top, the tree's bytes
/// sealed as they are (not checked by encoding: a hostile writer's).
fn with_tree(seed: u64, plain_tree: &[u8], files: u64) -> (MemTarget, Repository<MemTarget>, Snapshot, TestEnv) {
    let target = MemTarget::new();
    let mut env = TestEnv::new(seed);
    let mut repo = Repository::init(target.clone(), &mut env, b"pw", FAST, "hostile").unwrap();
    let tree = repo.store(&mut env, Kind::Tree, plain_tree).unwrap();
    repo.flush().unwrap();
    let snapshot = Snapshot { started: 1, finished: 2, tree, source: "/".into(), machine: "m".into(), user: "u".into(), consistent: false, counts: format::Counts { files, ..Default::default() }, problems: vec![], excluded: vec![], parent: None };
    (target, repo, snapshot, env)
}

fn raw_tree(entries: &[Entry]) -> Vec<u8> {
    format::encode_tree(&Tree { entries: entries.to_vec() })
}

#[test]
fn names_that_leave_the_directory_are_refused() {
    for bad in ["..", ".", "a/b", "/etc", "", "a\0b"] {
        let tree = raw_tree(&[entry(bad, What::Symlink { target: "x".into() })]);
        assert_eq!(format::decode_tree(&tree), Err(backup::Damage::Name), "{bad:?}");
        let (_t, mut repo, snapshot, mut env) = with_tree(1, &tree, 1);
        let mut into = MemFs::new();
        let r = restore(&mut repo, &mut env, &snapshot, "", &mut into, "", &restore::Options { owners: true }).unwrap();
        assert_eq!(into.nodes.len(), 1, "nothing made");
        assert_eq!(r.failures.len(), 1, "and said");
    }
    let long = "x".repeat(256);
    assert_eq!(format::decode_tree(&raw_tree(&[entry(&long, What::Symlink { target: "x".into() })])), Err(backup::Damage::Name));
}

#[test]
fn a_name_twice_is_refused() {
    // A link "evil" to / and a directory "evil": if both were made, a
    // write into the directory would go through the link.
    let inner = raw_tree(&[]);
    let keys = Keys::derive(&[1; 32], &[2; 16]);
    let tree = raw_tree(&[entry("evil", What::Symlink { target: "/".into() }), entry("evil", What::Directory { tree: keys.id(Kind::Tree, &inner) })]);
    assert_eq!(format::decode_tree(&tree), Err(backup::Damage::Order));
}

#[test]
fn links_are_made_last_and_never_followed() {
    // A link to outside, then a directory and a file whose names sort
    // after it: all made, the link last, nothing through it.
    let target = MemTarget::new();
    let mut env = TestEnv::new(2);
    let mut repo = Repository::init(target, &mut env, b"pw", FAST, "h").unwrap();
    let chunk = repo.store(&mut env, Kind::Chunk, b"payload").unwrap();
    let sub = repo.store(&mut env, Kind::Tree, &raw_tree(&[entry("f", What::File { size: 7, content: Content::Direct(vec![chunk]) })])).unwrap();
    let top = raw_tree(&[entry("a", What::Symlink { target: "../../outside".into() }), entry("b", What::Directory { tree: sub })]);
    let tree = repo.store(&mut env, Kind::Tree, &top).unwrap();
    repo.flush().unwrap();
    let snapshot = Snapshot { started: 1, finished: 2, tree, source: "/".into(), machine: "m".into(), user: "u".into(), consistent: false, counts: format::Counts { files: 3, ..Default::default() }, problems: vec![], excluded: vec![], parent: None };
    let mut into = MemFs::new();
    into.dir("out");
    let r = restore(&mut repo, &mut env, &snapshot, "", &mut into, "out", &restore::Options { owners: true }).unwrap();
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    let paths: Vec<&String> = into.nodes.keys().collect();
    assert_eq!(paths, ["", "out", "out/a", "out/b", "out/b/f"]);
}

#[test]
fn a_hard_link_group_with_different_contents_is_written_twice() {
    let target = MemTarget::new();
    let mut env = TestEnv::new(3);
    let mut repo = Repository::init(target, &mut env, b"pw", FAST, "h").unwrap();
    let one = repo.store(&mut env, Kind::Chunk, b"one").unwrap();
    let two = repo.store(&mut env, Kind::Chunk, b"two").unwrap();
    let mut a = entry("a", What::File { size: 3, content: Content::Direct(vec![one]) });
    a.link_group = Some(1);
    let mut b = entry("b", What::File { size: 3, content: Content::Direct(vec![two]) });
    b.link_group = Some(1);
    let tree = repo.store(&mut env, Kind::Tree, &raw_tree(&[a, b])).unwrap();
    repo.flush().unwrap();
    let snapshot = Snapshot { started: 1, finished: 2, tree, source: "/".into(), machine: "m".into(), user: "u".into(), consistent: false, counts: format::Counts { files: 2, ..Default::default() }, problems: vec![], excluded: vec![], parent: None };
    let mut into = MemFs::new();
    restore(&mut repo, &mut env, &snapshot, "", &mut into, "", &restore::Options { owners: false }).unwrap();
    let d = into.describe("");
    assert!(!d.iter().any(|l| l.contains("linked-with")), "{d:?}");
}

#[test]
fn a_size_that_lies_is_said() {
    let target = MemTarget::new();
    let mut env = TestEnv::new(4);
    let mut repo = Repository::init(target, &mut env, b"pw", FAST, "h").unwrap();
    let one = repo.store(&mut env, Kind::Chunk, b"tiny").unwrap();
    let tree = repo.store(&mut env, Kind::Tree, &raw_tree(&[entry("huge", What::File { size: u64::MAX, content: Content::Direct(vec![one]) })])).unwrap();
    repo.flush().unwrap();
    let snapshot = Snapshot { started: 1, finished: 2, tree, source: "/".into(), machine: "m".into(), user: "u".into(), consistent: false, counts: format::Counts { files: 1, ..Default::default() }, problems: vec![], excluded: vec![], parent: None };
    let mut into = MemFs::new();
    let r = restore(&mut repo, &mut env, &snapshot, "", &mut into, "", &restore::Options { owners: false }).unwrap();
    assert_eq!(r.failures.len(), 1);
    assert!(into.describe("")[0].starts_with("huge: file 4 bytes"));
    repo.save_snapshot(&mut env, &snapshot).unwrap();
    assert!(!verify(&mut repo, &mut env, None, true, false).unwrap().clean());
}

#[test]
fn a_tree_shared_under_many_names_does_not_run_for_ever() {
    // 40 levels, each naming the one below twice: 2^40 paths.
    let target = MemTarget::new();
    let mut env = TestEnv::new(5);
    let mut repo = Repository::init(target, &mut env, b"pw", FAST, "h").unwrap();
    let mut below = repo.store(&mut env, Kind::Tree, &raw_tree(&[])).unwrap();
    for _ in 0..40 {
        below = repo.store(&mut env, Kind::Tree, &raw_tree(&[entry("a", What::Directory { tree: below }), entry("b", What::Directory { tree: below })])).unwrap();
    }
    repo.flush().unwrap();
    let snapshot = Snapshot { started: 1, finished: 2, tree: below, source: "/".into(), machine: "m".into(), user: "u".into(), consistent: false, counts: format::Counts { directories: 80, ..Default::default() }, problems: vec![], excluded: vec![], parent: None };
    let mut into = MemFs::new();
    let result = restore(&mut repo, &mut env, &snapshot, "", &mut into, "", &restore::Options { owners: false });
    assert!(matches!(result, Err(Error::Damaged { .. })), "stopped by the budget");
    assert!(into.nodes.len() < 2000);
    // verify and prune's walk: each tree once.
    let snapshot_id = repo.save_snapshot(&mut env, &snapshot).unwrap();
    let v = verify(&mut repo, &mut env, Some(snapshot_id), true, false).unwrap();
    assert_eq!(v.trees, 41);
}

#[test]
fn a_hostile_key_file_asks_no_more_than_allowed() {
    let mut file = format::make_key_file(&[0; 16], FAST, b"pw", &[1; 32], &[2; 12], &[3; 32]).unwrap();
    // Argon2id's memory set to 16 GiB.
    file[32..36].copy_from_slice(&(16u32 << 20).to_le_bytes());
    assert_eq!(format::decode_key_file(&file), Err(backup::Damage::Range));
    let file = format::make_key_file(&[0; 16], FAST, b"pw", &[1; 32], &[2; 12], &[3; 32]).unwrap();
    let decoded = format::decode_key_file(&file).unwrap();
    assert_eq!(format::open_key_file(&decoded, b"pw").unwrap(), [3; 32]);
    assert!(format::open_key_file(&decoded, b"pW").is_err());
}

/// Random damage to every kind of record: no panic, ever.
#[test]
fn fuzzed_records_never_panic() {
    let keys = Keys::derive(&[9; 32], &[8; 16]);
    let mut rng = Rng(0x5eed);
    let mut chunk_ids = vec![];
    for i in 0..3u8 {
        chunk_ids.push(keys.id(Kind::Chunk, &[i]));
    }
    let mut big = entry("big", What::File { size: 10, content: Content::Lists(chunk_ids.clone()) });
    big.attributes = vec![format::Attribute { name: "n".into(), kind: 1, value: vec![1, 2, 3] }];
    big.link_group = Some(5);
    big.torn = true;
    let tree = raw_tree(&[big, entry("d", What::Directory { tree: chunk_ids[0] }), entry("l", What::Symlink { target: "t".into() }), entry("s", What::File { size: 1, content: Content::Direct(chunk_ids.clone()) })]);
    assert!(format::decode_tree(&tree).is_ok());
    let snapshot = format::encode_snapshot(&Snapshot { started: 1, finished: 2, tree: [1; 32], source: "/x".into(), machine: "m".into(), user: "u".into(), consistent: true, counts: Default::default(), problems: vec![format::Problem { path: "p".into(), what: "w".into() }], excluded: vec!["e".into()], parent: Some([3; 32]) });
    assert!(format::decode_snapshot(&snapshot).is_ok());
    let list = format::encode_list(&chunk_ids);
    let key = format::make_key_file(&[0; 16], FAST, b"pw", &[1; 32], &[2; 12], &[3; 32]).unwrap();
    let config = format::encode_config_body(&format::Config::new(5, "me"));
    let (_, object) = keys.seal(Kind::Tree, &tree);
    let samples: Vec<Vec<u8>> = vec![tree, snapshot, list, key, config, object];
    for round in 0..60_000 {
        let which = round % samples.len();
        let mut bytes = samples[which].clone();
        match rng.below(4) {
            0 => {
                for _ in 0..=rng.below(4) {
                    let i = rng.below(bytes.len() as u64) as usize;
                    bytes[i] = rng.next() as u8;
                }
            }
            1 => bytes.truncate(rng.below(bytes.len() as u64) as usize),
            2 => {
                let i = rng.below(bytes.len() as u64) as usize;
                bytes[i..].iter_mut().take(4).for_each(|b| *b = 0xff);
            }
            _ => {
                let n = rng.below(64) as usize;
                for _ in 0..n {
                    bytes.push(rng.next() as u8);
                }
            }
        }
        let _ = format::decode_tree(&bytes);
        let _ = format::decode_snapshot(&bytes);
        let _ = format::decode_list(&bytes);
        let _ = format::decode_key_file(&bytes);
        let _ = format::decode_config_body(&bytes);
        let _ = format::decode_config(&bytes);
        for kind in [Kind::Tree, Kind::Chunk] {
            let _ = Keys::header(kind, &bytes);
            assert!(keys.open(kind, &bytes, None).is_err() || bytes == samples[5], "a changed object opened");
        }
    }
}

#[test]
fn an_lz4_bomb_is_refused_before_it_is_opened() {
    // A header claiming 4 GiB of plain bytes.
    let keys = Keys::derive(&[1; 32], &[2; 16]);
    let (_, mut object) = keys.seal(Kind::Chunk, &[7u8; 5000]);
    object[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(Keys::header(Kind::Chunk, &object), Err(backup::Damage::Range));
}

#[test]
fn an_object_in_another_objects_place_is_found() {
    let target = MemTarget::new();
    let mut env = TestEnv::new(6);
    let mut repo = Repository::init(target.clone(), &mut env, b"pw", FAST, "h").unwrap();
    let a = repo.store(&mut env, Kind::Chunk, b"aaaa").unwrap();
    let b = repo.store(&mut env, Kind::Chunk, b"bbbb").unwrap();
    repo.flush().unwrap();
    let bytes_b = target.state().now.files[&object_path(&b)].clone();
    let mut t = target.clone();
    t.remove(&object_path(&a)).unwrap();
    t.write_new(&object_path(&a), &bytes_b).unwrap();
    assert!(matches!(repo.load(Kind::Chunk, &a), Err(Error::Damaged { damage: backup::Damage::Id, .. })));
}
