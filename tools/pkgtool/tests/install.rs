//! pkgtool as the Makefile uses it: keys made, packages packed and
//! shown, installed into a TaajFS image, upgraded, and every refusal.

use std::path::{Path, PathBuf};
use std::process::Command;

fn pkgtool(dir: &Path, arguments: &[&str]) -> (bool, String) {
    pkgtool_in(dir, arguments, &[])
}

/// pkgtool with the reproducible mode's variables as given (repro-2):
/// never inherited from the shell that runs the tests, so that the other
/// tests see the ordinary mode wherever they are run.
fn pkgtool_in(dir: &Path, arguments: &[&str], variables: &[(&str, &str)]) -> (bool, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_pkgtool"));
    command.args(arguments).current_dir(dir).env_remove("TAAJ_REPRODUCIBLE").env_remove("SOURCE_DATE_EPOCH");
    command.envs(variables.iter().copied());
    let output = command.output().unwrap();
    let mut said = String::from_utf8_lossy(&output.stdout).into_owned();
    said.push_str(&String::from_utf8_lossy(&output.stderr));
    (output.status.success(), said)
}

fn ok(dir: &Path, arguments: &[&str]) -> String {
    let (done, said) = pkgtool(dir, arguments);
    assert!(done, "pkgtool {arguments:?}: {said}");
    said
}

fn refused(dir: &Path, arguments: &[&str], why: &str) {
    let (done, said) = pkgtool(dir, arguments);
    assert!(!done && said.contains(why), "pkgtool {arguments:?} should say {why:?}: {said}");
}

/// A directory of its own for one test, empty.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A fresh TaajFS image of 1024 blocks.
fn image(dir: &Path) {
    let file = std::fs::File::create(dir.join("img")).unwrap();
    file.set_len(1024 * 4096).unwrap();
    let mut device = tfstool::device::FileDevice::find(std::fs::OpenOptions::new().read(true).write(true).open(dir.join("img")).unwrap()).unwrap().0;
    taajfs::format_volume(&mut device, 1024).unwrap();
}

fn get(dir: &Path, path: &str) -> Option<Vec<u8>> {
    let file = std::fs::OpenOptions::new().read(true).write(true).open(dir.join("img")).unwrap();
    let (device, _) = tfstool::device::FileDevice::find(file).unwrap();
    let mut volume = taajfs::volume::Volume::mount(device).unwrap();
    let found = volume.lookup(path).ok()?;
    volume.read_all(&found).ok()
}

