//! The order init stops the services in at a shutdown (stop-order-1).
//!
//! Reverse start order alone was not enough. It stopped each service
//! before the ones started before it, which holds for what a file says
//! it needs at its start: fs's `disk` was started first, so it is
//! stopped after fs. But some names come later. `mnt` was started before
//! `usbstorage`, and uses its `usb.disk` once a stick is put in. So at a
//! poweroff usbstorage was stopped, and flushed the stick (k16-1), while
//! mnt still had the stick's volume mounted. Whatever mnt wrote as it
//! stopped reached no driver (mnt-usb-off-1's boot: usbstorage stopped
//! 64 lines before mnt).
//!
//! So the services are taken in reverse start order, as before, and
//! before each is stopped, every service still running that uses a name
//! it serves is stopped first (and theirs before them, the same way).
//! Nothing else moves: a service no one uses - the registry, started
//! first - is still stopped last. A cycle (two services each using the
//! other's names) is broken where it is met: a service already being
//! stopped is not waited for, so a shutdown never waits on an order
//! that cannot be met.

use alloc::vec::Vec;

use crate::Service;

/// Whether `user` uses a name `server` serves, as far as their files
/// tell (init's `uses_names_of` adds a USB stick's names, which come at
/// run time): a shutdown stops `user` first. `user_has_names`: whether
/// init gave `user` a channel to the registry - every service with a
/// `uses` line or a heap that may be swapped (k286-2).
///
/// - A heap that may be swapped (swap-default-1) uses swapd's "swap":
///   stopped first, so no service loses its heap's pages as it saves.
///   So every service that does not say `swap no` is stopped before
///   swapd - and so before everything swapd outlives, logd among them
///   (logd-stop-1: vconsole was one, and was stopped before the logd
///   that writes the log on it; it says `swap no` since).
/// - A handle granted that `server` serves its name through - swapd's
///   `grant files.out`: swapd writes the pages it keeps through fs, so
///   fs is stopped after it (swapd-safe-1); logd's `grant files.out`
///   likewise keeps fs running until logd has written its last lines.
/// - A name in its `uses` lines.
pub fn uses_names_of(user: &Service, user_has_names: bool, server: &Service) -> bool {
    let swaps = user_has_names && user.swap && server.serves.iter().any(|serve| serve.name == "swap");
    let granted = user.grants.iter().any(|grant| server.serves.iter().any(|serve| serve.handle == grant.handle));
    swaps || granted || user.uses.iter().any(|&name| server.serves.iter().any(|serve| serve.name == name))
}

/// The order to stop `count` services in, by their indices in start
/// order. `uses(a, b)`: whether service `a` uses a name service `b`
/// serves - `a` must be stopped first.
pub fn stop_order(count: usize, uses: impl Fn(usize, usize) -> bool) -> Vec<usize> {
    // 0 running, 1 being stopped (its users first), 2 stopped.
    let mut state = alloc::vec![0u8; count];
    let mut order = Vec::with_capacity(count);
    for service in (0..count).rev() {
        stop(service, count, &uses, &mut state, &mut order);
    }
    order
}

/// Stops `service`'s users, the last started first, then it. At most
/// `count` deep: each call marks one service.
fn stop(service: usize, count: usize, uses: &impl Fn(usize, usize) -> bool, state: &mut [u8], order: &mut Vec<usize>) {
    if state[service] != 0 {
        return;
    }
    state[service] = 1;
    for user in (0..count).rev() {
        if user != service && state[user] == 0 && uses(user, service) {
            stop(user, count, uses, state, order);
        }
    }
    state[service] = 2;
    order.push(service);
}

#[cfg(test)]
mod tests {
    use super::stop_order;
    use alloc::vec;
    use alloc::vec::Vec;

    #[test]
    fn with_no_uses_it_is_reverse_start_order() {
        assert_eq!(stop_order(4, |_, _| false), vec![3, 2, 1, 0]);
        assert_eq!(stop_order(0, |_, _| false), Vec::<usize>::new());
    }

