//! `kernels`: the system disk's two kernels, A and B (K132), on its EFI
//! system partition (K134).
//!
//! ```text
//!   kernels              which kernels there are, which is good, which is being tried
//!   kernels try FILE     FILE becomes the other kernel, tried once at the next start
//!                        (and the keyring's TPM copy is sealed for it, j102-reseal-1)
//!   kernels good a|b     that kernel came up: it is the good one now (init runs this)
//! ```
//!
//! A is `\kernel\kernel.elf`, B `\kernel\kernel-b.elf`; which boots is
//! in `\kernel\boot.state` - 32 bytes of text, "good=a try=b left=1",
//! read and written by the UEFI loader too (the bootloader's
//! `src/boot/uefi/ab.h`, which says what each field means). The loader
//! takes a try off before it boots the kernel being tried, and gives up
//! on it - back to the good one - when none are left. So a new kernel
//! that does not come up costs one failed start, and nothing more.
//!
//! "Came up" is init's to say: once it has started the shell, it starts
//! this program with `good` and the slot the loader named on the
//! command line ("slot=b"). Not in a recovery start: that is not the
//! system working.
//!
//! The partition is written through the system disk's channel
//! ("boot.disk"), as a stretch of sectors (`taaj::disk::Region`): fs
//! uses the same disk, but only its TaajFS partition, so the two never
//! touch the same sectors.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use taaj::disk::{Disk, Region, Window};
use taaj::{eprintln, println};

taaj::program!(main);

const STATE: &str = "kernel/boot.state";
const STATE_SIZE: usize = 32;

fn slot_path(slot: u8) -> &'static str {
    if slot == b'b' { "kernel/kernel-b.elf" } else { "kernel/kernel.elf" }
}

fn slot_name(slot: u8) -> char {
    (slot - b'a' + b'A') as char
}

/// boot.state, as ab.h reads it.
#[derive(Clone, Copy, PartialEq, Eq)]
struct State {
    good: u8,
    trying: u8,
    left: u8,
}

impl State {
    fn parse(text: &[u8]) -> Option<State> {
        let field = |key: &[u8]| {
            (0..text.len().saturating_sub(key.len()))
                .find(|&at| text[at..].starts_with(key) && (at == 0 || text[at - 1] == b' '))
                .map(|at| text[at + key.len()])
        };
        let (good, trying, left) = (field(b"good=")?, field(b"try=")?, field(b"left=")?);
        (matches!(good, b'a' | b'b') && matches!(trying, b'a' | b'b' | b'-') && left.is_ascii_digit())
            .then_some(State { good, trying, left: left - b'0' })
    }

    fn text(&self) -> [u8; STATE_SIZE] {
        let mut out = [b' '; STATE_SIZE];
        let line = format!("good={} try={} left={}", self.good as char, self.trying as char, self.left);
        out[..line.len()].copy_from_slice(line.as_bytes());
        out[STATE_SIZE - 1] = b'\n';
        out
    }
}

type Esp = fat::Volume<Region>;

/// The system disk's EFI system partition, mounted.
fn esp() -> Result<Esp, String> {
    let channel = taaj::services()
        .and_then(|services| services.lookup("boot.disk").ok())
        .ok_or("not allowed the system disk")?;
    let disk = Disk::new(channel);
    let (sectors, read_only) = disk.info().map_err(|e| format!("the system disk: {}", e.describe()))?;
    if read_only {
        return Err("the system disk is read-only".into());
    }
    let (first, count) = taajfs::partition::find_esp(sectors, &mut |lba, out| disk.read(lba, out).is_ok())
        .ok_or("the system disk has no EFI system partition - it was not installed (`install`)")?;
    let window = Window::new(abi::block::SECTORS_MAX).map_err(|e| format!("no memory to share with the disk driver ({e:?})"))?;
    fat::Volume::mount(Region::new(disk, window, first, count)).map_err(|e| format!("the EFI system partition: {e}"))
}

fn read_state(esp: &mut Esp) -> Result<State, String> {
    let mut text = [0u8; STATE_SIZE];
    let n = esp.read(STATE, 0, &mut text).map_err(|e| format!("\\kernel\\boot.state: {e} - this disk boots one kernel only"))?;
    State::parse(&text[..n]).ok_or_else(|| "\\kernel\\boot.state is not one this system reads".into())
}

/// Writes the state over the file's 32 bytes: the same size, in place,
/// as the loader writes it.
fn write_state(esp: &mut Esp, state: State) -> Result<(), String> {
    esp.write(STATE, 0, &state.text()).map_err(|e| format!("writing \\kernel\\boot.state: {e}"))?;
    Ok(())
}

fn finish(esp: Esp) -> Result<(), String> {
    let mut region = esp.into_device();
    fat::Sectors::flush(&mut region).map_err(|e| format!("the EFI system partition: {e}"))
}

fn show() -> Result<(), String> {
    let mut esp = esp()?;
    let state = read_state(&mut esp)?;
    for slot in [b'a', b'b'] {
        let what = match esp.find(slot_path(slot)) {
            Ok(entry) => format!("\\{} ({} KiB)", slot_path(slot).replace('/', "\\"), entry.size / 1024),
            Err(_) => String::from("none"),
        };
        let role = if state.trying == slot && state.left > 0 {
            format!(", being tried ({} start{} left)", state.left, if state.left == 1 { "" } else { "s" })
        } else if state.trying == slot {
            String::from(", tried and not marked good: the next start goes back")
        } else if state.good == slot {
            String::from(", good")
        } else {
            String::new()
        };
        println!("kernel {}: {what}{role}", slot_name(slot));
    }
    Ok(())
}

