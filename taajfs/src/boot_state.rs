//! An installed disk's two kernels, A and B (K132), as `kernels` reads
//! and changes them, and an update's kernel tried among them (J102,
//! j102-kernel-1). Text and decisions only, no I/O: the program reads
//! and writes the EFI system partition (user/src/bin/kernels.rs).
//!
//! ```text
//!   \kernel\boot.state   "good=a try=b left=1", 32 bytes (the loaders'
//!                        abstate.h: what each field means)
//!   \kernel\tried        "b\n": the slot `kernels try` or `kernels back`
//!                        put up to be tried, until a start of it came up
//!                        and keyd let go of the copy sealed for it
//!   \kernel\unrun        "b\n": the slot whose file `kernels try` replaced,
//!                        until a start of it comes up - `kernels back`
//!                        never puts up a kernel that never ran
//! ```
//!
//! Why `tried`: a loader that gives up on a kernel - none of its tries
//! left, or not signed under Secure Boot - writes `try=-` before it boots
//! the good one (uefi/main.c, stage2/fat.c). boot.state then reads as if
//! nothing had been tried, and the start that fell back could not tell.
//! `tried` is TheTaaJ's own file, which no loader writes: at that start
//! it still names the slot, so `kernels good` knows a try failed, and the
//! keyring's TPM copy sealed for the failed kernel's start (j102-reseal-1)
//! is let go - a kernel that did not come up no longer unlocks the ring.

/// boot.state's path on the EFI system partition, and its size.
pub const STATE: &str = "kernel/boot.state";
pub const STATE_SIZE: usize = 32;
/// The slot put up to be tried, kept until a start of it came up.
pub const TRIED: &str = "kernel/tried";
/// The slot holding a kernel that has not come up (review): written
/// before `kernels try` replaces a slot's file, gone when a start of that
/// slot comes up. Same format as TRIED.
pub const UNRUN: &str = "kernel/unrun";

/// The file of kernel `slot` ('a' or 'b').
pub fn slot_path(slot: u8) -> &'static str {
    if slot == b'b' { "kernel/kernel-b.elf" } else { "kernel/kernel.elf" }
}

/// boot.state, as abstate.h reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct State {
    pub good: u8,
    pub trying: u8,
    pub left: u8,
}

/// What a start found, at `kernels good SLOT` (init, once it is up).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    /// The kernel being tried came up: this state written makes it the
    /// good one. `tried` goes.
    CameUp(State),
    /// The good kernel, and an update's kernel was put up to be tried
    /// (`tried` names it) but the loader gave up on it: it never came up.
    /// Holds the slot tried; boot.state needs no change (the loader wrote
    /// `try=-`), `tried` goes.
    FellBack(u8),
    /// The good kernel, nothing tried since. `stale` if `tried` names
    /// this slot (a start that came up was cut off before removing it):
    /// it goes, with nothing said.
    Good { stale: bool },
    /// The good kernel, and another put up to be tried during this very
    /// start (`tried` names it, boot.state still tries it): nothing is
    /// changed, and keyd is not told - its copy for that try is wanted.
    Pending,
    /// Neither good nor tried: booted by its file's name from the menu.
    Neither,
}

/// Why `back` will not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackRefused {
    /// The other kernel is already being tried at the next start.
    AlreadyTrying,
    /// The other slot's kernel never came up (`unrun` names it): a try
    /// that failed or was refused replaced the kernel before.
    NeverRan,
}

/// What keyd answered `kernels good`'s KernelUp (review; second review:
/// it checks the slot's file against PCR 9 and records it, nothing else).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Checked {
    /// The slot's file is the kernel running (PCR 9).
    Running,
    /// PCR 9 is zero, no loader measured this start: nothing checked.
    Unmeasured,
    /// No TPM copy is kept: nothing to check for, nothing to settle.
    NotKept,
    /// PCR 9 says the slot's file is not the kernel running: the slot on
    /// the command line is not the loader's.
    NotRunning,
    /// No keyring.kernels, no keyd, no TPM answering, or another failure.
    Failed,
}

