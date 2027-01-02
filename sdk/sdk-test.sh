#!/bin/sh
# sdk-test.sh - the SDK works outside the tree (sdk-1, docs/design/sdk.md):
# unpacked where the tree cannot be read, it makes, builds, packages,
# signs and runs a Rust app and a C app, and TheTaaJ starts each, signed
# by its package.
#
#   usage: sdk-test.sh TARBALL SCRATCH [SCREENS]
#
# SCRATCH is emptied first and deleted when the test passes (kept, and
# named, when it fails). It must be outside the tree. SCREENS, if given,
# is where the two boots' screen dumps are kept (rapp.ppm, capp.ppm). `make sdk-test`
# runs this; run it under the test lock - it boots QEMU twice:
#   flock /tmp/taaj-test64.lock flock /tmp/taaj-build.lock make sdk-test
#
# The steps:
#   1. the tarball unpacked in SCRATCH; MANIFEST.sha256 checked; no file
#      holds the tree's path or $HOME;
#   2. in a mount namespace (unshare) where $HOME/projects - the tree and
#      every other checkout - is an empty directory: `taaj-sdk new` a Rust
#      app and a C app, `build --cpu all` (x86_64 and AArch64), `package`,
#      `sign` (a developer key made in SCRATCH for the test), and
#      `run --headless` each: the log must show the shell starting
#      /system/bin/NAME "signed by its package, published by NAME" (the
#      developer's key trusted as a publisher's, publishers-1, never in
#      packages/trusted) and the app's own line;
#   3. the developer key's private bytes are in no file of the SDK and in
#      no log; no built app holds $HOME or SCRATCH's path (the remaps);
#   4. refusals: `new ls` (a shell built-in), `uses = ["mnt"]` (a name no
#      package's program is given); the samples (greeter, notes) build.
set -eu
[ $# -eq 2 ] || [ $# -eq 3 ] || { echo "usage: sdk-test.sh TARBALL SCRATCH [SCREENS]" >&2; exit 2; }
TARBALL=$(realpath "$1")
SCRATCH=$2
SCREENS=${3:-}
ROOT=$(cd "$(dirname "$0")/.." && pwd)
HIDE=$HOME/projects

fail() {
    echo "sdk-test: FAIL: $*" >&2
    echo "sdk-test: kept for a look: $SCRATCH" >&2
    exit 1
}

case "$(realpath -m "$SCRATCH")/" in
    "$HIDE"/*|"$ROOT"/*) fail "SCRATCH ($SCRATCH) is under $HIDE or the tree, which the test hides: put it elsewhere (/var/tmp)" ;;
    /|"$HOME"/|/var/tmp/|/tmp/) fail "SCRATCH ($SCRATCH) would delete too much: name a directory of its own" ;;
esac
# The tree must be under HIDE, or "the tree cannot be read" would not be
# so (code review, 7).
case "$ROOT/" in
    "$HIDE"/*) ;;
    *) fail "the tree ($ROOT) is not under $HIDE, which the test hides" ;;
esac
command -v unshare > /dev/null || fail "no unshare (util-linux)"
# Only a directory this test made is emptied: a marker says so (code
# review, 6 - SCRATCH=$HOME would otherwise be wiped).
if [ -e "$SCRATCH" ] && [ -n "$(ls -A "$SCRATCH" 2> /dev/null)" ] && [ ! -e "$SCRATCH/.taaj-sdk-test" ]; then
    fail "SCRATCH ($SCRATCH) is not empty and not this test's: name another"
fi
rm -rf "$SCRATCH"
mkdir -p "$SCRATCH"
: > "$SCRATCH/.taaj-sdk-test"
SCRATCH=$(realpath "$SCRATCH")

# 1. Unpacked, checked.
tar -xJf "$TARBALL" -C "$SCRATCH"
SDK=$(find "$SCRATCH" -mindepth 1 -maxdepth 1 -type d -name 'taaj-sdk-*' | head -1)
[ -n "$SDK" ] || fail "no taaj-sdk-* directory in the tarball"
(cd "$SDK" && sha256sum --quiet -c MANIFEST.sha256) || fail "MANIFEST.sha256 does not check"
for word in "$ROOT" "$HOME"; do
    if grep -rlaF -- "$word" "$SDK" > "$SCRATCH/leaks"; then
        fail "the SDK holds $word: $(head -5 "$SCRATCH/leaks" | tr '\n' ' ')"
    fi
done
echo "sdk-test: unpacked $(du -sh "$SDK" | cut -f1) in $SCRATCH; MANIFEST checked; no path of this machine in it"

# 2. Outside the tree: $HIDE is an empty directory in here.
cat > "$SCRATCH/inside.sh" << 'EOF'
set -eu
SDK=$1
HIDE=$2
mount -t tmpfs -o size=1m none "$HIDE"
[ -z "$(ls -A "$HIDE")" ] || { echo "sdk-test: $HIDE is not hidden" >&2; exit 1; }
cd "$(dirname "$SDK")"
export XDG_CONFIG_HOME="$PWD/config"
sdk="$SDK/bin/taaj-sdk"
"$sdk" version
# Refused: a name the shell takes first; a grant no package may have.
if "$sdk" new ls 2> refused.log; then echo "sdk-test: new ls was not refused" >&2; exit 1; fi
grep -q "TheTaaJ has a command or program of that name" refused.log || { cat refused.log; exit 1; }
# ... and a file in the image's / (the shell looks there before /system/bin).
if "$sdk" new welcome 2> refused.log; then echo "sdk-test: new welcome was not refused" >&2; exit 1; fi
grep -q "TheTaaJ has a command or program of that name" refused.log || { cat refused.log; exit 1; }
"$sdk" new rapp
"$sdk" new capp --c
cp -r capp cbad
sed -i 's/^uses = .*/uses = ["windows", "mnt"]/' cbad/taaj-app.toml
if (cd cbad && "$sdk" package) 2> refused.log; then echo "sdk-test: uses mnt was not refused" >&2; exit 1; fi
grep -q "a package's program may ask only for" refused.log || { cat refused.log; exit 1; }
rm -rf cbad
# The samples build as they are shipped.
cp -r "$SDK/samples" samples
for sample in greeter notes; do (cd "samples/$sample" && "$sdk" build --cpu x86_64); done
for app in rapp capp; do
    (cd "$app" && "$sdk" build --cpu all && "$sdk" package --cpu all && "$sdk" sign --cpu all)
    for cpu in x86_64 aarch64; do
        file "$app/target/taaj/$cpu/$app" | grep -q "ELF 64-bit" || { echo "sdk-test: $app for $cpu is no 64-bit ELF" >&2; exit 1; }
        [ -f "$app/target/taaj/$cpu/$app-0.1.0.pkg" ] || { echo "sdk-test: no $app-0.1.0.pkg for $cpu" >&2; exit 1; }
    done
done
for app in rapp capp; do
    (cd "$app" && "$sdk" run --headless --timeout 300) > "run-$app.log" 2>&1 || { cat "run-$app.log"; exit 1; }
    cat "run-$app.log"
done
EOF
# The user namespace maps this user to root in it, only to mount; every
# file keeps its owner, and nothing outside changes.
unshare --user --map-root-user --mount sh "$SCRATCH/inside.sh" "$SDK" "$HIDE" || fail "a step in the hidden tree failed (above)"

for app in rapp capp; do
    # Signed by its package, and by its publisher's key alone
    # (publishers-1): run trusts the developer's key as publisher $app,
    # never in packages/trusted.
    grep -q "\[shell\] $app: /system/bin/$app, signed by its package, published by $app; given " "$SCRATCH/$app/target/taaj/run/serial.log" \
        || fail "$app: the shell did not start it signed by its package and published by $app"
    grep -q "\[packages\] publisher trusted: $app " "$SCRATCH/$app/target/taaj/run/serial.log" \
        || fail "$app: the packages service did not say its publisher is trusted"
    "$SDK/bin/tfstool" ls "$SCRATCH/$app/target/taaj/run/disk.img" packages/trusted | grep -q 'dev-' \
        && fail "$app: run put the developer's key in packages/trusted"
    grep -q "\[$app\] window" "$SCRATCH/$app/target/taaj/run/serial.log" || fail "$app: no window line from it"
    [ -s "$SCRATCH/$app/target/taaj/run/screen.ppm" ] || fail "$app: no screen dump"
done

# 3. No place of this machine in a built app (the remaps, -ffile-prefix-map).
for binary in "$SCRATCH"/rapp/target/taaj/*/rapp "$SCRATCH"/capp/target/taaj/*/capp "$SCRATCH"/samples/*/target/taaj/x86_64/*; do
    [ -f "$binary" ] || continue
    for word in "$HOME" "$SCRATCH"; do
        ! grep -qaF -- "$word" "$binary" || fail "$binary holds $word"
    done
done
if [ -n "$SCREENS" ]; then
    mkdir -p "$SCREENS"
    for app in rapp capp; do cp "$SCRATCH/$app/target/taaj/run/screen.ppm" "$SCREENS/$app.ppm"; done
fi

# The developer key's private bytes: nowhere but its own file.
python3 -I - "$SCRATCH/config/taaj-sdk/keys/dev.seed" "$SDK" "$SCRATCH/rapp/target/taaj/run" "$SCRATCH/capp/target/taaj/run" << 'EOF' || fail "the developer's private key is in a file it must not be in"
import sys
from pathlib import Path
seed = Path(sys.argv[1]).read_bytes()
found = [str(p) for place in sys.argv[2:] for p in Path(place).rglob("*") if p.is_file() and seed[:32] in p.read_bytes()]
if found:
    print("sdk-test: the key's bytes in " + ", ".join(found[:5]), file=sys.stderr)
    sys.exit(1)
EOF

rm -rf "$SCRATCH"
echo "sdk-test: passed - a Rust app and a C app made, built (x86_64, AArch64), packaged, signed and run outside the tree"
