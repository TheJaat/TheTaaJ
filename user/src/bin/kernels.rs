//! `kernels`: the system disk's two kernels, A and B (K132), on its EFI
//! system partition (K134).
//!
//! ```text
//!   kernels              which kernels there are, which is good, which is being tried
//!   kernels try [--sealed] FILE
//!                        FILE becomes the other kernel, tried once at the next start
//!                        (and the keyring's TPM copy is sealed for it, j102-reseal-1)
//!   kernels back [--sealed]
//!                        the kernel before, still in the other slot, tried once
//!                        again at the next start (j102-kernel-1)
//!   kernels good a|b     that kernel came up: it is the good one now (init runs this)
//! ```
//!
//! An update's kernel (J102, j102-kernel-1), in this order: the file is
//! copied to the slot that is not good and the partition flushed; it is
//! read back from the partition and measured - SHA-256 of the bytes the
//! loader will hash, refused if they are not FILE's; keyd is asked to
//! seal the keyring's TPM copy for that measurement (keyring.kernels'
//! TpmNext) and the PCR 9 it sealed to is checked against the one
//! computed here (`tpm2::sealed_for_kernel`) - a copy sealed for another
//! value is refused, as `--sealed` refuses a copy that could not be
//! sealed (an unattended update must not wait for a passphrase); only
//! then are `\kernel\tried` and boot.state written, the switch. A
//! refusal leaves boot.state trying nothing: the good kernel boots.
//! `\kernel\tried` names the slot put up until a start of it comes up
//! (taajfs::boot_state): a start the loader fell back in, which
//! boot.state cannot tell, has the TPM copy sealed for the failed kernel
//! let go.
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

use taajfs::boot_state::{self, slot_path, Start, State, STATE, STATE_SIZE, TRIED};

