//! Taking entries out of a list under its lock, and saying which went
//! (k45-tty-1's second review): spawn.rs's `prune` closes only the group
//! handles its own call took out, so that two threads pruning at once
//! never close one handle twice. Kept apart, with no dependency, so that
//! it is tested on the host (`rustc --test`, the journal says how).

use alloc::vec::Vec;

/// Removes from `list` every entry `goes` says goes, and returns what
/// `what` says of each one removed, in the list's order. An entry
/// already taken out by another call is not in `list` any more, so it is
/// never returned twice.
pub(crate) fn take_out<T, W>(list: &mut Vec<T>, goes: impl Fn(&T) -> bool, what: impl Fn(&T) -> W) -> Vec<W> {
    let mut removed = Vec::new();
    list.retain(|entry| {
        if goes(entry) {
            removed.push(what(entry));
            false
        } else {
            true
        }
    });
    removed
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn what_was_taken_out_is_said_once() {
        // Two prunes that both judged handle 7 over: only the first takes
        // it out, so only the first closes it.
        let mut list = vec![(Some(1), 5), (None, 7), (None, 9)];
        let over = [7];
        let first = take_out(&mut list, |&(child, group)| child.is_none() && over.contains(&group), |&(_, group)| group);
        let second = take_out(&mut list, |&(child, group)| child.is_none() && over.contains(&group), |&(_, group)| group);
        assert_eq!(first, vec![7]);
        assert_eq!(second, Vec::<i32>::new());
        assert_eq!(list, vec![(Some(1), 5), (None, 9)]);
    }
}
