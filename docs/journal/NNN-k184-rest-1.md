# K184's leftovers, part 1: mnt's narrow key channel, a removed key file wiped, a killed session's key let go (k184-rest-1)

*Journal entry #NNN · TheJat-WSL, 2026-12-19. On main (1ac81beae, after full-1221's merge). TheKernel: user-keys-test.sh runs holdcheck. Two of MaK-WSL's files changed with their yes (mailbox 432): one word in user/services/shell.service, and login.rs's key given with a hold.*

## Why

K184's row listed six things left after its entries (802-804, 890, 891, 918). This branch does three of them, and the file service's half of a fourth:

1. **mnt held keyring.admin.** To mount an encrypted volume, mnt needs one thing from keyd: the volume's key unwrapped by a kept sealing key. With keyring.admin it could also list, make, import, forget, lock and unlock keys.
2. **A removed key file's blocks weren't wiped.** tfs-crypt-4 (804) has the key put on the system disk, taken in with `keyring import`, then removed. Removed is not gone: the bytes stay on the disk until something writes over them.
3. **No way to take a key in without a file at all.**
4. **A session killed before its log-out kept its user's key loaded** until the file service restarted (891's Limits). fs counted sessions with ADD and REMOVE, and a session that never sent its REMOVE was never counted out.

## What changed

**keyring.volumes (point 1).** A fifth scope in keyd, `Scope::Volumes`, on its own channel (startup handle 5, `keyring.volumes`):
- it answers only Ping, Version, State, WaitUnlocked and Open; everything else is refused before it is looked at;
- Open takes only a seal key (else WrongKind), and the key it opens can only Describe and Unseal;
- Unseal works only with a volume key's AAD: `taaj::sealed::WRAP_AAD` followed by a 16-byte volume id. Any other AAD (a "kept" one, a longer one), and any seal, is refused.

mnt.service now `uses keyring.volumes`, and init makes the channel's pair. keycheck checks every refusal, plus a real unwrap of a master key under a volume AAD. The shell may hand the channel on (shell.service), which keycheck needs.

**The free space wiped (point 2).** A per-file wipe cannot work on TaajFS, for two reasons:
- it is copy-on-write: each time the file, or the directory block a small file is kept in, changed, an older copy was left in a block that has been freed since;
- one superblock slot still names the tree from before the removal.

So the wipe is of the whole volume's free space, done the way a trim is:
- `Volume::wipe_start` first commits the tree once more (`commit_superblock`, held changes first), so that **neither slot** names a tree that reaches the removed file;
- then `trim_step` writes zeroes over every free block, in steps between requests. Blocks the last commit freed are skipped, and so are blocks the other slot's tree reaches. Since both slots now name trees without the file, none of those is a removed file's;
- a write that fails is an error. A discard is only a hint, but a wipe was asked to happen;
- what a snapshot reaches is not free, so it stays;
- it is refused on an encrypted volume (`Error::Encrypted`, NotSupported over the protocol): its free blocks hold only what its key sealed, and they would have to be written through the seal tree.

Over the protocol it is TRIM with `number` = `TRIM_ZEROES` (1). The answer is the count followed by `WIPED`, two u64s where a trim's answer is one. A file service from before this ignores the number and trims; the client sees the one-number answer and reports NotSupported rather than claiming a wipe. A wipe step looks at 256 blocks, where a trim step looks at 4096, because every block a wipe looks at is a block written. With the trim's budget, a step took 66 ms on AArch64; with 256, the longest is 7 ms there, and 2 ms on x86_64. The tool is `fstrim --wipe [PATH]`.

**`keyring import KIND NAME -` (point 3).** The key comes from standard input: 32 bytes piped in, or 64 hex digits on a line, piped or typed (typed, it is shown on the screen).
- It is read into a fixed buffer that never grows, and wiped.
- From the keyboard only hex counts: 31 characters and Enter are 32 bytes too, and must not become a key.
- Anything longer than a key is refused, and so is anything that is not a key.

**Session holds, fs's side (point 4).**
- USER_KEY ADD may carry a second handle, the hold. The answer is then Ok plus a **session id** (u32 LE), and fs watches the hold.
- When the hold's peer closes (the shell killed), fs counts that session out exactly as a REMOVE does: the user's key goes at their last session, and fs forgets its cache. It logs `[fs] user U's session ID ended without its log-out: counted out`.
- A REMOVE with the user and the id (6 bytes) is the log-out: fs unbinds and closes that hold.
- ADD without a hold and the 2-byte REMOVE work as before, counted apart (`unheld`), so an old-style REMOVE can never end someone's held session.
- At most 64 held sessions (Busy past that, the ADD undone).

