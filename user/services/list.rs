// The service files built into init (K143; user/src/bin/init.rs includes
// this file): SERVICE_FILES, each `NAME.service` of this directory - its
// name and its text - and INIT_CONF, init.conf's text. In byte order of
// the names, every .service file here and nothing else.
//
// Written by hand, checked by a test: servicefile/tests/user_files.rs
// (`make user-files-check`, before every build of user/) fails on a file
// here that is not in this list, a line here with no file, a list out of
// order, and a file init would refuse ("a file it would refuse stops the
// build, not the boot"). Until buildrs-1 user/build.rs wrote this list at
// each build; a build script is gone because cargo hashes the builder's
// name into its crate's hashes (the buildrs-1 journal entry).

/// The service files (K143): each one's name and text.
const SERVICE_FILES: &[(&str, &str)] = &[
    ("auditd", include_str!("auditd.service")),
    ("bochs", include_str!("bochs.service")),
    ("btd", include_str!("btd.service")),
    ("btsim", include_str!("btsim.service")),
    ("card", include_str!("card.service")),
    ("chooser", include_str!("chooser.service")),
    ("cpupower", include_str!("cpupower.service")),
    ("dev", include_str!("dev.service")),
    ("disk", include_str!("disk.service")),
    ("display", include_str!("display.service")),
    ("drivers", include_str!("drivers.service")),
    ("efi", include_str!("efi.service")),
    ("fs", include_str!("fs.service")),
    ("gpio", include_str!("gpio.service")),
    ("hid", include_str!("hid.service")),
    ("i2chid", include_str!("i2chid.service")),
    ("igfx", include_str!("igfx.service")),
    ("imaged", include_str!("imaged.service")),
    ("kbd", include_str!("kbd.service")),
    ("keyd", include_str!("keyd.service")),
    ("logd", include_str!("logd.service")),
    ("logind", include_str!("logind.service")),
    ("mdnsd", include_str!("mdnsd.service")),
    ("memd", include_str!("memd.service")),
    ("mnt", include_str!("mnt.service")),
    ("net", include_str!("net.service")),
    ("packages", include_str!("packages.service")),
    ("power", include_str!("power.service")),
    ("proc", include_str!("proc.service")),
    ("registry", include_str!("registry.service")),
    ("serial", include_str!("serial.service")),
    ("settingsd", include_str!("settingsd.service")),
    ("shell", include_str!("shell.service")),
    ("smbfs", include_str!("smbfs.service")),
    ("softwared", include_str!("softwared.service")),
    ("sshd", include_str!("sshd.service")),
    ("swapd", include_str!("swapd.service")),
    ("term", include_str!("term.service")),
    ("tmp", include_str!("tmp.service")),
    ("tpmd", include_str!("tpmd.service")),
    ("usb", include_str!("usb.service")),
    ("usbaudio", include_str!("usbaudio.service")),
    ("usbbt", include_str!("usbbt.service")),
    ("usbhid", include_str!("usbhid.service")),
    ("usbnet", include_str!("usbnet.service")),
    ("usbserial", include_str!("usbserial.service")),
    ("usbstorage", include_str!("usbstorage.service")),
    ("vconsole", include_str!("vconsole.service")),
    ("volumed", include_str!("volumed.service")),
    ("wireguard", include_str!("wireguard.service")),
    ("wlan", include_str!("wlan.service")),
    ("wm", include_str!("wm.service")),
];
/// The order they start in, and init's own names.
const INIT_CONF: &str = include_str!("init.conf");
