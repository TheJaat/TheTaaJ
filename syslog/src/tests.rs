use super::*;

fn lines_of(lines: &mut Lines, pieces: &[(Source, u64, &str)]) -> Vec<Line> {
    let mut out = Vec::new();
    for &(source, time, text) in pieces {
        lines.piece(source, time, text.as_bytes(), &mut out);
    }
    out
}

#[test]
fn each_writers_pieces_are_put_back_into_its_own_lines() {
    let mut lines = Lines::new();
    lines.started(7, "chello");
    let out = lines_of(
        &mut lines,
        &[
            (Source::Program(7), 100, "argc "),
            (Source::Kernel, 200, "[process] 8 \"hello\" exited with code 0\n"),
            (Source::Program(7), 300, "1\nargv[0] "),
            (Source::Program(7), 400, "chello\n"),
        ],
    );
    let got: Vec<(&str, u64, &str)> = out.iter().map(|l| (l.source.as_str(), l.time, l.text.as_str())).collect();
    assert_eq!(
        got,
        [("kernel", 200, "[process] 8 \"hello\" exited with code 0"), ("chello", 100, "argc 1"), ("chello", 300, "argv[0] chello")]
    );
}

#[test]
fn a_program_not_seen_starting_is_named_by_its_id_and_a_name_can_be_reused() {
    let mut lines = Lines::new();
    let out = lines_of(&mut lines, &[(Source::Program(9), 1, "hi\n")]);
    assert_eq!(out[0].source, "pid 9");
    lines.started(9, "first");
    lines.started(9, "second"); // the id given to another program
    let out = lines_of(&mut lines, &[(Source::Program(9), 2, "hi\n")]);
    assert_eq!(out[0].source, "second");
    for pid in 0..300 {
        lines.started(1000 + pid, "many");
    }
    assert_eq!(lines.names.len(), NAMES_MAX);
}

#[test]
fn a_line_left_open_comes_out_once_it_is_old_and_a_long_one_is_cut() {
    let mut lines = Lines::new();
    let mut out = lines_of(&mut lines, &[(Source::Program(3), 1_000, "> ")]);
    assert!(out.is_empty());
    lines.flush_older(5_000, &mut out);
    assert!(out.is_empty(), "not old yet");
    let _ = lines_of(&mut lines, &[(Source::Kernel, 10_000, "[kernel] idle\n")]);
    lines.flush_older(5_000, &mut out);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].text, "> ");
    let long = "x".repeat(LINE_MAX + 10) + "\n";
    let out = lines_of(&mut lines, &[(Source::Kernel, 1, &long)]);
    assert_eq!(out.iter().map(|l| l.text.len()).collect::<Vec<_>>(), [LINE_MAX, 10]);
}

#[test]
fn too_many_open_lines_let_the_oldest_go() {
    let mut lines = Lines::new();
    let mut out = Vec::new();
    for pid in 0..OPEN_MAX as u32 + 1 {
        lines.piece(Source::Program(pid), u64::from(pid) + 1, b"open", &mut out);
    }
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].source, "pid 0");
}

#[test]
fn control_characters_do_not_reach_the_file() {
    let mut lines = Lines::new();
    let out = lines_of(&mut lines, &[(Source::Kernel, 1, "a\r\x1b[1mb\tc\n")]);
    assert_eq!(out[0].text, "a?[1mb\tc");
    let mut out = Vec::new();
    lines.piece(Source::Kernel, 1, &[0xff, b'\n'], &mut out);
    assert_eq!(out[0].text, "\u{fffd}");
}

#[test]
fn the_level_is_read_from_the_text() {
    assert_eq!(level("KERNEL PANIC at x"), Level::Crit);
    assert_eq!(level("THE SYSTEM HAS STOPPED: init exited with code 42"), Level::Crit);
    assert_eq!(level("[ahci] the controller would not start: no disk is attached"), Level::Error);
    assert_eq!(level("[init] ahci ended (code 5) 5 times in 30 s - giving up on it"), Level::Error);
    assert_eq!(level("FAIL: something"), Level::Error);
    assert_eq!(level("[init] ahci ended with code 5 - restarting it"), Level::Warn);
    assert_eq!(level("[init] no driver for PCI device 1234:1111"), Level::Warn);
    assert_eq!(level("[kernel] idle"), Level::Info);
    assert!(Level::Crit > Level::Error && Level::Error > Level::Warn && Level::Warn > Level::Info);
    for level in [Level::Info, Level::Warn, Level::Error, Level::Crit] {
        assert_eq!(Level::parse(level.name()), Some(level));
    }
    assert_eq!(Level::parse("loud"), None);
}

