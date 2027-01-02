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

/// How many devices of `kind` the device table drives (devices/drivers.table's
/// `kind` line, which init's build reads): the places a file of places has.
fn table_most(kind: &str) -> usize {
    let table = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../devices/drivers.table")).expect("devices/drivers.table");
    table
        .lines()
        .find_map(|line| match line.split('#').next().unwrap_or("").split_whitespace().collect::<Vec<_>>()[..] {
            ["kind", name, most] if name == kind => most.parse().ok(),
            _ => None,
        })
        .unwrap_or_else(|| panic!("drivers.table has no kind {kind}"))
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
    // A file of places (K76 step 2) as init reads it for each place the
    // device table has: every one must be read.
    for (file, text) in services::FILES {
        let places = servicefile::places(file, text, table_most).unwrap_or_else(|error| panic!("user/services/{file}.service, line {}: {}", error.line, error.what));
        for (name, text) in places {
            if let Err(error) = servicefile::service(&name, &text) {
                panic!("user/services/{file}.service as {name}, line {}: {}", error.line, error.what);
            }
        }
    }
    assert!(!services::CONF.is_empty(), "user/services/init.conf is empty");
}

#[test]
fn every_handle_granted_or_served_is_one_init_makes() {
    // init makes each named handle itself (user/src/bin/init.rs: a
    // `keeper.pair`, then its ends in the `named` table); a service file
    // that grants or serves a name init has not made is "not started" at
    // boot - mdns-1's first review found net.service granting net.mdns.in
    // before init made it, which would have left the machine without its
    // network. A file of places (`$n`) has its names made by init from
    // the place, so only the other files are checked.
    let init = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../user/src/bin/init.rs")).expect("user/src/bin/init.rs");
    for (file, text) in services::FILES.iter().filter(|(_, text)| !text.contains("$n")) {
        for (name, text) in servicefile::places(file, text, table_most).expect("read above") {
            let service = servicefile::service(&name, &text).expect("read above");
            let handles = service.grants.iter().map(|grant| grant.handle).chain(service.serves.iter().map(|serve| serve.handle));
            // "names", "hold" and "crashes" are made for each service as
            // it starts (init.rs's `handle`); usbaudio.link in the table of
            // USB places.
            let per_service = ["names", "hold", "crashes", "usbaudio.link"];
            for handle in handles.filter(|handle| !handle.contains('$') && !handle.chars().any(|c| c.is_ascii_digit()) && !per_service.contains(handle)) {
                // In `named`'s form - a name made but not in the table is
                // no handle a service can be given (review 2, finding 4).
                assert!(init.contains(&format!("(\"{handle}\", ")), "user/services/{file}.service grants or serves {handle}, which init.rs's `named` table does not have");
            }
        }
    }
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
        // logd's console, which must outlive it at a power off: a swapped
        // heap stops a service before swapd (usb-hotplug-fix-1).
        "vconsole",
    ];
    for name in services {
        let (_, text) = services::FILES.iter().find(|(file, _)| *file == name).unwrap_or_else(|| panic!("no {name}.service"));
        let text = servicefile::expand(text, 1, table_most).unwrap_or_else(|error| panic!("{name}.service: {error:?}"));
        let service = servicefile::service(name, &text).unwrap_or_else(|error| panic!("{name}.service: {error:?}"));
        assert!(!service.swap, "{name}.service must say `swap no` (K292)");
    }
    for name in ["install", "installer", "keyring", "mkvol", "ssh", "tfscrypt"] {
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
        // A file of places (K76 step 2) read as its first place's, as
        // what_must_not_swap_says_so reads it (stack-night-2).
        let text = servicefile::expand(text, 1, table_most).unwrap_or_else(|error| panic!("{name}.service: {error:?}"));
        let service = servicefile::service(name, &text).unwrap_or_else(|error| panic!("{name}.service: {error:?}"));
        assert!(service.grants.iter().all(|grant| grant.handle != servicefile::JIT_NAME), "{name}.service is granted jit");
        assert!(!service.uses.contains(&servicefile::JIT_NAME) || *name == "shell", "{name}.service uses jit: only the shell, which gives it on");
    }
}

