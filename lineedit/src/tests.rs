use super::*;
use alloc::string::ToString;
use alloc::vec;

/// A screen as `term` and the console treat what the shell writes: a
/// character takes a cell (wide ones two) and wraps to the next row at
/// the edge; Backspace goes one cell back, never past a row's start;
/// "\n" starts a new row.
struct Screen {
    rows: Vec<Vec<char>>,
    row: usize,
    column: usize,
    width: usize,
}

impl Screen {
    fn new(width: usize) -> Screen {
        Screen { rows: vec![Vec::new()], row: 0, column: 0, width }
    }

    fn write(&mut self, bytes: &[u8]) {
        let text = core::str::from_utf8(bytes).expect("the editor writes UTF-8");
        for c in text.chars() {
            match c {
                '\n' => {
                    self.rows.push(Vec::new());
                    self.row += 1;
                    self.column = 0;
                }
                '\x08' => self.column = self.column.saturating_sub(1),
                c => {
                    let width = cells(c).max(1);
                    if self.column + width > self.width {
                        self.rows.push(Vec::new());
                        self.row += 1;
                        self.column = 0;
                    }
                    let row = &mut self.rows[self.row];
                    while row.len() < self.column + width {
                        row.push(' ');
                    }
                    row[self.column] = c;
                    if width == 2 {
                        row[self.column + 1] = '\0';
                    }
                    self.column += width;
                }
            }
        }
    }

    /// A row as text: wide characters' second cells left out, blanks at
    /// the end cut.
    fn text(&self, row: usize) -> String {
        let text: String = self.rows[row].iter().filter(|&&c| c != '\0').collect();
        text.trim_end().to_string()
    }

    fn last(&self) -> String {
        self.text(self.row)
    }
}

/// An editor and its screen, the prompt "taaj:/> " shown.
struct Typing {
    editor: Editor,
    screen: Screen,
    lines: Vec<String>,
    completions: u32,
    listed: u32,
}

const PROMPT: &str = "taaj:/> ";

impl Typing {
    fn new(width: usize) -> Typing {
        let mut typing = Typing { editor: Editor::new(), screen: Screen::new(width), lines: Vec::new(), completions: 0, listed: 0 };
        typing.screen.write(PROMPT.as_bytes());
        typing.editor.begin(PROMPT, width);
        typing
    }

    /// Keys typed, with Tab answered from `words`.
    fn keys_with(&mut self, bytes: &[u8], words: &[&str]) {
        let mut rest = bytes;
        while !rest.is_empty() {
            let mut out = Vec::new();
            let (step, used) = self.editor.feed(rest, &mut out);
            self.screen.write(&out);
            rest = &rest[used..];
            match step {
                Step::Going => {}
                Step::Line(line) => {
                    self.lines.push(line);
                    self.screen.write(PROMPT.as_bytes());
                    let width = self.screen.width;
                    self.editor.begin(PROMPT, width);
                }
                Step::Complete => {
                    self.completions += 1;
                    let words: Vec<String> = words.iter().map(|w| w.to_string()).collect();
                    let mut out = Vec::new();
                    self.listed += u32::from(self.editor.complete(&words, &mut out));
                    self.screen.write(&out);
                }
            }
        }
    }

    fn keys(&mut self, bytes: &[u8]) {
        self.keys_with(bytes, &[]);
    }

    fn line(&self) -> String {
        self.editor.line.iter().collect()
    }

    /// The row the cursor is on, and the cursor's column after the prompt.
    fn shows(&self) -> (String, usize) {
        (self.screen.last(), self.screen.column - PROMPT.len())
    }
}

#[test]
fn typing_at_the_end_shows_what_the_discipline_showed() {
    // The same bytes as the line discipline echoed: the boot tests'
    // logs keep their typed lines as they were.
    let mut editor = Editor::new();
    editor.begin(PROMPT, 80);
    let mut out = Vec::new();
    assert_eq!(editor.feed(b"hi therx\x7fe\n", &mut out), (Step::Line("hi there".to_string()), 11));
    assert_eq!(out, b"hi therx\x08 \x08e\n");
}

#[test]
fn enter_gives_the_line_and_the_rest_is_kept_for_after() {
    let mut editor = Editor::new();
    editor.begin(PROMPT, 80);
    let mut out = Vec::new();
    let (step, used) = editor.feed(b"ls\nwc\n", &mut out);
    assert_eq!((step, used), (Step::Line("ls".to_string()), 3));
    editor.begin(PROMPT, 80);
    assert_eq!(editor.feed(b"wc\n", &mut out).0, Step::Line("wc".to_string()));
    // A carriage return and a line feed: one Enter.
    editor.begin(PROMPT, 80);
    assert_eq!(editor.feed(b"a\r\n", &mut out), (Step::Line("a".to_string()), 3));
    editor.begin(PROMPT, 80);
    assert_eq!(editor.feed(b"\n", &mut out), (Step::Line(String::new()), 1), "a \\n of its own: a new Enter");
}

#[test]
fn the_cursor_moves_and_text_goes_in_where_it_is() {
    let mut t = Typing::new(80);
    t.keys(b"echo wrld\x1b[D\x1b[D\x1b[D");
    assert_eq!(t.shows(), ("taaj:/> echo wrld".to_string(), 6));
    t.keys(b"o");
    assert_eq!(t.line(), "echo world");
    assert_eq!(t.shows(), ("taaj:/> echo world".to_string(), 7));
    t.keys(b"\x01"); // Ctrl+A
    assert_eq!(t.shows().1, 0);
    t.keys(b"\x1b[3~"); // Delete
    assert_eq!(t.shows(), ("taaj:/> cho world".to_string(), 0));
    t.keys(b"e\x05!"); // e, Ctrl+E, !
    assert_eq!(t.shows(), ("taaj:/> echo world!".to_string(), 11));
    t.keys(b"\x1b[H\x1b[C\x1b[C\x7f"); // Home, Right twice, Backspace
    assert_eq!(t.shows(), ("taaj:/> eho world!".to_string(), 1));
    t.keys(b"\x1bOF"); // End, as some terminals send it
    assert_eq!(t.shows().1, 10);
    t.keys(b"\n");
    assert_eq!(t.lines, ["eho world!"]);
    assert_eq!(t.screen.text(0), "taaj:/> eho world!");
}

#[test]
fn ctrl_and_alt_with_the_arrows_move_by_words() {
    // The words are edit's (lineedit-words, `script::words`): a run of
    // punctuation is a word of its own, so a path stops at each part.
    let mut t = Typing::new(80);
    t.keys(b"cp /bin/old.txt  new");
    // Ctrl+Left: to the start of "new", then over the blanks to "txt".
    t.keys(b"\x1b[1;5D");
    assert_eq!(t.shows().1, 17);
    t.keys(b"\x1b[1;5D");
    assert_eq!(t.shows().1, 12);
    // Alt+B (ESC b), and Alt+Left (ESC [ 1 ; 3 D): ".", then "old".
    t.keys(b"\x1bb");
    assert_eq!(t.shows().1, 11);
    t.keys(b"\x1b[1;3D");
    assert_eq!(t.shows().1, 8);
    // "/", then "bin".
    t.keys(b"\x1b[1;5D\x1b[1;5D");
    assert_eq!(t.shows().1, 4);
    // Text goes in where the cursor is.
    t.keys(b"s");
    assert_eq!(t.line(), "cp /sbin/old.txt  new");
    // Ctrl+Right: to the end of "sbin"; Alt+F (ESC f): of "/".
    t.keys(b"\x1b[1;5C");
    assert_eq!(t.shows(), ("taaj:/> cp /sbin/old.txt  new".to_string(), 8));
    t.keys(b"\x1bf");
    assert_eq!(t.shows().1, 9);
    // Past the last word, and back before the first: the line's ends.
    t.keys(b"\x1b[1;5C\x1b[1;5C\x1b[1;5C\x1b[1;5C");
    assert_eq!(t.shows().1, 21);
    t.keys(b"\x1b[1;5D\x1b[1;5D\x1b[1;5D\x1b[1;5D\x1b[1;5D\x1b[1;5D\x1b[1;5D\x1b[1;5D\x1b[1;5D");
    assert_eq!(t.shows().1, 0);
    // Shift with an arrow is the arrow; plain Left is still one character.
    t.keys(b"\x1b[1;2C\x1b[C\x1b[D");
    assert_eq!(t.shows().1, 1);
    // ESC and another letter is that letter, as before.
    t.keys(b"\x1b[3~\x1bx");
    assert_eq!(t.line(), "cx /sbin/old.txt  new");
    // A word sequence cut into pieces, as the serial port sends it:
    // from after "cx" over the blank and the "/".
    t.keys(b"\x1b[1");
    t.keys(b";5");
    t.keys(b"C");
    assert_eq!(t.shows().1, 4);
    t.keys(b"\n");
    assert_eq!(t.lines, ["cx /sbin/old.txt  new"]);
}