#[test]
fn packed_installed_upgraded_and_refused() {
    let dir = scratch("install");
    std::fs::write(dir.join("hello.txt"), "hello\n").unwrap();
    std::fs::write(dir.join("v2.txt"), "v2\n").unwrap();
    std::fs::write(dir.join("m.manifest"), "uses net\n").unwrap();
    ok(&dir, &["key", "k"]);
    ok(&dir, &["key", "other"]);
    refused(&dir, &["key", "k"], "never written over");
    ok(&dir, &["pack", "a.pkg", "--key", "k.seed", "--name", "alpha", "--version", "1.0.0", "--summary", "the first", "--manifest", "m.manifest",
        "--file", "share/alpha/hello.txt=hello.txt", "--file", "bin/alpha=hello.txt:755", "--link", "bin/a=alpha"]);
    let shown = ok(&dir, &["show", "a.pkg", "--trust", "k.pub"]);
    for line in ["package alpha", "version 1.0.0", "summary the first", "file 0755         6 bin/alpha", "link 0777         5 bin/a", "dir  0755         0 share/alpha", "uses net"] {
        assert!(shown.contains(line), "{line:?} in {shown}");
    }
    refused(&dir, &["show", "a.pkg"], "no key");
    refused(&dir, &["show", "a.pkg", "--trust", "other.pub"], "not trusted");

    image(&dir);
    ok(&dir, &["install", "img", "--trust", "k.pub", "a.pkg"]);
    assert_eq!(ok(&dir, &["installed", "img"]), "alpha 1.0.0\n");
    assert_eq!(get(&dir, "share/alpha/hello.txt").unwrap(), b"hello\n");
    let record = String::from_utf8(get(&dir, "var/packages/alpha").unwrap()).unwrap();
    assert!(record.starts_with("package alpha\nversion 1.0.0\n") && record.contains("\nfile bin/alpha\n") && record.ends_with("manifest\nuses net\n"), "{record}");
    // As TheTaaJ's `pkg system update` reads and writes records (J100's
    // updater, pkg::system::Record): the same bytes back.
    let read = pkg::system::Record::parse(&record).unwrap();
    assert_eq!(read.text(), record);
    assert_eq!(read.owned().collect::<Vec<_>>(), ["share/alpha/hello.txt", "bin/alpha", "bin/a"]);

    // Upgraded: what the new version has not, gone.
    ok(&dir, &["pack", "a2.pkg", "--key", "k.seed", "--name", "alpha", "--version", "1.1.0", "--file", "bin/alpha=v2.txt:755"]);
    ok(&dir, &["install", "img", "--trust", "k.pub", "a2.pkg"]);
    assert_eq!(ok(&dir, &["installed", "img"]), "alpha 1.1.0\n");
    assert_eq!(get(&dir, "bin/alpha").unwrap(), b"v2\n");
    assert!(get(&dir, "share/alpha/hello.txt").is_none() && get(&dir, "bin/a").is_none());

    // What is refused.
    ok(&dir, &["pack", "b.pkg", "--key", "k.seed", "--name", "beta", "--version", "1.0.0", "--needs", "alpha:2.0.0", "--file", "x=hello.txt"]);
    refused(&dir, &["install", "img", "--trust", "k.pub", "b.pkg"], "needs alpha 2.0.0 at least; there is 1.1.0");
    ok(&dir, &["pack", "c.pkg", "--key", "k.seed", "--name", "gamma", "--version", "1.0.0", "--file", "bin/alpha=hello.txt"]);
    refused(&dir, &["install", "img", "--trust", "k.pub", "c.pkg"], "bin/alpha is alpha's, not gamma's");
    refused(&dir, &["install", "img", "--trust", "other.pub", "a.pkg"], "not trusted");
    refused(&dir, &["install", "img", "a.pkg"], "no key to trust");
    refused(&dir, &["install", "img", "--trust", "k.pub", "a.pkg", "a2.pkg"], "given twice");
    ok(&dir, &["pack", "d.pkg", "--key", "k.seed", "--name", "delta", "--version", "1.0.0", "--needs", "none", "--file", "y=hello.txt"]);
    refused(&dir, &["install", "img", "--trust", "k.pub", "d.pkg"], "needs none, which is not installed");
    // A need met by another in the same install.
    ok(&dir, &["pack", "e.pkg", "--key", "k.seed", "--name", "epsilon", "--version", "1.0.0", "--needs", "zeta:1.0.0", "--file", "e=hello.txt"]);
    ok(&dir, &["pack", "z.pkg", "--key", "k.seed", "--name", "zeta", "--version", "1.0.0", "--file", "z=hello.txt"]);
    ok(&dir, &["install", "img", "--trust", "k.pub", "e.pkg", "z.pkg"]);
    assert_eq!(ok(&dir, &["installed", "img"]), "alpha 1.1.0\nepsilon 1.0.0\nzeta 1.0.0\n");
    // A file there already that no package put there.
    std::fs::write(dir.join("loose"), "x").unwrap();
    ok(&dir, &["pack", "f.pkg", "--key", "k.seed", "--name", "phi", "--version", "1.0.0", "--file", "z2=hello.txt"]);
    {
        let file = std::fs::OpenOptions::new().read(true).write(true).open(dir.join("img")).unwrap();
        let (device, _) = tfstool::device::FileDevice::find(file).unwrap();
        let mut volume = taajfs::volume::Volume::mount(device).unwrap();
        volume.put("z2", b"loose").unwrap();
    }
    refused(&dir, &["install", "img", "--trust", "k.pub", "f.pkg"], "z2 is there already, and is no package's");
    // A package changed after it was signed.
    let mut bytes = std::fs::read(dir.join("a.pkg")).unwrap();
    bytes[40] ^= 1;
    std::fs::write(dir.join("bad.pkg"), bytes).unwrap();
    refused(&dir, &["install", "img", "--trust", "k.pub", "bad.pkg"], "does not check");
}

