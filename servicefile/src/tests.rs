extern crate std;

use super::*;
use alloc::string::String;
use alloc::vec;
use std::fs;

/// How many devices of `kind` the device table drives: its `kind` line in
/// devices/drivers.table, which init's build reads (devices::TABLE).
pub(crate) fn table_most(kind: &str) -> usize {
    let table = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../devices/drivers.table")).unwrap();
    table
        .lines()
        .find_map(|line| match line.split('#').next().unwrap_or("").split_whitespace().collect::<std::vec::Vec<_>>()[..] {
            ["kind", name, most] if name == kind => most.parse().ok(),
            _ => None,
        })
        .unwrap_or_else(|| panic!("drivers.table has no kind {kind}"))
}

fn fails(text: &str) -> Error {
    service("x", text).expect_err(text)
}

#[test]
fn a_file_with_nothing_in_it_runs_its_own_program_with_nothing() {
    let read = service("dev", "# nothing\n\n   \n").unwrap();
    assert_eq!(read.program, "dev");
    assert!(read.grants.is_empty() && read.when.is_empty() && read.watches.is_empty());
    assert_eq!((read.restarts, read.restart_window, read.priority, read.stays), (5, 30, Priority::Default, false));
    assert!(read.runs(|_| false));
}

#[test]
fn every_line_is_read() {
    let text = "\
program $disk      # which one, init knows
when disk
unless recovery
grant disk.device none
grant disk.in receive
grant screen send delegable
grant screen.text read write if screen-text
grant names send
uses disk nic
uses net
serves disk disk.out send
serves keys keys.in receive unless serial-terminal
watch disk.look.out block-info 200
watch usb.ping.tx ping 150 unless usb-disk
priority watched
restart 3 in 10
finish shut-down disk.out
finish between-requests files.look.out if usb-disk
stop never
";
    let read = service("disk", text).unwrap();
    assert_eq!(read.program, "$disk");
    assert_eq!(read.when, vec![Condition { fact: "disk", holds: true }, Condition { fact: "recovery", holds: false }]);
    assert_eq!(read.grants.len(), 5);
    assert_eq!(read.grants[0], Grant { handle: "disk.device", rights: 0, only: None });
    assert_eq!(read.grants[1].rights, RECEIVE);
    assert_eq!(read.grants[2].rights, SEND | DELEGABLE);
    assert_eq!(read.grants[3], Grant { handle: "screen.text", rights: READ | WRITE, only: Some(Condition { fact: "screen-text", holds: true }) });
    assert_eq!(read.uses, vec!["disk", "nic", "net"]);
    assert_eq!(read.serves[1], Serve { name: "keys", handle: "keys.in", rights: RECEIVE, only: Some(Condition { fact: "serial-terminal", holds: false }) });
    assert_eq!(read.watches[0], Watch { handle: "disk.look.out", ping: Ping::BlockInfo, patience: 200, only: None });
    assert_eq!(read.watches[1].ping, Ping::Ping);
    assert_eq!((read.priority, read.restarts, read.restart_window, read.stays), (Priority::Watched, 3, 10, true));
    // stop-1: the grace before SIGKILL, said or not.
    assert_eq!(read.stop_grace, STOP_GRACE_DEFAULT);
    assert_eq!(service("x", "stop after 0\n").unwrap().stop_grace, 0);
    assert_eq!(service("x", "stop after 10\n").unwrap().stop_grace, 10);
    assert_eq!(read.finish[0], FinishStep { finish: Finish::ShutDown("disk.out"), only: None });
    assert_eq!(read.finish[1].finish, Finish::BetweenRequests("files.look.out"));

    // What counts depends on what holds.
    let disk = |fact: &str| fact == "disk";
    assert!(read.runs(disk));
    assert!(!read.runs(|fact| fact == "disk" || fact == "recovery"));
    assert_eq!(read.granted(disk).count(), 4);
    assert_eq!(read.granted(|fact| fact == "screen-text").count(), 5);
    assert_eq!(read.watch(disk).map(|watch| watch.ping), Some(Ping::BlockInfo));
    assert!(counts(None, |_| false));
}

#[test]
fn a_when_of_several_facts_holds_if_any_does() {
    // net-usb-1: a network card, or a USB bus that may have an adapter;
    // and, on a line of its own, every such line still must hold.
    let read = service("net", "when card usb\nunless recovery\nwhen disk framebuffer").unwrap();
    assert_eq!(read.when_any, vec![vec!["card", "usb"], vec!["disk", "framebuffer"]]);
    assert_eq!(read.when, vec![Condition { fact: "recovery", holds: false }]);
    let with = |facts: &'static [&'static str]| move |fact: &str| facts.contains(&fact);
    assert!(read.runs(with(&["card", "disk"])));
    assert!(read.runs(with(&["usb", "framebuffer"])));
    assert!(read.runs(with(&["card", "usb", "disk"])));
    assert!(!read.runs(with(&["disk"])), "neither card nor usb");
    assert!(!read.runs(with(&["card"])), "the second line: neither disk nor framebuffer");
    assert!(!read.runs(with(&["card", "disk", "recovery"])), "unless still counts");
    // One fact is a `when` as it always was.
    let one = service("x", "when card").unwrap();
    assert!(one.when_any.is_empty() && one.when == vec![Condition { fact: "card", holds: true }]);
}

#[test]
fn every_ping_and_priority_is_known() {
    for (word, ping) in [("ping", Ping::Ping), ("block-info", Ping::BlockInfo), ("nic-info", Ping::NicInfo), ("net-info", Ping::NetInfo), ("files-access", Ping::FilesAccess), ("names-list", Ping::NamesList)] {
        let text = std::format!("watch a {word} 1");
        let read = service("x", &text).unwrap();
        assert_eq!(read.watches[0].ping, ping);
    }
    assert_eq!(service("x", "priority interactive").unwrap().priority, Priority::Interactive);
}

#[test]
fn the_power_right_is_a_word() {
    // idle-states-1 (K157): power.service's grant of "system.power".
    let read = service("power", "grant system.power power\ngrant system debug power\n").unwrap();
    assert_eq!(read.grants[0], Grant { handle: "system.power", rights: POWER, only: None });
    assert_eq!(read.grants[1].rights, DEBUG | POWER);
    assert_eq!(fails("grant system powr").what, "no such right");
}

#[test]
fn what_is_wrong_is_said_with_its_line() {
    for (text, line, what) in [
        ("grant a send\nfrobnicate", 2, "not a line a service file has"),
        ("program a\nprogram b", 2, "a second program"),
        ("program", 1, "program NAME"),
        ("when nonsense", 1, "no such fact"),
        ("when", 1, "when FACT..., or unless FACT"),
        ("when card raining", 1, "no such fact"),
        ("unless card usb", 1, "when FACT..., or unless FACT"),
        ("grant a", 1, "no rights"),
        ("grant a sned", 1, "no such right"),
        ("grant", 1, "grant HANDLE RIGHTS..."),
        ("grant a send if", 1, "a condition with no fact"),
        ("grant a send if raining", 1, "no such fact"),
        ("uses", 1, "uses NAME..."),
        ("serves a", 1, "serves NAME HANDLE RIGHTS..."),
        ("watch a ping", 1, "watch HANDLE PING PATIENCE"),
        ("watch a shout 10", 1, "no such ping"),
        ("watch a ping soon", 1, "not a number"),
        ("priority high", 1, "priority interactive, or priority watched"),
        ("restart 5 per 30", 1, "restart N in SECONDS"),
        ("restart 0 in 30", 1, "restarts: 1 to 8"),
        ("restart 9 in 30", 1, "restarts: 1 to 8"),
        ("finish politely a", 1, "finish between-requests HANDLE, or finish shut-down HANDLE"),
        ("stop soon", 1, "stop never, or stop after SECONDS"),
        ("stop after 31", 1, "stop after: 0 to 30 seconds"),
        ("stop after soon", 1, "not a number"),
        ("uses disk", 0, "uses names, but is not granted its names channel"),
    ] {
        assert_eq!(fails(text), Error { line, what }, "{text}");
    }
    let seventeen: String = (0..17).map(|n| std::format!("grant h{n} send\n")).collect();
    assert_eq!(fails(&seventeen).what, "more than 16 grants");
    let sixteen: String = (0..16).map(|n| std::format!("grant h{n} send\n")).collect();
    assert_eq!(service("x", &sixteen).map(|s| s.grants.len()).ok(), Some(16), "16 grants fit");
}

