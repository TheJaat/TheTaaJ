// llvmjit.cpp - LLVM's JIT on TheTaaJ (K230, k230-llvmpipe-1): what
// llvmpipe and lavapipe do with LLVM, alone, and what stays refused.
//
//   llvmjit
//
// With the jit handle (llvmjit.manifest says `uses jit`), x86_64:
//   - MCJIT, as Mesa's gallivm drives it: a function built in LLVM's IR
//     (f(a, b) = a * b + 7, and a loop summing 1..n), compiled for this
//     CPU by EngineBuilder with LLVM's own SectionMemoryManager - mmap
//     read-write, the code written, mprotect read-execute (libc passes
//     it to the kernel's MEMORY_PROTECT with the jit handle) - and
//     called: 49 and 5050; and g(x) = 2 sin(x), its sin the C
//     library's, found by name in "this program" (DynamicLibrary.inc's
//     TheTaaJ table, as llvmpipe's calls to libm are).
//   - the compiler's runtime functions x86-64 code calls where the CPU
//     has no instruction (MCJIT told the CPU has no F16C, FMA, SSE4.1
//     or AVX, as QEMU's default model, so they are called whatever the
//     machine): half floats to and from float and double (exact
//     values: rounding to nearest even, subnormals, infinity, NaN),
//     powi, a 128-bit division - each found by name in "this program".
//   - ORC (LLJIT, its RTDyld layer with a SectionMemoryManager): the
//     same functions, looked up and called: 49 and 2 sin(0.5); and a
//     function calling a symbol nowhere refused with its name, not run.
//   - W^X, on the pages LLVM made code: mprotect to read-write-execute,
//     to read-write and to read-only, EACCES (libc); LLVM's own
//     sys::Memory::protectMappedMemory with MF_READ | MF_WRITE | MF_EXEC,
//     an error; and the kernel itself, asked past libc to make them
//     read-write with every handle number below 256 - the jit handle
//     among them - or to give an access with write and execute both
//     (there is no such value: any other number than none, read,
//     read-write and read-execute), refuses every time.
//   - the code still runs after all that: 49.
//   - MCJIT given code calling a symbol defined nowhere: its error names
//     the symbol (what gallivm reads to stop rather than call address 0).
// Each line "llvmjit: ..."; at the end "llvmjit: N checks, all passed"
// or a WRONG line for each that failed, and exit 1.
//
// Without the handle LLVM compiles but cannot make code (EACCES from
// mprotect): jitdeny shows that for any program; a GL program without
// it takes softpipe (Mesa's 05-llvmpipe-jit.patch, osmesa-test).

#include <llvm/ExecutionEngine/ExecutionEngine.h>
#include <llvm/ExecutionEngine/MCJIT.h>
#include <llvm/ExecutionEngine/Orc/LLJIT.h>
#include <llvm/ExecutionEngine/Orc/RTDyldObjectLinkingLayer.h>
#include <llvm/ExecutionEngine/SectionMemoryManager.h>
#include <llvm/IR/IRBuilder.h>
#include <llvm/IR/Intrinsics.h>
#include <llvm/IR/LLVMContext.h>
#include <llvm/IR/Module.h>
#include <llvm/IR/Verifier.h>
#include <llvm/Support/Memory.h>
#include <llvm/Support/TargetSelect.h>

#include <errno.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>

#include <memory>
#include <string>
#include <vector>