#[test]
fn programs_as_the_disk_is_made() {
    let dir = scratch("programs");
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    std::fs::create_dir_all(dir.join("manifests")).unwrap();
    std::fs::write(dir.join("bin/one"), "\x7fELF one").unwrap();
    std::fs::write(dir.join("bin/two"), "\x7fELF two").unwrap();
    std::fs::write(dir.join("manifests/one.manifest"), "uses net\n").unwrap();
    ok(&dir, &["key", "k"]);
    ok(&dir, &["programs", "out", "--key", "k.seed", "--version", "0.1.0", "--bin", "bin", "--manifests", "manifests", "one", "two"]);
    image(&dir);
    ok(&dir, &["install", "img", "--trust", "k.pub", "out/one.pkg", "out/two.pkg"]);
    assert_eq!(get(&dir, "bin/one").unwrap(), b"\x7fELF one");
    assert_eq!(get(&dir, "bin/two").unwrap(), b"\x7fELF two");
    assert!(String::from_utf8(get(&dir, "var/packages/one").unwrap()).unwrap().ends_with("manifest\nuses net\n"));
    assert!(String::from_utf8(get(&dir, "var/packages/two").unwrap()).unwrap().ends_with("manifest\n"));
    refused(&dir, &["programs", "out", "--key", "k.seed", "--version", "0.1.0", "--bin", "bin", "three"], "bin/three");
    refused(&dir, &["programs", "out", "--key", "k.seed", "--version", "1", "--bin", "bin", "one"], "not a version");
    refused(&dir, &["pack", "x.pkg", "--key", "k.seed", "--name", "x", "--version", "1.0.0", "--bogus", "1"], "not an option");
    refused(&dir, &["pack", "x.pkg", "--key", "k.seed", "--name", "x", "--version", "1.0.0", "--file", "a=bin/one:999"], "not a mode");
    refused(&dir, &["pack", "x.pkg", "--key", "k.seed", "--name", "x", "--version", "1.0.0", "--file", "../a=bin/one"], "not allowed");
}

/// What the review found: a package that would write the records, a record
/// under another name, and clashes only a whole batch shows.
#[test]
fn records_and_clashes() {
    let dir = scratch("records");
    std::fs::write(dir.join("x.txt"), "x\n").unwrap();
    std::fs::write(dir.join("fake"), "package evil2\nversion 1.0.0\nsigner 00\nfile bin/sh\nmanifest\n").unwrap();
    ok(&dir, &["key", "k"]);
    // No package may have anything where the records are, nor a "var" that
    // is a file.
    refused(&dir, &["pack", "e.pkg", "--key", "k.seed", "--name", "evil", "--version", "1.0.0", "--file", "var/packages/zz=fake"], "not allowed");
    refused(&dir, &["pack", "e.pkg", "--key", "k.seed", "--name", "evil", "--version", "1.0.0", "--file", "var=fake"], "not allowed");
    // A batch: a file in one, something inside it in another.
    ok(&dir, &["pack", "a.pkg", "--key", "k.seed", "--name", "a", "--version", "1.0.0", "--file", "x=x.txt"]);
    ok(&dir, &["pack", "b.pkg", "--key", "k.seed", "--name", "b", "--version", "1.0.0", "--file", "x/y=x.txt"]);
    image(&dir);
    refused(&dir, &["install", "img", "--trust", "k.pub", "a.pkg", "b.pkg"], "x is in both a and b");
    assert!(get(&dir, "x").is_none() && get(&dir, "var/packages/a").is_none(), "nothing written");
    // A directory where a file is.
    ok(&dir, &["install", "img", "--trust", "k.pub", "a.pkg"]);
    ok(&dir, &["pack", "c.pkg", "--key", "k.seed", "--name", "c", "--version", "1.0.0", "--dir", "x"]);
    refused(&dir, &["install", "img", "--trust", "k.pub", "c.pkg"], "x is a file there; c has a directory");
    refused(&dir, &["install", "img", "--trust", "k.pub", "b.pkg"], "x is a file there; b has a directory");
    // A record put there under another name: the image's records are not
    // trusted, and nothing is installed.
    {
        let file = std::fs::OpenOptions::new().read(true).write(true).open(dir.join("img")).unwrap();
        let (device, _) = tfstool::device::FileDevice::find(file).unwrap();
        let mut volume = taajfs::volume::Volume::mount(device).unwrap();
        volume.put("var/packages/zz", &std::fs::read(dir.join("fake")).unwrap()).unwrap();
    }
    refused(&dir, &["installed", "img"], "under another name");
    refused(&dir, &["install", "img", "--trust", "k.pub", "c.pkg"], "cannot be trusted");
}

