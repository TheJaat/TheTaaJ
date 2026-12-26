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
//!   kernels good a|b     that kernel came up: it is the good one now (init runs this,
//!                        after the start's grace)
//! ```
//!
//! An update's kernel (J102, j102-kernel-1), in this order: the file is
//! copied to the slot that is not good (on the disk when the efi service
//! answers); it is read back from the partition and measured - SHA-256 of the bytes the
//! loader will hash, refused if they are not FILE's; keyd is asked to
//! seal the keyring's TPM copy for that measurement (keyring.kernels'
//! TpmNext) and the PCR 9 it sealed to is checked against the one
//! computed here (`tpm2::sealed_for_kernel`) - a copy sealed for another
//! value is refused, as `--sealed` refuses a copy that could not be
//! sealed (an unattended update must not wait for a passphrase); only
//! then are `\kernel\tried` and boot.state written, the switch. A
//! refusal leaves boot.state trying nothing, and has keyd let go of a
//! copy it sealed. `\kernel\tried` names the slot put up until a start
//! of it comes up, `\kernel\unrun` a slot whose kernel never came up
//! (taajfs::boot_state). keyd acts on nothing the partition says without
//! a check (review): `kernels good` has the slot's file checked against
//! PCR 9 (KernelUp) and, once boot.state is written, the copies settled
//! (KernelSettle), a copy never sealed for that file; `kernels back`
//! seals only for the bytes keyd recorded when that slot came up, the
//! other slot's record being the kernel running (KernelBack). What the
//! partition decides - which kernel boots - stays its own.
//!
//! A is `\kernel\kernel.elf`, B `\kernel\kernel-b.elf`; which boots is
//! in `\kernel\boot.state` - 32 bytes of text, "good=a try=b left=1",
//! read and written by the UEFI loader too (the bootloader's
//! `src/boot/uefi/ab.h`, which says what each field means). The loader
//! takes a try off before it boots the kernel being tried, and gives up
//! on it - back to the good one - when none are left. So a new kernel
//! that does not come up costs one failed start, and nothing more.
//!
//! "Came up" is init's to say: once every service it must run is
//! running, the start has run pkgboot's grace (15 s) with none of them
//! ending, and pkgboot has marked what the start tries (j102-pkg-1: the
//! packages' mark first, so a cut before this one leaves the kernel
//! unmarked and the loader goes back, the packages with it), it starts
//! this program with `good` and the slot the loader named, the command
//! line's last word ("slot=b"). Not in a recovery start: that is not
//! the system working.
//!
//! The partition is written through the efi service (j67-taajfs-1), the
//! one writer of it while the system runs - mnt started as "efi", on the
//! system disk's EFI system partition. Until then this program mounted
//! the FAT itself, on the system disk's channel ("boot.disk"); with
//! /efi served too, that would have been two writers of one FAT. Every
//! change there is on the disk when the service answers (a FAT change
//! ends with the disk's FLUSH).

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use taaj::files::{FileError, Files};
use taaj::{eprintln, println};

taaj::program!(main);

use taaj::keyring::{KernelUp, KeyError, Keyring, NextStart, FORGED, LOCKED, NOT_YET, NO_SUCH};
use taajfs::boot_state::{self, slot_path, BackRefused, Checked, Settled, Start, State, Then, STATE, STATE_SIZE, TRIED, UNRUN};

fn slot_name(slot: u8) -> char {
    (slot - b'a' + b'A') as char
}

/// The system disk's EFI system partition: the efi service's files.
struct Esp(Files);

impl Esp {
    fn remove(&mut self, path: &str) -> Result<(), FileError> {
        self.0.remove(path)
    }
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), FileError> {
        self.0.write(path, data).map(|_| ())
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), FileError> {
        self.0.rename(from, to)
    }
}

/// The system disk's EFI system partition, through the efi service.
fn esp() -> Result<Esp, String> {
    let channel = taaj::services()
        .and_then(|services| services.lookup("efi").ok())
        .ok_or("not allowed the EFI system partition (\"efi\")")?;
    let files = Files::new(channel);
    // No partition (a disk started from a CD, a test's): the service
    // serves an empty directory, and says why in the log.
    match files.stat("kernel") {
        Ok(_) => Ok(Esp(files)),
        Err(FileError::Refused(fileserver::protocol::Status::NotFound)) => {
            Err("the system disk has no EFI system partition with kernels - it was not installed (`install`)".into())
        }
        Err(error) => Err(format!("the EFI system partition: {}", error.describe())),
    }
}

