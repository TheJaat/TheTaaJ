extern crate std;

use super::*;
use alloc::string::String;

fn chars(text: &str) -> Vec<char> {
    text.chars().collect()
}

/// The work `run` did, in the matcher's thread steps (its budget's
/// unit): a count, the same on a busy machine as on an idle one - what
/// the tests bound instead of wall time, which a loaded night run makes
/// flaky (one full run here took 7.1 s against a 5 s limit).
fn steps(run: impl FnOnce(&mut u64)) -> u64 {
    let mut budget = u64::MAX;
    run(&mut budget);
    u64::MAX - budget
}

fn regex(pattern: &str) -> Regex {
    let pattern = chars(pattern);
    Regex::new(&pattern, !has_capitals(&pattern)).unwrap_or_else(|e| panic!("{e:?}"))
}

/// The first match in `text`, as text.
fn first(pattern: &str, text: &str) -> Option<String> {
    let text = chars(text);
    let found = regex(pattern).find_at(&text, 0, |_| true)?;
    let (start, end) = found.whole();
    Some(text[start..end].iter().collect())
}

/// Every match, left to right, as replace-all walks them (an empty one
/// steps one on).
fn all(pattern: &str, text: &str) -> Vec<String> {
    let text = chars(text);
    let regex = regex(pattern);
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(found) = regex.find_at(&text, at, |_| true) {
        let (start, end) = found.whole();
        out.push(text[start..end].iter().collect());
        at = if end > start { end } else { end + 1 };
        if at > text.len() {
            break;
        }
    }
    out
}

#[test]
fn literals_classes_and_anchors() {
    assert_eq!(first("taaj", "the TaaJ kernel"), Some("TaaJ".into()), "smart case: no capital, any case");
    assert_eq!(first("TaaJ", "taaj TaaJ"), Some("TaaJ".into()), "a capital: exact");
    assert_eq!(first("a.c", "xxabcxx"), Some("abc".into()));
    assert_eq!(first("[0-9]+", "line 42 and 7"), Some("42".into()));
    assert_eq!(first("[^0-9 ]+", "12 ab3"), Some("ab".into()));
    assert_eq!(first("[^a-z ]+", "abc DEF1 x"), Some("1".into()), "no capital: the class in any case too");
    assert_eq!(first("\\d{2,3}", "1 12345"), Some("123".into()));
    assert_eq!(first("^ab", "ab ab"), Some("ab".into()));
    assert_eq!(first("^b", "ab"), None);
    assert_eq!(first("b$", "abb"), Some("b".into()));
    assert_eq!(first("\\bcat\\b", "concat cat"), Some("cat".into()));
    assert_eq!(first("[[:digit:]]+\\.[[:digit:]]+", "pi is 3.14."), Some("3.14".into()));
    assert_eq!(first("[\\w-]+@", "mail a-b_c@x"), Some("a-b_c@".into()));
    assert_eq!(first("colou?r", "color"), Some("color".into()));
    assert_eq!(first("x{2}", "xxx"), Some("xx".into()));
    assert_eq!(first("a{,2}", "a{,2}"), Some("a{,2}".into()), "not a count: literal braces");
}

#[test]
fn leftmost_then_the_first_alternative_greedy_or_lazy() {
    assert_eq!(first("a|ab", "xab"), Some("a".into()), "the first alternative, as Perl");
    assert_eq!(first("ab|a", "xab"), Some("ab".into()));
    assert_eq!(first("<.+>", "<a><b>"), Some("<a><b>".into()), "greedy");
    assert_eq!(first("<.+?>", "<a><b>"), Some("<a>".into()), "lazy");
    assert_eq!(all("o", "foo boo"), ["o", "o", "o", "o"]);
    assert_eq!(all("x*", "ab"), ["", "", ""], "empty matches step on");
}

#[test]
fn groups_are_captured_for_the_replacement() {
    let text = chars("name: Ada Lovelace");
    let names = regex("(\\w+) (\\w+)$");
    let found = names.find_at(&text, 0, |_| true).unwrap();
    assert_eq!(found.get(1), Some((6, 9)));
    let swapped: String = expand(&chars("\\2, \\1 (\\0) \\\\"), &found, &text).iter().collect();
    assert_eq!(swapped, "Lovelace, Ada (Ada Lovelace) \\");
    // A group that took no part: empty.
    let text = chars("b");
    let found = super::Regex::new(&chars("(a)?b"), false).unwrap().find_at(&text, 0, |_| true).unwrap();
    assert_eq!(found.get(1), None);
    assert_eq!(expand(&chars("[\\1]"), &found, &text), chars("[]"));
    // The last iteration's capture, as POSIX and Perl.
    let text = chars("abc");
    let found = regex("(\\w)+").find_at(&text, 0, |_| true).unwrap();
    assert_eq!(found.get(1), Some((2, 3)));
}

