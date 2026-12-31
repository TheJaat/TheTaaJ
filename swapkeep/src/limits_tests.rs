//! swap-limits-1's host tests: the budget per program (K290) and the
//! disk's refusal (K288) - full, given back, freed.

use super::budget::{self, Admit, Budgets};
use super::disk::{Disk, Then, Wrote};
use super::kept::{self, Kept};
use std::vec;
use std::vec::Vec;

const MIB: u64 = 1 << 20;

#[test]
fn the_budget_is_a_share_of_the_file_and_never_past_the_cap() {
    assert_eq!(budget::limit(512 * MIB, 50, 512 * MIB, 4096), 256 * MIB);
    assert_eq!(budget::limit(1024 * MIB, 50, 512 * MIB, 4096), 512 * MIB);
    assert_eq!(budget::limit(1024 * MIB, 100, 300 * MIB, 4096), 300 * MIB, "the cap");
    assert_eq!(budget::limit(100 * MIB, 250, u64::MAX, 4096), 100 * MIB, "a share over 100 is 100");
    assert_eq!(budget::limit(100 * MIB, 0, u64::MAX, 4096), 0);
    // Whole pages, and no overflow at the top.
    assert_eq!(budget::limit(10_000, 50, u64::MAX, 4096), 4096);
    assert_eq!(budget::limit(u64::MAX, 100, u64::MAX, 0), u64::MAX);
    assert_eq!(budget::limit(u64::MAX, 50, u64::MAX, 0), u64::MAX / 2);
    assert_eq!(budget::limit(512 * MIB, budget::SHARE_DEFAULT, budget::CAP_DEFAULT_MIB * MIB, 16384), 256 * MIB);
}

/// swapd's side, simulated: each piece it holds, with the account the
/// kernel counts it against (which swapd cannot see) and the owner it
/// was given. `same` is MEMORY_SAME_ACCOUNT: asked of one piece of the
/// owner, as swapd does.
struct Held {
    budgets: Budgets,
    pieces: Vec<Option<(u32, usize, u64)>>,
    asked: usize,
}

impl Held {
    fn new(limit: u64) -> Held {
        Held { budgets: Budgets::new(limit), pieces: Vec::new(), asked: 0 }
    }

    /// A piece of `bytes` made by `account`: its place, or None if refused.
    fn piece(&mut self, account: u32, bytes: u64) -> Option<usize> {
        let pieces = &self.pieces;
        let asked = &mut self.asked;
        let admitted = self.budgets.admit(bytes, |owner| {
            *asked += 1;
            pieces.iter().flatten().find(|&&(_, o, _)| o == owner).is_some_and(|&(a, _, _)| a == account)
        });
        match admitted {
            Admit::Owner(owner) => {
                self.pieces.push(Some((account, owner, bytes)));
                Some(self.pieces.len() - 1)
            }
            Admit::Over { .. } => None,
        }
    }

    fn give_back(&mut self, at: usize) {
        if let Some((_, owner, bytes)) = self.pieces[at].take() {
            self.budgets.release(owner, bytes);
        }
    }

    fn held_by(&self, account: u32) -> u64 {
        self.pieces.iter().flatten().filter(|&&(a, _, _)| a == account).map(|&(_, _, b)| b).sum()
    }
}

#[test]
fn two_sessions_of_one_program_share_its_budget() {
    let mut held = Held::new(256 * MIB);
    // The heap's session, then a Swap's: one program, account 7.
    assert!(held.piece(7, MIB).is_some());
    assert!(held.piece(7, 160 * MIB).is_some(), "within the budget");
    // A second session's 160 MiB: past 256 for the program, though each
    // session alone is within it (the escape K290 names).
    assert_eq!(held.piece(7, 160 * MIB), None);
    assert_eq!(held.held_by(7), 161 * MIB);
    // What is left fits.
    assert!(held.piece(7, 95 * MIB).is_some());
    assert_eq!(held.piece(7, 4096), None, "the budget spent to the byte");
    assert_eq!(held.budgets.owners(), 1);
}

#[test]
fn another_program_has_a_budget_of_its_own() {
    let mut held = Held::new(256 * MIB);
    assert!(held.piece(1, 200 * MIB).is_some());
    assert_eq!(held.piece(1, 100 * MIB), None);
    assert!(held.piece(2, 200 * MIB).is_some(), "the first program's budget is not the second's");
    assert!(held.piece(2, 56 * MIB).is_some());
    assert_eq!(held.budgets.owners(), 2);
    // A piece bigger than the whole budget: refused, and no owner kept.
    assert_eq!(held.piece(3, 257 * MIB), None);
    assert_eq!(held.budgets.owners(), 2);
}