#[test]
fn dates_are_utc_to_the_millisecond() {
    assert_eq!(date(1), "1970-01-01 00:00:00.000");
    // 2026-11-28 12:34:56.789 UTC
    assert_eq!(date(1_795_869_296_789_000_000), "2026-11-28 12:34:56.789");
    // A leap day, and the turn of a century that is not a leap year.
    assert_eq!(date(951_782_400_000_000_000), "2000-02-29 00:00:00.000");
    assert_eq!(date(4_107_542_399_000_000_000), "2100-02-28 23:59:59.000");
    assert_eq!(date(0), "early boot             ");
    assert_eq!(date(0).len(), DATE_WIDTH);
}

#[test]
fn a_formatted_line_is_parsed_back() {
    let line = Line { time: 1_795_869_296_789_000_000, source: "ahci".into(), level: Level::Error, text: "[ahci] would not start".into() };
    let text = format(&line);
    assert_eq!(text, "2026-11-28 12:34:56.789 ahci       error [ahci] would not start\n");
    assert_eq!(parse(&text), Some(("2026-11-28 12:34:56.789", "ahci", Level::Error, "[ahci] would not start")));
    let line = Line { time: 0, source: "pid 12".into(), level: Level::Info, text: "hello".into() };
    assert_eq!(parse(&format(&line)), Some(("early boot", "pid 12", Level::Info, "hello")));
    let line = Line { time: 5, source: "averyverylongname".into(), level: Level::Warn, text: String::new() };
    assert_eq!(parse(&format(&line)), Some(("1970-01-01 00:00:00.000", "averyverylongname", Level::Warn, "")));
    assert_eq!(parse("not a line"), None);
    assert_eq!(parse("2026-11-28 12:34:56.789 kernel     loud  x"), None);
}

#[test]
fn the_last_boots_words_are_crash_lines_every_one_crit() {
    let mut lines = Lines::new();
    let out = lines_of(&mut lines, &[(Source::Crash, 77, "\n*** KERNEL PANIC: at x.rs:1\n  backtrace:\n")]);
    let got: Vec<(&str, u64, Level, &str)> = out.iter().map(|l| (l.source.as_str(), l.time, l.level, l.text.as_str())).collect();
    assert_eq!(got, [("crash", 77, Level::Crit, "*** KERNEL PANIC: at x.rs:1"), ("crash", 77, Level::Crit, "  backtrace:")]);
}

#[test]
fn the_last_boots_words_end_where_the_kernel_stopped() {
    let mut lines = Lines::new();
    let mut out = Vec::new();
    lines.piece(Source::Crash, 77, b"*** KERNEL PANIC: at x.rs:1\n[test] resetting, for the ne", &mut out);
    lines.piece(Source::Program(9), 78, b"half of another", &mut out);
    assert_eq!(out.len(), 1, "the unfinished line waits");
    lines.close(Source::Crash, &mut out);
    let got: Vec<(&str, &str)> = out.iter().map(|l| (l.source.as_str(), l.text.as_str())).collect();
    assert_eq!(got, [("crash", "*** KERNEL PANIC: at x.rs:1"), ("crash", "[test] resetting, for the ne")]);
    // Only that source's: another's open line still waits, and closing
    // again finds nothing.
    lines.close(Source::Crash, &mut out);
    assert_eq!(out.len(), 2);
    lines.close(Source::Program(9), &mut out);
    assert_eq!(out.last().map(|l| l.text.as_str()), Some("half of another"));
}

#[test]
fn a_crash_report_comes_with_the_programs_last_lines() {
    let mut lines = Lines::new();
    lines.started(41, "oops");
    let mut out = Vec::new();
    for n in 0..12 {
        lines.piece(Source::Program(41), 10, format!("line {n}\n").as_bytes(), &mut out);
    }
    lines.piece(Source::Program(41), 11, b"half a lin", &mut out);
    lines.piece(Source::Program(9), 11, b"another program\n", &mut out);
    out.clear();
    let file = lines.report(41, 1_795_869_296_789_000_000, b"broke a rule: page fault at 0x401000\nregisters:\n", &mut out);
    let got: Vec<(&str, Level, &str)> = out.iter().map(|l| (l.source.as_str(), l.level, l.text.as_str())).collect();
    assert_eq!(
        got,
        [
            ("oops", Level::Info, "half a lin"),
            ("oops", Level::Error, "crash report: oops (pid 41)"),
            ("oops", Level::Error, "broke a rule: page fault at 0x401000"),
            ("oops", Level::Error, "registers:"),
        ]
    );
    assert!(file.starts_with("crash report: oops (pid 41), 2026-11-28 12:34:56.789\nbroke a rule: page fault at 0x401000\nregisters:\n"));
    assert!(file.contains("the last lines it printed (10):\n   line 3\n"));
    assert!(file.ends_with("   line 11\n   half a lin\n"));
    assert!(!file.contains("another program"));
    assert_eq!(lines.recent(9), ["another program"]);
    assert!(lines.recent(77).is_empty());
    for pid in 100..200 {
        lines.piece(Source::Program(pid), 12, b"x\n", &mut out);
    }
    assert_eq!(lines.recent.len(), RECENT_PROGRAMS);
}

