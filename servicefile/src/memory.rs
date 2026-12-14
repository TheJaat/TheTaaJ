//! Whom the memory manager ends when the machine has no memory left
//! (K86, memory-manager-1): the choice alone, for `memd` and the tests.

use abi::memory_manager::Holder;

/// A program with less is not worth ending: what is short is elsewhere.
pub const WORTH: u64 = 1 << 20;

/// Which of `holders` to end, if any is worth it.
///
/// Never a system process: keeper, init or a service. (Not "what is no
/// further from the kernel than memd": init starts the shell's programs
/// as well, so they are as near as the services. memd's first boot found
/// no program to end.)
///
/// The one that has the most; but a program that is asking for more now
/// goes before one that has up to twice as much and asks for nothing: an
/// editor that has held its file for an hour is not what ran the
/// machine out. Of two that have the same, the one started last.
pub fn choose(holders: impl Iterator<Item = Holder> + Clone) -> Option<Holder> {
    let programs = holders.filter(|holder| !holder.system && holder.memory >= WORTH);
    let most = |holder: &Holder| (holder.memory, holder.pid);
    let largest = programs.clone().max_by_key(most)?;
    let asking = programs.filter(|holder| holder.waiting > 0).max_by_key(most);
    Some(asking.filter(|asking| asking.memory >= largest.memory / 2).unwrap_or(largest))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1 << 20;

    /// A program, as the shell has init start it.
    fn holder(pid: u64, mib: u64, waiting: u64) -> Holder {
        Holder { pid, name: [0; 16], memory: mib * MIB, system: false, waiting }
    }

    fn service(pid: u64, mib: u64, waiting: u64) -> Holder {
        Holder { system: true, ..holder(pid, mib, waiting) }
    }

    /// keeper, init, the file service; then `programs`.
    fn chosen(programs: &[Holder]) -> Option<u64> {
        let system = [service(1, 1, 0), service(2, 4, 0), service(3, 900, 1)];
        choose(system.iter().chain(programs).copied()).map(|holder| holder.pid)
    }

    #[test]
    fn a_service_is_never_chosen_however_much_it_has() {
        assert_eq!(chosen(&[]), None);
        assert_eq!(chosen(&[holder(20, 2, 0)]), Some(20));
        assert_eq!(chosen(&[service(30, 800, 1), holder(20, 2, 0)]), Some(20));
    }

    #[test]
    fn the_one_with_the_most_is_chosen() {
        assert_eq!(chosen(&[holder(20, 50, 0), holder(21, 300, 0), holder(22, 100, 0)]), Some(21));
        assert_eq!(chosen(&[holder(20, 50, 2), holder(21, 300, 1), holder(22, 299, 1)]), Some(21));
    }

    #[test]
    fn one_that_asks_goes_before_a_quiet_one_up_to_twice_its_size() {
        let quiet = holder(20, 200, 0);
        assert_eq!(chosen(&[quiet, holder(21, 100, 1)]), Some(21));
        assert_eq!(chosen(&[holder(21, 100, 1), quiet]), Some(21));
        assert_eq!(chosen(&[quiet, holder(21, 99, 1)]), Some(20));
        // A service that asks is nobody's fault but the programs'.
        assert_eq!(chosen(&[quiet, holder(21, 150, 0)]), Some(20));
    }

    #[test]
    fn of_two_alike_the_last_started() {
        assert_eq!(chosen(&[holder(21, 100, 1), holder(20, 100, 1)]), Some(21));
        assert_eq!(chosen(&[holder(20, 100, 0), holder(21, 100, 0)]), Some(21));
    }

    #[test]
    fn programs_too_small_to_matter_are_left_alone() {
        let tiny = |pid| Holder { memory: WORTH - 1, ..holder(pid, 0, 1) };
        assert_eq!(chosen(&[tiny(20), tiny(21)]), None);
        assert_eq!(chosen(&[tiny(20), Holder { memory: WORTH, ..tiny(21) }]), Some(21));
    }
}