/// `start when-asked` (sshd-4): a service init knows but starts only when
/// asked; anything else after `start` is refused.
#[test]
fn a_service_may_wait_to_be_asked() {
    let read = service("sshd", "grant names send\nuses net login.remote\nstart when-asked\n").unwrap();
    assert!(read.when_asked);
    assert!(!service("net", "grant names send\nuses nic\n").unwrap().when_asked);
    assert_eq!(service("x", "start").unwrap_err(), Error { line: 1, what: "start when-asked" });
    assert_eq!(service("x", "start at-boot").unwrap_err(), Error { line: 1, what: "start when-asked" });
    assert_eq!(service("x", "stop never\nstart when-asked").unwrap_err(), Error { line: 0, what: "stop never and start when-asked" });
}

/// `session` (j102-pkg-1): a console session, whose ends are its user's;
/// nothing after the word.
#[test]
fn a_service_may_be_a_console_session() {
    assert!(service("shell", "grant names send\nsession\n").unwrap().session);
    assert!(!service("net", "grant names send\nuses nic\n").unwrap().session);
    assert_eq!(service("x", "session yes").unwrap_err(), Error { line: 1, what: "session, alone" });
    assert_eq!(service("x", "session\nsession extra").unwrap_err(), Error { line: 2, what: "session, alone" });
}

#[test]
fn init_conf_says_the_order_and_its_own_names() {
    let read = init("start a\nstart b if usb\nstart c\nstart b\n# b once\nserves init requests send receive\n").unwrap();
    assert_eq!(read.order(|_| false), vec!["a", "c", "b"]);
    assert_eq!(read.order(|fact| fact == "usb"), vec!["a", "b", "c"]);
    assert_eq!(read.serves[0], Serve { name: "init", handle: "requests", rights: SEND | RECEIVE, only: None });
    assert_eq!(init("start").unwrap_err(), Error { line: 1, what: "start NAME" });
    assert_eq!(init("start a if").unwrap_err().what, "a condition with no fact");
    assert_eq!(init("serves x").unwrap_err().what, "serves NAME HANDLE RIGHTS...");
    assert_eq!(init("grant a send").unwrap_err().what, "not a line init.conf has");
}