namespace {

int checks = 0, wrong = 0;

void check(bool ok, const char *what) {
    checks++;
    if (!ok) {
        wrong++;
        printf("llvmjit: WRONG: %s\n", what);
    }
}

// The code LLVM made: its code sections, as the memory manager gave
// them out.
struct Section {
    uint8_t *start;
    uintptr_t size;
};
std::vector<Section> code_sections;

// LLVM's SectionMemoryManager as it is (Mesa uses it so), only noting
// where the code goes.
class NotingMemoryManager : public llvm::SectionMemoryManager {
  public:
    uint8_t *allocateCodeSection(uintptr_t size, unsigned alignment, unsigned id, llvm::StringRef name) override {
        uint8_t *at = llvm::SectionMemoryManager::allocateCodeSection(size, alignment, id, name);
        if (at != nullptr && size > 0)
            code_sections.push_back({at, size});
        return at;
    }
};

// f(a, b) = a * b + 7, sum(n) = 1 + ... + n by a loop, g(x) = 2 sin(x)
// calling the C library's sin by name; and the runtime functions' users:
// to_half(x) and to_half_d(x) (float, double to a half's bits),
// from_half(h), powi(x, n), div128(hi, lo, d) = (hi:lo) / d.
std::unique_ptr<llvm::Module> make_module(llvm::LLVMContext &context) {
    auto module = std::make_unique<llvm::Module>("llvmjit", context);
    llvm::IRBuilder<> b(context);
    llvm::Type *i32 = b.getInt32Ty();

    auto *f = llvm::Function::Create(llvm::FunctionType::get(i32, {i32, i32}, false),
                                     llvm::Function::ExternalLinkage, "f", module.get());
    b.SetInsertPoint(llvm::BasicBlock::Create(context, "entry", f));
    auto args = f->arg_begin();
    llvm::Value *x = &*args++;
    llvm::Value *y = &*args;
    b.CreateRet(b.CreateAdd(b.CreateMul(x, y), b.getInt32(7)));

    auto *sum = llvm::Function::Create(llvm::FunctionType::get(i32, {i32}, false),
                                       llvm::Function::ExternalLinkage, "sum", module.get());
    llvm::Value *n = &*sum->arg_begin();
    auto *entry = llvm::BasicBlock::Create(context, "entry", sum);
    auto *loop = llvm::BasicBlock::Create(context, "loop", sum);
    auto *done = llvm::BasicBlock::Create(context, "done", sum);
    b.SetInsertPoint(entry);
    b.CreateBr(loop);
    b.SetInsertPoint(loop);
    llvm::PHINode *i = b.CreatePHI(i32, 2);
    llvm::PHINode *total = b.CreatePHI(i32, 2);
    i->addIncoming(b.getInt32(1), entry);
    total->addIncoming(b.getInt32(0), entry);
    llvm::Value *next_total = b.CreateAdd(total, i);
    llvm::Value *next_i = b.CreateAdd(i, b.getInt32(1));
    i->addIncoming(next_i, loop);
    total->addIncoming(next_total, loop);
    b.CreateCondBr(b.CreateICmpSGT(next_i, n), done, loop);
    b.SetInsertPoint(done);
    b.CreateRet(next_total);

    llvm::Type *f64 = b.getDoubleTy();
    llvm::FunctionCallee sin = module->getOrInsertFunction("sin", llvm::FunctionType::get(f64, {f64}, false));
    auto *g = llvm::Function::Create(llvm::FunctionType::get(f64, {f64}, false), llvm::Function::ExternalLinkage,
                                     "g", module.get());
    b.SetInsertPoint(llvm::BasicBlock::Create(context, "entry", g));
    llvm::Value *sine = b.CreateCall(sin, {&*g->arg_begin()});
    b.CreateRet(b.CreateFMul(sine, llvm::ConstantFP::get(f64, 2.0)));

    llvm::Type *f32 = b.getFloatTy(), *f16 = b.getHalfTy(), *i16 = b.getInt16Ty(), *i64 = b.getInt64Ty();
    llvm::Type *i128 = b.getIntNTy(128);
    auto *to_half = llvm::Function::Create(llvm::FunctionType::get(i16, {f32}, false),
                                           llvm::Function::ExternalLinkage, "to_half", module.get());
    b.SetInsertPoint(llvm::BasicBlock::Create(context, "entry", to_half));
    b.CreateRet(b.CreateBitCast(b.CreateFPTrunc(&*to_half->arg_begin(), f16), i16));
    auto *to_half_d = llvm::Function::Create(llvm::FunctionType::get(i16, {f64}, false),
                                             llvm::Function::ExternalLinkage, "to_half_d", module.get());
    b.SetInsertPoint(llvm::BasicBlock::Create(context, "entry", to_half_d));
    b.CreateRet(b.CreateBitCast(b.CreateFPTrunc(&*to_half_d->arg_begin(), f16), i16));
    auto *from_half = llvm::Function::Create(llvm::FunctionType::get(f32, {i16}, false),
                                             llvm::Function::ExternalLinkage, "from_half", module.get());
    b.SetInsertPoint(llvm::BasicBlock::Create(context, "entry", from_half));
    b.CreateRet(b.CreateFPExt(b.CreateBitCast(&*from_half->arg_begin(), f16), f32));
    auto *powi = llvm::Function::Create(llvm::FunctionType::get(f32, {f32, i32}, false),
                                        llvm::Function::ExternalLinkage, "powi", module.get());
    b.SetInsertPoint(llvm::BasicBlock::Create(context, "entry", powi));
    auto powi_args = powi->arg_begin();
    llvm::Value *base = &*powi_args++;
    b.CreateRet(b.CreateIntrinsic(llvm::Intrinsic::powi, {f32, i32}, {base, &*powi_args}));
    auto *div128 = llvm::Function::Create(llvm::FunctionType::get(i64, {i64, i64, i64}, false),
                                          llvm::Function::ExternalLinkage, "div128", module.get());
    b.SetInsertPoint(llvm::BasicBlock::Create(context, "entry", div128));
    auto div_args = div128->arg_begin();
    llvm::Value *hi = b.CreateZExt(&*div_args++, i128);
    llvm::Value *lo = b.CreateZExt(&*div_args++, i128);
    llvm::Value *d = b.CreateZExt(&*div_args, i128);
    b.CreateRet(b.CreateTrunc(b.CreateUDiv(b.CreateOr(b.CreateShl(hi, 64), lo), d), i64));

    if (llvm::verifyModule(*module, &llvm::errs()))
        return nullptr;
    return module;
}

// MEMORY_PROTECT asked of the kernel itself, past libc: the kernel's
// answer (0, or minus an abi::Error).
constexpr unsigned long long MEMORY_PROTECT = 43;
constexpr unsigned long long READ_WRITE = 2;
long long raw_protect(void *start, size_t length, unsigned long long access, unsigned long long handle) {
    long long result;
    register unsigned long long r10 __asm__("r10") = handle;
    __asm__ volatile("syscall"
                     : "=a"(result)
                     : "a"(MEMORY_PROTECT), "D"(start), "S"(length), "d"(access), "r"(r10)
                     : "rcx", "r11", "memory");
    return result;
}

// The whole pages of a code section.
void *page_of(const Section &s) {
    long page = sysconf(_SC_PAGESIZE);
    return reinterpret_cast<void *>(reinterpret_cast<uintptr_t>(s.start) & ~static_cast<uintptr_t>(page - 1));
}

// The compiler's runtime functions, through the code MCJIT made.
void runtime_functions(llvm::ExecutionEngine &engine) {
    auto to_half = reinterpret_cast<uint16_t (*)(float)>(engine.getFunctionAddress("to_half"));
    auto to_half_d = reinterpret_cast<uint16_t (*)(double)>(engine.getFunctionAddress("to_half_d"));
    auto from_half = reinterpret_cast<float (*)(uint16_t)>(engine.getFunctionAddress("from_half"));
    auto powi = reinterpret_cast<float (*)(float, int)>(engine.getFunctionAddress("powi"));
    auto div128 = reinterpret_cast<uint64_t (*)(uint64_t, uint64_t, uint64_t)>(engine.getFunctionAddress("div128"));
    check(to_half && to_half_d && from_half && powi && div128, "MCJIT gave no address for a runtime function's user");
    if (!(to_half && to_half_d && from_half && powi && div128))
        return;
    int bad = 0;
    struct {
        float in;
        uint16_t out;
    } halves[] = {
        {0.1f, 0x2e66},                    // rounded to nearest
        {1.0f + 0x1p-11f, 0x3c00},         // a tie: to the even one, down
        {1.0f + 3 * 0x1p-11f, 0x3c02},     // a tie: to the even one, up
        {65504.0f, 0x7bff},                // the largest half
        {65520.0f, 0x7c00},                // rounds to infinity
        {1e-7f, 0x0002},                   // a subnormal half
        {-0.0f, 0x8000},
        {-INFINITY, 0xfc00},
    };
    for (auto &h : halves)
        if (to_half(h.in) != h.out) {
            bad++;
            printf("llvmjit: to_half(%a) = %#06x, not %#06x\n", static_cast<double>(h.in), to_half(h.in), h.out);
        }
    uint16_t nan = to_half(NAN);
    if ((nan & 0x7c00) != 0x7c00 || (nan & 0x03ff) == 0) {
        bad++;
        printf("llvmjit: to_half(NaN) = %#06x, not a NaN\n", nan);
    }
    if (to_half_d(0.1) != 0x2e66 || to_half_d(1.0 / 3) != 0x3555)
        bad++;
    if (from_half(0x3c00) != 1.0f || from_half(0xc000) != -2.0f || from_half(0x0001) != 0x1p-24f ||
        from_half(0x7bff) != 65504.0f || from_half(0x7c00) != INFINITY || !isnan(from_half(0x7e00)))
        bad++;
    check(bad == 0, "MCJIT's half floats (the compiler's runtime functions) are not exact");
    float cube = powi(1.5f, 3);
    uint64_t third = div128(1, 0, 3);
    check(cube == 3.375f, "MCJIT's powi(1.5, 3) is not 3.375");
    check(third == 0x5555555555555555ull, "MCJIT's 2^64 / 3 is not 0x5555555555555555");
    printf("llvmjit: MCJIT runtime functions: half floats %s (to_half(0.1) = %#06x, from_half(0x0001) = %a), "
           "powi(1.5, 3) = %g, 2^64 / 3 = %#llx\n",
           bad == 0 ? "exact" : "WRONG", to_half(0.1f), static_cast<double>(from_half(0x0001)),
           static_cast<double>(cube), static_cast<unsigned long long>(third));
}

// A module whose one function calls a symbol defined nowhere.
std::unique_ptr<llvm::Module> missing_module(llvm::LLVMContext &context) {
    auto module = std::make_unique<llvm::Module>("missing", context);
    llvm::IRBuilder<> b(context);
    llvm::FunctionCallee nowhere =
        module->getOrInsertFunction("taaj_defined_nowhere", llvm::FunctionType::get(b.getInt32Ty(), false));
    auto *uses = llvm::Function::Create(llvm::FunctionType::get(b.getInt32Ty(), false),
                                        llvm::Function::ExternalLinkage, "uses_nowhere", module.get());
    b.SetInsertPoint(llvm::BasicBlock::Create(context, "entry", uses));
    b.CreateRet(b.CreateCall(nowhere));
    return module;
}

}  // namespace

