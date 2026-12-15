use super::*;
use crate::Version;
use alloc::collections::BTreeMap;
use alloc::string::ToString;
use alloc::vec;

/// A disk in memory that can be cut off: after `left` more steps, the
/// next one stops half done (a write leaves half its bytes; a rename or
/// a remove does not happen) and every one after it fails - the machine
/// has stopped. A RENAME is one step, as TaajFS makes it.
#[derive(Clone, Default)]
struct Memory {
    files: BTreeMap<String, Vec<u8>>,
    left: Option<usize>,
    steps: usize,
}

impl Memory {
    fn step(&mut self) -> Result<bool, String> {
        self.steps += 1;
        match self.left {
            None => Ok(true),
            Some(0) => {
                self.left = Some(usize::MAX);
                Ok(false)
            }
            Some(usize::MAX) => Err("stopped".to_string()),
            Some(n) => {
                self.left = Some(n - 1);
                Ok(true)
            }
        }
    }
}

impl Disk for Memory {
    fn read(&mut self, path: &str) -> Result<Option<Vec<u8>>, String> {
        if self.left == Some(usize::MAX) {
            return Err("stopped".to_string());
        }
        Ok(self.files.get(path).cloned())
    }
    fn write(&mut self, path: &str, bytes: &[u8]) -> Result<(), String> {
        if self.step()? {
            self.files.insert(path.to_string(), bytes.to_vec());
            Ok(())
        } else {
            self.files.insert(path.to_string(), bytes[..bytes.len() / 2].to_vec());
            Err("cut".to_string())
        }
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
        if !self.step()? {
            return Err("cut".to_string());
        }
        let bytes = self.files.remove(from).ok_or("no such file")?;
        self.files.insert(to.to_string(), bytes);
        Ok(())
    }
    fn remove(&mut self, path: &str) -> Result<(), String> {
        if !self.step()? {
            return Err("cut".to_string());
        }
        self.files.remove(path).map(|_| ()).ok_or_else(|| "no such file".to_string())
    }
    fn files(&mut self, directory: &str) -> Result<Vec<String>, String> {
        if self.left == Some(usize::MAX) {
            return Err("stopped".to_string());
        }
        let prefix = alloc::format!("{directory}/");
        Ok(self.files.keys().filter_map(|path| path.strip_prefix(&prefix)).filter(|rest| !rest.contains('/')).map(String::from).collect())
    }
}

fn v(text: &str) -> Version {
    Version::parse(text).unwrap()
}

fn set(packages: &[(&str, &str)]) -> Active {
    let mut list = Active::default();
    for (name, version) in packages {
        list.with(name, v(version));
    }
    list
}

/// A package file's bytes: whole, so that half of one is told apart.
fn bytes(name: &str, version: Version) -> Vec<u8> {
    alloc::format!("the package {name} {version}, signed").into_bytes()
}

/// A disk with `list` in use and its packages there.
fn disk(list: &Active) -> Memory {
    let mut disk = Memory::default();
    disk.files.insert(LIST.to_string(), list.text().into_bytes());
    for (name, version) in &list.packages {
        disk.files.insert(active::file(name, *version), bytes(name, *version));
    }
    disk.files.insert("packages/trusted/test.pub".to_string(), b"a key".to_vec());
    disk
}

/// What `pkg` does to change the set: each new package copied under a
/// name of its own and renamed, then the switch, then the clean-up.
fn change(disk: &mut Memory, new: &Active, keep: bool) -> Result<(), String> {
    let old = read(disk, LIST)?.unwrap_or_default();
    for (name, version) in &new.packages {
        if old.packages.iter().any(|(there, at)| there == name && at == version) {
            continue;
        }
        let path = active::file(name, *version);
        if disk.files.contains_key(&path) {
            continue;
        }
        let part = alloc::format!("{path}.part");
        disk.write(&part, &bytes(name, *version))?;
        disk.rename(&part, &path)?;
    }
    switch(disk, new, keep)?;
    collect(disk).map(|_| ())
}

/// Every package `list` names is on the disk, whole.
fn whole(disk: &Memory, list: &Active) -> bool {
    list.packages.iter().all(|(name, version)| disk.files.get(&active::file(name, *version)) == Some(&bytes(name, *version)))
}