#[test]
fn pieces_given_back_give_their_bytes_back_and_the_owner_goes_with_the_last() {
    let mut held = Held::new(100 * MIB);
    let a = held.piece(1, 60 * MIB).unwrap();
    let b = held.piece(1, 40 * MIB).unwrap();
    assert_eq!(held.piece(1, MIB), None);
    held.give_back(a);
    assert!(held.piece(1, 60 * MIB).is_some(), "60 MiB given back is 60 MiB to take again");
    held.give_back(b);
    let owner = held.pieces.iter().flatten().next().unwrap().1;
    assert_eq!(held.budgets.bytes(owner), 60 * MIB);
    for at in 0..held.pieces.len() {
        held.give_back(at);
    }
    assert_eq!(held.budgets.owners(), 0);
    // Its place is used again, by whoever comes next, with nothing spent.
    assert!(held.piece(9, 100 * MIB).is_some());
    assert_eq!(held.budgets.owners(), 1);
    // A release of nothing, or twice: nothing.
    held.budgets.release(42, MIB);
}

#[test]
fn a_refusal_is_said_once_an_owner_until_a_piece_is_taken_again() {
    let mut budgets = Budgets::new(10 * MIB);
    let same = |owner: usize| owner == 0;
    assert_eq!(budgets.admit(8 * MIB, same), Admit::Owner(0));
    assert_eq!(budgets.admit(8 * MIB, same), Admit::Over { first: true });
    assert_eq!(budgets.admit(8 * MIB, same), Admit::Over { first: false });
    assert_eq!(budgets.admit(2 * MIB, same), Admit::Owner(0));
    budgets.release(0, 2 * MIB);
    assert_eq!(budgets.admit(8 * MIB, same), Admit::Over { first: true });
}

/// Random programs, each with several sessions, making and giving back
/// pieces: no program ever keeps more than the budget, and a piece that
/// fits in its program's budget is never refused.
#[test]
fn no_program_keeps_more_than_its_budget_in_any_order() {
    let limit = 64 * MIB;
    let mut seed: u64 = 0x5a17_1290;
    let mut next = move |n: u64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) % n
    };
    for _ in 0..200 {
        let mut held = Held::new(limit);
        for _ in 0..400 {
            let account = next(5) as u32;
            if next(3) == 0 {
                let mine: Vec<usize> = (0..held.pieces.len()).filter(|&at| held.pieces[at].is_some_and(|(a, _, _)| a == account)).collect();
                if !mine.is_empty() {
                    let at = mine[next(mine.len() as u64) as usize];
                    held.give_back(at);
                }
            } else {
                let bytes = (1 + next(24)) * MIB;
                let before = held.held_by(account);
                let taken = held.piece(account, bytes).is_some();
                assert_eq!(taken, before + bytes <= limit, "account {account}: {before} held, {bytes} asked");
            }
            for account in 0..5 {
                assert!(held.held_by(account) <= limit);
            }
            // Each owner is one account's: never two programs in one.
            let mut owner_of = vec![None; 64];
            for &(a, o, _) in held.pieces.iter().flatten() {
                match owner_of[o] {
                    None => owner_of[o] = Some(a),
                    Some(other) => assert_eq!(other, a, "owner {o} holds two programs' pieces"),
                }
                assert_eq!(held.budgets.bytes(o), held.held_by(a));
            }
        }
    }
}

#[test]
fn a_passing_failure_is_tried_again_and_takes_pieces() {
    let mut disk = Disk::default();
    let then = disk.wrote(Wrote::Passing);
    assert_eq!(then, Then { say_failing: true, ..Then::default() });
    assert!(disk.failing() && !disk.refusing() && disk.takes_pieces() && disk.wants_timer() && !disk.writes_now());
    assert!(!disk.give_back_after_stores(false), "nothing given back for a failure that passes");
    assert_eq!(disk.wrote(Wrote::Passing), Then::default(), "said once");
    assert_eq!(disk.wrote(Wrote::All), Then { say_again: true, ..Then::default() });
    assert!(!disk.wants_timer() && disk.writes_now());
}

/// A sync refused after every write of its round was answered: the
/// error a restarted file service owes the open file (swap-restart-1) is
/// passing once, and a second before a round is written whole is the
/// disk's.
#[test]
fn a_refused_sync_passes_once_until_a_round_is_written_whole() {
    let mut disk = Disk::default();
    assert_eq!(disk.sync_refused(), Wrote::Passing);
    assert_eq!(disk.wrote(Wrote::Passing), Then { say_failing: true, ..Then::default() });
    assert!(disk.takes_pieces() && !disk.refusing());
    // Refused again: the disk.
    assert_eq!(disk.sync_refused(), Wrote::Lasting);
    assert_eq!(disk.sync_refused(), Wrote::Lasting, "and after");
    // A round written whole: the next refusal passes once again.
    disk.wrote(Wrote::All);
    assert_eq!(disk.sync_refused(), Wrote::Passing);
    // Other failures between do not forget the first refusal.
    disk.wrote(Wrote::Passing);
    disk.wrote(Wrote::Lasting);
    assert_eq!(disk.sync_refused(), Wrote::Lasting);
    // Nothing waiting any more (dropped, given back): forgotten too.
    disk.nothing_waits(None);
    assert_eq!(disk.sync_refused(), Wrote::Passing);
}

