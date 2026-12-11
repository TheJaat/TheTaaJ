# /etc/hosts and localhost before DNS (hosts-1)

*Journal entry #NNN · hosts-1, written on TheJat-WSL, 2026-12-10, in the `network` lane; stacked on net-rings-1. Asked for by MaK-WSL (mailbox 43): `browse` reads `/etc/hosts` itself, because the system's resolver did not.*

## Why

Every Unix looks a name up in `/etc/hosts` before it asks a name server: it is how a machine names itself, its neighbours on a network with no DNS, and a test's servers. TheTaaJ's resolver (`taaj::net::Net::resolve`, which libc's `getaddrinfo` calls) knew `localhost` and addresses written as addresses, and asked DNS for everything else; nothing on the disk was under `/etc` at all. So `browse`, the first program to need a name only the machine knows (`taaj.test` in its HTTPS test), parses the file itself.

## What it is

- **`net::hosts`** (the `net` crate, tested on the host): the file's form - an address (IPv4 or IPv6), then names and aliases, separated by spaces or tabs; `#` to the end of the line a comment. A line whose first word is not an address, or that has no name, is skipped, and the rest of the file still counts. Names are matched with case ignored, a dot at the end of the name asked for ignored. Every line naming the name counts, in the file's order, each address once. `known` adds `localhost`: both loopbacks (127.0.0.1, then ::1) when the file does not name it - so it works with no file.
- **The network service reads the file** (`HOSTS`, `abi::net` 16, `idl/net.idl`'s `Hosts` and `HostsFound`): most programs given the network are given nothing else (`cnet`, `ping`, `netbench`, `tcpsend` - least privilege), so the file is read for them by the service they already have. It reads it through `files.look`, the read-only view of the files (`uses files.look` in `net.service`), with a second's patience, and keeps it in a `taaj::net::HostsFile`: at each lookup one STAT, and the file read again only if its change stamp or size moved. The answer is the addresses, 16 bytes each (an IPv4 one as ::ffff:a.b.c.d), 16 at most.
- **`Net::known(name)`** asks it; `taaj::net::hosts(name)` does with the service if there is one, and else reads the file itself if the program has the file service (a `HostsFile` of its own); either way `localhost` is both loopbacks if the file does not name it. A service from before HOSTS (BAD_REQUEST) or none answering: the program reads the file itself.
- **`Net::resolve`** (Rust's lookup) and **libc's `getaddrinfo`** look there first: glibc's default order, files then DNS. `getaddrinfo` takes the file's addresses of the family asked for (IPv6 ones too, for AF_INET6 or AF_UNSPEC) and needs no network for them; a name the file gives no address of that family goes on to DNS, as glibc's files-then-dns does.
- **A default `/etc/hosts`** on every disk the build makes - the test disks, the run disks of both CPUs - from `tools/hosts.default` (localhost's two lines) by `tools/put-hosts.sh`, which leaves a disk's own file alone. The same text is `net::hosts::DEFAULT` (`include_str!`), checked by a host test.
- **`cnet loop NAME`**: listens on a free port, connects to NAME's first address there, and passes a line across - a connection by a name, from C.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the file is read | The network service, through the read-only `files.look`; a program with no network service, itself | In each program: most network programs are not given the files, and giving each of them the files to read one file would widen what every one of them can reach - tried first, see Bugs; libc only: Rust programs (`browse`) would still read it themselves |
| Seeing a change | One STAT a lookup, the file read again when its stamp or size moved | Read once per program: an edit would not count until a restart; a watch (J69): a channel kept open in every program that ever looked a name up |
| Order | The file, then DNS; no `/etc/nsswitch.conf` | A configurable order: one order is all anything here needs |
| `localhost` with no file | Both loopbacks, IPv4's first | Only what the file says: a disk without the file would lose `localhost` |
| A name the file gives in the other family only | On to DNS | Saying "no address": glibc's files module answers per family, and then asks DNS |
| The default file's text | One copy, `tools/hosts.default`, included by the Rust side | Two copies, one in the script and one in Rust |

## Bugs

- **My first design read the file in each program, and the boot test found the programs could not.** `taaj::net::hosts` read `/etc/hosts` through the program's own file service; `cnet`'s manifest is `uses net` alone, so it had none, knew only `localhost`, and the lookup after the line was written still said no such name. Unit tests could not see it - the parser was right; whoever reads the file was not allowed to. The network service, which every such program has, reads it now (HOSTS), with read-only files.
- **A doc quote of net-rings-1's was stale.** The FIN test net-rings-1 added to `net/src/tcp.rs` moved three blocks chapter 14 quotes; I had not run doc-check after that commit. Refixed here (`doc-refix`); the queued net-rings-1 has the stale numbers until this branch follows it.
- **boot64 counts the test disk's root.** `ls` of `/` was to show 9 directories; `/etc` made it 10. The expectation (`EXPECT_FILES`) names `etc/` and says 10; no other test lists the root.
- **`tfstool get` takes no file to write to.** My first `put-hosts.sh` gave it one, so every disk would have looked as if it had no `/etc/hosts`, and a run disk's own file would have been overwritten. Tried on a scratch disk before any boot: it writes to standard output.
- **My first boot test typed what it did not mean.** `tcp-test.sh`'s own `keys` sends no `/` (the shell got `append etchosts ...`, a file of that name, and the lookup after it rightly found nothing), and its `$dns` already has the address in it (I typed `10.0.2.2:10.0.2.2:PORT`). The path is typed through `key-names.py`, as the newer tests do, and `$dns` alone. Capitals and hyphens are not sent as typed either: the case-insensitive match is tested on the host, and the boot test's name is `hostsonly.test`.

## How I checked it

- **Host:** `net::hosts`, 9 tests (the HOSTS answer's encoding both ways, a short one and one too long refused, the first 16 of 40 kept) - aliases and tabs, case and a dot at the end, comments anywhere (after a name with no space, a whole line, CR LF), wrong lines skipped (a number over 255, not an address, an address with no name, a short IPv4, a wrong IPv6) with the next line still found, IPv6 and one name on several lines in the file's order and each address once, a line of 2000 names (over 16 KiB), `localhost` with no file, an empty file, a file that does not name it and one that does, and the default file. `net` 132 in all; `protocols` 41 and `abi` 62 (HOSTS); idl-check, unsafe-check, coverage.
- **`put-hosts.sh`** on a scratch disk: the default put on a new disk; a disk's own file left as it was.
- **`cnet loop localhost`** built and run on Linux too (the same source): `cnet: loop localhost: 127.0.0.1, 15 bytes across`.
- **Boot tests:** tcp64 and aarch64-tcp - `cnet resolve hostsonly.test` against the test's name server says no such name; `append /etc/hosts 127.0.0.1 hostsonly.test`; the same lookup then 127.0.0.1 (the file read again because it changed); `cnet loop hostsonly.test` and `cnet loop localhost` connected and passed the line - the name read by the network service for `cnet`, which has no files. http64; boot64 (the root listing with `etc/`).

## Not done

- **`browse` can drop its own reading.** `Fetcher::address` already falls back to `Net::resolve`, which now reads `/etc/hosts` first; its `hosts` list and the reading in `Fetcher::new` can go (MaK-WSL's, after this merges). `Fetcher::known` reports the count of names for the log - it would report the trusted certificates alone. `browse-test.sh`'s own `/etc/hosts` still works: it overwrites the default.
- **AAAA questions**: DNS is still asked for IPv4 addresses only; IPv6 names come from the file alone.
- **`gethostbyname`**, and the reverse (`getnameinfo` from the file): neither is in libc yet.

## What I learned

The resolver was one function in two places' way; the file goes in front of both by being in the one they share. The only design question was when to read the file again - a stamp the file service already keeps made "whenever it changed" cost a single round trip.

## Testing note

Start: `make run64`

| Type | You should see |
|---|---|
| `cnet resolve localhost` | `cnet: localhost is 127.0.0.1, port 80` |
| `append /etc/hosts 127.0.0.1 here.test`, then `cnet resolve here.test` | `cnet: here.test is 127.0.0.1, port 80` |
| `cnet loop here.test` | `cnet: loop here.test: 127.0.0.1, 15 bytes across` |