/// The files init is built with: every one read without a fault, every
/// service in the start order has a file, and every file is started.
#[test]
fn the_files_init_is_built_with_are_right() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../user/services");
    let conf = fs::read_to_string(std::format!("{dir}/init.conf")).unwrap();
    let conf = init(&conf).expect("init.conf");
    // Each file's services as init reads them: a file of places once
    // per place (K76 step 2), as many as the device table drives.
    let mut files = std::vec::Vec::new();
    let mut names = std::vec::Vec::new();
    let mut texts = std::vec::Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "service") {
            let file = String::from(path.file_stem().unwrap().to_str().unwrap());
            let text = fs::read_to_string(&path).unwrap();
            for (name, text) in places(&file, &text, table_most).unwrap_or_else(|error| panic!("{file}.service: {error:?}")) {
                names.push(name);
                texts.push(text);
            }
            files.push(file);
        }
    }
    let mut all_names = std::vec::Vec::new();
    for (name, text) in names.iter().zip(&texts) {
        let read = service(name, text).unwrap_or_else(|error| panic!("{name}.service: {error:?}"));
        let file = if read.place.is_some() { name.trim_end_matches(|c: char| c.is_ascii_digit()) } else { name.as_str() };
        assert!(conf.start.iter().any(|(start, _)| *start == file), "{file} is never started");
        for serve in &read.serves {
            all_names.push(serve.name);
        }
        for &grant in &read.grants {
            // Only the shell's screen and the files - the disk's, /tmp's,
            // /mnt's, /dev's, /proc's and /system's - can be copied and
            // passed on.
            if grant.rights & DELEGABLE != 0 {
                assert!(
                    ["screen", "files.out", "files.look.out", "tmp.out", "tmp.look.out", "mnt.out", "mnt.look.out", "dev.out", "proc.out", "packages.out"]
                        .contains(&grant.handle),
                    "{name}: {} must not be delegable",
                    grant.handle
                );
            }
        }
    }
    for (start, _) in &conf.start {
        assert!(files.iter().any(|file| file == start), "init.conf starts {start}, which has no file");
    }
    // The machine's sshd (sshd-4) faces the network: its names are the
    // network's narrow net.ssh (port 22, never net.admin), logind's, and
    // keyd's narrow keyring.host (sshd-k7: the host key signs, never
    // keyring.admin) - nothing that starts or reads anything; it starts
    // only when an administrator asks; and nobody else is given
    // login.remote, net.ssh or keyring.host.
    let sshd = names.iter().position(|name| name == "sshd").expect("sshd.service");
    let sshd = service("sshd", &texts[sshd]).unwrap();
    assert_eq!(sshd.uses, vec!["net.ssh", "login.remote", "keyring.host"]);
    assert!(sshd.when_asked, "the machine's sshd must not listen until asked");
    for (name, text) in names.iter().zip(&texts) {
        let read = service(name, text).unwrap();
        for only_sshd in ["login.remote", "net.ssh"] {
            assert!(*name == "sshd" || !read.uses.contains(&only_sshd), "{name} uses {only_sshd}: only sshd may");
        }
        // keyring.host: sshd, and the machine's shell for keycheck's checks
        // (keycheck-host-1). The shell holds keyring.admin, which opens every
        // kept key, so it gains nothing; a user's or SSH session is never
        // given it (taaj::session::ADMIN_ONLY, from settings-guard-1 up).
        assert!(
            ["sshd", "shell"].contains(&name.as_str()) || !read.uses.contains(&"keyring.host"),
            "{name} uses keyring.host: only sshd and the machine's shell may"
        );
        assert!(*name == "sshd" || !read.when_asked, "{name} is started only when asked: say why here first");
        // `session` (j102-pkg-1): the machine's shell alone - a service
        // marked so can end in an update's grace without the start
        // failing, so none but a console session may say it.
        assert_eq!(read.session, *name == "shell", "{name}: only the machine's shell is a console session");
        // keyring.bluetooth (bt-keyring-1): btd's alone - the bond table's
        // sealing key - and its receiving end keyd's alone. btd never has
        // keyring.admin, nor any other keyring channel.
        assert!(*name == "btd" || !read.uses.contains(&"keyring.bluetooth"), "{name} uses keyring.bluetooth: only btd may");
        assert!(
            read.grants.iter().all(|grant| !grant.handle.starts_with("keyring.bluetooth") || (*name == "keyd" && grant.handle == "keyring.bluetooth.in")),
            "{name} is granted a keyring.bluetooth handle: only keyd, its receiving end"
        );
        // keyring.kernels (j102-reseal-1): the machine's shell's, for
        // `kernels`, and its receiving end keyd's alone.
        assert!(*name == "shell" || !read.uses.contains(&"keyring.kernels"), "{name} uses keyring.kernels: only the machine's shell may");
        assert!(
            read.grants.iter().all(|grant| !grant.handle.starts_with("keyring.kernels") || (*name == "keyd" && grant.handle == "keyring.kernels.in")),
            "{name} is granted a keyring.kernels handle: only keyd, its receiving end"
        );
        if *name == "btd" {
            assert_eq!(read.uses, vec!["files", "keyring.bluetooth"], "btd's names");
            assert!(read.grants.iter().all(|grant| !grant.handle.starts_with("keyring")), "btd is granted a keyring handle");
        }
        // keyring.wifi (k218-wifi-1): wlan's alone, the same way - the
        // kept networks' sealing key - and its receiving end keyd's.
        assert!(*name == "wlan" || !read.uses.contains(&"keyring.wifi"), "{name} uses keyring.wifi: only wlan may");
        assert!(
            read.grants.iter().all(|grant| !grant.handle.starts_with("keyring.wifi") || (*name == "keyd" && grant.handle == "keyring.wifi.in")),
            "{name} is granted a keyring.wifi handle: only keyd, its receiving end"
        );
        if *name == "wlan" {
            assert_eq!(read.uses, vec!["files", "keyring.wifi"], "wlan's names");
            assert!(read.grants.iter().all(|grant| !grant.handle.starts_with("keyring")), "wlan is granted a keyring handle");
            // Its names at handle 2, where wlan looks.
            assert_eq!(read.grants.iter().position(|grant| grant.handle == "names"), Some(2), "wlan looks for its names at handle 2");
        }
    }
    // The platform devices (the review of platform-dev-1): the kernel's
    // platform handle is power's alone; the channels init passes their
    // requests on are the gpio driver's and i2chid's alone, each its own;
    // nobody is given their receiving ends, and no name in the registry
    // reaches them - the shell, which holds power.watch, among nobody.
    for (name, text) in names.iter().zip(&texts) {
        let read = service(name, text).unwrap();
        for grant in &read.grants {
            let owner = match grant.handle {
                "platform" => Some("power"),
                "platform.gpio.out" => Some("gpio"),
                "platform.i2c.out" => Some("i2chid"),
                handle if handle.starts_with("platform") => None,
                _ => continue,
            };
            assert_eq!(owner, Some(name.as_str()), "{name} is granted {}: only {owner:?} may be", grant.handle);
        }
        for serve in &read.serves {
            assert!(!serve.name.starts_with("platform") && serve.name != "power.platform", "{name} serves {}", serve.name);
        }
        assert!(read.uses.iter().all(|used| !used.starts_with("platform") && *used != "power.platform"), "{name} uses a platform name");
        // gpio.pins (WATCH of any controller's pin, "*"): i2chid's alone.
        assert!(*name == "i2chid" || !read.uses.contains(&"gpio.pins"), "{name} uses gpio.pins: only i2chid may");
    }
    let granted = |file: &str, handle: &str| {
        let at = names.iter().position(|name| name == file).unwrap_or_else(|| panic!("{file}.service"));
        service(file, &texts[at]).unwrap().grants.iter().any(|grant| grant.handle == handle)
    };
    assert!(granted("gpio", "platform.gpio.out") && granted("i2chid", "platform.i2c.out") && granted("power", "platform"));
    for handle in ["platform", "platform.gpio.out", "platform.i2c.out", "platform.gpio.in", "platform.i2c.in"] {
        assert!(!granted("shell", handle), "the shell is granted {handle}");
    }
    // The kernel's clean-pages handle (clean-pager-1): fs's, mnt's and
    // packages' alone, each at the startup handle its program reads; no
    // name serves or reaches it.
    for (name, text) in names.iter().zip(&texts) {
        let read = service(name, text).unwrap();
        let at = read.grants.iter().position(|grant| grant.handle == "clean-pages");
        let wanted = match name.as_str() {
            "fs" => Some(7),
            "mnt" => Some(6),
            "packages" => Some(4),
            _ => None,
        };
        assert_eq!(at, wanted, "{name} is granted clean-pages at {at:?}: only fs (7), mnt (6) and packages (4)");
        if let Some(at) = at {
            // Its last grant, after none that may be left out: no other
            // startup handle moves with it, nor it with them.
            assert_eq!(read.grants[at].only, Some(Condition { fact: "clean-pages", holds: true }), "{name}'s clean-pages grant is not `if clean-pages`");
            assert_eq!(at, read.grants.len() - 1, "{name}'s clean-pages is not its last grant");
            assert!(read.grants[..at].iter().all(|grant| grant.only.is_none()), "{name}: a grant before clean-pages may be left out");
        }
        assert!(read.serves.iter().all(|serve| serve.handle != "clean-pages" && serve.name != "clean-pages"), "{name} serves clean-pages");
        assert!(!read.uses.contains(&"clean-pages"), "{name} uses clean-pages");
    }
    // Nor init.conf, whose `serves` lines put init's own handles in the
    // registry (jit's way): the clean-pages handle is never one of them.
    assert!(conf.serves.iter().all(|serve| serve.handle != "clean-pages" && serve.name != "clean-pages"), "init.conf serves clean-pages");
    // The cpu-power handle (K157, k157-cpu-power-1): cpupower's alone, at
    // its startup handle 0; nobody serves it or uses it, so no program the
    // shell starts can be given it.
    for (name, text) in names.iter().zip(&texts) {
        let read = service(name, text).unwrap();
        for grant in read.grants.iter().filter(|grant| grant.handle == "cpu-power") {
            assert_eq!(name, "cpupower", "{name} is granted {}: only cpupower may be", grant.handle);
        }
        assert!(read.serves.iter().all(|serve| serve.name != "cpu-power"), "{name} serves cpu-power");
        assert!(!read.uses.contains(&"cpu-power"), "{name} uses cpu-power");
    }
    let cpupower = names.iter().position(|name| name == "cpupower").expect("cpupower.service");
    let cpupower = service("cpupower", &texts[cpupower]).unwrap();
    assert_eq!(cpupower.grants.iter().position(|grant| grant.handle == "cpu-power"), Some(0), "cpupower looks for cpu-power at handle 0");
    // keyd serves keyring.bluetooth, its 8th grant (startup handle 7).
    let keyd = names.iter().position(|name| name == "keyd").expect("keyd.service");
    let keyd = service("keyd", &texts[keyd]).unwrap();
    assert!(keyd.serves.iter().any(|serve| serve.name == "keyring.bluetooth"), "keyd does not serve keyring.bluetooth");
    assert_eq!(keyd.grants.iter().position(|grant| grant.handle == "keyring.bluetooth.in"), Some(7), "keyd looks for keyring.bluetooth at handle 7");
    // keyring.kernels (j102-reseal-1), its 9th (startup handle 8).
    assert!(keyd.serves.iter().any(|serve| serve.name == "keyring.kernels"), "keyd does not serve keyring.kernels");
    assert_eq!(keyd.grants.iter().position(|grant| grant.handle == "keyring.kernels.in"), Some(8), "keyd looks for keyring.kernels at handle 8");
    // And keyring.wifi, its 10th (startup handle 9, k218-wifi-1), after
    // keyring.kernels.in at 8 (j102-reseal-1, above).
    assert!(keyd.serves.iter().any(|serve| serve.name == "keyring.wifi"), "keyd does not serve keyring.wifi");
    assert_eq!(keyd.grants.iter().position(|grant| grant.handle == "keyring.wifi.in"), Some(9), "keyd looks for keyring.wifi at handle 9");
    // btd serves bluetooth.audio (k219-a2dp-1), its headsets' sound card,
    // from its 8th grant (startup handle 7).
    let btd = names.iter().position(|name| name == "btd").expect("btd.service");
    let btd = service("btd", &texts[btd]).unwrap();
    assert!(btd.serves.iter().any(|serve| serve.name == "bluetooth.audio" && serve.handle == "bluetooth.audio.out"), "btd does not serve bluetooth.audio");
    assert_eq!(btd.grants.iter().position(|grant| grant.handle == "bluetooth.audio.in"), Some(7), "btd looks for bluetooth.audio at handle 7");
    // Its pings (j102-kernel-1, fifth review), its 11th (startup handle
    // 10, after keyring.wifi.in's 9: k218-wifi-1), and init's watch on them.
    assert_eq!(keyd.grants.iter().position(|grant| grant.handle == "keyd.ping.rx"), Some(10), "keyd looks for its pings at handle 10");
    assert_eq!(keyd.watch(|_| true).map(|watch| watch.handle), Some("keyd.ping.tx"), "init does not watch keyd on its pings");
    for serve in &conf.serves {
        all_names.push(serve.name);
    }
    // Everything the shell may use is served by someone - but
    // registry.give, which is no service: a mark in the namespace init
    // makes, that the registry lets GIVE (K108, users-2's GIVE_NAME).
    let shell = names.iter().position(|name| name == "shell").unwrap();
    let shell = service("shell", &texts[shell]).unwrap();
    // A carried name (k261-cargo-2's second review) means its own
    // service, what it carries with ".carry" (init's carry.requests, as
    // init.conf serves `build-code.carry`): served if that is.
    for used in &shell.uses {
        let meant = match used.strip_prefix(CARRIED_PREFIX) {
            Some(carried) => alloc::format!("{carried}.carry"),
            None => String::from(*used),
        };
        assert!(*used == "registry.give" || all_names.contains(&meant.as_str()), "the shell uses {used}, which nobody serves");
    }
    assert!(shell.uses.contains(&"registry.give"), "the shell is the log-in: it gives users' sessions their names");
    // settings.admin (settings-guard-1) changes the guarded settings -
    // ssh.admins among them: settingsd serves it, only the shell uses
    // it (and gives it on only in an administrator's session), and
    // neither the terminal nor the display, which read untrusted input,
    // is given it.
    let settingsd = names.iter().position(|name| name == "settingsd").expect("settingsd.service");
    let settingsd = service("settingsd", &texts[settingsd]).unwrap();
    assert!(settingsd.serves.iter().any(|serve| serve.name == "settings.admin"), "settingsd does not serve settings.admin");
    assert!(shell.uses.contains(&"settings.admin"), "the shell does not use settings.admin");
    for (name, text) in names.iter().zip(&texts) {
        let read = service(name, text).unwrap();
        assert!(*name == "shell" || !read.uses.contains(&"settings.admin"), "{name} uses settings.admin: only the shell may");
    }
    for used in &sshd.uses {
        assert!(all_names.contains(used), "sshd uses {used}, which nobody serves");
    }
    // A PC with a disk, a card and a screen: the disk's driver before
    // the file service, the shell before the keyboard, power last.
    let pc = |fact: &str| ["framebuffer", "terminal", "disk", "card", "ps2", "power", "log"].contains(&fact);
    let order = conf.order(pc);
    let at = |name: &str| order.iter().position(|n| *n == name).unwrap();
    assert!(at("registry") == 0 && at("disk") < at("fs") && at("shell") < at("kbd"));
    assert_eq!(order.last(), Some(&"power"));
    // A stick as the disk: usb before the file service.
    let stick = conf.order(|fact| fact == "usb-disk" || fact == "usb");
    assert!(stick.iter().position(|n| *n == "usb") < stick.iter().position(|n| *n == "fs"));
}