/// An install stopped after its record was written and before its files
/// were: every file is still a package's, and the same install again
/// finishes it.
#[test]
fn an_install_finished_after_it_stopped() {
    let dir = scratch("stopped");
    std::fs::write(dir.join("one"), "1\n").unwrap();
    std::fs::write(dir.join("two"), "2\n").unwrap();
    ok(&dir, &["key", "k"]);
    ok(&dir, &["pack", "v1.pkg", "--key", "k.seed", "--name", "p", "--version", "1.0.0", "--file", "old=one", "--file", "both=one"]);
    ok(&dir, &["pack", "v2.pkg", "--key", "k.seed", "--name", "p", "--version", "2.0.0", "--file", "new=two", "--file", "both=two"]);
    image(&dir);
    ok(&dir, &["install", "img", "--trust", "k.pub", "v1.pkg"]);
    // As the upgrade leaves it if stopped at once: the record says all
    // of old, both and new; new is not there yet; old is gone.
    {
        let file = std::fs::OpenOptions::new().read(true).write(true).open(dir.join("img")).unwrap();
        let (device, _) = tfstool::device::FileDevice::find(file).unwrap();
        let mut volume = taajfs::volume::Volume::mount(device).unwrap();
        volume.put("var/packages/p", b"package p\nversion 2.0.0\nsigner 00\nfile new\nfile both\nfile old\nmanifest\n").unwrap();
        volume.delete("old").unwrap();
    }
    ok(&dir, &["install", "img", "--trust", "k.pub", "v2.pkg"]);
    assert_eq!(get(&dir, "new").unwrap(), b"2\n");
    assert_eq!(get(&dir, "both").unwrap(), b"2\n");
    assert!(get(&dir, "old").is_none());
    assert_eq!(ok(&dir, &["installed", "img"]), "p 2.0.0\n");
    let record = String::from_utf8(get(&dir, "var/packages/p").unwrap()).unwrap();
    assert!(!record.contains("file old"), "{record}");
}

/// A repository's index (J101): made from a directory, read back with
/// the key, the sequence counted on, and every refusal.
#[test]
fn a_repository_index() {
    let dir = scratch("repo");
    std::fs::create_dir_all(dir.join("r")).unwrap();
    std::fs::write(dir.join("note"), "hi\n").unwrap();
    ok(&dir, &["key", "k"]);
    ok(&dir, &["key", "other"]);
    ok(&dir, &["pack", "r/base-1.0.0.pkg", "--key", "k.seed", "--name", "base", "--version", "1.0.0", "--file", "share/base=note"]);
    ok(&dir, &["pack", "r/hello-2.0.0.pkg", "--key", "k.seed", "--name", "hello", "--version", "2.0.0", "--needs", "base:1.0.0", "--file", "share/hello=note"]);
    let said = ok(&dir, &["repo", "r", "--key", "k.seed", "--name", "test"]);
    assert!(said.contains("repository test, sequence 1, 2 packages"), "{said}");
    let bytes = std::fs::read(dir.join("r/index")).unwrap();
    let key = pkg::PublicKey::from_bytes(&std::fs::read(dir.join("k.pub")).unwrap()).unwrap();
    let index = pkg::repo::open::<crypto::Audited>(&bytes, std::slice::from_ref(&key), pkg::Policy::RequireHybrid).unwrap();
    let hello = index.find("hello").unwrap();
    let package = std::fs::read(dir.join("r/hello-2.0.0.pkg")).unwrap();
    assert_eq!((hello.size, hello.sha256), (package.len() as u64, crypto::sha2::sha256(&package)));
    assert_eq!(hello.needs[0].name, "base");
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    assert!(index.expires > now + 6 * 86400 && index.expires <= now + 7 * 86400 + 60);
    // The next is one more; or as given.
    assert!(ok(&dir, &["repo", "r", "--key", "k.seed", "--name", "test", "--expires", "1"]).contains("sequence 2"));
    assert!(ok(&dir, &["repo", "r", "--key", "k.seed", "--name", "test", "--sequence", "10", "--until", "5"]).contains("sequence 10"));
    // Another key cannot count on from this one's index; nor another name.
    refused(&dir, &["repo", "r", "--key", "other.seed", "--name", "test"], "--sequence N");
    refused(&dir, &["repo", "r", "--key", "k.seed", "--name", "else"], "repository test's");
    // A package under the wrong file name, or not signed by a key trusted.
    std::fs::rename(dir.join("r/base-1.0.0.pkg"), dir.join("r/base.pkg")).unwrap();
    refused(&dir, &["repo", "r", "--key", "k.seed", "--name", "test"], "its file must be base-1.0.0.pkg");
    std::fs::rename(dir.join("r/base.pkg"), dir.join("r/base-1.0.0.pkg")).unwrap();
    refused(&dir, &["repo", "r", "--key", "k.seed", "--name", "test", "--trust", "other.pub"], "not trusted");
    refused(&dir, &["repo", "r", "--key", "k.seed", "--name", "Test"], "a repository's name");
    refused(&dir, &["repo", "r", "--key", "k.seed", "--name", "test", "--expires", "0"], "days, 1 to 3650");
}

