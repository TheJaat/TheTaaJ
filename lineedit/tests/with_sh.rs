//! shell-12: the syntax errors as the shell finds them - `first_error`
//! with sh-1's own parser (TheJat-WSL's `libc/src/sh.rs`, read here as it
//! is, unchanged), as the shell's checker calls it; and the cost on a
//! long line, measured.

#[path = "../../libc/src/sh.rs"]
#[allow(dead_code, unused_imports, unused_mut, unused_variables)]
mod sh;

use lineedit::syntax::{ends_too_soon, first_error, Verdict, CHECK_MAX};

/// The shell's verdict (shell.rs's `syntax_verdict`, the same code).
fn verdict(text: &str) -> Verdict {
    if text.ends_with('\\') && !text.ends_with("\\\\") {
        return Verdict::Unfinished;
    }
    match sh::parse(text) {
        Ok(_) => Verdict::Right,
        Err(sh::Refused::Syntax(what)) if ends_too_soon(&what) => Verdict::Unfinished,
        Err(sh::Refused::Syntax(_)) => Verdict::Wrong,
        Err(_) => Verdict::Right,
    }
}

#[test]
fn the_shells_own_errors_are_found_where_they_are() {
    fn at(line: &str) -> Option<&str> {
        first_error(line, verdict).map(|at| &line[at..])
    }
    assert_eq!(at("echo hi | wc"), None);
    assert_eq!(at("if true"), None, "unfinished: PS2's, no error");
    assert_eq!(at("echo 'open"), None);
    assert_eq!(at("echo a | | wc"), Some("| wc"));
    assert_eq!(at("echo a; fi; echo b"), Some("fi; echo b"));
    assert_eq!(at("ls )"), Some(")"));
    assert_eq!(at("echo >"), Some(">"), "a file is missing: said at once, as bash does");
    // Nothing is run or expanded: a command substitution is only read.
    let dir = std::env::temp_dir().join(format!("lineedit-sh-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let _ = at(&format!("echo $(touch {0}/a) `touch {0}/b` | | x", dir.display()));
    assert!(std::fs::read_dir(&dir).unwrap().next().is_none());
}

#[test]
fn a_long_line_costs_little() {
    // The worst case per key: a line of CHECK_MAX bytes, wrong at its end.
    let mut line: String = (0..300).map(|n| format!("echo w{n:02} | ")).take_while(|_| true).collect::<String>();
    line.truncate(CHECK_MAX - 8);
    while !line.ends_with(' ') {
        line.pop();
    }
    line.push_str("| | x");
    assert!(line.len() <= CHECK_MAX);
    let asked = std::cell::Cell::new(0);
    let start = std::time::Instant::now();
    let found = first_error(&line, |t| {
        asked.set(asked.get() + 1);
        verdict(t)
    });
    let took = start.elapsed();
    assert!(found.is_some());
    println!("a line of {} bytes: {} parses, {:?}", line.len(), asked.get(), took);
    assert!(asked.get() <= 14, "{} parses", asked.get());
    // Generous for a debug build on a loaded machine; the release shell
    // is many times faster.
    assert!(took.as_millis() < 200, "{took:?}");
}

#[test]
fn what_the_boot_test_looks_for() {
    // SH1_KEYS types `echo a | | x` key by key with HIGHLIGHT on: the
    // second | is sent on red.
    let mut e = lineedit::Editor::new();
    e.set_colours(true, false, vec!["echo".to_string()]);
    e.set_checker(Some(Box::new(|text: &str| first_error(text, verdict).map(|at| (at, String::new())))));
    e.begin("> ", 80);
    let mut out = Vec::new();
    for k in b"echo a | | x" {
        e.feed(&[*k], &mut out);
    }
    let text = String::from_utf8_lossy(&out);
    assert!(text.contains("\x1b[41m|"), "{text:?}");
}

#[test]
fn the_reason_is_sh_s_own() {
    // shell-14: the shell greys sh-1's message after a wrong line - the
    // one Enter would print. What the boot test looks for.
    let why = sh::parse("echo a | | x").err().map(|refused| refused.describe());
    println!("{why:?}");
    assert_eq!(why.as_deref(), Some("syntax error: '|' where a command should be"));
}