#[test]
fn a_request_that_died_twice_with_the_service_is_refused() {
    use crate::crashes::{hash, Crashes, ENTRIES, REFUSED_AFTER, WORDS};
    let mut memory = [0u64; WORDS];
    // A new page: nothing died.
    let (mut record, died) = Crashes::open(&mut memory);
    assert_eq!(died, None);
    // Served and lived: nothing counted.
    assert_eq!(record.begin(b"read a"), Ok(()));
    record.end();
    // Died serving "poison", twice: counted by the next process each time.
    for deaths in 1..=REFUSED_AFTER {
        let (mut record, died) = Crashes::open(&mut memory);
        if deaths == 1 {
            assert_eq!(died, None);
        } else {
            assert_eq!(died, Some((hash(b"poison"), deaths - 1)));
        }
        assert_eq!(record.begin(b"poison"), Ok(()));
        // ... and the process dies here, with "poison" in the record.
    }
    let (mut record, died) = Crashes::open(&mut memory);
    assert_eq!(died, Some((hash(b"poison"), REFUSED_AFTER)));
    // Now refused, unserved; the others still served.
    assert_eq!(record.begin(b"poison"), Err(REFUSED_AFTER));
    assert_eq!(record.begin(b"read a"), Ok(()));
    record.end();
    assert_eq!(record.deaths(hash(b"read a")), 0);
    // More requests than the record keeps: the newest replace the ones
    // with the fewest deaths; "poison" stays.
    for n in 0..ENTRIES as u8 + 5 {
        let (mut record, _) = Crashes::open(&mut memory);
        let request = [b'x', n];
        assert_eq!(record.begin(&request), Ok(()));
    }
    let (record, _) = Crashes::open(&mut memory);
    assert_eq!(record.deaths(hash(b"poison")), REFUSED_AFTER);
    // A hash is never 0, which means "none".
    assert_ne!(hash(b""), 0);
}

#[test]
fn a_service_stopped_with_a_request_in_hand_did_not_die_of_it() {
    use crate::crashes::{forgive, hash, stopped, Crashes, REFUSED_AFTER, WORDS};
    let mut memory = [0u64; WORDS];
    // A page no service has used yet is left as it is.
    forgive(&mut memory);
    assert_eq!(memory, [0; WORDS]);
    let (mut record, _) = Crashes::open(&mut memory);
    // Died of "poison" once; then stopped with "read a" in hand, again
    // and again: "read a" is served all the same.
    assert_eq!(record.begin(b"poison"), Ok(()));
    let (_, died) = Crashes::open(&mut memory);
    assert_eq!(died, Some((hash(b"poison"), 1)));
    for _ in 0..REFUSED_AFTER + 2 {
        let (mut record, died) = Crashes::open(&mut memory);
        assert_eq!(died, None);
        assert_eq!(record.begin(b"read a"), Ok(()));
        forgive(&mut memory);
    }
    let (record, _) = Crashes::open(&mut memory);
    assert_eq!((record.deaths(hash(b"read a")), record.deaths(hash(b"poison"))), (0, 1), "what it did die of is kept");
    // Which ends are a stop: not a fault, a panic, an exit or an abort.
    let signal = abi::signal::exit_code;
    for (code, stop) in [(abi::STOPPED, true), (signal(abi::signal::SIGTERM), true), (signal(abi::signal::SIGKILL), true), (abi::KILLED, false), (-2, false), (0, false), (1, false), (signal(abi::signal::SIGABRT), false)] {
        assert_eq!(stopped(code), stop, "{code}");
    }
}

/// What init does when a service's process ends (init.rs): the record's
/// request in hand looked at, forgiven or not by `forgiven`.
fn ended(memory: &mut [u64; crate::crashes::WORDS], code: i64, watchdog_ping: Option<u64>) {
    use crate::crashes::{forgive, forgiven, in_hand};
    if forgiven(code, watchdog_ping, in_hand(memory)) {
        forgive(memory);
    }
}

