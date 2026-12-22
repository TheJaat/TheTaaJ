#!/bin/sh
# self-build-tree.sh - what TheTaaJ builds itself from (selfbuild-7,
# J97/J25): the tree at HEAD, the scripts that build it, the stamps and
# keys, and what cargo needs offline - for a disk (self-build-test) or
# for the host's own run of the driver (self-build-plan-test).
#
#   usage: self-build-tree.sh WORK SCRIPTS KERNEL_KEY
#
# SCRIPTS: what make self-build-scripts wrote (SELF_BUILD_SCRIPTS) for the
# place the copy will be at. KERNEL_KEY: the kernel key the copy signs
# with - one made for the test, never the tree's own or a real one (the
# test disk's signing key is in SCRIPTS/disk, put there by make
# self-build-scripts from the SIGNING_KEY it was given). Writes, in
# WORK (which must not exist yet, or be empty):
#
#   tree/    the superproject at HEAD and both submodules at the commits
#            it records (git archive: no .git, no build/, no target/),
#            as they are - user/, libc/ and kernel64 name their shell
#            rustc wrapper, which TheTaaJ runs as no program; the driver
#            names tools/rustc-remap in RUSTC_WRAPPER, which comes first -
#            and in it SCRIPTS in
#            build/selfbuild/self-build (the stamps among them, and as
#            build/selfbuild/stamps); the key as build/keys/kernel.key
#            (the signing script's default).
#   rust/library   Rust 1.100.0's library/ (rust-src), for build-std: on
#            TheTaaJ at /lib/rustlib/src/rust/library, its sysroot's.
#   vendor/  the library's crates.io dependencies, each NAME-VERSION, from
#            the release's vendored crates (host-tools/rustc-1.100.0/vendor,
#            VENDOR to name another).
#   home/config.toml   CARGO_HOME's configuration (SCRIPTS/cargo-config.toml),
#   home/remap-flags   the place's path mappings, for tools/rustc-remap.
#
# The tree is HEAD's, not the working tree's: what is built is a commit,
# and the host's build compared with it must be of the same one - so the
# tracked files must not differ from HEAD (each repository's revision.h
# excepted: every build of the loaders writes it, and the driver writes it
# again from the stamps). The submodules' checkouts must be the commits
# the superproject records.
set -eu
[ $# -eq 3 ] || { echo "usage: self-build-tree.sh WORK SCRIPTS KERNEL_KEY" >&2; exit 2; }
WORK=$1
SCRIPTS=$2
KEY=$3
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
VENDOR=${VENDOR:-$ROOT/host-tools/rustc-1.100.0/vendor}
fail() {
    echo "self-build-tree: $1" >&2
    exit 1
}
[ -f "$SCRIPTS/self-build-x86_64.sh" ] && [ -f "$SCRIPTS/cargo-config.toml" ] && [ -f "$SCRIPTS/stamps" ] \
    || fail "$SCRIPTS is not make self-build-scripts' output"
[ -f "$KEY" ] || fail "no kernel key $KEY (kernel-sign keygen)"
[ -d "$VENDOR" ] || fail "no $VENDOR (the release's vendored crates: make rustc64)"
SYSROOT=$(rustup run 1.100.0 rustc --print sysroot) || fail "no host rustc 1.100.0"
LIBRARY=$SYSROOT/lib/rustlib/src/rust/library
[ -f "$LIBRARY/Cargo.lock" ] || fail "no Rust sources in $LIBRARY (rustup component add rust-src --toolchain 1.100.0)"
mkdir -p "$WORK"
[ -z "$(ls -A "$WORK")" ] || fail "$WORK is not empty"
mkdir -p "$WORK/tree" "$WORK/rust" "$WORK/vendor" "$WORK/home"

# HEAD, as it is: nothing tracked changed but revision.h.
changed=$(cd "$ROOT" && git status --porcelain --untracked-files=no --ignore-submodules=all)
[ -z "$changed" ] || fail "the tree differs from HEAD - commit first: $(echo "$changed" | head -3 | tr '\n' ' ')"
for sub in kernel bootloader; do
    want=$(cd "$ROOT" && git rev-parse "HEAD:$sub")
    have=$(git -C "$ROOT/$sub" rev-parse HEAD)
    [ "$want" = "$have" ] || fail "$sub is at $have, HEAD records $want (git submodule update)"
    changed=$(git -C "$ROOT/$sub" status --porcelain --untracked-files=no | grep -v ' headers/revision\.h$' || true)
    [ -z "$changed" ] || fail "$sub differs from its commit: $(echo "$changed" | head -3 | tr '\n' ' ')"
done
# The scripts' stamps are this commit's: the products carry TAAJ_COMMIT,
# and make's build compared with them is HEAD's.
stamp=$(sed -n 's/^export TAAJ_COMMIT=//p' "$SCRIPTS/stamps")
head=$(cd "$ROOT" && git rev-parse --short HEAD)
[ "$stamp" = "$head" ] || fail "the scripts were written at $stamp, HEAD is $head: make self-build-scripts again"
(cd "$ROOT" && git archive --format=tar HEAD) | (cd "$WORK/tree" && tar -xf -) || fail "git archive of the superproject failed"
for sub in kernel bootloader; do
    mkdir -p "$WORK/tree/$sub"
    git -C "$ROOT/$sub" archive --format=tar HEAD | (cd "$WORK/tree/$sub" && tar -xf -) || fail "git archive of $sub failed"
done
mkdir -p "$WORK/tree/build/selfbuild/self-build" "$WORK/tree/build/keys"
cp -r "$SCRIPTS/." "$WORK/tree/build/selfbuild/self-build/"
cp "$SCRIPTS/stamps" "$WORK/tree/build/selfbuild/stamps"
cp "$KEY" "$WORK/tree/build/keys/kernel.key"
cp "$SCRIPTS/cargo-config.toml" "$WORK/home/config.toml"
cp "$SCRIPTS/remap-flags" "$WORK/home/remap-flags"

(cd "$SYSROOT/lib/rustlib/src/rust" && tar -cf - library) | (cd "$WORK/rust" && tar -xf -) || fail "cannot copy Rust's library/"
# The library's dependencies (tools/user-build-tree.sh's rule): its
# Cargo.lock's crates.io packages, from the release's vendor/, as
# NAME-VERSION - cargo's own name for them in its registry, which the
# path mappings name.
python3 -I -c '
import os, re, sys
lock, vendor = open(sys.argv[1]).read(), sys.argv[2]
for name, version in re.findall(r"\[\[package\]\]\nname = \"([^\"]+)\"\nversion = \"([^\"]+)\"\nsource = \"registry", lock):
    for directory in (name + "-" + version, name):
        toml = os.path.join(vendor, directory, "Cargo.toml")
        if os.path.isfile(toml) and re.search(r"(?m)^version = \"%s\"" % re.escape(version), open(toml).read()):
            print(directory, name + "-" + version)
            break
    else:
        sys.exit("not vendored: %s %s" % (name, version))
' "$LIBRARY/Cargo.lock" "$VENDOR" > "$WORK/vendored.txt" || fail "the library needs a crate the release did not vendor"
while read -r directory name; do
    mkdir "$WORK/vendor/$name"
    (cd "$VENDOR/$directory" && tar -cf - .) | (cd "$WORK/vendor/$name" && tar -xf -) || fail "cannot copy $directory"
done < "$WORK/vendored.txt"
rm "$WORK/vendored.txt"
echo "self-build-tree: $WORK - tree $(du -sk "$WORK/tree" | cut -f1) KiB ($(find "$WORK/tree" -type f | wc -l) files), rust $(du -sk "$WORK/rust" | cut -f1) KiB, vendor $(du -sk "$WORK/vendor" | cut -f1) KiB"
