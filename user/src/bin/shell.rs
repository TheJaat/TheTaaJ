//! The shell: reads a line from the keyboard, runs it as a command.
//!
//! One startup handle, from init: the channel to the registry. What
//! the shell works with it asks for there, by name (taaj::services):
//!   keys        the channel from the keyboard driver (receive only)
//!   display     the channel to the display (send only)
//!   init        the request channel to init: "start this program" (it
//!               answers on a channel the request brings)
//!   system      the system handle: looking at memory and processes
//!   files       the request channel to the file service
//!   files.look  the same, for requests that only read
//!   disk.look   the request channel to the disk driver: reads only -
//!               files on the disk are the file service's to change
//! Those are the names that exist for the shell; `services` lists
//! them, and `services NAME` asks for one. The disk driver's other
//! channel, "disk", exists too - for the file service, not here.
//!
//! It has no launcher and no hardware. To run a program it asks init,
//! and sends along what the program is to have: a copy of its channel to
//! the screen, a copy of its channel to the file service. init replies
//! with a handle to the new process, which lets the shell wait for it
//! to end - and end it: Ctrl+C stops the program in the foreground.
//!
//! The line typed at the prompt is the shell's to edit (J83, the
//! `lineedit` crate): while it waits there, it asks the terminal for
//! every key as it comes, without echo (abi::display::MODE, raw; Ctrl+C
//! still the terminal's), and shows the line itself - the cursor moved
//! with the arrows, the lines typed before with Up and Down, a search
//! back through them with Ctrl+R, a name filled in with Tab. The history
//! is kept in /.sh_history; /.shrc, if there is one, is run at the start.
//! While a line runs, the terminal is as it always was - it edits the
//! line (K?-line-discipline - `term`, or the serial port's driver, with
//! `input::discipline`), shows it as it is typed, and sends it whole at
//! Enter - for the programs and for `read`. Either way a key is taken
//! only when the shell says it waits for one (abi::display::READ): what
//! is typed while a program runs is kept by the terminal, unseen, and
//! shows up after the program's output, at the next prompt.
//!
//! Lines typed while a program runs belong to whoever reads next. A
//! program in the foreground that was given no other input has the
//! keyboard as its standard input - but only when it asks: it says it
//! is about to wait for input (abi::stream::WANT), and the shell then
//! sends it the next line. Ctrl+D ends that input. Lines a program
//! never asks for are kept, and read as the shell's next commands. A
//! program may ask the terminal for every key instead (abi::display::
//! MODE, termios's raw mode): each then comes as typed, and goes to it
//! the same way; the shell puts the terminal back as it was when the
//! program ends.
//!
//! A word that is not one of the shell's own commands is looked for as
//! a file: `ls`, `cat`, `write`, `append`, `rm`, `mv` and `cp` are
//! programs on the disk, like any other.
//!
//! A command's output can be sent to a file, and its input taken from
//! one: `ls > list`, `echo more >> list`, `wc < list`. The program is
//! not given the file, or the file service. It is given a channel -
//! its standard output, or input - and the shell stands at the other
//! end, writing what arrives into the file, or sending the file's
//! contents a piece at a time. So redirection is the one way the shell
//! changes files itself, on the user's word; and a program that was
//! granted no files still has none.
//!
//! Commands can be joined: in `cat notes | wc`, what `cat` prints is
//! what `wc` reads. For that the shell makes a channel, gives one end
//! to each program, and keeps neither: the bytes go from one program to
//! the other, and the shell only waits for both to end. One of the
//! shell's own commands may begin a pipeline (`ps | wc`); it runs
//! first, to its end, and what it printed is then sent to the next.
//!
//! A line that ends in `&` is run in the background: the shell starts
//! it, says its number, and takes the next line at once. `jobs` lists
//! what is running so; `kill N` ends job N; `wait` waits until all of
//! them are over; `fg` brings one back to the foreground (K45: job specs
//! as POSIX writes them, `%1`, `%%`, `%-`, `%NAME`, `%?TEXT`, read by
//! `lineedit::jobs`). Ctrl+Z stops the foreground job (SIGTSTP; the
//! kernel holds its programs, K45's kernel half): the shell says
//! `[N]+ stopped  LINE` and gives the prompt back; `fg` continues it
//! (SIGCONT) and waits for it again, `bg` continues it in the
//! background (k45-shell-1). The shell can end exactly the programs it
//! started, because those are the ones it holds a
//! handle to - there is no "kill any process by its number".
//!
//! Everything the shell has running is a job, in one list: the
//! background ones, and - while the shell waits for it - the one in
//! the foreground. One loop (`attend`) watches them all, with the
//! keyboard; "waiting for a command" is that loop until the foreground
//! job is over, and "waiting for a key" is the same loop until a key
//! comes. So a background job whose output goes to a file is served
//! whatever else the shell is doing.
//!
//! The shell is also where the current directory lives: `cd` changes
//! it, `pwd` shows it, the prompt shows it. It is a path the shell
//! remembers and nothing else - the file service is never told. A
//! program that is given the files is told the directory it was started
//! in, and resolves the names it is given against that (taaj::files).
//!
//! `source FILE` runs the lines of a file as if they were typed, one
//! after another, and stops at the first that fails: a script, such as
//! the one that builds the C library on TheTaaJ (libc/build.taaj).
//!
//! Output goes to the screen and to the kernel's debug log (the serial
//! line), which is what the boot tests read.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};
use core::fmt::Write;

use abi::ProcessEntry;
use taaj::disk::Disk;
use taaj::files::{path, FileError, Files, Kind};
use taaj::images::{ImageError, Images};
use taaj::services::{ServiceError, Services};
use taaj::{println, Buffer, Error, Handle};
use lineedit::redirect::{Input, Step, Target};

taaj::program!(main);

// The shell's language (J82): libc's sh.rs, the same file `sh -c` and
// make's recipes run - lists, pipelines, if/while/for/case, functions,
// variables, $(...), wildcards - here with this shell as its system
// (`Keyboard`). It is host-tested alone, by `make libc-test`. Not all of
// it is asked for here (wordexp's checks are libc's), hence the allow.
#[path = "../../../libc/src/sh.rs"]
#[allow(dead_code)]
mod sh;

// What libc's posix_spawn decides before a start (K216): whether a
// program is linked against shared libraries, and what imaged's answer
// means. The same code, so that a program typed by name and one started
// by another program are started alike (k261-macros-2: a dynamic rustc,
// run by name, gets its manifest's names - build-code among them).
#[path = "../../../libc/src/imaged.rs"]
#[allow(dead_code)]
mod imaged_decide;

const LINE_MAX: usize = input::discipline::LINE_MAX;
/// The most the terminal sends at once: a whole line and its "\n".
const PIECE_MAX: usize = input::discipline::PIECE_MAX;
const CTRL_C: &[u8] = b"\x03";
/// Ctrl+Z, sent alone by the terminal under ISIG as Ctrl+C is (K45).
const CTRL_Z: &[u8] = b"\x1a";
/// Ctrl+\, sent alone by the terminal under ISIG (k45-tty-1: VQUIT) -
/// or whichever key a program made VQUIT: SIGQUIT for the foreground job.
const CTRL_BACKSLASH: &[u8] = b"\x1c";
use abi::signal::{SIGCONT, SIGQUIT, SIGTSTP, SIGTTIN, SIGTTOU};

/// The program images the shell's starts have read (images-1): a
/// command typed again is not read again (taaj::images).
static IMAGES: taaj::sync::Mutex<Images> = taaj::sync::Mutex::new(Images::new());
/// "No more input": the end of what is being typed to a program.
const CTRL_D: &[u8] = b"\x04";
/// What the terminal sent while a program ran (lines; keys, in a raw
/// mode), kept; more than this are dropped.
const TYPED_AHEAD_MAX: usize = 256;
/// How long a READ waits for room on the screen before it is kept to
/// send again, in ticks (`Shell::ask_to_read`).
const READ_PATIENCE: u64 = 20;
/// How long the programs a shell started have to end on its SIGTERM,
/// at its session's end (stop-2): less than init gives the shell itself
/// (`STOP_GRACE` in init.rs, 3 s), so that the shell can still kill the
/// rest and end before init kills it.
const CHILD_GRACE: u64 = 2 * abi::TICKS_PER_SECOND;
/// The most keys `stty raw N` reads.
const RAW_KEYS_MAX: usize = 16;

// What each program on the disk is given when run by name (K105): its
// manifest, `user/manifests/NAME.manifest`, built in - MANIFESTS, each
// program's name and its text (user/manifests/list.rs). Without one, none.
include!("../../manifests/list.rs");

/// The names `name`'s manifest gives it: each as (its name for it, the
/// registry's). None if it has none, or one the shell cannot read. With
/// them "swap", for its heap (swap-default-1), unless the manifest says
/// `swap no`.
/// The display's permissions program `name`'s built-in manifest gives its
/// door (PROGRAM's): its windows may cover the screen when it asks (K125,
/// k125-lock-1: `fullscreen`), and may ask the desk to open a file or
/// folder (files-launch-1: `opens`).
fn manifest_permits(name: &str) -> u8 {
    let Some(&(_, text)) = MANIFESTS.iter().find(|&&(program, _)| program == name) else { return 0 };
    let fullscreen = if servicefile::fullscreen(text) { gui::protocol::PERMIT_FULLSCREEN } else { 0 };
    let opens = if servicefile::opens(text) { gui::protocol::PERMIT_OPENS } else { 0 };
    fullscreen | opens
}

fn manifest(name: &str) -> Vec<(&'static str, &'static str)> {
    let Some(&(_, text)) = MANIFESTS.iter().find(|&&(program, _)| program == name) else { return Vec::new() };
    let Ok(mut names) = servicefile::manifest(text) else { return Vec::new() };
    if servicefile::swaps(text) {
        with_swap(&mut names);
    }
    names
}

/// Whether the program read into `image` is linked against shared
/// libraries (libc's `imaged::dynamic`, as posix_spawn decides it): only
/// such a rustc is given build-code (k261-cargo-2, second review). Not
/// readable: no.
fn image_dynamic(image: Handle) -> bool {
    let (Ok(size), Ok(address)) = (taaj::memory_size(image), taaj::memory_map(image, false)) else {
        return false;
    };
    // SAFETY: a read-only mapping of the object's `size` bytes, unmapped
    // below after its only use.
    let bytes = unsafe { core::slice::from_raw_parts(address, size as usize) };
    let dynamic = imaged_decide::dynamic(bytes) == Some(true);
    let _ = taaj::memory_unmap(address);
    dynamic
}

/// "swap" added to `names`, if they are not empty and it is not there
/// (swap-default-1). Never to none: each program given names has a
/// namespace of its own in the registry while it runs, and the registry
/// held at most 30 until k286-1 (it waited on all their channels with one
/// object_wait, 32 things at most) - one for every program run would have
/// filled it. It holds 256 now (a port); until k286-2 a program given no
/// names keeps its heap reserved.
fn with_swap(names: &mut Vec<(&'static str, &'static str)>) {
    if !names.is_empty() && !names.iter().any(|&(name, _)| name == servicefile::SWAP_NAME.0) {
        names.push(servicefile::SWAP_NAME);
    }
}

/// The shell's own commands - the words `run_words` knows, and must be
/// kept the same as. They read no input, so in a pipeline one may only
/// stand first. (echo, cd, pwd, exit and source are the language's
/// builtins, sh.rs's, since J82.)
const OWN_COMMANDS: &[&str] =
    &["help", "clear", "uptime", "mem", "ps", "time", "run", "with", "fs", "display", "disk", "jobs", "fg", "bg", "kill", "wait", "services", "registry", "poweroff", "reboot", "stty", "terminal", "profile", "brightness", "lid", "suspend", "battery", "history"];
/// The largest script `source` and `.` read - and the most a `read`
/// takes in from a file at once.
const SCRIPT_MAX: u64 = 64 * 1024;
/// The longest a path typed at the prompt is waited for (k268-paths-1),
/// in ticks: 50 ms - a key's echo must not wait longer for a colour.
const PATH_PATIENCE: u64 = abi::TICKS_PER_SECOND / 20;
/// Where the lines typed are kept between sessions (J83): read at the
/// start, written at `exit`, `poweroff` and `reboot` - what the file
/// has then, with the lines typed here added. In the root: $HOME is not
/// set here, and `cd` alone goes there.
const HISTORY_FILE: &str = ".sh_history";
/// Run at the start, if it is there (J83): definitions, `cd`, anything.
const START_FILE: &str = ".shrc";
/// The most the history file is read: HISTORY_MAX lines of LINE_MAX.
const HISTORY_FILE_MAX: u64 = (lineedit::HISTORY_MAX * (LINE_MAX + 1)) as u64;
/// How long the history's file requests wait for an answer, in ticks:
/// one second. Not the files' ten: a file service that does not answer
/// at `poweroff` loses this session's lines, and the machine still goes
/// off.
const HISTORY_PATIENCE: u64 = 100;
/// How long the terminal is waited for to say how wide it is, at each
/// prompt, in ticks; past that, the width it said last.
const SIZE_PATIENCE: u64 = 10;
/// The most names Tab is given to choose from.
const COMPLETIONS_MAX: usize = 1000;
/// How deep `$(...)` and a builtin first in a pipeline - each a copy of
/// the language run here, in this shell, on its stack - may sit inside
/// one another. sh.rs bounds a copy's own depth (functions, scripts);
/// this bounds the copies: `f() { echo $(f); }; f` ends with a message,
/// not with the shell's stack.
const COPIES_MAX: u32 = 8;
/// "one CPU" or "4 CPUs": how many, in words a sentence can use.
fn cpus_text(cpus: u64) -> String {
    if cpus == 1 {
        String::from("one CPU")
    } else {
        alloc::format!("{cpus} CPUs")
    }
}

/// Most commands in one pipeline. The wait watches them all at once,
/// with the keyboard and an output, and the kernel waits on 32 things
/// at most - but nobody types eight.
const PIPELINE_MAX: usize = 8;
/// Most things the shell may be watching when a background job is
/// started: the kernel waits on WAIT_HANDLES_MAX at once, and there
/// must always be room left for a whole pipeline in the foreground -
/// its programs, and its output.
const WATCHED_MAX: usize = abi::WAIT_HANDLES_MAX as usize - (PIPELINE_MAX + 1);
/// Most output kept from one of the shell's own commands for the next
/// command of a pipeline to read.
const KEPT_MAX: usize = 1 << 20;

/// What a program is to be given of the files. Everything not on the
/// lists above gets the screen and its arguments; `with files COMMAND`
/// and `with readonly COMMAND` add the files, and `with programs COMMAND`
/// the files and the right to start programs, by the user's own
/// decision. The shell holds the authority, so the shell decides who
/// shares it; a list in a file would let any program that can write
/// files grant itself more.
/// What the shell did with a `wallpaper PATH` line (round 2b).
enum Stored {
    /// Nothing: `wallpaper` takes the line as it is.
    NotAsked,
    /// The picture is in the store, in this file: `wallpaper` is given it.
    Into(&'static str),
    /// It could not be put there; said why.
    Failed,
}

#[derive(Clone, Copy, PartialEq)]
enum Grant {
    /// What the lists say.
    Usual,
    /// Only the files, /tmp and /mnt to read, from what the lists say
    /// (`servicefile::checking_only`): `wallpaper --check`, which decodes
    /// a picture and needs nothing else - no window, no settings.
    Checking,
    /// What the lists say, but only the names a program that looks may
    /// have, each its read-only one (`servicefile::looking_only`, an
    /// allow-list): `wallpaper` showing the kept picture or checking one
    /// (desktop-basics-1 round 2). Signed programs only, as Usual.
    UsualLooking,
    /// The files, to read and to change.
    Files,
    /// The files, to read.
    ReadOnly,
    /// The files, and init: the program may start programs of its own
    /// (posix_spawn), handing them what it was given and no more. clang
    /// needs it to run ld.lld.
    Programs,
    /// The window server: an extra terminal (K?-more-terminals).
    Terminal,
    /// Every name this shell has but its keys and its screen: the shell
    /// of an extra terminal, whose keys and screen are that terminal's
    /// (K?-more-terminals).
    Shell,
    /// A user's session (K108, users-3): the names the registry gave it
    /// (users-2's Give), made before and kept in `Shell::given` - its own
    /// view of the disk among them. Taken by the start.
    Given,
}

/// `help`'s table (J48): the names each entry is found by, and what it
/// says. `help` alone lists the names - the whole text had grown past
/// the screen's height, and the top of it scrolled away; `help NAME`
/// shows the entries with NAME.
const HELP: &[(&str, &str)] = &[
    ("help", "help [NAME]   the names there is help for; the help for NAME\n"),
    ("echo", "echo TEXT   print TEXT (a word with spaces: \"two words\", 'two words', two\\ words)\n"),
    ("clear", "clear   clear the screen\n"),
    ("uptime", "uptime   the time since the machine started\n"),
    ("profile", "profile [saver|balanced|performance|auto]  the power profile (K246)\nprofile -s SECONDS [-n PLACES]  where the CPUs' time goes (K140)\n"),
    ("brightness", "brightness PERCENT  the panel's brightness, 0 (its dimmest) to 100, kept for the next boots (K220)\n"),
    ("lid", "lid [nothing|suspend|hibernate|off]  what closing the lid does (K17)\n"),
    ("suspend", "suspend          suspend to RAM (ACPI S3) until woken (K18)\n"),
    ("battery", "battery          the batteries: charge, state, time left, and the source (K17)\n"),
    ("mem", "mem   the memory: in use, free, the kernel's\n"),
    ("ps", "ps   the processes\n"),
    ("> >> <", "COMMAND > FILE, >> FILE, < FILE   output into FILE, added to it; input from it\n  (with no input given, a program reads what is typed; Ctrl+D ends it)\n"),
    ("2> 2>> 2>&1 >&2", "COMMAND 2> FILE, 2>> FILE   its errors into FILE, added to it\nCOMMAND > FILE 2>&1   its errors with its output; >&2: its output with its errors\n  (left to right: 2>&1 > FILE leaves the errors on the screen)\n"),
    ("<< <<-", "COMMAND << END   the lines typed after it, up to END, as its input -\n  $NAME and $(...) in them expanded, unless the word is quoted ('END');\n  <<- END takes the tabs at their starts off\n"),
    ("|", "A | B   what A prints is what B reads\n"),
    ("; && ||", "A; B, A && B, A || B   one, then the other; B if A worked; B if it did not\n"),
    ("if while for case function", "if, while, for, case, NAME() { ...; }   the shell's language (sh)\n"),
    ("variables $ $? $( *", "NAME=value, $NAME, $?, $(COMMAND), *.c   variables; the last status;\n  a command's output; the files that match\n"),
    ("history", "history   the lines typed, numbered, oldest first\nhistory N   the last N\nhistory TEXT   those holding TEXT (history -- TEXT: even a number or -c)\nhistory -c   forget them, here and in the history file, at once\n"),
    ("& jobs fg bg kill wait", "COMMAND &   run in the background\njobs   list the jobs in the background (+ the current, - the previous)\nfg [JOB]   continue JOB (the current one) in the foreground\nbg [JOB]   continue the stopped JOB in the background\nkill JOB   end JOB, stopped or not\nwait   wait for them all - not the stopped ones (Ctrl+C: stop waiting)\n  JOB: N, %N, %%, %-, %NAME (its line starts so), %?TEXT (has TEXT)\nCtrl+Z stops the foreground job and gives the prompt back: fg or bg\n  continue it, kill ends it\n"),
    ("cd pwd", "cd [DIR], pwd   go to DIR (to the root); say where this is\n"),
    ("time", "time COMMAND   run COMMAND, and say how long it took\n"),
    ("stty", "stty size   the terminal's rows and columns\nstty raw N   the next N keys, as a program in raw mode gets them\nstty tostop   a background job that writes here is stopped until fg\n  (stty -tostop: its output shows, as at first; stty: which)\n"),
    ("terminal", "terminal   another terminal, in a window, with a shell of its own\n"),
    ("exit", "exit   end this shell, in a terminal opened by `terminal`\n"),
    ("source", "source FILE   run FILE's lines as commands; stop at one that fails\n"),
    (".", ". FILE   run FILE as one script, in this shell\n"),
    ("run", "run NAME ARGS   run a program: a file, or hello, peek (Ctrl+C stops it)\nNAME ARGS   the same, for a file in the root (./NAME, or a path with a /,\n  for one elsewhere)\n"),
    ("ls", "ls [DIR...]   list a directory (this one)\n"),
    ("cat wc", "cat FILE...   show files\nwc FILE...   count lines, words and bytes\n"),
    ("less", "less FILE, COMMAND | less   a file a screen at a time: Space, b, j, k,\n  g, G, /TEXT and Enter, n, N, q (with a pipe, it prints it all: the keys\n  come only on standard input)\n"),
    ("yes", "yes [TEXT]   print TEXT (y) for ever\n"),
    ("write append", "write FILE TEXT, append FILE TEXT   set, or add to, FILE\n"),
    ("mv cp", "mv FROM TO, cp FROM TO   move or rename; copy a file\n"),
    ("mkdir rm", "mkdir DIR...   make directories\nrm NAME...   remove files, empty directories\n  (a name is a path from here, ../plan - or /from/the/root)\n"),
    ("given", "given   say what it was given\n"),
    ("with", "with files COMMAND   run COMMAND with the files too (readonly: to read)\nwith programs COMMAND   the files, and it may start programs (clang x.c -o x)\n"),
    ("fs", "fs stall SECONDS [SERVICE]   a test: the file service (or SERVICE) goes silent\n"),
    ("disk", "disk, disk read N, disk write N TEXT   size; show sector N; set it\ndisk check   test the disk driver\ndisk stall SECONDS   a test: the disk driver goes silent\ndisk fail SECONDS [writes] [at N]   a test: every read and write of the disk, or every write, fails (from the Nth write)\ndisk crash N   a test: the disk driver dies in the middle of its Nth write\ndisk crash at S   a test: ... in the middle of the next write to sector S\n"),
    ("display", "display layout NAME   the keyboard's layout: us, dvorak, colemak,\n  de, fr, uk, es, it, se, fi, pt, ch, ru, gr, ua, bg, rs\n  (Alt+Shift, pressed and let go alone, switches it to us and back)\ndisplay accel LEVEL   the mouse's acceleration: 0 (off) to 3\ndisplay scale 1|2|3|auto [OUTPUT]   a monitor's scale (0, the first, unless named)\ndisplay contrast on|off, display zoom N   high contrast; a magnifier\ndisplay reader on|off   the screen reader (Ctrl+Alt+S): said aloud\ndisplay sticky on|off   sticky keys (Shift five times): a modifier held for the next key\ndisplay slowkeys on|off|MS   slow keys (right Shift 8 s): a key counts once held MS ms (300)\ndisplay bouncekeys on|off|MS   bounce keys: a key pressed again within MS ms (300) ignored\ndisplay mousekeys on|off   mouse keys (Shift+Alt+NumLock): the keypad moves the pointer,\n  5 clicks, + twice, / * - left, middle, right, 0 holds, . lets go\ndisplay mousekeys speed N   how fast it moves: 0 slowest to 4 fastest (2)\ndisplay stall SECONDS   a test: the display goes silent\ndisplay crash   a test: the display crashes, the windows come back\ndisplay crash terminal   a test: the terminal crashes, the screen stays\ndisplay crash wm   a test: the window manager crashes, the windows stay\n(F11 hangs the keyboard driver, F12 crashes it)\n"),
    ("services", "services [NAME]   the services the shell can ask for; ask for one\n"),
    ("poweroff reboot", "poweroff, reboot   stop the services, then switch the machine off or reset it\n"),
];

struct Shell {
    /// Where the shell asks for services by name.
    services: Services,
    keys: Handle,
    /// What the terminal sent while a program was running and not
    /// asking for input (lines, or keys in a raw mode), oldest first. It
    /// goes to whoever reads next: the program, if it asks after all, or
    /// else the shell, as its next commands.
    typed_ahead: RefCell<VecDeque<Vec<u8>>>,
    /// The hang-up has been acted on (stop-1): what runs from here on is
    /// the HUP and EXIT traps' own commands, which are not hung up on.
    hung_up: Cell<bool>,
    /// The directory last told to the terminal (term-18,
    /// display::DIRECTORY): told again only when it changes.
    told_directory: RefCell<Option<String>>,
    /// Whether a line has been run (term-20): until then the terminal
    /// may tell the first pane's shell where its kept layout had it
    /// (`abi::stream::START_IN`).
    ran_a_line: Cell<bool>,
    /// The terminal moved this shell before its first line (START_IN):
    /// the prompt, drawn with the old directory, is drawn again.
    moved_at_start: Cell<bool>,
    /// The paths typed are not looked up for the rest of this line
    /// (k268-paths-1): a look-up was not answered in PATH_PATIENCE.
    paths_off: Cell<bool>,
    screen: Option<Handle>,
    init: Option<Handle>,
    /// Switching off and resetting (K28): this shell's alone, never given
    /// to a program.
    power: Option<Handle>,
    system: Option<Handle>,
    files: Option<Files>,
    /// `/bin` watched while colours are on (shell-13): when a program is
    /// added or taken away, the commands known are listed again - at the
    /// next key, not at each one (one wait that returns at once).
    /// COMMAND_DIRECTORIES' watches, while the colours are on (shell-13,
    /// 15): each with its directory, "" the root.
    command_watches: RefCell<Vec<(&'static str, taaj::files::Watch)>>,
    /// The file service again, by its read-only channel: what the shell
    /// itself uses - it only ever reads the programs it runs.
    look: Option<Files>,
    /// Signed programs (K106, k106-2): the keys trusted and /bin/signed,
    /// loaded at the first program from a file and again whenever
    /// /bin/signed's change stamp moves.
    signed: RefCell<Option<(u64, taaj::signed::Trust)>>,
    /// The `wallpaper` this shell started last (desktop-basics-1 round
    /// 2): ended when another is started - the newest wins - so changes
    /// in a row never leave many decoding at once.
    wallpaper: Cell<Option<Handle>>,
    disk: Option<Disk>,
    /// The current directory: a resolved path from the root, "" for the
    /// root. Only a name - whether it is still there is found out when
    /// it is used. (A RefCell because `run` takes `&self`: the borrow
    /// is checked when the program runs instead of when it is built.)
    directory: RefCell<String>,
    /// Where the output of the line being run goes, and where its input
    /// comes from, if the line said so. Set by `run` for the length of
    /// one line.
    redirection: RefCell<Redirection>,
    /// Everything the shell has running: see `Job`.
    jobs: RefCell<Vec<Job>>,
    /// The group of processes the line being run starts its programs in
    /// (K100, sched-20): one per job, made beside the shell in its
    /// session's group, so a job of many busy programs gets one share,
    /// as one program would. None between lines, or if it could not be
    /// made (the programs then start in a group each, as init gives).
    job_group: Cell<Option<Handle>>,
    /// `stty tostop` (K45's SIGTTOU, k45-k253-1): a job in the background
    /// that writes to the terminal is stopped, `stopped (wants output)`,
    /// until `fg`. Off at first, as on Unix: background output shows.
    /// The shell keeps it, for it owns the jobs - every program it
    /// starts, and every job's, is told (abi::job_terminal's word).
    tostop: Cell<bool>,
    /// Whether the line being run has failed: a program that ended with
    /// a code other than 0 (or was killed), a command that is not
    /// there, a directory `cd` could not go to. Cleared as each line
    /// starts; `source` reads it after each line.
    failed: Cell<bool>,
    /// The status of what ran last, as `$?` has it (J82): a program's
    /// exit code; 127 for a command that is not there, 126 for one that
    /// cannot be run; 128 + N for a program ended by signal N. Of a
    /// pipeline, the last command's that failed (as bash's pipefail):
    /// `cat nofile | wc` fails - `source` stops there, as it always has.
    status: Cell<i32>,
    /// `time`'s clocks when it began, one for each `time` running
    /// (`time time ls`): what `Keyboard::own_after` reads.
    timings: RefCell<Vec<(u64, Option<u64>)>>,
    /// The file mode mask (`umask`, J122): what files the shell makes
    /// for `>` do not get, and what the programs it starts begin with
    /// (abi::descriptors::MASK; libc takes it). 022 at the start, as a
    /// program told none.
    umask: Cell<u32>,
    /// The processor time of the programs the shell started and saw end
    /// (J122, `times`' second line): each read as its handle is let go
    /// (`let_go`), theirs only.
    children_ns: Cell<u64>,
    /// How many copies of the language run here, inside one another
    /// (COPIES_MAX).
    copies: Cell<u32>,
    /// Ctrl+C was pressed while the line read a typed line (`read x`):
    /// the language is told so at its next question (`interrupted`).
    interrupt: Cell<bool>,
    /// What `trap` asked for SIGINT (sh-1's `System::trap_signal`): the
    /// keyboard's Ctrl+C is the only signal this shell is sent, so the
    /// only one it can catch or ignore.
    int_trap: Cell<IntTrap>,
    /// Ctrl+C came while SIGINT was caught: `caught` says so once.
    int_caught: Cell<bool>,
    /// Each command's status in the pipeline being run, for `set -o
    /// pipefail` (J123): collected by `run_pipeline` while Some.
    statuses: RefCell<Option<Vec<i32>>>,
    /// This shell is an extra terminal's (K?-more-terminals), started by
    /// another shell: `exit` ends it. The first terminal's shell is
    /// init's, which would only start it again.
    extra: bool,
    /// A READ that found the screen's queue full, to send again
    /// (`ask_to_read`).
    read_unsent: Cell<bool>,
    /// A user's session's names, given by the registry (K108, users-3),
    /// for the start of its shell (`Grant::Given`) to take.
    given: Cell<Option<Handle>>,
    /// If this shell is a user's session (K108): the names it has, asked
    /// of the registry once. A session is a shell without
    /// "init.services", which init's shell and an administrator's have.
    session: RefCell<Option<Option<Vec<String>>>>,
    /// `exit` was refused once for stopped jobs (K45): the next line,
    /// if it is `exit` again, ends the shell and them; any other line
    /// clears it - as bash does.
    exit_warned: Cell<bool>,
    /// The extra terminals this shell opened, and their shells: their
    /// processes, kept - not waited for, and not jobs: each ends when its
    /// window is closed, or its shell exits.
    terminals: RefCell<Vec<Handle>>,
    /// The line typed at the prompt, and the lines typed before (J83).
    /// Borrowed only while keys are taken, and to save the history:
    /// never while a line runs, which may save it (`poweroff`).
    editor: RefCell<lineedit::Editor>,
    /// The terminal's width, as it last said (0: not known yet) - or as
    /// its RESIZED told (winch-1).
    columns: Cell<usize>,
    /// The line editor is waiting for a key at the prompt (winch-1): a
    /// RESIZED then draws its line again if the new width needs it. Not
    /// while `read`, `stty raw` or the log-in take keys: no line of the
    /// editor's is on the screen then.
    at_prompt: Cell<bool>,
    /// The lines typed so far of a command not finished on them (K266):
    /// an `if` with no `fi`, a quote not closed, a `|` or `\` at the end.
    /// The next line goes after them, at PS2's prompt.
    continued: RefCell<String>,
}

/// A whole file as text, if it is there, a file, at most `most` bytes,
/// and UTF-8: the history file (J83).
fn read_whole(files: &Files, name: &str, most: u64) -> Option<String> {
    match files.stat(name) {
        Ok((Kind::File, size)) if size <= most => {}
        _ => return None,
    }
    let mut bytes = Vec::new();
    // No more than said, whatever the file grew to since.
    files.read(name, |piece| bytes.extend_from_slice(&piece[..piece.len().min((most as usize).saturating_sub(bytes.len()))])).ok()?;
    String::from_utf8(bytes).ok()
}

/// One command of a pipeline, as this shell runs it: its words, and
/// where its standard input, output and error are, once its
/// redirections are applied (`lineedit::redirect`, j82-shell-1).
#[derive(Default)]
struct Command {
    words: Vec<String>,
    /// `< FILE` or `<< END`, if it said: the first command's only.
    input: Option<lineedit::redirect::Input>,
    /// Where its output goes: `Place::Pipe` for every command but the
    /// last, which may send it anywhere (`> FILE`, `>&2`).
    output: Place,
    /// Where its errors go: `2> FILE`, `2>&1`, or where they were going.
    errors: Place,
    /// The files its redirections name (as typed) and whether each is
    /// added to: made, or emptied, before the line runs.
    files: Vec<(String, bool)>,
    /// Its redirections as typed, for `jobs` (`line_text`).
    shown: String,
    /// A builtin, a function or a compound command (`{ ...; }`,
    /// `while ...`) in a pipeline: the language's copy of itself (J82).
    /// First in the pipeline it runs here, its output kept - as one of
    /// the shell's own commands does. After a `|` it must run beside the
    /// programs, so it is the `sh` program, and `words` say so.
    here: Option<sh::Copy>,
    /// Its environment, `NAME=value` words (shell-env-1): the exported
    /// variables and its own `NAME=value COMMAND` ones, as the language
    /// works them out. A program started for it gets them
    /// (abi::init::ENVIRONMENT); a copy of the language has them as its
    /// variables.
    environment: Vec<String>,
}

/// What `redirected` changed, to put back (`restore`).
struct Saved {
    /// The redirections as they were.
    previous: Redirection,
    /// The output file named, for a message if writing to it failed.
    output: Option<String>,
    /// Whether the input, the output and the errors were the ones from
    /// before - carried in, and so carried back out.
    input_carried: bool,
    output_carried: bool,
    errors_carried: bool,
}

/// Where a command's standard output or error ends up (j82-shell-1):
/// what `lineedit::redirect` resolved, made whole - the places the line
/// was given put in for `Target::Output` and `Target::Errors`.
#[derive(Clone, Default, PartialEq, Eq)]
enum Place {
    /// The user's screen.
    #[default]
    Screen,
    /// The next command of the pipeline.
    Pipe,
    /// Added to this file: a whole path from the root.
    File(String),
    /// Kept in memory (`$(...)`, before a `|`): `Redirection::kept`.
    Memory,
}

impl Place {
    /// Where a line's output or errors go (None: the screen).
    fn of(sink: &Option<Sink>) -> Place {
        match sink {
            None | Some(Sink::Screen) => Place::Screen,
            Some(Sink::File(path)) => Place::File(path.clone()),
            Some(Sink::Memory) => Place::Memory,
        }
    }

    /// The same as a line's sink. A pipe is the next command's: kept in
    /// memory when what writes it is the shell itself (`run_pipeline`).
    fn sink(&self) -> Sink {
        match self {
            Place::Screen => Sink::Screen,
            Place::File(path) => Sink::File(path.clone()),
            Place::Pipe | Place::Memory => Sink::Memory,
        }
    }
}

/// A program's errors on their way to a file (`2> FILE`), or - inside
/// `$(...)` - to the output kept there (`$( { a | b; } 2>&1 )`: a's
/// errors, which do not go through b): the shell's end of the channel
/// the program writes them to, as `Job::output` is for its output.
struct Pumped {
    channel: Handle,
    /// The file (whole path), or None: where the line's output goes -
    /// only for the foreground job, whose line is still being run.
    sink: Option<String>,
    /// The first thing that went wrong writing the file.
    failed: Option<FileError>,
}

/// Programs the shell started and has not finished with: one program,
/// or the several of a pipeline, with what the shell does for them
/// while they run.
struct Job {
    /// What the user calls it: 1, 2, ... for a background job. 0 is
    /// the job in the foreground, which needs no name - there is at
    /// most one, and the shell is waiting for it.
    number: usize,
    /// The line that started it, to show in `jobs`.
    text: String,
    /// Its programs: names, process handles, and exit codes - None
    /// while a program is running. All three in the pipeline's order.
    names: Vec<String>,
    processes: Vec<Handle>,
    codes: Vec<Option<i64>>,
    /// The signal that stopped each program, while it is stopped (K45:
    /// Ctrl+Z's SIGTSTP, or a SIGSTOP from elsewhere); None while it
    /// runs. The kernel tells each stop and each continue once
    /// (`taaj::wait_events`), and `attend` notes it here.
    stopped: Vec<Option<u64>>,
    /// Its stop has been told (`[N]+ stopped  LINE`): once per stop.
    told_stopped: bool,
    /// The shell's end of the channel the last program writes to, if
    /// its output does not go to the screen.
    output: Option<Handle>,
    /// The file that output is added to. None for the foreground job:
    /// its output goes where the line being run says (`Shell::write`).
    /// A background job outlives its line, so it carries the path.
    sink: Option<String>,
    /// The input the shell is sending the first program, if any.
    feed: Option<Feed>,
    /// The first thing that went wrong writing `sink`.
    failed: Option<FileError>,
    /// Its programs' errors that go to a file, or into the output kept
    /// in memory (`2> FILE`, j82-shell-1): one for each such program.
    errors: Vec<Pumped>,
    /// Those whose file could not be written, kept to be told when the
    /// job is over.
    errors_failed: Vec<Pumped>,
    /// Its group of processes, the shell's own copy (with KILL, k45-2):
    /// where its word at the terminal is kept (K45's SIGTTOU) - one SET
    /// for every program of it, and every program they start - and what
    /// `fg` and `bg` continue all of them through. None if no group
    /// could be made: then only its own programs are reached.
    group: Option<JobGroup>,
    /// The terminal's mode and characters as a program of it last set
    /// them (k45-tty-1's review: its terminal tells, stream::MODE_TOLD),
    /// set again when `fg` brings it back - the shell's own mode was the
    /// terminal's meanwhile. None if it set none.
    mode: Option<[u8; abi::display::MODE_LONG]>,
}

/// A signal key's signal (Ctrl+C's SIGINT, Ctrl+\'s SIGQUIT, Ctrl+Z's
/// SIGTSTP - or whichever keys a program made them, k45-tty-1) to the
/// foreground job: its running programs - never the shell, init or a
/// background job. Through the job's group when it has one (k45-tty-1),
/// as POSIX's terminal sends them to its foreground process group, so a
/// program one of the job's programs started is reached too (`make`'s
/// compiler, `sh -c`'s child) - as `kill`, `fg` and `bg` reach it since
/// k45-2; else to the shell's own process handles. How many of the
/// job's programs were running: 0 for no foreground job.
fn signal_foreground(jobs: &[Job], signal: u64) -> usize {
    let Some(job) = jobs.iter().find(|job| job.number == 0) else { return 0 };
    let targets = lineedit::jobs::signal_targets(Some(job.codes.as_slice()));
    if targets.is_empty() {
        return 0;
    }
    // A group the kernel refuses to signal (none should be) falls back
    // to the shell's own programs: the key must not reach nobody.
    let through_group = job.group.as_ref().is_some_and(|group| taaj::job_terminal_signal(group.0, signal).is_ok());
    if !through_group {
        for &n in &targets {
            let _ = taaj::signal_send(job.processes[n], signal);
        }
    }
    targets.len()
}

/// A job's group handle, closed when the job is forgotten (k45-2): a
/// job is taken apart field by field in several places, and this one
/// must never be left behind open.
struct JobGroup(Handle);

impl Drop for JobGroup {
    fn drop(&mut self) {
        let _ = taaj::close(self.0);
    }
}

/// The word a job's group is given (K45's SIGTTOU): behind unless it is
/// in front, and whether `stty tostop` is on.
fn place_word(background: bool, tostop: bool) -> u64 {
    (if background { abi::job_terminal::BACKGROUND } else { 0 }) | (if tostop { abi::job_terminal::TOSTOP } else { 0 })
}

impl Job {
    /// A job of `processes`, all running, in `group`.
    #[allow(clippy::too_many_arguments)] // each one of its parts, given
    fn new(
        number: usize,
        text: String,
        names: Vec<String>,
        processes: Vec<Handle>,
        output: Option<Handle>,
        sink: Option<String>,
        feed: Option<Feed>,
        errors: Vec<Pumped>,
        group: Option<JobGroup>,
    ) -> Job {
        let codes = alloc::vec![None; processes.len()];
        let stopped = alloc::vec![None; processes.len()];
        Job { number, text, names, processes, codes, stopped, told_stopped: false, output, sink, feed, failed: None, errors, errors_failed: Vec::new(), group, mode: None }
    }

    /// The shell's ends of its channels - output, input, errors - let
    /// go of: the job is given up.
    fn channels(self) -> impl Iterator<Item = Handle> {
        self.output.into_iter().chain(self.feed.map(|feed| feed.to)).chain(self.errors.into_iter().map(|pumped| pumped.channel))
    }

    /// Running, stopped or over: a pipeline is stopped only when every
    /// program of it still there is (`lineedit::jobs::state`, the
    /// coordinator's rule).
    fn state(&self) -> lineedit::jobs::State {
        let stopped: Vec<bool> = self.stopped.iter().map(Option::is_some).collect();
        lineedit::jobs::state(&self.codes, &stopped)
    }

    fn is_stopped(&self) -> bool {
        self.state() == lineedit::jobs::State::Stopped
    }

    /// Whether a program of it asked for the keyboard and has not been
    /// given a line: it would wait for keys only the foreground gets.
    fn wants_keyboard(&self) -> bool {
        matches!(&self.feed, Some(Feed { from: Supply::Keyboard, wanted: true, .. }))
    }

    /// Stops it for asking for the keyboard in the background (SIGTTIN,
    /// K45): each of its programs still running, through the handles the
    /// shell holds - no process group to name, nobody else's programs
    /// reachable. The stop comes back as a wait event and is told before
    /// the next prompt (`report_jobs`).
    fn stop_for_input(&mut self) {
        println!("[shell] job {}: asks for the keyboard in the background - stopped (SIGTTIN, K45)", self.number);
        for (n, &process) in self.processes.iter().enumerate() {
            if self.codes[n].is_none() {
                let _ = taaj::signal_send(process, SIGTTIN);
            }
        }
        self.told_stopped = false;
    }

    /// How its stop is said: "stopped (wants input)" when the shell
    /// stopped it for asking for the keyboard in the background
    /// (SIGTTIN, K45) - bash's "Stopped (tty input)" - "stopped (wants
    /// output)" when it wrote to the terminal from the background under
    /// `stty tostop` (SIGTTOU, k45-k253-1: bash's "Stopped (tty
    /// output)"), "stopped" else.
    fn stopped_as(&self) -> &'static str {
        match self.stop_signal() {
            SIGTTIN => "stopped (wants input)",
            SIGTTOU => "stopped (wants output)",
            _ => "stopped",
        }
    }

    /// Tells it where it is now (K45's SIGTTOU, k45-k253-1): behind
    /// unless it is the foreground job (0), and whether `stty tostop` is
    /// on - the word the kernel's JOB_TERMINAL decides by when a program
    /// writes to the terminal or changes its settings. On its group
    /// (k45-2): every program of it, and every program they started, in
    /// one call. Before a continue: `fg` tells it it is in front first,
    /// so that the write it was stopped in goes on.
    fn tell_place(&self, tostop: bool) {
        if let Some(group) = &self.group {
            let _ = taaj::job_terminal_set(group.0, place_word(self.number != 0, tostop));
        }
    }

    /// The signal that stopped it: the first stopped program's.
    fn stop_signal(&self) -> u64 {
        self.stopped.iter().flatten().copied().next().unwrap_or(SIGTSTP)
    }

    /// Continues every stopped program (SIGCONT). It is running from
    /// here on, as far as the shell is concerned: the kernel's own
    /// news of the continue, when it comes, says the same.
    ///
    /// Through its group when it has one (k45-2): a program one of its
    /// programs started - `make`'s compiler, a script's `cat` - stopped
    /// by SIGTTOU with the rest of the job (POSIX sends it to the whole
    /// group), is continued too, as POSIX's shell continues the process
    /// group; the shell holds no handle to it.
    fn resume(&mut self) {
        let mut any = false;
        for (n, &process) in self.processes.iter().enumerate() {
            if self.codes[n].is_none() && self.stopped[n].take().is_some() {
                any = true;
                if self.group.is_none() {
                    let _ = taaj::signal_send(process, SIGCONT);
                }
            }
        }
        if let Some(group) = self.group.as_ref().filter(|_| any) {
            let _ = taaj::job_terminal_signal(group.0, SIGCONT);
        }
        self.told_stopped = false;
    }

    /// Whether every program has ended.
    fn ended(&self) -> bool {
        self.codes.iter().all(Option::is_some)
    }

    /// Whether there is nothing left to do for it: the programs have
    /// ended and their last output has been taken.
    fn over(&self) -> bool {
        self.ended() && self.output.is_none() && self.feed.is_none() && self.errors.is_empty()
    }

    /// How it ended, in a word or a few - the first program that did
    /// not simply finish decides.
    fn ending(&self) -> String {
        for (name, code) in self.names.iter().zip(&self.codes) {
            match code {
                // Not "stopped": since K45 a stopped job is one held, to
                // be continued (`[N]+ stopped  LINE`), not one ended.
                Some(abi::STOPPED) => return String::from("killed"),
                Some(abi::KILLED) => return alloc::format!("{name} was killed by the kernel"),
                Some(code) if abi::signal::of_exit_code(*code) == Some(abi::signal::SIGINT) => return String::from("interrupted"),
                Some(code) if let Some(signal) = abi::signal::of_exit_code(*code) => {
                    return alloc::format!("{name} was ended by {}", abi::signal::name(signal));
                }
                // A writer whose reader left has finished, as far as
                // anyone cares.
                Some(0) | Some(abi::NO_READER) | None => {}
                Some(code) => return alloc::format!("{name} exited with code {code}"),
            }
        }
        String::from("done")
    }
}

/// What `attend` is to wait for.
#[derive(Clone, Copy, PartialEq)]
enum Until {
    /// The foreground job being over.
    Foreground,
    /// A key.
    Key,
    /// Every background job being over: the command `wait`.
    Jobs,
}

/// What `attend` came back with.
enum Attended {
    /// A key, of this many bytes, in the buffer it was given.
    Key(usize),
    /// The foreground job is over: its programs' exit codes. (For
    /// `Until::Jobs`: the background jobs are over, or stopped; no
    /// codes.)
    Ended(Vec<i64>),
    /// The foreground job was stopped (Ctrl+Z, K45), by this signal:
    /// it is a background job now, stopped, with a number, and holds
    /// its programs' handles. Its stop has been told.
    Stopped(u64),
}

/// How a wait for the foreground job came out (`wait_for`).
enum Waited {
    /// Its programs' exit codes. Their handles are still the caller's.
    Ended(Vec<i64>),
    /// Stopped by this signal: the job holds the handles now.
    Stopped(u64),
}

/// Where the output of what the shell runs goes, when not to the user.
#[derive(Clone)]
enum Sink {
    /// Added to the end of this file: a whole path from the root.
    File(String),
    /// Kept in memory (`Redirection::kept`), for the next command of a
    /// pipeline.
    Memory,
    /// The user's screen, said (j82-shell-1): `>&2` inside a redirection
    /// that sent the output elsewhere (`{ echo x >&2; } > f`). No sink
    /// at all means the same, where nothing said otherwise.
    Screen,
}

/// Where a program's input comes from, when the shell provides it.
enum Supply {
    /// This file: a whole path from the root.
    File(String),
    /// These bytes: what one of the shell's own commands printed.
    Memory(Vec<u8>),
    /// The keyboard: what is typed while the program is asking for
    /// input, a line at a time.
    Keyboard,
}

/// A line's redirections.
#[derive(Default)]
struct Redirection {
    output: Option<Sink>,
    /// Where the errors go (j82-shell-1: `2> FILE`, `2>&1`): a builtin's
    /// complaints, and every program's standard error. None: the screen.
    errors: Option<Sink>,
    /// The first thing that went wrong writing `errors`' file (a
    /// builtin's; a program's is its job's): after it nothing more is
    /// written there.
    errors_failed: Option<FileError>,
    /// Taken by the first program the line starts.
    input: Option<Supply>,
    /// The first thing that went wrong writing the output. After it
    /// nothing more is written, and the line's end reports it.
    failed: Option<FileError>,
    /// What `Sink::Memory` has collected.
    kept: Vec<u8>,
    /// Whether more than KEPT_MAX arrived, and was dropped.
    overflowed: bool,
    /// Whether the line ended in `&`: what it starts is not waited for.
    background: bool,
    /// The line as typed, without the `&`: a background job's name.
    /// For a line run in the foreground, its commands' words (K45): its
    /// name if Ctrl+Z makes it a job.
    text: String,
}

/// A signal key (Ctrl+C, Ctrl+Z, Ctrl+\): what the foreground job gave
/// back goes, as what was typed ahead does (k45-tty-1's fourth review) -
/// and what was sent it and a give-back half come (the fifth): one
/// arriving after the key is refused, as POSIX's flush would lose it.
fn forget_given_back(jobs: &mut [Job]) {
    for job in jobs.iter_mut().filter(|job| job.number == 0) {
        if let Some(feed) = job.feed.as_mut() {
            feed.returns.forget();
        }
    }
}

/// An input being sent to a program as its standard input, a piece at
/// a time: where the next piece starts, and the piece that was made
/// ready but has not fitted into the channel yet.
struct Feed {
    to: Handle,
    from: Supply,
    offset: u64,
    /// A whole stream message: the DATA byte, then the piece.
    message: [u8; abi::MESSAGE_MAX as usize],
    /// Its length; 0 if no piece is waiting.
    length: usize,
    /// Whether the waiting piece is the last.
    last: bool,
    /// For the keyboard: whether the program has asked for input and
    /// not been given a line yet.
    wanted: bool,
    /// For the keyboard (k45-tty-1's third review): UNWANTED messages
    /// not sent yet - a full queue - sent before anything else goes to
    /// it, from the loop, without waiting there; when to try again, and
    /// the wait before the try after (the fourth review: 1, 2, 4 ...
    /// ticks, at most ANSWER_WAIT_MAX).
    answers: input::asking::Answers,
    answers_at: u64,
    answers_wait: u64,
    /// Its give-backs (lineedit::typed::GiveBack): what was sent it, and
    /// what it gave back, for its own next WANT only - before anything
    /// typed ahead; dropped with the job.
    returns: lineedit::typed::GiveBack,
}

/// The longest wait between two tries at sending pending answers: about
/// a second.
const ANSWER_WAIT_MAX: u64 = abi::TICKS_PER_SECOND;

impl Feed {
    /// `[UNWANTED, which]` to the program: the answer to its UNWANT, or
    /// the shell's own taking back at `bg` - in order after anything
    /// still pending.
    fn tell_unwanted(&mut self, which: u8) {
        if self.answers.is_empty() {
            self.answers_wait = 1;
            self.answers_at = 0;
        }
        self.answers.push(which);
        self.send_answers(taaj::ticks());
    }

    /// The pending UNWANTED messages sent, as many as its queue takes,
    /// if it is time to try (`now`): true if none is left (or the program
    /// is gone - nothing more to send). A full queue: tried again later,
    /// each wait twice the one before.
    fn send_answers(&mut self, now: u64) -> bool {
        if self.answers.is_empty() {
            return true;
        }
        if now < self.answers_at {
            return false;
        }
        while let Some(which) = self.answers.front() {
            match taaj::send(self.to, &[abi::stream::UNWANTED, which], &[]) {
                Ok(()) => {
                    self.answers.pop();
                }
                Err(Error::QueueFull) => {
                    self.answers_at = now + self.answers_wait;
                    self.answers_wait = (self.answers_wait * 2).min(ANSWER_WAIT_MAX);
                    return false;
                }
                Err(_) => {
                    self.answers.clear();
                    return true;
                }
            }
        }
        true
    }

    /// When the pending answers are to be tried again, if any are left.
    fn answers_due(&self) -> Option<u64> {
        (!self.answers.is_empty()).then_some(self.answers_at)
    }

    /// A GIVE_BACK message (`body`: what follows its first byte) taken
    /// in (lineedit::typed::GiveBack): at its end, kept for this input's
    /// next WANT if it is the end of what was sent it, refused and said
    /// otherwise.
    fn take_give_back(&mut self, body: &[u8], job: usize) {
        let mark = |tail: &[u8]| -> Vec<u8> {
            if tail.len() == 1 && abi::stream::is_word(tail[0]) {
                [abi::stream::LITERAL, tail].concat()
            } else {
                tail.to_vec()
            }
        };
        match self.returns.take(body, abi::stream::GIVE_BACK_MAX, abi::stream::as_typed, mark) {
            None | Some(lineedit::typed::GaveBack::Kept(0)) => {}
            Some(lineedit::typed::GaveBack::Kept(n)) => println!("[shell] job {job}: {n} bytes given back before an exec, for its next read"),
            Some(lineedit::typed::GaveBack::TooLong) => println!("[shell] job {job}: a give-back of more than {} bytes refused", abi::stream::GIVE_BACK_MAX),
            Some(lineedit::typed::GaveBack::NotSent(n)) => println!("[shell] job {job}: a give-back of {n} bytes refused - not what was sent it"),
        }
    }
}

/// What a program is to have as its standard input: its end of a
/// channel, if there is an input, and whether the far end is the
/// keyboard - an input that sends nothing until it is asked.
struct Stdin {
    channel: Option<Handle>,
    keyboard: bool,
}

/// What a program is to have as its standard output.
enum Output {
    /// The screen, as the shell has it.
    Screen,
    /// The sending end of a channel: to the shell, or to the next
    /// program of a pipeline.
    Channel(Handle),
}

/// Formats into a buffer, then writes it at once as output of the
/// command being run: to screen and log, or to where the line sent it.
macro_rules! say {
    ($shell:expr, $($arg:tt)*) => {{
        let mut text = Buffer::<512>::new();
        let _ = write!(text, $($arg)*);
        $shell.write(text.as_bytes());
    }};
}

/// The same, but always to the screen and the log: what the shell has
/// to tell the user about a command, which is not the command's output.
macro_rules! tell {
    ($shell:expr, $($arg:tt)*) => {{
        let mut text = Buffer::<512>::new();
        let _ = write!(text, $($arg)*);
        $shell.tell(text.as_bytes());
    }};
}

impl Shell {
    /// `help` (J48): the names, as many to a row as the terminal is wide;
    /// `help NAME`: every entry found by NAME. An unknown name fails, as
    /// bash's does.
    fn help(&self, arguments: &[String]) {
        match arguments {
            [] => {
                let width = self.columns().clamp(20, 200);
                let mut text = String::from("help NAME for one of these (less FILE: a file a screen at a time):\n");
                let mut row = String::from(" ");
                for name in HELP.iter().flat_map(|(names, _)| names.split(' ')) {
                    if row.len() + 1 + name.len() >= width {
                        text.push_str(&row);
                        text.push('\n');
                        row = String::from(" ");
                    }
                    row.push(' ');
                    row.push_str(name);
                }
                text.push_str(&row);
                text.push('\n');
                self.write(text.as_bytes());
            }
            [name] => {
                let found: String =
                    HELP.iter().filter(|(names, _)| names.split(' ').any(|n| n == name)).map(|(_, text)| *text).collect();
                if found.is_empty() {
                    say!(self, "help: nothing on {name} - help lists the names\n");
                    self.failed.set(true);
                    self.status.set(1);
                } else {
                    self.write(found.as_bytes());
                }
            }
            _ => self.write(b"usage: help [NAME]\n"),
        }
    }

    /// Output of the command being run: `echo`'s text, `ps`'s table.
    /// It goes where the line said - a file, the next command - or
    /// else to the user.
    fn write(&self, bytes: &[u8]) {
        // A copy: the borrow must end before `to_file` borrows the
        // same cell, to note a failure.
        let output = self.redirection.borrow().output.clone();
        match output {
            Some(Sink::File(path)) => self.to_file(&path, bytes),
            Some(Sink::Memory) => {
                let mut redirection = self.redirection.borrow_mut();
                let room = KEPT_MAX - redirection.kept.len();
                redirection.overflowed |= bytes.len() > room;
                redirection.kept.extend_from_slice(&bytes[..bytes.len().min(room)]);
            }
            None | Some(Sink::Screen) => self.tell(bytes),
        }
    }

    /// A builtin's complaint - its standard error - where the line sent
    /// the errors (j82-shell-1): the screen, a file (`2> FILE`), or with
    /// the output (`2>&1`). The shell's own messages ("unknown command")
    /// are not a command's errors, and stay `tell`'s.
    fn write_errors(&self, bytes: &[u8]) {
        let errors = self.redirection.borrow().errors.clone();
        match errors {
            None | Some(Sink::Screen) => self.tell(bytes),
            // Only ever with the output in memory too (`redirected` and
            // `commands` refuse it otherwise): the same place.
            Some(Sink::Memory) => self.write(bytes),
            Some(Sink::File(path)) => {
                if self.redirection.borrow().errors_failed.is_some() {
                    return;
                }
                let written = match &self.files {
                    Some(files) => files.append(&path, bytes).map(|_| ()),
                    None => Err(FileError::Unreachable(Error::PeerClosed)),
                };
                if let Err(error) = written {
                    self.redirection.borrow_mut().errors_failed = Some(error);
                }
            }
        }
    }

    /// To the user, whatever the line said about its output: the
    /// screen, and the debug log.
    fn tell(&self, bytes: &[u8]) {
        // Where the screen is the log, once is enough.
        if !(taaj::LOG_IS_SCREEN && self.screen.is_some()) {
            let _ = taaj::write(bytes);
        }
        self.screen_only(bytes);
    }

    /// Adds `bytes` to the end of the output file. The first failure
    /// is kept, and nothing is written after it: a file with a hole in
    /// the middle would look whole.
    fn to_file(&self, path: &str, bytes: &[u8]) {
        if self.redirection.borrow().failed.is_some() {
            return;
        }
        let written = match &self.files {
            Some(files) => files.append(path, bytes).map(|_| ()),
            None => Err(FileError::Unreachable(Error::PeerClosed)),
        };
        if let Err(error) = written {
            self.redirection.borrow_mut().failed = Some(error);
        }
    }

    /// Gets a command's input and output files ready, before it runs:
    /// the input from a file that is there (or a here-document's text),
    /// and each output file made, or emptied - in the order the
    /// redirections name them (`files`: `> out 2> err`). Why not, if one
    /// cannot be: then nothing is to run.
    ///
    /// The output files are made, or emptied, here - before the command
    /// starts, as in a Unix shell. So `ls > list` lists `list` itself,
    /// empty; and `cat < f > f` empties `f` before `cat` has read it.
    /// The input is looked at first, so that a line whose input is not
    /// there does not cost an output file its contents.
    fn prepare(&self, input: Option<&Input>, files: &[(String, bool)]) -> Result<Option<Supply>, String> {
        let here = self.directory.borrow().clone();
        let mut supply = None;
        match input {
            Some(Input::File(name)) => {
                let path = path::resolve(&here, name);
                let Some(files) = self.look.as_ref().or(self.files.as_ref()) else {
                    return Err(alloc::format!("{name}: no file service"));
                };
                match files.stat(&path) {
                    Ok((Kind::File | Kind::Symlink, _)) => {}
                    Ok((Kind::Directory, _)) => return Err(alloc::format!("{name}: is a directory")),
                    Ok((Kind::Socket, _)) => return Err(alloc::format!("{name}: is a socket")),
                    Err(error) => return Err(alloc::format!("{name}: {}", error.describe())),
                }
                supply = Some(Supply::File(path));
            }
            // A here-document (j82-shell-1): its text, expanded already by
            // the language, is sent down the program's input channel as
            // an own command's output is before a `|` - no file in /tmp,
            // so nothing to clean up and nothing another program can see.
            Some(Input::Text(text)) => supply = Some(Supply::Memory(Vec::from(text.as_bytes()))),
            None => {}
        }
        for (name, append) in files {
            let path = path::resolve(&here, name);
            let Some(service) = &self.files else {
                return Err(alloc::format!("{name}: no file service"));
            };
            // Adding nothing makes the file if it is not there, and
            // leaves it alone if it is. One made here gets 0666 less the
            // umask (J122) - set only if that is not the service's 0644,
            // and only if it was not there: asked first then.
            let mode = 0o666 & !self.umask.get() & 0o777;
            let new = mode != 0o644 && service.stat(&path).is_err();
            let made = if *append { service.append(&path, &[]) } else { service.write(&path, &[]) };
            if let Err(error) = made {
                return Err(alloc::format!("{name}: {}", error.describe()));
            }
            if new {
                let _ = service.set_mode(&path, mode);
            }
        }
        Ok(supply)
    }

    /// Changes where output and errors go and input comes from, for a
    /// command (`prepare`), until `restore`: `output` and `errors` are
    /// None where they stay as they were. What it does not change is
    /// carried in from before: `{ ls; echo x < f; } > list` puts both in
    /// list. An input carried in is still taken by the first program
    /// that reads it; one not taken goes back out.
    fn redirected(&self, input: Option<&Input>, output: Option<Sink>, errors: Option<Sink>, files: &[(String, bool)]) -> Result<Saved, String> {
        // Errors kept in memory go into the output's `kept` - which is
        // this level's only if the output is kept too. `x=$(ls 2>&1 >
        // f)` would have kept them where nothing reads them: refused.
        {
            let redirection = self.redirection.borrow();
            let output_now = output.as_ref().or(redirection.output.as_ref());
            let errors_now = errors.as_ref().or(redirection.errors.as_ref());
            if matches!(errors_now, Some(Sink::Memory)) && !matches!(output_now, Some(Sink::Memory)) {
                return Err(String::from(MEMORY_ERRORS));
            }
        }
        let supply = self.prepare(input, files)?;
        let mut previous = self.redirection.take();
        let (input_carried, output_carried, errors_carried) = (supply.is_none(), output.is_none(), errors.is_none());
        // The output file by the name it was given, for a message if
        // writing it fails (as before j82-shell-1): `>&2` names none.
        let named = match &output {
            Some(Sink::File(path)) => Some(self.named(path, files)),
            _ => None,
        };
        let mut next = Redirection {
            input: supply.or_else(|| previous.input.take()),
            background: previous.background,
            text: previous.text.clone(),
            ..Redirection::default()
        };
        if output_carried {
            // The output as it was - and what has been kept of it, and
            // whether writing it failed: one output, before and after.
            next.output = previous.output.clone();
            next.kept = core::mem::take(&mut previous.kept);
            next.overflowed = core::mem::take(&mut previous.overflowed);
            next.failed = previous.failed.take();
        } else {
            next.output = output;
        }
        if errors_carried {
            next.errors = previous.errors.clone();
            next.errors_failed = previous.errors_failed.take();
        } else {
            next.errors = errors;
        }
        *self.redirection.borrow_mut() = next;
        Ok(Saved { previous, output: named, input_carried, output_carried, errors_carried })
    }

    /// The name `path` was given in `files` (`2> err`: "err"), or the
    /// whole path if none of them is it (`>&2`, carried from before).
    fn named(&self, path: &str, files: &[(String, bool)]) -> String {
        let here = self.directory.borrow().clone();
        match files.iter().rev().find(|(name, _)| path::resolve(&here, name) == path) {
            Some((name, _)) => name.clone(),
            None => alloc::format!("{}", path::display(path)),
        }
    }

    /// Puts back what `redirected` changed. False - said - if writing
    /// the output file, or the errors' file, it opened failed on the way.
    fn restore(&self, saved: Saved) -> bool {
        let Saved { mut previous, output, input_carried, output_carried, errors_carried } = saved;
        let done = self.redirection.take();
        if input_carried {
            previous.input = done.input;
        }
        let mut written = true;
        if output_carried {
            previous.kept = done.kept;
            previous.overflowed = done.overflowed;
            previous.failed = done.failed;
        } else if let (Some(name), Some(error)) = (output, done.failed) {
            tell!(self, "{name}: {}\n", error.describe());
            written = false;
        }
        if errors_carried {
            previous.errors_failed = done.errors_failed;
        } else if let (Some(Sink::File(path)), Some(error)) = (&done.errors, done.errors_failed) {
            tell!(self, "{}: {}\n", path::display(path), error.describe());
            written = false;
        }
        *self.redirection.borrow_mut() = previous;
        written
    }

    fn screen_only(&self, bytes: &[u8]) {
        if let Some(screen) = self.screen {
            taaj::write_to_display(screen, bytes);
        }
    }

    /// The prompt (K266): PS1's - or PS2's, for the next line of a
    /// command not finished - with its escapes (`lineedit::expand_prompt`)
    /// and its `$` expansions (shell-8, `lineedit::prompt_word`).
    /// Unset, PS1 is "taaj:\w> " - "taaj:/docs> ", the prompt there has
    /// always been - and PS2 "> ". On the screen only - the log has the
    /// line that follows it.
    fn prompt(&self, language: &mut sh::Shell<Keyboard>, more: bool) -> String {
        // Before the prompt is the moment to say which background jobs
        // have ended: never in the middle of another command's output.
        self.report_jobs();
        self.let_go_of_ended_terminals();
        let variable = |language: &mut sh::Shell<Keyboard>, word: &str| language.fields_of(word).ok().and_then(|fields| fields.into_iter().next()).unwrap_or_default();
        let template = variable(language, if more { "\"${PS2-> }\"" } else { "\"${PS1-taaj:\\w> }\"" });
        // Read before anything else runs: the status of the line before.
        let status = language.status();
        let directory = alloc::format!("{}", path::display(&self.directory.borrow()));
        // No one logs in here: $USER if a .shrc set it. The machine's
        // name is TheTaaJ's own.
        let user = variable(language, "\"${USER-user}\"");
        let host = variable(language, "\"${HOSTNAME-taaj}\"");
        let facts = lineedit::PromptFacts { directory: &directory, user: &user, host: &host, time: taaj::realtime_ns() / 1_000_000_000, status };
        // $VARIABLES, ${...}, $(...) in it (shell-8, K266): the escapes
        // first, their text quoted, then one expansion by the language -
        // as bash's promptvars. A template the language cannot read (an
        // unclosed quote or substitution) is shown with its escapes only.
        let text = if template.contains(['$', '`']) {
            let word = lineedit::prompt_word(&template, &facts);
            let text = match language.fields_of(&word) {
                Ok(fields) => fields.into_iter().next().unwrap_or_default(),
                Err(_) => lineedit::expand_prompt(&template, &facts),
            };
            // In the log too (the prompt is on the screen only): the boot
            // tests read it there. Only a prompt with expansions, never
            // the default.
            println!("[shell] the prompt, expanded: {text:?}");
            text
        } else {
            lineedit::expand_prompt(&template, &facts)
        };
        self.screen_only(text.as_bytes());
        text
    }

    /// The prompt, and the line editor ready for a new line (J83): the
    /// terminal asked for every key, unshown - the editor shows them.
    /// `more`: the next line of a command not finished (PS2).
    fn begin_line(&self, language: &mut sh::Shell<Keyboard>, more: bool) {
        // A move told before this prompt is in it (term-20).
        self.moved_at_start.set(false);
        // Paths looked up again on a new line (k268-paths-1).
        self.paths_off.set(false);
        let prompt = self.prompt(language, more);
        // Every key, unshown - and a paste between ESC [ 200 ~ and
        // ESC [ 201 ~ (term-16), so the editor puts its line ends in the
        // line instead of running each: asked by the mode, not by DECSET
        // 2004 on the screen, which a serial console would show as text.
        // run_typed puts MODE_DEFAULT back before anything runs.
        self.set_mode(abi::display::MODE_SIGNALS | abi::display::MODE_PASTE);
        self.tell_directory();
        let columns = self.columns();
        // The colours (K268), if a .shrc asked for them: HIGHLIGHT for
        // the command typed, SUGGEST for the history's suggestion - each
        // on when set and not "0". Off unless asked: they are escape
        // sequences, which a serial console shows as text, and the
        // boot tests read the screen.
        let on = |language: &mut sh::Shell<Keyboard>, word: &str| language.fields_of(word).ok().and_then(|fields| fields.into_iter().next()).is_some_and(|value| !value.is_empty() && value != "0");
        let (highlight, suggest) = (on(language, "\"${HIGHLIGHT-}\""), on(language, "\"${SUGGEST-}\""));
        // The commands known, for the colour of the one typed: the
        // shell's, the language's and the programs on the disk -
        // Tab's list (`completions`).
        let commands = if highlight { self.completions("", true) } else { Vec::new() };
        // The directories the commands come from - the root and /bin -
        // watched while the colours are on (shell-13, 15), from the first
        // prompt that has them; dropped (the watches ended) when they are
        // turned off.
        self.watch_commands(highlight);
        let mut editor = self.editor.borrow_mut();
        editor.set_colours(highlight, suggest, commands);
        // Syntax errors marked as typed (shell-12), with the colours: the
        // line read after what PS2 continues, so that `fi` on its own
        // line after `if true` is right. sh::parse only reads text - no
        // expansion, no command run, no file or variable touched.
        let before = self.continued.borrow().clone();
        // With where it goes wrong, why: sh-1's own message, as Enter
        // would say it (shell-14), greyed after the line.
        editor.set_checker(highlight.then(|| -> lineedit::Checker {
            alloc::boxed::Box::new(move |text: &str| {
                let whole = if before.is_empty() { String::from(text) } else { alloc::format!("{before}\n{text}") };
                let at = lineedit::syntax::first_error(&whole, syntax_verdict)?.checked_sub(if before.is_empty() { 0 } else { before.len() + 1 })?;
                let why = match sh::parse(&whole) {
                    Err(refused) => refused.describe(),
                    Ok(_) => return None,
                };
                Some((at, why))
            })
        }));
        editor.begin(&prompt, columns);
    }

    /// COMMAND_DIRECTORIES watched (`on`), or their watches dropped: the
    /// one place both are made (shell-13's /bin, shell-15's root). One
    /// that cannot be watched (no file service, a read-only one that
    /// refuses) is left out: its programs keep the colour they were
    /// listed with until the next prompt.
    fn watch_commands(&self, on: bool) {
        let mut watches = self.command_watches.borrow_mut();
        if !on {
            watches.clear();
            return;
        }
        if !watches.is_empty() {
            return;
        }
        let Some(files) = self.files.as_ref() else { return };
        for directory in lineedit::complete::COMMAND_DIRECTORIES {
            if let Ok(watch) = files.watch(directory) {
                watches.push((directory, watch));
            }
        }
    }

    /// A directory the commands come from changed since they were listed
    /// (shell-13, 15): what the watches heard drained, and if a name came
    /// or went (`complete::changes_commands` - not the history written in
    /// the root at each line), the commands listed again and the line's
    /// colours brought up to date. Called when a watch's channel wakes
    /// the prompt's wait (`attend`): nothing is asked at a key, and
    /// nothing listed but when a name changed.
    fn commands_changed(&self) {
        use lineedit::complete::{changes_commands, Heard};
        use taaj::files::Event;
        let mut heard = 0;
        let mut changed: Vec<&str> = Vec::new();
        for (directory, watch) in self.command_watches.borrow().iter() {
            // Drained: many programs put in at once are one listing.
            let mut n = 0;
            while n < 64 {
                let Some(event) = watch.next(0) else { break };
                n += 1;
                let what = match &event {
                    Event::Made(name) | Event::Removed(name) => Heard::Names(name, None),
                    Event::Renamed(from, to) => Heard::Names(from, Some(to)),
                    Event::Changed(_) => Heard::Changed,
                    Event::Overflowed => Heard::Overflowed,
                };
                if changes_commands(what) && !changed.contains(directory) {
                    changed.push(directory);
                }
            }
            heard += n;
        }
        if changed.is_empty() {
            return;
        }
        let commands = self.completions("", true);
        let names: Vec<String> = changed.iter().map(|d| if d.is_empty() { String::from("the root") } else { alloc::format!("/{d}") }).collect();
        println!("[shell] {} changed ({heard} events): {} commands known", names.join(" and "), commands.len());
        let mut out = Vec::new();
        self.editor.borrow_mut().set_commands(commands, &mut out);
        self.screen_only(&out);
    }

    /// The terminal's width: asked at each prompt - a window may have
    /// been made narrower - but not waited for long (SIZE_PATIENCE).
    fn columns(&self) -> usize {
        if let Some((columns, _)) = self.size(SIZE_PATIENCE) {
            self.columns.set(columns as usize);
        }
        self.columns.get()
    }

    /// The history file, read into the editor: at the start.
    fn load_history(&self) {
        let Some(files) = self.history_files() else { return };
        if let Some(text) = read_whole(&files, HISTORY_FILE, HISTORY_FILE_MAX) {
            self.editor.borrow_mut().load_history(&text);
        }
    }

    /// The lines typed here, added to the history file (`exit`,
    /// `poweroff`, `reboot`). Quietly not, if it cannot be: a disk that
    /// is read-only, a file service that does not answer.
    fn save_history(&self) {
        let Some(files) = self.history_files() else { return };
        let Ok(mut editor) = self.editor.try_borrow_mut() else { return };
        // What another terminal's shell saved meanwhile stays. A file
        // too long to be the history's is not read, and is replaced.
        let file = read_whole(&files, HISTORY_FILE, HISTORY_FILE_MAX).unwrap_or_default();
        let text = editor.to_save(&file);
        if text == file {
            return;
        }
        match files.write(HISTORY_FILE, text.as_bytes()) {
            Ok(_) => editor.saved(),
            Err(error) => println!("[shell] the history was not saved: {}", error.describe()),
        }
    }

    /// The file service for the history: the root's, with HISTORY_PATIENCE.
    fn history_files(&self) -> Option<Files> {
        self.files.as_ref().map(|files| Files::with_patience(files.channel(), HISTORY_PATIENCE))
    }

    /// What Tab could put in place of `word` (J83). A command's name -
    /// the first word, with no '/' in it: the shell's own commands, the
    /// language's builtins, and the files in the root, /bin and
    /// /system/bin (where a bare name is looked for, J99). Anything
    /// else: the names in the directory the word names, a directory's
    /// with '/' after it. Names starting with '.' only when the word
    /// does.
    fn completions(&self, word: &str, command: bool) -> Vec<String> {
        let mut words: Vec<String> = Vec::new();
        let Some(files) = self.look.as_ref().or(self.files.as_ref()) else { return words };
        let hidden = |name: &str, prefix: &str| name.starts_with('.') && !prefix.starts_with('.');
        if command && !word.contains('/') {
            for name in OWN_COMMANDS.iter().copied().chain(sh::builtins()) {
                if name.starts_with(word) {
                    words.push(String::from(name));
                }
            }
            for directory in lineedit::complete::COMMAND_DIRECTORIES {
                let _ = files.list(directory, |name, kind, _| {
                    if kind != Kind::Directory && name.starts_with(word) && !hidden(name, word) && words.len() < COMPLETIONS_MAX {
                        words.push(String::from(name));
                    }
                });
            }
        } else {
            let (directory, prefix) = match word.rfind('/') {
                Some(at) => word.split_at(at + 1),
                None => ("", word),
            };
            let path = path::resolve(&self.directory.borrow(), if directory.is_empty() { "." } else { directory });
            let _ = files.list(&path, |name, kind, _| {
                if name.starts_with(prefix) && !hidden(name, prefix) && words.len() < COMPLETIONS_MAX {
                    let slash = if kind == Kind::Directory { "/" } else { "" };
                    words.push(alloc::format!("{directory}{name}{slash}"));
                }
            });
        }
        words.sort();
        words.dedup();
        words
    }

    /// `cd DIR` (sh.rs's builtin, which asks this): makes DIR the
    /// current directory, if it is one; why not, if not. (`cd` alone
    /// goes to the root: $HOME is not set here, and sh.rs then goes to
    /// "/".) The new directory is worked out from the text ("..", ".",
    /// a leading '/'), and then the file service is asked one thing: is
    /// that a directory?
    fn chdir(&self, argument: &str) -> Result<(), String> {
        let wanted = path::resolve(&self.directory.borrow(), argument);
        let Some(files) = self.look.as_ref().or(self.files.as_ref()) else {
            return Err(String::from("no file service"));
        };
        match files.stat(&wanted) {
            Ok((Kind::Directory, _)) => {
                *self.directory.borrow_mut() = wanted;
                Ok(())
            }
            Ok((Kind::File | Kind::Symlink | Kind::Socket, _)) => Err(String::from("not a directory")),
            Err(error) => Err(String::from(error.describe())),
        }
    }

    /// Runs commands joined by `|`: each one's output is the next
    /// one's input.
    ///
    /// Between two programs the shell makes a channel and gives away
    /// both ends - the sending end as one program's standard output,
    /// the receiving end as the other's standard input. It keeps
    /// neither, and that matters: the end of a stream is its sender
    /// closing, so a copy of the sending end left here would keep the
    /// reader waiting for ever after the writer had gone.
    ///
    /// All the programs are started, and then all waited for together.
    /// They must run at the same time: a channel holds 32 messages, so
    /// a writer with more to say than that needs its reader running.
    ///
    /// One of the shell's own commands can only be first. It cannot
    /// run "at the same time" - it is this code - so it runs to its
    /// end with its output kept in memory, and that is then sent to
    /// the next command as a file would be. So does a builtin or a
    /// compound command first (`echo x | wc`, `for ...; done | wc`):
    /// the language, run here (`run_copy`).
    fn run_pipeline(&self, commands: &[Command]) {
        if commands.len() > PIPELINE_MAX {
            self.failed.set(true);
            return tell!(self, "a pipeline can join {PIPELINE_MAX} commands at most\n");
        }
        if let Some(own) = commands[1..].iter().find_map(own_name) {
            self.failed.set(true);
            return tell!(self, "{own} is one of the shell's own commands: it reads nothing, so it can only begin a pipeline\n");
        }
        // Every program is found and read before any is started: a
        // mistyped name at the end must not let the commands before it
        // run - `rm notes | wcc` would have removed the file.
        let own_first = commands[0].here.is_some() || own_name(&commands[0]).is_some();
        let programs = &commands[usize::from(own_first)..];
        let mut images = Vec::new();
        for command in programs {
            let name = name(command);
            let image = match self.program_image(name) {
                Ok(Some(image)) => Ok(image),
                Ok(None) => Err("unknown command"),
                Err(why) => Err(why),
            };
            match image {
                Ok(image) => images.push(image),
                Err(why) => {
                    close_all(images);
                    self.failed.set(true);
                    // As a Unix shell says them: not there, 127; there
                    // but not to be run, 126.
                    self.status.set(if why == "unknown command" { 127 } else { 126 });
                    return match why {
                        "unknown command" => tell!(self, "unknown command: {name} (try help)\n"),
                        why => tell!(self, "run: {name} {why}\n"),
                    };
                }
            }
        }
        if own_first {
            // Its output goes into memory for the length of the
            // command, and then becomes the input of what follows.
            // And it is waited for, whatever the line ends in: the &
            // is put aside until the programs after it are started.
            // Its errors where its redirections said (j82-shell-1): `2>&1`
            // into the pipe - kept in memory with its output - or a file,
            // or where the line's were going.
            let (output, errors, errors_failed, background) = {
                let mut redirection = self.redirection.borrow_mut();
                let errors = redirection.errors.replace(commands[0].errors.sink());
                (redirection.output.replace(Sink::Memory), errors, redirection.errors_failed.take(), core::mem::take(&mut redirection.background))
            };
            match &commands[0].here {
                Some(copy) => {
                    // The copy runs commands of its own, which set the
                    // status as they go: what it ended with is what
                    // counts here.
                    let status = self.run_copy(copy, &commands[0].words, &commands[0].environment);
                    self.failed.set(status != 0);
                    self.status.set(status);
                }
                None => self.run_words(&commands[0].words, &commands[0].environment),
            }
            self.record_status(self.outcome());
            let mut redirection = self.redirection.borrow_mut();
            redirection.output = output;
            redirection.background = background;
            redirection.errors = errors;
            let failed = core::mem::replace(&mut redirection.errors_failed, errors_failed);
            if let (Place::File(path), Some(error)) = (&commands[0].errors, failed) {
                drop(redirection);
                tell!(self, "{}: {}\n", path::display(path), error.describe());
                redirection = self.redirection.borrow_mut();
            }
            let kept = core::mem::take(&mut redirection.kept);
            redirection.input = Some(Supply::Memory(kept));
            if core::mem::take(&mut redirection.overflowed) {
                // The borrow must end before `tell` - which does not
                // use it, but the rule is simpler kept than argued.
                drop(redirection);
                tell!(self, "{}: more than {} KiB of output; the rest was dropped\n", name(&commands[0]), KEPT_MAX / 1024);
            }
        }
        // Start them, first to last. `carried` is the receiving end of
        // the channel the previous program writes to: this one's input.
        let mut started: Vec<Handle> = Vec::new();
        let mut pumped: Vec<Pumped> = Vec::new();
        let mut carried: Option<Handle> = None;
        let mut ours: (Option<Handle>, Option<Feed>) = (None, None);
        let mut images = images.into_iter();
        let mut failed = false;
        for (n, command) in programs.iter().enumerate() {
            let Some((name, arguments)) = command.words.split_first() else { break };
            let image = images.next();
            // Its input: the previous program, or - for the first -
            // whatever the line gave.
            let stdin = match carried.take() {
                Some(previous) => Ok(Some(previous)),
                None => self.input_end().map(|(theirs, feed)| {
                    ours.1 = feed;
                    theirs
                }),
            };
            // Only the first program can have the keyboard as its
            // input: the others read the program before them.
            let keyboard = n == 0 && matches!(&ours.1, Some(Feed { from: Supply::Keyboard, .. }));
            // Its output: the next program, or - for the last - the
            // file or the screen.
            let stdout = if n + 1 < programs.len() {
                taaj::channel_create().map(|(send, receive)| {
                    carried = Some(receive);
                    Output::Channel(send)
                })
            } else {
                self.output_end().map(|(theirs, kept)| {
                    ours.0 = kept;
                    theirs
                })
            };
            // Its errors (j82-shell-1): the screen, its output's channel
            // (`2>&1`: the next program's input, or the line's output), or
            // a channel of their own to a file.
            let errors = match &stdout {
                Ok(stdout) => self.errors_end(&command.errors, &command.output, stdout),
                Err(error) => Err(*error),
            };
            let process = match (stdin, stdout, errors) {
                (Ok(stdin), Ok(stdout), Ok((stderr, theirs))) => {
                    let process = self.start_with_environment(name, arguments, image, Grant::Usual, stdout, Stdin { channel: stdin, keyboard }, stderr, &command.environment);
                    match process {
                        Some(_) => pumped.extend(theirs),
                        None => close_all(theirs.map(|pumped| pumped.channel)),
                    }
                    process
                }
                (stdin, stdout, errors) => {
                    tell!(self, "run: {name}: no channel for its output, input or errors\n");
                    let stdout = stdout.ok().and_then(|output| match output {
                        Output::Channel(handle) => Some(handle),
                        Output::Screen => None,
                    });
                    let errors = errors.ok().into_iter().flat_map(|(stderr, theirs)| [stderr, theirs.map(|pumped| pumped.channel)]).flatten();
                    close_all(stdin.ok().flatten().into_iter().chain(stdout).chain(image).chain(errors));
                    None
                }
            };
            match process {
                Some(process) => started.push(process),
                None => {
                    failed = true;
                    break;
                }
            }
        }
        if failed {
            // One could not be started: the ones before it have nobody
            // to write to. End them, and let go of everything.
            self.failed.set(true);
            close_all(images.chain(carried));
            for &process in &started {
                let _ = taaj::kill(process);
            }
        }
        let (output, feed) = ours;
        if !failed && self.redirection.borrow().background {
            let names = programs.iter().map(|command| String::from(name(command))).collect();
            return self.background(names, started, output, feed, pumped);
        }
        let names = programs.iter().map(|command| String::from(name(command))).collect();
        let codes = match self.wait_for(names, &started, output, feed, pumped) {
            // Stopped (Ctrl+Z): a job now, which keeps the handles.
            Ok(Waited::Stopped(signal)) => return self.stopped_status(signal),
            Ok(Waited::Ended(codes)) => Ok(codes),
            Err(error) => Err(error),
        };
        let mut last = 0;
        for (n, &process) in started.iter().enumerate() {
            if !failed {
                let code = codes.as_ref().map(|codes| codes[n]).map_err(|&error| error);
                self.report(name(&programs[n]), code, false);
                last = status_of(code);
                self.record_status(last);
            }
            self.let_go(process);
        }
        // A pipeline's status is its last command's, as POSIX says:
        // `false | true` is 0. `report` above set it from any that
        // failed, so `false | true` was 1 - what `set -o pipefail` asks
        // for, which is now `pipeline_statuses`' to say.
        if !failed {
            self.status.set(last);
            self.failed.set(last != 0);
        }
    }

    /// One command's status, kept for `pipeline_statuses` if it asked.
    fn record_status(&self, status: i32) {
        if let Some(statuses) = self.statuses.borrow_mut().as_mut() {
            statuses.push(status);
        }
    }

    /// Runs a command: its name, then its arguments. Where one argument
    /// ends and the next begins was settled by `run`, and is not looked
    /// at again - not here, and not by the program that gets them.
    /// `environment`: what a program started for these words is given
    /// (`Command::environment`); the shell's own commands have no use for
    /// it, but `time` passes it on to the command it times.
    fn run_words(&self, words: &[String], environment: &[String]) {
        // `split_first` gives the first element and a slice of the
        // rest, or None for an empty slice: a blank line.
        let Some((command, arguments)) = words.split_first() else { return };
        // The arguments as one text, for the commands that print them
        // or read numbers from them.
        let rest = arguments.join(" ");
        let rest = rest.as_str();
        match command.as_str() {
            "help" => self.help(arguments),
            "clear" => self.screen_only(b"\x0c"),
            "uptime" => self.uptime(),
            // With an option it is the program on the disk, the sampling
            // profiler (`own_name`): below, as any other.
            "profile" if !profiler(words) => self.profile(rest.trim()),
            "brightness" => self.brightness(rest.trim()),
            "lid" => self.lid(rest.trim()),
            "suspend" => self.ask_power(abi::power::ASK_SUSPEND),
            "battery" => self.battery(),
            // `terminal --run NAME` (ui-polish-1): the new terminal's
            // shell runs NAME first - a console program from the panel's
            // menu, started as typed there, then the shell stays.
            "terminal" => match arguments {
                [] => self.open_terminal(None),
                [run, name] if run == "--run" && abi::stream::launched_in_terminal(alloc::format!("\0launch\0+{name}").as_bytes()).is_some() => self.open_terminal(Some(name)),
                _ => self.write(b"usage: terminal [--run PROGRAM]\n"),
            },
            // K108's users (users-3): only where the whole disk is held.
            "useradd" | "userdel" | "passwd" | "users" | "sshkey" => self.user_command(command, arguments),
            "stty" => match arguments {
                [word] if word == "size" => self.terminal_size(),
                [word, count] if word == "raw" => match count.parse::<usize>() {
                    Ok(count @ 1..=RAW_KEYS_MAX) => self.raw_keys(count),
                    _ => say!(self, "usage: stty raw N (1 to {RAW_KEYS_MAX} keys)\n"),
                },
                [word] if word == "tostop" || word == "-tostop" => self.set_tostop(word == "tostop"),
                [] => say!(self, "{}\n", if self.tostop.get() { "tostop" } else { "-tostop" }),
                _ => self.write(b"usage: stty size, stty raw N, stty tostop, stty -tostop\n"),
            },
            "mem" => self.mem(),
            "ps" => self.ps(),
            "jobs" => self.list_jobs(),
            "fg" => self.to_foreground(arguments),
            "bg" => self.to_background(arguments),
            "history" => self.history(arguments),
            // Until every background job is over, or Ctrl+C. The next
            // prompt says how each ended.
            "wait" => {
                let _ = self.attend(Until::Jobs, &mut [0u8; PIECE_MAX]);
            }
            "kill" => match arguments {
                // A signal (shell-7): `kill -TERM %1`, `kill -s HUP $$`,
                // `kill -15 2` - to a job's programs, or to this shell.
                // With -s the name is a word of its own, with no dash.
                [flag, target] if flag.starts_with('-') => self.signal_named(&flag[1..], target),
                [flag, name, target] if flag == "-s" => self.signal_named(name, target),
                // A job spec (K45): N, %N, %%, %-, %NAME, %?TEXT.
                [job] => match self.job_named(job) {
                    Ok(number) => self.kill_job(number),
                    Err(problem) => say!(self, "kill: {}\n", lineedit::jobs::describe_for(job, problem)),
                },
                _ => self.write(b"usage: kill JOB (N, %N, %%, %-, %NAME, %?TEXT: see jobs)\n"),
            },
            // First in a pipeline (`time cat long | wc`); alone, `time`
            // is Keyboard::own's, which times any command - `source`, a
            // function - as the language runs it.
            "time" if !arguments.is_empty() => {
                let started = self.clocks();
                // The words that follow are a command, already divided.
                self.run_words(arguments, environment);
                self.say_time(started);
            }
            "time" => self.write(b"usage: time COMMAND\n"),
            // `[name, arguments @ ..]`: a first element, and a name for
            // the slice of all the others (which may be empty).
            "run" => match arguments {
                [name, arguments @ ..] => self.run_program(name, arguments, true, Grant::Usual, environment),
                [] => self.write(b"usage: run NAME ARGS\n"),
            },
            "with" => {
                let grant = match arguments.first().map(String::as_str) {
                    Some("files") => Some(Grant::Files),
                    Some("readonly") => Some(Grant::ReadOnly),
                    Some("programs") => Some(Grant::Programs),
                    _ => None,
                };
                match (grant, arguments) {
                    (Some(grant), [_, name, arguments @ ..]) => self.run_program(name, arguments, false, grant, environment),
                    _ => self.write(b"usage: with files COMMAND, with readonly COMMAND, with programs COMMAND\n"),
                }
            }
            "fs" => self.fs(rest),
            "display" => match (rest.strip_prefix("stall ").and_then(|n| n.trim().parse::<u64>().ok()), self.screen) {
                (Some(seconds @ 1..=30), Some(screen)) => {
                    say!(self, "display: the screen will show nothing for {seconds} s\n");
                    let mut message = [0u8; 9];
                    message[0] = abi::display::STALL;
                    message[1..].copy_from_slice(&(seconds * 100).to_le_bytes());
                    let _ = taaj::send(screen, &message, &[]);
                }
                (Some(1..=30), None) => self.write(b"no display\n"),
                // The test of keys typed while the display lags
                // (K?-lost-key): it reads nothing for that long, but
                // answers init. On the serial terminal there is no display
                // to ask; the keys go straight to the shell anyway.
                _ if rest.starts_with("deaf ") => match (rest["deaf ".len()..].trim().parse::<u64>().ok().filter(|s| (1..=10).contains(s)), self.screen) {
                    (Some(seconds), Some(screen)) => {
                        say!(self, "display: it will read no keys for {seconds} s\n");
                        let mut message = [0u8; 9];
                        message[0] = abi::display::DEAF;
                        message[1..].copy_from_slice(&(seconds * 100).to_le_bytes());
                        let _ = taaj::send(screen, &message, &[]);
                    }
                    (Some(_), None) => self.write(b"no display\n"),
                    (None, _) => self.write(b"usage: display deaf SECONDS (1 to 10)\n"),
                },
                // The desktop benchmark (K114): composing and dragging,
                // timed by the display itself.
                _ if rest.trim() == "bench" => match self.screen {
                    Some(screen) => {
                        let _ = taaj::send(screen, &[abi::display::BENCH], &[]);
                    }
                    None => self.write(b"no display\n"),
                },
                // The composition benchmark (k229-measure-1): each frame
                // timed, the windows solid and translucent.
                _ if rest.trim() == "bench compose" => match self.screen {
                    Some(screen) => {
                        let _ = taaj::send(screen, &[abi::display::BENCH, abi::display::BENCH_COMPOSE], &[]);
                    }
                    None => self.write(b"no display\n"),
                },
                // The frames watched (gui-fast-1): what each frame the
                // display draws costs, until asked again.
                _ if rest.trim() == "bench frames" => match self.screen {
                    Some(screen) => {
                        let _ = taaj::send(screen, &[abi::display::BENCH, gui::protocol::BENCH_FRAMES], &[]);
                    }
                    None => self.write(b"no display\n"),
                },
                // Windows' memory as the GPU's textures (k229-blend-2),
                // off and on again: the CPU's picture against the GPU's.
                _ if rest.trim() == "bench textures off" || rest.trim() == "bench textures on" => match self.screen {
                    Some(screen) => {
                        let what = if rest.trim().ends_with("off") { abi::display::BENCH_TEXTURES_OFF } else { abi::display::BENCH_TEXTURES_ON };
                        let _ = taaj::send(screen, &[abi::display::BENCH, what], &[]);
                    }
                    None => self.write(b"no display\n"),
                },
                // ... and key to screen: the next N keys, from their
                // arrival at the display to their echo on the screen.
                _ if rest.starts_with("keys ") => {
                    match (rest["keys ".len()..].trim().parse::<u32>().ok().filter(|n| (1..=abi::display::KEYS_MAX).contains(n)), self.screen) {
                        (Some(count), Some(screen)) => {
                            let mut message = [0u8; 5];
                            message[0] = abi::display::KEYS;
                            message[1..].copy_from_slice(&count.to_le_bytes());
                            let _ = taaj::send(screen, &message, &[]);
                        }
                        (Some(_), None) => self.write(b"no display\n"),
                        (None, _) => say!(self, "usage: display keys COUNT (1 to {})\n", abi::display::KEYS_MAX),
                    }
                }
                // The pointer's acceleration (K46): a mouse moved fast goes
                // further. 0 is off - what the tests that click at exact
                // pixels set first.
                _ if rest.starts_with("accel") => {
                    match (rest["accel".len()..].trim().parse::<u8>().ok().filter(|level| *level <= abi::display::ACCEL_MAX), self.screen) {
                        (Some(level), Some(screen)) => {
                            let _ = taaj::send(screen, &[abi::display::ACCEL, level], &[]);
                            say!(self, "display: pointer acceleration {level}\n");
                        }
                        (Some(_), None) => self.write(b"no display\n"),
                        (None, _) => say!(self, "usage: display accel LEVEL (0, off, to {})\n", abi::display::ACCEL_MAX),
                    }
                }
                // A monitor's scale (K232, desktop-k232-1): chosen by
                // hand, 1 to 3, or automatic again - output 0 (the first)
                // unless another is named.
                _ if rest.starts_with("scale") => {
                    let mut words = rest["scale".len()..].split_whitespace();
                    let scale = match words.next() {
                        Some("auto") => Some(0),
                        Some(n) => n.parse::<u8>().ok().filter(|n| (1..=3).contains(n)),
                        None => None,
                    };
                    let output = words.next().map_or(Some(0), |n| n.parse::<u8>().ok().filter(|n| *n < 4));
                    match (scale, output, words.next(), self.screen) {
                        (Some(scale), Some(output), None, Some(screen)) => {
                            let _ = taaj::send(screen, &[abi::display::SCALE, output, scale], &[]);
                            say!(self, "display: output {output} at scale {}\n", if scale == 0 { "auto" } else { ["", "1", "2", "3"][usize::from(scale)] });
                        }
                        (Some(_), Some(_), None, None) => self.write(b"no display\n"),
                        _ => self.write(b"usage: display scale 1|2|3|auto [OUTPUT 0-3]\n"),
                    }
                }
                // High contrast and the magnifier (K127).
                _ if rest.starts_with("contrast") => match (rest["contrast".len()..].trim(), self.screen) {
                    (on @ ("on" | "off"), Some(screen)) => {
                        let _ = taaj::send(screen, &[abi::display::CONTRAST, u8::from(on == "on")], &[]);
                        say!(self, "display: high contrast {on}\n");
                    }
                    (_, None) => self.write(b"no display\n"),
                    _ => self.write(b"usage: display contrast on|off\n"),
                },
                // The light or the dark theme (K231, term-4): the
                // display's frames and desktop, and every window's
                // program told (`Event::Light`) - the terminal too.
                _ if rest.starts_with("theme") => match (rest["theme".len()..].trim(), self.screen) {
                    (look @ ("light" | "dark"), Some(screen)) => {
                        let _ = taaj::send(screen, &[abi::display::THEME, u8::from(look == "light")], &[]);
                        say!(self, "display: the {look} theme\n");
                    }
                    (_, None) => self.write(b"no display\n"),
                    _ => self.write(b"usage: display theme light|dark\n"),
                },
                // The accent colour (look-1): a palette name or #rrggbb -
                // the display's frames and panel, and every window's
                // program told (`Event::Accent`); kept by the display.
                _ if rest == "accent" || rest.starts_with("accent ") => match (gui::accent::read(rest["accent".len()..].trim()), self.screen) {
                    (Ok(rgb), Some(screen)) => {
                        let [red, green, blue] = gui::accent::bytes(rgb);
                        let _ = taaj::send(screen, &[abi::display::ACCENT, red, green, blue], &[]);
                        let value = gui::accent::value(rgb);
                        say!(self, "display: the accent {}\n", core::str::from_utf8(&value).unwrap_or("?"));
                    }
                    (_, None) => self.write(b"no display\n"),
                    _ => self.write(b"usage: display accent amber|blue|teal|green|purple|pink|red|graphite|#rrggbb\n"),
                },
                // The corners and the shadows (look-1's packs): the
                // radius 0 to 8, the strength 0 to 3; kept by the display.
                _ if rest == "shape" || rest.starts_with("shape ") => {
                    let numbers: Vec<Option<u8>> = rest["shape".len()..].split_whitespace().map(|word| word.parse::<u8>().ok()).collect();
                    match (numbers.as_slice(), self.screen) {
                        (&[Some(corners), Some(shadow)], Some(screen)) if corners <= 8 && shadow <= 3 => {
                            let _ = taaj::send(screen, &[abi::display::SHAPE, corners, shadow], &[]);
                            say!(self, "display: corners {corners}, shadow {shadow}\n");
                        }
                        (_, None) => self.write(b"no display\n"),
                        _ => self.write(b"usage: display shape CORNERS SHADOW (0 to 8, 0 to 3)\n"),
                    }
                }
                // The cursor's theme and size, and the icons' theme
                // (look-2): kept by the display; 255 leaves a part as it
                // is (`gui::cursor::LEAVE`).
                _ if rest == "cursor" || rest.starts_with("cursor ") => {
                    let words: Vec<&str> = rest["cursor".len()..].split_whitespace().collect();
                    let theme = words.first().and_then(|word| gui::cursor::Theme::named(word));
                    let size = match words.get(1) {
                        None => Some(gui::cursor::LEAVE),
                        // One digit, as the setting reads it: not "02" or "+2".
                        Some(&word) => match word.as_bytes() {
                            &[digit @ b'1'..=b'4'] => Some(digit - b'0'),
                            _ => None,
                        },
                    };
                    match (theme, size, words.len() <= 2, self.screen) {
                        (Some(theme), Some(size), true, Some(screen)) => {
                            let _ = taaj::send(screen, &[abi::display::THEMES, theme.number(), size, gui::cursor::LEAVE], &[]);
                            if size == gui::cursor::LEAVE {
                                say!(self, "display: the cursor {}\n", theme.name());
                            } else {
                                say!(self, "display: the cursor {} at size {size}\n", theme.name());
                            }
                        }
                        (_, _, _, None) => self.write(b"no display\n"),
                        _ => self.write(b"usage: display cursor thetaaj|dark [SIZE 1 to 4]\n"),
                    }
                }
                _ if rest == "icons" || rest.starts_with("icons ") => match (gui::look::IconTheme::named(rest["icons".len()..].trim()), self.screen) {
                    (Some(theme), Some(screen)) => {
                        let _ = taaj::send(screen, &[abi::display::THEMES, gui::cursor::LEAVE, gui::cursor::LEAVE, theme.number()], &[]);
                        say!(self, "display: the icons {}\n", theme.name());
                    }
                    (_, None) => self.write(b"no display\n"),
                    _ => self.write(b"usage: display icons thetaaj|mono\n"),
                },
                // Transparency (look-1): the panel and the start menu
                // frosted glass, windows' opacity shown - or all solid;
                // kept by the display.
                _ if rest == "transparency" || rest.starts_with("transparency ") => match (rest["transparency".len()..].trim(), self.screen) {
                    (word @ ("on" | "off"), Some(screen)) => {
                        let _ = taaj::send(screen, &[abi::display::TRANSPARENCY, u8::from(word == "on")], &[]);
                        say!(self, "display: transparency {word}\n");
                    }
                    (_, None) => self.write(b"no display\n"),
                    _ => self.write(b"usage: display transparency on|off\n"),
                },
                // Subpixel text (K231, m8-small-1): grey, or for an
                // LCD's RGB or BGR stripes - every window's text, and
                // kept by settingsd (`desktop.text`).
                _ if rest.starts_with("text") => match (gui::subpixel::read(&rest["text".len()..]), self.screen) {
                    (Ok(way), Some(screen)) => {
                        let _ = taaj::send(screen, &[abi::display::SUBPIXEL, way.byte()], &[]);
                        say!(self, "display: text {}\n", way.value());
                    }
                    (_, None) => self.write(b"no display\n"),
                    _ => self.write(b"usage: display text grey|rgb|bgr\n"),
                },
                // The screen reader (K127): Ctrl+Alt+S does the same.
                _ if rest.starts_with("reader") => match (rest["reader".len()..].trim(), self.screen) {
                    (on @ ("on" | "off"), Some(screen)) => {
                        let _ = taaj::send(screen, &[abi::display::READER, u8::from(on == "on")], &[]);
                        say!(self, "display: screen reader {on}\n");
                    }
                    (_, None) => self.write(b"no display\n"),
                    _ => self.write(b"usage: display reader on|off\n"),
                },
                // Sticky keys (K127, access-keys-1): a modifier pressed
                // and let go alone held for the next key; Shift pressed
                // five times does the same.
                _ if rest.starts_with("sticky") => match (rest["sticky".len()..].trim(), self.screen) {
                    (on @ ("on" | "off"), Some(screen)) => {
                        let _ = taaj::send(screen, &[abi::display::STICKY_KEYS, u8::from(on == "on")], &[]);
                        say!(self, "display: sticky keys {on}\n");
                    }
                    (_, None) => self.write(b"no display\n"),
                    _ => self.write(b"usage: display sticky on|off\n"),
                },
                // Slow keys (K127): a key counts once held that long - in
                // ms, sent in ticks of 10 ms (abi::display::SLOW_KEYS'
                // byte), so 10 to 2550; `on` is X's default, 300 ms.
                _ if rest.starts_with("slowkeys") => {
                    let ticks = match rest["slowkeys".len()..].trim() {
                        "on" => Some(input::access::SLOW_DEFAULT as u8),
                        "off" => Some(0),
                        ms => ms.parse::<u64>().ok().filter(|ms| (10..=2550).contains(ms)).map(|ms| (ms * abi::TICKS_PER_SECOND / 1000) as u8),
                    };
                    match (ticks, self.screen) {
                        (Some(ticks), Some(screen)) => {
                            let _ = taaj::send(screen, &[abi::display::SLOW_KEYS, ticks], &[]);
                            if ticks == 0 {
                                self.write(b"display: slow keys off\n");
                            } else {
                                say!(self, "display: slow keys on, {} ms\n", u64::from(ticks) * 1000 / abi::TICKS_PER_SECOND);
                            }
                        }
                        (Some(_), None) => self.write(b"no display\n"),
                        (None, _) => self.write(b"usage: display slowkeys on|off|MS (10 to 2550)\n"),
                    }
                }
                // Bounce keys (K127, bounce-mouse-keys-1): a key pressed again
                // within that long of its release is ignored - in ms, sent
                // in ticks as slow keys' are; `on` is X's default, 300 ms.
                _ if rest.starts_with("bouncekeys") => {
                    let ticks = match rest["bouncekeys".len()..].trim() {
                        "on" => Some(input::access::BOUNCE_DEFAULT as u8),
                        "off" => Some(0),
                        ms => ms.parse::<u64>().ok().filter(|ms| (10..=2550).contains(ms)).map(|ms| (ms * abi::TICKS_PER_SECOND / 1000) as u8),
                    };
                    match (ticks, self.screen) {
                        (Some(ticks), Some(screen)) => {
                            let _ = taaj::send(screen, &[abi::display::BOUNCE_KEYS, ticks], &[]);
                            if ticks == 0 {
                                self.write(b"display: bounce keys off\n");
                            } else {
                                say!(self, "display: bounce keys on, {} ms\n", u64::from(ticks) * 1000 / abi::TICKS_PER_SECOND);
                            }
                        }
                        (Some(_), None) => self.write(b"no display\n"),
                        (None, _) => self.write(b"usage: display bouncekeys on|off|MS (10 to 2550)\n"),
                    }
                }
                // Mouse keys (K127): the keypad moves the pointer;
                // Shift+Alt+NumLock does the same.
                _ if rest.starts_with("mousekeys") => match (rest["mousekeys".len()..].trim(), self.screen) {
                    (on @ ("on" | "off"), Some(screen)) => {
                        let _ = taaj::send(screen, &[abi::display::MOUSE_KEYS, u8::from(on == "on")], &[]);
                        say!(self, "display: mouse keys {on}\n");
                    }
                    // Its speed (m8-small-1): a level, 0 slowest to 4
                    // fastest, 2 X's acceleration (the default).
                    (speed, Some(screen)) if speed.starts_with("speed") => match speed["speed".len()..].trim().parse::<u8>().ok().filter(|&level| level <= input::access_kept::SPEED_MAX) {
                        Some(level) => {
                            let _ = taaj::send(screen, &[abi::display::MOUSE_KEYS_SPEED, level], &[]);
                            say!(self, "display: mouse keys speed {}\n", input::access_kept::SPEED_WORDS[usize::from(level)]);
                        }
                        None => self.write(b"usage: display mousekeys speed N (0 slowest to 4 fastest, 2 normal)\n"),
                    },
                    (_, None) => self.write(b"no display\n"),
                    _ => self.write(b"usage: display mousekeys on|off|speed N\n"),
                },
                _ if rest.starts_with("zoom") => match (rest["zoom".len()..].trim().parse::<u8>().ok().filter(|zoom| (1..=3).contains(zoom)), self.screen) {
                    (Some(zoom), Some(screen)) => {
                        let _ = taaj::send(screen, &[abi::display::ZOOM, zoom], &[]);
                        say!(self, "display: zoom {zoom}\n");
                    }
                    (Some(_), None) => self.write(b"no display\n"),
                    (None, _) => self.write(b"usage: display zoom N (1, none, to 3)\n"),
                },
                // The screen off when idle (K244): after N minutes without
                // a key or the pointer, 0 never.
                _ if rest.starts_with("blank") => match (rest["blank".len()..].trim().parse::<u8>().ok().filter(|m| *m <= gui::idle::MOST_MINUTES), self.screen) {
                    (Some(minutes), Some(screen)) => {
                        let _ = taaj::send(screen, &[abi::display::BLANK, minutes], &[]);
                        if minutes == 0 {
                            self.write(b"display: the screen never goes off by itself\n");
                        } else {
                            say!(self, "display: the screen goes off after {minutes} minute{} idle\n", if minutes == 1 { "" } else { "s" });
                        }
                    }
                    (Some(_), None) => self.write(b"no display\n"),
                    (None, _) => say!(self, "usage: display blank MINUTES (0, never, to {})\n", gui::idle::MOST_MINUTES),
                },
                // The keyboard layout (K116): the display makes every
                // keyboard's characters, in the layout chosen here.
                _ if rest.trim() == "layout" || rest.starts_with("layout ") => {
                    let name = rest["layout".len()..].trim();
                    match (input::Layout::from_name(name.as_bytes()), self.screen) {
                        (Some(layout), Some(screen)) => {
                            if let Some((message, n)) = abi::display::layout_message(layout.name().as_bytes()) {
                                let _ = taaj::send(screen, &message[..n], &[]);
                                say!(self, "display: keyboard layout {}\n", layout.name());
                            }
                        }
                        (Some(_), None) => self.write(b"no display: the serial terminal's keys are the host's\n"),
                        (None, _) => {
                            self.write(b"usage: display layout NAME - the layouts:");
                            for layout in input::Layout::ALL {
                                say!(self, " {}", layout.name());
                            }
                            self.write(b"\n");
                        }
                    }
                }
                // The test of a terminal that crashes (K115): the display
                // passes it on, in order after the text before it.
                _ if rest.trim() == "crash terminal" => match self.screen {
                    Some(screen) => {
                        self.write(b"display: the terminal will crash\n");
                        let _ = taaj::send(screen, &[abi::display::CRASH_TERMINAL], &[]);
                    }
                    None => self.write(b"no display\n"),
                },
                // The test of a window manager that crashes
                // (K?-window-manager): through the terminal and the display.
                _ if rest.trim() == "crash wm" => match self.screen {
                    Some(screen) => {
                        self.write(b"display: the window manager will crash\n");
                        let _ = taaj::send(screen, &[abi::display::CRASH_WM], &[]);
                    }
                    None => self.write(b"no display\n"),
                },
                // The test of a display that crashes (K204): the windows
                // come back with the display init starts again.
                _ if rest.trim() == "crash" => match self.screen {
                    Some(screen) => {
                        self.write(b"display: the display will crash\n");
                        let _ = taaj::send(screen, &[abi::display::CRASH], &[]);
                    }
                    None => self.write(b"no display\n"),
                },
                _ => self.write(b"usage: display stall SECONDS (1 to 30), display bench, display bench compose, display bench frames, display bench textures off|on, display keys COUNT, display layout NAME, display theme light|dark, display accent NAME|#rrggbb, display transparency on|off, display shape CORNERS SHADOW, display cursor THEME [SIZE], display icons THEME, display text grey|rgb|bgr, display crash, display crash terminal, display crash wm\n"),
            },
            "disk" => self.disk(rest),
            "poweroff" | "reboot" => self.power(command == "poweroff"),
            "services" => match arguments {
                [] => match self.services.list() {
                    // Written whole, not through say!'s 512 bytes: the
                    // shell's namespace passed 512 bytes in stack-night-1
                    // (518: jit and bluetooth.audio), and say! cut the
                    // list and its newline off (boot64-test's
                    // EXPECT_NAMES).
                    Ok(names) => {
                        let mut line = names.join(" ");
                        line.push('\n');
                        self.write(line.as_bytes());
                    }
                    Err(error) => say!(self, "services: {}\n", error.describe()),
                },
                // Asks, as a program would - and gives back at once
                // what it gets: the answer is what is being shown.
                [name] => match self.services.lookup(name) {
                    Ok(handle) => {
                        let _ = taaj::close(handle);
                        say!(self, "{name}: there for the shell\n");
                    }
                    Err(ServiceError::NotFound) => say!(self, "{name}: no such service - for the shell\n"),
                    Err(error) => say!(self, "{name}: {}\n", error.describe()),
                },
                _ => self.write(b"usage: services [NAME]\n"),
            },
            "registry" => match (rest, self.services.crash()) {
                ("crash", Ok(())) => self.write(b"registry: asked to crash\n"),
                ("crash", Err(error)) => say!(self, "registry: {}\n", error.describe()),
                _ => self.write(b"usage: registry crash (a test: init starts another)\n"),
            },
            // Not the shell's own: a program in a file, if there is one.
            // Any word added above belongs in OWN_COMMANDS too.
            _ => self.run_program(command, arguments, false, Grant::Usual, environment),
        }
    }

    /// The optional programs the menu may offer (ui-polish-1), as found
    /// where this shell would find them - /, /bin, /system/bin - told to
    /// the display through settingsd (`gui::apps::INSTALLED_SETTING`):
    /// the display has no file service to look in /bin with. Only what
    /// the menu shows comes of it; starting one is still this shell's
    /// lookup and signature check.
    fn tell_installed(&self) {
        let Some(files) = self.look.as_ref().or(self.files.as_ref()) else { return };
        // A program in /bin; or, for an entry that opens a path (the
        // samples' folder, desktop-basics-1), that path.
        let found: Vec<String> = gui::apps::optional_programs()
            .into_iter()
            .filter(|key| if key.starts_with('/') { files.stat(key).is_ok() } else { matches!(files.stat(&self.program_path(key)), Ok((Kind::File, _))) })
            .collect();
        let text = gui::apps::installed_setting(&found);
        let told = self.services.lookup("settings.change").is_ok_and(|settings| {
            let sent = taaj::settings::set_on(settings, &text);
            let _ = taaj::close(settings);
            sent
        });
        println!("[shell] the menu's optional programs: {} ({})", if found.is_empty() { String::from("none") } else { found.join(", ") }, if told { "told" } else { "no settings service" });
    }

    /// The kept wallpaper (desktop-basics-1): `wallpaper` started, which
    /// reads `desktop.wallpaper` and, if it names a picture, reads and
    /// decodes it - in its own process, with its own manifest's rights -
    /// and gives the display the pixels. At boot (`boot`) it does nothing
    /// for the drawn wallpaper, which the display shows anyway. Only with
    /// a display and where `wallpaper` is installed; never waited for.
    fn start_wallpaper(&self, boot: bool) {
        if self.screen.is_none() {
            return;
        }
        let Ok(Some(image)) = self.program_image("wallpaper") else { return };
        // The newest wins: one still decoding is ended first (KILL; one
        // that ended already is only let go).
        if let Some(previous) = self.wallpaper.take() {
            let ended = matches!(taaj::object_wait_until(&[previous], 0), Ok(Some(_)));
            if !ended && taaj::kill(previous).is_ok() {
                // Waited for, so that two never decode at once.
                let _ = taaj::object_wait_until(&[previous], taaj::ticks() + abi::TICKS_PER_SECOND);
                println!("[shell] the kept wallpaper: the one still running ended, the newest wins");
            }
            let _ = taaj::close(previous);
        }
        let arguments: Vec<String> = if boot { alloc::vec![String::from("--boot")] } else { Vec::new() };
        // Its files to read only: it shows what is kept, never changes
        // a file (`Grant::UsualLooking`).
        if let Some(process) = self.start("wallpaper", &arguments, Some(image), Grant::UsualLooking, Output::Screen, Stdin { channel: None, keyboard: false }) {
            self.wallpaper.set(Some(process));
            println!("[shell] the kept wallpaper: wallpaper{} started", if boot { " --boot" } else { "" });
        }
    }

    /// `terminal` (K?-more-terminals): another terminal and a shell for
    /// it, joined by two new channels - the keys, from the terminal to
    /// the shell, and the screen, from the shell (and what it runs) to
    /// the terminal. Both are programs, started through init like any
    /// other: `term`, whose standard input is the text it shows and whose
    /// output the keys it sends, and which opens an ordinary window; and
    /// `shell`, whose standard input is the keys and whose output is its
    /// screen. Neither is waited for: the window's close box ends the
    /// terminal, and its shell with it; `exit` ends the shell, and the
    /// terminal with it.
    fn open_terminal(&self, run: Option<&str>) {
        let (Ok((keys_out, keys_in)), Ok((screen_out, screen_in))) = (taaj::channel_create(), taaj::channel_create()) else {
            return self.write(b"terminal: no channels for it\n");
        };
        let Some(terminal) = self.start("term", &[], None, Grant::Terminal, Output::Channel(keys_out), Stdin { channel: Some(screen_in), keyboard: false })
        else {
            close_all([keys_in, screen_out]);
            return;
        };
        let arguments: Vec<String> = run.map(|name| alloc::vec![String::from("--run"), String::from(name)]).unwrap_or_default();
        let Some(shell) = self.start("shell", &arguments, None, Grant::Shell, Output::Channel(screen_out), Stdin { channel: Some(keys_in), keyboard: false })
        else {
            // A terminal with no shell: its screen's other end is gone,
            // and it ends by itself.
            self.terminals.borrow_mut().push(terminal);
            return;
        };
        self.terminals.borrow_mut().extend([terminal, shell]);
        self.write(b"terminal: opened, with a shell of its own\n");
    }

    /// The extra terminals and pane shells that have ended: their handles
    /// closed, so they leave the process table. A pane's shell ends when
    /// its pane is closed (Ctrl+Shift+W) or its terminal crashed; holding
    /// its handle kept it in `ps` as "ended" for good, and boot64-test's
    /// last `ps` then had more processes than its first (term-4).
    fn let_go_of_ended_terminals(&self) {
        self.terminals.borrow_mut().retain(|&process| {
            if let Ok(Some(_)) = taaj::poll(&[process]) {
                let _ = taaj::close(process);
                false
            } else {
                true
            }
        });
    }

    /// A shell for a new tab or pane of this shell's terminal (K271,
    /// Ctrl+Shift+T, Ctrl+Shift+D): started as `terminal` starts one, with
    /// a screen and keys of its own, and their other ends sent to the
    /// terminal on this shell's screen (`abi::display::PANE`), which
    /// draws and types for it. The terminal closing them ends it.
    /// A new pane's shell (K271), started where this one is - or, for a
    /// kept layout (term-18), in the directory the terminal asked: if it
    /// is still a directory; else here, said (without the path, which
    /// may be private: the log is everyone's).
    fn open_pane(&self, directory: Option<&str>, asked: bool) {
        let Some(screen) = self.screen else { return };
        let wanted = directory.map(|directory| path::resolve("", directory)).filter(|wanted| {
            let files = self.look.as_ref().or(self.files.as_ref());
            matches!(files.map(|files| files.stat(wanted)), Some(Ok((Kind::Directory, _))))
        });
        if asked && wanted.is_none() {
            println!("[shell] the directory asked for a new pane is not one now: it starts here");
        }
        let (Ok((keys_out, keys_in)), Ok((screen_out, screen_in))) = (taaj::channel_create(), taaj::channel_create()) else {
            println!("[shell] no channels for a new pane");
            return;
        };
        // `start` gives the program this shell's directory: the one
        // asked, for this one start, and this shell's back after.
        let here = wanted.map(|wanted| self.directory.replace(wanted));
        let started = self.start("shell", &[], None, Grant::Shell, Output::Channel(screen_out), Stdin { channel: Some(keys_in), keyboard: false });
        if let Some(here) = here {
            *self.directory.borrow_mut() = here;
        }
        let Some(shell) = started else {
            close_all([keys_out, screen_in]);
            return;
        };
        match taaj::send(screen, &[abi::display::PANE], &[screen_in, keys_out]) {
            Ok(()) => {
                self.terminals.borrow_mut().push(shell);
                println!("[shell] a new pane's shell started");
            }
            Err(error) => {
                // The terminal never got its ends: the shell's keys and
                // screen are closed here, and it ends.
                close_all([keys_out, screen_in]);
                self.terminals.borrow_mut().push(shell);
                println!("[shell] the terminal took no new pane: {error:?}");
            }
        }
    }

    fn system_info(&self) -> Option<abi::SystemInfo> {
        match self.system.map(taaj::system_info) {
            Some(Ok(info)) => Some(info),
            Some(Err(error)) => {
                say!(self, "cannot read the system's state: {error:?}\n");
                None
            }
            None => {
                self.write(b"no system handle: this shell may not look\n");
                None
            }
        }
    }

    /// `stty tostop` and `stty -tostop` (K45's SIGTTOU, k45-k253-1):
    /// on, a background job that writes to the terminal is stopped -
    /// told `[N]+ stopped (wants output)` - until `fg` brings it in
    /// front, where its write goes on. Every job is told at once (its
    /// programs' words), and every program started from here on at its
    /// start.
    fn set_tostop(&self, on: bool) {
        self.tostop.set(on);
        for job in self.jobs.borrow().iter() {
            job.tell_place(on);
        }
        println!("[shell] stty: tostop {} (K45)", if on { "on" } else { "off" });
    }

    /// `stty raw N`: the terminal asked for every key as it comes, with
    /// no echo and Ctrl+C a key like any other (K?-line-discipline), and
    /// the next N keys' bytes said in hex, one key's apart from the
    /// next's - then the terminal put back. What a program asking for
    /// raw keys (termios, J85) would get; the test of the raw mode.
    fn raw_keys(&self, count: usize) {
        if !self.set_mode(0) {
            return self.write(b"stty: there is no terminal\n");
        }
        say!(self, "stty: reading {count} keys, raw\n");
        let mut said = String::new();
        let mut piece = [0u8; PIECE_MAX];
        for _ in 0..count {
            let Ok(n) = self.next_key(&mut piece) else { break };
            if !said.is_empty() {
                said.push_str(" |");
            }
            for byte in &piece[..n] {
                let _ = write!(said, " {byte:02x}");
            }
        }
        self.set_mode(abi::display::MODE_DEFAULT);
        say!(self, "raw:{said}\n");
    }

    /// Tells the terminal that the shell waits for the next piece
    /// (abi::display::READ): until then it keeps what is typed, unseen,
    /// so that a command typed ahead shows up here, after the output of
    /// the one before - not in the middle of it (K?-line-discipline).
    ///
    /// It must arrive: a terminal not told takes no keys at all. A screen
    /// whose queue is full - a program's output still being shown, `ls`
    /// on a serial line - is waited for a while; past that the READ is
    /// kept (`read_unsent`) and sent again from `attend` each tick until
    /// it goes. (It was sent once and forgotten: after a long `ls` the
    /// serial terminal took nothing more, K40's bug 2.)
    fn ask_to_read(&self) {
        let Some(screen) = self.screen else { return };
        let started = taaj::ticks();
        loop {
            match taaj::send(screen, &[abi::display::READ], &[]) {
                Err(Error::QueueFull) if taaj::ticks() - started < READ_PATIENCE => taaj::yield_now(),
                Err(Error::QueueFull) => {
                    self.read_unsent.set(true);
                    return;
                }
                // Sent - or no terminal at all, and nothing to wait for.
                _ => {
                    self.read_unsent.set(false);
                    return;
                }
            }
        }
    }

    /// Asks the terminal to treat the keys so (abi::display::MODE);
    /// false if there is no terminal to ask.
    /// The shell's directory told to its terminal (term-18), when it
    /// changed since the last prompt: the terminal keeps each pane's, for
    /// a kept layout to start its shell there again. One that
    /// `directory_of` refuses (too long, a control character) is told as
    /// none, so the terminal does not keep an old one. A serial console
    /// drops the message.
    fn tell_directory(&self) {
        let Some(screen) = self.screen else { return };
        let now = alloc::format!("{}", path::display(&self.directory.borrow()));
        if self.told_directory.borrow().as_deref() == Some(now.as_str()) {
            return;
        }
        let path = if abi::stream::directory_of(now.as_bytes()).is_some() { now.as_bytes() } else { &[] };
        let mut message = Vec::with_capacity(1 + path.len());
        message.push(abi::display::DIRECTORY);
        message.extend_from_slice(path);
        if taaj::send(screen, &message, &[]).is_ok() {
            *self.told_directory.borrow_mut() = Some(now);
        }
    }

    fn set_mode(&self, mode: u8) -> bool {
        self.screen.is_some_and(|screen| taaj::send(screen, &[abi::display::MODE, mode], &[]).is_ok())
    }

    /// The terminal's size changed (winch-1, its stream::RESIZED): the
    /// width kept for the line editor, and then
    ///   - with a job in the foreground, SIGWINCH to its running
    ///     programs - as Ctrl+C's SIGINT goes, the terminal's foreground
    ///     process group of Unix. SIGWINCH is ignored unless caught
    ///     (abi::signal::IGNORED_BY_DEFAULT), so only a program that
    ///     cares wakes; it asks SIZE again (TIOCGWINSZ), which the
    ///     terminal answers with the new size already;
    ///   - at the prompt, the line drawn again if the new width needs it
    ///     (`Editor::resize`);
    ///   - else (`read`, `stty raw`, the log-in, a script running) only
    ///     kept: the next prompt asks the size anyway.
    /// A background job is not told: it has no terminal to draw on.
    fn resized(&self, (columns, rows): (u16, u16), foreground: Option<&Job>) {
        self.columns.set(usize::from(columns));
        let targets = lineedit::jobs::signal_targets(foreground.map(|job| job.codes.as_slice()));
        if let Some(job) = foreground {
            for &n in &targets {
                let _ = taaj::signal_send(job.processes[n], abi::signal::SIGWINCH);
            }
        }
        if !targets.is_empty() {
            println!("[shell] the terminal is {columns}x{rows} now: SIGWINCH to {} program(s)", targets.len());
        } else if self.at_prompt.get() {
            let mut out = Vec::new();
            self.editor.borrow_mut().resize(usize::from(columns), &mut out);
            self.screen_only(&out);
        }
    }

    /// `stty size` (K44): the terminal's rows and columns, as Unix's
    /// prints them - asked of the terminal, which is the shell's screen:
    /// `term` where there is a display, the serial port's driver where
    /// there is not.
    fn terminal_size(&self) {
        if self.screen.is_none() {
            self.write(b"stty: there is no terminal\n");
            return;
        }
        // A second: a terminal being started again answers once it runs.
        match self.size(100) {
            Some((columns, rows)) => say!(self, "{rows} {columns}\n"),
            None => self.write(b"stty: the terminal did not say how big it is\n"),
        }
    }

    /// The terminal's columns and rows, if it says within `patience`
    /// ticks.
    fn size(&self, patience: u64) -> Option<(u16, u16)> {
        let screen = self.screen?;
        let (answer_to, answers) = taaj::channel_create().ok()?;
        if taaj::send(screen, &[abi::display::SIZE], &[answer_to]).is_err() {
            let _ = taaj::close(answer_to);
            let _ = taaj::close(answers);
            return None;
        }
        let mut answer = [0u8; abi::display::SIZE_ANSWER];
        let size = match taaj::receive_until(answers, &mut answer, &mut [], taaj::ticks() + patience) {
            Ok((n, _)) => abi::display::size_of_answer(&answer[..n]),
            Err(_) => None,
        };
        let _ = taaj::close(answers);
        size
    }

    /// The power profile (K246): shown, or set - the CPU's side by the
    /// kernel (ENERGY_INFO), the screen's blank time by the display
    /// (as `display blank`). `auto`: the saver on battery, else
    /// balanced - the kernel works it out (energy::effective) from the
    /// source `power` reports; with no AC adapter or battery found it
    /// is balanced, and says so.
    fn profile(&self, name: &str) {
        use devices::power;
        let Some(system) = self.system else {
            self.write(b"profile: this shell was not given the system's handle\n");
            return;
        };
        let chosen = match name {
            "" => None,
            // The kernel follows the power source from now on (the saver
            // on battery), as the `power` service reads it (battery-1).
            "auto" => Some(&power::AUTO),
            other => match power::by_name(other) {
                Some(p) => Some(p),
                None => {
                    self.write(b"usage: profile [saver|balanced|performance|auto]\n");
                    return;
                }
            },
        };
        let words = match taaj::energy_info(system, chosen.map_or(abi::energy::KEEP, |p| p.number)) {
            Ok(words) => words,
            Err(error) => {
                say!(self, "profile: the kernel did not say ({error:?})\n");
                return;
            }
        };
        let Some(now) = power::by_number(words[6]) else { return };
        // The screen as the profile in force says (under auto, the one
        // the power source chose).
        if chosen.is_some() {
            if let Some(screen) = self.screen {
                let _ = taaj::send(screen, &[abi::display::BLANK, now.blank_minutes], &[]);
            }
        }
        let cpu = if words[7] != 0 { "the CPU's speed preference set" } else { "no CPU speed control here (no HWP; K157 for others)" };
        let flags = words[8];
        let why = {
            use abi::energy::{FLAG_AUTO, FLAG_ON_BATTERY, FLAG_SLOWED, FLAG_SOURCE_KNOWN};
            if flags & FLAG_SLOWED != 0 {
                " (held at the saver: a thermal zone asks for passive cooling)"
            } else if flags & FLAG_AUTO == 0 {
                ""
            } else if flags & FLAG_SOURCE_KNOWN == 0 {
                " (auto: no AC adapter or battery found, so balanced)"
            } else if flags & FLAG_ON_BATTERY != 0 {
                " (auto: on battery)"
            } else {
                " (auto: on mains)"
            }
        };
        say!(self, "profile: {}{why} - {}; {cpu}\n", now.name, now.about);
        // Kept for the next boots (k246-kept-1): `power.profile` in
        // settingsd, which the power service reads at its start. The
        // name chosen, `auto` as `auto` - not the profile it gave now.
        if let Some(chosen) = chosen {
            let name = if chosen.number == abi::energy::PROFILE_AUTO { "auto" } else { chosen.name };
            let kept = self.services.lookup("settings.change").is_ok_and(|settings| {
                let sent = taaj::settings::set_on(settings, &alloc::format!("{}={name}", power::PROFILE_SETTING));
                let _ = taaj::close(settings);
                sent
            });
            if !kept {
                self.write(b"profile: not kept for the next boot (no settings service here)\n");
            }
        }
    }

    /// The panels' brightness (brightness-1, K220): `power.brightness` in
    /// settingsd, which the power service applies at once - every panel
    /// the firmware sets, to its level nearest the percentage - and again
    /// at its start, so it is kept. Checked here as power checks it, so a
    /// typo is said at once. Where it took, power's log says the level.
    fn brightness(&self, value: &str) {
        let percent = match devices::acpi_backlight::from_setting(&alloc::format!("{}={value}", devices::acpi_backlight::SETTING)) {
            Some(devices::acpi_backlight::Kept::Percent(percent)) => percent,
            _ => {
                self.write(b"usage: brightness PERCENT (0, the panel's dimmest, to 100)\n");
                return;
            }
        };
        let kept = self.services.lookup("settings.change").is_ok_and(|settings| {
            let sent = taaj::settings::set_on(settings, &alloc::format!("{}={percent}", devices::acpi_backlight::SETTING));
            let _ = taaj::close(settings);
            sent
        });
        if kept {
            say!(self, "brightness: {percent}% - the power service sets each panel it can (its log says the level), now and at every boot\n");
        } else {
            self.write(b"brightness: no settings service here - nothing set\n");
        }
    }

    fn uptime(&self) {
        let Some(info) = self.system_info() else { return };
        let hundredths = info.ticks * 100 / info.ticks_per_second.max(1);
        let cpus = cpus_text(info.cpus);
        say!(self, "up {}.{:02} s ({} ticks), on {cpus}\n", hundredths / 100, hundredths % 100, info.ticks);
    }

    fn mem(&self) {
        let Some(info) = self.system_info() else { return };
        // A frame is a page, whatever its size on this CPU (K161: 16 or
        // 64 KiB on some AArch64 kernels, K205).
        let page = taaj::page_size();
        let mib = |frames: u64| frames * page / (1024 * 1024);
        let used = info.frames_total - info.frames_free;
        say!(
            self,
            "memory: {} MiB used, {} MiB free, {} MiB in all ({}% used)\n\
             kernel heap: {} KiB used of {} KiB\n",
            mib(used),
            mib(info.frames_free),
            mib(info.frames_total),
            used * 100 / info.frames_total.max(1),
            info.heap_used / 1024,
            info.heap_total / 1024,
        );
    }

    fn ps(&self) {
        let Some(system) = self.system else {
            self.write(b"no system handle: this shell may not look\n");
            return;
        };
        let mut entries = alloc::vec![ProcessEntry::default(); taaj::PROCESS_LIST_MAX];
        let total = match taaj::process_list(system, &mut entries) {
            Ok(total) => total,
            Err(error) => return say!(self, "cannot list processes: {error:?}\n"),
        };
        // CPU: the time the process's threads were on a CPU (journal
        // entry 114), in seconds to the millisecond. HANDLES: what it
        // holds (K141's count) - when the channels' total grows, whose
        // handles grew with it (K?-ps-channels, TheTaaJ entry 173).
        self.write(b"  PID  NAME        STATE           CPU  HANDLES\n");
        for entry in &entries[..total.min(entries.len())] {
            let state = match entry.exit_code {
                None => alloc::string::String::from("running"),
                Some(code) => alloc::format!("ended ({code})"),
            };
            let millis = entry.cpu_ns / 1_000_000;
            say!(
                self,
                "{:>5}  {:<10}  {:<12}  {:>3}.{:03} s  {:>7}\n",
                entry.pid,
                entry.name(),
                state,
                millis / 1000,
                millis % 1000,
                entry.handles
            );
        }
        if let Some(info) = self.system_info() {
            say!(self, "{} processes, {} threads, {} channels\n", info.processes, info.threads, info.channels);
        }
        // The CPUs' time in interrupt handlers since the boot (K282): in
        // no process's CPU above since irq-time-1, so said here.
        if let Ok((_, Some((there, per_cpu)))) = taaj::system_info_with_irq(system, 16) {
            let millis = |ns: u64| alloc::format!("{}.{:03} s", ns / 1_000_000_000, ns / 1_000_000 % 1000);
            let each: alloc::vec::Vec<alloc::string::String> = per_cpu.iter().enumerate().map(|(cpu, &ns)| alloc::format!("CPU {cpu} {}", millis(ns))).collect();
            let more = if there as usize > per_cpu.len() { alloc::format!(", and {} more CPUs", there as usize - per_cpu.len()) } else { alloc::string::String::new() };
            say!(self, "interrupt handlers: {} in all ({}{more}), in no process's CPU above\n", millis(per_cpu.iter().sum()), each.join(", "));
        }
        // The same time by kind (irq-time-3): what took it - the timer,
        // the serial port, other CPUs' TLB shootdowns... The kinds with
        // none are left out; the timer is always there.
        if let Ok((_, _, Some(kinds))) = taaj::system_info_with_irq_sources(system, 0) {
            let millis = |ns: u64| alloc::format!("{}.{:03} s", ns / 1_000_000_000, ns / 1_000_000 % 1000);
            let named: alloc::vec::Vec<alloc::string::String> =
                kinds.iter().zip(abi::irq_source::NAMES).filter(|(ns, name)| **ns > 0 || *name == "timer").map(|(&ns, name)| alloc::format!("{name} {}", millis(ns))).collect();
            say!(self, "interrupt handlers by kind: {}\n", named.join(", "));
        }
    }

    /// `poweroff`, `reboot`: asks init, which stops every service - this
    /// shell first - and then switches the machine off or resets it. So
    /// this returns only if init says it cannot.
    fn power(&self, off: bool) {
        // Before init stops this shell: the lines typed, kept (J83).
        self.save_history();
        self.write(if off { b"Switching off...\n" } else { b"Resetting...\n" });
        let Some(power) = self.power else {
            return self.write(b"cannot reach init\n");
        };
        let ask = if off { abi::power::ASK_OFF } else { abi::power::ASK_RESET };
        if taaj::send(power, ask, &[]).is_err() {
            return self.write(b"cannot reach init\n");
        }
        // init answers only if it cannot. Meanwhile it stops the services,
        // this shell among them: with SIGTERM first (stop-1). A signal
        // with a trap ends the wait, so that its trap runs (between
        // commands, after this one) while init gives it time.
        let mut reply = [0u8; 128];
        loop {
            match taaj::object_wait_until(&[power], taaj::ticks() + 10) {
                Ok(Some(_)) => {
                    if let Ok((n, _)) = taaj::receive(power, &mut reply, &mut []) {
                        self.write(&reply[..n]);
                        self.write(b"\n");
                    }
                    return;
                }
                Ok(None) if signals::CAUGHT.load(core::sync::atomic::Ordering::Acquire) != 0 => {
                    println!("[shell] a signal while switching off: its trap runs, or the session ends");
                    return;
                }
                Ok(None) => {}
                Err(_) => return,
            }
        }
    }

    /// `suspend` (suspend-1): asked of power through init, as `lid` is;
    /// the answer comes once the machine is back (or at once, if it
    /// cannot suspend).
    fn ask_power(&self, ask: &[u8]) {
        let Some(power) = self.power else {
            return self.write(b"cannot reach init\n");
        };
        if taaj::send(power, ask, &[]).is_err() {
            return self.write(b"cannot reach init\n");
        }
        let mut reply = [0u8; 128];
        if let Ok((n, _)) = taaj::receive(power, &mut reply, &mut []) {
            self.write(&reply[..n]);
            self.write(b"\n");
        }
    }

    /// `battery` (battery-2): the power service's Batteries (protocol
    /// power), asked through init, said in a line.
    fn battery(&self) {
        let Some(power) = self.power else {
            return self.write(b"cannot reach init\n");
        };
        if taaj::send(power, abi::power::ASK_BATTERY, &[]).is_err() {
            return self.write(b"cannot reach init\n");
        }
        let mut reply = [0u8; 128];
        let Ok((n, _)) = taaj::receive(power, &mut reply, &mut []) else { return };
        let Some(b) = protocols::power::Batteries::decode(&reply[..n]) else {
            // Text: why not (power is not running).
            self.write(&reply[..n]);
            return self.write(b"\n");
        };
        let source = match b.source {
            1 => "on mains",
            2 => "on battery",
            _ => "the power source is not known",
        };
        if b.count == 0 {
            return say!(self, "battery: none in this machine; {source}\n");
        }
        let percent = if b.percent == 255 { alloc::string::String::from("charge not known") } else { alloc::format!("{}%", b.percent) };
        let state = if b.state & 2 != 0 {
            "charging"
        } else if b.state & 1 != 0 {
            if b.state & 4 != 0 { "discharging, critical" } else { "discharging" }
        } else {
            "full, or neither charging nor discharging"
        };
        let time = match (b.minutes, b.state & 3) {
            // 0xFFFFFFFF: not known (no rate, or full).
            (u32::MAX, _) => alloc::string::String::new(),
            (m, 2) => alloc::format!(", {}:{:02} to full", m / 60, m % 60),
            (m, _) => alloc::format!(", {}:{:02} left", m / 60, m % 60),
        };
        let rate = if b.rate_mw > 0 { alloc::format!(" at {} mW", b.rate_mw) } else { alloc::string::String::new() };
        let many = if b.count > 1 { alloc::format!(" ({} batteries)", b.count) } else { alloc::string::String::new() };
        say!(self, "battery: {percent}, {state}{rate}{time}{many}; {source}\n");
    }

    /// `lid [ACTION]` (lid-1): what closing the lid does - shown, or set.
    /// The setting is the power service's; asked through init, on the
    /// channel `poweroff` uses, which passes it on and the answer back.
    fn lid(&self, word: &str) {
        let Some(power) = self.power else {
            return self.write(b"cannot reach init\n");
        };
        let ask = if word.is_empty() { alloc::string::String::from("lid") } else { alloc::format!("lid {word}") };
        if taaj::send(power, ask.as_bytes(), &[]).is_err() {
            return self.write(b"cannot reach init\n");
        }
        let mut reply = [0u8; 128];
        if let Ok((n, _)) = taaj::receive(power, &mut reply, &mut []) {
            self.write(&reply[..n]);
            self.write(b"\n");
        }
    }

    /// `fs stall SECONDS [SERVICE]`: makes the file service answer
    /// nothing for a while - to see what its clients do then, this shell
    /// among them. SERVICE, a name in this shell's registry served as
    /// files are ("tmp", "dev", "packages"), asks that one instead: only
    /// the file service's root channel answers it (k275-chooser-1, the
    /// last check - chooser64-test asks a user's session's).
    fn fs(&self, arguments: &str) {
        let mut words = arguments.strip_prefix("stall ").unwrap_or("").split_whitespace();
        let seconds = words.next().and_then(|n| n.parse::<u64>().ok());
        let service = words.next();
        if words.next().is_some() {
            return self.write(b"usage: fs stall SECONDS [SERVICE] (1 to 30)\n");
        }
        // The named service's handle is this command's: closed after
        // (`Files` does not close the channel it is given).
        let named = match service.map(|name| self.services.lookup(name)) {
            Some(Ok(handle)) => Some(handle),
            Some(Err(_)) => return say!(self, "fs: no service {}\n", service.unwrap_or("")),
            None => None,
        };
        let owned = named.map(Files::new);
        let what = service.unwrap_or("the file service");
        match (seconds, owned.as_ref().or(self.files.as_ref())) {
            (Some(seconds @ 1..=30), Some(files)) => match files.stall(seconds * 100) {
                Ok(()) => say!(self, "fs: {what} will answer nothing for {seconds} s\n"),
                Err(error) => say!(self, "fs: {what}: {}\n", error.describe()),
            },
            (Some(1..=30), None) => self.write(b"no file service\n"),
            _ => self.write(b"usage: fs stall SECONDS [SERVICE] (1 to 30)\n"),
        }
        if let Some(handle) = named {
            let _ = taaj::close(handle);
        }
    }

    fn disk(&self, arguments: &str) {
        let Some(disk) = &self.disk else {
            return self.write(b"no disk service\n");
        };
        let mut words = arguments.splitn(3, ' ');
        let (action, second, text) = (words.next().unwrap_or(""), words.next(), words.next());
        let sector = second.map(str::parse::<u64>);
        match (action, sector, text) {
            ("", None, None) => match disk.info() {
                Ok((sectors, read_only)) => say!(
                    self,
                    "disk: {sectors} sectors of 512 bytes ({} KiB){}\n",
                    sectors / 2,
                    if read_only { ", read-only" } else { "" }
                ),
                Err(error) => say!(self, "disk: {}\n", error.describe()),
            },
            ("read", Some(Ok(sector)), None) => {
                let mut data = [0u8; abi::block::SECTOR];
                match disk.read(sector, &mut data) {
                    Ok(()) => self.dump(&data),
                    Err(error) => say!(self, "disk: sector {sector}: {}\n", error.describe()),
                }
            }
            ("write", Some(Ok(sector)), Some(text)) => {
                let mut data = [0u8; abi::block::SECTOR];
                let n = text.len().min(data.len());
                data[..n].copy_from_slice(&text.as_bytes()[..n]);
                match disk.write(sector, &data) {
                    Ok(()) => say!(self, "disk: wrote sector {sector}\n"),
                    Err(error) => say!(self, "disk: sector {sector}: {}\n", error.describe()),
                }
            }
            ("stall", Some(Ok(seconds @ 1..=30)), None) => {
                let mut request = [0u8; abi::block::REQUEST_SIZE];
                request[0] = abi::block::STALL;
                request[1..].copy_from_slice(&(seconds * 100).to_le_bytes());
                match disk.raw(&request, None) {
                    Ok(()) => say!(self, "disk: the driver will answer nothing for {seconds} s\n"),
                    Err(error) => say!(self, "disk: {}\n", error.describe()),
                }
            }
            // The test of a disk that fails for a while (disk-gone-1).
            // `disk fail SECONDS [writes] [at N]`: from the Nth write on.
            ("fail", Some(Ok(seconds @ 1..=30)), rest) if fail_words(rest).is_some() => {
                let (only, from) = fail_words(rest).unwrap_or((false, 0));
                let request = abi::block::fail_request(seconds * 100, from, only);
                let what = if only { "write" } else { "read and write" };
                match disk.raw(&request, None) {
                    Ok(()) if from == 0 => say!(self, "disk: every {what} fails for {seconds} s\n"),
                    Ok(()) => say!(self, "disk: every {what} fails for {seconds} s, from write {from} from now\n"),
                    Err(error) => say!(self, "disk: {}\n", error.describe()),
                }
            }
            // The test of a driver killed mid-I/O (K82): it dies in the
            // middle of its Nth write from now, half of it written.
            ("crash", Some(Ok(writes)), None) => match abi::block::crash_request(writes) {
                Some(request) => match disk.raw(&request, None) {
                    Ok(()) => say!(self, "disk: the driver will die in the middle of write {writes} from now\n"),
                    Err(error) => say!(self, "disk: {}\n", error.describe()),
                },
                None => say!(self, "usage: disk crash WRITES (1 to {})\n", abi::block::CRASH_MAX),
            },
            // The same at a place (K?-kill-points): it dies in the next
            // write to SECTOR, whoever's - 0 and 8, TaajFS's two
            // superblock slots, are written by every other commit.
            ("crash", Some(Err(_)), Some(place)) if second == Some("at") => match place.parse::<u64>() {
                Ok(sector) => match disk.raw(&abi::block::crash_at_request(sector), None) {
                    Ok(()) => say!(self, "disk: the driver will die in the middle of the next write to sector {sector}\n"),
                    Err(error) => say!(self, "disk: {}\n", error.describe()),
                },
                Err(_) => self.write(b"usage: disk crash at SECTOR\n"),
            },
            ("check", None, None) => match self.disk_check(disk) {
                Ok((checks, together, alone)) => {
                    say!(self, "disk check: all {checks} checks passed\n");
                    // Check 2's measurement: what several requests at
                    // once gain on this disk (K9, K10).
                    say!(self, "disk check: 8 reads in flight: {} us together, {} us one at a time\n", together / 1000, alone / 1000);
                }
                Err(failed) => say!(self, "disk check: FAILED - {failed}\n"),
            },
            _ => self.write(b"usage: disk, disk read N, disk write N TEXT, disk check, disk stall SECONDS, disk fail SECONDS [writes] [at N], disk crash WRITES, disk crash at SECTOR\n"),
        }
    }

    /// Tests the driver's many-sector requests through this shell's own
    /// (read-only) channel: that they return what single reads do, and
    /// that every wrong request is refused - by an answer, with the
    /// driver still running afterwards. Returns how many checks passed
    /// and check 2's times in nanoseconds (its reads in flight together,
    /// and one at a time), or which check failed.
    fn disk_check(&self, disk: &Disk) -> Result<(u32, u64, u64), &'static str> {
        use abi::block::{self, BAD_REQUEST, OUT_OF_RANGE, READ_MANY, READ_ONLY, SECTOR, SECTORS_MAX, WRITE_MANY};
        use taaj::disk::{DiskError, Window};
        use taaj::rights::{READ, TRANSFER, WRITE};

        let request = |op: u8, sector: u64, count: u32| {
            let mut bytes = [0u8; block::MANY_REQUEST_SIZE];
            bytes[0] = op;
            bytes[1..9].copy_from_slice(&sector.to_le_bytes());
            bytes[9..].copy_from_slice(&count.to_le_bytes());
            bytes
        };
        // A memory object of `bytes` bytes, as a handle to lend.
        let memory = |bytes: u64, rights: u32| {
            let object = taaj::memory_create(bytes).ok()?;
            let lent = taaj::duplicate(object, rights | TRANSFER).ok();
            let _ = taaj::close(object);
            lent
        };
        let refused = |result: Result<(), DiskError>, status: u8| result == Err(DiskError::Refused(status));
        let mut passed = 0;
        let mut check = |ok: bool, what: &'static str| {
            passed += 1;
            if ok { Ok(()) } else { Err(what) }
        };
        let (sectors, _) = disk.info().map_err(|_| "the disk does not answer")?;
        let full = u64::from(SECTORS_MAX) * SECTOR as u64;

        // 1. Many sectors at once are the same bytes as one at a time.
        let mut window = Window::new(SECTORS_MAX).map_err(|_| "no memory for a window")?;
        let count = SECTORS_MAX.min(sectors as u32);
        // The disk may be written meanwhile - these are the file system's
        // own tables, and logd appends to the system log (K136): read them
        // together again after, and only a try in which they did not
        // change counts. A few tries; a disk that changes every time is
        // not one to judge the driver by.
        let mut single = [0u8; SECTOR];
        let mut again = Window::new(SECTORS_MAX).map_err(|_| "no memory for a window")?;
        let mut same = false;
        for _ in 0..5 {
            let many = disk.read_many(&mut window, 0, count).is_ok();
            let mut matched = many;
            for n in 0..count as usize {
                matched = matched && disk.read(n as u64, &mut single).is_ok() && window.bytes()[n * SECTOR..][..SECTOR] == single;
            }
            let length = count as usize * SECTOR;
            let unchanged = disk.read_many(&mut again, 0, count).is_ok() && again.bytes()[..length] == window.bytes()[..length];
            same = matched;
            // The same: passed. Different, and the disk did not change
            // meanwhile: the driver's fault. Else written meanwhile:
            // once more.
            if matched || unchanged {
                break;
            }
        }
        check(same, "sectors read together differ from sectors read one by one")?;

        // 2. Several reads in flight at once (K10, K9): each the same
        // bytes as those sectors read together. A driver that takes them
        // at once - NVMe's queue, a SATA disk's NCQ - may finish them in
        // any order; each answer comes on its own reply channel. Tried
        // as check 1 is: the disk may be written meanwhile.
        const PIECES: usize = 8;
        let piece = (count / PIECES as u32).max(1);
        let pieces = (count / piece) as usize;
        let mut windows: [Option<Window>; PIECES] = core::array::from_fn(|_| Window::new(piece).ok());
        let bytes = piece as usize * SECTOR;
        let mut same = false;
        let mut together = 0;
        for _ in 0..5 {
            let before = disk.read_many(&mut window, 0, count).is_ok();
            for w in windows.iter_mut().flatten() {
                w.bytes().fill(0xEE);
            }
            let started = taaj::monotonic_ns();
            let pending: [Option<taaj::disk::Pending>; PIECES] = core::array::from_fn(|n| {
                let w = windows[n].as_ref().filter(|_| n < pieces)?;
                disk.send_read_many(w, (n as u32 * piece).into(), piece).ok()
            });
            let mut matched = before && pending.iter().take(pieces).all(Option::is_some);
            for p in pending {
                matched = matched && p.is_some_and(|p| p.wait().is_ok());
            }
            together = taaj::monotonic_ns().saturating_sub(started);
            for (n, w) in windows.iter_mut().take(pieces).enumerate() {
                matched = matched && w.as_mut().is_some_and(|w| w.bytes()[..bytes] == window.bytes()[n * bytes..][..bytes]);
            }
            let length = count as usize * SECTOR;
            let unchanged = disk.read_many(&mut again, 0, count).is_ok() && again.bytes()[..length] == window.bytes()[..length];
            same = matched;
            if matched || unchanged {
                break;
            }
        }
        check(same, "reads in flight together differ from the sectors read at once")?;
        // The same reads, one at a time: the time to compare with.
        let started = taaj::monotonic_ns();
        for (n, w) in windows.iter_mut().take(pieces).enumerate() {
            if let Some(w) = w {
                let _ = disk.read_many(w, (n as u32 * piece).into(), piece);
            }
        }
        let alone = taaj::monotonic_ns().saturating_sub(started);

        // 3-7. Requests the driver must refuse without touching memory.
        // One page, and one sector more than it holds (K161): a memory
        // object is made in whole pages, so with 16 or 64 KiB pages
        // (K205) the 4 KiB asked for before held the 16 sectors asked,
        // and the driver was right to take it.
        let page = taaj::page_size();
        let small = memory(page, READ | WRITE).ok_or("no memory")?;
        let past_it = (page / SECTOR as u64 + 1).min(u64::from(SECTORS_MAX)) as u32;
        check(refused(disk.raw(&request(READ_MANY, 0, past_it), Some(small)), BAD_REQUEST), "a memory object too small was accepted")?;
        let (ours, theirs) = taaj::channel_create().map_err(|_| "no channel")?;
        check(refused(disk.raw(&request(READ_MANY, 0, 8), Some(theirs)), BAD_REQUEST), "a channel was accepted as memory")?;
        let _ = taaj::close(ours);
        let read_only = memory(full, READ).ok_or("no memory")?;
        check(refused(disk.raw(&request(READ_MANY, 0, 8), Some(read_only)), BAD_REQUEST), "memory it may not write was accepted for a read")?;
        let none = memory(full, READ | WRITE).ok_or("no memory")?;
        check(refused(disk.raw(&request(READ_MANY, 0, 0), Some(none)), BAD_REQUEST), "a request for no sectors was accepted")?;
        let many = memory(2 * full, READ | WRITE).ok_or("no memory")?;
        check(refused(disk.raw(&request(READ_MANY, 0, SECTORS_MAX + 1), Some(many)), BAD_REQUEST), "more sectors than the limit were accepted")?;

        // 8-9. Starting on the disk and running off its end.
        let past = memory(full, READ | WRITE).ok_or("no memory")?;
        check(refused(disk.raw(&request(READ_MANY, sectors.saturating_sub(4), 8), Some(past)), OUT_OF_RANGE), "a read past the end was accepted")?;
        let wrapped = memory(full, READ | WRITE).ok_or("no memory")?;
        check(refused(disk.raw(&request(READ_MANY, u64::MAX, 8), Some(wrapped)), OUT_OF_RANGE), "a sector number that wraps was accepted")?;

        // 10. This channel may look, not change.
        let data = memory(full, READ).ok_or("no memory")?;
        check(refused(disk.raw(&request(WRITE_MANY, 0, 8), Some(data)), READ_ONLY), "a write was accepted on the read-only channel")?;

        // And the driver is still there.
        disk.info().map_err(|_| "the driver did not survive the checks")?;
        Ok((passed, together, alone))
    }

    /// A sector as hex and text, 16 bytes a line, up to the last line
    /// that is not all zeros.
    fn dump(&self, data: &[u8]) {
        let lines = data.chunks(16).rposition(|line| line.iter().any(|&b| b != 0)).map_or(1, |n| n + 1);
        for (n, line) in data.chunks(16).take(lines).enumerate() {
            let mut text = Buffer::<96>::new();
            let _ = write!(text, "{:04x} ", n * 16);
            for byte in line {
                let _ = write!(text, " {byte:02x}");
            }
            let _ = write!(text, "  ");
            for &byte in line {
                let _ = text.write_char(if (0x20..0x7F).contains(&byte) { byte as char } else { '.' });
            }
            let _ = writeln!(text);
            self.write(text.as_bytes());
        }
        if lines < data.len() / 16 {
            self.write(b"(the rest is zeros)\n");
        }
    }

    /// The program file `name` from the disk, in a new memory object -
    /// how a program gets from the file service to the kernel, which
    /// knows nothing of files. Ok(None) if there is no such file.
    ///
    /// Where the file is looked for depends on how it was named. A bare
    /// name - `ls` - is a command, and commands are the files in the
    /// root, wherever the shell happens to be: `ls` must not stop
    /// working after `cd docs`, and must not become another program
    /// because the directory has a file called `ls` in it. A name with
    /// a '/' in it - `tools/given`, `./given`, `/tools/given` - is a
    /// path, and is resolved like any other path, from here.
    fn program_image(&self, name: &str) -> Result<Option<Handle>, &'static str> {
        let path = self.program_path(name);
        let name = path.as_str();
        let Some(files) = self.look.as_ref().or(self.files.as_ref()) else { return Ok(None) };
        // Sealed, read-only for good (J58) - the kernel then uses its
        // pages as they are, and keeps it as the program's own image
        // (PROCESS_IMAGE, which maplate asks for) - and kept for the next
        // start of the same unchanged file (images-1): a command typed
        // again is not read again. The file service writes the file into
        // the object itself, 4 MiB an exchange (READ_INTO): asked for
        // 1 KiB at a time, llvm-mc's 10 MB took 10 seconds to arrive.
        // The shell's namespace is the one it started with, so its images
        // never need letting go for a new one.
        match taaj::images::image(&IMAGES, files, name) {
            Ok((memory, _)) => Ok(Some(memory)),
            // Not answering is not "no such file": say what is wrong.
            Err(ImageError::Stat(FileError::Unreachable(Error::TimedOut))) => Err("cannot be looked up: the file service is not answering"),
            Err(ImageError::Stat(_) | ImageError::NotFile) => Ok(None), // no such file (or no file service): maybe built in
            Err(ImageError::Size(_)) => Err("is empty, or too big to be a program"),
            Err(ImageError::Memory) => Err("does not fit in memory"),
            Err(ImageError::Read(Ok(_))) => Err("changed while it was being read"),
            Err(ImageError::Read(Err(error))) => Err(error.describe()),
        }
    }

    /// What init is handed for the program in `image` (its sealed file):
    /// the file itself, or - for a program linked against shared
    /// libraries - the image imaged prepares, the file then let go of
    /// (k261-macros-2; libc's spawn.rs `prepared` does the same for
    /// posix_spawn, through the same decision). Refused by imaged: why
    /// (the file let go of).
    fn prepared(&self, name: &str, image: Handle) -> Result<Handle, String> {
        use imaged_decide::{decide, Answer, Ask, Start, PATIENCE_TICKS, REASON_MAX};
        let (Ok(size), Ok(address)) = (taaj::memory_size(image), taaj::memory_map(image, false)) else {
            return Ok(image);
        };
        // SAFETY: a read-only mapping of the object's `size` bytes,
        // unmapped below after its last use.
        let bytes = unsafe { core::slice::from_raw_parts(address, size as usize) };
        struct Imaged<'a> {
            file: Handle,
            services: &'a Services,
        }
        impl Ask for Imaged<'_> {
            type Handle = Handle;
            fn ask<'b>(&mut self, request: &[u8], reason: &'b mut [u8; REASON_MAX]) -> Answer<'b, Handle> {
                use taaj::rights::{READ, TRANSFER};
                let Ok(service) = self.services.lookup("imaged") else { return Answer::None };
                let (Ok(file), Ok((ours, theirs))) = (taaj::duplicate(self.file, READ | TRANSFER), taaj::channel_create()) else {
                    let _ = taaj::close(service);
                    return Answer::None;
                };
                let sent = taaj::send(service, request, &[file, theirs]);
                let _ = taaj::close(service);
                if sent.is_err() {
                    close_all([file, theirs, ours]);
                    return Answer::None;
                }
                let mut message = [0u8; 4 + REASON_MAX];
                let mut handles = [0 as Handle; 1];
                // Its patience from the last word, within ten minutes of the
                // ask: WORKING (loader-safe-1) says imaged has got on with
                // this request, the answer still to come.
                let mut waiting = imaged_decide::Waiting::new(taaj::ticks());
                let got = loop {
                    let got = match taaj::object_wait_until(&[ours], waiting.until(taaj::ticks(), PATIENCE_TICKS)) {
                        Ok(Some(_)) => taaj::receive(ours, &mut message, &mut handles),
                        _ => Err(Error::TimedOut),
                    };
                    match got {
                        Ok((n, count)) if waiting.working(&message[..n], count, taaj::ticks()) => continue,
                        got => break got,
                    }
                };
                let _ = taaj::close(ours);
                let (n, count) = match got {
                    Ok(got) => got,
                    Err(Error::PeerClosed) => return Answer::Gone,
                    Err(_) => return Answer::None,
                };
                let image = (count > 0).then_some(handles[0]);
                match imaged_decide::prepared(&message[..n]) {
                    Some((status, text)) => {
                        reason[..text.len()].copy_from_slice(text.as_bytes());
                        Answer::Given { status, reason: core::str::from_utf8(&reason[..text.len()]).unwrap_or(""), image }
                    }
                    None => {
                        close_all(image);
                        Answer::None
                    }
                }
            }
            fn close(&mut self, handle: Handle) {
                let _ = taaj::close(handle);
            }
        }
        // As posix_spawn names it: the file service's name, no leading
        // "/" (imaged writes one before it in its log).
        let path = self.program_path(name);
        let mut reason = [0u8; REASON_MAX];
        let start = decide(&mut Imaged { file: image, services: &self.services }, bytes, &path, &mut reason);
        let _ = taaj::memory_unmap(address);
        match start {
            Start::File => Ok(image),
            Start::Image(prepared) => {
                let _ = taaj::close(image);
                Ok(prepared)
            }
            Start::Refused(why) => {
                let _ = taaj::close(image);
                Err(alloc::format!("imaged refused it: {why}"))
            }
        }
    }

    /// The manifest's names for the program `name`, read into `image`
    /// (sealed by `program_image`), only if it is signed (K106,
    /// `taaj::signed`): an unsigned one gets none, said in the log and on
    /// the screen. A disk with no key trusted checks nothing, as before.
    /// The size is the file's, asked again: had the file changed since it
    /// was read, the size or the hash no longer matches the list, and the
    /// program is not signed - the check fails closed.
    ///
    /// And its door's permissions (`manifest_permits`): whether its
    /// windows may cover the screen (k125-lock-1) or ask the desk to open
    /// files (files-launch-1) - only as the system's own manifest, signed
    /// or with nothing checked, says - never a developer's list (K106),
    /// which names names only.
    fn signed_manifest(&self, name: &str, image: Handle) -> (Vec<(&'static str, &'static str)>, u8) {
        let path = self.program_path(name);
        let Some(files) = self.look.as_ref().or(self.files.as_ref()) else { return (Vec::new(), 0) };
        // Loaded again whenever anything it reads changed - /bin/signed,
        // the policy, a trusted key added or removed - or when that
        // cannot be told (no fingerprint): never an old answer kept.
        let print = taaj::signed::fingerprint(files, "");
        let mut cached = self.signed.borrow_mut();
        if print.is_none() || cached.as_ref().is_none_or(|(was, _)| Some(*was) != print) {
            *cached = Some((print.unwrap_or(0), taaj::signed::Trust::load(files, "")));
        }
        let Some((_, trust)) = cached.as_ref() else { return (Vec::new(), 0) };
        let size = files.size(&path).unwrap_or(0);
        // A package's program (J99, j99-system-1): in /system, given
        // what its package's manifest grants if its bytes are the ones
        // its package signed - asked first, and whatever the keys: never
        // `manifest(name)`, the system's own program of that name's.
        match taaj::signed::package(files, &path, image, size) {
            taaj::signed::Packaged::NotPackage => {}
            taaj::signed::Packaged::Signed(uses) => {
                println!("[shell] {name}: /{path}, signed by its package");
                // Never full screen by its manifest (k125-lock-1 met
                // j99-system-1 in stack-night-1): a package is not the
                // system, as a developer's list is not - the user's
                // Super+F still makes its window cover the screen.
                return (uses, 0);
            }
            // A publisher's app (publishers-1): its names, cut by this
            // session - outside a user's own, none that reaches the disk
            // (an administrator's and the machine's `files` is all of it).
            taaj::signed::Packaged::Published(uses, publisher) => {
                // Its windows only through a door of its own, marked a
                // third party's (no input method), outside a user's
                // session: init's shell makes one, no other shell can.
                // (`files` here is this shell's look channel: in every
                // session the same view as the files it gives - a user's
                // view, or the whole disk - so whose session it is reads
                // the same from either.)
                let given = taaj::signed::published_names(files, &uses, self.program_door_maker());
                let names: Vec<&str> = given.iter().map(|&(name, _)| name).collect();
                // `windows` here is asked for: the door is made after, and
                // if it cannot be, the program gets none (said then).
                println!("[shell] {name}: /{path}, signed by its package, published by {publisher}; given {}", if names.is_empty() { String::from("no names") } else { names.join(", ") });
                return (given, gui::protocol::PERMIT_THIRD_PARTY);
            }
            taaj::signed::Packaged::Unsigned(why) => {
                println!("[shell] {name} is not signed ({why}): started with no names from its manifest");
                tell!(self, "{name}: not signed ({why}): started with no names\n");
                return (Vec::new(), 0);
            }
        }
        // A program a user built (K106's rest, k106-dev-1): in a home's
        // bin, signed by that user's own list, and given its names only
        // in that user's session - whose it is, the file service's view
        // says (`session_user`), never anything this shell carries. An
        // administrator's session and the machine's are no user's
        // (`session_has` None). With no key trusted, nothing is checked.
        if !matches!(trust, taaj::signed::Trust::NoKeys) {
            let user = if self.session_has().is_some() { taaj::signed::session_user(files) } else { None };
            match taaj::signed::developer(files, "", &path, image, size, user.as_deref()) {
                taaj::signed::Developer::NotHome => {}
                // A user's own program's heap may be swapped too: its
                // pages count against it (swap-default-1).
                taaj::signed::Developer::Signed(uses) => {
                    let mut uses = servicefile::code_checked(uses, true, image_dynamic(image));
                    with_swap(&mut uses);
                    return (uses, 0);
                }
                taaj::signed::Developer::Unsigned(why) => {
                    println!("[shell] {name} is not signed ({why}): started with no names from its manifest");
                    tell!(self, "{name}: not signed ({why}): started with no names\n");
                    return (Vec::new(), 0);
                }
            }
        }
        match trust.check(&path, image, size) {
            // build-code (k261-cargo-2, second review): only to a program
            // a trusted key signed - never on a disk with no key - and,
            // to use, only to a dynamic one (servicefile::code_checked).
            // Full screen (k125-lock-1) as its manifest says, either way.
            taaj::signed::Answer::Signed => (servicefile::code_checked(manifest(name), true, image_dynamic(image)), manifest_permits(name)),
            taaj::signed::Answer::NotChecked => (servicefile::code_checked(manifest(name), false, false), manifest_permits(name)),
            taaj::signed::Answer::Unsigned(why) => {
                println!("[shell] {name} is not signed ({why}): started with no names from its manifest");
                tell!(self, "{name}: not signed ({why}): started with no names\n");
                (Vec::new(), 0)
            }
        }
    }

    /// Whether this shell makes programs their own doors to the display
    /// (k125-lock-1): init's, which has the display's session door and
    /// may GIVE - the log-in's names. Another shell (an administrator's
    /// session, a terminal's own) has neither: its programs share its
    /// `windows`.
    fn program_door_maker(&self) -> bool {
        self.services.list().is_ok_and(|names| names.iter().any(|name| name == "windows.sessions") && names.iter().any(|name| name == "windows"))
    }

    /// A program's own door to the display (k125-lock-1): a channel whose
    /// receiving end goes to the display with PROGRAM (its permission to
    /// cover the screen, `fullscreen`; to ask the desk to open files,
    /// `opens` - `manifest_permits`), on the session door only init's
    /// shell holds; the sending end, send-only, is the program's
    /// `windows`. None if the display could not be told.
    fn program_door(&self, permits: u8) -> Option<Handle> {
        let sessions = self.services.lookup("windows.sessions").ok()?;
        let Ok((theirs, ours)) = taaj::channel_create() else {
            let _ = taaj::close(sessions);
            return None;
        };
        let told = taaj::send(sessions, &[gui::protocol::PROGRAM, permits], &[theirs]);
        let _ = taaj::close(sessions);
        if told.is_err() {
            close_all([theirs, ours]);
            println!("[shell] the display was not told of a program's door: the shared windows channel");
            return None;
        }
        // Only to send on: the program never reads another's OPEN.
        let door = taaj::duplicate(ours, taaj::rights::SEND | taaj::rights::DUPLICATE | taaj::rights::TRANSFER).ok();
        let _ = taaj::close(ours);
        door
    }

    /// The file a program's name means, as a path from the root without
    /// the '/' in front ("" is the root): a name with a '/' in it is a
    /// path from here; a bare name is a file in the root, or else one in
    /// /bin - the two places libc's exec looks without a PATH (see
    /// `program_image`) - or else one in /system/bin, a package's (J99,
    /// j99-system-1). In that order (`complete::command_file`): the
    /// system's programs before a package's, so a package can add a
    /// command but never take one the system has. If none has it, the
    /// root's name, for the message.
    fn program_path(&self, name: &str) -> String {
        use lineedit::complete::{command_file, Found};
        if name.contains('/') {
            return path::resolve(&self.directory.borrow(), name);
        }
        let Some(files) = self.look.as_ref().or(self.files.as_ref()) else { return String::from(name) };
        command_file(name, |path| {
            // The root's: anything there of that name (its size asked,
            // as before); elsewhere only a file.
            if !path.contains('/') {
                return if files.size(path).is_ok() { Found::Other } else { Found::Nothing };
            }
            match files.stat(path) {
                Ok((Kind::File, _)) => Found::File,
                Ok(_) => Found::Other,
                Err(_) => Found::Nothing,
            }
        })
    }

    /// A copy of one of the shell's own handles, to give to a program:
    /// good for sending on, and for handing over - to init now, and by
    /// the program, copied, to a program it starts - nothing else.
    fn delegate(handle: Option<Handle>) -> Option<Handle> {
        use taaj::rights::{DUPLICATE, SEND, TRANSFER};
        taaj::duplicate(handle?, SEND | DUPLICATE | TRANSFER).ok()
    }

    /// The program's end of a channel for its output, and ours - if
    /// the line sent the output anywhere but the screen.
    fn output_end(&self) -> Result<(Output, Option<Handle>), Error> {
        // The screen said (`>&2`, j82-shell-1) is the screen too: given
        // as it, with no channel through the shell.
        if matches!(self.redirection.borrow().output, None | Some(Sink::Screen)) {
            return Ok((Output::Screen, None));
        }
        let (ours, theirs) = taaj::channel_create()?;
        Ok((Output::Channel(theirs), Some(ours)))
    }

    /// The program's end of a channel for its input, and what is to be
    /// sent down ours. It is given once: to the first program the line
    /// starts. If the line said where the input comes from, it is
    /// that; if not, it is the keyboard - except in the background,
    /// where there is no input at all: what is typed is for the shell
    /// and for the program in front.
    fn input_end(&self) -> Result<(Option<Handle>, Option<Feed>), Error> {
        let from = {
            let mut redirection = self.redirection.borrow_mut();
            match redirection.input.take() {
                Some(from) => from,
                None if redirection.background => return Ok((None, None)),
                None => Supply::Keyboard,
            }
        };
        let (ours, theirs) = taaj::channel_create()?;
        let feed =
            Feed {
                to: ours,
                from,
                offset: 0,
                message: [0; abi::MESSAGE_MAX as usize],
                length: 0,
                last: false,
                wanted: false,
                answers: input::asking::Answers::default(),
                answers_at: 0,
                answers_wait: 1,
                returns: lineedit::typed::GiveBack::default(),
            };
        Ok((Some(theirs), Some(feed)))
    }

    /// A program's standard error (j82-shell-1), where `errors` says,
    /// with its output going to `output` through `stdout`: None for the
    /// usual (the screen); a copy of its output's channel when both go
    /// to one place (`2>&1`, `> f 2>&1`) - one channel keeps their
    /// order; else a channel of its own, whose other end its job reads
    /// and adds to the file (`Pumped`).
    fn errors_end(&self, errors: &Place, output: &Place, stdout: &Output) -> Result<(Option<Handle>, Option<Pumped>), Error> {
        if errors == output {
            return match stdout {
                Output::Channel(channel) => Self::delegate(Some(*channel)).map(|copy| (Some(copy), None)).ok_or(Error::InvalidArgument),
                Output::Screen => Ok((None, None)),
            };
        }
        let sink = match errors {
            // A pipe is only ever the output's, and so equal to it.
            Place::Screen | Place::Pipe => return Ok((None, None)),
            Place::File(path) => Some(path.clone()),
            // Into the line's output, kept in memory (`commands` and
            // `redirected` make sure it is).
            Place::Memory => None,
        };
        let (ours, theirs) = taaj::channel_create()?;
        Ok((Some(theirs), Some(Pumped { channel: ours, sink, failed: None })))
    }

    /// Asks init to start `name`, then waits for it - a foreground job.
    /// A file of that name is read and sent along; otherwise, for `run`
    /// (`explicit`), init looks among the programs built into the kernel
    /// image.
    ///
    /// `run NAME` says how the program ended; a program run by its name
    /// alone is a command, and says nothing unless it failed.
    fn run_program(&self, name: &str, arguments: &[String], explicit: bool, grant: Grant, environment: &[String]) {
        // `wallpaper PATH` for a picture outside the public places: put
        // in the store here first, and `wallpaper` given the store's name.
        let stored: Vec<String>;
        let mut kept_wallpaper = None;
        let arguments = match self.wallpaper_into_store(name, arguments) {
            Stored::NotAsked => arguments,
            Stored::Into(kept) => {
                kept_wallpaper = Some(kept);
                stored = core::iter::once(String::from(kept)).chain(arguments[1..].iter().cloned()).collect();
                &stored
            }
            Stored::Failed => {
                self.failed.set(true);
                self.status.set(1);
                return;
            }
        };
        let image = match self.program_image(name) {
            Ok(None) if !explicit => {
                self.failed.set(true);
                self.status.set(127);
                return tell!(self, "unknown command: {name} (try help)\n");
            }
            Ok(image) => image,
            Err(why) => {
                self.failed.set(true);
                self.status.set(126);
                return tell!(self, "run: {name} {why}\n");
            }
        };
        // Standard output and input. With no redirection: the screen,
        // as the shell has it, and no input. With one: a new channel,
        // one end for the program and the other kept here, where
        // `wait_for` moves the bytes between it and the file.
        let (stdout, output, stdin, feed) = match (self.output_end(), self.input_end()) {
            (Ok((stdout, output)), Ok((stdin, feed))) => (stdout, output, stdin, feed),
            (output, input) => {
                tell!(self, "run: {name}: no channel for its output or input\n");
                // Whichever was made is let go of.
                let output = output.ok().into_iter().flat_map(|(theirs, ours)| match theirs {
                    Output::Channel(theirs) => [Some(theirs), ours],
                    Output::Screen => [None, ours],
                });
                let input = input.ok().into_iter().flat_map(|(theirs, feed)| [theirs, feed.map(|feed| feed.to)]);
                return close_all(output.chain(input).flatten().chain(image));
            }
        };
        let keyboard = matches!(&feed, Some(Feed { from: Supply::Keyboard, .. }));
        // Its standard error: where the line sends the errors (j82-shell-1).
        let (output_place, errors_place) = {
            let redirection = self.redirection.borrow();
            (Place::of(&redirection.output), Place::of(&redirection.errors))
        };
        let (stderr, pumped) = match self.errors_end(&errors_place, &output_place, &stdout) {
            Ok(ends) => ends,
            Err(_) => {
                tell!(self, "run: {name}: no channel for its errors\n");
                self.failed.set(true);
                let stdout = match stdout {
                    Output::Channel(theirs) => Some(theirs),
                    Output::Screen => None,
                };
                return close_all(output.into_iter().chain(feed.map(|feed| feed.to)).chain(stdout).chain(stdin).chain(image));
            }
        };
        let Some(process) = self.start_with_environment(name, arguments, image, grant, stdout, Stdin { channel: stdin, keyboard }, stderr, environment) else {
            self.failed.set(true);
            return close_all(output.into_iter().chain(feed.map(|feed| feed.to)).chain(pumped.map(|pumped| pumped.channel)));
        };
        let pumped: Vec<Pumped> = pumped.into_iter().collect();
        if self.redirection.borrow().background {
            return self.background(alloc::vec![String::from(name)], alloc::vec![process], output, feed, pumped);
        }
        let code = match self.wait_for(alloc::vec![String::from(name)], &[process], output, feed, pumped) {
            Ok(Waited::Stopped(signal)) => return self.stopped_status(signal),
            Ok(Waited::Ended(codes)) => Ok(codes[0]),
            Err(error) => Err(error),
        };
        if let (Ok(0), Some(kept)) = (code, kept_wallpaper) {
            self.forget_other_wallpaper(kept);
        }
        self.report(name, code, explicit);
        self.let_go(process);
    }

    /// `wallpaper PATH [FIT]` (desktop-basics-1 round 2b) where PATH is a
    /// picture outside the places a wallpaper is shown from
    /// (`gui::wallpaper::may_show`): the shell, which has this person's
    /// files to change anyway, copies it into the store, so `wallpaper` -
    /// which decodes, a parser's work - never holds a right to change a
    /// file. The bytes are copied as they are (only the first ones looked
    /// at, for the kind: `gui::wallpaper::store_file`) into a new file of
    /// a name of its own in /var/wallpaper, made exclusively - never one
    /// that is there already, a symbolic link put there among them; that
    /// copy is decoded by `wallpaper --check`, started to look only
    /// (`Grant::UsualLooking`); and only a copy that decodes is renamed
    /// over the store's picture. Anything else - another `wallpaper`
    /// line, a public picture, a path the setting could not hold - is
    /// `wallpaper`'s own business (NotAsked).
    fn wallpaper_into_store(&self, name: &str, arguments: &[String]) -> Stored {
        use gui::wallpaper::{may_show, read, Choice, Fit, DRAWN};
        let path = match arguments {
            [path] | [path, _] if name == "wallpaper" && !path.starts_with('-') && path != DRAWN => path,
            _ => return Stored::NotAsked,
        };
        if arguments.get(1).is_some_and(|word| Fit::read(word).is_none()) {
            return Stored::NotAsked;
        }
        // The source's path as long as it is (it never goes in the
        // setting: only the store's name does): a public picture is
        // `wallpaper`'s, kept where it is; anything else is copied.
        let absolute = path::display(&path::resolve(&self.directory.borrow(), path));
        if matches!(read(&absolute), Some(Choice::Picture(public)) if may_show(&public)) || absolute.chars().any(char::is_control) {
            return Stored::NotAsked;
        }
        let Some(files) = self.files.as_ref() else {
            tell!(self, "wallpaper: {path}: this shell cannot change files, so it cannot put the picture in the store\n");
            return Stored::Failed;
        };
        match self.store_wallpaper(files, &absolute) {
            Ok(kept) => {
                println!("[shell] wallpaper: {absolute} copied to {kept}, the store");
                Stored::Into(kept)
            }
            Err(why) => {
                println!("[shell] wallpaper: {absolute}: {why} - not kept");
                tell!(self, "wallpaper: {path}: {why} - not kept\n");
                Stored::Failed
            }
        }
    }

    /// Once `wallpaper` has kept `kept` (exit 0): the store's picture of
    /// the other kind, which the setting no longer names, removed. Not
    /// before - until then the setting may still name it.
    fn forget_other_wallpaper(&self, kept: &str) {
        let Some(files) = self.files.as_ref() else { return };
        for other in gui::wallpaper::STORE_FILES.iter().filter(|&&file| file != kept) {
            let _ = files.remove(other);
        }
    }

    /// The copy `wallpaper_into_store` makes: which store file now holds
    /// `absolute`'s picture, or why none does.
    fn store_wallpaper(&self, files: &Files, absolute: &str) -> Result<&'static str, String> {
        use gui::wallpaper::{store_file, FILE_MAX, STORE};
        let describe = |error: FileError| String::from(error.describe());
        let size = match files.stat(absolute) {
            Ok((Kind::Directory, _)) => return Err(String::from("it is a directory")),
            Ok((_, size)) if size > FILE_MAX => return Err(String::from("the file is too big (16 MB at most)")),
            Ok((_, size)) => size,
            Err(error) => return Err(describe(error)),
        };
        let from = files.open(absolute, taaj::files::open::READ).map_err(describe)?;
        let mut first = [0u8; 8];
        let got = from.read_at(0, &mut first).map_err(describe)?;
        let Some(kept) = store_file(&first[..got]) else { return Err(String::from("not a PNG or JPEG picture")) };
        // The store: plain directories (no symbolic link put there by
        // someone who may write /var), made if they are not there.
        let parent = &STORE[..STORE.rfind('/').unwrap_or(0)];
        for directory in [parent, STORE] {
            match files.lstat(directory) {
                Ok((Kind::Directory, _)) => {}
                Ok(_) => return Err(alloc::format!("{directory} is not a directory")),
                Err(_) => files.make_directory(directory).map_err(describe)?,
            }
        }
        // A name of its own, made only if nothing has it (EXCLUSIVE, the
        // last name not followed): no file nor link someone else put
        // there is ever written through.
        // Copies an earlier shell left (it ended between the copy and the
        // rename): only names of exactly that shape, files or links -
        // `remove` takes a link itself, never what it names - never a
        // directory.
        let mut stale = Vec::new();
        let _ = files.list(STORE, |entry, kind, _| {
            if matches!(kind, Kind::File | Kind::Symlink) && gui::wallpaper::is_store_copy(entry) {
                stale.push(alloc::format!("{STORE}/{entry}"));
            }
        });
        for old in stale {
            let _ = files.remove(&old);
        }
        let new = alloc::format!("{STORE}/{}", gui::wallpaper::store_copy_name(taaj::process_id(), taaj::ticks()));
        use taaj::files::open::{CREATE, EXCLUSIVE, NOFOLLOW, WRITE};
        let to = files.open(&new, WRITE | CREATE | EXCLUSIVE | NOFOLLOW).map_err(describe)?;
        let copied = (|| -> Result<(), String> {
            let mut piece = alloc::vec![0u8; 64 * 1024];
            let mut at = 0u64;
            while at < size {
                let n = from.read_at(at, &mut piece).map_err(describe)?;
                if n == 0 {
                    break;
                }
                to.write_at(at, &piece[..n]).map_err(describe)?;
                at += n as u64;
                if at > FILE_MAX {
                    return Err(String::from("the file grew too big"));
                }
            }
            drop(to);
            drop(from);
            // What was written is a plain file of those bytes.
            match files.lstat(&new) {
                Ok((Kind::File, written)) if written == at => {}
                _ => return Err(String::from("the copy in the store is not what was written")),
            }
            // Decoded by `wallpaper --check`, started to look only.
            let image = self.program_image("wallpaper").ok().flatten().ok_or_else(|| String::from("there is no wallpaper program"))?;
            let process = self
                .start("wallpaper", &[String::from("--check"), new.clone()], Some(image), Grant::Checking, Output::Screen, Stdin { channel: None, keyboard: false })
                .ok_or_else(|| String::from("wallpaper --check could not be started"))?;
            let code = taaj::wait_any(&[process]).map_or(-1, |(_, code)| code);
            let _ = taaj::close(process);
            if code != 0 {
                return Err(String::from("not a picture it can show"));
            }
            // Still the plain file of those bytes that was checked, just
            // before it is renamed: nothing put in its place meanwhile.
            match files.lstat(&new) {
                Ok((Kind::File, now)) if now == at => {}
                _ => return Err(String::from("the copy in the store changed while it was checked")),
            }
            files.rename(&new, kept).map_err(describe)
        })();
        if let Err(why) = copied {
            let _ = files.remove(&new);
            return Err(why);
        }
        // The other kind's picture stays until `wallpaper` has kept this
        // one (`run_program`, `forget_other_wallpaper`): the setting may
        // still name it.
        Ok(kept)
    }

    /// Says how a program ended, if that needs saying. It is the
    /// shell's to say, and not part of what the program printed: it
    /// goes to the user even when the output goes to a file.
    fn report(&self, name: &str, code: Result<i64, Error>, explicit: bool) {
        let status = status_of(code);
        if status != 0 {
            self.failed.set(true);
            self.status.set(status);
        }
        match code {
            Ok(abi::KILLED) => tell!(self, "{name} was killed by the kernel (it broke a rule)\n"),
            Ok(abi::STOPPED) => tell!(self, "{name} was stopped\n"),
            // Ctrl+C: stopped, as far as the person who pressed it knows.
            Ok(code) if abi::signal::of_exit_code(code) == Some(abi::signal::SIGINT) => tell!(self, "{name} was stopped\n"),
            Ok(code) if let Some(signal) = abi::signal::of_exit_code(code) => {
                tell!(self, "{name} was ended by signal {signal} ({})\n", abi::signal::name(signal))
            }
            // Its reader went away and it stopped writing: in `yes |
            // given` that is how things are meant to end.
            Ok(abi::NO_READER) => {}
            Ok(0) if !explicit => {}
            Ok(code) => tell!(self, "{name} exited with code {code}\n"),
            Err(error) => tell!(self, "lost track of {name}: {error:?}\n"),
        }
    }

    /// The names this shell has, if it is a user's session; None if not.
    /// The names a shell of an extra terminal - and an administrator's
    /// session (K279, k279-chooser-1: there with its own door as
    /// `windows`) - is given: every name this shell has but its keys and
    /// its screen, whose own come as its standard input and output
    /// (K?-more-terminals).
    fn shell_names(&self) -> Vec<String> {
        let mut listed = self.services.list().unwrap_or_default();
        // Nor files.unlock (K109): the log-in's alone - an administrator's
        // session keeps users' slots (files.slots), but never unlocks.
        // Nor windows.sessions (K279, k279-door-1): the display's session
        // door is the log-in's alone too - registering sessions is not an
        // administrator's program's business.
        listed.retain(|name| name != "keys" && name != "display" && name != "files.unlock" && name != "windows.sessions");
        listed
    }

    fn session_has(&self) -> core::cell::Ref<'_, Option<Vec<String>>> {
        if self.session.borrow().is_none() {
            let names = self.services.list().unwrap_or_default();
            let session = (!names.iter().any(|name| name == "init.services")).then_some(names);
            *self.session.borrow_mut() = Some(session);
        }
        core::cell::Ref::map(self.session.borrow(), |known| known.as_ref().expect("asked just now"))
    }

    /// Asks init to start `name`, and returns the new process - not
    /// waiting for it. `image` is the program, read from its file; with
    /// none, init looks among the programs built into the kernel image.
    /// The program gets `arguments`, `stdout` and `stdin` - and the
    /// files only if it is one of the listed programs, or the user said
    /// so (`grant`): a program gets what it needs, not what the shell
    /// happens to hold. A program that gets the files is also told the
    /// current directory; one that does not has no use for it.
    ///
    /// The image and the two channel ends are given away here whatever
    /// happens: if the program cannot be started, this says why and
    /// closes them.
    fn start(&self, name: &str, arguments: &[String], image: Option<Handle>, grant: Grant, stdout: Output, stdin: Stdin) -> Option<Handle> {
        self.start_with_environment(name, arguments, image, grant, stdout, stdin, None, &[])
    }

    /// `start`, the program given `environment` too - `NAME=value` words
    /// (shell-env-1): a command's exported and own variables. None is
    /// no environment, as `start` gives (a terminal, a pane's shell).
    /// And `errors`: its standard error, if a redirection gave it one
    /// (j82-shell-1: `2> FILE`, `2>&1`) - None for the usual, below.
    /// Given away here too, as the channel ends are.
    #[allow(clippy::too_many_arguments)] // `start`'s, and the two more it is for
    fn start_with_environment(
        &self,
        name: &str,
        arguments: &[String],
        image: Option<Handle>,
        grant: Grant,
        stdout: Output,
        stdin: Stdin,
        errors: Option<Handle>,
        environment: &[String],
    ) -> Option<Handle> {
        let Stdin { channel: stdin, keyboard } = stdin;
        let on_screen = matches!(stdout, Output::Screen);
        // Standard error given by a redirection is never the screen (that
        // is given as None): a file's or a pipe's, which the program must
        // write as a stream - waited for, never dropped (j82-shell-1).
        let errors_elsewhere = errors.is_some();
        // Standard error is this shell's screen - except for a program
        // that gets a screen of its own: a pane's or another terminal's
        // shell writes its complaints to its own screen, and a terminal
        // has none to write (it logs). Given ours, it held our screen's
        // channel open after we ended, so `exit` in a pane whose shell
        // had opened other panes never closed it (term-5, term-4's bug 4).
        let stderr = match (&grant, &stdout) {
            _ if errors.is_some() => errors,
            (Grant::Shell | Grant::Given, Output::Channel(own)) => Self::delegate(Some(*own)),
            (Grant::Terminal, _) => None,
            _ => Self::delegate(self.screen),
        };
        let stdout = match stdout {
            Output::Screen => Self::delegate(self.screen),
            Output::Channel(handle) => Some(handle),
        };
        // The arguments as they travel: each followed by a zero byte,
        // so the program gets them divided as they are here.
        let mut encoded = [0u8; 2 * LINE_MAX];
        let Some(length) = abi::arguments::encode(arguments.iter().map(String::as_str), &mut encoded) else {
            close_all([image, stdout, stdin, stderr].into_iter().flatten());
            tell!(self, "run: {name}: the arguments are too long\n");
            return None;
        };
        // Its environment, if it has one (shell-env-1): after the
        // arguments, as `abi::init::pack` lays them out and
        // `taaj::start::start_with_environment` sends them; init passes it
        // on, and libc's start makes it `environ`.
        let mut packed = Vec::new();
        let arguments = if environment.is_empty() {
            &encoded[..length]
        } else {
            let mut words = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
            packed.resize(abi::MESSAGE_MAX as usize, 0);
            let packed_length = abi::arguments::encode(environment.iter().map(String::as_str), &mut words)
                .and_then(|words_length| abi::init::pack(&encoded[..length], &words[..words_length], &mut packed));
            let Some(packed_length) = packed_length else {
                close_all([image, stdout, stdin, stderr].into_iter().flatten());
                tell!(self, "run: {name}: the arguments and the environment are too long\n");
                return None;
            };
            &packed[..packed_length]
        };
        // The program's services: the names that will exist for it,
        // and what each means here. Every program that uses files asks
        // for "files"; what it gets by that name is decided by its
        // manifest (K105) - the channel that can change them, or the one
        // that can only read. (A manifest is for a program from a file:
        // "ls" built into the kernel image would be another program of
        // the same name.)
        // Only for a program that is signed (K106): one whose image is
        // not as the signed list says runs with no names but its own.
        // Looked at only when the manifest decides (Grant::Usual): a
        // program started `with files`, `with programs` or `with
        // readonly` gets that grant's names whatever its manifest says,
        // and checking its signature then hashed the whole file for
        // nothing - 89 MB for clang in /bin at every `with files clang`
        // (clang-manifest-1) - and said "started with no names" of a
        // program started with names.
        // A publisher's app (publishers-1) is never started `with files`,
        // `with programs` or `with readonly`: those give the disk whole
        // outside a user's session, and an app's own instructions could
        // ask for it. Its package's mark in /system's GRANTS says whose it
        // is - read, not hashed: the mark is the service's, not the file's.
        if matches!(grant, Grant::Files | Grant::Programs | Grant::ReadOnly) {
            let look = self.look.as_ref().or(self.files.as_ref());
            let path = self.program_path(name);
            let published = look.and_then(|files| taaj::signed::grants_of(files, &path));
            // No GRANTS at all is a system package's manifest too long to
            // carry (a publisher's always fits, with its mark): started
            // as before (the second code review).
            let too_long = || look.is_some_and(|files| matches!(files.read_attribute(&alloc::format!("/{}", path.trim_start_matches('/')), pkg::packaged::GRANTS), Err(FileError::Refused(fileserver::protocol::Status::NoAttribute))));
            let refused = match &published {
                Some(Ok((_, text))) => pkg::publishers::published_by(text).map(|(publisher, _)| alloc::format!("published by {publisher} - a publisher's app is started with its own names")),
                // /system cannot say whose it is now (a publisher's key
                // ended a moment ago?): not given the disk on a guess.
                Some(Err(_)) if too_long() => None,
                Some(Err(why)) => Some(alloc::format!("{why}")),
                None => None,
            };
            if let Some(why) = refused {
                close_all([image, stdout, stdin, stderr].into_iter().flatten());
                tell!(self, "run: {name}: {why}: never `with files`, `with programs` or `with readonly`\n");
                return None;
            }
        }
        let (from_manifest, permits) = match image {
            Some(image) if matches!(grant, Grant::Usual | Grant::UsualLooking | Grant::Checking) => self.signed_manifest(name, image),
            _ => (Vec::new(), 0),
        };
        let looking: Vec<(&str, &str)> = match grant {
            Grant::UsualLooking => servicefile::looking_only(&from_manifest),
            Grant::Checking => servicefile::checking_only(&from_manifest),
            _ => Vec::new(),
        };
        // An extra terminal's shell gets every name this one has but the
        // keys and the screen: its own come as its standard input and
        // output (K?-more-terminals).
        let listed = if matches!(grant, Grant::Shell) { self.shell_names() } else { Vec::new() };
        let shell_names: Vec<(&str, &str)> = listed.iter().map(|name| (name.as_str(), name.as_str())).collect();
        let names: &[(&str, &str)] = match grant {
            Grant::Terminal => &[("windows", "windows")],
            Grant::Shell => &shell_names,
            Grant::Given => &[],
            // With the files, /tmp (J64): to change if the files may be
            // changed, to read if not; and /dev (J65) and /proc (J66),
            // which are the same for both - writing to /dev/null changes
            // nothing, and nothing in /proc can be written. And /system
            // (J99, libc-dev-1), the packages in use, which nobody can
            // change: a compiler given the files finds the C library's
            // headers, libc.a and libc.so there (the libc and libc-dev
            // packages), as clang's driver looks for them.
            // Each with "swap", for its heap (swap-default-1).
            Grant::Files => &[("files", "files"), ("tmp", "tmp"), ("dev", "dev"), ("proc", "proc"), ("packages", "packages"), servicefile::SWAP_NAME],
            Grant::Programs => &[("files", "files"), ("tmp", "tmp"), ("dev", "dev"), ("proc", "proc"), ("packages", "packages"), ("init", "init"), ("imaged", "imaged"), servicefile::SWAP_NAME],
            Grant::ReadOnly => &[("files", "files.look"), ("tmp", "tmp.look"), ("dev", "dev"), ("proc", "proc"), ("packages", "packages"), servicefile::SWAP_NAME],
            // A program run by name, from the disk: what its manifest says.
            Grant::Usual => &from_manifest,
            Grant::UsualLooking | Grant::Checking => &looking,
        };
        // Who may start programs (has "init") may ask for their images
        // too (K216): libc's posix_spawn asks imaged for a dynamic one.
        let with_imaged: Vec<(&str, &str)>;
        let names = if names.contains(&("init", "init")) && !names.iter().any(|&(given, _)| given == "imaged") {
            with_imaged = names.iter().copied().chain([("imaged", "imaged")]).collect();
            &with_imaged[..]
        } else {
            names
        };
        // build-code is never a name (k261-cargo-2, the second review's
        // design). A program whose manifest says `uses build-code` - rustc,
        // signed and dynamic (servicefile::code_checked) - is asked of init
        // on `carried.build-code`'s channel with CARRY_CODE, its file sent
        // rather than an image: init checks that file itself, and hands
        // build-code as a startup handle if it may.
        let code = (servicefile::BUILD_CODE_NAME, servicefile::BUILD_CODE_NAME);
        let carry = grant == Grant::Usual && names.contains(&code);
        let without_code: Vec<(&str, &str)>;
        let names = if names.iter().any(|&(given, _)| given == code.0) {
            without_code = names.iter().copied().filter(|&(given, _)| given != code.0).collect();
            &without_code[..]
        } else {
            names
        };
        // In a user's session (K108, users-3) a program is given what it
        // asks for that the session has: its manifest's "proc" or "mnt",
        // which a user is not given, are left out - the program then has
        // no /proc, as any program without that name - not the whole
        // start refused (users64-test's fourth run: every ls and cat).
        let session_names: Vec<(&str, &str)>;
        let has = self.session_has();
        // build-code asked for only by a shell that holds carried.build-code
        // - this one, or a session given it (USER_NAMES); a remote
        // session (logind's REMOTE_NAMES) is not: rustc then starts as any
        // dynamic program, without build-code, instead of not at all.
        let carry = carry && has.as_ref().is_none_or(|has| has.iter().any(|name| name == imaged_decide::CARRIED_CODE));
        let names = match &*has {
            Some(has) => {
                session_names = names.iter().copied().filter(|&(_, old)| has.iter().any(|name| name == old)).collect();
                &session_names[..]
            }
            None => names,
        };
        // The registry makes a channel on which only those names exist,
        // and the program gets it. With no names there is nothing to
        // ask for, and no channel. A user's session has its channel made
        // already (Give).
        let services = match names {
            _ if grant == Grant::Given => self.given.take(),
            [] => None,
            // "swap" (swap-default-1) is given only if this shell has it:
            // one started before swapd was (a terminal's, from `list`),
            // or on a machine without it, has not - and a program is
            // never refused for its heap's sake: asked again without it.
            // With "swap" alone left out, nothing: no channel, as for a
            // program given no names.
            // A program that opens windows, started by init's shell - the
            // one shell that may GIVE - gets a door of its own to the
            // display (K125, k125-lock-1): its windows counted against
            // its own limit, and whether it may cover the screen told
            // with it, from its manifest. Not made (no display, the
            // display's table full): the shared `windows`, as before.
            names if names.contains(&("windows", "windows")) && matches!(grant, Grant::Usual | Grant::UsualLooking) && self.program_door_maker() => {
                let others: Vec<(&str, &str)> = names.iter().copied().filter(|&given| given != ("windows", "windows")).collect();
                let given = |names: &[(&str, &str)]| match self.program_door(permits) {
                    Some(door) => self.services.give(&label(name), &[("windows", door)], names),
                    // A third party's app (publishers-1) never gets the
                    // shared channel, which is unmarked: no windows.
                    None if permits & gui::protocol::PERMIT_THIRD_PARTY != 0 => {
                        println!("[shell] {name}: no door of its own could be made: no windows");
                        self.services.narrow(&label(name), names)
                    }
                    None => self.services.narrow(&label(name), &[names, &[("windows", "windows")]].concat()),
                };
                match given(&others).or_else(|error| {
                    // Without "swap", as below.
                    let without: Vec<(&str, &str)> = others.iter().copied().filter(|&given| given != servicefile::SWAP_NAME).collect();
                    if without.len() == others.len() {
                        return Err(error);
                    }
                    given(&without)
                }) {
                    Ok(channel) => Some(channel),
                    Err(error) => {
                        close_all([image, stdout, stdin].into_iter().flatten());
                        tell!(self, "run: {name}: it cannot be given its services: {}\n", error.describe());
                        return None;
                    }
                }
            }
            names => match self.services.narrow(&label(name), names).map(Some).or_else(|error| {
                let without: Vec<(&str, &str)> = names.iter().copied().filter(|&given| given != servicefile::SWAP_NAME).collect();
                match without.len() {
                    0 => Ok(None),
                    n if n == names.len() => Err(error),
                    _ => self.services.narrow(&label(name), &without).map(Some),
                }
            }) {
                Ok(channel) => channel,
                Err(error) => {
                    close_all([image, stdout, stdin, stderr].into_iter().flatten());
                    tell!(self, "run: {name}: it cannot be given its services: {}\n", error.describe());
                    return None;
                }
            },
        };
        // Where init answers: a channel of this request's own
        // (abi::init::REPLY), not the request channel. Its other end is
        // shared by every program given "init": `with programs askoff`
        // read there beside this shell, met this shell's answer, gave up,
        // and its own came when it had gone. This shell took that for the
        // next command's, and was one answer behind from there on: it
        // waited for the command before, for ever when that one slept
        // (intremap64-test, night-c1).
        let (answer, theirs) = match taaj::channel_create() {
            Ok(pair) => pair,
            Err(error) => {
                close_all([image, stdout, services, stdin, stderr].into_iter().flatten());
                tell!(self, "run: {name}: no channel for init's answer: {error:?}\n");
                return None;
            }
        };
        // The five below, the descriptors', the group and the answer's.
        let mut handles = [0u64; 8];
        let mut count = 0;
        // SCREEN brings no handle: it says what the output is.
        // SHELL: init's log says who asked.
        let mut flags = abi::init::SHELL | if on_screen && stdout.is_some() { abi::startup::SCREEN as u16 } else { 0 };
        // Nor does KEYBOARD: it says what the input is - one that
        // sends nothing until the program asks.
        if keyboard && stdin.is_some() {
            flags |= abi::startup::KEYBOARD as u16;
        }
        if errors_elsewhere && stderr.is_some() {
            flags |= abi::startup::ERROR_ELSEWHERE as u16;
        }
        if carry {
            flags |= abi::init::CARRY_CODE;
        }
        // A program linked against shared libraries is started from the
        // image imaged prepares, as posix_spawn starts one
        // (k261-macros-2); a static one asks nothing.
        let image = match image.map(|image| if carry { Ok(image) } else { self.prepared(name, image) }) {
            Some(Err(why)) => {
                close_all([stdout, services, stdin, stderr].into_iter().flatten());
                tell!(self, "run: {name}: {why}\n");
                return None;
            }
            Some(Ok(image)) => Some(image),
            None => None,
        };
        // In the order of the flags' bits, which is the order init
        // expects the handles in.
        let offered = [
            (0, image),
            (abi::startup::STDOUT, stdout),
            (abi::startup::SERVICES, services),
            (abi::startup::STDIN, stdin),
            // Standard error is the screen, wherever the output goes:
            // a complaint is for whoever is watching, not for the file
            // or the next program - unless the line said (`2> FILE`,
            // `2>&1`: `errors`).
            (abi::startup::STDERR, stderr),
        ];
        for (flag, handle) in offered {
            if let Some(handle) = handle {
                handles[count] = handle;
                count += 1;
                flags |= flag as u16;
            }
        }
        // The umask (J122), if it is not the 022 a program starts with
        // anyway: in a channel of descriptors (abi::descriptors::MASK),
        // as libc's posix_spawn hands it down - the only entry, the
        // shell hands down no descriptors - after the flags' handles,
        // before the group's (abi::init::DESCRIPTORS).
        let mut descriptors = false;
        if let Some(channel) = mask_channel(self.umask.get()) {
            handles[count] = channel;
            count += 1;
            descriptors = true;
        }
        // The job's group (K100, startup::GROUP in the request's
        // flags): a copy for each program, after the flags' handles -
        // without KILL, so that no program sets its job's word at the
        // terminal or signals its job (k45-2). Without one, init gives
        // the program a group of its own. Not for a terminal or the
        // shell of a terminal of its own (k45-2): they are no job of
        // this terminal's, and the job's word (K45's SIGTTOU), which
        // every program inside its group reads, would stop that shell's
        // prompt in its own window.
        let job_group = self.job_group.get().filter(|_| !matches!(grant, Grant::Terminal | Grant::Shell));
        if let Some(copy) = job_group.and_then(|group| taaj::duplicate(group, taaj::rights::DUPLICATE | taaj::rights::TRANSFER).ok()) {
            handles[count] = copy;
            count += 1;
            flags |= abi::startup::GROUP as u16;
        }
        handles[count] = theirs; // the answer's, always last
        count += 1;
        let handles = &handles[..count];
        // A copy: the borrow of the directory must not last while the
        // program runs.
        let directory = if names.is_empty() && grant != Grant::Given { String::new() } else { self.directory.borrow().clone() };
        // The program's file, which it is told (as Linux's programs read
        // /proc/self/exe): clang finds its headers from it. A program
        // built into the kernel image has none.
        let file = if image.is_some() { alloc::format!("/{}", self.program_path(name)) } else { String::new() };
        let request = abi::init::Run {
            // The programs it runs may write the kernel's log too (K111):
            // the window programs say what they do there.
            kind: (if image.is_some() { abi::init::IMAGE } else { abi::init::BUILT_IN })
                | abi::init::LOG
                | abi::init::REPLY
                | if environment.is_empty() { 0 } else { abi::init::ENVIRONMENT }
                | if descriptors { abi::init::DESCRIPTORS } else { 0 },
            flags,
            name,
            directory: &directory,
            file: &file,
            arguments,
        };
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        // Too long to send - the arguments and an environment together,
        // with the name and the directory (shell-env-1) - is said as
        // that, not as init out of reach.
        let Some(length) = request.encode(&mut message) else {
            close_all(handles.iter().copied().chain([answer])); // not sent: still ours
            tell!(self, "run: {name}: the arguments and the environment are too long\n");
            return None;
        };
        // build-code asked for: on carried.build-code's channel, looked
        // up for this start (the shell holds the name; a user's session
        // too, USER_NAMES). Not there: not started.
        let carried = match carry {
            true => match self.services.lookup(imaged_decide::CARRIED_CODE) {
                Ok(channel) => Some(channel),
                Err(error) => {
                    close_all(handles.iter().copied().chain([answer]));
                    tell!(self, "run: {name}: build-code cannot be asked for: {}\n", error.describe());
                    return None;
                }
            },
            false => None,
        };
        // Busy (abi::init::BUSY, k261-cargo-2's third review): init could
        // not check one more start for build-code now, and handed the
        // handles back but the answer's channel - asked again a little
        // later with them, as libc's posix_spawn does, then not started.
        let mut handles = handles.to_vec();
        let mut answer = answer;
        let mut busy = 0;
        let mut reply = [0u8; 64];
        let mut handle = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        let answered = loop {
            let sent = match carried.or(self.init) {
                Some(init) => taaj::send(init, &message[..length], &handles),
                None => Err(Error::InvalidArgument),
            };
            if sent.is_err() {
                close_all(handles.iter().copied().chain([answer]).chain(carried)); // not sent: still ours
                self.tell(b"cannot reach init: cannot run programs\n");
                return None;
            }
            // An init that ends with the request in hand closes its end:
            // an error here, not a wait for ever.
            let answered = taaj::receive(answer, &mut reply, &mut handle);
            let _ = taaj::close(answer);
            match answered {
                Ok((n, count)) if carried.is_some() && &reply[..n] == abi::init::BUSY && count + 1 == handles.len() => {
                    busy += 1;
                    // As libc's posix_spawn: again after a drawn wait, some
                    // 2 to 3 s in all - then nothing started, and said.
                    match imaged_decide::after_busy(busy, taaj::monotonic_ns() ^ taaj::process_id()) {
                        imaged_decide::AfterBusy::Again(ticks) => taaj::sleep(ticks),
                        imaged_decide::AfterBusy::Without(_) => {
                            close_all(handle[..count].iter().copied().chain(carried));
                            tell!(self, "run: {name}: init is checking as many rustc starts for build-code as it can; try again\n");
                            return None;
                        }
                    }
                    let Ok((ours, theirs)) = taaj::channel_create() else {
                        close_all(handle[..count].iter().copied().chain(carried));
                        self.tell(b"cannot reach init: cannot run programs\n");
                        return None;
                    };
                    answer = ours;
                    handles.clear();
                    handles.extend_from_slice(&handle[..count]);
                    handles.push(theirs);
                }
                answered => break answered,
            }
        };
        if let Some(channel) = carried {
            let _ = taaj::close(channel);
        }
        match answered {
            Ok((2, 1)) if &reply[..2] == b"ok" => {
                // SIGCHLD when it ends (shell-7, `trap CMD CHLD`), as libc
                // asks for its children. Not caught, the kernel drops it
                // (it is ignored by default): one call a program.
                let _ = taaj::process_notify(handle[0], abi::signal::SIGCHLD);
                Some(handle[0])
            }
            Ok((n, count)) => {
                close_all(handle[..count].iter().copied());
                self.tell(&reply[..n]);
                self.tell(b"\n");
                None
            }
            Err(error) => {
                tell!(self, "no answer from init: {error:?}\n");
                None
            }
        }
    }
}

impl Shell {
    /// Lets go of a program's handle once the shell is done with it: if
    /// it has ended, what it used is counted to the children's time
    /// first (J122, `times`) - read from the handle, all of it now. One
    /// killed and not yet ended, whose time is not all there, is not
    /// counted; nor anything a kernel from before cannot say.
    fn let_go(&self, process: Handle) {
        if let Ok(Some(_)) = taaj::poll(&[process]) {
            let used = taaj::process_cpu_ns_of(process).unwrap_or(0);
            self.children_ns.set(self.children_ns.get().saturating_add(used));
        }
        let _ = taaj::close(process);
    }

    /// Waits for the foreground programs to end - one, or the several
    /// of a pipeline - and returns their exit codes, in their order.
    /// They become the foreground job, and `attend` does the rest:
    /// Ctrl+C stops them, other keys are kept, and their output and
    /// input - if the line redirected them - are moved while they run.
    /// The process handles stay the caller's - unless the job is
    /// stopped (Ctrl+Z, K45): it is then a background job, which keeps
    /// them, and its stop has been told. `names` are the programs',
    /// for how they end.
    fn wait_for(&self, names: Vec<String>, processes: &[Handle], output: Option<Handle>, feed: Option<Feed>, errors: Vec<Pumped>) -> Result<Waited, Error> {
        // The line, for `jobs` and `fg` if it is stopped.
        let text = self.redirection.borrow().text.clone();
        self.jobs.borrow_mut().push(Job::new(0, text, names, processes.to_vec(), output, None, feed, errors, self.job_group_copy()));
        let attended = self.attend(Until::Foreground, &mut [0u8; PIECE_MAX]);
        // The terminal as it was, whatever the programs asked of it (a
        // raw mode, no echo): the shell's next line is typed as usual -
        // as a Unix shell puts the terminal back (K?-line-discipline).
        self.set_mode(abi::display::MODE_DEFAULT);
        match attended {
            Ok(Attended::Ended(codes)) => Ok(Waited::Ended(codes)),
            Ok(Attended::Stopped(signal)) => Ok(Waited::Stopped(signal)),
            result => {
                // The wait itself failed: the job is given up.
                let mut jobs = self.jobs.borrow_mut();
                if let Some(at) = jobs.iter().position(|job| job.number == 0) {
                    close_all(jobs.remove(at).channels());
                }
                Err(result.err().unwrap_or(Error::InvalidArgument))
            }
        }
    }

    /// The shell's own copy of the line's job group, for its Job
    /// (k45-2): with KILL - the word at the terminal set and the job
    /// continued through it after the line's own handle is closed.
    fn job_group_copy(&self) -> Option<JobGroup> {
        let group = self.job_group.get()?;
        let rights = taaj::rights::DUPLICATE | taaj::rights::TRANSFER | taaj::rights::KILL;
        taaj::duplicate(group, rights).ok().map(JobGroup)
    }

    /// Makes what was just started a background job: says its number,
    /// and does not wait. From here on `attend` looks after it, and
    /// the job owns the process handles.
    fn background(&self, names: Vec<String>, processes: Vec<Handle>, output: Option<Handle>, feed: Option<Feed>, errors: Vec<Pumped>) {
        let (text, sink) = {
            let redirection = self.redirection.borrow();
            let sink = match &redirection.output {
                Some(Sink::File(path)) => Some(path.clone()),
                _ => None,
            };
            (redirection.text.clone(), sink)
        };
        let mut jobs = self.jobs.borrow_mut();
        // One more than the highest in use: a number is not given to
        // another job while the user may still be thinking of the old.
        let number = jobs.iter().map(|job| job.number).max().unwrap_or(0) + 1;
        tell!(self, "[{number}] {text}\n");
        jobs.push(Job::new(number, text, names, processes, output, sink, feed, errors, self.job_group_copy()));
    }

    /// The foreground job (`jobs[at]`) has stopped (K45): it becomes a
    /// background job, stopped, with the next number - so the current
    /// job, `+` - and the user is told `[N]+ stopped  LINE`. Its output
    /// goes on to its file (`sink`), as a background job's does; to the
    /// screen it goes straight, as before.
    ///
    /// Not inside `$(...)` or before a `|`: there the output is kept in
    /// memory for what reads it next, which the line is still waiting
    /// to run - as `&` refuses it, this continues the job at once and
    /// says why (None: the wait goes on).
    fn stop_foreground(&self, jobs: &mut [Job], at: usize) -> Option<u64> {
        let redirection = self.redirection.borrow();
        if matches!(redirection.output, Some(Sink::Memory)) {
            drop(redirection);
            jobs[at].resume();
            println!("[shell] ctrl+z: continued at once - its output is kept for the next command");
            self.tell(b"Ctrl+Z: a command inside $(...) or before a | cannot be stopped - it goes on; Ctrl+C ends it\n");
            return None;
        }
        let sink = match &redirection.output {
            Some(Sink::File(path)) => Some(path.clone()),
            _ => None,
        };
        drop(redirection);
        let number = jobs.iter().map(|job| job.number).max().unwrap_or(0) + 1;
        let job = &mut jobs[at];
        job.number = number;
        if job.sink.is_none() {
            job.sink = sink;
        }
        if job.text.is_empty() {
            job.text = job.names.join(" | ");
        }
        job.told_stopped = true;
        // Behind now (K45's SIGTTOU): continued from elsewhere, or by `bg`,
        // it is a background job's write that `stty tostop` stops.
        job.tell_place(self.tostop.get());
        let signal = job.stop_signal();
        println!("[shell] job {number} stopped by {} (K45), in the background", abi::signal::name(signal));
        tell!(self, "[{number}]+ stopped  {}\n", job.text);
        Some(signal)
    }

    /// A command stopped by Ctrl+Z: its status, as a Unix shell's (128
    /// and the signal: 148 for SIGTSTP), and so a failure for `&&`.
    fn stopped_status(&self, signal: u64) {
        self.failed.set(true);
        self.status.set(128 + (signal as i32 & 0x7f));
    }

    /// The shell's one place of waiting. It looks after every job -
    /// noting programs that end, adding output to files, sending input
    /// - until what the caller is waiting for happens:
    ///
    ///   - `Foreground`: the foreground job being over. Ctrl+C asks
    ///     the kernel to end its programs, and the wait goes on until
    ///     they have ended; any other key is kept for later.
    ///   - `Key`: a key being typed, which is put in `input`.
    ///   - `Jobs`: every background job being over, or stopped (a
    ///     stopped job would never end: `wait` would wait for ever).
    ///     Ctrl+C ends the wait - not the jobs; any other key is kept
    ///     for later.
    ///
    /// For `Foreground`, Ctrl+Z sends the job SIGTSTP, and once the
    /// kernel says every program of it still there has stopped (K45),
    /// the job is made a background job, stopped, and the wait is over
    /// (`Attended::Stopped`).
    ///
    /// The shell is the far end of every redirected output and input,
    /// so this must keep running for as long as programs do - a
    /// program whose output nobody takes waits for ever with a full
    /// channel. That is why there is one loop and not two: a
    /// background job must be served while a foreground one runs, and
    /// while the shell is idle at its prompt.
    fn attend(&self, until: Until, input: &mut [u8; PIECE_MAX]) -> Result<Attended, Error> {
        #[derive(Clone, Copy)]
        enum Source {
            Keys,
            /// This job (by its place in the list), this program of it.
            Process(usize, usize),
            /// This job's output channel.
            Output(usize),
            /// This job's errors channel (`Job::errors`), by its place.
            Errors(usize, usize),
            /// This job's input channel, when its input is the
            /// keyboard: where the program says it wants a line.
            Asking(usize),
            /// The root or /bin changed (shell-13, 15): the commands known
            /// listed again.
            Bin,
        }
        let mut keys = Some(self.keys);
        // When the foreground job was told of an untrapped SIGTERM
        // (stop-2): once; CHILD_GRACE later, what is left of it is killed.
        let mut foreground_termed: Option<u64> = None;
        let mut foreground_killed = false;
        loop {
            // At the prompt, a signal ends the wait (stop-2): an untrapped
            // SIGTERM ends the shell, a trapped signal's trap runs - the
            // shell's main loop does both. Waiting for a job, an untrapped
            // SIGTERM goes on to the foreground job, and `wait` ends.
            if until == Until::Key && (signals::ending() || signals::trap_pending()) {
                return Err(Error::Interrupted);
            }
            if signals::ending() {
                if until == Until::Jobs {
                    return Ok(Attended::Ended(Vec::new()));
                }
                match foreground_termed {
                    None => {
                        foreground_termed = Some(taaj::ticks());
                        let told = self.signal_jobs(&self.jobs.borrow(), true, abi::signal::SIGTERM);
                        println!("[shell] SIGTERM: to the foreground job too ({told} programs)");
                    }
                    Some(at) if !foreground_killed && taaj::ticks() >= at + CHILD_GRACE => {
                        foreground_killed = true;
                        let killed = self.signal_jobs(&self.jobs.borrow(), true, abi::signal::SIGKILL);
                        if killed > 0 {
                            println!("[shell] SIGTERM: the foreground job still ran after {} s - killed ({killed} programs)", CHILD_GRACE / abi::TICKS_PER_SECOND);
                        }
                    }
                    Some(_) => {}
                }
            }
            // The list is borrowed for the turn of the loop, up to the
            // end of the match on what woke the wait. Nothing called
            // while it is held may look at it: they are given the job.
            // What does look at it - a marked piece of keys, whose
            // `marked_line` starts a program and lists it as a job
            // (`open_clicked`) - is only noted in the match and done
            // after it, the borrow dropped (shell-borrow-1: every desk
            // open panicked "RefCell already borrowed").
            let mut jobs = self.jobs.borrow_mut();
            let mut marked: Option<usize> = None;
            for job in jobs.iter_mut() {
                self.settle(job);
            }
            if until == Until::Jobs && jobs.iter().all(|job| job.over() || job.is_stopped()) {
                return Ok(Attended::Ended(Vec::new()));
            }
            if until == Until::Foreground {
                if let Some(at) = jobs.iter().position(|job| job.number == 0 && job.over()) {
                    // `flatten` drops the Nones - there are none: it
                    // is over.
                    let job = jobs.remove(at);
                    self.tell_errors_failed(&job);
                    return Ok(Attended::Ended(job.codes.into_iter().flatten().collect()));
                }
                if let Some(at) = jobs.iter().position(|job| job.number == 0 && job.is_stopped()) {
                    if let Some(signal) = self.stop_foreground(&mut jobs, at) {
                        return Ok(Attended::Stopped(signal));
                    }
                }
            }
            // Send as much of each input as its channel will take now.
            // False: all of it has gone, or it cannot go on - closing
            // our end is what tells the program its input has ended.
            let mut feeding = false;
            for job in jobs.iter_mut() {
                if let Some(sending) = &mut job.feed {
                    // UNWANTED answers a full queue kept back (k45-tty-1's
                    // third review): sent before anything else goes to
                    // it; while any is left nothing is typed to it, and
                    // the loop looks again a tick later.
                    if matches!(sending.from, Supply::Keyboard) && !sending.send_answers(taaj::ticks()) {
                        continue;
                    }
                    if matches!(sending.from, Supply::Keyboard) {
                        // What is typed is the foreground job's only: a
                        // job stopped with its keyboard (Ctrl+Z on
                        // `cat`) gets it again when `fg` brings it back.
                        if job.number != 0 {
                            continue;
                        }
                        // Nothing to hurry for: a line goes when it has
                        // been typed, and keys wake this loop.
                        if !self.type_to(sending) {
                            let _ = taaj::close(sending.to);
                            job.feed = None;
                        }
                    } else if self.feed(sending) {
                        feeding = true;
                    } else {
                        let _ = taaj::close(sending.to);
                        job.feed = None;
                    }
                }
            }
            // What to wait on: the keyboard while there is one; every
            // program still running; every output channel still open.
            // A program is watched for its end and for a stop or a
            // continue (abi::wait::JOB, K45); the rest for a message.
            let mut handles = Vec::new();
            let mut sources = Vec::new();
            let mut watch = |handle: Handle, what: u64, source: Source| {
                handles.push([handle, what]);
                sources.push(source);
            };
            if let Some(keys) = keys {
                watch(keys, abi::wait::READY, Source::Keys);
            }
            // At the prompt, with the colours on: the root's and /bin's
            // watches, so that a program put in while a line is typed
            // turns its name green at once (shell-13, 15) - nothing is
            // asked at each key.
            if until == Until::Key {
                for (_, directory) in self.command_watches.borrow().iter() {
                    watch(directory.channel(), abi::wait::READY, Source::Bin);
                }
            }
            for (at, job) in jobs.iter().enumerate() {
                for (n, &process) in job.processes.iter().enumerate() {
                    if job.codes[n].is_none() {
                        watch(process, abi::wait::JOB, Source::Process(at, n));
                    }
                }
                if let Some(output) = job.output {
                    watch(output, abi::wait::READY, Source::Output(at));
                }
                for (n, pumped) in job.errors.iter().enumerate() {
                    watch(pumped.channel, abi::wait::READY, Source::Errors(at, n));
                }
                if let Some(Feed { to, from: Supply::Keyboard, .. }) = &job.feed {
                    watch(*to, abi::wait::READY, Source::Asking(at));
                }
            }
            // A READ that found the screen's queue full (K40's bug 2):
            // again, until it goes - the terminal takes no keys until it
            // has it.
            if self.read_unsent.get() {
                self.ask_to_read();
            }
            // With input still to send, the wait is short: there is no
            // way to wait for room in a channel, so the shell looks
            // again a tick later. So with a READ still to send.
            // A signal's handler ends the wait (stop-2), so that the top
            // of the loop sees it: with a plain wait, the kernel would
            // wait on through it, and SIGTERM at the prompt would wait
            // for a key.
            // Ending (stop-2): woken at the foreground job's grace's end.
            let deadline = match ((feeding || self.read_unsent.get()).then(|| taaj::ticks() + 1), foreground_termed.filter(|_| !foreground_killed).map(|at| at + CHILD_GRACE)) {
                (Some(soon), Some(grace)) => Some(soon.min(grace)),
                (soon, grace) => soon.or(grace),
            };
            // Answers a full queue kept back (k45-tty-1's third review):
            // woken when the next try is due - backing off, not every
            // tick (the fourth review).
            let answers_due = jobs.iter().filter_map(|job| job.feed.as_ref().and_then(Feed::answers_due)).min();
            let deadline = match (deadline, answers_due) {
                (Some(at), Some(due)) => Some(at.min(due.max(taaj::ticks() + 1))),
                (at, due) => at.or(due.map(|due| due.max(taaj::ticks() + 1))),
            };
            let ready = match taaj::object_wait_for_or_signal(&handles, deadline) {
                Err(Error::Interrupted) => None,
                other => other?,
            };
            match ready.map(|index| sources[index]) {
                None => {} // time to try the input again
                Some(Source::Bin) => self.commands_changed(),
                // Its end, a stop or a continue - each told once, the
                // end first (k45-shell-1). An end is collected here as
                // before (PROCESS_WAIT_EVENTS reports it as
                // PROCESS_WAIT did), so a background job that ends
                // while another is stopped is noted and told as ever.
                Some(Source::Process(at, n)) => {
                    let job = &mut jobs[at];
                    match taaj::wait_events(&[job.processes[n]], abi::wait_events::OPTIONS)?.1 {
                        abi::wait_events::Event::Ended(code) => {
                            job.codes[n] = Some(code);
                            job.stopped[n] = None;
                        }
                        abi::wait_events::Event::Stopped(signal) => job.stopped[n] = Some(signal),
                        abi::wait_events::Event::Continued => {
                            job.stopped[n] = None;
                            // Continued from elsewhere: its next stop
                            // is news again.
                            job.told_stopped = false;
                        }
                    }
                }
                Some(Source::Output(at)) => {
                    let job = &mut jobs[at];
                    if let Some(channel) = job.output {
                        if !self.take_output(channel, &job.sink, &mut job.failed) {
                            let _ = taaj::close(channel);
                            job.output = None;
                        }
                    }
                }
                Some(Source::Errors(at, n)) => {
                    let job = &mut jobs[at];
                    let pumped = &mut job.errors[n];
                    if !self.take_output(pumped.channel, &pumped.sink, &mut pumped.failed) {
                        let _ = taaj::close(pumped.channel);
                        let gone = job.errors.remove(n);
                        // Its failure, if writing failed, is told with the
                        // job's end: kept until then.
                        if gone.failed.is_some() {
                            job.errors_failed.push(gone);
                        }
                    }
                }
                Some(Source::Asking(at)) => {
                    let job = &mut jobs[at];
                    let background = job.number != 0;
                    let job_number = job.number;
                    let mut wants_in_background = false;
                    let mut told_mode = None;
                    if let Some(asking) = &mut job.feed {
                        let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
                        match taaj::receive(asking.to, &mut message, &mut []) {
                            // From here on, what is typed is the
                            // program's - starting with whatever was
                            // typed before it asked (`type_to`, at the
                            // top of the loop).
                            Ok((1, _)) if message[0] == abi::stream::WANT => {
                                asking.wanted = true;
                                // A give-back whose end never came is
                                // dropped (the fourth review).
                                asking.returns.boundary();
                                // A background job that asks for the
                                // keyboard (it kept it when Ctrl+Z and
                                // `bg` sent it there) gets none - keys are
                                // the foreground's - and would wait for
                                // ever, shown as running. Stopped instead
                                // (SIGTTIN, K45), and said: `fg` gives it
                                // the keyboard, its question still asked.
                                if background {
                                    wants_in_background = true;
                                } else if self.typed_ahead.borrow().is_empty() && asking.returns.given_back.is_empty() {
                                    // Nothing kept for it here: the
                                    // terminal is told someone waits, and
                                    // takes the keys typed meanwhile now.
                                    self.ask_to_read();
                                }
                            }
                            // Its asking taken back (k45-tty-1's review:
                            // libc's asking ahead in a timed raw mode, on
                            // a change of mode or an exec): what is typed
                            // from now on is kept here for its next asking.
                            // Answered, after any DATA already sent for it
                            // (k45-tty-1's second review): until then the
                            // program counts its asking as still asked.
                            Ok((1, _)) if message[0] == abi::stream::UNWANT => {
                                asking.wanted = false;
                                asking.returns.boundary();
                                asking.tell_unwanted(abi::stream::UNWANTED_ANSWER);
                            }
                            // Keys it was sent and did not read, before an
                            // exec (k45-tty-1's second review): kept for
                            // this input's next WANT - the program after
                            // the exec - and only if they are what was
                            // sent it (the third review: never typed for
                            // the shell or another job).
                            Ok((n, _)) if n >= 1 && message[0] == abi::stream::GIVE_BACK && matches!(asking.from, Supply::Keyboard) => {
                                asking.take_give_back(&message[1..n], job_number);
                            }
                            Ok((n, _)) if n >= 1 && message[0] == abi::stream::GIVE_BACK => {
                                println!("[shell] job {job_number}: a give-back refused - its input is not the keyboard");
                            }
                            // The mode it set (k45-tty-1's review, from the
                            // program itself since the second): kept with
                            // its job, for `fg`.
                            Ok((n, _)) if abi::stream::mode_told(&message[..n]).is_some() => {
                                told_mode = abi::stream::mode_told(&message[..n]);
                            }
                            Ok(_) => {}
                            // The program has let go of its input.
                            Err(_) => {
                                let _ = taaj::close(asking.to);
                                job.feed = None;
                            }
                        }
                    }
                    if told_mode.is_some() {
                        job.mode = told_mode;
                    }
                    if wants_in_background && !job.is_stopped() {
                        job.stop_for_input();
                    }
                }
                Some(Source::Keys) => match taaj::receive(self.keys, input, &mut []) {
                    // The terminal's size changed (winch-1): SIGWINCH to
                    // the foreground job, or the line at the prompt
                    // drawn again. Never a key, never kept for a program:
                    // whoever waited for keys goes on waiting.
                    Ok((n, _)) if abi::stream::resized(&input[..n]).is_some() => {
                        if let Some(size) = abi::stream::resized(&input[..n]) {
                            self.resized(size, jobs.iter().find(|job| job.number == 0));
                        }
                    }
                    // The panel's menu (K119), through the terminal: the
                    // program's command line, as if typed - run at the
                    // prompt, or after the program running now.
                    // A path Ctrl+clicked in the terminal (K274): its
                    // program started at once (no line: edit-3).
                    // And a new tab's or pane's shell (K271), started at once.
                    // Done below, after the match: `jobs` must not be held.
                    Ok((n, _)) if is_marked(&input[..n]) => marked = Some(n),
                    Ok((n, _)) if until == Until::Key => return Ok(Attended::Key(n)),
                    // The terminal has shown "^C" (and dropped the line
                    // being typed): nothing to show here.
                    Ok((n, _)) if &input[..n] == CTRL_C => {
                        if until == Until::Jobs {
                            return Ok(Attended::Ended(Vec::new()));
                        }
                        // What was typed before it and not yet read
                        // was meant for the program being stopped,
                        // not for the shell's next line.
                        self.typed_ahead.borrow_mut().clear();
                        forget_given_back(&mut jobs);
                        // The foreground job only: a background job is
                        // ended by name, with `kill`.
                        // One that ended a moment ago, and has not
                        // been noticed here yet, cannot be stopped:
                        // nothing to say about that. SIGINT, which a
                        // program may catch - to tidy up before it
                        // ends, or not to end. One that does not catch
                        // it ends as if killed (`kill` always kills).
                        signal_foreground(&jobs, abi::signal::SIGINT);
                    }
                    // Ctrl+Z (K45): SIGTSTP to the foreground job's
                    // running programs only - never the shell, init or a
                    // background job; at the prompt it is a key the line
                    // editor ignores, and while `wait` waits there is no
                    // foreground job. The kernel holds each program that
                    // does not catch it, and tells this loop
                    // (`Source::Process`); when all have stopped, the
                    // job goes to the background (top of the loop). A
                    // program that catches SIGTSTP and goes on keeps the
                    // job running: Ctrl+C still ends it.
                    Ok((n, _)) if &input[..n] == CTRL_Z => {
                        self.typed_ahead.borrow_mut().clear();
                        forget_given_back(&mut jobs);
                        let targets = signal_foreground(&jobs, SIGTSTP);
                        if targets > 0 {
                            println!("[shell] ctrl+z: SIGTSTP to {targets} program(s)");
                        }
                    }
                    // Ctrl+\ (k45-tty-1, VQUIT): SIGQUIT to the foreground
                    // job, as Ctrl+C's SIGINT - the line typed dropped by
                    // the terminal, what was typed ahead here too.
                    Ok((n, _)) if &input[..n] == CTRL_BACKSLASH => {
                        self.typed_ahead.borrow_mut().clear();
                        forget_given_back(&mut jobs);
                        let targets = signal_foreground(&jobs, SIGQUIT);
                        if targets > 0 {
                            println!("[shell] ctrl+\\: SIGQUIT to {targets} program(s)");
                        }
                    }
                    Ok((n, _)) => {
                        let mut typed = self.typed_ahead.borrow_mut();
                        if typed.len() < TYPED_AHEAD_MAX {
                            typed.push_back(input[..n].to_vec());
                        }
                    }
                    Err(error) if until == Until::Key => return Err(error),
                    // No keyboard: nothing to watch there any more. The
                    // terminal is gone (stop-1): the program it was
                    // waiting on gets SIGHUP, as a terminal's hang-up
                    // reaches its foreground process group; the other
                    // jobs get theirs when the shell ends. Not what the
                    // hang-up's traps start: they run because of it, and
                    // `trap 'notify bye' HUP` had its notify ended here by
                    // the same hang-up before it said anything (night-b8).
                    Err(_) => {
                        keys = None;
                        let told = if self.hung_up.get() { 0 } else { self.hang_up_jobs(&jobs, true) };
                        if told > 0 {
                            println!("[shell] the terminal is gone: SIGHUP to the foreground job ({told} programs)");
                        }
                    }
                },
            }
            // The marked piece, with the list let go of first: its
            // program, started at once (the panel's or the desk's open,
            // a Ctrl+clicked path), is pushed onto `jobs` by
            // `open_clicked`, and the next turn's borrow watches it.
            drop(jobs);
            if let Some(n) = marked {
                let Some(line) = self.marked_line(&input[..n]) else {
                    // Moved at the prompt (term-20): no key, but
                    // the prompt is to be drawn again.
                    if until == Until::Key && self.moved_at_start.get() {
                        return Ok(Attended::Key(0));
                    }
                    continue;
                };
                if until == Until::Key && line.len() <= input.len() {
                    input[..line.len()].copy_from_slice(line.as_bytes());
                    return Ok(Attended::Key(line.len()));
                }
                let mut typed = self.typed_ahead.borrow_mut();
                if typed.len() < TYPED_AHEAD_MAX {
                    typed.push_back(line.into_bytes());
                }
            }
        }
    }

    /// If every program of the job has ended, finishes with it: what
    /// was printed last may still be in the channel, so that is taken
    /// first - only what is there already, since nothing more can come
    /// - and then the shell's ends are closed.
    fn settle(&self, job: &mut Job) {
        if !job.ended() {
            return;
        }
        if let Some(channel) = job.output.take() {
            while let Ok(Some(_)) = taaj::poll(&[channel]) {
                if !self.take_output(channel, &job.sink, &mut job.failed) {
                    break;
                }
            }
            let _ = taaj::close(channel);
        }
        if let Some(feed) = job.feed.take() {
            let _ = taaj::close(feed.to);
        }
        for mut pumped in core::mem::take(&mut job.errors) {
            while let Ok(Some(_)) = taaj::poll(&[pumped.channel]) {
                if !self.take_output(pumped.channel, &pumped.sink, &mut pumped.failed) {
                    break;
                }
            }
            let _ = taaj::close(pumped.channel);
            if pumped.failed.is_some() {
                job.errors_failed.push(pumped);
            }
        }
    }

    /// Says which of a job's errors files could not be written - or
    /// not to the end (j82-shell-1): as for its output's file.
    fn tell_errors_failed(&self, job: &Job) {
        for pumped in &job.errors_failed {
            if let (Some(path), Some(error)) = (&pumped.sink, pumped.failed) {
                match job.number {
                    0 => tell!(self, "{}: {}\n", path::display(path), error.describe()),
                    number => tell!(self, "[{number}] {}: {}\n", path::display(path), error.describe()),
                }
            }
        }
    }

    /// Gives the keyboard to a program that has asked for input: what
    /// the terminal sent - before it asked, and since - goes to it, one
    /// piece for each time it asks. A piece is a line, as the terminal
    /// edited it (K?-line-discipline); in a raw mode, a key. Then the
    /// program has what it asked for, and what comes next waits again,
    /// for whoever reads next. (Unix has the same division: the terminal's
    /// line discipline makes the lines, the program reads them.)
    ///
    /// Ctrl+D alone ends the input - the channel is closed, which is how
    /// any input ends: false is returned for that, and when the program
    /// is no longer there to be sent to. (Ctrl+D in the middle of a line
    /// is the terminal's: it sends the half line, with no new line after
    /// it.)
    ///
    /// A piece that cannot be sent - the program asked, then ended
    /// before it came - is put back, first: it was never read, so it is
    /// the shell's next line (`lineedit::typed::hand_over`). Taking it
    /// off and dropping it lost a line typed as `cat` ended (cat-stall).
    fn type_to(&self, feed: &mut Feed) -> bool {
        let mut typed = self.typed_ahead.borrow_mut();
        let message = &mut feed.message;
        let to = feed.to;
        let mut went: Option<Vec<u8>> = None;
        // What this program gave back before its exec goes first, to it
        // alone (k45-tty-1's third review); then what was typed ahead.
        let from = if feed.returns.given_back.is_empty() { &mut *typed } else { &mut feed.returns.given_back };
        // A piece never holds more than a message does: the terminal's
        // are PIECE_MAX at most, and a give-back's are pieces sent before
        // (lineedit::typed::GiveBack) - so this is not reached (the fifth
        // review). Kept as a fallback that cannot panic or close the
        // keyboard (the fourth): split, the rest next - never leaving a
        // Ctrl+D alone as the rest (it would end the input); a LITERAL
        // piece is a few bytes, never split.
        if let Some(front) = from.front_mut() {
            if front.len() >= message.len() {
                let mut at = message.len() - 1;
                if front.len() - at == 1 && front[at] == CTRL_D[0] {
                    at -= 1;
                }
                let rest = front.split_off(at);
                from.insert(1, rest);
            }
        }
        let handed = lineedit::typed::hand_over(from, &mut feed.wanted, CTRL_D, |piece| {
            // A raw key marked as a key (J85: Ctrl+C or Ctrl+D in a raw
            // mode) goes to the program as the key it is.
            let typed = abi::stream::as_typed(piece);
            let length = 1 + typed.len();
            message[0] = abi::stream::DATA;
            message[1..length].copy_from_slice(typed);
            let ok = taaj::send(to, &message[..length], &[]).is_ok();
            if ok {
                went = Some(piece.to_vec());
            }
            ok
        });
        if let Some(piece) = went {
            feed.returns.sent(piece, abi::stream::GIVE_BACK_MAX);
        }
        handed == lineedit::typed::Handed::Going
    }

    /// Says which background jobs are over, and forgets them.
    fn report_jobs(&self) {
        let over: Vec<Job> = {
            let mut jobs = self.jobs.borrow_mut();
            for job in jobs.iter_mut() {
                self.settle(job);
            }
            // `partition` divides one list into two by a test; the
            // ones still going are put back.
            let (over, going): (Vec<Job>, Vec<Job>) = jobs.drain(..).partition(|job| job.number != 0 && job.over());
            *jobs = going;
            over
        };
        // A background job stopped from elsewhere (a SIGSTOP from
        // another program): said once, as a Unix shell does.
        let stopped: Vec<(usize, &'static str, String)> = self
            .jobs
            .borrow_mut()
            .iter_mut()
            .filter(|job| job.number != 0 && !job.told_stopped && job.is_stopped())
            .map(|job| {
                job.told_stopped = true;
                (job.number, job.stopped_as(), job.text.clone())
            })
            .collect();
        for (number, state, text) in stopped {
            tell!(self, "[{number}] {state}  {text}\n");
        }
        for job in over {
            tell!(self, "[{}] {}  {}\n", job.number, job.ending(), job.text);
            if let (Some(path), Some(error)) = (&job.sink, job.failed) {
                tell!(self, "[{}] /{path}: {}\n", job.number, error.describe());
            }
            self.tell_errors_failed(&job);
            job.processes.into_iter().for_each(|process| self.let_go(process));
        }
    }

    /// `jobs`: the background jobs, by number.
    /// `history` (shell-17): lists the lines typed, or forgets them.
    /// Shown with control characters made visible: the lines are what
    /// was typed or pasted, and listing one must not act on the screen.
    fn history(&self, arguments: &[String]) {
        let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
        let ask = match lineedit::history_ask(&words) {
            Ok(ask) => ask,
            Err(error) => return say!(self, "{error}\n"),
        };
        if ask == lineedit::HistoryAsk::Clear {
            return self.clear_history();
        }
        // Made first, written after: the editor is not borrowed while
        // writing.
        let lines = self.editor.borrow().history_listing(&ask);
        let width = lines.last().map_or(1, |(n, _)| alloc::format!("{n}").len());
        for (n, line) in lines {
            let mut text = String::new();
            let _ = write!(text, "{n:>width$}  {line}\n");
            self.write(text.as_bytes());
        }
    }

    /// `history -c` (shell-17): the lines forgotten here, and the
    /// history file removed now, not at the next save - whoever clears
    /// it (a password typed at the prompt by mistake) wants it gone at
    /// once, and a crash before `exit` would have kept it. One request,
    /// so whole or nothing: the file is there as it was, or not at all.
    /// Another terminal's shell still holds what it read, and saves its
    /// own lines at its `exit`.
    fn clear_history(&self) {
        self.editor.borrow_mut().clear_history();
        let Some(files) = self.history_files() else {
            return self.write(b"history: forgotten here; there is no file service for the file\n");
        };
        match files.remove(HISTORY_FILE) {
            Ok(()) | Err(FileError::Refused(taaj::files::Status::NotFound)) => self.write(b"history: forgotten, and the file removed\n"),
            Err(error) => say!(self, "history: forgotten here, but {HISTORY_FILE} was not removed: {}\n", error.describe()),
        }
    }

    fn list_jobs(&self) {
        let (current, previous) = lineedit::jobs::current_and_previous(&self.listed());
        // The lines are made first and written after: `write` must not
        // run while the list is borrowed, if only by habit.
        let lines: Vec<String> = self
            .jobs
            .borrow()
            .iter()
            .filter(|job| job.number != 0)
            .map(|job| {
                // `+` the current job, `-` the previous, as `fg` and
                // `%%`, `%-` take them.
                let mark = if Some(job.number) == current { '+' } else if Some(job.number) == previous { '-' } else { ' ' };
                let state = match job.state() {
                    lineedit::jobs::State::Over => "ended",
                    lineedit::jobs::State::Stopped => job.stopped_as(),
                    lineedit::jobs::State::Running => "running",
                };
                alloc::format!("[{}]{mark} {state}  {}\n", job.number, job.text)
            })
            .collect();
        if lines.is_empty() {
            return self.write(b"no jobs\n");
        }
        for line in lines {
            self.write(line.as_bytes());
        }
    }

    /// The jobs, as `lineedit::jobs` sees them. Owned strings: the list
    /// is not kept borrowed while the caller goes on.
    fn listed_owned(&self) -> Vec<(usize, String, bool, bool)> {
        self.jobs.borrow().iter().map(|job| (job.number, job.text.clone(), job.over(), job.is_stopped())).collect()
    }

    fn listed(&self) -> Vec<lineedit::jobs::Listed<'static>> {
        // `current_and_previous` looks only at the numbers.
        self.jobs.borrow().iter().map(|job| lineedit::jobs::Listed { number: job.number, text: "", over: job.over(), stopped: job.is_stopped() }).collect()
    }

    /// `listed_owned`'s jobs, as `lineedit::jobs` takes them.
    fn as_listed(owned: &[(usize, String, bool, bool)]) -> Vec<lineedit::jobs::Listed<'_>> {
        owned.iter().map(|(number, text, over, stopped)| lineedit::jobs::Listed { number: *number, text, over: *over, stopped: *stopped }).collect()
    }

    /// The job a job spec names (`kill`).
    fn job_named(&self, word: &str) -> Result<usize, lineedit::jobs::Problem> {
        let owned = self.listed_owned();
        lineedit::jobs::find(&lineedit::jobs::parse(word)?, &Self::as_listed(&owned))
    }

    /// `fg [JOB]` (K45): a background job becomes the foreground job
    /// again - continued first if it was stopped (SIGCONT); the shell
    /// waits for it, Ctrl+C and Ctrl+Z reach it, and how it ended is
    /// said as for any command. Stopped again, it goes back to the
    /// background with a new number (`stop_foreground`). A job that is
    /// over is not taken (`lineedit::jobs::for_foreground`): its end is
    /// told at the next prompt. When the wait is over, by its end, a
    /// stop or a failure, no job is left in the foreground: `attend`
    /// takes it out at its end or renumbers it at its stop, and a
    /// failed wait gives it up here, as `wait_for` does.
    ///
    /// A job stopped by Ctrl+Z with the keyboard as its input gets the
    /// keys again. One started with `&` was given no input, and a
    /// running program cannot be given a new one.
    fn to_foreground(&self, words: &[String]) {
        let owned = self.listed_owned();
        let listed = Self::as_listed(&owned);
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        let number = match lineedit::jobs::for_foreground(&words, &listed) {
            Ok(number) => number,
            Err(problem) => return say!(self, "fg: {}\n", lineedit::jobs::describe_for(words.first().copied().unwrap_or(""), problem)),
        };
        let (text, names, processes, wants) = {
            let mut jobs = self.jobs.borrow_mut();
            // Typed at the prompt, so there is none; but never two.
            if jobs.iter().any(|job| job.number == 0) {
                drop(jobs);
                return self.write(b"fg: a job is in the foreground already\n");
            }
            let Some(job) = jobs.iter_mut().find(|job| job.number == number) else {
                drop(jobs);
                return say!(self, "fg: {}\n", lineedit::jobs::describe(lineedit::jobs::Problem::NoSuch));
            };
            job.number = 0;
            let stopped = job.is_stopped();
            // The terminal as the job left it (k45-tty-1's review): its
            // mode and characters, set before it goes on - as a POSIX
            // job-control shell's tcsetattr before SIGCONT.
            if let (Some(mode), Some(screen)) = (job.mode, self.screen) {
                let _ = taaj::send(screen, &mode, &[]);
            }
            // In front before it is continued (K45's SIGTTOU): a program
            // stopped in a write asks again once continued, and goes on.
            job.tell_place(self.tostop.get());
            // Continued before it is waited for: SIGCONT, after which
            // the kernel's continue is news this wait takes.
            job.resume();
            if stopped {
                println!("[shell] fg: job {number} continued (SIGCONT)");
            }
            (job.text.clone(), job.names.clone(), job.processes.clone(), job.wants_keyboard())
        };
        tell!(self, "{text}\n");
        println!("[shell] fg: job {number} in the foreground");
        // Its question still asked (stopped inside a read: Ctrl+Z on
        // `cat`, or stopped for asking in the background, SIGTTIN): the
        // terminal is told someone in front waits for keys, as when a
        // program first asks. Without it the keys went nowhere - the
        // terminal reads only when asked (k45-ttin-1's journal, Bugs).
        if wants && self.typed_ahead.borrow().is_empty() {
            self.ask_to_read();
        }
        let attended = self.attend(Until::Foreground, &mut [0u8; PIECE_MAX]);
        self.set_mode(abi::display::MODE_DEFAULT);
        match attended {
            Ok(Attended::Ended(codes)) => {
                println!("[shell] fg: job {number} over, no job in the foreground");
                // The job is gone from the list, and its process handles
                // were its own: no caller of `wait_for` closes them, as
                // for a command's, nor `report_jobs`, as for one that
                // ended in the background. (Not closed, each `fg` left an
                // ended process behind: night-b2, boot64-test's `ps`.)
                processes.into_iter().for_each(|process| self.let_go(process));
                for (name, code) in names.iter().zip(codes) {
                    self.report(name, Ok(code), false);
                }
            }
            // Stopped again: back in the background, told already.
            Ok(Attended::Stopped(signal)) => {
                println!("[shell] fg: job {number} stopped again, no job in the foreground");
                self.stopped_status(signal);
            }
            result => {
                let mut jobs = self.jobs.borrow_mut();
                if let Some(at) = jobs.iter().position(|job| job.number == 0) {
                    let mut job = jobs.remove(at);
                    let processes = core::mem::take(&mut job.processes);
                    close_all(job.channels().chain(processes));
                }
                drop(jobs);
                say!(self, "fg: the wait failed: {:?}\n", result.err().unwrap_or(Error::InvalidArgument));
            }
        }
    }

    /// `bg [JOB]` (K45): a stopped job (the current one) is continued
    /// (SIGCONT) and stays in the background - its end told at a later
    /// prompt, as any background job's. Only a stopped job: one running
    /// already, or over, is said so (`lineedit::jobs::for_background`).
    fn to_background(&self, words: &[String]) {
        let owned = self.listed_owned();
        let listed = Self::as_listed(&owned);
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        let number = match lineedit::jobs::for_background(&words, &listed) {
            Ok(number) => number,
            Err(problem) => return say!(self, "bg: {}\n", lineedit::jobs::describe_for(words.first().copied().unwrap_or(""), problem)),
        };
        let text = {
            let mut jobs = self.jobs.borrow_mut();
            let Some(job) = jobs.iter_mut().find(|job| job.number == number) else {
                drop(jobs);
                return say!(self, "bg: {}\n", lineedit::jobs::describe(lineedit::jobs::Problem::NoSuch));
            };
            // Behind (K45's SIGTTOU): a program stopped in a write under
            // `stty tostop` asks again once continued, and is stopped
            // again - as a Unix job is when its write is tried again.
            job.tell_place(self.tostop.get());
            job.resume();
            // Stopped while it waited for the keyboard (Ctrl+Z on `cat`):
            // its question is taken back (k45-tty-1's second review:
            // abi::stream::UNWANTED) - a program reading asks again, and
            // asked in the background it is stopped (SIGTTIN, K45), as a
            // Unix job is when its read is tried again; `fg` is the way to
            // answer it. One that only asked ahead (libc's timed raw
            // mode) and is not reading is left running.
            if let Some(feed) = job.feed.as_mut().filter(|feed| feed.wanted && matches!(feed.from, Supply::Keyboard)) {
                feed.wanted = false;
                feed.tell_unwanted(abi::stream::UNWANTED_BG);
            }
            job.text.clone()
        };
        println!("[shell] bg: job {number} continued (SIGCONT), in the background");
        tell!(self, "[{number}]+ {text} &\n");
    }

    /// `kill N`: ends every program of background job N still running,
    /// and waits until each has ended - which is at once: the kernel
    /// ends a program wherever it is. The next prompt says the job
    /// was stopped.
    /// `kill -SIG TARGET` (shell-7): `signal` to this shell itself (its
    /// process number, `$$`) or to each program of a job still running
    /// (`%N` or N). A program that does not catch it ends as the signal
    /// says; its end is noticed as any other's.
    /// SIGHUP to every program of every job still running (stop-1): the
    /// terminal they were typed at is gone - its window or pane closed -
    /// as a Unix shell passes on the hang-up it gets. `only_foreground`:
    /// the job the terminal was waiting on, the terminal's foreground
    /// process group, while the shell itself waits for it. How many were
    /// told.
    fn hang_up_jobs(&self, jobs: &[Job], only_foreground: bool) -> usize {
        self.signal_jobs(jobs, only_foreground, abi::signal::SIGHUP)
    }

    /// `signal` to every program still running of the jobs (or of the
    /// foreground job only): how many were told.
    fn signal_jobs(&self, jobs: &[Job], only_foreground: bool, signal: u64) -> usize {
        let mut told = 0;
        for job in jobs.iter().filter(|job| !only_foreground || job.number == 0) {
            for (n, &process) in job.processes.iter().enumerate() {
                if job.codes[n].is_none() && taaj::signal_send(process, signal).is_ok() {
                    told += 1;
                }
            }
        }
        told
    }

    /// The session's end (stop-2): what this shell started - its jobs'
    /// programs, its extra terminals and pane shells - asked to end with
    /// SIGTERM, as init asked the shell. Each has CHILD_GRACE; the jobs'
    /// output is still taken meanwhile, so that a program saying
    /// something as it ends is not stuck on a full channel. Then SIGKILL
    /// for the rest. A pane's or a terminal's shell does the same for
    /// what it started, at the same time: the tree ends together.
    ///
    /// init holds no handle to these programs, and is given none: each
    /// parent ends its own children, which it alone may signal.
    fn end_children(&self) {
        self.let_go_of_ended_terminals();
        let started = taaj::ticks();
        let deadline = started + CHILD_GRACE;
        let mut told = self.signal_jobs(&self.jobs.borrow(), false, abi::signal::SIGTERM);
        for &process in self.terminals.borrow().iter() {
            if taaj::signal_send(process, abi::signal::SIGTERM).is_ok() {
                told += 1;
            }
        }
        // Each turn: what is still running, and the jobs' output.
        loop {
            let terminals: Vec<Handle> = self.terminals.borrow().clone();
            let mut jobs = self.jobs.borrow_mut();
            let (mut handles, mut what) = (Vec::new(), Vec::new());
            for (at, job) in jobs.iter().enumerate() {
                for (n, &process) in job.processes.iter().enumerate() {
                    if job.codes[n].is_none() {
                        handles.push(process);
                        what.push((at, Some(n)));
                    }
                }
                if let Some(output) = job.output {
                    handles.push(output);
                    what.push((at, None));
                }
                // Errors to a file (j82-shell-1) are taken too, or a
                // program with a full errors channel would not end.
                for pumped in &job.errors {
                    handles.push(pumped.channel);
                    what.push((at, None));
                }
            }
            if what.iter().all(|&(_, n)| n.is_none()) && terminals.is_empty() {
                break;
            }
            let first_terminal = handles.len();
            handles.extend(&terminals);
            match taaj::object_wait_until(&handles, deadline) {
                Ok(Some(index)) if index >= first_terminal => {
                    drop(jobs);
                    self.let_go_of_ended_terminals();
                }
                Ok(Some(index)) => {
                    let (at, program) = what[index];
                    let job = &mut jobs[at];
                    match program {
                        Some(n) => job.codes[n] = Some(taaj::wait_any(&[job.processes[n]]).map_or(-1, |(_, code)| code)),
                        None => {
                            let channel = handles[index];
                            if job.output == Some(channel) {
                                if !self.take_output(channel, &job.sink, &mut job.failed) {
                                    let _ = taaj::close(channel);
                                    job.output = None;
                                }
                            } else if let Some(n) = job.errors.iter().position(|pumped| pumped.channel == channel) {
                                let pumped = &mut job.errors[n];
                                if !self.take_output(channel, &pumped.sink, &mut pumped.failed) {
                                    let _ = taaj::close(channel);
                                    job.errors.remove(n);
                                }
                            }
                        }
                    }
                }
                Ok(None) | Err(_) => break,
            }
        }
        // The rest: SIGKILL. Not waited for - the shell ends next.
        let mut killed = 0;
        for job in self.jobs.borrow().iter() {
            for (n, &process) in job.processes.iter().enumerate() {
                if job.codes[n].is_none() && taaj::kill(process).is_ok() {
                    killed += 1;
                }
            }
        }
        for &process in self.terminals.borrow().iter() {
            if taaj::kill(process).is_ok() {
                killed += 1;
            }
        }
        let ms = (taaj::ticks() - started) * 1000 / abi::TICKS_PER_SECOND;
        println!("[shell] the session ends: SIGTERM to {told} programs it started, {killed} still running after {ms} ms and killed (process {})", taaj::process_id());
    }

    /// `kill` with a signal's name or number: sent to `target`'s
    /// programs, or said that there is no such signal.
    fn signal_named(&self, name: &str, target: &str) {
        match signals::named(name) {
            Some(signal) => self.signal_job(target, signal),
            None => say!(self, "kill: {name}: no such signal\n"),
        }
    }

    fn signal_job(&self, target: &str, signal: u64) {
        if target.parse::<u64>().ok() == Some(taaj::process_id()) {
            if let Err(error) = taaj::signal_send(abi::signal::SELF, signal) {
                say!(self, "kill: {error:?}\n");
            }
            return;
        }
        // A job spec (K45's, as `kill JOB` takes): N, %N, %%, %-, %NAME,
        // %?TEXT. night-b8's merge: shell-7's signals came before K45's
        // specs, and read only N and %N.
        let number = match self.job_named(target) {
            Ok(number) => number,
            Err(problem) => return say!(self, "kill: {}\n", lineedit::jobs::describe_for(target, problem)),
        };
        let jobs = self.jobs.borrow();
        let Some(job) = jobs.iter().find(|job| job.number == number) else {
            drop(jobs);
            return say!(self, "kill: no job {number} (see jobs)\n");
        };
        // To the whole job through its group (k45-2), as POSIX's kill of
        // a job is to its process group: a program one of its programs
        // started too - `kill -s CONT` continues a grandchild stopped by
        // SIGTTOU with the rest.
        if let Some(group) = &job.group {
            let _ = taaj::job_terminal_signal(group.0, signal);
            return;
        }
        for (n, &process) in job.processes.iter().enumerate() {
            if job.codes[n].is_none() {
                let _ = taaj::signal_send(process, signal);
            }
        }
    }

    fn kill_job(&self, number: usize) {
        let mut jobs = self.jobs.borrow_mut();
        let Some(job) = jobs.iter_mut().find(|job| job.number == number) else {
            drop(jobs);
            return say!(self, "kill: no job {number} (see jobs)\n");
        };
        // Its own programs killed first - a kill's code (abi::STOPPED,
        // "killed") is the first and stays - then every program of its
        // group (k45-2): one its programs started, stopped by SIGTTOU
        // with the job (the kernel stops the whole group), would otherwise
        // stay stopped after them. (SIGKILL to the group first made the
        // job's own programs end "by SIGKILL": boot64-test's `[3] killed
        // forever yield`, k45-2's Bugs.)
        let live: Vec<usize> = (0..job.processes.len()).filter(|&n| job.codes[n].is_none()).collect();
        for &n in &live {
            // A kill that fails found the program already ended; the
            // wait below then returns at once, with how it did end.
            let _ = taaj::kill(job.processes[n]);
        }
        if let Some(group) = &job.group {
            let _ = taaj::job_terminal_signal(group.0, abi::signal::SIGKILL);
        }
        for n in live {
            let process = job.processes[n];
            // A stopped program too: a kill always lets it go (K45).
            if let Ok((_, code)) = taaj::wait_any(&[process]) {
                job.codes[n] = Some(code);
                job.stopped[n] = None;
            }
        }
    }

    /// Whether any job is stopped (`exit`'s warning).
    fn has_stopped_jobs(&self) -> bool {
        self.jobs.borrow().iter().any(Job::is_stopped)
    }

    /// The shell is ending: every stopped job is ended, as a Unix
    /// shell's SIGHUP ends them - held for ever, with nobody left to
    /// continue them, they would only take memory. Running jobs go on,
    /// as before.
    fn end_stopped_jobs(&self) {
        let stopped: Vec<usize> = self.jobs.borrow().iter().filter(|job| job.is_stopped()).map(|job| job.number).collect();
        for number in stopped {
            println!("[shell] exit: ending stopped job {number}");
            self.kill_job(number);
        }
    }

    /// Takes one message of a program's output and puts it where it
    /// goes: added to the file `sink`, or - with none, for the
    /// foreground job - wherever the line being run says. False when
    /// there will be no more: the program closed its end, and
    /// everything it sent has been taken.
    fn take_output(&self, channel: Handle, sink: &Option<String>, failed: &mut Option<FileError>) -> bool {
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        match taaj::receive(channel, &mut message, &mut []) {
            Ok((length, _)) if length > 1 && message[0] == abi::stream::DATA => {
                let bytes = &message[1..length];
                match (sink, &self.files) {
                    (None, _) => self.write(bytes),
                    // After the first failure nothing more is written:
                    // a file with a hole in the middle would look whole.
                    (Some(_), _) if failed.is_some() => {}
                    (Some(path), Some(files)) => *failed = files.append(path, bytes).err(),
                    (Some(_), None) => *failed = Some(FileError::Unreachable(Error::PeerClosed)),
                }
                true
            }
            Ok(_) => true, // empty, or not part of the stream
            Err(_) => false,
        }
    }

    /// Sends the next pieces of the input to the program, as many as
    /// its channel has room for. True if there is more to send later;
    /// false when all has been sent, the file cannot be read, or the
    /// program has stopped reading.
    fn feed(&self, feed: &mut Feed) -> bool {
        loop {
            if feed.length == 0 {
                // The next piece, into `message`. The fields of `feed`
                // are borrowed one by one - `from` to read, `message`
                // to write - which is allowed, since they are apart.
                let message = &mut feed.message;
                message[0] = abi::stream::DATA;
                let taken = match &feed.from {
                    Supply::File(path) => {
                        let Some(files) = self.look.as_ref().or(self.files.as_ref()) else { return false };
                        let read = files.read_from(path, feed.offset, |piece| message[1..=piece.len()].copy_from_slice(piece));
                        match read {
                            Ok(n) => (n, n < fileserver::protocol::READ_MAX),
                            Err(error) => {
                                tell!(self, "the input stopped: {}\n", error.describe());
                                return false;
                            }
                        }
                    }
                    // Typed, not read from anywhere: `type_to`.
                    Supply::Keyboard => return true,
                    Supply::Memory(bytes) => {
                        let at = feed.offset as usize;
                        let piece = &bytes[at..bytes.len().min(at + abi::stream::DATA_MAX)];
                        message[1..=piece.len()].copy_from_slice(piece);
                        (piece.len(), at + piece.len() == bytes.len())
                    }
                };
                match taken {
                    (0, _) => return false, // it ended on a boundary, or was empty
                    (n, last) => {
                        feed.length = n + 1;
                        feed.offset += n as u64;
                        feed.last = last;
                    }
                }
            }
            match taaj::send(feed.to, &feed.message[..feed.length], &[]) {
                Ok(()) if feed.last => return false,
                Ok(()) => feed.length = 0,
                Err(Error::QueueFull) => return true, // it has not read what it has: later
                Err(_) => return false,               // it is not reading any more
            }
        }
    }

    /// The next key: one typed while a program ran, if any are left,
    /// else one from the keyboard driver - waiting for it, and looking
    /// after the background jobs meanwhile.
    fn next_key(&self, input: &mut [u8; PIECE_MAX]) -> Result<usize, Error> {
        // Taken out first: the queue is not borrowed while the keyboard
        // is waited for below (a give-back's arm in `attend` borrowed it
        // too, and the shell panicked - the third review's mutant boot).
        let ahead = self.typed_ahead.borrow_mut().pop_front();
        let n = if let Some(mut key) = ahead {
            // Never more than the buffer (k45-tty-1's third review: a
            // piece too long crashed the shell here): the rest stays
            // first in the queue.
            if key.len() > input.len() {
                let rest = key.split_off(input.len());
                self.typed_ahead.borrow_mut().push_front(rest);
            }
            input[..key.len()].copy_from_slice(&key);
            // It may be a password's (the log-in reads through here): not
            // left in freed memory (users-3, TheJat-WSL's point 2).
            crypto::ct::wipe(&mut key);
            key.len()
        } else {
            self.ask_to_read();
            match self.attend(Until::Key, input)? {
                Attended::Key(n) => n,
                Attended::Ended(_) | Attended::Stopped(_) => return Err(Error::InvalidArgument), // not asked for
            }
        };
        // At the prompt the terminal is raw: Ctrl+D comes marked as a
        // key (J85), and the line editor takes it as the key it is.
        let key = abi::stream::as_typed(&input[..n]);
        let length = key.len();
        if length != n {
            input.copy_within(n - length..n, 0);
        }
        Ok(length)
    }
}

/// The shell at the keyboard as sh.rs's system (J82): what the language
/// asks of a system - start a pipeline, change directory, read a script,
/// expand a wildcard - done with this shell's own machinery: its jobs,
/// its grants, its keyboard, its redirections.
struct Keyboard<'a> {
    shell: &'a Shell,
}

impl sh::System for Keyboard<'_> {
    type Saved = Saved;

    fn pipeline(&mut self, commands: &[sh::Command]) -> i32 {
        self.shell.run_commands(commands, None)
    }

    fn capture(&mut self, command: &sh::Command) -> (String, i32) {
        let (bytes, status) = self.shell.capture(command);
        (String::from_utf8_lossy(&bytes).into_owned(), status)
    }

    /// `$(COMMAND)` as the bytes it wrote (sh-fixes-2): `$(printf
    /// '\377')` keeps its byte. The shell's kept output is bytes already.
    fn capture_bytes(&mut self, command: &sh::Command) -> (Vec<u8>, i32) {
        self.shell.capture(command)
    }

    fn glob(&mut self, pattern: &str) -> Vec<String> {
        self.shell.glob(pattern)
    }

    fn chdir(&mut self, path: &str) -> Result<(), String> {
        self.shell.chdir(path)
    }

    fn cwd(&mut self) -> String {
        String::from(path::display(&self.shell.directory.borrow()).as_str())
    }

    fn kind(&mut self, path: &str) -> Option<sh::Kind> {
        self.shell.kind(path)
    }

    /// Standard output goes where the command's output goes; standard
    /// error - a builtin's complaint, the language's own - where its
    /// errors go: the user's screen, wherever the output went, unless a
    /// redirection said otherwise (`cd nowhere 2> err`, `{ ...; } 2>&1`,
    /// j82-shell-1), as in any shell.
    fn write(&mut self, fd: u32, text: &str) {
        self.write_bytes(fd, text.as_bytes());
    }

    /// The same, for bytes that need not be text (sh-fixes-1): `printf
    /// '\303'` writes its one byte, not U+FFFD - the terminal or file
    /// gets what was asked for, as `write` gives bytes anyway.
    fn write_bytes(&mut self, fd: u32, bytes: &[u8]) {
        match fd {
            2 => self.shell.write_errors(bytes),
            _ => self.shell.write(bytes),
        }
    }

    fn read_line(&mut self) -> Option<String> {
        self.shell.read_line()
    }

    /// A builtin's, a function's or a compound command's redirections:
    /// `< FILE`, `<< END`, `> FILE`, `>> FILE`, `2> FILE`, `2>> FILE`,
    /// `2>&1`, `>&2` (j82-shell-1), applied left to right
    /// (`lineedit::redirect`). Another one (`3> FILE`, `2>&-`) is
    /// refused, said, and nothing runs: half a redirection is worse than
    /// none. `exec > FILE` (not to be put back) too: this shell's own
    /// output stays the screen.
    fn redirect(&mut self, redirections: &[sh::Redirection], save: bool) -> Result<Saved, String> {
        if !save {
            return Err(String::from("at the keyboard the shell's own input and output stay the terminal's"));
        }
        let resolved = lineedit::redirect::resolve(redirections.iter().map(step))?;
        let shell = self.shell;
        let (output_now, errors_now) = {
            let redirection = shell.redirection.borrow();
            (Place::of(&redirection.output), Place::of(&redirection.errors))
        };
        let here = shell.directory.borrow().clone();
        let place = |target: &Target| match target {
            Target::Output => output_now.clone(),
            Target::Errors => errors_now.clone(),
            Target::File(name) => Place::File(path::resolve(&here, name)),
        };
        let (output, errors) = (place(&resolved.output), place(&resolved.errors));
        // Only what changed is given: the rest is carried in, with what
        // its output has kept so far.
        let output = (output != output_now).then(|| output.sink());
        let errors = (errors != errors_now).then(|| errors.sink());
        shell.redirected(resolved.input.as_ref(), output, errors, &resolved.files)
    }

    fn restore(&mut self, saved: Saved) {
        self.shell.restore(saved);
    }

    fn pid(&self) -> i32 {
        taaj::process_id() as i32
    }

    fn backgrounds(&self) -> bool {
        true
    }

    fn background(&mut self, commands: &[sh::Command], text: &str) -> i32 {
        self.shell.run_commands(commands, Some(text))
    }

    fn read_file(&mut self, path: &str) -> Result<String, String> {
        self.shell.read_file(path)
    }

    fn owns(&self, name: &str) -> bool {
        OWN_COMMANDS.contains(&name)
    }

    /// One of the shell's own commands. `time COMMAND` is the language's
    /// to run - `time source build`, `time f` - with the clocks read
    /// before (here) and after (`own_after`).
    fn own(&mut self, words: &[String], environment: &[String]) -> sh::Own {
        let shell = self.shell;
        if let [time, command @ ..] = words {
            if time == "time" && !command.is_empty() {
                let mut timings = shell.timings.borrow_mut();
                timings.push(shell.clocks());
                return sh::Own::Around { words: command.to_vec(), token: timings.len() as u64 - 1 };
            }
        }
        shell.failed.set(false);
        shell.status.set(0);
        // One of the shell's own commands, called by the language; the
        // program `with` or `run` starts gets the command's environment.
        shell.run_words(words, environment);
        sh::Own::Done(shell.outcome())
    }

    fn own_after(&mut self, _token: u64, _status: i32) {
        // `time`s inside one another end in the opposite order to how
        // they began: the last clocks are this one's.
        let started = self.shell.timings.borrow_mut().pop();
        if let Some(started) = started {
            self.shell.say_time(started);
        }
    }

    /// The log has each line a script runs, as it had them before J82.
    fn sourcing(&mut self, name: &str, line: usize, text: &str) {
        println!("[shell] {name} line {line}: {text:?}");
    }

    /// Ctrl+C asked for a stop: with SIGINT caught the stop still
    /// happens - the loop ends - and the trap runs after it, as bash
    /// does at its prompt; with SIGINT ignored, Ctrl+C stops nothing.
    fn interrupted(&mut self) -> bool {
        let asked = self.shell.interrupted();
        match (asked, self.shell.int_trap.get()) {
            (true, IntTrap::Ignore) => false,
            (true, IntTrap::Catch) => {
                self.shell.int_caught.set(true);
                true
            }
            (asked, _) => asked,
        }
    }

    // ---- sh-1's System (J120-J123), as libc's sh_system.rs does them ----

    /// Each command's status (`set -o pipefail`): `run_pipeline` keeps
    /// them as it waits. One command, or a pipeline that could not be
    /// started, has one: the whole's.
    fn pipeline_statuses(&mut self, commands: &[sh::Command]) -> Vec<i32> {
        *self.shell.statuses.borrow_mut() = Some(Vec::new());
        let status = self.shell.run_commands(commands, None);
        let statuses = self.shell.statuses.borrow_mut().take().unwrap_or_default();
        // A pipeline cut short, or its redirection not put back (a
        // status with every command's 0): the whole's status.
        if statuses.len() != commands.len() || commands.len() < 2 || (status != 0 && statuses.iter().all(|&s| s == 0)) {
            return alloc::vec![status];
        }
        statuses
    }

    /// SIGINT as the Ctrl+C key (the keyboard shell's Ctrl+C is a key it
    /// reads, not a signal), and every signal the kernel can deliver -
    /// TERM, HUP, CHLD, USR1, ... - caught by `signals`' entry (shell-7).
    /// KILL and STOP, which nothing catches, are refused.
    fn trap_signal(&mut self, signal: i32, how: sh::Disposition) -> bool {
        if signal == abi::signal::SIGINT as i32 {
            self.shell.int_trap.set(match how {
                sh::Disposition::Catch => IntTrap::Catch,
                sh::Disposition::Ignore => IntTrap::Ignore,
                sh::Disposition::Default => IntTrap::Default,
            });
        }
        // Every signal - SIGINT too, sent by `kill` rather than typed -
        // through the kernel (shell-7): `signals::set`.
        signals::set(signal, how)
    }

    /// Ctrl+C's SIGINT first, then the signals the kernel delivered.
    fn caught(&mut self) -> Option<i32> {
        if self.shell.int_caught.replace(false) {
            return Some(abi::signal::SIGINT as i32);
        }
        signals::take()
    }

    /// Where `run_words` would find the program: the root, then /bin,
    /// then /system/bin (J99) - what `type` and `command -v` say.
    fn find_program(&mut self, name: &str) -> Option<String> {
        let files = self.shell.look.as_ref().or(self.shell.files.as_ref())?;
        let path = self.shell.program_path(name);
        matches!(files.stat(&path), Ok((Kind::File, _))).then(|| alloc::format!("/{path}"))
    }

    /// As libc's getrlimit says them, for the programs this shell starts:
    /// memory (RLIMIT_DATA 2, RLIMIT_AS 9) is the process's memory limit,
    /// which they inherit; descriptors (RLIMIT_NOFILE 7) libc's table of
    /// 256 (OPEN_MAX in libc/src/descriptors.rs, since open-max-1: this
    /// program does not link libc's Rust half, so the number is said
    /// again here); the rest of 0 to 15 none.
    fn limit(&mut self, resource: i32) -> Option<(u64, u64)> {
        match resource {
            RLIMIT_NOFILE => Some((256, 256)),
            RLIMIT_DATA | RLIMIT_AS => {
                let bytes = taaj::memory_limit(0);
                Some((bytes, bytes))
            }
            0..=15 => Some((u64::MAX, u64::MAX)),
            _ => None,
        }
    }

    /// Memory's limit can be lowered (and the programs started after it
    /// get it), never raised; the others cannot be changed.
    fn set_limit(&mut self, resource: i32, soft: Option<u64>, hard: Option<u64>) -> Result<(), String> {
        let (now_soft, now_hard) = self.limit(resource).ok_or_else(|| String::from("no such limit"))?;
        let (soft, hard) = (soft.unwrap_or(now_soft), hard.unwrap_or(now_hard));
        if (resource == RLIMIT_DATA || resource == RLIMIT_AS) && soft <= hard && soft <= now_soft {
            taaj::memory_limit(soft.max(taaj::page_size()));
            return Ok(());
        }
        if (soft, hard) == (now_soft, now_hard) {
            return Ok(());
        }
        Err(String::from("this limit cannot be raised, or changed, here"))
    }

    /// The shell's mask from now on (J122): the files it makes for `>`
    /// and the programs it starts (`Shell::start`) have it.
    fn set_umask(&mut self, mask: u32) {
        self.shell.umask.set(mask & 0o777);
    }

    /// A copy of the language (`run_copy`) starts with the shell's mask.
    fn mask_now(&mut self) -> u32 {
        self.shell.umask.get()
    }

    /// This shell's own processor time, and that of the programs it saw
    /// end (J122, `Shell::let_go`) - theirs, not their children's.
    fn cpu_times(&mut self) -> (Option<u64>, Option<u64>) {
        (Some(taaj::process_cpu_ns()), Some(self.shell.children_ns.get()))
    }
}

/// Signals for `trap` at the keyboard (shell-7): the kernel delivers a
/// caught signal by starting a thread at an entry the program names,
/// with the signal and the registers it had (abi `SIGNAL_SETUP`, kernel64
/// signals.rs). libc's entry saves the vector registers and calls C
/// handlers; this one needs neither: it only sets the signal's bit in
/// CAUGHT - a few instructions that touch no vector register and no
/// stack - and gives the registers back (`SIGNAL_RETURN`). The shell
/// runs the trap between commands (`System::caught`), as sh.rs asks.
/// A wait cut short by the signal is made again by `taaj` (`restarting`).
mod signals {
    use core::sync::atomic::{AtomicU64, Ordering};

    /// Bit n: signal n came and its trap has not run yet - set by
    /// taaj's flag-setting entry (`taaj::caught`, winch-1: this module's
    /// own until then, moved there unchanged for other programs).
    pub use taaj::caught::CAUGHT;
    /// What `trap` chose: caught, ignored. The kernel is told these, and
    /// ALWAYS.
    static TOLD: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
    /// Caught whatever `trap` says (stop-2): SIGTERM, which ends the
    /// shell's session. Uncaught, the kernel would end the shell at once
    /// and leave what it started running; caught, the shell first asks
    /// its programs to end (`Shell::end_children`). Not caught when
    /// `trap '' TERM` ignores it: that is the user's choice.
    const ALWAYS: u64 = 1 << abi::signal::SIGTERM;
    /// SIGTERM came, trapped or not (stop-2): whatever its trap does,
    /// the shell's end is its session's.
    static TERM_CAME: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

    /// `trap`'s choice for `signal`, told to the kernel. False for one
    /// that cannot be caught or ignored (KILL, STOP), or out of range.
    pub fn set(signal: i32, how: crate::sh::Disposition) -> bool {
        let Ok(signal @ 1..=63) = u64::try_from(signal) else { return false };
        if signal == abi::signal::SIGKILL || signal == abi::signal::SIGSTOP {
            return false;
        }
        let bit = abi::signal::bit(signal);
        let (mut caught, mut ignored) = (TOLD[0].load(Ordering::Relaxed) & !bit, TOLD[1].load(Ordering::Relaxed) & !bit);
        match how {
            crate::sh::Disposition::Catch => caught |= bit,
            crate::sh::Disposition::Ignore => ignored |= bit,
            crate::sh::Disposition::Default => {}
        }
        let told = caught | (ALWAYS & !ignored);
        let entry = if told != 0 { taaj::caught::entry().unwrap_or(0) } else { 0 };
        if taaj::signal_setup(entry, told, ignored, 0).is_err() {
            return false;
        }
        TOLD[0].store(caught, Ordering::Relaxed);
        TOLD[1].store(ignored, Ordering::Relaxed);
        // One that came before it was caught no longer runs a trap.
        CAUGHT.fetch_and(!bit | told, Ordering::AcqRel);
        true
    }

    /// At the shell's start (stop-2): SIGTERM caught (ALWAYS), before
    /// any trap is set.
    pub fn start() {
        set(abi::signal::SIGTERM as i32, crate::sh::Disposition::Default);
    }

    /// Whether SIGTERM came with no trap for it (stop-2): the shell is to
    /// end its programs and itself.
    pub fn ending() -> bool {
        CAUGHT.load(Ordering::Acquire) & ALWAYS & !TOLD[0].load(Ordering::Relaxed) != 0
    }

    /// Whether SIGTERM has come, trapped or not (stop-2).
    pub fn term_came() -> bool {
        TERM_CAME.load(Ordering::Relaxed) || ending()
    }

    /// Whether `trap` asked for `signal` to be caught (stop-1: a hang-up
    /// the shell finds itself, its terminal gone, runs HUP's trap only
    /// if there is one - raised for real, uncaught, it would end the
    /// shell before its EXIT trap).
    pub fn trapped(signal: u64) -> bool {
        signal < 64 && TOLD[0].load(Ordering::Relaxed) & abi::signal::bit(signal) != 0
    }

    /// `signal` as if it had come: its trap runs between commands.
    pub fn mark(signal: u64) {
        if signal < 64 {
            CAUGHT.fetch_or(1 << signal, Ordering::AcqRel);
        }
    }

    /// The lowest signal that came with a trap, taken: one at a time.
    /// An untrapped SIGTERM is left for `ending` (stop-2).
    pub fn take() -> Option<i32> {
        let pending = CAUGHT.load(Ordering::Acquire) & !(ALWAYS & !TOLD[0].load(Ordering::Relaxed));
        if pending == 0 {
            return None;
        }
        let signal = pending.trailing_zeros();
        CAUGHT.fetch_and(!(1 << signal), Ordering::AcqRel);
        if u64::from(signal) == abi::signal::SIGTERM {
            TERM_CAME.store(true, Ordering::Relaxed);
        }
        Some(signal as i32)
    }

    /// Whether a signal with a trap has come and its trap not run yet.
    pub fn trap_pending() -> bool {
        CAUGHT.load(Ordering::Acquire) & !(ALWAYS & !TOLD[0].load(Ordering::Relaxed)) != 0
    }

    /// A signal as `kill` takes it: TERM, SIGTERM, term, or 15.
    pub fn named(name: &str) -> Option<u64> {
        if let Ok(number @ 1..=63) = name.parse::<u64>() {
            return Some(number);
        }
        let upper = name.to_ascii_uppercase();
        let upper = upper.strip_prefix("SIG").unwrap_or(&upper);
        (1..=63).find(|&n| abi::signal::name(n).strip_prefix("SIG") == Some(upper))
    }
}

/// libc's resource numbers (sys/resource.h, Linux's), as `ulimit` asks.
const RLIMIT_DATA: i32 = 2;
const RLIMIT_NOFILE: i32 = 7;
const RLIMIT_AS: i32 = 9;

/// What `trap` asked for SIGINT, the one signal the keyboard shell gets.
#[derive(Clone, Copy, PartialEq, Eq)]
enum IntTrap {
    Default,
    Catch,
    Ignore,
}

/// A redirection as `lineedit::redirect` takes it (j82-shell-1).
fn step(redirection: &sh::Redirection) -> Step<'_> {
    match redirection {
        sh::Redirection::In { fd, path } => Step::In { fd: *fd, path },
        sh::Redirection::Out { fd, path, append } => Step::Out { fd: *fd, path, append: *append },
        sh::Redirection::Copy { fd, to } => Step::Copy { fd: *fd, to: *to },
        sh::Redirection::Close { fd } => Step::Close { fd: *fd },
        sh::Redirection::ReadWrite { fd, path } => Step::ReadWrite { fd: *fd, path },
        sh::Redirection::Here { fd, text } => Step::Here { fd: *fd, text },
    }
}

/// A redirection as typed, near enough, for a job's line (`jobs`): a
/// here-document by its mark alone - its text is not part of the line.
fn shown(redirection: &sh::Redirection) -> String {
    let fd = |fd: u32, usual: u32| if fd == usual { String::new() } else { alloc::format!("{fd}") };
    match redirection {
        sh::Redirection::In { fd: n, path } => alloc::format!(" {}< {path}", fd(*n, 0)),
        sh::Redirection::Out { fd: n, path, append } => alloc::format!(" {}{} {path}", fd(*n, 1), if *append { ">>" } else { ">" }),
        sh::Redirection::Copy { fd: n, to } => alloc::format!(" {}>&{to}", fd(*n, 1)),
        sh::Redirection::Close { fd: n } => alloc::format!(" {}>&-", fd(*n, 1)),
        sh::Redirection::ReadWrite { fd: n, path } => alloc::format!(" {}<> {path}", fd(*n, 0)),
        sh::Redirection::Here { fd: n, .. } => alloc::format!(" {}<<", fd(*n, 0)),
    }
}

/// Errors kept in memory while the output goes elsewhere: they would be
/// kept where nothing reads them.
const MEMORY_ERRORS: &str = "2>&1 inside $(...) or before a |, with the output then sent elsewhere: not at the keyboard - sh -c '...' has it";

/// A pipeline as a line: each command's words, `|` between them, and
/// its redirections (`< in`, `> out`, `2> err`, `2>&1`).
fn line_text(line: &[Command]) -> String {
    let mut text = String::new();
    for (n, command) in line.iter().enumerate() {
        if n > 0 {
            text.push_str(" | ");
        }
        text.push_str(&command.words.join(" "));
        text.push_str(&command.shown);
    }
    text
}

/// `$?` for how a program ended (`report`'s `code`): 0 for success -
/// and for a writer that stopped because its reader went (`yes |
/// head`); 128 + N for one ended by signal N (137 for one the kernel
/// killed, or `kill` stopped); its exit code otherwise, as a byte - 1 if
/// that byte would say success when the code did not.
fn status_of(code: Result<i64, Error>) -> i32 {
    match code {
        Ok(0) | Ok(abi::NO_READER) => 0,
        Ok(abi::KILLED) | Ok(abi::STOPPED) => 128 + abi::signal::SIGKILL as i32,
        Ok(code) if let Some(signal) = abi::signal::of_exit_code(code) => 128 + (signal as i32 & 0x7f),
        Ok(code) => match (code & 0xff) as i32 {
            0 => 1,
            byte => byte,
        },
        Err(_) => 1,
    }
}

impl Shell {
    /// What ran last, as a status: the one a program or a missing
    /// command set (`status`), or 1 for anything else that failed.
    fn outcome(&self) -> i32 {
        match (self.status.get(), self.failed.get()) {
            (0, true) => 1,
            (status, _) => status,
        }
    }

    /// Runs a pipeline the language hands over - or, with `background`
    /// (the list as written), starts it and does not wait. Its status.
    fn run_commands(&self, commands: &[sh::Command], background: Option<&str>) -> i32 {
        let Some(line) = self.commands(commands, background.is_some()) else { return 2 };
        let (Some(first), Some(last)) = (line.first(), line.last()) else { return 0 };
        if background.is_some() {
            // The shell's own commands are this code, running now:
            // they are over before "do not wait" could mean anything.
            // `run` and `with` start a program, which is what the &
            // is then for. (First in a pipeline one runs to its end,
            // and the & is for the programs after it.)
            if let ([only], false) = (line.as_slice(), matches!(name(first), "run" | "with")) {
                if only.here.is_none() && own_name(only).is_some() {
                    tell!(self, "{} is one of the shell's own commands: it cannot run in the background\n", name(only));
                    return 1;
                }
            }
            // Inside $(...), or first in a pipeline, the output is kept
            // in memory for whoever reads it next: a job still writing
            // after that would be writing to nobody.
            if matches!(self.redirection.borrow().output, Some(Sink::Memory)) {
                tell!(self, "&: not inside $(...), or before a | - what it printed would have nowhere to go\n");
                return 2;
            }
            let watched: usize = 1 + self.jobs.borrow().iter().map(|job| job.processes.len() + 1).sum::<usize>();
            if watched + line.len() + 1 > WATCHED_MAX {
                self.tell(b"too many jobs are running: end one first (jobs, kill N)\n");
                return 1;
            }
        }
        // The first command's input, the last's output and errors, as
        // the line's; what did not change is carried in. Every file any
        // of them names is made first, in order, as a Unix shell opens
        // them before it starts the programs. (A command before the last
        // has its errors to itself: `run_pipeline` gives them.)
        let (output_now, errors_now) = {
            let redirection = self.redirection.borrow();
            (Place::of(&redirection.output), Place::of(&redirection.errors))
        };
        let output = (last.output != output_now).then(|| last.output.sink());
        let errors = (last.errors != errors_now).then(|| last.errors.sink());
        let files: Vec<(String, bool)> = line.iter().flat_map(|command| command.files.iter().cloned()).collect();
        let saved = match self.redirected(first.input.as_ref(), output, errors, &files) {
            Ok(saved) => saved,
            Err(why) => {
                tell!(self, "{why}\n");
                return 1;
            }
        };
        if let Some(text) = background {
            let mut redirection = self.redirection.borrow_mut();
            redirection.background = true;
            redirection.text = String::from(text);
        } else {
            // The language hands over no text for a line it waits for:
            // the words, as `jobs` will show them after a Ctrl+Z.
            self.redirection.borrow_mut().text = line_text(&line);
        }
        self.failed.set(false);
        self.status.set(0);
        // The job's group (K100): made for the outermost line only - a
        // subshell's or a function's commands are the same job.
        let job_group = match self.job_group.get() {
            None => taaj::sched_group_create(None).ok(),
            Some(_) => None,
        };
        if let Some(group) = job_group {
            self.job_group.set(job_group);
            // Its place at the terminal before its first program starts
            // (K45's SIGTTOU, k45-2): behind for a line run with `&`, and
            // whether `stty tostop` is on - on the group, which every
            // program of the line, and every program they start, reads.
            let background = self.redirection.borrow().background;
            let _ = taaj::job_terminal_set(group, place_word(background, self.tostop.get()));
        }
        match line.as_slice() {
            // A subshell, `( ... )`: the language, here.
            [only] if let Some(copy) = &only.here => {
                let status = self.run_copy(copy, &only.words, &only.environment);
                self.failed.set(status != 0);
                self.status.set(status);
            }
            [only] => self.run_words(&only.words, &only.environment),
            several => self.run_pipeline(several),
        }
        // Its programs hold the group now; the shell lets go of its own
        // handle (a background job's group lives as long as they do).
        if let Some(group) = job_group {
            self.job_group.set(None);
            let _ = taaj::close(group);
        }
        let status = self.outcome();
        match self.restore(saved) {
            false if status == 0 => 1,
            _ => status,
        }
    }

    /// The language's commands as this shell runs them (`Command`).
    /// None - said - for what it cannot run: a redirection it does not
    /// have, or an input anywhere but first or an output file anywhere
    /// but last. Each keeps its environment (`export`, `NAME=value
    /// COMMAND`), which its program is given (shell-env-1; until then
    /// such a line was refused, rather than run without).
    ///
    /// Each command's redirections are applied left to right
    /// (`lineedit::redirect`, j82-shell-1), against where the line's
    /// output and errors go now - before `run_commands` changes them:
    /// `ls 2>&1 > f` sends the errors to the screen, `ls > f 2>&1` to f.
    fn commands(&self, commands: &[sh::Command], background: bool) -> Option<Vec<Command>> {
        let last = commands.len().saturating_sub(1);
        let (output_now, errors_now) = {
            let redirection = self.redirection.borrow();
            (Place::of(&redirection.output), Place::of(&redirection.errors))
        };
        let here = self.directory.borrow().clone();
        let mut line = Vec::new();
        for (n, command) in commands.iter().enumerate() {
            let mut out = Command { environment: command.environment.clone(), ..Command::default() };
            match &command.shell {
                // First, in the foreground (or before a | in the
                // background): run here, its output kept. Alone in the
                // background it must run beside the shell: the program.
                Some(copy) if n == 0 && !(background && commands.len() == 1) => {
                    out.words = command.words.clone();
                    out.here = Some(copy.clone());
                }
                // As libc's sh_system.rs starts a copy: the functions,
                // then the script; $0; then the words as $1 on.
                Some(copy) => {
                    out.words = alloc::vec![String::from("sh"), String::from("-c"), alloc::format!("{}{}", copy.functions, copy.script), copy.zero.clone()];
                    out.words.extend(command.words.iter().cloned());
                }
                None => out.words = command.words.clone(),
            }
            let resolved = match lineedit::redirect::resolve(command.redirections.iter().map(step)) {
                Ok(resolved) => resolved,
                Err(why) => {
                    tell!(self, "{why}\n");
                    return None;
                }
            };
            if resolved.input.is_some() && n > 0 {
                self.tell(b"only the first command of a pipeline can take its input from a file or a here-document\n");
                return None;
            }
            // Its own output, before its redirections: the next command,
            // or - for the last - wherever the line's goes.
            let own = if n == last { output_now.clone() } else { Place::Pipe };
            let place = |target: &Target| match target {
                Target::Output => own.clone(),
                Target::Errors => errors_now.clone(),
                Target::File(name) => Place::File(path::resolve(&here, name)),
            };
            out.output = place(&resolved.output);
            out.errors = place(&resolved.errors);
            if out.output != own && n != last {
                self.tell(b"only the last command of a pipeline can send its output to a file, or to standard error\n");
                return None;
            }
            out.input = resolved.input;
            out.files = resolved.files;
            out.shown = command.redirections.iter().map(shown).collect();
            line.push(out);
        }
        // Errors kept in memory go into the line's output - only if that
        // is kept in memory too (`redirected` says the same).
        let kept = line.last().is_some_and(|command| command.output == Place::Memory);
        if !kept && line.iter().any(|command| command.errors == Place::Memory) {
            tell!(self, "{MEMORY_ERRORS}\n");
            return None;
        }
        Some(line)
    }

    /// Runs a copy of the language here, in this shell: a builtin or a
    /// compound command first in a pipeline, a subshell, `$(...)`. Like
    /// a Unix shell's fork, it has the functions and the exported
    /// variables, and what it changes of its own - variables, the
    /// current directory - is its own: `(cd /tmp; ls)` and `$(cd x;
    /// pwd)` leave this shell where it was. Its status.
    fn run_copy(&self, copy: &sh::Copy, words: &[String], environment: &[String]) -> i32 {
        if self.copies.get() >= COPIES_MAX {
            tell!(self, "the shell's copies are {COPIES_MAX} deep, inside one another: stopped (a function that calls itself in $(...)?)\n");
            return 2;
        }
        self.copies.set(self.copies.get() + 1);
        let directory = self.directory.borrow().clone();
        // The mask too is the copy's own (J122): `(umask 077; ...)`
        // leaves this shell's as it was, as a Unix shell's fork does.
        let umask = self.umask.get();
        let mut language = sh::Shell::new(Keyboard { shell: self }, environment, copy.zero.clone(), words.to_vec());
        let status = language.run(&alloc::format!("{}{}", copy.functions, copy.script));
        *self.directory.borrow_mut() = directory;
        self.umask.set(umask);
        self.copies.set(self.copies.get() - 1);
        status
    }

    /// `$(COMMAND)`: what it printed, and its status. Its output is kept
    /// in memory, as an own command's first in a pipeline is - up to
    /// KEPT_MAX, and said if there was more. As bytes: text or not is
    /// for the caller (`Keyboard::capture`, `capture_bytes`).
    fn capture(&self, command: &sh::Command) -> (Vec<u8>, i32) {
        let previous = self.redirection.replace(Redirection { output: Some(Sink::Memory), ..Redirection::default() });
        let status = match &command.shell {
            Some(copy) => self.run_copy(copy, &command.words, &command.environment),
            None => self.run_commands(core::slice::from_ref(command), None),
        };
        let done = self.redirection.replace(previous);
        if done.overflowed {
            tell!(self, "$(...): more than {} KiB of output; the rest was dropped\n", KEPT_MAX / 1024);
        }
        (done.kept, status)
    }

    /// The paths that match a wildcard (sh::glob), from the directories
    /// the file service lists.
    fn glob(&self, pattern: &str) -> Vec<String> {
        let Some(files) = self.look.as_ref().or(self.files.as_ref()) else { return Vec::new() };
        let here = self.directory.borrow().clone();
        sh::glob(pattern, &mut |directory: &str| {
            let path = path::resolve(&here, if directory.is_empty() { "." } else { directory });
            let mut names = Vec::new();
            files.list(&path, |name, kind, _| names.push((String::from(name), kind == Kind::Directory))).ok()?;
            Some(names)
        })
    }

    /// What `path` is, for `test -f` and the like; None if it is not
    /// there (or cannot be asked).
    fn kind(&self, name: &str) -> Option<sh::Kind> {
        let path = path::resolve(&self.directory.borrow(), name);
        let files = self.look.as_ref().or(self.files.as_ref())?;
        match files.stat(&path).ok()? {
            (Kind::Directory, _) => Some(sh::Kind::Directory),
            (Kind::File, size) => Some(sh::Kind::File { size }),
            (Kind::Symlink | Kind::Socket, _) => None,
        }
    }

    /// What a path typed at the prompt names, for its colour
    /// (k268-paths-1): a command named by a path red if it is missing or
    /// a directory, an argument underlined if it is there. None if not
    /// known - the file service did not answer, or refused for another
    /// reason - and then the path keeps the colour it had before this
    /// branch. A look-up waits PATH_PATIENCE at most; one not answered
    /// in it turns them off until the next line, so a slow service never
    /// holds the keys up for more than one wait.
    fn path_kind(&self, name: &str) -> Option<lineedit::PathKind> {
        if self.paths_off.get() {
            return None;
        }
        let path = path::resolve(&self.directory.borrow(), name);
        let files = self.look.as_ref().or(self.files.as_ref())?.impatient(PATH_PATIENCE);
        match files.stat(&path) {
            Ok((Kind::Directory, _)) => Some(lineedit::PathKind::Directory),
            Ok((Kind::File | Kind::Symlink | Kind::Socket, _)) => Some(lineedit::PathKind::File),
            Err(FileError::Refused(taaj::files::Status::NotFound | taaj::files::Status::NotDirectory)) => Some(lineedit::PathKind::Missing),
            Err(FileError::Unreachable(taaj::Error::TimedOut)) => {
                self.paths_off.set(true);
                println!("[shell] a path's look-up took over {} ms: paths not coloured until the next line", PATH_PATIENCE * 1000 / abi::TICKS_PER_SECOND);
                None
            }
            Err(_) => None,
        }
    }

    /// A script's text, for `source` and `.`: SCRIPT_MAX at most, and
    /// text (UTF-8). Why not, if it cannot be had.
    fn read_file(&self, name: &str) -> Result<String, String> {
        let path = path::resolve(&self.directory.borrow(), name);
        let files = self.look.as_ref().or(self.files.as_ref()).ok_or_else(|| String::from("no file service"))?;
        match files.stat(&path) {
            Ok((Kind::File | Kind::Symlink, size)) if size <= SCRIPT_MAX => {}
            Ok((Kind::File | Kind::Symlink, _)) => return Err(alloc::format!("longer than {} KiB", SCRIPT_MAX / 1024)),
            Ok((Kind::Directory, _)) => return Err(String::from("is a directory")),
            Ok((Kind::Socket, _)) => return Err(String::from("is a socket")),
            Err(error) => return Err(String::from(error.describe())),
        }
        let mut script = Vec::new();
        let mut longer = false;
        // The size was asked before: a file growing while it is read
        // still gives no more than SCRIPT_MAX.
        files
            .read(&path, |piece| {
                if script.len() + piece.len() <= SCRIPT_MAX as usize {
                    script.extend_from_slice(piece);
                } else {
                    longer = true;
                }
            })
            .map_err(|error| String::from(error.describe()))?;
        if longer {
            return Err(alloc::format!("longer than {} KiB", SCRIPT_MAX / 1024));
        }
        String::from_utf8(script).map_err(|_| String::from("not text (not UTF-8)"))
    }

    /// A line of standard input, for `read`: from the file or the output
    /// the command was given (the file is read whole the first time,
    /// SCRIPT_MAX at most, and then a line at a time), or typed. None at
    /// the end - or for Ctrl+C or Ctrl+D at the keyboard.
    fn read_line(&self) -> Option<String> {
        let supply = self.redirection.borrow_mut().input.take();
        let mut bytes = match supply {
            Some(Supply::File(path)) => {
                let files = self.look.as_ref().or(self.files.as_ref())?;
                let mut bytes = Vec::new();
                let mut longer = false;
                let read = files.read(&path, |piece| {
                    if bytes.len() + piece.len() <= SCRIPT_MAX as usize {
                        bytes.extend_from_slice(piece);
                    } else {
                        longer = true;
                    }
                });
                if let Err(error) = read {
                    tell!(self, "read: {}: {}\n", path::display(&path), error.describe());
                    return None;
                }
                if longer {
                    tell!(self, "read: {}: longer than {} KiB - read it with a program (cat FILE | ...)\n", path::display(&path), SCRIPT_MAX / 1024);
                    return None;
                }
                bytes
            }
            Some(Supply::Memory(bytes)) => bytes,
            Some(Supply::Keyboard) | None => return self.typed_line(),
        };
        if bytes.is_empty() {
            self.redirection.borrow_mut().input = Some(Supply::Memory(bytes));
            return None;
        }
        let line = match bytes.iter().position(|&byte| byte == b'\n') {
            Some(end) => {
                let rest = bytes.split_off(end + 1);
                bytes.truncate(end);
                core::mem::replace(&mut bytes, rest)
            }
            None => core::mem::take(&mut bytes),
        };
        // What is left is the next `read`'s.
        self.redirection.borrow_mut().input = Some(Supply::Memory(bytes));
        Some(String::from_utf8_lossy(&line).into_owned())
    }

    /// A line typed at the keyboard, for `read` at the prompt. Ctrl+C
    /// gives none and stops the line (`interrupt`); Ctrl+D at the start
    /// of the line - the end of input - gives none.
    fn typed_line(&self) -> Option<String> {
        let mut line = Vec::new();
        let mut input = [0u8; PIECE_MAX];
        loop {
            let n = self.next_key(&mut input).ok()?;
            match &input[..n] {
                CTRL_C => {
                    self.interrupt.set(true);
                    return None;
                }
                CTRL_D if line.is_empty() => return None,
                CTRL_D => {}
                [typed @ .., b'\n'] => {
                    line.extend_from_slice(typed);
                    line.truncate(LINE_MAX);
                    return Some(String::from_utf8_lossy(&line).into_owned());
                }
                typed => {
                    line.extend_from_slice(typed);
                    line.truncate(LINE_MAX);
                }
            }
        }
    }

    /// Whether Ctrl+C was pressed since the line began - asked by the
    /// language at each turn of a loop and each call of a function, so
    /// that `while :; do :; done` can be stopped: it starts no program
    /// for Ctrl+C to stop, and the shell is not waiting for keys. What
    /// else was typed meanwhile is kept for later, as `attend` keeps it.
    fn interrupted(&self) -> bool {
        if self.interrupt.replace(false) {
            return true;
        }
        let mut input = [0u8; PIECE_MAX];
        while let Ok(Some(_)) = taaj::poll(&[self.keys]) {
            match taaj::receive(self.keys, &mut input, &mut []) {
                Ok((n, _)) if &input[..n] == CTRL_C => {
                    // What was typed before it was for the line being
                    // stopped, not for the next.
                    self.typed_ahead.borrow_mut().clear();
                    return true;
                }
                // A size (winch-1), while the language runs with no
                // program started: only kept - there is no job to tell,
                // and no line of the editor's on the screen.
                Ok((n, _)) if abi::stream::resized(&input[..n]).is_some() => {
                    if let Some(size) = abi::stream::resized(&input[..n]) {
                        self.resized(size, None);
                    }
                }
                Ok((n, _)) => {
                    // The panel's menu (K119): a command line, as attend
                    // makes it.
                    // A path Ctrl+clicked (K274): started at once.
                    let piece = match self.marked_line(&input[..n]) {
                        Some(line) => line.into_bytes(),
                        None if is_marked(&input[..n]) => continue,
                        None => input[..n].to_vec(),
                    };
                    let mut typed = self.typed_ahead.borrow_mut();
                    if typed.len() < TYPED_AHEAD_MAX {
                        typed.push_back(piece);
                    }
                }
                Err(_) => return false,
            }
        }
        false
    }

    /// The command line a marked piece of keys stands for: the panel's
    /// LAUNCH (K119) - the program, in the background but `terminal`.
    /// None for keys that are not one - and for the terminal's OPEN
    /// (K274), a path Ctrl+clicked, whose program is started here at
    /// once, never as a line (edit-3: `open_clicked`).
    fn marked_line(&self, piece: &[u8]) -> Option<String> {
        // The first pane's kept directory (term-20), told by the terminal
        // after the shell started: taken only before any line has run -
        // after one, the user is somewhere on purpose.
        if piece.starts_with(abi::stream::START_IN) {
            match abi::stream::start_in(piece) {
                Some(directory) if !self.ran_a_line.get() => match self.chdir(directory) {
                    Ok(()) => {
                        println!("[shell] started in {}, the terminal's kept directory", directory.escape_debug());
                        self.moved_at_start.set(true);
                    }
                    Err(why) => println!("[shell] the terminal's kept directory {}: {why} - staying", directory.escape_debug()),
                },
                Some(_) => println!("[shell] the terminal's kept directory came after a line was run: staying"),
                None => {}
            }
            return None;
        }
        // A new pane's shell (K271): no line - started here, now, even
        // while a program has the keys.
        if let Some(directory) = abi::stream::pane_asked(piece) {
            self.open_pane(directory, piece.len() > abi::stream::PANE.len());
            return None;
        }
        // The desktop's own (desktop-basics-1). The menu's power group:
        // `poweroff`, `reboot` or `suspend`, the shell's own builtins at
        // once, even while a program has the keys - the same path to
        // init, the shell's rights, nothing of the display's (Restart and
        // Shut down were asked about in the display first).
        // The kept wallpaper's setting changed: `wallpaper` started, as
        // at boot, without a line.
        if let Some(command) = abi::stream::desktop_asked(piece) {
            println!("[shell] the panel asked for {command}");
            // Done here, not given back as a line: a line would be
            // joined to whatever was half typed at the prompt (`ls` and
            // `reboot` make `lsreboot`), or wait behind a program still
            // running and switch the machine off minutes after the
            // question (the review of desktop-basics-1). The builtins
            // themselves: the same path and rights as typed.
            match command {
                "wallpaper" => self.start_wallpaper(false),
                "suspend" => self.ask_power(abi::power::ASK_SUSPEND),
                "poweroff" | "reboot" => self.power(command == "poweroff"),
                _ => {}
            }
            return None;
        }
        // A menu entry or desktop icon that opens a path (desktop-basics-1,
        // the samples' folder): opened as a Ctrl+clicked path is - its
        // program chosen by what it is, the path an argument of its own.
        if let Some(path) = abi::stream::launched_path(piece) {
            println!("[shell] the panel asked to open {}", path.escape_debug());
            self.open_clicked(path);
            return None;
        }
        // A console program (ui-polish-1): in a terminal of its own, as
        // `terminal --run NAME` typed.
        if let Some(name) = abi::stream::launched_in_terminal(piece) {
            let line = alloc::format!("terminal --run {name}\n");
            println!("[shell] the panel asked for {name} in a new terminal: \"{}\"", line.trim_end());
            return Some(line);
        }
        if let Some(name) = abi::stream::launched(piece) {
            let line = if name == "terminal" { alloc::format!("{name}\n") } else { alloc::format!("{name} &\n") };
            println!("[shell] the panel asked for {name}: \"{}\"", line.trim_end());
            return Some(line);
        }
        let path = abi::stream::opened(piece)?;
        self.open_clicked(path);
        None
    }

    /// A path Ctrl+clicked in the terminal (K274): its program started at
    /// once, in the background, with the path - and its place, edit-3's
    /// `+LINE:COLUMN` - as arguments of their own. Never a command line:
    /// the path is a program's output, and the language would read a
    /// `;` or a `$(...)` in it (`gui::terminal::open_link` decides).
    fn open_clicked(&self, path: &str) {
        let Some(files) = self.look.as_ref().or(self.files.as_ref()) else { return };
        let (program, arguments) = match gui::terminal::open_link(path, |p| files.stat(p).map(|(kind, _)| kind == Kind::Directory)) {
            Ok(found) => found,
            Err(gui::terminal::NotOpened::Control) => {
                println!("[shell] the terminal asked to open a path with a control character in it: refused");
                say!(self, "open: a path with a control character in it is not opened\n");
                return;
            }
            Err(gui::terminal::NotOpened::NotAbsolute) => {
                println!("[shell] the terminal asked to open a path not starting with '/': refused");
                return;
            }
            Err(gui::terminal::NotOpened::Missing(error)) => {
                say!(self, "open {path}: {}\n", error.describe());
                return;
            }
        };
        let image = match self.program_image(program) {
            Ok(Some(image)) => image,
            Ok(None) => return say!(self, "open {path}: there is no {program}\n"),
            Err(why) => return say!(self, "open {path}: {program} {why}\n"),
        };
        // A job behind, as `&` makes one (K45's SIGTTOU): a group of its
        // own, its word set before it starts, as a line's (k45-2). Not
        // inside a line, so no line's group is in the way.
        let made = match self.job_group.get() {
            None => taaj::sched_group_create(None).ok(),
            Some(_) => None,
        };
        if let Some(group) = made {
            let _ = taaj::job_terminal_set(group, place_word(true, self.tostop.get()));
            self.job_group.set(Some(group));
        }
        let started = self.start(program, &arguments, Some(image), Grant::Usual, Output::Screen, Stdin { channel: None, keyboard: false });
        let group = self.job_group_copy();
        if let Some(made) = made {
            self.job_group.set(None);
            let _ = taaj::close(made);
        }
        let Some(process) = started else {
            return;
        };
        println!("[shell] the terminal asked to open {path}: {program} started, its arguments {arguments:?}");
        // A job, as `&` makes one: `jobs` lists it, its end is said.
        let text = core::iter::once(program).chain(arguments.iter().map(String::as_str)).collect::<Vec<_>>().join(" ");
        let mut jobs = self.jobs.borrow_mut();
        let number = jobs.iter().map(|job| job.number).max().unwrap_or(0) + 1;
        tell!(self, "[{number}] {text}\n");
        jobs.push(Job::new(number, text, alloc::vec![String::from(program)], alloc::vec![process], None, None, None, Vec::new(), group));
    }

    /// The two clocks `time` reads: the ticks since boot, and the work
    /// the CPUs have done (if this shell may ask).
    fn clocks(&self) -> (u64, Option<u64>) {
        let busy = self.system.and_then(|system| taaj::system_info(system).ok()).map(|info| info.busy_ticks);
        (taaj::ticks(), busy)
    }

    /// Says how long since `clocks` gave `started`. Ticks are 10 ms
    /// apart: good for "is it slow", no finer. Two clocks: the time that
    /// passed, and the work the CPUs did in it. With one CPU the second
    /// cannot be more than the first; with four, four programs at once
    /// make it four times as much. A shell without the system handle
    /// still times things, with the one clock everyone may read.
    fn say_time(&self, started: (u64, Option<u64>)) {
        let (start, busy) = started;
        let hundredths = taaj::ticks() - start;
        match (busy, self.system.and_then(|system| taaj::system_info(system).ok())) {
            (Some(busy), Some(info)) => {
                let worked = info.busy_ticks - busy;
                say!(
                    self,
                    "took {}.{:02} s; the {} worked for {}.{:02} s in all\n",
                    hundredths / 100,
                    hundredths % 100,
                    cpus_text(info.cpus),
                    worked / 100,
                    worked % 100
                );
            }
            _ => say!(self, "took {}.{:02} s\n", hundredths / 100, hundredths % 100),
        }
    }
}

/// The name of a command of a pipeline: its first word - "" for a
/// compound command run here (`Command::here`), which may have none.
fn name(command: &Command) -> &str {
    command.words.first().map_or("", String::as_str)
}

/// The name of `command` if it is one of the shell's own (OWN_COMMANDS).
fn own_name(command: &Command) -> Option<&str> {
    Some(name(command)).filter(|name| OWN_COMMANDS.contains(name) && !profiler(&command.words))
}

/// Two things have the name `profile`: the shell's own command, the
/// power profile (K246: `profile`, `profile saver`), and the program on
/// the disk, where the CPUs' time goes (K140: `profile -s 2`). An option
/// says it is the program's: a power profile's name never begins with
/// a '-'. (The command took the name from the program: profile64-test,
/// night-b19.)
fn profiler(words: &[String]) -> bool {
    matches!(words, [name, option, ..] if name == "profile" && option.starts_with('-'))
}

/// A program's name as a label for the registry's log: the last part
/// of a path, with whatever a label may not hold made a '-'.
fn label(name: &str) -> String {
    let last = name.rsplit('/').next().unwrap_or(name);
    let label: String = last
        .chars()
        .take(registry::protocol::NAME_MAX)
        .map(|c| if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-' { c } else { '-' })
        .collect();
    if label.is_empty() { String::from("program") } else { label }
}

/// Closes handles the shell has no more use for.
/// A channel holding the mask `mask` alone (abi::descriptors::MASK,
/// J122), its sending end closed - None for 022, which a program starts
/// with anyway, or if it could not be made (the program then starts
/// with 022).
fn mask_channel(mask: u32) -> Option<Handle> {
    if mask & 0o777 == 0o022 {
        return None;
    }
    let (ours, theirs) = taaj::channel_create().ok()?;
    let mut message = [0u8; 4];
    let sent = abi::descriptors::Entry::Mask { mask: (mask & 0o777) as u16 }.encode(&mut message).is_some_and(|n| taaj::send(ours, &message[..n], &[]).is_ok());
    let _ = taaj::close(ours);
    if sent {
        Some(theirs)
    } else {
        let _ = taaj::close(theirs);
        None
    }
}

fn close_all(handles: impl IntoIterator<Item = Handle>) {
    for handle in handles {
        let _ = taaj::close(handle);
    }
}

/// `files` with its private root open (`Files::open_private_root`).
fn private_root_now(files: Files) -> Files {
    files.open_private_root();
    files
}

fn main() -> i64 {
    // Everything the shell works with, asked for by name. Only the
    // keyboard is needed: without the others there is less it can do,
    // and it says so when asked to.
    //
    // An extra terminal's shell (K?-more-terminals) was started by
    // another shell, with its services as a flagged handle, and its keys
    // and screen as its standard input and output: its names have no
    // "keys" or "display".
    // Taken: what the shell says for the record (`println!`) goes to the
    // log, as the first shell's does, not onto its screen.
    let (own_keys, own_screen) = taaj::take_standard_streams();
    let extra = own_keys.is_some() && own_screen.is_some();
    let services = if extra { taaj::services() } else { None }.unwrap_or_else(|| Services::new(taaj::bootstrap()));
    let service = |name: &str| services.lookup(name).ok();
    // A mount only for a service in the shell's namespace: asking for
    // one it was not given (/system's "packages") would only put a
    // refusal in the registry's log at every start.
    let given = services.list().unwrap_or_default();
    let mount = |name: &str| if given.iter().any(|known| known == name) { service(name) } else { None };
    let keys = match if extra { own_keys } else { services.lookup("keys").ok() } {
        Some(keys) => keys,
        None => {
            println!("[shell] no keyboard");
            return 1;
        }
    };
    let shell = Shell {
        keys,
        typed_ahead: RefCell::new(VecDeque::new()),
        hung_up: Cell::new(false),
        told_directory: RefCell::new(None),
        ran_a_line: Cell::new(false),
        moved_at_start: Cell::new(false),
        paths_off: Cell::new(false),
        screen: if extra { own_screen } else { service("display") },
        init: service("init"),
        power: service("init.power"),
        system: service("system"),
        // Each with every mount the programs it starts have (taaj::MOUNTS:
        // /tmp, /mnt, /dev, /system, /proc), to change or to read: `cd
        // /tmp`, `> /dev/null`, `echo /mnt/*.txt` here mean what they
        // mean there. (/mnt was left out, so wildcards and `cd` did not
        // reach into it.)
        // Their private roots (j115-13) opened now, not at the fourth
        // path request: the shell lives as long as its window, and a
        // twin opened part-way through boot64-test - `files`' at the
        // first `> out` - was one channel more at its last `ps` than at
        // its first (`Files::open_private_root`).
        files: service("files").map(|files| private_root_now(taaj::with_mounts(Files::new(files), mount, false))),
        command_watches: RefCell::new(Vec::new()),
        disk: service("disk.look").map(Disk::new),
        look: service("files.look").map(|look| private_root_now(taaj::with_mounts(Files::new(look), mount, true))),
        signed: RefCell::new(None),
        wallpaper: Cell::new(None),
        directory: RefCell::new(String::new()),
        redirection: RefCell::new(Redirection::default()),
        jobs: RefCell::new(Vec::new()),
        failed: Cell::new(false),
        job_group: Cell::new(None),
        tostop: Cell::new(false),
        status: Cell::new(0),
        timings: RefCell::new(Vec::new()),
        umask: Cell::new(0o022),
        children_ns: Cell::new(0),
        copies: Cell::new(0),
        interrupt: Cell::new(false),
        int_trap: Cell::new(IntTrap::Default),
        int_caught: Cell::new(false),
        statuses: RefCell::new(None),
        extra,
        read_unsent: Cell::new(false),
        given: Cell::new(None),
        session: RefCell::new(None),
        exit_warned: Cell::new(false),
        terminals: RefCell::new(Vec::new()),
        editor: RefCell::new(lineedit::Editor::new()),
        columns: Cell::new(0),
        at_prompt: Cell::new(false),
        continued: RefCell::new(String::new()),
        // Last: the lookups above borrow it, and this moves it.
        services,
    };
    // The language (J82): one for the session, so that variables and
    // functions defined on one line are there on the next. $0 is "shell".
    // No variables to begin with - none exported, so the programs
    // started here get an environment only when the user exports a
    // variable or puts `NAME=value` before a command (shell-env-1);
    // $HOME not set, so `cd` alone goes to the root, as it always has
    // here.
    // One exception (winch-1): TERM, when whoever started the shell gave
    // one - an SSH session's pty, from the client's pty-req - stays, and
    // exported, as sshd's are on Unix: the far end's terminal reads what
    // is sent, so its name is the right one, and a program there may ask.
    // Only a name terminfo could have (`input::pty::term_name`).
    // And who and where (m4-all-1): HOME, USER and LOGNAME, which logind
    // gives a log-in's shell (K185) as login(1) does - without them
    // `echo $USER` said nothing over SSH (sshkeys64). The console's
    // shell is given none, so its `cd` alone still goes to the root. The
    // rest of the environment is not read, as before.
    // Read once (the arguments come in one message): its arguments too,
    // for `terminal --run NAME`'s shell (ui-polish-1).
    let given_line = taaj::command_line();
    let given_arguments = given_line.arguments;
    let given_environment = given_line.environment;
    let term_given: Option<String> = given_environment
        .iter()
        .filter_map(|entry| entry.strip_prefix("TERM="))
        .find_map(|name| input::pty::term_name(name.as_bytes()).map(String::from));
    let mut environment: Vec<String> = term_given.iter().map(|name| alloc::format!("TERM={name}")).collect();
    for name in ["HOME", "USER", "LOGNAME"] {
        let prefix = alloc::format!("{name}=");
        if let Some(entry) = given_environment.iter().find(|entry| entry.starts_with(&prefix) && entry.len() > prefix.len()) {
            environment.push(entry.clone());
        }
    }
    // LANGUAGE (K307, i18n-1): the machine's `language` setting, for C
    // programs' gettext - Rust programs ask settingsd themselves
    // (taaj::intl). Exported only when it asks for a language other
    // than English, as the entries intl takes (`wanted`: checked names,
    // at most 8), so an English machine's environment is as before.
    // Not LANG: setlocale's C/UTF-8 is not the language. A quarter of a
    // second at most, and nothing when settingsd is not there yet.
    if let Ok(Some(value)) = taaj::settings::get(taaj::intl::SETTING, taaj::intl::PATIENCE / 4) {
        let wanted = intl::language::wanted(&value);
        if !wanted.is_empty() {
            let entry = alloc::format!("LANGUAGE={}", wanted.join(":"));
            println!("[shell] {entry}, from the language setting");
            environment.push(entry);
        }
    }
    let mut language = sh::Shell::new(Keyboard { shell: &shell }, &environment, String::from("shell"), Vec::new());
    language.set_interactive(true);
    // SIGTERM caught from the start (stop-2): the session's end, passed on
    // to what the shell starts before the shell ends.
    signals::start();
    // TERM (K269): what the terminal understands - `taaj` since
    // term-taaj-1, TheTaaJ's own terminfo entry (/system/share/terminfo/
    // t/taaj, terminfo/taaj.ti), which says what `console::Grid` reads
    // (the list: docs/terminal.md) - xterm-256color's sequences where they
    // are the same, the left and right margins (smglr) xterm-256color's
    // entry leaves out, and none of what the grid does not draw. Every
    // shell writes to `term`: the console's, a terminal's, a pane's. The
    // shell's own variable, not exported. Since
    // shell-env-1 an exported one would reach every program started
    // here, and some change what they print for a terminal they know of
    // (colours): exporting it is its own step, with the tests that read
    // programs' output looked at first. Scripts, and the copies `sh -c`
    // makes, read it as $TERM. Unless the environment gave one (above).
    match &term_given {
        Some(name) => println!("[shell] TERM={name}, as the terminal said"),
        None => {
            language.run(&alloc::format!("TERM={}", input::pty::OWN_TERM));
        }
    }
    // The greeting and the prompt first, then "ready" in the log: the
    // tests start typing when they see "ready", and the terminal shows
    // what is typed at once. Said the other way round, a key could reach
    // the screen before the greeting - "cWelcome to TheTaaJ" on its
    // first row, which gui-test.sh selects (sched-wake-idle's bug 3).
    // With users (K108, users-3): the first terminal's shell asks who is
    // there, and starts their own; it never shows its prompt. With none,
    // it goes on as it always has.
    if !shell.extra && shell.log_in() {
        shell.end_children();
        return 0;
    }
    shell.screen_only(b"Welcome to TheTaaJ. Type help for the commands.\n\n");
    // The lines typed before, and the start file (J83): before the
    // prompt, so that what .shrc says comes before it. A file service
    // not up yet: neither, this time.
    shell.load_history();
    // The directory it was started in (shell-16): a new tab's or pane's
    // shell, or one typed, starts where the shell that started it was,
    // as a Unix shell does. Given as every program is told it
    // (abi::startup::DIRECTORY); the first shell is given none. One that
    // is not a directory now - removed meanwhile - is the root, said.
    if let Some(given) = taaj::start_directory() {
        let wanted = path::resolve("", &given);
        if !wanted.is_empty() {
            match shell.chdir(&wanted) {
                // Escaped (term-18): a directory may hold anything but
                // '/' and NUL, and the log is a line each.
                Ok(()) => println!("[shell] started in {}", alloc::format!("{}", path::display(&wanted)).escape_debug()),
                Err(why) => println!("[shell] started in {}: {why} - in / instead", alloc::format!("{}", path::display(&wanted)).escape_debug()),
            }
        }
    }
    // Before .shrc, which may `cd` elsewhere: /.shrc, wherever it starts.
    if shell.read_file(&alloc::format!("/{START_FILE}")).is_ok() {
        println!("[shell] running /{START_FILE}");
        run_line(&shell, &mut language, &alloc::format!(". /{START_FILE}"));
        if language.take_exit().is_some() {
            shell.tell(b"exit in /.shrc: the shell stays\n");
        }
    }
    shell.begin_line(&mut language, false);
    if extra {
        println!("[shell] ready in another terminal (process {})", taaj::process_id());
        // `terminal --run NAME` (ui-polish-1): NAME run first, as if
        // typed - its own manifest's grants, its signature checked - and
        // the shell stays when it ends, for its next command.
        if let [run, name] = &given_arguments[..] {
            if run == "--run" && abi::stream::launched_in_terminal(alloc::format!("\0launch\0+{name}").as_bytes()).is_some() {
                println!("[shell] running {name}, as the terminal was asked");
                shell.write(alloc::format!("{name}\n").as_bytes());
                run_line(&shell, &mut language, name);
                shell.begin_line(&mut language, false);
            }
        }
    } else {
        println!("[shell] ready - type a command (try help)");
        shell.tell_installed();
        shell.start_wallpaper(true);
    }

    // What the terminal sends at the prompt: keys, one at a time, for
    // the editor (J83). Ctrl+C (the terminal's) drops the line. A whole
    // line in one piece is not a key: the panel's menu asking for a
    // program (K119), or a line the terminal edited while a program ran
    // - shown already, and run as it is.
    let mut input = [0u8; PIECE_MAX];
    loop {
        shell.at_prompt.set(true);
        let next = shell.next_key(&mut input);
        shell.at_prompt.set(false);
        let n = match next {
            Ok(n) => n,
            Err(Error::PeerClosed) => {
                println!("[shell] the keyboard driver is gone");
                // A hang-up (stop-1): the terminal's window or pane was
                // closed. HUP's trap runs, if there is one, and every
                // job still running gets SIGHUP, as a Unix shell passes
                // on the hang-up it gets.
                shell.hung_up.set(true);
                if signals::trapped(abi::signal::SIGHUP) {
                    signals::mark(abi::signal::SIGHUP);
                    language.run(":");
                }
                let told = shell.hang_up_jobs(&shell.jobs.borrow(), false);
                println!("[shell] a hang-up: HUP's trap {}, SIGHUP to {told} programs of its jobs", if signals::trapped(abi::signal::SIGHUP) { "ran" } else { "not set" });
                // The end of input ends the shell: its EXIT trap runs
                // (what it writes may have nowhere to go).
                // Its terminal closed (k45-shell-1): stopped jobs get no
                // SIGCONT from anybody now, so they are ended; the running
                // ones had SIGHUP above (stop-1). night-b8's merge.
                // Its terminal closed: nobody is left to continue them.
                shell.end_stopped_jobs();
                language.finish();
                return 0;
            }
            // A signal at the prompt (stop-2). A trapped one: its trap,
            // now - which may exit; after SIGTERM, that ends the session.
            Err(Error::Interrupted) => {
                if signals::trap_pending() {
                    language.run(":");
                    if language.take_exit().is_some() && signals::term_came() {
                        println!("[shell] SIGTERM's trap ran and exited");
                        shell.end_children();
                        shell.save_history();
                        language.finish();
                        return 0;
                    }
                }
                // SIGTERM with no trap: the programs this shell started
                // first, then the shell, with its EXIT trap.
                if signals::ending() {
                    println!("[shell] SIGTERM: the session ends");
                    shell.end_children();
                    shell.save_history();
                    language.finish();
                    return 128 + abi::signal::SIGTERM as i64;
                }
                continue;
            }
            Err(_) => return 1,
        };
        match &input[..n] {
            // The terminal moved this shell before its first line
            // (term-20): the prompt drawn again with the new directory -
            // over the old one, if nothing has been typed on it yet.
            [] => {
                if shell.moved_at_start.replace(false) && shell.editor.borrow().is_blank() {
                    shell.screen_only(b"\r\x1b[2K");
                    shell.begin_line(&mut language, false);
                }
            }
            CTRL_C => {
                // A trapped SIGINT (`trap CMD INT`) runs at the next line.
                if shell.int_trap.get() == IntTrap::Catch {
                    shell.int_caught.set(true);
                }
                shell.screen_only(b"^C\n");
                shell.editor.borrow_mut().cancel();
                // A command half typed over several lines goes too.
                shell.continued.borrow_mut().clear();
                shell.begin_line(&mut language, false);
            }
            [_, .., b'\n'] => {
                let mut text = shell.editor.borrow_mut().take_line();
                text.push_str(&String::from_utf8_lossy(&input[..n - 1]));
                if !run_typed(&shell, &mut language, text) {
                    return 0;
                }
            }
            _ => {
                let mut at = 0;
                while at < n {
                    let mut out = Vec::new();
                    let (step, used) = shell.editor.borrow_mut().feed(&input[at..n], &mut out);
                    // The paths the keys typed, looked up (k268-paths-1)
                    // before what they wrote is shown, so that the line
                    // is drawn again in the same write if a colour moved.
                    let wanted = shell.editor.borrow().paths_wanted();
                    if !wanted.is_empty() {
                        let answers: Vec<_> = wanted.into_iter().filter_map(|word| Some((word.clone(), shell.path_kind(&word)?))).collect();
                        if !answers.is_empty() {
                            shell.editor.borrow_mut().set_paths(answers, &mut out);
                        }
                    }
                    shell.screen_only(&out);
                    at += used;
                    match step {
                        lineedit::Step::Going => {}
                        lineedit::Step::Complete => {
                            // The word as the language reads it (shell-11):
                            // `'my fi` is `my fi`.
                            let (word, _) = shell.editor.borrow().word_value();
                            let before = shell.editor.borrow().before_cursor();
                            let context = lineedit::complete::context(&before);
                            // With what each option does, where its
                            // description says (shell-9).
                            let (words, notes) = lineedit::complete::candidates_noted(&context, &word, &mut Completing { shell: &shell, language: &mut language });
                            // A name with a control character is never
                            // completed (the editor leaves it out): said
                            // here, so a file that cannot be reached by
                            // Tab is not a mystery.
                            let hidden = words.iter().filter(|w| w.chars().any(char::is_control)).count();
                            if hidden > 0 {
                                println!("[shell] Tab: {hidden} names with a control character left out (a newline or an escape cannot be typed safely)");
                            }
                            let mut out = Vec::new();
                            let listed = shell.editor.borrow_mut().complete_noted(&words, &notes, &mut out);
                            shell.screen_only(&out);
                            // The list is on the screen only, as what is
                            // typed is; for the record, what it said.
                            if listed {
                                let shown: Vec<&str> = words.iter().take(10).map(String::as_str).collect();
                                let more = if words.len() > 10 { " ..." } else { "" };
                                let noted = if notes.is_empty() { String::new() } else { alloc::format!(", {} with what they do", notes.len()) };
                                println!("[shell] Tab listed {} names{noted}: {}{more}", words.len(), shown.join(" "));
                            }
                        }
                        lineedit::Step::Line(text) => {
                            // Keys typed after the Enter are the next
                            // line's: first in the queue.
                            if at < n {
                                shell.typed_ahead.borrow_mut().push_front(input[at..n].to_vec());
                            }
                            if !run_typed(&shell, &mut language, text) {
                                return 0;
                            }
                            break;
                        }
                    }
                }
            }
        }
    }
}

/// A line typed at the prompt, run; then the next prompt. False: the
/// shell is to end (`exit` in an extra terminal).
fn run_typed(shell: &Shell, language: &mut sh::Shell<Keyboard>, mut text: String) -> bool {
    let mut end = text.len().min(LINE_MAX);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    shell.ran_a_line.set(true);
    // A command not finished on its line (K266): kept, and PS2 for the
    // next. Up to CONTINUED_MAX: past that it is run, and its error said.
    let mut whole = core::mem::take(&mut *shell.continued.borrow_mut());
    if !whole.is_empty() {
        whole.push('\n');
    }
    whole.push_str(&text);
    if unfinished(&whole) && whole.len() < CONTINUED_MAX {
        println!("[shell] line: {text:?} - not finished, PS2 for the next (process {})", taaj::process_id());
        *shell.continued.borrow_mut() = whole;
        shell.begin_line(language, true);
        return true;
    }
    let text = whole;
    // The terminal as it always was, for what the line runs - programs,
    // `read` - which edits their lines itself.
    shell.set_mode(abi::display::MODE_DEFAULT);
    println!("[shell] line: {text:?} (process {})", taaj::process_id());
    run_line(shell, language, &text);
    println!("[shell] ran {text:?}");
    // `exit`: an extra terminal's shell ends; the first terminal's is
    // init's, which would only start it again.
    if language.take_exit().is_some() {
        // After SIGTERM (stop-2), the first terminal's shell ends too: init
        // is stopping it, and will not start it again.
        if shell.extra || signals::term_came() {
            if signals::term_came() {
                shell.end_children();
            } else if shell.has_stopped_jobs() && !shell.exit_warned.get() {
                // Stopped jobs (k45-shell-1): warned once, as other shells
                // do; `exit` again ends them with the shell. Not after
                // SIGTERM: init is ending the session, and end_children
                // has ended them (a kill ends a stopped process).
                shell.exit_warned.set(true);
                println!("[shell] exit: stopped jobs - warned once");
                shell.tell(b"exit: there are stopped jobs (jobs, fg, kill) - exit again ends them\n");
                shell.begin_line(language, false);
                return true;
            }
            shell.end_stopped_jobs();
            shell.save_history();
            // The shell's end: its EXIT trap (`trap CMD EXIT`, J120) runs
            // now, while the terminal is still there to show it.
            shell.set_mode(abi::display::MODE_DEFAULT);
            language.finish();
            println!("[shell] exit: this terminal's shell ends (process {})", taaj::process_id());
            return false;
        }
        shell.tell(b"exit: this is the first terminal's shell - it stays\n");
    }
    shell.exit_warned.set(false);
    shell.begin_line(language, false);
    true
}

/// The most a command typed over several lines can be (K266): the
/// language's longest script is far more; this is what a person types.
const CONTINUED_MAX: usize = 16 * 1024;

/// Whether `script` is a command not finished - one more line could make
/// it whole (K266, PS2): the language says it ended too soon (an `if`
/// with no `fi`, a `|` or `&&` with nothing after it), a quote or a
/// substitution is not closed, a here-document has no end line, or the
/// line ends in a `\`. Any other mistake is said at once.
fn unfinished(script: &str) -> bool {
    syntax_verdict(script) == lineedit::syntax::Verdict::Unfinished
}

/// What the language makes of `text` (shell-12): right, unfinished (PS2's
/// - a trailing `\`, or sh-1 saying it ends too soon) or wrong. Only
/// `sh::parse`: a function of the text alone, given no `System`, so
/// nothing is expanded, run, read or set. lineedit's tests run this same
/// code with sh-1's parser (`tests/with_sh.rs`).
fn syntax_verdict(text: &str) -> lineedit::syntax::Verdict {
    use lineedit::syntax::Verdict;
    if text.ends_with('\\') && !text.ends_with("\\\\") {
        return Verdict::Unfinished;
    }
    match sh::parse(text) {
        Ok(_) => Verdict::Right,
        Err(sh::Refused::Syntax(what)) if lineedit::syntax::ends_too_soon(&what) => Verdict::Unfinished,
        Err(sh::Refused::Syntax(_)) => Verdict::Wrong,
        Err(_) => Verdict::Right,
    }
}

/// A line run by the language.
fn run_line(shell: &Shell, language: &mut sh::Shell<Keyboard>, text: &str) {
    // A Ctrl+C from a `read` of the line before is that line's, not
    // this one's.
    shell.interrupt.set(false);
    language.run(text);
}

/// Whether a piece of keys is a terminal's mark, not typing: the panel's
/// LAUNCH (K119) - a program, the desktop's own word or a path (desktop-basics-1)
/// - a path to OPEN (K274), a PANE asked for (K271).
fn is_marked(piece: &[u8]) -> bool {
    abi::stream::launched(piece).is_some() || abi::stream::launched_in_terminal(piece).is_some() || abi::stream::desktop_asked(piece).is_some() || abi::stream::launched_path(piece).is_some() || abi::stream::opened(piece).is_some() || abi::stream::pane_asked(piece).is_some() || piece.starts_with(abi::stream::START_IN)
}

/// Where Tab's words come from (K267): this shell's files, commands and
/// services, the language's variables, and the programs' descriptions.
struct Completing<'a, 'b> {
    shell: &'a Shell,
    language: &'a mut sh::Shell<Keyboard<'b>>,
}

/// Where descriptions of programs are looked for (`lineedit::complete`):
/// `/etc/complete/NAME`, before the built-in ones.
const COMPLETE_DIRECTORY: &str = "etc/complete";
/// The biggest description read: a description is a few lines.
const COMPLETE_FILE_MAX: u64 = 16 * 1024;

impl lineedit::complete::Sources for Completing<'_, '_> {
    fn files(&mut self, word: &str, dirs: bool) -> Vec<String> {
        let mut words = self.shell.completions(word, false);
        if dirs {
            words.retain(|w| w.ends_with('/'));
        }
        words
    }

    fn commands(&mut self, word: &str) -> Vec<String> {
        self.shell.completions(word, true)
    }

    fn services(&mut self) -> Vec<String> {
        self.shell.services.list().unwrap_or_default()
    }

    /// The language's variables, as `set` lists them (`NAME=value`, a
    /// line each, values quoted), its output kept in memory, not shown.
    fn variables(&mut self) -> Vec<String> {
        let previous = self.shell.redirection.replace(Redirection { output: Some(Sink::Memory), ..Redirection::default() });
        self.language.builtin(&[String::from("set")]);
        let done = self.shell.redirection.replace(previous);
        let text = String::from_utf8_lossy(&done.kept);
        // A quoted value can hold a new line: only lines that start with
        // a name and '=' are names.
        let is_name = |name: &str| name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        text.lines().filter_map(|line| line.split_once('=').map(|(name, _)| name)).filter(|name| is_name(name)).map(String::from).collect()
    }

    /// `/etc/complete/NAME` (only a plain name: no '/' or "..") if it is
    /// there, else the built-in one.
    fn spec(&mut self, program: &str) -> Option<lineedit::complete::Spec> {
        let name = program.rsplit('/').next().unwrap_or(program);
        if !name.is_empty() && name != "." && name != ".." {
            if let Some(files) = self.shell.files.as_ref() {
                if let Some(text) = read_whole(files, &alloc::format!("{COMPLETE_DIRECTORY}/{name}"), COMPLETE_FILE_MAX) {
                    return Some(lineedit::complete::Spec::parse(&text));
                }
            }
        }
        lineedit::complete::built_in(name)
    }

    /// The packages installed (shell-13, `pkg remove`): `pkg`'s own list,
    /// read with `pkg`'s own parser - only read; a list that is not there
    /// or not readable offers nothing.
    fn packages(&mut self) -> Vec<String> {
        let Some(files) = self.shell.files.as_ref() else { return Vec::new() };
        let Some(text) = read_whole(files, pkg::active::LIST, COMPLETE_FILE_MAX) else { return Vec::new() };
        pkg::active::Active::parse(&text).map(|active| active.packages.into_iter().map(|(name, _)| name).collect()).unwrap_or_default()
    }
    /// The users' names (K267's last part, `userdel`, `passwd`).
    fn users(&mut self) -> Vec<String> {
        self.shell.users_for_tab()
    }
}

/// What follows `disk fail SECONDS`: "writes" for the writes alone, then
/// "at N" for from the Nth write on (disk-gone-1). None if neither.
fn fail_words(rest: Option<&str>) -> Option<(bool, u32)> {
    let mut words = rest.unwrap_or("").split_whitespace().peekable();
    let only = words.next_if_eq(&"writes").is_some();
    let from = match (words.next(), words.next()) {
        (None, _) => 0,
        (Some("at"), Some(n)) => n.parse::<u32>().ok().filter(|&n| (1..0x8000_0000).contains(&n))?,
        _ => return None,
    };
    words.next().is_none().then_some((only, from))
}

// The log-in and the user list (K108, users-3): last, after the macros
// (say!, tell!) it uses.
#[path = "shell/login.rs"]
mod login;
