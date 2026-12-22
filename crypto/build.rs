//! With the `audited` feature (K177): Monocypher and the parts of BearSSL
//! the crate calls (ports/monocypher, ports/bearssl), and mlkem-native's
//! ML-KEM-768 (ports/mlkem-native, mlkem-2) and mldsa-native's ML-DSA-65
//! (ports/mldsa-native, mldsa-2) - on x86_64 twice, portable and AVX2
//! (pq-avx2-1) - and HACL*'s BLAKE2s (ports/hacl-blake2s, k180-2),
//! compiled for the target and
//! linked in, as libtaaj_audited.a. For the host's tests,
//! with the host's compiler; for TheTaaJ, with the flags the C library
//! is built with (the Makefile's TAAJ_CFLAGS and TAAJ_A64_CFLAGS).
//!
//! No `cc` crate: the project has no crates from outside, so this runs
//! clang (or $CC) and llvm-ar (or ar) itself.

use std::env;
use std::path::PathBuf;
use std::process::Command;

const MONOCYPHER: &[&str] = &["src/monocypher.c", "src/optional/monocypher-ed25519.c"];
const BEARSSL: &[&str] = &[
    "src/hash/sha2small.c",
    "src/hash/sha2big.c",
    "src/mac/hmac.c",
    "src/kdf/hkdf.c",
    "src/symcipher/aes_ct64.c",
    "src/symcipher/aes_ct64_ctr.c",
    "src/symcipher/aes_ct64_enc.c",
    "src/hash/ghash_ctmul64.c",
    "src/aead/gcm.c",
    "src/codec/dec32be.c",
    "src/codec/enc32be.c",
    "src/codec/dec64be.c",
    "src/codec/enc64be.c",
    "src/codec/dec32le.c",
    "src/codec/enc32le.c",
    "src/codec/ccopy.c",
    "src/ec/ec_p256_m31.c",
    "src/ec/ec_prime_i31.c",
    "src/ec/ecdsa_i31_sign_raw.c",
    "src/rand/hmac_drbg.c",
    "src/ec/ec_secp256r1.c",
    "src/ec/ec_secp384r1.c",
    "src/ec/ec_secp521r1.c",
    "src/ec/ecdsa_i31_bits.c",
    "src/ec/ecdsa_i31_vrfy_raw.c",
    "src/int/i31_add.c",
    "src/int/i31_bitlen.c",
    "src/int/i31_decmod.c",
    "src/int/i31_decode.c",
    "src/int/i31_encode.c",
    "src/int/i31_fmont.c",
    "src/int/i31_iszero.c",
    "src/int/i31_modpow.c",
    "src/int/i31_modpow2.c",
    "src/int/i31_montmul.c",
    "src/int/i31_muladd.c",
    "src/int/i31_ninv31.c",
    "src/int/i31_rshift.c",
    "src/int/i31_sub.c",
    "src/int/i31_tmont.c",
    "src/int/i32_div32.c",
    "src/rsa/rsa_i31_pkcs1_vrfy.c",
    "src/rsa/rsa_i31_pub.c",
    "src/rsa/rsa_pkcs1_sig_unpad.c",
];

fn run(command: &mut Command) {
    let status = command.status().unwrap_or_else(|error| panic!("cannot run {command:?}: {error}"));
    assert!(status.success(), "failed: {command:?}");
}

