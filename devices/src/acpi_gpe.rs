//! ACPI general-purpose events (gpe-1): the firmware's interrupts other
//! than the fixed ones (the power button's PM1). Each GPE is a bit in a
//! GPE block: status bytes in the block's first half (write 1 to clear),
//! enable bytes in its second. When an enabled one's status is set, the
//! SCI is raised, and the OS runs what the GPE is for:
//!
//! - `\_GPE._Lxx` (level) or `\_GPE._Exx` (edge), xx its number in hex;
//! - the embedded controller's, named by its `_GPE`: the EC's query
//!   (`acpi_ec`), whose answer is the `_Qxx` to run.
//!
//! The order is the difference between the two kinds (ACPI 6.5,
//! 5.6.4): an **edge** GPE's status is cleared *before* its method runs,
//! so an edge that comes while it runs is kept for the next SCI; a
//! **level** GPE's *after*, because its source still holds the level
//! until the method has dealt with it - cleared before, it would be set
//! again at once and its method run twice. Hence two steps: `take`
//! (finds what fired, clears the edges) and `finish` (clears the
//! levels), with the methods run in between.
//!
//! A level GPE whose method does not quiet its source would raise the
//! SCI for ever: after `STORM` firings within `STORM_TICKS` it is
//! disabled, and said.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use crate::acpi_ec::Ports;

/// One GPE block: its port, its length in bytes (status half, enable
/// half), the number of its first event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
    pub port: u16,
    pub length: u8,
    pub base: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Level,
    Edge,
}

/// What a GPE is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Handler {
    /// `_Lxx` or `_Exx`: its path, and so its kind.
    Method(String, Kind),
    /// The embedded controller's (its `_GPE`): query it. Cleared before,
    /// as an edge: SCI_EVT, not the GPE's status, says whether more
    /// wait, and each query is answered once.
    Ec,
}

impl Handler {
    pub fn kind(&self) -> Kind {
        match self {
            Handler::Method(_, kind) => *kind,
            Handler::Ec => Kind::Edge,
        }
    }
}

/// Firings of one GPE within STORM_TICKS that make a storm.
pub const STORM: u32 = 100;
/// 1 s, in 10 ms ticks.
pub const STORM_TICKS: u64 = 100;

#[derive(Clone, Debug, Default)]
pub struct Gpes {
    pub blocks: Vec<Block>,
    pub handlers: BTreeMap<u32, Handler>,
    /// Per GPE: when its window began, and firings in it.
    window: BTreeMap<u32, (u64, u32)>,
    /// Disabled for storming.
    pub stormed: Vec<u32>,
    /// Firings handled, all GPEs.
    pub fired: u64,
}

/// One GPE that fired, as `take` gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fired {
    pub number: u32,
    pub handler: Handler,
}

impl Gpes {
    pub fn new(blocks: Vec<Block>) -> Gpes {
        Gpes { blocks, ..Gpes::default() }
    }

    /// GPE `n`'s status port, enable port and bit.
    fn locate(&self, n: u32) -> Option<(u16, u16, u8)> {
        self.blocks.iter().find_map(|b| {
            let half = u32::from(b.length / 2);
            let i = n.checked_sub(b.base).filter(|&i| i < half * 8)?;
            let byte = (i / 8) as u16;
            Some((b.port + byte, b.port + half as u16 + byte, 1 << (i % 8)))
        })
    }

    /// Every GPE disabled and its status cleared: the state to start
    /// from (the firmware may have left some enabled).
    pub fn reset(&self, p: &mut dyn Ports) {
        for b in &self.blocks {
            let half = u16::from(b.length / 2);
            for i in 0..half {
                p.outb(b.port + half + i, 0);
                p.outb(b.port + i, 0xFF);
            }
        }
    }

    pub fn set_enabled(&self, p: &mut dyn Ports, n: u32, on: bool) -> bool {
        let Some((_, enable, bit)) = self.locate(n) else { return false };
        let v = p.inb(enable);
        p.outb(enable, if on { v | bit } else { v & !bit });
        true
    }

    /// Status write-1-to-clear: only this GPE's bit.
    pub fn clear(&self, p: &mut dyn Ports, n: u32) {
        if let Some((status, _, bit)) = self.locate(n) {
            p.outb(status, bit);
        }
    }

