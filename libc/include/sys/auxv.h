/* sys/auxv.h - getauxval: what Linux's auxiliary vector would say
 * (libc/src/dynamic.rs makes the answers up from what it can ask). */
#ifndef _SYS_AUXV_H
#define _SYS_AUXV_H

#ifdef __cplusplus
extern "C" {
#endif

#define AT_NULL    0
#define AT_PHDR    3
#define AT_PHENT   4
#define AT_PHNUM   5
#define AT_PAGESZ  6
#define AT_BASE    7
#define AT_FLAGS   8
#define AT_ENTRY   9
#define AT_UID     11
#define AT_EUID    12
#define AT_GID     13
#define AT_EGID    14
#define AT_PLATFORM 15
#define AT_HWCAP   16
#define AT_CLKTCK  17
#define AT_SECURE  23
#define AT_RANDOM  25
#define AT_HWCAP2  26
#define AT_EXECFN  31

#if defined(__aarch64__)
/* AT_HWCAP's and AT_HWCAP2's bits on AArch64, as glibc's <bits/hwcap.h>
 * names them (Linux's numbers): the ones TheTaaJ's kernel can set
 * (hwcap-1). It never sets SVE, pointer authentication, BTI or MTE. */
#define HWCAP_FP        (1UL << 0)
#define HWCAP_ASIMD     (1UL << 1)
#define HWCAP_AES       (1UL << 3)
#define HWCAP_PMULL     (1UL << 4)
#define HWCAP_SHA1      (1UL << 5)
#define HWCAP_SHA2      (1UL << 6)
#define HWCAP_CRC32     (1UL << 7)
#define HWCAP_ATOMICS   (1UL << 8)
#define HWCAP_FPHP      (1UL << 9)
#define HWCAP_ASIMDHP   (1UL << 10)
#define HWCAP_CPUID     (1UL << 11)
#define HWCAP_ASIMDRDM  (1UL << 12)
#define HWCAP_JSCVT     (1UL << 13)
#define HWCAP_FCMA      (1UL << 14)
#define HWCAP_LRCPC     (1UL << 15)
#define HWCAP_DCPOP     (1UL << 16)
#define HWCAP_SHA3      (1UL << 17)
#define HWCAP_SM3       (1UL << 18)
#define HWCAP_SM4       (1UL << 19)
#define HWCAP_ASIMDDP   (1UL << 20)
#define HWCAP_SHA512    (1UL << 21)
#define HWCAP_ASIMDFHM  (1UL << 23)
#define HWCAP_DIT       (1UL << 24)
#define HWCAP_ILRCPC    (1UL << 26)
#define HWCAP_FLAGM     (1UL << 27)
#define HWCAP_SB        (1UL << 29)
#define HWCAP2_DCPODP   (1UL << 0)
#define HWCAP2_FLAGM2   (1UL << 7)
#define HWCAP2_FRINT    (1UL << 8)
#define HWCAP2_I8MM     (1UL << 13)
#define HWCAP2_BF16     (1UL << 14)
#define HWCAP2_DGH      (1UL << 15)
#define HWCAP2_RNG      (1UL << 16)
#endif

#if defined(__s390x__)
/* AT_HWCAP's bits on s390x, glibc's names (Linux's numbers): the ones
 * TheTaaJ's kernel sets (kernel64::s390x::hwcap). VXRS where it keeps
 * v0-v31 for programs (K172, k172-6). */
#define HWCAP_S390_ZARCH     2
#define HWCAP_S390_STFLE     4
#define HWCAP_S390_LDISP     16
#define HWCAP_S390_EIMM      32
#define HWCAP_S390_HIGH_GPRS 512
#define HWCAP_S390_VXRS      2048
#endif

/* The value for type; 0 with errno ENOENT for one not known. */
unsigned long getauxval(unsigned long type);

#ifdef __cplusplus
}
#endif

#endif