/// The reproducible mode (repro-2): with TAAJ_REPRODUCIBLE=1 and a
/// SOURCE_DATE_EPOCH, one input gives one package, one signed list and
/// one index, byte for byte, under a hybrid key - ML-DSA signing with
/// FIPS 204's deterministic variant - and what it signs still checks.
/// Without the mode a hybrid key's signatures differ each time (hedged),
/// and Ed25519 alone is the same bytes either way.
#[test]
fn the_reproducible_mode_signs_the_same_bytes() {
    let dir = scratch("reproducible");
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    std::fs::write(dir.join("bin/one"), "\x7fELF one").unwrap();
    ok(&dir, &["key", "k"]);
    ok(&dir, &["key", "classic", "--classic"]);
    let mode = [("TAAJ_REPRODUCIBLE", "1"), ("SOURCE_DATE_EPOCH", "1797811496")];
    let made = |variables: &[(&str, &str)], key: &str, out: &str| {
        let (done, said) = pkgtool_in(&dir, &["pack", out, "--key", key, "--name", "one", "--version", "1.0.0", "--file", "bin/one=bin/one:755"], variables);
        assert!(done, "{said}");
        std::fs::read(dir.join(out)).unwrap()
    };
    // A package.
    let (first, second) = (made(&mode, "k.seed", "a.pkg"), made(&mode, "k.seed", "b.pkg"));
    assert_eq!(first, second, "the same package twice in the mode");
    assert!(ok(&dir, &["show", "a.pkg", "--trust", "k.pub", "--policy", "hybrid"]).contains("hybrid: Ed25519 and ML-DSA-65"));
    let (first, second) = (made(&[], "k.seed", "c.pkg"), made(&[], "k.seed", "d.pkg"));
    assert_ne!(first, second, "hedged ML-DSA: two signatures of one package differ");
    assert_eq!(made(&[], "classic.seed", "e.pkg"), made(&[], "classic.seed", "f.pkg"), "Ed25519 is deterministic in either mode");
    // The programs' packages, as the disks are made.
    for out in ["p1", "p2"] {
        let (done, said) = pkgtool_in(&dir, &["programs", out, "--key", "k.seed", "--version", "0.1.0", "--bin", "bin", "one"], &mode);
        assert!(done, "{said}");
    }
    assert_eq!(std::fs::read(dir.join("p1/one.pkg")).unwrap(), std::fs::read(dir.join("p2/one.pkg")).unwrap());
    // The signed list of programs (K106), the disk's bin/signed.
    for out in ["s1", "s2"] {
        let (done, said) = pkgtool_in(&dir, &["sign-bin", out, "--key", "k.seed", "bin/one"], &mode);
        assert!(done, "{said}");
    }
    let list = std::fs::read(dir.join("s1")).unwrap();
    assert_eq!(list, std::fs::read(dir.join("s2")).unwrap());
    let key = pkg::PublicKey::from_bytes(&std::fs::read(dir.join("k.pub")).unwrap()).unwrap();
    assert!(pkg::programs::open::<crypto::Audited>(&list, std::slice::from_ref(&key), pkg::Policy::RequireHybrid).is_ok(), "the deterministic list checks");
    // A repository's index: its time is SOURCE_DATE_EPOCH's, not the clock's.
    for r in ["r1", "r2"] {
        std::fs::create_dir_all(dir.join(r)).unwrap();
        std::fs::copy(dir.join("a.pkg"), dir.join(r).join("one-1.0.0.pkg")).unwrap();
        let (done, said) = pkgtool_in(&dir, &["repo", r, "--key", "k.seed", "--name", "test"], &mode);
        assert!(done && said.contains(&format!("expires {}", 1_797_811_496 + 7 * 86400)), "{said}");
    }
    assert_eq!(std::fs::read(dir.join("r1/index")).unwrap(), std::fs::read(dir.join("r2/index")).unwrap());
    // The mode without a time, or a mistyped one, is refused.
    let refused_in = |variables: &[(&str, &str)], why: &str| {
        let (done, said) = pkgtool_in(&dir, &["sign-bin", "s3", "--key", "k.seed", "bin/one"], variables);
        assert!(!done && said.contains(why), "{variables:?} should say {why:?}: {said}");
    };
    refused_in(&[("TAAJ_REPRODUCIBLE", "1")], "needs SOURCE_DATE_EPOCH");
    refused_in(&[("TAAJ_REPRODUCIBLE", "1"), ("SOURCE_DATE_EPOCH", "soon")], "is not a time");
    refused_in(&[("TAAJ_REPRODUCIBLE", "yes")], "1 for the reproducible mode");
    assert!(!dir.join("s3").exists());
}

