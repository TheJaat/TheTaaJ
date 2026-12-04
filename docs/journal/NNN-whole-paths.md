# httpd and fileman, started in another directory, looked for their files there (whole-paths)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-04. Found by the user, trying main's network in VMware Workstation.*

## Bugs

### 1. `httpd` after `cd bin`: "/www: no such file or directory"

#### Evidence

The user, at the shell of main booted in VMware (the serial log):

```
cd bin
...
httpd
[init] started httpd for the shell, from a file
httpd: /www: no such file or directory
[process] 69 "httpd" exited with code 1
```

`/www` was on that disk: `tfstool ls build/vmware-disk.img www` lists `about/`, `index.html` and `style.css`.

#### Cause

`Files::resolve` gives the path from the root *without* its '/' - "www" for `/www`, "" for the root - as the file service takes it (`fileserver::path::resolve`). `httpd` kept that, and gave it back to the file calls (`stat`, and each request's name after it). But a file call resolves the name it is given again, and a name with no '/' in front is from the program's current directory: started in `/bin`, "www" is `/bin/www`. The message added the '/' back for showing, so it named the right directory and hid the wrong one. From the root (where every test started it) the two are the same.

#### Fix (`user/src/bin/httpd.rs`)

The site is kept as `path::display(&files.resolve(...))` - "/www", a path from the root whatever the directory - and a request's name is put after it (after "/" at the root, not "//").

#### Proof

`http-test.sh` now types `cd bin` before `httpd 80 /www 22`.

- With the fix: `http64-test` and `aarch64-http-test` passed (`httpd: serving /www on port 80`, the host's 19 checks).
- Without it (the test changed, the old `httpd`): `http64-test` failed, its log saying `httpd: /www: no such file or directory`, as in VMware.

### 2. `fileman`, started in a directory, listed a directory inside it

#### Evidence

Not seen by anyone: found by looking for the same mistake in every program that calls `Files::resolve` (`cp`, `edit`, `fileman`, `httpd`). With the old `fileman` and the changed test (`cd pics`, then `fileman`), `edit64-test`'s log: `[fileman] pics: no such file or directory`.

#### Cause

The same. `fileman` starts at its argument, or the current directory (`Files::directory`), both slashless - "pics" - and the file calls read that as `/pics/pics`. The parent (`..`) and the names inside were made from it too.

#### Fix (`user/src/bin/fileman.rs`)

Its starting directory is `path::display(...)`: "/pics", or "/" at the root, which it already used there.

`cp` (it compares two resolved paths and passes neither back) and `edit` (it only shows the path) are right as they are.

#### Proof

`edit-test.sh` now types `cd pics`, then `fileman` with no argument, then `cd` back. Its checks say `[fileman] /pics: 4 entries` and `removed /pics/pic.jpg`.

- With the fix: `edit64-test` and `aarch64-edit-test` passed.
- Without it: `edit64-test` failed, "fileman did not list pics".

## Testing note

- `http64-test` and `edit64-test` (and their AArch64 twins) start `httpd` and `fileman` in a directory other than the root.
- By hand: `cd bin`, then `httpd`: it must say `httpd: serving /www on port 80`, and a browser on the host, at the machine's address, must get the site.
