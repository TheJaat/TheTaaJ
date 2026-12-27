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
        let boot = at_boot(&mut disk, None).unwrap();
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
        let boot = at_boot(&mut disk, None).unwrap();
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
        at_boot(&mut disk, None).unwrap();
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
    assert_eq!(at_boot(&mut disk, None).unwrap(), Boot::Trying { plan: plan.clone(), finished: false });
    // Cut off before init said "up": the next start goes back.
    assert_eq!(at_boot(&mut disk, None).unwrap(), Boot::RolledBack(plan.clone()));
    assert_eq!(seen(&disk), Seen::Old);
    assert_eq!(at_boot(&mut disk, None).unwrap(), Boot::Settled);
    assert!(!came_up(&mut disk).unwrap());

    update(&mut disk, &plan).unwrap();
    assert!(matches!(at_boot(&mut disk, None).unwrap(), Boot::Trying { .. }));
    assert!(came_up(&mut disk).unwrap());
    assert_eq!(at_boot(&mut disk, None).unwrap(), Boot::Settled);
    assert_eq!(at_boot(&mut disk, None).unwrap(), Boot::Settled);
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
    assert!(matches!(at_boot(&mut disk, None).unwrap(), Boot::Unreadable(_)));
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
    assert!(matches!(at_boot(&mut boot, None).unwrap(), Boot::Trying { .. }));
    assert!(matches!(at_boot(&mut boot, None).unwrap(), Boot::RolledBack(_)));
    assert!(!boot.files.contains_key("bin/sshd") && !boot.files.contains_key("var/packages/sshd"));
    // Cut anywhere: sshd there exactly when the rest is new.
    let mut total = whole.clone();
    update(&mut total, &plan).unwrap();
    for left in 0..total.steps {
        let mut cut = whole.clone();
        cut.left = Some(left);
        assert!(update(&mut cut, &plan).is_err());
        let mut cut = cut.restarted();
        at_boot(&mut cut, None).unwrap();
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
    at_boot(&mut disk, None).unwrap();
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
    assert_eq!(at_boot(&mut disk, None).unwrap(), Boot::RolledBack(plan));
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
        assert!(matches!(at_boot(&mut disk, None).unwrap(), Boot::Unreadable(_)), "{path}");
        assert!(matches!(at_boot(&mut disk, None).unwrap(), Boot::Unreadable(_)), "{path}: said at every start");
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

// ---- the kernel an update carries (J102, j102-pkg-1)

/// The disk, with the kernel installed as a package: kernel 0.1.0,
/// boot/kernel.elf.
fn disk_with_kernel() -> (Memory, Vec<Record>) {
    let (mut disk, mut installed) = disk();
    let kernel = Record {
        header: header(KERNEL_PACKAGE, "0.1.0"),
        signer: String::from("ab"),
        entries: vec![(Kind::Directory, String::from(KERNEL_DIRECTORY)), (Kind::File, String::from(KERNEL_PATH))],
        manifest: String::new(),
    };
    disk.files.insert(record_path(KERNEL_PACKAGE), kernel.text().into_bytes());
    disk.files.insert(KERNEL_PATH.to_string(), b"boot/kernel.elf 0.1.0".to_vec());
    installed.push(kernel);
    (disk, installed)
}

fn kernel_entries() -> Vec<(Kind, String)> {
    vec![(Kind::Directory, String::from(KERNEL_DIRECTORY)), (Kind::File, String::from(KERNEL_PATH))]
}

/// The update of `offered()` with kernel 0.2.0, its plan carrying the
/// kernel tried in slot b, slot a good before.
fn kernel_plan(disk: &Memory, installed: &[Record], with_packages: bool) -> Plan {
    let mut offered = if with_packages { offered() } else { Vec::new() };
    offered.insert(0, (header(KERNEL_PACKAGE, "0.2.0"), kernel_entries()));
    let mut plan = plan_for(disk, installed, &offered).unwrap();
    plan.kernel = kernel_change(&plan, (b'a', b'b'), [7; 32]);
    assert!(plan.kernel.is_some());
    plan
}

#[test]
fn a_kernel_line_is_written_and_read_strictly() {
    let (disk, installed) = disk_with_kernel();
    let plan = kernel_plan(&disk, &installed, true);
    let text = plan.text();
    assert!(text.contains(&alloc::format!("kernel b a 0.2.0 {}\n", "07".repeat(32))), "{text}");
    assert_eq!(Plan::parse(&text).unwrap(), plan);
    let line = alloc::format!("kernel b a 0.2.0 {}\n", "07".repeat(32));
    for bad in [
        "kernel b b 0.2.0 ".to_string() + &"07".repeat(32) + "\n",
        "kernel c a 0.2.0 ".to_string() + &"07".repeat(32) + "\n",
        "kernel b a 0.3.0 ".to_string() + &"07".repeat(32) + "\n",
        "kernel b a 0.2.0 ".to_string() + &"07".repeat(31) + "\n",
        "kernel b a 0.2.0 ".to_string() + &"0G".repeat(32) + "\n",
        "kernel b a 0.2.0 ".to_string() + &"07".repeat(32) + " x\n",
        String::new(),
    ] {
        assert!(Plan::parse(&text.replace(&line, &bad)).is_err(), "{bad:?}");
    }
    // Twice, or after a step.
    assert!(Plan::parse(&text.replace(&line, &(line.clone() + &line))).is_err());
    let moved = text.replace(&line, "") + &line;
    assert!(Plan::parse(&moved).is_err());
    // A kernel line with no kernel package.
    let mut lone = plan_for(&disk, &installed, &offered()).unwrap();
    assert_eq!(kernel_change(&lone, (b'a', b'b'), [0; 32]), None);
    lone.kernel = plan.kernel;
    assert!(Plan::parse(&lone.text()).is_err());
}

#[test]
fn the_kernel_package_holds_the_kernel_alone() {
    let (disk, installed) = disk_with_kernel();
    let try_entries = |entries: Vec<(Kind, String)>| plan_for(&disk, &installed, &[(header(KERNEL_PACKAGE, "0.2.0"), entries)]);
    assert!(try_entries(kernel_entries()).is_ok());
    let mut signed = kernel_entries();
    signed.push((Kind::File, String::from(KERNEL_SIGNATURE)));
    let plan = try_entries(signed).unwrap();
    assert!(plan.steps.contains(&(Step::Add, String::from(KERNEL_SIGNATURE))));
    assert!(plan.steps.contains(&(Step::Replace, String::from(KERNEL_PATH))));
    let mut more = kernel_entries();
    more.push((Kind::File, String::from("bin/cat3")));
    assert!(try_entries(more).unwrap_err().contains("alone"));
    assert!(try_entries(vec![(Kind::Directory, String::from(KERNEL_DIRECTORY))]).unwrap_err().contains("has no"));
    assert!(try_entries(vec![(Kind::File, String::from("boot/other.elf"))]).is_err());
    // Never older, nor the same.
    assert!(plan_for(&disk, &installed, &[(header(KERNEL_PACKAGE, "0.1.0"), kernel_entries())]).unwrap_err().contains("not newer"));
    // New to the disk: taken (a directory made), not as a program.
    let (bare, bare_installed) = self::disk();
    let plan = plan_for(&bare, &bare_installed, &[(header(KERNEL_PACKAGE, "0.2.0"), kernel_entries())]).unwrap();
    assert!(plan.steps.contains(&(Step::Add, String::from(KERNEL_PATH))));
    // A file there that is no package's is not written over.
    let mut squatted = bare.clone();
    squatted.files.insert(KERNEL_PATH.to_string(), b"mine".to_vec());
    assert!(plan_for(&squatted, &bare_installed, &[(header(KERNEL_PACKAGE, "0.2.0"), kernel_entries())]).unwrap_err().contains("no package's"));
}

/// A stager for the tests: boot.state's slots as `kernels try` would
/// find them, and whether it puts the kernel up.
struct Stager {
    slots: Result<(u8, u8), String>,
    works: bool,
    staged: Vec<String>,
}

impl KernelStage for Stager {
    fn slots(&mut self) -> Result<(u8, u8), String> {
        self.slots.clone()
    }
    fn stage(&mut self, path: &str) -> Result<(), String> {
        self.staged.push(path.to_string());
        if self.works { Ok(()) } else { Err(String::from("keyd sealed nothing")) }
    }
}

#[test]
fn a_kernel_not_put_up_leaves_the_update_to_the_next_start() {
    let (mut disk, installed) = disk_with_kernel();
    let plan = kernel_plan(&disk, &installed, true);
    update(&mut disk, &plan).unwrap();
    let mut stager = Stager { slots: Ok((b'a', b'b')), works: false, staged: Vec::new() };
    // An Err may come after boot.state tries the kernel: nothing undone
    // here (the review's finding), the next start decides by its slot.
    assert!(put_up_kernel(&mut disk, &mut stager).unwrap_err().contains("the next start"));
    assert_eq!(stager.staged, [KERNEL_PATH]);
    assert_eq!(seen(&disk), Seen::New);
    assert!(disk.files.contains_key(KEPT));
    let mut fell_back = disk.clone();
    assert!(matches!(at_boot(&mut fell_back, Some(b'a')).unwrap(), Boot::KernelNotBooted { .. }));
    assert_eq!(seen(&fell_back), Seen::Old);
    assert_eq!(fell_back.get(KERNEL_PATH), Some("boot/kernel.elf 0.1.0"));
    let mut tried = disk.clone();
    assert!(matches!(at_boot(&mut tried, Some(b'b')).unwrap(), Boot::Trying { .. }));
    assert_eq!(seen(&tried), Seen::New);
    let (mut disk, _) = disk_with_kernel();
    // Put up: kept, said.
    update(&mut disk, &plan).unwrap();
    stager.works = true;
    assert_eq!(put_up_kernel(&mut disk, &mut stager).unwrap(), plan.kernel);
    assert_eq!(seen(&disk), Seen::New);
    // An update with no kernel puts nothing up.
    let (mut plain, installed) = disk_with_kernel();
    let plan = plan_for(&plain, &installed, &offered()).unwrap();
    update(&mut plain, &plan).unwrap();
    let mut stager = Stager { slots: Ok((b'a', b'b')), works: true, staged: Vec::new() };
    assert_eq!(put_up_kernel(&mut plain, &mut stager).unwrap(), None);
    assert!(stager.staged.is_empty());
}

#[test]
fn a_start_not_of_the_kernel_tried_undoes_the_update() {
    let (whole, installed) = disk_with_kernel();
    let plan = kernel_plan(&whole, &installed, true);
    let mut updated = whole.clone();
    update(&mut updated, &plan).unwrap();
    // The kernel's slot: tried.
    let mut disk = updated.clone();
    assert_eq!(at_boot(&mut disk, Some(b'b')).unwrap(), Boot::Trying { plan: plan.clone(), finished: false });
    assert!(came_up(&mut disk).unwrap());
    assert_eq!(at_boot(&mut disk, Some(b'b')).unwrap(), Boot::Settled);
    // Came up, then a start of the kernel before (the kernel's mark cut
    // off, the loader fell back; or `kernels back`): undone all the same.
    assert_eq!(at_boot(&mut disk, Some(b'a')).unwrap(), Boot::KernelNotBooted { plan: plan.clone(), booted: Some(b'a') });
    assert_eq!(seen(&disk), Seen::Old);
    assert_eq!(disk.get(KERNEL_PATH), Some("boot/kernel.elf 0.1.0"));
    assert_eq!(at_boot(&mut disk, Some(b'a')).unwrap(), Boot::Settled);
    // No slot said: not known to be the kernel tried.
    let mut disk = updated.clone();
    assert_eq!(at_boot(&mut disk, None).unwrap(), Boot::KernelNotBooted { plan: plan.clone(), booted: None });
    // The plan finished at this start (cut before its kernel was put
    // up): undone even if the slot is the one it names.
    let mut cut = whole.clone();
    clean(&mut cut).unwrap();
    stage(&mut cut, &plan).unwrap();
    commit(&mut cut, &plan).unwrap();
    assert!(matches!(at_boot(&mut cut, Some(b'b')).unwrap(), Boot::KernelNotBooted { .. }));
    assert_eq!(seen(&cut), Seen::Old);
    // An update with no kernel minds no slot.
    let (mut plain, installed) = disk_with_kernel();
    let plain_plan = plan_for(&plain, &installed, &offered()).unwrap();
    update(&mut plain, &plain_plan).unwrap();
    assert!(matches!(at_boot(&mut plain, None).unwrap(), Boot::Trying { .. }));
}

#[test]
fn an_update_with_a_kernel_goes_back_only_through_its_kernel() {
    let (mut disk, installed) = disk_with_kernel();
    let plan = kernel_plan(&disk, &installed, true);
    update(&mut disk, &plan).unwrap();
    assert!(rollback_by_hand(&mut disk).unwrap_err().contains("kernels back"));
    assert_eq!(seen(&disk), Seen::New);
    // Not confirmed before a start of it came up.
    assert!(confirm(&mut disk).unwrap_err().contains("not marked good yet"));
    assert!(disk.files.contains_key(KEPT));
    // kernel.good not before boot.good.
    assert!(!kernel_marked(&mut disk).unwrap());
    assert!(!disk.files.contains_key(KERNEL_GOOD));
    assert!(matches!(at_boot(&mut disk, Some(b'b')).unwrap(), Boot::Trying { .. }));
    assert!(confirm(&mut disk).is_err());
    came_up(&mut disk).unwrap();
    // Come up, but `kernels good` did not mark the kernel: still kept
    // (the review's finding: the loader could fall back yet).
    assert!(confirm(&mut disk).unwrap_err().contains("not marked good yet"));
    assert!(disk.files.contains_key(KEPT));
    assert!(kernel_marked(&mut disk).unwrap());
    assert!(disk.files.contains_key(KERNEL_GOOD));
    assert_eq!(confirm(&mut disk).unwrap(), Some(plan.clone()));
    assert!(!disk.files.contains_key(KERNEL_GOOD));
    // kernel.good missed at the start that came up: a later start of the
    // kernel tried writes it (the re-review's finding), and confirm goes.
    let (mut disk, installed) = disk_with_kernel();
    let plan = kernel_plan(&disk, &installed, true);
    update(&mut disk, &plan).unwrap();
    assert!(matches!(at_boot(&mut disk, Some(b'b')).unwrap(), Boot::Trying { .. }));
    came_up(&mut disk).unwrap();
    assert!(confirm(&mut disk).is_err());
    assert_eq!(at_boot(&mut disk, Some(b'b')).unwrap(), Boot::Settled);
    assert!(disk.files.contains_key(KERNEL_GOOD));
    assert_eq!(confirm(&mut disk).unwrap(), Some(plan));
    // Without a kernel, by hand as before.
    let (mut plain, installed) = disk_with_kernel();
    let plain_plan = plan_for(&plain, &installed, &offered()).unwrap();
    update(&mut plain, &plain_plan).unwrap();
    rollback_by_hand(&mut plain).unwrap();
    assert_eq!(seen(&plain), Seen::Old);
}

// ---- the power-cut model (j102-pkg-1, condition 3)

use alloc::rc::Rc;
use core::cell::RefCell;
use taajfs::boot_state::{Start, State};

/// What a kernel slot holds: the kernel before the update (good, in
/// slot a), the update's, and an older one left in slot b - never to be
/// booted by any rollback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum K {
    Older,
    Before,
    New,
}

