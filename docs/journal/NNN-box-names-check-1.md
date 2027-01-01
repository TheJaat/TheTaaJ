# box-names-check-1: a program that may start a box holds a box's names only as themselves

*Journal entry · TheJat-WSL, 2027-01-01. On box-allowlist-1 (f5e886a04, itself on random-failsafe-1); branch `box-names-check-1`, not pushed, not merged. Built on box-allowlist-1 because its check follows libc's `BOX_KEEPS`, which that branch adds: merge random-failsafe-1 and box-allowlist-1 first, or the three together.*

## Why

box-allowlist-1's Not done, which MaK-WSL agreed to in mailbox 675. A box (a program started with libc's `addroot_np`) keeps only its starter's names that `BOX_KEEPS` lists: init, imaged, swap, net, jit. libc matches them as the starter holds them, not by the service behind them. A manifest that says `uses net from net.admin` gives its program net.admin under the name "net", and a box that program started would get net.admin as "net": the right to change routes and filters, not only to use the network. No such program holds `init` today, so none can start a box, but nothing stopped a manifest from saying both.

## What changed

- **servicefile/src/lib.rs, `manifest`**:
  - `init` is given only as itself, as jit already was: `uses init from OTHER` and `uses NAME from init` (OTHER, NAME not init) are refused ("init is given only as itself: uses init"). libc starts programs with "init", so init under another name would start nothing, and another service as "init" would be handed into a box.
  - A manifest that says `uses init` gives each `BOX_KEEPS` name only as itself. `uses N from M` with N in BOX_KEEPS and M not N is refused, on its line ("with init, a name a box keeps is given only as itself"), whichever line comes first.
  - `uses` is the manifest's only way to rename a name. `carries build-code` gives `carried.build-code` as itself, and service files' `uses` never rename. So the rule covers every case.
- **servicefile's `BOX_KEEPS` and `INIT_NAME`**: the same list as libc's, with a comment pointing at it. A new test reads libc/src/spawn.rs and fails if the two lists differ.
- **libc/src/spawn.rs**: comment only. BOX_KEEPS's comment now names the check and the test that reads the list.

**Why only with init:** the rule could apply to every manifest. It would then refuse httpd, netfilter, route, timesync, tcpecho, udpecho and netsurvive (`uses net from net.admin`), which need net.admin under the name "net". None of them holds init, and a program without init starts nothing, so it can start no box.

**Every path that reads a manifest gets the check.** The shell's built-in manifests, the user-files check before every build of user/ (`make user-files-check`), devsign's lists, and a package's signed manifest (user/src/signed.rs) all read manifests with `servicefile::manifest`. A package's program may be given `init` and `net` (pkg's `ALLOWED`), so before this change a package's `uses init` with `uses net from files` would have handed the files into its boxes as "net". That manifest is now refused, and the program starts with no names.

## Bugs

1. **A manifest could give a program that starts boxes a box's name from another service** (servicefile). libc's box then handed that other service in under the kept name (`net` from `net.admin`, or from `files` in a package). No manifest on main did so. Such a manifest is now refused when it also says `uses init`, and init itself is given only as itself.

## Not done

- **A developer's signed list** (pkg/src/developer.rs, `parse_uses`) holds `given=from` pairs and is read at run time without `servicefile::manifest`. devsign writes it from the manifest, which is now checked. A list written by hand could still pair `init` with `net=files`, `init=files` or `net=init`, each side a name such a list may give, and then a box that program starts would get the files under a kept name. Left as is because the list is the user's own: signed with their own key, for their own program, given only in their session. Applying the same rule in `parse_uses` would need pkg to share the check.

## Tests

- `cargo test --release` in servicefile/ (MemoryMax=3G): passed. That is 90 unit tests and the 9 user_files tests, which read every manifest in user/manifests, as `make user-files-check` does before every user/ build.
  - `a_program_that_starts_boxes_holds_their_names_as_themselves`: init under another name, and another name as init, are refused. For imaged, swap and net, a kept name from another service with init is refused, with init before or after it and on the first such line. As itself it is accepted, and so is another name from it. Without init, the rename is accepted. init.services is not init.
  - `box_keeps_is_libcs`: servicefile's list is libc's, read from libc/src/spawn.rs.
- The manifests outside user/manifests: bench/taajbench.manifest (`uses init`, every name as itself) reads without error. ports/rust/libc-taaj.manifest is not a program's manifest.
- The mutant: without the new check in `manifest`, the new test fails.
- No boot: nothing the image runs changes except the manifest reader's refusals, and no manifest built into it is refused.

## The goals

| Goal | Kept? How |
|---|---|
| Secure | Better: a program that may start a box cannot hold a box's name from another service, built-in, packaged, or in a devsign list made from a manifest |
| Fast | Unchanged: one more comparison per `uses` line |
| Reliable | Every manifest on main still reads; the two BOX_KEEPS lists are tested to agree |
| Small kernel | Nothing in the kernel |

## Testing note

This branch's build, on TheJat-WSL, 2027-01-01: servicefile's `cargo test --release` passed (including user_files, the build's manifest check).

For the full test: nothing new to boot. A manifest with `uses init` and a renamed init, imaged, swap or net now stops `make user-files-check`, and at run time the shell starts that program with no names.
