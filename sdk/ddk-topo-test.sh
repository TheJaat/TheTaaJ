#!/bin/sh
# ddk-topo-test.sh - packaged drivers behind bridges (ddk-2,
# docs/design/ddk.md "Isolation behind bridges"): the template driver
# (QEMU's virtio-rng-pci) with its device placed four ways on q35 with
# VT-d, through the SDK's own `taaj-sdk driver test/run --topology`:
#
#   root-port      behind a pcie-root-port (ACS): the whole harness, all
#                  10 cases - the escape refused by the IOMMU there too
#   switch         behind a switch (x3130-upstream, xio3130-downstream):
#                  refused, "a port or function on its way without the
#                  ACS it needs" - QEMU 10.2's xio3130-downstream has no
#                  ACS capability (its pcie-root-port has), so the port
#                  is the one at fault; a switch with ACS is the host
#                  tests' (kernel64::acs)
#   pci-bridge     behind a pcie-pci-bridge (conventional PCI): refused,
#                  "behind a bridge to conventional PCI"
#   multifunction  function 0 of a device whose function 1 has no ACS:
#                  refused, "it shares its IOMMU group"
#
# `make ddk-test` keeps the root bus's case (ddk-1's).
#
#   usage: ddk-topo-test.sh TARBALL SCRATCH
#
# SCRATCH is emptied first and deleted when the test passes (kept, and
# named, when it fails); outside the tree. `make ddk-topo-test` runs
# this; it boots QEMU five times, one at a time - run it in a boot slot.
# ONLY="root-port switch pci-bridge multifunction" (the default: all)
# runs some of them.
set -eu
[ $# -eq 2 ] || { echo "usage: ddk-topo-test.sh TARBALL SCRATCH" >&2; exit 2; }
TARBALL=$(realpath "$1")
SCRATCH=$2
ROOT=$(cd "$(dirname "$0")/.." && pwd)

fail() {
    echo "ddk-topo-test: FAIL: $*" >&2
    echo "ddk-topo-test: kept for a look: $SCRATCH" >&2
    exit 1
}

case "$(realpath -m "$SCRATCH")/" in
    "$ROOT"/*) fail "SCRATCH ($SCRATCH) is in the tree: put it elsewhere (/var/tmp)" ;;
    /|"$HOME"/|/var/tmp/|/tmp/) fail "SCRATCH ($SCRATCH) would delete too much: name a directory of its own" ;;
esac
if [ -e "$SCRATCH" ] && [ -n "$(ls -A "$SCRATCH" 2> /dev/null)" ] && [ ! -e "$SCRATCH/.taaj-ddk-topo-test" ]; then
    fail "SCRATCH ($SCRATCH) is not empty and not this test's: name another"
fi
rm -rf "$SCRATCH"
mkdir -p "$SCRATCH"
: > "$SCRATCH/.taaj-ddk-topo-test"
SCRATCH=$(realpath "$SCRATCH")

tar -xJf "$TARBALL" -C "$SCRATCH"
SDK=$(find "$SCRATCH" -mindepth 1 -maxdepth 1 -type d -name 'taaj-sdk-*' | head -1)
[ -n "$SDK" ] || fail "no taaj-sdk-* directory in the tarball"
cd "$SCRATCH"
export XDG_CONFIG_HOME="$SCRATCH/config"
sdk="$SDK/bin/taaj-sdk"
"$sdk" driver new vrng > /dev/null || fail "driver new"
PROJECT=$SCRATCH/vrng
TEST=$PROJECT/target/taaj/test
RUN=$PROJECT/target/taaj/run

# One harness run: its report and logs kept under SCRATCH/NAME.
harness() {
    name=$1; shift
    "$sdk" driver test --project "$PROJECT" --timeout 300 "$@" > "$SCRATCH/$name.out" 2>&1 || true
    mkdir -p "$SCRATCH/$name"
    cp "$TEST"/report.txt "$TEST"/*.log "$SCRATCH/$name/" 2> /dev/null || true
    cat "$SCRATCH/$name.out"
}

# One boot that must refuse the driver: `driver run` fails, saying why.
refused() {
    name=$1 topology=$2 words=$3
    if "$sdk" driver run --project "$PROJECT" --headless --timeout 300 --topology "$topology" > "$SCRATCH/$name.out" 2>&1; then
        cat "$SCRATCH/$name.out"
        fail "$topology: the driver was started"
    fi
    mkdir -p "$SCRATCH/$name"
    cp "$RUN"/*.log "$SCRATCH/$name/" 2> /dev/null || true
    cat "$SCRATCH/$name.out"
    grep -q "vrng not started - not alone in its IOMMU group: $words" "$SCRATCH/$name.out" \
        || fail "$topology: not refused with \"$words\" ($SCRATCH/$name.out)"
}

ONLY=${ONLY:-root-port switch pci-bridge multifunction}
only() { case " $ONLY " in *" $1 "*) return 0 ;; esac; return 1; }

if only root-port; then
harness root-port --topology root-port
for case in starts lies-index lies-length lies-jump lies-storm lies-gone replug escape hung-device killed-mid-io; do
    grep -q "^PASS $case:" "$SCRATCH/root-port/report.txt" || fail "behind a root port: $case did not pass ($SCRATCH/root-port/report.txt)"
done
# The root port's ACS switched on by the kernel, and the device behind it.
grep -aEq '^\[pci\] 00:[0-9a-f]{2}\.[0-7]: ACS SV TB RR CR UF on' "$SCRATCH/root-port/boot1.log" || fail "behind a root port: no ACS switched on ($SCRATCH/root-port/boot1.log)"
grep -q '^PASS starts: started for 01:00\.0' "$SCRATCH/root-port/report.txt" || fail "behind a root port: not the device on bus 1"
fi

# The switch's downstream port (bus 2) is the one at fault.
only switch && refused switch switch "a port or function on its way without the ACS it needs (02:00.0)"
only pci-bridge && refused pci-bridge pci-bridge "behind a bridge to conventional PCI"
only multifunction && refused multifunction multifunction "it shares its IOMMU group"

rm -rf "$SCRATCH"
echo "ddk-topo-test: passed ($ONLY) - behind a root port all 10 cases; behind a switch whose downstream port has no ACS, behind a bridge to conventional PCI and in a multi-function device without ACS, refused"