/// The machine: the system disk (TaajFS, cut by `Memory`) and the EFI
/// system partition - boot.state and the two slots - whose writes are
/// steps of the same count, so a cut falls anywhere in either.
#[derive(Clone)]
struct Machine {
    disk: Memory,
    state: State,
    slots: [K; 2],
}

fn slot_index(slot: u8) -> usize {
    usize::from(slot == b'b')
}

impl Machine {
    /// One write of the partition: one step (a 32-byte boot.state is one
    /// sector, written whole or not at all; a slot's file is renamed
    /// into place).
    fn esp_step(&mut self) -> Result<(), String> {
        if self.disk.step()? { Ok(()) } else { Err(String::from("cut")) }
    }
    fn restarted(&self) -> Machine {
        Machine { disk: self.disk.restarted(), state: self.state, slots: self.slots }
    }
}

/// The disk shared by pkg and the stager, so that the partition's
/// writes and the disk's are steps of one count.
struct Shared(Rc<RefCell<Memory>>);

impl Disk for Shared {
    fn read(&mut self, path: &str) -> Result<Option<Vec<u8>>, String> {
        self.0.borrow_mut().read(path)
    }
    fn write(&mut self, path: &str, bytes: &[u8]) -> Result<(), String> {
        self.0.borrow_mut().write(path, bytes)
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
        self.0.borrow_mut().rename(from, to)
    }
    fn remove(&mut self, path: &str) -> Result<(), String> {
        self.0.borrow_mut().remove(path)
    }
    fn files(&mut self, directory: &str) -> Result<Vec<String>, String> {
        self.0.borrow_mut().files(directory)
    }
}