fn read_state(esp: &mut Esp) -> Result<State, String> {
    let mut text = Vec::with_capacity(STATE_SIZE);
    esp.0
        .read(STATE, |piece| text.extend_from_slice(&piece[..piece.len().min(STATE_SIZE - text.len())]))
        .map_err(|e| format!("\\kernel\\boot.state: {} - this disk boots one kernel only", e.describe()))?;
    State::parse(&text).ok_or_else(|| "\\kernel\\boot.state is not one this system reads".into())
}

/// Writes the state over the file's 32 bytes: the same size, in place,
/// as the loader writes it.
fn write_state(esp: &mut Esp, state: State) -> Result<(), String> {
    esp.0.write_from(STATE, 0, &state.text()).map_err(|e| format!("writing \\kernel\\boot.state: {}", e.describe()))?;
    Ok(())
}

/// Each change was on the disk when the service answered it.
fn finish(_esp: Esp) -> Result<(), String> {
    Ok(())
}

fn show() -> Result<(), String> {
    let mut esp = esp()?;
    let state = read_state(&mut esp)?;
    for slot in [b'a', b'b'] {
        let what = match esp.0.stat(slot_path(slot)) {
            Ok((_, size)) => format!("\\{} ({} KiB)", slot_path(slot).replace('/', "\\"), size / 1024),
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

/// SHA-256 of the file at `path` on the partition, read back through the
/// efi service (j102-kernel-1; j67-taajfs-1: its one writer): what PCR 9
/// measures of the bytes the loader will read, and what the keyring's
/// copy for the next start is sealed for. A piece at a time, as the
/// service sends them.
fn measure(esp: &mut Esp, path: &str) -> Result<[u8; 32], String> {
    let mut hash = crypto::sha2::Sha256::new();
    esp.0.read(path, |piece| hash.update(piece)).map_err(|e| format!("reading \\{} back: {}", path.replace('/', "\\"), e.describe()))?;
    Ok(hash.finish())
}

/// `\kernel\tried` or `\kernel\unrun`: the slot it names, if any.
fn read_slot_file(esp: &mut Esp, path: &str) -> Option<u8> {
    let mut text = [0u8; 4];
    let mut n = 0;
    esp.0
        .read_from(path, 0, |piece| {
            n = piece.len().min(text.len());
            text[..n].copy_from_slice(&piece[..n]);
        })
        .ok()?;
    boot_state::parse_tried(&text[..n])
}

fn write_slot_file(esp: &mut Esp, path: &str, slot: u8) -> Result<(), String> {
    let _ = esp.remove(path);
    esp.write(path, &boot_state::tried_text(slot)).map_err(|e| format!("writing \\{}: {}", path.replace('/', "\\"), e.describe()))?;
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// How long `kernels` asks keyd again while keyd's start is still trying
/// the TPM's copy (NOT_YET): half a second at a time, up to 40 seconds -
/// longer than keyd's own patience with the probe.
const NOT_YET_TRIES: u32 = 80;

/// `ask` put to keyd on keyring.kernels, asked again while keyd answers
/// NOT_YET (review: `kernels good` runs at "up", which can come before
/// keyd's start has tried the TPM's copy). None without keyring.kernels.
fn keyd<T>(ask: impl Fn(&Keyring) -> Result<T, KeyError>) -> Option<Result<T, KeyError>> {
    let keyring = Keyring::kernels()?;
    let mut tries = 0;
    loop {
        match ask(&keyring) {
            Err(KeyError::Refused(NOT_YET, _)) if tries < NOT_YET_TRIES => {
                tries += 1;
                taaj::sleep(abi::TICKS_PER_SECOND / 2);
            }
            done => return Some(done),
        }
    }
}

/// What keyd did with the keyring's TPM copy for a kernel put up.
enum Sealed {
    /// A copy for the next start, sealed to this PCR 9.
    For([u8; 32]),
    /// The next start's PCRs are this start's (PCR 9 not measured): no
    /// copy of its own was sealed.
    Same,
    /// No TPM copy is kept: nothing to seal, nothing to say.
    NotKept,
    /// The ring is locked.
    Locked,
    /// keyd refused the kernel (KernelBack: not the one recorded when it
    /// came up): why.
    Refused(String),
    /// No keyd, no TPM, or another failure: why.
    Failed(String),
}

/// keyd's answer to TpmNext or KernelBack. `forged_refuses`: KernelBack's
/// FORGED is a refusal of the kernel; TpmNext's is the TPM's failure.
fn sealed(answer: Option<Result<NextStart, KeyError>>, forged_refuses: bool) -> Sealed {
    match answer {
        None => Sealed::Failed(String::from("not allowed keyring.kernels")),
        Some(Ok(NextStart::Sealed(pcr9))) => Sealed::For(pcr9),
        Some(Ok(NextStart::Same)) => Sealed::Same,
        Some(Err(KeyError::Refused(NO_SUCH, _))) => Sealed::NotKept,
        Some(Err(KeyError::Refused(LOCKED, _))) => Sealed::Locked,
        Some(Err(error @ KeyError::Refused(FORGED, _))) if forged_refuses => Sealed::Refused(String::from(error.describe())),
        Some(Err(error)) => Sealed::Failed(String::from(error.describe())),
    }
}

/// Whether the kernel measured `kernel` may be put up after `sealed`
/// (j102-kernel-1), and the line to say if so. A copy sealed to a PCR 9
/// that is not the one computed here from the partition's bytes is
/// refused always: its first start would ask for the passphrase, and the
/// copy names a kernel that is not the one in place; so is a kernel keyd
/// refused. No copy sealed for the next start - not sealed at all, or
/// "same" (review) - is refused with `--sealed`, said without.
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
        Sealed::Same if sealed_only => Err(String::from(
            "keyd sealed no copy for the next start (this start's PCR 9 is not measured, or the kernel is the one running): with --sealed it is not put up to be tried (the good kernel stays)",
        )),
        Sealed::Same => Ok(Some(String::from("kernels: keyd sealed no copy for the next start (this start's PCR 9 is not measured, or the kernel is the one running): the first copy is all there is"))),
        Sealed::NotKept => Ok(None),
        Sealed::Locked => unsealed("the keyring is locked"),
        Sealed::Refused(why) => Err(format!("keyd refused it: {why} - not put up to be tried (the good kernel stays)")),
        Sealed::Failed(why) => unsealed(why),
    }
}

/// A copy keyd sealed for the next start, and not used (review): a refusal
/// after the seal, or boot.state not written. Removed, or said.
fn forget_next() {
    match keyd(|keyring| keyring.tpm_forget_next()) {
        Some(Ok(())) | Some(Err(KeyError::Refused(NO_SUCH, _))) => {}
        Some(Err(error)) => eprintln!(
            "kernels: the copy keyd sealed for the next start was not let go ({}): keyd lets it go at the next start that comes up",
            error.describe()
        ),
        None => eprintln!("kernels: the copy keyd sealed for the next start was not let go (not allowed keyring.kernels)"),
    }
}

/// How a kernel is put up: a new one (`kernels try`), or the kernel
/// before (`kernels back`), which keyd checks against its record.
#[derive(Clone, Copy, PartialEq, Eq)]
enum How {
    Try,
    Back,
}

/// The slot `other`, its file in place, measured from the partition and
/// the keyring sealed for it; then put up to be tried at the next start:
/// `\kernel\tried`, then boot.state `next`. A refusal leaves boot.state
/// as it is, and a copy keyd sealed for it is let go. The line keyd's
/// answer gave.
fn put_up(mut esp: Esp, other: u8, next: State, wanted: Option<&[u8; 32]>, sealed_only: bool, how: How) -> Result<Option<String>, String> {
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
    let sealed = match how {
        How::Try => sealed(keyd(|keyring| keyring.tpm_next(&measured)), false),
        How::Back => sealed(keyd(|keyring| keyring.kernel_back(other, &measured)), true),
    };
    let made_next = matches!(sealed, Sealed::For(_));
    let said = match judge(&sealed, &measured, sealed_only) {
        Ok(said) => said,
        Err(why) => {
            if made_next {
                forget_next();
            }
            finish(esp)?;
            return Err(why);
        }
    };
    let written = write_slot_file(&mut esp, TRIED, other).and_then(|()| write_state(&mut esp, next));
    let flushed = finish(esp);
    if let Err(why) = written.and(flushed) {
        if made_next {
            forget_next();
        }
        return Err(why);
    }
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
    // fit in the 32 MiB partition (ab64-test: "no room left"), which an
    // install's partition was too (64 MiB since j102-kernel-1, for two
    // kernels of 16.8 MB). The good kernel is never
    // touched; a write that fails leaves it, and the state says it.
    if state.trying == other {
        write_state(&mut esp, state.untried())?;
    }
    // From here the slot holds no kernel that came up (review): `kernels
    // back` refuses it until a start of it comes up, whatever happens to
    // this try.
    write_slot_file(&mut esp, UNRUN, other)?;
    let _ = esp.remove(slot_path(other));
    // Written to a new file first, then put in the slot's place: a
    // partition that fills up, or a disk that fails, leaves the good
    // kernel - and the state still says it.
    let new = "kernel/new.elf";
    let _ = esp.remove(new);
    esp.write(new, &data).map_err(|e| format!("copying {file} to the EFI system partition: {}", e.describe()))?;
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
        esp.write(new_sig, &signature).map_err(|e| format!("copying {file}.sig to the EFI system partition: {}", e.describe()))?;
        esp.rename(new_sig, &sig).map_err(|e| format!("naming the new kernel's signature: {}", e.describe()))?;
    }
    let _ = esp.remove(slot_path(other));
    esp.rename(new, slot_path(other)).map_err(|e| format!("naming the new kernel: {}", e.describe()))?;
    // On the disk when the efi service answered (j67-taajfs-1), before
    // it is read back and measured (j102-kernel-1); boot.state is written
    // only after that, by put_up.
    finish(esp)?;
    let said = put_up(crate::esp()?, other, State { good: state.good, trying: other, left: 1 }, Some(&wanted), sealed_only, How::Try)?;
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
/// TPM copy sealed for it as for a new one, but only if keyd recorded
/// those very bytes when a start of that slot came up (review: the EFI
/// system partition is not authenticated), and never a kernel that did
/// not come up (`\kernel\unrun`). Marked good when it comes up; if it
/// does not, the good one comes back, as for any try.
fn back(sealed_only: bool) -> Result<(), String> {
    let mut esp = esp()?;
    let state = read_state(&mut esp)?;
    let other = state.other();
    let next = state.back(read_slot_file(&mut esp, UNRUN)).map_err(|refused| match refused {
        BackRefused::AlreadyTrying => format!("kernel {} is being tried at the next start already", slot_name(other)),
        BackRefused::NeverRan => format!(
            "kernel {} never came up (a try of it failed, or was refused): it is not the kernel before kernel {} - there is none to go back to",
            slot_name(other),
            slot_name(state.good)
        ),
    })?;
    let (_, size) = esp
        .0
        .stat(slot_path(other))
        .map_err(|_| format!("kernel {}: none - there is no kernel before kernel {} to go back to", slot_name(other), slot_name(state.good)))?;
    let said = put_up(esp, other, next, None, sealed_only, How::Back)?;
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

/// keyd's KernelUp for slot `slot`, its file measured `running` (review):
/// what keyd said, and why if it failed.
fn kernel_up(slot: u8, running: &[u8; 32]) -> (Checked, String) {
    match keyd(|keyring| keyring.kernel_up(slot, running)) {
        None => (Checked::Failed, String::from("not allowed keyring.kernels")),
        Some(Ok(KernelUp::Checked)) => (Checked::Running, String::new()),
        Some(Ok(KernelUp::Unmeasured)) => (Checked::Unmeasured, String::new()),
        Some(Err(KeyError::Refused(NO_SUCH, _))) => (Checked::NotKept, String::new()),
        Some(Err(error @ KeyError::Refused(FORGED, _))) => (Checked::NotRunning, String::from(error.describe())),
        Some(Err(error)) => (Checked::Failed, String::from(error.describe())),
    }
}

/// keyd's KernelSettle (second review), once boot.state is written.
fn kernel_settle(slot: u8, running: &[u8; 32]) -> (Settled, String) {
    match keyd(|keyring| keyring.kernel_settle(slot, running)) {
        None => (Settled::Failed, String::from("not allowed keyring.kernels")),
        Some(Ok(KernelUp::Checked)) => (Settled::Done, String::new()),
        Some(Ok(KernelUp::Unmeasured)) => (Settled::Unmeasured, String::new()),
        Some(Err(KeyError::Refused(NO_SUCH, _))) => (Settled::NotKept, String::new()),
        Some(Err(KeyError::Refused(LOCKED, _))) => (Settled::Locked, String::new()),
        Some(Err(error)) => (Settled::Failed, String::from(error.describe())),
    }
}

/// `kernels good SLOT`, init's at "up" (K132). keyd checks the slot's file
/// against PCR 9 first (review: the command line's slot and the EFI
/// system partition are not trusted), and nothing changes if it is not
/// the kernel running. A try that came up becomes good; then (second
/// review: boot.state flushed first, so a crash before keyd acts leaves
/// every TPM copy as it was) keyd settles the copies - the kernel
/// before's, and a failed try's (`\kernel\tried` naming it), no longer
/// unseal - and `tried` goes only once keyd says so. A kernel booted by
/// name, or a try put up during this start, changes nothing. Whether the
/// kernel running is the good one after: not if booted by name.
fn mark_good(slot: u8) -> Result<bool, String> {
    let mut esp = esp()?;
    let state = read_state(&mut esp)?;
    let tried = read_slot_file(&mut esp, TRIED);
    let unrun = read_slot_file(&mut esp, UNRUN);
    let start = state.at_start(slot, tried);
    match start {
        // Booted by its file name from the menu: not a try, and keyd is
        // not told (review: no A/B action).
        Start::Neither => {
            println!("[kernels] kernel {} is neither the good one nor being tried: nothing changed", slot_name(slot));
            return Ok(false);
        }
        Start::Pending => {
            println!("[kernels] kernel {}: good (kernel {} is put up to be tried at the next start)", slot_name(slot), slot_name(state.other()));
            return Ok(true);
        }
        _ => {}
    }
    let running = measure(&mut esp, slot_path(slot)).map_err(|why| format!("kernel {}: {why} - nothing changed", slot_name(slot)))?;
    let (checked, why) = kernel_up(slot, &running);
    let Then::Write { state: next, remove_unrun, settle } = boot_state::after_check(start, slot, unrun, checked) else {
        return Err(format!("the slot on the command line, {}, is not the kernel running - nothing changed ({why})", slot_name(slot)));
    };
    if let Some(next) = next {
        write_state(&mut esp, next)?;
    }
    if remove_unrun {
        let _ = esp.remove(UNRUN);
    }
    finish(esp)?;
    let (settled, settle_why) = if settle { kernel_settle(slot, &running) } else { (Settled::NotAsked, String::new()) };
    let tried_gone = boot_state::tried_goes(start, checked, settled);
    if tried_gone {
        let mut esp = crate::esp()?;
        let _ = esp.remove(TRIED);
        finish(esp)?;
    }
    match start {
        Start::CameUp(_) => println!("[kernels] kernel {} came up: it is the good one now", slot_name(slot)),
        Start::FellBack(failed) => {
            println!("[kernels] kernel {} was tried and did not come up: kernel {} stays the good one", slot_name(failed), slot_name(slot));
            if settled == Settled::Done {
                println!("[kernels] no TPM copy for kernel {}'s start unseals any more: it does not unlock the ring", slot_name(failed));
            }
        }
        _ => println!("[kernels] kernel {}: good", slot_name(slot)),
    }
    if checked == Checked::Unmeasured {
        println!("[kernels] this start's PCR 9 is zero (nothing measured its kernel): keyd checked nothing, and changed no TPM copy");
    }
    if checked == Checked::Failed {
        println!("[kernels] keyd could not check kernel {} ({why}): the TPM copies were not brought in step with it", slot_name(slot));
    }
    match settled {
        Settled::Locked => println!("[kernels] the keyring is locked: keyd brings its TPM copies in step with kernel {} once it is unlocked", slot_name(slot)),
        Settled::Failed => println!("[kernels] the keyring's TPM copies were not brought in step with kernel {} ({settle_why})", slot_name(slot)),
        _ => {}
    }
    match start {
        Start::FellBack(failed) if !tried_gone && checked != Checked::Unmeasured && settled != Settled::Locked => Err(format!(
            "the keyring's TPM copy for kernel {}'s start was not let go ({}): \\kernel\\tried is kept, and the next start asks again",
            slot_name(failed),
            if settle_why.is_empty() { &why } else { &settle_why }
        )),
        Start::FellBack(failed) if !tried_gone => {
            println!("[kernels] \\kernel\\tried is kept: the TPM copy for kernel {}'s start is not known to have ended", slot_name(failed));
            Ok(true)
        }
        _ => Ok(true),
    }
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
        // Exit 3 (j102-pkg-1): nothing marked - the kernel running is
        // neither the good one nor the one tried. init tells exit 0 alone
        // to pkgboot as the kernel marked good (`kernel.good`).
        ["good", "a"] | ["good", "b"] => match mark_good(words[1].as_bytes()[0]) {
            Ok(true) => Ok(()),
            Ok(false) => return 3,
            Err(why) => Err(why),
        },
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