fn slot_name(slot: u8) -> char {
    (slot - b'a' + b'A') as char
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

/// SHA-256 of the file at `path` on the partition, read back as the
/// loader will read it (j102-kernel-1): what PCR 9 measures, and what the
/// keyring's copy for the next start is sealed for. A piece at a time.
fn measure(esp: &mut Esp, path: &str) -> Result<[u8; 32], String> {
    let size = esp.find(path).map_err(|e| format!("\\{}: {e}", path.replace('/', "\\")))?.size;
    let mut piece = alloc::vec![0u8; 1 << 20];
    let mut hash = crypto::sha2::Sha256::new();
    let mut at = 0u64;
    while at < u64::from(size) {
        let n = esp.read(path, at, &mut piece).map_err(|e| format!("reading \\{} back: {e}", path.replace('/', "\\")))?;
        if n == 0 {
            return Err(format!("\\{} ended before its size", path.replace('/', "\\")));
        }
        hash.update(&piece[..n]);
        at += n as u64;
    }
    Ok(hash.finish())
}

/// `\kernel\tried`: the slot put up to be tried, if any.
fn read_tried(esp: &mut Esp) -> Option<u8> {
    let mut text = [0u8; 4];
    let n = esp.read(TRIED, 0, &mut text).ok()?;
    boot_state::parse_tried(&text[..n])
}

fn write_tried(esp: &mut Esp, slot: u8) -> Result<(), String> {
    let _ = esp.remove(TRIED);
    esp.write(TRIED, 0, &boot_state::tried_text(slot)).map_err(|e| format!("writing \\kernel\\tried: {e}"))?;
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// What keyd did with the keyring's TPM copy for a kernel put up.
enum Sealed {
    /// A copy for the next start, sealed to this PCR 9.
    For([u8; 32]),
    /// The next start's PCRs are this start's (PCR 9 not measured).
    Same,
    /// No TPM copy is kept: nothing to seal, nothing to say.
    NotKept,
    /// The ring is locked.
    Locked,
    /// No keyd, no TPM, or another failure: why.
    Failed(String),
}

/// The keyring's TPM copy sealed for the kernel measured `kernel`
/// (j102-reseal-1, J102): keyd (keyring.kernels' TpmNext) seals it again
/// to the PCRs as they are, and a second copy to those the new kernel's
/// first start will have - its PCR 9 is the new kernel's measurement -
/// so that start unlocks the ring without the passphrase, and a start
/// that falls back to this kernel does too.
fn seal_for(kernel: &[u8; 32]) -> Sealed {
    use taaj::keyring::{KeyError, Keyring, NextStart, LOCKED, NO_SUCH};
    let Some(keyring) = Keyring::kernels() else { return Sealed::Failed(String::from("not allowed keyring.kernels")) };
    match keyring.tpm_next(kernel) {
        Ok(NextStart::Sealed(pcr9)) => Sealed::For(pcr9),
        Ok(NextStart::Same) => Sealed::Same,
        Err(KeyError::Refused(NO_SUCH, _)) => Sealed::NotKept,
        Err(KeyError::Refused(LOCKED, _)) => Sealed::Locked,
        Err(error) => Sealed::Failed(String::from(error.describe())),
    }
}

/// Whether the kernel measured `kernel` may be put up after `sealed`
/// (j102-kernel-1), and the line to say if so. A copy sealed to a PCR 9
/// that is not the one computed here from the partition's bytes is
/// refused always: its first start would ask for the passphrase, and the
/// copy names a kernel that is not the one in place. A copy not sealed
/// at all is refused with `--sealed`, said without.
fn judge(sealed: &Sealed, kernel: &[u8; 32], sealed_only: bool) -> Result<Option<String>, String> {
    let unsealed = |why: &str| {
        if sealed_only {
            Err(format!("{why}, so the keyring's TPM copy was not sealed for the new kernel: with --sealed it is not put up to be tried (the good kernel stays)"))
        } else {
            Ok(Some(format!("kernels: {why}, so the keyring's TPM copy was not sealed for the new kernel: its first start asks for the passphrase once")))
        }
    };
    match sealed {
        Sealed::For(pcr9) if !tpm2::sealed_for_kernel(pcr9, kernel) => Err(format!(
            "keyd sealed the keyring's TPM copy for PCR 9 {}, but the loader will measure {} for the bytes on the EFI system partition: not put up to be tried (the good kernel stays)",
            hex(pcr9),
            hex(&tpm2::loader_pcr9(kernel))
        )),
        Sealed::For(pcr9) => Ok(Some(format!(
            "kernels: the keyring's TPM copy sealed for it too (PCR 9 {}, as computed here from the bytes on the EFI system partition): its first start unlocks the ring without the passphrase",
            hex(pcr9)
        ))),
        Sealed::Same => Ok(Some(String::from("kernels: the keyring's TPM copy unlocks its first start as it is (this start's PCR 9 is not measured)"))),
        Sealed::NotKept => Ok(None),
        Sealed::Locked => unsealed("the keyring is locked"),
        Sealed::Failed(why) => unsealed(why),
    }
}

/// The slot `other`, its file in place, measured from the partition and
/// the keyring sealed for it; then put up to be tried at the next start:
/// `\kernel\tried`, then boot.state `next`. A refusal flushes what was
/// written and leaves boot.state as it is. The line keyd's answer gave.
fn put_up(mut esp: Esp, other: u8, next: State, wanted: Option<&[u8; 32]>, sealed_only: bool) -> Result<Option<String>, String> {
    let measured = match measure(&mut esp, slot_path(other)) {
        Ok(measured) => measured,
        Err(why) => {
            finish(esp)?;
            return Err(why);
        }
    };
    if let Some(wanted) = wanted.filter(|wanted| **wanted != measured) {
        finish(esp)?;
        return Err(format!(
            "kernel {} read back from the EFI system partition is not the file's bytes (SHA-256 {}, not {}): not put up to be tried (the good kernel stays)",
            slot_name(other),
            hex(&measured),
            hex(wanted)
        ));
    }
    let said = match judge(&seal_for(&measured), &measured, sealed_only) {
        Ok(said) => said,
        Err(why) => {
            finish(esp)?;
            return Err(why);
        }
    };
    write_tried(&mut esp, other)?;
    write_state(&mut esp, next)?;
    finish(esp)?;
    Ok(said)
}

fn try_kernel(file: &str, sealed_only: bool) -> Result<(), String> {
    let files = taaj::file_service().ok_or("started without the files")?;
    let mut data = Vec::new();
    files.read(file, |piece| data.extend_from_slice(piece)).map_err(|e| format!("{file}: {}", e.describe()))?;
    // An ELF file for this machine, at least: what the loader checks
    // first. A kernel that is one and does not boot is what the try is
    // for.
    if data.len() < 64 || &data[..4] != b"\x7fELF" || data[4] != 2 || u16::from_le_bytes([data[18], data[19]]) != 62 {
        return Err(format!("{file} is not an x86_64 ELF64 file"));
    }
    let wanted = crypto::sha2::sha256(&data);
    let mut esp = esp()?;
    let state = read_state(&mut esp)?;
    let other = state.other();
    // The slot being replaced goes first, and the state stops trying it:
    // the partition then needs room for two kernels, not three. With the
    // old one kept until the rename, three kernels of 10.7 MiB did not
    // fit in the 32 MiB partition (ab64-test: "no room left"), and an
    // install's partition is that size too. The good kernel is never
    // touched; a write that fails leaves it, and the state says it.
    if state.trying == other {
        write_state(&mut esp, state.untried())?;
    }
    let _ = esp.remove(slot_path(other));
    // Written to a new file first, then put in the slot's place: a
    // partition that fills up, or a disk that fails, leaves the good
    // kernel - and the state still says it.
    let new = "kernel/new.elf";
    let _ = esp.remove(new);
    esp.write(new, 0, &data).map_err(|e| format!("copying {file} to the EFI system partition: {e}"))?;
    let size = data.len();
    drop(data);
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
    // On the disk before it is read back (j102-kernel-1): the bytes
    // measured are the partition's, not this program's cache of them.
    finish(esp)?;
    let said = put_up(crate::esp()?, other, State { good: state.good, trying: other, left: 1 }, Some(&wanted), sealed_only)?;
    println!(
        "kernels: kernel {} is now {file} ({} KiB, {}): the next start tries it once, and kernel {} comes back if it does not come up",
        slot_name(other),
        size / 1024,
        if signed { "signed" } else { "not signed: under Secure Boot it will not start" },
        slot_name(state.good)
    );
    if let Some(said) = said {
        println!("{said}");
    }
    Ok(())
}

/// `kernels back` (J102, j102-kernel-1): the kernel before - an update's
/// kernel came up and was marked good, and the one it replaced is still
/// in the other slot - tried once again at the next start, the keyring's
/// TPM copy sealed for it as for a new one. Marked good when it comes up;
/// if it does not, the good one comes back, as for any try.
fn back(sealed_only: bool) -> Result<(), String> {
    let mut esp = esp()?;
    let state = read_state(&mut esp)?;
    let other = state.other();
    let next = state.back().map_err(|_| format!("kernel {} is being tried at the next start already", slot_name(other)))?;
    let size = esp
        .find(slot_path(other))
        .map_err(|_| format!("kernel {}: none - there is no kernel before kernel {} to go back to", slot_name(other), slot_name(state.good)))?
        .size;
    let said = put_up(esp, other, next, None, sealed_only)?;
    println!(
        "kernels: kernel {} ({} KiB), the kernel before kernel {}, is tried again at the next start, and kernel {} comes back if it does not come up",
        slot_name(other),
        size / 1024,
        slot_name(state.good),
        slot_name(state.good)
    );
    if let Some(said) = said {
        println!("{said}");
    }
    Ok(())
}

/// A start that fell back from kernel `tried` (j102-kernel-1): the
/// keyring's copy sealed for its start is let go - keyd is told the next
/// start is this kernel's (`running`, its measurement), and a copy for
/// another kernel's start then goes. A kernel that never came up no
/// longer unlocks the ring.
fn let_go(tried: u8, running: &[u8; 32]) {
    use taaj::keyring::{KeyError, Keyring, NextStart, NO_SUCH};
    let Some(keyring) = Keyring::kernels() else { return };
    match keyring.tpm_next(running) {
        Ok(NextStart::Same) => println!("[kernels] the keyring keeps no TPM copy for kernel {}'s start: it does not unlock the ring", slot_name(tried)),
        Ok(NextStart::Sealed(_)) => println!(
            "[kernels] the keyring's TPM copy for kernel {}'s start replaced by one for this kernel's measurement (this start's PCR 9 is not the loader's for it)",
            slot_name(tried)
        ),
        Err(KeyError::Refused(NO_SUCH, _)) => {}
        Err(error) => println!("[kernels] the keyring's TPM copy for kernel {}'s start was not let go ({})", slot_name(tried), error.describe()),
    }
}

fn mark_good(slot: u8) -> Result<(), String> {
    let mut esp = esp()?;
    let state = read_state(&mut esp)?;
    let tried = read_tried(&mut esp);
    match state.at_start(slot, tried) {
        Start::CameUp(next) => {
            write_state(&mut esp, next)?;
            let _ = esp.remove(TRIED);
            finish(esp)?;
            println!("[kernels] kernel {} came up: it is the good one now", slot_name(slot));
        }
        Start::FellBack(failed) => {
            let running = measure(&mut esp, slot_path(slot));
            let _ = esp.remove(TRIED);
            finish(esp)?;
            println!("[kernels] kernel {} was tried and did not come up: kernel {} stays the good one", slot_name(failed), slot_name(slot));
            match running {
                Ok(running) => let_go(failed, &running),
                Err(why) => println!("[kernels] the keyring's TPM copy for kernel {}'s start was not let go: {why}", slot_name(failed)),
            }
        }
        Start::Good { stale } => {
            if stale {
                let _ = esp.remove(TRIED);
                finish(esp)?;
            }
            println!("[kernels] kernel {}: good", slot_name(slot));
        }
        // Booted by its file name from the menu: not a try.
        Start::Neither => println!("[kernels] kernel {} is neither the good one nor being tried: nothing changed", slot_name(slot)),
    }
    Ok(())
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let result = match words[..] {
        [] => show(),
        ["try", file] => try_kernel(file, false),
        ["try", "--sealed", file] => try_kernel(file, true),
        ["back"] => back(false),
        ["back", "--sealed"] => back(true),
        ["good", "a"] => mark_good(b'a'),
        ["good", "b"] => mark_good(b'b'),
        _ => {
            eprintln!("usage: kernels [try [--sealed] FILE | back [--sealed] | good a|b]");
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
