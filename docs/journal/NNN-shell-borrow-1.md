# shell-borrow-1: the shell no longer panics "RefCell already borrowed" at every file opened through the desk

*Journal entry · MaK-WSL, 2026-12-30. On stack-batch-2 f2be8f14a (TheKernel d996ad39). TheTaaJ: `user/src/bin/shell.rs` (`attend`).*

## Why

stack-batch-2's gui64-test and aarch64-gui-test (`docs/stack/stack-batch-2.md`, its second finding) showed the terminal's shell panicking each time a file was opened through the desk - three times in one run: gaps-1's /0films/clip.avi, then files-launch-1's a.png and b.txt. init restarts the shell, so the user loses its jobs and variables at every Open in Files, every desk icon and menu entry that opens a path, and every Ctrl+clicked path at the prompt. The same code is in main.

## Bugs

1. **`attend` held the job list across a call that borrows it again.**
   - Evidence: `~/scratch-taaj/batch2/gui64.log` (lines 1464, 1515, 1543) and `~/scratch-taaj/batch2/aarch64-gui.log` (line 1322):

         [shell] the terminal asked to open /0films/clip.avi: edit started, its arguments ["/0films/clip.avi"]
         panic: panicked at user/src/bin/shell.rs:6594:34:
         RefCell already borrowed
         [init] shell ended with code -2 - restarting it

   - Cause: `attend` took `let mut jobs = self.jobs.borrow_mut();` (line 4504 on stack-batch-2) for a whole turn of its loop, saying "Nothing called below looks at it". Its `Source::Keys` arm handed a marked piece of keys to `self.marked_line(&input[..n])` (line 4769) with that borrow still held. `marked_line`'s Ctrl+clicked path (`abi::stream::opened`, edit-3, entry 555) and its desk/menu open (`abi::stream::launched_path`, desktop-basics-1, entry 1581) both call `open_clicked`. That starts the program, then lists it as a job with `self.jobs.borrow_mut()` (line 6594) - the second mutable borrow, so the panic. The program had already started, so the window came up and gui-test's checks of the windows passed; only the shell died. No test before files-launch-1 opened a file through the desk at the prompt.
   - The other ways in: `marked_line` is also called from `interrupted` (line 6450), which holds no borrow of `jobs`; that path was right. `open_clicked` is the only function `marked_line` reaches that touches `jobs`.
   - Fix: the Keys arm only notes the marked piece (`marked = Some(n)`). After the match the borrow is dropped (`drop(jobs)`), and only then is `marked_line` called, with the same handling as before: a line returned at the prompt, kept as typed ahead otherwise, and term-20's redraw. The program it starts is pushed onto `jobs` and watched from the next turn of the loop, as a job is now. The comment at the borrow now says what may not be called while it is held, and why.
   - Behaviour otherwise unchanged: `input` is not touched between the receive and the handling, and nothing after the match used `jobs`.

## Every other place checked

The pattern, not just the line: for every `RefCell` field of `Shell` (`jobs`, `typed_ahead`, `editor`, `command_watches`, `terminals`, `statuses` and the rest), each place that holds a borrow in a `let` was checked against the functions it calls while the borrow lives, following `self.` calls (and `say!`/`tell!`'s `write`/`tell`) through the whole file to any borrow of the same field. The only hit was `attend` -> `marked_line` -> `open_clicked`. Also checked by hand, the borrows held in a `for`, `if let` or call argument: `set_tostop`, `end_children` (`jobs`, `terminals`), `commands_changed` (`command_watches`, then `editor` after it ends), `signal_jobs(&self.jobs.borrow(), ...)` and `hang_up_jobs` (handles only), `statuses` (a push). `wait_for`, `background`, `report_jobs`, `to_foreground`, `to_background`, `signal_job`, `kill_job` and `end_children`'s loop call nothing that reaches `jobs` while they hold it.

## Tests

The shell is a TheTaaJ program (its jobs are processes and channels): there is no host test of `attend`. The proof is the boots that open files through the desk:
- gui64-test (files-launch-1's a.png and b.txt, gaps-1's clip.avi from Files), boot64-test and edit64-test (Ctrl+clicked paths, edit-3);
- each log grepped for "panicked" and "already borrowed".

## Testing note

On MaK-WSL, 2026-12-30, the final build (`make kernel64`, no warnings), each boot under the test lock:
- gui64-test: the shell opened all three files through the desk and listed each as a job, with no panic: "[shell] the terminal asked to open /0films/clip.avi: edit started", "[8] edit /0films/clip.avi"; "[10] view /0open/a.png"; "[11] edit /0open/b.txt", then "[edit] opened 0open/b.txt: 3 lines, 23 bytes". The boot still failed, on files-launch-1's issue (stack-batch-2's first finding, TheJat-WSL's): gaps-1's step waits for clip.avi in `video` ("never saw [counter] window"), and the shell opens it in edit. That is the same wait as in the batch's run, and it does not come from this change.
- boot64-test and edit64-test passed.
- `build/gui64.log`, `build/serial64.log` (boot64-test), `build/edit64.log`: no "already borrowed". The only "panicked" lines are the tests' deliberate crashes (`display crash wm`, the file server's CRASH, the terminal's crash).

For the full test: gui64-test and aarch64-gui-test (every Open in Files, every desk icon or menu entry that opens a path), and edit's Ctrl+clicked paths.