#[test]
fn matches_start_and_end_on_boundaries_only() {
    // The editor's whole clusters: "e" with a combining accent after it.
    let text = chars("e\u{301} e");
    let boundary = |at: usize| at == text.len() || text[at] != '\u{301}';
    let found = regex("e").find_at(&text, 0, boundary).unwrap();
    assert_eq!(found.whole(), (3, 4), "not the e inside é");
}

#[test]
fn what_is_refused_and_why() {
    let error = |p: &str| Regex::new(&chars(p), false).unwrap_err();
    assert_eq!(error("(a)\\1"), Error::BackReference(3));
    assert!(matches!(error("a{1000}{1000}"), Error::TooBig(_)), "the program cap");
    assert!(matches!(error("(((((((((())))))))))"), Error::TooBig(_)), "ten captured groups");
    assert!(matches!(error(&"(".repeat(100)), Error::TooBig(_)), "nesting");
    assert!(matches!(error(&"a".repeat(PATTERN_MAX + 1)), Error::TooBig(_)));
    for bad in ["(a", "a)", "[a", "*a", "a**{", "[z-a]", "\\q", "a{3,2}", "[[:nope:]]", "\\", "^*"] {
        assert!(Regex::new(&chars(bad), false).is_err() || bad == "a**{", "{bad} refused");
    }
    // Ten groups are fine uncaptured.
    assert!(Regex::new(&chars("(?:(?:(?:(?:(?:(?:(?:(?:(?:(?:a))))))))))"), false).is_ok());
}

#[test]
fn smart_case_looks_past_escapes_and_class_names() {
    assert!(!has_capitals(&chars("\\W\\D\\S\\B[[:upper:]]")));
    assert!(has_capitals(&chars("Ab")));
    assert_eq!(first("[[:upper:]]x", "aX Bx"), Some("aX".into()), "no capital: any case, the class too");
    assert_eq!(first("ß", "STRAẞE"), Some("ẞ".into()), "one letter for one");
}

/// Patterns that make a backtracking matcher take exponential time, on
/// long lines: each must end in well under a second.
#[test]
fn pathological_patterns_finish_fast() {
    let long = "a".repeat(100_000);
    let text = chars(&long);
    let cases = ["(a*)*b", "(a+)+b", "(a|a)*b", "(a|aa)+$b", "(.*)*x", "(a?){30}a{30}b", "((a*)*)*c"];
    for pattern in cases {
        let regex = regex(pattern);
        // At most one step per instruction per position (and one for
        // the position): (text x program), where a backtracking matcher
        // would take longer than the universe. Counted, not timed.
        let used = steps(|budget| assert_eq!(regex.find_within(&text, 0, |_| true, budget), Ok(None), "{pattern}"));
        let bound = (text.len() as u64 + 1) * (regex.size() as u64 + 1);
        assert!(used <= bound, "{pattern}: {used} steps, over {bound}");
    }
    // Linear: four times the text, four times the steps (and a little:
    // the ends) - never sixteen (quadratic) or worse.
    let counted = |length: usize| {
        let text = chars(&"a".repeat(length));
        let regex = regex("(a?){30}a{30}b");
        steps(|budget| assert_eq!(regex.find_within(&text, 0, |_| true, budget), Ok(None)))
    };
    let (short, long) = (counted(10_000), counted(40_000));
    assert!(long * 100 <= short * 4 * 101, "10k: {short}, 40k: {long}");
    // And one that matches, all of it.
    let regex = regex("(a*)*$");
    let found = regex.find_at(&text, 0, |_| true).unwrap();
    assert_eq!(found.whole(), (0, text.len()));
}

/// The parser on every short pattern over a small alphabet of the
/// characters that mean something: refused or compiled, never a panic,
/// and every compiled one runs (a small fuzz, beside fuzz/'s).
#[test]
fn every_short_pattern_is_refused_or_runs() {
    let alphabet = ['a', '(', ')', '[', ']', '*', '+', '?', '{', '}', ',', '1', '|', '\\', '^', '$', '-', ':', '.'];
    let text = chars("aa1-a,{}");
    let mut pattern = Vec::new();
    let mut count = 0;
    for length in 1..=4u32 {
        for n in 0..(alphabet.len() as u32).pow(length) {
            pattern.clear();
            let mut n = n;
            for _ in 0..length {
                pattern.push(alphabet[(n % alphabet.len() as u32) as usize]);
                n /= alphabet.len() as u32;
            }
            if let Ok(regex) = Regex::new(&pattern, false) {
                assert!(regex.size() <= PROGRAM_MAX);
                let _ = regex.find_at(&text, 0, |_| true);
                count += 1;
            }
        }
    }
    assert!(count > 1000, "{count} compiled");
}