/// `kernels try --sealed` as the stager: the kernel into the other slot,
/// then boot.state tries it - each a step of the disk's count.
struct EspStage<'a> {
    state: &'a mut State,
    slots: &'a mut [K; 2],
    disk: Rc<RefCell<Memory>>,
}

impl EspStage<'_> {
    fn step(&mut self) -> Result<(), String> {
        if self.disk.borrow_mut().step()? { Ok(()) } else { Err(String::from("cut")) }
    }
}

impl KernelStage for EspStage<'_> {
    fn slots(&mut self) -> Result<(u8, u8), String> {
        Ok((self.state.good, self.state.other()))
    }
    fn stage(&mut self, _: &str) -> Result<(), String> {
        let other = self.state.other();
        self.step()?;
        self.slots[slot_index(other)] = K::New;
        self.step()?;
        *self.state = self.state.tried();
        Ok(())
    }
}

/// The update, as pkg does it: the packages put in place, then the
/// kernel put up.
fn model_update(machine: &mut Machine, plan: &Plan) -> Result<(), String> {
    update(&mut machine.disk, plan)?;
    let shared = Rc::new(RefCell::new(core::mem::take(&mut machine.disk)));
    let result = {
        let mut stage = EspStage { state: &mut machine.state, slots: &mut machine.slots, disk: shared.clone() };
        put_up_kernel(&mut Shared(shared.clone()), &mut stage).map(|_| ())
    };
    machine.disk = shared.borrow().clone();
    result
}