fn found(program: &str) -> bool {
    Command::new(program).arg("--version").output().is_ok_and(|out| out.status.success())
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../ports/monocypher");
    println!("cargo:rerun-if-changed=../ports/bearssl");
    println!("cargo:rerun-if-changed=../ports/mlkem-native");
    println!("cargo:rerun-if-changed=c/mlkem_config.h");
    println!("cargo:rerun-if-changed=../ports/mldsa-native");
    println!("cargo:rerun-if-changed=c/mldsa_config.h");
    println!("cargo:rerun-if-changed=c/audited.c");
    println!("cargo:rerun-if-changed=../ports/hacl-blake2s");
    println!("cargo:rerun-if-changed=c/hacl");
    if env::var_os("CARGO_FEATURE_AUDITED").is_none() {
        return;
    }
    let crate_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("cargo sets it"));
    let root = crate_dir.parent().expect("crypto/ is in TheTaaJ").to_path_buf();
    let out = PathBuf::from(env::var("OUT_DIR").expect("cargo sets it"));
    let target = env::var("TARGET").expect("cargo sets it");
    let libc_include = root.join("libc/include");

    let compiler = env::var("CC").unwrap_or_else(|_| "clang".into());
    let mut flags: Vec<String> = vec!["-O2".into(), "-std=c99".into()];
    let freestanding = |triple: &str| -> Vec<String> {
        vec![
            format!("--target={triple}"),
            "-ffreestanding".into(),
            "-fno-stack-protector".into(),
            // Position-independent: TheTaaJ's Rust programs are static
            // PIEs since K25 (MaK-WSL's boot-3), and this code is linked
            // into them (swapd, net); -fno-pic code there fails to link
            // ("relocation R_X86_64_32S cannot be used ... recompile
            // with -fPIC"). It links into fixed-address programs too.
            "-fPIE".into(),
            "-nostdlibinc".into(),
            "-isystem".into(),
            libc_include.display().to_string(),
        ]
    };
    match target.as_str() {
        // The kernel's target, and the programs' since hardfloat-1
        // (targets/x86_64-unknown-none-hardfloat.json: SSE2, no red zone).
        // Until user-build-1 the programs' fell to the host's arm below:
        // the audited C of every x86_64 program was compiled as host code,
        // with the host's headers - found when TheTaaJ's clang, with no
        // host to be, compiled it.
        "x86_64-unknown-none" | "x86_64-unknown-none-hardfloat" => {
            flags.extend(freestanding("x86_64-unknown-none-elf"));
            flags.push("-mno-red-zone".into());
        }
        // Programs with Rust's std for TheTaaJ (J15: ports/rust's
        // x86_64-unknown-taaj.json, whose name cargo gives as TARGET):
        // tfstool and pkgtool built for TheTaaJ (selfbuild-5). The same
        // C as the programs' above - freestanding, with the C library's
        // headers, no red zone as the target says - linked beside libc.a.
        // Until then this arm's absence stopped them at once ("no C
        // options for the target x86_64-unknown-taaj").
        "x86_64-unknown-taaj" => {
            flags.extend(freestanding("x86_64-unknown-none-elf"));
            flags.push("-mno-red-zone".into());
        }
        "aarch64-unknown-none-softfloat" | "aarch64-unknown-none" | "aarch64-unknown-taaj" => flags.extend(freestanding("aarch64-unknown-none-elf")),
        // RISC-V 64 (K169, user-riscv64-1): hard float, as the programs
        // (rv64gc, lp64d).
        "riscv64gc-unknown-none-elf" => {
            flags.extend(freestanding("riscv64-unknown-elf"));
            flags.push("-march=rv64gc".into());
            flags.push("-mabi=lp64d".into());
        }
        // The host, for the tests. Any other target is an error, not
        // the host's options (above).
        _ if env::var("HOST").is_ok_and(|host| host == target) => flags.push("-fPIC".into()),
        _ => panic!("crypto/build.rs: no C options for the target {target}"),
    }
    // BearSSL's CPU-specific code off: plain C, the same on every CPU.
    for off in ["BR_AES_X86NI", "BR_SSE2", "BR_RDRAND", "BR_POWER8", "BR_USE_URANDOM", "BR_USE_UNIX_TIME", "BR_USE_WIN32_RAND", "BR_USE_WIN32_TIME"] {
        flags.push(format!("-D{off}=0"));
    }
    // HACL*'s files get these flags and their own includes, not the
    // other libraries': Lib_Memzero0.c includes any "config.h" it can
    // find, and BearSSL's src/ has one.
    let mut hacl_flags = flags.clone();
    let monocypher = root.join("ports/monocypher");
    let bearssl = root.join("ports/bearssl");
    for include in [monocypher.join("src"), monocypher.join("src/optional"), bearssl.join("inc"), bearssl.join("src")] {
        flags.push(format!("-I{}", include.display()));
    }

    let mut objects = Vec::new();
    for (base, files) in [(&monocypher, MONOCYPHER), (&bearssl, BEARSSL), (&crate_dir, &["c/audited.c"][..])] {
        for file in files {
            let object = out.join(file.replace('/', "_").replace(".c", ".o"));
            run(Command::new(&compiler).args(&flags).arg("-c").arg(base.join(file)).arg("-o").arg(&object));
            objects.push(object);
        }
    }
    // HACL*'s BLAKE2s (k180-2), as CPython builds it: C11 with GNU's
    // extensions (on the host, for explicit_bzero). crypto/c/hacl/ has
    // hacl_config.h, included first (allocation, exit and printing made
    // inert), and TheTaaJ's python_hacl_namespaces.h (the names
    // taaj_hacl_*), which ports/hacl-blake2s does not have.
    let hacl = root.join("ports/hacl-blake2s");
    for flag in hacl_flags.iter_mut().filter(|flag| *flag == "-std=c99") {
        *flag = "-std=gnu11".into();
    }
    hacl_flags.push("-include".into());
    hacl_flags.push(crate_dir.join("c/hacl/hacl_config.h").display().to_string());
    for include in [hacl.clone(), hacl.join("include"), crate_dir.join("c/hacl")] {
        hacl_flags.push(format!("-I{}", include.display()));
    }
    for file in ["Hacl_Hash_Blake2s.c", "Lib_Memzero0.c"] {
        let object = out.join(format!("hacl_{}", file.replace(".c", ".o")));
        run(Command::new(&compiler).args(&hacl_flags).arg("-c").arg(hacl.join(file)).arg("-o").arg(&object));
        objects.push(object);
    }
    // mlkem-native (mlkem-2) and mldsa-native (mldsa-2): each its one C
    // unit, which includes all of its src/, configured by its file in
    // crypto/c/ - and on AArch64 its one assembly unit, the native
    // backends that configuration picks there. Their own includes are
    // relative to their files; their names have their own prefixes
    // (taaj_mlkem_, taaj_mldsa_), so the two link side by side.
    //
    // On x86_64 each is built twice (pq-avx2-1): as above, the portable
    // C; and with -mavx2 -DTAAJ_PQ_AVX2, its AVX2 backends, C and
    // assembly, under the prefixes taaj_mlkem_avx2_ and taaj_mldsa_avx2_.
    // crypto::audited calls the second only on a CPU that has AVX2 and
    // whose kernel saves YMM (CPUID and XCR0).
    let x86_64 = target.starts_with("x86_64");
    let mut builds: Vec<(&str, Vec<String>)> = vec![("", Vec::new())];
    if x86_64 {
        builds.push(("-avx2", vec!["-mavx2".into(), "-DTAAJ_PQ_AVX2".into()]));
    }
    for (port, name, define, config) in [
        ("ports/mlkem-native/mlkem", "mlkem", "MLK_CONFIG_FILE", "c/mlkem_config.h"),
        ("ports/mldsa-native/mldsa", "mldsa", "MLD_CONFIG_FILE", "c/mldsa_config.h"),
    ] {
        let source = root.join(port);
        let config = format!("-D{define}=\"{}\"", crate_dir.join(config).display());
        for (suffix, extra) in &builds {
            let mut units = vec![format!("{name}_native.c")];
            if target.starts_with("aarch64") || !suffix.is_empty() {
                units.push(format!("{name}_native_asm.S"));
            }
            for unit in units {
                let object = out.join(format!("{name}-native{suffix}_{}.o", unit.replace('.', "_")));
                run(Command::new(&compiler).args(&flags).args(extra).arg(&config).arg("-c").arg(source.join(&unit)).arg("-o").arg(&object));
                objects.push(object);
            }
        }
    }
    let library = out.join("libtaaj_audited.a");
    let _ = std::fs::remove_file(&library);
    let archiver = if found("llvm-ar") { "llvm-ar" } else { "ar" };
    run(Command::new(archiver).arg("crs").arg(&library).args(&objects));
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=taaj_audited");
}