#[test]
fn a_service_its_watchdog_stopped_on_its_ping_did_not_die_of_it() {
    use crate::crashes::{hash, in_hand, Crashes, REFUSED_AFTER, WORDS};
    // init-watchdog-1: the watchdog's own ping in hand, stopped by the
    // watchdog again and again while memory was short - never refused.
    let ping = [72u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let ping_hash = hash(&ping);
    assert_eq!(ping_hash, 0x7ca9_5aa5_577b_9faf, "the request stack-night-2's services named");
    let mut memory = [0u64; WORDS];
    assert_eq!(in_hand(&memory), None, "a page no service has used");
    let _ = Crashes::open(&mut memory);
    assert_eq!(in_hand(&memory), None, "a record with nothing in hand");
    for code in [abi::STOPPED, abi::signal::exit_code(abi::signal::SIGKILL), abi::KILLED] {
        for _ in 0..REFUSED_AFTER + 1 {
            let (mut record, died) = Crashes::open(&mut memory);
            assert_eq!(died, None, "{code}");
            assert_eq!(record.begin(&ping), Ok(()));
            assert_eq!(in_hand(&memory), Some(ping_hash));
            ended(&mut memory, code, Some(ping_hash));
        }
    }
    let (mut record, _) = Crashes::open(&mut memory);
    assert_eq!(record.begin(&ping), Ok(()), "the ping is served");
}

#[test]
fn a_request_its_watchdog_stopped_it_on_still_counts_and_is_refused() {
    use crate::crashes::{hash, Crashes, REFUSED_AFTER, WORDS};
    // crash-count-1's protection kept: a request that hangs the service
    // (here "deadlock"), the watchdog stopping it each time.
    let ping_hash = hash(&[72u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    let mut memory = [0u64; WORDS];
    let _ = Crashes::open(&mut memory);
    for deaths in 0..REFUSED_AFTER {
        let (mut record, died) = Crashes::open(&mut memory);
        assert_eq!(died.map(|(_, n)| n), (deaths > 0).then_some(deaths));
        assert_eq!(record.begin(b"deadlock"), Ok(()));
        ended(&mut memory, abi::STOPPED, Some(ping_hash));
    }
    let (mut record, died) = Crashes::open(&mut memory);
    assert_eq!(died, Some((hash(b"deadlock"), REFUSED_AFTER)));
    assert_eq!(record.begin(b"deadlock"), Err(REFUSED_AFTER), "refused after REFUSED_AFTER watchdog stops");
    // Stopped by someone else (not its watchdog) with a request in hand:
    // forgiven; a fault, a panic, an exit, an abort: counted.
    let signal = abi::signal::exit_code;
    for (code, counted) in [(abi::KILLED, true), (-2, true), (0, true), (1, true), (signal(abi::signal::SIGABRT), true), (abi::STOPPED, false), (signal(abi::signal::SIGTERM), false), (signal(abi::signal::SIGKILL), false)] {
        let mut memory = [0u64; WORDS];
        let (mut record, _) = Crashes::open(&mut memory);
        assert_eq!(record.begin(b"read a"), Ok(()));
        ended(&mut memory, code, None);
        let (record, _) = Crashes::open(&mut memory);
        assert_eq!(record.deaths(hash(b"read a")) == 1, counted, "{code}");
    }
}

#[test]
fn a_manifest_says_what_a_program_is_given() {
    assert_eq!(manifest("# ls\nuses files from files.look\nuses dev\n").unwrap(), vec![("files", "files.look"), ("dev", "dev")]);
    assert_eq!(manifest("").unwrap(), vec![]);
    assert_eq!(manifest("uses a b").unwrap_err(), Error { line: 1, what: "uses NAME, or uses NAME from OTHER" });
    assert_eq!(manifest("\ngrant a send").unwrap_err(), Error { line: 2, what: "not a line a manifest has" });
    // jit-1: the jit handle, by its own name only.
    assert_eq!(manifest("uses jit\nuses windows\n").unwrap(), vec![("jit", "jit"), ("windows", "windows")]);
    assert_eq!(manifest("uses jit from jit\n").unwrap(), vec![("jit", "jit")]);
    let only = Error { line: 2, what: "jit is given only as itself: uses jit" };
    assert_eq!(manifest("uses dev\nuses jit from system\n").unwrap_err(), only, "something else as jit");
    assert_eq!(manifest("uses dev\nuses code from jit\n").unwrap_err(), only, "jit under another name");
    assert!(uses_jit("# a JIT\nuses windows\nuses jit\n"));
    assert!(!uses_jit("uses windows\n"), "not said: no code made");
    assert!(!uses_jit("uses jit from system\n"), "a manifest that cannot be read gives nothing");
    assert!(!uses_jit("uses jitter\n"));
    // k261-macros-2: build-code, by its own name only.
    assert_eq!(manifest("uses build-code\nuses files\n").unwrap(), vec![("build-code", "build-code"), ("files", "files")]);
    assert_eq!(manifest("uses build-code from build-code\n").unwrap(), vec![("build-code", "build-code")]);
    let only = Error { line: 2, what: "build-code is given only as itself: uses build-code" };
    assert_eq!(manifest("uses dev\nuses build-code from imaged\n").unwrap_err(), only, "something else as build-code");
    assert_eq!(manifest("uses dev\nuses imaged from build-code\n").unwrap_err(), only, "build-code under another name");
    assert!(uses_build_code("# rustc\nuses files\nuses build-code\n"));
    assert!(!uses_build_code("uses files\nuses imaged\n"), "not said: signed libraries only");
    assert!(!uses_build_code("uses build-code from imaged\n"), "a manifest that cannot be read gives nothing");
    assert!(!uses_build_code("uses build-codes\nuses build\n"));
    // k261-cargo-1: carried, to hand on - as `carried.build-code`.
    // k261-cargo-2: as the shell's own carried.build-code, which init
    // made - the registry never makes a carried name from build-code.
    assert_eq!(manifest("uses files\ncarries build-code\n").unwrap(), vec![("files", "files"), ("carried.build-code", "carried.build-code")]);
    assert!(carries_build_code("# cargo\nuses init\ncarries build-code\n"));
    assert!(!uses_build_code("carries build-code\n"), "carried is not used");
    assert!(!carries_build_code("uses build-code\n"), "used is not carried");
    let only = Error { line: 1, what: "only build-code is carried: carries build-code" };
    assert_eq!(manifest("carries files\n").unwrap_err(), only);
    assert_eq!(manifest("carries build-code files\n").unwrap_err(), only);
    assert_eq!(manifest("carries\n").unwrap_err(), only);
    let said = Error { line: 2, what: "a carried name is said with carries: carries build-code" };
    assert_eq!(manifest("uses files\nuses carried.build-code\n").unwrap_err(), said);
    assert_eq!(manifest("uses files\nuses carried.build-code from build-code\n").unwrap_err(), said);
    assert_eq!(manifest("uses files\nuses build-code from carried.build-code\n").unwrap_err(), said);
    assert_eq!(manifest("uses files\nuses files from carried.files\n").unwrap_err(), said);
    let once = Error { line: 0, what: "build-code is used or carried, once" };
    assert_eq!(manifest("uses build-code\ncarries build-code\n").unwrap_err(), once);
    assert_eq!(manifest("carries build-code\ncarries build-code\n").unwrap_err(), once);
}

/// box-names-check-1: a box keeps its starter's BOX_KEEPS names as the
/// starter holds them, so a program that may start one (it holds init)
/// holds each only as itself; init is given only as itself.
#[test]
fn a_program_that_starts_boxes_holds_their_names_as_themselves() {
    let only = Error { line: 2, what: "init is given only as itself: uses init" };
    assert_eq!(manifest("uses files\nuses init from init.services\n").unwrap_err(), only, "something else as init");
    assert_eq!(manifest("uses files\nuses spawn from init\n").unwrap_err(), only, "init under another name");
    assert_eq!(manifest("uses init from init\n").unwrap(), vec![("init", "init")]);
    // Each kept name from another service's, with init before or after.
    for kept in BOX_KEEPS {
        if kept == INIT_NAME || kept == JIT_NAME {
            continue; // init: its own rule, above; jit: a_manifest_says_what_a_program_is_given
        }
        let renamed = Error { line: 2, what: "with init, a name a box keeps is given only as itself" };
        let text = std::format!("uses init\nuses {kept} from {kept}.admin\nuses files\n");
        assert_eq!(manifest(&text).unwrap_err(), renamed, "{text}");
        let text = std::format!("uses files\nuses {kept} from files\nuses init\n");
        assert_eq!(manifest(&text).unwrap_err(), renamed, "{text}");
        // The first such line is said.
        let text = std::format!("# a\nuses {kept} from x\nuses net from net.admin\nuses init\n");
        assert_eq!(manifest(&text).unwrap_err(), renamed, "{text}");
        // As itself, said either way: given.
        let text = std::format!("uses init\nuses {kept}\nuses {kept}2 from {kept}\n");
        assert_eq!(manifest(&text).unwrap(), vec![("init", "init"), (kept, kept), (&*std::format!("{kept}2"), kept)], "{text}");
        let text = std::format!("uses {kept} from {kept}\nuses init\n");
        assert!(manifest(&text).is_ok(), "{text}");
        // Without init a program starts no box: its manifest may.
        let text = std::format!("uses {kept} from {kept}.admin\nuses files\n");
        assert_eq!(manifest(&text).unwrap(), vec![(kept, &*std::format!("{kept}.admin")), ("files", "files")], "{text}");
    }
    // A name not kept may come from anywhere, init or not.
    assert!(manifest("uses init\nuses files from files.look\nuses settings from settings.change\n").is_ok());
    // init.services is not init.
    assert!(manifest("uses init.services\nuses net from net.admin\n").is_ok());
    assert!(!uses_jit("uses init\nuses jit\nuses net from net.admin\n"), "a manifest that cannot be read gives nothing");
}

/// servicefile's BOX_KEEPS is libc's (libc/src/spawn.rs), read from its
/// source: the names a box keeps, in the same order.
#[test]
fn box_keeps_is_libcs() {
    let spawn = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../libc/src/spawn.rs")).unwrap();
    let mut found = spawn.lines().filter_map(|line| line.trim().strip_prefix("pub(crate) const BOX_KEEPS: "));
    let line = found.next().expect("libc/src/spawn.rs has no `pub(crate) const BOX_KEEPS: `");
    assert!(found.next().is_none(), "two BOX_KEEPS in libc/src/spawn.rs");
    let (kind, list) = line.split_once(" = ").expect("BOX_KEEPS: TYPE = [...]");
    assert_eq!(kind, std::format!("[&str; {}]", BOX_KEEPS.len()), "libc's BOX_KEEPS has another length");
    let list = list.strip_prefix('[').and_then(|list| list.strip_suffix("];")).expect("libc's BOX_KEEPS on one line, [...];");
    let names: Vec<&str> = list.split(',').map(|name| name.trim().strip_prefix('"').and_then(|name| name.strip_suffix('"')).expect("a quoted name")).collect();
    assert_eq!(names, BOX_KEEPS, "libc's BOX_KEEPS (libc/src/spawn.rs) and servicefile's differ: change both");
}

/// swap-default-1: a heap may be swapped unless the file says why not,
/// once.
#[test]
fn a_swap_line_says_why_a_heap_is_never_swapped() {
    assert!(service("a", "uses files\ngrant names send\n").unwrap().swap, "swapped unless it says");
    assert!(!service("a", "swap no its own pager\n").unwrap().swap);
    assert_eq!(service("a", "swap no\n").unwrap_err(), Error { line: 1, what: "swap no REASON..." });
    assert_eq!(service("a", "swap yes please\n").unwrap_err(), Error { line: 1, what: "swap no REASON..." });
    assert_eq!(service("a", "swap no one\nswap no two\n").unwrap_err(), Error { line: 2, what: "a second swap line" });
    // Not a use: a use also orders restarts after a resume.
    assert!(service("a", "swap no x\n").unwrap().uses.is_empty());
    assert!(service("a", "uses files\ngrant names send\n").unwrap().uses == vec!["files"]);
    // k261-cargo-2: a service holds a carried name only as the shell
    // does, carried.build-code - never another, nor one carried twice.
    assert_eq!(service("a", "uses files carried.build-code\ngrant names send\n").unwrap().uses, vec!["files", "carried.build-code"]);
    let carried = Error { line: 1, what: "only build-code is carried: uses carried.build-code" };
    for text in ["uses carried.files\ngrant names send\n", "uses files carried.carried.build-code\ngrant names send\n", "uses carried.\ngrant names send\n"] {
        assert_eq!(service("a", text).unwrap_err(), carried, "{text}");
    }
    // A manifest: read and checked; `swaps` says what it means.
    assert_eq!(manifest("uses dev\nswap no a reason\n").unwrap(), vec![("dev", "dev")]);
    assert_eq!(manifest("swap no\n").unwrap_err(), Error { line: 1, what: "swap no REASON..." });
    assert_eq!(manifest("swap no a\nswap no b\n").unwrap_err(), Error { line: 2, what: "a second swap line" });
    assert!(swaps("uses dev\n"));
    assert!(swaps(""));
    assert!(!swaps("# why\nswap no a reason\n"));
    assert!(swaps("# swap no, in a comment only\n"));
}

/// k125-lock-1: a manifest may say its windows may cover the screen -
/// one word, once; `fullscreen` reads it.
#[test]
fn a_manifest_may_ask_to_cover_the_screen() {
    assert_eq!(manifest("uses windows\nfullscreen\n").unwrap(), vec![("windows", "windows")]);
    assert!(fullscreen("uses windows\nfullscreen\n"));
    assert!(!fullscreen("uses windows\n"));
    assert!(!fullscreen("# fullscreen, in a comment only\n"));
    assert_eq!(manifest("fullscreen\nfullscreen\n").unwrap_err(), Error { line: 2, what: "a second fullscreen line" });
    assert_eq!(manifest("fullscreen yes\n").unwrap_err(), Error { line: 1, what: "fullscreen, alone" });
    assert!(!fullscreen("fullscreen yes\n"));
}

/// Every service file that says `swap no` says why, and the ones whose
/// heap swapd's own work goes through say it (swap-default-1).
#[test]
fn the_services_swapd_works_through_are_never_swapped() {
    let services = concat!(env!("CARGO_MANIFEST_DIR"), "/../user/services");
    for name in ["swapd", "fs", "disk", "registry", "memd", "keyd", "logd", "power"] {
        let text = expand(&fs::read_to_string(std::format!("{services}/{name}.service")).unwrap(), 1, table_most).unwrap();
        assert!(!service(name, &text).unwrap().swap, "{name}.service: its heap must never be swapped");
    }
    let text = fs::read_to_string(std::format!("{services}/shell.service")).unwrap();
    assert!(service("shell", &text).unwrap().swap, "the shell's heap may be");
}

/// The manifests the shell is built with: every one read, and every
/// name it gives one that the shell has to give (shell.service's uses).
#[test]
fn the_manifests_the_shell_is_built_with_are_right() {
    let services = concat!(env!("CARGO_MANIFEST_DIR"), "/../user/services");
    let shell = fs::read_to_string(std::format!("{services}/shell.service")).unwrap();
    let shell = service("shell", &shell).unwrap();
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../user/manifests");
    let mut count = 0;
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path(); if path.file_name().is_some_and(|n| n == "list.rs") { continue } // the list (buildrs-1)
        assert_eq!(path.extension().and_then(|e| e.to_str()), Some("manifest"), "{path:?}: only manifests here, and list.rs");
        let text = fs::read_to_string(&path).unwrap();
        let uses = manifest(&text).unwrap_or_else(|error| panic!("{path:?}: {error:?}"));
        assert!(!uses.is_empty(), "{path:?} gives nothing: then it needs no manifest");
        for &(_, given) in &uses {
            // build-code is no name the shell gives (k261-cargo-2, the
            // second review's design): it asks init on carried.build-code's
            // channel, which it holds, and init hands build-code itself.
            let needs = if given == BUILD_CODE_NAME { CARRIED_BUILD_CODE } else { given };
            assert!(shell.uses.contains(&needs), "{path:?}: the shell cannot give {given}");
        }
        // The guarded settings (settings-guard-1): only `setting` is given
        // settings.admin, and under its own name - never as "settings",
        // where a program would take it for the ordinary channel.
        let program = path.file_stem().and_then(|stem| stem.to_str()).unwrap();
        for &(mine, given) in &uses {
            if given == "settings.admin" {
                assert_eq!((program, mine), ("setting", "settings.admin"), "{path:?}: only `setting` is given settings.admin, by that name");
            }
            // Pairing (bt-le-1): only `bt`, run by the user, pairs.
            if given == "bluetooth.admin" {
                assert_eq!((program, mine), ("bt", "bluetooth.admin"), "{path:?}: only `bt` is given bluetooth.admin, by that name");
            }
        }
        if program == "setting" {
            assert_eq!(uses, vec![("settings", "settings.change"), ("settings.admin", "settings.admin")]);
        }
        count += 1;
    }
    assert!(count >= 39);
}

#[test]
fn private_settings_are_logged_without_their_values() {
    use crate::settings::log_line;
    // A pane's directory: its length only.
    assert_eq!(log_line("terminal.directory.0", "/home/someone/secret plans"), "[settings] terminal.directory.0=(26 bytes, private)");
    assert_eq!(log_line("terminal.directory.12", ""), "[settings] terminal.directory.12=(0 bytes, private)");
    // Everything else as before - the prefix's own name too, and names
    // that only start alike.
    assert_eq!(log_line("keyboard.layout", "de"), "[settings] keyboard.layout=de");
    assert_eq!(log_line("terminal.directory", "/x"), "[settings] terminal.directory=/x");
    assert_eq!(log_line("terminal.directoryx.1", "/x"), "[settings] terminal.directoryx.1=/x");
    assert_eq!(log_line("terminal.font", "mono"), "[settings] terminal.font=mono");
}

#[test]
fn guarded_settings_are_changed_on_settings_admin_only() {
    use crate::settings::{guarded, may_set, Channel, GUARDED_PREFIXES, GUARDED_REFUSAL};
    // ssh.admins (U2) and anything else of the SSH server's.
    assert_eq!(GUARDED_PREFIXES, &["ssh.", "desktop.window-limit", "swap.", "power.suspend-wait", "user.", "audio.machine-volume"]);
    // And the window limit (k125-lock-1), swapd's budget per program
    // (K290, swap-limits-1), how long a suspend waits for the lock and
    // the key ring (keyd-lock-1), and each user's own and the machine's
    // volume kept by the log-in with its session's mark (K237,
    // small-audio-1).
    for name in [
        "ssh.admins",
        "ssh.port",
        "ssh.",
        "desktop.window-limit",
        "swap.program-share",
        "swap.program-max",
        "power.suspend-wait",
        "user.1001.volume",
        "user.0.volume",
        "audio.machine-volume",
        "audio.machine-volume-user",
    ] {
        assert!(guarded(name), "{name}");
        assert_eq!(may_set(Channel::Change, name), Err(GUARDED_REFUSAL), "{name} on settings.change");
        assert_eq!(may_set(Channel::Admin, name), Ok(()), "{name} on settings.admin");
        assert!(may_set(Channel::Look, name).is_err(), "{name} on settings");
    }
    // The terminal's and the display's own names, and every other name
    // in use: changed on settings.change as before. Names that only
    // start alike are not guarded (logind reads `ssh.admins` exactly).
    for name in [
        "terminal.zoom",
        "terminal.layout",
        "terminal.clipboard-write",
        "terminal.directory.0",
        "desktop.theme",
        "desktop.screen-off",
        "desktop.reduce-motion",
        "audio.volume",
        "audio.output",
        "audio.volume-x",
        "audio.machine",
        "users.x",
        "user",
        "speech.rate",
        "power.lid",
        "power.button",
        "power.critical",
        "time.zone",
        "test.settingsescape.marker",
        "ssh",
        "sshd.x",
        "swap",
        "swapd.x",
        "SSH.admins",
        "x.ssh.admins",
    ] {
        assert!(!guarded(name), "{name}");
        assert_eq!(may_set(Channel::Change, name), Ok(()), "{name} on settings.change");
        assert_eq!(may_set(Channel::Admin, name), Ok(()), "{name} on settings.admin");
        assert_eq!(may_set(Channel::Look, name), Err("settings are changed on settings.change only"), "{name} on settings");
    }
}

#[test]
fn settings_are_named_set_listed_and_kept_as_text() {
    use crate::settings::{split, valid_name, valid_value, Settings};
    let mut settings = Settings::parse("time.zone=UTC\nkeyboard.layout=us\nbad line\n=x\nok.but=\u{7}\n");
    assert_eq!(settings.get("time.zone"), Some("UTC"));
    assert_eq!(settings.get("bad line"), None);
    assert_eq!(settings.set("keyboard.layout", "us"), Ok(false));
    assert_eq!(settings.set("keyboard.layout", "dvorak"), Ok(true));
    assert_eq!(settings.set("screen.zoom", "2"), Ok(true));
    assert_eq!(settings.set("no spaces", "x"), Err("not a setting's name"));
    assert_eq!(settings.set("a", "line\nbreak"), Err("not a setting's value"));
    assert_eq!(settings.list("k").collect::<std::vec::Vec<_>>(), vec![("keyboard.layout", "dvorak")]);
    assert_eq!(settings.text(), "keyboard.layout=dvorak\nscreen.zoom=2\ntime.zone=UTC\n");
    assert_eq!(Settings::parse(&settings.text()), settings);
    assert_eq!(split("a.b=c=d"), Some(("a.b", "c=d")));
    assert_eq!(split("nothing"), None);
    assert!(!valid_name(&"x".repeat(65)) && valid_name("a-b_c.9"));
    assert!(!valid_value(&"v".repeat(257)) && valid_value(""));
}

#[test]
fn the_audit_log_numbers_cleans_and_keeps_the_newest() {
    use crate::audit::{clean, Log};
    let mut log = Log::new(2);
    assert_eq!(log.add(10, "init started fs"), 0);
    assert_eq!(log.add(20, "power off\nasked"), 1);
    assert_eq!(log.add(30, "third"), 2);
    // The oldest let go; a number gone means from the oldest kept.
    assert_eq!(log.from(0).collect::<std::vec::Vec<_>>(), vec!["1 20 power off asked", "2 30 third"]);
    assert_eq!(log.from(2).count(), 1);
    assert_eq!(log.from(9).count(), 0);
    // Cut at a character, and marked as cut (audit-long-1).
    let cut = clean(&"\u{e9}".repeat(150));
    assert_eq!(cut, std::format!("{}...", "\u{e9}".repeat(98)));
    assert!(cut.len() <= 200);
    let cut = clean(&"x".repeat(201));
    assert_eq!(cut, std::format!("{}...", "x".repeat(197)));
    // At LINE_MAX, nothing is cut, and nothing marked.
    assert_eq!(clean(&"x".repeat(200)), "x".repeat(200));
    assert_eq!(Log::new(0).add(1, "one at least"), 0);
}

/// The start order's promises, in the real init.conf: what the boot
/// checks look for side by side (`fs tmp`, `shell kbd`, `power` last), the
/// shell before the network (K259 step 3, boot-6: the heaviest start
/// after the shell, which waits for none of it), and the swap service and
/// the system log before the shell - stopped after it, in the reverse.
#[test]
fn init_conf_keeps_its_order_promises() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../user/services");
    let conf = fs::read_to_string(std::format!("{dir}/init.conf")).unwrap();
    let conf = init(&conf).expect("init.conf");
    let order = conf.order(|_| false);
    let at = |name: &str| order.iter().position(|n| *n == name).unwrap_or_else(|| panic!("{name} is not started"));
    assert_eq!(at("tmp"), at("fs") + 1, "fs then tmp");
    assert_eq!(at("kbd"), at("shell") + 1, "shell then kbd");
    assert_eq!(at("power"), order.len() - 1, "power last");
    for network in ["card", "net"] {
        assert!(at("shell") < at(network), "the shell before {network}");
    }
    for kept in ["registry", "fs", "logd", "swapd", "settingsd"] {
        assert!(at(kept) < at("shell"), "{kept} before the shell, and stopped after it");
    }
}

/// k100-weight-1: `weight N`, 1 to 10000 (Linux's cpu.weight), 100 if
/// not said.
#[test]
fn a_weight_is_read_within_its_range() {
    assert_eq!(service("x", "").unwrap().weight, 100);
    assert_eq!(service("x", "weight 1").unwrap().weight, 1);
    assert_eq!(service("x", "weight 250").unwrap().weight, 250);
    assert_eq!(service("x", "weight 10000").unwrap().weight, 10000);
    assert_eq!(fails("weight 0").what, "weight: 1 to 10000");
    assert_eq!(fails("weight 10001").what, "weight: 1 to 10000");
    assert_eq!(fails("weight heavy").what, "not a number");
    assert_eq!(fails("weight").what, "weight N");
    assert_eq!(fails("weight 1 2").what, "weight N");
}

/// k261-cargo-2, second review: build-code only to a program a trusted
/// key signed and that is dynamic (a static rustc loads no proc-macro,
/// and its libc.a may predate the rule that withholds build-code from
/// its children); the carried name only to a program a key signed. A
/// disk with no trusted key gives neither.
#[test]
fn build_code_needs_a_signature_and_a_dynamic_image() {
    let rustc = manifest("uses files\nuses init\nuses build-code\n").unwrap();
    let cargo = manifest("uses files\nuses init\ncarries build-code\n").unwrap();
    assert_eq!(code_checked(rustc.clone(), true, true), rustc);
    assert_eq!(code_checked(rustc.clone(), true, false), vec![("files", "files"), ("init", "init")], "a static rustc");
    assert_eq!(code_checked(rustc.clone(), false, true), vec![("files", "files"), ("init", "init")], "no trusted key");
    assert_eq!(code_checked(cargo.clone(), true, false), cargo, "a static carrier carries");
    assert_eq!(code_checked(cargo.clone(), false, false), vec![("files", "files"), ("init", "init")], "no trusted key: nothing carried");
    let plain = manifest("uses files\nuses tmp\n").unwrap();
    assert_eq!(code_checked(plain.clone(), false, false), plain, "other names as they are");
}

/// Two USB controllers and one card, as a test's table would say.
fn most(kind: &str) -> usize {
    match kind {
        "usb" => 3,
        "card" => 2,
        _ => 0,
    }
}

#[test]
fn a_file_of_places_is_one_service_per_place() {
    let text = "\
# A bus driver per controller.
instances usb
program usb
when usb$n
grant usb$n.device none
grant usb$n.hid.link send receive  # the class driver's
serves nic$.n usb$n.out send
watch usb$n.ping.tx ping 200
";
    assert_eq!(instances(text), Some("usb"));
    let all = places("usb", text, most).unwrap();
    let names: Vec<&str> = all.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["usb", "usb2", "usb3"]);
    let read: Vec<Service> = all.iter().map(|(name, text)| service(name, text).unwrap()).collect();
    assert_eq!(read[0].place, Some(("usb", 1)));
    assert_eq!(read[2].place, Some(("usb", 3)));
    assert_eq!(read[0].program, "usb");
    assert_eq!(read[1].program, "usb");
    assert_eq!(read[0].when, [Condition { fact: "usb", holds: true }]);
    assert_eq!(read[1].when, [Condition { fact: "usb2", holds: true }]);
    let handles: Vec<&str> = read[2].grants.iter().map(|g| g.handle).collect();
    assert_eq!(handles, ["usb3.device", "usb3.hid.link"]);
    assert_eq!(read[0].grants[0].handle, "usb.device");
    assert_eq!((read[0].serves[0].name, read[1].serves[0].name, read[2].serves[0].name), ("nic", "nic.2", "nic.3"));
    assert_eq!(read[1].watches[0].handle, "usb2.ping.tx");
    // Line numbers are kept: an error in the file says its own line.
    let broken = "instances usb\n\ngrant usb$n.device nothing\n";
    let (name, text) = &places("usb", broken, most).unwrap()[1];
    assert_eq!(service(name, text), Err(Error { line: 3, what: "no such right" }));
    // A kind with no places in the table: no services.
    assert!(places("card", "instances card\n", |_| 0).unwrap().is_empty());
}