/// A cut leaves the disk stopped; at_boot then says Unreadable rather
/// than failing: taken as the cut it is.
fn stopped(machine: &Machine) -> Result<(), String> {
    if machine.disk.left == Some(usize::MAX) { Err(String::from("cut")) } else { Ok(()) }
}

/// How a start goes once its kernel runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Goes {
    /// Every required service running, the grace over: marked.
    Healthy,
    /// Came up, then failed within the grace: nothing marked.
    FailsInGrace,
    /// Healthy and `boot.good` written, but `kernels good` failed (keyd,
    /// the TPM, the efi service, a shutdown not waiting): boot.state
    /// unchanged, no `kernel.good` - and `confirm` refused, so the
    /// loader's fallback still finds the update kept (the review's
    /// finding 1).
    KernelGoodFails,
}

/// After a healthy start's marks: the administrator confirms whenever
/// it is allowed (`pkg system confirm`) - allowed only once the kernel
/// is marked good, so a fallback after it is impossible.
fn try_confirm(machine: &mut Machine) -> Result<(), String> {
    let kept = machine.disk.files.contains_key(KEPT);
    let marked = machine.disk.files.contains_key(KERNEL_GOOD);
    match confirm(&mut machine.disk) {
        Ok(_) => {
            stopped(machine)?;
            assert!(!kept || marked, "confirmed with the kernel unmarked");
            Ok(())
        }
        Err(why) => {
            stopped(machine)?;
            assert!(kept && !marked, "confirm refused: {why}");
            Ok(())
        }
    }
}