#[test]
fn a_full_disk_gives_back_takes_no_piece_and_ends_when_written_or_freed() {
    let mut disk = Disk::default();
    let then = disk.wrote(Wrote::Lasting);
    assert_eq!(then, Then { say_failing: true, say_refusing: true, give_back: true, say_again: false });
    assert!(disk.refusing() && !disk.takes_pieces() && disk.wants_timer());
    assert!(disk.give_back_after_stores(false));
    assert!(!disk.give_back_after_stores(true), "memory short: left for the second's try");
    // A restart of the file service meanwhile: still full, still given back.
    assert_eq!(disk.wrote(Wrote::Passing), Then { give_back: true, ..Then::default() });
    assert!(disk.refusing());
    // Everything given back: the volume is looked at.
    assert_eq!(disk.nothing_waits(None), Then::default());
    assert_eq!(disk.nothing_waits(Some(false)), Then::default());
    assert!(disk.refusing() && !disk.takes_pieces() && disk.wants_timer());
    // A file deleted: room again.
    assert_eq!(disk.nothing_waits(Some(true)), Then { say_again: true, ..Then::default() });
    assert!(!disk.refusing() && disk.takes_pieces() && !disk.wants_timer());
    // Or a write that is taken ends it.
    disk.wrote(Wrote::Lasting);
    assert_eq!(disk.wrote(Wrote::All), Then { say_again: true, ..Then::default() });
    assert!(disk.takes_pieces() && !disk.failing());
    // With nothing refused, room says nothing.
    assert_eq!(disk.nothing_waits(Some(true)), Then::default());
}

/// The cap on pages kept in swapd's memory (mail 492): a full disk and
/// give-backs refused for want of memory. Without it each STORE was kept
/// and the kept pages grew without end; with it swapd stops reading at
/// `max`, the kernel's STOREs stop at the full channel, and it reads
/// again at half.
#[test]
fn pages_kept_stop_at_the_cap_and_reading_starts_again_at_half() {
    assert_eq!(kept::max_pages(4096, 64), 256, "1 MiB of 4 KiB pages");
    assert_eq!(kept::max_pages(65536, 64), 256);
    assert_eq!(kept::max_pages(65536, 128), 512, "four batches at least");
    assert_eq!(kept::max_pages(16384, 64), 256);
    assert!(kept::max_pages(4096, 64) > 64, "a working disk's batch never meets it");
    // swapd's own batches (BATCH_BYTES, 256 KiB): four, 1 MiB, in every
    // page size.
    for page in [4096u64, 16384, 65536] {
        let batch = (256 << 10) / page as usize;
        assert_eq!(kept::max_pages(page, batch), 4 * batch, "{page}-byte pages");
        assert_eq!(kept::max_pages(page, batch) as u64 * page, 1 << 20);
    }

    let mut k = Kept::new(8);
    // The kernel's side: each read STORE adds a page while give-backs
    // are refused (no memory) and the disk refuses.
    let mut pending = 0;
    let mut said = 0;
    let mut reads = 0;
    for _ in 0..100 {
        let (read, say) = k.reads(pending);
        said += usize::from(say);
        if !read {
            break;
        }
        pending += 1;
        reads += 1;
    }
    assert_eq!(pending, 8, "never more than max kept");
    assert_eq!(reads, 8);
    assert_eq!(said, 1, "the stop said once");
    assert!(k.stopped());
    assert_eq!(k.reads(pending), (false, false), "stopped stays stopped, said no more");
    assert_eq!(k.reads(0), (false, false), "only `resumes` starts reading again");
    // Memory comes free: some given back - not enough yet.
    assert!(!k.resumes(5));
    assert!(!k.resumes(8));
    assert!(k.stopped());
    // Half: reading starts again, said once.
    assert!(k.resumes(4));
    assert!(!k.stopped());
    assert!(!k.resumes(0), "not stopped: nothing to start");
    assert_eq!(k.reads(4), (true, false));
    // A second stop is said again.
    assert_eq!(k.reads(8), (false, true));
    // Below max, never stopped.
    let mut k = Kept::new(8);
    assert_eq!(k.reads(7), (true, false));
    assert!(!k.resumes(7));
    // A max too small to halve is raised.
    assert_eq!(Kept::new(0).max(), 2);
}

/// swap-margin-1: after a write takes some of the pages kept, reading
/// starts again under the cap, quietly - the kernel must see pages taken
/// between a slow file service's writes - and only half said again.
#[test]
fn reading_starts_again_under_the_cap_after_a_write_said_only_at_half() {
    let mut k = Kept::new(8);
    assert_eq!(k.reads(8), (false, true), "the first stop said");
    assert!(!k.room(8), "nothing taken: still stopped");
    assert!(k.stopped());
    assert!(k.room(7), "one taken: read again");
    assert!(!k.stopped());
    assert!(!k.room(7), "not stopped: nothing to start");
    assert_eq!(k.reads(7), (true, false));
    assert_eq!(k.reads(8), (false, false), "the stop after a quiet start not said");
    assert!(k.room(6));
    assert!(k.resumes(4), "half: said, the episode over");
    assert!(!k.resumes(4), "and said once");
    assert_eq!(k.reads(8), (false, true), "a new stop said again");
    // At half while stopped, as before.
    assert!(k.resumes(3));
    assert!(!k.stopped());
}
