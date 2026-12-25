#!/bin/sh
# crypto-c.sh - the commands that compile crypto's audited C (K177) and
# archive it as libtaaj_audited.a: Monocypher and the parts of BearSSL the
# crate calls (ports/monocypher, ports/bearssl), mlkem-native's ML-KEM-768
# and mldsa-native's ML-DSA-65 (ports/mlkem-native, mldsa-2) - on x86_64
# twice, portable and AVX2 (pq-avx2-1) - HACL*'s BLAKE2s
# (ports/hacl-blake2s, k180-2), and crypto/c/audited.c's flat interface.
#
#   usage: crypto-c.sh KIND ROOT OUT
#
# Prints a script (no loops, no substitutions: TheTaaJ's sh runs it as
# it is) that compiles every file into OUT and archives them as
# OUT/libtaaj_audited.a. KIND is whom the code is for: x86_64, aarch64,
# riscv64, ppc64le, s390x, mips64el, sparc64, i686 (TheTaaJ's programs, libc and std programs:
# freestanding, the C library's headers), or host (the host's tests and tools). ROOT is
# the tree's top as the script will see it, OUT the directory the
# archive goes in (it must exist); both absolute. The script runs
# ${CC:-clang} and ${AR:-llvm-ar}.
#
# crypto names the archive (#[link] in crypto/src/audited.rs) and finds it
# where the build's rustflags say (-L native=...): build/crypto-c/KIND,
# made by the Makefile (`make crypto-c-host` for the host's tests by hand)
# and, on TheTaaJ, by tools/user-build-test.sh's steps.
#
# Why not crypto/build.rs, which did this until buildrs-1: cargo hashes
# the builder's `rustc -vV` host line into a build script's crate hashes
# and from there into every crate that uses it - every program of
# TheTaaJ's, which then differed when TheTaaJ built them (159 of 200,
# selfbuild-1's journal). A list of commands has no such hash. Don't add
# a build script back to crypto, user/ or the kernel without reading
# the buildrs-1 journal entry.
#
# The commands are build.rs's, in its order, with its flags and object
# names: libtaaj_audited.a is the archive it made, byte for byte
# (buildrs-1, measured).
set -eu
[ $# -eq 3 ] || { echo "usage: crypto-c.sh KIND ROOT OUT" >&2; exit 2; }
KIND=$1
ROOT=$2
OUT=$3
fail() {
    echo "crypto-c: $1" >&2
    exit 1
}
for path in "$ROOT" "$OUT"; do
    case $path in
    /*) ;;
    *) fail "not an absolute path: $path" ;;
    esac
    # Every path goes into the script unquoted but for one define: no
    # character the shell would read.
    case $path in *[!A-Za-z0-9_./+-]*) fail "a path the script cannot hold: $path" ;; esac
done
# ROOT may be a place not on this machine: the script for a copy of the
# tree TheTaaJ builds at its own place (selfbuild-7's driver). Then the
# tree this script is in stands for it.
if [ -e "$ROOT" ]; then
    [ -f "$ROOT/crypto/c/audited.c" ] || fail "$ROOT is not the tree's top (no crypto/c/audited.c)"
else
    [ -f "$(dirname "$0")/../crypto/c/audited.c" ] || fail "$ROOT is not here, and nor is a tree beside this script"
fi

# The flags: build.rs's. Freestanding for TheTaaJ (the C library's
# headers; position-independent, as TheTaaJ's programs are static PIEs
# since K25 and this code is linked into them, swapd and net among them);
# the host's own compiler and headers for the host, position-independent
# as its tests are.
# -fno-ident: no compiler's name in the objects (TAAJ_CFLAGS have it since
# selfbuild-2) - TheTaaJ's clang says "TheTaaJ clang version", 8 bytes
# more in each of the 53 objects, and libc-build-test's libc.a was 424
# bytes longer than make's (m4-all-1's night test).
FREE="-ffreestanding -fno-stack-protector -fno-ident -fPIE -nostdlibinc -isystem $ROOT/libc/include"
case $KIND in
# The programs' x86_64 (targets/x86_64-unknown-none-hardfloat.json: SSE2,
# no red zone) and std's x86_64-unknown-taaj (selfbuild-5): one code.
x86_64) TARGET="--target=x86_64-unknown-none-elf $FREE -mno-red-zone" ;;
aarch64) TARGET="--target=aarch64-unknown-none-elf $FREE" ;;
# RISC-V 64 (K169, user-riscv64-1): hard float, as the programs (rv64gc,
# lp64d).
riscv64) TARGET="--target=riscv64-unknown-elf $FREE -march=rv64gc -mabi=lp64d" ;;
# PowerPC64 little-endian (K171, k171-1): ELFv2, hard float, as the
# programs (targets/powerpc64le-unknown-none.json). Built, not yet run:
# no kernel for it.
ppc64le) TARGET="--target=powerpc64le-unknown-none-elf $FREE -mabi=elfv2" ;;
# s390x (K172, k172-1): big-endian, z10 (Linux's baseline), hard
# float, as the programs (targets/s390x-unknown-none.json). Built, not
# yet run.
s390x) TARGET="--target=s390x-unknown-none-elf $FREE -march=z10" ;;
# MIPS64 little-endian (K173, k173-1): the n64 ABI, MIPS64 release 2,
# hard float, a GOT of any size (-mxgot), as the programs
# (targets/mips64el-unknown-none.json). Built, not yet run.
mips64el) TARGET="--target=mips64el-unknown-none-elf $FREE -mabi=64 -march=mips64r2 -mxgot" ;;
# SPARC64 (K173, k173-2): SPARC V9, big-endian, hard float, as the
# programs (targets/sparc64-unknown-none.json) - and, as they are, not
# position-independent (-fno-pie after FREE's -fPIE: lld makes no SPARC
# PIE), addresses below 4 GiB. Built, not yet run.
sparc64) TARGET="--target=sparcv9-unknown-none-elf $FREE -fno-pie -mcmodel=medlow" ;;
# i686 (K175, k175-6b): SSE2 and SSE's float math, as the programs
# (targets/i686-unknown-none-hardfloat.json, pentium4) and libc's C half
# (the Makefile's TAAJ_I686_CFLAGS). Built, not yet run: the i686 kernel
# does not run programs yet.
i686) TARGET="--target=i686-unknown-none-elf $FREE -march=pentium4 -mfpmath=sse" ;;
# K166: the rest of the Tier 1-3 CPUs, each as its programs' target
# (targets/, user/.cargo/config.toml) and libc's C (the Makefile's
# LIBC_CHECK_CFLAGS_*), for make libc-check-*: PowerPC64 big-endian
# (ELFv2 and POWER8 as the little-endian build), LoongArch64 (lp64d, no
# LSX vectors: Rust's loongarch64-unknown-none has none either),
# ARMv7-A (hard float, VFPv3-D16) and RISC-V 32 (rv32gc, ilp32d).
ppc64) TARGET="--target=powerpc64-unknown-none-elf $FREE -mabi=elfv2 -mcpu=pwr8" ;;
loongarch64) TARGET="--target=loongarch64-unknown-none-elf $FREE -march=loongarch64 -mabi=lp64d" ;;
armv7) TARGET="--target=armv7a-none-eabihf $FREE -mfloat-abi=hard -mfpu=vfpv3-d16" ;;
riscv32) TARGET="--target=riscv32-unknown-elf $FREE -march=rv32gc -mabi=ilp32d" ;;
host) TARGET="-fPIC" ;;
*) fail "KIND is x86_64, aarch64, riscv64, ppc64le, ppc64, s390x, mips64el, sparc64, i686, loongarch64, armv7, riscv32 or host, not $KIND" ;;
esac
# BearSSL's CPU-specific code off: plain C, the same on every CPU.
OFF="-DBR_AES_X86NI=0 -DBR_SSE2=0 -DBR_RDRAND=0 -DBR_POWER8=0 -DBR_USE_URANDOM=0 -DBR_USE_UNIX_TIME=0 -DBR_USE_WIN32_RAND=0 -DBR_USE_WIN32_TIME=0"
MONOCYPHER=$ROOT/ports/monocypher
BEARSSL=$ROOT/ports/bearssl
HACL=$ROOT/ports/hacl-blake2s
FLAGS="-O2 -std=c99 $TARGET $OFF -I$MONOCYPHER/src -I$MONOCYPHER/src/optional -I$BEARSSL/inc -I$BEARSSL/src"
# HACL*'s files get the flags without the other libraries' includes
# (Lib_Memzero0.c includes any "config.h" it can find, and BearSSL's src/
# has one) and with their own: C11 with GNU's extensions, as CPython
# builds them (on the host, for explicit_bzero); crypto/c/hacl/hacl_config.h
# first (allocation, exit and printing made inert) and TheTaaJ's
# python_hacl_namespaces.h (the names taaj_hacl_*), which
# ports/hacl-blake2s does not have.
HACL_FLAGS="-O2 -std=gnu11 $TARGET $OFF -include $ROOT/crypto/c/hacl/hacl_config.h -I$HACL -I$HACL/include -I$ROOT/crypto/c/hacl"

OBJECTS=
# compile FLAGS SOURCE OBJECT: one line of the script.
compile() {
    echo "\$C $1 -c $2 -o $OUT/$3 || fail $3"
    OBJECTS="$OBJECTS $OUT/$3"
}

echo "# Written by tools/crypto-c.sh ($KIND): crypto's audited C, as libtaaj_audited.a."
echo 'C=${CC:-clang}'
echo 'A=${AR:-llvm-ar}'
echo 'fail() { echo "crypto-c: $1 failed"; exit 1; }'
for file in src/monocypher.c src/optional/monocypher-ed25519.c; do
    compile "$FLAGS" "$MONOCYPHER/$file" "$(echo "$file" | tr / _ | sed 's/\.c/.o/')"
done
for file in \
    src/hash/sha2small.c src/hash/sha2big.c src/mac/hmac.c src/kdf/hkdf.c \
    src/symcipher/aes_ct64.c src/symcipher/aes_ct64_ctr.c src/symcipher/aes_ct64_enc.c \
    src/hash/ghash_ctmul64.c src/aead/gcm.c \
    src/codec/dec32be.c src/codec/enc32be.c src/codec/dec64be.c src/codec/enc64be.c \
    src/codec/dec32le.c src/codec/enc32le.c src/codec/ccopy.c \
    src/ec/ec_p256_m31.c src/ec/ec_prime_i31.c src/ec/ecdsa_i31_sign_raw.c src/rand/hmac_drbg.c \
    src/ec/ec_secp256r1.c src/ec/ec_secp384r1.c src/ec/ec_secp521r1.c \
    src/ec/ecdsa_i31_bits.c src/ec/ecdsa_i31_vrfy_raw.c \
    src/int/i31_add.c src/int/i31_bitlen.c src/int/i31_decmod.c src/int/i31_decode.c \
    src/int/i31_encode.c src/int/i31_fmont.c src/int/i31_iszero.c src/int/i31_modpow.c \
    src/int/i31_modpow2.c src/int/i31_montmul.c src/int/i31_muladd.c src/int/i31_ninv31.c \
    src/int/i31_rshift.c src/int/i31_sub.c src/int/i31_tmont.c src/int/i32_div32.c \
    src/rsa/rsa_i31_pkcs1_vrfy.c src/rsa/rsa_i31_pub.c src/rsa/rsa_pkcs1_sig_unpad.c; do
    compile "$FLAGS" "$BEARSSL/$file" "$(echo "$file" | tr / _ | sed 's/\.c/.o/')"
done
compile "$FLAGS" "$ROOT/crypto/c/audited.c" c_audited.o
for file in Hacl_Hash_Blake2s Lib_Memzero0; do
    compile "$HACL_FLAGS" "$HACL/$file.c" "hacl_$file.o"
done
# mlkem-native (mlkem-2) and mldsa-native (mldsa-2): each its one C unit,
# which includes all of its src/, configured by its file in crypto/c/ -
# and on AArch64 its one assembly unit, the native backends that
# configuration picks there. Their own includes are relative to their
# files; their names have their own prefixes (taaj_mlkem_, taaj_mldsa_),
# so the two link side by side. On x86_64 each is built twice
# (pq-avx2-1): the portable C; and with -mavx2 -DTAAJ_PQ_AVX2, its AVX2
# backends, C and assembly, under the prefixes taaj_mlkem_avx2_ and
# taaj_mldsa_avx2_. crypto::audited calls the second only on a CPU that
# has AVX2 and whose kernel saves YMM (CPUID and XCR0). "On x86_64" is
# build.rs's test of the target, which the host passes here.
case $KIND in
x86_64) X86=yes ;;
host) case $(uname -m) in x86_64 | amd64) X86=yes ;; *) X86= ;; esac ;;
*) X86= ;;
esac
case $KIND in
aarch64) ARM=yes ;;
host) case $(uname -m) in aarch64 | arm64) ARM=yes ;; *) ARM= ;; esac ;;
*) ARM= ;;
esac
for pq in mlkem:MLK mldsa:MLD; do
    name=${pq%:*}
    source=$ROOT/ports/$name-native/$name
    config="'-D${pq#*:}_CONFIG_FILE=\"$ROOT/crypto/c/${name}_config.h\"'"
    compile "$FLAGS $config" "$source/${name}_native.c" "$name-native_${name}_native_c.o"
    [ -z "$ARM" ] || compile "$FLAGS $config" "$source/${name}_native_asm.S" "$name-native_${name}_native_asm_S.o"
    if [ -n "$X86" ]; then
        compile "$FLAGS -mavx2 -DTAAJ_PQ_AVX2 $config" "$source/${name}_native.c" "$name-native-avx2_${name}_native_c.o"
        compile "$FLAGS -mavx2 -DTAAJ_PQ_AVX2 $config" "$source/${name}_native_asm.S" "$name-native-avx2_${name}_native_asm_S.o"
    fi
done
echo "rm -f $OUT/libtaaj_audited.a"
echo "\$A crs $OUT/libtaaj_audited.a$OBJECTS || fail libtaaj_audited.a"
echo "echo 'crypto-c: $OUT/libtaaj_audited.a made'"