#[test]
fn ctrl_u_k_and_w_cut() {
    let mut t = Typing::new(80);
    t.keys(b"cat one two  ");
    t.keys(b"\x17"); // Ctrl+W: "two  "
    assert_eq!(t.line(), "cat one ");
    assert_eq!(t.shows(), ("taaj:/> cat one".to_string(), 8));
    t.keys(b"\x1b[D\x1b[D\x0b"); // Left twice, Ctrl+K
    assert_eq!(t.line(), "cat on");
    t.keys(b"\x02\x02\x15"); // Ctrl+B twice, Ctrl+U
    assert_eq!(t.line(), "on");
    assert_eq!(t.shows(), ("taaj:/> on".to_string(), 0));
    // Ctrl+D under the cursor; on an empty line, nothing.
    t.keys(b"\x04\x04\x04");
    assert_eq!(t.line(), "");
    assert_eq!(t.shows(), ("taaj:/>".to_string(), 0));
    assert!(t.lines.is_empty());
}

#[test]
fn up_and_down_go_through_the_history_and_back_to_the_line_typed() {
    let mut t = Typing::new(80);
    t.keys(b"ls\necho a long line\nps\n");
    t.keys(b"pw");
    t.keys(b"\x1b[A");
    assert_eq!(t.shows(), ("taaj:/> ps".to_string(), 2));
    t.keys(b"\x1b[A");
    assert_eq!(t.shows(), ("taaj:/> echo a long line".to_string(), 16));
    t.keys(b"\x1b[A\x1b[A\x1b[A");
    assert_eq!(t.line(), "ls", "the oldest stays");
    t.keys(b"\x0e"); // Ctrl+N
    assert_eq!(t.line(), "echo a long line");
    t.keys(b"\x1b[B\x1b[B");
    assert_eq!(t.shows(), ("taaj:/> pw".to_string(), 2), "past the newest: the line that was being typed");
    t.keys(b"\x1b[B");
    assert_eq!(t.line(), "pw");
    t.keys(b"d\n");
    assert_eq!(t.lines.last().unwrap(), "pwd");
    // The same line twice in a row is kept once; blank lines not at all.
    t.keys(b"pwd\n   \n\n");
    assert_eq!(t.editor.history(), ["ls", "echo a long line", "ps", "pwd"]);
}

#[test]
fn the_history_is_kept_as_text_and_read_back() {
    let mut editor = Editor::new();
    editor.load_history("ls\n\nps\nps\nbad\u{7}line\n");
    assert_eq!(editor.history(), ["ls", "ps"], "blank, repeated and control lines left out");
    assert_eq!(editor.history_text(), "ls\nps\n");
    let long = "x".repeat(LINE_MAX + 1);
    editor.load_history(&long);
    assert_eq!(editor.history().len(), 2, "a line too long to have been typed left out");
    let mut many = String::new();
    for n in 0..HISTORY_MAX + 20 {
        many.push_str(&alloc::format!("echo {n}\n"));
    }
    editor.load_history(&many);
    assert_eq!(editor.history().len(), HISTORY_MAX);
    assert_eq!(editor.history()[0], "echo 20", "the oldest went first");
}

#[test]
fn ctrl_r_finds_older_lines_with_what_is_typed() {
    let mut t = Typing::new(80);
    t.keys(b"ls docs\necho hi\nls user\nps\n");
    t.keys(b"\x12ls");
    assert_eq!(t.shows().0, "taaj:/> (search) ls: ls user");
    t.keys(b"\x12");
    assert_eq!(t.shows().0, "taaj:/> (search) ls: ls docs");
    t.keys(b"\x12");
    assert_eq!(t.shows().0, "taaj:/> (search) ls: ls docs", "none older: it stays");
    t.keys(b"\x7f\x7fzz");
    assert_eq!(t.shows().0, "taaj:/> (search) zz - none");
    t.keys(b"\x07"); // Ctrl+G: the line as it was
    assert_eq!(t.shows(), ("taaj:/>".to_string(), 0));
    t.keys(b"x\x12ech\n");
    assert_eq!(t.lines.last().unwrap(), "echo hi", "Enter runs what was found");
    assert_eq!(t.screen.text(t.screen.row - 1), "taaj:/> echo hi", "and it is shown as the line it is");
    // Any other key takes the line found to edit.
    t.keys(b"\x12ps\x1b[D");
    assert_eq!(t.shows(), ("taaj:/> ps".to_string(), 1));
}

#[test]
fn tab_fills_in_one_word_and_what_several_start_with() {
    let mut t = Typing::new(80);
    t.keys_with(b"ech\t", &["echo"]);
    assert_eq!(t.line(), "echo ");
    t.keys_with(b"do\t", &["docs/", "downloads/"]);
    assert_eq!(t.line(), "echo do", "nothing they all start with past what is typed");
    t.keys_with(b"c\t", &["docs/"]);
    assert_eq!(t.line(), "echo docs/", "a directory: no space after it");
    t.keys_with(b"re\t", &["docs/readme", "docs/report"]);
    assert_eq!(t.line(), "echo docs/re");
    assert_eq!(t.listed, 0);
    t.keys_with(b"\t", &["docs/readme", "docs/report"]);
    // The second Tab lists them, and the line is shown again under them.
    assert_eq!(t.listed, 1);
    assert_eq!(t.screen.text(t.screen.row - 1), "docs/readme  docs/report");
    assert_eq!(t.shows(), ("taaj:/> echo docs/re".to_string(), 12));
    assert_eq!(t.screen.text(0), "taaj:/> echo docs/re");
    // In the middle of a line: the word before the cursor.
    t.keys(b"\x01\x1b[C\x1b[C");
    t.keys_with(b"\t", &["ecstatic"]);
    assert_eq!(t.line(), "ecstatic ho docs/re");
    assert_eq!(t.shows(), ("taaj:/> ecstatic ho docs/re".to_string(), 9));
}

#[test]
fn tab_lists_options_with_what_they_do() {
    // shell-9: a list with notes is a word a row, the notes in a column
    // after the longest word, cut at the screen's edge (no wrap).
    let mut t = Typing::new(40);
    t.keys(b"tcc -");
    let words: Vec<String> = ["-c", "-o", "--version"].iter().map(|w| w.to_string()).collect();
    let notes = [("-c".to_string(), "compile only, no link".to_string()), ("-o".to_string(), "the output file, named after it - a long note cut here".to_string()), ("--x".to_string(), "\x1b[31mnot listed".to_string())];
    let mut out = Vec::new();
    t.editor.tabs = 2;
    assert!(t.editor.complete_noted(&words, &notes, &mut out));
    t.screen.write(&out);
    let row = t.screen.row;
    assert_eq!(t.screen.text(row - 3), "-c         compile only, no link");
    assert_eq!(t.screen.text(row - 2), "-o         the output file, named after");
    assert_eq!(t.screen.text(row - 1), "--version", "no note: the word alone");
    assert!(t.screen.rows.iter().all(|r| r.len() <= 40));
    assert_eq!(t.shows(), ("taaj:/> tcc -".to_string(), 5));
    // No notes among them: rows of words, as before.
    let mut out = Vec::new();
    t.editor.tabs = 2;
    assert!(t.editor.complete_noted(&words, &[], &mut out));
    t.screen.write(&out);
    assert_eq!(t.screen.text(t.screen.row - 1), "-c  -o  --version");
    // A control character in a note (a description file's) never
    // reaches the screen.
    let mut out = Vec::new();
    t.editor.tabs = 2;
    let words: Vec<String> = ["-a", "-b"].iter().map(|w| w.to_string()).collect();
    t.editor.complete_noted(&words, &[("-a".to_string(), "red \x1b[31mtext".to_string())], &mut out);
    assert!(!out.contains(&0x1b), "{out:?}");
}