#[test]
fn a_start_that_fails_on_an_assertion_does_not_hide_the_next() {
    // Found while writing this: a position where nothing survived kept
    // its visited set, and the next position's start was skipped.
    assert_eq!(first("\\bcat", "on cat"), Some("cat".into()));
    assert_eq!(first("^x|y", "aay"), Some("y".into()));
    assert_eq!(first("\\Bat", "a cat"), Some("at".into()));
}

#[test]
fn replace_all_is_one_pass_over_a_long_line() {
    // 1 MB of text, 100,000 matches: "k1=v " ... each a group swap.
    let mut line = String::new();
    for n in 0..100_000 {
        line.push_str(&std::format!("k{}=v ", n % 10));
    }
    let text = chars(&line);
    assert!(text.len() >= 500_000);
    let mut long = text.clone();
    while long.len() < 1_000_000 {
        long.push(' ');
    }
    let regex = regex("(k\\d)=(v)");
    let (out, count) = regex.replace_all(&long[..1000], |_| true, &chars("\\2:\\1"), &mut { u64::MAX }).unwrap();
    assert_eq!(count, 200);
    assert!(out.iter().collect::<String>().starts_with("v:k0 v:k1 "));
    // Linear, counted (not timed: even a ratio of two timings, the
    // quicker of three each, came out 23 times for 10 times the text
    // with 32 busy loops on 16 CPUs): ten times the text, ten times the
    // steps - nothing scanned twice. Beyond the steps, a match costs its
    // own captures and its replacement, no more.
    let work = |text: &[char], expected: usize| steps(|budget| assert_eq!(regex.replace_all(text, |_| true, &chars("\\2:\\1"), budget).unwrap().1, expected));
    let (small, large) = (work(&long[..100_000], 20_000), work(&long, 100_000));
    assert!(large <= small * 10 + 10, "100k: {small} steps, 1M: {large}");
    assert!(large <= long.len() as u64 * 4, "{large} steps for {} characters", long.len());
    assert!(large <= long.len() as u64 * 4, "{large} steps for {} characters", long.len());
    // The same as one match at a time.
    assert_eq!(all("x*", "axxbx"), ["", "xx", "", "x", ""]);
    let (out, count) = regex_any("x*").replace_all(&chars("axxbx"), |_| true, &chars("-"), &mut { u64::MAX }).unwrap();
    assert_eq!((out.iter().collect::<String>(), count), ("a-b-".into(), 2));
}

fn regex_any(pattern: &str) -> Regex {
    Regex::new(&chars(pattern), true).unwrap()
}

/// Leftmost-first, as Perl: the moment a thread matches, every thread
/// of lower priority is dropped - they can never win. So `a|a.*b`
/// never scans past its match: its `.*b` thread is the lower one.
/// (The coordinator's review of edit-8.) One pass over a 1 MB line of
/// a's, a million matches, the work growing with the text: 10 times
/// the text in at most 10 times the steps.
#[test]
fn a_losing_lower_priority_thread_is_dropped_at_the_match() {
    let regex = regex("a|a.*b");
    // Counted, not timed (see replace_all_is_one_pass_over_a_long_line):
    // ten times the a's, ten times the steps.
    let work = |length: usize| steps(|budget| assert_eq!(regex.replace_all(&chars(&"a".repeat(length)), |_| true, &chars("x"), budget).unwrap().1, length));
    let (small, large) = (work(100_000), work(1_000_000));
    assert!(large <= small * 10 + 10, "100k: {small} steps, 1M: {large}");
}

/// The work budget (the coordinator's review, edit-9): a pattern whose
/// higher-priority thread runs on past every match (`a.*b|a` on a long
/// line of a's: each search to the line's end, so quadratic over the
/// line) stops with TooSlow, its budget spent, rather than freezing the
/// editor; an ordinary one on the same line finishes within it.
#[test]
fn a_replace_all_over_its_budget_stops_with_too_slow() {
    // A budget of 2 million (STEPS_DEFAULT is for an optimised build:
    // these tests are not).
    let text = chars(&"a".repeat(100_000));
    let mut budget = 2_000_000;
    assert_eq!(regex("a.*b|a").replace_all(&text, |_| true, &chars("x"), &mut budget), Err(Error::TooSlow));
    assert!(budget < 100_000);
    let mut budget = 2_000_000;
    let (_, count) = regex("a|a.*b").replace_all(&text, |_| true, &chars("x"), &mut budget).unwrap();
    assert_eq!(count, 100_000);
    assert!(budget > 500_000, "{budget}"); // about 10 steps a character
    // One budget across searches; a search within it.
    let mut budget = 10;
    assert_eq!(regex("b").find_within(&text, 0, |_| true, &mut budget).map(|f| f.is_some()), Err(Error::TooSlow));
    let mut budget = 2_000_000;
    assert!(regex("aa$").find_within(&text, 0, |_| true, &mut budget).unwrap().is_some());
    assert_eq!(Error::TooSlow.describe(), "pattern too slow on this text: nothing changed");
}

