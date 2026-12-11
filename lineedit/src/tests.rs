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
    let mut t = Typing::new(80);
    t.keys(b"cp /bin/old.txt  new");
    // Ctrl+Left: to the start of "new", then over the blanks to "txt".
    t.keys(b"\x1b[1;5D");
    assert_eq!(t.shows().1, 17);
    t.keys(b"\x1b[1;5D");
    assert_eq!(t.shows().1, 12);
    // Alt+B (ESC b), and Alt+Left (ESC [ 1 ; 3 D): "old", then "bin".
    t.keys(b"\x1bb");
    assert_eq!(t.shows().1, 8);
    t.keys(b"\x1b[1;3D");
    assert_eq!(t.shows().1, 4);
    // Text goes in where the cursor is.
    t.keys(b"s");
    assert_eq!(t.line(), "cp /sbin/old.txt  new");
    // Ctrl+Right: to the end of "sbin"; Alt+F (ESC f): of "old".
    t.keys(b"\x1b[1;5C");
    assert_eq!(t.shows(), ("taaj:/> cp /sbin/old.txt  new".to_string(), 8));
    t.keys(b"\x1bf");
    assert_eq!(t.shows().1, 12);
    // Past the last word, and back before the first: the line's ends.
    t.keys(b"\x1b[1;5C\x1b[1;5C\x1b[1;5C");
    assert_eq!(t.shows().1, 21);
    t.keys(b"\x1b[1;5D\x1b[1;5D\x1b[1;5D\x1b[1;5D\x1b[1;5D\x1b[1;5D");
    assert_eq!(t.shows().1, 0);
    // Shift with an arrow is the arrow; plain Left is still one character.
    t.keys(b"\x1b[1;2C\x1b[C\x1b[D");
    assert_eq!(t.shows().1, 1);
    // Ctrl+Delete (ESC [ 3 ; 5 ~) is Delete; ESC and another letter
    // is that letter, as before.
    t.keys(b"\x1b[3;5~\x1bx");
    assert_eq!(t.line(), "cx /sbin/old.txt  new");
    // A word sequence cut into pieces, as the serial port sends it:
    // from after "cx" over the blank and "sbin".
    t.keys(b"\x1b[1");
    t.keys(b";5");
    t.keys(b"C");
    assert_eq!(t.shows().1, 8);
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
