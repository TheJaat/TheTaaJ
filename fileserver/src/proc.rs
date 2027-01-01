//! /proc's files (J66): what the kernel says about the machine and its
//! processes, as text a program can read - numbers out of the kernel,
//! never files.
//!
//!   version       "TheTaaJ RELEASE (TheTaaJ COMMIT, TheKernel COMMIT,
//!                 built DATE) MACHINE": what is running (K227)
//!   uptime        "SECONDS BUSY": since the clock started, and the CPU
//!                 time spent running something (all CPUs added up),
//!                 each to the hundredth of a second
//!   meminfo       MemTotal, MemFree (the frames, in kB), HeapUsed and
//!                 HeapTotal (the kernel's own heap), as Linux spells its
//!   cpuinfo       for each CPU, its number, and Linux's lines for
//!                 what it is, from the kernel's machine_info (K227):
//!                 on x86 the maker, family, model and its name,
//!                 stepping, the top speed SMBIOS says, the biggest
//!                 cache, CPUs and cores; on ARM
//!                 the model's name and MIDR's implementer,
//!                 architecture, variant, part and revision; and a
//!                 "caches" line of each cache. A kernel that does not
//!                 say leaves the CPUs' numbers only
//!   devices       each PCI function the kernel found: address,
//!                 vendor:device, class, the program driving it and its
//!                 id, and what it is in words - tab-separated (K227)
//!   stat          Processes, Threads, Channels: how many there are
//!   PID/status    Name, Pid, State (running, or ended with its code),
//!                 CPU (nanoseconds its threads were on a CPU), Memory
//!                 (what is charged to it, in kB), Threads, Handles and
//!                 Group (the number of the scheduling group it shares
//!                 its CPU share in, K100; "none" at the top), for each
//!                 process the kernel lists
//!
//! The text is made at each request, from what the kernel says then, so
//! a program sees the state as it is. Nothing can be written, made,
//! removed or renamed. There is no "self" here: a service can't know
//! who is asking, so libc turns /proc/self into /proc/PID before asking.
//!
//! Where the numbers come from is a `Source` whoever makes the store
//! gives it: the `proc` service asks the kernel, a test makes them up.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use abi::machine::{class_name, parse_pci, values, vendor_name};
use abi::{ProcessEntry, SystemInfo};

use crate::protocol::{Kind, Status};
use crate::{names, valid_directory, Store};

/// Where the numbers come from.
pub trait Source {
    /// The machine, now: None if the kernel would not say.
    fn system(&mut self) -> Option<SystemInfo>;
    /// The processes, now, in the kernel's order.
    fn processes(&mut self) -> Vec<ProcessEntry>;
    /// What the machine is, now: the kernel's machine_info text
    /// (`abi::machine`), None if the kernel would not say.
    fn machine(&mut self) -> Option<String> {
        None
    }
    /// What was built.
    fn build(&self) -> Build {
        Build::default()
    }
}

/// What was built, for /proc/version: each "" if not known.
#[derive(Clone, Copy, Debug, Default)]
pub struct Build {
    /// TheTaaJ's release, as `uname -r` says it.
    pub release: &'static str,
    /// TheTaaJ's commit.
    pub taaj: &'static str,
    /// TheKernel's commit.
    pub kernel: &'static str,
    /// The day it was built, YYYY-MM-DD.
    pub date: &'static str,
    /// "x86_64" or "aarch64", as `uname -m` says.
    pub machine: &'static str,
}

impl Build {
    /// /proc/version's line. Anything not known, or not in the form it
    /// should have, is "unknown": a line a script can split the same
    /// way every time.
    pub fn line(&self) -> String {
        let known = |text: &'static str, fits: fn(&str) -> bool| if !text.is_empty() && fits(text) { text } else { "unknown" };
        let word = |text: &str| !text.contains(|c: char| c.is_whitespace() || c == ',' || c == '(' || c == ')');
        let day = |text: &str| {
            let bytes = text.as_bytes();
            bytes.len() == 10 && bytes.iter().enumerate().all(|(i, b)| if i == 4 || i == 7 { *b == b'-' } else { b.is_ascii_digit() })
        };
        format!(
            "TheTaaJ {} (TheTaaJ {}, TheKernel {}, built {}) {}\n",
            known(self.release, word),
            known(self.taaj, word),
            known(self.kernel, word),
            known(self.date, day),
            known(self.machine, word)
        )
    }
}

