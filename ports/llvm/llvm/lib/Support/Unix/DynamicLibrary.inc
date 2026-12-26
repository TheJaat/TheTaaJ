//===- Unix/DynamicLibrary.cpp - Unix DL Implementation ---------*- C++ -*-===//
//
// Part of the LLVM Project, under the Apache License v2.0 with LLVM Exceptions.
// See https://llvm.org/LICENSE.txt for license information.
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//
//===----------------------------------------------------------------------===//
//
// This file provides the UNIX specific implementation of DynamicLibrary.
//
//===----------------------------------------------------------------------===//

#if defined(HAVE_DLOPEN)
#include <dlfcn.h>

DynamicLibrary::HandleSet::~HandleSet() {
  // Close the libraries in reverse order.
  for (void *Handle : llvm::reverse(Handles))
    ::dlclose(Handle);
  if (Process != &Invalid)
    ::dlclose(Process);

  // llvm_shutdown called, Return to default
  DynamicLibrary::SearchOrder = DynamicLibrary::SO_Linker;
}

void *DynamicLibrary::HandleSet::DLOpen(const char *File, std::string *Err) {
  void *Handle = ::dlopen(File, RTLD_LAZY | RTLD_GLOBAL);
  if (!Handle) {
    if (Err)
      *Err = ::dlerror();
    return &DynamicLibrary::Invalid;
  }

#ifdef __CYGWIN__
  // Cygwin searches symbols only in the main
  // with the handle of dlopen(NULL, RTLD_GLOBAL).
  if (!File)
    Handle = RTLD_DEFAULT;
#endif

  return Handle;
}

void DynamicLibrary::HandleSet::DLClose(void *Handle) { ::dlclose(Handle); }

void *DynamicLibrary::HandleSet::DLSym(void *Handle, const char *Symbol) {
  return ::dlsym(Handle, Symbol);
}

#elif defined(__TAAJ__) // !HAVE_DLOPEN

// TheTaaJ (K230, k230-llvmpipe-1): its programs are static and stripped,
// so there is no symbol table for a dlsym to read. "This program" -
// dlopen(nullptr), which EngineBuilder (MCJIT) and LLJIT ask for before
// anything else - is therefore the C library's functions that code a
// JIT compiles may call by name: the memory functions LLVM emits calls
// to for its intrinsics, and libm's, which llvm.sin, llvm.pow and the
// rest become where the CPU has no instruction for them, and the
// compiler's runtime functions (compiler-rt's names, in TheTaaJ's libc
// from Rust's compiler_builtins) that x86-64's code generator calls
// where the CPU lacks an instruction: half floats without F16C, powi,
// 128-bit division. The list is every library call LLVM 23 emitted for
// the operations gallivm uses, compiled for x86-64, core2, nehalem,
// sandybridge, haswell and x86-64-v2 (k230-llvmpipe-1's journal). Any
// other symbol a JIT's code needs is given by name with AddSymbol
// (LLVMAddSymbol), as on any system; one missing is MCJIT's error,
// naming it, and gallivm stops on it (05-llvmpipe-jit.patch) rather than
// call address 0. A library file is still not opened: TheTaaJ's own
// dlopen loads only what imaged links.
#include <math.h>
#include <stdlib.h>
#include <string.h>

static char TaajProgram;

// The compiler's runtime functions and the C library's own extras (no
// header declares them all, nor with the types code generators use):
// only their addresses are taken, under their link names.
#define TAAJ_RUNTIME_DECLARE(NAME)                                             \
  extern "C" void TaajRuntime_##NAME() __asm__(#NAME);
TAAJ_RUNTIME_DECLARE(__extendhfsf2)
TAAJ_RUNTIME_DECLARE(__extendhfdf2)
TAAJ_RUNTIME_DECLARE(__truncsfhf2)
TAAJ_RUNTIME_DECLARE(__truncdfhf2)
TAAJ_RUNTIME_DECLARE(__powisf2)
TAAJ_RUNTIME_DECLARE(__powidf2)
TAAJ_RUNTIME_DECLARE(__divti3)
TAAJ_RUNTIME_DECLARE(__modti3)
TAAJ_RUNTIME_DECLARE(__udivti3)
TAAJ_RUNTIME_DECLARE(__umodti3)
TAAJ_RUNTIME_DECLARE(exp10)
TAAJ_RUNTIME_DECLARE(exp10f)
TAAJ_RUNTIME_DECLARE(roundeven)
TAAJ_RUNTIME_DECLARE(roundevenf)
#undef TAAJ_RUNTIME_DECLARE