/// The marks of a start that came up (pkgboot, init, `kernels good`,
/// pkgboot again): `boot.good`, then the kernel's boot.state, then
/// `kernel.good` once init says `kernels good` marked it.
fn model_marks(machine: &mut Machine, booted: u8, goes: Goes) -> Result<(), String> {
    // pkgboot marks, and waits for init's word, only at a start trying
    // the update; at a later start the kernel's mark is at_boot's.
    let trying = came_up(&mut machine.disk)?;
    stopped(machine)?;
    if goes == Goes::KernelGoodFails {
        return try_confirm(machine);
    }
    match machine.state.at_start(booted, None) {
        Start::CameUp(next) => {
            machine.esp_step()?;
            machine.state = next;
        }
        Start::Good { .. } => {}
        _ => return try_confirm(machine),
    }
    if trying {
        kernel_marked(&mut machine.disk)?;
        stopped(machine)?;
    }
    try_confirm(machine)
}

/// One start: the loader picks the slot (and takes a try off, or gives
/// up on it), pkgboot's at_boot, then - healthy - `boot.good` first and
/// `kernels good` after. Checks the pair once at_boot is done: the
/// kernel booted and the packages are the update's both, or the ones
/// before both. Err if cut.
fn model_start(machine: &mut Machine, goes: Goes) -> Result<(), String> {
    // The loader (abstate.h): a try with starts left takes one off and
    // boots it; a try with none left is given up, the good one booted.
    let state = machine.state;
    let booted = if state.trying != b'-' && state.left > 0 {
        machine.esp_step()?;
        machine.state = State { left: state.left - 1, ..state };
        state.trying
    } else {
        if state.trying != b'-' {
            machine.esp_step()?;
            machine.state = state.untried();
        }
        state.good
    };
    let kernel = machine.slots[slot_index(booted)];
    assert_ne!(kernel, K::Older, "an older kernel booted: {:?}", machine.state);
    at_boot(&mut machine.disk, Some(booted))?;
    stopped(machine)?;
    let packages = seen(&machine.disk);
    let pair_kernel = if machine.disk.get(KERNEL_PATH) == Some("boot/kernel.elf 0.2.0") { K::New } else { K::Before };
    match packages {
        Seen::New => assert_eq!(pair_kernel, K::New),
        Seen::Old => assert_eq!(pair_kernel, K::Before),
    }
    assert_eq!(packages == Seen::New, kernel == K::New, "kernel {kernel:?} booted with packages {packages:?}");
    if goes == Goes::FailsInGrace {
        return Ok(());
    }
    // pkgboot: the grace over and init's check passed - the packages'
    // mark first; then init has `kernels good` mark the kernel.
    model_marks(machine, booted, goes)
}