/// The first value of `key` in the machine's text, or "".
fn first<'a>(text: &'a str, key: &'a str) -> &'a str {
    values(text, key).next().unwrap_or("")
}

/// A cache's size in KB, from the kernel's "L2 512 KiB" or "L3 16 MiB".
fn cache_kb(cache: &str) -> Option<u64> {
    let mut words = cache.rsplit(' ');
    let unit = match words.next()? {
        "KiB" => 1,
        "MiB" => 1024,
        _ => return None,
    };
    words.next()?.parse::<u64>().ok()?.checked_mul(unit)
}

/// /proc/cpuinfo: each CPU's lines, and a blank line after each when
/// there is more than the number to say. `machine` is the kernel's
/// machine_info text; the CPUs are all the one it describes.
pub fn cpuinfo(cpus: u64, machine: Option<&str>) -> String {
    let mut text = String::new();
    for cpu in 0..cpus {
        text.push_str(&format!("processor\t: {cpu}\n"));
        let Some(machine) = machine else { continue };
        let mut said = false;
        let mut line = |name: &str, value: &str| {
            text.push_str(&format!("{name}\t: {value}\n"));
            said = true;
        };
        let midr = first(machine, "cpu.midr");
        if !first(machine, "cpu.vendor").is_empty() {
            let brand = first(machine, "cpu.brand");
            line("vendor_id", first(machine, "cpu.vendor"));
            line("cpu family", first(machine, "cpu.family"));
            line("model\t", first(machine, "cpu.model"));
            line("model name", if brand.is_empty() { "unknown" } else { brand });
            line("stepping", first(machine, "cpu.stepping"));
            // The top speed SMBIOS says (type 4): Linux's line, where a
            // machine that does not change its speed has the same.
            if let Ok(mhz) = first(machine, "cpu.max_mhz").parse::<u32>() {
                line("cpu MHz\t", &format!("{mhz}.000"));
            }
            if let Some(kb) = values(machine, "cache").filter_map(cache_kb).max() {
                line("cache size", &format!("{kb} KB"));
            }
            let count: u64 = first(machine, "cpu.count").parse().unwrap_or(cpus);
            let per_core: u64 = first(machine, "cpu.threads_per_core").parse().unwrap_or(1);
            line("siblings", &format!("{count}"));
            line("cpu cores", &format!("{}", count.div_ceil(per_core.max(1))));
        } else if let Some(midr) = midr.strip_prefix("0x").and_then(|hex| u64::from_str_radix(hex, 16).ok()) {
            // As Linux shows MIDR_EL1, and the kernel's name for it.
            let (implementer, part) = (first(machine, "cpu.implementer"), first(machine, "cpu.part"));
            let name = match (implementer.is_empty(), part.is_empty() || part.starts_with("0x")) {
                (false, false) => format!("{implementer} {part}"),
                _ => String::from("unknown"),
            };
            line("model name", &name);
            line("CPU implementer", &format!("{:#04x}", (midr >> 24) & 0xff));
            line("CPU architecture", "8");
            line("CPU variant", &format!("{:#x}", (midr >> 20) & 0xf));
            line("CPU part", &format!("{:#05x}", (midr >> 4) & 0xfff));
            line("CPU revision", &format!("{}", midr & 0xf));
        }
        let caches: Vec<&str> = values(machine, "cache").collect();
        if !caches.is_empty() {
            line("caches\t", &caches.join(", "));
        }
        if said {
            text.push('\n');
        }
    }
    text
}

/// /proc/devices: one line per PCI function, tab-separated - address,
/// vendor:device, class.subclass.interface, the driver and its id in
/// brackets ("-" for none), and what it is in words.
pub fn devices(machine: &str) -> String {
    let mut text = String::new();
    for function in values(machine, "pci").filter_map(parse_pci) {
        let driver = match function.driver {
            Some((name, id)) => format!("{name} ({id})"),
            None => String::from("-"),
        };
        let what = class_name(function.class, function.subclass, function.interface);
        let what = match vendor_name(function.vendor) {
            "" => String::from(what),
            vendor => format!("{vendor} {what}"),
        };
        text.push_str(&format!(
            "{}\t{:04x}:{:04x}\t{:02x}.{:02x}.{:02x}\t{driver}\t{what}\n",
            function.address, function.vendor, function.device, function.class, function.subclass, function.interface
        ));
    }
    text
}