DynamicLibrary::HandleSet::~HandleSet() {}

void *DynamicLibrary::HandleSet::DLOpen(const char *File, std::string *Err) {
  if (File == nullptr)
    return &TaajProgram;
  if (Err)
    *Err = "dlopen() of a library is not supported here: TheTaaJ's programs are static";
  return &Invalid;
}

void DynamicLibrary::HandleSet::DLClose(void *Handle) {}

void *DynamicLibrary::HandleSet::DLSym(void *Handle, const char *Symbol) {
  if (Handle != &TaajProgram)
    return nullptr;
  struct Entry {
    const char *Name;
    void *Address;
  };
#define TAAJ_SYMBOL(NAME, TYPE)                                                \
  { #NAME, reinterpret_cast<void *>(static_cast<TYPE>(&::NAME)) }
  static const Entry Table[] = {
      TAAJ_SYMBOL(memcpy, void *(*)(void *, const void *, size_t)),
      TAAJ_SYMBOL(memmove, void *(*)(void *, const void *, size_t)),
      TAAJ_SYMBOL(memset, void *(*)(void *, int, size_t)),
      TAAJ_SYMBOL(memcmp, int (*)(const void *, const void *, size_t)),
      TAAJ_SYMBOL(malloc, void *(*)(size_t)),
      TAAJ_SYMBOL(calloc, void *(*)(size_t, size_t)),
      TAAJ_SYMBOL(realloc, void *(*)(void *, size_t)),
      TAAJ_SYMBOL(free, void (*)(void *)),
      TAAJ_SYMBOL(abort, void (*)()),
      TAAJ_SYMBOL(sinf, float (*)(float)),
      TAAJ_SYMBOL(cosf, float (*)(float)),
      TAAJ_SYMBOL(tanf, float (*)(float)),
      TAAJ_SYMBOL(expf, float (*)(float)),
      TAAJ_SYMBOL(exp2f, float (*)(float)),
      TAAJ_SYMBOL(logf, float (*)(float)),
      TAAJ_SYMBOL(log2f, float (*)(float)),
      TAAJ_SYMBOL(log10f, float (*)(float)),
      TAAJ_SYMBOL(powf, float (*)(float, float)),
      TAAJ_SYMBOL(fmodf, float (*)(float, float)),
      TAAJ_SYMBOL(sqrtf, float (*)(float)),
      TAAJ_SYMBOL(floorf, float (*)(float)),
      TAAJ_SYMBOL(ceilf, float (*)(float)),
      TAAJ_SYMBOL(truncf, float (*)(float)),
      TAAJ_SYMBOL(roundf, float (*)(float)),
      TAAJ_SYMBOL(rintf, float (*)(float)),
      TAAJ_SYMBOL(nearbyintf, float (*)(float)),
      TAAJ_SYMBOL(fmaf, float (*)(float, float, float)),
      TAAJ_SYMBOL(ldexpf, float (*)(float, int)),
      TAAJ_SYMBOL(sin, double (*)(double)),
      TAAJ_SYMBOL(cos, double (*)(double)),
      TAAJ_SYMBOL(tan, double (*)(double)),
      TAAJ_SYMBOL(exp, double (*)(double)),
      TAAJ_SYMBOL(exp2, double (*)(double)),
      TAAJ_SYMBOL(log, double (*)(double)),
      TAAJ_SYMBOL(log2, double (*)(double)),
      TAAJ_SYMBOL(log10, double (*)(double)),
      TAAJ_SYMBOL(pow, double (*)(double, double)),
      TAAJ_SYMBOL(fmod, double (*)(double, double)),
      TAAJ_SYMBOL(sqrt, double (*)(double)),
      TAAJ_SYMBOL(floor, double (*)(double)),
      TAAJ_SYMBOL(ceil, double (*)(double)),
      TAAJ_SYMBOL(trunc, double (*)(double)),
      TAAJ_SYMBOL(round, double (*)(double)),
      TAAJ_SYMBOL(rint, double (*)(double)),
      TAAJ_SYMBOL(nearbyint, double (*)(double)),
      TAAJ_SYMBOL(fma, double (*)(double, double, double)),
      TAAJ_SYMBOL(ldexp, double (*)(double, int)),
#define TAAJ_RUNTIME(NAME)                                                     \
  { #NAME, reinterpret_cast<void *>(&TaajRuntime_##NAME) }
      // The half floats pass in xmm0 (_Float16, LLVM 23's x86-64 ABI),
      // as compiler_builtins' are (disassembled, k230-llvmpipe-1). Not
      // __gnu_h2f_ieee / __gnu_f2h_ieee: there they take and give the
      // half's bits in an integer register, so code calling them the
      // floating-point way would get garbage, silently.
      TAAJ_RUNTIME(__extendhfsf2),
      TAAJ_RUNTIME(__extendhfdf2),
      TAAJ_RUNTIME(__truncsfhf2),
      TAAJ_RUNTIME(__truncdfhf2),
      TAAJ_RUNTIME(__powisf2),
      TAAJ_RUNTIME(__powidf2),
      TAAJ_RUNTIME(__divti3),
      TAAJ_RUNTIME(__modti3),
      TAAJ_RUNTIME(__udivti3),
      TAAJ_RUNTIME(__umodti3),
      TAAJ_RUNTIME(exp10),
      TAAJ_RUNTIME(exp10f),
      TAAJ_RUNTIME(roundeven),
      TAAJ_RUNTIME(roundevenf),
#undef TAAJ_RUNTIME
  };
#undef TAAJ_SYMBOL
  for (const Entry &E : Table)
    if (!strcmp(Symbol, E.Name))
      return E.Address;
  return nullptr;
}

#else // !HAVE_DLOPEN

DynamicLibrary::HandleSet::~HandleSet() {}

void *DynamicLibrary::HandleSet::DLOpen(const char *File, std::string *Err) {
  if (Err)
    *Err = "dlopen() not supported on this platform";
  return &Invalid;
}

void DynamicLibrary::HandleSet::DLClose(void *Handle) {}

void *DynamicLibrary::HandleSet::DLSym(void *Handle, const char *Symbol) {
  return nullptr;
}

#endif

// Must declare the symbols in the global namespace.
static void *DoSearch(const char *SymbolName) {
#define EXPLICIT_SYMBOL(SYM)                                                   \
  extern void *SYM;                                                            \
  if (!strcmp(SymbolName, #SYM))                                               \
  return (void *)&SYM

  // If this is darwin, it has some funky issues, try to solve them here.  Some
  // important symbols are marked 'private external' which doesn't allow
  // SearchForAddressOfSymbol to find them.  As such, we special case them here,
  // there is only a small handful of them.

#ifdef __APPLE__
  {
    // __eprintf is sometimes used for assert() handling on x86.
    //
    // FIXME: Currently disabled when using Clang, as we don't always have our
    // runtime support libraries available.
#ifndef __clang__
#ifdef __i386__
    EXPLICIT_SYMBOL(__eprintf);
#endif
#endif
  }
#endif

#ifdef __CYGWIN__
  {
    EXPLICIT_SYMBOL(_alloca);
    EXPLICIT_SYMBOL(__main);
  }
#endif

#undef EXPLICIT_SYMBOL

// This macro returns the address of a well-known, explicit symbol
#define EXPLICIT_SYMBOL(SYM)                                                   \
  if (!strcmp(SymbolName, #SYM))                                               \
  return &SYM

// Under glibc we have a weird situation. The stderr/out/in symbols are both
// macros and global variables because of standards requirements. So, we
// boldly use the EXPLICIT_SYMBOL macro without checking for a #define first.
#if defined(__GLIBC__)
  {
    EXPLICIT_SYMBOL(stderr);
    EXPLICIT_SYMBOL(stdout);
    EXPLICIT_SYMBOL(stdin);
  }
#else
  // For everything else, we want to check to make sure the symbol isn't defined
  // as a macro before using EXPLICIT_SYMBOL.
  {
#ifndef stdin
    EXPLICIT_SYMBOL(stdin);
#endif
#ifndef stdout
    EXPLICIT_SYMBOL(stdout);
#endif
#ifndef stderr
    EXPLICIT_SYMBOL(stderr);
#endif
  }
#endif
#undef EXPLICIT_SYMBOL

  return nullptr;
}
