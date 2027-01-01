/* fficonfig.h - libffi 3.8.3's configuration for TheTaaJ (x86_64 and
 * aarch64; ports/libffi/UPSTREAM). Written by hand in place of what
 * libffi's configure would write: tools/build-libffi.sh builds without
 * it. The same as configure writes for x86_64 Linux with clang, but:
 * no dlfcn.h, memfd_create or mkostemp (only Linux's static trampoline
 * and closure code reads them, and the patch's TheTaaJ arms replace
 * that code), and no LIBFFI_GNU_SYMBOL_VERSIONING or LT_OBJDIR (for
 * libtool's shared library). */
#ifndef LIBFFI_TAAJ_FFICONFIG_H
#define LIBFFI_TAAJ_FFICONFIG_H

#define EH_FRAME_FLAGS "a"
/* Static trampolines: the patch's TheTaaJ arm of src/tramp.c. */
#define FFI_EXEC_STATIC_TRAMP 1
#define HAVE_ALLOCA_H 1
#define HAVE_AS_CFI_PSEUDO_OP 1
#define HAVE_AS_X86_64_UNWIND_SECTION_TYPE 1
#define HAVE_AS_X86_PCREL 1
#define HAVE_HIDDEN_VISIBILITY_ATTRIBUTE 1
#define HAVE_INT128 1
#define HAVE_INTTYPES_H 1
/* long double is wider than double on both machines (x87's 80 bits in
   16 bytes; AArch64's IEEE quad). */
#define HAVE_LONG_DOUBLE 1
#define HAVE_MEMCPY 1
#define HAVE_RO_EH_FRAME 1
#define HAVE_STDINT_H 1
#define HAVE_STDIO_H 1
#define HAVE_STDLIB_H 1
#define HAVE_STRINGS_H 1
#define HAVE_STRING_H 1
#define HAVE_SYS_STAT_H 1
#define HAVE_SYS_TYPES_H 1
#define HAVE_UNISTD_H 1
#define PACKAGE "libffi"
#define PACKAGE_BUGREPORT "http://github.com/libffi/libffi/issues"
#define PACKAGE_NAME "libffi"
#define PACKAGE_STRING "libffi 3.8.3"
#define PACKAGE_TARNAME "libffi"
#define PACKAGE_URL ""
#define PACKAGE_VERSION "3.8.3"
#define SIZEOF_DOUBLE 8
#define SIZEOF_LONG_DOUBLE 16
#define SIZEOF_SIZE_T 8
#define STDC_HEADERS 1
#define VERSION "3.8.3"

#ifdef LIBFFI_ASM
#define FFI_HIDDEN(name) .hidden name
#else
#define FFI_HIDDEN __attribute__ ((visibility ("hidden")))
#endif

#endif
