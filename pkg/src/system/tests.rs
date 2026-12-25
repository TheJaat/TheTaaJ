use super::*;
use alloc::collections::BTreeMap;
use alloc::vec;

/// A disk in memory that can be cut off, as pkg::switch's tests have
/// it: after `left` more steps the next one stops half done (a write
/// leaves half its bytes; a rename or a remove does not happen) and
/// every one after it fails. A RENAME is one step, as TaajFS makes it.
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
    fn get(&self, path: &str) -> Option<&str> {
        self.files.get(path).map(|bytes| core::str::from_utf8(bytes).unwrap())
    }
    /// The machine started again: what the disk holds, nothing cut.
    fn restarted(&self) -> Memory {
        Memory { files: self.files.clone(), left: None, steps: 0 }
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

fn header(name: &str, version: &str) -> Header {
    Header { name: name.to_string(), version: v(version), summary: String::new(), needs: Vec::new() }
}

fn record(name: &str, version: &str, files: &[&str]) -> Record {
    let mut entries = vec![(Kind::Directory, String::from("bin"))];
    entries.extend(files.iter().map(|path| (Kind::File, path.to_string())));
    Record { header: header(name, version), signer: String::from("ab"), entries, manifest: String::from("uses files\n") }
}

/// A disk as J100's run disk leaves it: cat 0.1.0 (bin/cat, bin/cat.txt),
/// ls 0.1.0, each recorded; bin/signed put by the build, no package's;
/// bin/mine the user's.
fn disk() -> (Memory, Vec<Record>) {
    let mut disk = Memory::default();
    let installed = vec![record("cat", "0.1.0", &["bin/cat", "bin/cat.txt"]), record("ls", "0.1.0", &["bin/ls"])];
    for record in &installed {
        disk.files.insert(record_path(&record.header.name), record.text().into_bytes());
        for path in record.owned() {
            disk.files.insert(path.to_string(), alloc::format!("{path} {}", record.header.version).into_bytes());
        }
    }
    disk.files.insert("bin/signed".to_string(), b"list 0.1.0".to_vec());
    disk.files.insert("bin/mine".to_string(), b"mine".to_vec());
    (disk, installed)
}

fn what_is(disk: &Memory) -> impl FnMut(&str) -> Result<Option<bool>, String> + '_ {
    move |path: &str| {
        if disk.files.contains_key(path) {
            return Ok(Some(false));
        }
        let prefix = alloc::format!("{path}/");
        Ok(disk.files.keys().any(|there| there.starts_with(&prefix)).then_some(true))
    }
}

/// cat 0.2.0 (bin/cat only: bin/cat.txt dropped, bin/cat2 added), ls
/// 0.2.0, and the list's package taking over bin/signed.
fn offered() -> Vec<(Header, Vec<(Kind, String)>)> {
    let entries = |paths: &[&str]| {
        let mut entries = vec![(Kind::Directory, String::from("bin"))];
        entries.extend(paths.iter().map(|path| (Kind::File, path.to_string())));
        entries
    };
    vec![
        (header("cat", "0.2.0"), entries(&["bin/cat", "bin/cat2"])),
        (header("ls", "0.2.0"), entries(&["bin/ls"])),
        (header(LIST_PACKAGE, "0.2.0"), entries(&["bin/signed"])),
    ]
}

fn plan_for(disk: &Memory, installed: &[Record], offered: &[(Header, Vec<(Kind, String)>)]) -> Result<Plan, String> {
    let offered: Vec<Offered> = offered.iter().map(|(header, entries)| Offered { header, entries }).collect();
    let mut look = what_is(disk);
    plan(installed, &offered, &mut look)
}

/// What the new version of each file holds.
fn new_bytes(path: &str) -> Vec<u8> {
    alloc::format!("{path} 0.2.0").into_bytes()
}

/// The update's files written in new/, as `pkg system update` writes them.
fn stage(disk: &mut Memory, plan: &Plan) -> Result<(), String> {
    for (n, (step, path)) in plan.steps.iter().enumerate() {
        if *step != Step::Drop {
            let part = alloc::format!("{}.part", staged(n));
            disk.write(&part, &new_bytes(path))?;
            disk.rename(&part, &staged(n))?;
        }
    }
    Ok(())
}

