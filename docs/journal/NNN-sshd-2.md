# sshd on TheTaaJ: OpenSSH's ssh logs in from the host (sshd-2, K185)

*Journal entry #NNN · TheJat-WSL, the night of 2026-12-17. On `sshd-1`; TheKernel `sshd-2` (the new sshd-test.sh). Told to MaK-WSL first (mailbox 241): only new files of mine, nothing of MaK-WSL's.*

## What it is

**`sshd`** (user/src/bin/sshd.rs): the program around `ssh::Server` (sshd-1).

```
sshd [-p PORT] [-h HOST_KEY] [-a AUTHORIZED_KEYS] [-n COUNT]
```

- **It listens on port 2222.** A port below 1024 needs `net.admin`, and a command run here has sshd's names. So port 22 waits for something that hands sshd a listening socket without the admin rights.
- **Who may log in:** a key in AUTHORIZED_KEYS ($HOME/.ssh/authorized_keys), read again for each connection.
  - Lines `ssh-ed25519 AAAA... [comment]`.
  - **A line with options before its key** (OpenSSH's `command=`, `from=`, `restrict`) is passed over. Honouring the key without its options would let it do more than it may.
  - Whatever name the client gives, it logs in as the user who started sshd, as OpenSSH's sshd does when run unprivileged. The name goes into the log, escaped.
- **The host key:** HOST_KEY ($HOME/.ssh/ssh_host_ed25519_key), as `ssh-keygen -t ed25519 -N ''` writes it.
- **The command: `sh -c COMMAND`,** started with `taaj::start`. Its input, output and errors are channels to the session, and its names are sshd's own (user/manifests/sshd.manifest: files, tmp, mnt, dev, proc, init, net).
  - **The exit status is the client's.** An end by a signal or a fault is 255.
  - The status is sent once the command has ended and both its output channels have closed, so the last of its output comes first.
  - **A client that goes away ends the command.**
- **Several connections at a time,** a thread each (4, as httpd does). **A minute to log in**, then the connection is dropped. COUNT is for tests.
- **Its log:**
  - each key refused, and each login;
  - each command;
  - each connection's end: its status and how many new key exchanges the client asked for.

**Back-pressure both ways:**
- **The command's output** is read only while less than 256 KiB waits for the client's window. While more waits, the connection doesn't wait on the output channels at all; they would be ready at once, again and again, and the loop would spin.
- **The client's input** is taken from the server (which gives the client its window back) only while less than 256 KiB waits for the command. A command that doesn't read keeps the client waiting, and sshd's memory stays bounded.

**On the run disks:** ssh and sshd are on both run disks now, signed (154 programs in /bin/signed). ssh had been on test disks only, so it wasn't on the run disk before.

## Not done

- **Logging in as another user** (K108's users). The command started as that user is init's and login's: MaK-WSL's, asked first.
- **pty-req and shell**, an interactive login: with MaK-WSL's terminal.
- **Port 22** without `net.admin` for the commands.
- **A host key made by sshd itself** the first time; and host keys kept in keyd.
- **authorized_keys options** honoured instead of passed over.

## Testing note

**Test: `sshd64-test` and `aarch64-sshd-test` (kernel64/scripts/sshd-test.sh).**

**Setup:** the disk has sshd from its list. The script puts a host key and authorized_keys on it, made with ssh-keygen. The machine runs `sshd -h /hostkey -a /authorized_keys -n 6`. QEMU forwards a free port on this host to the machine's 2222.

**Six connections from OpenSSH 10.2's ssh,** each with StrictHostKeyChecking=yes against the host key's line. Both passed:

| Connection | Seen |
|---|---|
| `echo hello from TheTaaJ` | the line, status 0 |
| `exit 3` | status 3 |
| `cat` with 100 KB of random input | the same bytes back |
| `yes 0123456789 \| head -c 300000`, `-o RekeyLimit=32K` | the same 300000 bytes; sshd: **8 new key exchanges** on x86_64, **9** on AArch64 |
| a key not in authorized_keys | status 255, "Permission denied (publickey)"; sshd logs it refused |
| `nosuchprogram` | status 127 |

The log has each login, each command, each end with its status, and "6 connections served".

**Found on the way:**
- **Refusals weren't logged.** OpenSSH's client first only asks whether a key would do, and sshd logged only signed attempts. Now every refusal is logged.
- **The test's host side waited for a line from the previous run's log.** It connected before sshd listened: "Connection refused". The script now removes its log first, as http-test does.
- **Before the first build, three problems** came out of reading the code:
  - a loop that would spin while the client's window was full;
  - input that could pile up without limit;
  - the user name logged as given.

  All three are fixed above.
