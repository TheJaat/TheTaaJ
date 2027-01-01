//! The order swapd serves its pager channels in (reclaim-recency-1), as
//! a state swapd's loop and the host tests both drive.
//!
//! A page-in (FILL) has a program waiting on it; a STORE has none - the
//! kernel freed the page's frame as it sent it. So a FILL is answered as
//! soon as it is read, and the STOREs read are kept and written together
//! later: after every channel that was ready has been read, not after
//! each one. A FILL then never waits behind the write of another
//! program's pages, as the services' page-ins did behind swapcheck's
//! when their heaps were swapped (NAMES_AT_HEAPS).
//!
//! STOREs still go on under a steady stream of FILLs: they are written
//! at once when `most` wait, and after `fills` FILLs answered while any
//! waits - whichever comes first - as well as at the end of each round
//! of ready channels.

/// STOREs kept unwritten at most before they are written at once, in
/// batches of the disk's: one. A FILL read while swapd writes waits for
/// that write - a service touching its swapped heap waits once for each
/// page - so a write is kept short: with four (1 MiB), swapcheck 160
/// with the services' heaps in swap took 22454-22946 ticks, with one
/// 15369 (swap64-test under KVM).
pub const BATCHES_WAITING: usize = 1;
/// FILLs answered while STOREs wait before those are written: one write
/// for every this many page-ins at least.
pub const FILLS_PER_WRITE: usize = 16;

/// When swapd writes the STOREs it keeps.
#[derive(Clone, Copy, Debug)]
pub struct Order {
    most: usize,
    fills: usize,
    answered: usize,
}

impl Order {
    /// Writes at once past `most` pages waiting, and after `fills` FILLs
    /// answered while any waits.
    pub fn new(most: usize, fills: usize) -> Order {
        Order { most: most.max(1), fills: fills.max(1), answered: 0 }
    }

    /// A STORE read and kept, `waiting` pages now unwritten: whether to
    /// write them now.
    pub fn stored(&mut self, waiting: usize) -> bool {
        waiting >= self.most
    }

    /// A FILL answered, `waiting` pages unwritten: whether to write them
    /// now, so they do not wait for ever behind page-ins.
    pub fn filled(&mut self, waiting: usize) -> bool {
        if waiting == 0 {
            return false;
        }
        self.answered += 1;
        self.answered >= self.fills
    }

    /// Every ready channel read: whether to write what waits.
    pub fn round_done(&self, waiting: usize) -> bool {
        waiting > 0
    }

    /// A write was made: the count of FILLs since starts again.
    pub fn wrote(&mut self) {
        self.answered = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec;
    use std::vec::Vec;

    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Message {
        Fill,
        Store,
    }

    /// swapd's loop in small: rounds of ready channels, each its
    /// messages in order; what was answered and written when.
    struct Swapd {
        order: Order,
        waiting: usize,
        written: usize,
        /// For each FILL, how many writes came before it in its round.
        writes_before_fill: Vec<usize>,
        /// The longest run of FILLs answered while STOREs waited unwritten.
        longest_run: usize,
    }

    impl Swapd {
        fn new() -> Swapd {
            Swapd { order: Order::new(BATCHES_WAITING * 64, FILLS_PER_WRITE), waiting: 0, written: 0, writes_before_fill: Vec::new(), longest_run: 0 }
        }

        fn write(&mut self) {
            self.written += self.waiting;
            self.waiting = 0;
            self.order.wrote();
        }

        fn round(&mut self, channels: &[Vec<Message>]) {
            let mut writes = 0;
            let mut run = 0;
            for channel in channels {
                for &message in channel {
                    match message {
                        Message::Store => {
                            self.waiting += 1;
                            if self.order.stored(self.waiting) {
                                self.write();
                                writes += 1;
                                run = 0;
                            }
                        }
                        Message::Fill => {
                            self.writes_before_fill.push(writes);
                            if self.waiting > 0 {
                                run += 1;
                                self.longest_run = self.longest_run.max(run);
                            }
                            if self.order.filled(self.waiting) {
                                self.write();
                                writes += 1;
                                run = 0;
                            }
                        }
                    }
                }
            }
            if self.order.round_done(self.waiting) {
                self.write();
            }
        }
    }

    /// Writers' STOREs read first (fewer than are written at once), and
    /// a service's page-in read after them: answered before any write.
    #[test]
    fn a_page_in_waits_for_no_write_of_another_programs_stores() {
        let mut swapd = Swapd::new();
        let writer = vec![Message::Store; BATCHES_WAITING * 64 / 2 - 1];
        swapd.round(&[writer.clone(), vec![Message::Fill], writer.clone(), vec![Message::Fill]]);
        assert_eq!(swapd.writes_before_fill, [0, 0]);
        assert_eq!(swapd.written, 2 * writer.len(), "and the STOREs written at the round's end");
        assert_eq!(swapd.waiting, 0);
    }

    /// Never more than `most` STOREs unwritten, however long the round.
    #[test]
    fn stores_are_written_at_once_past_the_most_waiting() {
        let mut swapd = Swapd::new();
        let most = BATCHES_WAITING * 64;
        swapd.round(&[vec![Message::Store; most * 3 + 5]]);
        assert_eq!(swapd.written, most * 3 + 5);
        let mut order = Order::new(most, FILLS_PER_WRITE);
        assert!(!order.stored(most - 1));
        assert!(order.stored(most));
    }

    /// A steady stream of page-ins does not starve the STOREs: one write
    /// at least for every FILLS_PER_WRITE FILLs, even in one endless round.
    #[test]
    fn stores_go_on_under_a_steady_stream_of_page_ins() {
        let mut swapd = Swapd::new();
        let mut channel = Vec::new();
        for _ in 0..1000 {
            channel.push(Message::Store);
            channel.extend([Message::Fill; 3]);
        }
        swapd.round(&[channel]);
        assert!(swapd.longest_run <= FILLS_PER_WRITE, "{} FILLs answered while STOREs waited", swapd.longest_run);
        assert_eq!(swapd.written, 1000);
        // With nothing waiting, FILLs count for nothing.
        let mut order = Order::new(8, 2);
        assert!(!order.filled(0));
        assert!(!order.filled(0));
        assert!(!order.filled(1));
        assert!(order.filled(1));
        order.wrote();
        assert!(!order.filled(1));
    }

    #[test]
    fn a_round_with_nothing_waiting_writes_nothing() {
        let order = Order::new(8, 2);
        assert!(!order.round_done(0));
        assert!(order.round_done(1));
    }
}