/// The programs and records: all of the old versions, or all of the new.
#[derive(Debug, PartialEq, Eq)]
enum Seen {
    Old,
    New,
}

fn seen(disk: &Memory) -> Seen {
    let old = disk.get("bin/cat") == Some("bin/cat 0.1.0")
        && disk.get("bin/cat.txt") == Some("bin/cat.txt 0.1.0")
        && disk.get("bin/ls") == Some("bin/ls 0.1.0")
        && disk.get("bin/signed") == Some("list 0.1.0")
        && !disk.files.contains_key("bin/cat2")
        && disk.get("var/packages/cat").is_some_and(|text| text.contains("version 0.1.0"))
        && !disk.files.contains_key("var/packages/system-list");
    let new = disk.get("bin/cat") == Some("bin/cat 0.2.0")
        && !disk.files.contains_key("bin/cat.txt")
        && disk.get("bin/cat2") == Some("bin/cat2 0.2.0")
        && disk.get("bin/ls") == Some("bin/ls 0.2.0")
        && disk.get("bin/signed") == Some("bin/signed 0.2.0")
        && disk.get("var/packages/cat") == Some("var/packages/cat 0.2.0")
        && disk.get("var/packages/system-list") == Some("var/packages/system-list 0.2.0");
    assert_eq!(disk.get("bin/mine"), Some("mine"), "the user's own file is never touched");
    match (old, new) {
        (true, false) => Seen::Old,
        (false, true) => Seen::New,
        _ => panic!("a mix of old and new: {:?}", disk.files.keys().collect::<Vec<_>>()),
    }
}

/// The whole update, as pkg does it: clean, stage, commit, apply.
fn update(disk: &mut Memory, plan: &Plan) -> Result<(), String> {
    clean(disk)?;
    stage(disk, plan)?;
    commit(disk, plan)?;
    apply(disk).map(|_| ())
}

