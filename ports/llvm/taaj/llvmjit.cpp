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
//   - ORC (LLJIT, its RTDyld layer with a SectionMemoryManager): the
//     same functions, looked up and called: 49 and 2 sin(0.5).
//   - W^X, on the pages LLVM made code: mprotect to read-write-execute,
//     to read-write and to read-only, EACCES (libc); LLVM's own
//     sys::Memory::protectMappedMemory with MF_READ | MF_WRITE | MF_EXEC,
//     an error; and the kernel itself, asked past libc to make them
//     read-write with every handle number below 256 - the jit handle
//     among them - or to give an access with write and execute both
//     (there is no such value: any other number than none, read,
//     read-write and read-execute), refuses every time.
//   - the code still runs after all that: 49.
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

// f(a, b) = a * b + 7, sum(n) = 1 + ... + n by a loop, and g(x) =
// 2 sin(x) calling the C library's sin by name.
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
            .create());
    check(engine != nullptr, "EngineBuilder made no MCJIT engine");
    if (engine == nullptr) {
        printf("llvmjit: MCJIT: %s\n", error.c_str());
        return 1;
    }
    engine->finalizeObject();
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
        }
    }

    if (wrong == 0)
        printf("llvmjit: %d checks, all passed\n", checks);
    else
        printf("llvmjit: %d checks, %d WRONG\n", checks, wrong);
    return wrong == 0 ? 0 : 1;
}