#[test]
fn an_each_line_is_one_line_per_place_from_its_first() {
    let text = "\
grant usbhid.link send receive
grant keys.out send
each usb 2 grant usbhid.link$n send receive
grant usbhid.last receive
each card 1 serves nic$.n card$n.out send if card$n
";
    let all = places("usbhid", text, most).unwrap();
    assert_eq!(all.len(), 1);
    let (name, text) = &all[0];
    let read = service(name, text).unwrap();
    assert_eq!(read.place, None);
    let handles: Vec<&str> = read.grants.iter().map(|g| g.handle).collect();
    assert_eq!(handles, ["usbhid.link", "keys.out", "usbhid.link2", "usbhid.link3", "usbhid.last"]);
    assert!(read.grants[2].rights == SEND | RECEIVE);
    let serves: Vec<(&str, &str)> = read.serves.iter().map(|s| (s.name, s.handle)).collect();
    assert_eq!(serves, [("nic", "card.out"), ("nic.2", "card2.out")]);
    assert_eq!(read.serves[1].only, Some(Condition { fact: "card2", holds: true }));
    // From beyond the last place: nothing.
    let none = expand("each usb 4 grant usbhid.link$n send receive\ngrant x none\n", 1, most).unwrap();
    assert_eq!(service("x", &none).unwrap().grants.len(), 1);
}