/// After every start the pair is checked; the starts go on, healthy,
/// until nothing changes - the machine settled on one pair, with the
/// partition's good kernel the pair's.
fn settle(machine: &mut Machine) -> K {
    for _ in 0..4 {
        model_start(machine, Goes::Healthy).unwrap();
    }
    let good = machine.slots[slot_index(machine.state.good)];
    assert_eq!(machine.state.trying, b'-', "still trying: {:?}", machine.state);
    assert_eq!(seen(&machine.disk) == Seen::New, good == K::New, "the good kernel {good:?} and the packages differ");
    // Live (the re-review's finding): settled on the new pair, the update
    // was confirmed - a cut between the kernel's boot.state and
    // `kernel.good` is made good by a later start's at_boot.
    if good == K::New {
        assert!(!machine.disk.files.contains_key(KEPT), "settled on the new pair, never confirmed");
    }
    assert_eq!(at_boot(&mut machine.disk, Some(machine.state.good)).unwrap(), Boot::Settled);
    good
}

/// The update with its kernel, then starts going as `starts` say, cut
/// at every step of all of it: at every start after a cut the kernel and
/// the packages are one pair, never an older kernel, and the machine
/// settles on the new pair or the pair before.
fn cut_everywhere(with_packages: bool, starts: &[Goes], uncut: K) -> (usize, usize) {
    let (disk, installed) = disk_with_kernel();
    let plan = kernel_plan(&disk, &installed, with_packages);
    let whole = Machine { disk, state: State { good: b'a', trying: b'-', left: 0 }, slots: [K::Before, K::Older] };
    let run = |machine: &mut Machine| -> Result<(), String> {
        model_update(machine, &plan)?;
        for &goes in starts {
            model_start(machine, goes)?;
        }
        Ok(())
    };
    let mut total = whole.clone();
    run(&mut total).unwrap();
    let steps = total.disk.steps;
    assert_eq!(settle(&mut total), uncut, "with no cut");
    let (mut news, mut befores) = (0, 0);
    for left in 0..steps {
        let mut machine = whole.clone();
        machine.disk.left = Some(left);
        assert!(run(&mut machine).is_err(), "cut after {left} steps");
        let mut machine = machine.restarted();
        match settle(&mut machine) {
            K::New => news += 1,
            K::Before => befores += 1,
            K::Older => unreachable!(),
        }
    }
    (news, befores)
}

