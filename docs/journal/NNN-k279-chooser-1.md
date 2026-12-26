# k279-chooser-1 (M8, K279): an administrator's session's own chooser; links, unreadable folders and failed picks in the chooser's window

*Journal entry · MaK-WSL, 2026-12-25. On `k279-chooser-1`, from main 831046758. TheTaaJ: `gui::chooser` (the walk: `Folders`, `Listed`, `resolve`, `Browser::go`, `Browser::not_picked`, `Browser::note`), the chooser service, the log-in (`session`, `admin_names`, `start_session_chooser`), the shell (`shell_names`), chapter 15, `docs/app-guide.md`, K279's row. TheKernel: `chooser-test.sh` (the second boot's administrator part). K279's row left one thing: "an administrator's own chooser". The coordinator's brief asked for the whole item (a chooser for every application, the five programs moved onto it); all of that was already built and merged (entries 594, 595, 603, 604, 862, 1110, 1112, 1308, 1310), so this branch builds what was left and what the brief's checks found missing in the walk.*

## Why

**What the brief asked, and what was there.** Searched first (`git log --all --grep`, K279's row, the code): the chooser is already the best design the brief names - a powerbox. It runs outside the application, as a process of its own (the machine's `chooser.service`, or one per user's session started by the log-in); the application sends only a title, open or save, and a plain suggested name (`gui::chooser::plain_name`: no `/`, no control character, not `.` or `..`, not a `.saving` name, at most 64 bytes); the display carries the request on a channel made for that choice and lets only the user's own keys into the chooser's window; the application gets back one open file - to read, or for a save `NAME.saving` to write, renamed over NAME only when the application says it is done. Overwriting is asked in the chooser's window. `paint`, `edit`, `view`, `video` and `player` with no FILE have no files of their own at all. None of the five takes a path for saving: a FILE on the command line is still opened (the row allows it), and `edit FILE` saves over that one file. So no in-process chooser was built, and no application changed.

**What was left (K279's row):** "an administrator's own chooser" - chooser-admin-1's option (a). Since chooser-session-2 an administrator's windows go to the machine's chooser, which all administrators share with init's programs: one "folder last used" for all of them, a starting home taken from `/var/session` (the latest log-in, chooser-admin-1), and choices that outlive the session they were made in.

**What the brief's checks found** (symbolic links, permission denied, very long folders), reading `chooser.rs`:
- A link was listed as a file whatever it led to (`Kind::Symlink` is not `Kind::Directory`). A link to a folder could not be entered; Enter on it picked it, the chooser opened a folder, and the whole choice ended `Failed` (Bug 1).
- A file picked that could not be opened - not readable, a folder not writable for a save, a link to nothing - ended the whole choice `Failed`: the user was thrown out of the chooser and the application had to ask again (Bug 2).
- A folder that could not be listed (permission denied, removed meanwhile) left a line in the log only; in the window the key seemed to do nothing (Bug 3).
- The chooser counted names it never shows (`.saving` ones, names with control characters) towards `ENTRIES_MAX`, so a folder of exactly 1000 plain names beside one `.saving` lost a name without saying so (Bug 4).

## The design

### An administrator's session's own chooser (option (a))

- **The log-in** registers every session with a display, an administrator's too (`session_door`, the same code as a user's: the door, the chooser's requests, the hold, SESSION on `windows.sessions`).
- **The administrator's chooser holds the whole disk by name**: `start_session_chooser` gives it, through the registry's Give, the log-in's own `files` - `("files", "files")`, the same name, the same service - and no handle of its own. That is exactly what the administrator's session has under that name. A user's chooser still gets their view (`open::VIEW` on their home), unchanged. Either way its one argument is the user's home, where it starts.
- **The administrator's session's names** (`admin_names`): every name an extra terminal's shell gets (`Shell::shell_names`, factored out of `start`: all but `keys`, `display`, `files.unlock` and `windows.sessions`), but `windows` is the session's own door, given with the Give (`Grant::Given` in place of `Grant::Shell`). So every program the session starts - from its shell, a pane's, an extra terminal's (`Grant::Terminal` hands on `windows`) - opens its windows through the session's door, and its choices go to the session's chooser.
- **If the display cannot register it** (four sessions already, the display gone, no answer in 10 s), or the registry cannot make its names (the session is then ended at the display at once): an administrator's session is still started, on the machine's door and chooser, exactly as before this branch, and the log says so. A user's is refused, as before. The asymmetry is deliberate: the fallback grants an administrator nothing they do not hold (the machine's chooser has the whole disk, and so do they), while refusing them would let four sessions lock every administrator out of a machine they may need to mend. For a user the fallback would widen them to the whole disk, so they fail closed.
- **No display change, no IDL change, no registry change.** The display already treats a session's door the same whoever's it is; the registry's Give already takes any of the giver's names. `GIVEN_MAX` (7) is not near: an administrator's Give hands one handle (the door).
- **The machine's chooser keeps chooser-admin-1's `MachineStart`.** It now serves only init's programs (the desktop's launcher among them), an administrator's session the display could not register, and a machine with no users; a program started from the launcher by an administrator still starts in their home at the first choice after their log-in.