fn in_use(disk: &mut Memory) -> Active {
    read(disk, LIST).unwrap().unwrap_or_default()
}

fn kept(disk: &mut Memory) -> Option<Active> {
    read(disk, PREVIOUS).unwrap()
}

#[test]
fn update_rollback_and_confirm() {
    let old = set(&[("base", "1.0.0"), ("hello", "1.0.0")]);
    let new = set(&[("base", "1.1.0"), ("hello", "2.0.0")]);
    let mut d = disk(&old);
    change(&mut d, &new, true).unwrap();
    assert_eq!(in_use(&mut d), new);
    assert_eq!(kept(&mut d), Some(old.clone()));
    assert!(whole(&d, &old) && whole(&d, &new), "both sets' packages kept");
    // Back.
    assert_eq!(rollback(&mut d), Ok(old.clone()));
    assert_eq!(collect(&mut d).unwrap(), vec!["base-1.1.0.pkg".to_string(), "hello-2.0.0.pkg".to_string()]);
    assert_eq!(in_use(&mut d), old);
    assert_eq!(kept(&mut d), None);
    assert!(whole(&d, &old));
    assert!(rollback(&mut d).unwrap_err().starts_with("no set is kept"));
    // Again, then confirmed: the old set's packages go.
    change(&mut d, &new, true).unwrap();
    assert_eq!(confirm(&mut d), Ok(Some(old.clone())));
    assert_eq!(collect(&mut d).unwrap(), vec!["base-1.0.0.pkg".to_string(), "hello-1.0.0.pkg".to_string()]);
    assert_eq!(kept(&mut d), None);
    assert_eq!(confirm(&mut d), Ok(None));
    assert!(whole(&d, &new));
    assert!(d.files.contains_key("packages/trusted/test.pub"), "nothing but packages is collected");
}

#[test]
fn the_set_kept_is_the_last_confirmed() {
    let one = set(&[("hello", "1.0.0")]);
    let two = set(&[("hello", "2.0.0")]);
    let three = set(&[("hello", "3.0.0")]);
    let mut d = disk(&one);
    change(&mut d, &two, true).unwrap();
    change(&mut d, &three, true).unwrap();
    assert_eq!(kept(&mut d), Some(one.clone()));
    // Two was never confirmed: neither kept nor in use, so gone.
    assert!(!d.files.contains_key(&active::file("hello", v("2.0.0"))));
    assert!(whole(&d, &one) && whole(&d, &three));
    // A change that is not an update keeps nothing of its own, and
    // takes nothing the kept set needs.
    change(&mut d, &Active::default(), false).unwrap();
    assert_eq!(kept(&mut d), Some(one.clone()));
    assert!(whole(&d, &one));
    assert_eq!(rollback(&mut d), Ok(one));
}

#[test]
fn nothing_collected_past_a_list_not_understood() {
    let old = set(&[("hello", "1.0.0")]);
    let mut d = disk(&old);
    d.files.insert("packages/stray-1.0.0.pkg".to_string(), b"x".to_vec());
    d.files.insert(PREVIOUS.to_string(), b"not a list\n".to_vec());
    assert!(collect(&mut d).is_err());
    assert!(d.files.contains_key("packages/stray-1.0.0.pkg"));
    assert!(rollback(&mut d).is_err());
    // Let go: it could never be put back.
    assert_eq!(confirm(&mut d), Ok(Some(Active::default())));
    assert_eq!(collect(&mut d).unwrap(), vec!["stray-1.0.0.pkg".to_string()]);
    d.files.insert(LIST.to_string(), vec![0xff]);
    assert!(collect(&mut d).is_err());
    assert!(switch(&mut d, &old, true).is_err());
}