/// What keyd answered KernelSettle, asked once boot.state is written
/// (second review) - or that it was not asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settled {
    /// The copies are in step with the kernel running: every copy for
    /// another kernel's start ended.
    Done,
    /// No TPM copy is kept.
    NotKept,
    /// PCR 9 is zero: nothing done.
    Unmeasured,
    /// The ring is locked: keyd does it once it is unlocked.
    Locked,
    /// Anything else: nothing is known to have ended.
    Failed,
    /// Not asked: KernelUp did not check the kernel running.
    NotAsked,
}

/// What `kernels good` does at a start, after KernelUp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Then {
    /// Nothing changed, and an error: the slot named is not the kernel
    /// running.
    Refuse,
    /// `state` written if any and `unrun` removed if so - flushed before
    /// anything else - then KernelSettle asked if `settle`.
    Write { state: Option<State>, remove_unrun: bool, settle: bool },
}

/// The slot the loader named on the kernel's command line: its LAST word,
/// "slot=a" or "slot=b" (review). Both loaders append their own word after
/// the menu entry's line (uefi/main.c, stage2's BootMenuCommandLine), so a
/// `slot=` an entry or a hand-edited line carries comes before it and is
/// not taken. An entry that names a file boots with no word of the
/// loader's, and its own last word could still be one: keyd's PCR 9 check
/// (KernelUp) is what refuses that.
pub fn loader_slot(line: &str) -> Option<u8> {
    match line.split(' ').filter(|word| !word.is_empty()).last()? {
        "slot=a" => Some(b'a'),
        "slot=b" => Some(b'b'),
        _ => None,
    }
}

/// At a start `start` of slot `slot`, with `unrun` as its file says, once
/// KernelUp said `checked` (review; second review: boot.state is written
/// before keyd settles the copies, so a crash between leaves them all as
/// they were and the loader's state as it decided). A slot that is not
/// the kernel running changes nothing. The tried kernel came up: marked
/// good whatever keyd could say - the A/B fact is the loader's. `unrun`
/// goes only for its own slot, checked (or with no copy to check for).
/// KernelSettle only after a check. Booted by name, or a try pending:
/// keyd is not asked, and nothing changes - not even settled (third
/// review, which asked for it): the first copy would be sealed to a
/// kernel the loader does not boot by default, and the next start, of
/// the good kernel, would find its copy ended.
pub fn after_check(start: Start, slot: u8, unrun: Option<u8>, checked: Checked) -> Then {
    if checked == Checked::NotRunning {
        return Then::Refuse;
    }
    let trusted = matches!(checked, Checked::Running | Checked::NotKept);
    let remove_unrun = trusted && unrun == Some(slot);
    let settle = checked == Checked::Running;
    match start {
        Start::CameUp(next) => Then::Write { state: Some(next), remove_unrun, settle },
        Start::FellBack(_) | Start::Good { .. } => Then::Write { state: None, remove_unrun, settle },
        Start::Pending | Start::Neither => Then::Write { state: None, remove_unrun: false, settle: false },
    }
}

/// Whether `tried` goes, after KernelUp said `checked` and KernelSettle
/// `settled`. A failed try's goes only once keyd ended the copy sealed
/// for it, or keeps none (review: else the next start asks again); one
/// naming the kernel that came up, or a stale one, once the kernel was
/// checked. Unmeasured (second review): kept - nothing was checked, and
/// nothing let go.
pub fn tried_goes(start: Start, checked: Checked, settled: Settled) -> bool {
    let trusted = matches!(checked, Checked::Running | Checked::NotKept);
    match start {
        Start::CameUp(_) => trusted,
        Start::FellBack(_) => checked == Checked::NotKept || (checked == Checked::Running && matches!(settled, Settled::Done | Settled::NotKept)),
        Start::Good { stale } => stale && trusted,
        Start::Pending | Start::Neither => false,
    }
}

