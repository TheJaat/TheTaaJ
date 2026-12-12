#!/usr/bin/env python3
"""branches.py [--update] - the conditional branches in the crypto crate's
secret-handling functions, as the compiler made them (K179), checked
against a reviewed baseline (branches.txt).

Constant-time code must not branch on a secret. Source that does not can
still compile to code that does: K179 found LLVM turning the X25519
ladder's masked swap back into `test ..., 1; jne` on the secret bit. So
this looks at the machine code, for both CPUs TheTaaJ builds for, with
the toolchain the system is built with (the kernel's rust-toolchain.toml).

It cannot tell a branch on a secret from one on a length or a loop
counter - that takes a reader. What it does: every function below has had
its branches read and found to be on public values, and their counts are
in branches.txt. A count that grows is a new branch: the test fails until
someone reads it, and either fixes the code or, if it is public, runs
this with --update. A function the compiler inlined away is said, not
failed: its code is then checked where it went.

Exit 1 on a new branch.
"""

import os
import re
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
CRATE = os.path.dirname(HERE)
ROOT = os.path.dirname(CRATE)
BASELINE = os.path.join(HERE, "branches.txt")
TARGETS = ["x86_64-unknown-none", "aarch64-unknown-none-softfloat"]

# The functions that touch secrets, by a piece of their mangled name.
FUNCTIONS = {
    "x25519::x25519": "6x255196x25519",
    "ed25519 Point::multiply": "Point8multiply",
    "scalar25519::reduce": "11scalar255196reduce",
    "scalar25519::multiply_add": "11scalar2551912multiply_add",
    "Fe::pow": "Fe3pow",
    "Fe::to_bytes": "Fe8to_bytes",
    "ct::equal": "2ct5equal",
    "Aes::new": "Aes3new",
    "Aes::encrypt": "Aes7encrypt",
    "Aes::decrypt": "Aes7decrypt",
    "AesGcm::tag": "AesGcm3tag",
    "AesGcm::ctr": "AesGcm3ctr",
    "Poly1305::update": "Poly13056update",
    "Poly1305::finish": "Poly13056finish",
    "chacha20::block_into": "10block_into",
    "argon2::compress": "6argon28compress",
    "p256 EcPoint::multiply": "EcPoint8multiply",
    "p256 EcPoint::add": "EcPoint3add",
    "p256 EcPoint::from_x": "EcPoint6from_x",
    "p256 Fp::pow": "Fp3pow",
    "p256 Fp::from_bytes_masked": "17from_bytes_masked",
    "p256 Scalar::add": "Scalar3add",
    "p256 map_to_curve": "12map_to_curve",
    "ecdsa sign_with": "9sign_with",
    "ecdsa Nonces::next": "6Nonces4next",
    "p256 Scalar::invert": "Scalar6invert",
    "p256 Scalar::mul": "Scalar3mul",
    "p256 Scalar::is_zero": "Scalar7is_zero",
    "p256 ecdh": "p2564ecdh",
    "p256 shared_x": "8shared_x",
    "p256 keypair": "7keypair",
    "p256 public_of": "9public_of",
    "p256 EcPoint::from_sec1": "9from_sec1",
    "p256 Scalar::from_bytes_checked": "18from_bytes_checked",
    # ML-KEM-768 (mlkem-1): everything that holds s, y, e, the message or
    # the re-encryption; and the sponge every secret goes through.
    "sha3 keccak_f": "4sha38keccak_f",
    "sha3 Sponge::update": "Sponge6update",
    "sha3 Sponge::squeeze": "Sponge7squeeze",
    "mlkem ntt": "5mlkem3ntt",
    "mlkem inverse_ntt": "5mlkem11inverse_ntt",
    "mlkem multiply_add": "5mlkem12multiply_add",
    "mlkem cbd": "5mlkem3cbd",
    "mlkem compress_poly": "5mlkem13compress_poly",
    "mlkem pke_keygen": "5mlkem10pke_keygen",
    "mlkem keygen_internal": "5mlkem15keygen_internal",
    "mlkem pke_keygen_expanded": "5mlkem19pke_keygen_expanded",
    "mlkem pke_encrypt": "5mlkem11pke_encrypt",
    "mlkem pke_decrypt": "5mlkem11pke_decrypt",
    "mlkem equal_mask": "5mlkem10equal_mask",
    "mlkem decapsulate": "5mlkem11decapsulate",
}