    #[test]
    fn a_user_started_earlier_stops_before_what_it_uses() {
        // 0 registry, 1 fs, 2 mnt, 3 usbstorage, 4 shell: mnt uses
        // usbstorage's usb.disk, the shell uses fs.
        let uses = |a: usize, b: usize| matches!((a, b), (2, 3) | (4, 1));
        assert_eq!(stop_order(5, uses), vec![4, 2, 3, 1, 0]);
    }

    #[test]
    fn a_chain_is_stopped_from_its_far_end() {
        // 0 uses 1, 1 uses 2, 2 uses 3: started in that order, which
        // reverse start order would stop the wrong way round.
        let uses = |a: usize, b: usize| b == a + 1;
        assert_eq!(stop_order(4, uses), vec![0, 1, 2, 3]);
    }

    #[test]
    fn a_cycle_is_broken_where_it_is_met_and_the_first_started_stays_last() {
        // 0 (the registry) is used by no one; 1 and 2 use each other.
        let uses = |a: usize, b: usize| matches!((a, b), (1, 2) | (2, 1));
        let order = stop_order(3, uses);
        assert_eq!(order.len(), 3);
        assert_eq!(order[2], 0, "the registry is still last");
    }

    #[test]
    fn what_a_file_says_orders_the_stop() {
        use super::uses_names_of;
        let file = |name, text| crate::service(name, text).unwrap();
        let swapd = file("swapd", "swap no the pager\ngrant files.out send\nserves swap swap.out send\n");
        let fs = file("fs", "swap no on swap's path\nserves files files.out send\n");
        let logd = file("logd", "swap no the log\ngrant files.out send delegable\ngrant vconsole.writes.tx send receive\n");
        let vconsole = file("vconsole", "swap no the log's way out\ngrant vconsole.writes.rx receive send\n");
        let swapping = file("tmp", "serves tmp tmp.out send\n");
        let shell = file("shell", "grant names send\nuses tmp files\n");
        // A heap that may be swapped uses swapd - given the registry's
        // channel; `swap no` does not.
        assert!(uses_names_of(&swapping, true, &swapd));
        assert!(!uses_names_of(&swapping, false, &swapd));
        assert!(!uses_names_of(&vconsole, true, &swapd));
        assert!(!uses_names_of(&logd, true, &swapd));
        // A handle granted that the server serves through: logd and swapd
        // before fs.
        assert!(uses_names_of(&logd, true, &fs));
        assert!(uses_names_of(&swapd, true, &fs));
        assert!(!uses_names_of(&fs, true, &logd));
        // Two ends of one channel are no name served: logd and vconsole
        // are ordered by their start (vconsole first, so stopped after).
        assert!(!uses_names_of(&logd, true, &vconsole));
        assert!(!uses_names_of(&vconsole, true, &logd));
        // `uses` lines.
        assert!(uses_names_of(&shell, true, &swapping));
        assert!(uses_names_of(&shell, true, &fs));
        assert!(!uses_names_of(&swapping, true, &shell));
    }

    #[test]
    fn a_service_using_its_own_name_is_no_cycle() {
        assert_eq!(stop_order(2, |a, b| a == b), vec![1, 0]);
    }

    #[test]
    fn every_service_once_and_each_user_first_where_there_is_no_cycle() {
        for count in 0..12 {
            // Only later-started services use earlier ones' names here,
            // or earlier ones later ones', never both: no cycle.
            let uses = |a: usize, b: usize| a < b && (a * 7 + b * 3) % 5 == 0;
            let order = stop_order(count, uses);
            let mut sorted = order.clone();
            sorted.sort_unstable();
            assert_eq!(sorted, (0..count).collect::<Vec<_>>());
            let at = |i: usize| order.iter().position(|&x| x == i).unwrap();
            for a in 0..count {
                for b in 0..count {
                    if a != b && uses(a, b) {
                        assert!(at(a) < at(b), "{a} uses {b}: stopped first ({order:?})");
                    }
                }
            }
        }
    }
}
