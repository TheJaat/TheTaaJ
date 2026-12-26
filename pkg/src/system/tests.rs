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

/// The update's list of programs: each name, any size and hash (the
/// caller, pkg, checks those against the packages).
fn list(names: &[&str]) -> Programs {
    let programs = names.iter().map(|name| crate::programs::Program { name: name.to_string(), size: 1, sha256: [0; 32] }).collect();
    Programs::new(programs).unwrap()
}

/// The release's list: the disk's programs, and two it adds.
fn release_list() -> Programs {
    list(&["cat", "cat2", "ls", "mine", "sshd", "top"])
}

fn plan_for(disk: &Memory, installed: &[Record], offered: &[(Header, Vec<(Kind, String)>)]) -> Result<Plan, String> {
    plan_with(disk, installed, offered, &release_list())
}

fn plan_with(disk: &Memory, installed: &[Record], offered: &[(Header, Vec<(Kind, String)>)], programs: &Programs) -> Result<Plan, String> {
    let offered: Vec<Offered> = offered.iter().map(|(header, entries)| Offered { header, entries }).collect();
    let mut look = what_is(disk);
    plan(installed, &offered, programs, &mut look)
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
fn an_update_never_goes_back() {
    let (disk, installed) = disk();
    let mut older = offered();
    older[1].0.version = v("0.0.9");
    let why = plan_for(&disk, &installed, &older).unwrap_err();
    assert!(why.contains("ls 0.0.9 is not newer than 0.1.0 installed"), "{why}");
    let mut same = offered();
    same[0].0.version = v("0.1.0");
    assert!(plan_for(&disk, &installed, &same).unwrap_err().contains("cat 0.1.0 is not newer"));
    // A package new to the disk whose program the list does not name.
    let mut new = offered();
    new[1].0.name = String::from("httpd");
    new[1].1 = vec![(Kind::Directory, String::from("bin")), (Kind::File, String::from("bin/httpd"))];
    assert!(plan_for(&disk, &installed, &new).unwrap_err().contains("httpd is not installed, and the update's list does not name its bin/httpd"));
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

/// sshd 0.2.0, a program the release adds: new to the disk, named by
/// the update's list.
fn with_sshd() -> Vec<(Header, Vec<(Kind, String)>)> {
    let mut offered = offered();
    offered.insert(2, (header("sshd", "0.2.0"), vec![(Kind::Directory, String::from("bin")), (Kind::File, String::from("bin/sshd"))]));
    offered
}

#[test]
fn a_program_the_release_adds_is_one_more_step_of_the_plan() {
    let (disk, installed) = disk();
    let plan = plan_for(&disk, &installed, &with_sshd()).unwrap();
    assert_eq!(plan.packages[2], Change { name: String::from("sshd"), from: None, to: v("0.2.0") });
    assert_eq!(plan.shown(), "cat 0.1.0 -> 0.2.0, ls 0.1.0 -> 0.2.0, sshd 0.2.0, system-list 0.2.0");
    let steps: Vec<(Step, &str)> = plan.steps.iter().map(|(step, path)| (*step, path.as_str())).collect();
    assert_eq!(&steps[6..8], [(Step::Add, "bin/sshd"), (Step::Add, "var/packages/sshd")]);
    assert_eq!(Plan::parse(&plan.text()).unwrap(), plan);
}

#[test]
fn a_program_is_added_only_as_the_release_list_says() {
    let (disk, installed) = disk();
    let refused = |change: &dyn Fn(&mut Vec<(Header, Vec<(Kind, String)>)>), programs: &Programs, why: &str| {
        let mut offered = with_sshd();
        change(&mut offered);
        let said = plan_with(&disk, &installed, &offered, programs).unwrap_err();
        assert!(said.contains(why), "{said} (wanted {why})");
    };
    let release = release_list();
    // Not in the list.
    refused(&|_| {}, &list(&["cat", "cat2", "ls"]), "sshd is not installed, and the update's list does not name its bin/sshd");
    // A file outside /bin, or deeper in it, or a directory not there.
    refused(&|offered| offered[2].1.push((Kind::File, String::from("etc/sshd.conf"))), &release, "sshd is new to the disk and has etc/sshd.conf");
    refused(&|offered| offered[2].1.push((Kind::File, String::from("bin/x/sshd"))), &release, "sshd is new to the disk and has bin/x/sshd");
    refused(&|offered| offered[2].1.push((Kind::Directory, String::from("bin/sshd.d"))), &release, "sshd is new to the disk and makes a directory, bin/sshd.d");
    refused(&|offered| offered[2].1.push((Kind::Link, String::from("bin/ssh"))), &release, "sshd has a link, bin/ssh");
    // Nothing in it.
    refused(&|offered| offered[2].1.truncate(1), &release, "sshd is not installed and brings no program");
    // A program of another package's, or a file there already. (Two
    // programs the list names, both new: taken, one package.)
    let mut two = with_sshd();
    two[2].1.push((Kind::File, String::from("bin/top")));
    assert!(plan_with(&disk, &installed, &two, &release).is_ok());
    refused(&|offered| offered[2].1[1].1 = String::from("bin/ls"), &release, "bin/ls is in both ls and sshd");
    refused(&|offered| { offered.remove(1); offered[1].1[1].1 = String::from("bin/ls"); }, &release, "bin/ls is ls's, not sshd's");
    refused(&|offered| offered[2].1[1].1 = String::from("bin/mine"), &release, "bin/mine is there already, and is no package's");
}

#[test]
fn the_release_adds_what_its_list_names_and_nothing_there() {
    let (mut disk, installed) = disk();
    let release = release_list();
    let adds = |disk: &Memory, name: &str| {
        let mut look = what_is(disk);
        release_adds(name, &installed, &release, &mut look).unwrap()
    };
    assert!(adds(&disk, "sshd"));
    assert!(adds(&disk, "top"));
    // Installed, the list's package, not in the list, a file there.
    assert!(!adds(&disk, "cat") && !adds(&disk, LIST_PACKAGE) && !adds(&disk, "httpd") && !adds(&disk, "mine"));
    // Installed under that name, with no bin/NAME of its own: not new.
    let mut named = installed.clone();
    named.push(record("sshd", "0.1.0", &["bin/sshd-keygen"]));
    {
        let mut look = what_is(&disk);
        assert!(!release_adds("sshd", &named, &release, &mut look).unwrap());
    }
    // A package of another name has bin/sshd.
    let mut owned = installed.clone();
    owned[1].entries.push((Kind::File, String::from("bin/sshd")));
    {
        let mut look = what_is(&disk);
        assert!(!release_adds("sshd", &owned, &release, &mut look).unwrap());
    }
    disk.files.insert(String::from("bin/top"), b"a user's".to_vec());
    assert!(!adds(&disk, "top"));
}

#[test]
fn a_program_added_is_removed_by_a_rollback() {
    let (whole, installed) = disk();
    let plan = plan_for(&whole, &installed, &with_sshd()).unwrap();
    let mut disk = whole.clone();
    update(&mut disk, &plan).unwrap();
    assert_eq!(disk.get("bin/sshd"), Some("bin/sshd 0.2.0"));
    assert_eq!(disk.get("var/packages/sshd"), Some("var/packages/sshd 0.2.0"));
    let mut by_hand = disk.clone();
    rollback(&mut by_hand).unwrap();
    assert!(!by_hand.files.contains_key("bin/sshd") && !by_hand.files.contains_key("var/packages/sshd"));
    assert_eq!(seen(&by_hand), Seen::Old);
    // By pkgboot, after a start that never came up.
    let mut boot = disk.clone();
    assert!(matches!(at_boot(&mut boot).unwrap(), Boot::Trying { .. }));
    assert!(matches!(at_boot(&mut boot).unwrap(), Boot::RolledBack(_)));
    assert!(!boot.files.contains_key("bin/sshd") && !boot.files.contains_key("var/packages/sshd"));
    // Cut anywhere: sshd there exactly when the rest is new.
    let mut total = whole.clone();
    update(&mut total, &plan).unwrap();
    for left in 0..total.steps {
        let mut cut = whole.clone();
        cut.left = Some(left);
        assert!(update(&mut cut, &plan).is_err());
        let mut cut = cut.restarted();
        at_boot(&mut cut).unwrap();
        let added = cut.files.contains_key("bin/sshd") && cut.files.contains_key("var/packages/sshd");
        match seen(&cut) {
            Seen::New => assert!(added, "cut after {left}: new without sshd"),
            Seen::Old => assert!(!cut.files.contains_key("bin/sshd") && !cut.files.contains_key("var/packages/sshd"), "cut after {left}: sshd with the old"),
        }
    }
    // And confirmed, it stays.
    confirm(&mut disk).unwrap();
    assert_eq!(disk.get("bin/sshd"), Some("bin/sshd 0.2.0"));
}

#[test]
fn the_snapshot_taken_is_noted_strictly() {
    let (mut disk, _) = disk();
    assert_eq!(snapshot(&mut disk).unwrap(), None);
    let name = snapshot_name(7, 1_700_000_000);
    assert_eq!(name, "sysupdate-7-1700000000");
    snapshot_taken(&mut disk, &name).unwrap();
    assert_eq!(snapshot(&mut disk).unwrap(), Some(name));
    assert!(!disk.files.contains_key(SNAPSHOT_NEW));
    for bad in ["", "\n", "Up\n", "a/b\n", "../x\n", "x"] {
        disk.files.insert(SNAPSHOT.to_string(), bad.as_bytes().to_vec());
        assert!(snapshot(&mut disk).is_err(), "{bad:?}");
    }
    // Neither a clean, a rollback nor a start lets the note go: only
    // pkg, once the snapshot itself is deleted or said.
    snapshot_taken(&mut disk, "sysupdate-1-2").unwrap();
    clean(&mut disk).unwrap();
    at_boot(&mut disk).unwrap();
    assert_eq!(snapshot(&mut disk).unwrap().as_deref(), Some("sysupdate-1-2"));
    snapshot_forgotten(&mut disk).unwrap();
    assert_eq!(snapshot(&mut disk).unwrap(), None);
    snapshot_forgotten(&mut disk).unwrap();
}

/// A record's symbolic links are read and written back as `link`, and
/// owned like its files (a link a package put is its to replace).
#[test]
fn a_record_keeps_its_links() {
    let text = "package p\nversion 1.0.0\nsigner ab\ndir bin\nfile bin/p\nlink bin/q\nmanifest\n";
    let read = Record::parse(text).unwrap();
    assert_eq!(read.entries, [(Kind::Directory, "bin".to_string()), (Kind::File, "bin/p".to_string()), (Kind::Link, "bin/q".to_string())]);
    assert_eq!(read.text(), text);
    assert!(Record::parse("package p\nversion 1.0.0\nsigner ab\nlinks bin/q\nmanifest\n").unwrap_err().contains("\"links\" is no kind"));
    assert_eq!(Record::parse("package p\nversion 1.0.0\nsigner ab\nlink ../q\nmanifest\n").unwrap_err(), "not a record (../q is no path a package may have)");
}

/// A plan may change at most CHANGES_MAX files: one more is refused,
/// read from the disk or made.
#[test]
fn a_plan_changes_at_most_its_most_files() {
    let mut text = alloc::format!("{MAGIC}\npackage a - 1.0.0\n");
    for n in 0..CHANGES_MAX {
        text.push_str(&alloc::format!("add bin/f{n}\n"));
    }
    assert_eq!(Plan::parse(&text).unwrap().steps.len(), CHANGES_MAX);
    text.push_str("add bin/one-more\n");
    assert!(Plan::parse(&text).unwrap_err().contains("more files than an update may change"));

    // cat 0.2.0 with more files: each a step, with bin/cat's, the
    // dropped bin/cat.txt's and cat's record's.
    let (disk, installed) = disk();
    let offer = |extra: usize| {
        let mut entries = vec![(Kind::Directory, String::from("bin")), (Kind::File, String::from("bin/cat"))];
        entries.extend((0..extra).map(|n| (Kind::File, alloc::format!("bin/f{n}"))));
        vec![(header("cat", "0.2.0"), entries)]
    };
    let plan = plan_for(&disk, &installed, &offer(CHANGES_MAX - 3)).unwrap();
    assert_eq!(plan.steps.len(), CHANGES_MAX);
    assert!(plan_for(&disk, &installed, &offer(CHANGES_MAX - 2)).unwrap_err().contains("more files than one update may change"));
}

/// While an update is being put in place (a committed plan), nothing
/// else touches var/sysupdate: clean, rollback and confirm each refuse
/// and leave the disk as it was; while a rollback is, clean and confirm
/// refuse.
#[test]
fn an_update_being_put_in_place_is_finished_first() {
    let (mut disk, installed) = disk();
    let plan = plan_for(&disk, &installed, &offered()).unwrap();
    clean(&mut disk).unwrap();
    stage(&mut disk, &plan).unwrap();
    commit(&mut disk, &plan).unwrap();
    let before = disk.files.clone();
    assert!(clean(&mut disk).unwrap_err().contains("plan is there: nothing is cleaned"));
    assert!(rollback(&mut disk).unwrap_err().contains("is finished first"));
    assert!(confirm(&mut disk).unwrap_err().contains("is finished first"));
    assert_eq!(disk.files, before);
    apply(&mut disk).unwrap();
    assert_eq!(seen(&disk), Seen::New);

    // A rollback committed and cut off before its first step.
    disk.rename(KEPT, BACK).unwrap();
    let before = disk.files.clone();
    assert!(clean(&mut disk).unwrap_err().contains("back is there"));
    assert!(confirm(&mut disk).unwrap_err().contains("is finished first"));
    assert_eq!(disk.files, before);
    assert_eq!(at_boot(&mut disk).unwrap(), Boot::RolledBack(plan));
    assert_eq!(seen(&disk), Seen::Old);
}

/// A plan or a rollback on the disk that cannot be read: said at boot,
/// and nothing in /bin touched.
#[test]
fn a_plan_or_rollback_not_understood_at_boot_touches_nothing() {
    for path in [PLAN, BACK] {
        let (mut disk, installed) = disk();
        let plan = plan_for(&disk, &installed, &offered()).unwrap();
        update(&mut disk, &plan).unwrap();
        disk.files.insert(path.to_string(), b"TheTaaJ system update 1\nadd ../etc/passwd\n".to_vec());
        let before = disk.files.clone();
        assert!(matches!(at_boot(&mut disk).unwrap(), Boot::Unreadable(_)), "{path}");
        assert!(matches!(at_boot(&mut disk).unwrap(), Boot::Unreadable(_)), "{path}: said at every start");
        assert_eq!(disk.files, before, "{path}");
    }
}

/// What a copy into previous/ cut off left (previous/N.part) goes with
/// the rollback.
#[test]
fn a_rollback_removes_a_cut_off_copy() {
    let (mut disk, installed) = disk();
    let plan = plan_for(&disk, &installed, &offered()).unwrap();
    update(&mut disk, &plan).unwrap();
    let part = alloc::format!("{}.part", previous(9));
    disk.files.insert(part.clone(), b"half".to_vec());
    assert_eq!(rollback(&mut disk).unwrap(), plan);
    assert_eq!(seen(&disk), Seen::Old);
    assert!(!disk.files.contains_key(&part));
    assert!(disk.files(PREVIOUS).unwrap().is_empty());
}
