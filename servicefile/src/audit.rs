//! The audit log (K113): what was done with power, each a numbered
//! record with the time it came, the newest kept.

use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use abi::audit::LINE_MAX;

/// What ends a record's text that was cut (audit-long-1): a reader of
/// the log sees that there was more.
pub const CUT: &str = "...";

/// A record's text, made safe to keep: one line, no control
/// characters, at most LINE_MAX bytes - a longer one cut at a character,
/// and ended with CUT.
pub fn clean(text: &str) -> String {
    let mut line: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    if line.len() > LINE_MAX {
        while line.len() > LINE_MAX - CUT.len() {
            line.pop();
        }
        line.push_str(CUT);
    }
    line
}

pub struct Log {
    /// (number, ticks, text), oldest first.
    records: VecDeque<(u64, u64, String)>,
    next: u64,
    most: usize,
}

impl Log {
    /// A log keeping the newest `most` records.
    pub fn new(most: usize) -> Log {
        Log { records: VecDeque::new(), next: 0, most: most.max(1) }
    }

    /// Adds a record at `ticks`: its number.
    pub fn add(&mut self, ticks: u64, text: &str) -> u64 {
        if self.records.len() == self.most {
            self.records.pop_front();
        }
        let number = self.next;
        self.records.push_back((number, ticks, clean(text)));
        self.next += 1;
        number
    }

    /// The records from `number` on (from the oldest kept, if it is
    /// gone), each as a line: `NUMBER TICKS TEXT`.
    pub fn from(&self, number: u64) -> impl Iterator<Item = String> + '_ {
        self.records.iter().filter(move |(n, _, _)| *n >= number).map(|(n, ticks, text)| format!("{n} {ticks} {text}"))
    }
}