int main() {
    setvbuf(stdout, nullptr, _IOLBF, 0);
    llvm::InitializeNativeTarget();
    llvm::InitializeNativeTargetAsmPrinter();
    llvm::InitializeNativeTargetAsmParser();
    llvm::LLVMContext context;

    // 1. MCJIT with SectionMemoryManager (Mesa's gallivm, lp_bld_misc.cpp).
    std::string error;
    auto module = make_module(context);
    check(module != nullptr, "the module is not valid IR");
    if (module == nullptr)
        return 1;
    std::unique_ptr<llvm::ExecutionEngine> engine(
        llvm::EngineBuilder(std::move(module))
            .setEngineKind(llvm::EngineKind::JIT)
            .setErrorStr(&error)
            .setOptLevel(llvm::CodeGenOptLevel::Default)
            .setMCJITMemoryManager(std::make_unique<NotingMemoryManager>())
            // QEMU's default CPU's lacks, whatever this one has: so the
            // runtime functions are called (gallivm says the CPU's own).
            .setMAttrs(std::vector<std::string>{"-f16c", "-fma", "-sse4.1", "-avx"})
            .create());
    check(engine != nullptr, "EngineBuilder made no MCJIT engine");
    if (engine == nullptr) {
        printf("llvmjit: MCJIT: %s\n", error.c_str());
        return 1;
    }
    engine->finalizeObject();
    // As gallivm does (05-llvmpipe-jit.patch): code MCJIT could not finish
    // - a library call "this program" lacks - is never called.
    check(!engine->hasError(), "MCJIT could not finish the code");
    if (engine->hasError()) {
        printf("llvmjit: MCJIT: %s\n", engine->getErrorMessage().c_str());
        printf("llvmjit: %d checks, %d WRONG\n", checks, wrong);
        return 1;
    }
    using F = int (*)(int, int);
    using Sum = int (*)(int);
    auto f = reinterpret_cast<F>(engine->getFunctionAddress("f"));
    auto sum = reinterpret_cast<Sum>(engine->getFunctionAddress("sum"));
    check(f != nullptr && sum != nullptr, "MCJIT gave no address for f or sum");
    check(!code_sections.empty(), "MCJIT asked for no code section");
    if (f == nullptr || sum == nullptr || code_sections.empty())
        return 1;
    int got = f(6, 7), total = sum(100);
    printf("llvmjit: MCJIT (SectionMemoryManager): f(6, 7) = %d, sum(100) = %d, %zu code section(s) at %p\n", got,
           total, code_sections.size(), static_cast<void *>(code_sections[0].start));
    check(got == 49, "MCJIT's f(6, 7) is not 49");
    check(total == 5050, "MCJIT's sum(100) is not 5050");
    using G = double (*)(double);
    auto g = reinterpret_cast<G>(engine->getFunctionAddress("g"));
    check(g != nullptr, "MCJIT gave no address for g (the C library's sin not found?)");
    if (g != nullptr) {
        double sine = g(0.5);
        printf("llvmjit: MCJIT: g(0.5) = 2 sin(0.5) = %.6f, the C library's sin by name\n", sine);
        check(sine == 2.0 * sin(0.5), "MCJIT's g(0.5) is not 2 sin(0.5)");
    }
    runtime_functions(*engine);

    // 2. W^X on the code MCJIT made.
    const Section code = code_sections[0];
    void *page = page_of(code);
    long size = sysconf(_SC_PAGESIZE);
    errno = 0;
    check(mprotect(page, size, PROT_READ | PROT_WRITE | PROT_EXEC) == -1 && errno == EACCES,
          "mprotect(RWX) of LLVM's code was not EACCES");
    errno = 0;
    check(mprotect(page, size, PROT_READ | PROT_WRITE) == -1 && errno == EACCES,
          "mprotect(RW) of LLVM's code (code made writable again) was not EACCES");
    errno = 0;
    check(mprotect(page, size, PROT_READ) == -1 && errno == EACCES,
          "mprotect(R) of LLVM's code (one way: never back) was not EACCES");
    llvm::sys::MemoryBlock block(page, size);
    std::error_code ec = llvm::sys::Memory::protectMappedMemory(
        block, llvm::sys::Memory::MF_READ | llvm::sys::Memory::MF_WRITE | llvm::sys::Memory::MF_EXEC);
    check(static_cast<bool>(ec), "LLVM's protectMappedMemory(RWX) succeeded");
    printf("llvmjit: W^X: mprotect RWX, RW and R of the code EACCES; LLVM's protectMappedMemory(RWX): %s\n",
           ec ? ec.message().c_str() : "accepted");
    // The kernel, past libc: read-write with any handle, the jit handle
    // among those below 256; and access numbers past read-execute.
    int kernel_said_yes = 0;
    for (unsigned long long handle = 0; handle < 256; handle++)
        if (raw_protect(page, size, READ_WRITE, handle) == 0)
            kernel_said_yes++;
    check(kernel_said_yes == 0, "the kernel made LLVM's code writable again");
    int odd_access = 0;
    for (unsigned long long access = 4; access < 16; access++)
        for (unsigned long long handle = 0; handle < 256; handle++)
            if (raw_protect(page, size, access, handle) == 0)
                odd_access++;
    check(odd_access == 0, "the kernel took an access number past read-execute");
    printf("llvmjit: W^X: the kernel refused the code read-write with every handle below 256 (%d accepted), and "
           "accesses 4-15 (%d accepted)\n",
           kernel_said_yes, odd_access);
    got = f(6, 7);
    check(got == 49, "after the refusals f(6, 7) is not 49");

    // 3. ORC: LLJIT, with RTDyld and a SectionMemoryManager (JITLink's
    // in-process memory manager makes finished code read-write again
    // when it is freed - refused here, one way: Not done). LLJIT links
    // the process's symbols by default: on TheTaaJ the C library's that
    // DynamicLibrary.inc names.
    auto jit = llvm::orc::LLJITBuilder()
                   .setObjectLinkingLayerCreator(
                       [](llvm::orc::ExecutionSession &session, llvm::jitlink::JITLinkMemoryManager &)
                           -> llvm::Expected<std::unique_ptr<llvm::orc::ObjectLayer>> {
                           return std::make_unique<llvm::orc::RTDyldObjectLinkingLayer>(
                               session, [](const llvm::MemoryBuffer &) {
                                   return std::make_unique<llvm::SectionMemoryManager>();
                               });
                       })
                   .create();
    if (!jit) {
        check(false, "LLJIT could not be made");
        printf("llvmjit: ORC: %s\n", llvm::toString(jit.takeError()).c_str());
    } else {
        auto orc_context = std::make_unique<llvm::LLVMContext>();
        auto orc_module = make_module(*orc_context);
        llvm::Error added = (*jit)->addIRModule(
            llvm::orc::ThreadSafeModule(std::move(orc_module), std::move(orc_context)));
        if (added) {
            check(false, "LLJIT did not take the module");
            printf("llvmjit: ORC: %s\n", llvm::toString(std::move(added)).c_str());
        } else {
            auto found = (*jit)->lookup("f");
            if (!found) {
                check(false, "LLJIT found no f");
                printf("llvmjit: ORC: %s\n", llvm::toString(found.takeError()).c_str());
            } else {
                auto orc_f = found->toPtr<int (*)(int, int)>();
                int orc_got = orc_f(6, 7);
                auto found_g = (*jit)->lookup("g");
                double orc_sine = 0;
                if (!found_g) {
                    check(false, "LLJIT found no g (the C library's sin not found?)");
                    printf("llvmjit: ORC: %s\n", llvm::toString(found_g.takeError()).c_str());
                } else {
                    orc_sine = found_g->toPtr<double (*)(double)>()(0.5);
                    check(orc_sine == 2.0 * sin(0.5), "ORC's g(0.5) is not 2 sin(0.5)");
                }
                printf("llvmjit: ORC (LLJIT, RTDyld): f(6, 7) = %d, g(0.5) = %.6f\n", orc_got, orc_sine);
                check(orc_got == 49, "ORC's f(6, 7) is not 49");
            }
            // A symbol found nowhere: the lookup fails, and the session's
            // error reporter (ORC's way: by default it writes to stderr)
            // is told the name.
            static std::string orc_reported;
            (*jit)->getExecutionSession().setErrorReporter(
                [](llvm::Error error) { orc_reported += llvm::toString(std::move(error)); });
            auto missing_context = std::make_unique<llvm::LLVMContext>();
            auto missing = missing_module(*missing_context);
            llvm::Error added_missing = (*jit)->addIRModule(
                llvm::orc::ThreadSafeModule(std::move(missing), std::move(missing_context)));
            if (added_missing) {
                check(false, "LLJIT did not take the module with a missing symbol");
                printf("llvmjit: ORC: %s\n", llvm::toString(std::move(added_missing)).c_str());
            } else {
                auto found_missing = (*jit)->lookup("uses_nowhere");
                if (found_missing) {
                    check(false, "ORC linked code calling a symbol defined nowhere");
                } else {
                    std::string why = llvm::toString(found_missing.takeError()) + "; " + orc_reported;
                    check(why.find("taaj_defined_nowhere") != std::string::npos,
                          "ORC's refusal does not name the missing symbol");
                    printf("llvmjit: ORC: a symbol defined nowhere refused: %s\n", why.c_str());
                }
            }
        }
    }

    // 4. MCJIT given code calling a symbol defined nowhere: the engine
    // must say so, naming it (getErrorMessage - Mesa's gallivm reads it
    // and stops, 05-llvmpipe-jit.patch); the code is not called.
    std::string missing_error;
    std::unique_ptr<llvm::ExecutionEngine> missing_engine(
        llvm::EngineBuilder(missing_module(context))
            .setEngineKind(llvm::EngineKind::JIT)
            .setErrorStr(&missing_error)
            .setMCJITMemoryManager(std::make_unique<llvm::SectionMemoryManager>())
            .create());
    check(missing_engine != nullptr, "no MCJIT engine for the module with a missing symbol");
    if (missing_engine != nullptr) {
        missing_engine->finalizeObject();
        bool named = missing_engine->hasError() &&
                     missing_engine->getErrorMessage().find("taaj_defined_nowhere") != std::string::npos;
        check(named, "MCJIT finished code calling a symbol defined nowhere without an error naming it");
        printf("llvmjit: MCJIT: a symbol defined nowhere: %s%s\n", named ? "the engine's error names it: " : "WRONG, ",
               missing_engine->hasError() ? missing_engine->getErrorMessage().c_str() : "no error");
    }

    if (wrong == 0)
        printf("llvmjit: %d checks, all passed\n", checks);
    else
        printf("llvmjit: %d checks, %d WRONG\n", checks, wrong);
    return wrong == 0 ? 0 : 1;
}
