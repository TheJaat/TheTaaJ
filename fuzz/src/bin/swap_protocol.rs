//! swapd's input (swap-limits-1): what any program given "swap" may send
//! it - a request on "swap" or a session's channel (`protocols::swap`) -
//! and what a program may send on its own session's pager channel, which
//! swapd reads as the kernel's (`abi::pager`). Then the budget per
//! program (K290) and the disk's state (K288), driven by the rest of the
//! bytes as a hostile program would: pieces of any size from any of a
//! few programs, given back in any order, writes failing any way.
//!
//! What must hold: no panic; a request decoded is written back to the
//! same bytes; no program keeps more than its budget, a piece that fits
//! is never refused, and every owner is one program's; swap is full
//! exactly while the disk refuses for good, and takes pieces otherwise;
//! never more pages kept in swapd's memory than its cap, and reading
//! stopped only while more than half the cap are kept (mail 492).
#![no_main]
use protocols::swap::{self, Request};
use swapkeep::budget::{Admit, Budgets};
use swapkeep::disk::{Disk, Wrote};
use swapkeep::kept::Kept;

fn round_trip(message: &[u8]) {
    let Some(request) = Request::decode(message) else { return };
    let mut out = [0u8; 64];
    let length = match request {
        Request::Version(r) => r.encode(&mut out),
        Request::Memory(r) => r.encode(&mut out),
        Request::Ping(r) => r.encode(&mut out),
        Request::Heap(r) => r.encode(&mut out),
        Request::Piece(r) => r.encode(&mut out),
        Request::LiveMemory(r) => r.encode(&mut out),
        Request::HeapSession(r) => r.encode(&mut out),
    }
    .expect("a request decoded fits again");
    assert_eq!(&out[..length], message, "decoded, then written: not the same bytes");
}

fuzz::fuzz_target!(|data: &[u8]| {
    let (message, rest) = data.split_at(data.len().min(usize::from(data.first().copied().unwrap_or(0) & 31)));
    round_trip(message);
    let _ = swap::Given::decode(message);
    let _ = swap::Kept::decode(message);
    if let Some((kind, key, offset)) = abi::pager::decode(message) {
        assert_eq!(&abi::pager::encode(kind, key, offset)[..], &message[..abi::pager::HEADER]);
    }

    // The budget: one byte each step - which program (0-3), and what.
    const MIB: u64 = 1 << 20;
    let limit = 16 * MIB;
    let mut budgets = Budgets::new(limit);
    // Each piece held: (program, owner, bytes).
    let mut held: Vec<(u8, usize, u64)> = Vec::new();
    let mut disk = Disk::default();
    let mut kept = Kept::new(8);
    let mut pending = 0usize;
    for &step in rest {
        // Pages kept (mail 492): a STORE read if swapd reads, or some of
        // those kept gone (written, given back, dropped).
        if step & 0x40 == 0 {
            if kept.reads(pending).0 {
                pending += 1;
            }
        } else {
            pending = pending.saturating_sub(usize::from(step & 15));
            kept.resumes(pending);
            assert!(!kept.stopped() || pending > kept.max() / 2, "still stopped at half the cap");
        }
        assert!(pending <= kept.max(), "more kept than the cap");
        let program = step & 3;
        match step >> 2 & 3 {
            0 | 1 => {
                let bytes = u64::from(step >> 4) * MIB + 4096;
                let before: u64 = held.iter().filter(|p| p.0 == program).map(|p| p.2).sum();
                let admitted = budgets.admit(bytes, |owner| held.iter().find(|p| p.1 == owner).is_some_and(|p| p.0 == program));
                match admitted {
                    Admit::Owner(owner) => held.push((program, owner, bytes)),
                    Admit::Over { .. } => {}
                }
                assert_eq!(matches!(admitted, Admit::Owner(_)), before + bytes <= limit, "a piece refused that fits, or taken past the budget");
            }
            2 => {
                if !held.is_empty() {
                    let (_, owner, bytes) = held.remove(usize::from(step >> 4) % held.len());
                    budgets.release(owner, bytes);
                }
            }
            _ => {
                let then = match step >> 4 {
                    0..=5 => disk.wrote(Wrote::All),
                    6..=9 => disk.wrote(Wrote::Passing),
                    10..=12 => disk.wrote(Wrote::Lasting),
                    n => disk.nothing_waits(Some(n & 1 == 0)),
                };
                assert!(!then.give_back || disk.refusing(), "given back while the disk takes pages");
                assert_eq!(disk.takes_pieces(), !disk.refusing());
                assert!(!disk.refusing() || disk.wants_timer(), "full with nothing to see when it has room");
            }
        }
        for program in 0..4 {
            let total: u64 = held.iter().filter(|p| p.0 == program).map(|p| p.2).sum();
            assert!(total <= limit);
        }
        for p in &held {
            assert!(held.iter().filter(|q| q.1 == p.1).all(|q| q.0 == p.0), "two programs in one owner");
            assert_eq!(budgets.bytes(p.1), held.iter().filter(|q| q.0 == p.0).map(|q| q.2).sum::<u64>());
        }
    }
});