impl State {
    pub fn parse(text: &[u8]) -> Option<State> {
        let field = |key: &[u8]| {
            (0..text.len().saturating_sub(key.len()))
                .find(|&at| text[at..].starts_with(key) && (at == 0 || text[at - 1] == b' '))
                .map(|at| text[at + key.len()])
        };
        let (good, trying, left) = (field(b"good=")?, field(b"try=")?, field(b"left=")?);
        // `left` 0 or 1 only (j102-pkg-1): a try is one start. The loader
        // reads 0-9, but nothing here writes more than 1, and a state that
        // says more is refused - pkg::system::at_boot marks an update's
        // kernel good at a second start of the slot tried, which holds
        // only if the loader boots that slot again once it is good.
        (matches!(good, b'a' | b'b') && matches!(trying, b'a' | b'b' | b'-') && matches!(left, b'0' | b'1'))
            // `then`, not `then_some`: the State is built only once
            // `left` is known to be a digit; eagerly, a corrupt
            // boot.state's non-digit below b'0' underflows `left - b'0'`
            // (the stack's fix for kernels.rs, moved here with State).
            .then(|| State { good, trying, left: left - b'0' })
    }

    /// The 32 bytes, as AbFormat writes them.
    pub fn text(&self) -> [u8; STATE_SIZE] {
        let mut out = [b' '; STATE_SIZE];
        let line = alloc::format!("good={} try={} left={}", self.good as char, self.trying as char, self.left);
        out[..line.len()].copy_from_slice(line.as_bytes());
        out[STATE_SIZE - 1] = b'\n';
        out
    }

    /// The slot that is not the good one: where a new kernel goes, and
    /// where the kernel before it stays after it is marked good.
    pub fn other(&self) -> u8 {
        if self.good == b'a' { b'b' } else { b'a' }
    }

    /// Nothing tried: before the other slot's file is replaced.
    pub fn untried(&self) -> State {
        State { good: self.good, trying: b'-', left: 0 }
    }

    /// The other slot tried once at the next start (`kernels try`).
    pub fn tried(&self) -> State {
        State { good: self.good, trying: self.other(), left: 1 }
    }

    /// The kernel before, still in the other slot, tried once again at
    /// the next start (`kernels back`, J102): an update's kernel that
    /// came up and was marked good, but is found wanting later.
    /// `unrun`: the slot `\kernel\unrun` names, if any.
    pub fn back(&self, unrun: Option<u8>) -> Result<State, BackRefused> {
        if self.trying == self.other() && self.left > 0 {
            return Err(BackRefused::AlreadyTrying);
        }
        if unrun == Some(self.other()) {
            return Err(BackRefused::NeverRan);
        }
        Ok(self.tried())
    }

    /// At a start that came up, running kernel `running` ("slot=" on the
    /// command line), with `tried` as the file says (None: no file).
    pub fn at_start(&self, running: u8, tried: Option<u8>) -> Start {
        if self.trying == running {
            return Start::CameUp(State { good: running, trying: b'-', left: 0 });
        }
        if self.good != running {
            return Start::Neither;
        }
        match tried {
            // Put up to be tried and not being tried any more: the loader
            // gave up on it. Still pending (try= names it, tries left):
            // put up during this start, after the loader ran.
            Some(slot) if slot != running && self.trying != slot => Start::FellBack(slot),
            Some(slot) if slot != running => Start::Pending,
            Some(_) => Start::Good { stale: true },
            None => Start::Good { stale: false },
        }
    }
}

/// `tried`'s text for `slot`.
pub fn tried_text(slot: u8) -> [u8; 2] {
    [slot, b'\n']
}

/// `tried` read: the slot it names, None if it names none.
pub fn parse_tried(text: &[u8]) -> Option<u8> {
    match text {
        [slot @ (b'a' | b'b'), b'\n'] => Some(*slot),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
