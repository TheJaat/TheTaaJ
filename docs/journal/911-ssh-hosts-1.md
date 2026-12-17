# ssh: known_hosts' hashed names and patterns (ssh-hosts-1, K185)

*Journal entry #911 · TheJat-WSL, the night of 2026-12-17. On `ssh-rekey-1`. From ssh-1's "Not done": hashed names (`|1|`) and patterns with `*`, `?` and `!`. Kernel unchanged.*

## Why

**Debian and Ubuntu set HashKnownHosts yes** in their ssh_config. So a known_hosts file brought over from one of them, as ~/.ssh is, had no line `ssh` could read: every host in it was "not known". Under the default strictness that meant every host was refused.

**Patterns** are what a hand-written or system-wide file uses: `*.example.org` for a whole site, `!` to leave one out.

## The change (`ssh/src/keys.rs`)

A known_hosts line's first field names a host when either of these holds:

- **It is hashed, `|1|SALT|HASH`** (OpenSSH's hostfile.c). HASH is HMAC-SHA1, keyed with SALT, of the name in lower case. The name is `[host]:port` for a port other than 22, as for plain lines. Salt and hash are base64 and 20 bytes each.
  - Anything else in that form names nothing.
  - A hashed field is one name, never a list.
- **It is a list of patterns, split by commas** (sshd(8)): the name matches one of them and no pattern with `!` before it. Matching ignores ASCII case. `*` is any run of characters, `?` is any one.
  - The matcher backtracks only to the last `*`, so it is linear in practice and never exponential.
  - A list of only `!` patterns names nothing, as in OpenSSH.

HMAC-SHA1 is the crypto crate's (`hmac::<Sha1>`). Here SHA-1 only hides a name; it guards nothing, so its weakness as a signature hash doesn't matter.

**Lines `ssh` adds stay plain.** Hashing them would be HashKnownHosts, a choice `ssh` has no configuration for yet.

## Docs

- documentation/14-networking.md: a sentence on the names known_hosts may hold. A paragraph on new key exchanges, which ssh-rekey-1 left out of the book.
- ssh.rs's header.
- doc-check: 397 problems before the change and after, none near these lines. That's the book against this stack; nothing here is new.

## Not done

- Writing hashed lines (HashKnownHosts).
- CheckHostIP: a second line for the address.
- `@cert-authority` (host certificates), which still names nothing.

## Testing note

- **Two new tests;** 31 in the crate, all passing.
  - **OpenSSH's own lines:** `ssh-keygen -H` (OpenSSH 10.2) hashed "example.org" and "[10.0.2.2]:2222" with a new key. Both are found, in any case. The other port, and another host, are not.
  - **A hash with one bit changed, a short salt, a field cut short, and a hashed field in a list** name nothing. The first version of the test changed only a base64 padding bit, which decodes to the same bytes; it was caught by the test failing and fixed.
  - **Patterns:** `*.example.org,!bad.example.org`, `10.0.2.?` and `[10.0.2.2]:*` against matching and non-matching hosts. A table of 12 cases checks `*` and `?` directly.
- **Six mutations, all caught:** the name not lowered before hashing; `!` ignored; no backtracking; trailing `*` not matching empty; `?` not matching any character; the hash not compared.
- **The image builds;** ssh64-test passed (its known_hosts lines are plain, through the new code).