CONDITIONAL = {
    "x86_64-unknown-none": re.compile(r"^\s+j(?!mp\b)[a-z]+\s"),
    "aarch64-unknown-none-softfloat": re.compile(r"^\s+(b\.[a-z]+|cbn?z|tbn?z)\s"),
}


def assembly(target):
    toolchain = re.search(r'channel = "([^"]+)"', open(os.path.join(ROOT, "kernel/kernel64/rust-toolchain.toml")).read()).group(1)
    target_dir = os.path.join(CRATE, "target", "branches")
    subprocess.run(["cargo", f"+{toolchain}", "rustc", "--release", "--lib", "--quiet", "--target", target, "--target-dir", target_dir, "--", "--emit", "asm"], cwd=CRATE, check=True)
    # Where cargo puts it differs between its versions: the newest one.
    files = []
    for folder, _, names in os.walk(os.path.join(target_dir, target)):
        files += [os.path.join(folder, f) for f in names if f.startswith("crypto-") and f.endswith(".s")]
    files.sort(key=os.path.getmtime)
    return open(files[-1]).read().splitlines()


def counts(target):
    lines = assembly(target)
    found = {}
    for name, piece in FUNCTIONS.items():
        start = next((i for i, line in enumerate(lines) if re.match(r"^_R\w*" + re.escape(piece) + r"\w*:$", line)), None)
        if start is None:
            found[name] = None
            continue
        count = 0
        for line in lines[start + 1 :]:
            if line.startswith(".Lfunc_end") or re.match(r"^_R\w+:$", line):
                break
            count += bool(CONDITIONAL[target].match(line))
        found[name] = count
    return found


def main():
    update = "--update" in sys.argv
    baseline = {}
    if os.path.exists(BASELINE):
        for line in open(BASELINE):
            if line.strip() and not line.startswith("#"):
                target, count, name = line.rstrip("\n").split(" ", 2)
                baseline[(target, name)] = int(count)
    now = {(target, name): count for target in TARGETS for name, count in counts(target).items()}
    failed = False
    print("| Target | Function | Conditional branches | Reviewed |")
    print("|---|---|---|---|")
    for (target, name), count in sorted(now.items()):
        reviewed = baseline.get((target, name))
        if count is None:
            note = "inlined: checked where it went"
        elif reviewed is None:
            note = "**new: read it, then --update**"
            failed = not update
        elif count > reviewed:
            note = f"**{count - reviewed} more than the {reviewed} reviewed: read them**"
            failed = not update
        elif count < reviewed:
            note = f"{reviewed - count} fewer than reviewed: --update to record"
        else:
            note = "as reviewed"
        print(f"| {target} | {name} | {'-' if count is None else count} | {note} |")
    if update:
        with open(BASELINE, "w") as out:
            out.write("# branches.py's reviewed counts: TARGET COUNT FUNCTION. Each function's\n")
            out.write("# conditional branches were read and are on lengths, loop counters or\n")
            out.write("# public values. Change only after reading the new ones.\n")
            for (target, name), count in sorted(now.items()):
                if count is not None:
                    out.write(f"{target} {count} {name}\n")
        print(f"\nbranches.py: {BASELINE} written")
    elif failed:
        print("\nbranches.py: a function has a branch nobody has read: read the assembly (crypto/target/branches), then fix it or run --update")
        sys.exit(1)
    else:
        print("\nbranches.py: every branch is one that was read")


main()