    /// The handlers named in the namespace: `\_GPE._Lxx` and `_Exx`
    /// (paths as the interpreter gives them, `\_GPE._E02`). Not those
    /// outside the blocks.
    pub fn methods<'a>(&self, names: impl Iterator<Item = &'a str>) -> Vec<(u32, Handler)> {
        let mut found = Vec::new();
        for path in names {
            let Some(name) = path.strip_prefix("\\_GPE.") else { continue };
            let kind = match name.as_bytes() {
                [b'_', b'L', ..] => Kind::Level,
                [b'_', b'E', ..] => Kind::Edge,
                _ => continue,
            };
            let Ok(n) = u32::from_str_radix(&name[2..], 16) else { continue };
            if name.len() == 4 && self.locate(n).is_some() {
                found.push((n, Handler::Method(path.into(), kind)));
            }
        }
        found
    }

    /// `n` handled by `handler`, and enabled. False if no block has it.
    pub fn install(&mut self, p: &mut dyn Ports, n: u32, handler: Handler) -> bool {
        if !self.set_enabled(p, n, true) {
            return false;
        }
        self.handlers.insert(n, handler);
        true
    }

    /// The GPEs that fired (status and enable both set) and have a
    /// handler, in number order; each edge one cleared now. One with no
    /// handler (it should not be enabled) is cleared and disabled.
    /// `now`: ticks, for storms.
    pub fn take(&mut self, p: &mut dyn Ports, now: u64) -> Vec<Fired> {
        let mut fired = Vec::new();
        for b in self.blocks.clone() {
            let half = u16::from(b.length / 2);
            for i in 0..half {
                let set = p.inb(b.port + i) & p.inb(b.port + half + i);
                for bit in 0..8 {
                    if set & (1 << bit) == 0 {
                        continue;
                    }
                    let n = b.base + u32::from(i) * 8 + bit;
                    let Some(handler) = self.handlers.get(&n).cloned() else {
                        self.set_enabled(p, n, false);
                        self.clear(p, n);
                        continue;
                    };
                    if handler.kind() == Kind::Edge {
                        self.clear(p, n);
                    }
                    fired.push(Fired { number: n, handler });
                }
            }
        }
        for f in &fired {
            let w = self.window.entry(f.number).or_insert((now, 0));
            if now.saturating_sub(w.0) >= STORM_TICKS {
                *w = (now, 0);
            }
            w.1 += 1;
        }
        self.fired += fired.len() as u64;
        fired
    }

    /// After a wake from S3 (wake-why-1, K18): every GPE whose status bit
    /// is set, enabled or not - the wake left the blocks' enables lost,
    /// but the status of what woke it standing. Read only, nothing
    /// cleared: `rearm` clears them after. In number order.
    pub fn set_status(&self, p: &mut dyn Ports) -> Vec<u32> {
        let mut set = Vec::new();
        for b in &self.blocks {
            for i in 0..u16::from(b.length / 2) {
                let bits = p.inb(b.port + i);
                set.extend((0..8).filter(|bit| bits & (1 << bit) != 0).map(|bit| b.base + u32::from(i) * 8 + bit));
            }
        }
        set.sort_unstable();
        set
    }

    /// After S3 (suspend-1): the blocks lost their enables, and what
    /// fired while asleep is stale - all cleared and disabled, then each
    /// GPE with a handler enabled again. A storm's GPE stays off: it has
    /// no handler any more.
    pub fn rearm(&self, p: &mut dyn Ports) -> usize {
        self.reset(p);
        self.handlers.keys().filter(|&&n| self.set_enabled(p, n, true)).count()
    }

    /// After the methods have run: each level one cleared; a GPE that
    /// has fired STORM times in STORM_TICKS disabled. The GPEs disabled
    /// now.
    pub fn finish(&mut self, p: &mut dyn Ports, fired: &[Fired]) -> Vec<u32> {
        let mut stopped = Vec::new();
        for f in fired {
            if f.handler.kind() == Kind::Level {
                self.clear(p, f.number);
            }
            if self.window.get(&f.number).is_some_and(|w| w.1 >= STORM) && !self.stormed.contains(&f.number) {
                self.set_enabled(p, f.number, false);
                self.handlers.remove(&f.number);
                self.stormed.push(f.number);
                stopped.push(f.number);
            }
        }
        stopped
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::vec;

    /// A GPE block of 4 bytes (2 status, 2 enable) at 0x620, as QEMU's
    /// q35 has 16: 16 events. Sources: a level source holds its status
    /// set until "dealt with"; an edge sets it once. Every access is
    /// logged, to check the order.
    struct Sim {
        status: [u8; 2],
        enable: [u8; 2],
        /// Level sources still asserting, by GPE number.
        level: Vec<u32>,
        log: Vec<(&'static str, u32)>,
    }

    const PORT: u16 = 0x620;

    impl Sim {
        fn new() -> Sim {
            Sim { status: [0; 2], enable: [0; 2], level: Vec::new(), log: Vec::new() }
        }
        fn raise(&mut self, n: u32) {
            self.status[(n / 8) as usize] |= 1 << (n % 8);
        }
    }

    impl Ports for Sim {
        fn inb(&mut self, port: u16) -> u8 {
            match port - PORT {
                i @ 0..=1 => self.status[i as usize],
                i @ 2..=3 => self.enable[i as usize - 2],
                _ => panic!("port {port:#x}"),
            }
        }
        fn outb(&mut self, port: u16, value: u8) {
            match port - PORT {
                i @ 0..=1 => {
                    for bit in 0..8 {
                        if value & (1 << bit) != 0 {
                            let n = u32::from(i) * 8 + bit;
                            self.log.push(("clear", n));
                        }
                    }
                    self.status[i as usize] &= !value;
                    // A level source still asserting sets it again.
                    for &n in &self.level.clone() {
                        if n / 8 == u32::from(i) {
                            self.status[i as usize] |= 1 << (n % 8);
                        }
                    }
                }
                i @ 2..=3 => self.enable[i as usize - 2] = value,
                _ => panic!("port {port:#x}"),
            }
        }
    }

    fn gpes() -> Gpes {
        Gpes::new(vec![Block { port: PORT, length: 4, base: 0 }])
    }

    #[test]
    fn methods_are_found_by_name_and_kind() {
        let g = gpes();
        let names = ["\\_GPE._E02", "\\_GPE._L0A", "\\_GPE._L40", "\\_GPE.XYZW", "\\_SB_._L01", "\\_GPE._EZZ"];
        let found = g.methods(names.iter().copied());
        assert_eq!(found, vec![(2, Handler::Method("\\_GPE._E02".into(), Kind::Edge)), (0x0A, Handler::Method("\\_GPE._L0A".into(), Kind::Level))], "0x40 is past the block");
    }

    /// wake-why-1: what woke the machine read from the status alone -
    /// enabled or not - and nothing cleared or written.
    #[test]
    fn the_set_status_bits_are_read_without_clearing() {
        let mut sim = Sim::new();
        let g = Gpes::new(vec![Block { port: PORT, length: 4, base: 0x10 }]);
        sim.raise(13);
        sim.raise(2);
        assert_eq!(g.set_status(&mut sim), vec![0x12, 0x1D], "numbered from the block's base");
        assert_eq!(g.set_status(&mut sim), vec![0x12, 0x1D], "read twice: still set");
        assert!(sim.log.is_empty(), "nothing cleared");
        assert_eq!(sim.enable, [0, 0], "no enable touched");
    }

    #[test]
    fn reset_disables_and_clears_all() {
        let mut sim = Sim::new();
        sim.enable = [0xFF, 0x01];
        sim.status = [0x11, 0x80];
        gpes().reset(&mut sim);
        assert_eq!((sim.enable, sim.status), ([0, 0], [0, 0]));
    }

    #[test]
    fn an_edge_is_cleared_before_its_method_and_a_new_one_kept() {
        let mut sim = Sim::new();
        let mut g = gpes();
        assert!(g.install(&mut sim, 2, Handler::Method("\\_GPE._E02".into(), Kind::Edge)));
        assert_eq!(sim.enable, [0x04, 0]);
        sim.raise(2);
        let fired = g.take(&mut sim, 0);
        assert_eq!(fired, vec![Fired { number: 2, handler: Handler::Method("\\_GPE._E02".into(), Kind::Edge) }]);
        assert_eq!(sim.log, vec![("clear", 2)], "cleared at take, before the method");
        // While the method runs, the edge comes again: it must stay set.
        sim.raise(2);
        assert!(g.finish(&mut sim, &fired).is_empty());
        assert_eq!(sim.log, vec![("clear", 2)], "finish does not clear an edge");
        assert_eq!(g.take(&mut sim, 1).len(), 1, "the edge during the method was not lost");
    }

    #[test]
    fn a_level_is_cleared_after_its_method() {
        let mut sim = Sim::new();
        let mut g = gpes();
        g.install(&mut sim, 0x0A, Handler::Method("\\_GPE._L0A".into(), Kind::Level));
        sim.level.push(0x0A);
        sim.raise(0x0A);
        let fired = g.take(&mut sim, 0);
        assert_eq!(fired.len(), 1);
        assert!(sim.log.is_empty(), "not cleared before the method");
        // The method deals with the source: the level drops.
        sim.level.clear();
        g.finish(&mut sim, &fired);
        assert_eq!(sim.log, vec![("clear", 0x0A)]);
        assert_eq!(sim.status, [0, 0], "cleared for good: the source is quiet");
        assert!(g.take(&mut sim, 1).is_empty());
    }

    #[test]
    fn a_level_that_never_quiets_is_stopped_as_a_storm() {
        let mut sim = Sim::new();
        let mut g = gpes();
        g.install(&mut sim, 9, Handler::Method("\\_GPE._L09".into(), Kind::Level));
        sim.level.push(9);
        sim.raise(9);
        let mut stopped = Vec::new();
        for t in 0..STORM as u64 {
            let fired = g.take(&mut sim, t / 10);
            assert_eq!(fired.len(), 1);
            stopped = g.finish(&mut sim, &fired);
        }
        assert_eq!(stopped, vec![9]);
        assert_eq!(sim.enable, [0, 0], "disabled");
        assert!(g.take(&mut sim, 20).is_empty(), "no more firings");
        assert_eq!(g.stormed, vec![9]);
    }

    #[test]
    fn firings_spread_out_are_no_storm() {
        let mut sim = Sim::new();
        let mut g = gpes();
        g.install(&mut sim, 1, Handler::Method("\\_GPE._E01".into(), Kind::Edge));
        for t in 0..300u64 {
            sim.raise(1);
            let fired = g.take(&mut sim, t * 5); // 20 a second
            assert!(g.finish(&mut sim, &fired).is_empty());
        }
        assert_eq!(g.fired, 300);
    }

    #[test]
    fn the_ec_is_handled_as_an_edge_and_a_stray_gpe_turned_off() {
        let mut sim = Sim::new();
        let mut g = gpes();
        g.install(&mut sim, 0x0F, Handler::Ec);
        sim.raise(0x0F);
        // A GPE enabled by someone else, with no handler.
        sim.enable[0] |= 1 << 3;
        sim.raise(3);
        let fired = g.take(&mut sim, 0);
        assert_eq!(fired, vec![Fired { number: 0x0F, handler: Handler::Ec }]);
        assert_eq!(sim.log, vec![("clear", 3), ("clear", 0x0F)]);
        assert_eq!(sim.enable[0] & (1 << 3), 0, "the stray one disabled");
    }

    #[test]
    fn after_a_sleep_the_handled_ones_are_enabled_again_and_a_storm_stays_off() {
        let mut sim = Sim::new();
        let mut g = gpes();
        g.install(&mut sim, 0x02, Handler::Method("\\_GPE._E02".into(), Kind::Edge));
        g.install(&mut sim, 0x0F, Handler::Ec);
        g.install(&mut sim, 0x0A, Handler::Method("\\_GPE._L0A".into(), Kind::Level));
        // 0x0A storms: STORM firings in a window.
        for t in 0..STORM {
            sim.raise(0x0A);
            let fired = g.take(&mut sim, u64::from(t));
            g.finish(&mut sim, &fired);
        }
        assert!(!g.handlers.contains_key(&0x0A));
        // S3: the enables lost, a stale status left.
        sim.enable = [0, 0];
        sim.status = [0x04, 0x00];
        assert_eq!(g.rearm(&mut sim), 2);
        assert_eq!(sim.enable, [1 << 2, 1 << 7], "0x02 and 0x0F on; 0x0A off");
        assert_eq!(sim.status, [0, 0], "the stale status cleared");
    }

    #[test]
    fn a_second_block_counts_from_its_base() {
        let mut sim = Sim::new();
        let g = Gpes::new(vec![Block { port: 0x1880, length: 32, base: 0 }, Block { port: PORT, length: 4, base: 0x80 }]);
        assert!(g.set_enabled(&mut sim, 0x81, true));
        assert_eq!(sim.enable, [0x02, 0]);
        assert_eq!(g.locate(0x7F), Some((0x1880 + 15, 0x1880 + 16 + 15, 0x80)));
        assert_eq!(g.locate(0x90), None);
    }
}