#[test]
fn places_are_read_strictly() {
    let refused = |text: &str, what: &str| {
        let error = expand(text, 1, most).err().or_else(|| service("x", &expand(text, 1, most).unwrap()).err());
        assert_eq!(error.map(|e| e.what), Some(what), "{text:?}");
    };
    refused("instances disk\n", "instances of a kind init keeps no places for (KINDS)");
    refused("instances usb card\n", "instances KIND");
    refused("instances usb\neach usb 2 grant a none\n", "an each line in a file of places");
    refused("each disk 2 grant a none\n", "each of a kind init keeps no places for (KINDS)");
    refused("each usb 0 grant a none\n", "each KIND FROM: FROM a place's number, from 1");
    refused("each usb x grant a none\n", "each KIND FROM: FROM a place's number, from 1");
    refused("each usb 2\n", "each KIND FROM LINE...");
    // $n only where `expand` puts it in.
    refused("grant usb$n.device none\n", "a place's $n here: a file of places read without servicefile::expand, or $n in a plain file");
    assert_eq!(service("x", "instances usb\n").unwrap_err().what, "a file of places, read without servicefile::expand");
    assert_eq!(service("x", "each usb 2 grant a none\n").unwrap_err().what, "an each line, read without servicefile::expand");
    assert_eq!(service("x", "place usb 0\n").unwrap_err().what, "place KIND NUMBER: a number from 1 to PLACES_MAX");
    assert_eq!(service("x", "place usb 1\nplace usb 2\n").unwrap_err().what, "place KIND NUMBER, once, of a kind in KINDS");
    assert_eq!(service("x", "place disk 1\n").unwrap_err().what, "place KIND NUMBER, once, of a kind in KINDS");
    // review of k76-devmgr-2, bug 3: a plain file cannot claim a place
    // by writing what `expand` leaves - only `instances KIND` gives one.
    refused("place usb 2\ngrant a none\n", "place KIND NUMBER is expand's: a file of places says instances KIND");
    refused("instances usb\nplace usb 2\n", "place KIND NUMBER is expand's: a file of places says instances KIND");
    // ... and `$n` is a whole token's end, not any `$n` in a word:
    // `$nic` is not `$n` then `ic` (it was put in as "2ic").
    refused("instances usb\ngrant usb$nic.device none\n", "a place's $n here: a file of places read without servicefile::expand, or $n in a plain file");
    refused("each usb 2 grant usbhid.link$name none\n", "a place's $n here: a file of places read without servicefile::expand, or $n in a plain file");
    refused("instances usb\ngrant usb$.nx none\n", "a place's $n here: a file of places read without servicefile::expand, or $n in a plain file");
    let put = expand("instances usb\ngrant usb$n.device none\ngrant usbhid.link$n none\nserves nic$.n usb$n.x send\n", 2, most).unwrap();
    let read = service("x", &put).unwrap();
    let handles: Vec<&str> = read.grants.iter().map(|g| g.handle).collect();
    assert_eq!(handles, ["usb2.device", "usbhid.link2"]);
    assert_eq!((read.serves[0].name, read.serves[0].handle), ("nic.2", "usb2.x"));
    // A place the table does not have.
    assert_eq!(expand("instances usb\n", 4, most).unwrap_err().what, "a place the kind does not have");
    assert_eq!(expand("instances usb\n", 0, most).unwrap_err().what, "a place the kind does not have");
}