/// What the host's sh makes of `words` (shell-11): each word printed on
/// a line of its own, run with nothing in the environment to expand.
fn sh_words(words: &str) -> String {
    let dir = std::env::temp_dir().join(alloc::format!("lineedit-tab-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let out = std::process::Command::new("sh").arg("-c").arg(alloc::format!("printf '%s|' {words}")).current_dir(&dir).env_clear().output().expect("the host's sh");
    assert!(std::fs::read_dir(&dir).unwrap().next().is_none(), "something ran: {words}");
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn a_name_tab_puts_in_is_inert_whatever_it_holds() {
    // shell-11: each name completed after `cat ` + what was typed, the
    // line then read by the host's sh: it must give the name, whole, and
    // run nothing (sh_words checks its directory is still empty).
    let names = ["$(rm x)", "a'b", "a\"b", "`touch y`", "a;touch z", "a b", "*", "a\\b", "#c", "~d", "x=1", "a&b|c>d"];
    for name in names {
        // The name's first character typed by hand too - when it is a
        // plain one: a `$` or a backquote typed by the user is theirs.
        let first = &name[..1];
        let by_hand = if first.chars().all(|c| c.is_alphanumeric()) { first } else { "" };
        for typed in ["", "'", "\"", by_hand] {
            let mut t = Typing::new(200);
            t.keys(b"cat ");
            t.keys_with(typed.as_bytes(), &[]);
            t.keys_with(b"\t", &[name]);
            let line = t.line();
            assert!(line.ends_with(' '), "{typed:?} {name:?}: completed whole: {line:?}");
            assert_eq!(sh_words(&line[4..]), alloc::format!("{name}|"), "{typed:?} then Tab on {name:?} gave {line:?}");
        }
    }
    // Inside '...', a ' closes, is escaped and reopens.
    let mut t = Typing::new(80);
    t.keys_with(b"cat 'x\t", &["x'y"]);
    assert_eq!(t.line(), "cat 'x'\\''y' ");
    // Inside "...", $ ` " \ escaped.
    let mut t = Typing::new(80);
    t.keys_with(b"cat \"a\t", &["a$b`c\"d\\e"]);
    assert_eq!(t.line(), "cat \"a\\$b\\`c\\\"d\\\\e\" ");
    // Nothing special: as it is, as before.
    let mut t = Typing::new(80);
    t.keys_with(b"cat no\t", &["notes.txt"]);
    assert_eq!(t.line(), "cat notes.txt ");
    // A quoted word is completed from what it means: 'my fi is my fi.
    let mut t = Typing::new(80);
    t.keys_with(b"cat 'my fi\t", &["my file", "other"]);
    assert_eq!(t.line(), "cat 'my file' ");
    // A part common to several: put in quoted, closed; Tab again goes on.
    let mut t = Typing::new(80);
    t.keys_with(b"cat my\t", &["my file one", "my file two"]);
    assert_eq!(t.line(), "cat my' file '");
    t.keys_with(b"o\t", &["my file one", "my file two"]);
    assert_eq!(t.line(), "cat my' file 'one ");
    // A variable from the shell's names: its braces as they are.
    let mut t = Typing::new(80);
    t.keys_with(b"echo \"$HO\t", &["$HOME"]);
    assert_eq!(t.line(), "echo \"$HOME\" ");
    let mut t = Typing::new(80);
    t.keys_with(b"echo ${P\t", &["${PS1}"]);
    assert_eq!(t.line(), "echo ${PS1} ");
}

#[test]
fn a_name_with_a_control_character_is_never_completed() {
    // shell-11: refused, not shown escaped - no quoting makes a newline in
    // a typed line safe, and an escape would act on the terminal. The
    // shell logs how many were left out.
    let mut t = Typing::new(80);
    t.keys_with(b"cat x\t", &["x\ny"]);
    assert_eq!(t.line(), "cat x", "nothing put in");
    t.keys_with(b"\t\t", &["x\x1b[2Jy", "x\ny"]);
    assert_eq!(t.listed, 0, "nor listed");
    t.keys_with(b"\t", &["x\x1b[2Jy", "xz"]);
    assert_eq!(t.line(), "cat xz ", "the other one completed");
}

#[test]
fn the_word_for_tab_and_whether_it_names_a_command() {
    let word = |typed: &[u8]| {
        let mut editor = Editor::new();
        editor.begin(PROMPT, 80);
        editor.feed(typed, &mut Vec::new());
        editor.word()
    };
    assert_eq!(word(b"ec"), ("ec".to_string(), true));
    assert_eq!(word(b"echo do"), ("do".to_string(), false));
    assert_eq!(word(b"ls | w"), ("w".to_string(), true));
    assert_eq!(word(b"a;b"), ("b".to_string(), true));
    assert_eq!(word(b"cat <fi"), ("fi".to_string(), false));
    assert_eq!(word(b"echo "), (String::new(), false));
    assert_eq!(word(b""), (String::new(), true));
}

#[test]
fn a_line_longer_than_its_row_is_edited_at_its_end_and_shown_again_when_it_must() {
    // 20 columns: the prompt is 8, so 11 cells of line and the cursor.
    let mut t = Typing::new(20);
    t.keys(b"echo abcdefghij");
    assert_eq!(t.screen.text(0), "taaj:/> echo abcdefg");
    assert_eq!(t.screen.text(1), "hij");
    t.keys(b"\x1b[D");
    assert_eq!(t.editor.cursor, t.editor.line.len(), "the cursor stays at the end");
    t.keys(b"\x7f");
    // Backspace would have to cross back up: the line on a new row.
    assert_eq!(t.line(), "echo abcdefghi");
    assert_eq!(t.screen.text(t.screen.row - 1), "taaj:/> echo abcdefg");
    assert_eq!(t.screen.last(), "hi");
    t.keys(b"\x15ls\x1b[D");
    // Short again: edited anywhere, on the row it is on.
    assert_eq!(t.shows(), ("taaj:/> ls".to_string(), 1));
    t.keys(b"\n");
    assert_eq!(t.lines, ["ls"]);
}

#[test]
fn up_to_a_long_line_and_back_down() {
    let mut t = Typing::new(20);
    t.keys(b"echo 0123456789xyz\nls\n");
    t.keys(b"\x1b[A\x1b[A");
    assert_eq!(t.line(), "echo 0123456789xyz");
    assert_eq!(t.screen.last(), "789xyz");
    t.keys(b"\x1b[B");
    // Going back from a line that did not fit: a row of its own.
    assert_eq!(t.shows(), ("taaj:/> ls".to_string(), 2));
}

#[test]
fn wide_characters_and_marks_are_moved_over_whole() {
    let mut t = Typing::new(80);
    t.keys("echo 中文".as_bytes());
    t.keys(b"\x1b[D");
    assert_eq!(t.shows().1, 5 + 2, "back over a wide character: two cells");
    t.keys(b"x");
    assert_eq!(t.shows(), ("taaj:/> echo 中x文".to_string(), 8));
    t.keys(b"\x05\x7f\x7f");
    assert_eq!(t.shows(), ("taaj:/> echo 中".to_string(), 7));
    // A mark: shown on its letter, rubbed out with it redrawn.
    t.keys("e\u{301}".as_bytes());
    assert_eq!(t.line(), "echo 中e\u{301}");
    t.keys(b"\x7f");
    assert_eq!(t.line(), "echo 中e");
    t.keys(b"\n");
    assert_eq!(t.lines, ["echo 中e"]);
}

#[test]
fn the_line_stops_at_line_max() {
    let mut t = Typing::new(1000);
    let long = "a".repeat(LINE_MAX + 10);
    t.keys(long.as_bytes());
    assert_eq!(t.line().len(), LINE_MAX);
    t.keys("é".as_bytes());
    assert_eq!(t.line().len(), LINE_MAX, "a character that does not fit whole is not taken");
    t.keys(b"\x7f\x7f");
    t.keys("é".as_bytes());
    assert_eq!(t.line().len(), LINE_MAX);
    assert!(t.line().ends_with('é'));
}

#[test]
fn keys_split_across_pieces_and_odd_bytes() {
    let mut t = Typing::new(80);
    // The serial port's keys come a byte at a time.
    for &byte in b"ab\x1b[D" {
        t.keys(&[byte]);
    }
    assert_eq!(t.shows().1, 1);
    for &byte in "é".as_bytes() {
        t.keys(&[byte]);
    }
    assert_eq!(t.line(), "aéb");
    // ESC alone, F-keys, Insert, a cut-short character, a stray
    // continuation byte, NUL: nothing.
    t.keys(b"\x1bq\x1b[24~\x1b[2~\xc3z\x80\x00");
    assert_eq!(t.line(), "aéqzb");
    // Ctrl with a modifier: the key counts.
    t.keys(b"\x1b[1;5C");
    assert_eq!(t.shows().1, 5);
}

#[test]
fn ctrl_c_drops_the_line_and_a_half_read_key() {
    let mut editor = Editor::new();
    editor.begin(PROMPT, 80);
    let mut out = Vec::new();
    editor.feed(b"rm all\x1b[", &mut out);
    editor.cancel();
    editor.begin(PROMPT, 80);
    assert_eq!(editor.feed(b"Ab\n", &mut out).0, Step::Line("Ab".to_string()));
}

#[test]
fn a_whole_line_from_the_panel_is_taken_with_what_was_typed() {
    let mut editor = Editor::new();
    editor.begin(PROMPT, 80);
    editor.feed(b"ec", &mut Vec::new());
    assert_eq!(editor.take_line(), "ec");
    assert_eq!(editor.take_line(), "");
}

#[test]
fn saving_adds_the_lines_typed_here_to_what_the_file_has_now() {
    let mut t = Typing::new(80);
    t.editor.load_history("old\n");
    t.keys(b"ls\nls\n\nps\n");
    // Another terminal's shell saved meanwhile: its lines stay.
    assert_eq!(t.editor.to_save("old\nfrom the other\n"), "old\nfrom the other\nls\nps\n");
    t.editor.saved();
    t.keys(b"pwd\n");
    assert_eq!(t.editor.to_save("old\nfrom the other\nls\nps\n"), "old\nfrom the other\nls\nps\npwd\n", "only what is new since");
    // A file that is not there, or not the history's: what was typed.
    assert_eq!(t.editor.to_save(""), "pwd\n");
    let mut full = String::new();
    for n in 0..HISTORY_MAX {
        full.push_str(&alloc::format!("{n}\n"));
    }
    let kept = t.editor.to_save(&full);
    assert_eq!(kept.lines().count(), HISTORY_MAX);
    assert_eq!(kept.lines().last(), Some("pwd"));
    assert_eq!(kept.lines().next(), Some("1"), "the oldest went");
}

/// Ctrl+Z at the shell's own prompt (K45's first part; the coordinator's
/// condition (a)): the terminal sends it alone, as Ctrl+C, and the
/// editor takes it as nothing - no character, no change to the line,
/// nothing shown. No signal is sent from the prompt: there is no
/// foreground job there (`jobs::signal_targets(None)`).
#[test]
fn ctrl_z_at_the_prompt_changes_nothing() {
    let mut editor = Editor::new();
    editor.begin(PROMPT, 80);
    let mut out = Vec::new();
    assert_eq!(editor.feed(b"ls\x1a", &mut out), (Step::Going, 3));
    assert_eq!(out, b"ls");
    assert_eq!(editor.feed(b"\x1a\n", &mut out).0, Step::Line("ls".to_string()));
}

// The prompt and the colours (K266, K268).

/// The terminal's own grid (`term`'s): it reads the colours.
fn grid(columns: usize) -> Box<console::Grid> {
    // SAFETY: every field of a Grid is a plain integer: zeros are a
    // value, made a grid by `reset`.
    let mut g = unsafe { Box::<console::Grid>::new_zeroed().assume_init() };
    g.reset(columns, 4);
    g
}

fn row_of(g: &console::Grid, row: usize) -> String {
    let (columns, _) = g.size();
    (0..columns).map(|c| g.at(c, row)).collect::<String>().trim_end().to_string()
}

fn colour(g: &console::Grid, column: usize, row: usize) -> console::Colour {
    g.foreground(g.attr(column, row))
}

/// An editor with colours on, at a prompt shown on `g`.
fn coloured(g: &mut console::Grid, prompt: &str, commands: &[&str], history: &str) -> Editor {
    let mut e = Editor::new();
    e.set_colours(true, true, commands.iter().map(|c| c.to_string()).collect());
    e.load_history(history);
    g.write_all(prompt.as_bytes(), &mut |_| {});
    e.begin(prompt, g.size().0);
    e
}

fn type_on(e: &mut Editor, g: &mut console::Grid, keys: &[u8]) -> Step {
    let mut out = Vec::new();
    let mut step = Step::Going;
    let mut at = 0;
    while at < keys.len() {
        let (s, used) = e.feed(&keys[at..], &mut out);
        at += used;
        step = s;
    }
    g.write_all(&out, &mut |_| {});
    step
}

#[test]
fn a_prompt_s_colours_take_no_room() {
    assert_eq!(visible_cells("\x1b[1;32mtaaj\x1b[0m:/> "), 8);
    assert_eq!(visible_cells("\x1b]0;title\x07a\x1b]0;t\x1b\\b"), 2);
    assert_eq!(visible_cells("中> "), 4);
    // So the line fits where it would without them.
    let mut g = grid(20);
    let prompt = "\x1b[32mtaaj\x1b[0m> ";
    let mut e = coloured(&mut g, prompt, &[], "");
    type_on(&mut e, &mut g, b"abc\x1b[D\x1b[DX");
    assert_eq!(row_of(&g, 0), "taaj> aXbc");
    assert_eq!(g.cursor(), (8, 0), "edited in place: the row was not given up");
}

/// What a POSIX shell (the host's `sh`) makes of a prompt's word, with
/// `X` set to `x`: as TheTaaJ's shell expands it (shell-8).
fn expanded_by_sh(word: &str, x: &str) -> String {
    let script = alloc::format!("printf %s {word}");
    let out = std::process::Command::new("sh").arg("-c").arg(&script).env("X", x).output().expect("the host's sh");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn a_prompt_s_variables_expanded_once() {
    let facts = PromptFacts { directory: "/home/$(echo ran)/`echo ran`/\\$X\"", user: "user", host: "taaj", time: 0, status: 7 };
    // The escapes' text is quoted: a directory with $(...), `...`, $X, a
    // backslash and a quote in its name is shown as it is - never run.
    let word = prompt_word("\\w> ", &facts);
    assert_eq!(expanded_by_sh(&word, "x"), "/home/$(echo ran)/`echo ran`/\\$X\"> ");
    // The template's own are expanded: a variable, a default, a
    // command, arithmetic - and \$ is a plain "$".
    let word = prompt_word("$X ${Y-none} $(echo cmd) $((1+2)) \\$ \\? \"q\"", &facts);
    assert_eq!(expanded_by_sh(&word, "x"), "x none cmd 3 $ 7 \"q\"");
    // Once: what a variable gives is not expanded again.
    let word = prompt_word("[$X]", &facts);
    assert_eq!(expanded_by_sh(&word, "$(echo ran)"), "[$(echo ran)]");
    // Escapes as before; colours too.
    let word = prompt_word("\\[\\e[32m\\]\\u\\[\\e[0m\\]", &facts);
    assert_eq!(expanded_by_sh(&word, ""), "\x1b[32muser\x1b[0m");
    // With nothing to expand, the same text as expand_prompt gives.
    for template in ["\\u@\\h:\\w\\$ ", "end\\", "\\q", "a\\nb"] {
        let plain = PromptFacts { directory: "/docs", ..facts };
        assert_eq!(expanded_by_sh(&prompt_word(template, &plain), ""), expand_prompt(template, &plain), "{template:?}");
    }
}

#[test]
fn a_prompt_s_escapes() {
    let facts = PromptFacts { directory: "/docs/notes", user: "user", host: "taaj", time: 86_400 * 3 + 13 * 3600 + 5 * 60 + 9, status: 2 };
    assert_eq!(expand_prompt("\\u@\\h:\\w\\$ ", &facts), "user@taaj:/docs/notes$ ");
    assert_eq!(expand_prompt("[\\t] \\W (\\?)> ", &facts), "[13:05:09] notes (2)> ");
    assert_eq!(expand_prompt("\\[\\e[32m\\]ok\\[\\e[0m\\]\\n\\\\ \\q", &facts), "\x1b[32mok\x1b[0m\n\\ \\q");
    assert_eq!(expand_prompt("end\\", &facts), "end\\");
    let root = PromptFacts { directory: "/", ..facts };
    assert_eq!(expand_prompt("\\W", &root), "/");
}

#[test]
fn quotes_are_read_as_the_language_reads_them() {
    // shell-10 (K268): a quoted name is looked up without its quotes; a
    // quoted operator is no operator; strings are yellow; a quote not
    // closed is marked; a name made by `$` is not coloured.
    let (green, red, yellow, magenta, plain) = (console::Colour::Index(2), console::Colour::Index(1), console::Colour::Index(3), console::Colour::Index(5), console::Colour::Default);
    let shown = |commands: &[&str], typed: &str| {
        let mut g = grid(60);
        let mut e = coloured(&mut g, "> ", commands, "");
        type_on(&mut e, &mut g, typed.as_bytes());
        assert_eq!(row_of(&g, 0), alloc::format!("> {typed}"));
        g
    };
    let g = shown(&["ls", "echo"], "'ls' \"a b\" | e\"ch\"o 'x;y' z");
    assert_eq!(colour(&g, 2, 0), green, "'ls' is ls");
    assert_eq!(colour(&g, 3, 0), green);
    assert_eq!((colour(&g, 7, 0), colour(&g, 9, 0), colour(&g, 11, 0)), (yellow, yellow, yellow), "a string, quotes and all");
    assert_eq!(colour(&g, 15, 0), green, "e\"ch\"o is echo");
    assert_eq!(colour(&g, 24, 0), yellow, "'x;y': no ; inside");
    assert_eq!(colour(&g, 25, 0), yellow, "y is no command");
    assert_eq!(colour(&g, 28, 0), plain, "a plain argument");
    // A quoted keyword is a command's name, and none here.
    let g = shown(&["ls"], "'if' ls");
    assert_eq!((colour(&g, 2, 0), colour(&g, 7, 0)), (red, plain), "'if' is no keyword: ls after it an argument");
    // A name made by $ or a backquote: not known until it runs.
    let g = shown(&["ls"], "$cmd x; \"$c\" y; `w` z");
    assert_eq!((colour(&g, 2, 0), colour(&g, 10, 0), colour(&g, 18, 0)), (plain, plain, plain));
    // A quote not closed: its mark magenta, the rest a string.
    let g = shown(&["echo"], "echo 'it is");
    assert_eq!((colour(&g, 7, 0), colour(&g, 8, 0), colour(&g, 12, 0)), (magenta, yellow, yellow));
    let g = shown(&[], "\"ls");
    assert_eq!(colour(&g, 2, 0), magenta, "even in a command's name");
    // Escapes: \; is a character, not an operator.
    let g = shown(&["echo"], "echo a\\;b c");
    assert_eq!(colour(&g, 12, 0), plain, "c is an argument still");
    // Assignments, quoted values and all; a quoted one is no assignment.
    let g = shown(&["ls"], "X=\"a b\" ls");
    assert_eq!((colour(&g, 4, 0), colour(&g, 10, 0)), (yellow, green));
    let g = shown(&["ls"], "'X=1' ls");
    assert_eq!(colour(&g, 2, 0), red, "'X=1' is a command's name");
    // A comment: as typed.
    let g = shown(&["ls"], "ls # \"x\" rm");
    assert_eq!((colour(&g, 7, 0), colour(&g, 11, 0)), (plain, plain));
}

#[test]
fn a_closed_string_is_sent_whole_in_its_colour() {
    // What the boot test looks for (shell-10): typed key by key, the
    // closing quote redraws the string in yellow from its opening quote.
    let mut e = Editor::new();
    e.set_colours(true, false, alloc::vec!["echo".to_string()]);
    e.begin("> ", 80);
    let mut out = Vec::new();
    for k in b"echo 'a b' x" {
        e.feed(&[*k], &mut out);
    }
    let text = String::from_utf8_lossy(&out);
    assert!(text.contains("\x1b[33m'a b'"), "{text:?}");
}

#[test]
fn a_syntax_error_is_shown_on_red_and_checked_once_a_line() {
    // shell-12: the checker says where the first wrong word starts; it is
    // drawn on red (SGR 41). The same line redrawn asks it nothing more.
    let asked = alloc::rc::Rc::new(core::cell::Cell::new(0));
    let counter = asked.clone();
    let mut g = grid(40);
    let mut e = coloured(&mut g, "> ", &["ls", "wc"], "");
    e.set_checker(Some(alloc::boxed::Box::new(move |text: &str| {
        counter.set(counter.get() + 1);
        text.find(" | |").map(|at| (at + 3, "syntax error: '|' where a command should be".to_string()))
    })));
    type_on(&mut e, &mut g, b"ls | | wc");
    assert!(row_of(&g, 0).starts_with("> ls | | wc  syntax error"), "the reason after it (shell-14)");
    let red = console::Colour::Index(1);
    assert_eq!(g.background(g.attr(7, 0)), red, "the second |");
    assert_ne!(g.background(g.attr(5, 0)), red, "the first is right");
    assert_ne!(g.background(g.attr(9, 0)), red);
    let typed = asked.get();
    assert!(typed <= 2 * 9, "about once a key: {typed}");
    // The cursor moved: the same line, nothing asked.
    type_on(&mut e, &mut g, b"\x1b[D\x1b[D\x1b[C");
    assert_eq!(asked.get(), typed);
    // Mended: nothing on red.
    type_on(&mut e, &mut g, b"\x05\x7f\x7f\x7f\x7fwc");
    assert_eq!(row_of(&g, 0), "> ls | wc");
    assert!((0..12).all(|c| g.background(g.attr(c, 0)) != red));
}

#[test]
fn a_program_put_in_bin_while_typing_turns_its_name_green() {
    // shell-13: the shell heard /bin change and gives the new list; the
    // line is shown again only if that changes a colour. Measured with
    // 2000 commands: what a key costs when /bin did change.
    let mut g = grid(40);
    let mut e = coloured(&mut g, "> ", &["ls"], "");
    type_on(&mut e, &mut g, b"newprog x");
    assert_eq!(colour(&g, 2, 0), console::Colour::Index(1), "not there yet");
    let mut many: Vec<String> = (0..2000).map(|n| alloc::format!("prog{n:04}")).collect();
    many.push("ls".to_string());
    let mut out = Vec::new();
    e.set_commands(many.clone(), &mut out);
    g.write_all(&out, &mut |_| {});
    assert_eq!(colour(&g, 2, 0), console::Colour::Index(1), "still not");
    many.push("newprog".to_string());
    let start = std::time::Instant::now();
    let mut out = Vec::new();
    e.set_commands(many.clone(), &mut out);
    let took = start.elapsed();
    g.write_all(&out, &mut |_| {});
    assert_eq!(colour(&g, 2, 0), console::Colour::Index(2), "green now");
    assert_eq!(row_of(&g, 0), "> newprog x", "the line as it was");
    std::println!("2001 commands given again: {took:?}");
    assert!(took.as_millis() < 50, "{took:?}");
    // The same list again: nothing written.
    let mut out = Vec::new();
    e.set_commands(many, &mut out);
    assert!(out.is_empty());
}

#[test]
fn why_the_line_is_wrong_is_greyed_after_it() {
    // shell-14: the checker's reason, after the line while the cursor is
    // at its end - not taken by Right, gone when the cursor moves back or
    // the line is mended, never past the row.
    let mut g = grid(60);
    let mut e = coloured(&mut g, "> ", &["ls", "wc"], "");
    e.set_checker(Some(alloc::boxed::Box::new(|text: &str| text.find(" | |").map(|at| (at + 3, "syntax error: '|' where a command should be".to_string())))));
    type_on(&mut e, &mut g, b"ls | |");
    assert_eq!(row_of(&g, 0), "> ls | |  syntax error: '|' where a command should be");
    assert_eq!(colour(&g, 12, 0), console::Colour::Index(8), "grey");
    assert_eq!(g.cursor(), (8, 0), "the cursor at the line's end");
    // Right takes nothing.
    type_on(&mut e, &mut g, b"\x1b[C");
    assert_eq!(e.line.iter().collect::<String>(), "ls | |");
    // The cursor moved back: gone.
    type_on(&mut e, &mut g, b"\x1b[D");
    assert_eq!(row_of(&g, 0), "> ls | |");
    // At the end again, and mended: gone.
    type_on(&mut e, &mut g, b"\x05\x7fwc");
    assert_eq!(row_of(&g, 0), "> ls | wc");
    // Cut to the row.
    let mut g = grid(20);
    let mut e = coloured(&mut g, "> ", &["ls"], "");
    e.set_checker(Some(alloc::boxed::Box::new(|text: &str| text.find(" | |").map(|at| (at + 3, "syntax error: a long reason".to_string())))));
    type_on(&mut e, &mut g, b"ls | |");
    assert_eq!(row_of(&g, 0).chars().count() <= 20, true);
    assert_eq!(g.cursor(), (8, 0));
}

#[test]
fn the_command_is_green_if_known_and_red_if_not() {
    let mut g = grid(40);
    let mut e = coloured(&mut g, "> ", &["ls", "echo"], "");
    type_on(&mut e, &mut g, b"l");
    assert_eq!(colour(&g, 2, 0), console::Colour::Index(1), "'l' is no command");
    type_on(&mut e, &mut g, b"s docs | grep x; X=1 echo hi");
    assert_eq!(row_of(&g, 0), "> ls docs | grep x; X=1 echo hi");
    let at = |text: &str| row_of(&g, 0).find(text).expect("on the row");
    // Shown again in green when it became one.
    assert_eq!(colour(&g, at("ls"), 0), console::Colour::Index(2));
    assert_eq!(colour(&g, at("docs"), 0), console::Colour::Default, "an argument is plain");
    assert_eq!(colour(&g, at("grep"), 0), console::Colour::Index(1), "after |, a command again");
    assert_eq!(colour(&g, at("X=1"), 0), console::Colour::Default, "an assignment is not the command");
    assert_eq!(colour(&g, at("echo"), 0), console::Colour::Index(2));
    // Keywords and paths count as known.
    let mut g = grid(40);
    let mut e = coloured(&mut g, "> ", &[], "");
    type_on(&mut e, &mut g, b"if /bin/x");
    assert_eq!((colour(&g, 2, 0), colour(&g, 5, 0)), (console::Colour::Index(2), console::Colour::Index(2)));
    // A function's braces are the language's (the first boot showed "}" red).
    let mut g2 = grid(40);
    let mut e2 = coloured(&mut g2, "> ", &["ls"], "");
    type_on(&mut e2, &mut g2, b"f() { ls; }");
    assert_eq!(colour(&g2, 12, 0), console::Colour::Index(2), "{:?}", row_of(&g2, 0));
    // Enter: the line as it was, the colours reset after it.
    assert_eq!(type_on(&mut e, &mut g, b"\n"), Step::Line("if /bin/x".into()));
    g.write_all(b"after", &mut |_| {});
    assert_eq!(g.attr(0, 1), console::Attr(0));
}

#[test]
fn the_history_suggests_the_rest_and_right_takes_it() {
    let mut g = grid(40);
    let mut e = coloured(&mut g, "> ", &["ls"], "ls docs\necho hi\nls -l\n");
    type_on(&mut e, &mut g, b"l");
    // The newest line that starts so, grey, after the cursor.
    assert_eq!(row_of(&g, 0), "> ls -l");
    assert_eq!(g.cursor(), (3, 0));
    assert_eq!(colour(&g, 3, 0), console::Colour::Index(8));
    type_on(&mut e, &mut g, b"s d");
    assert_eq!(row_of(&g, 0), "> ls docs");
    // A key that does not match: gone.
    type_on(&mut e, &mut g, b"x");
    assert_eq!(row_of(&g, 0), "> ls dx");
    type_on(&mut e, &mut g, b"\x08");
    // Right takes it; Enter runs it.
    type_on(&mut e, &mut g, b"\x1b[C");
    assert_eq!((row_of(&g, 0), g.cursor()), ("> ls docs".into(), (9, 0)));
    assert_eq!(colour(&g, 6, 0), console::Colour::Default, "typed now, not suggested");
    assert_eq!(type_on(&mut e, &mut g, b"\n"), Step::Line("ls docs".into()));
    // Enter with a suggestion showing: it goes, the line runs as typed.
    let mut g = grid(40);
    let mut e = coloured(&mut g, "> ", &[], "echo hello\n");
    type_on(&mut e, &mut g, b"ech");
    assert_eq!(row_of(&g, 0), "> echo hello");
    assert_eq!(type_on(&mut e, &mut g, b"\n"), Step::Line("ech".into()));
    assert_eq!(row_of(&g, 0), "> ech");
    // Not in the middle of the line; cut to the row's width.
    let mut g = grid(12);
    let mut e = coloured(&mut g, "> ", &[], "echo a long line\n");
    type_on(&mut e, &mut g, b"ec");
    assert_eq!(row_of(&g, 0), "> echo a lo");
    type_on(&mut e, &mut g, b"\x1b[D");
    assert_eq!(row_of(&g, 0), "> ec");
}

#[test]
fn colours_are_off_unless_asked_for() {
    let mut e = Editor::new();
    e.load_history("ls docs\n");
    e.begin("> ", 40);
    let mut out = Vec::new();
    e.feed(b"l\x1b[Cx\n", &mut out);
    assert!(!out.contains(&0x1b), "no escape sequences: {out:?}");
}

#[test]
fn a_bracketed_paste_is_put_in_the_line_and_not_run() {
    // term-16: copied text with line ends, pasted at the prompt - between
    // ESC [ 200 ~ and ESC [ 201 ~ - is text in the line, run only at
    // Enter, all of it, as the language reads a script.
    let mut t = Typing::new(80);
    t.keys(b"echo \x1b[200~one\r\ntwo\tthree\n\x1b[201~");
    assert!(t.lines.is_empty(), "nothing run before Enter: {:?}", t.lines);
    assert_eq!(t.line(), "echo one\ntwo\tthree\n");
    // Shown on its row: the line ends and the tab as marks a cell wide.
    assert_eq!(t.shows(), ("taaj:/> echo one\u{21B5}two\u{21E5}three\u{21B5}".to_string(), 19));
    // Editable as any text, and Enter runs it.
    t.keys(b"\x7f\n");
    assert_eq!(t.lines, vec!["echo one\ntwo\tthree".to_string()]);
    // Kept for Up in this session, not for the history file (a line each).
    assert_eq!(t.editor.history().last().map(String::as_str), Some("echo one\ntwo\tthree"));
    assert!(!t.editor.history_text().is_empty());
    assert!(!t.editor.to_save("").contains("two"));
    // After the paste, Enter and Tab are keys again.
    t.keys(b"ls\n");
    assert_eq!(t.lines.last().map(String::as_str), Some("ls"));
}

#[test]
fn a_paste_cannot_act_as_keys() {
    // term-16: inside the brackets, control codes and escapes do
    // nothing - no Ctrl+U emptying the line, no arrows, no Enter - and
    // only ESC [ 201 ~ ends it.
    let mut t = Typing::new(80);
    t.keys(b"keep \x1b[200~a\x15b\x1b[Dc\x1bbd\x03e\x1b[201~");
    assert_eq!(t.line(), "keep abcde");
    assert!(t.lines.is_empty());
    // A paste whose end never came (a dropped key) ends with the line:
    // the next line's Enter is Enter.
    t.keys(b"\x1b[200~x");
    t.editor.cancel();
    t.editor.begin(PROMPT, 80);
    t.keys(b"y\n");
    assert_eq!(t.lines, vec!["y".to_string()]);
    // An end with no start is nothing.
    t.keys(b"\x1b[201~z\n");
    assert_eq!(t.lines.last().map(String::as_str), Some("z"));
}

#[test]
fn a_cut_paste_is_said_and_needs_a_second_enter() {
    // term-16, the coordinator's rule: a paste cut short may be another
    // command (a path cut short is another path). Said on a row of its
    // own; the first Enter only says it is seen; the second runs it.
    let mut t = Typing::new(80);
    t.keys(b"rm \x1b[200~/tmp/a-long-na\x1b[202~");
    assert_eq!(t.line(), "rm /tmp/a-long-na");
    assert!(t.screen.rows.iter().any(|row| row.iter().collect::<String>().starts_with(CUT_NOTE)), "the note is on the screen");
    assert_eq!(t.shows().0, "taaj:/> rm /tmp/a-long-na", "the line again under it");
    t.keys(b"\n");
    assert!(t.lines.is_empty(), "the first Enter runs nothing");
    assert!(t.screen.rows.iter().any(|row| row.iter().collect::<String>().starts_with(CUT_SEEN)));
    t.keys(b"\n");
    assert_eq!(t.lines, vec!["rm /tmp/a-long-na".to_string()]);
    // The next line's Enter is one Enter again.
    t.keys(b"ls\n");
    assert_eq!(t.lines.last().map(String::as_str), Some("ls"));

    // Cut by the line's own room (LINE_MAX bytes): the same, once.
    let mut t = Typing::new(80);
    let mut paste = b"\x1b[200~".to_vec();
    paste.extend(core::iter::repeat_n(b'x', LINE_MAX + 50));
    paste.extend_from_slice(b"\x1b[201~");
    t.keys(&paste);
    assert_eq!(t.line().len(), LINE_MAX);
    let notes = t.screen.rows.iter().filter(|row| row.iter().collect::<String>().starts_with(CUT_NOTE)).count();
    assert_eq!(notes, 1, "said once, not for each character lost");
    t.keys(b"\n");
    assert!(t.lines.is_empty());
    t.keys(b"\n");
    assert_eq!(t.lines.len(), 1);

    // A whole paste: one Enter, as before; Ctrl+C drops the note with
    // the line.
    let mut t = Typing::new(80);
    t.keys(b"\x1b[200~echo hi\x1b[201~\n");
    assert_eq!(t.lines, vec!["echo hi".to_string()]);
    t.keys(b"\x1b[200~x\x1b[202~");
    t.editor.cancel();
    t.editor.begin(PROMPT, 80);
    t.keys(b"y\n");
    assert_eq!(t.lines.last().map(String::as_str), Some("y"));
}

#[test]
fn history_lists_numbers_finds_and_clears() {
    // shell-17.
    assert_eq!(history_ask(&[]), Ok(HistoryAsk::All));
    assert_eq!(history_ask(&["3"]), Ok(HistoryAsk::Last(3)));
    assert_eq!(history_ask(&["99999999999999999999999"]), Ok(HistoryAsk::Last(usize::MAX)));
    assert_eq!(history_ask(&["-c"]), Ok(HistoryAsk::Clear));
    assert_eq!(history_ask(&["cd", "/bin"]), Ok(HistoryAsk::Matching("cd /bin".to_string())));
    assert_eq!(history_ask(&["--", "-c"]), Ok(HistoryAsk::Matching("-c".to_string())));
    assert_eq!(history_ask(&["--", "12"]), Ok(HistoryAsk::Matching("12".to_string())));
    assert!(history_ask(&["-x"]).is_err());
    assert_eq!(history_ask(&["-"]), Ok(HistoryAsk::Matching("-".to_string())));
    let mut t = Typing::new(80);
    t.keys(b"ls\ncd /bin\necho hi\n\x1b[200~a\nb\x1b[201~\n");
    let listed = t.editor.history_listing(&HistoryAsk::All);
    assert_eq!(listed, vec![(1, "ls".to_string()), (2, "cd /bin".to_string()), (3, "echo hi".to_string()), (4, "a\u{21B5}b".to_string())]);
    assert_eq!(t.editor.history_listing(&HistoryAsk::Last(2)).iter().map(|(n, _)| *n).collect::<Vec<_>>(), vec![3, 4]);
    assert_eq!(t.editor.history_listing(&HistoryAsk::Last(0)), vec![]);
    assert_eq!(t.editor.history_listing(&HistoryAsk::Matching("c".to_string())).iter().map(|(n, _)| *n).collect::<Vec<_>>(), vec![2, 3]);
    assert_eq!(shown_history_line("x\x1b[2Jy\u{85}"), "x?[2Jy?");
    // Cleared: nothing listed, Up finds nothing, nothing left to save.
    t.editor.clear_history();
    assert!(t.editor.history_listing(&HistoryAsk::All).is_empty());
    assert_eq!(t.editor.to_save(""), "");
    t.keys(b"\x1b[A");
    assert_eq!(t.line(), "");
}

#[test]
fn words_are_deleted_by_the_same_rule_as_edit() {
    // lineedit-words: Alt+Backspace back a word, Ctrl+Delete and Alt+D
    // forward one - the stops Ctrl+Left and Right make; Ctrl+W still
    // back to a blank, as bash's.
    let mut t = Typing::new(80);
    t.keys(b"cat /etc/my_file.txt");
    t.keys(b"\x1b\x7f");
    assert_eq!(t.line(), "cat /etc/my_file.");
    t.keys(b"\x1b\x08");
    assert_eq!(t.line(), "cat /etc/my_file", "the '.' a word of its own; ESC BS as ESC DEL");
    t.keys(b"\x1b\x7f");
    assert_eq!(t.line(), "cat /etc/", "my_file one word");
    t.keys(b"\x17");
    assert_eq!(t.line(), "cat ", "Ctrl+W: back to the blank");
    t.keys(b"x_y + z\x01");
    t.keys(b"\x1b[3;5~");
    assert_eq!(t.line(), " x_y + z");
    t.keys(b"\x1bd");
    assert_eq!(t.line(), " + z", "over the blank, then the word");
    t.keys(b"\x1bd");
    assert_eq!(t.line(), " z");
    // An accent goes with its letter.
    let mut t = Typing::new(80);
    t.keys("echo cafe\u{301}".as_bytes());
    t.keys(b"\x1b\x7f");
    assert_eq!(t.line(), "echo ");
    // At the ends: nothing to take.
    t.keys(b"\x1bd");
    assert_eq!(t.line(), "echo ");
    t.keys(b"\x01\x1b\x7f");
    assert_eq!(t.line(), "echo ");
}

/// The terminal made `width` wide (winch-1): what the editor draws again,
/// written on a screen of the new width.
fn resized(t: &mut Typing, width: usize) -> Vec<u8> {
    let mut out = Vec::new();
    t.editor.resize(width, &mut out);
    t.screen.width = width;
    t.screen.write(&out);
    out
}

#[test]
fn a_resize_leaves_a_line_that_fits_either_way_alone() {
    let mut t = Typing::new(80);
    t.keys(b"echo hi\x1b[D\x1b[D");
    assert!(resized(&mut t, 40).is_empty());
    assert!(resized(&mut t, 120).is_empty());
    assert!(resized(&mut t, 120).is_empty(), "the same width again");
    // Still edited where the cursor is.
    t.keys(b"X");
    assert_eq!(t.line(), "echo Xhi");
    assert_eq!(t.shows(), ("taaj:/> echo Xhi".to_string(), 6));
}

#[test]
fn a_resize_draws_a_line_again_when_it_wraps_at_either_width() {
    // Narrower, the cursor in the middle: the line no longer fits on a
    // row, so it is drawn again whole, and edited at its end.
    let mut t = Typing::new(80);
    let long = "echo 0123456789012345678901234567890123456789";
    t.keys(long.as_bytes());
    t.keys(b"\x1b[D\x1b[D\x1b[D");
    let out = resized(&mut t, 30);
    assert!(out.starts_with(b"\n") && out.ends_with(long.as_bytes()), "{:?}", String::from_utf8_lossy(&out));
    t.keys(b"Y");
    assert_eq!(t.line(), alloc::format!("{long}Y"));
    // Wider again: on one row, after the prompt, the cursor at the
    // editor's place - and edited there.
    let out = resized(&mut t, 100);
    assert!(out.starts_with(b"\n"), "{:?}", String::from_utf8_lossy(&out));
    assert_eq!(t.shows(), (alloc::format!("{PROMPT}{long}Y"), long.len() + 1));
    t.keys(b"\x1b[D\x1b[DZ");
    assert_eq!(t.line(), alloc::format!("{}Z9Y", &long[..long.len() - 1]));
    assert_eq!(t.shows(), (alloc::format!("{PROMPT}{}", t.line()), long.len()));
}

#[test]
fn a_resize_mid_search_shows_the_search_again() {
    let mut t = Typing::new(30);
    t.keys(b"echo a line that is long enough to wrap\n");
    t.keys(b"\x12echo");
    let out = resized(&mut t, 100);
    assert!(String::from_utf8_lossy(&out).contains("(search) echo: echo a line that is long enough to wrap"), "{:?}", String::from_utf8_lossy(&out));
}

#[test]
fn a_resize_to_0_is_80() {
    let mut t = Typing::new(40);
    t.keys(b"echo 0123456789012345678901234567890123456789");
    assert!(!resized(&mut t, 0).is_empty());
    assert_eq!(t.editor.columns, 80);
}

/// The shell's part (k268-paths-1): `paths_wanted` answered from `files`
/// (a path and what it names; anything else missing), as the shell does
/// after each batch of keys. The words asked, for the test to look at.
fn answer_paths(e: &mut Editor, g: &mut console::Grid, files: &[(&str, PathKind)]) -> Vec<String> {
    let wanted = e.paths_wanted();
    let answers = wanted.iter().map(|w| (w.clone(), files.iter().find(|(p, _)| p == w).map_or(PathKind::Missing, |&(_, k)| k))).collect();
    let mut out = Vec::new();
    e.set_paths(answers, &mut out);
    g.write_all(&out, &mut |_| {});
    wanted
}

#[test]
fn a_path_typed_is_coloured_by_what_it_names() {
    // k268-paths-1, K268's "a command's own errors (a path that does not
    // exist)", as fish shows them.
    use console::Colour::Index;
    let files = [("/bin/ls", PathKind::File), ("/docs", PathKind::Directory), ("notes.txt", PathKind::File)];
    let mut g = grid(60);
    let mut e = coloured(&mut g, "> ", &["cat", "echo"], "");
    // A command named by a path: green until the shell says, then by
    // what it is - a file green, missing or a directory red.
    type_on(&mut e, &mut g, b"/bin/nope");
    assert_eq!(colour(&g, 2, 0), Index(2), "not looked at yet: taken to be one");
    assert_eq!(answer_paths(&mut e, &mut g, &files), ["/bin/nope"]);
    assert_eq!((row_of(&g, 0).as_str(), colour(&g, 2, 0), colour(&g, 10, 0)), ("> /bin/nope", Index(1), Index(1)));
    let mut g = grid(60);
    let mut e = coloured(&mut g, "> ", &["cat", "echo"], "");
    type_on(&mut e, &mut g, b"/bin/ls /docs; /docs");
    answer_paths(&mut e, &mut g, &files);
    assert_eq!(colour(&g, 2, 0), Index(2), "a file: green");
    assert_eq!(colour(&g, 17, 0), Index(1), "a directory as a command: red");
    // An argument there is: underlined; one that is not, and options,
    // patterns, `~`, `$`'s and quoted words: as before, never asked.
    let mut g = grid(60);
    let mut e = coloured(&mut g, "> ", &["cat", "echo"], "");
    type_on(&mut e, &mut g, b"cat -n notes.txt new *.rs ~/x $HOME 'notes.txt' >/docs");
    let asked = answer_paths(&mut e, &mut g, &files);
    assert_eq!(asked, ["notes.txt", "new", "/docs"]);
    let underlined = |g: &console::Grid, column: usize| g.attr(column, 0).underline();
    let line = row_of(&g, 0);
    let at = |word: &str| line.find(word).unwrap();
    assert!((at("notes.txt")..at("notes.txt") + 9).all(|c| underlined(&g, c)), "{line}");
    assert!(!underlined(&g, at("notes.txt") + 9), "the blank after it plain");
    assert!(!underlined(&g, at("new")) && !underlined(&g, at("-n")) && !underlined(&g, at("*.rs")) && !underlined(&g, at("~/x")));
    assert!(!underlined(&g, at("'notes")) && colour(&g, at("'notes"), 0) == Index(3), "a quoted one keeps its yellow");
    assert!(underlined(&g, at("/docs")), "a redirection's file too");
    assert_eq!(colour(&g, at("/docs"), 0), console::Colour::Default, "underlined, not coloured");
    assert_eq!(colour(&g, 2, 0), Index(2), "cat still green");
    // Answered once: the next batch asks nothing more.
    assert!(e.paths_wanted().is_empty());
    // A new line forgets: what the last command made is looked at again.
    e.begin("> ", 60);
    type_on(&mut e, &mut g, b"cat notes.txt");
    assert_eq!(e.paths_wanted(), ["notes.txt"]);
}

#[test]
fn the_paths_asked_and_kept_are_bounded() {
    // k268-paths-1: a pasted line of many names asks PATHS_ASKED_MAX at
    // a time, each once; PATHS_KEPT_MAX answers are kept, and never one
    // for a word too long.
    let mut g = grid(80);
    let mut e = coloured(&mut g, "> ", &["echo"], "");
    let words: Vec<String> = (0..50).map(|i| alloc::format!("w{i}")).collect();
    type_on(&mut e, &mut g, alloc::format!("echo {}", words.join(" ")).as_bytes());
    let mut asked: Vec<String> = Vec::new();
    // Bounded: an editor that asked an answered word again would loop
    // here for ever, growing `asked` until the machine ran out of
    // memory (Bugs 4) - it must fail instead.
    for batch in 0.. {
        assert!(batch <= words.len().div_ceil(PATHS_ASKED_MAX), "still asking after every word was answered: {asked:?}");
        let wanted = answer_paths(&mut e, &mut g, &[]);
        assert!(wanted.len() <= PATHS_ASKED_MAX);
        if wanted.is_empty() {
            break;
        }
        asked.extend(wanted);
    }
    assert_eq!(asked, words, "every one, once, in the line's order");
    let mut out = Vec::new();
    e.set_paths((0..100).map(|i| (alloc::format!("k{i}"), PathKind::File)).collect(), &mut out);
    assert_eq!(e.paths.len(), PATHS_KEPT_MAX);
    assert_eq!(e.path_kind("k99"), Some(PathKind::File), "the newest kept");
    assert_eq!(e.path_kind("k0"), None, "the oldest forgotten");
    e.set_paths(alloc::vec![("x".repeat(PATH_WORD_MAX + 1), PathKind::File), (String::new(), PathKind::File)], &mut out);
    assert_eq!(e.path_kind(&"x".repeat(PATH_WORD_MAX + 1)), None);
    assert_eq!(e.path_kind(""), None);
    // An answer given again replaces the first, not kept twice.
    e.set_paths(alloc::vec![("k99".into(), PathKind::Missing)], &mut out);
    assert_eq!((e.path_kind("k99"), e.paths.iter().filter(|(p, _)| p == "k99").count()), (Some(PathKind::Missing), 1));
    assert!(!may_be_path(&"x".repeat(PATH_WORD_MAX + 1)) && may_be_path(&"x".repeat(PATH_WORD_MAX)));
    assert!(!may_be_path("a\x01b") && !may_be_path("") && !may_be_path("a?") && !may_be_path("[ab]"));
    // Off without the colours, and while searching the history.
    let mut e = Editor::new();
    e.begin("> ", 80);
    type_on(&mut e, &mut g, b"cat notes.txt");
    assert!(e.paths_wanted().is_empty());
    let mut e = coloured(&mut g, "> ", &["cat"], "cat notes.txt\n");
    type_on(&mut e, &mut g, b"cat new");
    assert_eq!(e.paths_wanted(), ["new"], "asked before the search");
    type_on(&mut e, &mut g, b"\x12cat");
    assert!(e.paths_wanted().is_empty());
}

#[test]
fn an_underline_never_runs_into_a_colour() {
    // k268-paths-1: SGR 4 is an attribute; between it and a colour the
    // style goes through plain, both ways.
    let mut out = Vec::new();
    push_styled(&mut out, &['a', 'b', 'c'], &[KNOWN, PATH, STRING]);
    assert_eq!(out, b"\x1b[32ma\x1b[0m\x1b[4mb\x1b[0m\x1b[33mc\x1b[0m");
    let mut out = Vec::new();
    push_styled(&mut out, &['a', 'b'], &[KNOWN, UNKNOWN]);
    assert_eq!(out, b"\x1b[32ma\x1b[31mb\x1b[0m", "colours as before");
}
