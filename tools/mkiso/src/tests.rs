use super::*;

fn file(bytes: &[u8]) -> Node {
    Node::File(bytes.to_vec())
}

fn dir(entries: &[(&str, Node)]) -> Node {
    Node::Directory(entries.iter().map(|(n, e)| (n.to_string(), e.clone())).collect())
}

/// A tree like build/iso64's: stage1, stage2, the kernel, the EFI image.
fn tree() -> Node {
    dir(&[
        ("stage1.bin", file(&[0xEB; 2048])),
        ("stage2.bin", file(&(0..9000u32).map(|n| n as u8).collect::<Vec<u8>>())),
        ("efiboot.img", file(&vec![0xAB; 1 << 20])),
        ("kernel", dir(&[("kernel.elf", file(b"\x7fELF the kernel"))])),
        ("RAMDISK.MDR", file(b"ramdisk")),
    ])
}

fn mbr() -> Vec<u8> {
    let mut sector = vec![0x90u8; 512];
    sector[510] = 0x55;
    sector[511] = 0xAA;
    sector
}

fn hybrid() -> Options {
    Options {
        volume: String::from("THETAAJ"),
        bios: Some(String::from("stage1.bin")),
        efi: Some(String::from("efiboot.img")),
        mbr: Some(mbr()),
        append: vec![(2, 0xEF, vec![0xEE; 3 << 20])],
        time: None,
        disk_id: None,
    }
}

