#!/usr/bin/env python3
"""branches.py [--update] - the conditional branches in the crypto crate's
secret-handling functions, as the compiler made them (K179), checked
against a reviewed baseline (branches.txt).

Constant-time code must not branch on a secret. Source that does not can
still compile to code that does: K179 found LLVM turning the X25519
ladder's masked swap back into `test ..., 1; jne` on the secret bit. So
this looks at the machine code, for both CPUs TheTaaJ builds for, with
the toolchain the system is built with (the kernel's rust-toolchain.toml).

And the same for mlkem-native (mlkem-2, the audited suite's ML-KEM) and
mldsa-native (mldsa-2, its ML-DSA): their C, compiled by clang as
tools/crypto-c.sh compiles it, and on AArch64 their assembly (the native
backends), disassembled - every function that holds a secret: ML-KEM's
s, y, e, the message or the shared secret; ML-DSA's s1, s2, t0, K, the
seeds, y and what a signing attempt makes of it. BearSSL and Monocypher
are not counted here.

It cannot tell a branch on a secret from one on a length or a loop
counter - that takes a reader. What it does: every function below has had
its branches read and found to be on public values, and their counts are
in branches.txt. A count that grows is a new branch: the test fails until
someone reads it, and either fixes the code or, if it is public, runs
this with --update. A function the compiler inlined away is said, not
failed: its code is then checked where it went.

Two clangs compile the C here: the system's (21 on the build machines)
in a tree without host-tools, and host-tools' LLVM 23, which the
Makefile puts first on PATH where it is built. They vectorise
differently: each has branches the other has not, all read
(night-c1-fix-7). branches.txt holds, for each function, the larger of
the two counts, so the check passes with either. `--update` writes what
this clang made: after one, put back any count the other clang needs.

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
    # crypto-fast-2: the ladder on four 64-bit words (MULX, ADX), its
    # field's add, sub, fold and wholly-reduced bytes; Poly1305's table
    # of r's powers and the conversions to and from 26-bit limbs.
    "x25519 wide::x25519": "4wide6x25519",
    "x25519 wide Fe::to_bytes": "4wideNtB2_2Fe8to_bytes",
    "x25519 wide Fe::add": "4wideNtB2_2Fe3add",
    "x25519 wide Fe::sub": "4wideNtB2_2Fe3sub",
    "x25519 wide Fe::mul_small": "4wideNtB2_2Fe9mul_small",
    "x25519 wide Fe::invert": "4wideNtB2_2Fe6invert",
    "x25519 wide fold": "4wide4fold",
    "Poly1305::vector_table": "Poly130512vector_table",
    "poly1305 multiply": "8poly13058multiply",
    "poly1305 reduce_fully": "8poly130512reduce_fully",
    "poly1305 limbs26": "8poly13057limbs26",
    "poly1305 from_limbs26": "8poly130512from_limbs26",
    # crypto-fast-1: Ed25519's fixed-base multiplication and its table
    # lookups (Point::multiply, a bit at a time, is the tests' now), the
    # chains that replaced Fe::pow, Barrett's reduction mod L.
    "ed25519 Point::base_multiply": "Point13base_multiply",
    "ed25519 Point::look_up": "Point7look_up",
    "ed25519 Point::add_affine": "Point10add_affine",
    "ed25519 Point::double": "Point6double",
    "scalar25519::reduce": "11scalar255196reduce",
    "scalar25519::reduce_words": "11scalar2551912reduce_words",
    "scalar25519::multiply_add": "11scalar2551912multiply_add",
    "Fe::pow_2_250_1": "Fe11pow_2_250_1",
    "Fe::invert": "Fe6invert",
    "Fe::square": "Fe6square",
    "Fe::select": "Fe6select",
    "Fe::to_bytes": "Fe8to_bytes",
    "ct::equal": "2ct5equal",
    "Aes::new": "Aes3new",
    "Aes::encrypt": "Aes7encrypt",
    "Aes::encrypt_portable": "Aes16encrypt_portable",
    "Aes::encrypt_blocks": "Aes14encrypt_blocks",
    "sha2 compress256": "4sha211compress256",
    "sha2 compress512": "4sha211compress512",
    "hw gf128_multiply": "2hw14gf128_multiply",
    "Aes::decrypt": "Aes7decrypt",
    "AesGcm::tag": "AesGcm3tag",
    "AesGcm::ctr": "AesGcm3ctr",
    "Poly1305::update": "Poly13056update",
    "Poly1305::blocks": "Poly13056blocks",
    "Poly1305::finish": "Poly13056finish",
    "chacha20::block_into": "10block_into",
    "chacha20::xor_djb": "8chacha207xor_djb",
    "chacha20::xor": "8chacha203xor",
    "chacha20::vector_run": "10vector_run",
    "gcm Ghash::update_padded": "13update_padded",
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
    # ML-DSA-65 (mldsa-1): what holds ξ, ρ', K, s1, s2, t0, ρ'', y, z,
    # w, cs1, cs2, ct0 or the hints.
    "mldsa ntt": "5mldsa3ntt",
    "mldsa inverse_ntt": "5mldsa11inverse_ntt",
    "mldsa multiply_add": "5mldsa12multiply_add",
    "mldsa sample_eta": "5mldsa10sample_eta",
    "mldsa sample_mask": "5mldsa11sample_mask",
    "mldsa pack_signed": "5mldsa11pack_signed",
    "mldsa unpack_signed": "5mldsa13unpack_signed",
    "mldsa from_secrets": "5mldsa12from_secrets",
    "mldsa keygen_internal": "5mldsa15keygen_internal",
    "mldsa SigningKey::from_bytes": "10SigningKey10from_bytes",
    "mldsa Expanded::new": "8Expanded3new",
    "mldsa check": "5mldsa5check",
    "mldsa sign_mu": "5mldsa7sign_mu",
}

# The CPU's own instructions (K181): crypto/src/hw.rs's assembly, by its
# labels - x86_64's (aes-ni-1) and AArch64's (k181-a64-1). Its only
# branches should count blocks and rounds.
HW_ASM = ["taaj_hw_aes_encrypt", "taaj_hw_aes_decrypt", "taaj_hw_clmul", "taaj_hw_sha256", "taaj_hw_sha512",
          # crypto-fast-1's.
          "taaj_hw_chacha20", "taaj_hw_ghash", "taaj_hw_aes_ctr32", "taaj_hw_ghash_wide", "taaj_hw_aes_ctr32_wide", "taaj_hw_aes_subword",
          # crypto-fast-2's.
          "taaj_hw_poly1305", "taaj_hw_fe64_mul", "taaj_hw_fe64_sqr"]

# mlkem-native's (mlkem-2) functions that touch secrets, by their names
# after taaj_mlkem_ (crypto/c/mlkem_config.h's prefix); the C on both
# CPUs.
MLKEM_C = [
    "keypair_derand", "enc_derand", "dec", "indcpa_keypair_derand", "indcpa_enc", "indcpa_dec",
    "poly_cbd2", "poly_getnoise_eta1_4x", "poly_frommsg", "poly_tomsg", "poly_compress_d4", "poly_compress_d10",
    "polyvec_compress_du", "poly_ntt", "polyvec_ntt", "poly_invntt_tomont", "polyvec_invntt_tomont",
    "polyvec_basemul_acc_montgomery_cached", "poly_mulcache_compute", "polyvec_mulcache_compute", "poly_reduce",
    "polyvec_reduce", "poly_tomont", "polyvec_tomont", "poly_add", "poly_sub", "polyvec_add", "poly_tobytes",
    "polyvec_tobytes", "poly_frombytes", "polyvec_frombytes", "sha3_512", "shake256", "shake256x4",
    "keccakf1600_xor_bytes", "keccakf1600_extract_bytes", "keccakf1600x4_xor_bytes",
    "keccakf1600x4_extract_bytes", "keccakf1600_permute", "keccakf1600x4_permute",
]
# And its AArch64 assembly: every function but rej_uniform (which samples
# the public matrix A).
MLKEM_ASM = [
    "intt_aarch64_asm", "ntt_aarch64_asm", "poly_compress_d10_aarch64_asm", "poly_compress_d4_aarch64_asm",
    "poly_decompress_d10_aarch64_asm", "poly_decompress_d4_aarch64_asm", "poly_frombytes_aarch64_asm",
    "poly_mulcache_compute_aarch64_asm", "poly_reduce_aarch64_asm", "poly_tobytes_aarch64_asm",
    "poly_tomont_aarch64_asm", "polyvec_basemul_acc_montgomery_cached_k3_aarch64_asm",
    "keccak_f1600_x1_scalar_aarch64_asm", "keccak_f1600_x4_v8a_scalar_hybrid_aarch64_asm",
]
# mldsa-native's (mldsa-2), after taaj_mldsa_ (crypto/c/mldsa_config.h's
# prefix): key generation and signing, down to the polynomials and
# Keccak. Not: what only touches public values - A's sampling
# (poly_uniform*, matrix_expand), the challenge c (its c~ is in the
# signature), t1, verification and the hints' use (use_hint, unpacking a
# signature).
MLDSA_C = [
    "keypair_internal", "signature_internal", "pack_sk_rho_key_tr", "unpack_sk", "pack_sig_z", "pack_sig_h",
    "poly_reduce", "poly_caddq", "poly_add", "poly_sub", "poly_shiftl", "poly_ntt", "poly_invntt_tomont",
    "poly_pointwise_montgomery", "poly_power2round", "polyt0_pack", "polyt0_unpack", "poly_chknorm", "polyw1_pack_32",
    "poly_decompose", "poly_uniform_eta_4x", "poly_uniform_gamma1", "poly_uniform_gamma1_4x", "polyz_pack",
    "polyeta_pack", "polyeta_unpack", "polyvecl_uniform_gamma1", "polyvecl_ntt", "polyvecl_pointwise_acc_montgomery",
    "polyvecl_chknorm", "polyveck_caddq", "polyveck_ntt", "polyveck_invntt_tomont", "polyveck_decompose_pack_w1",
    "polyvecl_unpack_eta", "polyveck_unpack_eta", "polyvec_matrix_pointwise_montgomery_row_eager",
    "polyvec_matrix_pointwise_montgomery_yvec_eager", "shake256", "shake256_init", "shake256_absorb", "shake256_finalize",
    "shake256_squeeze", "shake256_release", "shake256x4_init", "shake256x4_absorb_once", "shake256x4_squeezeblocks",
    "shake256x4_release", "keccakf1600_xor_bytes", "keccakf1600_extract_bytes", "keccakf1600x4_xor_bytes",
    "keccakf1600x4_extract_bytes", "keccakf1600_permute", "keccakf1600x4_permute",
]
# Its AArch64 assembly: every function but rej_uniform (A again).
MLDSA_ASM = [
    "intt_aarch64_asm", "ntt_aarch64_asm", "poly_pointwise_montgomery_aarch64_asm", "poly_caddq_aarch64_asm",
    "poly_chknorm_aarch64_asm", "poly_decompose_32_aarch64_asm", "poly_use_hint_32_aarch64_asm",
    "polyvecl_pointwise_acc_montgomery_l5_aarch64_asm", "polyz_unpack_19_aarch64_asm", "rej_uniform_eta4_aarch64_asm",
    "keccak_f1600_x1_scalar_aarch64_asm", "keccak_f1600_x4_v8a_scalar_hybrid_aarch64_asm",
]
# Their AVX2 assembly (pq-avx2-1), x86_64's second build: again every
# function but rej_uniform (A). mlkem-native's 4-way Keccak is assembly
# there; its 1-way stays the C (keccakf1600_permute, counted above).
MLKEM_AVX2_ASM = [
    "invntt_avx2_asm", "ntt_avx2_asm", "nttfrombytes_avx2_asm", "ntttobytes_avx2_asm", "nttunpack_avx2_asm",
    "poly_compress_d10_avx2_asm", "poly_compress_d4_avx2_asm", "poly_decompress_d10_avx2_asm",
    "poly_decompress_d4_avx2_asm", "poly_mulcache_compute_avx2_asm", "polyvec_basemul_acc_montgomery_cached_k3_avx2_asm",
    "reduce_avx2_asm", "tomont_avx2_asm", "keccak_f1600_x4_avx2_asm",
]
MLDSA_AVX2_ASM = [
    "invntt_avx2_asm", "ntt_avx2_asm", "nttunpack_avx2_asm", "pointwise_acc_l5_avx2_asm", "pointwise_avx2_asm",
    "poly_caddq_avx2_asm", "poly_chknorm_avx2_asm", "poly_decompose_32_avx2_asm", "poly_use_hint_32_avx2_asm",
    "polyz_unpack_19_avx2_asm", "rej_uniform_eta2_avx2_asm", "rej_uniform_eta4_avx2_asm", "keccak_f1600_x4_avx2_asm",
]
AVX2 = ["-mavx2", "-DTAAJ_PQ_AVX2"]
# The two libraries' builds: their name here, where, their names' prefix,
# their configuration, what is counted - the C, and the assembly - and
# the flags of the build, the targets it is built for (tools/crypto-c.sh), and the
# CPU whose assembly it has.
NATIVE = [
    ("mlkem-native", "ports/mlkem-native/mlkem/mlkem_native", "taaj_mlkem_", "MLK_CONFIG_FILE", "c/mlkem_config.h", MLKEM_C, MLKEM_ASM, [], TARGETS, "aarch64"),
    ("mldsa-native", "ports/mldsa-native/mldsa/mldsa_native", "taaj_mldsa_", "MLD_CONFIG_FILE", "c/mldsa_config.h", MLDSA_C, MLDSA_ASM, [], TARGETS, "aarch64"),
    ("mlkem-native-avx2", "ports/mlkem-native/mlkem/mlkem_native", "taaj_mlkem_avx2_", "MLK_CONFIG_FILE", "c/mlkem_config.h", MLKEM_C, MLKEM_AVX2_ASM, AVX2, ["x86_64-unknown-none"], "x86_64"),
    ("mldsa-native-avx2", "ports/mldsa-native/mldsa/mldsa_native", "taaj_mldsa_avx2_", "MLD_CONFIG_FILE", "c/mldsa_config.h", MLDSA_C, MLDSA_AVX2_ASM, AVX2, ["x86_64-unknown-none"], "x86_64"),
]
CLANG_TARGET = {"x86_64-unknown-none": "x86_64-unknown-none-elf", "aarch64-unknown-none-softfloat": "aarch64-unknown-none-elf"}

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


def native_counts(target, library, unit, prefix, define, config, c_names, asm_names, extra, targets, asm_cpu):
    """A library's functions, compiled with tools/crypto-c.sh's flags."""
    out = os.path.join(CRATE, "target", "branches", library)
    os.makedirs(out, exist_ok=True)
    flags = ["clang", "-O2", "-std=c99", f"--target={CLANG_TARGET[target]}", "-ffreestanding", "-fno-stack-protector", "-fPIE",
             "-nostdlibinc", "-isystem", os.path.join(ROOT, "libc/include"), f'-D{define}="{os.path.join(CRATE, config)}"']
    if target.startswith("x86_64"):
        flags.append("-mno-red-zone")
    flags += extra
    found = {}
    s = os.path.join(out, target + ".s")
    subprocess.run(flags + ["-S", os.path.join(ROOT, unit + ".c"), "-o", s], check=True)
    lines = open(s).read().splitlines()
    for name in c_names:
        label = f"{prefix}{name}:"
        start = next((i for i, line in enumerate(lines) if line.split()[:1] == [label]), None)
        if start is None:
            found[f"{library} {name}"] = None
            continue
        count = 0
        for line in lines[start + 1 :]:
            if line.startswith(".Lfunc_end") or re.match(rf"^{prefix}\w+:", line):
                break
            count += bool(CONDITIONAL[target].match(line))
        found[f"{library} {name}"] = count
    if target.startswith(asm_cpu):
        o = os.path.join(out, target + "-asm.o")
        subprocess.run(flags + ["-c", os.path.join(ROOT, unit + "_asm.S"), "-o", o], check=True)
        lines = subprocess.run(["llvm-objdump", "-d", "--no-show-raw-insn", o], check=True, capture_output=True, text=True).stdout.splitlines()
        # (A function's local labels are symbols in the object too, but
        # without the prefix: its count runs on through them.)
        branch = {"aarch64": r"(b\.[a-z]+|cbn?z|tbn?z)", "x86_64": r"j(?!mp\b)[a-z]+"}[asm_cpu]
        instruction = re.compile(r"^\s+[0-9a-f]+:\s+" + branch + r"\s")
        for name in asm_names:
            start = next((i for i, line in enumerate(lines) if line.endswith(f"<{prefix}{name}>:")), None)
            if start is None:
                found[f"{library} asm {name}"] = None
                continue
            count = 0
            for line in lines[start + 1 :]:
                if re.match(rf"^[0-9a-f]+ <{prefix}", line):
                    break
                count += bool(instruction.match(line))
            found[f"{library} asm {name}"] = count
    return found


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
    if True:
        for name in HW_ASM:
            start = next((i for i, line in enumerate(lines) if line.strip() == f"{name}:"), None)
            if start is None:
                found[f"hw asm {name}"] = None
                continue
            count = 0
            for line in lines[start + 1 :]:
                if re.match(r"^\s*(taaj_hw_\w+:|_R\w+:|\.macro\b|\.globl\b|\.section\b|\.text\b)", line):
                    break
                count += bool(CONDITIONAL[target].match(line))
            found[f"hw asm {name}"] = count
    for native in NATIVE:
        if target in native[8]:
            found.update(native_counts(target, *native))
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
