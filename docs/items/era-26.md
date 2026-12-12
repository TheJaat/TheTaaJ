# Era 26 · Packages and updates

*Part of the work list. The rules, who is doing what now, and what waits for the user are in [`docs/who-does-what.md`](../who-does-what.md); the lanes in [`docs/lanes.md`](../lanes.md).*


**Done when**: a program is installed, updated and removed on TheTaaJ with one command, from a signed package, its files and its manifest placed by a package service; the system itself (kernel, libc, services) is updated the same way, with the old version kept until the new one has booted (Era 21's A/B kernels); and an update that fails leaves the system as it was. Whose it is, and when, is for the user to say. The assistant's draft (`docs/ai-assistant.md`) asks for a package manager for programs and models; this is it. Pointed to: K106 and K105 (Era 18), K132 and K134 (Era 21), J46.

What is right: TaajFS commits atomically (copy-on-write), so an update could be made all-or-nothing; programs already run with only what is granted to them, which a package's manifest can declare; the disk is built reproducibly from recipes on the host (`tools/tfstool-rs`, `put-*.sh`).

What is missing: **everything on the disk is put there from the host**: there is no package, no package format, no way to install or remove a program on TheTaaJ but copying files; no update of the system from TheTaaJ; no record of which file belongs to which program; no versions; no signatures.

| # | Item | Size | Notes |
|---|---|---|---|
| J98 | **A package format**: an archive of files, a manifest (Era 18's, with the services the program needs), a version, its dependencies, a signature | M | First **Done (entry 324, `crypto-1`)**: the `pkg` crate - files, manifest, version, needs, an Ed25519 signature in the format every signed thing will share (docs/signatures.md), read strictly; `tools/pkgtool` |
| J99 | **A package service, as packagefs** (the user, 2026-12-08: "packagefs first"): packages are not unpacked. Each signed package file stays whole in `system/packages/`; a list there, `active`, names those in use; the `packages` service checks each one's signature (streaming: it signs a SHA-256) and shows the files of all of them together, read-only, at `/system` - a file service like `/proc`. Installing, updating and removing a set of packages is one RENAME of a new list over `active`: a crash leaves the old set or the new one. `pkg list/add/remove` on TheTaaJ. A package keeps what it writes outside `/system` (`/settings`, `/var`): the manifest names where | M-L | After J98 (done). In its first branch (`pkgfs-1`) a program reaches `/system` through its manifest (`uses packages`); the shell's own view of `/system` and finding programs in `/system/bin` is a small change to `shell.rs`, MaK-WSL's, to be asked, not made |
| J100 | **Packages built on the host** from the same recipes that build the disk today, so the disk is made of packages | M | After J98 **Done (entry 324, `crypto-1`)** for the test disks: every program a package of its own, signed with the tree's key, installed and recorded in var/packages. Left (checked 2026-12-12): the run disks (kept from run to run) made of packages too: their programs are still put, for J99's updates to replace |
| J101 | **A repository**: a signed index of packages, fetched over the network (after K37, TLS) or from a USB stick | M | After J99 |
| J102 | **System updates**: the kernel (through Era 21's A/B), libc and the services as packages; the previous version kept until the new one has run | L | After K132; on packagefs (J99) an update is a new `active` list, the old one kept until the new set has booted |
