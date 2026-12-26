//! user/'s service files and manifests, read as init and the shell will
//! read them, and their lists checked against their directories
//! (buildrs-1). `make user-files-check` runs this before every build of
//! user/ (user64, user-aarch64, user-riscv64), so a file init or the shell
//! would refuse stops the build, not the boot - as user/build.rs did until
//! buildrs-1, when the build script went (cargo hashes the builder's name
//! into a build script's crate: the buildrs-1 journal entry).
//!
//! The lists are user/services/list.rs and user/manifests/list.rs, which
//! init and the shell include; they are included here the same way.

use std::path::Path;

mod services {
    include!("../../user/services/list.rs");
    pub const FILES: &[(&str, &str)] = SERVICE_FILES;
    pub const CONF: &str = INIT_CONF;
}

mod manifests {
    include!("../../user/manifests/list.rs");
    pub const FILES: &[(&str, &str)] = MANIFESTS;
}

/// The names of `directory`'s files ending in `.suffix`, without it, in
/// byte order (as the build script listed them).
fn names(directory: &str, suffix: &str) -> Vec<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(directory);
    let mut names: Vec<String> = std::fs::read_dir(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        .map(|entry| entry.expect("a file").file_name().into_string().expect("a UTF-8 name"))
        .filter_map(|name| name.strip_suffix(suffix).map(str::to_string))
        .collect();
    names.sort();
    names
}

/// The list holds every file of the directory, in order, and nothing else.
fn same_names(list: &[(&str, &str)], directory: &str, suffix: &str) {
    let listed: Vec<&str> = list.iter().map(|(name, _)| *name).collect();
    let found = names(directory, suffix);
    for name in &found {
        assert!(listed.contains(&name.as_str()), "{directory}/{name}{suffix} is not in {directory}/list.rs: add it there");
    }
    for name in &listed {
        assert!(found.iter().any(|found| found == name), "{directory}/list.rs names {name}, and there is no {directory}/{name}{suffix}");
    }
    assert_eq!(listed, found, "{directory}/list.rs is not in byte order of the names");
}

#[test]
fn every_service_file_is_listed() {
    same_names(services::FILES, "user/services", ".service");
}

#[test]
fn every_manifest_is_listed() {
    same_names(manifests::FILES, "user/manifests", ".manifest");
}

#[test]
fn init_reads_every_service_file() {
    for (name, text) in services::FILES {
        if let Err(error) = servicefile::service(name, text) {
            panic!("user/services/{name}.service, line {}: {}", error.line, error.what);
        }
    }
    assert!(!services::CONF.is_empty(), "user/services/init.conf is empty");
}

#[test]
fn the_shell_reads_every_manifest() {
    // A manifest the shell cannot read gives its program nothing,
    // silently: keycheck's first, with two names on one `uses` line (K182).
    for (name, text) in manifests::FILES {
        if let Err(error) = servicefile::manifest(text) {
            panic!("user/manifests/{name}.manifest, line {}: {}", error.line, error.what);
        }
    }
}

/// What must never be swapped says so (K292, the M5 review): the services
/// on swap's own path - swapd writes through fs to the disk, through usb
/// and usbstorage when the disk is a stick, keyd and tpmd unlock it, and
/// those whose heaps are never swapped wait on auditd and settingsd - and
/// every service and program that holds keys or passphrases, which in swap
/// would outlive the boot's key in a hibernate image (keyd's reason).
/// Dropping a line here is a choice to make in this list, not by accident.
#[test]
fn what_must_not_swap_says_so() {
    let services = [
        "auditd", "disk", "fs", "keyd", "logd", "logind", "memd", "mnt", "power", "registry", "settingsd", "sshd", "swapd", "tpmd", "usb", "usbstorage",
    ];
    for name in services {
        let (_, text) = services::FILES.iter().find(|(file, _)| *file == name).unwrap_or_else(|| panic!("no {name}.service"));
        let service = servicefile::service(name, text).unwrap_or_else(|error| panic!("{name}.service: {error:?}"));
        assert!(!service.swap, "{name}.service must say `swap no` (K292)");
    }
    for name in ["keyring", "mkvol", "ssh", "tfscrypt"] {
        let (_, text) = manifests::FILES.iter().find(|(file, _)| *file == name).unwrap_or_else(|| panic!("no {name}.manifest"));
        assert!(!servicefile::swaps(text), "{name}.manifest must say `swap no` (K292)");
    }
}

/// Who may make code at run time (jit-1, the user's option A): the
/// programs whose manifest says `uses jit`, and no service - the jit
/// handle goes to programs through the shell only. Adding a program here
/// is a choice made in this list, not by accident.
#[test]
fn who_may_make_code_says_so() {
    let mut jit: Vec<&str> = manifests::FILES.iter().filter(|(_, text)| servicefile::uses_jit(text)).map(|(name, _)| *name).collect();
    jit.sort_unstable();
    // glspin, llvmjit and vkspin (k230-llvmpipe-1): llvmpipe, LLVM's JIT
    // and lavapipe.
    assert_eq!(jit, ["glspin", "jitcheck", "llvmjit", "vkspin"], "the manifests that say `uses jit`");
    for (name, text) in services::FILES {
        let service = servicefile::service(name, text).unwrap_or_else(|error| panic!("{name}.service: {error:?}"));
        assert!(service.grants.iter().all(|grant| grant.handle != servicefile::JIT_NAME), "{name}.service is granted jit");
        assert!(!service.uses.contains(&servicefile::JIT_NAME) || *name == "shell", "{name}.service uses jit: only the shell, which gives it on");
    }
}