#[test]
fn power_cut_at_every_step_leaves_one_pair() {
    // Healthy: settles on the new pair uncut; cuts land on both sides.
    let (news, befores) = cut_everywhere(true, &[Goes::Healthy, Goes::Healthy], K::New);
    assert!(news > 0 && befores > 0, "{news} {befores}");
    // A start that fails in its grace: the kernel unmarked, the loader
    // falls back, and the packages go back with it.
    let (news, befores) = cut_everywhere(true, &[Goes::FailsInGrace, Goes::Healthy], K::Before);
    assert!(befores > 0, "{news} {befores}");
    // Come up, `boot.good` written, `kernels good` failed: not
    // confirmed, the loader falls back, the packages go back with it.
    let (news, befores) = cut_everywhere(true, &[Goes::KernelGoodFails, Goes::Healthy], K::Before);
    assert!(befores > 0, "{news} {befores}");
}

/// The stager's Err after boot.state tries the kernel (the review's
/// finding 2), and before: the update is kept either way, and the next
/// start settles on the pair the loader boots.
#[test]
fn a_stage_failing_after_boot_state_keeps_the_pair() {
    struct Failing<'a> {
        stage: EspStage<'a>,
        after_state: bool,
    }
    impl KernelStage for Failing<'_> {
        fn slots(&mut self) -> Result<(u8, u8), String> {
            self.stage.slots()
        }
        fn stage(&mut self, path: &str) -> Result<(), String> {
            if self.after_state {
                self.stage.stage(path)?;
            }
            Err(String::from("keyd sealed nothing"))
        }
    }
    for (after_state, settles) in [(true, K::New), (false, K::Before)] {
        let (disk, installed) = disk_with_kernel();
        let plan = kernel_plan(&disk, &installed, true);
        let mut machine = Machine { disk, state: State { good: b'a', trying: b'-', left: 0 }, slots: [K::Before, K::Older] };
        update(&mut machine.disk, &plan).unwrap();
        let shared = Rc::new(RefCell::new(core::mem::take(&mut machine.disk)));
        let result = {
            let stage = EspStage { state: &mut machine.state, slots: &mut machine.slots, disk: shared.clone() };
            put_up_kernel(&mut Shared(shared.clone()), &mut Failing { stage, after_state })
        };
        machine.disk = shared.borrow().clone();
        assert!(result.is_err());
        assert!(machine.disk.files.contains_key(KEPT), "undone at once");
        assert_eq!(settle(&mut machine), settles, "after_state {after_state}");
    }
}

