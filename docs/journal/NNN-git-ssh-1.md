# git over SSH, both ways (git-ssh-1, K260 with K185)

*Journal entry #NNN · TheJat-WSL, the night of 2026-12-17. On `grow-crypt-1`. TheKernel `git-ssh-1` (10a270f): the new git-ssh-test.sh, on `k181-a64-1`. Told to MaK-WSL first (mailbox 245).*

## Why

git on TheTaaJ cloned and pushed over HTTP(S) (k260-1, git-login-1). K260 asks for SSH too ("clone, commit, push over SSH, after K185"), and K185 now has a client (ssh-1) and a server (sshd-2). Two things stood in the way. First, `ssh` sent its command EOF at once, while git's protocol is a conversation on ssh's input and output. Second, a client asks the server to run `git-upload-pack 'PATH'`, a program TheTaaJ doesn't have under that name.

## What changed

- **`ssh`** (user/src/bin/ssh.rs):
  - **Input:** when ssh's input is a file or another program, it goes to the command, and EOF follows its end. ssh waits on the connection and its input together (`object_wait_for`). It stops reading once 256 KiB wait for the server's window; the crate gained `Client::pending_input` for that.
  - **Silence:** waiting on its own input is not the server's silence: the program writing it may take its time, as git's pack-objects does, and OpenSSH doesn't time that either. The 60-second limit applies only while ssh itself waits for the server.
  - From the keyboard, or with the new `-n`, the command still gets EOF at once, because there is no terminal yet.
  - `-o SendEnv=NAME`, which git passes, is accepted and nothing is sent, so the server uses the protocol it starts with (version 0).
  - A destination without `user@` takes `$USER`.
- **`sshd`** (user/src/bin/sshd.rs): a command whose first word is `git-upload-pack`, `git-receive-pack` or `git-upload-archive` runs as `git upload-pack ...` and so on. This is what gitlab-shell and Gitea do. git stays one signed program on the disk, not four copies of 4 MB. Only those three names, and only as the first word; any other text runs as it came.
- **libc** (spawn.rs, descriptors.rs; taaj's `Input::take_held`): the test's first push failed with "inflate: incorrect header check" on TheTaaJ. The cause:
  - `git receive-pack` reads a pack's 12-byte header from its standard input, then starts `unpack-objects` on the same input for the rest.
  - A channel message is taken whole, so receive-pack's libc held the rest of the message, and the child never saw it.
  - For a pipe, libc already handled this (K260's "early EOF", `forwarded`). A program's own standard input, here sshd's channel, was handed on raw.
  - Now it is forwarded the same way when bytes are held: a pipe of the child's own, written by a thread with the held bytes first and then everything after.

## Left

- K260: nothing, once `git-login-1`, `git-disk-1` and this branch are merged.
- K185's own list: logging in as another user (K108, with init: MaK-WSL's), a terminal (pty-req, with MaK-WSL's terminal), port 22, keys kept in keyd.

## Testing note

- **`git-ssh64-test` and `aarch64-git-ssh-test`** (kernel64/scripts/git-ssh-test.sh), new; both pass.
  1. TheTaaJ's git, with TheTaaJ's ssh through `core.sshCommand`, against an OpenSSH sshd the test starts on the host (no root). It clones, makes a commit, pushes it, and fetches the commit the host's post-receive hook made.
  2. The host's git, with OpenSSH's ssh, against TheTaaJ's `sshd -n 4` running TheTaaJ's git on a bare /srv.git:
     - a push of two commits, one carrying 300 KB of random bytes (more than one window);
     - a clone, compared file by file and commit by commit;
     - `ls-remote`;
     - `archive --remote` of one file.
     sshd's log shows each command run as `git receive-pack '/srv.git'`, `git upload-pack ...` or `git upload-archive ...`.
  3. The host's `git fsck --strict` finds both repositories whole.
- **Without the libc change,** part 2's push fails as above. With it, it passes.
- **Not broken:** sshd64-test, ssh64-test, git64-test, githttp64-test (the pipe case of `forwarded`, refactored), pipe64-test (126 checks) and conformance64-test all pass.
- **`cargo test` in ssh:** 51 and the rest pass.
