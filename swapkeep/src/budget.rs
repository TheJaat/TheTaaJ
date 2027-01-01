//! A budget of swap per program (K290, swap-limits-1).
//!
//! swapd's limits until swap-limits-1 counted sessions: 256 sessions, 64
//! pieces each, half the file a session. A session costs a program
//! nothing, so one program could open two and keep the whole file - 1
//! GiB of the disk, at no cost in memory (the pages it wrote were the
//! kernel's frames freed) - and every other program's heap then took
//! reserved memory, as at any FULL.
//!
//! The budget is kept per account, not per session: the kernel counts a
//! piece's pages against the program that made it (memory_paged, K289),
//! and MEMORY_SAME_ACCOUNT says whether two pieces were made by one
//! program - nothing more, never a number naming it. So swapd groups
//! the pieces it holds into owners as each is registered, asking about
//! one piece of each owner it has (`same`), and an owner's pieces, in
//! however many sessions, share one budget.
//!
//! An owner lasts while it has pieces: with none, nothing of it can be
//! asked about, and its budget is all unspent anyway.
//!
//! "Program" here is a process - an account (TheJat-WSL's review, mail
//! 492): an exec keeps its account, but each process started gets one of
//! its own, so a program that starts children gives each a budget of its
//! own. Left open: closing it needs a group the launcher chooses and its
//! children share, which the kernel does not have (not the parent's
//! account as an ancestor: every program descends from init and the
//! shell, and would share one budget).

use alloc::vec::Vec;

/// The share of the swap file one program may keep, in percent, if the
/// settings say nothing (`swap.program-share`): half, as one session
/// could before - so a program that used one session loses nothing.
pub const SHARE_DEFAULT: u64 = 50;
/// The most one program may keep, in MiB, if the settings say nothing
/// (`swap.program-max`): with the file's 1 GiB, the share is the
/// smaller; the cap holds if the file grows or the share is raised.
pub const CAP_DEFAULT_MIB: u64 = 512;

/// The budget of one program: `share` percent of a file that may hold
/// `file` bytes, and `cap` bytes at most, in whole pages. A share over
/// 100 is 100; no overflow for any input.
pub fn limit(file: u64, share: u64, cap: u64, page: u64) -> u64 {
    let share = share.min(100);
    // file * share / 100, without file * share.
    let bytes = (file / 100) * share + (file % 100) * share / 100;
    let bytes = bytes.min(cap);
    if page == 0 {
        bytes
    } else {
        bytes - bytes % page
    }
}

/// One program's pieces, in every session.
#[derive(Clone, Copy, Debug)]
struct Owner {
    bytes: u64,
    pieces: usize,
    /// A refusal has been said for it: once an owner, not once a piece.
    said: bool,
}

/// What `admit` answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admit {
    /// Taken: the piece is the owner's, its bytes counted.
    Owner(usize),
    /// Over the owner's budget: nothing counted. `first` if this is the
    /// owner's first refusal (to be said once).
    Over { first: bool },
}

/// Every owner's bytes.
pub struct Budgets {
    owners: Vec<Option<Owner>>,
    limit: u64,
}

impl Budgets {
    pub fn new(limit: u64) -> Budgets {
        Budgets { owners: Vec::new(), limit }
    }

    /// The budget of each program, in bytes.
    pub fn limit(&self) -> u64 {
        self.limit
    }

    /// A new piece of `bytes`: its owner is the first existing one that
    /// `same` says made it too, else a new one. Taken if the owner's
    /// bytes stay within the budget; otherwise nothing is counted. A
    /// piece bigger than the whole budget, from a program with no piece
    /// yet, makes no owner: swapd keeps no handle of a refused piece, so
    /// there would be nothing to ask about later.
    pub fn admit(&mut self, bytes: u64, mut same: impl FnMut(usize) -> bool) -> Admit {
        let found = (0..self.owners.len()).find(|&at| self.owners[at].is_some() && same(at));
        match found {
            Some(at) => {
                let owner = self.owners[at].as_mut().expect("found among the owners");
                if owner.bytes.checked_add(bytes).is_some_and(|total| total <= self.limit) {
                    owner.bytes += bytes;
                    owner.pieces += 1;
                    owner.said = false;
                    Admit::Owner(at)
                } else {
                    let first = !owner.said;
                    owner.said = true;
                    Admit::Over { first }
                }
            }
            None if bytes <= self.limit => {
                let owner = Owner { bytes, pieces: 1, said: false };
                let at = match self.owners.iter().position(Option::is_none) {
                    Some(at) => {
                        self.owners[at] = Some(owner);
                        at
                    }
                    None => {
                        self.owners.push(Some(owner));
                        self.owners.len() - 1
                    }
                };
                Admit::Owner(at)
            }
            None => Admit::Over { first: true },
        }
    }

    /// A piece of `owner` given back, with its `bytes`: the owner goes
    /// with its last piece.
    pub fn release(&mut self, owner: usize, bytes: u64) {
        let Some(slot) = self.owners.get_mut(owner) else { return };
        let Some(held) = slot.as_mut() else { return };
        held.bytes = held.bytes.saturating_sub(bytes);
        held.pieces = held.pieces.saturating_sub(1);
        if held.pieces == 0 {
            *slot = None;
        }
    }

    /// The bytes `owner` keeps now (0 for none).
    pub fn bytes(&self, owner: usize) -> u64 {
        self.owners.get(owner).and_then(|owner| owner.as_ref()).map_or(0, |owner| owner.bytes)
    }

    /// How many owners there are now.
    pub fn owners(&self) -> usize {
        self.owners.iter().flatten().count()
    }
}