#[test]
fn power_cut_at_every_step_of_a_kernel_only_update() {
    let (_, installed) = disk_with_kernel();
    let (disk, _) = disk_with_kernel();
    let plan = kernel_plan(&disk, &installed, false);
    assert_eq!(plan.packages.len(), 1);
    let (news, befores) = cut_kernel_only(&plan, disk, &[Goes::Healthy], K::New);
    assert!(news > 0 && befores > 0, "{news} {befores}");
    let (_, befores) = cut_kernel_only(&plan, disk_with_kernel().0, &[Goes::FailsInGrace], K::Before);
    assert!(befores > 0);
    let (_, befores) = cut_kernel_only(&plan, disk_with_kernel().0, &[Goes::KernelGoodFails], K::Before);
    assert!(befores > 0);
}

/// `cut_everywhere` for an update of the kernel alone: the pair is the
/// kernel slot booted and the kernel package's file.
fn cut_kernel_only(plan: &Plan, disk: Memory, starts: &[Goes], uncut: K) -> (usize, usize) {
    let whole = Machine { disk, state: State { good: b'a', trying: b'-', left: 0 }, slots: [K::Before, K::Older] };
    let start = |machine: &mut Machine, goes: Goes| -> Result<(), String> {
        let state = machine.state;
        let booted = if state.trying != b'-' && state.left > 0 {
            machine.esp_step()?;
            machine.state = State { left: state.left - 1, ..state };
            state.trying
        } else {
            if state.trying != b'-' {
                machine.esp_step()?;
                machine.state = state.untried();
            }
            state.good
        };
        let kernel = machine.slots[slot_index(booted)];
        assert_ne!(kernel, K::Older);
        at_boot(&mut machine.disk, Some(booted))?;
        stopped(machine)?;
        let package = if machine.disk.get(KERNEL_PATH) == Some("boot/kernel.elf 0.2.0") { K::New } else { K::Before };
        assert_eq!(kernel, package, "kernel {kernel:?} booted with the package's {package:?}");
        if goes != Goes::FailsInGrace {
            model_marks(machine, booted, goes)?;
        }
        Ok(())
    };
    let run = |machine: &mut Machine| -> Result<(), String> {
        model_update(machine, plan)?;
        for &goes in starts {
            start(machine, goes)?;
        }
        Ok(())
    };
    let finish = |machine: &mut Machine| -> K {
        for _ in 0..4 {
            start(machine, Goes::Healthy).unwrap();
        }
        assert_eq!(machine.state.trying, b'-');
        let good = machine.slots[slot_index(machine.state.good)];
        let package = if machine.disk.get(KERNEL_PATH) == Some("boot/kernel.elf 0.2.0") { K::New } else { K::Before };
        assert_eq!(good, package);
        if good == K::New {
            assert!(!machine.disk.files.contains_key(KEPT), "settled on the new kernel, never confirmed");
        }
        good
    };
    let mut total = whole.clone();
    run(&mut total).unwrap();
    let steps = total.disk.steps;
    assert_eq!(finish(&mut total), uncut);
    let (mut news, mut befores) = (0, 0);
    for left in 0..steps {
        let mut machine = whole.clone();
        machine.disk.left = Some(left);
        assert!(run(&mut machine).is_err(), "cut after {left} steps");
        let mut machine = machine.restarted();
        match finish(&mut machine) {
            K::New => news += 1,
            _ => befores += 1,
        }
    }
    (news, befores)
}