/// A change cut off at every step it takes: afterwards the old set is
/// in use or the new one, every package of the set in use and of the
/// set kept is whole, and the next command (a collect) or the change
/// made again leaves it right.
/// (`again`: whether the change can be made a second time - a rollback
/// cannot: nothing is kept once it has been made.)
fn cut_everywhere(start: &Memory, run: &dyn Fn(&mut Memory) -> Result<(), String>, old: &Active, new: &Active, kept_after: Option<&Active>, again: bool) {
    let mut whole_run = start.clone();
    run(&mut whole_run).unwrap();
    let steps = whole_run.steps;
    assert!(steps > 0);
    for cut in 0..steps {
        let mut d = start.clone();
        d.left = Some(cut);
        assert!(run(&mut d).is_err(), "cut at step {cut} of {steps}");
        d.left = None;
        let now = in_use(&mut d);
        assert!(now == *old || now == *new, "cut at {cut}: in use {now:?}");
        assert!(whole(&d, &now), "cut at {cut}: a package of the set in use is not whole");
        if let Some(previous) = kept(&mut d) {
            assert!(whole(&d, &previous), "cut at {cut}: a package of the set kept is not whole");
        }
        if now == *new {
            if let Some(after) = kept_after {
                assert_eq!(kept(&mut d).as_ref(), Some(after), "cut at {cut}: the new set in use and the old one not kept");
            }
        }
        // The next command cleans up after it.
        collect(&mut d).unwrap();
        let now = in_use(&mut d);
        assert!(whole(&d, &now), "cut at {cut}, then collected");
        assert!(!d.files.keys().any(|path| path.ends_with(".part")), "cut at {cut}: a copy cut off is left");
        // And the change made again ends as one never cut.
        if again || now == *old {
            run(&mut d).unwrap();
        }
        assert_eq!(in_use(&mut d), in_use(&mut whole_run.clone()), "cut at {cut}, then made again");
        assert_eq!(d.files.keys().collect::<Vec<_>>(), whole_run.files.keys().collect::<Vec<_>>(), "cut at {cut}, then made again");
    }
}

#[test]
fn cut_during_an_update() {
    let old = set(&[("base", "1.0.0"), ("hello", "1.0.0"), ("tool", "1.0.0")]);
    let new = set(&[("base", "1.1.0"), ("hello", "2.0.0"), ("tool", "1.0.0")]);
    let start = disk(&old);
    let target = new.clone();
    cut_everywhere(&start, &move |d| change(d, &target, true), &old, &new, Some(&old), true);
}

#[test]
fn cut_during_a_rollback_and_a_confirm() {
    let old = set(&[("hello", "1.0.0")]);
    let new = set(&[("hello", "2.0.0")]);
    let mut updated = disk(&old);
    change(&mut updated, &new, true).unwrap();
    updated.steps = 0;
    cut_everywhere(
        &updated,
        &|d| {
            rollback(d)?;
            collect(d).map(|_| ())
        },
        &new,
        &old,
        None,
        false,
    );
    cut_everywhere(
        &updated,
        &|d| {
            confirm(d)?;
            collect(d).map(|_| ())
        },
        &new,
        &new,
        None,
        true,
    );
}

#[test]
fn cut_during_a_change_while_a_set_is_kept() {
    let one = set(&[("hello", "1.0.0")]);
    let two = set(&[("extra", "1.0.0"), ("hello", "2.0.0")]);
    let three = set(&[("hello", "2.0.0")]);
    let mut updated = disk(&one);
    change(&mut updated, &two, true).unwrap();
    updated.steps = 0;
    let target = three.clone();
    cut_everywhere(&updated, &move |d| change(d, &target, false), &two, &three, Some(&one), true);
}

// ---- at each start (J102: init's automatic rollback) --------------------

/// An update made and kept: the disk as `pkg update` leaves it.
fn updated() -> (Memory, Active, Active) {
    let old = set(&[("base", "1.0.0"), ("hello", "1.0.0")]);
    let new = set(&[("base", "1.1.0"), ("hello", "2.0.0")]);
    let mut d = disk(&old);
    change(&mut d, &new, true).unwrap();
    (d, old, new)
}

