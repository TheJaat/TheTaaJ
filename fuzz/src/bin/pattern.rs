//! The editor's regular expressions (pattern/, edit-8): a pattern a
//! person typed, compiled - refused or not, never a panic, never a
//! program over the cap - and run on a line, which must end, in linear
//! time. The input: a pattern (up to the first zero byte), then the line.
#![no_main]
fuzz::fuzz_target!(|data: &[u8]| {
    let (pattern, line) = match data.iter().position(|&b| b == 0) {
        Some(at) => (&data[..at], &data[at + 1..]),
        None => (data, &b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaab"[..]),
    };
    let pattern: Vec<char> = String::from_utf8_lossy(pattern).chars().collect();
    let line: Vec<char> = String::from_utf8_lossy(line).chars().collect();
    for any_case in [false, true] {
        let Ok(regex) = pattern::Regex::new(&pattern, any_case) else { continue };
        assert!(regex.size() <= pattern::PROGRAM_MAX);
        let mut from = 0;
        // Every match, as replace-all walks them.
        while let Some(found) = regex.find_at(&line, from, |at| at % 3 != 1 || at == line.len()) {
            let (start, end) = found.whole();
            assert!(start <= end && end <= line.len() && start >= from);
            let _ = pattern::expand(&['\\', '1', '\\', '0'], &found, &line);
            from = if end > start { end } else { end + 1 };
            if from > line.len() {
                break;
            }
        }
    }
});