/// Who may load unsigned code (k261-macros-2, the user's option A for
/// Rust proc-macros): the programs whose manifest says `uses build-code`
/// - rustc, which loads the proc-macros cargo has just built - those
/// that carry it to hand on
/// (cargo; k261-cargo-1 - imaged64-test's carrier runs as /bin/cargo,
/// k261-cargo-2, so no test program's manifest carries it) - and no
/// service: imaged serves it, init alone holds it and hands it to rustc
/// (k261-cargo-2), and the shell holds its carried name. Adding a program
/// here is a choice made in this list, not by accident.
#[test]
fn who_may_load_unsigned_code_says_so() {
    let mut code: Vec<&str> = manifests::FILES.iter().filter(|(_, text)| servicefile::uses_build_code(text)).map(|(name, _)| *name).collect();
    code.sort_unstable();
    assert_eq!(code, ["rustc"], "the manifests that say `uses build-code` (k261-cargo-2, second review: codeload's is gone - no test program's manifest in every shell holds it)");
    // Carried (k261-cargo-1, the user's choice): cargo alone, which hands
    // it to the signed rustc alone.
    let carried: Vec<&str> = manifests::FILES.iter().filter(|(_, text)| servicefile::carries_build_code(text)).map(|(name, _)| *name).collect();
    assert_eq!(carried, ["cargo"], "the manifests that say `carries build-code`");
    for (name, text) in manifests::FILES {
        let names = servicefile::manifest(text).unwrap_or_default();
        assert!(
            names.iter().all(|&(given, from)| !(given.starts_with(servicefile::CARRIED_PREFIX) || from.starts_with(servicefile::CARRIED_PREFIX)) || (given, from) == (servicefile::CARRIED_BUILD_CODE, servicefile::CARRIED_BUILD_CODE)),
            "{name}.manifest has a carried name other than by `carries build-code`"
        );
    }
    for (name, text) in services::FILES {
        // A file of places (K76 step 2) read as its first place's, as
        // what_must_not_swap_says_so reads it (stack-night-2).
        let text = servicefile::expand(text, 1, table_most).unwrap_or_else(|error| panic!("{name}.service: {error:?}"));
        let service = servicefile::service(name, &text).unwrap_or_else(|error| panic!("{name}.service: {error:?}"));
        assert!(service.grants.iter().all(|grant| grant.handle != "build-code.out"), "{name}.service is granted build-code's sending end");
        assert!(service.grants.iter().all(|grant| grant.handle != "build-code.in") || *name == "imaged", "{name}.service is granted build-code's requests: only imaged");
        // Nor serves it (k261-cargo-2's second review): init alone holds
        // build-code.out, and the registry has no build-code to find.
        assert!(service.serves.iter().all(|serve| serve.name != servicefile::BUILD_CODE_NAME && serve.handle != "build-code.out"), "{name}.service serves build-code: init alone holds it");
        // k261-cargo-2, the second review's design: build-code is no
        // namespace's - init hands it to rustc as a startup handle - so
        // no service uses it, the shell included.
        assert!(!service.uses.contains(&servicefile::BUILD_CODE_NAME), "{name}.service uses build-code: no namespace holds it");
        // And what carried.build-code means, init's carry.requests: served
        // by init alone (init.conf), granted to no service.
        assert!(service.grants.iter().all(|grant| grant.handle != "carry.requests"), "{name}.service is granted init's carry.requests");
        assert!(service.serves.iter().all(|serve| serve.name != "build-code.carry" && serve.handle != "carry.requests"), "{name}.service serves build-code.carry: only init");
        // k261-cargo-2: the carried name too - init makes it in the
        // shell's namespace alone, which gives it to cargo as itself.
        assert_eq!(service.uses.contains(&servicefile::CARRIED_BUILD_CODE), *name == "shell", "{name}.service: only the shell uses carried.build-code, and it does");
        assert!(service.uses.iter().all(|used| !used.starts_with(servicefile::CARRIED_PREFIX) || *used == servicefile::CARRIED_BUILD_CODE), "{name}.service uses a carried name other than carried.build-code");
    }
}