#[test]
fn an_update_is_tried_once_and_kept_once_it_came_up() {
    let (mut d, old, new) = updated();
    assert_eq!(at_boot(&mut d).unwrap(), Boot::Trying(new.clone()));
    assert!(came_up(&mut d).unwrap());
    // From then on it is not tried again, and the old set is still kept:
    // `pkg rollback` by hand still goes back.
    for _ in 0..3 {
        assert_eq!(at_boot(&mut d).unwrap(), Boot::Settled);
        assert!(!came_up(&mut d).unwrap());
    }
    assert_eq!(in_use(&mut d), new);
    assert_eq!(kept(&mut d), Some(old.clone()));
    assert!(!d.files.contains_key(TRIED));
    // By hand: back, and the markers let go at the next start.
    rollback(&mut d).unwrap();
    assert_eq!(at_boot(&mut d).unwrap(), Boot::Settled);
    assert_eq!(in_use(&mut d), old);
    assert!(!d.files.contains_key(CAME_UP) && !d.files.contains_key(TRIED));
}

#[test]
fn a_start_that_never_came_up_is_rolled_back_at_the_next() {
    let (mut d, old, new) = updated();
    assert_eq!(at_boot(&mut d).unwrap(), Boot::Trying(new.clone()));
    // No came_up: the machine stopped, hung or was reset.
    assert_eq!(at_boot(&mut d).unwrap(), Boot::RolledBack(old.clone()));
    collect(&mut d).unwrap();
    assert_eq!(in_use(&mut d), old);
    assert_eq!(kept(&mut d), None);
    assert!(whole(&d, &old));
    assert!(!whole(&d, &new), "the update's packages are collected");
    assert!(!d.files.contains_key(TRIED) && !d.files.contains_key(CAME_UP));
    assert_eq!(at_boot(&mut d).unwrap(), Boot::Settled);
}

#[test]
fn no_update_nothing_tried() {
    let old = set(&[("base", "1.0.0")]);
    let mut d = disk(&old);
    for _ in 0..2 {
        assert_eq!(at_boot(&mut d).unwrap(), Boot::Settled);
        assert!(!came_up(&mut d).unwrap());
    }
    assert_eq!(in_use(&mut d), old);
}

#[test]
fn an_update_made_during_a_trial_is_tried_at_the_next_start() {
    let (mut d, _old, new) = updated();
    assert_eq!(at_boot(&mut d).unwrap(), Boot::Trying(new.clone()));
    // Before the start came up, another update (the old set stays the one
    // kept, the last confirmed).
    let newer = set(&[("base", "1.2.0"), ("hello", "2.0.0")]);
    change(&mut d, &newer, true).unwrap();
    assert!(came_up(&mut d).unwrap());
    // What came up was `new`, not `newer`: `newer` is tried next.
    assert_eq!(d.files.get(CAME_UP), Some(&new.text().into_bytes()));
    assert_eq!(at_boot(&mut d).unwrap(), Boot::Trying(newer));
}

#[test]
fn a_stale_tried_mark_never_rolls_back_a_later_update_untried() {
    let (mut d, old, new) = updated();
    assert_eq!(at_boot(&mut d).unwrap(), Boot::Trying(new.clone()));
    // came_up cut off after its RENAME: TRIED left behind.
    d.files.insert(CAME_UP.to_string(), new.text().into_bytes());
    assert_eq!(at_boot(&mut d).unwrap(), Boot::Settled);
    assert!(!d.files.contains_key(TRIED));
    let newer = set(&[("base", "1.2.0"), ("hello", "2.0.0")]);
    change(&mut d, &newer, true).unwrap();
    assert_eq!(at_boot(&mut d).unwrap(), Boot::Trying(newer));
    assert_eq!(kept(&mut d), Some(old));
}

/// `run` cut at every step it takes: afterwards a start finds a set in use
/// that is whole, and never rolls back a set that came up, nor keeps
/// trying for ever.
fn boot_cut_everywhere(start: &Memory, run: &dyn Fn(&mut Memory) -> Result<(), String>, old: &Active, new: &Active) {
    let mut whole_run = start.clone();
    run(&mut whole_run).unwrap();
    let steps = whole_run.steps - start.steps;
    for cut in 0..steps {
        let mut d = start.clone();
        d.left = Some(cut);
        assert!(run(&mut d).is_err(), "cut at step {cut} of {steps}");
        d.left = None;
        // The next start, and the one after: always a whole set, the
        // old or the new, and settled by the second at the latest when it
        // came up, or rolled back to the old.
        for _ in 0..3 {
            let now = in_use(&mut d);
            assert!(now == *old || now == *new, "cut at {cut}: in use {now:?}");
            assert!(whole(&d, &now), "cut at {cut}: a package of the set in use is not whole");
            match at_boot(&mut d).unwrap() {
                Boot::RolledBack(back) => assert_eq!(back, *old, "cut at {cut}"),
                Boot::Trying(_) => {
                    came_up(&mut d).unwrap();
                }
                Boot::Settled => {}
                Boot::KeptUnreadable(why) => panic!("cut at {cut}: a cut made the kept list unreadable: {why}"),
            }
        }
        assert_eq!(at_boot(&mut d).unwrap(), Boot::Settled, "cut at {cut}: still not settled");
    }
}