### The walk (`gui::chooser`, host-tested)

- `Folders` - what the chooser walks: `list(folder, max)` (the plain names only, at most `max` + 1, or why not) and `is_folder(path)` (where a link leads; None if nowhere reachable). The service implements it on its own `Files` (`Walk`: `list`, and `stat`, which follows links); the tests on a tree of their own with folders, unreadable folders, files and links.
- `resolve`: each link shown as a folder or a file as what it leads to - one question a link, and a listing is at most `ENTRIES_MAX` + 1 entries, so a folder of 2000 links costs 1001 `stat`s at most. A link to nothing, to itself, or out of the chooser's reach is shown as a file; picking it says why.
- `Browser::go(folders, folder)`: listed and shown, or - not listed - the browser stays where it was, with its entries, and its `note` says why ("/secret cannot be opened: permission denied").
- `Browser::not_picked(path, why)`: a pick that could not be opened or written, said in the note; the choice goes on.
- The note is drawn in the window (in place of the "only the first N shown" line), and the next key clears it.
- **A path through links is still a plain path** under `PATH_MAX` and `DEPTH_MAX` (`join`), so a link to its own folder is walked at most 16 deep, then Enter on it does nothing. Up goes back the way it came (the link's folder, by name), not to the parent of where the link leads.
- The folder last used is set only by a pick that was given out; a failed one leaves it.

### What was not done, and why

- **Extension rules** (a typed name without an extension given the suggested one's): `Request::Choose` carries a suggested name, not the kinds a program saves. Adding one silently would turn `edit`'s "Makefile" into "Makefile.txt"; doing it right needs a field in `idl/window.idl` (the kinds a program writes), a wire change. Not done here; written under "What is still missing".
- **K233's drops granting one file:** `origin/desktop-k232-1` is not pushed, so there is no grant type to share yet. The chooser's grant is `AppEvent::Chosen { file: Option<File> }` (`taaj::app`, toolkit 2.0); a drop that hands one file should hand the same `File` (one open file, its rights cut to what was asked), and say so in its own journal.
- **gui64-test:** the brief asked for an open through the chooser in one program and a save-as in another, with the file checked on the disk. chooser64-test is that test (paint saves and opens, edit saves and opens, the disk read after the boot) and is K279's own; this branch adds to it the same in an administrator's session - `edit` opens through a link, `paint` saves through it, and the picture is read off the disk - rather than copy it into gui64-test, which is shared and already long. gui64-test was run unchanged.

## The security argument

- **Nothing is widened for anyone.** An administrator's session chooser holds the registry name `files` that the administrator's own shell holds: the same service through the same namespace. Everything it can open, the session's programs could already open by asking their own `files` - when they have them; `paint`, `edit`, `view`, `video` and `player` with no FILE do not, and still get only the one file picked.
- **A user is untouched.** A user's chooser, door, names and routing are byte for byte as before (`start_session_chooser`'s user branch and `user_names` unchanged). A user's window still reaches only its own session's chooser (`gui::choosers::Routes`, chooser-session-2); an administrator's session being registered changes nothing for a user's open windows - that was entry 1110's Bug 1, and its host test `a_later_administrators_log_in_does_not_widen_a_users_open_chooser` still passes.
- **Narrower than before for administrators:** an administrator's open choices now end at the end of their session (answered Cancelled, `NAME.saving` removed by the chooser it ends), as a user's do; before, they lived on in the machine's chooser after the log-out.
- **The session door is not a new authority:** an administrator's programs get a send-only copy of their own session's door, which accepts OPEN and NOTIFY as the machine's does, and refuses SESSION (`SESSION_FROM_SESSION`). `windows.sessions` stays the log-in's alone (`shell_names`).
- **Links:** the chooser never resolves a link itself; it asks its own files (`stat`, `list` of the link's path), which follow links only within what they reach - for a user, their view. A link that leads out of it reaches nothing and is shown as a file that cannot be opened. So a user's own link to `/etc` or another home gives their chooser nothing their view does not have. The path the chooser walks is still a plain path within `PATH_MAX` and `DEPTH_MAX`.
- **Failed picks hand out nothing:** a pick that could not be opened sends no `Chosen` at all; the application waits until the user picks something that opens or cancels. For a save, the `NAME.saving` the chooser may have made is removed (`save::give_up`) before the note is shown.
- **The fallback** (an administrator not registered) is the pre-branch state, which chooser-admin-1 argued: the machine's chooser serves only windows that already have the whole disk.

## What changed

- **`gui/src/chooser.rs`:** `Listed`, `Folders`, `resolve`, `Browser::go`, `Browser::not_picked`, `Browser.note` (cleared by any key); `Status::Failed`'s doc says what it is now; 5 host tests and the test tree (`Tree`).
- **`user/src/bin/chooser.rs`:** `Walk` (Folders on its files: plain names only, at most `max` + 1; `stat` for links) in place of `list`; the start, Go and Pick through `Browser::go` / `not_picked`; a failed pick goes on (the window redrawn with the note) instead of answering Failed; `*last` set only by a pick given; the note drawn; log lines `choice C: in /FOLDER` and (already there) `could not open`; the module comment (an administrator's chooser, the walk, the log).
- **`user/src/bin/shell/login.rs`:** `session` registers an administrator's session too (the fallback above); `admin_names`; `start_session_chooser`'s administrator branch (`("files", "files")` by name); comments.
- **`user/src/bin/shell.rs`:** `shell_names`, factored out of `start` for `Grant::Shell` and used by `admin_names`.
- **`kernel/kernel64/scripts/chooser-test.sh`** (TheKernel): the second boot's administrator part (below).
- **Docs:** chapter 15 ("An administrator's session has its own chooser too"), `docs/app-guide.md` (what `Failed` and `Refused` mean now; the five programs; what a chooser reaches), K279's row.

## Bugs

1. **A symbolic link to a folder could not be entered; picking it ended the choice Failed.**
   - **Evidence:** `chooser.rs` `list` (main 831046758): `entries.push((entry, kind == Kind::Directory))` - a `Kind::Symlink` is listed as a file. Enter on it: `Outcome::Pick`, `files.open(path, READ)` follows the link to a folder, `file.kind() == Kind::File` is false, `Refused(IsDirectory)`, and `answer(channel, Status::Failed, ..)`: the application is told Failed and the chooser's window closes.
   - **Cause:** the listing's kind was taken for what the entry leads to.
   - **Fix:** `resolve` asks where each link leads (`Folders::is_folder`, the service's `stat`) and shows it as that.
   - **Proof:** host test `a_link_is_shown_as_what_it_leads_to_and_walked_into` (mutation 1 below: links as files - fails); boot: ann's `to-docs` (a link to /docs) walked into, `readme` opened through it, and paint's picture saved through it landing as `/docs/picture.png` on the disk.
2. **A pick that could not be opened ended the whole choice Failed.**
   - **Evidence:** the same `Pick` arm: any error opening (not readable, not writable, a link to nothing) answered `Status::Failed` and returned; `paint`, `edit` and the media programs then report "the chooser: failed" and the user has to ask again from the application.
   - **Cause:** an error of one pick was taken for the end of the choice.
   - **Fix:** `Browser::not_picked` - the note in the window, the save's `.saving` removed, and the loop goes on; `Failed` now only when the chooser cannot serve at all.
   - **Proof:** host test `a_pick_that_cannot_be_opened_keeps_the_choice`; boot: ann's `dead` (a link to nothing), Enter: `choice 1: could not open /home/ann/dead: ...`, and the same choice 1 then walks into `to-docs` and picks `readme`.
3. **A folder that could not be listed: nothing in the window.**
   - **Evidence:** `Outcome::Go` with `list` None logged `cannot be listed` and did not redraw anything else.
   - **Fix:** `Browser::go` keeps folder and entries and sets the note, drawn in the window.
   - **Proof:** host test `a_folder_that_cannot_be_listed_keeps_the_browser_where_it_was` (permission denied, through a link to it, gone); mutation 3 below.
4. **Names never shown counted towards ENTRIES_MAX.**
   - **Evidence:** `list` pushed every entry while `entries.len() <= ENTRIES_MAX`; `set_entries` dropped the non-plain ones afterwards. 1000 plain names and one `.saving` before them: 1001 listed, 1000 kept - one plain name lost, `cut` false.
   - **Fix:** `Walk::list` counts plain names only (the `Folders::list` contract).
   - **Proof:** host test `a_very_long_folder_is_cut_says_so_and_asks_about_few_links` (its second half: the bad names sort first); mutation 4 below.

## Tests

Only what ran. KVM, under the test lock.

| Test | Result | What it showed |
|---|---|---|
| `cd gui && cargo test --lib chooser` | 32 passed (17 `chooser::tests`, 5 new: `a_link_is_shown_as_what_it_leads_to_and_walked_into`, `a_loop_of_links_is_walked_no_deeper_than_the_depth`, `a_folder_that_cannot_be_listed_keeps_the_browser_where_it_was`, `a_pick_that_cannot_be_opened_keeps_the_choice`, `a_very_long_folder_is_cut_says_so_and_asks_about_few_links`) | the walk on a tree with folders, an unreadable folder, files, links to a folder, a file, nothing and themselves, 2000 links, 1000 names beside two never shown |
| mutation 1: a link always a file (`resolve`'s Link arm `false`) | **2 failed** | the link test and the loop test |
| mutation 2: a link that leads nowhere taken for a folder (`unwrap_or(true)`) | **2 failed** | the same two |
| mutation 3: `go` moves into a folder it could not list | **1 failed** | the unreadable-folder test |
| mutation 4: the note not cleared by a key | **2 failed** | the unreadable-folder and failed-pick tests |
| mutation 5: the tree counts names never shown (the `Folders::list` contract broken, as the old `list` did) | **1 failed** | the long-folder test (one plain name lost) |
| mutation 6: `set_entries` keeps ENTRIES_MAX + 1 | **2 failed** | `a_long_folder_is_cut` and the long-folder test |
| (two more tried and dropped) | survived | an `ENTRIES_MAX` cap on links asked and a `cut \|= more` in `go`: both redundant with a listing of at most ENTRIES_MAX + 1, so removed from the code rather than kept untested |
| `cd gui && cargo test` | all passed (312 unit tests) | |
| `make user64`, `make user-aarch64` | built, no warnings | |
| `flock /tmp/taaj-test64.lock make chooser64-test` | **passed** (24 min 55 s, the lock's queue included) | first boot unchanged. Second boot: bob as before (`starting in /home/bob`, his session 1). Then `[login] user 1000 logged in (an administrator)`, `[login] user 1000's session is the display's session 2, with its own file chooser`, a second `[chooser] ready (for a session, through its files only)`; `window 6 asks for a file to open: passed to the file chooser of session 2`, `choice 1 for window 6: open "Open a text", starting in /home/ann`, `choice 1: could not open /home/ann/dead: no such file or directory`, `choice 1: in /home/ann/to-docs`, `choice 1: picked /home/ann/to-docs/readme`, `[edit] opened readme through the chooser: 2 lines, 23 bytes`; `window 8 asks for a file to save: passed to the file chooser of session 2`, `choice 2 for window 8: save "Save the picture", starting in /home/ann/to-docs`, `[paint] saved picture.png: 5920 bytes`, `choice 2: /home/ann/to-docs/picture.png saved (through the link, to /docs/picture.png)`; `docs/picture.png` read off the disk, a PNG, no `.saving` left; no choice of the boot passed to the machine's chooser |
| `flock /tmp/taaj-test64.lock make users64-test` | **passed** (45 min 50 s, the lock's queue included) | every administrator's log-in now a registered session: `[login] user 1000's session is the display's session 3` and `... session 4, with its own file chooser` (bob's 1 and 2); ann's session's commands (`ls /home`, `cat`, `keyring list`, `passwd` with Tab, `poweroff`) all ran through the Give'd names |
| `flock /tmp/taaj-test64.lock make gui64-test` | **passed** (33 min 50 s, the queue included) | unchanged; no administrator log-in in it |
| `flock /tmp/taaj-test64.lock make aarch64-gui-test` | **passed** (34 min 48 s, the queue included) | |
| `flock /tmp/taaj-test64.lock make chooser-view64-test` | **passed** (34 min 10 s, the queue included) | `view` with no FILE through the machine's chooser and the new walk |
| `flock /tmp/taaj-test64.lock make chooser-media64-test` | **passed** (21 min 3 s, the queue included) | `player` and `video` with no FILE, the same |

Not run: a boot control (the second boot without the administrator's registration). Its discriminating lines are above: without this branch ann's Ctrl+O is `passed to the file chooser` (the machine's) and the test's `session is the display's session 2` and `of session 2` checks fail; chooser-admin-1's boot (entry 1112) logged exactly that.

## What is still missing

- **Extension rules:** needs the kinds a program saves in `Request::Choose` (IDL). Until then a typed name is taken as typed.
- **K233's drop grant:** share `AppEvent::Chosen`'s one-file grant when `desktop-k232-1` is pushed.
- **A note for a link that leads out of a user's view** says the file service's words ("not there"), not "outside your files"; the file service does not tell the two apart.

## The goals

- **Least privilege:** an administrator's chooser holds what their session holds, by the same name; a user's is unchanged; the five programs hold no files.
- **No ambient authority:** what a chooser reaches is its `files` name, given by the log-in; never a file's contents, never the application's word.
- **Fail closed:** a user's session not registered is not started; a pick not opened hands out nothing; a link that cannot be followed is a file that cannot be opened.
- **Microkernel:** no kernel change, no new message or door; the walk's decisions in a library, host-tested.

## Testing note

- Host: `cd gui && cargo test --lib chooser` (37 with `choosers`, the walk's 5 new); the mutations as in Tests.
- Boot: `flock /tmp/taaj-test64.lock make chooser64-test`. The second boot's last part is administrator ann: her session registered as the display's session 2 with its own chooser; `ln -s /docs to-docs`, `ln -s /nothing dead`; edit's Ctrl+O from /home/ann, `dead` refused in the window, `to-docs` walked, `readme` opened; paint's Ctrl+S from `/home/ann/to-docs`, and `docs/picture.png` read off the disk. Log-ins of administrators are also in `users64-test`.
