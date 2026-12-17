# ssh: new key exchanges when the server asks, and the command's bytes as they come (ssh-rekey-1, K185)

*Journal entry #910 · TheJat-WSL, the night of 2026-12-17. On `k106-tests-1`; TheKernel `ssh-rekey-1` (ssh-test.sh). From ssh-1's "Not done": a server's second KEXINIT ended the connection (`Error::Rekey`).*

## Why

OpenSSH's sshd asks for a new key exchange at its RekeyLimit. With no limit set, its default for these ciphers is a great deal of data, so ssh-1 left it out. But anyone may set the limit, and many do: tens of megabytes, or by time.

Until now, a command whose output went past the limit lost its connection part way through.

## The change (the `ssh` crate)

**A server's KEXINIT after the first exchange starts a new one** (RFC 4253 9). The connection's own state is kept meanwhile, in a separate `Rekey`: None, Reply, NewKeys.
- Our KEXINIT goes out, with a new cookie, then our share.
- **The server's reply** is checked as the first was: its signature on the new H.
- **The host key must be the one trusted at the first exchange.** Nobody is asked again: another key ends the connection with the new `Error::HostKeyChanged`, which replaces `Error::Rekey`.
- **The keys** are derived from the new K and H with the first exchange's session id. Then our NEWKEYS goes out and our keys change, and theirs change at their NEWKEYS.
- **Strict or not stays the first exchange's.** OpenSSH sends its strict marker only in its first KEXINIT. Under strict-kex, sequence numbers reset at each NEWKEYS.

**Between our KEXINIT and our NEWKEYS,** only the exchange's own messages go out (7.1): DISCONNECT, IGNORE, UNIMPLEMENTED, DEBUG, KEXINIT, NEWKEYS, and 30-49.
- Anything else this side makes meanwhile is held, in order, and sent in the new keys after our NEWKEYS. That covers the command's input, EOF and window adjustments.
- From the server, anything else between its KEXINIT and its NEWKEYS is refused.

`Client::rekeys` counts the new exchanges done.

**What it still does not do:** ask for a new exchange itself. sshd asks.

## The `ssh` program

- **The command's output and errors are written as they come** (`taaj::write`, `taaj::write_error`). They were printed as text one piece at a time (`String::from_utf8_lossy`), so a character cut between two packets, or any byte that isn't UTF-8, came out as U+FFFD. A file sent with `ssh host cat file > copy` could not have come through whole.
- **`-v` adds a last line:** how many bytes the command's output had, and how many new key exchanges the server asked for.

## Found on the way

- **The boot test's helper** `sshd NAME PORT HOSTKEY` now takes extra configuration lines, written before its fixed ones: sshd takes the first value it reads for each keyword. The helper's variables have names of their own: a first version set `port` and so pointed every earlier command at the last sshd.
- **For MaK-WSL: quotes, `|` and `>` typed in this test never reached the shell.**
  - The shell's line had a space where each one was, and the spaces around them came through. key-names.py has keys for all three, and handles-test types `>` fine, so it may be the speed or length of the line. Long lines here were over 150 characters.
  - That's why the step runs a script on sshd's side instead of a pipe.
- **K106: four boot tests broken by unsigned programs**, fixed in k106-tests-1 (the entry before this one).

## Not done

- **Asking for a new exchange from this side.** It would matter only past about 2^32 blocks with AES-GCM; OpenSSH's own limit is far below that.
- The rest of ssh-1's list: the server, pty and shell, keys under a passphrase, RSA and ECDSA keys, hashed known_hosts names, and the command's input from a terminal.

## Testing note

- **Host:** 3 new tests and one changed; 29 tests in all, passing.
  - **A new exchange, twice in a row,** with every method and cipher that matter, strict or not. Input typed in the middle is held until our NEWKEYS, then sent before EOF in the new keys. The output before, between and after arrives whole.
  - **A host key that changes** in a later exchange: the connection ends, and the server is told why in the old keys, with no NEWKEYS.
  - **Out of place:** data from the server in the middle of an exchange, and a second KEXINIT before the first ends.
  - **The test server now behaves as OpenSSH's does:** its later KEXINIT has no strict marker, and it keeps the first exchange's session id.
- **Six mutations, all caught:**
  - nothing held during the exchange;
  - strictness taken from the later KEXINIT;
  - the host key not compared;
  - our sequence numbers not reset at the later NEWKEYS;
  - theirs not reset;
  - anything taken in the middle of the exchange.
- **Boot tests:**
  - ssh64-test and aarch64-ssh-test gained a third sshd, with `RekeyLimit 32K` and `LogLevel DEBUG` on the first sshd's host key. ssh -v runs a script there that sends 300000 zero bytes.
  - Both passed: "ssh: 300000 bytes of output, 10 new key exchanges the server asked for". sshd sent 11 KEXINITs.
  - The test also checks sshd's count: at least three.
- **By hand, first:** with the same sshd, 300000 bytes of text (`yes`) came through 10 new exchanges, and ssh exited 0. The serial log could not keep up with the console (226272 bytes missing), which is why the test sends zeros, which the console doesn't show.
- **The fuzz crate** still compiles (`cargo check --all-targets`).