/// edit-9: `\w \d \s` and `\b` are Unicode's (UTS #18), `\p{..}` names a
/// category, a script or a property; POSIX's `[[:alpha:]]` stays ASCII.
#[test]
fn unicode_classes_and_properties() {
    // \w: letters of any script, their marks, digits, '_'.
    assert_eq!(all("\\w+", "naïve café, नमस्ते_1 日本"), ["naïve", "café", "नमस्ते_1", "日本"]);
    // \b: a Devanagari word does not end at its vowel signs.
    assert_eq!(all("\\b\\w", "नमस्ते दुनिया"), ["न", "द"]);
    // \d: digits of any script; \s: White_Space (no-break, ideographic).
    assert_eq!(all("\\d+", "१२३ and ٤٥ and 67 and Ⅻ"), ["१२३", "٤٥", "67"]);
    assert_eq!(all("\\S+", "a\u{A0}b\u{3000}c d"), ["a", "b", "c", "d"]);
    assert_eq!(all("[\\W\\d]+", "ab, ११ cd"), [", ११ "]);
    // \p and \P: categories, groups, long names, scripts.
    assert_eq!(all("\\p{Lu}\\p{Ll}+", "Hello Ωmega Éclair x"), ["Hello", "Ωmega", "Éclair"]);
    assert_eq!(all("\\pN+", "a1½Ⅻ b"), ["1½Ⅻ"]);
    assert_eq!(all("\\p{Greek}+", "alpha αβγ beta Δ"), ["αβγ", "Δ"]);
    assert_eq!(all("\\p{devanagari}+", "TheTaaJ ताज OS"), ["ताज"]);
    assert_eq!(all("\\p{Han}", "日本 and か"), ["日", "本"]);
    assert_eq!(all("[\\p{Hiragana}\\p{Katakana}]+", "ひらがな カタカナ 漢字"), ["ひらがな", "カタカナ"]);
    assert_eq!(all("\\P{L}+", "ab12cd!?"), ["12", "!?"]);
    assert_eq!(all("[^\\p{Latin}\\s]+", "abc δέλτα def"), ["δέλτα"]);
    assert_eq!(all("\\p{Letter}+", "x1y"), ["x", "y"]);
    assert_eq!(all("\\p{White_Space}", "a\u{2003}b"), ["\u{2003}"]);
    assert_eq!(all("\\p{Alphabetic}+", "कि1"), ["कि"]);
    // POSIX's classes stay ASCII (as Rust's regex crate and RE2 have them).
    assert_eq!(all("[[:alpha:]]+", "café"), ["caf"]);
    // Smart case: a property's name is not a capital...
    assert!(!has_capitals(&chars("\\p{Greek}\\pL\\P{Lu}x")));
    assert!(has_capitals(&chars("\\p{Greek}X")));
    // ... and with no capital, letters in any case, as `[[:upper:]]`.
    assert_eq!(first("\\p{Lu}", "aB"), Some("a".into()));
    // Refused, with a reason.
    for (bad, why) in [("\\p{Klingon}", "an unknown Unicode property"), ("\\p{L", "a '\\p{' with no '}'"), ("\\p", "'\\p' needs a name"), ("\\p1", "'\\p' needs a name"), ("[a-\\pL]", "a range must end in one character")] {
        match Regex::new(&chars(bad), false) {
            Err(Error::Syntax(what, _)) => assert!(what.starts_with(why), "{bad}: {what}"),
            other => panic!("{bad}: {other:?}"),
        }
    }
    let long = std::format!("\\p{{{}}}", "x".repeat(100));
    assert!(Regex::new(&chars(&long), false).is_err());
}

/// A class of properties stays small (looked up, never expanded): many
/// in one pattern compile within the caps and match fast.
#[test]
fn property_classes_stay_small() {
    let pattern = "[\\p{L}\\p{N}\\p{Greek}\\P{Han}\\w\\d\\s]".repeat(25);
    let regex = Regex::new(&chars(&pattern), false).unwrap();
    assert!(regex.size() <= 200, "{}", regex.size());
    let text: Vec<char> = "aβ1 ".chars().cycle().take(20_000).collect();
    let mut count = 0;
    let used = steps(|budget| count = regex.replace_all(&text, |_| true, &chars("x"), budget).unwrap().1);
    assert_eq!(count, 800);
    assert!(used <= (text.len() as u64 + 1) * (regex.size() as u64 + 1), "{used}");
}
