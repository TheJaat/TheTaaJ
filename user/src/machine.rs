//! What the machine is (K227): the kernel's `machine_info` call read
//! and put into words - for `sysinfo`, `lsdev` and the settings
//! window's About page, so the three say the same.
//!
//! The text and its keys are `abi::machine`'s, with the parsing (tested
//! on the host there); this puts the values into the words the three
//! programs show.

use alloc::string::String;
use alloc::vec::Vec;

pub use abi::machine::{class_name, vendor_name, PciFunction};

use crate::{Error, Handle};

/// The kernel's answer.
pub struct Machine {
    text: String,
}

impl Machine {
    /// Asks the kernel; `system` is the system's handle (any rights:
    /// this only looks).
    pub fn read(system: Handle) -> Result<Machine, Error> {
        let mut capacity = abi::machine::MACHINE_INFO_MAX;
        loop {
            let mut buffer = alloc::vec![0u8; capacity];
            let length = abi::decode(crate::syscall(abi::call::MACHINE_INFO, system, buffer.as_mut_ptr() as u64, capacity as u64))? as usize;
            if length <= capacity {
                buffer.truncate(length);
                let text = String::from_utf8(buffer).map_err(|_| Error::InvalidArgument)?;
                return Ok(Machine { text });
            }
            // More than there was room for: nothing was written. Asked
            // again with room for all of it.
            capacity = length;
        }
    }

    /// The kernel's answer as it came: every `key=value` line - for a
    /// program that shows or passes on all of it (`/proc`'s files, K227).
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Every value of `key`, in order.
    pub fn all<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        abi::machine::values(&self.text, key)
    }

    /// The first value of `key`, or "".
    pub fn get(&self, key: &str) -> &str {
        // The text's lifetime, not the key's: found by hand, as
        // `abi::machine::values` ties the two together.
        self.text.lines().find_map(|line| line.split_once('=').filter(|(k, _)| *k == key).map(|(_, v)| v)).unwrap_or("")
    }

    /// What loaded the kernel, as it named itself; "not said" (AArch64,
    /// whose kernel learns only a device tree).
    pub fn loader(&self) -> &str {
        match self.get("loader") {
            "" => "not said",
            name => name,
        }
    }

    /// A number the kernel gave, 0 if it gave none.
    pub fn number(&self, key: &str) -> u64 {
        let value = self.get(key);
        match value.strip_prefix("0x") {
            Some(hex) => u64::from_str_radix(hex, 16).unwrap_or(0),
            None => value.parse().unwrap_or(0),
        }
    }

    /// Every PCI function the kernel found.
    pub fn pci(&self) -> Vec<PciFunction<'_>> {
        self.all("pci").filter_map(abi::machine::parse_pci).collect()
    }

    /// The CPU, in one line: its name, then what it is.
    pub fn cpu(&self) -> String {
        let brand = self.get("cpu.brand");
        let mut line = String::from(if brand.is_empty() { self.get("cpu.vendor") } else { brand });
        if self.get("arch") == "aarch64" {
            let part = self.get("cpu.part");
            if !part.is_empty() {
                line = alloc::format!("{} {}", self.get("cpu.implementer"), part);
            }
            line += &alloc::format!(" (MIDR {})", self.get("cpu.midr"));
        } else if !self.get("cpu.family").is_empty() {
            line += &alloc::format!(" (family {}, model {}, stepping {})", self.get("cpu.family"), self.get("cpu.model"), self.get("cpu.stepping"));
        }
        line
    }

    /// CPUs, cores and threads, in one line.
    pub fn cores(&self) -> String {
        let cpus = self.number("cpu.count");
        let per_core = self.number("cpu.threads_per_core").max(1);
        let cores = cpus.div_ceil(per_core);
        let each = if per_core == 1 { String::from("1 thread each") } else { alloc::format!("{per_core} threads each") };
        alloc::format!("{cpus} CPU{} running: {cores} core{}, {each}", plural(cpus), plural(cores))
    }

    /// The caches, in one line: "L1 data 32 KiB, L1 code 32 KiB, ...".
    pub fn caches(&self) -> String {
        let all: Vec<&str> = self.all("cache").collect();
        if all.is_empty() {
            String::from("not said")
        } else {
            all.join(", ")
        }
    }

    /// The machine's maker and product, as its firmware (SMBIOS) or its
    /// device tree says.
    pub fn product(&self) -> String {
        let (maker, product) = (self.get("machine.maker"), self.get("machine.product"));
        let model = self.get("machine.model");
        match (maker.is_empty(), product.is_empty()) {
            (true, true) if !model.is_empty() => String::from(model),
            (true, true) => String::from("not said"),
            (false, true) => String::from(maker),
            (true, false) => String::from(product),
            (false, false) => alloc::format!("{maker} {product}"),
        }
    }

    /// The baseboard's maker and name (SMBIOS type 2), if the firmware
    /// says them: on a PC often the real maker, where `product` is the
    /// brand's.
    pub fn board(&self) -> Option<String> {
        let (vendor, name) = (self.get("board.vendor"), self.get("board.name"));
        match (vendor.is_empty(), name.is_empty()) {
            (true, true) => None,
            (false, true) => Some(String::from(vendor)),
            (true, false) => Some(String::from(name)),
            (false, false) => Some(alloc::format!("{vendor} {name}")),
        }
    }

    /// The firmware: vendor, version and date.
    pub fn firmware(&self) -> String {
        let parts: Vec<&str> = ["firmware.vendor", "firmware.version", "firmware.date"].iter().map(|key| self.get(key)).filter(|v| !v.is_empty()).collect();
        if parts.is_empty() {
            String::from("not said")
        } else {
            parts.join(", ")
        }
    }
}

fn plural(n: u64) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}


/// The release, as libc's `uname` says it.
pub const RELEASE: &str = "0.6";

/// What a program was built from: baked in by the Makefile's
/// TAAJ_COMMIT, TAAJ_KERNEL_COMMIT and TAAJ_BUILD_DATE (the commit's
/// day, so that the same source builds the same image). A macro's
/// constant, expanded in the program that uses it: `option_env!` here,
/// in the library, would rebuild every program at every commit.
pub struct Build {
    pub commit: &'static str,
    pub kernel_commit: &'static str,
    pub date: &'static str,
}

/// `Build` with the values baked into the program that names it.
#[macro_export]
macro_rules! build {
    () => {
        $crate::machine::Build {
            commit: match option_env!("TAAJ_COMMIT") {
                Some(commit) => commit,
                None => "unknown",
            },
            kernel_commit: match option_env!("TAAJ_KERNEL_COMMIT") {
                Some(commit) => commit,
                None => "unknown",
            },
            date: match option_env!("TAAJ_BUILD_DATE") {
                Some(date) => date,
                None => "on an unknown day",
            },
        }
    };
}

/// "3 h 2 min 5 s", "1 day 4 h", for an uptime.
pub fn duration(seconds: u64) -> String {
    let (days, hours, minutes, seconds) = (seconds / 86_400, seconds / 3600 % 24, seconds / 60 % 60, seconds % 60);
    if days > 0 {
        alloc::format!("{days} day{} {hours} h {minutes} min", plural(days))
    } else if hours > 0 {
        alloc::format!("{hours} h {minutes} min {seconds} s")
    } else if minutes > 0 {
        alloc::format!("{minutes} min {seconds} s")
    } else {
        alloc::format!("{seconds} s")
    }
}
