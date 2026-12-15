use super::*;
use alloc::collections::BTreeMap;
use alloc::vec;

/// Files in memory; a RENAME is one step. `fail_rename` makes the next
/// RENAME fail, as a machine stopped between a write and its RENAME.
#[derive(Default)]
struct Memory {
    files: BTreeMap<String, Vec<u8>>,
    fail_rename: bool,
}

impl Disk for Memory {
    fn read(&mut self, path: &str) -> Result<Option<Vec<u8>>, String> {
        Ok(self.files.get(path).cloned())
    }
    fn write(&mut self, path: &str, bytes: &[u8]) -> Result<(), String> {
        self.files.insert(path.to_string(), bytes.to_vec());
        Ok(())
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
        if self.fail_rename {
            return Err("stopped".to_string());
        }
        let bytes = self.files.remove(from).ok_or("no such file")?;
        self.files.insert(to.to_string(), bytes);
        Ok(())
    }
    fn remove(&mut self, path: &str) -> Result<(), String> {
        self.files.remove(path);
        Ok(())
    }
    fn files(&mut self, _: &str) -> Result<Vec<String>, String> {
        Ok(self.files.keys().cloned().collect())
    }
}

fn record(snapshot: Option<&str>) -> Record {
    Record {
        when: 1_797_340_155,
        repository: "main".to_string(),
        sequence: 42,
        source: "https://packages.example/main".to_string(),
        snapshot: snapshot.map(String::from),
    }
}

#[test]
fn a_record_reads_back_as_it_was_written() {
    for snapshot in [Some("pkg-update-42-1797340155"), None] {
        let record = record(snapshot);
        assert_eq!(Record::parse(&record.text()), Some(record.clone()));
        let mut disk = Memory::default();
        write(&mut disk, &record).unwrap();
        assert!(!disk.files.contains_key(RECORD_NEW), "written under its own name, then renamed");
        assert_eq!(read(&mut disk).unwrap(), Some(record));
    }
    // Keys in another order are the same record.
    let text = "snapshot s\nsource /mnt/stick\nsequence 7\nrepository r\nwhen 1\n";
    assert_eq!(Record::parse(text).map(|r| (r.sequence, r.snapshot)), Some((7, Some("s".to_string()))));
}

#[test]
fn a_record_not_understood_is_refused_not_guessed() {
    for bad in [
        "",
        "when 1\nrepository r\nsequence 7\n",                              // no source
        "when x\nrepository r\nsequence 7\nsource s\n",                    // not a number
        "when 1\nrepository r\nsequence 7\nsource s\nsource t\n",          // a key twice
        "when 1\nrepository r\nsequence 7\nsource s\nwho root\n",          // a key not known
        "when 1\nrepository r\nsequence 7\nsource s\nsnapshot\n",          // no value
        "when 1\nrepository r\nsequence 7\nsource s\nsnapshot a\tb\n",     // a control character
        "when 1\nrepository \nsequence 7\nsource s\n",                     // empty
    ] {
        assert_eq!(Record::parse(bad), None, "{bad:?}");
    }
    // On the disk: refused with why, never taken as no record - it may
    // name a snapshot nothing should delete on a guess.
    let mut disk = Memory::default();
    disk.files.insert(RECORD.to_string(), b"when 1\n".to_vec());
    assert!(read(&mut disk).is_err());
    disk.files.insert(RECORD.to_string(), vec![0xff; 8]);
    assert!(read(&mut disk).is_err());
    disk.files.insert(RECORD.to_string(), vec![b'a'; RECORD_MAX + 1]);
    assert!(read(&mut disk).is_err());
}

#[test]
fn a_value_of_two_lines_is_never_written() {
    let mut disk = Memory::default();
    let mut bad = record(None);
    bad.source = "https://x\nsnapshot everything".to_string();
    assert!(!bad.writable());
    assert!(write(&mut disk, &bad).is_err());
    assert!(disk.files.is_empty());
}

#[test]
fn a_cut_before_the_rename_leaves_no_record_and_remove_cleans_up() {
    let mut disk = Memory { fail_rename: true, ..Memory::default() };
    assert!(write(&mut disk, &record(Some("s"))).is_err());
    // Only the copy under its own name: no record is in place.
    assert_eq!(read(&mut disk).unwrap(), None);
    assert!(disk.files.contains_key(RECORD_NEW));
    remove(&mut disk).unwrap();
    assert!(disk.files.is_empty());
    // And a record in place, removed.
    disk.fail_rename = false;
    write(&mut disk, &record(None)).unwrap();
    remove(&mut disk).unwrap();
    assert!(disk.files.is_empty());
    // Removing none is no error.
    remove(&mut disk).unwrap();
}

#[test]
fn snapshot_names_are_names_the_file_service_takes() {
    let name = snapshot_name(42, 1_797_340_155);
    assert_eq!(name, "pkg-update-42-1797340155");
    assert!(name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'));
    assert!(shown(&record(Some(&name))).contains("snapshot pkg-update-42-1797340155"));
    assert!(shown(&record(None)).contains("no snapshot"));
}