fn u32le(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

#[test]
fn names_are_iso_9660s() {
    assert_eq!(iso_name("stage2.bin", false).unwrap(), "STAGE2.BIN;1");
    assert_eq!(iso_name("kernel", true).unwrap(), "KERNEL");
    assert_eq!(iso_name("a_b9", false).unwrap(), "A_B9;1");
    for bad in ["", "a b", "a-b", "two.dots.txt", ".hidden", "é", &"x".repeat(29)] {
        assert!(iso_name(bad, false).is_err(), "{bad:?}");
    }
    assert!(iso_name("dir.x", true).is_err(), "a directory has no dot");
    assert!(iso_name(&"x".repeat(28), false).is_ok());
    assert!(iso_name(&"x".repeat(30), true).is_ok());
}

/// Read back as the BIOS loader reads it: STAGE2.BIN and KERNEL/KERNEL.ELF
/// by their ISO names; and partition 1's own descriptors, from its start.
#[test]
fn the_loader_finds_its_files_on_the_cd_and_in_partition_1() {
    let image = make(&tree(), &hybrid()).unwrap();
    for (base, what) in [(0, "the CD"), (PARTITION_OFFSET, "partition 1")] {
        assert_eq!(read_file(&image, 16, base, "STAGE2.BIN").unwrap(), (0..9000u32).map(|n| n as u8).collect::<Vec<u8>>(), "{what}");
        assert_eq!(read_file(&image, 16, base, "KERNEL/KERNEL.ELF").unwrap(), b"\x7fELF the kernel", "{what}");
        assert_eq!(read_file(&image, 16, base, "RAMDISK.MDR").unwrap(), b"ramdisk", "{what}");
        assert!(read_file(&image, 16, base, "KERNEL").is_none(), "a directory is not a file");
        assert!(read_file(&image, 16, base, "NONE.BIN").is_none());
    }
}

#[test]
fn el_torito_has_the_bios_and_the_uefi_entries() {
    let image = make(&tree(), &hybrid()).unwrap();
    // The boot record, after the primary descriptor.
    let record = &image[17 * BLOCK..18 * BLOCK];
    assert_eq!((record[0], &record[1..6], &record[7..30]), (0, &b"CD001"[..], &b"EL TORITO SPECIFICATION"[..]));
    let catalog_at = u32le(record, 0x47) as usize;
    let catalog = &image[catalog_at * BLOCK..catalog_at * BLOCK + 128];
    // The validation entry: its words sum to zero, 0x55 0xAA.
    let sum = catalog[..32].chunks(2).fold(0u16, |s, w| s.wrapping_add(u16::from_le_bytes([w[0], w[1]])));
    assert_eq!((catalog[0], sum, catalog[30], catalog[31]), (1, 0, 0x55, 0xAA));
    // The default entry: bootable, no emulation, 4 sectors, stage1.bin.
    let stage1 = read_file(&image, 16, 0, "STAGE1.BIN").unwrap();
    let bios_at = u32le(catalog, 40) as usize;
    assert_eq!((catalog[32], catalog[33], u16::from_le_bytes([catalog[38], catalog[39]])), (0x88, 0, 4));
    assert_eq!(&image[bios_at * BLOCK..bios_at * BLOCK + stage1.len()], &stage1[..]);
    // The UEFI section: the last, platform 0xEF, one entry, the image.
    assert_eq!((catalog[64], catalog[65], u16::from_le_bytes([catalog[66], catalog[67]])), (0x91, 0xEF, 1));
    let efi_at = u32le(catalog, 104) as usize;
    assert_eq!((catalog[96], u16::from_le_bytes([catalog[102], catalog[103]])), (0x88, 2048));
    assert_eq!(image[efi_at * BLOCK], 0xAB);
    // The catalog is a file too.
    assert_eq!(read_file(&image, 16, 0, "BOOT.CAT").unwrap(), &image[catalog_at * BLOCK..(catalog_at + 1) * BLOCK]);
}

#[test]
fn the_hybrid_mbr_and_its_partitions() {
    let image = make(&tree(), &hybrid()).unwrap();
    let sector = &image[..512];
    assert_eq!(&sector[..MBR_CODE], &mbr()[..MBR_CODE], "the boot code is the MBR file's");
    assert_eq!(&sector[510..], &[0x55, 0xAA]);
    // Where stage1 is, in 512-byte sectors - what mbr.asm reads.
    let record = &image[17 * BLOCK..18 * BLOCK];
    let catalog_at = u32le(record, 0x47) as usize;
    let bios_at = u32le(&image[catalog_at * BLOCK..], 40) as u64;
    assert_eq!(u64::from_le_bytes(sector[0x1B0..0x1B8].try_into().unwrap()), bios_at * 4);
    let entry = |n: usize| &sector[0x1BE + 16 * n..0x1BE + 16 * (n + 1)];
    // Partition 1: active, 0x17, from 32 KiB to a 1 MiB boundary.
    let (start1, count1) = (u32le(entry(0), 8) as u64, u32le(entry(0), 12) as u64);
    assert_eq!((entry(0)[0], entry(0)[4], start1), (0x80, 0x17, 64));
    assert_eq!((start1 + count1) % 2048, 0);
    // Its own descriptors, at its block 16.
    let second = (start1 * 512) as usize + 16 * BLOCK;
    assert_eq!((image[second], &image[second + 1..second + 6]), (1, &b"CD001"[..]));
    assert_eq!(u32le(&image, second + 80) as u64, count1 / 4, "partition 1's descriptor says its own size");
    // Partition 2: the ESP, after it, on 1 MiB, its bytes there.
    let (start2, count2) = (u32le(entry(1), 8) as u64, u32le(entry(1), 12) as u64);
    assert_eq!((entry(1)[0], entry(1)[4]), (0, 0xEF));
    assert_eq!((start2 % 2048, start2 >= start1 + count1, count2), (0, true, (3 << 20) / 512));
    assert_eq!(image[(start2 * 512) as usize], 0xEE);
    assert_eq!(image.len() as u64, (start2 + count2) * 512);
    assert_eq!(entry(2), &[0; 16]);
    // A disk signature, never 0 (K78).
    assert_ne!(u32le(sector, DISK_SIGNATURE), 0, "a hybrid image has a disk signature");
}

#[test]
fn the_disk_signature_is_given_or_made_from_the_files() {
    let a = make(&tree(), &hybrid()).unwrap();
    let b = make(&tree(), &hybrid()).unwrap();
    let made = u32le(&a, DISK_SIGNATURE);
    assert_eq!(made, u32le(&b, DISK_SIGNATURE), "the same files, the same signature");
    // Other files: another signature.
    let other = make(&dir(&[("WELCOME", file(b"other"))]), &hybrid_without_boot_files()).unwrap();
    assert_ne!(u32le(&other, DISK_SIGNATURE), made);
    // Given: written, and nothing else changes.
    let given = make(&tree(), &Options { disk_id: Some(0x1234_5678), ..hybrid() }).unwrap();
    assert_eq!(u32le(&given, DISK_SIGNATURE), 0x1234_5678);
    assert_eq!(&given[..DISK_SIGNATURE], &a[..DISK_SIGNATURE]);
    assert_eq!(&given[DISK_SIGNATURE + 4..], &a[DISK_SIGNATURE + 4..]);
    // 0 given is none given.
    assert_eq!(make(&tree(), &Options { disk_id: Some(0), ..hybrid() }).unwrap(), a);
    // Never 0, even when the hash is.
    assert_eq!(signature_of(&[]).max(1), signature_of(&[]));
    // A plain CD has no MBR, so none.
    let plain = make(&tree(), &Options { mbr: None, append: Vec::new(), ..hybrid() }).unwrap();
    assert_eq!(u32le(&plain, DISK_SIGNATURE), 0);
}

#[test]
fn the_same_files_make_the_same_bytes() {
    let a = make(&tree(), &hybrid()).unwrap();
    let b = make(&tree(), &hybrid()).unwrap();
    assert!(a == b);
    // A time given is written, and is the only difference.
    let timed = make(&tree(), &Options { time: Some(1_764_806_400), ..hybrid() }).unwrap();
    assert_ne!(a, timed);
    assert_eq!(&timed[16 * BLOCK + 813..16 * BLOCK + 829], b"2025120400000000");
}

#[test]
fn a_plain_cd_and_one_that_does_not_boot() {
    let options = Options { bios: Some(String::from("stage1.bin")), ..Default::default() };
    let image = make(&tree(), &options).unwrap();
    assert!(image[..32768].iter().all(|&b| b == 0), "no system area without an MBR");
    assert_eq!(read_file(&image, 16, 0, "KERNEL/KERNEL.ELF").unwrap(), b"\x7fELF the kernel");
    assert_eq!(image[18 * BLOCK], 255, "the terminator after the boot record");
    let plain = make(&dir(&[("a.txt", file(b"x"))]), &Options::default()).unwrap();
    assert_eq!((plain[16 * BLOCK], plain[17 * BLOCK]), (1, 255), "no boot record");
    assert!(read_file(&plain, 16, 0, "BOOT.CAT").is_none());
    assert_eq!(read_file(&plain, 16, 0, "A.TXT").unwrap(), b"x");
}

#[test]
fn many_entries_span_directory_blocks_and_deep_trees() {
    let many: Vec<(String, Node)> = (0..300).map(|n| (format!("file{n:03}.dat"), file(format!("{n}").as_bytes()))).collect();
    let mut entries: BTreeMap<String, Node> = many.into_iter().collect();
    let mut deep = file(b"bottom");
    for level in (1..8).rev() {
        deep = dir(&[(&format!("d{level}"), deep)]);
    }
    entries.insert(String::from("deep"), deep);
    entries.insert(String::from("empty"), dir(&[]));
    let root = Node::Directory(entries);
    let image = make(&root, &hybrid_without_boot_files()).unwrap();
    for n in [0, 123, 299] {
        assert_eq!(read_file(&image, 16, 0, &format!("FILE{n:03}.DAT")).unwrap(), format!("{n}").as_bytes());
        assert_eq!(read_file(&image, 16, PARTITION_OFFSET, &format!("FILE{n:03}.DAT")).unwrap(), format!("{n}").as_bytes());
    }
    assert_eq!(read_file(&image, 16, 0, "DEEP/D1/D2/D3/D4/D5/D6/D7").unwrap(), b"bottom");
    // Eight levels of directories is ISO 9660's most.
    let mut deeper = file(b"x");
    for level in (1..9).rev() {
        deeper = dir(&[(&format!("d{level}"), deeper)]);
    }
    assert!(matches!(make(&dir(&[("d0", deeper)]), &Options::default()), Err(Error::TooDeep(_))));
}

fn hybrid_without_boot_files() -> Options {
    Options { mbr: Some(mbr()), ..Default::default() }
}

#[test]
fn what_is_refused() {
    let both = dir(&[("Kernel", file(b"a")), ("KERNEL", file(b"b"))]);
    assert!(matches!(make(&both, &Options::default()), Err(Error::SameName(_, _))));
    let file_and_dir = dir(&[("a", file(b"a")), ("A", dir(&[]))]);
    assert!(matches!(make(&file_and_dir, &Options::default()), Err(Error::SameName(_, _))));
    assert!(matches!(make(&dir(&[("a b", file(b""))]), &Options::default()), Err(Error::BadName(_))));
    assert!(matches!(make(&tree(), &Options { bios: Some(String::from("none.bin")), ..Default::default() }), Err(Error::NoBootImage(_))));
    assert!(matches!(make(&tree(), &Options { efi: Some(String::from("kernel")), ..Default::default() }), Err(Error::NoBootImage(_))));
    assert!(matches!(make(&tree(), &Options { mbr: Some(vec![0; 512]), ..Default::default() }), Err(Error::BadMbr)));
    assert!(matches!(make(&tree(), &Options { mbr: Some(vec![0; 511]), ..Default::default() }), Err(Error::BadMbr)));
    for append in [vec![(1, 0xEF, vec![1])], vec![(5, 0xEF, vec![1])], vec![(2, 0, vec![1])], vec![(2, 0xEF, vec![])], vec![(2, 0xEF, vec![1]), (2, 0x83, vec![1])]] {
        assert!(matches!(make(&tree(), &Options { mbr: Some(mbr()), append, ..Default::default() }), Err(Error::BadPartition(_))));
    }
    assert!(matches!(make(&tree(), &Options { append: vec![(2, 0xEF, vec![1])], ..Default::default() }), Err(Error::BadPartition(_))));
    assert!(matches!(make(&dir(&[("boot.cat", file(b""))]), &Options { bios: Some(String::from("boot.cat")), ..Default::default() }), Err(Error::SameName(_, _))));
    for error in [Error::BadName(String::from("x")), Error::TooBig(String::from("x")), Error::BadMbr, Error::Io(String::from("x"))] {
        assert!(!error.to_string().is_empty());
    }
}

#[test]
fn partitions_two_and_three_and_a_gap() {
    let options = Options { mbr: Some(mbr()), append: vec![(3, 0x83, vec![3; 1000]), (2, 0xEF, vec![2; 5000])], ..Default::default() };
    let image = make(&tree(), &options).unwrap();
    let entry = |n: usize| &image[0x1BE + 16 * n..0x1BE + 16 * (n + 1)];
    assert_eq!((entry(1)[4], entry(2)[4]), (0xEF, 0x83));
    let (start2, start3) = (u32le(entry(1), 8) as u64, u32le(entry(2), 8) as u64);
    assert!(start3 > start2 && start3 % 2048 == 0);
    assert_eq!(image[(start3 * 512) as usize], 3);
    let gap = Options { mbr: Some(mbr()), append: vec![(4, 0x83, vec![4; 10])], ..Default::default() };
    let image = make(&tree(), &gap).unwrap();
    assert_eq!((&image[0x1BE + 16..0x1BE + 48], image[0x1BE + 48 + 4]), (&[0u8; 32][..], 0x83));
}

#[test]
fn civil_dates() {
    assert_eq!(civil(0), (1970, 1, 1, 0, 0, 0));
    assert_eq!(civil(951_782_400), (2000, 2, 29, 0, 0, 0));
    assert_eq!(civil(1_764_855_296), (2025, 12, 4, 13, 34, 56));
    assert_eq!(record_date(Some(0)), [70, 1, 1, 0, 0, 0, 0]);
    assert_eq!(record_date(None), [0; 7]);
    assert_eq!(chs(0), [0, 1, 0]);
    assert_eq!(chs(64 * 32 * 1024), [0xFE, 0xFF, 0xFF]);
}

/// xorriso, if the host has it, reads what mkiso wrote as it reads its
/// own: the files, and El Torito's two entries.
#[test]
fn xorriso_reads_it() {
    let Ok(version) = std::process::Command::new("xorriso").arg("-version").output() else { return };
    if !version.status.success() {
        return;
    }
    let path = std::env::temp_dir().join(format!("mkiso-test-{}.iso", std::process::id()));
    write(&path, &make(&tree(), &hybrid()).unwrap()).unwrap();
    let report = std::process::Command::new("xorriso")
        .args(["-indev", path.to_str().unwrap(), "-report_el_torito", "plain", "-report_system_area", "plain", "-find", "/"])
        .output()
        .unwrap();
    let _ = std::fs::remove_file(&path);
    let text = String::from_utf8_lossy(&report.stdout).into_owned() + &String::from_utf8_lossy(&report.stderr);
    for want in ["'/stage2.bin'", "'/kernel/kernel.elf'", "El Torito boot img :   1  BIOS  y   none", "El Torito boot img :   2  UEFI  y   none", "Partition offset   : 16", "MBR partition      :   2   0x00  0xef"] {
        assert!(text.to_lowercase().contains(&want.to_lowercase()), "{want} not in:\n{text}");
    }
}

/// From a directory on the disk to an image file, and the errors on the
/// way: a directory that is not there, an image that cannot be written.
#[test]
fn a_tree_read_from_the_disk_and_an_image_written() {
    let root = std::env::temp_dir().join(format!("mkiso-tree-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("kernel")).unwrap();
    std::fs::write(root.join("stage1.bin"), [0xEB; 2048]).unwrap();
    std::fs::write(root.join("kernel/kernel.elf"), b"elf").unwrap();
    std::os::unix::fs::symlink(root.join("stage1.bin"), root.join("again.bin")).unwrap();
    let tree = read_tree(&root).unwrap();
    let image = make(&tree, &Options { bios: Some(String::from("stage1.bin")), ..Default::default() }).unwrap();
    assert_eq!(read_file(&image, 16, 0, "KERNEL/KERNEL.ELF").unwrap(), b"elf");
    assert_eq!(read_file(&image, 16, 0, "AGAIN.BIN").unwrap(), vec![0xEB; 2048], "a link is followed");
    let out = root.join("out.iso");
    write(&out, &image).unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), image);
    assert!(matches!(write(&root.join("no/such/dir.iso"), &image), Err(Error::Io(_))));
    assert!(matches!(read_tree(&root.join("none")), Err(Error::Io(_))));
    std::fs::remove_dir_all(&root).unwrap();
    assert!(matches!(make(&Node::File(Vec::new()), &Options::default()), Err(Error::Io(_))));
}

#[test]
fn the_command_lines_numbers_and_disk_ids() {
    assert_eq!(number("42"), Some(42));
    assert_eq!(number("0x1f"), Some(31));
    assert_eq!(number("0XEF"), Some(0xEF));
    assert_eq!(number("0xg"), None);
    assert_eq!(number("-1"), None);
    assert_eq!(disk_id("0xDEADBEEF"), Some(0xDEAD_BEEF));
    assert_eq!(disk_id("0"), None, "0 is no signature");
    assert_eq!(disk_id("0x100000000"), None, "over 32 bits");
    assert_eq!(disk_id("x"), None);
}

#[test]
fn a_random_disk_id_is_never_0_and_not_always_the_same() {
    let ids: Vec<u32> = (0..8).map(|_| random_id()).collect();
    assert!(ids.iter().all(|&id| id != 0));
    assert!(ids.iter().any(|&id| id != ids[0]), "eight random ids, all {:#x}", ids[0]);
}