#[test]
fn a_cut_anywhere_in_a_start_or_its_coming_up_leaves_a_whole_set() {
    let (d, old, new) = updated();
    // A trial start that comes up, cut at each step.
    boot_cut_everywhere(&d, &|d| at_boot(d).map(|_| ()).and_then(|()| came_up(d).map(|_| ())), &old, &new);
    // A start that rolls back, cut at each step.
    let mut tried = d.clone();
    at_boot(&mut tried).unwrap();
    boot_cut_everywhere(&tried, &|d| at_boot(d).map(|_| ()).and_then(|()| collect(d).map(|_| ())), &old, &new);
}

#[test]
fn the_same_update_again_is_tried_again() {
    let (mut d, old, new) = updated();
    assert_eq!(at_boot(&mut d).unwrap(), Boot::Trying(new.clone()));
    assert!(came_up(&mut d).unwrap());
    // Back by hand, then the same update: tried again at the next start,
    // and rolled back if that start does not come up.
    rollback(&mut d).unwrap();
    change(&mut d, &new, true).unwrap();
    assert_eq!(at_boot(&mut d).unwrap(), Boot::Trying(new.clone()));
    assert_eq!(at_boot(&mut d).unwrap(), Boot::RolledBack(old));
}

#[test]
fn a_came_up_cut_before_tried_is_removed_after_an_update_in_the_trial() {
    let (mut d, _old, _new) = updated();
    assert!(matches!(at_boot(&mut d).unwrap(), Boot::Trying(_)));
    // During the trial, another update (the set before stays kept).
    let newer = set(&[("base", "1.2.0"), ("hello", "3.0.0")]);
    change(&mut d, &newer, true).unwrap();
    // came_up cut after its RENAME, before TRIED is removed: 2 steps.
    d.left = Some(2);
    let _ = came_up(&mut d);
    d.left = None;
    assert!(d.files.contains_key(CAME_UP) && d.files.contains_key(TRIED));
    // The trial came up; the newer set was never tried. Expected: Trying.
    assert_eq!(at_boot(&mut d).unwrap(), Boot::Trying(newer.clone()));
}

/// TheJat-WSL's mail 189, note 2: a kept list that does not parse. At
/// every start: said, nothing tried, nothing rolled back, the markers
/// gone, the set in use left - and `pkg confirm` lets it go.
#[test]
fn a_kept_list_not_understood_is_settled_and_said() {
    for tried_first in [false, true] {
        let (mut d, _old, new) = updated();
        if tried_first {
            // The update was being tried when the kept list was damaged.
            assert_eq!(at_boot(&mut d).unwrap(), Boot::Trying(new.clone()));
        }
        d.files.insert(PREVIOUS.to_string(), b"base one-point-oh\n".to_vec());
        for _ in 0..3 {
            match at_boot(&mut d).unwrap() {
                Boot::KeptUnreadable(why) => assert!(why.contains("active.previous"), "{why}"),
                other => panic!("tried_first {tried_first}: {other:?}"),
            }
            assert!(!d.files.contains_key(TRIED) && !d.files.contains_key(CAME_UP), "markers let go");
            assert_eq!(in_use(&mut d), new, "the set in use stays");
            assert!(!came_up(&mut d).unwrap() || tried_first, "nothing tried");
        }
        assert!(confirm(&mut d).unwrap().is_some());
        assert_eq!(at_boot(&mut d).unwrap(), Boot::Settled);
    }
}