/// Every name init may register fits the registry's table at once
/// (usb-hotplug-fix-1): the names the service files serve, each of their
/// places (K76 step 2), and init.conf's - whatever facts hold, so each
/// name counted once however many lines may serve it - and the two names
/// of each stick usbstorage may name (K78). One over, and the registry
/// drops the last registered ("a registration was dropped"): on
/// stack-night-2 the 63 names at boot left a hot-plugged stick its
/// `usb.disk` and no `usb.disk.look`, withdrawn later "and was not
/// registered".
#[test]
fn every_name_fits_the_registry() {
    let mut names: Vec<String> = Vec::new();
    for (file, text) in services::FILES {
        let places = servicefile::places(file, text, table_most).unwrap_or_else(|error| panic!("user/services/{file}.service, line {}: {}", error.line, error.what));
        for (name, text) in places {
            let service = servicefile::service(&name, &text).unwrap_or_else(|error| panic!("user/services/{file}.service as {name}, line {}: {}", error.line, error.what));
            names.extend(service.serves.iter().map(|serve| serve.name.to_string()));
        }
    }
    let init = servicefile::init(services::CONF).unwrap_or_else(|error| panic!("user/services/init.conf, line {}: {}", error.line, error.what));
    names.extend(init.serves.iter().map(|serve| serve.name.to_string()));
    for n in 0..usb::disks::NAMES {
        names.push(usb::disks::name(n).to_string());
        names.push(usb::disks::look_name(n).to_string());
    }
    names.sort_unstable();
    names.dedup();
    assert!(names.len() <= registry::SERVICES_MAX, "{} names may be registered at once, and the registry holds {}: {names:?}", names.len(), registry::SERVICES_MAX);
}

/// The order a shutdown stops the services in (stop-order-1), from the
/// real files and init.conf, as init works it out (servicefile::stop).
/// logd-stop-1: logd is stopped late - after every service whose last
/// lines matter - and before what it writes the log through: vconsole,
/// the virtio console (stopped before logd since k286-2, it took nothing
/// more, and logd's last lines reached neither the host's log nor COM1),
/// and fs and the disk under it. What is stopped after logd is listed
/// here: a service added to it is a choice made in this list.
#[test]
fn logd_is_stopped_late_and_before_what_it_writes_through() {
    let init = servicefile::init(services::CONF).expect("init.conf");
    let started = init.order(|_| true);
    let texts: Vec<(&str, String)> = started
        .iter()
        .map(|name| {
            let (_, text) = services::FILES.iter().find(|(file, _)| file == name).unwrap_or_else(|| panic!("init.conf starts {name}, and there is no {name}.service"));
            (*name, servicefile::expand(text, 1, table_most).unwrap_or_else(|error| panic!("{name}.service: {error:?}")))
        })
        .collect();
    let files: Vec<servicefile::Service> = texts.iter().map(|(name, text)| servicefile::service(name, text).unwrap_or_else(|error| panic!("{name}.service: {error:?}"))).collect();
    // As init gives the registry's channel: a `uses` line, or a heap
    // that may be swapped.
    let has_names = |service: &servicefile::Service| !service.uses.is_empty() || service.swap;
    let order = servicefile::stop::stop_order(files.len(), |a, b| servicefile::stop::uses_names_of(&files[a], has_names(&files[a]), &files[b]));
    let names: Vec<&str> = order.iter().map(|&n| started[n]).collect();
    let at = |name: &str| names.iter().position(|n| *n == name).unwrap_or_else(|| panic!("{name} is not stopped ({names:?})"));
    for after in ["vconsole", "fs", "disk", "registry"] {
        assert!(at("logd") < at(after), "logd must be stopped before {after}: {names:?}");
    }
    // power stays (it switches off), and is not stopped at all.
    let after_logd: Vec<&str> = names[at("logd") + 1..].iter().copied().filter(|name| *name != "power").collect();
    assert_eq!(after_logd, ["vconsole", "fs", "usbstorage", "usb", "disk", "registry"], "what is stopped after logd: {names:?}");
}