#[test]
fn a_record_reads_as_pkgtool_writes_it() {
    let text = "package p\nversion 2.0.0\nsigner 00\nfile new\nfile both\nfile old\nmanifest\n";
    let read = Record::parse(text).unwrap();
    assert_eq!(read.header.name, "p");
    assert_eq!(read.owned().collect::<Vec<_>>(), ["new", "both", "old"]);
    assert_eq!(read.text(), text);
    let with = record("cat", "0.1.0", &["bin/cat"]);
    assert_eq!(Record::parse(&with.text()).unwrap(), with);
    // The manifest's lines are not read as entries.
    let record = Record::parse("package p\nversion 1.0.0\nsigner ab\ndir bin\nfile bin/p\nmanifest\nfile x\n").unwrap();
    assert_eq!(record.owned().collect::<Vec<_>>(), ["bin/p"]);
    assert_eq!(record.manifest, "file x\n");
    for bad in [
        "package p\nversion 1.0.0\nfile x\nmanifest\n",
        "package p\nversion 1.0.0\nsigner zz\nmanifest\n",
        "package p\nversion 1.0.0\nsigner ab\nfile x\n",
        "package p\nversion 1.0.0\nsigner ab\nfiles x\nmanifest\n",
        "package p\nversion 1.0.0\nsigner ab\nfile ../x\nmanifest\n",
        "package p\nversion 1.0.0\nsigner ab\nfile var/packages/q\nmanifest\n",
        "package p\nversion one\nsigner ab\nmanifest\n",
    ] {
        assert!(Record::parse(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn a_plan_reads_back_and_strictly() {
    let (disk, installed) = disk();
    let plan = plan_for(&disk, &installed, &offered()).unwrap();
    assert_eq!(Plan::parse(&plan.text()).unwrap(), plan);
    assert_eq!(plan.shown(), "cat 0.1.0 -> 0.2.0, ls 0.1.0 -> 0.2.0, system-list 0.2.0");
    for bad in [
        "",
        "TheTaaJ system update 1",
        "TheTaaJ system update 1\n",
        "TheTaaJ system update 2\npackage a - 1.0.0\n",
        "TheTaaJ system update 1\npackage a 1.0.0\n",
        "TheTaaJ system update 1\npackage a - 1.0.0\npackage a - 1.0.1\n",
        "TheTaaJ system update 1\npackage a - 1.0.0\nadd x\nadd x\n",
        "TheTaaJ system update 1\npackage a - 1.0.0\nadd ../x\n",
        "TheTaaJ system update 1\npackage a - 1.0.0\nadd x\npackage b - 1.0.0\n",
        "TheTaaJ system update 1\npackage a - 1.0.0\nmove x\n",
        "TheTaaJ system update 1\npackage a - 1.0.0\nadd var/packages/a/b\n",
        "TheTaaJ system update 1\npackage a - 1.0.0\nadd packages/active\n",
    ] {
        assert!(Plan::parse(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn the_plan_replaces_adds_and_drops() {
    let (disk, installed) = disk();
    let plan = plan_for(&disk, &installed, &offered()).unwrap();
    let steps: Vec<(Step, &str)> = plan.steps.iter().map(|(step, path)| (*step, path.as_str())).collect();
    assert_eq!(
        steps,
        [
            (Step::Replace, "bin/cat"),
            (Step::Add, "bin/cat2"),
            (Step::Drop, "bin/cat.txt"),
            (Step::Replace, "var/packages/cat"),
            (Step::Replace, "bin/ls"),
            (Step::Replace, "var/packages/ls"),
            (Step::Replace, "bin/signed"),
            (Step::Add, "var/packages/system-list"),
        ]
    );
    assert_eq!(plan.packages[2], Change { name: String::from(LIST_PACKAGE), from: None, to: v("0.2.0") });
}

#[test]
fn an_update_never_goes_back_nor_adds() {
    let (disk, installed) = disk();
    let mut older = offered();
    older[1].0.version = v("0.0.9");
    let why = plan_for(&disk, &installed, &older).unwrap_err();
    assert!(why.contains("ls 0.0.9 is not newer than 0.1.0 installed"), "{why}");
    let mut same = offered();
    same[0].0.version = v("0.1.0");
    assert!(plan_for(&disk, &installed, &same).unwrap_err().contains("cat 0.1.0 is not newer"));
    let mut new = offered();
    new[1].0.name = String::from("sshd");
    assert!(plan_for(&disk, &installed, &new).unwrap_err().contains("sshd is not installed"));
    let mut twice = offered();
    twice[1] = twice[0].clone();
    assert!(plan_for(&disk, &installed, &twice).unwrap_err().contains("offered twice"));
    assert!(plan_for(&disk, &installed, &[]).unwrap_err().contains("nothing to update"));
}

#[test]
fn an_update_writes_over_nothing_not_its_own() {
    let (disk, installed) = disk();
    let refused = |change: &dyn Fn(&mut Vec<(Header, Vec<(Kind, String)>)>), why: &str| {
        let mut offered = offered();
        change(&mut offered);
        let said = plan_for(&disk, &installed, &offered).unwrap_err();
        assert!(said.contains(why), "{said} (wanted {why})");
    };
    refused(&|offered| offered[0].1.push((Kind::File, String::from("bin/ls"))), "bin/ls is ls's, not cat's");
    refused(&|offered| offered[0].1.push((Kind::File, String::from("bin/mine"))), "bin/mine is there already, and is no package's");
    // Only the list's package takes bin/signed over.
    refused(&|offered| offered[0].1.push((Kind::File, String::from("bin/signed"))), "bin/signed is there already, and is no package's");
    refused(&|offered| offered[0].1.push((Kind::Link, String::from("bin/cat3"))), "has a link");
    refused(&|offered| offered[0].1.push((Kind::File, String::from("bin"))), "bin is a directory there");
    refused(&|offered| offered[0].1.push((Kind::Directory, String::from("bin/ls"))), "bin/ls is a file there");
    refused(&|offered| offered[0].1.push((Kind::File, String::from("bin/ls/x"))), "inside bin/ls");
    refused(&|offered| offered[1].1.push((Kind::File, String::from("bin/cat2"))), "bin/cat2 is in both cat and ls");
}

#[test]
fn an_update_put_in_place_then_rolled_back() {
    let (mut disk, installed) = disk();
    let plan = plan_for(&disk, &installed, &offered()).unwrap();
    update(&mut disk, &plan).unwrap();
    assert_eq!(seen(&disk), Seen::New);
    assert_eq!(kept(&mut disk).unwrap(), Some(plan.clone()));
    assert!(disk.files(NEW).unwrap().is_empty());
    // Another update waits for this one to be confirmed or undone.
    assert!(commit(&mut disk, &plan).unwrap_err().contains("one update at a time"));
    let back = rollback(&mut disk).unwrap();
    assert_eq!(back, plan);
    assert_eq!(seen(&disk), Seen::Old);
    assert!(disk.files(PREVIOUS).unwrap().is_empty());
    assert!(!disk.files.contains_key(KEPT) && !disk.files.contains_key(BACK));
    assert!(rollback(&mut disk).unwrap_err().contains("no system update is kept"));
}

#[test]
fn an_update_confirmed_lets_the_old_versions_go() {
    let (mut disk, installed) = disk();
    let plan = plan_for(&disk, &installed, &offered()).unwrap();
    update(&mut disk, &plan).unwrap();
    assert_eq!(confirm(&mut disk).unwrap(), Some(plan));
    assert_eq!(seen(&disk), Seen::New);
    assert!(disk.files(PREVIOUS).unwrap().is_empty() && !disk.files.contains_key(KEPT));
    assert_eq!(confirm(&mut disk).unwrap(), None);
    assert!(rollback(&mut disk).is_err());
}

/// Cut off at every step of an update: after the next start's at_boot,
/// all of the old versions or all of the new - the new once the plan was
/// committed - never a mix.
#[test]
fn an_update_cut_off_anywhere_is_all_or_nothing() {
    let (whole, installed) = disk();
    let plan = plan_for(&whole, &installed, &offered()).unwrap();
    let mut total = whole.clone();
    update(&mut total, &plan).unwrap();
    let steps = total.steps;
    let (mut olds, mut news) = (0, 0);
    for left in 0..steps {
        let mut disk = whole.clone();
        disk.left = Some(left);
        assert!(update(&mut disk, &plan).is_err(), "cut after {left} steps");
        let committed = disk.files.contains_key(PLAN);
        let mut disk = disk.restarted();
        let boot = at_boot(&mut disk).unwrap();
        match seen(&disk) {
            Seen::New => {
                news += 1;
                assert!(committed, "cut after {left}: new without a plan");
                assert_eq!(boot, Boot::Trying { plan: plan.clone(), finished: true });
                // And it can still be undone.
                rollback(&mut disk).unwrap();
                assert_eq!(seen(&disk), Seen::Old);
            }
            Seen::Old => {
                olds += 1;
                assert!(!committed, "cut after {left}: a committed plan not finished");
                assert_eq!(boot, Boot::Settled);
                assert!(disk.files(NEW).unwrap().is_empty(), "cut after {left}: new/ left");
                // The update made again, whole.
                update(&mut disk, &plan).unwrap();
                assert_eq!(seen(&disk), Seen::New);
            }
        }
    }
    assert!(olds > 0 && news > 0, "{olds} {news}");
}

/// Cut off at every step of a rollback: the next start finishes it.
#[test]
fn a_rollback_cut_off_anywhere_is_finished() {
    let (whole, installed) = disk();
    let plan = plan_for(&whole, &installed, &offered()).unwrap();
    let mut updated = whole.clone();
    update(&mut updated, &plan).unwrap();
    let updated = updated.restarted();
    let mut total = updated.clone();
    rollback(&mut total).unwrap();
    for left in 0..total.steps {
        let mut disk = updated.clone();
        disk.left = Some(left);
        assert!(rollback(&mut disk).is_err(), "cut after {left} steps");
        let committed = disk.files.contains_key(BACK);
        let mut disk = disk.restarted();
        let boot = at_boot(&mut disk).unwrap();
        if committed {
            assert_eq!(boot, Boot::RolledBack(plan.clone()));
            assert_eq!(seen(&disk), Seen::Old, "cut after {left}");
        } else {
            assert_eq!(seen(&disk), Seen::New, "cut after {left}");
        }
    }
}

/// A confirm cut off: the update stays in place, kept or let go.
#[test]
fn a_confirm_cut_off_anywhere_leaves_the_update() {
    let (whole, installed) = disk();
    let plan = plan_for(&whole, &installed, &offered()).unwrap();
    let mut updated = whole.clone();
    update(&mut updated, &plan).unwrap();
    let updated = updated.restarted();
    let mut total = updated.clone();
    confirm(&mut total).unwrap();
    for left in 0..total.steps {
        let mut disk = updated.clone();
        disk.left = Some(left);
        assert!(confirm(&mut disk).is_err());
        let mut disk = disk.restarted();
        at_boot(&mut disk).unwrap();
        assert_eq!(seen(&disk), Seen::New, "cut after {left}");
        if !disk.files.contains_key(KEPT) {
            assert!(disk.files(PREVIOUS).unwrap().is_empty(), "cut after {left}: previous/ left with nothing kept");
        }
    }
}

/// J102: the start after an update tries it; if that start never comes
/// up, the next undoes it; once one came up, it stays.
#[test]
fn a_start_that_never_came_up_undoes_the_update() {
    let (mut disk, installed) = disk();
    let plan = plan_for(&disk, &installed, &offered()).unwrap();
    update(&mut disk, &plan).unwrap();
    assert_eq!(at_boot(&mut disk).unwrap(), Boot::Trying { plan: plan.clone(), finished: false });
    // Cut off before init said "up": the next start goes back.
    assert_eq!(at_boot(&mut disk).unwrap(), Boot::RolledBack(plan.clone()));
    assert_eq!(seen(&disk), Seen::Old);
    assert_eq!(at_boot(&mut disk).unwrap(), Boot::Settled);
    assert!(!came_up(&mut disk).unwrap());

    update(&mut disk, &plan).unwrap();
    assert!(matches!(at_boot(&mut disk).unwrap(), Boot::Trying { .. }));
    assert!(came_up(&mut disk).unwrap());
    assert_eq!(at_boot(&mut disk).unwrap(), Boot::Settled);
    assert_eq!(at_boot(&mut disk).unwrap(), Boot::Settled);
    assert_eq!(seen(&disk), Seen::New);
    // Came up, still kept: back by hand.
    rollback(&mut disk).unwrap();
    assert_eq!(seen(&disk), Seen::Old);
    assert!(!disk.files.contains_key(CAME_UP) && !disk.files.contains_key(TRIED));
}

#[test]
fn a_plan_not_understood_touches_nothing() {
    let (mut disk, installed) = disk();
    let plan = plan_for(&disk, &installed, &offered()).unwrap();
    update(&mut disk, &plan).unwrap();
    disk.files.insert(KEPT.to_string(), b"garbage".to_vec());
    let before = disk.files.clone();
    assert!(matches!(at_boot(&mut disk).unwrap(), Boot::Unreadable(_)));
    assert_eq!(disk.files, before);
    assert!(rollback(&mut disk).is_err());
    assert_eq!(disk.files, before);
    // Let go by a confirm.
    assert_eq!(confirm(&mut disk).unwrap(), Some(Plan::default()));
    assert!(disk.files(PREVIOUS).unwrap().is_empty());
}

#[test]
fn a_commit_needs_every_new_file_written() {
    let (mut disk, installed) = disk();
    let plan = plan_for(&disk, &installed, &offered()).unwrap();
    stage(&mut disk, &plan).unwrap();
    disk.files.remove(&staged(4));
    assert!(commit(&mut disk, &plan).unwrap_err().contains("bin/ls's new version is not written"));
    assert!(!disk.files.contains_key(PLAN) && !disk.files.contains_key(PLAN_NEW));
    assert_eq!(seen(&disk), Seen::Old);
    // What it left is cleaned before the next.
    assert_eq!(clean(&mut disk).unwrap(), 6);
}