#[test]
fn a_places_fact_is_its_kind_and_number() {
    assert_eq!(place_fact("usb2"), Some(("usb", 2)));
    assert_eq!(place_fact("card9"), Some(("card", 9)));
    for word in ["usb", "usb1", "usb0", "usb02", "usb10", "usbx", "disk2", "card", "usb-disk"] {
        assert_eq!(place_fact(word), None, "{word}");
    }
    assert!(is_fact("usb") && is_fact("usb4") && is_fact("card2") && is_fact("recovery"));
    assert!(!is_fact("usb1") && !is_fact("usb10") && !is_fact("disk2"));
    assert_eq!((suffix(1), suffix(2), suffix(9)), (String::new(), String::from("2"), String::from("9")));
    assert_eq!(service("x", "when usb3\ngrant a none if card2\n").unwrap().when, [Condition { fact: "usb3", holds: true }]);
    assert_eq!(fails("when usb1\n").what, "no such fact");
}

#[test]
fn looking_only_gives_read_only_names_and_nothing_else() {
    let wallpaper = manifest(include_str!("../../user/manifests/wallpaper.manifest")).unwrap();
    let names: Vec<(&'static str, &'static str)> = wallpaper.iter().map(|&(given, from)| (given, from)).collect();
    let looking = looking_only(&names);
    for (_, from) in &looking {
        assert!(!["files", "tmp", "mnt", "settings.change"].contains(from), "{from} is not read-only");
    }
    assert!(looking.contains(&("settings", "settings")), "{looking:?}");
    assert!(looking.contains(&("files", "files.look")), "{looking:?}");
    // Each mapping, and the names that may change a thing left out.
    let asked: [(&'static str, &'static str); 12] = [
        ("files", "files"),
        ("tmp", "tmp"),
        ("mnt", "mnt"),
        ("settings", "settings.change"),
        ("windows", "windows"),
        ("packages", "packages"),
        SWAP_NAME,
        ("disk", "disk"),
        ("init", "init"),
        ("writer", "files"),
        ("admin", "settings.admin"),
        ("unlock", "files.unlock"),
    ];
    assert_eq!(
        looking_only(&asked),
        [
            ("files", "files.look"),
            ("tmp", "tmp.look"),
            ("mnt", "mnt.look"),
            ("settings", "settings"),
            ("windows", "windows"),
            ("packages", "packages"),
            SWAP_NAME,
            ("writer", "files.look"),
        ]
    );
    // Read-only already: as it was.
    assert_eq!(looking_only(&[("files", "files.look"), ("settings", "settings")]), [("files", "files.look"), ("settings", "settings")]);
    assert_eq!(looking_only(&[("tmp", "tmp.look"), ("mnt", "mnt.look"), ("files", "files.look")]), [("tmp", "tmp.look"), ("mnt", "mnt.look"), ("files", "files.look")]);
    // Every name LOOKING gives is a read-only one.
    for (_, look) in LOOKING {
        assert!(look.ends_with(".look") || ["settings", "windows", "packages", "swap"].contains(&look), "{look}");
    }
}

#[test]
fn checking_only_gives_the_files_to_read_and_nothing_else() {
    let wallpaper = manifest(include_str!("../../user/manifests/wallpaper.manifest")).unwrap();
    let names: Vec<(&'static str, &'static str)> = wallpaper.iter().map(|&(given, from)| (given, from)).collect();
    assert_eq!(checking_only(&names), [("files", "files.look"), ("tmp", "tmp.look"), ("mnt", "mnt.look")]);
    let asked: [(&'static str, &'static str); 9] =
        [("files", "files"), ("tmp", "tmp"), ("mnt", "mnt.look"), ("windows", "windows"), ("settings", "settings.change"), ("settings", "settings"), ("packages", "packages"), SWAP_NAME, ("disk", "disk")];
    assert_eq!(checking_only(&asked), [("files", "files.look"), ("tmp", "tmp.look"), ("mnt", "mnt.look")]);
    for (_, look) in CHECKING {
        assert!(look.ends_with(".look"), "{look}");
    }
}

/// fs-pages-1: a long request is hashed a word at a time past its first
/// bytes; the hash still tells requests apart by every byte and by their
/// length, and short ones are hashed as before.
#[test]
fn a_long_request_hashes_by_every_byte_and_its_length() {
    use crate::crashes::{hash, BYTEWISE};
    // Short: FNV-1a as before (the watchdog's ping's pinned value is
    // checked above).
    let fnv = |bytes: &[u8]| bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)).max(1);
    for length in [0, 1, 11, BYTEWISE - 1, BYTEWISE] {
        let bytes: std::vec::Vec<u8> = (0..length).map(|n| (n * 7) as u8).collect();
        assert_eq!(hash(&bytes), fnv(&bytes), "{length} bytes");
    }
    // Long: equal bytes, equal hashes; any byte changed, or the length,
    // another one.
    let base: std::vec::Vec<u8> = (0..4096 + 23).map(|n| (n * 31 + 7) as u8).collect();
    let h = hash(&base);
    assert_eq!(h, hash(&base.clone()));
    let mut seen = std::collections::BTreeSet::new();
    seen.insert(h);
    for at in [0, BYTEWISE - 1, BYTEWISE, BYTEWISE + 7, BYTEWISE + 8, 1000, base.len() - 9, base.len() - 1] {
        let mut changed = base.clone();
        changed[at] ^= 0x40;
        assert!(seen.insert(hash(&changed)), "byte {at} changed, the same hash");
    }
    // A trailing zero is not the same request as none.
    for length in [BYTEWISE + 1, BYTEWISE + 8, BYTEWISE + 9, 200] {
        let mut longer = std::vec![0u8; length];
        let shorter = hash(&longer[..length - 1]);
        assert_ne!(hash(&longer), shorter, "{length} bytes");
        longer[length - 1] = 1;
        assert_ne!(hash(&longer), hash(&longer[..length - 1]));
    }
    assert_ne!(hash(&base), 0);
}
