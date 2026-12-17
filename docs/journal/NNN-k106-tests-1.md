# tlsserve and ssh signed on their test disks: four boot tests broken by K106 (k106-tests-1, K106)

*Journal entry #NNN · TheJat-WSL, the night of 2026-12-17. On `rows-true-3`. Found while testing ssh-rekey-1. Without it, the full test of this stack would have failed these four.*

## What was wrong

Since `k106-2`, the shell grants a program its manifest's names only if the program is signed, in the disk's /bin/signed. k106-2 is in this stack and not on main yet.

- **tls64-test, aarch64-tls-test, ssh64-test and aarch64-ssh-test** made their disk with `make-test-disk`, then put tlsserve or ssh on it with `put-program`. So the program was not in the disk's signed list.
- **Both have manifests** (the network; ssh's files). The shell started them with no names:
  - "ssh: not signed (not in the signed list): started with no names", then "ssh: no files for this program";
  - tlsserve had no network.

## The change

Each of the four names its program in the disk's own list: `make-test-disk`'s third argument (`make-test-disk-from`'s fifth for AArch64). That list is packaged, signed and put in /bin/signed with the rest. The `put-program` lines are gone.

**Other rules were checked:**
- Three more put a program after the disk is made: suspend64 (threadcheck) and the debugger's tests (debugee). Those programs have no manifest, so they get no names either way; nothing changes for them.
- Of the boot logs in build/, only ssh64's showed the refusal. Most of them predate k106-2 in this tree, so the full test may still find a program put another way, by a script. Look for "is not signed (not in the signed list)" in a failed test's log.

## Testing note

On this stack, with ssh-rekey-1's changes in the tree: tls64-test, aarch64-tls-test, ssh64-test and aarch64-ssh-test passed.