#[test]
fn a_report_is_named_by_when_what_and_which() {
    assert_eq!(report_name(1_795_869_296_789_000_000, "oops", 41), "2026-11-28-123456-oops-41");
    assert_eq!(report_name(0, "pid 7", 7), "early-boot-pid-7-7");
}

#[test]
fn a_report_in_pieces_is_one_report() {
    let mut pieces = ReportPieces::new();
    assert!(!pieces.is_pending());
    assert_eq!(pieces.piece(9, 100, b"broke a rule\nst"), None);
    assert_eq!(pieces.piece(9, 100, b"ack at 0x10\n"), None);
    assert!(pieces.is_pending());
    // Another report - another pid, or the same pid later - ends it.
    assert_eq!(pieces.piece(10, 100, b"other"), Some((9, 100, b"broke a rule\nstack at 0x10\n".to_vec())));
    assert_eq!(pieces.piece(10, 101, b"later"), Some((10, 100, b"other".to_vec())));
    assert_eq!(pieces.finish(), Some((10, 101, b"later".to_vec())));
    assert_eq!(pieces.finish(), None);
}

#[test]
fn at_a_stop_every_open_line_is_kept_as_it_is() {
    // logd-stop-1: a prompt, a line the stop cut, the last boot's words -
    // each writer's open line, in the order they were opened; the empty
    // one a writer left after its last newline is no line.
    let mut lines = Lines::new();
    lines.started(5, "shell");
    let mut out = lines_of(
        &mut lines,
        &[
            (Source::Crash, 10, "*** KERNEL PANIC: half"),
            (Source::Program(5), 20, "> "),
            (Source::Kernel, 30, "[init] stopping th"),
            (Source::Program(6), 40, "done\n"),
        ],
    );
    assert_eq!(out.len(), 1);
    lines.close_all(&mut out);
    let got: Vec<(&str, u64, &str)> = out.iter().map(|l| (l.source.as_str(), l.time, l.text.as_str())).collect();
    assert_eq!(got, [("pid 6", 40, "done"), ("crash", 10, "*** KERNEL PANIC: half"), ("shell", 20, "> "), ("kernel", 30, "[init] stopping th")]);
    assert_eq!(out[1].level, Level::Crit);
    // Nothing is left open: closing again, or flushing, adds nothing.
    lines.close_all(&mut out);
    lines.flush_older(0, &mut out);
    assert_eq!(out.len(), 4);
    // And a closed line is among the program's last lines, for a report.
    assert_eq!(lines.recent(5), ["> "]);
}

#[test]
fn at_a_stop_what_is_held_is_written_at_once() {
    // Held while the log is busy (a command's counts), written once it is
    // quiet, once the oldest line is overdue, for the boot's backlog -
    // and when logd is stopping, busy or not (logd-stop-1).
    assert!(!write_due(false, false, false, false));
    assert!(write_due(true, false, false, false));
    assert!(write_due(false, true, false, false));
    assert!(write_due(false, false, true, false));
    assert!(write_due(false, false, false, true));
}

#[test]
fn at_a_stop_the_text_goes_in_pieces_of_whole_lines() {
    // logd-stop-2: each piece one request, ending on a line's end.
    let text = b"one\ntwo two\nthree three three\nfour\n";
    let pieces: Vec<&[u8]> = line_pieces(text, 12).collect();
    assert_eq!(pieces, [&b"one\ntwo two\n"[..], b"three three ", b"three\nfour\n"]);
    assert_eq!(pieces.concat(), text, "nothing lost or doubled");
    // All of it in one when it fits; a piece exactly at a line's end.
    assert_eq!(line_pieces(text, 1000).collect::<Vec<_>>(), [&text[..]]);
    assert_eq!(line_pieces(b"ab\ncd\n", 3).collect::<Vec<_>>(), [&b"ab\n"[..], b"cd\n"]);
    assert_eq!(line_pieces(b"", 8).count(), 0);
    // Every piece within the bound, and each but a cut line's ends on one.
    let long: Vec<u8> = (0..500).flat_map(|n| format!("line {n} {}\n", "x".repeat(n % 40)).into_bytes()).collect();
    let pieces: Vec<&[u8]> = line_pieces(&long, 300).collect();
    assert!(pieces.iter().all(|p| p.len() <= 300 && p.ends_with(b"\n")));
    assert_eq!(pieces.concat(), long);
}

#[test]
fn a_log_cut_inside_a_line_is_seen() {
    assert!(ends_open(Some(b'x')));
    assert!(!ends_open(Some(b'\n')));
    assert!(!ends_open(None));
}