The client calls are `taaj::files::user_key_add_held` and `user_key_remove_session`. **login.rs** (MaK-WSL's file, changed with their yes in mailbox 432) now uses them:
- `user_key_give` makes the hold, sends its other end with the key, and returns the hold and the session's number; a comment at the hold says why it is kept;
- `user_key_take` ends the session by its number, then closes the hold. If the first fails, closing the hold still counts the session out.

`Store::user_key_remove` now answers whether the key went (the user's last session), so fs logs `user U's key let go` only when it did. Before, a REMOVE said so even when another session still held the key.

**holdcheck**, a new test program run by an administrator, checks the protocol on a machine for a user number no one has (64000):
- two sessions with the same key get two numbers, and another key is refused (Exists);
- a REMOVE naming a session that is not there, or another user's, is NotFound, and so is a REMOVE naming none;
- the first session ends by its number, and not twice;
- the second is left open: holdcheck exits, its hold closes, and fs must count it out by itself and let the key go. That is what a killed log-in does, without having to kill one (TheTaaJ has no `kill` a test could type).

## Bugs

- **My first keyd receive arm for keyring.volumes** stopped listening on *any* error from that channel. Now only PeerClosed (mnt gone) is passed over, and other errors are retried as the other scopes' are. Found in review, before any boot.
- **keyd did not start at the first boot of the branch:** `[init] keyd.service: keyring.volumes.in is no handle init has - not started`. A new channel needs its pair in init's table. Fixed in the next commit (7030f3191).
- **The session hold as first designed (mail 315) was wrong for two sessions of one user.** A plain REMOVE could not say which of the user's holds to end, so one session could be counted out twice and the other never. Hence the ids, and the held and unheld sessions counted apart.
- **The order of refusals:** a 2-byte REMOVE from a channel that may not ask was told NotFound (whether there is such a session) before NotPermitted or ReadOnly. Now the permission is checked first.
- **Two false alarms in the new tests, both in the test, not the wipe:**
  - the host test first removed the key file and then the big one, and the big file's later commit gave the key's freed block out again, so the precondition (the bytes still there) failed;
  - its "big file gone" check used `bytes()`, whose sequence repeats inside the kept file;
  - the boot test found the key still on the disk because the test's own first boot had put it there as `/tfscrypt.key`, a live file. The script now removes that file with the others before the key-ring boot, so the wipe has two removed copies to clear.
- **boot64-test** expected the registry's names without `keyring.volumes`.
- **Every held ADD was answered with a closed channel** (`the file service stopped before answering`), found by user-keys64-test once login.rs sent holds. fs's catch-all for two-handle requests (READ_INTO, WRITE_FROM) came before the check for a hold, took the hold for a memory object, failed, and closed the answer. The hold is now told apart before that branch. My review missed it: the branch is earlier in the function than the code I changed.
- **A held log-out never said the key was let go.** That path returns before the REMOVE's log line, and could not tell a last session from another. This is why `user_key_remove` now answers whether the key went.

## Testing note

- **Host tests:**
  - taajfs: 389 tests, 5 new. A wipe leaves nothing of a removed file or its older copies. A held removal is committed first, and the other slot is read to show the file is not there. A snapshot keeps what it reaches until it is deleted. The wipe runs in steps with commits between, and every file reads back whole. A power cut at every write of a wipe leaves a clean volume.
  - fileserver: every suite passes, 212 tests in its library.
  - Every changed program builds with no warnings.
- **Boots:**
  - keyring64-test: keycheck's 75 checks, all passed, the keyring.volumes checks among them. aarch64-keyring-test also passes.
  - user-keys64-test passes, the held path end to end:
    - bob's log-in gives his key with a hold, and his log-out ends `session 1` by its number, his key let go;
    - holdcheck's 7 checks all pass, and then `[fs] user 64000's session 3 ended without its log-out: counted out`, followed by the key let go, exactly once.
  - keyescape64-test passes.
  - tfscrypt64-test and aarch64-tfscrypt-test pass:
    - mnt mounts with keyd's key over keyring.volumes;
    - after `rm /disk.key` and `fstrim --wipe /`, no copy of the key's 32 bytes is anywhere in the system disk's image. The check first shows that the bytes are there before the boot;
    - a key piped in as hex is imported, and a 4-digit one is refused.
  - boot64-test passes.
- **Not tested:** a real log-in killed. There is no way to kill one from a test. holdcheck's exit closes its hold in the same way, through the kernel closing a dead process's handles.