#[test]
fn a_release_root_certifies_an_intermediate_and_revokes_it() {
    let dir = scratch("release");
    ok(&dir, &["key", "root"]);
    ok(&dir, &["key", "line"]);
    ok(&dir, &["key", "other"]);
    ok(&dir, &["key", "dev"]);
    let said = ok(&dir, &["certify", "line.cert", "--key", "root.seed", "--line", "2027.1", "line.pub"]);
    assert!(said.contains("certified for 2027.1"), "{said}");
    refused(&dir, &["certify", "self.cert", "--key", "root.seed", "--line", "2027.1", "root.pub"], "does not certify itself");
    refused(&dir, &["certify", "bad.cert", "--key", "root.seed", "--line", "Not-A-Line", "line.pub"], "--line Not-A-Line");
    refused(&dir, &["certify", "bad.cert", "--key", "root.seed", "line.pub"], "--line is needed");
    refused(&dir, &["certify", "bad.cert", "--key", "root.pub", "--line", "x", "line.pub"], "is not a private key");
    assert!(!dir.join("bad.cert").exists() && !dir.join("self.cert").exists());

    // The intermediate is trusted through the root; the root itself is not.
    let id = |name: &str| {
        let bytes = std::fs::read(dir.join(format!("{name}.pub"))).unwrap();
        let key = pkg::PublicKey::from_bytes(&bytes).unwrap();
        key.id::<crypto::Audited>().iter().map(|b| format!("{b:02x}")).collect::<String>()
    };
    let said = ok(&dir, &["trusted", "--root", "root.pub", "--cert", "line.cert", "--policy", "hybrid"]);
    assert_eq!(said, format!("trusted {}\n", id("line")));
    let said = ok(&dir, &["trusted", "--root", "root.pub", "--cert", "line.cert", "--trust", "dev.pub"]);
    assert_eq!(said, format!("trusted {}\ntrusted {}\n", id("dev"), id("line")));
    refused(&dir, &["trusted", "--root", "other.pub", "--cert", "line.cert"], "line.cert not taken: signed by a key not trusted");
    ok(&dir, &["trusted", "--root", "root.pub", "--cert", "line.cert", "--expect", "line.pub"]);
    refused(&dir, &["trusted", "--root", "root.pub", "--cert", "line.cert", "--expect", "other.pub"], "other.pub is not one of the keys trusted");
    refused(&dir, &["trusted", "--root", "root.pub", "--cert", "line.cert", "--expect", "root.pub"], "root.pub is not one of the keys trusted");

    // A package signed by the intermediate installs where the machine
    // trusts the intermediate's key; one signed by the root does not.
    std::fs::write(dir.join("hello"), "hello\n").unwrap();
    ok(&dir, &["pack", "a.pkg", "--key", "line.seed", "--name", "alpha", "--version", "1.0.0", "--file", "bin/alpha=hello:755"]);
    image(&dir);
    ok(&dir, &["install", "img", "--trust", "line.pub", "a.pkg"]);

    // Revoked: the certificate is no longer taken, the development key stays.
    let said = ok(&dir, &["revoke", "revoked", "--key", "root.seed", "line.pub"]);
    assert!(said.contains("1 key revoked"), "{said}");
    let said = ok(&dir, &["trusted", "--root", "root.pub", "--cert", "line.cert", "--revoked", "revoked", "--trust", "dev.pub"]);
    assert_eq!(said, format!("line.cert not taken: its key is revoked\ntrusted {}\n", id("dev")));
    // A list signed by the intermediate, not a root: no certified key at all.
    ok(&dir, &["revoke", "by-line", "--key", "line.seed"]);
    let said = ok(&dir, &["trusted", "--root", "root.pub", "--cert", "line.cert", "--revoked", "by-line", "--trust", "dev.pub"]);
    assert!(said.starts_with("revoked list not taken (signed by a key not trusted)"), "{said}");
    assert!(said.ends_with(&format!("trusted {}\n", id("dev"))), "{said}");
    // An empty list by the root revokes nothing.
    ok(&dir, &["revoke", "empty", "--key", "root.seed"]);
    assert_eq!(ok(&dir, &["trusted", "--root", "root.pub", "--cert", "line.cert", "--revoked", "empty"]), format!("trusted {}\n", id("line")));
}

