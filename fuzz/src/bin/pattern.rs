//! The editor's regular expressions (pattern/, edit-8): a pattern a
//! person typed, compiled - refused or not, never a panic, never a
//! program over the cap - and run on a line, which must end, in linear
//! time. The input: a pattern (up to the first zero byte), then the line.
//!
//! Non-ASCII (edit-9: `\p{..}` and Unicode `\w \d \s \b`): input that is
//! UTF-8 is taken as it is; any other byte from 0x80 up stands for one
//! of `ODD`'s characters - letters, marks, digits and spaces of other
//! scripts, the joiners, the last character - so the fuzzer's bytes
//! reach them without having to find their UTF-8.
#![no_main]

const ODD: [char; 16] = [
    'é', 'ß', 'ẞ', 'Ω', 'ω', '\u{0915}', '\u{093F}', '\u{094D}', '\u{0967}', '日', '\u{A0}', '\u{3000}', '\u{0301}', '\u{200D}', '😀',
    '\u{10FFFF}',
];

fn characters(bytes: &[u8]) -> Vec<char> {
    match core::str::from_utf8(bytes) {
        Ok(text) => text.chars().collect(),
        Err(_) => bytes.iter().map(|&b| if b < 0x80 { char::from(b) } else { ODD[usize::from(b & 15)] }).collect(),
    }
}

fuzz::fuzz_target!(|data: &[u8]| {
    let (pattern, line) = match data.iter().position(|&b| b == 0) {
        Some(at) => (&data[..at], &data[at + 1..]),
        None => (data, &b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaab"[..]),
    };
    let pattern = characters(pattern);
    let line = characters(line);
    let _ = pattern::has_capitals(&pattern);
    for any_case in [false, true] {
        let Ok(regex) = pattern::Regex::new(&pattern, any_case) else { continue };
        assert!(regex.size() <= pattern::PROGRAM_MAX);
        let boundary = |at: usize| at % 3 != 1 || at == line.len();
        // Every match, as Find walks them, within the editor's budget.
        let mut budget = pattern::STEPS_DEFAULT;
        let mut from = 0;
        let mut walked = Some(0);
        loop {
            let found = match regex.find_within(&line, from, boundary, &mut budget) {
                Ok(Some(found)) => found,
                Ok(None) => break,
                Err(error) => {
                    assert_eq!(error, pattern::Error::TooSlow);
                    walked = None;
                    break;
                }
            };
            let (start, end) = found.whole();
            assert!(start <= end && end <= line.len() && start >= from);
            let _ = pattern::expand(&['\\', '1', '\\', '0'], &found, &line);
            if end > start {
                walked = walked.map(|n| n + 1);
            }
            from = if end > start { end } else { end + 1 };
            if from > line.len() {
                break;
            }
        }
        // Replace-all in one pass finds the same matches, not empty ones.
        let mut budget = pattern::STEPS_DEFAULT;
        if let (Some(walked), Ok((_, count))) = (walked, regex.replace_all(&line, boundary, &['x'], &mut budget)) {
            assert_eq!(walked, count);
        }
    }
});