fn try_kernel(file: &str) -> Result<(), String> {
    let files = taaj::file_service().ok_or("started without the files")?;
    let mut data = Vec::new();
    files.read(file, |piece| data.extend_from_slice(piece)).map_err(|e| format!("{file}: {}", e.describe()))?;
    // An ELF file for this machine, at least: what the loader checks
    // first. A kernel that is one and does not boot is what the try is
    // for.
    if data.len() < 64 || &data[..4] != b"\x7fELF" || data[4] != 2 || u16::from_le_bytes([data[18], data[19]]) != 62 {
        return Err(format!("{file} is not an x86_64 ELF64 file"));
    }
    let mut esp = esp()?;
    let state = read_state(&mut esp)?;
    let other = if state.good == b'a' { b'b' } else { b'a' };
    // The slot being replaced goes first, and the state stops trying it:
    // the partition then needs room for two kernels, not three. With the
    // old one kept until the rename, three kernels of 10.7 MiB did not
    // fit in the 32 MiB partition (ab64-test: "no room left"), and an
    // install's partition is that size too. The good kernel is never
    // touched; a write that fails leaves it, and the state says it.
    if state.trying == other {
        write_state(&mut esp, State { good: state.good, trying: b'-', left: 0 })?;
    }
    let _ = esp.remove(slot_path(other));
    // Written to a new file first, then put in the slot's place: a
    // partition that fills up, or a disk that fails, leaves the good
    // kernel - and the state still says it.
    let new = "kernel/new.elf";
    let _ = esp.remove(new);
    esp.write(new, 0, &data).map_err(|e| format!("copying {file} to the EFI system partition: {e}"))?;
    // Its signature (K107), FILE.sig, goes with it - or the slot's old
    // one goes: it is the old kernel's, and the loader would find it
    // does not match. Without one, a Secure Boot machine does not boot
    // the kernel, and the good one comes back (verify.h).
    let mut signature = Vec::new();
    let signed = files.read(&format!("{file}.sig"), |piece| signature.extend_from_slice(piece)).is_ok();
    let sig = format!("{}.sig", slot_path(other));
    let _ = esp.remove(&sig);
    if signed {
        let new_sig = "kernel/new.sig";
        let _ = esp.remove(new_sig);
        esp.write(new_sig, 0, &signature).map_err(|e| format!("copying {file}.sig to the EFI system partition: {e}"))?;
        esp.rename(new_sig, &sig).map_err(|e| format!("naming the new kernel's signature: {e}"))?;
    }
    let _ = esp.remove(slot_path(other));
    esp.rename(new, slot_path(other)).map_err(|e| format!("naming the new kernel: {e}"))?;
    write_state(&mut esp, State { good: state.good, trying: other, left: 1 })?;
    finish(esp)?;
    println!(
        "kernels: kernel {} is now {file} ({} KiB, {}): the next start tries it once, and kernel {} comes back if it does not come up",
        slot_name(other),
        data.len() / 1024,
        if signed { "signed" } else { "not signed: under Secure Boot it will not start" },
        slot_name(state.good)
    );
    seal_for(&data);
    Ok(())
}

/// The keyring's TPM copy sealed for the kernel just put in place
/// (j102-reseal-1, J102): keyd (keyring.kernels' TpmNext) seals it again
/// to the PCRs as they are, and a second copy to those the new kernel's
/// first start will have - its PCR 9 is the new kernel's measurement -
/// so that start unlocks the ring without the passphrase, and a start
/// that falls back to this kernel does too. Said only where it matters:
/// a machine whose ring is not kept by the TPM hears nothing.
fn seal_for(kernel: &[u8]) {
    use taaj::keyring::{KeyError, Keyring, LOCKED, NO_SUCH};
    let Some(keyring) = Keyring::kernels() else { return };
    match keyring.tpm_next(&crypto::sha2::sha256(kernel)) {
        Ok(true) => println!("kernels: the keyring's TPM copy sealed for it too: its first start unlocks the ring without the passphrase"),
        Ok(false) => println!("kernels: the keyring's TPM copy unlocks its first start as it is (this start's PCR 9 is not measured)"),
        Err(KeyError::Refused(NO_SUCH, _)) => {}
        Err(KeyError::Refused(LOCKED, _)) => {
            println!("kernels: the keyring is locked, so its TPM copy was not sealed for the new kernel: its first start asks for the passphrase once")
        }
        Err(error) => println!(
            "kernels: the keyring's TPM copy was not sealed for the new kernel ({}): its first start asks for the passphrase once",
            error.describe()
        ),
    }
}

fn mark_good(slot: u8) -> Result<(), String> {
    let mut esp = esp()?;
    let state = read_state(&mut esp)?;
    if state.trying == slot {
        write_state(&mut esp, State { good: slot, trying: b'-', left: 0 })?;
        finish(esp)?;
        println!("[kernels] kernel {} came up: it is the good one now", slot_name(slot));
    } else if state.good == slot {
        println!("[kernels] kernel {}: good", slot_name(slot));
    } else {
        // Booted by its file name from the menu: not a try.
        println!("[kernels] kernel {} is neither the good one nor being tried: nothing changed", slot_name(slot));
    }
    Ok(())
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let result = match words[..] {
        [] => show(),
        ["try", file] => try_kernel(file),
        ["good", "a"] => mark_good(b'a'),
        ["good", "b"] => mark_good(b'b'),
        _ => {
            eprintln!("usage: kernels [try FILE | good a|b]");
            return 2;
        }
    };
    match result {
        Ok(()) => 0,
        Err(why) => {
            eprintln!("kernels: {why}");
            1
        }
    }
}