/// A kept run disk (J100): its programs were put by make, files of no
/// package's. --adopt takes those over where a package has the file,
/// and nothing else: another package's file, a file where a package has
/// a directory, and files no package names are left as they were.
#[test]
fn a_kept_disk_s_put_programs_are_taken_over_by_their_packages() {
    let dir = scratch("adopt");
    std::fs::write(dir.join("old"), "the program make put\n").unwrap();
    std::fs::write(dir.join("new"), "the program, packaged\n").unwrap();
    std::fs::write(dir.join("mine"), "a user's own\n").unwrap();
    ok(&dir, &["key", "k"]);
    image(&dir);
    {
        let file = std::fs::OpenOptions::new().read(true).write(true).open(dir.join("img")).unwrap();
        let (device, _) = tfstool::device::FileDevice::find(file).unwrap();
        let mut volume = taajfs::volume::Volume::mount(device).unwrap();
        volume.make_directory("bin").unwrap();
        volume.put("bin/ls", &std::fs::read(dir.join("old")).unwrap()).unwrap();
        volume.put("bin/mine", &std::fs::read(dir.join("mine")).unwrap()).unwrap();
        volume.put("share", b"a file where a package has a directory").unwrap();
    }
    ok(&dir, &["pack", "ls.pkg", "--key", "k.seed", "--name", "ls", "--version", "0.1.0", "--file", "bin/ls=new:755"]);
    // Without --adopt, refused as before; nothing written.
    refused(&dir, &["install", "img", "--trust", "k.pub", "ls.pkg"], "bin/ls is there already, and is no package's");
    assert_eq!(get(&dir, "bin/ls").unwrap(), b"the program make put\n");
    // --adopt, anywhere among the words.
    let said = ok(&dir, &["install", "img", "--adopt", "--trust", "k.pub", "ls.pkg"]);
    assert!(said.contains("1 file of no package's taken over: bin/ls"), "{said}");
    assert_eq!(get(&dir, "bin/ls").unwrap(), b"the program, packaged\n");
    assert_eq!(get(&dir, "bin/mine").unwrap(), b"a user's own\n", "a file no package names is left");
    assert_eq!(ok(&dir, &["installed", "img"]), "ls 0.1.0\n");
    // The next run: its own package's now, replaced with no word of taking over.
    let said = ok(&dir, &["install", "img", "--trust", "k.pub", "--adopt", "ls.pkg"]);
    assert!(!said.contains("taken over"), "{said}");
    // Never another package's file, nor a file where a package has a directory.
    ok(&dir, &["pack", "other.pkg", "--key", "k.seed", "--name", "other", "--version", "0.1.0", "--file", "bin/ls=old:755"]);
    refused(&dir, &["install", "img", "--trust", "k.pub", "--adopt", "other.pkg"], "bin/ls is ls's, not other's");
    ok(&dir, &["pack", "dir.pkg", "--key", "k.seed", "--name", "dirs", "--version", "0.1.0", "--file", "share/x=new"]);
    refused(&dir, &["install", "img", "--trust", "k.pub", "--adopt", "dir.pkg"], "share is a file there; dirs has a directory");
    assert_eq!(get(&dir, "bin/ls").unwrap(), b"the program, packaged\n");
}