/// The files in the root, in name order (the order LIST gives).
const FILES: [&str; 6] = ["cpuinfo", "devices", "meminfo", "stat", "uptime", "version"];
/// The files in a process's directory.
/// A process's scheduling group as status shows it (K100): the
/// kernel's number for it, or "none" for 0 - at the top, among the
/// sessions, sharing its share with no other process. Processes showing
/// the same number share one fair share.
fn group(id: u64) -> String {
    match id {
        0 => String::from("none"),
        id => format!("{id}"),
    }
}

const PROCESS_FILES: [&str; 1] = ["status"];

/// What a path names here.
enum Named {
    Root,
    /// A file in the root.
    File(&'static str),
    /// A process's directory.
    Process,
    /// A file in it.
    ProcessFile(ProcessEntry, &'static str),
}

/// /proc, as a Store.
pub struct ProcStore<S: Source> {
    source: S,
}

impl<S: Source> ProcStore<S> {
    pub fn new(source: S) -> Self {
        ProcStore { source }
    }

    /// What `path` names: the root, a file, a process or one of its
    /// files - or why nothing.
    fn find(&mut self, path: &str) -> Result<Named, Status> {
        if !valid_directory(path) {
            return Err(Status::BadName);
        }
        let mut steps = names(path);
        let Some(first) = steps.next() else { return Ok(Named::Root) };
        let second = steps.next();
        if let Some(&file) = FILES.iter().find(|&&file| file == first) {
            return match second {
                None => Ok(Named::File(file)),
                Some(_) => Err(Status::NotDirectory),
            };
        }
        // A process: its number, written as `ls` shows it (no "+", no
        // leading zeros), and listed by the kernel now.
        let pid = first.parse::<u64>().ok().filter(|pid| pid.to_string() == first).ok_or(Status::NotFound)?;
        let process = self.source.processes().into_iter().find(|p| p.pid == pid).ok_or(Status::NotFound)?;
        match (second, steps.next()) {
            (None, _) => Ok(Named::Process),
            (Some(name), None) => match PROCESS_FILES.iter().find(|&&file| file == name) {
                Some(&file) => Ok(Named::ProcessFile(process, file)),
                None => Err(Status::NotFound),
            },
            (Some(_), Some(_)) => Err(Status::NotDirectory),
        }
    }

    /// The text of a file in the root, now.
    fn text(&mut self, file: &str) -> Result<String, Status> {
        // What was built is known without asking the kernel; the
        // devices are all the machine's text.
        match file {
            "version" => return Ok(self.source.build().line()),
            "devices" => return self.source.machine().map(|machine| devices(&machine)).ok_or(Status::DiskError),
            _ => {}
        }
        // The kernel not answering is the one thing that can go wrong
        // here: an error a program can see, not an empty file.
        let info = self.source.system().ok_or(Status::DiskError)?;
        Ok(match file {
            "uptime" => {
                let per_second = info.ticks_per_second.max(1);
                let hundredths = |ticks: u64| ticks * 100 / per_second;
                let (up, busy) = (hundredths(info.ticks), hundredths(info.busy_ticks));
                format!("{}.{:02} {}.{:02}\n", up / 100, up % 100, busy / 100, busy % 100)
            }
            "meminfo" => format!(
                "MemTotal:  {:>10} kB\nMemFree:   {:>10} kB\nHeapUsed:  {:>10} kB\nHeapTotal: {:>10} kB\n",
                info.frames_total * 4,
                info.frames_free * 4,
                info.heap_used / 1024,
                info.heap_total / 1024
            ),
            "cpuinfo" => cpuinfo(info.cpus, self.source.machine().as_deref()),
            "stat" => format!("Processes:\t{}\nThreads:\t{}\nChannels:\t{}\n", info.processes, info.threads, info.channels),
            _ => return Err(Status::NotFound),
        })
    }

    /// The text of a process's file.
    ///
    /// Group (K100) is last, so that a reader of the lines before it
    /// sees them where they were.
    fn process_text(process: &ProcessEntry, file: &str) -> Result<String, Status> {
        match file {
            "status" => {
                let state = match process.exit_code {
                    None => String::from("running"),
                    Some(code) => format!("ended ({code})"),
                };
                Ok(format!(
                    "Name:\t{}\nPid:\t{}\nState:\t{}\nCPU:\t{} ns\nMemory:\t{} kB\nThreads:\t{}\nHandles:\t{}\nGroup:\t{}\n",
                    process.name(),
                    process.pid,
                    state,
                    process.cpu_ns,
                    process.memory / 1024,
                    process.threads,
                    process.handles,
                    group(process.group)
                ))
            }
            _ => Err(Status::NotFound),
        }
    }

    /// The whole text of what `path` names, if it is a file.
    fn contents(&mut self, path: &str) -> Result<String, Status> {
        match self.find(path)? {
            Named::Root | Named::Process => Err(Status::IsDirectory),
            Named::File(file) => self.text(file),
            Named::ProcessFile(process, file) => Self::process_text(&process, file),
        }
    }
}

impl<S: Source> Store for ProcStore<S> {
    fn list(&mut self, directory: &str, from: usize, each: &mut dyn FnMut(&str, Kind, u64) -> bool) -> Result<(), Status> {
        let entries: Vec<(String, Kind)> = match self.find(directory)? {
            Named::File(_) | Named::ProcessFile(..) => return Err(Status::NotDirectory),
            Named::Root => {
                // The files, then the processes by number - in the
                // order `ls` sorts names, which is what LIST promises.
                let mut pids: Vec<u64> = self.source.processes().iter().map(|p| p.pid).collect();
                pids.sort_unstable();
                let mut entries: Vec<(String, Kind)> = pids.iter().map(|pid| (pid.to_string(), Kind::Directory)).collect();
                entries.extend(FILES.iter().map(|&file| (String::from(file), Kind::File)));
                entries.sort_by(|a, b| a.0.cmp(&b.0));
                entries
            }
            Named::Process => PROCESS_FILES.iter().map(|&file| (String::from(file), Kind::File)).collect(),
        };
        for (name, kind) in entries.into_iter().skip(from) {
            // A file's size is its text's, now: what a program reading
            // it will get.
            let size = if kind == Kind::File {
                let path = format!("{}/{}", directory.trim_end_matches('/'), name);
                self.contents(&path).map(|text| text.len() as u64).unwrap_or(0)
            } else {
                0
            };
            if !each(&name, kind, size) {
                break;
            }
        }
        Ok(())
    }

    fn stat(&mut self, path: &str) -> Result<(Kind, u64), Status> {
        match self.find(path)? {
            Named::Root | Named::Process => Ok((Kind::Directory, 0)),
            Named::File(_) | Named::ProcessFile(..) => Ok((Kind::File, self.contents(path)?.len() as u64)),
        }
    }

    /// Everything here changes all the time: the stamp is the clock.
    fn read_only(&self) -> bool {
        true
    }

    fn stamp(&mut self, path: &str) -> Result<u64, Status> {
        match self.find(path)? {
            Named::Root | Named::Process => Ok(0),
            _ => Ok(self.source.system().map_or(0, |info| info.ticks)),
        }
    }

    fn touch(&mut self, name: &str) -> Result<(), Status> {
        self.find(name)?;
        Err(Status::ReadOnly)
    }

    fn make_directory(&mut self, path: &str) -> Result<(), Status> {
        Err(match self.find(path) {
            Ok(_) => Status::Exists,
            Err(Status::NotFound) => Status::ReadOnly,
            Err(status) => status,
        })
    }

    fn read(&mut self, name: &str, offset: u64, out: &mut [u8]) -> Result<usize, Status> {
        let text = self.contents(name)?;
        let start = usize::try_from(offset).unwrap_or(usize::MAX).min(text.len());
        let n = out.len().min(text.len() - start);
        out[..n].copy_from_slice(&text.as_bytes()[start..start + n]);
        Ok(n)
    }

    fn write(&mut self, name: &str, _offset: u64, _data: &[u8]) -> Result<u64, Status> {
        Err(match self.find(name) {
            Ok(Named::Root | Named::Process) => Status::IsDirectory,
            Ok(_) | Err(Status::NotFound) => Status::ReadOnly,
            Err(status) => status,
        })
    }

    fn truncate(&mut self, name: &str, _length: u64) -> Result<(), Status> {
        Err(match self.find(name) {
            Ok(Named::Root | Named::Process) => Status::IsDirectory,
            Ok(_) | Err(Status::NotFound) => Status::ReadOnly,
            Err(status) => status,
        })
    }

    fn remove(&mut self, name: &str) -> Result<(), Status> {
        self.find(name)?;
        Err(Status::ReadOnly)
    }

    fn rename(&mut self, from: &str, _to: &str) -> Result<(), Status> {
        self.find(from)?;
        Err(Status::ReadOnly)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A machine made up for the tests: two processes, one ended.
    struct Fake;

    fn entry(pid: u64, name: &str, exit_code: Option<i64>, cpu_ns: u64, group: u64) -> ProcessEntry {
        let mut entry = ProcessEntry { pid, name: [0; 16], exit_code, cpu_ns, memory: 48 * 1024, threads: 2, handles: 9, wakeups: 0, group };
        entry.name[..name.len()].copy_from_slice(name.as_bytes());
        entry
    }

    impl Source for Fake {
        fn system(&mut self) -> Option<SystemInfo> {
            Some(SystemInfo {
                ticks: 12_345,
                ticks_per_second: 100,
                frames_total: 1000,
                frames_free: 600,
                heap_used: 10 * 1024,
                heap_total: 64 * 1024,
                processes: 2,
                threads: 3,
                channels: 7,
                cpus: 2,
                busy_ticks: 250,
            })
        }
        fn processes(&mut self) -> Vec<ProcessEntry> {
            // The shell in group 4; ls in none (0).
            alloc::vec![entry(7, "shell", None, 1_500_000, 4), entry(3, "init", None, 20, 0), entry(12, "ls", Some(0), 999, 0)]
        }
    }

    /// The kernel that would not say.
    struct Silent;

    impl Source for Silent {
        fn system(&mut self) -> Option<SystemInfo> {
            None
        }
        fn processes(&mut self) -> Vec<ProcessEntry> {
            Vec::new()
        }
    }

    /// What the kernel's machine_info said on QEMU's PC, and on its ARM
    /// machine (sysinfo-1's logs).
    const PC: &str = "arch=x86_64\nloader=TheTaaJBoot (BIOS)\ncpu.count=2\ncpu.vendor=AuthenticAMD\ncpu.brand=QEMU Virtual CPU version 2.5+\n\
                      cpu.family=15\ncpu.model=107\ncpu.stepping=1\ncpu.threads_per_core=1\ncpu.max_mhz=2000\ncache=L1 data 32 KiB\ncache=L1 code 32 KiB\n\
                      cache=L2 512 KiB\ncache=L3 16 MiB\nmachine.maker=QEMU\npci=00:00.0 8086:1237 06.00.00 - 0\n\
                      pci=00:03.0 8086:100e 02.00.00 e1000 21\npci=00:04.0 1af4:1001 01.00.00 blk 9\npci=00:05.0 abcd:0001 ff.00.00 - 0\n";
    const ARM: &str = "arch=aarch64\ncpu.count=1\ncpu.midr=0x410fd083\ncpu.implementer=Arm\ncpu.part=Cortex-A72\ncpu.revision=r0p3\nmachine.model=linux,dummy-virt\n";

    /// The Fake machine, with a kernel that says what it is and a build
    /// that says what it was.
    struct Described(&'static str);

    impl Source for Described {
        fn system(&mut self) -> Option<SystemInfo> {
            Fake.system()
        }
        fn processes(&mut self) -> Vec<ProcessEntry> {
            Fake.processes()
        }
        fn machine(&mut self) -> Option<String> {
            Some(String::from(self.0))
        }
        fn build(&self) -> Build {
            Build { release: "0.6", taaj: "c33d0069", kernel: "71d0cb1", date: "2026-12-09", machine: "x86_64" }
        }
    }

    #[test]
    fn a_pc_says_what_its_cpu_is() {
        let mut proc = ProcStore::new(Described(PC));
        let one = "vendor_id\t: AuthenticAMD\ncpu family\t: 15\nmodel\t\t: 107\nmodel name\t: QEMU Virtual CPU version 2.5+\nstepping\t: 1\ncpu MHz\t\t: 2000.000\n\
                   cache size\t: 16384 KB\nsiblings\t: 2\ncpu cores\t: 2\ncaches\t\t: L1 data 32 KiB, L1 code 32 KiB, L2 512 KiB, L3 16 MiB\n\n";
        assert_eq!(read_all(&mut proc, "cpuinfo"), format!("processor\t: 0\n{one}processor\t: 1\n{one}"));
        assert_eq!(read_all(&mut proc, "version"), "TheTaaJ 0.6 (TheTaaJ c33d0069, TheKernel 71d0cb1, built 2026-12-09) x86_64\n");
        // Two threads a core: half as many cores.
        let text = cpuinfo(1, Some("cpu.vendor=GenuineIntel\ncpu.count=8\ncpu.threads_per_core=2\n"));
        assert!(text.contains("model name\t: unknown\n") && text.contains("siblings\t: 8\ncpu cores\t: 4\n") && !text.contains("cache") && !text.contains("MHz"), "{text}");
    }

    #[test]
    fn an_arm_cpu_is_described_as_linux_does() {
        let mut proc = ProcStore::new(Described(ARM));
        let one = "model name\t: Arm Cortex-A72\nCPU implementer\t: 0x41\nCPU architecture\t: 8\nCPU variant\t: 0x0\nCPU part\t: 0xd08\nCPU revision\t: 3\n\n";
        assert_eq!(read_all(&mut proc, "cpuinfo"), format!("processor\t: 0\n{one}processor\t: 1\n{one}"));
        // A part the kernel has no name for: the numbers still, the name
        // not made up.
        let text = cpuinfo(1, Some("cpu.midr=0x612f0230\ncpu.implementer=Apple\ncpu.part=0x23\n"));
        assert!(text.contains("model name\t: unknown\nCPU implementer\t: 0x61\n") && text.contains("CPU part\t: 0x023\n"), "{text}");
        assert_eq!(read_all(&mut proc, "devices"), "", "no PCI functions said: an empty file");
    }

    #[test]
    fn the_devices_and_their_drivers() {
        let mut proc = ProcStore::new(Described(PC));
        assert_eq!(
            read_all(&mut proc, "devices"),
            "00:00.0\t8086:1237\t06.00.00\t-\tIntel host bridge\n\
             00:03.0\t8086:100e\t02.00.00\te1000 (21)\tIntel Ethernet card\n\
             00:04.0\t1af4:1001\t01.00.00\tblk (9)\tvirtio (Red Hat) disk controller\n\
             00:05.0\tabcd:0001\tff.00.00\t-\tunassigned class\n"
        );
    }

    #[test]
    fn a_version_is_one_line_a_script_can_split() {
        let odd = Build { release: "0.6", taaj: "c33 d0", kernel: "", date: "on an unknown day", machine: "aarch64" };
        assert_eq!(odd.line(), "TheTaaJ 0.6 (TheTaaJ unknown, TheKernel unknown, built unknown) aarch64\n");
        assert_eq!(cache_kb("L1 data 32 KiB"), Some(32));
        assert_eq!(cache_kb("L3 16 MiB"), Some(16 * 1024));
        assert_eq!(cache_kb("L3 sixteen MiB"), None);
        assert_eq!(cache_kb("L3 16 GB"), None);
    }

    fn read_all(store: &mut ProcStore<impl Source>, path: &str) -> String {
        // In pieces, as a client reads: what does not fit one comes in
        // the next.
        let mut text = Vec::new();
        let mut out = [0u8; 256];
        loop {
            let n = store.read(path, text.len() as u64, &mut out).unwrap();
            if n == 0 {
                return String::from_utf8(text).unwrap();
            }
            text.extend_from_slice(&out[..n]);
        }
    }

    #[test]
    fn lists_files_and_processes_in_name_order() {
        let mut proc = ProcStore::new(Fake);
        let mut seen = Vec::new();
        proc.list("", 0, &mut |name, kind, _| {
            seen.push((String::from(name), kind));
            true
        })
        .unwrap();
        let names: Vec<&str> = seen.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["12", "3", "7", "cpuinfo", "devices", "meminfo", "stat", "uptime", "version"]);
        assert_eq!(seen[0].1, Kind::Directory);
        assert_eq!(seen[3].1, Kind::File);
        let mut inside = Vec::new();
        proc.list("7", 0, &mut |name, kind, size| {
            inside.push((String::from(name), kind, size));
            true
        })
        .unwrap();
        assert_eq!(inside, [(String::from("status"), Kind::File, 95)]);
        assert_eq!(proc.list("uptime", 0, &mut |_, _, _| true), Err(Status::NotDirectory));
        assert_eq!(proc.list("99", 0, &mut |_, _, _| true), Err(Status::NotFound));
        assert_eq!(proc.stat(""), Ok((Kind::Directory, 0)));
        assert_eq!(proc.stat("12"), Ok((Kind::Directory, 0)));
    }

    #[test]
    fn the_files_say_what_the_kernel_said() {
        let mut proc = ProcStore::new(Fake);
        assert_eq!(read_all(&mut proc, "uptime"), "123.45 2.50\n");
        assert_eq!(read_all(&mut proc, "meminfo"), "MemTotal:        4000 kB\nMemFree:         2400 kB\nHeapUsed:          10 kB\nHeapTotal:         64 kB\n");
        assert_eq!(read_all(&mut proc, "cpuinfo"), "processor\t: 0\nprocessor\t: 1\n");
        assert_eq!(read_all(&mut proc, "version"), "TheTaaJ unknown (TheTaaJ unknown, TheKernel unknown, built unknown) unknown\n");
        // A kernel that does not say what the machine is: no devices
        // to make up.
        assert_eq!(proc.read("devices", 0, &mut [0; 8]), Err(Status::DiskError));
        assert_eq!(read_all(&mut proc, "stat"), "Processes:\t2\nThreads:\t3\nChannels:\t7\n");
        assert_eq!(read_all(&mut proc, "7/status"), "Name:\tshell\nPid:\t7\nState:\trunning\nCPU:\t1500000 ns\nMemory:\t48 kB\nThreads:\t2\nHandles:\t9\nGroup:\t4\n");
        assert_eq!(read_all(&mut proc, "12/status"), "Name:\tls\nPid:\t12\nState:\tended (0)\nCPU:\t999 ns\nMemory:\t48 kB\nThreads:\t2\nHandles:\t9\nGroup:\tnone\n");
        // stat's size is the text's, and a read past the end gives none.
        assert_eq!(proc.stat("7/status"), Ok((Kind::File, 95)));
        assert_eq!(proc.read("7/status", 95, &mut [0; 8]), Ok(0));
        let mut piece = [0u8; 4];
        assert_eq!(proc.read("7/status", 6, &mut piece), Ok(4));
        assert_eq!(&piece, b"shel");
        // A kernel that would not say: an error, not an empty file.
        assert_eq!(ProcStore::new(Silent).read("uptime", 0, &mut [0; 8]), Err(Status::DiskError));
    }

    #[test]
    fn nothing_can_be_changed_and_bad_names_are_refused() {
        let mut proc = ProcStore::new(Fake);
        assert_eq!(proc.stat("nothing"), Err(Status::NotFound));
        assert_eq!(proc.stat("07"), Err(Status::NotFound)); // not how the number is written
        assert_eq!(proc.stat("7/nothing"), Err(Status::NotFound));
        assert_eq!(proc.stat("7/status/x"), Err(Status::NotDirectory));
        assert_eq!(proc.stat("uptime/x"), Err(Status::NotDirectory));
        assert_eq!(proc.read("", 0, &mut [0; 4]), Err(Status::IsDirectory));
        assert_eq!(proc.read("7", 0, &mut [0; 4]), Err(Status::IsDirectory));
        assert_eq!(proc.write("uptime", 0, b"1"), Err(Status::ReadOnly));
        assert_eq!(proc.write("new", 0, b"1"), Err(Status::ReadOnly));
        assert_eq!(proc.write("7", 0, b"1"), Err(Status::IsDirectory));
        assert_eq!(proc.truncate("uptime", 0), Err(Status::ReadOnly));
        assert_eq!(proc.make_directory("d"), Err(Status::ReadOnly));
        assert_eq!(proc.make_directory("7"), Err(Status::Exists));
        assert_eq!(proc.remove("uptime"), Err(Status::ReadOnly));
        assert_eq!(proc.remove("nothing"), Err(Status::NotFound));
        assert_eq!(proc.rename("7", "8"), Err(Status::ReadOnly));
        assert_eq!(proc.touch("uptime"), Err(Status::ReadOnly));
        assert_eq!(proc.write("..", 0, b"x"), Err(Status::BadName));
    }
}
